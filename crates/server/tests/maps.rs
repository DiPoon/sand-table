//! 지도를 고르는 대기실(protocol.md §6): 바꾸면 모두가 새 지도를 받고 나라에 새로 앉는가, 누가 언제 바꿀 수 있는가, 껐다 켜도
//! 그 지도로 돌아오는가.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use common::match_dir;
use persist::{CommandLog, Header, LOG_FILE};
use server::crew::{Handed, Place, SeatId};
use server::maps::{Map, Maps};
use server::message::{Charges, ErrorCode, Outgoing, Pause, Phase, Status};
use server::outbox::{self, OUTBOX_CAPACITY, Queue};
use server::room::{ClientId, Event, Room, RoomConfig};
use server::seat::SEAT_CAPACITY;
use server::shelf::Kept;
use server::storage::OpenError;
use sim::testkit::grid;
use sim::{FactionId, Order, SIM_VERSION, World};
use tokio::sync::{mpsc, oneshot};

/// 나라의 키가 `keys`인 지도. 크기는 나라의 수만큼 다르다.
fn world(scenario: &str, keys: &[&str], time_limit: Option<u64>) -> World {
    let side = 4 + keys.len();
    let mut world = grid(side, side, keys.len(), 1);
    world.scenario = scenario.into();
    world.time_limit = time_limit;
    for (faction, key) in world.factions.iter_mut().zip(keys) {
        faction.key = (*key).into();
    }
    world
}

/// 나라가 셋인 지도, 그 가운데 하나만 같은 둘인 지도(제한 시간이 있다), 하나뿐인 지도. `first`가 새 방의 지도다.
fn maps(first: &str) -> Arc<Maps> {
    let mut maps = vec![
        world("three", &["a", "b", "c"], None),
        world("two", &["x", "b"], Some(30)),
        world("one", &["a"], None),
    ];
    let index = maps.iter().position(|w| w.scenario == first).unwrap();
    maps.swap(0, index);
    let maps = maps.into_iter().map(|w| Map::new(w, Vec::new()));
    Maps::of(maps.collect(), None)
}

fn config(first: &str, dir: Option<&Path>) -> RoomConfig {
    RoomConfig {
        id: "m".into(),
        maps: maps(first),
        seed: 1,
        dir: dir.map(PathBuf::from),
        hash_interval: 2,
        snapshot_interval: 4,
        speeds: vec![Duration::from_secs(3600); 3],
        fill: true,
    }
}

fn try_open(first: &str, dir: Option<&Path>) -> Result<Room, OpenError> {
    Room::open(config(first, dir))
}

fn open(first: &str, dir: Option<&Path>) -> Room {
    try_open(first, dir).unwrap()
}

/// 접속 하나와, 마지막으로 들은 것.
struct Person {
    id: ClientId,
    queue: Queue,
    token: String,
    /// `Welcome`이 말한 지도와 나라의 키.
    at: Option<(String, String)>,
    /// `Welcome`이 말한 자리의 번호.
    seat: u8,
    /// 마지막 `Welcome` 뒤에 온 표. 혼자 맡은 나라면 `None`이다.
    charges: Option<Charges>,
    /// 마지막 `Welcome` 뒤에 온, 답을 기다리는 청의 번호.
    requests: Vec<u32>,
    /// 마지막 `Welcome` 뒤에 온 친구의 계획의 수.
    partner_plans: usize,
    /// 마지막 `Welcome` 뒤에 들은, 무엇이 넘어갔다는 알림의 수.
    handed: usize,
    /// 마지막 `Welcome`이 돌려준 계획.
    kept: Option<Kept>,
    welcomes: usize,
    /// 마지막 `Welcome` 뒤에 온 스냅샷의 칸의 수. 아직 오지 않았으면 `None`이다.
    provinces: Option<usize>,
    status: Option<Status>,
    errors: Vec<(ErrorCode, bool)>,
}

impl Person {
    fn hello(room: &mut Room, id: u64, name: &str, faction: &str, map: Option<&str>) -> Person {
        Person::enter(room, id, name, faction, map, "", false)
    }

    /// 누가 맡은 나라에 함께 앉기를 청한다.
    fn ask(room: &mut Room, id: u64, name: &str, faction: &str) -> Person {
        Person::enter(room, id, name, faction, None, "", true)
    }

    /// 토큰으로 돌아온다.
    fn come_back(room: &mut Room, id: u64, left: &Person, faction: &str) -> Person {
        Person::enter(room, id, "again", faction, None, &left.token, false)
    }

    fn enter(
        room: &mut Room,
        id: u64,
        name: &str,
        faction: &str,
        map: Option<&str>,
        token: &str,
        beside: bool,
    ) -> Person {
        let (outbox, queue) = outbox::channel(OUTBOX_CAPACITY);
        let (dropped, _) = oneshot::channel();
        handle(
            room,
            Event::Join {
                client: ClientId(id),
                name: name.into(),
                faction: faction.into(),
                token: token.into(),
                beside,
                scenario: map.map(Into::into),
                outbox,
                dropped,
            },
        );
        let mut person = Person {
            id: ClientId(id),
            queue,
            token: String::new(),
            at: None,
            seat: 0,
            charges: None,
            requests: Vec::new(),
            partner_plans: 0,
            handed: 0,
            kept: None,
            welcomes: 0,
            provinces: None,
            status: None,
            errors: Vec::new(),
        };
        person.read();
        person
    }

    fn join(room: &mut Room, id: u64, faction: &str) -> Person {
        let person = Person::hello(room, id, faction, faction, None);
        assert_eq!(person.errors, []);
        person
    }

