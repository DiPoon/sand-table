//! 대칭 지도에서 두 진영에 다른 방침을 주고, 시드를 바꿔 가며 누가 이기는지 잰다(docs/economy.md
//! §9). 검사가 아니라 재는 도구다.
//!
//! `cargo run --release -p data --example duel [시드 수] [데이터 디렉토리] [대진 번호…]` (레포의
//! 루트에서. 기본은 24, `data`, 모두)
//!
//! 방침이 다른 둘은 시드마다 자리를 바꿔 두 판씩 한다. 승패는 규칙 그대로 [`State::outcome`]이
//! 정한다: 1,200틱에 실제 집결량이 큰 쪽이다.

use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use sim::{Engine, FactionId, PRODUCT, State, World};

mod bots;
use bots::{Plan, Policy, orders, spend};

/// 진영 하나의 한 때의 방침.
#[derive(Clone, Copy, PartialEq)]
struct Stance {
    plan: Plan,
    policy: Policy,
}

/// 판을 반으로 나눠 앞과 뒤의 방침.
type Strategy = [Stance; 2];

const fn both(plan: Plan, policy: Policy) -> Strategy {
    [Stance { plan, policy }; 2]
}

const ATTACK: Strategy = both(Plan::Attack, Policy::Nothing);
const ATTACK_AND_RAISE: Strategy = both(Plan::Attack, Policy::Raise);
/// 공격하며 전반에 남는 것으로 짓는다.
const ATTACK_AND_BUILD: Strategy = [
    Stance {
        plan: Plan::Attack,
        policy: Policy::Build,
    },
    Stance {
        plan: Plan::Attack,
        policy: Policy::Nothing,
    },
];
/// 한 군단만 공격하며 전반에 짓고 후반에 만든다.
const ONE_AND_GROW: Strategy = [
    Stance {
        plan: Plan::OneAttacks,
        policy: Policy::Build,
    },
    Stance {
        plan: Plan::OneAttacks,
        policy: Policy::Raise,
    },
];
/// 전반에 지키며 짓고 후반에 모두 공격한다.
const BUILD_THEN_ATTACK: Strategy = [
    Stance {
        plan: Plan::Hold,
        policy: Policy::Build,
    },
    Stance {
        plan: Plan::Attack,
        policy: Policy::Nothing,
    },
];
const HOLD_AND_BUILD: Strategy = both(Plan::Hold, Policy::Build);
const HOLD: Strategy = both(Plan::Hold, Policy::Nothing);

/// 끝난 판에서 본 것. `[0]`이 첫째 방침의 진영이다.
struct Played {
    /// 첫째가 이겼으면 1, 졌으면 −1, 비겼으면 0.
    won: i32,
    /// 첫째의 자리(진영 번호 − 1).
    seat: usize,
    gathered: [i64; 2],
    land: [usize; 2],
    strength: [i64; 2],
    lost: [u32; 2],
}

fn play(world: &World, strategies: [Strategy; 2], seat: usize, seed: u64) -> Played {
    let mut engine = Engine::new(world.clone());
    let mut state = engine.initial_state(seed);
    let half = world.time_limit.expect("대전에는 제한 시간이 있다") / 2;
    let faction = |side: usize| FactionId::from_index(side ^ seat);
    let outcome = loop {
        if let Some(outcome) = state.outcome(world) {
            break outcome;
        }
        let mut commands = Vec::new();
        for (side, strategy) in strategies.iter().enumerate() {
            let stance = strategy[usize::from(state.tick >= half)];
            if state.tick == half {
                commands.extend(cancel(&state, faction(side), strategy));
            }
            commands.extend(orders(world, &state, faction(side), stance.plan));
            commands.extend(spend(world, &state, faction(side), stance.policy));
        }
        engine.step(&mut state, &commands);
    };
    let each = |f: &dyn Fn(usize) -> i64| [f(seat), f(1 - seat)];
    let land = |side: usize| {
        let owners = state.provinces.iter().filter_map(|p| p.controller);
        owners.filter(|&f| f == faction(side)).count()
    };
    let strength = |f: usize| {
        let own = state.divisions.iter().filter(|d| d.faction.index() == f);
        own.map(|d| i64::from(d.strength)).sum()
    };
    Played {
        won: match outcome.winner {
            None => 0,
            Some(f) if f == faction(0) => 1,
            Some(_) => -1,
        },
        seat,
        gathered: each(&|f| outcome.gathered[f] / PRODUCT),
        land: [land(0), land(1)],
        strength: each(&strength),
        lost: [state.factions[seat].lost, state.factions[1 - seat].lost],
    }
}

/// 방침이 바뀌는 때: 군단의 명령을 거둬 새로 받게 한다.
fn cancel(state: &State, faction: FactionId, strategy: &Strategy) -> Vec<sim::Command> {
    if strategy[0].plan == strategy[1].plan {
        return Vec::new();
    }
    let own = state.armies.iter().filter(|a| a.faction == faction);
    own.filter(|a| !a.dissolved)
        .map(|a| sim::Command {
            faction,
            order: sim::Order::CancelOrders { army: a.id },
        })
        .collect()
}

