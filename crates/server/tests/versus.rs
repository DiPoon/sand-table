//! 대전 시작(protocol.md §6): 누른 둘이 바로 붙는가, 아무도 오지 않으면 상대가 맡는가, 찾던 사람이 나가면 되돌아가는가.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

mod common;
#[path = "common/people.rs"]
mod people;

use std::path::{Path, PathBuf};
use std::time::Duration;

use common::match_dir;
use people::{Person, handle};
use server::crew::Place;
use server::maps::{Map, Maps};
use server::message::{ErrorCode, Phase};
use server::room::{Event, Room, RoomConfig};
use sim::testkit::grid;
use sim::{FactionId, World};

const SEARCH: Duration = Duration::from_secs(30);
const REFUSED: Option<(ErrorCode, bool)> = Some((ErrorCode::NoVersus, true));

fn world(scenario: &str, factions: usize, time_limit: Option<u64>) -> World {
    let mut world = grid(6, 6, factions, 1);
    world.scenario = scenario.into();
    world.time_limit = time_limit;
    world
}

/// 나라가 셋인 지도에서 시작하는 방. 대전의 지도는 나라가 둘이고 제한 시간이 있다.
fn config(dir: Option<&Path>) -> RoomConfig {
    let maps = [world("first", 3, None), world("duel", 2, Some(40))];
    let maps = maps.map(|world| Map::new(world, Vec::new()));
    RoomConfig {
        id: "m".into(),
        maps: Maps::of(maps.into(), None, Some("duel".into())),
        seed: 1,
        dir: dir.map(PathBuf::from),
        hash_interval: 2,
        snapshot_interval: 4,
        speeds: vec![Duration::from_secs(3600); 3],
        fill: false,
        search: SEARCH,
    }
}

fn open() -> Room {
    Room::open(config(None)).unwrap()
}

/// 지도, 단계, 상대가 맡은 나라의 수, 상대를 찾는가.
fn at(room: &Room) -> (String, Phase, usize, bool) {
    let info = room.info().borrow().clone();
    let computers = info.factions.iter().filter(|f| f.opponent).count();
    (info.scenario, info.phase, computers, info.searching)
}

fn is_at(
    map: &str,
    phase: Phase,
    computers: usize,
    searching: bool,
) -> (String, Phase, usize, bool) {
    (map.into(), phase, computers, searching)
}

fn searching() -> (String, Phase, usize, bool) {
    is_at("duel", Phase::Lobby, 0, true)
}

/// 나라 `index`의 첫 자리. 대전에서는 그것뿐이다.
fn first_seat(index: usize) -> Place {
    Place::first(FactionId::from_index(index))
}

/// 루프가 3초를 기다린 다음에 하는 일.
fn give_up_on(room: &mut Room, index: usize) {
    let place = first_seat(index);
    assert!(room.awaited().contains(&place));
    room.stop_awaiting(place);
    if room.map_wanted() {
        room.change_map().unwrap();
    }
    room.settle();
}

/// 시간이 다 됐다.
fn time_is_up(room: &mut Room) {
    room.set_search_left(Duration::ZERO);
    room.settle();
}

fn leave(room: &mut Room, who: &Person) {
    handle(room, Event::Leave { client: who.id });
}

/// 방의 지도가 무엇이든 대전의 지도를 열고, 둘째가 누르면 바로 시작한다. 먼저 누른 사람이 호스트다.
#[test]
fn two_who_press_it_play_at_once() {
    let mut room = open();
    let mut a = Person::versus(&mut room, 1, "");
    assert_eq!(a.at(), ("duel", "f1"));
    assert_eq!(a.status().search_left, Some(SEARCH));
    assert_eq!(at(&room), searching());
    room.set_search_left(Duration::from_secs(12));
    let mut b = Person::versus(&mut room, 2, "");
    assert_eq!(b.at(), ("duel", "f2"));
    assert_eq!(at(&room), is_at("duel", Phase::Running, 0, false));
    for person in [&mut a, &mut b] {
        let status = person.status();
        assert_eq!((status.phase, status.search_left), (Phase::Running, None));
        assert_eq!(status.host, Some(first_seat(0)));
        assert_eq!(status.players.len(), 2);
        assert_eq!(status.time_limit, Some(40));
    }
    assert_eq!(a.welcomes, 1, "이어지는 판이다");
}

