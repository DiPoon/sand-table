//! 사람 없이 판을 돌려 경제의 수치를 잰다(docs/economy.md §9). 검사가 아니라 재는 도구다.
//!
//! `cargo run --release -p data --example balance` (레포의 루트에서)
//!
//! 생성 지도에서 1,200틱(배속 2로 10분)씩 시드 셋을 돌려 평균한다. 군단은 스스로 명령을 이어
//! 받고, 생산품은 정해 둔 방침([`Policy`])대로 쓴다.

use std::path::Path;

use sim::testkit::{add_division, grid};
use sim::{
    Build, Command, Engine, FactionId, Job, Order, PRODUCT, ProvinceId, State, Task, UnitTypeId,
    Wait, World,
};

const TICKS: u64 = 1200;
const SEEDS: [u64; 3] = [1, 2, 3];

/// 군단이 무엇을 하는가.
#[derive(Clone, Copy, PartialEq)]
enum Plan {
    /// 여섯 군단이 모두 적 본토를 섬멸한다.
    AllAttack,
    /// 진영 0의 첫 군단만 공격하고 나머지는 전선을 지킨다.
    OneAttacks,
    /// 모두 전선을 지킨다.
    Hold,
}

/// 남는 생산품을 어디에 쓰는가.
#[derive(Clone, Copy, PartialEq)]
enum Policy {
    /// 회복에만.
    Nothing,
    /// 처음부터 생산 시설에 쓰고, 절반이 지나면 사단을 만든다.
    Grow,
    /// 사단만 만든다.
    Raise,
}

/// 한 판에서 잰 것. 양은 두 진영의 평균이다.
#[derive(Default)]
struct Tally {
    gathered: i64,
    repaired: i64,
    built: i64,
    mustered: i64,
    wasted: i64,
    /// 300틱마다의 재고와 평균 병력(%).
    stock: [i64; 4],
    strength: [i64; 4],
    /// 싸우는 사단의 병력(%)의 합과 수.
    fighting: (i64, i64),
    deaths: i64,
    raised: i64,
    /// 마지막 틱의 잠재 생산량.
    potential: i64,
    /// 통제권이 바뀐 칸.
    taken: i64,
}

fn orders(world: &World, state: &State, plan: Plan) -> Vec<Command> {
    let control: Vec<_> = state.provinces.iter().map(|p| p.controller).collect();
    let mut out = Vec::new();
    for (index, army) in state.armies.iter().enumerate() {
        let attacks = plan == Plan::AllAttack || (plan == Plan::OneAttacks && index == 0);
        if army.dissolved || army.running {
            continue;
        }
        let border = (0..control.len()).map(ProvinceId::from_index).find(|&p| {
            control[p.index()] == Some(army.faction)
                && world.province(p).edges.iter().any(|e| {
                    world.passable(e.to) && control[e.to.index()].is_some_and(|c| c != army.faction)
                })
        });
        let Some(border) = border else { continue };
        let enemy = world.province(border).edges.iter().map(|e| e.to);
        let enemy = enemy
            .filter(|&p| world.passable(p) && control[p.index()] != Some(army.faction))
            .find_map(|p| Task::destroy(world, &control, army.faction, p));
        let task = if attacks {
            enemy
        } else {
            Some(Task::Front(border))
        };
        let Some(task) = task else { continue };
        let faction = army.faction;
        let order = |order| Command { faction, order };
        if army.queue.is_empty() && army.wait != Some(Wait::Paused) {
            out.push(order(Order::Queue {
                army: army.id,
                order_id: army.last_order_id + 1,
                task,
            }));
        }
        out.push(order(Order::Start { army: army.id }));
    }
    out
}

