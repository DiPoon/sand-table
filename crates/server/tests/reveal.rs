//! 상대만 남은 판(rules.md §10.3): 언제 누구에게 전체 지도가 보이는가, 본 사람이 판에 돌아갈 길이 없는가, 호스트가
//! 끝낸 판이 기록에서도 거기서 끝나는가.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

use persist::{CommandLog, LOG_FILE, Record, read_log, verify_dir};
use server::film::Watched;
use server::maps::Maps;
use server::message::{ErrorCode, Outgoing, Phase, Status};
use server::outbox::{self, OUTBOX_CAPACITY, Queue};
use server::room::{ClientId, Event, Room, RoomConfig};
use server::seat::SEAT_CAPACITY;
use server::storage::OpenError;
use sim::{FactionId, Order, World};
use tokio::sync::mpsc::error::TryRecvError;
use tokio::sync::{mpsc, oneshot};
use view::View;

fn load(scenario: &str) -> World {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    data::load(&data, scenario).unwrap()
}

fn world(scenario: &str, time_limit: Option<u64>) -> World {
    // 검사마다 여러 번 여는데 유럽을 읽는 데 오래 걸린다. 한 번 읽어 복제한다.
    static EUROPE: LazyLock<World> = LazyLock::new(|| load("europe"));
    let mut world = match scenario {
        "europe" => EUROPE.clone(),
        other => load(other),
    };
    world.time_limit = time_limit;
    world
}

fn open(scenario: &str, time_limit: Option<u64>, fill: bool, dir: Option<&Path>) -> Room {
    try_open(scenario, time_limit, fill, dir).unwrap()
}

fn try_open(
    scenario: &str,
    time_limit: Option<u64>,
    fill: bool,
    dir: Option<&Path>,
) -> Result<Room, OpenError> {
    Room::open(RoomConfig {
        search: Duration::ZERO,
        fill,
        id: "m".into(),
        maps: Maps::only(world(scenario, time_limit), Vec::new()),
        seed: 1,
        dir: dir.map(PathBuf::from),
        hash_interval: 24,
        snapshot_interval: 240,
        speeds: vec![Duration::from_secs(3600); 2],
    })
}

/// 앉은 사람 하나. 화면처럼 스냅샷에 델타를 얹어 간다.
struct Person {
    id: ClientId,
    faction: FactionId,
    queue: Queue,
    token: String,
    match_key: String,
    view: Option<View>,
    whole: bool,
    status: Option<Status>,
    errors: Vec<ErrorCode>,
}

impl Person {
    /// 앉으려고 한다. 앉지 못하면 `None`이다.
    fn try_join(room: &mut Room, id: u64, faction: &str, token: &str) -> Option<Person> {
        let (outbox, queue) = outbox::channel(OUTBOX_CAPACITY);
        let (dropped, _) = oneshot::channel();
        room.handle(Event::Join {
            client: ClientId(id),
            name: faction.into(),
            faction: faction.into(),
            token: token.into(),
            beside: false,
            scenario: None,
            versus: false,
            outbox,
            dropped,
        });
        room.settle();
        let factions = &room.world().factions;
        let index = factions.iter().position(|f| f.key == faction).unwrap();
        let mut person = Person {
            id: ClientId(id),
            faction: FactionId::from_index(index),
            queue,
            token: String::new(),
            match_key: String::new(),
            view: None,
            whole: false,
            status: None,
            errors: Vec::new(),
        };
        person.read();
        person.view.is_some().then_some(person)
    }

    fn join(room: &mut Room, id: u64, faction: &str) -> Person {
        Person::try_join(room, id, faction, "").unwrap()
    }

    fn read(&mut self) {
        while let Ok(message) = self.queue.try_recv() {
            match message {
                Outgoing::Welcome {
                    token, match_key, ..
                } => (self.token, self.match_key) = (token, match_key),
                Outgoing::Snapshot { view, whole } => (self.view, self.whole) = (Some(view), whole),
                Outgoing::Delta(delta) => self.view.as_mut().unwrap().apply(&delta),
                Outgoing::Status(status) => self.status = Some(status),
                Outgoing::Error(e) => self.errors.push(e.code),
                Outgoing::CommandResult { .. } => {}
                Outgoing::Charges(_)
                | Outgoing::PartnerPlans { .. }
                | Outgoing::JoinRequests(_)
                | Outgoing::HandedOver { .. } => unreachable!("everybody leads a faction alone"),
            }
        }
    }

