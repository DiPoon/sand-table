//! 진짜 방에 접속해, 서버가 보낸 메시지의 바이트만으로 한 판을 둔다.
//!
//! 그때 주고받은 바이트를 `testdata/reference/staff-client/session.bin`에 남긴다. 브라우저에서 쓸 wasm이 같은
//! 바이트를 넣으면 같은 바이트를 내는지 `client/src/staff.test.ts`가 그 파일로 본다.
//!
//! 파일의 형식: 처음의 4바이트는 기록의 수(u32)이고, 기록마다 종류(u8), 결과(i32), 길이(u32), 바이트가
//! 이어진다. 수는 모두 리틀 엔디언이다. 종류는 아래의 [`Call`]이다. `Receive`, `Order`의
//! 바이트는 넣는 것이고 결과는 돌아올 값이다. `Commands`, `Plan`, `Keep`의 바이트는 나와야 하는
//! 것이다. `Open`은 새로고침이다: 새 인스턴스로 바꾼다.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use persist::{LOG_FILE, Record, read_log, verify_dir};
use prost::Message;
use proto::convert::{order_from_message, static_data};
use proto::{pb, staff as wire};
use server::crew::{Handed, SeatId};
use server::maps::Maps;
use server::outbox::{self, Queue};
use server::room::{ClientId, Event, Room, RoomConfig};
use server::shelf::Kept;
use server::wire::server_message;
use sim::testkit::reference::REGENERATE;
use sim::testkit::{add_army, add_division, flood, grid, warship, without_products};
use sim::{ArmyId, DivisionId, FactionId, Membership, ProvinceId, UnitTypeId, World};
use staff::{Army, CancelStage, Change, Line, Map, Order, ProductionList, Task};
use staff_client::{Error, Session};
use tokio::sync::oneshot;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Call {
    Open = 0,
    Receive = 1,
    Order = 2,
    Commands = 3,
    Plan = 4,
    Keep = 5,
}

/// 부른 것과 나온 것의 기록.
#[derive(Default)]
struct Tape {
    count: u32,
    bytes: Vec<u8>,
}

impl Tape {
    fn note(&mut self, call: Call, result: i32, bytes: &[u8]) {
        let kind = match call {
            Call::Open => 0,
            Call::Receive => 1,
            Call::Order => 2,
            Call::Commands => 3,
            Call::Plan => 4,
            Call::Keep => 5,
        };
        self.count += 1;
        self.bytes.push(kind);
        self.bytes.extend(result.to_le_bytes());
        let len = u32::try_from(bytes.len()).unwrap();
        self.bytes.extend(len.to_le_bytes());
        self.bytes.extend(bytes);
    }

    fn file(&self) -> Vec<u8> {
        [&self.count.to_le_bytes()[..], &self.bytes].concat()
    }
}

/// 플레이어가 낸 취소의 번호. 참모가 낸 명령의 번호와 겹치지 않는다.
const CANCEL: u32 = 1_000_000;

/// 방에 접속한 사람 하나.
struct Player {
    id: ClientId,
    queue: Queue,
    _dropped: oneshot::Receiver<server::message::ErrorMessage>,
    session: Session,
    tape: Tape,
    /// 서버가 거부한 명령의 수.
    refused: usize,
    /// 서버가 준 토큰.
    token: String,
    name: String,
    faction: String,
    /// 이 접속이 받은 `HandedOver`의 수.
    handed: u32,
}

impl Player {
    fn join(room: &mut Room, id: u64, faction: &str) -> Self {
        Self::enter(room, id, faction, false)
    }

    /// 접속한다. `beside`이면 그 나라에 앉은 사람과 함께 맡기를 청한다.
    fn enter(room: &mut Room, id: u64, faction: &str, beside: bool) -> Self {
        Self::enter_as(room, id, faction, faction, beside)
    }

    fn enter_as(room: &mut Room, id: u64, name: &str, faction: &str, beside: bool) -> Self {
        let (outbox, queue) = outbox::channel(64);
        let (dropped, _dropped) = oneshot::channel();
        room.handle(Event::Join {
            client: ClientId(id),
            name: name.into(),
            faction: faction.into(),
            token: String::new(),
            beside,
            scenario: None,
            versus: false,
            outbox,
            dropped,
        });
        room.settle();
        Self {
            id: ClientId(id),
            queue,
            _dropped,
            session: Session::new(),
            tape: Tape::default(),
            refused: 0,
            token: String::new(),
            name: name.into(),
            faction: faction.into(),
            handed: 0,
        }
    }

    /// 다시 접속한다. 기록은 이어 쓴다.
    fn rejoin(&mut self, room: &mut Room, id: u64, faction: &str) {
        room.handle(Event::Leave { client: self.id });
        let tape = std::mem::take(&mut self.tape);
        *self = Self::join(room, id, faction);
        self.tape = tape;
        self.tape.note(Call::Open, 0, &[]);
    }

    /// 끊겼다가 제 토큰으로 돌아온다. 누가 남아 있는 나라에서도 묻지 않고 앉는다.
    fn come_back(&mut self, room: &mut Room, id: u64) {
        room.handle(Event::Leave { client: self.id });
        let token = std::mem::take(&mut self.token);
        let (outbox, queue) = outbox::channel(64);
        let (dropped, _dropped) = oneshot::channel();
        room.handle(Event::Join {
            client: ClientId(id),
            name: self.name.clone(),
            faction: self.faction.as_str().into(),
            token,
            beside: false,
            scenario: None,
            versus: false,
            outbox,
            dropped,
        });
        room.settle();
        *self = Self {
            id: ClientId(id),
            queue,
            _dropped,
            session: Session::new(),
            tape: Tape::default(),
            refused: self.refused,
            token: String::new(),
            name: self.name.clone(),
            faction: self.faction.clone(),
            handed: 0,
        };
    }

    /// 다음에 온 메시지의 바이트. 판마다 새로 뽑는 이름은 기록이 늘 같게 고정한다.
    fn next_message(&mut self) -> Option<Vec<u8>> {
        let mut message = server_message(&self.queue.try_recv().ok()?);
        match &mut message.msg {
            Some(pb::server_message::Msg::Welcome(welcome)) => {
                self.token = std::mem::replace(&mut welcome.session_token, "token".into());
                welcome.match_key = "match".into();
            }
            Some(pb::server_message::Msg::CommandResult(result)) => {
                let rejected = i32::from(pb::CommandStatus::Rejected);
                self.refused += usize::from(result.status == rejected);
            }
            Some(pb::server_message::Msg::HandedOver(_)) => self.handed += 1,
            _ => {}
        }
        Some(message.encode_to_vec())
    }

    fn receive(&mut self, bytes: &[u8]) -> bool {
        let new_view = self.session.receive(bytes).unwrap();
        self.tape.note(Call::Receive, i32::from(new_view), bytes);
        new_view
    }

    /// 온 메시지를 차례대로 넣는다. 취소([`CANCEL`])의 답은 접속의 줄처럼 참모에게 알린다.
    fn hear(&mut self, tell: impl Fn(&mut Self, CancelStage)) {
        while let Some(bytes) = self.next_message() {
            self.receive(&bytes);
            let message = pb::ServerMessage::decode(&bytes[..]).unwrap();
            let Some(pb::server_message::Msg::CommandResult(result)) = message.msg else {
                continue;
            };
            if result.client_seq == CANCEL {
                let accepted = result.status == i32::from(pb::CommandStatus::Accepted);
                let stage = match accepted {
                    true => CancelStage::Accepted(result.apply_tick),
                    false => CancelStage::Refused,
                };
                tell(self, stage);
            }
        }
    }

    /// 온 메시지를 모두 넣고, 새 뷰가 있었는지 돌려준다.
    fn catch_up(&mut self) -> bool {
        let mut new_view = false;
        while let Some(bytes) = self.next_message() {
            new_view |= self.receive(&bytes);
        }
        new_view
    }

    fn order(&mut self, order: &Order) -> Result<(), pb::RejectReason> {
        let bytes = wire::staff_order_message(order).encode_to_vec();
        let result = self.session.order(&bytes);
        let code = result.map_or_else(i32::from, |()| 0);
        self.tape.note(Call::Order, code, &bytes);
        result
    }

    /// 달라진 계획을 방에 맡긴다.
    fn keep(&mut self, room: &mut Room) {
        let (change, plans) = self.session.keep();
        let code = match change {
            Change::Nothing => 0,
            Change::Ground => 1,
            Change::Decisions => 2,
        };
        self.tape.note(Call::Keep, code, &plans);
        if change != Change::Nothing {
            let plans = plans.into();
            room.handle(Event::Keep {
                client: self.id,
                kept: Kept { serial: 1, plans },
                slot: None,
            });
        }
        if let Some(number) = self.session.read_handed_over() {
            let client = self.id;
            room.handle(Event::ReadHandedOver { client, number });
        }
    }