    fn read(&mut self) {
        while let Ok(message) = self.queue.try_recv() {
            match message {
                Outgoing::Welcome {
                    map,
                    place,
                    token,
                    status,
                    kept_plans,
                    ..
                } => {
                    let key = map.world.factions[place.faction.index()].key.clone();
                    self.at = Some((map.scenario().into(), key));
                    self.seat = place.seat.get();
                    self.charges = None;
                    self.requests.clear();
                    self.partner_plans = 0;
                    self.handed = 0;
                    self.kept = kept_plans;
                    self.token = token;
                    self.status = Some(status);
                    self.welcomes += 1;
                    self.provinces = None;
                }
                Outgoing::Snapshot { view, .. } => self.provinces = Some(view.provinces.len()),
                Outgoing::Status(status) => self.status = Some(status),
                Outgoing::Error(error) => self.errors.push((error.code, error.fatal)),
                Outgoing::Charges(charges) => self.charges = Some(charges),
                Outgoing::JoinRequests(asking) => {
                    self.requests = asking.iter().map(|a| a.request).collect();
                }
                Outgoing::PartnerPlans { .. } => self.partner_plans += 1,
                Outgoing::HandedOver(_) => self.handed += 1,
                Outgoing::Delta(_) | Outgoing::CommandResult { .. } => {}
            }
        }
    }

    /// 지금 앉은 지도와 나라.
    fn at(&mut self) -> (&str, &str) {
        self.read();
        let (map, faction) = self.at.as_ref().unwrap();
        (map, faction)
    }

    fn status(&mut self) -> &Status {
        self.read();
        self.status.as_ref().unwrap()
    }

    fn error(&mut self) -> Option<(ErrorCode, bool)> {
        self.read();
        self.errors.pop()
    }
}

/// 루프가 하듯이 일 하나를 시키고, 디스크를 쓰는 일이 남았으면 그것까지 한다.
fn handle(room: &mut Room, event: Event) {
    room.handle(event);
    if room.map_wanted() {
        room.change_map().unwrap();
    } else if room.rematch_wanted() {
        room.rematch().unwrap();
    } else if room.limit_unsaved() {
        room.save_time_limit().unwrap();
    }
    room.settle();
}

fn pick(room: &mut Room, who: &Person, scenario: &str) {
    let (client, scenario) = (who.id, scenario.into());
    handle(room, Event::SetScenario { client, scenario });
}

fn take(room: &mut Room, who: &Person, faction: &str) {
    let (client, faction) = (who.id, faction.into());
    handle(room, Event::TakeFaction { client, faction });
}

fn start(room: &mut Room, host: &Person) {
    handle(room, Event::Start { client: host.id });
    assert_eq!(room.info().borrow().phase, Phase::Running);
}

fn finished(dir: &Path) -> usize {
    let mut shelf = dir.as_os_str().to_owned();
    shelf.push(".finished");
    std::fs::read_dir(shelf).map_or(0, Iterator::count)
}

/// 호스트가 바꾸면 모두가 같은 연결로 새 지도를 받는다. 새 지도에 같은 나라가 있으면 그 나라에, 없으면 남은 나라에 앉는다.
#[test]
fn a_map_picked_by_the_host_reaches_everybody() {
    let mut room = open("three", None);
    let mut host = Person::join(&mut room, 1, "a");
    let mut guest = Person::join(&mut room, 2, "b");
    assert_eq!(host.status().scenario, "three");
    let token = host.token.clone();
    handle(
        &mut room,
        Event::SetOpponents {
            client: host.id,
            fill: false,
        },
    );
    pick(&mut room, &host, "two");

    // b는 새 지도에도 있다. 먼저 들어온 호스트라도 그 자리를 차지하지 않는다.
    assert_eq!(host.at(), ("two", "x"));
    assert_eq!(guest.at(), ("two", "b"));
    for person in [&mut host, &mut guest] {
        assert_eq!(person.welcomes, 2);
        assert_eq!(person.provinces, Some(36));
        assert_eq!(person.errors, []);
        let status = person.status();
        assert_eq!(status.scenario, "two");
        assert_eq!(status.phase, Phase::Lobby);
        assert_eq!(
            status.host.map(|h| h.faction.get()),
            Some(1),
            "호스트는 그대로다"
        );
        // 제한 시간과 배속은 그 지도의 것이고, 호스트가 고른 것 가운데 컴퓨터는 남는다.
        assert_eq!((status.time_limit, status.speed), (Some(30), 2));
        assert!(!status.fill);
        assert_eq!(status.players.len(), 2);
    }
    assert_eq!(host.token, token);
    let info = room.info().borrow().clone();
    assert_eq!(info.scenario, "two");
    let keys: Vec<_> = info.factions.iter().map(|f| f.key.as_str()).collect();
    assert_eq!(keys, ["x", "b"]);

    // 나라가 다시 늘어도 된다. 비운 자리의 컴퓨터는 새 지도에서 앉는다.
    pick(&mut room, &host, "three");
    assert_eq!(host.at(), ("three", "a"));
    assert_eq!(guest.at(), ("three", "b"));
    assert_eq!(host.status().time_limit, None);
    handle(
        &mut room,
        Event::SetOpponents {
            client: host.id,
            fill: true,
        },
    );
    start(&mut room, &host);
    let vacant = room.vacant_seats();
    assert_eq!(vacant.len(), 1);
    let (line, _news) = mpsc::channel(SEAT_CAPACITY);
    room.seat(vacant[0].0, line);
    room.tick().unwrap();
    assert_eq!(room.state().tick, 1);
}

/// 같은 나라가 있는 사람부터 앉고, 나머지는 나라의 번호가 아니라 들어온 차례대로 앉는다.
#[test]
fn whoever_has_no_such_faction_sits_in_the_order_of_coming() {
    // 칸의 수는 다르고 제한 시간은 같다: 엔진도 제한 시간과 상관없이 새 지도의 것이어야 한다.
    let from = Map::new(world("from", &["d", "c", "b"], None), Vec::new());
    let to = Map::new(world("to", &["b", "y", "z", "w"], None), Vec::new());
    let mut room = Room::open(RoomConfig {
        maps: Maps::of(vec![from, to], None),
        ..config("three", None)
    })
    .unwrap();
    let mut people = ["c", "d", "b"].map(|key| (key, None));
    for (id, (key, person)) in (1..).zip(&mut people) {
        *person = Some(Person::join(&mut room, id, key));
    }
    let mut people = people.map(|(_, person)| person.unwrap());
    pick(&mut room, &people[0], "to");
    assert_eq!(people.each_mut().map(|p| p.at().1), ["y", "z", "b"]);
    assert_eq!(people[0].provinces, Some(64));
}

