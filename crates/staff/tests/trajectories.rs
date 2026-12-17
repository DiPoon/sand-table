//! 서버가 작전을 돌리던 때의 판 몇 개를 기록한 것(`testdata/reference/staff/*.txt`)을 참모가 그대로
//! 다시 낸다.
//!
//! `equivalence.rs`는 서버의 작전 계산과 나란히 돌려야 해서 그 계산과 함께 없어진다. 이 기록은 그
//! 뒤에도 남아, 옮긴 계산이 지우기 전과 같은지 지킨다. 기록에는 계획을 고치는 명령과, 틱마다 몸의
//! 상태와 참모들이 낸 명령을 저마다 값 하나로 줄인 것이 있다. 앞의 값은 서버의 작전이 낸 판의 것이다.
//!
//! 한 줄에 한 항목이고 칸은 공백으로 나뉜다. 명령은 와이어 메시지의 바이트를 16진수로 쓴 것이다.
//!
//! ```text
//! match <세계> <시드> <틱 수>
//! o <틱> <진영> <StaffOrder>          그 틱이 시작하기 전에 계획을 고친다
//! w <틱> <진영> <Command>             참모를 거치지 않는 명령(생산, 건설)
//! t <틱> <값> <값>                    그 틱이 끝난 뒤의 몸의 상태, 그 틱 앞에 참모들이 낸 명령
//! ```

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

mod common;

use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;

use common::script::{Mood, Script};
use common::{Pair, Tracking, comparable, map_of, worlds};
use prost::Message;
use proto::convert::{order_from_message, order_message};
use proto::{pb, staff as wire};
use sha2::{Digest, Sha256};
use sim::{Command, Encoder, Engine, FactionId, State, World};
use staff::Staff;
use view::View;

/// 없는 기록을 만드는 명령(열 개를 모두 다시 쓴다). `make reference`는 있는 기록의 값만 다시 쓴다.
const RECORD: &str = "cargo test -p staff --test trajectories record_ -- --ignored";

/// (파일 이름이자 세계, 각본의 방식, 시드, 틱 수).
const MATCHES: [(&str, Mood, u64, u64); 10] = [
    ("duel", Mood::Field, 3, 700),
    ("duel", Mood::Everything, 1, 500),
    ("generated", Mood::Mainland, 2, 500),
    ("generated", Mood::Sectors, 4, 500),
    ("random", Mood::Everything, 7, 400),
    ("random", Mood::Everything, 21, 400),
    ("random", Mood::Field, 8, 400),
    ("random", Mood::Field, 33, 400),
    ("random", Mood::Mainland, 12, 400),
    ("random", Mood::Sectors, 5, 400),
];

fn dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/reference/staff")
}

fn file(name: &str, mood: Mood, seed: u64) -> String {
    format!("{name}-{}-{seed}.txt", format!("{mood:?}").to_lowercase())
}

fn world(name: &str, seed: u64) -> World {
    comparable(match name {
        "random" => worlds::random(seed),
        _ => worlds::scenario(name),
    })
}

/// 작전의 표현과 관계없는 몸의 상태를 값 하나로 줄인다. 상태의 인코딩이 바뀌어도 그대로다.
/// 진행도는 넣지 않는다: 자리를 잃은 사단을 참모는 다음 틱 앞에서 세운다.
fn digest(state: &State) -> String {
    let mut text = String::new();
    for p in &state.provinces {
        let owner = p.controller.map_or(0, FactionId::get);
        let (battle, stock) = (u8::from(p.in_battle), p.stock);
        write!(text, "{owner} {battle} {} {} {stock};", p.factory, p.hub).unwrap();
    }
    for d in &state.divisions {
        let entered = d.entry.map(|e| (e.from.0, e.tick));
        let (id, unit, at) = (d.id.0, d.unit_type.0, d.location.0);
        let (strength, org, retreating) = (d.strength, d.org, d.retreating);
        let army = d.army.map(|a| a.0);
        write!(
            text,
            "{id} {unit} {at} {strength} {org} {retreating} {:?} {entered:?} {army:?};",
            d.role
        )
        .unwrap();
    }
    for f in &state.factions {
        write!(text, "{} {};", f.gathered, f.lost).unwrap();
    }
    short_hash(text.as_bytes())
}

fn short_hash(bytes: &[u8]) -> String {
    Sha256::digest(bytes)[..6].iter().map(hex).collect()
}

/// 참모들이 한 틱에 낸 명령. 진영 번호 순이다.
fn digest_of(commands: &[Command]) -> String {
    let mut encoder = Encoder::new();
    for command in commands {
        command.encode(&mut encoder);
    }
    short_hash(&encoder.into_bytes())
}

fn hex(byte: &u8) -> String {
    format!("{byte:02x}")
}

fn bytes(hex: &str) -> Vec<u8> {
    let digits = hex.as_bytes().chunks(2);
    digits
        .map(|two| u8::from_str_radix(std::str::from_utf8(two).unwrap(), 16).unwrap())
        .collect()
}