    /// 계획을 맡기고, 참모가 낸 명령을 방에 보낸다.
    fn send(&mut self, room: &mut Room) {
        self.keep(room);
        let bytes = self.session.commands();
        self.tape.note(Call::Commands, 0, &bytes);
        let plan = self.session.plan();
        self.tape.note(Call::Plan, 0, &plan);
        let commands = pb::StaffCommands::decode(&bytes[..]).unwrap().commands;
        for (seq, command) in (1..).zip(commands) {
            let order = order_from_message(&command);
            assert!(order.is_some());
            room.handle(Event::Command {
                client: self.id,
                seq,
                order,
            });
        }
    }
}

fn open(world: World, dir: Option<PathBuf>) -> Room {
    Room::open(RoomConfig {
        maps: Maps::only(world, Vec::new()),
        ..config(dir)
    })
    .unwrap()
}

fn config(dir: Option<PathBuf>) -> RoomConfig {
    RoomConfig {
        fill: false,
        search: Duration::ZERO,
        id: "m".into(),
        maps: Maps::only(sim::testkit::grid(2, 1, 2, 0), Vec::new()),
        seed: 5,
        dir,
        hash_interval: 24,
        snapshot_interval: 720,
        speeds: vec![Duration::from_secs(3600)],
    }
}

fn p(id: u32) -> ProvinceId {
    ProvinceId(id)
}

/// 샘플 판의 각본. 진영 1은 야전군으로 오른쪽을 점령하고, 진영 2는 전선을 지키다가 섬멸로 나선다.
fn script(tick: u64, side: usize, map: &Map, room: &Room) -> Vec<Order> {
    let state = room.state();
    let control: Vec<_> = state.provinces.iter().map(|p| p.controller).collect();
    let faction = FactionId::from_index(side);
    let corps = ArmyId::from_index(side);
    let field = Army::field_id(0);
    let border = (0..control.len()).find_map(|at| {
        let roads = &map.provinces[at].roads;
        let hostile = |to: ProvinceId| {
            map.provinces[to.index()].passable && control[to.index()] != Some(faction)
        };
        let to = roads.iter().map(|road| road.to).find(|&to| hostile(to))?;
        (control[at] == Some(faction)).then_some((ProvinceId::from_index(at), to))
    });
    let Some((ours, hostile)) = border else {
        return Vec::new();
    };
    let queue = |army, order_id, task| Order::Queue {
        army,
        order_id,
        task,
    };
    let passable = |p: &ProvinceId| map.provinces[p.index()].passable;
    let east = (8..16).map(p).filter(passable).collect();
    match (side, tick) {
        (0, 1) => vec![
            Order::CreateField { army: corps },
            queue(field, 1, Task::Occupy(east)),
            Order::Start { army: field },
        ],
        (0, 30) => vec![Order::Move {
            division: DivisionId(4),
            destination: p(0),
        }],
        (0, 45) => vec![Order::Assign {
            divisions: vec![DivisionId(3)],
            to: Membership::New,
        }],
        // 자동 생산 목록을 켠다. 싸움이 재고를 다 쓰기 전이다.
        (0, 2) => {
            let mut list = ProductionList::standard(map);
            for (line, on) in &mut list.lines {
                *on |= *line != Line::Stock;
            }
            vec![Order::SetProduction(list)]
        }
        // 없는 조직에 내린 명령은 거부된다.
        (0, 46) => vec![Order::Stop { army: ArmyId(99) }],
        (0, 90) => vec![Order::MoveArmy {
            army: corps,
            destination: hostile,
        }],
        (1, 1) => vec![
            queue(corps, 1, Task::Front(ours)),
            Order::Start { army: corps },
        ],
        // 자리로 걷던 사단을 세웠다가 다시 보낸다.
        (1, 4) => vec![Order::Stop { army: corps }],
        (1, 8) => vec![Order::Start { army: corps }],
        (1, 40) => {
            let task = Task::Destroy(hostile);
            vec![
                Order::Cancel { army: corps },
                queue(corps, 2, task),
                Order::Start { army: corps },
            ]
        }
        _ => Vec::new(),
    }
}

const TICKS: u64 = 130;

/// 두 사람이 참모로 샘플 판을 둔다. 첫 사람은 도중에 새로고침한다.
fn play(dir: &Path) -> (Room, Player) {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let world = data::load(&data, "sample").unwrap();
    let map = Map::of(&world);
    let mut room = open(world.clone(), Some(dir.to_path_buf()));
    // 읽지 않은 상태는 뒤의 것으로 바뀌므로, 기록하는 사람은 그때그때 읽는다.
    let mut recorded = Player::join(&mut room, 1, "azure");
    recorded.tape.note(Call::Open, 0, &[]);
    assert!(recorded.catch_up(), "대기실의 뷰");
    let other = Player::join(&mut room, 2, "crimson");
    recorded.catch_up();
    let mut players = [recorded, other];
    room.handle(Event::Start {
        client: ClientId(1),
    });
    room.settle();
    for tick in 1..=TICKS {
        if tick == 70 {
            let player = &mut players[0];
            player.catch_up();
            player.keep(&mut room);
            player.rejoin(&mut room, 3, "azure");
        }
        for (side, player) in players.iter_mut().enumerate() {
            let new_view = player.catch_up();
            // 기록하는 사람의 첫 뷰는 대기실에서 읽었다.
            let read = tick == 1 && side == 0;
            assert!(new_view || read, "tick {tick}: 새 뷰가 온다");
            for order in script(tick, side, &map, &room) {
                let result = player.order(&order);
                assert_eq!(result.is_err(), side == 0 && tick == 46, "{order:?}");
            }
            player.send(&mut room);
        }
        room.tick().unwrap();
        room.settle();
    }
    for player in &mut players {
        player.catch_up();
        assert_eq!(player.refused, 0);
    }
    let [recorded, _] = players;
    (room, recorded)
}

/// 서버로는 기본 명령만 가고, 참모 없이 명령 로그만으로 판이 똑같이 다시 흐른다.
#[test]
fn a_match_led_over_the_wire_leaves_only_basic_orders_in_the_log() {
    let dir = tempfile::tempdir().unwrap();
    let (mut room, _) = play(dir.path());
    let worn = |d: &&sim::Division| d.strength < 6000;
    assert!(room.state().divisions.iter().any(|d| worn(&d)), "싸웠다");
    let last = room.state().hash();
    room.shutdown().unwrap();

    let log = read_log(&dir.path().join(LOG_FILE)).unwrap();
    let mut kinds = [0; 5];
    for record in log.records {
        let Record::Commands { commands, .. } = record else {
            continue;
        };
        for command in commands {
            match command.order {
                sim::Order::March { .. } => kinds[0] += 1,
                sim::Order::Halt { .. } => kinds[1] += 1,
                sim::Order::Assign { .. } => kinds[2] += 1,
                order if order.plans_works() => kinds[3] += 1,
                order if order.ships() => kinds[4] += 1,
                other => panic!("not a basic order: {other:?}"),
            }
        }
    }
    assert!(kinds[0] > 10 && kinds[1] > 0, "{kinds:?}");
    assert_eq!(kinds[2], 1);
    assert!(kinds[3] > 1, "the list ordered something: {kinds:?}");
    assert!(kinds[4] > 5, "and supply went out: {kinds:?}");
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let world = data::load(&data, "sample").unwrap();
    let replayed = verify_dir(world, dir.path()).unwrap();
    assert_eq!(replayed.final_hash, last);
}

/// 취소와 다시 접속하기 사이에 일어나는 일.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Then {
    /// 플레이어가 취소를 누른다. 줄이 참모에게 알리고 서버에 보낸다.
    Cancel,
    /// 누르고 보냈지만 서버에 닿지 않는다.
    Lose,
    /// 보낸 것이 서버에 닿는다.
    Arrive,
    /// 서버의 답과 뷰가 화면에 닿는다.
    Hear,
    /// 서버가 한 틱 나아간다.
    Tick,
    /// 달라진 계획이 서버에 닿는다.
    Save,
    /// 끊겼다가 다시 들어온다. 마지막으로 닿은 계획에서 이어 간다.
    Reload,
}