    /// 안개가 있는 자기 나라의 뷰만 받았는가.
    fn sees_own(&mut self, room: &Room) -> bool {
        self.read();
        let own = View::build(room.world(), room.state(), self.faction);
        !self.whole && self.view.as_ref() == Some(&own)
    }

    /// 전체 지도를 받았는가. 제한 시간이 없는 판에서 쓴다.
    fn sees_all(&mut self, room: &Room) -> bool {
        self.read();
        self.whole && self.view.as_ref() == Some(&View::whole(room.state()))
    }
}

fn start(room: &mut Room, host: &Person) {
    room.handle(Event::Start { client: host.id });
    room.settle();
}

fn tick(room: &mut Room) {
    room.tick().unwrap();
    room.settle();
}

/// 항복하고 그것이 적용되는 틱을 돌린다.
fn surrender(room: &mut Room, person: &Person) {
    room.handle(Event::Command {
        client: person.id,
        seq: 1,
        order: Some(Order::Surrender),
    });
    tick(room);
}

/// "여기서 끝내기"를 누른다. 루프가 하는 것처럼 방이 받아들였을 때만 끝낸다.
fn stop(room: &mut Room, person: &Person, match_key: &str) -> bool {
    room.handle(Event::Said {
        match_key: match_key.into(),
        event: Box::new(Event::Stop { client: person.id }),
    });
    let wanted = room.stop_wanted();
    if wanted {
        room.stop().unwrap();
    }
    room.settle();
    wanted
}

fn phase(room: &Room) -> Phase {
    room.info().borrow().phase
}

fn ask(room: &mut Room, person: &Person, tick: u64) -> Watched {
    let (reply, answer) = oneshot::channel();
    room.handle(Event::Watch {
        token: person.token.clone(),
        match_key: person.match_key.clone(),
        tick,
        reply,
    });
    answer.blocking_recv().unwrap()
}

/// 끝난 판을 다시 돌려 `tick`의 모습을 받는다.
fn watch(room: &mut Room, person: &Person, tick: u64) -> (View, u64) {
    loop {
        match ask(room, person, tick) {
            Watched::Shown { view, end } => return (*view, end),
            Watched::Checking { .. } => std::thread::sleep(Duration::from_millis(5)),
            other => panic!("{other:?}"),
        }
    }
}

/// 살아 있는 나라 어디에도 사람이 앉지 못하는가.
fn closed(room: &mut Room) -> bool {
    let factions = room.world().factions.iter().zip(&room.state().factions);
    let living = factions.filter(|(_, book)| book.defeat.is_none());
    let living: Vec<String> = living.map(|(f, _)| f.key.clone()).collect();
    assert!(living.len() > 1);
    let mut living = living.iter();
    living.all(|key| Person::try_join(room, 99, key, "").is_none())
}

/// 유럽에서 독일 하나로 시작해 두 틱을 두고 항복한 판. 상대만 남았다.
fn left_to_opponents(time_limit: Option<u64>, dir: Option<&Path>) -> (Room, Person) {
    let mut room = open("europe", time_limit, true, dir);
    let mut host = Person::join(&mut room, 1, "germany");
    start(&mut room, &host);
    tick(&mut room);
    tick(&mut room);
    assert!(host.sees_own(&room));
    surrender(&mut room, &host);
    assert_eq!(phase(&room), Phase::Running);
    host.read();
    assert!(host.whole);
    (room, host)
}

