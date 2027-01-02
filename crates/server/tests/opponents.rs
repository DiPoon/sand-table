//! 방에 앉은 상대: 사람으로 세지 않고, 시작할 때 빈 나라를 맡고, 서버를 껐다 켜도 이어지고, 낸 명령이
//! 기록에 남는다(docs/opponents.md §4).

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use common::match_dir;
use opponent::{Policy, Written};
use persist::{LOG_FILE, Record, read_log, verify_dir};
use server::crew::Place;
use server::maps::Maps;
use server::message::{ErrorCode, Outgoing, Phase, Status};
use server::outbox::{self, Queue};
use server::room::{ClientId, Event, Room, RoomConfig};
use server::room_loop;
use server::seat::{News, SEAT_CAPACITY, Seat, written};
use sim::{FactionId, Order, World};
use tokio::sync::{mpsc, oneshot};

const AZURE: u8 = 1;
const CRIMSON: u8 = 2;

fn faction(number: u8) -> FactionId {
    FactionId::new(number).unwrap()
}

fn world(scenario: &str) -> World {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let mut world = data::load(&data, scenario).unwrap();
    world.time_limit = None;
    world
}

fn config(world: World, dir: Option<PathBuf>) -> RoomConfig {
    RoomConfig {
        id: "m".into(),
        maps: Maps::only(world, Vec::new()),
        seed: 1,
        dir,
        hash_interval: 24,
        snapshot_interval: 48,
        speeds: vec![Duration::from_millis(2)],
        fill: true,
        search: Duration::ZERO,
    }
}

/// 사람 하나의 받는 쪽.
struct Person {
    id: ClientId,
    queue: Queue,
}

impl Person {
    fn join(room: &mut Room, id: u64, faction: &str) -> Self {
        let (event, queue) = join(id, faction);
        room.handle(event);
        room.settle();
        Self {
            id: ClientId(id),
            queue,
        }
    }

    fn drain(&mut self) -> Vec<Outgoing> {
        std::iter::from_fn(|| self.queue.try_recv().ok()).collect()
    }

    /// 지금까지 받은 마지막 방의 상태.
    fn status(&mut self) -> Status {
        let messages = self.drain().into_iter().rev();
        let mut statuses = messages.filter_map(|m| match m {
            Outgoing::Status(status) => Some(status),
            _ => None,
        });
        statuses.next().unwrap()
    }

    /// 지금까지 받은 오류의 코드.
    fn errors(&mut self) -> Vec<ErrorCode> {
        let errors = self.drain().into_iter().filter_map(|m| match m {
            Outgoing::Error(e) => Some(e.code),
            _ => None,
        });
        errors.collect()
    }
}

fn join(id: u64, faction: &str) -> (Event, Queue) {
    let (outbox, queue) = outbox::channel(4096);
    let (dropped, _) = oneshot::channel();
    let event = Event::Join {
        client: ClientId(id),
        name: faction.into(),
        faction: faction.into(),
        token: String::new(),
        beside: false,
        scenario: None,
        versus: false,
        outbox,
        dropped,
    };
    (event, queue)
}

/// 스레드 없이 상대를 앉히고 부른다. 방의 루프가 하는 일을 차례를 정해 한다.
#[derive(Default)]
struct Seats(Vec<(ClientId, mpsc::Receiver<News>, Seat)>);

impl Seats {
    /// 빈 자리를 채우고, 모두에게 온 것을 보이고, 낸 명령을 방에 넣는다. 명령의 수를 돌려준다.
    fn play(&mut self, room: &mut Room) -> usize {
        for (f, policy) in room.vacant_seats() {
            let seat = Seat::new(room.world(), f, policy);
            let (line, news) = mpsc::channel(SEAT_CAPACITY);
            self.0.push((room.seat(f, line), news, seat));
        }
        let mut sent = 0;
        for (client, news, seat) in &mut self.0 {
            let mut latest = None;
            while let Ok(message) = news.try_recv() {
                match message {
                    News::Look(sight) => latest = Some(sight.view()),
                    News::Refused(seq) => seat.refused(seq),
                }
            }
            for (seq, order) in latest.map_or(Vec::new(), |view| seat.turn(&view)) {
                sent += 1;
                room.handle(Event::Command {
                    client: *client,
                    seq,
                    order: Some(order),
                });
            }
        }
        room.settle();
        sent
    }

