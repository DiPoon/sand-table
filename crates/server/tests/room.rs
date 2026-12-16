//! 방의 규칙: 느린 클라이언트, 다시 접속, 종료할 때의 스냅샷, 로그보다 앞선 스냅샷.
//! 방은 동기 코드라 런타임 없이 `handle`과 `tick`을 바로 부른다.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::time::Duration;

use persist::{LOG_FILE, Record, SNAPSHOT_DIR, read_log, read_snapshot, snapshot_files};
use server::message::{ErrorCode, ErrorMessage, Outgoing, Status};
use server::room::{ClientId, Event, Room, RoomConfig};
use sim::{Build, Claimant, FactionId, Order, RejectReason, WorkId};
use tokio::sync::{mpsc, oneshot};

fn sample_room(dir: Option<PathBuf>) -> Room {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    Room::open(RoomConfig {
        id: "m".into(),
        world: data::load(&data, "sample").unwrap(),
        seed: 1,
        dir,
        hash_interval: 2,
        snapshot_interval: 4,
        speeds: vec![Duration::from_secs(3600)],
    })
    .unwrap()
}

/// 접속 하나의 받는 쪽.
struct Client {
    id: ClientId,
    queue: mpsc::Receiver<Outgoing>,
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

fn join(room: &mut Room, id: u64, faction: &str, token: &str, capacity: usize) -> Client {
    let (outbox, queue) = mpsc::channel(capacity);
    let (dropped, drop_reason) = oneshot::channel();
    room.handle(Event::Join {
        client: ClientId(id),
        name: faction.into(),
        faction: faction.into(),
        token: token.into(),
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

/// 상태를 모두에게 보내는 도중에 느린 호스트가 끊기면, 남은 참가자가 마지막으로 받는 상태는
/// 끊긴 뒤의 것이어야 한다.
#[test]
fn a_dropped_client_leaves_no_stale_status() {
    let mut room = sample_room(None);
    // Welcome, 스냅샷, 첫 상태만큼의 자리뿐이다.
    let mut a = join(&mut room, 1, "azure", "", 3);
    let mut b = join(&mut room, 2, "crimson", "", 256);

    let (messages, _) = b.drain();
    let status = last_status(&messages);
    assert_eq!(status.host, FactionId::new(CRIMSON));
    assert_eq!(status.players.len(), 1);

    let (_, closed) = a.drain();
    assert!(closed, "the slow client was not dropped");
    let reason = a.drop_reason.try_recv().unwrap();
    assert_eq!((reason.code, reason.fatal), (ErrorCode::SlowConsumer, true));
    assert!(b.drop_reason.try_recv().is_err());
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
    assert_eq!(status.host, FactionId::new(AZURE));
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
    let dir = tempfile::tempdir().unwrap();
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
    };
    let work = Claimant::Work(WorkId(1));
    let first = Order::Prioritize {
        who: work,
        before: Some(Claimant::Fighting),
    };
    let back = Order::ResetPriority { who: Some(work) };
    let unknown = Err(RejectReason::UnknownWork);
    assert_eq!(send(&mut room, &mut a, first.clone()), unknown);
    assert_eq!(send(&mut room, &mut a, raise), Ok(()));
    assert_eq!(send(&mut room, &mut a, first), Ok(()));
    assert_eq!(send(&mut room, &mut a, back.clone()), Ok(()));
    assert_eq!(send(&mut room, &mut a, back), unknown);
    room.tick().unwrap();
    let cancel = |id| Order::CancelWorks {
        works: vec![WorkId(id)],
    };
    assert_eq!(send(&mut room, &mut a, cancel(1)), Ok(()));
    room.tick().unwrap();
    // 접수할 때 있던 일(2번)이 그 뒤의 틱에서 끝났다. 접수한 장부가 남아 있으면 있는 줄 안다.
    let bare = room.state().provinces.iter();
    let bare = bare
        .clone()
        .position(|p| p.controller == FactionId::new(AZURE) && p.factory == 0)
        .unwrap();
    let build = Order::Build {
        facility: Build::Factory,
        provinces: vec![sim::ProvinceId::from_index(bare)],
        level: 1,
    };
    assert_eq!(send(&mut room, &mut a, build), Ok(()));
    room.tick().unwrap();
    while !room.state().factions[0].works.is_empty() {
        assert!(room.state().tick < 300, "끝나지 않는 일");
        room.tick().unwrap();
    }
    assert_eq!(send(&mut room, &mut a, cancel(2)), unknown);

    let short = Order::ResetPriority { who: None };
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

#[test]
fn shutdown_writes_a_snapshot_on_a_hash_tick() {
    let dir = tempfile::tempdir().unwrap();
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
    let dir = tempfile::tempdir().unwrap();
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
    let dir = tempfile::tempdir().unwrap();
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
        id: "m".into(),
        world,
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
            id: "m".into(),
            world: data::load(&data, "sample").unwrap(),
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

    let dir = tempfile::tempdir().unwrap();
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
        id: header.match_id,
        world,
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
