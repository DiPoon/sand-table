//! 방의 규칙: 느린 클라이언트, 다시 접속, 종료할 때의 스냅샷, 로그보다 앞선 스냅샷.
//! 방은 동기 코드라 런타임 없이 `handle`과 `tick`을 바로 부른다.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

mod common;

use std::collections::BTreeMap;
use std::fs::TryLockError;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::task::{Context, Wake, Waker};
use std::time::Duration;

use common::{MatchDir, match_dir};
use persist::{
    CommandLog, LOG_FILE, LimitFrom, MatchLock, PersistError, Record, SNAPSHOT_DIR, read_log,
    read_snapshot, snapshot_files,
};
use server::crew::Place;
use server::maps::Maps;
use server::message::{Absence, ErrorCode, ErrorMessage, Outgoing, Pause, Person, Phase, Status};
use server::outbox::{self, OUTBOX_CAPACITY, Queue};
use server::room::{ClientId, Event, Info, Room, RoomConfig};
use server::shelf::Kept;
use server::storage::OpenError;
use sim::testkit::{add_division, grid, order_to};
use sim::{
    Defeat, DefeatCause, DivisionId, FactionId, Order, ProvinceId, RejectReason, WorkId, World,
};
use tokio::sync::{mpsc, oneshot, watch};

fn sample_room(dir: Option<PathBuf>) -> Room {
    timed_room(dir, None)
}

/// 제한 시간이 있는 샘플 판.
fn timed_room(dir: Option<PathBuf>, time_limit: Option<u64>) -> Room {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let mut world = data::load(&data, "sample").unwrap();
    world.time_limit = time_limit;
    Room::open(RoomConfig {
        fill: false,
        search: Duration::ZERO,
        id: "m".into(),
        maps: Maps::only(world, Vec::new()),
        seed: 1,
        dir,
        hash_interval: 2,
        snapshot_interval: 4,
        speeds: vec![Duration::from_secs(3600); 2],
    })
    .unwrap()
}

/// 접속 하나의 받는 쪽.
struct Client {
    id: ClientId,
    queue: Queue,
    drop_reason: oneshot::Receiver<ErrorMessage>,
}

impl Client {
    /// 지금까지 받은 것과, 큐가 닫혔는지.
    fn drain(&mut self) -> (Vec<Outgoing>, bool) {
        let mut messages = Vec::new();
        loop {
            match self.queue.try_recv() {
                Ok(message) => messages.push(message),
                Err(mpsc::error::TryRecvError::Empty) => return (messages, false),
                Err(mpsc::error::TryRecvError::Disconnected) => return (messages, true),
            }
        }
    }
}

/// 나라의 이름을 제 이름으로 쓰며 들어간다.
fn join(room: &mut Room, id: u64, faction: &str, token: &str, capacity: usize) -> Client {
    join_as(room, id, faction, faction, token, capacity)
}

fn join_as(
    room: &mut Room,
    id: u64,
    name: &str,
    faction: &str,
    token: &str,
    capacity: usize,
) -> Client {
    let (outbox, queue) = outbox::channel(capacity);
    let (dropped, drop_reason) = oneshot::channel();
    room.handle(Event::Join {
        client: ClientId(id),
        name: name.into(),
        faction: faction.into(),
        token: token.into(),
        beside: false,
        scenario: None,
        versus: false,
        outbox,
        dropped,
    });
    room.settle();
    Client {
        id: ClientId(id),
        queue,
        drop_reason,
    }
}

/// 첫 메시지인 `Welcome`의 토큰과 판의 이름.
fn welcome(messages: &[Outgoing]) -> (String, String) {
    match &messages[0] {
        Outgoing::Welcome {
            token, match_key, ..
        } => (token.clone(), match_key.clone()),
        other => panic!("the first message is {other:?}"),
    }
}

fn last_status(messages: &[Outgoing]) -> Status {
    messages
        .iter()
        .rev()
        .find_map(|m| match m {
            Outgoing::Status(status) => Some(status.clone()),
            _ => None,
        })
        .expect("a status message")
}

const AZURE: u8 = 1;
const CRIMSON: u8 = 2;

fn azure() -> FactionId {
    FactionId::new(AZURE).unwrap()
}

fn crimson() -> FactionId {
    FactionId::new(CRIMSON).unwrap()
}

/// 두 사람이 앉아 흐르는 판.
fn two_play() -> (Room, Client, Client) {
    let mut room = sample_room(None);
    let mut a = join(&mut room, 1, "azure", "", 4096);
    let b = join(&mut room, 2, "crimson", "", 4096);
    room.handle(Event::Start { client: a.id });
    room.settle();
    a.drain();
    (room, a, b)
}

fn press(room: &mut Room, player: &Client, paused: bool) {
    let client = player.id;
    room.handle(Event::SetPause { client, paused });
    room.settle();
}

/// 이 진영의 참가자가 자리에 없는 모양. 참가자가 아니면 바깥이 `None`이다.
fn absence(status: &Status, faction: FactionId) -> Option<Option<Absence>> {
    let mut players = status.players.iter();
    players
        .find(|p| p.place.faction == faction)
        .map(|p| p.absence)
}

fn person(faction: u8, name: &str) -> Person {
    Person {
        place: Place::first(FactionId::new(faction).unwrap()),
        name: name.into(),
    }
}

/// 상태를 모두에게 보내는 도중에 느린 호스트가 끊기면, 남은 참가자가 마지막으로 받는 상태는
/// 끊긴 뒤의 것이어야 한다.
#[test]
fn a_dropped_client_leaves_no_stale_status() {
    let mut room = sample_room(None);
    // Welcome, 스냅샷, 첫 상태와 오류 하나만큼의 자리뿐이다. 오류 뒤의 상태는 앞의 것을 대신하지 못한다.
    let mut a = join(&mut room, 1, "azure", "", 4);
    room.handle(Event::SetSpeed {
        client: a.id,
        speed: 99,
    });
    let mut b = join(&mut room, 2, "crimson", "", 256);

    let (messages, _) = b.drain();
    let status = last_status(&messages);
    assert_eq!(status.host, FactionId::new(CRIMSON).map(Place::first));
    assert_eq!(status.players.len(), 1);

    let (_, closed) = a.drain();
    assert!(closed, "the slow client was not dropped");
    let reason = a.drop_reason.try_recv().unwrap();
    assert_eq!((reason.code, reason.fatal), (ErrorCode::SlowConsumer, true));
    assert!(b.drop_reason.try_recv().is_err());
}

/// 사단 하나를 멈추라는 명령을 잇달아. 받는 쪽은 그동안 읽지 않는다.
fn halt_many(room: &mut Room, client: &Client, times: usize) {
    for seq in 0..times {
        room.handle(Event::Command {
            client: client.id,
            seq: u32::try_from(seq).unwrap(),
            order: Some(Order::Halt {
                division: DivisionId(1),
            }),
        });
        room.settle();
    }
}

fn results(messages: &[Outgoing]) -> usize {
    let result = |m: &&Outgoing| matches!(m, Outgoing::CommandResult { .. });
    messages.iter().filter(result).count()
}

/// 큰 군에 작전을 걸면 한순간에 명령이 수천 개 가고 답도 그만큼 온다. 늘 읽고 있는 참가자를 그것으로 끊지 않는다.
/// 끊으면 혼자 하는 판이 그때마다 멈춘다.
#[test]
fn a_burst_of_answers_is_no_sign_of_a_slow_client() {
    let mut room = sample_room(None);
    let mut a = join(&mut room, 1, "azure", "", OUTBOX_CAPACITY);
    room.handle(Event::Start { client: a.id });
    room.settle();
    for _ in 0..3 {
        a.drain();
        halt_many(&mut room, &a, 5000);
        room.tick().unwrap();
        room.settle();
        let (messages, closed) = a.drain();
        assert_eq!((results(&messages), closed), (5000, false));
    }
}

/// 뷰를 읽지 않는 참가자는 끊는다. 그 옆에서 읽고 있는 참가자는 그대로다.
#[test]
fn a_client_that_leaves_its_views_unread_is_dropped() {
    let mut room = sample_room(None);
    let mut a = join(&mut room, 1, "azure", "", OUTBOX_CAPACITY);
    let mut b = join(&mut room, 2, "crimson", "", OUTBOX_CAPACITY);
    room.handle(Event::Start { client: a.id });
    room.settle();
    a.drain();
    let mut ticks = 0;
    while b.drop_reason.try_recv().is_err() {
        ticks += 1;
        assert!(ticks < 300, "the slow client was not dropped");
        // 답이 섞여 있어도 나간 뷰를 나간 것으로 센다.
        halt_many(&mut room, &a, 3);
        room.tick().unwrap();
        room.settle();
        assert!(!a.drain().1);
    }
    assert!(ticks > 200, "{ticks}");
    for _ in 0..300 {
        room.tick().unwrap();
        room.settle();
        assert!(!a.drain().1);
    }
}

/// 한 사람이 일시정지를 연타해도, 아직 읽지 못한 다른 사람은 끊기지 않는다. 밀린 상태는 쌓이지 않고 새것으로 바뀐다.
#[test]
fn pausing_over_and_over_drops_nobody() {
    let mut room = sample_room(None);
    let mut a = join(&mut room, 1, "azure", "", OUTBOX_CAPACITY);
    let mut b = join(&mut room, 2, "crimson", "", OUTBOX_CAPACITY);
    room.handle(Event::Start { client: a.id });
    room.settle();
    b.drain();
    for nth in 0..1001 {
        // 읽지 않는 사람이 낸 명령의 답이 사이에 끼어도 같다.
        halt_many(&mut room, &b, 1);
        room.handle(Event::SetPause {
            client: a.id,
            paused: nth % 2 == 0,
        });
        room.settle();
        assert!(!a.drain().1); // 연타하는 쪽은 제때 읽는다
        assert!(b.drop_reason.try_recv().is_err(), "dropped after {nth}");
    }
    let (messages, closed) = b.drain();
    assert!(!closed);
    let is_status = |m: &&Outgoing| matches!(m, Outgoing::Status(_));
    assert_eq!(messages.iter().filter(is_status).count(), 1);
    assert_eq!(results(&messages), 1001);
    assert!(last_status(&messages).paused.is_some());

    // 틱 사이마다 눌러도, 뷰가 밀린 사람이 그만큼 일찍 끊기지 않는다.
    for _ in 0..200 {
        for paused in [false, true, false] {
            let client = a.id;
            room.handle(Event::SetPause { client, paused });
            room.settle();
        }
        room.tick().unwrap();
        room.settle();
        assert!(!a.drain().1);
    }
    assert!(b.drop_reason.try_recv().is_err());
}

/// 대기실에서 제한 시간을 연타하면 모두에게 스냅샷이 간다. 그것도 쌓이지 않는다.
#[test]
fn choosing_time_limits_over_and_over_drops_nobody() {
    let mut room = sample_room(None);
    let mut a = join(&mut room, 1, "azure", "", OUTBOX_CAPACITY);
    let mut b = join(&mut room, 2, "crimson", "", OUTBOX_CAPACITY);
    b.drain();
    for ticks in 1..=1000 {
        room.handle(Event::SetTimeLimit {
            client: a.id,
            ticks,
        });
        room.settle();
        assert!(!a.drain().1);
        assert!(b.drop_reason.try_recv().is_err(), "dropped after {ticks}");
    }
    let (messages, closed) = b.drain();
    assert!(!closed);
    let [Outgoing::Snapshot { .. }, Outgoing::Status(status)] = &messages[..] else {
        panic!("{} messages", messages.len());
    };
    assert_eq!(status.time_limit, Some(1000));
}

/// 명령을 쏟아붓기만 하고 답을 읽지 않으면 그 참가자만 끊는다.
#[test]
fn a_client_that_never_reads_its_answers_is_dropped_alone() {
    let mut room = sample_room(None);
    let mut a = join(&mut room, 1, "azure", "", OUTBOX_CAPACITY);
    let mut b = join(&mut room, 2, "crimson", "", OUTBOX_CAPACITY);
    room.handle(Event::Start { client: a.id });
    room.settle();
    a.drain();
    halt_many(&mut room, &b, OUTBOX_CAPACITY + 1);
    let reason = b.drop_reason.try_recv().unwrap();
    assert_eq!((reason.code, reason.fatal), (ErrorCode::SlowConsumer, true));
    let tick = room.state().tick;
    room.tick().unwrap();
    room.settle();
    let (messages, closed) = a.drain();
    assert!(!closed && a.drop_reason.try_recv().is_err());
    assert!(!last_status(&messages).players.is_empty());
    assert!(room.info().borrow().factions[1].player.is_none());
    assert_eq!(room.state().tick, tick + 1);
}

/// 메시지가 닿거나 큐가 닫히는 순간에 깨어나, 그때 방이 올려 둔 요약을 적는다.
struct AsksAtOnce {
    info: watch::Receiver<Info>,
    heard: Mutex<Vec<Info>>,
}

impl Wake for AsksAtOnce {
    fn wake(self: Arc<Self>) {
        let info = self.info.borrow().clone();
        self.heard.lock().unwrap().push(info);
    }
}

/// 시작을 전해 들은 사람이 곧바로 `GET /api/match`로 물어도, 대기실이라고 답하지 않는다.
#[test]
fn what_anybody_can_ask_is_new_before_the_players_are_told() {
    let mut room = sample_room(None);
    let mut a = join(&mut room, 1, "azure", "", 256);
    a.drain();
    let asks = Arc::new(AsksAtOnce {
        info: room.info(),
        heard: Mutex::default(),
    });
    let waker = Waker::from(Arc::clone(&asks));
    let nothing_yet = a.queue.poll_recv(&mut Context::from_waker(&waker));
    assert!(nothing_yet.is_pending());
    room.handle(Event::Start { client: a.id });
    room.settle();
    assert_eq!(last_status(&a.drain().0).phase, Phase::Running);
    let heard = asks.heard.lock().unwrap();
    let phases: Vec<Phase> = heard.iter().map(|info| info.phase).collect();
    assert_eq!(phases, [Phase::Running]);
}

/// 나간 사람의 접속은 송신 큐가 닫혀야 닫힌다. 그것을 보고 곧바로 `GET /api/match`로 물어도, 방금 나온
/// 나라가 잡혀 있다고 답하지 않는다.
#[test]
fn a_faction_is_free_before_the_connection_of_who_left_closes() {
    let mut room = sample_room(None);
    let mut a = join(&mut room, 1, "azure", "", 256);
    a.drain();
    let asks = Arc::new(AsksAtOnce {
        info: room.info(),
        heard: Mutex::default(),
    });
    let waker = Waker::from(Arc::clone(&asks));
    let nothing_yet = a.queue.poll_recv(&mut Context::from_waker(&waker));
    assert!(nothing_yet.is_pending());
    room.handle(Event::Leave { client: a.id });
    let heard = asks.heard.lock().unwrap();
    let holders: Vec<_> = heard.iter().map(|info| &info.factions[0].player).collect();
    assert_eq!(holders, [&None]);
}

#[test]
fn reconnecting_with_the_token_keeps_the_host() {
    let mut room = sample_room(None);
    let mut a = join(&mut room, 1, "azure", "", 256);
    let mut b = join(&mut room, 2, "crimson", "", 256);
    let (messages, _) = a.drain();
    let Outgoing::Welcome { token, .. } = &messages[0] else {
        panic!("the first message is {:?}", messages[0]);
    };

    // 서버가 아직 살아 있다고 여기는 연결 위로 다시 접속한다.
    let _a2 = join(&mut room, 3, "azure", token, 256);
    let (_, closed) = a.drain();
    assert!(closed, "the old connection was not replaced");
    let (messages, _) = b.drain();
    let status = last_status(&messages);
    assert_eq!(status.host, FactionId::new(AZURE).map(Place::first));
    assert_eq!(status.players.len(), 2);

    // 토큰 없이는 잡힌 진영에 들어갈 수 없다.
    let mut c = join(&mut room, 4, "azure", "", 256);
    let (messages, closed) = c.drain();
    assert!(closed);
    assert!(matches!(
        &messages[..],
        [Outgoing::Error(ErrorMessage {
            code: ErrorCode::FactionTaken,
            ..
        })]
    ));
}

