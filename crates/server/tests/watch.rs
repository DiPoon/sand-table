//! 끝난 판의 다시 보기: 누가 언제 볼 수 있는가, 보이는 것이 그 판과 같은가, 판에 아무것도 남기지 않는가.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use persist::{CommandLog, LOG_FILE, Record, read_log, verify_dir};
use server::film::Watched;
use server::maps::Maps;
use server::message::{Outgoing, Phase};
use server::outbox::{self, OUTBOX_CAPACITY, Queue};
use server::room::{ClientId, Event, Room, RoomConfig};
use server::shelf::Kept;
use sim::testkit::Script;
use sim::{Order, World};
use tokio::sync::oneshot;
use view::View;

fn world(scenario: &str, time_limit: Option<u64>) -> World {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let mut world = data::load(&data, scenario).unwrap();
    world.time_limit = time_limit;
    world
}

fn open(world: World, dir: Option<PathBuf>) -> Room {
    Room::open(RoomConfig {
        fill: false,
        search: Duration::ZERO,
        id: "m".into(),
        maps: Maps::only(world, Vec::new()),
        seed: 1,
        dir,
        hash_interval: 24,
        snapshot_interval: 240,
        speeds: vec![Duration::from_secs(3600); 2],
    })
    .unwrap()
}

/// 앉은 사람 하나.
struct Client {
    id: ClientId,
    queue: Queue,
    token: String,
    match_key: String,
}

impl Client {
    /// 밀린 메시지를 읽는다. 새 판이 열렸으면 그 이름을 안다.
    fn read(&mut self) {
        while let Ok(message) = self.queue.try_recv() {
            if let Outgoing::Welcome {
                token, match_key, ..
            } = message
            {
                (self.token, self.match_key) = (token, match_key);
            }
        }
    }
}

fn join(room: &mut Room, id: u64, faction: &str) -> Client {
    let (outbox, queue) = outbox::channel(OUTBOX_CAPACITY);
    let (dropped, _) = oneshot::channel();
    room.handle(Event::Join {
        client: ClientId(id),
        name: faction.into(),
        faction: faction.into(),
        token: String::new(),
        beside: false,
        scenario: None,
        versus: false,
        outbox,
        dropped,
    });
    room.settle();
    let mut client = Client {
        id: ClientId(id),
        queue,
        token: String::new(),
        match_key: String::new(),
    };
    client.read();
    assert!(!client.token.is_empty(), "{faction} was not let in");
    client
}

fn order(room: &mut Room, client: &Client, order: Order) {
    room.handle(Event::Command {
        client: client.id,
        seq: 1,
        order: Some(order),
    });
}

fn tick(room: &mut Room) {
    room.tick().unwrap();
    room.settle();
}

/// 청하고, 답이 올 곳을 돌려준다.
fn ask(room: &mut Room, token: &str, match_key: &str, tick: u64) -> oneshot::Receiver<Watched> {
    let (reply, answer) = oneshot::channel();
    room.handle(Event::Watch {
        token: token.into(),
        match_key: match_key.into(),
        tick,
        reply,
    });
    room.settle();
    answer
}

fn answer(room: &mut Room, client: &Client, tick: u64) -> Watched {
    ask(room, &client.token, &client.match_key, tick)
        .blocking_recv()
        .unwrap()
}

fn refused(room: &mut Room, token: &str, match_key: &str) -> bool {
    ask(room, token, match_key, 0).blocking_recv() == Ok(Watched::Refused)
}

