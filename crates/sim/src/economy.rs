//! 생산품의 흐름(economy.md), 틱의 단계 2.4.
//!
//! 진영마다 한 틱에 한 번, 이동과 점령이 끝나 교전 관계가 정해진 다음에, 전투보다 먼저 한다.
//!
//! 1. **스테이트**: 칸마다 어느 허브에 모이는가([`Reach`]).
//! 2. **집결**: 생산 시설의 생산품을 그 허브로 옮긴다. 멀수록 덜 닿는다.
//! 3. **수요**: 병력이 준 사단이 받을 양과 순서.
//! 4. **분배**: 누구에게 어느 허브에서 얼마나 주고, 철도로 무엇을 나를지([`crate::allocation`]).
//! 5. **반영**: 재고, 철도의 흐름, 사단의 병력, 모자란 까닭, 진영의 장부.
//!
//! 교전 중인 칸은 생산도, 저장도, 지나가기도 하지 못한다. 거기서 싸우는 사단만 받을 수 있다.

use alloc::collections::BTreeMap;
use alloc::vec;
use alloc::vec::Vec;

use crate::allocation::{self, Demand, Hub, Plan, Problem, Source};
use crate::id::{ArmyId, DivisionId, FactionId, ProvinceId};
use crate::occupancy::Occupancy;
use crate::state::{Division, FactionState, ProvinceState, Shortage, State};
use crate::world::{EconomyRules, World};

mod rails;
mod reach;

pub use reach::{Nearest, Reach};

/// 단계 2.4: 모든 진영의 경제를 한 번 돌린다. 분배 계산이 한도를 넘어 대체 답을 쓴 진영을
/// 돌려준다(economy.md §6). 보통은 비어 있다.
pub(crate) fn run(world: &World, state: &mut State, occupancy: &Occupancy) -> Vec<FactionId> {
    let embattled: Vec<bool> = state
        .provinces
        .iter()
        .enumerate()
        .map(|(index, province)| {
            // 점령이 끝난 뒤이므로, 적이 들어와 있으면 지키는 사단도 있다.
            province
                .controller
                .is_some_and(|c| occupancy.hostile_to(ProvinceId::from_index(index), c))
        })
        .collect();
    for province in &mut state.provinces {
        province.load = 0;
    }
    for rail in &mut state.rails {
        rail.flow = 0;
    }
    (0..world.factions.len())
        .map(FactionId::from_index)
        .filter(|&faction| !run_faction(world, state, &embattled, faction))
        .collect()
}

/// 처음 상태의 사단에 닿는 허브의 효율을 적는다. 생산도 분배도 하지 않는다.
pub(crate) fn mark_supply(world: &World, state: &mut State) {
    let embattled = vec![false; state.provinces.len()];
    for index in 0..world.factions.len() {
        let faction = FactionId::from_index(index);
        let reach = Reach::of(world, &state.provinces, &embattled, faction);
        for division in &mut state.divisions {
            if division.faction == faction {
                division.supply = reach.delivery(world, division.location);
            }
        }
    }
}

/// 생산품을 받을 사단.
struct Claim {
    /// 순위. 작은 것이 먼저다: (쉬는가, 군에 들지 않았는가, 군, 사단).
    rank: (bool, bool, Option<ArmyId>, DivisionId),
    /// 사단의 칸 번호.
    division: usize,
    amount: i64,
}

