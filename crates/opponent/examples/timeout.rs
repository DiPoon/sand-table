//! 제한 시간이 있는 대칭 지도에서 기본 상대끼리 끝까지 두게 하고, 시드를 바꿔 가며 판이 어떻게 갈리는지
//! 센다(docs/economy.md §7). 검사가 아니라 재는 도구다.
//!
//! `cargo run --release -p opponent --example timeout [시드 수] [데이터 디렉토리]` (레포의 루트에서. 기본은
//! 20, `data`)
//!
//! 승패는 규칙 그대로 [`State::outcome`]이 정한다. 방침이 다른 둘은 시드마다 자리를 바꿔 두 판씩 한다.

// 재는 도구다. 실패하면 그 자리에서 멈추는 것이 맞다.
#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use opponent::{Opponent, Policy};
use sim::{Command, Engine, FactionId, PRODUCT, World};
use view::View;

/// 끝난 판에서 본 것. `[0]`이 첫째 방침의 나라다.
struct Played {
    /// 제한 시간까지 갔는가.
    timed_out: bool,
    /// 첫째가 이겼으면 1, 졌으면 −1, 비겼으면 0.
    won: i32,
    score: [i64; 2],
    /// 가진 생산 시설의 레벨의 합.
    levels: [i64; 2],
    land: [i64; 2],
}

fn play(world: &World, policies: [Policy; 2], seat: usize, seed: u64) -> Played {
    let mut engine = Engine::new(world.clone());
    let mut state = engine.initial_state(seed);
    let faction = |index: usize| FactionId::from_index(index);
    // 자리 `index`에 앉은 것은 `index ^ seat`번째 방침이다.
    let mut opponents = [0, 1].map(|i| Opponent::of(world, faction(i), policies[i ^ seat]));
    let outcome = loop {
        if let Some(outcome) = state.outcome(world) {
            break outcome;
        }
        let mut commands = Vec::new();
        for (index, opponent) in opponents.iter_mut().enumerate() {
            let faction = faction(index);
            let orders = opponent.turn(&View::build(world, &state, faction));
            commands.extend(orders.into_iter().map(|order| Command { faction, order }));
        }
        for r in &engine.step(&mut state, &commands).rejections {
            let Command { faction, order } = &commands[r.index];
            opponents[faction.index()].refused(order.clone());
        }
    };
    let held = |side: usize, of: &dyn Fn(&sim::ProvinceState) -> i64| -> i64 {
        let owner = Some(faction(side ^ seat));
        let held = state.provinces.iter().filter(|p| p.controller == owner);
        held.map(of).sum()
    };
    Played {
        timed_out: world.time_limit == Some(state.tick),
        won: match outcome.winner {
            None => 0,
            Some(f) if f == faction(seat) => 1,
            Some(_) => -1,
        },
        score: [0, 1].map(|side| outcome.output[side ^ seat] / PRODUCT),
        levels: [0, 1].map(|side| held(side, &|p| i64::from(p.factory))),
        land: [0, 1].map(|side| held(side, &|_| 1)),
    }
}

/// 시드마다 자리를 바꿔 두 판씩, 여러 스레드에서 돌린다. 시드와 자리의 순서로 돌려준다.
fn matches(world: &World, policies: [Policy; 2], seeds: usize) -> Vec<Played> {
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
                    let (seed, seat) = if policies[0] == policies[1] {
                        (k, 0)
                    } else {
                        (k / 2, k % 2)
                    };
                    let one = play(world, policies, seat, u64::try_from(seed + 1).unwrap());
                    played.lock().unwrap().push((k, one));
                }
            });
        }
    });
    let mut played = played.into_inner().unwrap();
    played.sort_by_key(|(k, _)| *k);
    played.into_iter().map(|(_, one)| one).collect()
}

fn main() {
    let mut args = std::env::args().skip(1);
    let seeds = args.next().and_then(|n| n.parse().ok()).unwrap_or(20);
    let dir = args.next().unwrap_or_else(|| "data".into());
    let world = data::load(Path::new(&dir), "duel").unwrap();
    for (name, policies) in [
        ("공격 대 공격", [Policy::Attack, Policy::Attack]),
        ("방어 대 방어", [Policy::Defend, Policy::Defend]),
        ("공격 대 방어", [Policy::Attack, Policy::Defend]),
    ] {
        let all = matches(&world, policies, seeds);
        let count = |f: &dyn Fn(&Played) -> bool| all.iter().filter(|p| f(p)).count();
        println!(
            "{name}: {}판, 첫째가 {}승 {}패 {}무 (시간으로 끝난 판 {})",
            all.len(),
            count(&|p| p.won > 0),
            count(&|p| p.won < 0),
            count(&|p| p.won == 0),
            count(&|p| p.timed_out),
        );
        let more_factories = |p: &Played| (p.levels[0] - p.levels[1]).signum();
        println!(
            "  공장의 레벨이 많은 쪽이 이기지 않은 판 {} · 어느 한쪽이 0점인 판 {}",
            count(&|p| i64::from(p.won) != more_factories(p)),
            count(&|p| p.score.contains(&0)),
        );
        for p in &all {
            let ([a, b], [la, lb], [ga, gb]) = (p.score, p.levels, p.land);
            println!("    점수 {a} 대 {b} · 레벨 {la} 대 {lb} · 땅 {ga} 대 {gb}");
        }
    }
}
