//! 참모가 이동과 정지만 내린 판이, 지금 서버가 작전을 돌린 판과 틱마다 같은가(견주는 방법은
//! `common/mod.rs`).
//!
//! 여기서는 판을 적게, 짧게 돌린다. 많이 돌리는 것은 `examples/compare.rs`다. 서버의 작전 계산을
//! 지우면 이 파일도 지우고, 그 뒤로는 `trajectories.rs`의 기록이 같은 일을 한다.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

mod common;

use common::script::{Mood, Script};
use common::{Pair, Tracking, map_of, worlds};
use sim::{FactionId, World};

const MOODS: [Mood; 4] = [Mood::Mainland, Mood::Field, Mood::Sectors, Mood::Everything];

/// 두 판을 나란히 돌린다. `reload`면 틱마다 참모의 기억을 저장했다가 되읽는다.
fn compare(world: World, mood: Mood, seed: u64, ticks: u64, reload: bool) -> Pair {
    let mut pair = Pair::new(world, seed, Tracking::EndOfTick);
    let map = map_of(&pair.world);
    let mut scripts: Vec<_> = (0..pair.staffs.len())
        .map(|f| Script::new(FactionId::from_index(f), seed, mood))
        .collect();
    while pair.state.tick < ticks && !pair.is_over() {
        let (orders, works) = common::play(&mut pair, &map, &mut scripts);
        if reload {
            pair.reload(&map);
        }
        if let Err(found) = pair.step(&orders, &works) {
            panic!("{mood:?}, seed {seed}: {found:?}");
        }
    }
    assert_eq!(pair.late_ticks, 0, "{mood:?}, seed {seed}");
    assert_eq!(pair.rejected, 0, "{mood:?}, seed {seed}");
    pair
}

#[test]
fn small_random_matches_are_the_same_every_tick() {
    let commands: usize = std::thread::scope(|scope| {
        let matches = MOODS.map(|mood| {
            scope.spawn(move || -> usize {
                let play = |seed| compare(worlds::random(seed), mood, seed, 250, false).commands;
                (0..12).map(play).sum()
            })
        });
        matches.into_iter().map(|m| m.join().unwrap()).sum()
    });
    assert!(commands > 2_000, "사단을 거의 움직이지 않았다: {commands}");
}

#[test]
fn matches_on_the_large_maps_are_the_same_every_tick() {
    std::thread::scope(|scope| {
        for (seed, mood) in (0..).zip(MOODS) {
            for name in ["duel", "generated"] {
                scope.spawn(move || compare(worlds::scenario(name), mood, seed, 160, false));
            }
        }
    });
}

/// 판의 어느 틱에 새로고침해도 하던 작전이 그대로 이어진다: 틱마다 참모를 바이트로 저장했다가
/// 되읽어도, 저장하지 않은 판(서버의 작전)과 같다.
#[test]
fn saving_and_loading_at_every_tick_changes_nothing() {
    std::thread::scope(|scope| {
        for mood in MOODS {
            scope.spawn(move || {
                for seed in 100..106 {
                    compare(worlds::random(seed), mood, seed, 200, true);
                }
            });
        }
    });
}
