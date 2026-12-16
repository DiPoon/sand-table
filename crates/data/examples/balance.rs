//! 사람 없이 판을 돌려 경제의 수치를 잰다(docs/economy.md §9). 검사가 아니라 재는 도구다.
//!
//! `cargo run --release -p data --example balance [데이터 디렉토리]` (레포의 루트에서. 기본은 `data`)
//!
//! 생성 지도에서 1,200틱(배속 2로 10분)씩 시드 셋을 돌려 평균한다. 군단은 스스로 명령을 이어
//! 받고, 생산품은 정해 둔 방침([`Policy`])대로 쓴다.

use std::path::Path;

use sim::testkit::{add_division, grid};
use sim::{
    Build, Command, Engine, FactionId, Job, Order, PRODUCT, ProvinceId, Shortage, State, Task,
    UnitTypeId, Wait, World,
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
    /// 진영 0만의 회복과 집결.
    first: (i64, i64),
    /// 싸우는 사단이 병력을 다 받지 못한 까닭마다의 수: 재고, 분배 능력, 철도, 끊김.
    short: [i64; 4],
    /// 150틱마다 두 진영의 병력의 합(1,000 단위).
    sums: [[i64; 8]; 2],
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
        t.first.0 += state.factions[0].repaired;
        t.first.1 += state.factions[0].gathered;
        for d in state.divisions.iter().filter(|d| d.role.is_some()) {
            match d.shortage {
                Some(Shortage::Stock) => t.short[0] += 1,
                Some(Shortage::Throughput) => t.short[1] += 1,
                Some(Shortage::Rail) => t.short[2] += 1,
                Some(Shortage::NoHub | Shortage::Severed) => t.short[3] += 1,
                Some(Shortage::Retreating) | None => {}
            }
            t.fighting.0 += percent(d);
            t.fighting.1 += 1;
        }
        let now = state.provinces.iter().map(|p| p.controller);
        t.taken += i64::try_from(now.zip(before).filter(|(a, b)| a != b).count()).unwrap_or(0);
        if tick % 150 == 0 {
            let slot = usize::try_from(tick / 150).unwrap_or(1) - 1;
            for d in &state.divisions {
                t.sums[d.faction.index()][slot] += i64::from(d.strength);
            }
        }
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
    let fights: i64 = runs.iter().map(|t| t.fighting.1).sum();
    let short = |i: usize| runs.iter().map(|t| t.short[i]).sum::<i64>() * 100 / fights.max(1);
    let sums = |side: usize| {
        let at = |i: usize| runs.iter().map(|t| t.sums[side][i]).sum::<i64>() / n / 1000;
        (0..8).map(at).collect::<Vec<_>>()
    };
    println!(
        "{name}\n  틱당 집결 {} · 회복 {} · 건설 {} · 창설 {} · 버림 {}%\n  재고 {} · 병력% {} · 싸우는 사단 {}% · 소멸 {} · 창설 {}개 · 바뀐 칸 {} · 마지막 생산량 {}\n  진영 0의 회복 {} / 집결 {} · 싸우는 사단이 모자란 까닭(%) 재고 {} 분배 {} 철도 {} 끊김 {}\n  150틱마다의 병력 합(천) {:?} 대 {:?}",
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
        sum(|t| t.first.0) / PRODUCT / ticks,
        sum(|t| t.first.1) / PRODUCT / ticks,
        short(0),
        short(1),
        short(2),
        short(3),
        sums(0),
        sums(1),
    );
}

/// [`siege`]의 한 판.
struct Siege {
    /// 공격 측이 칸을 차지한 틱.
    taken: Option<u64>,
    /// 전투마다, 끝난 뒤의 공격 측과 방어 측의 병력(%).
    fights: Vec<(i64, i64)>,
}