/// 세 나라의 판. 나라의 키는 `f1`, `f2`, `f3`이다.
fn three_seats() -> Room {
    Room::open(RoomConfig {
        fill: false,
        search: Duration::ZERO,
        id: "m".into(),
        maps: Maps::only(grid(6, 6, 3, 1), Vec::new()),
        seed: 1,
        dir: None,
        hash_interval: 2,
        snapshot_interval: 4,
        speeds: vec![Duration::from_secs(3600)],
    })
    .unwrap()
}

/// 이 참가자가 마지막으로 들은 호스트의 나라 번호.
fn host_heard_by(client: &mut Client) -> u8 {
    last_status(&client.drain().0).host.unwrap().faction.get()
}

/// 접속이 닫히고 3초가 지났다.
fn gone_for_long(room: &mut Room, client: &Client, faction: FactionId) {
    room.handle(Event::Leave { client: client.id });
    room.stop_awaiting(Place::first(faction));
    room.settle();
}

/// 흐르는 판의 호스트가 새로 고치면 호스트는 그대로이고, 3초 넘게 끊기면 남은 사람이 호스트였다가 돌아오면 되찾는다.
#[test]
fn a_host_who_comes_back_is_the_host_again() {
    let (mut room, a, mut b) = two_play();
    room.handle(Event::Leave { client: a.id });
    room.settle();
    assert_eq!(host_heard_by(&mut b), AZURE, "곧 돌아올 사람이다");
    assert_eq!(room.info().borrow().host.as_deref(), Some("azure"));
    room.handle(Event::Rematch { client: b.id });
    assert!(!room.rematch_wanted(), "아직 호스트가 아니다");
    let mut a = join(&mut room, 3, "azure", "", 4096);
    assert_eq!(host_heard_by(&mut b), AZURE);
    assert_eq!(host_heard_by(&mut a), AZURE);

    gone_for_long(&mut room, &a, azure());
    assert_eq!(host_heard_by(&mut b), CRIMSON);
    assert_eq!(room.info().borrow().host.as_deref(), Some("crimson"));
    let a = join(&mut room, 4, "azure", "", 4096);
    assert_eq!(host_heard_by(&mut b), AZURE);

    // 스스로 나가면 기다리지 않고 넘어간다. 그래도 돌아오면 되찾는다.
    room.handle(Event::Quit { client: a.id });
    room.settle();
    assert_eq!(host_heard_by(&mut b), CRIMSON);
    let a = join(&mut room, 5, "azure", "", 4096);
    assert_eq!(host_heard_by(&mut b), AZURE);

    // 손님이 나갔다 와도 호스트는 그대로다.
    gone_for_long(&mut room, &b, crimson());
    let mut b = join(&mut room, 6, "crimson", "", 4096);
    assert_eq!(host_heard_by(&mut b), AZURE);
    room.handle(Event::Rematch { client: a.id });
    assert!(room.rematch_wanted());
}

/// 호스트의 빈 자리에 다른 사람이 앉으면 그 사람이 호스트가 되지 않는다. 호스트가 다른 나라로 돌아오면 되찾는다.
#[test]
fn the_turn_of_the_host_is_of_the_person_and_not_of_the_seat() {
    let mut room = three_seats();
    let first = FactionId::new(1).unwrap();
    let a = join_as(&mut room, 1, "kim", "f1", "", 4096);
    let mut b = join_as(&mut room, 2, "lee", "f2", "", 4096);
    room.handle(Event::Start { client: a.id });
    gone_for_long(&mut room, &a, first);
    let _c = join_as(&mut room, 3, "park", "f1", "", 4096);
    assert_eq!(host_heard_by(&mut b), 2);
    let _a = join_as(&mut room, 4, "kim", "f3", "", 4096);
    assert_eq!(host_heard_by(&mut b), 3);
}

/// 같은 이름으로 나간 사람이 둘이면, 그 이름으로 셋째 나라에 온 사람이 호스트였는지 모른다. 새로 온 사람으로 본다.
#[test]
fn a_host_is_not_guessed_among_two_of_one_name() {
    let mut room = three_seats();
    let a = join_as(&mut room, 1, "kim", "f1", "", 4096);
    let b = join_as(&mut room, 2, "kim", "f2", "", 4096);
    for client in [a, b] {
        room.handle(Event::Leave { client: client.id });
    }
    let mut c = join_as(&mut room, 3, "kim", "f3", "", 4096);
    let _b = join_as(&mut room, 4, "kim", "f2", "", 4096);
    assert_eq!(host_heard_by(&mut c), 2, "제자리로 돌아온 사람은 안다");
    let _a = join_as(&mut room, 5, "kim", "f1", "", 4096);
    assert_eq!(host_heard_by(&mut c), 1);
}

/// 차례는 돌아온 사람이 가져간다. 그 뒤에 같은 이름으로 온 사람은 새로 온 사람이다.
#[test]
fn a_turn_is_not_left_for_another_of_that_name() {
    let mut room = three_seats();
    let first = FactionId::new(1).unwrap();
    let a = join_as(&mut room, 1, "kim", "f1", "", 4096);
    let mut b = join_as(&mut room, 2, "lee", "f2", "", 4096);
    room.handle(Event::Start { client: a.id });
    gone_for_long(&mut room, &a, first);
    let a = join_as(&mut room, 3, "kim", "f1", "", 4096);
    let _other = join_as(&mut room, 4, "kim", "f3", "", 4096);
    assert_eq!(host_heard_by(&mut b), 1);
    gone_for_long(&mut room, &a, first);
    assert_eq!(host_heard_by(&mut b), 2);
}

/// 살아 있는 접속 위로 이름을 바꿔 돌아온 호스트는 호스트이고, 앞의 이름으로 온 사람이 그 차례를 또 받지 않는다.
#[test]
fn a_turn_is_taken_once() {
    let mut room = three_seats();
    let mut a = join_as(&mut room, 1, "kim", "f1", "", 4096);
    let mut b = join_as(&mut room, 2, "lee", "f2", "", 4096);
    let (token, _) = welcome(&a.drain().0);
    let a = join_as(&mut room, 3, "park", "f1", &token, 4096);
    assert_eq!(host_heard_by(&mut b), 1);
    let _other = join_as(&mut room, 4, "kim", "f3", "", 4096);
    room.handle(Event::Leave { client: a.id });
    room.settle();
    assert_eq!(host_heard_by(&mut b), 2);
}

/// 대기실에서는 기다리지 않고 넘어가고, 나라를 바꾸거나 새로 고치고 돌아오면 되찾는다. 그사이에 새 판이 열렸어도 그렇다.
#[test]
fn a_host_comes_back_to_the_lobby_as_the_host() {
    let mut room = three_seats();
    let a = join_as(&mut room, 1, "kim", "f1", "", 4096);
    let mut b = join_as(&mut room, 2, "lee", "f2", "", 4096);
    room.handle(Event::Quit { client: a.id });
    room.settle();
    assert_eq!(host_heard_by(&mut b), 2);
    let a = join_as(&mut room, 3, "kim", "f3", "", 4096);
    assert_eq!(host_heard_by(&mut b), 3);

    room.handle(Event::Start { client: a.id });
    gone_for_long(&mut room, &a, FactionId::new(3).unwrap());
    room.handle(Event::Rematch { client: b.id });
    room.rematch().unwrap();
    room.settle();
    assert_eq!(host_heard_by(&mut b), 2);
    let _a = join_as(&mut room, 4, "kim", "f3", "", 4096);
    assert_eq!(host_heard_by(&mut b), 3);
}

/// 끝난 판에서도 기다리지 않고 넘어가고, 돌아오면 되찾는다.
#[test]
fn a_host_comes_back_to_an_ended_match_as_the_host() {
    let (mut room, mut a, mut b) = two_play();
    send(&mut room, &mut a, Order::Surrender).unwrap();
    room.tick().unwrap();
    room.settle();
    assert_eq!(last_status(&b.drain().0).phase, Phase::Ended);
    room.handle(Event::Leave { client: a.id });
    room.settle();
    assert_eq!(host_heard_by(&mut b), CRIMSON);
    let _a = join(&mut room, 3, "azure", "", 4096);
    assert_eq!(host_heard_by(&mut b), AZURE);
}

/// 끊긴 호스트를 기다리는 3초 안에 판이 끝나면 더 기다리지 않는다. 남은 사람이 곧바로 새 판을 열 수 있다.
#[test]
fn the_end_of_the_match_does_not_wait_for_the_host() {
    let (mut room, a, mut b) = two_play();
    room.handle(Event::Leave { client: a.id });
    room.settle();
    assert_eq!(host_heard_by(&mut b), AZURE);
    send(&mut room, &mut b, Order::Surrender).unwrap();
    room.tick().unwrap();
    room.settle();
    assert!(room.awaited().contains(&Place::first(azure())));
    let status = last_status(&b.drain().0);
    assert_eq!(
        (status.phase, status.host),
        (Phase::Ended, Some(Place::first(crimson())))
    );
    room.handle(Event::Rematch { client: b.id });
    assert!(room.rematch_wanted());
}

/// 서버를 껐다 켜면 누가 먼저였는지 모른다. 먼저 들어온 사람이 호스트다.
#[test]
fn after_a_restart_the_first_to_come_is_the_host() {
    let dir = match_dir();
    let mut room = sample_room(Some(dir.path().into()));
    let a = join(&mut room, 1, "azure", "", 4096);
    let _b = join(&mut room, 2, "crimson", "", 4096);
    room.handle(Event::Start { client: a.id });
    room.tick().unwrap();
    room.shutdown().unwrap();
    drop(room);
    let mut room = sample_room(Some(dir.path().into()));
    let mut b = join(&mut room, 3, "crimson", "", 4096);
    let _a = join(&mut room, 4, "azure", "", 4096);
    assert_eq!(host_heard_by(&mut b), CRIMSON);
}

/// 스스로 나간 사람의 자리는 빈자리다. 상대의 나라가 있어도 거기로 들어올 수 있으니, 새 판을 기다릴 까닭이 없다.
#[test]
fn a_seat_that_was_left_lets_a_newcomer_in() {
    let mut room = three_seats();
    let mut a = join_as(&mut room, 1, "kim", "f1", "", 4096);
    let b = join_as(&mut room, 2, "lee", "f2", "", 4096);
    room.handle(Event::SetOpponents {
        client: a.id,
        fill: true,
    });
    room.handle(Event::Start { client: a.id });
    room.settle();
    assert!(room.info().borrow().keeps_newcomers_out());
    room.set_newcomer(true);
    room.settle();
    assert!(last_status(&a.drain().0).newcomer);
    room.set_newcomer(true);
    room.settle();
    let again = a.drain().0;
    assert!(
        !again.iter().any(|m| matches!(m, Outgoing::Status(_))),
        "달라진 것이 없으면 보내지 않는다"
    );

    room.handle(Event::Quit { client: b.id });
    room.settle();
    assert!(!room.info().borrow().keeps_newcomers_out());
    assert!(!last_status(&a.drain().0).newcomer, "자리가 나면 바로");
}

/// 새 판을 열면 들어올 수 있는 사람만 들이지 못하는 것으로 본다: 시작한 판에 빈자리가 없고, 상대의 나라가 있을 때다.
/// 나간 호스트가 돌아올 자리를 두고 기다린다고 하지 않고, 새 판이 열리면 기다린다는 표시도 없어진다.
#[test]
fn a_newcomer_waits_only_for_what_a_new_match_would_give() {
    let mut room = sample_room(None);
    let keeps_out = |room: &Room| room.info().borrow().keeps_newcomers_out();
    let mut a = join(&mut room, 1, "azure", "", 4096);
    room.set_newcomer(true);
    room.settle();
    assert!(!keeps_out(&room) && !last_status(&a.drain().0).newcomer);
    room.handle(Event::Start { client: a.id });
    room.settle();
    assert!(!keeps_out(&room), "빈자리가 있다");

    room.handle(Event::Rematch { client: a.id });
    room.rematch().unwrap();
    room.handle(Event::SetOpponents {
        client: a.id,
        fill: true,
    });
    room.handle(Event::Start { client: a.id });
    room.settle();
    assert!(keeps_out(&room));
    a.drain();
    room.set_newcomer(true);
    room.settle();
    assert!(last_status(&a.drain().0).newcomer);
    room.handle(Event::Leave { client: a.id });
    room.settle();
    assert!(keeps_out(&room), "끊긴 사람의 자리는 권하지 않는다");
    let mut a = join(&mut room, 2, "azure", "", 4096);
    room.handle(Event::Rematch { client: a.id });
    room.rematch().unwrap();
    room.settle();
    assert!(!last_status(&a.drain().0).newcomer && !keeps_out(&room));
    let b = join(&mut room, 3, "crimson", "", 4096);
    room.handle(Event::Start { client: a.id });
    room.settle();
    assert!(
        !keeps_out(&room),
        "새 판을 열어도 사람의 나라는 비지 않는다"
    );
    drop(b);
}

/// 시작한 판을 `ticks`틱 돌린다. 호스트 하나가 들어와 시작한다.
fn run_ticks(room: &mut Room, ticks: u64) -> Client {
    let host = join(room, 1, "azure", "", 4096);
    room.handle(Event::Start { client: host.id });
    room.settle();
    for _ in 0..ticks {
        room.tick().unwrap();
        room.settle();
    }
    host
}

/// 명령 하나를 보내고 접수의 결과를 돌려준다.
fn send(room: &mut Room, client: &mut Client, order: Order) -> Result<(), RejectReason> {
    client.drain();
    room.handle(Event::Command {
        client: client.id,
        seq: 1,
        order: Some(order),
    });
    let (messages, _) = client.drain();
    match &messages[..] {
        [Outgoing::CommandResult { result, .. }] => *result,
        other => panic!("one result, not {other:?}"),
    }
}

/// 멈춘 동안 받은 차례의 명령은 앞의 것에 이어 접수한다. 틱이 지나면 그때의 상태에서 다시 본다.
/// 그렇게 남긴 짧은 명령뿐인 기록도 다시 열린다.
#[test]
fn orders_for_works_follow_those_before_and_survive_a_restart() {
    let dir = match_dir();
    let mut room = sample_room(Some(dir.path().to_path_buf()));
    let mut a = run_ticks(&mut room, 1);
    let ours = room.state().provinces.iter();
    let hub = ours
        .clone()
        .position(|p| p.controller == FactionId::new(AZURE) && p.hub > 0)
        .unwrap();
    let raise = Order::Raise {
        at: sim::ProvinceId::from_index(hub),
        unit_type: sim::UnitTypeId(0),
        army: None,
        count: 1,
        by: None,
    };
    let hold = Order::PauseWorks {
        works: vec![WorkId(1)],
        paused: true,
        by: None,
    };
    let unknown = Err(RejectReason::UnknownWork);
    assert_eq!(send(&mut room, &mut a, hold.clone()), unknown);
    assert_eq!(send(&mut room, &mut a, raise), Ok(()));
    assert_eq!(send(&mut room, &mut a, hold), Ok(()));
    // 보내기의 번호는 틱이 지나야 생긴다. 그래서 방금 건 것은 다음 틱부터 거둘 수 있다.
    let at = sim::ProvinceId::from_index(hub);
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let next = data::load(&data, "sample").unwrap().province(at).edges[0].to;
    let ship = Order::Send {
        path: vec![at, next],
        amount: 1000,
    };
    let recall = Order::CancelSends {
        sends: vec![sim::SendId(1)],
    };
    let no_send = Err(RejectReason::UnknownSend);
    assert_eq!(send(&mut room, &mut a, recall.clone()), no_send);
    assert_eq!(send(&mut room, &mut a, ship), Ok(()));
    assert_eq!(send(&mut room, &mut a, recall.clone()), no_send);
    room.tick().unwrap();
    assert_eq!(send(&mut room, &mut a, recall), Ok(()));
    let cancel = |id| Order::CancelWorks {
        works: vec![WorkId(id)],
        by: None,
    };
    assert_eq!(send(&mut room, &mut a, cancel(1)), Ok(()));
    room.tick().unwrap();
    // 접수할 때 있던 일(2번)이 그 뒤의 틱에서 끝났다. 접수한 장부가 남아 있으면 있는 줄 안다.
    // 허브의 재고로 놓을 수 있는 철도 한 변이다.
    let ends = (at.min(next), at.max(next));
    let mut rails = room.state().rails.iter();
    let level = rails.find(|r| (r.a, r.b) == ends).map_or(0, |r| r.level);
    let build = Order::BuildRail {
        route: vec![at, next],
        level: level + 1,
        by: None,
    };
    assert_eq!(send(&mut room, &mut a, build), Ok(()));
    room.tick().unwrap();
    while !room.state().factions[0].works.is_empty() {
        assert!(room.state().tick < 1000, "끝나지 않는 일");
        room.tick().unwrap();
    }
    assert_eq!(send(&mut room, &mut a, cancel(2)), unknown);

    let short = Order::Halt {
        division: DivisionId(1),
    };
    assert_eq!(send(&mut room, &mut a, short), Ok(()));
    for _ in 0..3 {
        room.tick().unwrap();
    }
    let (tick, hash) = (room.state().tick, room.state().hash());
    room.shutdown().unwrap();
    drop(room);
    let room = sample_room(Some(dir.path().to_path_buf()));
    assert_eq!((room.state().tick, room.state().hash()), (tick, hash));
}

