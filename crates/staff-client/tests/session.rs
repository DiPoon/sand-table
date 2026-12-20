//! 진짜 방에 접속해, 서버가 보낸 메시지의 바이트만으로 한 판을 둔다.
//!
//! 그때 주고받은 바이트를 `testdata/reference/staff-client/session.bin`에 남긴다. 브라우저에서 쓸 wasm이 같은
//! 바이트를 넣으면 같은 바이트를 내는지 `client/src/staff.test.ts`가 그 파일로 본다.
//!
//! 파일의 형식: 처음의 4바이트는 기록의 수(u32)이고, 기록마다 종류(u8), 결과(i32), 길이(u32), 바이트가
//! 이어진다. 수는 모두 리틀 엔디언이다. 종류는 아래의 [`Call`]이다. `Receive`, `Order`, `Restore`의
//! 바이트는 넣는 것이고 결과는 돌아올 값이다. `Commands`, `Plan`, `Save`의 바이트는 나와야 하는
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
use server::message::Outgoing;
use server::room::{ClientId, Event, Room, RoomConfig};
use server::wire::server_message;
use sim::testkit::reference::REGENERATE;
use sim::{ArmyId, DivisionId, FactionId, Membership, ProvinceId, World};
use staff::{Army, CancelStage, Line, Map, Order, ProductionList, Stance, Task};
use staff_client::{Error, Session};
use tokio::sync::{mpsc, oneshot};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Call {
    Open = 0,
    Receive = 1,
    Order = 2,
    Commands = 3,
    Plan = 4,
    Save = 5,
    Restore = 6,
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
            Call::Save => 5,
            Call::Restore => 6,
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
    queue: mpsc::Receiver<Outgoing>,
    _dropped: oneshot::Receiver<server::message::ErrorMessage>,
    session: Session,
    static_data: pb::StaticData,
    tape: Tape,
    /// 서버가 거부한 명령의 수.
    refused: usize,
}

impl Player {
    fn join(room: &mut Room, id: u64, faction: &str, world: &World) -> Self {
        let (outbox, queue) = mpsc::channel(64);
        let (dropped, _dropped) = oneshot::channel();
        room.handle(Event::Join {
            client: ClientId(id),
            name: faction.into(),
            faction: faction.into(),
            token: String::new(),
            outbox,
            dropped,
        });
        room.settle();
        Self {
            id: ClientId(id),
            queue,
            _dropped,
            session: Session::new(),
            static_data: static_data(world),
            tape: Tape::default(),
            refused: 0,
        }
    }

    /// 다시 접속한다. 기록은 이어 쓴다.
    fn rejoin(&mut self, room: &mut Room, id: u64, faction: &str, world: &World) {
        room.handle(Event::Leave { client: self.id });
        let tape = std::mem::take(&mut self.tape);
        *self = Self::join(room, id, faction, world);
        self.tape = tape;
        self.tape.note(Call::Open, 0, &[]);
    }