/// 호스트가 지도를 아무리 바꿔도, 받지 못하고 있는 사람의 접속은 끊기지 않는다. 마지막 지도만 받는다.
#[test]
fn changing_the_map_over_and_over_drops_nobody() {
    let mut room = open("three", None);
    let host = Person::join(&mut room, 1, "a");
    let mut guest = Person::join(&mut room, 2, "b");
    for _ in 0..200 {
        pick(&mut room, &host, "two");
        pick(&mut room, &host, "three");
    }
    assert_eq!(
        room.info().borrow().factions[1].player.as_deref(),
        Some("b")
    );
    assert_eq!(guest.at(), ("three", "b"));
    assert_eq!((guest.welcomes, guest.provinces), (2, Some(49)));
    assert_eq!(guest.status().scenario, "three");
}

/// 앞 지도에서 맡긴 계획은 새 지도로 넘어가지 않고, 앞 지도로 되돌려도 오지 않는다: 그 판은 접었다. 나라의 키가 같아도 그렇다.
#[test]
fn plans_stay_with_the_match_they_were_made_in() {
    let home = match_dir();
    for dir in [None, Some(home.path())] {
        let mut room = open("three", dir);
        let host = Person::join(&mut room, 1, "a");
        let mut guest = Person::join(&mut room, 2, "b");
        let kept = Kept {
            serial: 3,
            plans: b"plans".as_slice().into(),
        };
        handle(
            &mut room,
            Event::Keep {
                client: guest.id,
                kept: kept.clone(),
                slot: None,
            },
        );
        take(&mut room, &guest, "c");
        take(&mut room, &guest, "b");
        guest.read();
        assert_eq!(guest.kept, Some(kept), "아직 그 판이다");
        for map in ["two", "three"] {
            pick(&mut room, &host, map);
            assert_eq!(guest.at(), (map, "b"));
            assert_eq!(guest.kept, None);
        }
        room.shutdown().unwrap();
    }
}

/// 손님, 흐르는 판, 끝난 판, 없는 지도, 자리가 모자란 지도로는 바꾸지 못한다.
#[test]
fn who_cannot_change_the_map() {
    let mut room = open("two", None);
    let mut host = Person::join(&mut room, 1, "x");
    let mut guest = Person::join(&mut room, 2, "b");
    pick(&mut room, &guest, "three");
    assert_eq!(guest.error(), Some((ErrorCode::NotHost, false)));
    pick(&mut room, &host, "nowhere");
    assert_eq!(host.error(), Some((ErrorCode::WrongScenario, false)));
    pick(&mut room, &host, "one");
    assert_eq!(host.error(), Some((ErrorCode::TooManyPlayers, false)));
    pick(&mut room, &host, "two"); // 그대로다
    assert_eq!(host.error(), None);
    start(&mut room, &host);
    pick(&mut room, &host, "three");
    take(&mut room, &guest, "x");
    while room.is_running() {
        room.tick().unwrap();
    }
    room.settle();
    assert_eq!(host.status().phase, Phase::Ended);
    pick(&mut room, &host, "three");
    for person in [&mut host, &mut guest] {
        assert_eq!(person.error(), None);
        assert_eq!(person.welcomes, 1);
    }
    // 새 판을 열면 그 대기실에서 바꾼다.
    handle(&mut room, Event::Rematch { client: host.id });
    pick(&mut room, &host, "three");
    assert_eq!(host.at().0, "three");
}

/// 대기실에서는 누구나 빈 나라로 옮긴다. 들어온 차례는 그대로라 호스트도 그대로다.
#[test]
fn anybody_moves_to_a_free_faction_in_the_lobby() {
    let mut room = open("three", None);
    let mut host = Person::join(&mut room, 1, "a");
    let mut guest = Person::join(&mut room, 2, "b");
    take(&mut room, &host, "c");
    assert_eq!(host.at(), ("three", "c"));
    assert_eq!(host.provinces, Some(49));
    assert_eq!(guest.welcomes, 1);
    let status = guest.status();
    assert_eq!(status.host.map(|h| h.faction.get()), Some(3));
    let seats: Vec<_> = status
        .players
        .iter()
        .map(|p| p.place.faction.get())
        .collect();
    assert_eq!(seats, [2, 3]);
    take(&mut room, &guest, "c");
    assert_eq!(guest.error(), Some((ErrorCode::FactionTaken, false)));
    take(&mut room, &guest, "x");
    assert_eq!(guest.error(), Some((ErrorCode::UnknownFaction, false)));
    take(&mut room, &guest, "b");
    assert_eq!(guest.at(), ("three", "b"));
    assert_eq!(guest.welcomes, 1);
    take(&mut room, &guest, "a"); // 호스트가 비운 나라다
    assert_eq!(guest.at(), ("three", "a"));
    // 옮긴 사람의 연결이 끊기면 옮긴 자리가 빈다.
    handle(&mut room, Event::Leave { client: host.id });
    let taken = |f: &server::room::FactionSlot| f.player.is_some();
    let taken: Vec<_> = room.info().borrow().factions.iter().map(taken).collect();
    assert_eq!(taken, [true, false, false]);
}