/// 사단 300개의 진영 하나와, 멀리 떨어진 상대. 로그를 남긴다.
fn crowded(dir: &Path) -> (Room, World) {
    let mut world = grid(20, 20, 2, 0);
    for n in 0..300 {
        add_division(&mut world, 0, (n % 20) * 20 + n / 20 % 8, None);
    }
    let room = Room::open(RoomConfig {
        fill: false,
        search: Duration::ZERO,
        id: "m".into(),
        maps: Maps::only(world.clone(), Vec::new()),
        seed: 1,
        dir: Some(dir.to_path_buf()),
        hash_interval: 2,
        snapshot_interval: 4,
        speeds: vec![Duration::from_secs(3600)],
    })
    .unwrap();
    (room, world)
}

/// 거부될 명령을 쏟아부어 서버에 검사만 시키지 못한다. 한 틱에 512개를 넘으면 검사하지 않고 거부하고, 틱이 지나면
/// 다시 센다. 다른 진영의 몫과는 따로다.
#[test]
fn refused_commands_count_towards_a_limit_of_their_own() {
    let dir = match_dir();
    let (mut room, _) = crowded(dir.path());
    let mut a = join(&mut room, 1, "f1", "", 100_000);
    let mut b = join(&mut room, 2, "f2", "", 100_000);
    room.handle(Event::Start { client: a.id });
    room.settle();
    let nothing = Order::CancelWorks {
        works: Vec::new(),
        by: None,
    };
    for n in 0..512 {
        let refused = send(&mut room, &mut a, nothing.clone());
        assert!(refused.is_err(), "{n}");
        assert_ne!(refused, Err(RejectReason::QueueFull), "{n}");
    }
    let full = Err(RejectReason::QueueFull);
    assert_eq!(send(&mut room, &mut a, nothing.clone()), full);
    assert_ne!(send(&mut room, &mut b, nothing.clone()), full);
    room.tick().unwrap();
    assert_ne!(send(&mut room, &mut a, nothing), full);
}

/// 한 틱에 같은 사단에게 내린 이동과 정지는 마지막 것만 남는다. 그래서 멈춘 채 모든 사단의 길을
/// 수십 번 고쳐도 거부되지 않고, 사단 수만큼만 쌓인다. 나머지 명령의 상한은 그대로다.
#[test]
fn only_the_last_move_of_each_division_waits_for_the_tick() {
    let dir = match_dir();
    let (mut room, world) = crowded(dir.path());
    let host = join(&mut room, 1, "f1", "", 100_000);
    let mut a = host;
    room.handle(Event::Start { client: a.id });
    room.settle();
    let to = |room: &Room, id, at| {
        order_to(&world, room.state(), DivisionId(id), ProvinceId(at)).unwrap()
    };
    let shorter = Order::Assign {
        divisions: vec![DivisionId(1)],
        to: sim::Membership::Independent,
    };
    let first_of_all = Order::Halt {
        division: DivisionId(1),
    };
    assert_eq!(send(&mut room, &mut a, first_of_all), Ok(()));
    for n in 0..256 {
        assert_eq!(send(&mut room, &mut a, shorter.clone()), Ok(()), "{n}");
    }
    let full = Err(RejectReason::QueueFull);
    assert_eq!(send(&mut room, &mut a, shorter.clone()), full);
    for round in 0..40 {
        for id in 1..=300 {
            let order = to(&room, id, round * 7 % 400);
            assert_eq!(send(&mut room, &mut a, order), Ok(()), "{round} {id}");
        }
    }
    // 거부된 것은 앞선 것을 건드리지 않는다.
    let jump = Order::March {
        division: DivisionId(7),
        path: vec![ProvinceId(399)],
        afresh: false,
    };
    let refused = Err(RejectReason::InvalidRoute);
    assert_eq!(send(&mut room, &mut a, jump), refused);
    assert_eq!(send(&mut room, &mut a, shorter.clone()), full);
    let last: Vec<_> = (1..=300).map(|id| to(&room, id, 39 * 7)).collect();
    room.tick().unwrap();
    assert_eq!(
        send(&mut room, &mut a, shorter),
        Ok(()),
        "틱이 지나면 다시 센다"
    );
    room.tick().unwrap();
    let hash = room.state().hash();
    room.shutdown().unwrap();

    // 로그에는 남은 것만, 받은 차례로 있다. 그것만으로 같은 판이 다시 흐른다.
    let log = read_log(&dir.path().join(LOG_FILE)).unwrap();
    let (tick, limit) = (0, None);
    assert_eq!(log.records[0], Record::Limit { tick, limit });
    let Record::Commands { tick: 1, commands } = &log.records[1] else {
        panic!("{:?}", log.records[0]);
    };
    let orders: Vec<_> = commands.iter().map(|c| c.order.clone()).collect();
    assert_eq!(orders.len(), 256 + 300);
    assert_eq!(orders[256..], last);
    let replayed = persist::verify_dir(world, dir.path()).unwrap();
    assert_eq!(replayed.final_hash, hash);
}

/// 걷던 사단을 같은 틱에 다른 곳으로 보냈다가 되돌리면, 걸어온 만큼을 잃지 않는다. 처음부터 걸으라는
/// 이동을 거둔 때도 같다.
#[test]
fn a_move_taken_back_within_the_tick_keeps_the_way_walked() {
    let dir = match_dir();
    let (mut room, world) = crowded(dir.path());
    let mut a = join(&mut room, 1, "f1", "", 4096);
    room.handle(Event::Start { client: a.id });
    let to = |at| order_to(&world, room.state(), DivisionId(1), ProvinceId(at)).unwrap();
    let (there, elsewhere) = (to(3), to(60));
    let Order::March { division, path, .. } = there.clone() else {
        panic!("{there:?}");
    };
    let afresh = Order::March {
        division,
        path,
        afresh: true,
    };
    assert_eq!(send(&mut room, &mut a, there.clone()), Ok(()));
    for _ in 0..3 {
        room.tick().unwrap();
    }
    let step = room.state().divisions[0].progress / 3;
    assert!(step > 0);
    let halt = Order::Halt { division };
    for detour in [elsewhere, halt, afresh.clone()] {
        let walked = room.state().divisions[0].progress;
        assert_eq!(send(&mut room, &mut a, detour), Ok(()));
        assert_eq!(send(&mut room, &mut a, there.clone()), Ok(()));
        room.tick().unwrap();
        assert_eq!(room.state().divisions[0].progress, walked + step);
    }
    assert_eq!(send(&mut room, &mut a, afresh), Ok(()));
    room.tick().unwrap();
    assert_eq!(room.state().divisions[0].progress, step);
}

#[test]
fn shutdown_writes_a_snapshot_on_a_hash_tick() {
    let dir = match_dir();
    let mut room = sample_room(Some(dir.path().to_path_buf())); // 해시는 2틱, 스냅샷은 4틱마다
    let _host = run_ticks(&mut room, 6); // 틱 6은 해시가 있고 정기 스냅샷은 없다
    room.shutdown().unwrap();

    let newest = snapshot_files(&dir.path().join(SNAPSHOT_DIR))
        .iter()
        .map(|p| read_snapshot(p).unwrap().0.tick)
        .max();
    assert_eq!(newest, Some(6));
    let log = read_log(&dir.path().join(LOG_FILE)).unwrap();
    let hashes_at_6 = log
        .records
        .iter()
        .filter(|r| matches!(r, Record::Hash { tick: 6, .. }))
        .count();
    assert_eq!(hashes_at_6, 1);
}

/// 끝이 잘린 로그를 자르면, 잘린 틱의 스냅샷이 남을 수 있다. 복구는 그런 스냅샷에서
/// 시작하지도, 나중에 고르지도 않아야 한다.
#[test]
fn recovery_sets_aside_snapshots_newer_than_the_log() {
    let dir = match_dir();
    let mut room = sample_room(Some(dir.path().to_path_buf()));
    let _host = run_ticks(&mut room, 8);
    room.shutdown().unwrap(); // 로그: HASH 2, 4, 6, 8. 스냅샷: 4, 8

    let path = dir.path().join(LOG_FILE);
    let mut bytes = std::fs::read(&path).unwrap();
    const HASH_FRAME: usize = 4 + 1 + 8 + 32 + 4;
    let inside_hash_6 = bytes.len() - HASH_FRAME - 10; // 뒤의 HASH 8 다음에는 아무것도 없다
    bytes[inside_hash_6] ^= 1;
    std::fs::write(&path, bytes).unwrap();

    let mut room = sample_room(Some(dir.path().to_path_buf()));
    assert_eq!(room.state().tick, 4);
    let snapshots = dir.path().join(SNAPSHOT_DIR);
    let names: Vec<_> = snapshot_files(&snapshots)
        .iter()
        .map(|p| p.file_name().unwrap().to_owned())
        .collect();
    assert_eq!(names, ["000000000004.snap"]);
    assert!(snapshots.join("000000000008.snap.orphaned").exists());
    room.shutdown().unwrap();
}

/// 복구한 판은 시작한 판의 일시정지 상태로, 로그의 마지막 틱에서 연다.
#[test]
fn a_recovered_match_opens_paused_at_the_last_logged_tick() {
    let dir = match_dir();
    let mut room = sample_room(Some(dir.path().to_path_buf()));
    let _host = run_ticks(&mut room, 9);
    let hash = room.state().hash();
    room.shutdown().unwrap();

    let mut room = sample_room(Some(dir.path().to_path_buf()));
    assert_eq!(room.state().tick, 9);
    assert_eq!(room.state().hash(), hash);
    assert!(!room.is_running());
    let info = room.info().borrow().clone();
    assert_eq!(info.phase.name(), "RUNNING");
    room.shutdown().unwrap();

    // 다른 데이터로는 복구하지 않는다.
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let mut world = data::load(&data, "sample").unwrap();
    world.rules.economy.repair_cost += 1;
    let reopened = Room::open(RoomConfig {
        fill: false,
        search: Duration::ZERO,
        id: "m".into(),
        maps: Maps::only(world, Vec::new()),
        seed: 1,
        dir: Some(dir.path().to_path_buf()),
        hash_interval: 2,
        snapshot_interval: 4,
        speeds: vec![Duration::from_secs(1)],
    });
    assert!(reopened.is_err());
}

/// 거부 사유는 Go와 같은 순서로 정한다: 대기실이면 해석할 수 없는 명령도 `MATCH_NOT_STARTED`.
#[test]
fn a_malformed_command_in_the_lobby_is_not_started() {
    let mut room = sample_room(None);
    let mut a = join(&mut room, 1, "azure", "", 256);
    a.drain();
    let mut command_result = |room: &mut Room| {
        room.handle(Event::Command {
            client: a.id,
            seq: 1,
            order: None,
        });
        let (messages, _) = a.drain();
        messages.iter().find_map(|m| match m {
            Outgoing::CommandResult { result, .. } => Some(*result),
            _ => None,
        })
    };
    assert_eq!(
        command_result(&mut room),
        Some(Err(RejectReason::MatchNotStarted))
    );
    room.handle(Event::Start {
        client: ClientId(1),
    });
    room.settle();
    assert_eq!(
        command_result(&mut room),
        Some(Err(RejectReason::Malformed))
    );
}

/// 영속성을 끈 판도 간격과 배속을 검사한다(Go와 같다).
#[test]
fn settings_are_checked_without_persistence_too() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let open = |hash_interval, speeds: Vec<Duration>| {
        Room::open(RoomConfig {
            fill: false,
            search: Duration::ZERO,
            id: "m".into(),
            maps: Maps::only(data::load(&data, "sample").unwrap(), Vec::new()),
            seed: 1,
            dir: None,
            hash_interval,
            snapshot_interval: 4,
            speeds,
        })
        .is_ok()
    };
    let second = Duration::from_secs(1);
    assert!(!open(0, vec![second]));
    assert!(!open(3, vec![second]), "4 is not a multiple of 3");
    assert!(!open(2, vec![]));
    assert!(!open(2, vec![Duration::ZERO]));
    assert!(open(2, vec![second]));
}

/// 구버전의 마지막 명령을 현재 형식의 잘린 레코드로 판단해서 버리지 않는다.
#[test]
fn rejects_an_old_match_before_repairing_its_tail() {
    use std::io::Write;

    let dir = match_dir();
    let path = dir.path().join(LOG_FILE);
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let world = data::load(&data, "sample").unwrap();
    let header = persist::Header {
        sim_version: sim::SIM_VERSION - 1,
        match_id: "m".into(),
        scenario: world.scenario.clone(),
        seed: 1,
        data_hash: world.data_hash(),
    };
    persist::CommandLog::create(&path, &header)
        .unwrap()
        .sync()
        .unwrap();
    std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap()
        .write_all(&[1, 2, 3])
        .unwrap();
    let before = std::fs::read(&path).unwrap();
    assert!(matches!(
        persist::CommandLog::open(&path),
        Err(persist::PersistError::SimVersion { .. })
    ));
    assert_eq!(persist::read_header(&path).unwrap(), header);
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert!(matches!(
        persist::verify_dir(world.clone(), dir.path()),
        Err(persist::PersistError::SimVersion { .. })
    ));
    let opened = Room::open(RoomConfig {
        fill: false,
        search: Duration::ZERO,
        id: header.match_id,
        maps: Maps::only(world, Vec::new()),
        seed: 1,
        dir: Some(dir.path().to_owned()),
        hash_interval: 2,
        snapshot_interval: 4,
        speeds: vec![Duration::from_secs(1)],
    });
    assert!(matches!(
        opened,
        Err(server::storage::OpenError::OtherMatch { .. })
    ));
    assert_eq!(std::fs::read(path).unwrap(), before);
}

/// 시간이 다 되면 판이 끝난다: 결과가 모두에게 가고, 틱이 멈추고, 명령을 받지 않는다. 다시 열어도
/// 끝난 판이다.
#[test]
fn a_match_ends_with_its_time() {
    let dir = match_dir();
    let mut room = timed_room(Some(dir.path().to_path_buf()), Some(3));
    let mut a = run_ticks(&mut room, 2);
    let mut b = join(&mut room, 2, "crimson", "", 256);
    let (messages, _) = b.drain();
    let status = last_status(&messages);
    assert_eq!((status.phase, &status.result), (Phase::Running, &None));
    room.tick().unwrap();
    room.settle();

    assert!(!room.is_running());
    let (messages, _) = b.drain();
    assert!(
        matches!(messages[0], Outgoing::Delta(_)),
        "마지막 틱의 델타가 먼저다"
    );
    let status = last_status(&messages);
    assert_eq!(
        (status.phase, status.tick, status.paused),
        (Phase::Ended, 3, None)
    );
    let result = status.result.unwrap();
    assert_eq!(
        Some(&result.outcome),
        room.state().outcome(&world_of(Some(3))).as_ref()
    );
    assert_eq!(result.lost, [0, 0]);
    let stop = Order::Surrender;
    assert_eq!(send(&mut room, &mut a, stop), Err(RejectReason::MatchOver));
    room.handle(Event::SetPause {
        client: a.id,
        paused: true,
    });
    room.settle();
    assert_eq!(room.info().borrow().phase.name(), "ENDED");

    // 끝난 틱은 해시의 주기가 아니어도 기록된다. 서버가 갑자기 꺼져도(종료하지 않고 버린다) 그렇다.
    let hash = room.state().hash();
    drop(room);
    let mut room = timed_room(Some(dir.path().to_path_buf()), Some(3));
    assert_eq!((room.state().tick, room.state().hash()), (3, hash));
    assert!(!room.is_running());
    let mut late = join(&mut room, 3, "azure", "", 256);
    let (messages, _) = late.drain();
    let Outgoing::Welcome { status, .. } = &messages[0] else {
        panic!("the first message is {:?}", messages[0]);
    };
    assert_eq!(status.phase, Phase::Ended);
    assert_eq!(status.result.as_ref(), Some(&result));
}