    fn run(&mut self, room: &mut Room, ticks: u64) -> usize {
        let mut sent = 0;
        for _ in 0..ticks {
            sent += self.play(room);
            room.tick().unwrap();
            room.settle();
        }
        sent
    }
}

fn start(room: &mut Room, host: &Person) {
    room.handle(Event::Start { client: host.id });
    room.settle();
}

fn set_pause(room: &mut Room, person: &Person, paused: bool) {
    room.handle(Event::SetPause {
        client: person.id,
        paused,
    });
    room.settle();
}

/// 상대는 사람의 목록에 없고 호스트가 되지 않으며, 사람이 모두 나가면 판이 멈춘다.
#[test]
fn opponents_are_not_people() {
    let mut room = Room::open(config(world("sample"), None)).unwrap();
    let mut a = Person::join(&mut room, 1, "azure");
    let lobby = a.status();
    assert!(lobby.fill);
    assert!(lobby.opponents.is_empty(), "{lobby:?}");
    start(&mut room, &a);
    let mut seats = Seats::default();
    assert!(seats.run(&mut room, 10) > 0, "상대가 명령한다");

    let status = a.status();
    assert_eq!(status.opponents, [faction(CRIMSON)]);
    assert_eq!(status.host, Some(Place::first(faction(AZURE))));
    let players: Vec<_> = status.players.iter().map(|p| p.place.faction).collect();
    assert_eq!(players, [faction(AZURE)]);
    let info = room.info().borrow().clone();
    let slots: Vec<_> = info
        .factions
        .iter()
        .map(|f| (&f.player, f.opponent))
        .collect();
    assert_eq!(slots, [(&Some("azure".into()), false), (&None, true)]);

    // 상대가 맡은 나라에는 들어갈 수 없다.
    let mut b = Person::join(&mut room, 2, "crimson");
    assert_eq!(b.errors(), [ErrorCode::FactionTaken]);

    assert!(room.is_running());
    room.handle(Event::Leave { client: a.id });
    room.settle();
    room.stop_awaiting(Place::first(faction(AZURE)));
    room.settle();
    assert!(!room.is_running(), "사람이 없으면 멈춘다");
    // 멈춘 방에서 상대가 무엇을 해도 다시 돌지 않는다.
    seats.play(&mut room);
    assert!(!room.is_running());
    let mut again = Person::join(&mut room, 3, "azure");
    assert_eq!(again.status().host, Some(Place::first(faction(AZURE))));
    set_pause(&mut room, &again, false);
    assert!(room.is_running());
}

/// 호스트가 대기실에서 끄면 빈 나라는 비어 있고, 도중에 사람이 들어올 수 있다.
#[test]
fn the_host_may_leave_the_empty_factions_empty() {
    let mut room = Room::open(config(world("sample"), None)).unwrap();
    let mut a = Person::join(&mut room, 1, "azure");
    let mut b = Person::join(&mut room, 2, "crimson");
    let set = |room: &mut Room, person: &Person, fill| {
        room.handle(Event::SetOpponents {
            client: person.id,
            fill,
        });
        room.settle();
    };
    set(&mut room, &b, false);
    assert_eq!(b.errors(), [ErrorCode::NotHost]);
    assert!(a.status().fill);
    set(&mut room, &a, false);
    assert!(!a.status().fill);
    room.handle(Event::Leave { client: b.id });
    start(&mut room, &a);
    assert_eq!(room.vacant_seats(), []);
    // 시작한 다음에는 바꿀 수 없다.
    set(&mut room, &a, true);
    let status = a.status();
    assert!(!status.fill && status.opponents.is_empty(), "{status:?}");
    let mut c = Person::join(&mut room, 3, "crimson");
    assert_eq!(c.errors(), []);
    assert_eq!(a.status().players.len(), 2);
}