/// 사단 하나가 다 되기 한 틱 전에서 시작해, `then`의 차례대로 하고, 두 틱을 더 둔다. 목록이 취소한 것으로 아는 수를 돌려준다.
fn after(then: &[Then]) -> u32 {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let mut world = data::load(&data, "sample").unwrap();
    for unit in &mut world.unit_types {
        (unit.raise_cost, unit.raise_pace) = (40 * sim::PRODUCT, 10 * sim::PRODUCT); // 네 틱이면 된다
    }
    let mut room = open(world.clone(), None);
    let mut player = Player::join(&mut room, 1, "azure");
    room.handle(Event::Start { client: player.id });
    room.settle();
    player.catch_up();
    let mut list = ProductionList::standard(&Map::of(&world));
    let raise = |line: &mut (Line, bool)| line.1 |= line.0 == Line::Raise;
    list.lines.iter_mut().for_each(raise);
    list.works = 1;
    player.order(&Order::SetProduction(list)).unwrap();
    let last = |w: &sim::Work| match w.job {
        sim::Job::Raise { progress, .. } => progress == 30 * sim::PRODUCT,
        _ => false,
    };
    let work = loop {
        player.send(&mut room);
        room.tick().unwrap();
        player.catch_up();
        assert!(room.state().tick < 100);
        if let Some(work) = room.state().factions[0].works.iter().find(|w| last(w)) {
            break work.id;
        }
    };
    let works = vec![work];
    let cancel = || sim::Order::CancelWorks {
        works: works.clone(),
        by: None,
    };
    let tell = |player: &mut Player, stage| {
        let works = works.clone();
        player.order(&Order::Cancelled { works, stage }).unwrap();
    };
    player.keep(&mut room);
    for (step, &then) in (10..).zip(then) {
        match then {
            Then::Cancel | Then::Lose => tell(&mut player, CancelStage::Sent),
            Then::Arrive => room.handle(Event::Command {
                client: player.id,
                seq: CANCEL,
                order: Some(cancel()),
            }),
            Then::Hear => player.hear(|player, stage| tell(player, stage)),
            Then::Tick => {
                room.tick().unwrap();
            }
            Then::Save => player.keep(&mut room),
            Then::Reload => {
                player.rejoin(&mut room, step, "azure");
                player.catch_up();
            }
        }
    }
    for _ in 0..2 {
        player.hear(|player, stage| tell(player, stage));
        room.tick().unwrap();
    }
    player.hear(|player, stage| tell(player, stage));
    let plan = pb::StaffPlan::decode(&player.session.plan()[..]).unwrap();
    let standings = plan.production.unwrap().standings;
    standings.iter().map(|s| s.given_up).sum()
}

/// 새 판은 자동 생산 목록을 켠 채로 시작한다(`client/src/staff-desk.ts`의 `switchOn`): 첫 스냅샷을 받은 바로 다음,
/// 아직 대기실일 때 켠다. 판이 시작하면 플레이어가 아무것도 하지 않아도 짓고, 서버가 거부하는 것은 없다.
#[test]
fn a_list_switched_on_in_the_lobby_works_once_the_match_starts() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let world = data::load(&data, "duel").unwrap();
    let mut room = open(world.clone(), None);
    let faction = world.factions[0].key.clone();
    let mut player = Player::join(&mut room, 1, &faction);
    assert!(player.catch_up(), "대기실의 뷰");
    let list = |player: &mut Player| {
        let plan = pb::StaffPlan::decode(&player.session.plan()[..]).unwrap();
        plan.production.unwrap().list.unwrap()
    };
    let mut on = list(&mut player);
    assert!(on.lines.iter().any(|line| !line.on));
    for line in &mut on.lines {
        line.on = true;
    }
    let order = pb::staff_order::Order::SetProduction(pb::SetProduction {
        list: Some(on.clone()),
    });
    let order = pb::StaffOrder { order: Some(order) };
    player.session.order(&order.encode_to_vec()).unwrap();
    player.send(&mut room);

    room.handle(Event::Start { client: player.id });
    while room.state().factions[0].works.is_empty() {
        assert!(room.state().tick < 100, "아무것도 짓지 않는다");
        player.catch_up();
        player.send(&mut room);
        room.tick().unwrap();
    }
    player.catch_up();
    assert_eq!(player.refused, 0);
    assert_eq!(list(&mut player), on);
}

/// 호스트가 지도를 거듭 바꾸면 느린 사람은 `Snapshot` 없이 `Welcome`을 잇달아 받는다. 마지막 지도에서 참모가 일한다.
#[test]
fn a_welcome_may_follow_a_welcome() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let maps = ["north-africa", "duel"].map(|name| {
        let world = data::load(&data, name).unwrap();
        server::maps::Map::new(world, Vec::new())
    });
    let mut room = Room::open(RoomConfig {
        maps: Maps::of(maps.into(), None, None),
        ..config(None)
    })
    .unwrap();
    let mut player = Player::join(&mut room, 1, "france");
    for scenario in ["duel", "north-africa", "duel"] {
        // `Welcome`만 읽고 그 뒤의 것은 아직 받지 못했다.
        let welcome = player.next_message().unwrap();
        assert!(!player.receive(&welcome), "뷰가 아니다");
        room.handle(Event::SetScenario {
            client: player.id,
            scenario: scenario.into(),
        });
        room.change_map().unwrap();
        room.settle();
    }
    assert!(player.catch_up(), "마지막 지도의 뷰");
    let plan = pb::StaffPlan::decode(&player.session.plan()[..]).unwrap();
    let corps = &room.state().armies;
    assert!(!plan.armies.is_empty() && plan.armies.len() <= corps.len());
}

/// 취소를 내고, 답을 듣고, 그 틱이 지나고, 저장하고, 새로고침하는 것이 어떤 차례로 일어나도 취소한 사단은 취소한 것으로
/// 안다. 모르면 다 만든 것으로 보고 같은 사단을 또 만든다.
#[test]
fn a_cancel_is_known_in_whatever_order_things_happen() {
    use Then::{Arrive, Cancel, Hear, Reload, Save, Tick};
    let orders: [&[Then]; 13] = [
        &[Cancel, Arrive, Hear, Tick, Hear],
        &[Cancel, Arrive, Tick, Hear],
        // 답을 듣고 저장한 뒤, 적용되기 전과 된 뒤에 다시 들어온다. 뒤의 것이 리뷰의 장면이다.
        &[Cancel, Arrive, Hear, Save, Reload],
        &[Cancel, Arrive, Hear, Save, Tick, Reload],
        &[Cancel, Arrive, Hear, Save, Tick, Tick, Reload],
        &[Cancel, Arrive, Hear, Tick, Save, Reload],
        &[Cancel, Arrive, Hear, Tick, Hear, Save, Reload],
        // 답을 듣기 전에 저장했다.
        &[Cancel, Save, Arrive, Reload],
        &[Cancel, Save, Arrive, Tick, Reload],
        &[Cancel, Save, Arrive, Hear, Tick, Reload],
        &[Cancel, Save, Reload, Reload],
        // 끊기기 바로 전에야 닿았다.
        &[Cancel, Arrive, Save, Reload],
        &[Cancel, Arrive, Tick, Save, Reload],
    ];
    for then in orders {
        let known = after(then);
        let arrived = then.contains(&Arrive);
        assert_eq!(known, u32::from(arrived), "{then:?}");
    }
}

/// 같은 취소가 거듭 나가면 뒤의 것은 거부된다: 앞의 것이 접수되어 그 일은 이제 없다. 그 거부가 앞의 취소를 없던 것으로
/// 만들지 않는다.
#[test]
fn a_cancel_given_again_does_not_undo_the_first() {
    use Then::{Arrive, Cancel, Hear, Reload, Save, Tick};
    let orders: [&[Then]; 14] = [
        &[Cancel, Cancel, Arrive, Arrive, Hear, Tick, Hear],
        &[Cancel, Arrive, Cancel, Arrive, Hear, Tick, Hear],
        &[Cancel, Arrive, Hear, Cancel, Arrive, Hear, Tick, Hear],
        &[Cancel, Arrive, Hear, Cancel, Tick, Arrive, Hear],
        &[Cancel, Arrive, Hear, Cancel, Tick, Hear, Arrive, Hear],
        &[Cancel, Cancel, Arrive, Tick, Arrive, Hear],
        &[Cancel, Cancel, Arrive, Tick, Hear, Arrive, Hear],
        &[Cancel, Cancel, Cancel, Arrive, Arrive, Arrive, Hear, Tick],
        &[
            Cancel, Arrive, Hear, Cancel, Arrive, Hear, Save, Tick, Reload,
        ],
        &[Cancel, Arrive, Hear, Cancel, Save, Arrive, Tick, Reload],
        &[Cancel, Cancel, Arrive, Arrive, Save, Tick, Reload],
        &[Cancel, Save, Arrive, Reload, Cancel, Arrive, Hear, Tick],
        &[Cancel, Arrive, Save, Reload, Cancel, Arrive, Hear, Tick],
        &[Cancel, Arrive, Cancel, Arrive, Tick, Save, Reload],
    ];
    for then in orders {
        assert_eq!(after(then), 1, "{then:?}");
    }
    // 둘 다 다 된 뒤에 닿았으면 다 만든 것이다.
    for then in [
        &[Cancel, Cancel, Tick, Arrive, Arrive, Hear][..],
        &[Cancel, Cancel, Tick, Hear, Arrive, Hear, Arrive, Hear],
        &[Cancel, Tick, Hear, Cancel, Arrive, Arrive, Hear],
    ] {
        assert_eq!(after(then), 0, "{then:?}");
    }
}