/// 먼저 진 사람에게는 국경만 보인다. 마지막 사람이 지면 그 틱부터 앉은 사람 모두에게 전체가 보인다.
#[test]
fn the_whole_map_opens_when_the_last_person_is_out() {
    let mut room = open("europe", None, true, None);
    let mut first = Person::join(&mut room, 1, "germany");
    let mut last = Person::join(&mut room, 2, "poland");
    assert!(first.sees_own(&room) && last.sees_own(&room)); // 대기실
    start(&mut room, &first);
    tick(&mut room);
    assert!(first.sees_own(&room) && last.sees_own(&room));

    surrender(&mut room, &first);
    for _ in 0..2 {
        assert!(first.sees_own(&room) && last.sees_own(&room));
        tick(&mut room);
    }
    // 진 나라에 새로 앉아도 그렇다.
    room.handle(Event::Leave { client: first.id });
    let mut guest = Person::join(&mut room, 3, "germany");
    assert!(guest.sees_own(&room));
    assert_eq!(ask(&mut room, &guest, 0), Watched::Refused);

    surrender(&mut room, &last);
    assert_eq!(phase(&room), Phase::Running);
    for _ in 0..3 {
        assert!(guest.sees_all(&room) && last.sees_all(&room));
        tick(&mut room);
    }
    // 새로고침한 사람도, 진 나라에 새로 앉은 사람도 전체를 본다. 다시 보기는 판이 끝나야 열린다.
    let mut last = Person::try_join(&mut room, 4, "poland", &last.token).unwrap();
    room.handle(Event::Leave { client: guest.id });
    let mut guest = Person::join(&mut room, 5, "germany");
    assert!(last.sees_all(&room) && guest.sees_all(&room));
    assert_eq!(ask(&mut room, &last, 0), Watched::Refused);
}

/// 사람이 앉을 수 있는 나라가 하나라도 살아 있으면 아무에게도 전체가 보이지 않는다: 사람이 나가 비었든, 처음부터
/// 비워 두었든.
#[test]
fn a_nation_a_person_could_lead_keeps_the_fog() {
    // 자리를 비운 사람은 돌아올 수 있다.
    let mut room = open("europe", None, true, None);
    let mut host = Person::join(&mut room, 1, "germany");
    let away = Person::join(&mut room, 2, "poland");
    start(&mut room, &host);
    tick(&mut room);
    room.handle(Event::Leave { client: away.id });
    surrender(&mut room, &host);
    tick(&mut room);
    assert!(host.sees_own(&room));
    assert!(!stop(&mut room, &host, &host.match_key));
    assert!(Person::try_join(&mut room, 3, "poland", "").is_some());

    // 상대를 끄고 시작했다.
    let mut room = open("europe", None, false, None);
    let mut host = Person::join(&mut room, 1, "germany");
    start(&mut room, &host);
    surrender(&mut room, &host);
    tick(&mut room);
    assert!(host.sees_own(&room));
    assert!(!stop(&mut room, &host, &host.match_key));
    assert_eq!(phase(&room), Phase::Running);
}

/// 혼자 하던 사람이 항복하지 않고 나간 판은 비어 있을 뿐 그 사람의 것이다. 아무에게도 전체를 보이지 않고, 돌아와 잇는다.
#[test]
fn a_person_who_only_left_comes_back_to_the_fog() {
    let mut room = open("europe", None, true, None);
    let host = Person::join(&mut room, 1, "germany");
    start(&mut room, &host);
    tick(&mut room);
    room.handle(Event::Leave { client: host.id });
    room.settle();
    tick(&mut room);
    // 다른 나라는 모두 상대의 것이라, 빈 나라 하나가 안개를 지킨다.
    let mut back = Person::join(&mut room, 2, "germany");
    assert!(back.sees_own(&room));
    assert!(!stop(&mut room, &back, &back.match_key));
    tick(&mut room);
    assert!(back.sees_own(&room));

    // 항복한 뒤에 나갔다 돌아오면 진 나라에 앉아 전체를 본다.
    surrender(&mut room, &back);
    room.handle(Event::Leave { client: back.id });
    room.settle();
    let mut back = Person::join(&mut room, 3, "germany");
    assert!(back.sees_all(&room));
}