/// 멈춘 판을, 틱을 기다리는 명령이 있고 상대가 앉은 채로 접어도, 새 판은 처음부터 여는 판과 같다: 흐르고, 앞 판의 명령이
/// 없고, 상대가 새로 앉는다.
#[test]
fn nothing_of_a_match_given_up_halfway_is_left_in_the_next() {
    let mut room = Room::open(config(world("sample"), None)).unwrap();
    let mut a = Person::join(&mut room, 1, "azure");
    start(&mut room, &a);
    assert!(Seats::default().play(&mut room) > 0, "명령이 기다린다");
    set_pause(&mut room, &a, true);
    room.handle(Event::Rematch { client: a.id });
    room.rematch().unwrap();
    room.settle();
    start(&mut room, &a);
    assert!(room.is_running(), "{:?}", a.status());
    assert_eq!(room.vacant_seats().len(), 1, "상대가 앉을 자리가 비었다");
    room.tick().unwrap();

    let seed = room.state().seed;
    let fresh = RoomConfig {
        seed,
        ..config(world("sample"), None)
    };
    let mut fresh = Room::open(fresh).unwrap();
    let b = Person::join(&mut fresh, 1, "azure");
    start(&mut fresh, &b);
    fresh.tick().unwrap();
    assert_eq!(room.state().hash(), fresh.state().hash());
}

/// 상대가 맡은 나라에는 도중에 들어갈 수 없지만, 호스트가 새 판을 열면 들어갈 수 있다. 앞 판의 상대는 새 판에서 아무것도 하지
/// 못한다.
#[test]
fn a_new_match_opens_the_seats_of_the_opponents() {
    let mut room = Room::open(config(world("sample"), None)).unwrap();
    let a = Person::join(&mut room, 1, "azure");
    start(&mut room, &a);
    let mut seats = Seats::default();
    seats.play(&mut room);
    let taken = |room: &Room| {
        let info = room.info().borrow().clone();
        (info.host, info.factions[1].opponent)
    };
    assert_eq!(taken(&room), (Some("azure".into()), true));
    room.handle(Event::Rematch { client: a.id });
    assert!(room.rematch_wanted());
    room.rematch().unwrap();
    room.settle();
    assert_eq!(taken(&room), (Some("azure".into()), false));
    let before = room.state().hash();
    seats.play(&mut room);
    assert_eq!(room.state().hash(), before);
    let mut b = Person::join(&mut room, 2, "crimson");
    assert_eq!(b.errors(), []);
    start(&mut room, &a);
    assert_eq!(room.vacant_seats(), []);
}

/// 사람이 시작할 때 잡고 있던 나라는 나가도 상대가 이어받지 않는다.
#[test]
fn a_faction_a_person_started_with_stays_theirs() {
    let mut room = Room::open(config(world("sample"), None)).unwrap();
    let a = Person::join(&mut room, 1, "azure");
    let b = Person::join(&mut room, 2, "crimson");
    start(&mut room, &a);
    room.handle(Event::Leave { client: b.id });
    room.settle();
    assert_eq!(room.vacant_seats(), []);
    let mut b = Person::join(&mut room, 3, "crimson");
    assert_eq!(b.errors(), []);
}