/// 시간이 다 되거나, 찾는 사람이 시작을 누르거나, 찾는 시간이 0이면 상대가 맡는다. 빈 나라를 비워 두던 방도 그렇다.
#[test]
fn the_computer_takes_the_seat_when_nobody_comes() {
    for how in ["time", "press", "at once"] {
        let mut room = Room::open(RoomConfig {
            search: if how == "at once" {
                Duration::ZERO
            } else {
                SEARCH
            },
            ..config(None)
        })
        .unwrap();
        let mut a = Person::versus(&mut room, 1, "");
        match how {
            "time" => time_is_up(&mut room),
            "press" => handle(&mut room, Event::Start { client: a.id }),
            _ => {}
        }
        assert_eq!(at(&room), is_at("duel", Phase::Running, 1, false), "{how}");
        let status = a.status();
        assert_eq!(status.opponents, [FactionId::from_index(1)]);
        assert_eq!(status.search_left, None);
    }
}

/// 찾는 동안에는 지도도 나라도 설정도 바꾸지 못하고, 함께 찾는 사람만 들어온다. 누가 찾는지는 밖에 보이지 않는다.
#[test]
fn nothing_else_goes_on_while_someone_searches() {
    let mut room = open();
    let mut a = Person::versus(&mut room, 1, "");
    let client = a.id;
    let asked = [
        Event::SetScenario {
            client,
            scenario: "first".into(),
        },
        Event::TakeFaction {
            client,
            faction: "f2".into(),
        },
        Event::SetTimeLimit { client, ticks: 9 },
        Event::SetSpeed { client, speed: 3 },
        Event::SetOpponents {
            client,
            fill: false,
        },
    ];
    for event in asked {
        handle(&mut room, event);
    }
    assert_eq!(a.at(), ("duel", "f1"));
    assert_eq!((a.status().time_limit, a.status().fill), (Some(40), true));
    assert_ne!(a.status().speed, 3);
    for (id, faction, map) in [
        (2, "f2", None),
        (3, "f1", Some("first")),
        (4, "f2", Some("duel")),
    ] {
        let mut other = Person::hello(&mut room, id, "other", faction, map);
        assert_eq!(other.error(), REFUSED);
    }
    assert_eq!(at(&room), searching());
    let hidden = |room: &Room| {
        let info = room.info().borrow().clone();
        let names = info
            .factions
            .iter()
            .any(|f| f.player.is_some() || f.away.is_some());
        info.host.is_none() && !names
    };
    assert!(hidden(&room));
    leave(&mut room, &a);
    assert!(hidden(&room), "막 끊긴 사람도");
}

/// 대전은 아무도 없는 대기실과 끝난 판에서만 연다. 흐르던 판은 비어 있어도 접지 않는다.
#[test]
fn a_match_of_others_is_left_alone() {
    let mut room = open();
    let a = Person::join(&mut room, 1, "f1");
    assert_eq!(Person::versus(&mut room, 2, "").error(), REFUSED);
    handle(&mut room, Event::Start { client: a.id });
    assert_eq!(Person::versus(&mut room, 3, "").error(), REFUSED);
    handle(&mut room, Event::Quit { client: a.id });
    assert_eq!(Person::versus(&mut room, 4, "").error(), REFUSED);
    assert_eq!(at(&room), is_at("first", Phase::Running, 0, false));

    let mut room = Room::open(RoomConfig {
        maps: Maps::only(world("first", 2, None), Vec::new()),
        ..config(None)
    })
    .unwrap();
    let mut none = Person::versus(&mut room, 1, "");
    assert_eq!(none.error(), REFUSED, "대전의 지도가 없는 서버");
}

/// 찾던 사람이 나가면 지도와 설정이 누르기 전으로 돌아간다. 스스로 나가면 바로, 끊기면 기다린 다음이다.
#[test]
fn the_room_goes_back_when_the_one_who_searched_is_gone() {
    let home = match_dir();
    for quit in [true, false] {
        let mut room = Room::open(config(Some(home.path()))).unwrap();
        let a = Person::versus(&mut room, 1, "");
        let client = a.id;
        if quit {
            handle(&mut room, Event::Quit { client });
        } else {
            leave(&mut room, &a);
            assert_eq!(at(&room), searching(), "곧 돌아올 수 있다");
            give_up_on(&mut room, 0);
        }
        assert_eq!(at(&room), is_at("first", Phase::Lobby, 0, false));
        assert!(!room.info().borrow().fill, "빈 나라는 비워 두던 방이다");
        room.shutdown().unwrap();
    }
}