/// 취소가 서버에 닿지 않았거나, 닿기 전에 이미 다 됐으면 다 만든 것이다. 목록은 하던 대로 이어 간다.
#[test]
fn a_division_that_was_done_before_the_cancel_came_is_done() {
    use Then::{Arrive, Cancel, Hear, Lose, Reload, Save, Tick};
    let orders: [&[Then]; 5] = [
        &[Tick, Hear],
        &[Save, Tick, Reload],
        &[Lose, Save, Reload, Tick],
        &[Cancel, Tick, Arrive, Hear],
        &[Cancel, Tick, Hear, Arrive, Hear],
    ];
    for then in orders {
        assert_eq!(after(then), 0, "{then:?}");
    }
}

/// 판이 멈춰 있는 같은 틱에, 명령 하나로 참모가 낸 것이 겪는 일.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sent {
    /// 누르지 않는다.
    Never,
    /// 참모가 받아 냈지만 서버에 닿기 전에 끊긴다.
    Lost,
    /// 서버가 접수했고 아직 적용하지 않았다.
    Accepted,
}

/// 격자의 왼쪽 반에 선 군단 둘(사단 셋씩)과, 거기에 접속한 사람. 다시 접속해도 판은 흐르지 않는다.
struct TwoCorps {
    room: Room,
    player: Player,
    corps: [ArmyId; 2],
    joined: u64,
}

impl TwoCorps {
    fn new() -> Self {
        let mut world = grid(12, 3, 2, 0);
        let corps = ["A", "B"].map(|name| add_army(&mut world, 0, name));
        for (index, at) in [0, 12, 24, 1, 13, 25].into_iter().enumerate() {
            add_division(&mut world, 0, at, Some(corps[index / 3]));
        }
        add_division(&mut world, 1, 11, None);
        let mut room = open(world, None);
        let mut player = Player::join(&mut room, 1, "f1");
        room.handle(Event::Start { client: player.id });
        room.settle();
        player.catch_up();
        let mut game = Self {
            room,
            player,
            corps,
            joined: 1,
        };
        game.tick();
        game
    }

    fn tick(&mut self) {
        self.player.send(&mut self.room);
        self.room.tick().unwrap();
        self.player.catch_up();
        assert_eq!(self.player.refused, 0);
    }

    /// 명령하고, 그것으로 참모가 낸 것이 이 일을 겪는다.
    fn regroup(&mut self, order: &Order, sent: Sent) {
        match sent {
            Sent::Never => {}
            Sent::Lost => {
                self.player.order(order).unwrap();
                self.player.session.commands();
            }
            Sent::Accepted => {
                self.player.order(order).unwrap();
                self.player.send(&mut self.room);
                self.player.catch_up();
                assert_eq!(self.player.refused, 0);
            }
        }
    }

    /// 끊겼다가 다시 들어온다. 지금의 계획은 서버에 닿았다.
    fn join_again(&mut self) {
        self.joined += 1;
        self.player.keep(&mut self.room);
        self.player.rejoin(&mut self.room, self.joined, "f1");
        assert!(self.player.catch_up());
    }

    fn division(&self, id: u32) -> &sim::Division {
        let mut all = self.room.state().divisions.iter();
        all.find(|d| d.id == DivisionId(id)).unwrap()
    }

    fn plan(&mut self) -> pb::StaffPlan {
        pb::StaffPlan::decode(&self.player.session.plan()[..]).unwrap()
    }
}

/// 다시 접속한 때에는 틱이 같아도 서버의 소속이 맞다. 닿지 않은 편입의 사단은 옛 군단에 있으므로, 새 군단에 준 명령을 받지
/// 않는다. 서버가 접수한 편입이면 옮긴 다음에 따른다.
#[test]
fn a_division_whose_transfer_never_arrived_does_not_follow_the_other_corps() {
    for sent in [Sent::Never, Sent::Lost, Sent::Accepted] {
        let mut game = TwoCorps::new();
        let [a, b] = game.corps;
        let transfer = Order::Assign {
            divisions: vec![DivisionId(1)],
            to: Membership::Corps(b.since(0)),
        };
        game.regroup(&transfer, sent);
        let tick = game.room.state().tick;
        game.join_again();
        assert_eq!(game.room.state().tick, tick);
        let rally = Order::MoveArmy {
            army: b,
            destination: p(16),
        };
        game.player.order(&rally).unwrap();
        game.tick();
        let moved = sent == Sent::Accepted;
        let corps = if moved { b } else { a };
        assert_eq!(game.division(1).army, Some(corps), "{sent:?}");
        let marches = |id| !game.division(id).path.is_empty();
        assert_eq!([1, 2, 4].map(marches), [moved, false, true], "{sent:?}");
    }
}

/// 닿지 않은 해체의 군단은 그대로 있고 명령을 받는다. 서버가 접수한 해체면 없는 군단이다.
#[test]
fn a_corps_whose_dissolution_never_arrived_still_takes_orders() {
    for sent in [Sent::Lost, Sent::Accepted] {
        let mut game = TwoCorps::new();
        let [_, b] = game.corps;
        game.regroup(&Order::DissolveCorps { army: b.since(0) }, sent);
        game.join_again();
        let there = sent == Sent::Lost;
        let shown = game.plan().armies.iter().any(|a| a.id == b.0);
        assert_eq!(shown, there, "{sent:?}");
        let rally = Order::MoveArmy {
            army: b,
            destination: p(16),
        };
        assert_eq!(game.player.order(&rally).is_ok(), there, "{sent:?}");
        game.tick();
        assert_eq!(game.division(4).army, there.then_some(b), "{sent:?}");
        let marches = !game.division(4).path.is_empty();
        assert_eq!(marches, there, "{sent:?}");
    }
}

/// 닿지 않은 새 군단은 만드는 중으로 세지 않는다. 서버가 접수한 것은 센다.
#[test]
fn a_corps_that_was_never_asked_for_takes_no_place() {
    for sent in [Sent::Lost, Sent::Accepted] {
        let mut game = TwoCorps::new();
        let new = Order::Assign {
            divisions: vec![DivisionId(1)],
            to: Membership::New,
        };
        for _ in game.corps.len()..Army::MAX_CORPS {
            game.regroup(&new, sent);
        }
        game.join_again();
        let there = sent == Sent::Lost;
        assert_eq!(game.player.order(&new).is_ok(), there, "{sent:?}");
        game.tick();
        let corps = game
            .room
            .state()
            .armies
            .iter()
            .filter(|a| !a.vacant && a.faction.index() == 0);
        let expected = if there { 3 } else { Army::MAX_CORPS };
        assert_eq!(corps.count(), expected, "{sent:?}");
    }
}

/// 이동과 정지는 다시 접속하면 다시 낸다. 닿지 않았어도, 접수됐어도 서버는 사단마다 마지막 것만 따른다.
#[test]
fn marches_and_halts_are_given_again_on_joining_again() {
    for sent in [Sent::Lost, Sent::Accepted] {
        let mut game = TwoCorps::new();
        let [_, b] = game.corps;
        let rally = Order::MoveArmy {
            army: b,
            destination: p(16),
        };
        game.regroup(&rally, sent);
        game.join_again();
        game.tick();
        let path = game.division(4).path.clone();
        assert!(!path.is_empty(), "{sent:?}");
        game.regroup(&Order::Cancel { army: b }, sent);
        game.join_again();
        game.tick();
        assert!(game.division(4).path.is_empty(), "{sent:?}");
    }
}

