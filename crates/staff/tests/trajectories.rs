//! 서버가 작전을 돌리던 때의 판 몇 개를 기록한 것(`testdata/reference/staff/*.txt`)을 참모가 그대로
//! 다시 낸다.
//!
//! 버전 10에서 서버의 작전 계산을 지우기 전에 기록했다. 옮긴 계산이 지우기 전과 같은지는 이제 이것이
//! 지킨다. 기록에는 계획을 고치는 명령과, 틱마다 몸의 상태와 참모들이 낸 명령을 저마다 값 하나로 줄인
//! 것이 있다. 앞의 값은 서버의 작전이 낸 판의 것이다.
//!
//! 기록한 뒤에 바뀐 표현은 기록을 고치지 않고 여기서 옛 모양으로 되돌려 견준다([`Old`]). 성향을 고르던 명령
//! ([`OldStance`])은 그 성향의 군단장을 앉힌 것으로 읽는다. 성향이 같으면 참모가 낸 명령도 같아야 한다.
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

use common::script::Mood;
use common::worlds;
use prost::Message;
use proto::convert::order_from_message;
use proto::{pb, staff as wire};
use sha2::{Digest, Sha256};
use sim::testkit::{plain_commander, plain_commanders};
use sim::{
    ArmyId, Command, CorpsRef, Encoder, Engine, FactionId, Membership, Order, Stance, State, World,
};
use staff::{Map, Staff};
use view::View;

/// (파일 이름이자 세계, 각본의 방식, 시드).
const MATCHES: [(&str, Mood, u64); 10] = [
    ("duel", Mood::Field, 3),
    ("duel", Mood::Everything, 1),
    ("generated", Mood::Mainland, 2),
    ("generated", Mood::Sectors, 4),
    ("random", Mood::Everything, 7),
    ("random", Mood::Everything, 21),
    ("random", Mood::Field, 8),
    ("random", Mood::Field, 33),
    ("random", Mood::Mainland, 12),
    ("random", Mood::Sectors, 5),
];

fn dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/reference/staff")
}

fn file(name: &str, mood: Mood, seed: u64) -> String {
    format!("{name}-{}-{seed}.txt", format!("{mood:?}").to_lowercase())
}

fn world(name: &str, seed: u64) -> World {
    match name {
        "random" => worlds::random(seed),
        _ => worlds::scenario(name),
    }
}

/// 작전의 표현과 관계없는 몸의 상태를 값 하나로 줄인다. 상태의 인코딩이 바뀌어도 그대로다.
/// 진행도는 넣지 않는다: 자리를 잃은 사단을 참모는 다음 틱 앞에서 세운다.
fn digest(state: &State, old: &Old) -> String {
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
        let army = d.army.map(|a| old.army(a).0);
        write!(
            text,
            "{id} {unit} {at} {strength} {org} {retreating} {:?} {entered:?} {army:?};",
            d.role
        )
        .unwrap();
    }
    for f in &state.factions {
        write!(text, "{} {};", f.made, f.lost).unwrap();
    }
    short_hash(text.as_bytes())
}

fn short_hash(bytes: &[u8]) -> String {
    Sha256::digest(bytes)[..6].iter().map(hex).collect()
}

/// 기록할 때와 달라진 두 표현. 뜻은 같다.
///
/// - 서버가 야전군에도 번호를 붙이던 때라, 판 중에 만든 군단의 번호가 한 자리씩 걸러 있었다.
/// - 걸음을 처음부터 걷게 할 때 세운 다음에 길을 주었다. 지금은 이동 하나에 표시한다.
struct Old {
    given: usize,
    factions: usize,
}

impl Old {
    fn of(world: &World) -> Self {
        Self {
            given: world.armies.len(),
            factions: world.factions.len(),
        }
    }

    /// 지금의 군단 번호를 옛 번호로.
    fn army(&self, id: ArmyId) -> ArmyId {
        let Some(slot) = id.index().unwrap().checked_sub(self.given) else {
            return id;
        };
        let nth = slot / self.factions;
        ArmyId::from_index(self.given + slot + (nth + 1) * self.factions)
    }

    /// 옛 군단 번호를 지금의 번호로. 야전군의 번호는 그때도 참모의 것이었다.
    fn army_now(&self, id: ArmyId) -> ArmyId {
        let corps =
            (0..self.given + staff::Army::MAX_CORPS * self.factions).map(ArmyId::from_index);
        corps
            .into_iter()
            .find(|&now| self.army(now) == id)
            .unwrap_or(id)
    }

