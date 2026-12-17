//! 참모가 틱마다 낸 명령과 계획을 값 하나로 줄여 찍는다. 참모를 빠르게 고친 날, 답이 그대로인지 본다.
//!
//! ```text
//! cargo run --release -p staff --example fingerprint > 전      # 고치기 전
//! cargo run --release -p staff --example fingerprint > 뒤      # 고친 뒤
//! diff 전 뒤                                                   # 아무것도 나오지 않아야 한다
//! ```
//!
//! 다른 판이 있으면 그 판만 틱마다 찍어 처음 갈린 틱을 찾는다: `… --example fingerprint <세계> <방식> <시드>`.
//!
//! 서버의 작전 계산은 쓰지 않는다. 그것을 지운 뒤에도 그대로 쓴다.

// 재는 도구다. 실패하면 그 자리에서 멈추는 것이 맞다.
#![allow(clippy::unwrap_used)]

#[path = "../tests/common/mod.rs"]
mod common;

use common::script::{Mood, Script};
use common::{comparable, map_of, worlds};
use prost::Message;
use proto::staff::{commands_message, plan_message};
use sha2::{Digest, Sha256};
use sim::{Command, Engine, FactionId};
use staff::Staff;
use view::View;

const MOODS: [(&str, Mood); 4] = [
    ("mainland", Mood::Mainland),
    ("field", Mood::Field),
    ("sectors", Mood::Sectors),
    ("everything", Mood::Everything),
];

/// (세계, 시드의 수, 틱 수).
const MATCHES: [(&str, u64, u64); 3] =
    [("duel", 4, 800), ("generated", 4, 800), ("random", 60, 500)];

/// 한 판. `trace`면 틱마다 찍는다.
fn play(name: &str, mood: Mood, seed: u64, ticks: u64, trace: bool) -> String {
    let world = comparable(match name {
        "random" => worlds::random(seed),
        _ => worlds::scenario(name),
    });
    let map = map_of(&world);
    let mut engine = Engine::new(world.clone());
    let mut state = engine.initial_state(seed);
    let mut players: Vec<_> = (0..world.factions.len())
        .map(FactionId::from_index)
        .map(|f| (f, Staff::new(map.clone(), f), Script::new(f, seed, mood)))
        .collect();
    let mut hash = Sha256::new();
    while state.tick < ticks && !state.is_over(&world) {
        let mut commands = Vec::new();
        for (faction, staff, script) in &mut players {
            if state.factions[faction.index()].defeat.is_some() {
                continue;
            }
            let faction = *faction;
            let view = View::build(&world, &state, faction);
            staff.observe(&view);
            for order in script.orders(&world, &map, &view, staff) {
                let refused = staff.order(&order).err();
                hash.update(format!("{refused:?}"));
            }
            let given = staff.commands();
            hash.update(commands_message(&given).encode_to_vec());
            // 화면에 나가는 계획만 본다. 참모가 안에서 쓰는 표시는 고쳐도 된다.
            hash.update(plan_message(staff).encode_to_vec());
            commands.extend(given.into_iter().map(|order| Command { faction, order }));
            commands.extend(script.works(&world, &view));
        }
        engine.step(&mut state, &commands);
        if trace {
            println!("{} {}", state.tick, short(&hash));
        }
    }
    short(&hash)
}

fn short(hash: &Sha256) -> String {
    let bytes = hash.clone().finalize();
    bytes[..8].iter().map(|b| format!("{b:02x}")).collect()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let [name, mood, seed] = &args[..] {
        let (_, mood) = MOODS.into_iter().find(|(label, _)| label == mood).unwrap();
        let (_, _, ticks) = MATCHES
            .into_iter()
            .find(|(world, ..)| world == name)
            .unwrap();
        play(name, mood, seed.parse().unwrap(), ticks, true);
        return;
    }
    for (name, seeds, ticks) in MATCHES {
        for (label, mood) in MOODS {
            let all: Vec<u64> = (0..seeds).collect();
            let line = |&seed: &u64| {
                let hash = play(name, mood, seed, ticks, false);
                format!("{name} {label} {seed} {hash}")
            };
            let lines: Vec<String> = std::thread::scope(|scope| {
                let parts: Vec<_> = all
                    .chunks(all.len().div_ceil(4))
                    .map(|part| scope.spawn(move || part.iter().map(line).collect::<Vec<_>>()))
                    .collect();
                let parts = parts.into_iter().map(|part| part.join().unwrap());
                parts.flatten().collect()
            });
            for line in lines {
                println!("{line}");
            }
        }
    }
}