/// 다른 브라우저에서 낸 편성을 서버가 접수했으면, 이 참모는 듣지 못했어도 다시 접속할 때 안다. 해체된 군단에 정해 둔 것도 잊는다.
#[test]
fn what_another_browser_regrouped_is_known_from_the_welcome() {
    let mut game = TwoCorps::new();
    let [a, b] = game.corps;
    let receive = Order::Receive { army: a, on: true };
    game.player.order(&receive).unwrap();
    let transfer = sim::Order::Assign {
        divisions: vec![DivisionId(1)],
        to: Membership::Corps(b.since(0)),
    };
    for (seq, order) in (500..).zip([transfer, sim::Order::DissolveCorps { army: a.since(0) }]) {
        let client = game.player.id;
        let order = Some(order);
        game.room.handle(Event::Command { client, seq, order });
    }
    game.join_again();
    let plan = game.plan();
    assert!(plan.armies.iter().all(|army| army.id != a.0));
    assert_eq!(plan.production.unwrap().receivers, []);
    let rally = Order::MoveArmy {
        army: b,
        destination: p(16),
    };
    game.player.order(&rally).unwrap();
    game.tick();
    assert_eq!([1, 2].map(|id| game.division(id).army), [Some(b), None]);
    assert!(!game.division(1).path.is_empty());
}

/// 같은 틱에 다시 접속해도 계획과 사단마다의 길은 끊기기 전과 같다. 닿지 않은 편입이 있었으면 그 사단만 다르다.
#[test]
fn joining_again_in_the_same_tick_leaves_the_plan_as_it_was() {
    for sent in [Sent::Never, Sent::Lost, Sent::Accepted] {
        let mut game = TwoCorps::new();
        let [a, b] = game.corps;
        let field = Army::field_id(0);
        for order in [
            Order::CreateField { army: b },
            Order::Queue {
                army: field,
                order_id: 1,
                task: Task::Occupy((0..36).filter(|i| i % 12 >= 6).map(p).collect()),
            },
            Order::Start { army: field },
            Order::MoveArmy {
                army: a,
                destination: p(28),
            },
        ] {
            game.player.order(&order).unwrap();
        }
        for _ in 0..30 {
            game.tick();
        }
        let transfer = Order::Assign {
            divisions: vec![DivisionId(1)],
            to: Membership::Independent,
        };
        let before = game.plan();
        game.regroup(&transfer, sent);
        let ordered = game.plan();
        game.join_again();
        // 소속은 서버의 것이라 맡기지 않는다. 정한 것이 그대로라 다시 맡길 것이 없다.
        let (change, _) = game.player.session.keep();
        assert_eq!(change, Change::Nothing, "{sent:?}");
        let after = game.plan();
        assert!(after.armies.iter().any(|a| a.running), "{after:?}");
        if sent == Sent::Lost {
            assert_eq!(after.armies, before.armies);
            let others = |plan: &pb::StaffPlan| {
                let all = plan.divisions.iter().filter(|d| d.id != 1);
                all.cloned().collect::<Vec<_>>()
            };
            assert_eq!(others(&after), others(&before));
        } else {
            assert_eq!(after, ordered, "{sent:?}");
        }
    }
}

/// 정한 것이 달라졌는지, 작전이 맡은 땅만 달라졌는지, 달라진 것이 없는지를 가려 맡긴다. 같은 것을 두 번 내지 않는다.
#[test]
fn what_is_kept_tells_decisions_from_the_ground_that_moves() {
    let mut game = TwoCorps::new();
    let [_, b] = game.corps;
    let kept = |game: &mut TwoCorps| {
        let (change, plans) = game.player.session.keep();
        assert_eq!(plans.is_empty(), change == Change::Nothing);
        change
    };
    assert_eq!(kept(&mut game), Change::Nothing, "처음의 계획");
    let (order_id, task) = (1, Task::Destroy(p(20)));
    for order in [
        Order::Queue {
            army: b,
            order_id,
            task,
        },
        Order::Start { army: b },
    ] {
        game.player.order(&order).unwrap();
        assert_eq!(kept(&mut game), Change::Decisions, "{order:?}");
        assert_eq!(kept(&mut game), Change::Nothing);
    }
    let (mut grounds, mut written, mut quiet) = (0, 0, 0);
    let taken = |game: &TwoCorps| {
        let provinces = &game.room.state().provinces;
        provinces
            .iter()
            .filter(|p| p.controller.unwrap().index() == 0)
            .count()
    };
    for _ in 0..200 {
        let before = taken(&game);
        game.player.send(&mut game.room); // 맡기고 나서 명령을 낸다
        game.room.tick().unwrap();
        game.player.catch_up();
        let moved = taken(&game) != before;
        let change = kept(&mut game);
        assert_ne!(change, Change::Decisions);
        // 땅이 그대로면 맡긴 뒤에 낸 이동이 적용된 것을 한 번 적을 뿐이다. 틱만 지났으면 맡기지 않는다.
        if moved {
            assert_eq!(change, Change::Ground);
        }
        match change == Change::Ground {
            true => written += 1,
            false => quiet += 1,
        }
        grounds += u32::from(moved);
        if grounds == 3 {
            break;
        }
    }
    assert_eq!(grounds, 3);
    assert!(
        written <= 2 * grounds + 1 && quiet > written,
        "{written} {quiet}"
    );
    game.player.order(&Order::Stop { army: b }).unwrap();
    assert_eq!(kept(&mut game), Change::Decisions);
}

/// 맡아 둔 것을 읽지 못하면 까닭을 한 번 알리고 빈 계획에서 시작한다. 비우라고 맡긴 것은 탈이 아니다.
#[test]
fn plans_that_cannot_be_read_are_told_of() {
    let mut game = TwoCorps::new();
    for (plans, damaged) in [(&b"damaged"[..], true), (b"", false)] {
        let kept = Kept {
            serial: 1,
            plans: plans.into(),
        };
        game.room.handle(Event::Keep {
            client: game.player.id,
            kept,
            slot: None,
        });
        game.joined += 1;
        game.player.rejoin(&mut game.room, game.joined, "f1");
        assert!(game.player.catch_up());
        assert_eq!(game.player.session.forgotten().is_some(), damaged);
        assert_eq!(game.player.session.forgotten(), None);
        assert!(game.plan().armies.iter().all(|a| !a.running));
    }
}

/// 직접 보낸 명령이 서버에 닿지 않았으면, 계획에 있던 곳까지 가지 않고 몇 사단이 그런지 한 번 알린다. 닿았으면 알릴 것이 없다.
#[test]
fn marches_that_never_arrived_are_counted() {
    for sent in [Sent::Lost, Sent::Accepted] {
        let mut game = TwoCorps::new();
        let order = Order::Move {
            division: DivisionId(1),
            destination: p(5),
        };
        game.regroup(&order, sent);
        game.join_again();
        let expected = usize::from(sent == Sent::Lost);
        assert_eq!(game.player.session.short(), expected, "{sent:?}");
        assert_eq!(game.player.session.short(), 0);
    }
}

/// 서버가 보낸 정적 데이터로 만든 지도는 세계에서 바로 만든 것과 같다.
#[test]
fn the_map_of_the_wire_is_the_map_of_the_world() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    for name in ["sample", "duel", "generated", "lifeline"] {
        let world = data::load(&data, name).unwrap();
        let message = static_data(&world).encode_to_vec();
        let message = pb::StaticData::decode(&message[..]).unwrap();
        assert_eq!(wire::map_from_message(&message).unwrap(), Map::of(&world));
    }
}

/// 차례가 틀린 메시지와 망가진 바이트는 오류이고, 그 뒤로도 쓸 수 있다.
#[test]
fn messages_out_of_order_are_errors() {
    let dir = tempfile::tempdir().unwrap();
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let world = data::load(&data, "sample").unwrap();
    let mut room = open(world.clone(), Some(dir.path().to_path_buf()));
    let mut player = Player::join(&mut room, 1, "azure");
    let welcome = player.next_message().unwrap();
    let snapshot = player.next_message().unwrap();
    let mut session = Session::new();
    assert!(matches!(session.receive(&snapshot), Err(Error::Order(_))));
    assert!(session.receive(&[0xff, 0xff]).is_err());
    assert!(session.commands().is_empty());
    assert!(session.plan().is_empty());
    let start = wire::staff_order_message(&Order::Start { army: ArmyId(1) }).encode_to_vec();
    assert_eq!(
        session.order(&start),
        Err(pb::RejectReason::MatchNotStarted)
    );
    assert!(!session.receive(&welcome).unwrap());
    assert!(session.receive(&snapshot).unwrap());
    assert_eq!((session.forgotten(), session.short()), (None, 0));
    assert_eq!(session.order(&start), Err(pb::RejectReason::NoObjective));
    assert_eq!(session.order(&[9]), Err(pb::RejectReason::Malformed));
    // A delta that skips one is refused: laid over the view it would only go wrong without a word.
    let mut delta = || loop {
        room.tick().unwrap();
        let bytes = player.next_message().unwrap();
        let message = pb::ServerMessage::decode(&bytes[..]).unwrap();
        if matches!(message.msg, Some(pb::server_message::Msg::Delta(_))) {
            break bytes;
        }
    };
    let (first, second) = (delta(), delta());
    assert!(matches!(session.receive(&second), Err(Error::Order(_))));
    // So is one with the progress of a division the view does not have.
    let mut strange = pb::ServerMessage::decode(&first[..]).unwrap();
    if let Some(pb::server_message::Msg::Delta(delta)) = &mut strange.msg {
        delta.walked.push(9_999);
        delta.progress.push(1);
    }
    let strange = strange.encode_to_vec();
    assert!(matches!(session.receive(&strange), Err(Error::Order(_))));
    assert!(session.receive(&first).unwrap());
    assert!(session.receive(&second).unwrap());
}