    /// 다음에 온 메시지의 바이트. 판마다 새로 뽑는 이름은 기록이 늘 같게 고정한다.
    fn next_message(&mut self) -> Option<Vec<u8>> {
        let mut message = server_message(&self.queue.try_recv().ok()?, &self.static_data);
        match &mut message.msg {
            Some(pb::server_message::Msg::Welcome(welcome)) => {
                welcome.session_token = "token".into();
                welcome.match_key = "match".into();
            }
            Some(pb::server_message::Msg::CommandResult(result)) => {
                let rejected = i32::from(pb::CommandStatus::Rejected);
                self.refused += usize::from(result.status == rejected);
            }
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

    /// 참모가 낸 명령을 방에 보낸다.
    fn send(&mut self, room: &mut Room) {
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
        policies: Vec::new(),
        fill: false,
        id: "m".into(),
        world,
        seed: 5,
        dir,
        hash_interval: 24,
        snapshot_interval: 720,
        speeds: vec![Duration::from_secs(3600)],
    })
    .unwrap()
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
            Order::SetStance {
                army: corps,
                stance: Stance::Aggressive,
            },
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
    let mut players = ["azure", "crimson"]
        .into_iter()
        .zip(1..)
        .map(|(faction, id)| Player::join(&mut room, id, faction, &world))
        .collect::<Vec<_>>();
    room.handle(Event::Start {
        client: ClientId(1),
    });
    room.settle();
    players[0].tape.note(Call::Open, 0, &[]);
    for tick in 1..=TICKS {
        if tick == 70 {
            let player = &mut players[0];
            player.catch_up();
            let memory = player.session.save();
            player.tape.note(Call::Save, 0, &memory);
            player.rejoin(&mut room, 3, "azure", &world);
            let welcome = player.next_message().unwrap();
            assert!(!player.receive(&welcome));
            player.session.restore(&memory).unwrap();
            player.tape.note(Call::Restore, 0, &memory);
        }
        for (side, player) in players.iter_mut().enumerate() {
            assert!(player.catch_up(), "tick {tick}: 새 뷰가 온다");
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
    (room, players.remove(0))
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
    /// 브라우저가 참모의 기억을 적는다.
    Save,
    /// 새로고침한다: 마지막으로 적은 것에서 다시 들어온다.
    Reload,
    /// 접속만 끊겼다 이어진다.
    Reconnect,
}

/// 사단 하나가 다 되기 한 틱 전에서 시작해, `then`의 차례대로 하고, 두 틱을 더 둔다. 목록이 취소한 것으로 아는 수를 돌려준다.
fn after(then: &[Then]) -> u32 {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let mut world = data::load(&data, "sample").unwrap();
    for unit in &mut world.unit_types {
        (unit.raise_cost, unit.raise_pace) = (40 * sim::PRODUCT, 10 * sim::PRODUCT); // 네 틱이면 된다
    }
    let mut room = open(world.clone(), None);
    let mut player = Player::join(&mut room, 1, "azure", &world);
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
    };
    let tell = |player: &mut Player, stage| {
        let works = works.clone();
        player.order(&Order::Cancelled { works, stage }).unwrap();
    };
    let mut saved = player.session.save();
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
            Then::Save => saved = player.session.save(),
            Then::Reload => {
                player.rejoin(&mut room, step, "azure", &world);
                let welcome = player.next_message().unwrap();
                player.receive(&welcome);
                player.session.restore(&saved).unwrap();
                player.catch_up();
            }
            Then::Reconnect => {
                let session = std::mem::take(&mut player.session);
                player.rejoin(&mut room, step, "azure", &world);
                player.session = session;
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

/// 취소를 내고, 답을 듣고, 그 틱이 지나고, 저장하고, 새로고침하는 것이 어떤 차례로 일어나도 취소한 사단은 취소한 것으로
/// 안다. 모르면 다 만든 것으로 보고 같은 사단을 또 만든다.
#[test]
fn a_cancel_is_known_in_whatever_order_things_happen() {
    use Then::{Arrive, Cancel, Hear, Reconnect, Reload, Save, Tick};
    let orders: [&[Then]; 14] = [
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
        // 접속만 끊겼다.
        &[Cancel, Arrive, Reconnect],
        &[Cancel, Arrive, Tick, Reconnect],
        &[Cancel, Arrive, Hear, Tick, Reconnect],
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
    use Then::{Arrive, Cancel, Hear, Reconnect, Reload, Save, Tick};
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
        &[Cancel, Arrive, Reconnect, Cancel, Arrive, Hear, Tick],
        &[Cancel, Arrive, Cancel, Arrive, Tick, Reconnect],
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
    use Then::{Arrive, Cancel, Hear, Lose, Reconnect, Reload, Save, Tick};
    let orders: [&[Then]; 6] = [
        &[Tick, Hear],
        &[Save, Tick, Reload],
        &[Lose, Save, Reload, Tick],
        &[Lose, Reconnect, Tick],
        &[Cancel, Tick, Arrive, Hear],
        &[Cancel, Tick, Hear, Arrive, Hear],
    ];
    for then in orders {
        assert_eq!(after(then), 0, "{then:?}");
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
    let mut player = Player::join(&mut room, 1, "azure", &world);
    let welcome = player.next_message().unwrap();
    let snapshot = player.next_message().unwrap();
    let mut session = Session::new();
    assert!(matches!(session.receive(&snapshot), Err(Error::Order(_))));
    assert!(session.receive(&[0xff, 0xff]).is_err());
    assert!(session.restore(&[]).is_err());
    assert!(session.commands().is_empty());
    assert!(session.plan().is_empty());
    let start = wire::staff_order_message(&Order::Start { army: ArmyId(1) }).encode_to_vec();
    assert_eq!(
        session.order(&start),
        Err(pb::RejectReason::MatchNotStarted)
    );
    assert!(!session.receive(&welcome).unwrap());
    assert!(matches!(session.restore(&[1, 2]), Err(Error::Memory(_))));
    assert!(session.receive(&snapshot).unwrap());
    assert!(matches!(session.restore(&[]), Err(Error::Order(_))));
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
    assert!(session.receive(&first).unwrap());
    assert!(session.receive(&second).unwrap());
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