/// 지도를 정해 들어오면 비어 있는 방은 그 지도로 열리고, 누가 있거나 흐르는 판은 그대로 있는다.
#[test]
fn a_hello_opens_its_map_only_where_nobody_is() {
    let dir = match_dir();
    let mut room = open("three", Some(dir.path()));
    let mut a = Person::hello(&mut room, 1, "a", "x", Some("two"));
    assert_eq!(a.at(), ("two", "x"));
    assert_eq!(a.error(), None);
    assert_eq!(a.status().players.len(), 1);
    assert_eq!(finished(dir.path()), 0);

    // 남이 연 대기실이다. 지도가 같으면 들어간다.
    let mut b = Person::hello(&mut room, 2, "b", "b", Some("three"));
    assert_eq!(b.error(), Some((ErrorCode::WrongScenario, true)));
    let mut b = Person::hello(&mut room, 3, "b", "b", Some("nowhere"));
    assert_eq!(b.error(), Some((ErrorCode::WrongScenario, true)));
    let mut b = Person::hello(&mut room, 4, "b", "c", Some("two"));
    assert_eq!(b.error(), Some((ErrorCode::UnknownFaction, true)));
    let mut b = Person::hello(&mut room, 5, "b", "b", Some("two"));
    assert_eq!(b.at(), ("two", "b"));
    assert_eq!(b.error(), None);
    assert_eq!(a.welcomes, 1);

    // 흐르는 판은 비어 있어도 접지 않는다.
    start(&mut room, &a);
    room.tick().unwrap();
    for person in [&a, &b] {
        handle(&mut room, Event::Quit { client: person.id });
    }
    let mut c = Person::hello(&mut room, 6, "c", "a", Some("three"));
    assert_eq!(c.error(), Some((ErrorCode::WrongScenario, true)));
    assert_eq!(room.info().borrow().phase, Phase::Running);

    // 끝났고 아무도 없으면 같은 지도라도 새로 연다. 끝난 판의 기록은 남는다.
    let a = Person::join(&mut room, 7, "x");
    handle(
        &mut room,
        Event::SetPause {
            client: a.id,
            paused: false,
        },
    );
    while room.is_running() {
        room.tick().unwrap();
    }
    room.settle();
    handle(&mut room, Event::Quit { client: a.id });
    let mut c = Person::hello(&mut room, 8, "c", "x", Some("two"));
    assert_eq!(c.at(), ("two", "x"));
    assert_eq!(c.status().phase, Phase::Lobby);
    assert_eq!(finished(dir.path()), 1);
}

/// 호스트가 끝낸 판은 엔진의 제한 시간이 끝낸 틱으로 당겨져 있다. 그것이 지도에 적힌 제한 시간과 우연히 같아도, 그 지도를 정해
/// 들어온 사람은 그 지도의 제한 시간으로 열린 새 판에 앉는다.
#[test]
fn a_match_ended_at_the_limit_of_the_map_opens_anew() {
    let map = Map::new(world("short", &["a", "b", "c"], Some(4)), Vec::new());
    let mut room = Room::open(RoomConfig {
        maps: Maps::of(vec![map], None),
        ..config("three", None)
    })
    .unwrap();
    let host = Person::join(&mut room, 1, "a");
    let client = host.id;
    handle(&mut room, Event::SetTimeLimit { client, ticks: 30 });
    start(&mut room, &host);
    // 컴퓨터만 남은 판만 끝낼 수 있다.
    handle(
        &mut room,
        Event::Command {
            client,
            seq: 1,
            order: Some(Order::Surrender),
        },
    );
    for _ in 0..4 {
        room.tick().unwrap();
        room.settle();
    }
    handle(&mut room, Event::Stop { client });
    assert!(room.stop_wanted());
    room.stop().unwrap();
    handle(&mut room, Event::Quit { client });
    assert_eq!(room.world().time_limit, Some(4), "끝낸 틱");

    let mut next = Person::hello(&mut room, 2, "next", "b", Some("short"));
    assert_eq!(next.at(), ("short", "b"));
    let status = next.status();
    assert_eq!((status.phase, status.time_limit), (Phase::Lobby, Some(4)));
}

/// 떠난 사람이 고친 제한 시간은 지도를 정해 들어온 사람의 판에 남지 않는다. 정하지 않고 들어오면 그대로다.
#[test]
fn a_hello_with_a_map_gets_the_time_limit_of_the_map() {
    let mut room = open("two", None);
    let a = Person::join(&mut room, 1, "x");
    let client = a.id;
    handle(&mut room, Event::SetTimeLimit { client, ticks: 7 });
    handle(&mut room, Event::Quit { client });
    let mut b = Person::hello(&mut room, 2, "b", "b", None);
    assert_eq!(b.status().time_limit, Some(7));
    handle(&mut room, Event::Quit { client: b.id });
    let mut c = Person::hello(&mut room, 3, "c", "b", Some("two"));
    assert_eq!(c.status().time_limit, Some(30));
}

/// 껐다 켜면 서버가 어느 지도로 켜졌든 고른 지도의 판으로 돌아온다. 앞의 판은 남고, 비어 있던 대기실은 남지 않는다.
#[test]
fn a_restart_comes_back_to_the_picked_map() {
    let dir = match_dir();
    let mut room = open("three", Some(dir.path()));
    let host = Person::join(&mut room, 1, "a");
    pick(&mut room, &host, "two");
    assert_eq!(finished(dir.path()), 0);
    room.shutdown().unwrap();
    drop(room);

    let mut room = open("three", Some(dir.path()));
    assert_eq!(room.world().scenario, "two");
    assert_eq!(room.info().borrow().scenario, "two");
    let mut host = Person::join(&mut room, 1, "x");
    assert_eq!(host.status().time_limit, Some(30));
    start(&mut room, &host);
    for _ in 0..5 {
        room.tick().unwrap();
    }
    room.shutdown().unwrap();
    drop(room);

    let mut room = open("one", Some(dir.path()));
    assert_eq!(
        (room.world().scenario.as_str(), room.state().tick),
        ("two", 5)
    );
    // 그 판을 접고 다른 지도로 간다. 접은 판은 그 지도의 기록으로 남아 다시 돌려 볼 수 있다.
    let host = Person::join(&mut room, 2, "x");
    handle(&mut room, Event::Rematch { client: host.id });
    pick(&mut room, &host, "three");
    assert_eq!(finished(dir.path()), 1);
    let mut kept = dir.path().as_os_str().to_owned();
    kept.push(".finished/0001");
    let world = maps("two").first().world.clone();
    let report = persist::verify_dir(world, Path::new(&kept)).unwrap();
    assert_eq!(report.last_tick, 5);
    room.shutdown().unwrap();
    drop(room);
    assert_eq!(open("two", Some(dir.path())).world().scenario, "three");
}