/// 왼쪽 나라를 `seats`명이 브라우저의 길로 맡고, 군단 둘이 서로 다른 작전을 한다. 30틱에 둘째 사람이 둘째 군단을 받고, 60틱에
/// 첫 사람이 끊겼다 돌아오고, 90틱에 군단을 맞바꾸고 생산도 넘긴다.
fn shared_match(seats: usize) -> (Room, Vec<Player>) {
    let mut world = grid(12, 3, 2, 0);
    let corps = ["A", "B"].map(|name| add_army(&mut world, 0, name));
    for (index, at) in [0, 12, 24, 1, 13, 25].into_iter().enumerate() {
        add_division(&mut world, 0, at, Some(corps[index / 3]));
    }
    for at in [11, 23, 35] {
        add_division(&mut world, 1, at, None);
    }
    let mut room = open(world.clone(), None);
    let mut players = vec![Player::join(&mut room, 1, "f1")];
    if seats == 2 {
        players.push(Player::enter(&mut room, 2, "f1", true));
        room.handle(Event::AnswerJoin {
            client: ClientId(1),
            request: 1,
            accept: true,
        });
    }
    room.handle(Event::Start {
        client: ClientId(1),
    });
    room.settle();
    let hand = |room: &mut Room, by: &Player, corps: ArmyId, to: u8, works: bool| {
        let what = Handed {
            corps: [(corps, 0)].into(),
            works,
            ..Handed::default()
        };
        let (client, to) = (by.id, SeatId::new(to).unwrap());
        room.handle(Event::HandOver { client, what, to });
        room.settle();
    };
    // 누가 어느 군단을 맡았는가.
    let mut holder = [0, 0];
    for tick in 0..240 {
        for player in &mut players {
            player.catch_up();
        }
        if seats == 2 {
            match tick {
                30 => {
                    hand(&mut room, &players[0], corps[1], 2, false);
                    holder = [0, 1];
                }
                60 => {
                    players[0].keep(&mut room);
                    players[0].come_back(&mut room, 3);
                }
                90 => {
                    for player in &mut players {
                        player.keep(&mut room);
                    }
                    hand(&mut room, &players[0], corps[0], 2, true);
                    hand(&mut room, &players[1], corps[1], 1, false);
                    holder = [1, 0];
                }
                _ => {}
            }
            for player in &mut players {
                player.catch_up();
            }
        }
        let orders = match tick {
            0 => vec![(0, Task::Front(p(0))), (1, Task::Occupy(vec![p(18)]))],
            100 => vec![(1, Task::Destroy(p(23)))],
            _ => Vec::new(),
        };
        for (nth, task) in orders {
            let army = corps[nth];
            let order_id = if tick == 0 { 1 } else { 2 };
            let player = &mut players[holder[nth]];
            if tick > 0 {
                let _ = player.order(&Order::Cancel { army }); // 이미 다 점령해 비었을 수 있다
            }
            let queue = Order::Queue {
                army,
                order_id,
                task,
            };
            player.order(&queue).unwrap();
            player.order(&Order::Start { army }).unwrap();
        }
        for player in &mut players {
            player.send(&mut room);
        }
        room.tick().unwrap();
        room.settle();
    }
    for player in &mut players {
        player.catch_up();
        assert_eq!(player.refused, 0, "제 것만 명령한다");
    }
    (room, players)
}

/// 서버와 주고받는 바이트만으로 둘이 나눠 맡아도, 넘기고 끊기고 맞바꾼 판이 혼자 맡은 판과 같은 상태로 간다.
#[test]
fn a_nation_shared_over_the_wire_plays_as_one_person_would() {
    let (alone, _) = shared_match(1);
    let (shared, mut players) = shared_match(2);
    assert!(alone.state().divisions.iter().any(|d| d.location != p(0)));
    assert_eq!(alone.state().hash(), shared.state().hash());
    // 두 화면 모두 나라의 군단 둘을 본다. 사단은 저마다 제 것만 계획에 있다.
    for player in &mut players {
        let plan = pb::StaffPlan::decode(&player.session.plan()[..]).unwrap();
        assert_eq!(plan.armies.len(), 2);
        assert_eq!(plan.divisions.len(), 3);
    }
}

/// 새 메시지를 읽고, 브라우저의 줄처럼 `receive`가 참일 때만 계획을 내보이고 맡긴다. 참이었는지를 돌려준다.
fn react(player: &mut Player, room: &mut Room) -> bool {
    let told = player.catch_up();
    if told {
        player.send(room);
    }
    room.settle();
    told
}

/// 첫 나라를 둘이 맡은 판과 그 두 사람. 군단 둘은 모두 첫 사람의 것이다. 몇 틱이 지났다.
fn two_in_a_nation(world: &World) -> (Room, [Player; 2]) {
    let mut room = open(world.clone(), None);
    let first = Player::join(&mut room, 1, "f1");
    let second = Player::enter(&mut room, 2, "f1", true);
    let client = first.id;
    room.handle(Event::AnswerJoin {
        client,
        request: 1,
        accept: true,
    });
    room.handle(Event::Start { client });
    room.settle();
    let mut players = [first, second];
    pass(&mut room, &mut players);
    (room, players)
}

/// 세 틱이 지나고, 두 사람이 그것을 본다.
fn pass(room: &mut Room, players: &mut [Player]) {
    for _ in 0..3 {
        room.tick().unwrap();
        room.settle();
        for player in &mut *players {
            react(player, room);
        }
    }
}

fn pause(room: &mut Room, players: &mut [Player]) {
    let client = players[0].id;
    room.handle(Event::SetPause {
        client,
        paused: true,
    });
    room.settle();
    for player in players {
        react(player, room);
    }
}

/// 군단 둘에 사단이 둘씩 있다.
fn two_corps() -> (World, [ArmyId; 2]) {
    let mut world = grid(12, 3, 2, 0);
    let corps = ["A", "B"].map(|name| add_army(&mut world, 0, name));
    for (index, at) in [0, 12, 1, 13].into_iter().enumerate() {
        add_division(&mut world, 0, at, Some(corps[index / 2]));
    }
    add_division(&mut world, 1, 11, None);
    (world, corps)
}

fn order_front(player: &mut Player, army: ArmyId) {
    let queue = Order::Queue {
        army,
        order_id: 1,
        task: Task::Front(p(0)),
    };
    player.order(&queue).unwrap();
    player.order(&Order::Start { army }).unwrap();
}

/// 이 사람의 화면에 보이는 그 군단의 작전 수와, 계획에 있는 사단의 수.
fn shown(player: &mut Player, army: ArmyId) -> (usize, usize) {
    let plan = pb::StaffPlan::decode(&player.session.plan()[..]).unwrap();
    let corps = plan.armies.into_iter().filter(|a| a.id == army.0);
    (corps.flat_map(|a| a.queue).count(), plan.divisions.len())
}

/// 넘겨받은 군단은 다음 틱을 기다리지 않고 받은 사람의 화면에 보이고, 그 자리에서 새로 고쳐도 하던 일이 남는다. 멈춘 판에는 다음
/// 틱이 오지 않는다.
#[test]
fn a_corps_handed_over_is_there_before_the_next_tick_and_after_a_reload() {
    for paused in [false, true] {
        let (world, [_, army]) = two_corps();
        let (mut room, mut players) = two_in_a_nation(&world);
        order_front(&mut players[0], army);
        players[0].send(&mut room);
        pass(&mut room, &mut players);
        if paused {
            pause(&mut room, &mut players);
        }

        let what = Handed {
            corps: [(army, 0)].into(),
            ..Handed::default()
        };
        let to = SeatId::new(2).unwrap();
        let client = players[0].id;
        room.handle(Event::HandOver { client, what, to });
        room.settle();
        let [first, second] = &mut players;
        assert!(react(first, &mut room), "준 사람의 화면도 바로 달라진다");
        assert!(react(second, &mut room), "받은 사람의 화면에 바로 보인다");
        assert_eq!(shown(second, army), (1, 2), "paused: {paused}");

        second.come_back(&mut room, 3);
        second.catch_up();
        assert_eq!(shown(second, army), (1, 2), "paused: {paused}");
    }
}