/// 서버를 껐다 켜도 같은 나라를 상대가 맡고, 멈춘 판을 재개하면 곧 다시 지휘한다. 기록만으로 같은 판이
/// 된다.
#[test]
fn a_restarted_match_goes_on_and_its_log_alone_gives_it_again() {
    let dir = match_dir();
    let at = || Some(dir.path().to_path_buf());
    let world = world("sample");
    let mut room = Room::open(config(world.clone(), at())).unwrap();
    let a = Person::join(&mut room, 1, "azure");
    start(&mut room, &a);
    let mut sent = Seats::default().run(&mut room, 60);
    room.shutdown().unwrap();
    drop(room);

    let mut room = Room::open(config(world.clone(), at())).unwrap();
    let info = room.info().borrow().clone();
    let led: Vec<_> = info.factions.iter().map(|f| f.opponent).collect();
    assert_eq!(led, [false, true]);
    assert_eq!((info.phase, room.is_running()), (Phase::Running, false));
    let a = Person::join(&mut room, 1, "azure");
    set_pause(&mut room, &a, false);
    let mut seats = Seats::default();
    sent += seats.run(&mut room, 2);
    let [(_, _, seat)] = &seats.0[..] else {
        panic!("상대 하나")
    };
    // 두 틱 만에 국경을 맡은 야전군이 다시 있다.
    let armies = seat.opponent().staff().observed().0;
    assert!(armies.iter().any(|a| a.field && a.running), "{armies:?}");
    sent += seats.run(&mut room, 58);
    let last = room.state().hash();
    room.shutdown().unwrap();

    let records = read_log(&dir.path().join(LOG_FILE)).unwrap().records;
    let commands = records.iter().filter_map(|r| match r {
        Record::Commands { commands, .. } => Some(commands),
        Record::Hash { .. } | Record::Limit { .. } => None,
    });
    let led = commands.flatten().filter(|c| c.faction == faction(CRIMSON));
    let logged = led.count();
    assert!(
        sent > 0 && logged == sent,
        "낸 명령 {sent}, 기록에 {logged}"
    );
    let verified = verify_dir(world, dir.path()).unwrap();
    assert_eq!((verified.last_tick, verified.final_hash), (120, last));
}

/// 시나리오에 적힌 방침이 뜻 그대로 상대에게 간다.
#[test]
fn a_written_policy_reaches_the_opponents() {
    let fixed = Written::Fixed;
    assert_eq!(written(data::Policy::Attack), fixed(Policy::Attack));
    assert_eq!(written(data::Policy::Defend), fixed(Policy::Defend));
    assert_eq!(written(data::Policy::Free), Written::Free);
}

/// 시나리오에 적힌 대로 연 유럽의 방. 나라 열이 모두 자유다. 시드는 `seed`다.
fn free_room(seed: u64, dir: Option<PathBuf>) -> Room {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let (world, policies) = data::load_with_policies(&data, "europe").unwrap();
    let policies = policies.into_iter().map(written).collect();
    let mut settings = config(world.clone(), dir);
    settings.seed = seed;
    settings.maps = Maps::only(world, policies);
    Room::open(settings).unwrap()
}

/// 자유인 나라의 방침은 판의 시드로 정해진다. 서버가 갑자기 죽었다가 다른 시드의 옵션으로 켜져도 그대로이고,
/// 새 판은 새로 정한다.
#[test]
fn free_policies_belong_to_the_match() {
    let dir = match_dir();
    let at = || Some(dir.path().to_path_buf());
    let mut room = free_room(5, at());
    let host = Person::join(&mut room, 1, "germany");
    start(&mut room, &host);
    let before = room.vacant_seats();
    assert_eq!(before.len(), 9);
    let settled = opponent::settle(&[Written::Free; 10], 5);
    assert!(before.iter().all(|&(f, p)| p == settled[f.index()]));
    for _ in 0..30 {
        room.tick().unwrap();
    }
    // 끄는 절차 없이 버린다. 로그에는 24틱의 해시까지만 남는다.
    drop(room);

    let mut room = free_room(9, at());
    let host = Person::join(&mut room, 1, "germany");
    assert_eq!(room.state().tick, 24);
    assert_eq!(room.vacant_seats(), before);

    room.handle(Event::Command {
        client: host.id,
        seq: 1,
        order: Some(Order::Surrender),
    });
    room.tick().unwrap();
    room.settle();
    room.handle(Event::Stop { client: host.id });
    assert!(room.stop_wanted());
    room.stop().unwrap();
    room.rematch().unwrap();
    assert_eq!(room.state().seed, 6);
    room.handle(Event::Start { client: host.id });
    room.settle();
    let after = room.vacant_seats();
    assert_eq!(after.len(), 9);
    assert_ne!(after, before);
}