fn world_of(time_limit: Option<u64>) -> sim::World {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let mut world = data::load(&data, "sample").unwrap();
    world.time_limit = time_limit;
    world
}

/// 항복은 다음 틱에 판을 끝낸다.
#[test]
fn surrender_is_a_command() {
    let mut room = sample_room(None);
    let mut a = run_ticks(&mut room, 1);
    let mut b = join(&mut room, 2, "crimson", "", 256);
    assert_eq!(send(&mut room, &mut a, Order::Surrender), Ok(()));
    room.settle();
    b.drain();
    assert!(room.is_running(), "틱에 적용된다");
    room.tick().unwrap();
    room.settle();
    let (messages, _) = b.drain();
    let status = last_status(&messages);
    assert_eq!(status.phase, Phase::Ended);
    let azure = FactionId::new(AZURE).unwrap();
    // 아무도 빼앗지 않은 여덟 칸은 주인 없이 남는다.
    let defeat = Defeat {
        cause: DefeatCause::Surrendered,
        heir: None,
        left: 8,
    };
    assert_eq!(status.defeats, [(azure, defeat)]);
    let winner = status.result.unwrap().outcome.winner;
    assert_eq!(winner, FactionId::new(CRIMSON));
}

/// 앞 판을 두고 한 말과 어느 판인지 밝히지 않은 말은 아무것도 바꾸지 않는다. 명령에는 까닭을 답한다. 같은 말도 이 판의 이름으로
/// 하면 듣는다.
#[test]
fn what_is_said_of_another_match_changes_nothing() {
    let mut room = timed_room(None, Some(3));
    let mut a = join(&mut room, 1, "azure", "", 256);
    let (_, this) = welcome(&a.drain().0);
    let client = a.id;
    // 말마다, 그 말을 들을 단계로 가 있게 한다. 앞의 말이 뒤의 말의 단계를 만든다.
    type Say = fn(ClientId) -> Event;
    let said: [(&str, Say); 7] = [
        ("limit", |client| Event::SetTimeLimit { client, ticks: 5 }),
        ("fill", |client| Event::SetOpponents { client, fill: true }),
        ("speed", |client| Event::SetSpeed { client, speed: 1 }),
        ("start", |client| Event::Start { client }),
        ("pause", |client| Event::SetPause {
            client,
            paused: true,
        }),
        ("surrender", |client| Event::Command {
            client,
            seq: 1,
            order: Some(Order::Surrender),
        }),
        ("rematch", |client| Event::Rematch { client }),
    ];
    let say = |room: &mut Room, match_key: &str, event: Event| {
        room.handle(Event::Said {
            match_key: match_key.into(),
            event: Box::new(event),
        });
        room.settle();
    };
    for (what, event) in said {
        if what == "rematch" {
            while room.info().borrow().phase != Phase::Ended {
                room.tick().unwrap();
                room.settle();
            }
        }
        a.drain();
        for match_key in ["", "the last one"] {
            say(&mut room, match_key, event(client));
            let (heard, _) = a.drain();
            let stale = Outgoing::CommandResult {
                seq: 1,
                result: Err(RejectReason::Stale),
                apply_tick: room.state().tick + 1,
            };
            let answer = if what == "surrender" {
                vec![stale]
            } else {
                Vec::new()
            };
            assert_eq!(heard, answer, "{what} of {match_key:?}");
            assert!(!room.rematch_wanted());
        }
        say(&mut room, &this, event(client));
        let heard = !a.drain().0.is_empty() || room.rematch_wanted();
        assert!(heard, "{what}");
    }
}

/// 끝난 판의 호스트가 새 판을 연다. 진영을 잡은 채로 처음부터 받고, 끝난 판의 기록은 옆에 남는다.
#[test]
fn the_host_opens_a_new_match() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join("m");
    let mut room = timed_room(Some(dir.clone()), Some(3));
    let mut a = run_ticks(&mut room, 2);
    let mut b = join(&mut room, 2, "crimson", "", 256);
    let ask = |room: &mut Room, client: &Client| {
        room.handle(Event::Rematch { client: client.id });
        room.rematch_wanted()
    };
    room.tick().unwrap();
    room.settle();
    assert!(!ask(&mut room, &b), "호스트가 아니다");
    let ended = room.state().hash();
    let first = [&mut a, &mut b].map(|client| welcome(&client.drain().0));

    assert!(ask(&mut room, &a));
    room.rematch().unwrap();
    room.settle();
    assert!(!room.rematch_wanted());
    assert!(!ask(&mut room, &a), "대기실에서는 열 것이 없다");
    assert_eq!((room.state().tick, room.state().seed), (0, 2));
    let mut views = Vec::new();
    let mut second = String::new();
    for (client, first) in [&mut a, &mut b].into_iter().zip(&first) {
        let (messages, closed) = client.drain();
        assert!(!closed);
        let (token, match_key) = welcome(&messages);
        assert_eq!(token, first.0, "자리를 잡은 채로 넘어간다");
        assert_ne!(match_key, first.1, "새 판이다");
        let [
            Outgoing::Welcome { status, .. },
            Outgoing::Snapshot { view, .. },
            ..,
        ] = &messages[..]
        else {
            panic!("a new match, not {messages:?}");
        };
        assert_eq!(
            (status.phase, status.tick, &status.result),
            (Phase::Lobby, 0, &None)
        );
        assert_eq!(view.tick, 0);
        views.push(view.clone());
        second = match_key;
    }

    // 새 판은 처음부터 돌고, 그 기록도 이어진다.
    room.handle(Event::Start { client: a.id });
    for _ in 0..2 {
        room.tick().unwrap();
        room.settle();
    }
    // 델타는 새 판의 스냅샷에 이어진다. 옛 판의 뷰와 견주면 안 된다.
    let world = world_of(Some(3));
    let sides = [(&mut a, AZURE), (&mut b, CRIMSON)];
    for ((client, side), mut view) in sides.into_iter().zip(views) {
        let (messages, _) = client.drain();
        for message in &messages {
            if let Outgoing::Delta(delta) = message {
                view.apply(delta);
            }
        }
        let faction = FactionId::new(side).unwrap();
        let now = view::View::build(&world, room.state(), faction);
        assert_eq!(view, now);
    }
    room.shutdown().unwrap();
    let report = persist::verify_dir(world.clone(), &dir).unwrap();
    assert_eq!((report.last_tick, report.header.seed), (2, 2));
    let kept = home.path().join("m.finished");
    let report = persist::verify_dir(world, &kept.join("0001")).unwrap();
    assert_eq!((report.last_tick, report.final_hash), (3, ended));

    // 다시 켠 방의 판은 같은 판이다. 둘째로 끝난 판은 첫째 옆에 남는다.
    let mut room = timed_room(Some(dir), Some(3));
    let mut c = join(&mut room, 9, "azure", "", 256);
    assert_eq!(welcome(&c.drain().0).1, second);
    room.handle(Event::SetPause {
        client: c.id,
        paused: false,
    });
    room.tick().unwrap();
    room.settle();
    assert!(ask(&mut room, &c));
    room.rematch().unwrap();
    assert!(kept.join("0002").join(LOG_FILE).exists());
    assert_eq!(room.state().seed, 3);
}

/// 호스트는 흐르던 판을 접고 새 판을 열 수 있다. 모두 나라를 그대로 잡고, 접은 판의 기록도 온전히 남는다.
#[test]
fn the_host_may_open_a_new_match_before_the_end() {
    let home = tempfile::tempdir().unwrap();
    let mut room = timed_room(Some(home.path().join("m")), None);
    let mut a = run_ticks(&mut room, 3);
    let mut b = join(&mut room, 2, "crimson", "", 256);
    let played = room.state().hash();
    room.handle(Event::Rematch { client: b.id });
    assert!(!room.rematch_wanted(), "호스트가 아니다");
    room.handle(Event::Rematch { client: a.id });
    assert!(room.rematch_wanted());
    room.rematch().unwrap();
    room.settle();
    for client in [&mut a, &mut b] {
        let (messages, closed) = client.drain();
        assert!(!closed);
        let status = last_status(&messages);
        assert_eq!((status.phase, status.players.len()), (Phase::Lobby, 2));
    }
    room.handle(Event::Start { client: a.id });
    room.tick().unwrap();
    room.shutdown().unwrap();
    let kept = home.path().join("m.finished").join("0001");
    let report = persist::verify_dir(world_of(None), &kept).unwrap();
    assert_eq!((report.last_tick, report.final_hash), (3, played));
}

/// 계획을 맡긴다.
fn keep(room: &mut Room, client: &Client, serial: u32, plans: &[u8]) {
    room.handle(Event::Keep {
        client: client.id,
        kept: Kept {
            serial,
            plans: plans.into(),
        },
        slot: None,
    });
}

/// 접속하며 돌려받은 계획의 번호와 내용.
fn kept(client: &mut Client) -> Option<(u32, Vec<u8>)> {
    match &client.drain().0[0] {
        Outgoing::Welcome { kept_plans, .. } => {
            kept_plans.as_ref().map(|k| (k.serial, k.plans.to_vec()))
        }
        other => panic!("the first message is {other:?}"),
    }
}

/// 맡긴 계획은 그 나라에 다시 앉는 접속만 돌려받는다. 자리에서 밀려난 접속이 뒤늦게 맡긴 것은 버린다.
#[test]
fn what_was_kept_goes_to_whoever_takes_the_seat_again() {
    let mut room = sample_room(None);
    let mut a = join(&mut room, 1, "azure", "", 256);
    let (messages, _) = a.drain();
    let (token, _) = welcome(&messages);
    let mut b = join(&mut room, 2, "crimson", "", 256);
    assert_eq!(kept(&mut b), None);
    keep(&mut room, &a, 1, b"first");
    keep(&mut room, &a, 2, b"second");

    let mut again = join(&mut room, 3, "azure", &token, 256);
    assert_eq!(kept(&mut again), Some((2, b"second".to_vec())));
    keep(&mut room, &a, 3, b"late");
    room.handle(Event::Leave { client: again.id });
    room.settle();
    let mut other = join(&mut room, 4, "azure", "", 256);
    assert_eq!(kept(&mut other), Some((2, b"second".to_vec())));

    room.handle(Event::Leave { client: b.id });
    let mut b = join(&mut room, 5, "crimson", "", 256);
    assert_eq!(kept(&mut b), None, "상대의 것은 보이지 않는다");
}

/// 서버를 껐다 켜도 남는다. 새 판은 비어 있고, 끝난 판의 것은 그 판과 함께 옮겨진다.
#[test]
fn what_was_kept_stays_with_its_match() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join("m");
    let open = || timed_room(Some(dir.clone()), Some(2));
    // 앞의 것을 쓰고 쉬는 동안에 온 것도, 닫을 때 마저 쓴다.
    let twice = |room: &mut Room, a: &Client, serial, plans: &[u8]| {
        keep(room, a, serial - 1, b"before");
        std::thread::sleep(Duration::from_millis(30));
        keep(room, a, serial, plans);
    };
    let mut room = open();
    let a = run_ticks(&mut room, 1);
    twice(&mut room, &a, 7, b"plans");
    room.shutdown().unwrap();

    let mut room = open();
    let mut a = join(&mut room, 1, "azure", "", 4096);
    assert_eq!(kept(&mut a), Some((7, b"plans".to_vec())));
    room.tick().unwrap();
    twice(&mut room, &a, 9, b"last");
    room.handle(Event::Rematch { client: a.id });
    room.rematch().unwrap();
    let (messages, _) = a.drain();
    let opened = messages.iter().rev().find_map(|m| match m {
        Outgoing::Welcome { kept_plans, .. } => Some(kept_plans.clone()),
        _ => None,
    });
    assert_eq!(opened, Some(None), "새 판은 비어 있다");
    keep(&mut room, &a, 1, b"new");
    room.shutdown().unwrap();

    let finished = home.path().join("m.finished/0001/plans/1");
    let bytes = std::fs::read(&finished).unwrap();
    assert!(bytes.ends_with(b"last"));
    let current = dir.join("plans/1");
    assert!(std::fs::read(&current).unwrap().ends_with(b"new"));

    // 다른 판의 것이나 망가진 것은 없는 것과 같다. 그래도 방은 열린다.
    let mut torn = std::fs::read(&current).unwrap();
    *torn.last_mut().unwrap() ^= 1;
    for wrong in [&bytes[..], &torn, b"", &[0; 40]] {
        std::fs::write(&current, wrong).unwrap();
        let mut room = open();
        let mut a = join(&mut room, 1, "azure", "", 256);
        assert_eq!(kept(&mut a), None);
        room.shutdown().unwrap();
    }
}

/// 새 판을 열다가 어느 순간에 꺼져도, 다시 켜면 끝난 판이거나 온전한 새 판이다.
#[test]
fn a_crash_while_opening_a_new_match_loses_nothing() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join("m");
    let next = home.path().join("m.next");
    let mut room = timed_room(Some(dir.clone()), Some(3));
    run_ticks(&mut room, 3);
    let ended = room.state().hash();
    room.shutdown().unwrap();

    // 새 로그를 쓰다 말았다: 자리만 만들었거나, 헤더가 잘렸거나, 파일의 길이만 남고 내용이 0이다.
    // 잃을 것이 없으니 치우고 끝난 판을 연다.
    let start = new_log(&dir, |_| {});
    let blank = [&start[..20], &[0; 30]].concat();
    for half in [None, Some(&start[..0]), Some(&start[..30]), Some(&blank)] {
        std::fs::create_dir(&next).unwrap();
        if let Some(half) = half {
            std::fs::write(next.join(LOG_FILE), half).unwrap();
        }
        let mut room = timed_room(Some(dir.clone()), Some(3));
        assert_eq!(room.state().hash(), ended);
        assert!(!next.exists());
        room.shutdown().unwrap();
    }

    // 끝난 판을 옮기지 못했다: 그때 새 로그는 이미 다 쓰여 있고, 끝난 판도 그대로다.
    let shelf = home.path().join("m.finished");
    std::fs::write(&shelf, b"in the way").unwrap();
    let mut room = timed_room(Some(dir.clone()), Some(3));
    room.rematch().unwrap_err();
    drop(room);
    let written = persist::read_header(&next.join(LOG_FILE)).unwrap();
    assert_eq!(written.seed, 2);
    let mut room = timed_room(Some(dir.clone()), Some(3));
    assert_eq!(room.state().hash(), ended);
    room.shutdown().unwrap();
    std::fs::remove_file(&shelf).unwrap();

    // 끝난 판을 옮긴 다음에 꺼졌다: 시드가 하나 오른 새 판이 열린다.
    std::fs::create_dir(&next).unwrap();
    std::fs::write(
        next.join(LOG_FILE),
        new_log(&dir, |header| header.seed += 1),
    )
    .unwrap();
    std::fs::create_dir(&shelf).unwrap();
    std::fs::rename(&dir, shelf.join("0001")).unwrap();
    let mut room = timed_room(Some(dir), Some(3));
    assert_eq!((room.state().tick, room.state().seed), (0, 2));
    assert!(!next.exists());
    room.shutdown().unwrap();
}