/// 새로 고친 사람은 제 자리로 돌아와 이어서 찾는다. 그동안 그 자리에는 아무도 앉지 않는다.
#[test]
fn one_who_reloads_goes_on_searching() {
    let mut room = open();
    let a = Person::versus(&mut room, 1, "");
    room.set_search_left(Duration::from_secs(20));
    leave(&mut room, &a);
    // 이름과 나라를 알아도 토큰이 없으면 남이다.
    let mut thief = Person::back(&mut room, 2, "p1", "f1", "guess");
    assert_eq!(thief.error(), REFUSED);
    let mut a = Person::back(&mut room, 3, "p1", "f1", &a.token);
    assert_eq!(a.at(), ("duel", "f1"));
    assert_eq!(a.status().search_left, Some(Duration::from_secs(20)));

    // 둘째가 그사이에 오면 남은 자리에 앉아 기다리고, 돌아오면 바로 시작한다.
    leave(&mut room, &a);
    let mut b = Person::versus(&mut room, 4, "");
    assert_eq!(b.at(), ("duel", "f2"));
    assert_eq!(at(&room), searching());
    assert_eq!(
        b.status().players.len(),
        1,
        "없는 사람을 상대라고 하지 않는다"
    );
    assert_eq!(
        Person::versus(&mut room, 5, "").error(),
        REFUSED,
        "둘뿐이다"
    );
    let mut a = Person::back(&mut room, 6, "p1", "f1", &a.token);
    assert_eq!(a.at(), ("duel", "f1"));
    assert_eq!(at(&room), is_at("duel", Phase::Running, 0, false));
    assert_eq!(b.status().host, Some(first_seat(0)), "먼저 누른 사람이다");
}

/// 막 끊긴 사람을 기다리는 동안 시간이 다 되면, 기다림이 끝난 다음에 정한다.
#[test]
fn the_end_of_the_search_waits_for_one_who_may_come_back() {
    // 혼자 찾다 끊겼고, 돌아왔다.
    let mut room = open();
    let a = Person::versus(&mut room, 1, "");
    leave(&mut room, &a);
    time_is_up(&mut room);
    assert_eq!(at(&room), is_at("duel", Phase::Lobby, 0, true));
    let _a = Person::back(&mut room, 2, "p1", "f1", &a.token);
    assert_eq!(at(&room), is_at("duel", Phase::Running, 1, false));

    // 둘째가 기다리는데 첫째는 돌아오지 않았다.
    let mut room = open();
    let a = Person::versus(&mut room, 1, "");
    leave(&mut room, &a);
    let mut b = Person::versus(&mut room, 2, "");
    handle(&mut room, Event::Start { client: b.id });
    assert_eq!(at(&room), searching(), "첫째가 곧 돌아올 수 있다");
    give_up_on(&mut room, 0);
    assert_eq!(at(&room), is_at("duel", Phase::Running, 1, false));
    assert_eq!(b.status().opponents, [FactionId::from_index(0)]);
    assert_eq!(b.status().players.len(), 1, "이제 컴퓨터의 나라다");
}

/// 한동안 조용하다가 끊긴 사람도 3초만 기다린다. 기다리지 않는 사람으로 두면 아무도 없는 방이 시간이 다 될 때까지
/// 찾는 중으로 묶인다.
#[test]
fn one_who_was_quiet_is_waited_for_as_well() {
    let mut room = open();
    let a = Person::versus(&mut room, 1, "");
    let client = a.id;
    handle(
        &mut room,
        Event::Quiet {
            client,
            quiet: true,
        },
    );
    leave(&mut room, &a);
    assert_eq!(at(&room), searching());
    give_up_on(&mut room, 0);
    assert!(!at(&room).3);
    assert_ne!(at(&room).0, "duel");
}