/// 누가 어느 나라에 앉든 나머지 나라의 방침과 깨어나는 때는 같다.
#[test]
fn who_sits_where_changes_no_policy() {
    let seats = |people: &[&str]| {
        let mut room = free_room(3, None);
        let ids = 1..;
        let people: Vec<_> = ids
            .zip(people)
            .map(|(id, faction)| Person::join(&mut room, id, faction))
            .collect();
        start(&mut room, &people[0]);
        let seats = room.vacant_seats();
        assert_eq!(seats.len(), 10 - people.len());
        seats
    };
    let settled = opponent::settle(&[Written::Free; 10], 3);
    for people in [
        &["britain"][..],
        &["turkey"],
        &["soviet", "danube", "germany"],
    ] {
        for (f, policy) in seats(people) {
            assert_eq!(policy, settled[f.index()], "{people:?}");
        }
    }
}

/// 첫 틱 전에 꺼진 방은 대기실로 다시 열리고, 그때 고른 자리는 남지 않는다.
#[test]
fn a_server_stopped_before_the_first_tick_opens_in_the_lobby() {
    let dir = match_dir();
    let at = || Some(dir.path().to_path_buf());
    let mut room = Room::open(config(world("sample"), at())).unwrap();
    let a = Person::join(&mut room, 1, "azure");
    start(&mut room, &a);
    Seats::default().play(&mut room);
    room.shutdown().unwrap();
    drop(room);
    // 목록을 적고 첫 틱의 기록을 남기기 전에 꺼진 것과 같다.
    std::fs::write(dir.path().join("opponents"), "crimson\n").unwrap();
    let mut room = Room::open(config(world("sample"), at())).unwrap();
    assert_eq!(room.info().borrow().phase, Phase::Lobby);
    let mut b = Person::join(&mut room, 1, "crimson");
    assert_eq!(b.errors(), []);
}

/// 상대가 생기기 전의 판이거나 파일이 없어졌거나 깨졌으면 아무 나라도 상대가 맡지 않는다.
#[test]
fn a_match_without_the_list_of_opponents_has_none() {
    for broken in [None, Some(b"\xff\xfe")] {
        let dir = match_dir();
        let at = || Some(dir.path().to_path_buf());
        let mut room = Room::open(config(world("sample"), at())).unwrap();
        let a = Person::join(&mut room, 1, "azure");
        start(&mut room, &a);
        Seats::default().run(&mut room, 5);
        room.shutdown().unwrap();
        drop(room);
        let list = dir.path().join("opponents");
        match broken {
            None => std::fs::remove_file(list).unwrap(),
            Some(broken) => std::fs::write(list, broken).unwrap(),
        }
        let mut room = Room::open(config(world("sample"), at())).unwrap();
        assert_eq!(room.vacant_seats(), []);
        let mut b = Person::join(&mut room, 1, "crimson");
        assert_eq!(b.errors(), []);
    }
}

/// 목록은 다 쓴 다음에 바꿔 넣는다. 고쳐 쓰는 도중에 꺼져도 앞의 것이 온전하게 남는다.
#[test]
fn the_list_of_opponents_is_never_half_written() {
    let dir = match_dir();
    let mut room = Room::open(config(world("sample"), Some(dir.path().to_path_buf()))).unwrap();
    let list = dir.path().join("opponents");
    std::fs::write(&list, "before\n").unwrap();
    // 같은 파일의 다른 이름이다. 제자리에서 고쳐 쓰면 이것도 바뀐다.
    let old = dir.path().join("old");
    std::fs::hard_link(&list, &old).unwrap();
    let a = Person::join(&mut room, 1, "azure");
    start(&mut room, &a);
    Seats::default().run(&mut room, 1);
    assert_eq!(std::fs::read_to_string(&list).unwrap(), "crimson\n");
    assert_eq!(std::fs::read_to_string(&old).unwrap(), "before\n");
}