/// 지도를 바꾸다가 꺼져도 앞의 대기실이거나 온전한 새 대기실이다.
#[test]
fn a_change_of_map_cut_short_leaves_one_lobby_or_the_other() {
    let header = |scenario: &str| {
        let maps = maps(scenario);
        Header {
            sim_version: SIM_VERSION,
            match_id: "m".into(),
            scenario: scenario.into(),
            seed: 9,
            data_hash: maps.first().data_hash,
        }
    };
    for (torn, moved, want) in [
        (false, false, "three"), // 새 로그까지 썼다
        (true, false, "three"),  // 새 로그를 쓰다 말았다
        (false, true, "two"),    // 앞의 대기실까지 옮겼다
    ] {
        let dir = match_dir();
        open("three", Some(dir.path())).shutdown().unwrap();
        let mut next = dir.path().as_os_str().to_owned();
        next.push(".next");
        let next = Path::new(&next);
        std::fs::create_dir(next).unwrap();
        let log = next.join(LOG_FILE);
        drop(CommandLog::create(&log, &header("two")).unwrap());
        if torn {
            // 지도의 이름을 적는 데까지 갔다.
            let file = std::fs::OpenOptions::new().write(true).open(&log).unwrap();
            let len = file.metadata().unwrap().len();
            file.set_len(len - 45).unwrap();
        }
        if moved {
            std::fs::remove_dir_all(dir.path()).unwrap();
        }
        let room = open("three", Some(dir.path()));
        assert_eq!(room.world().scenario, want, "{torn} {moved}");
        assert_eq!(room.info().borrow().phase, Phase::Lobby);
        assert!(!next.exists());
    }
}

/// 이 서버에 없는 지도의 판은 건드리지 않고 거부한다.
#[test]
fn a_match_on_an_unknown_map_is_left_alone() {
    let dir = match_dir();
    let elsewhere = Maps::only(world("elsewhere", &["a", "b"], None), Vec::new());
    let mut room = Room::open(RoomConfig {
        maps: elsewhere,
        ..config("three", Some(dir.path()))
    })
    .unwrap();
    room.shutdown().unwrap();
    drop(room);
    let log = std::fs::read(dir.path().join(LOG_FILE)).unwrap();
    let opened = try_open("three", Some(dir.path()));
    assert!(matches!(opened, Err(OpenError::OtherMatch { .. })));
    assert_eq!(std::fs::read(dir.path().join(LOG_FILE)).unwrap(), log);
}

/// `data/menu.yaml`의 지도를 모두 읽을 수 있고, 튜토리얼은 나라가 둘인 지도다. 목록에 없는 지도로 켜도 고를 수 있다.
#[test]
fn the_menu_of_the_repository_loads() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let maps = Maps::load(&data, "sample").unwrap();
    let names: Vec<_> = maps.iter().map(|m| m.scenario().to_string()).collect();
    assert_eq!(names, ["north-africa", "duel", "europe", "sample"]);
    assert_eq!(maps.first().scenario(), "sample");
    let tutorial = maps.get(maps.tutorial().unwrap()).unwrap();
    assert_eq!(tutorial.world.factions.len(), 2);
    let named = Maps::load(&data, "duel").unwrap();
    assert_eq!(named.iter().count(), 3);
    assert_eq!(named.first().scenario(), "duel");
    assert!(Maps::load(&data, "nowhere").is_err());
}

/// 호스트가 잠깐 나간 사이에 지도가 바뀌어도, 돌아오면 다시 호스트다. 그사이 그 나라의 번호에 다른 사람이 앉았다 나가도 그렇다.
#[test]
fn the_host_comes_back_to_another_map_as_the_host() {
    let mut room = open("three", None);
    let host = Person::hello(&mut room, 1, "host", "a", None);
    let mut guest = Person::hello(&mut room, 2, "guest", "b", None);
    handle(&mut room, Event::Leave { client: host.id });
    pick(&mut room, &guest, "two");
    assert_eq!(guest.at(), ("two", "b"));
    let passer = Person::hello(&mut room, 3, "passer", "x", None); // 번호가 1인 나라다
    handle(&mut room, Event::Leave { client: passer.id });
    let mut host = Person::hello(&mut room, 4, "host", "x", None);
    assert_eq!(host.status().host.map(|h| h.faction.get()), Some(1));
    pick(&mut room, &host, "three");
    assert_eq!(guest.at().0, "three");
}

/// 앞 판에서 끊긴 사람, 멈춘 까닭, 늦게 온 사람은 새 지도의 대기실과 그 판에 남지 않는다.
#[test]
fn a_new_map_keeps_nothing_of_the_match_before() {
    let mut room = open("two", None);
    let mut host = Person::join(&mut room, 1, "x");
    let guest = Person::join(&mut room, 2, "b");
    start(&mut room, &host);
    room.tick().unwrap();
    handle(&mut room, Event::Leave { client: guest.id });
    let lost = room.world().factions.len() - 1;
    room.stop_awaiting(Place::first(FactionId::from_index(lost)));
    room.settle();
    let status = host.status();
    assert!(status.paused.is_some());
    assert_eq!(status.players.len(), 2, "끊긴 사람도 보인다");
    room.set_newcomer(true);
    handle(&mut room, Event::Rematch { client: host.id });
    pick(&mut room, &host, "three");
    let status = host.status();
    assert_eq!((&status.paused, &status.resumed_by), (&None, &None));
    assert_eq!(status.players.len(), 1);
    assert!(!status.newcomer);
    assert_eq!(room.awaited(), []);
    start(&mut room, &host);
    assert_eq!(host.status().opponents.len(), 2);
    assert!(room.is_running());
}

// ---- 한 나라를 함께 맡은 사람들 ----