/// 멈춘 판에서 친구가 짠 작전도 다음 틱을 기다리지 않고 보인다.
#[test]
fn what_a_partner_plans_in_a_paused_match_is_shown_at_once() {
    let (world, [army, _]) = two_corps();
    let (mut room, mut players) = two_in_a_nation(&world);
    pause(&mut room, &mut players);
    let [first, second] = &mut players;
    assert_eq!(shown(second, army).0, 0);
    order_front(first, army);
    first.send(&mut room);
    room.settle();
    assert!(react(second, &mut room), "화면을 새로 그릴 까닭이 있다");
    assert_eq!(shown(second, army).0, 1);
}

/// 대기실에서 떠난 친구를 내보내고 그 자리에 다른 사람이 앉으면, 그 친구가 짜 둔 작전은 군단과 함께 남은 사람의 것이 되고 그 친구의 것으로는 남지
/// 않는다. 스스로 나갔을 때도 그렇다.
#[test]
fn what_a_partner_planned_goes_with_the_corps_when_the_seat_changes_hands() {
    for quit in [false, true] {
        let (world, [_, army]) = two_corps();
        let mut room = open(world.clone(), None);
        let first = Player::join(&mut room, 1, "f1");
        let second = Player::enter(&mut room, 2, "f1", true);
        let client = first.id;
        let accept = |request| Event::AnswerJoin {
            client,
            request,
            accept: true,
        };
        room.handle(accept(1));
        let what = Handed {
            corps: [(army, 0)].into(),
            ..Handed::default()
        };
        let to = SeatId::new(2).unwrap();
        room.handle(Event::HandOver { client, what, to });
        room.settle();
        let mut players = [first, second];
        for player in &mut players {
            react(player, &mut room);
        }
        let [first, second] = &mut players;
        order_front(second, army);
        second.send(&mut room);
        react(first, &mut room);
        assert_eq!(shown(first, army).0, 1);

        let client = second.id;
        room.handle(if quit {
            Event::Quit { client }
        } else {
            Event::Leave { client }
        });
        if !quit {
            let (client, seat) = (first.id, to);
            room.handle(Event::RemovePartner { client, seat });
        }
        room.settle();
        let mut third = Player::enter_as(&mut room, 3, "cid", "f1", true);
        room.handle(accept(2));
        room.settle();
        react(first, &mut room);
        react(&mut third, &mut room);
        assert_eq!(shown(first, army).0, 1, "quit: {quit}");
        assert_eq!(shown(&mut third, army).0, 1, "남은 사람의 작전이다");
        // 남은 사람이 그 작전을 지우면 아무에게도 없다. 앞 사람의 계획에서 되살아나지 않는다.
        first.order(&Order::Cancel { army }).unwrap();
        first.send(&mut room);
        react(&mut third, &mut room);
        assert_eq!(shown(first, army).0, 0, "quit: {quit}");
        assert_eq!(shown(&mut third, army).0, 0, "quit: {quit}");
    }
}

/// 작전을 걸어 둔 군단과 호위를 넘기는 판.
struct Board {
    world: World,
    /// 넘기는 나라의 칸 번호.
    side: usize,
    /// 건널 사단, 지킬 군함, 가려는 땅.
    escort: Option<(Vec<DivisionId>, Vec<DivisionId>, ProvinceId)>,
    /// 배가 떠난 뒤에 넘긴다.
    sailing: bool,
}

impl Board {
    fn data(scenario: &str, side: usize) -> Self {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
        let world = data::load(&dir, scenario).unwrap();
        let escort = None;
        Self {
            world,
            side,
            escort,
            sailing: false,
        }
    }

    /// 한 줄로 이어진 지도: 우리 땅 0~2, 바다 3~8, 건너편 9~11. 군단 하나가 건너편에서 적과 맞서고, 군단에 들지 않은 사단 둘이
    /// 군함과 함께 그리로 건넌다.
    fn sea(sailing: bool) -> Self {
        let mut world = grid(12, 1, 2, 0);
        without_products(&mut world);
        world.initial_control.fill(Some(FactionId::from_index(0)));
        for at in [10, 11] {
            world.initial_control[at] = Some(FactionId::from_index(1));
        }
        for at in 3..=8 {
            flood(&mut world, at, &[at - 1, at + 1]);
        }
        world.unit_types.push(warship());
        let corps = add_army(&mut world, 0, "A");
        add_division(&mut world, 0, 9, Some(corps));
        for at in [1, 1, 3] {
            add_division(&mut world, 0, at, None);
        }
        world.initial_divisions.last_mut().unwrap().unit_type = UnitTypeId(1);
        for at in [10, 11] {
            add_division(&mut world, 1, at, None);
        }
        add_division(&mut world, 0, 0, None); // 땅에 사단이 없으면 진다
        let troops = vec![DivisionId(2), DivisionId(3)];
        let escort = Some((troops, vec![DivisionId(4)], p(9)));
        Self {
            world,
            side: 0,
            escort,
            sailing,
        }
    }

    /// 적과 맞닿은 우리 칸 하나.
    fn border(&self) -> ProvinceId {
        let us = Some(FactionId::from_index(self.side));
        let held = &self.world.initial_control;
        let faces = |at: usize| {
            let mut next = self.world.provinces[at].edges.iter();
            held[at] == us && next.any(|e| held[e.to.index()].is_some_and(|f| Some(f) != us))
        };
        ProvinceId::from_index((0..held.len()).find(|&at| faces(at)).unwrap())
    }

    /// 둘이 앉고, 첫 사람이 군단마다 전선과 그다음에 할 점령을, 있으면 호위도 걸었다. 걸린 지 얼마 되지 않았거나, 배가 막 떠났다.
    fn play(&self) -> (Room, [Player; 2]) {
        let mut room = open(self.world.clone(), None);
        let key = &self.world.factions[self.side].key;
        let mut first = Player::enter_as(&mut room, 1, "ann", key, false);
        let second = Player::enter_as(&mut room, 2, "ben", key, true);
        let client = first.id;
        room.handle(Event::AnswerJoin {
            client,
            request: 1,
            accept: true,
        });
        room.handle(Event::Start { client });
        room.settle();
        first.catch_up();
        let plan = pb::StaffPlan::decode(&first.session.plan()[..]).unwrap();
        for army in plan.armies {
            let army = ArmyId(army.id);
            let queue = Order::Queue {
                army,
                order_id: 1,
                task: Task::Front(self.border()),
            };
            first.order(&queue).unwrap();
            let next = Order::Queue {
                army,
                order_id: 2,
                task: Task::Occupy(vec![self.border()]),
            };
            first.order(&next).unwrap();
            first.order(&Order::Start { army }).unwrap();
        }
        if let Some((troops, ships, to)) = self.escort.clone() {
            first.order(&Order::Escort { ships, troops, to }).unwrap();
        }
        first.send(&mut room);
        let mut players = [first, second];
        pass(&mut room, &mut players);
        for _ in 0..40 {
            if self.sailing == has_sailed(&mut players[0]) {
                break;
            }
            pass(&mut room, &mut players);
        }
        assert_eq!(has_sailed(&mut players[0]), self.sailing);
        (room, players)
    }

    /// 첫 사람이 맡은 것 모두나 일부.
    fn load(&self, room: &Room, part: bool) -> Handed {
        let us = FactionId::from_index(self.side);
        let own = || room.state().divisions.iter().filter(|d| d.faction == us);
        let corps = room.state().armies.iter();
        let corps = corps.filter(|a| a.faction == us && !a.vacant);
        let corps = corps.map(|a| (a.id, a.founded));
        let loose = own().filter(|d| d.army.is_none()).map(|d| d.id);
        if !part {
            return Handed {
                corps: corps.collect(),
                divisions: loose.collect(),
                works: true,
            };
        }
        // 호위가 있으면 그것만, 아니면 군단을 하나 걸러 하나씩.
        let corps = if self.escort.is_some() {
            Default::default()
        } else {
            corps.step_by(2).collect()
        };
        Handed {
            corps,
            divisions: loose.collect(),
            works: false,
        }
    }
}