/// 놀고 있는 재고가 있으면 일을 더 벌인다. 사람이 할 만한 만큼만: 벌여 둔 일이 틱당 집결의 두
/// 배를 받을 수 있을 때까지.
fn spend(world: &World, state: &State, policy: Policy) -> Vec<Command> {
    if policy == Policy::Nothing {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (index, book) in state.factions.iter().enumerate() {
        let faction = FactionId::from_index(index);
        let mut busy: i64 = book.works.iter().map(|w| pace(world, &w.job)).sum();
        let ours = |p: &ProvinceId| state.controller(*p) == Some(faction);
        let provinces = (0..state.provinces.len()).map(ProvinceId::from_index);
        let mut hubs: Vec<_> = provinces
            .clone()
            .filter(ours)
            .filter(|p| state.provinces[p.index()].hub > 0)
            .collect();
        hubs.sort_by_key(|p| -state.provinces[p.index()].stock);
        let grow = policy == Policy::Grow && state.tick < TICKS / 2;
        let factories = provinces
            .filter(ours)
            .filter(|p| (1..9).contains(&state.provinces[p.index()].factory));
        let idle = factories.filter(|&at| {
            let building = |j: &Job| matches!(*j, Job::Factory { at: site, .. } if site == at);
            !book.works.iter().any(|w| building(&w.job))
        });
        let mut idle: Vec<_> = idle.collect();
        idle.sort_by_key(|p| state.provinces[p.index()].factory);
        let mut sites = if grow { idle } else { hubs }.into_iter();
        while busy < 2 * book.gathered {
            let Some(at) = sites.next() else { break };
            let order = if grow {
                Order::Build {
                    facility: Build::Factory,
                    provinces: vec![at],
                    level: state.provinces[at.index()].factory + 1,
                }
            } else {
                // 세 종류를 돌아가며 만든다.
                let kind = (book.last_work + u32::try_from(out.len()).unwrap_or(0)) % 3;
                Order::Raise {
                    at,
                    unit_type: UnitTypeId(u16::try_from(kind).unwrap_or(0)),
                    army: state
                        .armies
                        .iter()
                        .find(|a| a.faction == faction)
                        .map(|a| a.id),
                    count: 1,
                }
            };
            busy += if grow {
                world.rules.economy.factory_build.pace
            } else {
                world.unit_types[0].raise_pace
            };
            out.push(Command { faction, order });
        }
    }
    out
}

fn pace(world: &World, job: &Job) -> i64 {
    let rules = &world.rules.economy;
    match job {
        Job::Factory { .. } => rules.factory_build.pace,
        Job::Hub { .. } => rules.hub_build.pace,
        Job::Rail { .. } => rules.rail_build.pace,
        Job::Raise { unit_type, .. } => world.unit_type(*unit_type).raise_pace,
    }
}

fn play(world: &World, plan: Plan, policy: Policy, seed: u64) -> Tally {
    let mut engine = Engine::new(world.clone());
    let mut state = engine.initial_state(seed);
    let mut t = Tally::default();
    let percent = |d: &sim::Division| {
        i64::from(d.strength) * 100 / i64::from(world.unit_type(d.unit_type).max_strength)
    };
    for tick in 1..=TICKS {
        let mut commands = orders(world, &state, plan);
        commands.extend(spend(world, &state, policy));
        let before: Vec<_> = state.provinces.iter().map(|p| p.controller).collect();
        let result = engine.step(&mut state, &commands);
        assert!(result.approximated.is_empty(), "분배 계산이 한도를 넘었다");
        t.deaths += i64::try_from(result.deaths.len()).unwrap_or(0);
        for f in &state.factions {
            t.gathered += f.gathered;
            t.repaired += f.repaired;
            t.built += f.built;
            t.mustered += f.mustered;
            t.wasted += f.wasted;
        }
        for d in state.divisions.iter().filter(|d| d.role.is_some()) {
            t.fighting.0 += percent(d);
            t.fighting.1 += 1;
        }
        let now = state.provinces.iter().map(|p| p.controller);
        t.taken += i64::try_from(now.zip(before).filter(|(a, b)| a != b).count()).unwrap_or(0);
        if tick % 300 == 0 {
            let slot = usize::try_from(tick / 300).unwrap_or(1) - 1;
            t.stock[slot] = state.provinces.iter().map(|p| p.stock).sum::<i64>() / PRODUCT / 2;
            let count = i64::try_from(state.divisions.len()).unwrap_or(1).max(1);
            t.strength[slot] = state.divisions.iter().map(percent).sum::<i64>() / count;
        }
    }
    t.raised = state
        .factions
        .iter()
        .flat_map(|f| &f.raised)
        .map(|&n| i64::from(n))
        .sum();
    t.potential = state.factions.iter().map(|f| f.potential).sum::<i64>() / PRODUCT;
    t
}

fn report(world: &World, name: &str, plan: Plan, policy: Policy) {
    let runs: Vec<_> = SEEDS
        .iter()
        .map(|&s| play(world, plan, policy, s))
        .collect();
    let n = i64::try_from(runs.len()).unwrap_or(1);
    let sum = |f: fn(&Tally) -> i64| runs.iter().map(f).sum::<i64>() / n;
    let ticks = i64::try_from(TICKS).unwrap_or(1);
    let flow = |f: fn(&Tally) -> i64| sum(f) / PRODUCT / ticks / 2;
    let gathered = sum(|t| t.gathered).max(1);
    let at = |f: fn(&Tally, usize) -> i64| {
        let values: Vec<_> = (0..4)
            .map(|i| (runs.iter().map(|t| f(t, i)).sum::<i64>() / n).to_string())
            .collect();
        values.join(" ")
    };
    println!(
        "{name}\n  틱당 집결 {} · 회복 {} · 건설 {} · 창설 {} · 버림 {}%\n  재고 {} · 병력% {} · 싸우는 사단 {}% · 소멸 {} · 창설 {}개 · 바뀐 칸 {} · 마지막 생산량 {}",
        flow(|t| t.gathered),
        flow(|t| t.repaired),
        flow(|t| t.built),
        flow(|t| t.mustered),
        sum(|t| t.wasted) * 100 / gathered,
        at(|t, i| t.stock[i]),
        at(|t, i| t.strength[i]),
        runs.iter().map(|t| t.fighting.0).sum::<i64>()
            / runs.iter().map(|t| t.fighting.1).sum::<i64>().max(1),
        sum(|t| t.deaths),
        sum(|t| t.raised),
        sum(|t| t.taken),
        sum(|t| t.potential) / 2,
    );
}

/// 보병 `n`대 `n`을 되풀이해 싸운다. 진 쪽은 조직력을 채우고 다시 온다. `cut`이면 공격하는 쪽에
/// 허브가 닿지 않는다: 병력은 돌아오지 않고, 조직력은 여기서 채워 준다. 전투마다의 병력(%)이다.
fn repeated_battles(world: &World, n: usize, cut: bool) -> (Vec<i64>, Vec<bool>) {
    let mut small = grid(4, 1, 2, 0);
    small.rules = world.rules.clone();
    small.unit_types = world.unit_types.clone();
    for province in &mut small.provinces {
        (province.hub, province.factory) = (0, 0);
    }
    small.provinces[3].hub = 5;
    if !cut {
        small.provinces[0].hub = 5;
    }
    small.initial_stock = 1000;
    for side in [0, 1] {
        for _ in 0..n {
            add_division(&mut small, side, 1 + side, None);
        }
    }
    let infantry = small.unit_types.iter().position(|u| u.key == "infantry");
    for d in &mut small.initial_divisions {
        d.unit_type = UnitTypeId(u16::try_from(infantry.unwrap_or(0)).unwrap_or(0));
    }
    let mut strength = Vec::new();
    let mut won = Vec::new();
    let mut engine = Engine::new(small);
    let mut state = engine.initial_state(1);
    for _ in 0..4 {
        for d in &mut state.divisions {
            d.org = 1000;
        }
        let ids: Vec<_> = state
            .divisions
            .iter()
            .filter(|d| d.faction.index() == 0)
            .map(|d| d.id)
            .collect();
        let go = ids.iter().map(|&division| Command {
            faction: FactionId::from_index(0),
            order: Order::Move {
                division,
                destination: ProvinceId(2),
            },
        });
        engine.step(&mut state, &go.collect::<Vec<_>>());
        let mut fought = false;
        for _ in 0..200 {
            engine.step(&mut state, &[]);
            let fighting = state.provinces[2].in_battle;
            if fought && !fighting {
                break;
            }
            fought |= fighting;
        }
        let ours: Vec<_> = state
            .divisions
            .iter()
            .filter(|d| d.faction.index() == 0)
            .collect();
        let total: i64 = ours.iter().map(|d| i64::from(d.strength)).sum();
        strength.push(total * 100 / (10_000 * i64::try_from(n).unwrap_or(1)));
        let taken = state.provinces[2].controller == Some(FactionId::from_index(0));
        won.push(taken);
        if taken {
            break;
        }
        for _ in 0..40 {
            engine.step(&mut state, &[]);
        }
    }
    (strength, won)
}

fn main() {
    let world = data::load(Path::new("data"), "generated").expect("데이터");
    let runs = [
        ("모두 공격, 회복에만", Plan::AllAttack, Policy::Nothing),
        ("모두 공격, 창설", Plan::AllAttack, Policy::Raise),
        ("모두 공격, 건설 뒤 창설", Plan::AllAttack, Policy::Grow),
        ("한 군단만 공격", Plan::OneAttacks, Policy::Nothing),
        ("싸우지 않음, 쓰지 않음", Plan::Hold, Policy::Nothing),
        ("싸우지 않음, 창설", Plan::Hold, Policy::Raise),
        ("싸우지 않음, 건설 뒤 창설", Plan::Hold, Policy::Grow),
    ];
    for (name, plan, policy) in runs {
        report(&world, name, plan, policy);
    }
    for cut in [true, false] {
        let (strength, won) = repeated_battles(&world, 3, cut);
        println!(
            "보병 3대 3을 거듭, 공격 측이 끊김={cut}: 전투 뒤 병력% {strength:?}, 이겼나 {won:?}"
        );
    }
}