/// 진영 하나의 한 틱. 네 목적을 모두 이룬 답을 썼으면 참이다.
fn run_faction(world: &World, state: &mut State, embattled: &[bool], faction: FactionId) -> bool {
    let rules = &world.rules.economy;
    let reach = Reach::of(world, &state.provinces, embattled, faction);

    // 1, 2. 집결.
    let (mut book, incoming) = gather(rules, &state.provinces, &reach, faction);
    // 가동 중인 허브의 칸. 문제의 허브 번호는 이 목록의 칸 번호다.
    let hubs: Vec<ProvinceId> = reach.hubs().to_vec();

    // 3. 수요.
    let claims = claims(world, state, embattled, &reach, faction);

    // 4. 분배.
    let network = rails::Network::of(rules, &state.rails, &hubs, |p| reach.is_open(p));
    let problem = Problem {
        hubs: hubs
            .iter()
            .map(|&p| {
                let province = &state.provinces[p.index()];
                Hub {
                    stock: province.stock + incoming[p.index()],
                    storage: EconomyRules::at_level(&rules.hub_storage, province.hub),
                    throughput: EconomyRules::at_level(&rules.hub_throughput, province.hub),
                }
            })
            .collect(),
        junctions: network.junctions,
        lines: network.lines.clone(),
        demands: demands(world, state, &reach, &hubs, &claims),
    };
    let plan = allocation::solve(&problem);

    // 5. 반영.
    for (index, &p) in hubs.iter().enumerate() {
        let province = &mut state.provinces[p.index()];
        province.stock = plan.stocks[index];
        province.load = load(&problem, &plan, index);
    }
    network.record(&plan.flows, &mut state.rails);
    book.wasted = plan.wasted.iter().sum();
    for (claim, given) in claims.iter().zip(&plan.supplies) {
        let amount: i64 = given.iter().sum();
        let healed = i32::try_from(amount / rules.repair_cost).expect("최대 병력을 넘지 않는다");
        state.divisions[claim.division].strength += healed;
        book.repaired += amount;
    }
    explain(world, state, &problem, &plan, &claims, faction);
    state.factions[faction.index()] = book;
    plan.exact
}

/// 생산 시설마다 생산품을 가장 가까운 허브로 보낸다. 장부와, 허브의 칸마다 모인 양을 돌려준다.
fn gather(
    rules: &EconomyRules,
    provinces: &[ProvinceState],
    reach: &Reach,
    faction: FactionId,
) -> (FactionState, Vec<i64>) {
    let mut book = FactionState::default();
    let mut incoming = vec![0; provinces.len()];
    for (index, province) in provinces.iter().enumerate() {
        if province.factory == 0 || province.controller != Some(faction) {
            continue;
        }
        let output = EconomyRules::at_level(&rules.factory_output, province.factory);
        book.potential += output;
        if let Some(nearest) = reach.nearest(ProvinceId::from_index(index)) {
            let efficiency = EconomyRules::efficiency(&rules.gathering, nearest.hops);
            let gathered = output * efficiency / 1000;
            incoming[nearest.hub.index()] += gathered;
            book.gathered += gathered;
        }
    }
    (book, incoming)
}

/// 이 사단이 있는 칸에 생산품을 줄 수 있는가: 아군 칸이거나, 들어가 싸우고 있는 적의 칸이다.
fn can_receive(provinces: &[ProvinceState], division: &Division) -> bool {
    provinces[division.location.index()].controller == Some(division.faction)
        || division.entry.is_some()
}

/// 병력을 채울 사단을 우선순위 순으로 늘어놓는다(economy.md §7): 싸우는 사단, 쉬는 사단. 같은
/// 부류에서는 군 번호, 사단 번호 순이고 군에 들지 않은 사단이 마지막이다. 그래서 순위가 같은
/// 사단은 없다.
///
/// 닿는 허브의 효율([`Division::supply`])도 여기서 고친다.
fn claims(
    world: &World,
    state: &mut State,
    embattled: &[bool],
    reach: &Reach,
    faction: FactionId,
) -> Vec<Claim> {
    let cost = world.rules.economy.repair_cost;
    let mut claims: Vec<Claim> = Vec::new();
    for (index, d) in state.divisions.iter_mut().enumerate() {
        if d.faction != faction || !d.is_alive() {
            continue;
        }
        d.supply = if can_receive(&state.provinces, d) {
            reach.delivery(world, d.location)
        } else {
            0
        };
        let missing = world.unit_type(d.unit_type).max_strength - d.strength;
        if missing > 0 {
            let resting = d.retreating || !embattled[d.location.index()];
            claims.push(Claim {
                rank: (resting, d.army.is_none(), d.army, d.id),
                division: index,
                amount: i64::from(missing) * cost,
            });
        }
    }
    claims.sort_unstable_by_key(|claim| claim.rank);
    claims
}