/// 방의 디렉토리를 열거나 옮기면 그 이름이 든 디렉토리도 디스크에 내리고, 내리지 못하면 오류다.
/// 읽을 권한이 없는 디렉토리에서는 이름은 바꿀 수 있지만 내릴 수 없다.
#[cfg(unix)]
#[test]
fn opening_and_moving_a_match_sync_the_directory_its_name_is_in() {
    use server::storage::Storage;
    use std::fs::{Permissions, set_permissions};
    use std::os::unix::fs::PermissionsExt;

    let readable = |dir: &Path, yes: bool| {
        let mode = if yes { 0o700 } else { 0o300 };
        set_permissions(dir, Permissions::from_mode(mode)).unwrap();
        assert_eq!(std::fs::File::open(dir).is_ok(), yes, "root reads all");
    };
    let failed_at = |error: &persist::PersistError, dir: &Path| {
        assert!(
            matches!(error, persist::PersistError::SyncDir { dir: at, .. } if at == dir),
            "{error}"
        );
    };

    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join("m");
    let mut room = timed_room(Some(dir.clone()), Some(3));
    run_ticks(&mut room, 3);

    // 끝난 판을 옮긴 자리를 내리지 못했다. 새 로그는 이미 다 쓰여 있다.
    let shelf = home.path().join("m.finished");
    std::fs::create_dir(&shelf).unwrap();
    readable(&shelf, false);
    let error = room.rematch().unwrap_err();
    readable(&shelf, true);
    failed_at(&error, &shelf);
    drop(room);
    assert!(shelf.join("0001").join(LOG_FILE).exists() && !dir.exists());

    // 다시 켜면 새 판이다.
    let mut room = timed_room(Some(dir.clone()), Some(3));
    assert_eq!((room.state().tick, room.state().seed), (0, 2));
    room.shutdown().unwrap();

    // 있는 판을 열 때에도 그 이름을 한 번 내린다.
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let mut world = data::load(&data, "sample").unwrap();
    world.time_limit = Some(3);
    readable(home.path(), false);
    let opened = Room::open(RoomConfig {
        fill: false,
        search: Duration::ZERO,
        id: "m".into(),
        maps: Maps::only(world, Vec::new()),
        seed: 1,
        dir: Some(dir),
        hash_interval: 2,
        snapshot_interval: 4,
        speeds: vec![Duration::from_secs(3600)],
    });
    readable(home.path(), true);
    match opened.err() {
        Some(OpenError::Persist(error)) => failed_at(&error, home.path()),
        other => panic!("{other:?}"),
    }

    // 판의 이름을 적은 파일도 그렇다.
    let fresh = home.path().join("k");
    let world = data::load(&data, "sample").unwrap();
    let header = persist::Header {
        sim_version: sim::SIM_VERSION,
        match_id: "k".into(),
        scenario: world.scenario.clone(),
        seed: 1,
        data_hash: world.data_hash(),
    };
    let mut engine = sim::Engine::new(world);
    let (storage, state, _) = Storage::open(&fresh, header, &[], &mut engine, 2, 4).unwrap();
    readable(&fresh, false);
    let error = storage.match_key("key".into()).unwrap_err();
    readable(&fresh, true);
    failed_at(&error, &fresh);
    assert_eq!(storage.match_key("other".into()).unwrap(), "key");
    storage.shutdown(&state).unwrap();
}

/// 방 `dir`의 헤더를 `change`로 고쳐 쓴, 레코드가 없는 새 로그의 바이트.
fn new_log(dir: &Path, change: impl FnOnce(&mut persist::Header)) -> Vec<u8> {
    let mut header = persist::read_header(&dir.join(LOG_FILE)).unwrap();
    change(&mut header);
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join(LOG_FILE);
    drop(persist::CommandLog::create(&path, &header).unwrap());
    std::fs::read(path).unwrap()
}

/// 새 판을 미리 써 두는 자리에 잃을 것이 있으면, 같은 이름의 판이어도 지우지도 이어받지도 않고
/// 그 자리를 적고 멈춘다.
#[test]
fn a_record_in_the_way_is_left_alone() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join("m");
    let next = home.path().join("m.next");
    let mut room = timed_room(Some(dir.clone()), Some(3));
    run_ticks(&mut room, 3);
    room.shutdown().unwrap();
    drop(room);

    let fresh = new_log(&dir, |_| {});
    // 이름에 점을 받던 때의 방이다.
    let other_match = new_log(&dir, |h| h.match_id = "m.next".into());
    let other_map = new_log(&dir, |h| h.scenario = "europe".into());
    let other_data = new_log(&dir, |h| h.data_hash.0[0] ^= 1);
    let other_rules = new_log(&dir, |h| h.sim_version -= 1);
    // 레코드가 하나 있다. 그 레코드가 망가졌어도 있는 것이다.
    let played = std::fs::read(dir.join(LOG_FILE)).unwrap();
    let damaged = [&fresh[..], b"half"].concat();
    let in_the_way = [
        vec![(LOG_FILE, other_match)],
        vec![(LOG_FILE, other_map)],
        vec![(LOG_FILE, other_data)],
        vec![(LOG_FILE, other_rules)],
        vec![(LOG_FILE, played)],
        vec![(LOG_FILE, damaged)],
        vec![(LOG_FILE, b"half".to_vec())],
        vec![(LOG_FILE, fresh.clone()), ("match.key", b"k".to_vec())],
        vec![(LOG_FILE, fresh[..30].to_vec()), ("notes", Vec::new())],
        vec![("notes", Vec::new())],
    ];
    for files in in_the_way {
        std::fs::create_dir(&next).unwrap();
        for (name, bytes) in &files {
            std::fs::write(next.join(name), bytes).unwrap();
        }
        let untouched = || {
            let same = |(name, bytes): &(&str, Vec<u8>)| {
                std::fs::read(next.join(name)).is_ok_and(|now| now == *bytes)
            };
            files.iter().all(same) && std::fs::read_dir(&next).unwrap().count() == files.len()
        };
        let what = files.iter().map(|f| f.0).collect::<Vec<_>>();
        let refused = |error: String| {
            let says = error.contains("m.next") && error.contains("move the directory away");
            assert!(says, "{what:?}: {error}");
            assert!(untouched(), "{what:?}: {error}");
        };
        refused(
            open_named("m", Some(dir.clone()))
                .err()
                .unwrap()
                .to_string(),
        );
        assert!(dir.join(LOG_FILE).exists());

        // 방의 디렉토리가 없어도 제 것으로 삼지 않는다.
        let away = home.path().join("away");
        std::fs::rename(&dir, &away).unwrap();
        refused(
            open_named("m", Some(dir.clone()))
                .err()
                .unwrap()
                .to_string(),
        );
        assert!(!dir.exists());
        std::fs::rename(&away, &dir).unwrap();

        // 판이 도는 동안에 생겼어도 그렇다.
        let aside = home.path().join("aside");
        std::fs::rename(&next, &aside).unwrap();
        let mut room = timed_room(Some(dir.clone()), Some(3));
        std::fs::rename(&aside, &next).unwrap();
        refused(room.rematch().unwrap_err().to_string());
        drop(room);
        std::fs::remove_dir_all(&next).unwrap();
    }

    // 디렉토리가 아닌 것도, 로그의 이름을 한 디렉토리도 모르는 것이다.
    std::fs::write(&next, b"notes").unwrap();
    open_named("m", Some(dir.clone())).err().unwrap();
    assert_eq!(std::fs::read(&next).unwrap(), b"notes");
    std::fs::remove_file(&next).unwrap();
    std::fs::create_dir_all(next.join(LOG_FILE)).unwrap();
    open_named("m", Some(dir)).err().unwrap();
    assert!(next.join(LOG_FILE).exists());
}

/// 방의 이름은 그대로 디렉토리의 이름이 된다. 다른 자리를 가리키거나 `.next`와 겹칠 수 없다.
#[test]
fn a_match_name_is_a_plain_directory_name() {
    let home = tempfile::tempdir().unwrap();
    let vars = home.path().join("var");
    for name in ["", ".", "..", "../m", "a/b", "a\\b", "m.next", "m 1", "방"] {
        for dir in [None, Some(vars.join(name))] {
            let error = open_named(name, dir).err();
            assert!(matches!(error, Some(OpenError::Config(_))), "{name:?}");
        }
    }
    assert_eq!(std::fs::read_dir(home.path()).unwrap().count(), 0);
    open_named("Winter_2-b", Some(vars.join("Winter_2-b"))).unwrap();
}

fn open_named(id: &str, dir: Option<PathBuf>) -> Result<Room, OpenError> {
    Room::open(RoomConfig {
        fill: false,
        search: Duration::ZERO,
        id: id.into(),
        maps: Maps::only(world_of(Some(3)), Vec::new()),
        seed: 1,
        dir,
        hash_interval: 2,
        snapshot_interval: 4,
        speeds: vec![Duration::from_secs(3600)],
    })
}

/// 제한 시간이 있는 판은 배속 2로 열리고, 새 판도 그렇다. 없는 판은 1이다.
#[test]
fn a_timed_match_opens_at_the_speed_its_length_is_meant_for() {
    let speed = |room: &mut Room, id: u64| {
        let mut client = join(room, id, "azure", "", 256);
        let (messages, _) = client.drain();
        (client.id, last_status(&messages).speed)
    };
    let open = |time_limit| {
        Room::open(RoomConfig {
            fill: false,
            search: Duration::ZERO,
            id: "m".into(),
            maps: Maps::only(world_of(time_limit), Vec::new()),
            seed: 1,
            dir: None,
            hash_interval: 2,
            snapshot_interval: 4,
            speeds: vec![Duration::from_secs(3600); 3],
        })
        .unwrap()
    };
    assert_eq!(speed(&mut open(None), 1).1, 1);
    let mut room = open(Some(1));
    let (client, first) = speed(&mut room, 1);
    assert_eq!(first, 2);
    room.handle(Event::SetSpeed { client, speed: 3 });
    room.handle(Event::Start { client });
    room.tick().unwrap();
    room.rematch().unwrap();
    room.settle();
    room.handle(Event::Leave { client });
    assert_eq!(speed(&mut room, 2).1, 2);
}

fn limit(room: &mut Room, client: &Client, ticks: u64) {
    let client = client.id;
    room.handle(Event::SetTimeLimit { client, ticks });
    if room.limit_unsaved() {
        room.save_time_limit().unwrap();
    }
    room.settle();
}

/// 제한 시간은 호스트가 대기실에서만 고른다. 생산량이 공개되는지가 달라지므로 모두에게 스냅샷을 다시 보낸다.
#[test]
fn the_host_picks_the_time_limit_in_the_lobby() {
    let mut room = Room::open(RoomConfig {
        fill: false,
        search: Duration::ZERO,
        id: "m".into(),
        maps: Maps::only(world_of(None), Vec::new()),
        seed: 1,
        dir: None,
        hash_interval: 2,
        snapshot_interval: 4,
        speeds: vec![Duration::from_secs(3600); 3],
    })
    .unwrap();
    let mut a = join(&mut room, 1, "azure", "", 256);
    let mut b = join(&mut room, 2, "crimson", "", 256);
    for client in [&mut a, &mut b] {
        assert_eq!(last_status(&client.drain().0).time_limit, None);
    }
    let code = |client: &mut Client| match &client.drain().0[..] {
        [Outgoing::Error(error)] => (error.code, error.fatal),
        other => panic!("{other:?}"),
    };
    limit(&mut room, &b, 3);
    assert_eq!(code(&mut b), (ErrorCode::NotHost, false));
    limit(&mut room, &a, 1_000_001);
    assert_eq!(code(&mut a), (ErrorCode::InvalidTimeLimit, false));
    limit(&mut room, &a, 0); // 그대로다
    assert!(a.drain().0.is_empty());

    limit(&mut room, &a, 3);
    for client in [&mut a, &mut b] {
        let (messages, _) = client.drain();
        let [Outgoing::Snapshot { view, .. }, Outgoing::Status(status)] = &messages[..] else {
            panic!("{messages:?}")
        };
        assert_eq!(view.scores.len(), 2);
        // 판의 길이에 맞는 배속도 따라간다.
        assert_eq!((status.time_limit, status.speed), (Some(3), 2));
    }
    limit(&mut room, &a, 0);
    let (messages, _) = b.drain();
    let Outgoing::Snapshot { view, .. } = &messages[0] else {
        panic!("{messages:?}")
    };
    assert!(view.scores.is_empty(), "제한이 없으면 견줄 것이 없다");
    assert_eq!(last_status(&messages).speed, 1);
    // 호스트가 고른 배속은 건드리지 않는다.
    let client = a.id;
    room.handle(Event::SetSpeed { client, speed: 3 });
    limit(&mut room, &a, 3);
    assert_eq!(last_status(&b.drain().0).speed, 3);

    // 시작한 판의 제한 시간은 바꾸지 못하고, 고른 틱에 끝난다. 새 판도 고른 값으로 열린다.
    room.handle(Event::Start { client });
    limit(&mut room, &a, 0);
    assert_eq!(last_status(&b.drain().0).time_limit, Some(3));
    for _ in 0..3 {
        assert!(room.is_running());
        room.tick().unwrap();
    }
    assert!(!room.is_running());
    room.rematch().unwrap();
    room.settle();
    assert_eq!(last_status(&b.drain().0).time_limit, Some(3));
    limit(&mut room, &a, 5);
    assert_eq!(last_status(&b.drain().0).time_limit, Some(5));
}

/// 고른 제한 시간은 판의 기록에 남는다. 서버를 껐다 켜도, 로그를 처음부터 다시 돌려도 그때 끝난다.
#[test]
fn the_picked_time_limit_outlives_the_server() {
    for (scenario, picked, last) in [(Some(3), 0, 9), (Some(3), 7, 7), (None, 5, 5)] {
        let dir = match_dir();
        let open = || timed_room(Some(dir.path().to_path_buf()), scenario);
        let mut room = open();
        let a = join(&mut room, 1, "azure", "", 256);
        limit(&mut room, &a, picked);
        // 시작하기 전에 꺼져도 고른 것은 남는다.
        room.shutdown().unwrap();
        let mut room = open();
        let mut a = join(&mut room, 1, "azure", "", 256);
        let status = last_status(&a.drain().0);
        assert_eq!(status.phase, Phase::Lobby);
        assert_eq!(status.time_limit, (picked != 0).then_some(picked));
        room.handle(Event::Start { client: a.id });
        for _ in 0..4 {
            room.tick().unwrap();
        }
        room.shutdown().unwrap();

        let mut room = open();
        assert_eq!(room.state().tick, 4, "{scenario:?}, {picked}");
        let mut a = join(&mut room, 2, "azure", "", 256);
        let status = last_status(&a.drain().0);
        assert_eq!(status.phase, Phase::Running);
        assert_eq!(status.time_limit, (picked != 0).then_some(picked));
        for _ in 4..last {
            room.tick().unwrap();
        }
        room.settle();
        let over = room.info().borrow().phase == Phase::Ended;
        assert_eq!(over, picked != 0);
        room.shutdown().unwrap();
        let report = persist::verify_dir(world_of(scenario), dir.path()).unwrap();
        assert_eq!(report.last_tick, last);

        // 다음 판은 앞 판의 것으로 열리고, 그 대기실에서 꺼져도 그렇다.
        if picked != 0 {
            let mut room = open();
            room.rematch().unwrap();
            room.shutdown().unwrap();
            let mut room = open();
            let mut a = join(&mut room, 3, "azure", "", 256);
            let status = last_status(&a.drain().0);
            assert_eq!(status.phase, Phase::Lobby);
            assert_eq!(status.time_limit, Some(picked));
        }
    }
}

/// 적어 둔 것을 읽을 수 없으면 짐작하지 않고 열지 않는다.
#[test]
fn a_damaged_time_limit_stops_the_room_from_opening() {
    let dir = match_dir();
    let mut room = timed_room(Some(dir.path().to_path_buf()), None);
    let _a = run_ticks(&mut room, 2);
    room.shutdown().unwrap();
    std::fs::write(dir.path().join("time-limit"), "soon").unwrap();
    let error = persist::verify_dir(world_of(None), dir.path()).unwrap_err();
    assert!(
        matches!(error, persist::PersistError::TimeLimit(_)),
        "{error}"
    );
    let opened = Room::open(RoomConfig {
        fill: false,
        search: Duration::ZERO,
        id: "m".into(),
        maps: Maps::only(world_of(None), Vec::new()),
        seed: 1,
        dir: Some(dir.path().to_path_buf()),
        hash_interval: 2,
        snapshot_interval: 4,
        speeds: vec![Duration::from_secs(3600)],
    });
    let error = opened.err().unwrap().to_string();
    assert!(error.contains("time-limit"), "{error}");
}