/// 이 사람이 아는 호위 가운데 떠난 것이 있는가.
fn has_sailed(player: &mut Player) -> bool {
    let plan = pb::StaffPlan::decode(&player.session.plan()[..]).unwrap();
    plan.escorts.iter().any(|e| e.sailing)
}

fn boards() -> [(&'static str, Board); 5] {
    [
        ("sea", Board::sea(false)),
        ("at sea", Board::sea(true)),
        ("sample", Board::data("sample", 0)),
        ("duel", Board::data("duel", 0)),
        ("north-africa", Board::data("north-africa", 1)),
    ]
}

/// 나라에 걸려 있는 작전과 호위의 수. 이 사람이 아는 대로다.
fn under_way(player: &mut Player) -> (usize, usize) {
    let plan = pb::StaffPlan::decode(&player.session.plan()[..]).unwrap();
    let orders = plan.armies.iter().map(|a| a.queue.len()).sum();
    (orders, plan.escorts.len())
}

fn hand_over(room: &mut Room, by: &Player, what: Handed, to: u8) {
    let (client, to) = (by.id, SeatId::new(to).unwrap());
    room.handle(Event::HandOver { client, what, to });
    room.settle();
}

/// 넘겨받은 사람이 그것을 읽기 전에 끊겨도 작전과 호위는 사라지지 않는다(이슈 #352). 돌아온 사람이 이어 가고, 그 뒤의 판은 바로
/// 읽었을 때와 같다.
#[test]
fn what_was_handed_over_outlives_the_connection_of_who_did_not_read_it() {
    for (name, board) in boards() {
        for (part, paused) in [(false, true), (true, true), (false, false), (true, false)] {
            let what = format!("{name}, part {part}, paused {paused}");
            let mut ends = Vec::new();
            for lost in [false, true] {
                let (mut room, mut players) = board.play();
                if paused {
                    pause(&mut room, &mut players);
                }
                let before = under_way(&mut players[0]);
                assert!(before.0 > 0 && (before.1 > 0) == board.escort.is_some());
                let load = board.load(&room, part);
                hand_over(&mut room, &players[0], load, 2);
                react(&mut players[0], &mut room);
                if lost {
                    if !paused {
                        for _ in 0..2 {
                            room.tick().unwrap();
                            room.settle();
                            react(&mut players[0], &mut room);
                        }
                    }
                    players[1].come_back(&mut room, 3);
                }
                react(&mut players[1], &mut room);
                react(&mut players[0], &mut room);
                let after = [0, 1].map(|i| under_way(&mut players[i]));
                assert_eq!(after, [before; 2], "{what}, lost {lost}");
                for _ in 0..20 {
                    pass(&mut room, &mut players);
                }
                // 한 번 맡긴 뒤에는 서버가 쥐고 있지 않다. 다시 접속하면 지금의 표가 첫 표다.
                let now = under_way(&mut players[1]);
                players[1].come_back(&mut room, 4);
                react(&mut players[1], &mut room);
                assert_eq!(players[1].handed, 0, "{what}, lost {lost}");
                assert_eq!(under_way(&mut players[1]), now, "{what}, lost {lost}");
                assert_eq!(players.each_ref().map(|p| p.refused), [0, 0], "{what}");
                ends.push(room.state().hash());
            }
            if paused {
                assert_eq!(ends[0], ends[1], "{what}");
            }
        }
    }
}

/// 읽었다고 할 때는 넘겨받은 작전이 이미 계획에 있고, 그 말은 한 번만 한다.
#[test]
fn what_is_said_to_be_read_is_in_the_plans() {
    let (world, [_, army]) = two_corps();
    let (mut room, mut players) = two_in_a_nation(&world);
    order_front(&mut players[0], army);
    players[0].send(&mut room);
    pass(&mut room, &mut players);
    let what = Handed {
        corps: [(army, 0)].into(),
        ..Handed::default()
    };
    hand_over(&mut room, &players[0], what, 2);
    let second = &mut players[1];
    let mut said = Vec::new();
    while let Some(bytes) = second.next_message() {
        second.receive(&bytes);
        if let Some(number) = second.session.read_handed_over() {
            assert_ne!(second.session.keep().0, Change::Nothing);
            assert_eq!(shown(second, army).0, 1);
            said.push(number);
        }
    }
    assert_eq!(said, [1]);
}

/// 읽기 전에 끊긴 사람을 기다리지 않고 준 사람이 도로 이어받아도 작전은 그대로다. 준 사람마저 그것을 읽기 전에 끊겨도 그렇다.
#[test]
fn what_nobody_read_comes_back_to_who_gave_it() {
    for (name, board) in boards() {
        for (part, lost) in [(false, false), (true, false), (false, true), (true, true)] {
            let what = format!("{name}, part {part}, lost {lost}");
            let (mut room, mut players) = board.play();
            let before = under_way(&mut players[0]);
            let load = board.load(&room, part);
            hand_over(&mut room, &players[0], load.clone(), 2);
            react(&mut players[0], &mut room);
            let client = players[1].id;
            room.handle(Event::Leave { client });
            hand_over(&mut room, &players[0], load, 1);
            if lost {
                players[0].come_back(&mut room, 3);
            }
            react(&mut players[0], &mut room);
            assert_eq!(under_way(&mut players[0]), before, "{what}");
            // 저장된 계획에도 있다.
            players[0].come_back(&mut room, 4);
            react(&mut players[0], &mut room);
            assert_eq!(under_way(&mut players[0]), before, "{what}");
        }
    }
}

fn reference() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/reference/staff-client/session.bin")
}

#[test]
fn the_recorded_session_is_current() {
    let dir = tempfile::tempdir().unwrap();
    let (_, player) = play(dir.path());
    let committed =
        fs::read(reference()).unwrap_or_else(|e| panic!("{e}. Write it with: {REGENERATE}"));
    assert!(
        committed == player.tape.file(),
        "the session is not what the staff answers now. If that was on purpose, write the \
         reference again: {REGENERATE}"
    );
}

/// 기록을 다시 쓴다. 규칙이나 형식을 일부러 바꾸는 날에만 `make reference`로 부른다.
#[test]
#[ignore = "writes testdata/reference/staff-client/session.bin: run it with `make reference`"]
fn write_reference_staff_session() {
    let dir = tempfile::tempdir().unwrap();
    let (_, player) = play(dir.path());
    fs::create_dir_all(reference().parent().unwrap()).unwrap();
    fs::write(reference(), player.tape.file()).unwrap();
}

/// 셋이 맡은 나라에서 인사참모가 총사령관의 군단을 다른 사람에게 옮기고, 그 사람이 끊기자 거두고 내보낸다. 군단이 하던 일은 그때마다
/// 새로 맡은 사람의 것으로 이어지고, 아무도 남의 것에 명령하지 않으며, 판은 멈추지 않는다.
#[test]
fn what_a_corps_does_follows_it_through_three_people() {
    let (world, [army, _]) = two_corps();
    let (mut room, players) = two_in_a_nation(&world);
    let third = Player::enter(&mut room, 3, "f1", true);
    let [first, second] = players;
    room.handle(Event::AnswerJoin {
        client: first.id,
        request: 2,
        accept: true,
    });
    let mut players = [first, second, third];
    pass(&mut room, &mut players);
    order_front(&mut players[0], army);
    players[0].send(&mut room);
    pass(&mut room, &mut players);

    let seat = |number| SeatId::new(number).unwrap();
    let client = players[0].id;
    let named = Some(seat(2));
    room.handle(Event::Appoint {
        client,
        seat: named,
    });
    let dealer = players[1].id;
    let give = |room: &mut Room, to| {
        let what = Handed {
            corps: [(army, 0)].into(),
            ..Handed::default()
        };
        let (client, to) = (dealer, seat(to));
        room.handle(Event::HandOver { client, what, to });
        room.settle();
    };
    give(&mut room, 3);
    pass(&mut room, &mut players);
    assert_eq!(shown(&mut players[2], army), (1, 2));

    let client = players[2].id;
    room.handle(Event::Leave { client });
    for place in room.awaited() {
        room.stop_awaiting(place);
    }
    give(&mut room, 2);
    let client = dealer;
    room.handle(Event::RemovePartner {
        client,
        seat: seat(3),
    });
    room.settle();
    let [mut first, mut second, _] = players;
    for _ in 0..5 {
        for player in [&mut first, &mut second] {
            react(player, &mut room);
        }
        assert!(room.is_running());
        room.tick().unwrap();
        room.settle();
    }
    for player in [&mut first, &mut second] {
        player.catch_up();
        assert_eq!(player.refused, 0, "제 것만 명령한다");
    }
    assert_eq!(shown(&mut second, army), (1, 2));
}