/// 받을 사단마다 닿는 허브들을 찾아 분배 문제의 모양으로 바꾼다.
fn demands(
    world: &World,
    state: &State,
    reach: &Reach,
    hubs: &[ProvinceId],
    claims: &[Claim],
) -> Vec<Demand> {
    let rules = &world.rules.economy;
    // 같은 칸의 사단은 같은 허브들에 닿는다. 칸마다 한 번만 찾는다.
    let mut known: BTreeMap<ProvinceId, Vec<Source>> = BTreeMap::new();
    claims
        .iter()
        .map(|claim| {
            let d = &state.divisions[claim.division];
            let sources = if d.supply == 0 {
                Vec::new()
            } else {
                known
                    .entry(d.location)
                    .or_insert_with(|| {
                        reach
                            .hubs_around(world, d.location)
                            .into_iter()
                            .map(|(hub, efficiency)| Source {
                                hub: hubs.binary_search(&hub).expect("가동 중인 허브다"),
                                efficiency,
                            })
                            .collect()
                    })
                    .clone()
            };
            Demand {
                amount: claim.amount,
                unit: rules.repair_cost,
                sources,
            }
        })
        .collect()
}

/// 허브 하나가 쓴 분배 능력(1,000분의 1 단위, 올림).
fn load(problem: &Problem, plan: &Plan, hub: usize) -> i64 {
    let mut used = 0;
    for (demand, given) in problem.demands.iter().zip(&plan.supplies) {
        for (source, &amount) in demand.sources.iter().zip(given) {
            if source.hub == hub {
                used += (amount * 1000).div_euclid(source.efficiency)
                    + i64::from(amount * 1000 % source.efficiency != 0);
            }
        }
    }
    used.min(problem.hubs[hub].throughput)
}

/// 사단마다 회복이 막혔거나 모자란 까닭을 적는다(economy.md §8).
fn explain(
    world: &World,
    state: &mut State,
    problem: &Problem,
    plan: &Plan,
    claims: &[Claim],
    faction: FactionId,
) {
    // 허브가 닿지 않는 사단은 병력이 다 차 있어도 적는다. 조직력도 회복하지 못하기 때문이다.
    let mut without_battles: Option<Reach> = None;
    for d in &mut state.divisions {
        if d.faction != faction {
            continue;
        }
        d.shortage = None;
        if d.supply == 0 && d.is_alive() {
            let peace = without_battles.get_or_insert_with(|| {
                let calm = vec![false; state.provinces.len()];
                Reach::of(world, &state.provinces, &calm, faction)
            });
            d.shortage = Some(if !can_receive(&state.provinces, d) {
                Shortage::Retreating
            } else if peace.delivery(world, d.location) > 0 {
                Shortage::Severed
            } else {
                Shortage::NoHub
            });
        }
    }

    let groups = problem.connected_hubs();
    let used: Vec<i64> = (0..problem.hubs.len())
        .map(|hub| load(problem, plan, hub))
        .collect();
    for ((claim, demand), given) in claims.iter().zip(&problem.demands).zip(&plan.supplies) {
        if demand.sources.is_empty() || given.iter().sum::<i64>() == demand.amount {
            continue;
        }
        // 한 단위를 더 나눠 줄 능력이 남은 허브들. 재고까지 남았다면 능력이 다한 것이다: 단위로
        // 내리고 남은 자투리 능력일 뿐이다.
        let able: Vec<usize> = demand
            .sources
            .iter()
            .filter(|s| {
                let rest = problem.hubs[s.hub].throughput - used[s.hub];
                rest * s.efficiency / 1000 >= demand.unit
            })
            .map(|s| s.hub)
            .collect();
        let has_stock = |&hub: &usize| plan.stocks[hub] >= demand.unit;
        // 능력은 있는데 재고가 없다. 철도로 이어진 다른 허브에 재고가 있으면 철도가 막힌 것이다.
        let behind = |hub: &usize| {
            let group = groups.iter().find(|group| group.contains(hub));
            group.is_some_and(|group| group.iter().any(has_stock))
        };
        let shortage = if able.is_empty() || able.iter().any(has_stock) {
            Shortage::Throughput
        } else if able.iter().any(behind) {
            Shortage::Rail
        } else {
            Shortage::Stock
        };
        state.divisions[claim.division].shortage = Some(shortage);
    }
}
