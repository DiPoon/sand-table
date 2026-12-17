//! 생산품의 흐름(economy.md), 틱의 단계 2.4.
//!
//! 진영마다 한 틱에 한 번, 이동과 점령이 끝나 교전 관계가 정해진 다음에, 전투보다 먼저 한다.
//!
//! 1. **스테이트**: 칸마다 어느 허브에 모이는가([`Reach`]).
//! 2. **집결**: 생산 시설의 생산품을 그 허브로 옮긴다. 멀수록 덜 닿는다.
//! 3. **수요**: 병력이 준 사단과, 짓고 만드는 일이 받을 양과 순서([`crate::works`]).
//! 4. **분배**: 누구에게 어느 허브에서 얼마나 주고, 철도로 무엇을 나를지([`crate::allocation`]).
//! 5. **반영**: 재고, 철도의 흐름, 사단의 병력, 일의 진행, 모자란 까닭, 진영의 장부.
//!
//! 교전 중인 칸은 생산도, 저장도, 지나가기도 하지 못한다. 거기서 싸우는 사단만 받을 수 있다.

use alloc::collections::BTreeMap;
use alloc::vec;
use alloc::vec::Vec;
use core::cmp::Reverse;

use crate::allocation::{self, Demand, Hub, Plan, Problem, Source};
use crate::id::{FactionId, ProvinceId};
use crate::occupancy::Occupancy;
use crate::state::{Division, ProvinceState, Shortage, State};
use crate::works::{self, Claimant, Precedence, Rank};
use crate::world::{EconomyRules, PRODUCT, World};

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
    let mut approximated = Vec::new();
    for index in 0..world.factions.len() {
        // 진 진영의 시설은 멈춰 있다. 땅을 차지한 쪽이 다시 돌린다.
        if state.factions[index].defeat.is_some() {
            continue;
        }
        let faction = FactionId::from_index(index);
        if !run_faction(world, state, &embattled, faction) {
            approximated.push(faction);
        }
    }
    approximated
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

/// 생산품을 받을 곳.
struct Claim {
    rank: Rank,
    target: Target,
    amount: i64,
}

#[derive(Clone, Copy)]
enum Target {
    /// 사단의 칸 번호.
    Division(usize),
    /// 진영의 일의 칸 번호.
    Work(usize),
}

/// 한 틱의 장부.
#[derive(Default)]
struct Book {
    potential: i64,
    gathered: i64,
    repaired: i64,
    built: i64,
    mustered: i64,
    wasted: i64,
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
        demands: demands(world, state, &reach, &hubs, &claims, faction),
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
    for work in &mut state.factions[faction.index()].works {
        work.received = 0;
    }
    for division in &mut state.divisions {
        if division.faction == faction {
            division.received = 0;
        }
    }
    for (claim, given) in claims.iter().zip(&plan.supplies) {
        let amount: i64 = given.iter().sum();
        match claim.target {
            Target::Division(index) => {
                let healed = amount / rules.repair_cost;
                let division = &mut state.divisions[index];
                division.strength += i32::try_from(healed).expect("최대 병력을 넘지 않는다");
                division.received = amount;
                book.repaired += amount;
            }
            Target::Work(index) => {
                let work = &mut state.factions[faction.index()].works[index];
                work.received = amount;
                if work.job.class() == Claimant::Raising {
                    book.mustered += amount;
                } else {
                    book.built += amount;
                }
            }
        }
    }
    explain(world, state, embattled, &problem, &plan, &claims, faction);
    let books = &mut state.factions[faction.index()];
    let Book {
        potential,
        gathered,
        repaired,
        built,
        mustered,
        wasted,
    } = book;
    books.potential = potential;
    books.gathered = gathered;
    books.repaired = repaired;
    books.built = built;
    books.mustered = mustered;
    books.wasted = wasted;
    // 완공된 레벨은 다음 틱의 경제부터 쓰인다.
    works::progress(
        world,
        &mut state.provinces,
        &mut state.rails,
        &mut books.works,
    );
    plan.exact
}

/// 생산 시설마다 생산품을 가장 가까운 허브로 보낸다. 장부와, 허브의 칸마다 모인 양을 돌려준다.
fn gather(
    rules: &EconomyRules,
    provinces: &[ProvinceState],
    reach: &Reach,
    faction: FactionId,
) -> (Book, Vec<i64>) {
    let mut book = Book::default();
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

/// `reach`에서 실제로 모이는 양(틱당). 재고에는 더하지 않는다.
pub(crate) fn gathered(
    rules: &EconomyRules,
    provinces: &[ProvinceState],
    reach: &Reach,
    faction: FactionId,
) -> i64 {
    gather(rules, provinces, reach, faction).0.gathered
}

/// 이 사단이 있는 칸에 생산품을 줄 수 있는가: 아군 칸이거나, 들어가 싸우고 있는 적의 칸이다.
fn can_receive(provinces: &[ProvinceState], division: &Division) -> bool {
    provinces[division.location.index()].controller == Some(division.faction)
        || division.entry.is_some()
}

/// 병력을 채울 사단과 일을 우선순위 순으로 늘어놓는다(economy.md §7). 순위가 같은 것은 없다.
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
    let books = &state.factions[faction.index()];
    let precedence = Precedence::of(books);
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
                rank: precedence.of_division(d, resting),
                target: Target::Division(index),
                amount: i64::from(missing) * cost,
            });
        }
    }
    for (index, work) in books.works.iter().enumerate() {
        // 교전 중인 칸에서는 짓지도 만들지도 못한다. 진행량은 그대로 남는다.
        if !work.paused && work.job.all_sites(|p| reach.is_open(p)) {
            claims.push(Claim {
                rank: precedence.of_work(work),
                target: Target::Work(index),
                amount: works::need(world, &state.provinces, &state.rails, &work.job),
            });
        }
    }
    claims.sort_unstable_by_key(|claim| claim.rank);
    claims
}