/// 제한 시간이 없는 샘플 판에서 호스트가 `picked`를 고르고 `ticks`틱을 둔 다음 서버를 내린 기록.
fn recorded_match(picked: Option<u64>, ticks: u64) -> MatchDir {
    let dir = match_dir();
    let mut room = sample_room(Some(dir.path().to_path_buf()));
    let a = join(&mut room, 1, "azure", "", 256);
    if let Some(picked) = picked {
        limit(&mut room, &a, picked);
    }
    room.handle(Event::Start { client: a.id });
    for _ in 0..ticks {
        room.tick().unwrap();
    }
    room.shutdown().unwrap();
    dir
}

/// 기록을 처음부터 다시 돌리는 것과 방을 다시 여는 것. 둘은 늘 같은 말을 해야 한다.
fn check_and_open(
    dir: &Path,
) -> (
    Result<persist::Report, PersistError>,
    Result<Room, OpenError>,
) {
    let opened = Room::open(RoomConfig {
        fill: false,
        search: Duration::ZERO,
        id: "m".into(),
        maps: Maps::only(world_of(None), Vec::new()),
        seed: 1,
        dir: Some(dir.to_path_buf()),
        hash_interval: 2,
        snapshot_interval: 4,
        speeds: vec![Duration::from_secs(3600)],
    });
    (persist::verify_dir(world_of(None), dir), opened)
}

/// 둘 다 거부하고, 까닭에 `says`가 모두 들어 있는가.
fn assert_refused(dir: &Path, says: &[&str]) {
    let (checked, opened) = check_and_open(dir);
    let (checked, opened) = (checked.unwrap_err(), opened.err().unwrap());
    for error in [checked.to_string(), opened.to_string()] {
        assert!(says.iter().all(|s| error.contains(s)), "{error}");
    }
}

fn phase(room: &Room) -> Phase {
    room.info().borrow().phase
}