/// `by`가 기다리는 청을 모두 받는다.
fn accept(room: &mut Room, by: &mut Person) {
    by.read();
    for request in std::mem::take(&mut by.requests) {
        let (client, accept) = (by.id, true);
        let answer = Event::AnswerJoin {
            client,
            request,
            accept,
        };
        handle(room, answer);
    }
}

/// 앤과 벤이 a를 함께 맡고(앤이 호스트이고 총사령관이다), 밥이 b를 맡은 대기실.
fn shared(room: &mut Room) -> [Person; 3] {
    let mut ann = Person::hello(room, 1, "ann", "a", None);
    let bob = Person::hello(room, 2, "bob", "b", None);
    let mut ben = Person::ask(room, 3, "ben", "a");
    accept(room, &mut ann);
    assert_eq!(ben.at(), ("three", "a"));
    [ann, ben, bob]
}

/// 생산을 벤에게 넘긴다.
fn give_works(room: &mut Room, ann: &Person) {
    let what = Handed {
        works: true,
        ..Handed::default()
    };
    let (client, to) = (ann.id, SeatId::new(2).unwrap());
    handle(room, Event::HandOver { client, what, to });
}

/// 표에 적힌 사람들, 총사령관, 생산을 맡은 사람.
fn table(person: &mut Person) -> (Vec<(String, bool)>, u8, u8) {
    person.read();
    let charges = person.charges.as_ref().expect("a table");
    let seats = charges.seats.iter();
    let seats = seats.map(|s| (s.name.clone(), s.present)).collect();
    (seats, charges.commander.get(), charges.works.get())
}

fn people(names: [(&str, bool); 2]) -> Vec<(String, bool)> {
    names.map(|(name, here)| (name.into(), here)).to_vec()
}

/// 함께 맡은 사람들은 함께 옮긴다. 앞 지도에서 나눈 것과 맡긴 계획은 따라오지 않는다. 지도가 모자란지는 나라로 센다.
#[test]
fn who_shares_a_nation_moves_together() {
    let mut room = open("three", None);
    let [mut ann, mut ben, mut bob] = shared(&mut room);
    give_works(&mut room, &ann);
    assert_eq!(table(&mut ben).2, 2);
    for person in [&ann, &ben] {
        let kept = Kept {
            serial: 1,
            plans: [1, 2, 3].into(),
        };
        let (client, slot) = (person.id, None);
        handle(&mut room, Event::Keep { client, kept, slot });
    }

    // 셋이지만 나라는 둘이라 앉을 수 있다. 나라가 하나인 지도로는 안 된다.
    pick(&mut room, &ann, "one");
    assert_eq!(ann.error(), Some((ErrorCode::TooManyPlayers, false)));
    pick(&mut room, &ann, "two");
    assert_eq!(ann.at(), ("two", "x"));
    assert_eq!(ben.at(), ("two", "x"));
    assert_eq!(bob.at(), ("two", "b"));
    assert_eq!((ann.seat, ben.seat), (1, 2));
    for person in [&mut ann, &mut ben] {
        let both = people([("ann", true), ("ben", true)]);
        assert_eq!(table(person), (both, 1, 1), "모두 총사령관의 것에서 다시");
        assert_eq!((&person.kept, person.partner_plans), (&None, 0));
        assert_eq!(person.provinces, Some(36));
    }
    assert!(bob.charges.is_none());
    let host = ann.status().host;
    assert_eq!(host, Some(Place::first(FactionId::from_index(0))));
    let x = room.info().borrow().factions[0].clone();
    assert_eq!(
        (x.player, x.partners),
        (Some("ann".into()), vec!["ben".into()])
    );

    // 새 지도에서 나누고 시작한다.
    give_works(&mut room, &ann);
    assert_eq!(table(&mut ann).2, 2);
    start(&mut room, &ann);
    room.tick().unwrap();
}

/// 잠깐 끊긴 사람의 자리도 따라간다. 돌아오면 묻지 않고 앉고, 총사령관이었으면 다시 총사령관이다.
#[test]
fn who_is_cut_off_while_the_map_changes_keeps_the_seat() {
    let mut room = open("three", None);
    let [ann, mut ben, bob] = shared(&mut room);
    handle(&mut room, Event::Leave { client: ann.id });
    // 이제 밥이 호스트다.
    pick(&mut room, &bob, "two");
    let without = people([("ann", false), ("ben", true)]);
    assert_eq!(table(&mut ben), (without, 2, 2));
    assert_eq!(room.info().borrow().factions[0].missing, ["ann"]);

    // 앞 지도의 나라로 오면 그런 나라가 없다. 화면이 지금의 나라를 보고 다시 들어온다.
    let mut lost = Person::come_back(&mut room, 4, &ann, "a");
    assert_eq!(lost.error(), Some((ErrorCode::UnknownFaction, true)));
    let mut ann = Person::enter(&mut room, 5, "ann", "x", None, &ann.token, false);
    assert_eq!(ann.at(), ("two", "x"));
    assert_eq!(ann.seat, 1);
    let (_, commander, works) = table(&mut ann);
    assert_eq!((commander, works), (1, 2));
    assert_eq!(
        ben.status().host,
        Some(Place::first(FactionId::from_index(0)))
    );
}

/// 함께 앉기를 청하고 기다리는 사람도 그 사람들을 따라간다. 답할 사람이 없던 나라의 청은 돌려보낸다.
#[test]
fn who_waits_for_an_answer_follows_to_the_new_map() {
    let mut room = open("three", None);
    let mut ann = Person::hello(&mut room, 1, "ann", "a", None);
    let cal = Person::hello(&mut room, 2, "cal", "c", None);
    let mut ben = Person::ask(&mut room, 3, "ben", "a");
    let mut dan = Person::ask(&mut room, 4, "dan", "c");
    handle(&mut room, Event::Leave { client: cal.id });
    pick(&mut room, &ann, "two");
    assert_eq!(ben.error(), None);
    assert!(ben.at.is_none());
    assert_eq!(dan.error(), Some((ErrorCode::JoinRefused, true)));
    assert_eq!(room.unanswered(), []);
    accept(&mut room, &mut ann);
    assert_eq!(ben.at(), ("two", "x"));
    assert_eq!(ben.seat, 2);
}