/// 받을 곳마다 닿는 허브들을 찾아 분배 문제의 모양으로 바꾼다.
fn demands(
    world: &World,
    state: &State,
    reach: &Reach,
    hubs: &[ProvinceId],
    claims: &[Claim],
    faction: FactionId,
) -> Vec<Demand> {
    let rules = &world.rules.economy;
    // 같은 칸에서는 같은 허브들에 닿는다. 칸마다 한 번만 찾는다.
    let mut known: BTreeMap<ProvinceId, Vec<Source>> = BTreeMap::new();
    let mut around = |at: ProvinceId| -> Vec<Source> {
        let found = known.entry(at).or_insert_with(|| {
            let sources = reach.hubs_around(world, at).into_iter();
            sources
                .map(|(hub, efficiency)| Source {
                    hub: hubs.binary_search(&hub).expect("가동 중인 허브다"),
                    efficiency,
                })
                .collect()
        });
        found.clone()
    };
    claims
        .iter()
        .map(|claim| {
            let (unit, sources) = match claim.target {
                Target::Division(index) => {
                    let d = &state.divisions[index];
                    let sources = if d.supply == 0 {
                        Vec::new()
                    } else {
                        around(d.location)
                    };
                    (rules.repair_cost, sources)
                }
                Target::Work(index) => {
                    let work = &state.factions[faction.index()].works[index];
                    let (a, b) = work.job.sites();
                    let mut sources = around(a);
                    // 철도의 자재는 양 끝 어디로 받아도 된다. 허브마다 가까운 끝으로 받는다.
                    for source in b.map(&mut around).unwrap_or_default() {
                        match sources.iter_mut().find(|s| s.hub == source.hub) {
                            Some(known) => {
                                known.efficiency = known.efficiency.max(source.efficiency)
                            }
                            None => sources.push(source),
                        }
                    }
                    sources.sort_by_key(|s| (Reverse(s.efficiency), s.hub));
                    (PRODUCT, sources)
                }
            };
            Demand {
                amount: claim.amount,
                unit,
                sources,
                loose: matches!(claim.target, Target::Work(_)),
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

/// 철도에 한도가 없다면 받을 곳마다 얼마를 받을지 어림한다. 그때는 이어진 허브들의 재고가 한
/// 덩어리이므로, 거기서 순위대로 가져가 본다. 어느 허브의 분배 능력을 쓸지를 앞에서부터 정하는
/// 것만 어림이다.
fn without_rail_limits(problem: &Problem) -> Vec<i64> {
    let groups = problem.connected_hubs();
    let mut group_of = vec![0; problem.hubs.len()];
    let mut pools = Vec::with_capacity(groups.len());
    for (index, group) in groups.iter().enumerate() {
        for &hub in group {
            group_of[hub] = index;
        }
        pools.push(
            group
                .iter()
                .map(|&hub| problem.hubs[hub].stock)
                .sum::<i64>(),
        );
    }
    let mut able: Vec<i64> = problem.hubs.iter().map(|hub| hub.throughput).collect();
    let take = |demand: &Demand| {
        let mut missing = demand.amount;
        for source in &demand.sources {
            let pool = &mut pools[group_of[source.hub]];
            let most = missing
                .min(*pool)
                .min(able[source.hub] * source.efficiency / 1000);
            let amount = most - most % demand.unit;
            missing -= amount;
            *pool -= amount;
            able[source.hub] -= (amount * 1000 + source.efficiency - 1) / source.efficiency;
        }
        demand.amount - missing
    };
    problem.demands.iter().map(take).collect()
}

/// 사단의 회복과 일이 막혔거나 모자란 까닭을 적는다(economy.md §8).
fn explain(
    world: &World,
    state: &mut State,
    embattled: &[bool],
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

    let works = &mut state.factions[faction.index()].works;
    for work in works.iter_mut() {
        // 교전 중인 칸의 일은 받으려 하지도 못했다.
        let halted = !work.paused && !work.job.all_sites(|p| !embattled[p.index()]);
        work.shortage = halted.then_some(Shortage::Severed);
    }
    for (claim, demand) in claims.iter().zip(&problem.demands) {
        if let Target::Work(index) = claim.target
            && demand.sources.is_empty()
        {
            let peace = without_battles.get_or_insert_with(|| {
                let calm = vec![false; state.provinces.len()];
                Reach::of(world, &state.provinces, &calm, faction)
            });
            let (a, b) = works[index].job.sites();
            let reached = |p| peace.delivery(world, p) > 0;
            let reached = reached(a) || b.is_some_and(reached);
            works[index].shortage = Some(if reached {
                Shortage::Severed
            } else {
                Shortage::NoHub
            });
        }
    }

    let free = without_rail_limits(problem);
    let used: Vec<i64> = (0..problem.hubs.len())
        .map(|hub| load(problem, plan, hub))
        .collect();
    let given = plan.supplies.iter().map(|given| given.iter().sum::<i64>());
    for (((claim, demand), given), free) in claims.iter().zip(&problem.demands).zip(given).zip(free)
    {
        if demand.sources.is_empty() || given == demand.amount {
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
        let shortage = if able.is_empty() || able.iter().any(has_stock) {
            Shortage::Throughput
        } else if free > given {
            Shortage::Rail
        } else {
            // 철도를 넓혀도 앞의 순위가 먼저 가져간다.
            Shortage::Stock
        };
        match claim.target {
            Target::Division(index) => state.divisions[index].shortage = Some(shortage),
            Target::Work(index) => {
                state.factions[faction.index()].works[index].shortage = Some(shortage);
            }
        }
    }
}