    /// 그 군단을 명령이 가리키는 법. 만든 틱을 함께 적지 않던 때의 기록이라, 명령을 낸 때 그 번호인 군단으로 읽는다.
    fn corps_now(&self, id: ArmyId, state: &State) -> CorpsRef {
        let id = self.army_now(id);
        id.since(state.army(id).map_or(0, |a| a.founded))
    }

    /// 참모들이 한 틱에 낸 명령을 옛 모양으로 쓴 값. 진영 번호 순이다.
    fn digest(&self, commands: &[Command]) -> String {
        let mut e = Encoder::new();
        for Command { faction, order } in commands {
            match order {
                Order::March {
                    division,
                    path,
                    afresh,
                } => {
                    if *afresh {
                        e.u8(faction.get());
                        e.u8(25);
                        e.u32(division.0);
                    }
                    e.u8(faction.get());
                    e.u8(24);
                    e.u32(division.0);
                    e.write_len(path.len());
                    path.iter().for_each(|p| e.u32(p.0));
                }
                Order::Halt { division } => {
                    e.u8(faction.get());
                    e.u8(25);
                    e.u32(division.0);
                }
                Order::Assign { divisions, to } => {
                    e.u8(faction.get());
                    e.u8(13);
                    e.write_len(divisions.len());
                    divisions.iter().for_each(|d| e.u32(d.0));
                    let (kind, army) = match to {
                        Membership::Independent => (0, 0),
                        Membership::Corps(army) => (1, self.army(army.id).0),
                        Membership::New => (2, 0),
                    };
                    e.u8(kind);
                    e.u32(army);
                }
                // 보급은 이 기록을 쓴 뒤에 들어왔다. 작전이 낸 것만 견준다. 보급이 한 일은 몸의 상태에 있다.
                Order::Send { .. } | Order::CancelSends { .. } => {}
                _ => panic!("the staff never gives {order:?}"),
            }
        }
        short_hash(&e.into_bytes())
    }

    /// 기록된 계획의 명령에 적힌 군단 번호를 지금의 것으로 바꾼다.
    fn plan(&self, mut order: staff::Order, state: &State) -> staff::Order {
        use staff::Order as O;
        let now = |army: &mut ArmyId| *army = self.army_now(*army);
        match &mut order {
            O::Move { .. }
            | O::MoveNext { .. }
            | O::Recall { .. }
            | O::AssignShips { .. }
            | O::MoveFleet { .. }
            | O::MoveFleetNext { .. }
            | O::RecallFleet { .. }
            | O::WatchFleet { .. }
            | O::Chase { .. }
            | O::Escort { .. }
            | O::SetProduction(_)
            | O::TakeWorks { .. }
            | O::Rally { .. }
            | O::ForbidWaters { .. }
            | O::Dropped(_)
            | O::Cancelled { .. } => {}
            O::Assign { to, .. } => {
                if let Membership::Corps(army) = to {
                    *army = self.corps_now(army.id, state);
                }
            }
            O::DissolveCorps { army } => *army = self.corps_now(army.id, state),
            O::AttachCorps { army, field: other }
            | O::AssignSector {
                army, corps: other, ..
            } => {
                now(army);
                other.iter_mut().for_each(now);
            }
            O::Queue { army, .. }
            | O::Replace { army, .. }
            | O::Start { army }
            | O::Stop { army }
            | O::Cancel { army }
            | O::MoveArmy { army, .. }
            | O::MoveArmyNext { army, .. }
            | O::CreateField { army }
            | O::DisbandField { army }
            | O::Favor { army, .. }
            | O::Receive { army, .. } => now(army),
        }
        order
    }

    /// 기록된, 참모를 거치지 않는 명령에 적힌 군단 번호를 지금의 것으로 바꾼다.
    fn work(&self, mut order: Order, state: &State) -> Order {
        if let Order::Raise {
            army: Some(army), ..
        } = &mut order
        {
            *army = self.corps_now(army.id, state);
        }
        order
    }
}

/// 프로토콜 16까지, 계획을 고치는 명령 가운데 군단의 성향을 고르던 것.
#[derive(Clone, PartialEq, Message)]
struct OldOrder {
    #[prost(message, optional, tag = "13")]
    set_stance: Option<OldStance>,
}

#[derive(Clone, PartialEq, Message)]
struct OldStance {
    #[prost(uint32, tag = "1")]
    army_id: u32,
    /// 1 신중, 2 균형, 3 공격적.
    #[prost(uint32, tag = "2")]
    stance: u32,
}