/// 답을 받기 전에 끊겨 다시 누른 사람은 제 상대가 되지 않는다. 화면이 지어낸 토큰으로 알아본다.
#[test]
fn nobody_is_their_own_opponent() {
    let mut room = open();
    let _a = Person::versus(&mut room, 1, "made-up");
    let mut again = Person::versus(&mut room, 2, "made-up");
    assert_eq!(again.at(), ("duel", "f1"));
    assert_eq!(at(&room), searching());
    leave(&mut room, &again);
    let mut third = Person::versus(&mut room, 3, "made-up");
    assert_eq!(third.at(), ("duel", "f1"));
    let _b = Person::versus(&mut room, 4, "other");
    assert_eq!(at(&room), is_at("duel", Phase::Running, 0, false));
}

/// 끝난 판과 이미 대전의 지도인 대기실에서도 연다. 대전이 끝난 자리에서 한 번 더 찾을 수도 있다.
#[test]
fn it_opens_over_a_match_that_is_over() {
    let home = match_dir();
    let mut room = Room::open(config(Some(home.path()))).unwrap();
    let a = Person::versus(&mut room, 1, "");
    let b = Person::versus(&mut room, 2, "");
    while room.is_running() {
        room.tick().unwrap();
    }
    room.settle();
    assert_eq!(at(&room).1, Phase::Ended);
    assert_eq!(
        Person::versus(&mut room, 3, "").error(),
        REFUSED,
        "둘이 아직 보고 있다"
    );
    leave(&mut room, &a);
    leave(&mut room, &b);
    assert_eq!(at(&room).1, Phase::Ended, "새로 고치는 중일 수 있다");
    let mut c = Person::versus(&mut room, 4, "");
    assert_eq!(c.at(), ("duel", "f1"));
    assert_eq!(at(&room), searching());
    handle(&mut room, Event::Quit { client: c.id });
    assert_eq!(
        at(&room),
        is_at("first", Phase::Lobby, 0, false),
        "처음의 방이다"
    );
    room.shutdown().unwrap();
}

/// 전에 이 방에 먼저 왔던 사람이 둘째로 눌러도, 호스트는 먼저 누른 사람이다.
#[test]
fn whoever_pressed_it_first_is_the_host() {
    let mut room = open();
    let old = Person::hello(&mut room, 1, "p3", "f1", None);
    handle(&mut room, Event::Quit { client: old.id });
    let mut first = Person::versus(&mut room, 2, "");
    let _second = Person::versus(&mut room, 3, ""); // 이름이 p3이다
    assert_eq!(at(&room), is_at("duel", Phase::Running, 0, false));
    assert_eq!(first.at(), ("duel", "f1"));
    assert_eq!(first.status().host, Some(first_seat(0)));
}

/// 대전을 하던 사람이 다시 하면 같은 지도의 보통 대기실이고, 모두 나가면 누르기 전의 지도와 설정으로 돌아간다.
#[test]
fn the_room_goes_back_after_the_match_as_well() {
    let home = match_dir();
    for again in [false, true] {
        let mut room = Room::open(config(Some(home.path()))).unwrap();
        let mut a = Person::versus(&mut room, 1, "");
        time_is_up(&mut room);
        while room.is_running() {
            room.tick().unwrap();
        }
        room.settle();
        if again {
            handle(&mut room, Event::Rematch { client: a.id });
            assert_eq!(a.at(), ("duel", "f1"));
            assert_eq!(at(&room), is_at("duel", Phase::Lobby, 0, false));
            assert!(a.status().fill, "컴퓨터와 다시 할 수 있다");
        }
        handle(&mut room, Event::Quit { client: a.id });
        assert_eq!(at(&room), is_at("first", Phase::Lobby, 0, false));
        assert!(!room.info().borrow().fill);
        room.shutdown().unwrap();
    }
}

/// 대전을 하던 사람들이 끊겨 빈 방에 새로 온 사람은, 대전이 켜 둔 설정을 물려받지 않는다.
#[test]
fn what_the_match_had_set_is_not_left_to_others() {
    for map in ["first", "duel"] {
        let mut room = open();
        let a = Person::versus(&mut room, 1, "");
        time_is_up(&mut room);
        handle(&mut room, Event::Rematch { client: a.id });
        assert!(room.info().borrow().fill);
        leave(&mut room, &a);
        assert_eq!(at(&room), is_at("duel", Phase::Lobby, 0, false));
        assert!(!room.info().borrow().fill, "첫 화면이 보는 것");
        let mut b = Person::hello(&mut room, 2, "other", "f1", Some(map));
        assert_eq!(b.at(), (map, "f1"));
        assert!(!b.status().fill);
    }
}

