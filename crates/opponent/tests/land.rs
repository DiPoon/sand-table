//! 바다가 없는 판에서 상대가 내는 명령은 해군이 들어오기 전과 같다.
//!
//! 해군(이슈 #86)을 넣기 전의 상대끼리 둔 판을 기록해 두고(`testdata/reference/opponent/*.txt`), 바닷길을 지운 같은 지도에서
//! 틱마다 같은 명령이 나오는지 본다. 바다를 다루는 코드가 땅의 판단을 건드리면 여기서 걸린다. 기록한 때의 상대는 군단장을 앉히지 않았으므로
//! (이슈 #121) 고를 사람도 지운다. 군단장이 없는 판에서는 그때와 같은 명령을 낸다.
//!
//! 땅의 판단이나 규칙, 지도를 일부러 바꾼 날에만 `make reference`로 다시 쓴다. 바다의 일을 고치다가 깨졌으면 덮지 않는다.
//!
//! 한 줄에 `<틱> <그때까지 낸 명령의 수> <그때까지 낸 명령을 모두 줄인 값>`이고 열 틱마다 적는다.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use opponent::{Opponent, Policy};
use sha2::{Digest, Sha256};
use sim::{Command, Engine, FactionId, World};
use view::View;

/// 시나리오와 시드.
const MATCHES: [(&str, u64); 2] = [("duel", 1), ("generated", 1)];
const TICKS: u64 = 600;

fn path(scenario: &str, seed: u64) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/reference/opponent");
    dir.join(format!("{scenario}-{seed}.txt"))
}

/// 바닷길과 군함과 군단장을 지운 세계.
fn dry(scenario: &str) -> World {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let mut world = data::load(&data, scenario).unwrap();
    for province in &mut world.provinces {
        province.lanes.clear();
    }
    world.commanders.clear();
    let types = &world.unit_types;
    (world.initial_divisions).retain(|d| !types[d.unit_type.index()].naval);
    world
}

/// 모든 나라를 치는 상대가 두는 판의 기록.
fn record(scenario: &str, seed: u64) -> String {
    let world = dry(scenario);
    let mut engine = Engine::new(world.clone());
    let mut state = engine.initial_state(seed);
    let nations: Vec<_> = (0..world.factions.len())
        .map(FactionId::from_index)
        .collect();
    let mut opponents: Vec<_> = nations
        .iter()
        .map(|&us| Opponent::of(&world, us, Policy::Attack))
        .collect();
    let (mut text, mut all, mut count) = (String::new(), Sha256::new(), 0);
    for tick in 1..=TICKS {
        let mut commands = Vec::new();
        for (&faction, opponent) in nations.iter().zip(&mut opponents) {
            if state.factions[faction.index()].defeat.is_none() {
                let orders = opponent.turn(&View::build(&world, &state, faction));
                commands.extend(orders.into_iter().map(|order| Command { faction, order }));
            }
        }
        count += commands.len();
        all.update(format!("{tick} {commands:?}"));
        engine.step(&mut state, &commands);
        if tick % 10 == 0 {
            write!(text, "{tick} {count} ").unwrap();
            for byte in &all.clone().finalize()[..6] {
                write!(text, "{byte:02x}").unwrap();
            }
            text.push('\n');
        }
    }
    text
}

#[test]
fn without_a_sea_the_opponents_do_what_they_did_before_the_navy() {
    for (scenario, seed) in MATCHES {
        let old = fs::read_to_string(path(scenario, seed)).unwrap();
        let new = record(scenario, seed);
        let differs = old.lines().zip(new.lines()).find(|(old, new)| old != new);
        assert_eq!(differs, None, "{scenario} {seed}");
        assert_eq!(old.lines().count(), new.lines().count());
    }
}

#[test]
#[ignore = "기준 자료를 다시 쓴다"]
fn write_reference_opponent() {
    for (scenario, seed) in MATCHES {
        fs::write(path(scenario, seed), record(scenario, seed)).unwrap();
    }
}