/// 대조가 끝나기를 기다려 `tick`의 뷰를 받는다.
fn watch(room: &mut Room, client: &Client, tick: u64) -> (View, u64) {
    loop {
        match answer(room, client, tick) {
            Watched::Shown { view, end } => return (*view, end),
            Watched::Checking { checked, end } => assert!(checked <= end),
            other => panic!("{other:?}"),
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn phase(room: &Room) -> Phase {
    room.info().borrow().phase
}

/// 두 나라가 명령을 섞어 내는 샘플 판을 `ticks`틱에 끝낸다. 틱마다의 전체의 뷰도 돌려준다.
fn played(dir: Option<PathBuf>, ticks: u64) -> (Room, [Client; 2], Vec<View>) {
    let world = world("sample", Some(ticks));
    let mut script = Script::new(&world, 7);
    let mut room = open(world, dir);
    let mut clients = [join(&mut room, 1, "azure"), join(&mut room, 2, "crimson")];
    room.handle(Event::Start {
        client: clients[0].id,
    });
    room.settle();
    let mut views = vec![View::whole(room.state())];
    while phase(&room) != Phase::Ended {
        // 쉬어 가며 싸운다. 내내 싸우면 제한 시간보다 먼저 한쪽이 이긴다.
        let rate = if room.state().tick % 800 < 120 { 30 } else { 0 };
        let mut commands = script.commands(room.world(), room.state(), rate);
        commands.extend(script.sends(room.world(), room.state(), 2));
        for command in commands {
            order(&mut room, &clients[command.faction.index()], command.order);
        }
        tick(&mut room);
        views.push(View::whole(room.state()));
        clients.iter_mut().for_each(Client::read);
    }
    assert_eq!(room.state().tick, ticks);
    (room, clients, views)
}

/// 판이 흐르는 동안에는 누가 무엇을 청해도 볼 수 없다. 여럿이 하는 판에서 먼저 진 사람도 판이 끝나야 본다.
#[test]
fn nobody_sees_the_whole_map_before_the_match_is_over() {
    let mut room = open(world("europe", Some(6)), None);
    let factions: Vec<String> = room.world().factions[..3]
        .iter()
        .map(|f| f.key.clone())
        .collect();
    let clients: Vec<Client> = factions
        .iter()
        .zip(1..)
        .map(|(key, id)| join(&mut room, id, key))
        .collect();
    let all_refused = |room: &mut Room| {
        clients
            .iter()
            .all(|c| refused(room, &c.token, &c.match_key))
    };
    assert!(all_refused(&mut room), "in the lobby");

    room.handle(Event::Start {
        client: clients[0].id,
    });
    assert!(all_refused(&mut room), "just started");
    order(&mut room, &clients[1], Order::Surrender);
    tick(&mut room);
    assert!(room.state().factions[1].defeat.is_some());
    assert_eq!(phase(&room), Phase::Running);
    assert!(all_refused(&mut room), "one is beaten");

    room.handle(Event::SetPause {
        client: clients[0].id,
        paused: true,
    });
    assert!(all_refused(&mut room), "paused");
    room.handle(Event::SetPause {
        client: clients[0].id,
        paused: false,
    });
    while phase(&room) != Phase::Ended {
        assert!(all_refused(&mut room), "running");
        tick(&mut room);
    }
    // 끝났다. 진 사람도 본다.
    for client in &clients {
        let (view, end) = watch(&mut room, client, 6);
        assert_eq!((&view, end), (&View::whole(room.state()), 6));
    }
}

/// 지금 이 판에 앉은 사람의 토큰이어야 한다.
#[test]
fn only_who_sits_in_the_finished_match_may_watch_it() {
    let (mut room, [azure, crimson], _) = played(None, 30);
    let (mut other, [stranger, _], _) = played(None, 30);
    let key = azure.match_key.clone();
    watch(&mut room, &azure, 3);

    assert!(refused(&mut room, "", &key), "no token");
    assert!(refused(&mut room, &stranger.token, &key), "another room's");
    assert!(refused(&mut room, &azure.token, ""), "no match");
    assert!(
        refused(&mut room, &azure.token, &stranger.match_key),
        "another room's match"
    );
    assert!(refused(&mut other, &azure.token, &stranger.match_key));

    // 나간 사람은 못 보고, 그 자리에 새로 들어온 사람은 본다. 앞사람의 토큰은 여전히 아니다.
    room.handle(Event::Leave { client: crimson.id });
    room.settle();
    assert!(refused(&mut room, &crimson.token, &key), "who left");
    let newcomer = join(&mut room, 3, "crimson");
    assert_eq!(watch(&mut room, &newcomer, 7).0.tick, 7);
    assert!(refused(&mut room, &crimson.token, &key), "who left before");

    // 새 판이 열리면 토큰은 그대로여도 앞 판은 볼 수 없고, 새 판은 끝나지 않았다.
    room.handle(Event::Rematch { client: azure.id });
    room.rematch().unwrap();
    room.settle();
    let mut azure = azure;
    azure.read();
    assert_ne!(azure.match_key, key);
    assert!(refused(&mut room, &azure.token, &key), "the match before");
    assert!(
        refused(&mut room, &azure.token, &azure.match_key),
        "a new one"
    );
}

/// 아무 때로 가도, 앞으로든 뒤로든, 그때의 판과 같다. 메모리의 판도 파일의 판도, 껐다 켠 판도 그렇다. 판이 길어 잡아 둔 상태를
/// 솎아 낸 뒤다(128 * 24틱보다 길다).
#[test]
fn every_moment_is_shown_as_it_was() {
    let end = 3200;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("m");
    let check = |room: &mut Room, clients: &[Client], views: &[View]| {
        let mut wanted = vec![
            0,
            1,
            end,
            end - 1,
            0,
            23,
            24,
            25,
            47,
            48,
            49,
            3071,
            3072,
            3073,
        ];
        wanted.extend((1..60).map(|n| n * 1_234_577 % (end + 1)));
        wanted.extend(500..530); // 재생
        wanted.extend([529, 529, 528]);
        for (n, &tick) in wanted.iter().enumerate() {
            // 둘이 저마다 다른 때를 본다.
            let client = &clients[n % clients.len()];
            let (view, last) = watch(room, client, tick);
            assert_eq!(last, end);
            assert!(view == views[usize::try_from(tick).unwrap()], "tick {tick}");
        }
        // 끝을 넘으면 끝이다.
        assert_eq!(watch(room, &clients[0], u64::MAX).0.tick, end);
    };
    let (mut room, clients, views) = played(None, end);
    check(&mut room, &clients, &views);

    let (mut room, clients, views) = played(Some(path.clone()), end);
    check(&mut room, &clients, &views);
    room.shutdown().unwrap();
    drop(room);

    let mut room = open(world("sample", Some(end)), Some(path));
    assert_eq!(phase(&room), Phase::Ended);
    let again = [join(&mut room, 1, "crimson")];
    check(&mut room, &again, &views);
}

/// 디렉토리 안의 모든 파일과 내용.
fn files(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(files(&path));
        } else {
            found.insert(path.clone(), std::fs::read(&path).unwrap());
        }
    }
    found
}

/// 다시 보는 일은 끝난 판에도 그 기록에도 맡아 둔 계획에도 아무것도 남기지 않는다.
#[test]
fn watching_leaves_nothing_behind() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("m");
    let (mut room, [mut azure, _crimson], _) = played(Some(path.clone()), 60);
    room.handle(Event::Keep {
        client: azure.id,
        kept: Kept {
            serial: 3,
            plans: b"plans"[..].into(),
        },
        slot: None,
    });
    room.shutdown().unwrap(); // 스냅샷과 계획을 다 쓰게 한다
    drop(room);
    let mut room = open(world("sample", Some(60)), Some(path.clone()));
    azure = join(&mut room, 1, "azure");
    let (state, before) = (room.state().clone(), files(&path));
    for tick in [0, 60, 30, 31] {
        watch(&mut room, &azure, tick);
    }
    refused(&mut room, "", "");
    assert!(room.state() == &state && phase(&room) == Phase::Ended);
    assert!(azure.queue.try_recv().is_err(), "something was sent");
    assert!(files(&path) == before);
    room.shutdown().unwrap();
    assert!(files(&path) == before);
}