/// 시드마다 자리를 바꿔 두 판씩, 여러 스레드에서 돌린다.
fn matches(world: &World, strategies: [Strategy; 2], seeds: usize) -> Vec<Played> {
    let next = AtomicUsize::new(0);
    let played = Mutex::new(Vec::new());
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                loop {
                    let k = next.fetch_add(1, Ordering::Relaxed);
                    if k >= 2 * seeds {
                        return;
                    }
                    // 같은 방침끼리는 자리를 바꿔도 같은 판이다. 시드를 두 배로 늘린다.
                    let (seed, seat) = if strategies[0] == strategies[1] {
                        (k, 0)
                    } else {
                        (k / 2, k % 2)
                    };
                    let seed = u64::try_from(seed + 1).unwrap_or(1);
                    let one = play(world, strategies, seat, seed);
                    played.lock().expect("멈춘 스레드가 없다").push(one);
                }
            });
        }
    });
    played.into_inner().expect("멈춘 스레드가 없다")
}

fn report(world: &World, name: &str, strategies: [Strategy; 2], seeds: usize) {
    let all = matches(world, strategies, seeds);
    let n = all.len();
    let count = |f: &dyn Fn(&Played) -> bool| all.iter().filter(|p| f(p)).count();
    let percent = |part: usize, whole: usize| (part * 100).checked_div(whole).unwrap_or(0);
    let whole = i64::try_from(n).unwrap_or(1);
    let mean = |f: &dyn Fn(&Played) -> i64| all.iter().map(f).sum::<i64>() / whole;
    let won = count(&|p| p.won > 0);
    // 상대 땅의 4분의 1(처음 땅은 같다) 넘게 얻은 판.
    let start = world.initial_control.iter().flatten().count() / 2;
    let gained = |p: &Played| p.land[0] > start + start / 4;
    let first_seat = count(&|p| p.won > 0 && p.seat == 0);
    println!(
        "{name}: {n}판 가운데 첫째가 {won}승 {}패 ({}%. 진영 1의 자리에서 {first_seat}승)\n  집결 {} 대 {} · 땅 {} 대 {} · 병력(천) {} 대 {} · 잃은 사단 {} 대 {}\n  상대 땅의 1/4 넘게 얻은 {}판 가운데 {}승",
        count(&|p| p.won < 0),
        percent(won, n),
        mean(&|p| p.gathered[0]),
        mean(&|p| p.gathered[1]),
        mean(&|p| i64::try_from(p.land[0]).unwrap_or(0)),
        mean(&|p| i64::try_from(p.land[1]).unwrap_or(0)),
        mean(&|p| p.strength[0]) / 1000,
        mean(&|p| p.strength[1]) / 1000,
        mean(&|p| i64::from(p.lost[0])),
        mean(&|p| i64::from(p.lost[1])),
        count(&gained),
        count(&|p| gained(p) && p.won > 0),
    );
}

fn main() {
    let mut args = std::env::args().skip(1);
    let seeds = args.next().and_then(|n| n.parse().ok()).unwrap_or(24);
    let dir = args.next().unwrap_or_else(|| "data".into());
    let world = data::load(Path::new(&dir), "duel").expect("데이터");

    let start = Engine::new(world.clone()).initial_state(1);
    let mut first = world.clone();
    first.time_limit = Some(0);
    let begin = start.outcome(&first).expect("끝난 판").gathered[0] / PRODUCT;
    println!("처음 집결량 {begin}");
    let chosen: Vec<usize> = args.filter_map(|n| n.parse().ok()).collect();
    for (number, (name, strategies)) in (1..).zip([
        ("모두 공격 대 모두 공격", [ATTACK, ATTACK]),
        ("지키며 짓기 대 지키기만", [HOLD_AND_BUILD, HOLD]),
        ("모두 공격 대 지키며 짓기", [ATTACK, HOLD_AND_BUILD]),
        (
            "공격하며 짓기 대 지키며 짓기",
            [ATTACK_AND_BUILD, HOLD_AND_BUILD],
        ),
        ("공격하며 짓기 대 모두 공격", [ATTACK_AND_BUILD, ATTACK]),
        ("공격하며 창설 대 모두 공격", [ATTACK_AND_RAISE, ATTACK]),
        (
            "공격하며 창설 대 지키며 짓기",
            [ATTACK_AND_RAISE, HOLD_AND_BUILD],
        ),
        (
            "모두 공격 대 한 군단 공격, 짓고 만들기",
            [ATTACK, ONE_AND_GROW],
        ),
        (
            "모두 공격 대 짓다가 후반에 공격",
            [ATTACK, BUILD_THEN_ATTACK],
        ),
        (
            "지키며 짓기 대 짓다가 후반에 공격",
            [HOLD_AND_BUILD, BUILD_THEN_ATTACK],
        ),
    ]) {
        if chosen.is_empty() || chosen.contains(&number) {
            report(&world, &format!("{number}. {name}"), strategies, seeds);
        }
    }
}