/// 흐르던 대전은 모두 나가도 접지 않는다.
#[test]
fn a_running_match_stays_when_all_have_left() {
    let mut room = open();
    let a = Person::versus(&mut room, 1, "");
    let b = Person::versus(&mut room, 2, "");
    for who in [&a, &b] {
        handle(&mut room, Event::Quit { client: who.id });
    }
    assert_eq!(at(&room), is_at("duel", Phase::Running, 0, false));
}

/// 나라 `index`에 새로 온 사람이 함께 앉기를 청할 수 있다고 밖에 알리는가.
fn is_shared(room: &Room, index: usize) -> bool {
    room.info().borrow().factions[index].shares
}

/// 대전은 나라마다 한 사람이다. 찾는 동안에도, 시작한 판과 끝난 판에서도 함께 앉겠다는 청을 받지 않는다. 다시 하면 보통
/// 대기실이라 받는다.
#[test]
fn nobody_sits_beside_in_a_versus_match() {
    let mut room = open();
    let mut a = Person::versus(&mut room, 1, "");
    assert!(!is_shared(&room, 0));
    assert_eq!(Person::ask(&mut room, 2, "c", "f1").error(), REFUSED);
    // 묻는 사람이 없던 자리에 그냥 앉지도 못한다.
    assert_eq!(Person::ask(&mut room, 3, "c", "f2").error(), REFUSED);

    let _b = Person::versus(&mut room, 4, "");
    let taken = Some((ErrorCode::FactionTaken, true));
    for phase in [Phase::Running, Phase::Ended] {
        assert_eq!(at(&room).1, phase);
        for (index, faction) in ["f1", "f2"].into_iter().enumerate() {
            assert!(!is_shared(&room, index));
            assert_eq!(Person::ask(&mut room, 5, "c", faction).error(), taken);
        }
        while room.is_running() {
            room.tick().unwrap();
        }
        room.settle();
    }
    a.read();
    assert!(a.requests.is_empty() && a.charges.is_none());

    handle(&mut room, Event::Rematch { client: a.id });
    assert!(is_shared(&room, 0));
    assert_eq!(Person::ask(&mut room, 6, "c", "f1").error(), None);
    a.read();
    assert_eq!(a.requests.len(), 1, "이제 보통 대기실이다");
}

/// 함께 맡던 사람들이 끊겨 빈 대기실에서 누르면, 그 사람들의 자리와 청은 남지 않는다. 그 대기실이 대전의 지도에 있어도 그렇다.
#[test]
fn what_others_left_in_the_lobby_is_gone() {
    for map in ["first", "duel"] {
        let mut room = open();
        let mut ann = Person::hello(&mut room, 1, "ann", "f1", Some(map));
        let ben = Person::ask(&mut room, 2, "ben", "f1");
        ann.read();
        let (client, request) = (ann.id, ann.requests[0]);
        let accept = true;
        handle(
            &mut room,
            Event::AnswerJoin {
                client,
                request,
                accept,
            },
        );
        ann.read();
        let token = ann.token.clone();
        for who in [&ann, &ben] {
            leave(&mut room, who);
        }

        let mut a = Person::versus(&mut room, 3, "");
        assert_eq!(a.at(), ("duel", "f1"));
        assert_eq!(a.seat, 1);
        assert!(a.charges.is_none(), "혼자 맡는다");
        let mut back = Person::back(&mut room, 4, "ann", "f1", &token);
        assert_eq!(back.error(), REFUSED, "{map}: 그 대기실은 이제 없다");
        let mut b = Person::versus(&mut room, 5, "");
        assert_eq!(b.at(), ("duel", "f2"));
        assert_eq!(b.seat, 1);
        assert_eq!(at(&room), is_at("duel", Phase::Running, 0, false));
        assert_eq!(a.status().players.len(), 2);
    }
}