/// 나간 사람의 나라가 비어 있는 동안 남은 사람이 져도 보이지 않는다. 그 빈 나라까지 지면 그때 보인다.
#[test]
fn the_whole_map_waits_for_a_nation_left_empty() {
    let mut room = open("europe", None, true, None);
    let mut host = Person::join(&mut room, 1, "germany");
    let away = Person::join(&mut room, 2, "poland");
    start(&mut room, &host);
    tick(&mut room);
    room.handle(Event::Leave { client: away.id });
    surrender(&mut room, &host);
    for _ in 0..3 {
        assert!(host.sees_own(&room));
        tick(&mut room);
    }
    // 돌아와 항복하고 바로 나간다. 비어 있는 채로 다음 틱에 진다.
    let away = Person::join(&mut room, 3, "poland");
    room.handle(Event::Command {
        client: away.id,
        seq: 1,
        order: Some(Order::Surrender),
    });
    room.handle(Event::Leave { client: away.id });
    room.settle();
    assert!(host.sees_own(&room));
    tick(&mut room);
    assert_eq!(phase(&room), Phase::Running);
    assert!(host.sees_all(&room));
}

/// 호스트가 끝낸 판도 서버 하나의 것이다. 켜져 있는 동안 두 번째 서버는 열지 못한다.
#[test]
fn a_match_ended_by_the_host_stays_locked() {
    let dir = tempfile::tempdir().unwrap();
    let (mut room, host) = left_to_opponents(None, Some(dir.path()));
    assert!(stop(&mut room, &host, &host.match_key));
    let second = || try_open("europe", None, true, Some(dir.path()));
    let refused = second().err().unwrap();
    assert!(refused.to_string().contains("another server"), "{refused}");
    drop(room);
    assert_eq!(phase(&second().unwrap()), Phase::Ended);
}

/// 마지막 사람이 지면서 판도 끝나면 전과 같다: 끝난 순간의 내 시야다.
#[test]
fn a_match_that_ends_with_its_last_person_ends_as_before() {
    let mut room = open("sample", None, true, None);
    let mut host = Person::join(&mut room, 1, "azure");
    start(&mut room, &host);
    tick(&mut room);
    surrender(&mut room, &host);
    assert_eq!(phase(&room), Phase::Ended);
    assert!(host.sees_own(&room));
    assert!(!host.status.unwrap().result.unwrap().stopped);

    // 제한 시간의 마지막 틱에 항복한 것도 같다.
    let mut room = open("europe", Some(2), true, None);
    let mut host = Person::join(&mut room, 1, "germany");
    start(&mut room, &host);
    tick(&mut room);
    surrender(&mut room, &host);
    assert_eq!(phase(&room), Phase::Ended);
    assert!(host.sees_own(&room));
}

/// 제한 시간이 있는 판에서는 전부터 보이던 생산량의 합이 그대로 보인다.
#[test]
fn the_scores_of_a_timed_match_stay_in_sight() {
    let (mut room, mut host) = left_to_opponents(Some(900), None);
    tick(&mut room);
    host.read();
    let scores = room.state().output(room.world());
    assert!(!scores.is_empty());
    let whole = View {
        scores,
        ..View::whole(room.state())
    };
    assert!(host.whole && host.view == Some(whole));
}

/// 전체가 보이면 살아 있는 나라에 아무도 앉지 못한다. 상대가 거듭 죽어도, 껐다 켜도, 갑자기 꺼져도.
#[test]
fn whoever_saw_the_whole_map_cannot_get_back_in() {
    let dir = tempfile::tempdir().unwrap();
    let (mut room, mut host) = left_to_opponents(None, Some(dir.path()));
    let revealed = room.state().tick;
    // 전체를 보일 때 그 틱은 이미 디스크에 있다. 갑자기 꺼져도 그 앞으로 되감기지 않는다.
    let log = read_log(&dir.path().join(LOG_FILE)).unwrap();
    assert!(!revealed.is_multiple_of(24));
    assert!(matches!(log.records.last(), Some(Record::Hash { tick, .. }) if *tick == revealed));
    assert!(closed(&mut room));

    // 상대가 앉자마자 죽는다. 열 번을 넘으면 더 앉히지 않되 나라를 비우지도 않는다.
    let mut seated = vec![0; room.world().factions.len()];
    for _ in 0..13 {
        for (faction, _) in room.vacant_seats() {
            let (line, news) = mpsc::channel(SEAT_CAPACITY);
            room.seat(faction, line);
            seated[faction.index()] += 1;
            drop(news);
        }
        tick(&mut room);
    }
    let of_host = host.faction.index();
    let expected = (0..seated.len()).map(|index| if index == of_host { 0 } else { 10 });
    assert_eq!(seated, expected.collect::<Vec<_>>());
    assert!(closed(&mut room));
    assert!(host.sees_all(&room));
    drop(room); // 내리지 않고 꺼졌다

    let mut room = open("europe", None, true, Some(dir.path()));
    assert!(room.state().tick >= revealed);
    assert!(closed(&mut room));
    let mut host = Person::join(&mut room, 1, "germany");
    assert!(host.sees_all(&room));
    tick(&mut room);
    assert!(host.sees_all(&room));
}