/// 상대의 스레드가 죽으면 자리를 비워 다시 앉힌다. 거듭 죽으면 비워 두고 판은 이어 간다.
#[test]
fn a_seat_that_dies_is_filled_again_up_to_a_limit() {
    let dir = match_dir();
    let at = || Some(dir.path().to_path_buf());
    let mut room = Room::open(config(world("sample"), at())).unwrap();
    let mut a = Person::join(&mut room, 1, "azure");
    start(&mut room, &a);
    assert_eq!(a.status().opponents, [faction(CRIMSON)]);
    let mut seated = 0;
    for _ in 0..30 {
        if let [(f, _)] = room.vacant_seats()[..] {
            let (line, news) = mpsc::channel(SEAT_CAPACITY);
            room.seat(f, line);
            seated += 1;
            drop(news);
        }
        room.tick().unwrap();
        room.settle();
    }
    assert_eq!(seated, 10);
    assert!(room.is_running());
    // 이제 상대가 맡은 나라가 아니다: 그렇게 보이지 않고, 사람이 들어갈 수 있다. 껐다 켜도 그렇다.
    assert!(a.status().opponents.is_empty());
    assert!(!room.info().borrow().factions[1].opponent);
    let mut b = Person::join(&mut room, 2, "crimson");
    assert_eq!(b.errors(), []);
    room.shutdown().unwrap();
    drop(room);
    let room = Room::open(config(world("sample"), at())).unwrap();
    assert!(!room.info().borrow().factions[1].opponent);
    assert_eq!(room.vacant_seats(), []);
}

/// 앞 판에서 상대가 거듭 죽었어도 새 판에는 다시 앉는다.
#[test]
fn a_new_match_counts_the_seatings_anew() {
    let mut room = Room::open(config(world("sample"), None)).unwrap();
    let a = Person::join(&mut room, 1, "azure");
    start(&mut room, &a);
    while let [(f, _)] = room.vacant_seats()[..] {
        let (line, news) = mpsc::channel(SEAT_CAPACITY);
        room.seat(f, line);
        drop(news); // 앉자마자 죽는다
        room.tick().unwrap();
        room.settle();
    }
    room.handle(Event::Rematch { client: a.id });
    room.rematch().unwrap();
    room.settle();
    start(&mut room, &a);
    assert!(matches!(room.vacant_seats()[..], [(f, _)] if f == faction(CRIMSON)));
}

/// 새 판의 대기실에는 상대가 없고, 고른 것은 남는다. 시작하면 다시 빈 나라를 맡는다.
#[test]
fn a_rematch_seats_opponents_anew() {
    let mut room = Room::open(config(world("sample"), None)).unwrap();
    let mut a = Person::join(&mut room, 1, "azure");
    start(&mut room, &a);
    let mut seats = Seats::default();
    seats.run(&mut room, 5);
    room.handle(Event::Command {
        client: a.id,
        seq: 1,
        order: Some(Order::Surrender),
    });
    room.tick().unwrap();
    room.settle();
    assert_eq!(a.status().phase, Phase::Ended);
    room.handle(Event::Rematch { client: a.id });
    assert!(room.rematch_wanted());
    room.rematch().unwrap();
    room.settle();
    let status = a.status();
    assert_eq!((status.phase, status.fill), (Phase::Lobby, true));
    assert!(status.opponents.is_empty());
    // 이번에는 사람이 둘이다.
    let mut b = Person::join(&mut room, 2, "crimson");
    assert_eq!(b.errors(), []);
    start(&mut room, &a);
    assert!(a.status().opponents.is_empty());
    assert_eq!(room.vacant_seats(), []);
}

/// 다시 하기의 대기실에서 제한 시간을 바꾸면 새 판의 상대도 그 판을 본다. 생산량의 합계는 제한 시간이 있는 판에서만
/// 보인다.
#[test]
fn opponents_of_a_rematch_see_the_time_limit_picked_for_it() {
    let mut room = Room::open(config(world("sample"), None)).unwrap();
    let a = Person::join(&mut room, 1, "azure");
    for ticks in [1200, 0] {
        let client = a.id;
        room.handle(Event::SetTimeLimit { client, ticks });
        start(&mut room, &a);
        let (faction, _) = room.vacant_seats()[0];
        let (line, mut news) = mpsc::channel(SEAT_CAPACITY);
        room.seat(faction, line);
        let Ok(News::Look(sight)) = news.try_recv() else {
            panic!("앉자마자 판을 본다")
        };
        assert_eq!(sight.view().scores.is_empty(), ticks == 0);
        let order = Some(Order::Surrender);
        room.handle(Event::Command {
            client,
            seq: 1,
            order,
        });
        room.tick().unwrap();
        room.handle(Event::Rematch { client });
        room.rematch().unwrap();
    }
}