/// 함께 맡은 나라에서 옮기면 스스로 나간 것과 같다: 맡은 것과 총사령관의 일이 남은 사람에게 간다. 옮긴 사람은 혼자다.
#[test]
fn who_moves_away_leaves_all_to_the_partner() {
    let mut room = open("three", None);
    let [mut ann, mut ben, mut bob] = shared(&mut room);
    take(&mut room, &ben, "b");
    assert_eq!(ben.error(), Some((ErrorCode::FactionTaken, false)));
    let token = ann.token.clone();
    take(&mut room, &ann, "c");
    assert_eq!(ann.at(), ("three", "c"));
    assert_eq!(ann.seat, 1);
    assert!(ann.charges.is_none(), "혼자 맡은 나라에는 표가 없다");
    assert_eq!(ann.token, token);
    assert_eq!(table(&mut ben), (vec![("ben".into(), true)], 2, 2));
    assert_eq!(
        bob.status().host,
        Some(Place::first(FactionId::from_index(2)))
    );
    let a = room.info().borrow().factions[0].clone();
    assert_eq!((a.player, a.missing), (Some("ben".into()), vec![]));

    // 앞 나라의 토큰은 이제 거기서 아무것도 아니다. 다시 함께하려면 나갔다가 청한다.
    let mut back = Person::come_back(&mut room, 4, &ann, "a");
    assert_eq!(back.error(), Some((ErrorCode::FactionTaken, true)));
    handle(&mut room, Event::Quit { client: ann.id });
    let mut ann = Person::ask(&mut room, 5, "ann", "a");
    accept(&mut room, &mut ben);
    let both = people([("ann", true), ("ben", true)]);
    assert_eq!(table(&mut ann), (both, 2, 2));
    start(&mut room, &ann);
    room.tick().unwrap();
}

/// 두 번 새로 고친 다음에 옮겨도, 떠난 나라에는 옛 토큰으로 묻지 않고 들어오지 못한다.
#[test]
fn who_moved_away_left_no_token_behind() {
    let mut room = open("three", None);
    let [first, _ben, _bob] = shared(&mut room);
    handle(&mut room, Event::Leave { client: first.id });
    let second = Person::come_back(&mut room, 4, &first, "a");
    handle(&mut room, Event::Leave { client: second.id });
    let mut third = Person::come_back(&mut room, 5, &second, "a");
    take(&mut room, &third, "c");
    assert_eq!(third.at(), ("three", "c"));
    let mut old = Person::come_back(&mut room, 6, &first, "a");
    assert_eq!(old.error(), Some((ErrorCode::FactionTaken, true)));
}

/// 혼자 맡던 사람이 옮기면 거기서 기다리던 청은 돌려보낸다. 옮긴 나라에 남은 토큰으로는 묻지 않고 들어오지 못한다.
#[test]
fn who_moves_answers_nobody_and_owns_the_new_nation() {
    let mut room = open("three", None);
    let ann = Person::hello(&mut room, 1, "ann", "a", None);
    let cal = Person::hello(&mut room, 2, "cal", "c", None);
    let mut ben = Person::ask(&mut room, 3, "ben", "a");
    handle(&mut room, Event::Leave { client: cal.id });
    take(&mut room, &ann, "c");
    assert_eq!(ben.error(), Some((ErrorCode::JoinRefused, true)));
    let mut cal = Person::come_back(&mut room, 4, &cal, "c");
    assert_eq!(cal.error(), Some((ErrorCode::FactionTaken, true)));
    // 떠난 나라에는 아무 자취가 없다.
    let a = room.info().borrow().factions[0].clone();
    assert_eq!((a.player, a.away), (None, None));
}

/// 먼저 앉은 사람이 나가 둘째 자리만 남은 나라도 누가 맡은 나라다. 옮겨 앉지 못한다.
#[test]
fn a_nation_led_from_its_second_seat_is_taken() {
    for quit in [true, false] {
        let mut room = open("three", None);
        let [ann, mut ben, mut bob] = shared(&mut room);
        let client = ann.id;
        let event = if quit {
            Event::Quit { client }
        } else {
            Event::Leave { client }
        };
        handle(&mut room, event);
        take(&mut room, &bob, "a");
        assert_eq!(bob.error(), Some((ErrorCode::FactionTaken, false)));
        assert_eq!(bob.at(), ("three", "b"));
        assert_eq!(ben.at(), ("three", "a"));
        assert_eq!(ben.seat, 2);
    }
}

/// 지도를 바꾸면 사람마다 적힌 나라도 새 지도의 번호가 된다. 판을 멈춘 까닭에 그 사람의 이름이 나온다.
#[test]
fn who_is_quiet_is_named_in_the_new_nation() {
    let mut room = open("three", None);
    let cal = Person::hello(&mut room, 1, "cal", "c", None);
    let mut bob = Person::hello(&mut room, 2, "bob", "b", None);
    pick(&mut room, &cal, "two");
    assert_eq!(bob.at(), ("two", "b"));
    let (client, quiet) = (cal.id, true);
    handle(&mut room, Event::Quiet { client, quiet });
    start(&mut room, &cal);
    let Some(Pause::Lost(person)) = bob.status().paused.clone() else {
        panic!("{:?}", bob.status());
    };
    assert_eq!(person.place, Place::first(FactionId::from_index(0)));
    assert_eq!(person.name, "cal");
}

/// 총사령관이 옮겨 간 것을, 전에 그 자리에 앉았다 끊긴 사람이 제 일을 넘긴 것으로 적지 않는다. 그 사람이 돌아와도 총사령관은
/// 남은 사람이다.
#[test]
fn who_sat_there_before_does_not_take_the_command_of_who_moved() {
    let mut room = open("three", None);
    let eve = Person::hello(&mut room, 1, "eve", "a", None);
    handle(&mut room, Event::Leave { client: eve.id });
    let mut ann = Person::hello(&mut room, 2, "ann", "a", None);
    let mut ben = Person::ask(&mut room, 3, "ben", "a");
    accept(&mut room, &mut ann);
    take(&mut room, &ann, "c");
    let mut eve = Person::ask(&mut room, 4, "eve", "a");
    accept(&mut room, &mut ben);
    assert_eq!(table(&mut eve).1, ben.seat);
}