/// 제한 시간을 로그에 적지 않던 때의 기록으로 바꾼다.
fn forget_the_limit(dir: &Path) {
    let path = dir.join(LOG_FILE);
    let log = read_log(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    let mut old = CommandLog::create(&path, &log.header).unwrap();
    for record in &log.records {
        if !matches!(record, Record::Limit { .. }) {
            old.append(record).unwrap();
        }
    }
    old.sync().unwrap();
}

/// 따로 적어 둔 제한 시간을 고쳐도 끝난 판이 다시 열리지 않는다. 기록과 어긋난다고 말하고 멈춘다.
#[test]
fn a_changed_time_limit_does_not_bring_a_finished_match_back() {
    let dir = recorded_match(Some(5), 5);
    let file = dir.path().join("time-limit");
    let (checked, opened) = check_and_open(dir.path());
    assert_eq!(checked.unwrap().limit_from, LimitFrom::Log);
    assert_eq!(phase(&opened.unwrap()), Phase::Ended);

    std::fs::write(&file, "7\n").unwrap();
    assert_refused(dir.path(), &["time-limit", "says 7 ticks", "says 5"]);

    // 파일이 없어도 기록만으로 그 값이다.
    std::fs::remove_file(&file).unwrap();
    let (checked, opened) = check_and_open(dir.path());
    assert_eq!(checked.unwrap().limit_from, LimitFrom::Log);
    let room = opened.unwrap();
    assert_eq!(room.world().time_limit, Some(5));
    assert_eq!(phase(&room), Phase::Ended);
}

/// 제한 시간을 적지 않던 때의 기록도 그때처럼 열리고, 그렇다고 말한다. 이어 돌린 다음부터는 지켜진다.
#[test]
fn a_log_from_before_time_limits_were_recorded_goes_on_and_gets_one() {
    for (picked, from) in [(Some(9), LimitFrom::File), (None, LimitFrom::Scenario)] {
        let dir = recorded_match(picked, 4);
        forget_the_limit(dir.path());
        for _ in 0..2 {
            // 열기만 해서는 적지 않는다.
            let (checked, opened) = check_and_open(dir.path());
            assert_eq!(checked.unwrap().limit_from, from);
            let room = opened.unwrap();
            assert_eq!((room.state().tick, phase(&room)), (4, Phase::Running));
            assert_eq!(room.world().time_limit, picked);
        }
        let mut room = check_and_open(dir.path()).1.unwrap();
        room.tick().unwrap();
        room.shutdown().unwrap();
        let log = read_log(&dir.path().join(LOG_FILE)).unwrap();
        let limits: Vec<_> = log.records.iter().filter(|r| r.kind() == "LIMIT").collect();
        let limit = picked;
        assert_eq!(limits, [&Record::Limit { tick: 4, limit }]);
        let (checked, opened) = check_and_open(dir.path());
        assert_eq!(checked.unwrap().limit_from, LimitFrom::Log);
        assert_eq!(opened.unwrap().world().time_limit, picked);
        std::fs::write(dir.path().join("time-limit"), "6").unwrap();
        assert_refused(dir.path(), &["says 6 ticks"]);
    }
}

/// 한 기록이 제한 시간을 둘로 말하면 열지 않는다. 같은 말이면 괜찮다.
#[test]
fn a_log_with_two_time_limits_is_refused() {
    for (second, fits) in [(Some(9), true), (Some(6), false), (None, false)] {
        let dir = recorded_match(Some(9), 4);
        let mut log = CommandLog::open(&dir.path().join(LOG_FILE)).unwrap().log;
        log.append_limit(4, second).unwrap();
        log.sync().unwrap();
        if fits {
            let (checked, opened) = check_and_open(dir.path());
            assert!(checked.is_ok() && opened.is_ok());
        } else {
            assert_refused(dir.path(), &["LIMIT record at tick 4", "goes by 9"]);
        }
    }
}

/// 시작하자마자 꺼져 한 틱도 남지 않았으면 대기실로 열린다. 거기서 다시 고른 제한 시간이 이 판의 것이다.
#[test]
fn a_match_that_lost_its_first_ticks_may_pick_its_time_limit_again() {
    let dir = match_dir();
    let mut room = sample_room(Some(dir.path().to_path_buf()));
    let a = join(&mut room, 1, "azure", "", 256);
    limit(&mut room, &a, 5);
    room.handle(Event::Start { client: a.id });
    room.tick().unwrap();
    drop(room); // 내리지 않고 꺼졌다
    let log = read_log(&dir.path().join(LOG_FILE)).unwrap();
    let tick = 0;
    let limit_5 = Record::Limit {
        tick,
        limit: Some(5),
    };
    assert_eq!(log.records, [limit_5]);

    let mut room = sample_room(Some(dir.path().to_path_buf()));
    assert_eq!((phase(&room), room.state().tick), (Phase::Lobby, 0));
    assert_eq!(room.world().time_limit, Some(5));
    let a = join(&mut room, 1, "azure", "", 256);
    limit(&mut room, &a, 3);
    room.handle(Event::Start { client: a.id });
    for _ in 0..3 {
        room.tick().unwrap();
    }
    room.shutdown().unwrap();
    let (checked, opened) = check_and_open(dir.path());
    assert_eq!(checked.unwrap().last_tick, 3);
    assert_eq!(phase(&opened.unwrap()), Phase::Ended);
}

/// 해시 주기가 서버의 기본값(24)인 샘플 판을 연다.
fn open_hourly(dir: &Path, world: World) -> Result<Room, OpenError> {
    Room::open(RoomConfig {
        fill: false,
        search: Duration::ZERO,
        id: "m".into(),
        maps: Maps::only(world, Vec::new()),
        seed: 1,
        dir: Some(dir.to_path_buf()),
        hash_interval: 24,
        snapshot_interval: 720,
        speeds: vec![Duration::from_secs(3600)],
    })
}

/// 호스트가 `picked`를 고르고 `ticks`틱을 둔 뒤 서버를 내린 기록.
fn hourly_match(picked: u64, ticks: u64) -> MatchDir {
    let dir = match_dir();
    let mut room = open_hourly(dir.path(), world_of(None)).unwrap();
    let a = join(&mut room, 1, "azure", "", 256);
    limit(&mut room, &a, picked);
    room.handle(Event::Start { client: a.id });
    for _ in 0..ticks {
        room.tick().unwrap();
    }
    room.shutdown().unwrap();
    dir
}

fn log_bytes(dir: &Path) -> Vec<u8> {
    std::fs::read(dir.join(LOG_FILE)).unwrap()
}

/// 머리의 숫자만 바꾼다.
fn set_digit(dir: &Path, digit: u8) -> Vec<u8> {
    let mut bytes = log_bytes(dir);
    bytes[5] = digit;
    std::fs::write(dir.join(LOG_FILE), &bytes).unwrap();
    bytes
}

/// `LIMIT`을 모르는 빌드(66a3f3e까지)가 로그를 열기 전에 보는 것.
fn an_earlier_build_takes(log: &[u8]) -> bool {
    log.starts_with(b"STLOG1\n\0")
}

fn has_limit(dir: &Path) -> bool {
    let log = read_log(&dir.join(LOG_FILE)).unwrap();
    log.records.iter().any(|r| r.kind() == "LIMIT")
}

/// `LIMIT`을 모르는 빌드는 그 레코드부터 잘라 낸다. 그래서 `LIMIT`이 있는 로그는 머리에서 거부하게 한다: 짧게 끝낸
/// 판도, 있던 기록에 `LIMIT`이 처음 붙은 판도.
#[test]
fn a_log_with_a_time_limit_is_kept_from_builds_that_cannot_read_it() {
    for (picked, ticks) in [(5, 5), (24, 24)] {
        let dir = hourly_match(picked, ticks);
        assert!(has_limit(dir.path()));
        assert!(!an_earlier_build_takes(&log_bytes(dir.path())), "{ticks}");
        // 끝난 판을 다시 열어도 바뀌지 않는다.
        let before = log_bytes(dir.path());
        let mut room = open_hourly(dir.path(), world_of(None)).unwrap();
        assert_eq!(phase(&room), Phase::Ended);
        room.shutdown().unwrap();
        assert_eq!(log_bytes(dir.path()), before);
    }

    let dir = hourly_match(0, 30);
    forget_the_limit(dir.path());
    let old = log_bytes(dir.path());
    assert!(an_earlier_build_takes(&old));
    // 열기만 해서는 앞의 빌드로 돌아갈 수 있다.
    let room = open_hourly(dir.path(), world_of(None)).unwrap();
    assert!(log_bytes(dir.path()) == old);
    drop(room);
    let mut room = open_hourly(dir.path(), world_of(None)).unwrap();
    room.tick().unwrap();
    room.shutdown().unwrap();
    assert!(has_limit(dir.path()));
    let new = log_bytes(dir.path());
    assert!(!an_earlier_build_takes(&new));
    // 있던 레코드는 그대로이고 뒤에만 붙었다.
    assert_eq!(new[6..old.len()], old[6..]);
    let report = persist::verify_dir(world_of(None), dir.path()).unwrap();
    assert_eq!((report.last_tick, report.hashes), (31, 3));
}

/// 머리를 바꾸고 `LIMIT`을 적기 전에 꺼졌어도, 바꾸기 전에 꺼졌어도 온전한 기록이다.
#[test]
fn a_crash_while_the_log_changes_its_head_loses_nothing() {
    for digit in *b"12" {
        let dir = hourly_match(0, 30);
        forget_the_limit(dir.path());
        let bytes = set_digit(dir.path(), digit);
        let mut room = open_hourly(dir.path(), world_of(None)).unwrap();
        assert_eq!((room.state().tick, phase(&room)), (30, Phase::Running));
        assert!(log_bytes(dir.path()) == bytes);
        room.tick().unwrap();
        room.shutdown().unwrap();
        assert!(has_limit(dir.path()));
        assert_eq!(log_bytes(dir.path())[..8], *b"STLOG2\n\0");
        let report = persist::verify_dir(world_of(None), dir.path()).unwrap();
        assert_eq!(report.last_tick, 31);
    }
}

/// 머리를 바꾸지 않고 `LIMIT`을 적던 빌드의 기록은, 열 때 머리만 바꾼다. 검증하는 것은 아무것도 쓰지 않는다.
#[test]
fn a_log_with_a_time_limit_under_the_old_head_gets_the_new_one_when_opened() {
    let dir = hourly_match(5, 5);
    let new = log_bytes(dir.path());
    let old = set_digit(dir.path(), b'1');
    persist::verify_dir(world_of(None), dir.path()).unwrap();
    assert_eq!(log_bytes(dir.path()), old);
    let mut room = open_hourly(dir.path(), world_of(None)).unwrap();
    assert_eq!((phase(&room), room.state().tick), (Phase::Ended, 5));
    room.shutdown().unwrap();
    assert_eq!(log_bytes(dir.path()), new);
}

/// 다른 까닭으로 거부하는 기록에는 한 바이트도 쓰지 않는다.
#[test]
fn a_log_that_is_refused_is_not_written_to() {
    let mut other = world_of(None);
    other.rules.economy.repair_cost += 1;
    let none = || world_of(None);
    type Spoil = fn(&Path);
    let cases: [(&str, World, Spoil); 4] = [
        ("with different data", other, |_| {}),
        ("says 7 ticks", none(), |dir| {
            std::fs::write(dir.join("time-limit"), "7").unwrap();
        }),
        ("state hash mismatch", none(), |dir| {
            let mut log = CommandLog::open(&dir.join(LOG_FILE)).unwrap().log;
            let hash = sim::Hash([7; 32]);
            log.append(&Record::Hash { tick: 5, hash }).unwrap();
        }),
        ("newer build", none(), |dir| {
            set_digit(dir, b'3');
        }),
    ];
    for (says, world, spoil) in cases {
        let dir = hourly_match(5, 5);
        set_digit(dir.path(), b'1');
        spoil(dir.path());
        let (log, snapshots) = (
            log_bytes(dir.path()),
            snapshot_files(&dir.path().join(SNAPSHOT_DIR)),
        );
        let error = open_hourly(dir.path(), world).err().unwrap().to_string();
        assert!(error.contains(says), "{says}: {error}");
        assert!(log_bytes(dir.path()) == log, "{says}");
        assert_eq!(
            snapshot_files(&dir.path().join(SNAPSHOT_DIR)),
            snapshots,
            "{says}"
        );
    }
}

/// 앉은 사람이 모두 조용하면 판만 멈추고 까닭을 알린다. 한 사람이라도 소식이 있으면 흐른다. 저절로 다시 흐르지는 않는다.
#[test]
fn a_match_pauses_when_nobody_is_heard_from() {
    let mut room = sample_room(None);
    let mut a = join(&mut room, 1, "azure", "", 4096);
    let b = join(&mut room, 2, "crimson", "", 4096);
    let quiet = |room: &mut Room, player: &Client, quiet| {
        let client = player.id;
        room.handle(Event::Quiet { client, quiet });
        room.settle();
    };
    quiet(&mut room, &a, true);
    quiet(&mut room, &b, true);
    room.handle(Event::Start { client: a.id });
    room.settle();
    assert!(!room.is_running(), "조용한 채로 시작하지도 않는다");
    quiet(&mut room, &a, false);
    let resume = |room: &mut Room, player: &Client| {
        let client = player.id;
        room.handle(Event::SetPause {
            client,
            paused: false,
        });
        room.settle();
    };
    resume(&mut room, &a);
    assert!(room.is_running());
    a.drain();

    quiet(&mut room, &a, true);
    assert!(!room.is_running());
    quiet(&mut room, &a, false);
    let causes = |player: &mut Client| {
        let (messages, _) = player.drain();
        let status = messages.into_iter().filter_map(|m| match m {
            Outgoing::Status(status) => Some(status.paused),
            _ => None,
        });
        status.collect::<Vec<_>>()
    };
    assert_eq!(causes(&mut a), [Some(Pause::Unattended)]);
    assert!(!room.is_running(), "소식이 다시 와도 누를 때까지 멈춰 있다");
    resume(&mut room, &a);
    assert_eq!(causes(&mut a), [None]);

    // 남은 사람이 조용한데 다른 사람이 나가도, 잠깐 기다린 다음에 멈춘다. 다시 앉은 접속은 조용하지 않다.
    room.handle(Event::Leave { client: a.id });
    room.settle();
    assert!(room.is_running() && room.awaited().contains(&Place::first(azure())));
    room.stop_awaiting(Place::first(azure()));
    room.settle();
    assert!(!room.is_running());
    let mut a = join(&mut room, 3, "azure", "", 4096);
    assert_eq!(causes(&mut a), [Some(Pause::Unattended)]);
    resume(&mut room, &a);
    assert!(room.is_running());
    assert_eq!(causes(&mut a), [None]);
    room.handle(Event::SetPause {
        client: a.id,
        paused: true,
    });
    room.settle();
    assert_eq!(
        causes(&mut a),
        [Some(Pause::Player(person(AZURE, "azure")))],
        "사람이 멈췄다"
    );
}

/// 멈춘 사람과 다시 흐르게 한 사람이 모두에게 간다. 이미 멈춘 판을 또 멈춰도 먼저 멈춘 사람이 남는다.
#[test]
fn everybody_is_told_who_paused_the_match_and_who_let_it_go_on() {
    let mut room = sample_room(None);
    let mut a = join(&mut room, 1, "azure", "", 4096);
    let b = join(&mut room, 2, "crimson", "", 4096);
    let host = a.id;
    room.handle(Event::Start { client: host });
    room.settle();
    let mut press = |client, paused| {
        room.handle(Event::SetPause { client, paused });
        room.settle();
    };
    let mut told = || {
        let status = last_status(&a.drain().0);
        (status.paused, status.resumed_by)
    };
    let by_b = || person(CRIMSON, "crimson");
    assert_eq!(told(), (None, None));
    press(b.id, true);
    assert_eq!(told(), (Some(Pause::Player(by_b())), None));
    press(b.id, false);
    assert_eq!(told(), (None, Some(by_b())));
    press(b.id, true);
    press(host, true);
    assert_eq!(told(), (Some(Pause::Player(by_b())), None));

    // 배속을 바꾼 호스트가 바로 나가면 그다음 상태의 호스트는 다른 사람이다.
    room.handle(Event::SetSpeed {
        client: host,
        speed: 2,
    });
    room.handle(Event::Quit { client: host });
    room.settle();
    let mut b = b;
    let status = last_status(&b.drain().0);
    assert_eq!(status.host, FactionId::new(CRIMSON).map(Place::first));
    assert_eq!(status.speed_by, Some(person(AZURE, "azure")));
}

/// `Welcome`이 닿은 것을 알기 전에는 들어올 때 낸 토큰으로도 돌아온다. 한 자리에 듣는 토큰은 그것과 가장 새것, 둘까지다.
#[test]
fn who_never_got_the_welcome_comes_back_with_the_token_they_had() {
    let mut room = sample_room(None);
    let welcomed = |room: &mut Room, player: &Client| {
        room.handle(Event::Welcomed { client: player.id });
    };
    // 들어갔으면 새 토큰, 거부됐으면 `None`.
    let enter = |room: &mut Room, id: u64, token: &str| {
        let mut player = join(room, id, "azure", token, 256);
        let (messages, _) = player.drain();
        match &messages[0] {
            Outgoing::Welcome { token, .. } => Some((player, token.clone())),
            Outgoing::Error(e) => {
                assert_eq!((e.code, e.fatal), (ErrorCode::FactionTaken, true));
                None
            }
            other => panic!("the first message is {other:?}"),
        }
    };
    let (first, had) = enter(&mut room, 1, "").unwrap();
    assert!(enter(&mut room, 2, "").is_none(), "토큰 없이는 못 들어간다");
    welcomed(&mut room, &first);

    // 다시 들어갔는데 `Welcome`을 두 번 잃는다.
    let (_, lost) = enter(&mut room, 3, &had).unwrap();
    let (_, lost_too) = enter(&mut room, 4, &had).unwrap();
    assert!(enter(&mut room, 5, &lost).is_none(), "앞 연결의 새 토큰");
    assert!(enter(&mut room, 6, "").is_none());
    assert!(enter(&mut room, 7, "bogus").is_none());
    // 가장 새것은 늘 듣는다. 그러면 그것이 들어올 때 낸 토큰이 된다.
    let (_, new) = enter(&mut room, 8, &lost_too).unwrap();
    assert!(enter(&mut room, 9, &had).is_none(), "하나 더 앞의 토큰");
    enter(&mut room, 10, &lost_too).unwrap();
    assert!(enter(&mut room, 11, &new).is_none());

    // 닿은 것을 알면 가장 새것만 듣는다. 앞 연결의 늦은 소식은 아무것도 바꾸지 않는다.
    welcomed(&mut room, &first);
    let (last, newest) = enter(&mut room, 12, &lost_too).unwrap();
    welcomed(&mut room, &last);
    assert!(enter(&mut room, 13, &lost_too).is_none());
    let (last, newest) = enter(&mut room, 14, &newest).unwrap();

    // 빈 자리에 들어온 연결도 같다.
    room.handle(Event::Leave { client: last.id });
    enter(&mut room, 15, &newest).unwrap();
    assert!(enter(&mut room, 16, "").is_none());
    enter(&mut room, 17, &newest).unwrap();
}

/// 자리를 넘긴 연결에는 까닭을 알린다. 그 창은 토큰을 버리고, 도로 밀어내지 않는다.
#[test]
fn a_connection_whose_place_was_taken_over_is_told() {
    let mut room = sample_room(None);
    let mut old = join(&mut room, 1, "azure", "", 256);
    let (token, _) = welcome(&old.drain().0);
    let mut new = join(&mut room, 2, "azure", &token, 256);
    let reason = old.drop_reason.try_recv().unwrap();
    assert_eq!((reason.code, reason.fatal), (ErrorCode::FactionTaken, true));
    assert!(old.drain().1, "the old connection is still seated");
    assert!(new.drop_reason.try_recv().is_err());
    assert!(!new.drain().1);
}

/// 마지막 사람이 나가면 돌아오기를 기다린다. 그 안에 돌아오면 판은 멈춘 적이 없고, 돌아오지 않으면 멈춘다.
#[test]
fn a_match_goes_on_when_its_only_player_is_soon_back() {
    let mut room = sample_room(None);
    let causes = |player: &mut Client| {
        let (messages, _) = player.drain();
        let status = messages.into_iter().filter_map(|m| match m {
            Outgoing::Status(status) => Some(status.paused),
            _ => None,
        });
        status.collect::<Vec<_>>()
    };
    let leave = |room: &mut Room, player: &Client| {
        room.handle(Event::Leave { client: player.id });
        room.settle();
    };
    let a = join(&mut room, 1, "azure", "", 4096);
    leave(&mut room, &a);
    assert!(
        !room.awaited().contains(&Place::first(azure())),
        "대기실에는 멈출 판이 없다"
    );

    let a = join(&mut room, 2, "azure", "", 4096);
    room.handle(Event::Start { client: a.id });
    room.settle();
    leave(&mut room, &a);
    assert!(room.is_running() && room.awaited().contains(&Place::first(azure())));
    room.tick().unwrap();
    room.settle();
    assert!(
        room.awaited().contains(&Place::first(azure())),
        "기다리는 동안 판이 흘러도 기다림은 그대로다"
    );
    let mut a = join(&mut room, 3, "azure", "", 4096);
    assert_eq!(causes(&mut a), [None]);
    assert!(room.is_running() && !room.awaited().contains(&Place::first(azure())));

    // 한 사람이 나가 기다리는 중이어도, 남은 사람이 조용해지면 바로 멈춘다.
    let b = join(&mut room, 4, "crimson", "", 4096);
    leave(&mut room, &b);
    assert!(room.is_running() && room.awaited().contains(&Place::first(crimson())));
    room.handle(Event::Quiet {
        client: a.id,
        quiet: true,
    });
    room.settle();
    assert!(!room.is_running());

    // 조용하던 사람의 소식이 오면 판은 흐른다.
    let b = join(&mut room, 5, "crimson", "", 4096);
    let pause = |room: &mut Room, player: &Client, paused| {
        let client = player.id;
        room.handle(Event::SetPause { client, paused });
        room.settle();
    };
    pause(&mut room, &b, false);
    leave(&mut room, &b);
    assert!(room.is_running());
    room.handle(Event::Quiet {
        client: a.id,
        quiet: false,
    });
    room.settle();
    assert!(room.is_running());

    // 기다리는 사이에 다른 사람이 들어와 멈추면 사람이 멈춘 것이다. 그 사람이 나가도 그렇다.
    leave(&mut room, &a);
    let b = join(&mut room, 6, "crimson", "", 4096);
    pause(&mut room, &b, true);
    leave(&mut room, &b);
    room.stop_awaiting(Place::first(crimson()));
    room.settle();
    let mut a = join(&mut room, 7, "azure", "", 4096);
    assert_eq!(
        causes(&mut a),
        [Some(Pause::Player(person(CRIMSON, "crimson")))],
        "멈춘 사람이 나가도 누가 멈췄는지는 남는다"
    );

    // 돌아오지 않으면 멈추고, 돌아온 사람에게 까닭을 알린다.
    pause(&mut room, &a, false);
    leave(&mut room, &a);
    room.stop_awaiting(Place::first(azure()));
    room.settle();
    assert!(!room.is_running() && !room.awaited().contains(&Place::first(azure())));
    let mut a = join(&mut room, 8, "azure", "", 4096);
    assert_eq!(causes(&mut a), [Some(Pause::Unattended)]);
}

/// 둘이 두는 판에서 한 사람의 연결이 끊기면, 잠깐 기다린 뒤에 판이 멈추고 누구 때문인지를 남은 사람이 안다. 돌아와도 저절로
/// 흐르지 않고, 남은 사람이 다시 흐르게 한 판은 그 사람이 없어도 흐른다.
#[test]
fn a_match_pauses_when_one_of_its_players_is_lost() {
    let (mut room, mut a, b) = two_play();
    let seen = |a: &mut Client| {
        let status = last_status(&a.drain().0);
        (status.paused.clone(), absence(&status, crimson()))
    };
    let lost = || Some(Pause::Lost(person(CRIMSON, "crimson")));

    // 곧 돌아오면 남은 사람은 아무것도 모른다. 자리는 그동안에도 비어 있다.
    room.handle(Event::Leave { client: b.id });
    room.settle();
    assert!(room.is_running() && room.info().borrow().factions[1].player.is_none());
    assert_eq!(seen(&mut a), (None, Some(None)));
    let b = join(&mut room, 3, "crimson", "", 4096);
    assert!(room.is_running() && !room.awaited().contains(&Place::first(crimson())));
    assert_eq!(seen(&mut a), (None, Some(None)));

    room.handle(Event::Leave { client: b.id });
    room.stop_awaiting(Place::first(crimson()));
    room.settle();
    assert_eq!(seen(&mut a), (lost(), Some(Some(Absence::Gone))));
    press(&mut room, &a, false);
    assert!(room.is_running(), "남은 사람이 이어 간다");
    assert_eq!(seen(&mut a), (None, Some(Some(Absence::Gone))));
    room.tick().unwrap();
    room.settle();
    assert!(room.is_running(), "없는 사람 때문에 거듭 멈추지 않는다");

    // 돌아온 사람이 또 끊기면 또 멈춘다. 돌아왔다고 다시 흐르지는 않는다.
    let b = join(&mut room, 4, "crimson", "", 4096);
    assert_eq!(seen(&mut a), (None, Some(None)));
    room.handle(Event::Leave { client: b.id });
    room.stop_awaiting(Place::first(crimson()));
    room.settle();
    let b = join(&mut room, 5, "crimson", "", 4096);
    assert_eq!(seen(&mut a), (lost(), Some(None)));
    press(&mut room, &b, false);
    assert!(room.is_running());
}

/// 연결은 그대로인데 조용해진 사람도 같다. 그러다 연결이 닫혀도 새로 끊긴 것이 아니라, 이어 가던 판을 또 멈추지 않는다.
#[test]
fn a_silent_player_is_a_lost_one() {
    let (mut room, mut a, b) = two_play();
    let quiet = |room: &mut Room, quiet| {
        room.handle(Event::Quiet {
            client: b.id,
            quiet,
        });
        room.settle();
    };
    let seen = |a: &mut Client| {
        let status = last_status(&a.drain().0);
        (status.paused.clone(), absence(&status, crimson()))
    };
    let lost = || Some(Pause::Lost(person(CRIMSON, "crimson")));
    quiet(&mut room, true);
    assert_eq!(seen(&mut a), (lost(), Some(Some(Absence::Silent))));
    quiet(&mut room, false);
    assert_eq!(seen(&mut a), (lost(), Some(None)));
    press(&mut room, &a, false);
    quiet(&mut room, true);
    assert!(!room.is_running());
    press(&mut room, &a, false);
    room.handle(Event::Leave { client: b.id });
    room.settle();
    assert!(room.is_running() && !room.awaited().contains(&Place::first(crimson())));
    assert_eq!(seen(&mut a), (None, Some(Some(Absence::Gone))));
}

/// 스스로 나간 사람과 이미 진 사람은 판을 멈추지 않는다. 나간 사람은 참가자에서 빠진다. 남은 사람이 없으면 전처럼 멈춘다.
#[test]
fn who_quits_or_has_lost_already_does_not_stop_the_match() {
    let (mut room, mut a, b) = two_play();
    room.handle(Event::Quit { client: b.id });
    room.handle(Event::Leave { client: b.id }); // 세션은 그 뒤에 연결이 닫힌 것도 알린다
    room.settle();
    let status = last_status(&a.drain().0);
    assert_eq!(
        (status.paused.clone(), absence(&status, crimson())),
        (None, None)
    );
    room.stop_awaiting(Place::first(crimson()));
    room.settle();
    assert!(room.is_running());
    room.handle(Event::Quit { client: a.id });
    room.settle();
    assert!(room.is_running() && room.awaited().contains(&Place::first(azure())));
    room.stop_awaiting(Place::first(azure()));
    room.settle();
    assert!(!room.is_running());

    // 셋이 두는 판에서 하나가 지고도 앉아 있다가 끊긴다.
    let mut room = Room::open(RoomConfig {
        fill: false,
        search: Duration::ZERO,
        id: "m".into(),
        maps: Maps::only(grid(9, 4, 3, 2), Vec::new()),
        seed: 1,
        dir: None,
        hash_interval: 2,
        snapshot_interval: 4,
        speeds: vec![Duration::from_secs(1)],
    })
    .unwrap();
    let keys: Vec<String> = room
        .world()
        .factions
        .iter()
        .map(|f| f.key.clone())
        .collect();
    let mut a = join(&mut room, 1, &keys[0], "", 4096);
    let mut b = join(&mut room, 2, &keys[1], "", 4096);
    room.handle(Event::Start { client: a.id });
    send(&mut room, &mut b, Order::Surrender).unwrap();
    room.tick().unwrap();
    room.settle();
    assert!(room.state().factions[1].defeat.is_some());
    room.handle(Event::Leave { client: b.id });
    room.stop_awaiting(Place::first(crimson()));
    room.settle();
    let status = last_status(&a.drain().0);
    let gone = Some(Some(Absence::Gone));
    assert_eq!(
        (status.paused.clone(), absence(&status, crimson())),
        (None, gone)
    );
}

/// 여럿이 하는 판에 첫 판 따라 하기를 읽는 사람이 있으면 멈춘 채 시작하고, 누가 읽는지와 다 읽은 것이 보인다. 다시 흐르게 하는 것은
/// 사람이다. 혼자 하는 판은 서버가 멈추지 않는다.
#[test]
fn a_match_of_several_begins_paused_for_those_who_read_the_guide() {
    let read = |room: &mut Room, client, reading| {
        room.handle(Event::SetReading { client, reading });
        room.settle();
    };
    let begin = |readers: &[u64], seated: u64| {
        let mut room = sample_room(None);
        let mut a = join(&mut room, 1, "azure", "", 4096);
        let b = (seated > 1).then(|| join(&mut room, 2, "crimson", "", 4096));
        for &client in readers {
            read(&mut room, ClientId(client), true);
        }
        room.handle(Event::Start { client: a.id });
        room.settle();
        a.drain();
        (room, a, b)
    };
    assert!(begin(&[], 2).0.is_running());
    assert!(begin(&[1], 1).0.is_running(), "혼자 하는 판");

    let (mut room, mut a, b) = begin(&[2], 2);
    let mut speed = 1;
    let mut seen = |room: &mut Room| {
        // 상태는 바뀔 때에만 온다. 배속을 바꿔 새로 받는다.
        speed = 3 - speed;
        room.handle(Event::SetSpeed {
            client: a.id,
            speed,
        });
        room.settle();
        let status = last_status(&a.drain().0);
        let reading: Vec<bool> = status.players.iter().map(|p| p.reading).collect();
        (status.paused, reading)
    };
    assert_eq!(seen(&mut room), (Some(Pause::Reading), vec![false, true]));
    // 새로고침해도 읽던 사람이다.
    room.handle(Event::Leave {
        client: b.unwrap().id,
    });
    let b = join(&mut room, 3, "crimson", "", 4096);
    assert_eq!(seen(&mut room), (Some(Pause::Reading), vec![false, true]));
    read(&mut room, b.id, false);
    assert_eq!(seen(&mut room), (Some(Pause::Reading), vec![false, false]));
    press(&mut room, &b, false);
    assert!(room.is_running());
    // 흐르는 판에서 다시 읽는다고 멈추지 않는다.
    read(&mut room, b.id, true);
    assert!(room.is_running());
}

/// 끊긴 사람이 다른 나라를 골라 돌아오면, 앞 나라에 끊긴 사람으로 남지 않는다.
#[test]
fn who_comes_back_to_another_nation_is_not_lost_as_well() {
    let (mut room, mut a, b) = two_play();
    room.handle(Event::Quit { client: a.id });
    room.handle(Event::Leave { client: b.id });
    room.stop_awaiting(Place::first(crimson()));
    a = join_as(&mut room, 3, "crimson", "azure", "", 4096);
    let status = last_status(&a.drain().0);
    assert_eq!(
        (status.players.len(), absence(&status, azure())),
        (1, Some(None))
    );
}

/// 이름이 같은 둘이 함께 끊기고 하나만 제 나라로 돌아와도, 안 돌아온 쪽은 끊긴 사람이다. 남은 쪽이 새로 고쳐도 그렇다.
#[test]
fn two_of_one_name_are_two_people() {
    let mut room = sample_room(None);
    let a = join_as(&mut room, 1, "kim", "azure", "", 4096);
    let b = join_as(&mut room, 2, "kim", "crimson", "", 4096);
    room.handle(Event::Start { client: a.id });
    room.handle(Event::Leave { client: a.id });
    room.handle(Event::Leave { client: b.id });
    let mut a = join_as(&mut room, 3, "kim", "azure", "", 4096);
    assert!(room.awaited().contains(&Place::first(crimson())));
    room.stop_awaiting(Place::first(crimson()));
    room.settle();
    assert!(!room.is_running(), "하나가 돌아오지 않았다");
    let (messages, _) = a.drain();
    assert_eq!(
        absence(&last_status(&messages), crimson()),
        Some(Some(Absence::Gone))
    );

    // 새로 고침: 앞 접속이 닫힌 다음에 오기도, 그 위로 오기도 한다.
    room.handle(Event::Leave { client: a.id });
    let mut a = join_as(&mut room, 4, "kim", "azure", "", 4096);
    let (messages, _) = a.drain();
    assert_eq!(
        absence(&last_status(&messages), crimson()),
        Some(Some(Absence::Gone))
    );
    let (token, _) = welcome(&messages);
    let mut a = join_as(&mut room, 5, "kim", "azure", &token, 4096);
    assert_eq!(
        absence(&last_status(&a.drain().0), crimson()),
        Some(Some(Absence::Gone))
    );
}

/// 같은 이름으로 끊긴 사람이 둘이면, 그 이름으로 셋째 나라에 온 사람이 누구인지 모른다. 둘 다 끊긴 사람으로 남는다.
#[test]
fn who_of_two_of_one_name_moved_is_not_guessed() {
    let mut room = three_seats();
    let a = join_as(&mut room, 1, "kim", "f1", "", 4096);
    let b = join_as(&mut room, 2, "kim", "f2", "", 4096);
    room.handle(Event::Start { client: a.id });
    for client in [a, b] {
        room.handle(Event::Leave { client: client.id });
    }
    let mut c = join_as(&mut room, 3, "kim", "f3", "", 4096);
    room.settle();
    assert_eq!(last_status(&c.drain().0).players.len(), 3);
}

/// 판이 끝난 뒤에 남은 사람이 새로 고쳐도, 같은 이름의 끊긴 사람이 목록에서 빠지지 않는다.
#[test]
fn a_reload_after_the_end_keeps_the_other_of_that_name() {
    let mut room = sample_room(None);
    let mut a = join_as(&mut room, 1, "kim", "azure", "", 4096);
    let b = join_as(&mut room, 2, "kim", "crimson", "", 4096);
    room.handle(Event::Start { client: a.id });
    room.handle(Event::Leave { client: b.id });
    send(&mut room, &mut a, Order::Surrender).unwrap();
    room.tick().unwrap();
    room.settle();
    room.handle(Event::Leave { client: a.id });
    let mut a = join_as(&mut room, 3, "kim", "azure", "", 4096);
    let status = last_status(&a.drain().0);
    assert_eq!((status.phase, status.players.len()), (Phase::Ended, 2));
}

/// 대기실에서 조용해진 사람이 있는 채로 시작한 판은 곧바로 멈추고, 그 사람 때문이라고 말한다.
#[test]
fn a_match_that_begins_with_a_silent_player_stands_still() {
    let mut room = sample_room(None);
    let mut a = join(&mut room, 1, "azure", "", 4096);
    let b = join(&mut room, 2, "crimson", "", 4096);
    room.handle(Event::Quiet {
        client: b.id,
        quiet: true,
    });
    room.handle(Event::Start { client: a.id });
    room.settle();
    assert!(!room.is_running());
    let status = last_status(&a.drain().0);
    assert_eq!(absence(&status, crimson()), Some(Some(Absence::Silent)));
    assert_eq!(status.paused, Some(Pause::Lost(person(2, "crimson"))));
}

/// 접속 전의 사람은 빈 자리가 연결이 끊긴 사람의 것인지 안다. 스스로 나간 사람의 자리는 그냥 빈 자리다.
#[test]
fn a_seat_says_whose_it_was_until_it_is_taken() {
    let (mut room, a, b) = two_play();
    let away = |room: &Room| {
        let info = room.info().borrow().clone();
        let seats = info.factions.into_iter();
        seats.map(|seat| seat.away).collect::<Vec<_>>()
    };
    assert_eq!(away(&room), [None, None]);
    room.handle(Event::Leave { client: b.id });
    assert_eq!(away(&room), [None, Some("crimson".into())]);
    let b = join(&mut room, 3, "crimson", "", 256);
    room.settle();
    assert_eq!(away(&room), [None, None]);
    room.handle(Event::Quit { client: b.id });
    assert_eq!(away(&room), [None, None]);
    room.handle(Event::Leave { client: a.id });
    assert_eq!(away(&room), [Some("azure".into()), None]);
}

/// 대기실에서 나간 사람은 끊긴 사람으로 남지 않는다. 새 판을 열면 앞 판에서 끊긴 사람도 빠진다.
#[test]
fn the_lobby_lists_only_who_is_there() {
    let (mut room, mut a, b) = two_play();
    room.handle(Event::Leave { client: b.id });
    room.stop_awaiting(Place::first(crimson()));
    send(&mut room, &mut a, Order::Surrender).unwrap();
    press(&mut room, &a, false);
    room.tick().unwrap();
    room.settle();
    room.handle(Event::Rematch { client: a.id });
    room.rematch().unwrap();
    room.settle();
    assert_eq!(last_status(&a.drain().0).players.len(), 1);
    let b = join(&mut room, 3, "crimson", "", 4096);
    room.handle(Event::Leave { client: b.id });
    room.settle();
    assert_eq!(last_status(&a.drain().0).players.len(), 1);
}

/// 기다리는 사이에 제한 시간이 다 되면 판은 그대로 끝난다. 끝난 판은 멈춘 판이 아니다.
#[test]
fn a_match_may_end_while_its_only_player_is_away() {
    let mut room = sample_room(None);
    let a = join(&mut room, 1, "azure", "", 4096);
    limit(&mut room, &a, 2);
    room.handle(Event::Start { client: a.id });
    room.settle();
    room.handle(Event::Leave { client: a.id });
    room.settle();
    for _ in 0..2 {
        assert!(room.is_running());
        room.tick().unwrap();
        room.settle();
    }
    room.stop_awaiting(Place::first(azure()));
    room.settle();
    let mut a = join(&mut room, 2, "azure", "", 4096);
    let (messages, _) = a.drain();
    let last = messages.into_iter().rev().find_map(|m| match m {
        Outgoing::Status(status) => Some((status.phase, status.paused)),
        _ => None,
    });
    assert_eq!(last, Some((Phase::Ended, None)));
}

/// `home` 아래의 모든 파일과 그 내용. 디렉토리는 내용이 없다. 잠금 파일은 뺀다.
fn tree(home: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    let mut found = BTreeMap::new();
    let mut left = vec![home.to_path_buf()];
    while let Some(dir) = left.pop() {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                left.push(path.clone());
                found.insert(path, None);
            } else if path.extension().is_none_or(|e| e != "lock") {
                let bytes = std::fs::read(&path).unwrap();
                found.insert(path, Some(bytes));
            }
        }
    }
    found
}