/// 답할 사람이 막 끊긴 청도 대전이 시작되면 돌려보낸다. 찾는 사람에게 청이 가지 않는다.
#[test]
fn a_request_nobody_answered_is_turned_away() {
    for map in ["first", "duel"] {
        let mut room = open();
        let ann = Person::hello(&mut room, 1, "ann", "f1", Some(map));
        let mut ben = Person::ask(&mut room, 2, "ben", "f1");
        leave(&mut room, &ann);
        assert_eq!(ben.error(), None, "돌아와 답할 수 있다");
        let mut a = Person::versus(&mut room, 3, "");
        assert_eq!(ben.error(), Some((ErrorCode::JoinRefused, true)), "{map}");
        assert_eq!(a.at(), ("duel", "f1"));
        assert!(a.requests.is_empty());
        assert_eq!(at(&room), searching());
    }
}

/// 대전 뒤의 대기실에서 한 나라를 함께 맡은 사람들이 모두 나가도, 방은 누르기 전으로 돌아가고 그 자리들은 남지 않는다.
#[test]
fn the_room_goes_back_from_a_shared_nation() {
    let mut room = open();
    let mut a = Person::versus(&mut room, 1, "");
    time_is_up(&mut room);
    handle(&mut room, Event::Rematch { client: a.id });
    let mut c = Person::ask(&mut room, 2, "c", "f1");
    a.read();
    let (client, request) = (a.id, a.requests[0]);
    let accept = true;
    handle(
        &mut room,
        Event::AnswerJoin {
            client,
            request,
            accept,
        },
    );
    assert_eq!(c.at(), ("duel", "f1"));
    assert_eq!(c.seat, 2);
    handle(&mut room, Event::Quit { client: a.id });
    assert_eq!(at(&room).0, "duel", "한 사람이 남았다");
    handle(&mut room, Event::Quit { client: c.id });
    assert_eq!(at(&room), is_at("first", Phase::Lobby, 0, false));
    let next = Person::join(&mut room, 3, "f1");
    assert_eq!((next.seat, next.charges), (1, None));
}