/// 호스트만, 전체가 보이는 흐르는 판에서만 끝낼 수 있다.
#[test]
fn only_the_host_of_a_match_left_to_opponents_ends_it() {
    let mut room = open("europe", None, true, None);
    let mut host = Person::join(&mut room, 1, "germany");
    let mut guest = Person::join(&mut room, 2, "poland");
    assert!(!stop(&mut room, &host, &host.match_key)); // 대기실
    start(&mut room, &host);
    tick(&mut room);
    assert!(!stop(&mut room, &host, &host.match_key));
    surrender(&mut room, &host);
    assert!(!stop(&mut room, &host, &host.match_key)); // 남은 사람이 있다
    surrender(&mut room, &guest);
    host.read();
    assert_eq!(host.errors, []);

    assert!(!stop(&mut room, &guest, &guest.match_key));
    guest.read();
    assert_eq!(guest.errors, [ErrorCode::NotHost]);
    assert!(!stop(&mut room, &host, "another match"));
    assert_eq!(phase(&room), Phase::Running);

    // 호스트가 스스로 나가면 곧바로 다음 사람이 호스트다. 멈춘 판에서도 끝낼 수 있다.
    room.handle(Event::Quit { client: host.id });
    room.handle(Event::SetPause {
        client: guest.id,
        paused: true,
    });
    room.settle();
    let (line, mut news) = mpsc::channel(SEAT_CAPACITY);
    let (faction, _) = room.vacant_seats()[0];
    room.seat(faction, line);
    while news.try_recv().is_ok() {}
    let at = room.state().tick;
    assert!(stop(&mut room, &guest, &guest.match_key));
    assert_eq!((phase(&room), room.state().tick), (Phase::Ended, at));
    assert!(guest.sees_all(&room));
    let status = guest.status.clone().unwrap();
    assert!(status.paused.is_none() && status.result.unwrap().stopped);
    assert!(room.vacant_seats().is_empty());
    assert_eq!(news.try_recv().err(), Some(TryRecvError::Disconnected)); // 상대를 내보냈다
    assert!(!stop(&mut room, &guest, &guest.match_key)); // 이미 끝났다
}