/// 다른 서버가 잠가 둔 판은 읽기도 전에 거부한다. 여는 길에 치우거나 만드는 것이 하나도 일어나지 않는다.
///
/// 두 번째 서버가 꺼지는 것만 보아서는 모자란다. 로그를 자른 다음에 잠가도 꺼지기는 한다.
#[test]
fn a_locked_match_is_refused_before_anything_is_touched() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join("m");
    let next = home.path().join("m.next");
    let refused = |what: &str| {
        let before = tree(home.path());
        let held = MatchLock::take(&dir).unwrap();
        let error = open_named("m", Some(dir.clone())).err().expect(what);
        assert!(
            error.to_string().contains("another server"),
            "{what}: {error}"
        );
        assert!(tree(home.path()) == before, "{what}");
        drop(held);
    };

    refused("no match yet");

    // 다른 서버가 레코드를 쓰는 도중이고, 스냅샷은 로그보다 앞서 있고, 새 판의 로그를 쓰기 시작했다.
    let mut room = timed_room(Some(dir.clone()), Some(3));
    run_ticks(&mut room, 2);
    room.shutdown().unwrap();
    drop(room);
    let whole = log_bytes(&dir);
    std::fs::write(dir.join(LOG_FILE), [&whole[..], &[7, 7, 7]].concat()).unwrap();
    let snapshot = snapshot_files(&dir.join(SNAPSHOT_DIR)).remove(0);
    let name = snapshot.file_name().unwrap().to_str().unwrap();
    let ahead = snapshot.with_file_name(name.replace("2.", "9."));
    std::fs::copy(&snapshot, &ahead).unwrap();
    std::fs::create_dir(&next).unwrap();
    std::fs::write(next.join(LOG_FILE), &whole[..20]).unwrap();
    refused("a match that is written");

    // 끝난 판을 옮겼고 새 판에 이름을 주기 직전이다.
    let fresh = new_log(&dir, |header| header.seed += 1);
    std::fs::write(next.join(LOG_FILE), fresh).unwrap();
    std::fs::rename(&dir, home.path().join("old")).unwrap();
    refused("a new match that is opened");

    // 잠금이 풀리면 열린다. 위에서 거부한 까닭은 잠금뿐이었다.
    let room = open_named("m", Some(dir.clone())).unwrap();
    assert_eq!((room.state().tick, room.state().seed), (0, 2));
    drop(room);
    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::rename(home.path().join("old"), &dir).unwrap();
    let room = open_named("m", Some(dir.clone())).unwrap();
    assert_eq!(room.state().tick, 2);
    assert_eq!(log_bytes(&dir), whole, "쓰다 만 끝을 잘랐다");
    assert!(!ahead.exists(), "앞선 스냅샷을 치웠다");
    drop(room);

    // 바꾸지 않아도, 읽은 다음에 잠그면 늦다. 읽으면 다른 오류가 나는 판에서도 까닭은 잠금이다.
    let spoiled = |what: &str| {
        refused(what);
        let error = open_named("m", Some(dir.clone())).err().expect(what);
        assert!(
            !error.to_string().contains("another server"),
            "{what}: {error}"
        );
    };
    std::fs::write(dir.join(LOG_FILE), b"not a log at all, only words").unwrap();
    spoiled("a log that cannot be read");
    std::fs::write(dir.join(LOG_FILE), &whole).unwrap();
    std::fs::create_dir(&next).unwrap();
    std::fs::write(next.join("notes.txt"), b"mine").unwrap();
    spoiled("something else in the place of the next match");
}

/// 새 판을 여는 동안에도 잠금을 놓지 않는다. 놓았다가 다시 잡으면 그 사이에 다른 서버가 연다.
#[test]
fn a_new_match_goes_on_under_the_same_lock() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join("m");
    let mut room = timed_room(Some(dir.clone()), Some(3));
    run_ticks(&mut room, 3);

    // 잠긴 파일의 이름을 바꿔 둔다. 다시 잡으면 처음 이름으로 새 파일이 생긴다.
    let (name, moved) = (home.path().join("m.lock"), home.path().join("moved.lock"));
    std::fs::rename(&name, &moved).unwrap();
    room.rematch().unwrap();
    assert_eq!(room.state().seed, 2);
    assert!(!name.exists(), "잠금을 다시 잡았다");
    let held = std::fs::File::options().write(true).open(&moved).unwrap();
    assert!(matches!(held.try_lock(), Err(TryLockError::WouldBlock)));
    room.shutdown().unwrap();
    drop(room);
    held.try_lock().unwrap();
}

/// 로그만 지우고 새 판을 하면, 지난 판의 스냅샷에서 복구를 시작하지 않는다.
#[test]
fn a_new_log_does_not_go_on_from_the_snapshots_of_the_last_one() {
    let dir = match_dir();
    let mut room = sample_room(Some(dir.path().to_path_buf()));
    let _host = run_ticks(&mut room, 5);
    room.shutdown().unwrap(); // 스냅샷: 4, 5
    std::fs::remove_file(dir.path().join(LOG_FILE)).unwrap();

    // 다른 명령을 내린 새 판이 그 틱들을 지나고, 다음 스냅샷(8) 전에 갑자기 꺼진다.
    let mut room = sample_room(Some(dir.path().to_path_buf()));
    assert_eq!(room.state().tick, 0);
    let mut host = run_ticks(&mut room, 1);
    let world = world_of(None);
    let mut divisions = room.state().divisions.iter();
    let division = divisions
        .find(|d| Some(d.faction) == FactionId::new(AZURE))
        .unwrap()
        .id;
    let mut ways = (0..16).map(ProvinceId);
    let march = ways.find_map(|to| order_to(&world, room.state(), division, to));
    send(&mut room, &mut host, march.unwrap()).unwrap();
    for _ in 0..5 {
        room.tick().unwrap();
    }
    let (tick, hash) = (room.state().tick, room.state().hash());
    drop(room);

    let room = sample_room(Some(dir.path().to_path_buf()));
    assert_eq!((room.state().tick, room.state().hash()), (tick, hash));
}

/// 첫 로그를 쓰다가 꺼져 남은 빈 로그는 잃을 것이 없다. 치우고 새 판을 연다.
#[test]
fn a_first_log_that_was_never_written_is_made_again() {
    let whole = {
        let dir = match_dir();
        sample_room(Some(dir.path().to_path_buf()));
        log_bytes(dir.path())
    };
    for torn in [&whole[..0], &whole[..5], &whole[..30], &[0; 40]] {
        let dir = match_dir();
        std::fs::write(dir.path().join(LOG_FILE), torn).unwrap();
        let mut room = sample_room(Some(dir.path().to_path_buf()));
        assert_eq!(room.state().tick, 0);
        assert_eq!(log_bytes(dir.path()), whole);
        run_ticks(&mut room, 2);
    }

    // 돌던 판의 로그가 비워진 것이면 새 판으로 덮지 않는다.
    let dir = match_dir();
    let mut room = sample_room(Some(dir.path().to_path_buf()));
    run_ticks(&mut room, 4);
    room.shutdown().unwrap();
    std::fs::write(dir.path().join(LOG_FILE), b"").unwrap();
    let opened = open_named("m", Some(dir.path().to_path_buf()));
    let error = opened.err().unwrap();
    assert!(error.to_string().contains("not a command log"), "{error}");
    assert!(log_bytes(dir.path()).is_empty());
}