/// 각본대로 두 판을 나란히 돌리며 서버의 판을 적는다.
fn record(name: &str, mood: Mood, seed: u64, ticks: u64) -> String {
    let mut pair = Pair::new(world(name, seed), seed, Tracking::EndOfTick);
    let map = map_of(&pair.world);
    let mut scripts: Vec<_> = (0..pair.staffs.len())
        .map(|f| Script::new(FactionId::from_index(f), seed, mood))
        .collect();
    let mut text = format!("match {name} {seed} {ticks}\n");
    while pair.state.tick < ticks && !pair.is_over() {
        let tick = pair.state.tick + 1;
        let (orders, works) = common::play(&mut pair, &map, &mut scripts);
        for (faction, order) in &orders {
            let message = wire::staff_order_message(order).encode_to_vec();
            let message: String = message.iter().map(hex).collect();
            writeln!(text, "o {tick} {} {message}", faction.get()).unwrap();
        }
        for Command { faction, order } in &works {
            let message = pb::Command {
                client_seq: 0,
                cmd: Some(order_message(order)),
            };
            let message: String = message.encode_to_vec().iter().map(hex).collect();
            writeln!(text, "w {tick} {} {message}", faction.get()).unwrap();
        }
        pair.step(&orders, &works).unwrap();
        let given = digest_of(&pair.given);
        writeln!(text, "t {tick} {} {given}", digest(&pair.server_state)).unwrap();
    }
    text
}

/// 기록한 명령을 참모에게 주고 판을 다시 돌린다. 틱마다의 값만 새로 적은 기록을 돌려준다.
fn replay(file: &str, text: &str) -> String {
    let mut out = String::new();
    let mut lines = text.lines();
    let head = lines.next().unwrap();
    writeln!(out, "{head}").unwrap();
    let head: Vec<_> = head.split(' ').collect();
    let ["match", name, seed, _] = head[..] else {
        panic!("{file}: {head:?}")
    };
    let seed = seed.parse().unwrap();
    let world = world(name, seed);
    let map = map_of(&world);
    let mut engine = Engine::new(world.clone());
    let mut state = engine.initial_state(seed);
    let factions: Vec<_> = (0..world.factions.len())
        .map(FactionId::from_index)
        .collect();
    let mut staffs: Vec<_> = factions
        .iter()
        .map(|&f| Staff::new(map.clone(), f))
        .collect();
    let look = |state: &State, staffs: &mut [Staff]| {
        for (staff, &faction) in staffs.iter_mut().zip(&factions) {
            staff.observe(&View::build(&world, state, faction));
        }
    };
    look(&state, &mut staffs);
    let mut commands = Vec::new();
    for line in lines {
        let parts: Vec<_> = line.split(' ').collect();
        let faction = |id: &str| FactionId::new(id.parse().unwrap()).unwrap();
        match parts[..] {
            ["o", _, id, message] => {
                let message = pb::StaffOrder::decode(&bytes(message)[..]).unwrap();
                let order = wire::order_from_message(&message).unwrap();
                // 각본은 받을 수 없는 명령도 낸다. 그때는 계획이 그대로다.
                let _ = staffs[faction(id).index()].order(&order);
            }
            ["w", _, id, message] => {
                let message = pb::Command::decode(&bytes(message)[..]).unwrap();
                commands.push(Command {
                    faction: faction(id),
                    order: order_from_message(&message).unwrap(),
                });
            }
            ["t", tick, ..] => {
                let mut given = Vec::new();
                for (staff, &faction) in staffs.iter_mut().zip(&factions) {
                    let orders = staff.commands().into_iter();
                    given.extend(orders.map(|order| Command { faction, order }));
                }
                let ordered = digest_of(&given);
                commands.extend(given);
                engine.step(&mut state, &commands);
                commands.clear();
                look(&state, &mut staffs);
                writeln!(out, "t {tick} {} {ordered}", digest(&state)).unwrap();
                if state.is_over(&world) {
                    break;
                }
                continue;
            }
            _ => panic!("{file}: {line}"),
        }
        writeln!(out, "{line}").unwrap();
    }
    out
}

fn read(file: &str) -> String {
    let text = fs::read_to_string(dir().join(file));
    text.unwrap_or_else(|e| panic!("{file}: {e}. Record it with: {RECORD}"))
}

#[test]
fn the_staff_plays_the_recorded_matches_again() {
    std::thread::scope(|scope| {
        for (name, mood, seed, _) in MATCHES {
            scope.spawn(move || {
                let file = file(name, mood, seed);
                let text = read(&file);
                let now = replay(&file, &text);
                let different = text.lines().zip(now.lines()).find(|(a, b)| a != b);
                assert_eq!(different, None, "{file}");
                assert_eq!(text, now, "{file}");
            });
        }
    });
    assert_eq!(fs::read_dir(dir()).unwrap().count(), MATCHES.len());
}

/// 틱마다의 값을 참모의 판에서 다시 쓴다. 명령은 그대로 두되, 판이 전보다 일찍 끝나면 그 뒤는 잘린다. 전투나 경제의 규칙을 일부러 바꾸는
/// 날에만 `make reference`로 부른다. 참모만 고쳤을 때는 부르지 않는다: 그때 달라지는 것이 이 기록이
/// 잡으려는 것이다.
#[test]
#[ignore = "writes testdata/reference/staff: run it with `make reference`"]
fn write_reference_staff() {
    for (name, mood, seed, _) in MATCHES {
        let file = file(name, mood, seed);
        fs::write(dir().join(&file), replay(&file, &read(&file))).unwrap();
    }
}

/// 서버의 작전이 낸 판을 처음 기록한다. 서버의 계산을 지울 때 함께 지운다.
#[test]
#[ignore = "records the matches of the server's operations again"]
fn record_the_matches_of_the_server() {
    fs::create_dir_all(dir()).unwrap();
    for (name, mood, seed, ticks) in MATCHES {
        let text = record(name, mood, seed, ticks);
        fs::write(dir().join(file(name, mood, seed)), text).unwrap();
    }
}