/// 끝낸 판의 판정은 그 틱에 제한 시간이 다 된 것과 같고, 기록에서 다시 열어도, 검증해도, 다시 보아도 같다. 원래의 제한
/// 시간이 있어도, 기록을 남기지 않아도 그렇다. 새 판은 원래의 제한 시간으로 열린다.
#[test]
fn a_match_ended_by_the_host_is_the_same_from_its_record() {
    // 24틱은 해시를 이미 적은 틱이다.
    for (limit, end, kept) in [
        (None, 5, true),
        (Some(900), 24, true),
        (Some(900), 5, false),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let at = kept.then_some(dir.path());
        let (mut room, mut host) = left_to_opponents(limit, at);
        while room.state().tick < end {
            tick(&mut room);
        }
        assert!(stop(&mut room, &host, &host.match_key));
        host.read();
        let status = host.status.clone().unwrap();
        assert_eq!((status.phase, status.time_limit), (Phase::Ended, limit));
        let result = status.result.unwrap();
        assert!(result.stopped);
        let timed = world("europe", Some(end));
        assert_eq!(Some(&result.outcome), room.state().outcome(&timed).as_ref());

        if kept {
            let hash = room.state().hash();
            drop(room); // 내리지 않고 꺼졌다
            let report = verify_dir(world("europe", limit), dir.path()).unwrap();
            assert_eq!((report.last_tick, report.stopped), (end, true));
            assert_eq!(report.final_hash, hash);
            room = open("europe", limit, true, at);
            host = Person::join(&mut room, 1, "germany");
            assert!(host.whole);
            let status = host.status.clone().unwrap();
            assert_eq!((status.phase, status.time_limit), (Phase::Ended, limit));
            assert_eq!(status.result.unwrap(), result);
            assert_eq!((room.state().tick, room.state().hash()), (end, hash));
        }
        let (last, over) = watch(&mut room, &host, u64::MAX);
        assert_eq!((last, over), (View::whole(room.state()), end));
        assert_eq!(watch(&mut room, &host, 1).0.tick, 1);

        room.handle(Event::Rematch { client: host.id });
        assert!(room.rematch_wanted());
        room.rematch().unwrap();
        room.settle();
        assert!(host.sees_own(&room));
        assert_eq!(host.status.clone().unwrap().time_limit, limit);
        assert_eq!(room.world().time_limit, limit);
        start(&mut room, &host);
        for _ in 0..=end {
            tick(&mut room);
        }
        assert_eq!(phase(&room), Phase::Running);
        assert!(host.sees_own(&room));
        if kept {
            drop(room);
            assert_eq!(open("europe", limit, true, at).world().time_limit, limit);
        }
    }
}

/// 전체를 보다가 제한 시간이 먼저 됐으면 호스트가 끝낸 것이 아니다. 마지막 틱까지 전체가 보인다.
#[test]
fn time_that_runs_out_first_is_not_the_hosts_doing() {
    let dir = tempfile::tempdir().unwrap();
    let (mut room, mut host) = left_to_opponents(Some(5), Some(dir.path()));
    while phase(&room) == Phase::Running {
        tick(&mut room);
    }
    assert_eq!(room.state().tick, 5);
    assert!(!stop(&mut room, &host, &host.match_key));
    host.read();
    assert!(host.whole);
    let result = host.status.unwrap().result.unwrap();
    assert!(!result.stopped);
    room.shutdown().unwrap();
    let report = verify_dir(world("europe", Some(5)), dir.path()).unwrap();
    assert_eq!((report.last_tick, report.stopped), (5, false));
}

/// 제한 시간을 기록하지 않던 때의 판을 이어 열자마자 끝내도, 원래의 제한 시간이 먼저 적혀 끝낸 틱과 섞이지 않는다.
#[test]
fn an_old_record_without_its_limit_gets_it_before_the_end() {
    let dir = tempfile::tempdir().unwrap();
    let (mut room, _) = left_to_opponents(Some(900), Some(dir.path()));
    room.shutdown().unwrap();
    drop(room);
    let path = dir.path().join(LOG_FILE);
    let log = read_log(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    let mut old = CommandLog::create(&path, &log.header).unwrap();
    for record in log.records.iter().filter(|r| r.kind() != "LIMIT") {
        old.append(record).unwrap();
    }
    old.sync().unwrap();
    drop(old);

    let mut room = open("europe", Some(900), true, Some(dir.path()));
    let host = Person::join(&mut room, 1, "germany");
    let tick = room.state().tick;
    assert!(stop(&mut room, &host, &host.match_key));
    drop(room);
    let records = read_log(&path).unwrap().records;
    let limits: Vec<_> = records.iter().filter(|r| r.kind() == "LIMIT").collect();
    let limit = |limit| Record::Limit { tick, limit };
    assert_eq!(limits, [&limit(Some(900)), &limit(Some(tick))]);
    let report = verify_dir(world("europe", Some(900)), dir.path()).unwrap();
    assert_eq!((report.last_tick, report.stopped), (tick, true));
    let room = open("europe", Some(900), true, Some(dir.path()));
    assert_eq!(phase(&room), Phase::Ended);
}