/// 로그를 고친 것으로 바꿔 쓴다.
fn rewrite(dir: &Path, change: impl Fn(&mut Vec<Record>)) {
    let path = dir.join(LOG_FILE);
    let mut log = read_log(&path).unwrap();
    change(&mut log.records);
    std::fs::remove_file(&path).unwrap();
    let mut new = CommandLog::create(&path, &log.header).unwrap();
    for record in &log.records {
        new.append(record).unwrap();
    }
}

/// 기록이 그 판과 다르면 한 번도 보여 주지 않고 그렇다고 알린다.
#[test]
fn a_record_that_does_not_match_is_never_shown() {
    type Change = fn(&mut Vec<Record>);
    let changes: [(&str, Change); 5] = [
        ("a command is gone", |records| {
            let first = records
                .iter_mut()
                .find_map(|r| match r {
                    Record::Commands { commands, .. } => Some(commands),
                    _ => None,
                })
                .unwrap();
            first.pop();
        }),
        ("a hash is another", |records| {
            for record in records {
                if let Record::Hash { tick: 48, hash } = record {
                    hash.0[0] ^= 1;
                }
            }
        }),
        ("the last hash is gone, and a command", |records| {
            records.retain(|r| !matches!(r, Record::Hash { .. }));
            let last = records.iter().rposition(|r| r.tick() < 50).unwrap();
            records.remove(last);
        }),
        ("it goes on", |records| {
            records.push(Record::Commands {
                tick: 61,
                commands: Vec::new(),
            });
        }),
        ("it cannot be read", |records| records.swap(3, 9)),
    ];
    for (name, change) in changes {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("m");
        let (mut room, [azure, _crimson], _) = played(Some(path.clone()), 60);
        rewrite(&path, change);
        loop {
            match answer(&mut room, &azure, 1) {
                Watched::Checking { .. } => std::thread::sleep(Duration::from_millis(5)),
                Watched::Broken { end: 60 } => break,
                other => panic!("{name}: {other:?}"),
            }
        }
        // 다시 물어도 같고, 새 판은 열 수 있다.
        assert_eq!(answer(&mut room, &azure, 60), Watched::Broken { end: 60 });
        room.rematch().unwrap();
        assert_eq!(phase(&room), Phase::Ended); // `settle`이 올리기 전
        room.settle();
        assert_eq!(phase(&room), Phase::Lobby);
    }
}