/// 진 나라의 상대는 자리를 비우고 다시 앉지 않는다. 그 나라를 상대가 맡았다는 것은 남는다.
#[test]
fn a_beaten_opponent_leaves_its_seat() {
    let mut world = sim::testkit::grid(6, 3, 3, 3);
    world.scenario = "three".into();
    let mut room = Room::open(config(world, None)).unwrap();
    let key = room.world().factions[0].key.clone();
    let mut a = Person::join(&mut room, 1, &key);
    start(&mut room, &a);
    let mut seats = Seats::default();
    seats.run(&mut room, 3);
    let (client, ..) = seats.0[0];
    room.handle(Event::Command {
        client,
        seq: 999,
        order: Some(Order::Surrender),
    });
    seats.run(&mut room, 1);
    assert_eq!(room.vacant_seats(), []);
    let status = a.status();
    assert_eq!(status.opponents, [faction(2), faction(3)]);
    assert_eq!(status.defeats.len(), 1);
    let closed = mpsc::error::TryRecvError::Disconnected;
    let news = &mut seats.0[0].1;
    while news.try_recv().is_ok() {}
    assert_eq!(news.try_recv().unwrap_err(), closed);
    seats.run(&mut room, 3);
    assert_eq!(seats.0.len(), 2, "다시 앉지 않는다");
}

/// 방은 늦은 상대를 기다리지 않는다. 큐가 다 차도 틱은 가고, 상대는 자리에 남아 다음에 본 것에서 잇는다.
#[test]
fn a_slow_opponent_does_not_hold_the_room_up() {
    let mut room = Room::open(config(world("sample"), None)).unwrap();
    let a = Person::join(&mut room, 1, "azure");
    start(&mut room, &a);
    let mut seats = Seats::default();
    seats.play(&mut room);
    let unread = u64::try_from(SEAT_CAPACITY).unwrap() + 10;
    for _ in 0..unread {
        room.tick().unwrap();
        room.settle();
    }
    assert_eq!(room.state().tick, unread);
    assert_eq!(room.vacant_seats(), [], "늦었다고 자리를 잃지 않는다");
    // 밀린 것을 다 본 다음에는 다시 틱마다 새 것을 본다.
    seats.run(&mut room, 3);
    let seen = seats.0[0].2.opponent().staff().observed().1;
    let bodies = room.state().divisions.iter();
    let led = bodies.filter(|d| d.faction == faction(CRIMSON)).count();
    assert_eq!(seen.len(), led);
    assert_eq!(seats.0.len(), 1);
}

/// 진짜 루프: 상대는 제 스레드에서 돌고, 사람이 나가면 판이 멈추고, 핸들이 사라지면 방도 끝난다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn opponents_run_beside_the_room_and_end_with_it() {
    let mut settings = config(world("sample"), None);
    settings.maps = Maps::only(world("sample"), vec![Written::Fixed(Policy::Defend); 2]);
    let room = Room::open(settings).unwrap();
    let start = room.state().divisions.clone();
    let (handle, task) = room_loop::spawn(room, std::future::pending());
    let (event, mut queue) = join(1, "azure");
    assert!(handle.send(event).await);
    let client = ClientId(1);
    assert!(handle.send(Event::Start { client }).await);
    let mut ticks = 0;
    while ticks < 40 {
        if let Outgoing::Delta(_) = queue.recv().await.unwrap() {
            ticks += 1;
        }
    }
    assert!(handle.send(Event::Leave { client }).await);
    while queue.recv().await.is_some() {}
    // 돌아오기를 잠깐 기다린 다음에 멈춘다. 틱은 1초에 스무 번이 넘는다.
    let mut last = None;
    while last != Some(handle.info().tick) {
        last = Some(handle.info().tick);
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    drop(handle);
    let (room, result) = task.await.unwrap();
    result.unwrap();
    assert!(!room.is_running());
    let moved = |d: &&sim::Division| {
        let before = start.iter().find(|s| s.id == d.id);
        d.faction == faction(CRIMSON) && before.is_some_and(|s| s.location != d.location)
    };
    assert!(room.state().divisions.iter().any(|d| moved(&d)));
}