/// 대전을 누르기 전의 방. 지도, 제한 시간, 빈 나라를 상대가 맡는가.
type Before = (&'static str, Option<u64>, bool);

/// 흐르는 대전에서 서버를 껐다 켠다. 다시 켠 서버는 빈 나라를 늘 비워 둔다. `spoil`은 꺼진 동안 디렉토리에 하는 일이다.
fn restarted(dir: &Path, before: Before, spoil: impl FnOnce(&Path)) -> (Room, Person, Person) {
    let (map, limit, fill) = before;
    let config = || config(Some(dir));
    let mut room = Room::open(RoomConfig { fill, ..config() }).unwrap();
    let old = Person::hello(&mut room, 9, "old", "f1", Some(map));
    let (client, ticks) = (old.id, limit.unwrap_or(0));
    handle(&mut room, Event::SetTimeLimit { client, ticks });
    handle(&mut room, Event::Quit { client });
    let a = Person::versus(&mut room, 1, "");
    let b = Person::versus(&mut room, 2, "");
    for _ in 0..5 {
        room.tick().unwrap();
    }
    room.shutdown().unwrap();
    spoil(dir);
    let mut room = Room::open(config()).unwrap();
    assert_eq!(at(&room), is_at("duel", Phase::Running, 0, false));
    let a = Person::back(&mut room, 3, "p1", "f1", &a.token);
    let b = Person::back(&mut room, 4, "p2", "f2", &b.token);
    assert_eq!((a.errors.len(), b.errors.len()), (0, 0));
    (room, a, b)
}

/// 판을 끝까지 돌린다. 막 켠 서버의 판은 멈춰 있지만, 틱은 루프가 부르는 것이라 여기서는 바로 돈다.
fn play_out(room: &mut Room) {
    while at(room).1 == Phase::Running {
        room.tick().unwrap();
        room.settle();
    }
}

/// 흐르는 대전에서 서버를 껐다 켜도 대전이다: 함께 앉겠다는 청을 받지 않고, 끝난 뒤 모두 나가면 누르기 전의 지도와 설정으로
/// 돌아간다.
#[test]
fn a_restarted_server_knows_that_the_match_is_a_versus_match() {
    let befores = [
        ("first", None, true),
        ("first", Some(77), false),
        ("duel", None, false), // 그 지도의 것은 40이다
    ];
    for before in befores {
        let home = match_dir();
        let (mut room, a, b) = restarted(home.path(), before, |_| ());
        for (index, faction) in ["f1", "f2"].into_iter().enumerate() {
            assert!(!is_shared(&room, index));
            assert!(room.info().borrow().fill, "대전은 켜고 시작했다");
            let mut c = Person::ask(&mut room, 5, "c", faction);
            assert_eq!(c.error(), Some((ErrorCode::FactionTaken, true)));
        }
        play_out(&mut room);
        for who in [&a, &b] {
            handle(&mut room, Event::Quit { client: who.id });
        }
        let info = room.info().borrow().clone();
        assert_eq!(info.phase, Phase::Lobby);
        assert_eq!((info.scenario.as_str(), info.time_limit, info.fill), before);
        room.shutdown().unwrap();
    }
}

/// 제한 시간을 적지 않은 파일이면 그 지도의 것으로 돌아간다.
#[test]
fn a_time_limit_that_was_not_written_down_is_that_of_the_map() {
    let home = match_dir();
    let (mut room, a, b) = restarted(home.path(), ("duel", Some(77), false), |dir| {
        let without = r#"{"scenario":"duel","fill":false}"#;
        std::fs::write(dir.join("versus"), without).unwrap();
    });
    play_out(&mut room);
    for who in [&a, &b] {
        handle(&mut room, Event::Quit { client: who.id });
    }
    // 대전의 지도이고 제한 시간도 같으므로 새로 열 것이 없다. 다르게 읽었으면 대기실을 연다.
    assert_eq!(at(&room), is_at("duel", Phase::Ended, 0, false));
    assert_eq!(room.info().borrow().time_limit, Some(40));
    room.shutdown().unwrap();
}

/// 대전인지를 적지 않던 때의 디렉토리도, 그 파일이 깨진 디렉토리도 그대로 열리고, 대전이 아닌 판이다.
#[test]
fn a_match_from_before_it_was_written_down_is_not_a_versus_match() {
    let brokens = [
        &b""[..],
        br#"{"scenario":"first""#,
        br#"{"scenario":"first"}"#,
        b"\xff\xfe",
    ];
    for broken in std::iter::once(None).chain(brokens.map(Some)) {
        let home = match_dir();
        let spoil = |dir: &Path| match broken {
            None => std::fs::remove_file(dir.join("versus")).unwrap(),
            Some(broken) => std::fs::write(dir.join("versus"), broken).unwrap(),
        };
        let (mut room, a, b) = restarted(home.path(), ("first", None, true), spoil);
        assert!(!room.info().borrow().fill);
        assert!(is_shared(&room, 0));
        assert_eq!(Person::ask(&mut room, 5, "c", "f1").error(), None);
        play_out(&mut room);
        for who in [&a, &b] {
            handle(&mut room, Event::Quit { client: who.id });
        }
        assert_eq!(at(&room), is_at("duel", Phase::Ended, 0, false));
        room.shutdown().unwrap();
    }
}

/// 대전이 첫 틱 전에 꺼졌거나 다시 하기로 연 보통 판에는 대전이었다는 것이 남지 않는다.
#[test]
fn an_ordinary_match_after_it_is_not_a_versus_match() {
    for again in [false, true] {
        let home = match_dir();
        let mut room = Room::open(config(Some(home.path()))).unwrap();
        let mut a = Person::versus(&mut room, 1, "");
        let _b = Person::versus(&mut room, 2, "");
        if again {
            play_out(&mut room);
            handle(&mut room, Event::Rematch { client: a.id });
        } else {
            room.shutdown().unwrap();
            // 첫 틱의 앞에 적는 것까지만 하고 꺼졌다.
            let written = r#"{"scenario":"first","fill":false}"#;
            std::fs::write(home.path().join("versus"), written).unwrap();
            room = Room::open(config(Some(home.path()))).unwrap();
            a = Person::join(&mut room, 3, "f1");
        }
        assert_eq!(at(&room), is_at("duel", Phase::Lobby, 0, false));
        handle(&mut room, Event::Start { client: a.id });
        room.tick().unwrap();
        assert!(is_shared(&room, 0));
        room.shutdown().unwrap();
        let mut room = Room::open(config(Some(home.path()))).unwrap();
        let mut a = Person::back(&mut room, 4, "p1", "f1", &a.token);
        assert_eq!(a.error(), None);
        assert!(is_shared(&room, 0), "다시 켠 뒤에도");
        room.shutdown().unwrap();
    }
}

/// 결과를 보던 사람이 새로 고치는 사이에 다른 사람이 나가도 결과는 남는다. 기다려도 오지 않으면 그때 되돌아간다.
#[test]
fn a_reload_does_not_lose_the_result_when_the_other_one_leaves() {
    for back in [true, false] {
        let mut room = open();
        let a = Person::versus(&mut room, 1, "");
        let b = Person::versus(&mut room, 2, "");
        while room.is_running() {
            room.tick().unwrap();
        }
        room.settle();
        leave(&mut room, &a);
        handle(&mut room, Event::Quit { client: b.id });
        assert_eq!(at(&room).1, Phase::Ended, "곧 돌아올 수 있다");
        assert_eq!(room.expected(), [first_seat(0)]);
        if back {
            let mut a = Person::back(&mut room, 3, "p1", "f1", &a.token);
            assert_eq!(a.at(), ("duel", "f1"));
            assert_eq!(a.status().phase, Phase::Ended);
            assert_eq!(room.expected(), []);
            // 다시 끊기면, 나간 사람이 없으므로 결과는 남는다.
            leave(&mut room, &a);
            stop_expecting(&mut room, 0);
            assert_eq!(at(&room).1, Phase::Ended);
        } else {
            stop_expecting(&mut room, 0);
            assert_eq!(at(&room), is_at("first", Phase::Lobby, 0, false));
        }
    }
}

/// 루프가 3초를 기다린 다음에 하는 일. 판이 끝난 뒤의 것이다.
fn stop_expecting(room: &mut Room, index: usize) {
    room.stop_expecting(first_seat(index));
    if room.map_wanted() {
        room.change_map().unwrap();
    }
    room.settle();
}

fn pick(room: &mut Room, who: &Person, scenario: &str) {
    let (client, scenario) = (who.id, scenario.into());
    handle(room, Event::SetScenario { client, scenario });
}

/// 제한 시간도 누르기 전의 것으로 돌아간다. 그 방이 대전의 지도에 있었어도 그렇다.
#[test]
fn the_time_limit_goes_back_as_well() {
    for map in ["first", "duel"] {
        let mut room = open();
        let old = Person::hello(&mut room, 1, "old", "f1", Some(map));
        let (client, ticks) = (old.id, 77);
        handle(&mut room, Event::SetTimeLimit { client, ticks });
        handle(&mut room, Event::Quit { client });
        let mut a = Person::versus(&mut room, 2, "");
        assert_eq!(a.status().time_limit, Some(40));
        handle(&mut room, Event::Quit { client: a.id });
        assert_eq!(at(&room), is_at(map, Phase::Lobby, 0, false));
        assert_eq!(room.info().borrow().time_limit, Some(77), "{map}");
    }
}

/// 대전 뒤의 대기실에서 고른 지도와 제한 시간은, 모두 나가도 보통 대기실처럼 남는다. 대전이 켜 둔 것만 되돌린다.
#[test]
fn what_was_picked_after_the_match_stays() {
    for (ticks, limit) in [(None, Some(40)), (Some(77), Some(77))] {
        let mut room = open();
        let a = Person::versus(&mut room, 1, "");
        time_is_up(&mut room);
        let client = a.id;
        handle(&mut room, Event::Rematch { client });
        pick(&mut room, &a, "first");
        pick(&mut room, &a, "duel");
        if let Some(ticks) = ticks {
            handle(&mut room, Event::SetTimeLimit { client, ticks });
        }
        handle(&mut room, Event::Quit { client });
        assert_eq!(at(&room), is_at("duel", Phase::Lobby, 0, false));
        let info = room.info().borrow().clone();
        assert_eq!((info.time_limit, info.fill), (limit, false));
    }
}

/// 상대를 찾다가 끊긴 사람은 찾기를 그만둘 때까지만 기다린다. 대전 뒤의 기다림이 그 위에 더해지지 않는다.
#[test]
fn a_search_given_up_is_not_waited_for_twice() {
    let mut room = open();
    let a = Person::versus(&mut room, 1, "");
    leave(&mut room, &a);
    assert_eq!(room.expected(), []);
    give_up_on(&mut room, 0);
    assert_eq!(at(&room), is_at("first", Phase::Lobby, 0, false));
}