/// 같은 사람이 쏟아부으면 앞의 것은 답 없이 버리고 마지막 것에 답한다. 다른 사람의 것은 버리지 않는다.
#[test]
fn only_the_last_question_of_each_is_answered() {
    let (mut room, [azure, crimson], _) = played(None, 400);
    watch(&mut room, &azure, 0);
    let other = ask(&mut room, &crimson.token, &crimson.match_key, 399);
    let mut asked: Vec<_> = (0..200)
        .map(|n| ask(&mut room, &azure.token, &azure.match_key, n))
        .collect();
    let shown = |answer: oneshot::Receiver<Watched>| match answer.blocking_recv() {
        Ok(Watched::Shown { view, .. }) => Some(view.tick),
        Ok(other) => panic!("{other:?}"),
        Err(_) => None,
    };
    assert_eq!(shown(asked.pop().unwrap()), Some(199));
    assert_eq!(shown(other), Some(399));
    let answered = asked.into_iter().filter_map(shown).count();
    assert!(answered < 199, "nothing was dropped");
}

/// 대조하는 도중에 새 판을 열거나 서버를 꺼도 기다리지 않고, 남겨 둔 기록은 그대로이고, 새 판은 온전하다.
#[test]
fn a_new_match_or_the_end_of_the_server_does_not_wait_for_the_check() {
    let ticks = 2400;
    for rematch in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("m");
        let (mut room, [mut azure, _crimson], _) = played(Some(path.clone()), ticks);
        let log = std::fs::read(path.join(LOG_FILE)).unwrap();
        let Watched::Checking { checked, end } = answer(&mut room, &azure, 5) else {
            panic!("the check was over at once: the match is too short for this test");
        };
        assert!(checked < end / 2, "{checked}");
        // 대조하는 동안에도 방은 다른 일을 한다.
        let hanging = ask(&mut room, &azure.token, &azure.match_key, 9);
        let kept = if rematch {
            room.rematch().unwrap();
            room.settle();
            assert_eq!((phase(&room), room.state().tick), (Phase::Lobby, 0));
            azure.read();
            room.handle(Event::Start { client: azure.id });
            tick(&mut room);
            assert!(refused(&mut room, &azure.token, &azure.match_key));
            room.shutdown().unwrap();
            assert_eq!(
                verify_dir(world("sample", Some(ticks)), &path)
                    .unwrap()
                    .last_tick,
                1
            );
            dir.path().join("m.finished/0001")
        } else {
            room.shutdown().unwrap();
            path.clone()
        };
        // 기다리던 청은 어디까지 왔는지 듣거나 답 없이 끝난다. 걸려 있지 않는다.
        let left = hanging.blocking_recv();
        assert!(matches!(left, Err(_) | Ok(Watched::Checking { .. })));
        assert!(std::fs::read(kept.join(LOG_FILE)).unwrap() == log);
        let report = verify_dir(world("sample", Some(ticks)), &kept).unwrap();
        assert_eq!(report.last_tick, ticks);
    }
}

/// 다시 보는 사람이 있는 채로 새 판을 열어도 된다. 그 새 판이 끝나면 새 판을 본다.
#[test]
fn the_next_match_is_watched_as_its_own() {
    // 앞 판을 다시 보지 않고 새 판을 열어도 앞 판의 명령이 새 판에 섞이지 않는다.
    for (persistent, watched) in [(false, true), (false, false), (true, true)] {
        let dir = tempfile::tempdir().unwrap();
        let path = persistent.then(|| dir.path().join("m"));
        let (mut room, [mut azure, _crimson], views) = played(path, 100);
        if watched {
            assert!(watch(&mut room, &azure, 50).0 == views[50]);
        }
        room.rematch().unwrap();
        room.settle();
        azure.read();
        room.handle(Event::Start { client: azure.id });
        order(&mut room, &azure, Order::Surrender);
        tick(&mut room);
        assert_eq!(phase(&room), Phase::Ended);
        let (view, end) = watch(&mut room, &azure, 1);
        assert_eq!(end, 1);
        assert!(view == View::whole(room.state()));
    }
}