/// 모두 끊긴 나라로 옮겨 앉은 사람은, 그 자리에서 전에 넘어간 것을 제 일처럼 듣지 않는다.
#[test]
fn who_moves_to_an_abandoned_nation_is_not_told_of_the_past() {
    let mut room = open("three", None);
    let [ann, ben, mut bob] = shared(&mut room);
    handle(&mut room, Event::Leave { client: ann.id });
    give_works(&mut room, &ben);
    handle(&mut room, Event::Leave { client: ben.id });
    take(&mut room, &bob, "a");
    assert_eq!(bob.at(), ("three", "a"));
    assert_eq!((bob.seat, bob.handed), (1, 0));
}

/// 거기 적힌 이름은 그 사람의 것이 되고, 서버가 갑자기 죽었다 살아나도 그렇다.
#[test]
fn who_moves_to_an_abandoned_nation_is_written_down() {
    let dir = match_dir();
    let mut room = open("three", Some(dir.path()));
    let [ann, ben, bob] = shared(&mut room);
    for client in [ann.id, ben.id] {
        handle(&mut room, Event::Leave { client });
    }
    take(&mut room, &bob, "a");
    start(&mut room, &bob);
    for _ in 0..4 {
        room.tick().unwrap(); // 기록이 디스크에 닿을 때까지
    }
    drop(room);

    let mut room = open("three", Some(dir.path()));
    let mut ben = Person::hello(&mut room, 1, "ben", "a", None);
    assert_eq!(ben.seat, 2);
    assert_eq!(table(&mut ben).0, people([("bob", false), ("ben", true)]));
}

/// 지도를 바꾸고 아무것도 나누지 않은 채 시작해도, 서버가 죽었다 살아나면 저마다 제자리로 돌아온다.
#[test]
fn a_new_map_started_at_once_remembers_who_shares() {
    let dir = match_dir();
    let mut room = open("three", Some(dir.path()));
    let [ann, _ben, _bob] = shared(&mut room);
    pick(&mut room, &ann, "two");
    start(&mut room, &ann);
    for _ in 0..4 {
        room.tick().unwrap(); // 기록이 디스크에 닿을 때까지
    }
    drop(room);

    let mut room = open("three", Some(dir.path()));
    let mut ben = Person::hello(&mut room, 1, "ben", "x", None);
    assert_eq!(ben.at(), ("two", "x"));
    assert_eq!(ben.seat, 2);
}

/// 지도를 정해 연 방에도 함께 앉는다. 하나가 새로 고치는 사이에는 남이 다른 지도로 열지 못한다.
#[test]
fn a_hello_with_a_map_may_ask_to_sit_beside() {
    let mut room = open("three", None);
    let mut ann = Person::hello(&mut room, 1, "ann", "x", Some("two"));
    let mut ben = Person::enter(&mut room, 2, "ben", "x", Some("two"), "", true);
    accept(&mut room, &mut ann);
    assert_eq!(ben.at(), ("two", "x"));
    assert_eq!(ben.seat, 2);
    handle(&mut room, Event::Leave { client: ann.id });
    let mut eve = Person::hello(&mut room, 3, "eve", "a", Some("one"));
    assert_eq!(eve.error(), Some((ErrorCode::WrongScenario, true)));
    let mut ann = Person::come_back(&mut room, 4, &ann, "x");
    assert_eq!(ann.at(), ("two", "x"));
    assert_eq!(ann.seat, 1);

    // 둘 다 끊긴 사이에는 연다. 그러면 앞의 둘은 새 지도에 자리가 없다.
    for client in [ann.id, ben.id] {
        handle(&mut room, Event::Leave { client });
    }
    let mut eve = Person::hello(&mut room, 5, "eve", "a", Some("one"));
    assert_eq!(eve.at(), ("one", "a"));
    assert!(eve.charges.is_none());
    let mut ann = Person::come_back(&mut room, 6, &ann, "x");
    assert_eq!(ann.error(), Some((ErrorCode::UnknownFaction, true)));
}

/// 지도를 바꾼 대기실에서 서버가 꺼지면 그 지도의 빈 대기실이, 시작한 판에서 꺼지면 나눠 맡은 그대로의 판이 돌아온다.
#[test]
fn a_restart_keeps_the_map_and_who_shares_it() {
    let dir = match_dir();
    let mut room = open("three", Some(dir.path()));
    let [ann, _ben, _bob] = shared(&mut room);
    pick(&mut room, &ann, "two");
    give_works(&mut room, &ann);
    drop(room);

    let mut room = open("three", Some(dir.path()));
    let info = room.info().borrow().clone();
    assert_eq!((&*info.scenario, info.phase), ("two", Phase::Lobby));
    assert!(info.factions.iter().all(|f| f.missing.is_empty()));
    let mut ann = Person::hello(&mut room, 1, "ann", "x", None);
    assert!(ann.charges.is_none());
    let _ben = Person::ask(&mut room, 2, "ben", "x");
    accept(&mut room, &mut ann);
    pick(&mut room, &ann, "three");
    give_works(&mut room, &ann);
    start(&mut room, &ann);
    room.tick().unwrap();
    room.shutdown().unwrap();
    drop(room);

    let mut room = open("two", Some(dir.path()));
    let info = room.info().borrow().clone();
    assert_eq!((&*info.scenario, info.phase), ("three", Phase::Running));
    let mut ben = Person::hello(&mut room, 1, "ben", "c", None);
    assert_eq!(ben.at, None);
    assert!(ben.error().is_some());
    let mut ben = Person::hello(&mut room, 2, "ben", "a", None);
    assert_eq!(ben.at(), ("three", "a"));
    assert_eq!(ben.seat, 2);
    assert_eq!(table(&mut ben).2, 2);
}