/// 보병 셋이 지키는 칸을 보병 셋이 되풀이해 친다. `cut`인 쪽(0 공격, 1 방어)에는 허브가 닿지 않아
/// 병력도 조직력도 돌아오지 않는다. 시드마다 (공격 측이 칸을 차지한 틱, 전투마다 끝난 뒤의 공격 측과
/// 방어 측의 병력 %)를 잰다. 지친 쪽은 조직력의 65%까지 쉬고 다시 온다.
fn siege(world: &World, cut: Option<usize>, refill_org: bool, seed: u64) -> Siege {
    let mut small = grid(4, 1, 2, 0);
    small.rules = world.rules.clone();
    small.unit_types = world.unit_types.clone();
    for province in &mut small.provinces {
        (province.hub, province.factory) = (0, 0);
    }
    for (side, at) in [(0, 0), (1, 3)] {
        if cut != Some(side) {
            small.provinces[at].hub = 5;
        }
        for _ in 0..3 {
            add_division(&mut small, side, 1 + side, None);
        }
    }
    small.initial_stock = 1000;
    let infantry = small.unit_types.iter().position(|u| u.key == "infantry");
    for d in &mut small.initial_divisions {
        d.unit_type = UnitTypeId(u16::try_from(infantry.unwrap_or(0)).unwrap_or(0));
    }
    let mut engine = Engine::new(small);
    let mut state = engine.initial_state(seed);
    let share = |state: &State, side: usize| {
        let ours = state.divisions.iter().filter(|d| d.faction.index() == side);
        ours.map(|d| i64::from(d.strength)).sum::<i64>() / 300
    };
    let mut fights = Vec::new();
    let mut fought = false;
    for tick in 1..=TICKS {
        let mut go = Vec::new();
        for d in state
            .divisions
            .iter_mut()
            .filter(|d| d.entry.is_none() && !d.retreating)
        {
            if refill_org && cut == Some(d.faction.index()) && d.role.is_none() {
                d.org = (d.org + 10).min(1000); // 조직력은 이어진 것처럼 채워 병력만 본다
            }
            if d.faction.index() == 0 && d.path.is_empty() && d.org >= 650 {
                let order = Order::Move {
                    division: d.id,
                    destination: ProvinceId(2),
                };
                go.push(Command {
                    faction: d.faction,
                    order,
                });
            }
        }
        engine.step(&mut state, &go);
        let fighting = state.provinces[2].in_battle;
        if fought && !fighting {
            fights.push((share(&state, 0), share(&state, 1)));
        }
        fought = fighting;
        if state.provinces[2].controller == Some(FactionId::from_index(0)) {
            return Siege {
                taken: Some(tick),
                fights,
            };
        }
    }
    Siege {
        taken: None,
        fights,
    }
}

/// `k`번째 전투까지 간 판들의, 그 전투가 끝난 뒤의 평균 병력.
fn after(runs: &[Siege], k: usize) -> (i64, i64, usize) {
    let seen: Vec<_> = runs.iter().filter_map(|r| r.fights.get(k)).collect();
    let n = i64::try_from(seen.len()).unwrap_or(1).max(1);
    let mean = |f: fn(&(i64, i64)) -> i64| seen.iter().map(|&x| f(x)).sum::<i64>() / n;
    (mean(|x| x.0), mean(|x| x.1), seen.len())
}

fn main() {
    let dir = std::env::args().nth(1).unwrap_or_else(|| "data".into());
    let world = data::load(Path::new(&dir), "generated").expect("데이터");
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
    for (name, cut, refill) in [
        ("양쪽 다 이어짐", None, false),
        ("방어 측이 끊김", Some(1), false),
        ("방어 측이 끊김, 조직력은 채워 줌", Some(1), true),
        ("공격 측이 끊김, 조직력은 채워 줌", Some(0), true),
    ] {
        let runs: Vec<_> = (1..=20).map(|s| siege(&world, cut, refill, s)).collect();
        let mut ticks: Vec<_> = runs.iter().filter_map(|r| r.taken).collect();
        ticks.sort_unstable();
        println!(
            "보병 3대 3, {name}: 20판 가운데 {}판 함락, 걸린 틱의 가운데 값 {:?}, k번째 전투 뒤의 평균 병력%(공, 방, 판의 수) {:?}",
            ticks.len(),
            ticks.get(ticks.len() / 2),
            (0..4).map(|k| after(&runs, k)).collect::<Vec<_>>()
        );
    }
}
