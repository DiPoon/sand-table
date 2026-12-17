//! 지금 서버가 작전을 돌린 판과 참모가 돌린 판을 여러 판 견주고, 처음 달라진 곳을 모은다.
//!
//! `cargo run --release -p staff --example compare [세계] [방식] [시드 수] [틱 수] [첫 시드] [갱신]`
//! (레포의 루트에서)
//!
//! 세계는 `duel`, `generated`, `random`, 방식은 `mainland`, `field`, `sectors`, `everything`이고,
//! `all`이면 모두다. 갱신은 서버의 판이 작전의 대상을 고치는 때다: `end`(기본)는 참모처럼 틱의
//! 끝에, `each`는 지금 서버처럼 칸의 주인이 바뀔 때마다.

// 재는 도구다. 실패하면 그 자리에서 멈추는 것이 맞다.
#![allow(clippy::unwrap_used)]

#[path = "../tests/common/mod.rs"]
mod common;

use std::env::args;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use common::script::{Mood, Script};
use common::{Difference, Pair, Tracking, map_of, worlds};
use sim::{FactionId, World};

struct Played {
    ticks: u64,
    difference: Option<Difference>,
    most_commands: usize,
    commands: usize,
    rejected: usize,
    late: usize,
}

fn play(world: World, mood: Mood, seed: u64, ticks: u64, tracking: Tracking) -> Played {
    let mut pair = Pair::new(world, seed, tracking);
    let map = map_of(&pair.world);
    let mut scripts: Vec<_> = (0..pair.staffs.len())
        .map(|f| Script::new(FactionId::from_index(f), seed, mood))
        .collect();
    let mut difference = None;
    while pair.state.tick < ticks && !pair.is_over() {
        let (mut orders, mut works) = (Vec::new(), Vec::new());
        for (f, script) in scripts.iter_mut().enumerate() {
            if pair.state.factions[f].defeat.is_some() {
                continue;
            }
            let faction = FactionId::from_index(f);
            let given = script.orders(&pair.world, &map, &pair.views[f], &mut pair.staffs[f]);
            orders.extend(given.into_iter().map(|order| (faction, order)));
            works.extend(script.works(&pair.world, &pair.views[f]));
        }
        if let Err(found) = pair.step(&orders, &works) {
            difference = Some(found);
            break;
        }
    }
    Played {
        ticks: pair.state.tick,
        difference,
        most_commands: pair.most_commands,
        commands: pair.commands,
        rejected: pair.rejected,
        late: pair.late_ticks,
    }
}

fn main() {
    let args: Vec<String> = args().skip(1).collect();
    let arg = |n: usize, default: &str| args.get(n).cloned().unwrap_or(default.into());
    let (which, how) = (arg(0, "all"), arg(1, "all"));
    let seeds: u64 = arg(2, "20").parse().unwrap();
    let ticks: u64 = arg(3, "1200").parse().unwrap();
    let first: u64 = arg(4, "0").parse().unwrap();
    let tracking = match arg(5, "end").as_str() {
        "end" => Tracking::EndOfTick,
        _ => Tracking::EachCapture,
    };
    let moods = [
        ("mainland", Mood::Mainland),
        ("field", Mood::Field),
        ("sectors", Mood::Sectors),
        ("everything", Mood::Everything),
    ];
    for name in ["duel", "generated", "random"] {
        for (label, mood) in moods {
            if (which != "all" && which != name) || (how != "all" && how != label) {
                continue;
            }
            let next = AtomicU64::new(0);
            let played = Mutex::new(Vec::new());
            let threads = std::thread::available_parallelism().unwrap().get();
            std::thread::scope(|scope| {
                for _ in 0..threads {
                    scope.spawn(|| {
                        loop {
                            let seed = next.fetch_add(1, Ordering::Relaxed);
                            if seed >= seeds {
                                break;
                            }
                            let seed = first + seed;
                            let world = match name {
                                "random" => worlds::random(seed),
                                _ => worlds::scenario(name),
                            };
                            let game = play(world, mood, seed, ticks, tracking);
                            played.lock().unwrap().push((seed, game));
                        }
                    });
                }
            });
            let mut played = played.into_inner().unwrap();
            played.sort_by_key(|(seed, _)| *seed);
            let same = played
                .iter()
                .filter(|(_, g)| g.difference.is_none())
                .count();
            let most = played.iter().map(|(_, g)| g.most_commands).max().unwrap();
            let total: usize = played.iter().map(|(_, g)| g.commands).sum();
            let rejected: usize = played.iter().map(|(_, g)| g.rejected).sum();
            let late: usize = played.iter().map(|(_, g)| g.late).sum();
            let ran: u64 = played.iter().map(|(_, g)| g.ticks).sum();
            println!(
                "{name}/{label}: {same}/{seeds} the same, {ran} ticks, {total} commands \
                 (at most {most} in a tick), {rejected} rejected, {late} late"
            );
            for (seed, game) in &played {
                if let Some(Difference { tick, what }) = &game.difference {
                    let what: String = what.chars().take(900).collect();
                    println!("  seed {seed} tick {tick}: {what}");
                }
            }
        }
    }
}