/// 다음 틱 앞에서 고른 성향대로 군단장을 앉힌다. 참모가 그 틱의 명령을 받기 전에 뷰에서 보게 한다. 수치를 주지 않는 사람들이라
/// 싸움은 그대로다.
fn seat_for_next_tick(state: &mut State, old: &Old, lines: &[&str]) {
    let next = lines.iter().take_while(|line| !line.starts_with("t "));
    for line in next.filter(|line| line.starts_with("o ")) {
        let message = line.rsplit(' ').next().unwrap();
        let order = OldOrder::decode(&bytes(message)[..]).unwrap();
        let Some(OldStance { army_id, stance }) = order.set_stance else {
            continue;
        };
        let stance = match stance {
            1 => Stance::Cautious,
            2 => Stance::Balanced,
            3 => Stance::Aggressive,
            _ => panic!("{line}"),
        };
        let index = old.army_now(ArmyId(army_id)).index().unwrap();
        // 야전군의 성향은 고를 수 없었다.
        if let Some(army) = state.armies.get_mut(index) {
            army.commander = Some(plain_commander(stance, index));
        }
    }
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

/// 바다를 모르는 참모의 지도. 바다를 건너지 못하던 때의 기록이다: 바다를 찍은 이동은 거부됐고 바다로 보급하지 않았다.
/// 바다를 쓰는 참모는 `navy.rs`가 본다.
fn land_only(world: &World) -> Map {
    let mut map = Map::of(world);
    for place in &mut map.provinces {
        place.sea = false;
        place.lanes.clear();
    }
    map
}

/// 기록한 명령을 참모에게 주고 판을 다시 돌린다. 틱마다의 값만 새로 적은 기록을 돌려준다.
fn replay(file: &str, text: &str) -> String {
    let mut out = String::new();
    let lines: Vec<_> = text.lines().collect();
    let (head, lines) = lines.split_first().unwrap();
    writeln!(out, "{head}").unwrap();
    let head: Vec<_> = head.split(' ').collect();
    let ["match", name, seed, _] = head[..] else {
        panic!("{file}: {head:?}")
    };
    let seed = seed.parse().unwrap();
    let mut world = world(name, seed);
    world.commanders = plain_commanders();
    let map = land_only(&world);
    let old = Old::of(&world);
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
    seat_for_next_tick(&mut state, &old, lines);
    look(&state, &mut staffs);
    let mut commands = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let parts: Vec<_> = line.split(' ').collect();
        let faction = |id: &str| FactionId::new(id.parse().unwrap()).unwrap();
        match parts[..] {
            ["o", _, id, message] => {
                let message = bytes(message);
                let chose = OldOrder::decode(&message[..]).unwrap();
                if chose.set_stance.is_none() {
                    let message = pb::StaffOrder::decode(&message[..]).unwrap();
                    let order = wire::order_from_message(&message).unwrap();
                    // 각본은 받을 수 없는 명령도 낸다. 그때는 계획이 그대로다.
                    let _ = staffs[faction(id).index()].order(&old.plan(order, &state));
                }
            }
            ["w", _, id, message] => {
                let message = pb::Command::decode(&bytes(message)[..]).unwrap();
                commands.push(Command {
                    faction: faction(id),
                    order: old.work(order_from_message(&message).unwrap(), &state),
                });
            }
            ["t", tick, ..] => {
                let mut given = Vec::new();
                for (staff, &faction) in staffs.iter_mut().zip(&factions) {
                    let orders = staff.commands().into_iter();
                    given.extend(orders.map(|order| Command { faction, order }));
                }
                let ordered = old.digest(&given);
                commands.extend(given);
                engine.step(&mut state, &commands);
                commands.clear();
                seat_for_next_tick(&mut state, &old, &lines[index + 1..]);
                look(&state, &mut staffs);
                writeln!(out, "t {tick} {} {ordered}", digest(&state, &old)).unwrap();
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
    text.unwrap_or_else(|e| panic!("{file}: {e}"))
}

#[test]
fn the_staff_plays_the_recorded_matches_again() {
    std::thread::scope(|scope| {
        for (name, mood, seed) in MATCHES {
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
    for (name, mood, seed) in MATCHES {
        let file = file(name, mood, seed);
        fs::write(dir().join(&file), replay(&file, &read(&file))).unwrap();
    }
}
