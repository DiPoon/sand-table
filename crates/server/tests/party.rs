//! 한 나라를 둘이 함께 맡는 방(party-plan.md, protocol.md §10): 함께 앉기, 맡은 것과 거절, 넘기기, 끊김과 재시작.
//! 표 자체의 규칙은 `crew`의 검사가 본다.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

mod common;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use common::match_dir;
use server::crew::{Handed, Place, SeatId};
use server::maps::Maps;
use server::message::{Charges, ErrorCode, ErrorMessage, HandedOver, Outgoing, Pause, Phase};
use server::outbox::{self, Queue};
use server::room::{ClientId, Event, FactionSlot, Room, RoomConfig};
use server::shelf::Kept;
use sim::testkit::{add_army, add_division, grid, infantry, without_products};
use sim::{
    ArmyId, Build, CorpsRef, DivisionId, FactionId, Membership, Order, ProvinceId, RejectReason,
    UnitTypeId, World,
};
use tokio::sync::oneshot;
use view::View;

const A: ArmyId = ArmyId(1);
const B: ArmyId = ArmyId(2);
/// 상대의 군단.
const THEIRS: ArmyId = ArmyId(3);
/// 첫 나라의 사단: A에 둘, B에 하나, 군단 없이 하나. 마지막은 상대의 것이다.
const IN_A: [DivisionId; 2] = [DivisionId(1), DivisionId(2)];
const IN_B: DivisionId = DivisionId(3);
const LOOSE: DivisionId = DivisionId(4);
const ENEMY: DivisionId = DivisionId(5);

fn us() -> FactionId {
    FactionId::from_index(0)
}

fn seat(number: u8) -> SeatId {
    SeatId::new(number).unwrap()
}

fn place(number: u8) -> Place {
    Place {
        faction: us(),
        seat: seat(number),
    }
}

/// 처음부터 있던 군단.
fn old(id: ArmyId) -> CorpsRef {
    id.since(0)
}

/// 두 나라가 줄 하나의 양 끝에 있다. 서로 보이지 않을 만큼 멀다.
fn world() -> World {
    world_of(2)
}

/// 위와 같고, 나라가 `factions`곳이다.
fn world_of(factions: usize) -> World {
    let mut world = grid(6 * factions, 1, factions, 0);
    without_products(&mut world);
    world.unit_types = vec![infantry()];
    add_army(&mut world, 0, "A");
    add_army(&mut world, 0, "B");
    add_army(&mut world, 1, "C");
    for army in [Some(A), Some(A), Some(B), None] {
        add_division(&mut world, 0, 1, army);
    }
    add_division(&mut world, 1, 10, Some(THEIRS));
    for other in 2..factions {
        add_division(&mut world, other, 6 * other, None);
    }
    world
}

fn open(dir: Option<PathBuf>) -> Room {
    open_world(world(), dir)
}

fn open_world(world: World, dir: Option<PathBuf>) -> Room {
    Room::open(RoomConfig {
        fill: false,
        id: "m".into(),
        maps: Maps::only(world, Vec::new()),
        seed: 1,
        dir,
        hash_interval: 1,
        snapshot_interval: 4,
        speeds: vec![Duration::from_secs(3600); 2],
        search: Duration::ZERO,
    })
    .unwrap()
}

/// 접속 하나의 받는 쪽.
struct Client {
    id: ClientId,
    queue: Queue,
    seq: u32,
    /// 마지막 `Welcome`이 준 토큰.
    token: String,
}

impl Client {
    /// 지금까지 받은 것.
    fn got(&mut self) -> Vec<Outgoing> {
        let got: Vec<_> = std::iter::from_fn(|| self.queue.try_recv().ok()).collect();
        for message in &got {
            if let Outgoing::Welcome { token, .. } = message {
                self.token.clone_from(token);
            }
        }
        got
    }

    /// 지금까지 받은 것 가운데 마지막 표.
    fn charges(&mut self) -> Charges {
        let charges = self.got().into_iter().rev().find_map(|m| match m {
            Outgoing::Charges(charges) => Some(charges),
            _ => None,
        });
        charges.expect("a table")
    }

    fn error(&mut self) -> Option<ErrorCode> {
        self.got().iter().rev().find_map(|m| match m {
            Outgoing::Error(ErrorMessage { code, .. }) => Some(*code),
            _ => None,
        })
    }

    fn is_closed(&mut self) -> bool {
        self.got();
        matches!(
            self.queue.try_recv(),
            Err(tokio::sync::mpsc::error::TryRecvError::Disconnected)
        )
    }
}

struct Hello<'a> {
    id: u64,
    name: &'a str,
    faction: &'a str,
    token: &'a str,
    beside: bool,
}

fn hello(room: &mut Room, hello: &Hello) -> Client {
    let (outbox, queue) = outbox::channel(10_000);
    let client = ClientId(hello.id);
    room.handle(Event::Join {
        client,
        name: hello.name.into(),
        faction: hello.faction.into(),
        token: hello.token.into(),
        beside: hello.beside,
        scenario: None,
        versus: false,
        outbox,
        dropped: oneshot::channel().0,
    });
    room.settle();
    Client {
        id: client,
        queue,
        seq: 0,
        token: String::new(),
    }
}

/// 첫 나라에 묻지 않고 들어간다.
fn walk_in(room: &mut Room, id: u64, name: &str, token: &str) -> Client {
    let (faction, beside) = ("f1", false);
    hello(
        room,
        &Hello {
            id,
            name,
            faction,
            token,
            beside,
        },
    )
}

/// 첫 나라에 함께 앉기를 청한다.
fn ask(room: &mut Room, id: u64, name: &str) -> Client {
    let (faction, token, beside) = ("f1", "", true);
    hello(
        room,
        &Hello {
            id,
            name,
            faction,
            token,
            beside,
        },
    )
}

fn requests(got: &[Outgoing]) -> Vec<(u32, String)> {
    let last = got.iter().rev().find_map(|m| match m {
        Outgoing::JoinRequests(asking) => Some(asking),
        _ => None,
    });
    let asking = last.into_iter().flatten();
    asking.map(|a| (a.request, a.name.clone())).collect()
}

fn answer(room: &mut Room, by: &Client, request: u32, accept: bool) {
    let client = by.id;
    room.handle(Event::AnswerJoin {
        client,
        request,
        accept,
    });
    room.settle();
}

/// 청하고 `by`가 받는다.
fn let_in(room: &mut Room, by: &mut Client, id: u64, name: &str) -> Client {
    let asked = ask(room, id, name);
    let (request, _) = requests(&by.got()).pop().unwrap();
    answer(room, by, request, true);
    asked
}

/// `by`가 친구 `count`명을 더 받는다. 맡은 것은 없다. 이름은 늘 같아서, 떠났던 사람이면 제자리에 앉는다.
fn fill(room: &mut Room, by: &mut Client, count: u64) -> Vec<Client> {
    let ids = 0..count;
    ids.map(|i| let_in(room, by, 100 + i, &format!("x{i}")))
        .collect()
}

/// 둘 말고 이만큼이 더 앉으면 나라가 찬다.
const REST: u64 = 3;

fn order(room: &mut Room, by: &mut Client, order: Order) -> Result<(), RejectReason> {
    by.seq += 1;
    room.handle(Event::Command {
        client: by.id,
        seq: by.seq,
        order: Some(order),
    });
    let found = by.got().into_iter().rev().find_map(|m| match m {
        Outgoing::CommandResult { seq, result, .. } if seq == by.seq => Some(result),
        _ => None,
    });
    found.expect("an answer")
}

fn corps(ids: &[CorpsRef]) -> Handed {
    Handed {
        corps: ids.iter().map(|c| (c.id, c.founded)).collect(),
        ..Handed::default()
    }
}

fn hand(room: &mut Room, by: &Client, what: &Handed, to: u8) {
    room.handle(Event::HandOver {
        client: by.id,
        what: what.clone(),
        to: seat(to),
    });
    room.settle();
}

fn tick(room: &mut Room) {
    room.tick().unwrap();
    room.settle();
}

fn press(room: &mut Room, event: Event) {
    room.handle(event);
    room.settle();
}

/// 대기실에 둘이 앉았다. 모두 첫 사람의 것이다.
fn lobby(room: &mut Room) -> [Client; 2] {
    let mut first = walk_in(room, 1, "ann", "");
    let second = let_in(room, &mut first, 2, "ben");
    [first, second]
}

/// 둘이 앉아 흐르는 판. 둘째가 B를 맡았다.
fn playing(room: &mut Room) -> [Client; 2] {
    let [first, second] = lobby(room);
    press(room, Event::Start { client: first.id });
    hand(room, &first, &corps(&[old(B)]), 2);
    [first, second]
}

fn slot(room: &Room) -> FactionSlot {
    room.info().borrow().factions[0].clone()
}

/// 군단마다, 군단에 들지 않은 사단마다 맡은 사람과 생산을 맡은 사람.
type Holders = (Vec<(ArmyId, u8)>, Vec<(DivisionId, u8)>, u8);

fn holders(charges: &Charges) -> Holders {
    let corps = charges.corps.iter().map(|(c, seat)| (c.id, seat.get()));
    let divisions = charges.divisions.iter().map(|(id, seat)| (*id, seat.get()));
    (corps.collect(), divisions.collect(), charges.works.get())
}

fn names(charges: &Charges) -> Vec<(u8, &str, bool)> {
    let seats = charges.seats.iter();
    seats
        .map(|s| (s.seat.get(), &s.name[..], s.present))
        .collect()
}

// ---- 함께 앉기 ----

/// 누가 앉아 있으면 청해야 하고, 받아 줄 때까지 아무것도 듣지 못한다. 받으면 표와 친구의 계획이 첫 스냅샷보다 먼저 온다.
#[test]
fn who_asks_hears_nothing_until_they_are_let_in() {
    let mut room = open(None);
    let mut first = walk_in(&mut room, 1, "ann", "");
    let plans = Kept {
        serial: 7,
        plans: [1, 2, 3].into(),
    };
    press(&mut room, keep(&first, &plans));
    assert_eq!(
        walk_in(&mut room, 9, "ben", "").error(),
        Some(ErrorCode::FactionTaken)
    );

    let mut second = ask(&mut room, 2, "ben");
    press(
        &mut room,
        Event::SetReading {
            client: first.id,
            reading: true,
        },
    );
    assert_eq!(second.got(), []);
    assert_eq!(requests(&first.got()), [(1, "ben".into())]);
    assert_eq!(room.info().borrow().factions[0].partners, [""; 0]);

    answer(&mut room, &first, 1, true);
    let got = second.got();
    let [
        Outgoing::Welcome {
            place: at,
            kept_plans: None,
            ..
        },
        Outgoing::Charges(charges),
        Outgoing::PartnerPlans {
            seat: from,
            plans: given,
        },
        Outgoing::Snapshot { view, .. },
        Outgoing::Status(status),
    ] = &got[..]
    else {
        panic!("{got:?}")
    };
    assert_eq!((*at, *from, given), (place(2), seat(1), &plans.plans));
    assert_eq!(names(charges), [(1, "ann", true), (2, "ben", true)]);
    let all = (vec![(A, 1), (B, 1)], vec![(LOOSE, 1)], 1);
    assert_eq!(holders(charges), all);
    assert_eq!(*view, View::build(&world(), room.state(), us()));
    assert_eq!(status.host, Some(place(1)));
    assert_eq!(
        status.players.iter().map(|p| p.place).collect::<Vec<_>>(),
        [place(1), place(2)]
    );
    let got = first.got();
    assert_eq!(requests(&got), []);
    assert!(got.contains(&Outgoing::Charges(charges.clone())));
}

fn keep(by: &Client, kept: &Kept) -> Event {
    Event::Keep {
        client: by.id,
        kept: kept.clone(),
        slot: None,
    }
}

/// 거절하면 까닭을 듣고 끊긴다. 자리도 기다리는 청의 수도 정해져 있다.
#[test]
fn a_request_may_be_turned_down_and_only_so_many_wait() {
    let mut room = open(None);
    let mut first = walk_in(&mut room, 1, "ann", "");
    let _rest = fill(&mut room, &mut first, REST);
    let mut asked: Vec<_> = (2..=5).map(|id| ask(&mut room, id, "x")).collect();
    assert_eq!(
        ask(&mut room, 6, "x").error(),
        Some(ErrorCode::FactionTaken)
    );
    answer(&mut room, &first, 5, false);
    assert_eq!(asked[1].error(), Some(ErrorCode::JoinRefused));
    assert!(asked[1].is_closed());
    // 기다리다 떠난 사람의 청은 없어진다.
    press(
        &mut room,
        Event::Leave {
            client: ClientId(4),
        },
    );
    let numbers: Vec<_> = requests(&first.got()).iter().map(|r| r.0).collect();
    assert_eq!(numbers, [4, 7]);
    answer(&mut room, &first, 4, true);
    answer(&mut room, &first, 7, true);
    assert_eq!(
        asked[3].error(),
        Some(ErrorCode::FactionTaken),
        "자리는 다섯이다"
    );
    assert_eq!(
        ask(&mut room, 7, "y").error(),
        Some(ErrorCode::FactionTaken)
    );
}

/// 답은 나눠 주는 사람만 한다. 상대 나라의 사람도, 함께 앉은 친구도 아니다.
#[test]
fn only_who_deals_out_answers() {
    let mut room = open(None);
    let [mut first, mut second] = lobby(&mut room);
    let (id, name, faction, token) = (3, "foe", "f2", "");
    let foe = hello(
        &mut room,
        &Hello {
            id,
            name,
            faction,
            token,
            beside: false,
        },
    );
    press(&mut room, Event::Leave { client: second.id });
    let back = ask(&mut room, 4, "ben");
    answer(&mut room, &foe, 2, true);
    assert_eq!(requests(&first.got()), [(2, "ben".into())]);
    drop(back);
    // 첫 사람이 없는 동안에는 남은 사람이 답한다.
    let mut room = open(None);
    [first, second] = lobby(&mut room);
    let _rest = fill(&mut room, &mut first, REST);
    let late = ask(&mut room, 5, "ann");
    drop(late);
    press(&mut room, Event::Leave { client: first.id });
    second.got();
    let mut again = ask(&mut room, 6, "ann");
    assert_eq!(requests(&second.got()).len(), 1);
    answer(&mut room, &second, 5, true);
    assert!(matches!(&again.got()[0], Outgoing::Welcome { place: at, .. } if *at == place(1)));
}

/// 흐르는 판에도 늦게 온 친구가 앉는다. 판은 멈추지 않고, 받을 때까지 아무것도 듣지 못하며, 맡은 것이 없이 시작한다.
#[test]
fn a_friend_who_comes_late_joins_a_running_match() {
    let dir = match_dir();
    let mut room = open(Some(dir.path().into()));
    let mut first = walk_in(&mut room, 1, "ann", "");
    press(&mut room, Event::Start { client: first.id });
    for _ in 0..3 {
        tick(&mut room);
    }
    assert!(slot(&room).shares);
    let mut late = ask(&mut room, 2, "ben");
    tick(&mut room);
    assert_eq!(late.got(), []);
    let got = first.got();
    assert_eq!(requests(&got), [(1, "ben".into())]);
    assert!(!got.iter().any(|m| matches!(m, Outgoing::Charges(_))));

    answer(&mut room, &first, 1, true);
    let reading = Event::SetReading {
        client: late.id,
        reading: true,
    };
    press(&mut room, reading);
    let got = late.got();
    assert!(
        matches!(&got[0], Outgoing::Welcome { place: at, kept_plans: None, .. } if *at == place(2))
    );
    let snapshot = got.iter().find_map(|m| match m {
        Outgoing::Snapshot { view, .. } => Some(view),
        _ => None,
    });
    assert_eq!(snapshot, Some(&View::build(&world(), room.state(), us())));
    let Some(Outgoing::Charges(charges)) = got.get(1) else {
        panic!("{got:?}")
    };
    let all = (vec![(A, 1), (B, 1)], vec![(LOOSE, 1)], 1);
    assert_eq!(holders(charges), all, "맡은 것이 없이 앉는다");
    assert!(room.is_running(), "따라 하기를 읽어도 멈추지 않는다");
    assert!(slot(&room).shares);
    hand(&mut room, &first, &corps(&[old(B)]), 2);
    let charges = late.charges();
    assert_eq!(holders(&charges), (vec![(A, 1), (B, 2)], all.1, 1));
    for _ in 0..3 {
        tick(&mut room);
    }

    // 그때부터는 다른 사람과 같다. 끊기면 멈추고, 서버가 죽었다 살아나도 제자리다.
    press(&mut room, Event::Leave { client: late.id });
    press_all_lost(&mut room);
    assert!(!room.is_running());
    drop(room);
    let mut room = open(Some(dir.path().into()));
    let mut late = walk_in(&mut room, 1, "ben", "");
    let charges = late.charges();
    assert_eq!(names(&charges), [(1, "ann", false), (2, "ben", true)]);
    assert_eq!(holders(&charges).0, [(A, 1), (B, 2)]);
}

/// 막 나간 사람을 더 기다리지 않는다.
fn press_all_lost(room: &mut Room) {
    for place in room.awaited() {
        room.stop_awaiting(place);
    }
    room.settle();
}

/// 대기실에서 기다리던 청은 시작해도 남는다.
#[test]
fn a_request_outlives_the_start() {
    let mut room = open(None);
    let mut first = walk_in(&mut room, 1, "ann", "");
    let mut late = ask(&mut room, 2, "ben");
    press(&mut room, Event::Start { client: first.id });
    assert_eq!(requests(&first.got()), [(1, "ben".into())]);
    answer(&mut room, &first, 1, true);
    assert_eq!(late.charges().acting_commander, seat(1));
}

/// 흐르는 판에서 비운 자리에는 그 사람의 것이 남아 있다. 맡은 것이 없을 때에만 남에게 주고, 막 끊긴 사람은 기다린다. 서버를
/// 껐다 켠 뒤에도 같다.
#[test]
fn a_seat_left_in_a_running_match_is_kept_for_who_left_it() {
    for (how, hands) in [
        ("leave", false),
        ("leave", true),
        ("quit", false),
        ("quit", true),
        ("restart", false),
        ("restart", true),
    ] {
        let what = format!("{how}, hands over {hands}");
        let dir = match_dir();
        let mut room = open(Some(dir.path().into()));
        let [mut first, second] = playing(&mut room);
        let _rest = fill(&mut room, &mut first, REST);
        let (client, plans) = (second.id, [7].into());
        press(&mut room, keep(&second, &Kept { serial: 1, plans }));
        match how {
            "leave" => press(&mut room, Event::Leave { client }),
            "quit" => press(&mut room, Event::Quit { client }),
            _ => {}
        }
        if hands {
            hand(&mut room, &first, &corps(&[old(B)]), 1);
        }
        if how == "restart" {
            let all = corps(&[old(B)]);
            if hands {
                hand(&mut room, &second, &all, 1);
            }
            tick(&mut room);
            room.shutdown().unwrap();
            drop(room);
            room = open(Some(dir.path().into()));
            first = walk_in(&mut room, 1, "ann", "");
            fill(&mut room, &mut first, REST);
        } else {
            let at_once = how == "quit" && hands;
            assert_eq!(slot(&room).shares, at_once, "{what}: 3초 안");
            press_all_lost(&mut room);
        }
        assert_eq!(slot(&room).shares, hands, "{what}");
        if !hands {
            let late = ask(&mut room, 3, "eve").error();
            assert_eq!(late, Some(ErrorCode::FactionTaken), "{what}");
            let mut back = let_in(&mut room, &mut first, 4, "ben");
            assert_eq!(holders(&back.charges()).0, [(A, 1), (B, 2)], "{what}");
            continue;
        }
        let mut late = let_in(&mut room, &mut first, 3, "eve");
        let got = late.got();
        assert!(matches!(
            &got[0],
            Outgoing::Welcome {
                kept_plans: None,
                ..
            }
        ));
        let others = |m: &Outgoing| matches!(m, Outgoing::HandedOver { .. });
        assert!(!got.iter().any(others), "앞 사람이 겪은 일이다: {got:?}");
        let blank =
            |m: &Outgoing| matches!(m, Outgoing::PartnerPlans { plans, .. } if plans.is_empty());
        assert!(first.got().iter().any(blank), "앞 사람의 계획은 잊는다");
        let back = ask(&mut room, 5, "ben").error();
        assert_eq!(back, Some(ErrorCode::FactionTaken));
    }
}

/// 넘겨받은 것 없이 끊긴 사람은, 남이 그 자리에 앉기 전이면 제자리로 돌아온다. 남이 앉았다 나간 뒤에는 새로 온 사람처럼 청한다.
#[test]
fn who_lost_a_seat_to_another_asks_again() {
    let mut room = open(None);
    let mut first = walk_in(&mut room, 1, "ann", "");
    press(&mut room, Event::Start { client: first.id });
    let _rest = fill(&mut room, &mut first, REST);
    let mut ben = let_in(&mut room, &mut first, 2, "ben");
    ben.got();
    press(&mut room, Event::Leave { client: ben.id });
    press_all_lost(&mut room);
    let eve = let_in(&mut room, &mut first, 3, "eve");
    let back = walk_in(&mut room, 4, "ben", &ben.token).error();
    assert_eq!(back, Some(ErrorCode::FactionTaken));
    press(&mut room, Event::Quit { client: eve.id });
    let mut back = let_in(&mut room, &mut first, 5, "ben");
    assert_eq!(names(&back.charges())[4], (5, "ben", true));
}

/// 막 끊긴 총사령관이 3초 안에 다른 나라에 앉으면, 앞 나라에 남은 사람이 그 일을 바로 맡고 그렇게 듣는다.
#[test]
fn who_is_back_in_another_nation_is_not_waited_for_in_the_first() {
    let mut room = open(None);
    let [first, mut second] = lobby(&mut room);
    let asks = |id, name, beside| Hello {
        id,
        name,
        faction: "f2",
        token: "",
        beside,
    };
    let mut foe = hello(&mut room, &asks(3, "foe", false));
    press(&mut room, Event::Start { client: first.id });
    press(&mut room, Event::Leave { client: first.id });
    assert_eq!(second.charges().acting_commander, seat(1));
    let _moved = hello(&mut room, &asks(4, "ann", true));
    let (request, _) = requests(&foe.got()).pop().unwrap();
    answer(&mut room, &foe, request, true);
    let charges = second.charges();
    assert_eq!(
        (charges.acting_commander, charges.acting_personnel),
        (seat(2), seat(2))
    );
}

/// 총사령관이 모두 넘기고 나간 자리에 앉은 사람은, 맡은 것도 나라의 일도 받지 않는다.
#[test]
fn who_gets_the_seat_of_a_commander_who_quit_is_not_the_commander() {
    let mut room = open(None);
    let [first, mut second] = playing(&mut room);
    let all = Handed {
        divisions: [LOOSE].into(),
        works: true,
        ..corps(&[old(A)])
    };
    hand(&mut room, &first, &all, 2);
    press(&mut room, Event::Quit { client: first.id });
    press_all_lost(&mut room);
    let mut late = let_in(&mut room, &mut second, 3, "eve");
    let charges = late.charges();
    assert_eq!(names(&charges), [(1, "eve", true), (2, "ben", true)]);
    assert_eq!(
        (charges.commander, charges.acting_personnel),
        (seat(2), seat(2))
    );
    assert_eq!(holders(&charges).0, [(A, 2), (B, 2)]);
}

/// 대기실에서 첫 사람이 스스로 나가 비운 자리는 누구의 것도 아니다. 시작한 뒤에도 준다.
#[test]
fn a_seat_nobody_has_is_given_in_a_running_match() {
    let mut room = open(None);
    let [first, mut second] = lobby(&mut room);
    press(&mut room, Event::Quit { client: first.id });
    press(&mut room, Event::Start { client: second.id });
    assert!(slot(&room).shares);
    let mut late = let_in(&mut room, &mut second, 3, "eve");
    assert_eq!(names(&late.charges()), [(1, "eve", true), (2, "ben", true)]);
}

/// 컴퓨터가 맡은 나라에는 청할 수 없다.
#[test]
fn a_nation_the_computer_leads_takes_nobody() {
    let mut room = open(None);
    let first = walk_in(&mut room, 1, "ann", "");
    let client = first.id;
    press(&mut room, Event::SetOpponents { client, fill: true });
    press(&mut room, Event::Start { client });
    let asks = Hello {
        id: 2,
        name: "ben",
        faction: "f2",
        token: "",
        beside: true,
    };
    let late = hello(&mut room, &asks).error();
    assert_eq!(late, Some(ErrorCode::FactionTaken));
    let led = room.info().borrow().factions[1].clone();
    assert_eq!((led.opponent, led.shares), (true, false));
}

/// 청에 답할 사람이 끊긴 사이에 판이 시작되어 그 나라를 컴퓨터가 맡으면, 기다리던 사람을 바로 돌려보낸다.
#[test]
fn who_waits_for_a_nation_the_computer_takes_is_sent_back_at_once() {
    let mut room = open(None);
    let host = walk_in(&mut room, 1, "ann", "");
    let asks = |id, name, beside| Hello {
        id,
        name,
        faction: "f2",
        token: "",
        beside,
    };
    let other = hello(&mut room, &asks(2, "ben", false));
    let mut waits = hello(&mut room, &asks(3, "eve", true));
    press(&mut room, Event::Leave { client: other.id });
    assert_eq!(waits.error(), None);
    let client = host.id;
    press(&mut room, Event::SetOpponents { client, fill: true });
    press(&mut room, Event::Start { client });
    assert!(room.info().borrow().factions[1].opponent);
    assert_eq!(waits.error(), Some(ErrorCode::FactionTaken));
}

/// "누군가 기다린다"는 말은 그 사람이 청하면 그친다. 청한 것은 그 나라 사람만 안다.
#[test]
fn who_asks_no_longer_waits_for_a_new_match() {
    let mut room = open(None);
    let mut first = walk_in(&mut room, 1, "ann", "");
    let client = first.id;
    press(&mut room, Event::SetOpponents { client, fill: true });
    press(&mut room, Event::Start { client });
    room.set_newcomer(true);
    room.settle();
    let waits = |got: Vec<Outgoing>| {
        let last = got.into_iter().rev().find_map(|m| match m {
            Outgoing::Status(status) => Some(status.newcomer),
            _ => None,
        });
        last.unwrap()
    };
    assert!(waits(first.got()));
    ask(&mut room, 2, "ben");
    assert!(!waits(first.got()));
}

/// 진 나라와 끝난 판에는 새로 앉지 못하고, 기다리던 사람은 돌려보낸다.
#[test]
fn a_beaten_nation_and_a_finished_match_take_nobody_new() {
    let mut room = open_world(world_of(3), None); // 하나가 져도 판은 이어진다
    let mut first = walk_in(&mut room, 1, "ann", "");
    press(&mut room, Event::Start { client: first.id });
    let mut late = ask(&mut room, 2, "ben");
    assert_eq!(order(&mut room, &mut first, Order::Surrender), Ok(()));
    assert_eq!(late.got(), []);
    tick(&mut room);
    assert_eq!(room.info().borrow().phase, Phase::Running);
    assert_eq!(late.error(), Some(ErrorCode::FactionTaken));
    assert!(!slot(&room).shares);
    let late = ask(&mut room, 3, "ben").error();
    assert_eq!(late, Some(ErrorCode::FactionTaken));

    // 이긴 나라도 끝난 판에서는 그렇다. 새 판이 열리면 다시 청할 수 있다.
    let mut room = open(None);
    let first = walk_in(&mut room, 1, "ann", "");
    let mut foe = hello(
        &mut room,
        &Hello {
            id: 2,
            name: "foe",
            faction: "f2",
            token: "",
            beside: false,
        },
    );
    press(&mut room, Event::Start { client: first.id });
    let mut late = ask(&mut room, 3, "ben");
    assert_eq!(order(&mut room, &mut foe, Order::Surrender), Ok(()));
    tick(&mut room);
    assert_eq!(room.info().borrow().phase, Phase::Ended);
    assert_eq!(late.error(), Some(ErrorCode::FactionTaken));
    assert!(!slot(&room).shares);
    press(&mut room, Event::Rematch { client: first.id });
    room.rematch().unwrap();
    room.settle();
    assert!(slot(&room).shares);
}

/// 거절당했어도 그 뒤에 앉은 사람은, 나갔다 오면 바로 다시 청할 수 있다.
#[test]
fn who_was_let_in_after_all_is_not_held_to_an_old_refusal() {
    let mut room = open(None);
    let [mut first, mut second] = playing(&mut room);
    second.got();
    press(&mut room, Event::Leave { client: second.id });
    ask(&mut room, 3, "ben");
    answer(&mut room, &first, 2, false);
    // 청하는 것과 따로, 토큰으로는 바로 돌아온다.
    let second = walk_in(&mut room, 4, "ben", &second.token);
    press(&mut room, Event::Quit { client: second.id });
    first.got();
    ask(&mut room, 5, "ben");
    assert_eq!(requests(&first.got()), [(3, "ben".into())]);
}

/// 흐르는 판에서 거절당한 사람은 루프가 됐다고 할 때까지 그 이름으로 다시 청하지 못한다. 다른 이름과 대기실은 그대로다.
#[test]
fn who_was_turned_down_waits_before_asking_again() {
    let mut room = open(None);
    let mut first = walk_in(&mut room, 1, "ann", "");
    ask(&mut room, 2, "ben");
    answer(&mut room, &first, 1, false);
    first.got();
    ask(&mut room, 3, "ben");
    assert_eq!(requests(&first.got()), [(2, "ben".into())]);
    answer(&mut room, &first, 2, false);
    press(&mut room, Event::Start { client: first.id });
    ask(&mut room, 7, "ben");
    assert_eq!(requests(&first.got()), [(3, "ben".into())], "대기실의 거절");
    answer(&mut room, &first, 3, false);
    first.got();

    let again = ask(&mut room, 4, "ben").error();
    assert_eq!(again, Some(ErrorCode::JoinRefused));
    assert_eq!(requests(&first.got()), []);
    ask(&mut room, 5, "eve");
    assert_eq!(requests(&first.got()), [(4, "eve".into())]);
    for request in room.declined() {
        room.forgive(request);
    }
    ask(&mut room, 6, "ben");
    assert_eq!(requests(&first.got()).len(), 2);
    // 새 판에서는 앞 판의 거절을 잊는다.
    answer(&mut room, &first, 5, false);
    press(&mut room, Event::Rematch { client: first.id });
    room.rematch().unwrap();
    assert!(room.declined().is_empty());
}

/// 첫 화면이 아는 것: 함께 앉은 사람의 이름과 비운 사람의 이름, 청할 수 있는가.
#[test]
fn the_summary_tells_who_shares_a_nation() {
    let mut room = open(None);
    assert!(!slot(&room).shares, "아무도 없으면 바로 앉는다");
    let first = walk_in(&mut room, 1, "ann", "");
    assert!(slot(&room).shares);
    drop(first);
    let mut room = open(None);
    let [mut first, second] = lobby(&mut room);
    let rest = fill(&mut room, &mut first, REST);
    let now = slot(&room);
    let all = ["ben", "x0", "x1", "x2"].map(String::from).to_vec();
    assert_eq!(
        (now.player, now.partners, now.shares),
        (Some("ann".into()), all, false)
    );
    for friend in rest {
        press(&mut room, Event::Quit { client: friend.id });
    }
    press(&mut room, Event::Leave { client: second.id });
    let now = slot(&room);
    assert_eq!(
        (now.partners.len(), now.missing, now.shares),
        (0, vec!["ben".into()], true)
    );
    press(&mut room, Event::Start { client: first.id });
    // 대기실에서 끊긴 채 시작해 맡은 것이 없다. 새로 오는 사람도 앉을 수 있다.
    assert!(slot(&room).shares);
    // 둘 다 끊기면 누구나 앉을 수 있지만, 누구의 자리인지는 모두 말한다.
    press(&mut room, Event::Leave { client: first.id });
    let now = slot(&room);
    assert_eq!(
        (now.away, now.missing, now.shares),
        (Some("ann".into()), vec!["ben".into()], false),
        "아무도 없으면 바로 앉는다"
    );

    // 스스로 나간 사람은 잃어버린 사람이 아니다.
    let mut room = open(None);
    let [first, second] = lobby(&mut room);
    press(&mut room, Event::Start { client: first.id });
    press(&mut room, Event::Quit { client: first.id });
    press(&mut room, Event::Leave { client: second.id });
    let now = slot(&room);
    assert_eq!((now.away, now.missing), (Some("ben".into()), vec![]));
}

// ---- 맡은 것과 거절 ----

/// 맡지 않은 것에는 까닭을 달아 거절한다. 없는 것과 상대의 것에는 지금까지의 까닭이 나간다.
#[test]
fn orders_for_what_another_has_are_refused() {
    let mut room = open(None);
    let [mut first, mut second] = playing(&mut room);
    let halt = |division| Order::Halt { division };
    let alone = |id| Order::Assign {
        divisions: vec![id],
        to: Membership::Independent,
    };
    let build = Order::Build {
        facility: Build::Hub,
        provinces: vec![ProvinceId(0)],
        level: 1,
        by: None,
    };
    let raise = Order::Raise {
        at: ProvinceId(0),
        unit_type: UnitTypeId(0),
        army: None,
        count: 1,
        by: None,
    };
    let send = Order::CancelSends {
        sends: vec![sim::SendId(1)],
    };
    let refused = Err(RejectReason::NotYourCharge);
    for not_mine in [
        halt(IN_A[0]),
        halt(LOOSE),
        alone(IN_A[1]),
        Order::DissolveCorps { army: old(A) },
        Order::SetCommander {
            army: old(A),
            commander: None,
        },
        build.clone(),
        raise,
        send,
        Order::Surrender,
    ] {
        assert_eq!(
            order(&mut room, &mut second, not_mine.clone()),
            refused,
            "{not_mine:?}"
        );
    }
    assert_eq!(order(&mut room, &mut first, halt(IN_B)), refused);
    assert_ne!(order(&mut room, &mut first, build), refused);
    assert_eq!(order(&mut room, &mut second, halt(IN_B)), Ok(()));
    let whose = Err(RejectReason::NotYourDivision);
    assert_eq!(order(&mut room, &mut second, halt(ENEMY)), whose);
    assert_eq!(order(&mut room, &mut second, halt(DivisionId(99))), whose);
    let theirs = Order::DissolveCorps { army: old(THEIRS) };
    assert_eq!(
        order(&mut room, &mut second, theirs),
        Err(RejectReason::NotYourArmy)
    );
    // 같은 번호라도 그때의 군단이 아니면 그 군단을 맡은 사람의 일이 아니다.
    let before = Order::DissolveCorps { army: A.since(3) };
    assert_ne!(order(&mut room, &mut second, before), refused);
}

/// 새 군단은 만든 사람의 것이고, 그것이 보이는 델타보다 먼저 알린다. 상대에게는 가지 않는다.
#[test]
fn what_a_tick_makes_is_told_before_it_is_seen() {
    let mut room = open(None);
    let [mut first, mut second] = playing(&mut room);
    let (id, name, faction, token) = (3, "foe", "f2", "");
    let mut foe = hello(
        &mut room,
        &Hello {
            id,
            name,
            faction,
            token,
            beside: false,
        },
    );
    let new = Order::Assign {
        divisions: vec![IN_B],
        to: Membership::New,
    };
    assert_eq!(order(&mut room, &mut second, new), Ok(()));
    first.got();
    second.got();
    tick(&mut room);
    for client in [&mut first, &mut second] {
        let got = client.got();
        let at = |f: fn(&Outgoing) -> bool| got.iter().position(f);
        let table = at(|m| matches!(m, Outgoing::Charges(_))).unwrap();
        assert!(table < at(|m| matches!(m, Outgoing::Delta(_))).unwrap());
        let Outgoing::Charges(charges) = &got[table] else {
            unreachable!()
        };
        assert_eq!(charges.tick, 1);
        assert!(charges.pending_commands.is_empty());
        let corps = &charges.corps;
        let made = corps.iter().find(|(c, _)| c.founded > 0).unwrap();
        assert_eq!(made.1, seat(2));
    }
    tick(&mut room);
    let quiet = |m: &Outgoing| !matches!(m, Outgoing::Charges(_));
    assert!(first.got().iter().all(quiet), "그대로면 보내지 않는다");
    assert!(foe.got().iter().all(|m| !matches!(
        m,
        Outgoing::Charges(_)
            | Outgoing::PartnerPlans { .. }
            | Outgoing::JoinRequests(_)
            | Outgoing::HandedOver { .. }
    )));
}

/// 한 사람이 제 몫을 다 쌓아도 친구의 명령은 들어간다.
#[test]
fn orders_are_counted_for_each_person() {
    let mut room = open(None);
    let [mut first, mut second] = playing(&mut room);
    let rest = |id| Order::Assign {
        divisions: vec![id],
        to: Membership::Independent,
    };
    for _ in 0..256 {
        assert_eq!(order(&mut room, &mut first, rest(LOOSE)), Ok(()));
    }
    let full = Err(RejectReason::QueueFull);
    assert_eq!(order(&mut room, &mut first, rest(LOOSE)), full);
    assert_eq!(order(&mut room, &mut second, rest(IN_B)), Ok(()));
}

// ---- 넘기기 ----

/// 제 것은 누구나 넘기고, 남의 것은 나눠 주는 사람만 옮긴다. 표가 먼저 가고 누가 한 일인지가 이어진다.
#[test]
fn what_one_has_can_be_given_and_only_the_dealer_takes() {
    let mut room = open(None);
    let [mut first, mut second] = playing(&mut room);
    let got = second.got();
    let [
        ..,
        Outgoing::Charges(charges),
        Outgoing::HandedOver { news, .. },
    ] = &got[..]
    else {
        panic!("{got:?}")
    };
    assert_eq!(holders(charges).0, [(A, 1), (B, 2)]);
    let (one, two) = (seat(1), seat(2));
    let given = HandedOver {
        by: one,
        from: one,
        to: two,
        what: corps(&[old(B)]),
        away: false,
    };
    assert_eq!(*news, given);
    first.got();

    // 둘째는 첫 사람의 것을 가져오지 못한다. 섞어 적으면 제 것도 넘어가지 않는다.
    hand(&mut room, &second, &corps(&[old(A)]), 2);
    assert_eq!(second.error(), Some(ErrorCode::NotYourCharge));
    hand(&mut room, &second, &corps(&[old(A), old(B)]), 1);
    assert_eq!(second.error(), Some(ErrorCode::NotYourCharge));
    assert_eq!(first.got(), []);

    let works = Handed {
        divisions: BTreeSet::from([LOOSE]),
        works: true,
        ..corps(&[old(A)])
    };
    hand(&mut room, &first, &works, 2);
    let all = (vec![(A, 2), (B, 2)], vec![(LOOSE, 2)], 2);
    assert_eq!(holders(&second.charges()), all);
    first.got();
    // 첫 사람은 거둘 수 있다.
    hand(&mut room, &first, &corps(&[old(B)]), 1);
    let taken = HandedOver {
        by: one,
        from: two,
        to: one,
        what: corps(&[old(B)]),
        away: false,
    };
    let told = |m: &Outgoing| matches!(m, Outgoing::HandedOver { news, .. } if *news == taken);
    assert!(second.got().iter().any(told));
    // 없는 자리와 이미 그 사람의 것은 아무 일도 아니다.
    first.got();
    hand(&mut room, &first, &corps(&[old(B)]), 3);
    hand(&mut room, &first, &corps(&[old(B)]), 1);
    assert_eq!(first.got(), []);
}

/// 접수한 명령은 그 뒤에 맡은 사람이 바뀌어도 적용하고, 받은 사람은 표에서 그것을 안다. 그 사단의 새 명령은 누가 냈든 앞의
/// 것을 대신한다.
#[test]
fn an_order_given_before_a_hand_over_stands_until_the_new_holder_says_otherwise() {
    let mut room = open(None);
    let [mut first, mut second] = playing(&mut room);
    let march = |to| Order::March {
        division: IN_A[0],
        path: vec![ProvinceId(to)],
        afresh: false,
    };
    assert_eq!(order(&mut room, &mut first, march(0)), Ok(()));
    hand(&mut room, &first, &corps(&[old(A)]), 2);
    assert_eq!(second.charges().pending_commands, [march(0)]);
    assert_eq!(
        order(&mut room, &mut first, march(2)),
        Err(RejectReason::NotYourCharge)
    );
    assert_eq!(order(&mut room, &mut second, march(2)), Ok(()));
    tick(&mut room);
    let division = room.state().division(IN_A[0]).unwrap();
    assert_eq!(division.path, [ProvinceId(2)]);
}

/// 맡긴 계획은 같은 나라의 다른 사람에게만 그대로 간다.
#[test]
fn plans_go_to_the_partner_as_they_are() {
    let mut room = open(None);
    let (id, name, faction, token) = (3, "foe", "f2", "");
    let mut foe = hello(
        &mut room,
        &Hello {
            id,
            name,
            faction,
            token,
            beside: false,
        },
    );
    let [mut first, mut second] = playing(&mut room);
    first.got();
    second.got();
    foe.got();
    let kept = Kept {
        serial: 1,
        plans: [9, 9].into(),
    };
    press(&mut room, keep(&second, &kept));
    let plans = Outgoing::PartnerPlans {
        seat: seat(2),
        plans: kept.plans,
    };
    assert_eq!(first.got(), [plans]);
    assert_eq!(second.got(), []);
    assert_eq!(foe.got(), []);
}

// ---- 끊김 ----

/// 새로고침한 사람은 청하지 않고 토큰으로 제자리에 앉는다. 총사령관의 일은 3초를 기다린 뒤에 남은 사람이 대신하고, 돌아오면
/// 되찾는다.
#[test]
fn a_token_brings_one_back_to_the_same_seat() {
    let mut room = open(None);
    let [mut first, mut second] = playing(&mut room);
    first.got();
    let mine = first.token.clone();
    second.got();
    press(&mut room, Event::Leave { client: first.id });
    assert_eq!(room.awaited(), [place(1)]);
    assert!(room.is_running());
    let charges = second.charges();
    assert_eq!(names(&charges), [(1, "ann", false), (2, "ben", true)]);
    assert_eq!(charges.acting_commander, seat(1), "곧 돌아올 사람이다");
    assert_eq!(
        order(&mut room, &mut second, Order::Surrender),
        Err(RejectReason::NotYourCharge)
    );

    room.stop_awaiting(place(1));
    room.settle();
    let charges = second.charges();
    assert_eq!(
        (charges.acting_commander, charges.acting_personnel),
        (seat(2), seat(2))
    );
    assert_eq!(charges.commander, seat(1));
    // 자리를 비운 사람에게는 넘기지 못한다.
    hand(&mut room, &second, &corps(&[old(B)]), 1);
    assert_eq!(second.got(), []);

    let mut wrong = walk_in(&mut room, 4, "ann", "0000");
    assert_eq!(wrong.error(), Some(ErrorCode::FactionTaken));
    let mut first = walk_in(&mut room, 5, "ann", &mine);
    let charges = first.charges();
    assert_eq!(charges.acting_commander, seat(1));
    assert_eq!(holders(&charges).0, [(A, 1), (B, 2)]);
    // 그 토큰은 이제 쓴 것이다: `Welcome`이 닿은 뒤에는 새 토큰만 듣는다.
    press(&mut room, Event::Welcomed { client: first.id });
    assert_eq!(
        walk_in(&mut room, 6, "ann", &mine).error(),
        Some(ErrorCode::FactionTaken)
    );
}

/// 한 사람이 끊기면 판이 멈추고, 남은 사람이 이어받아 재개한다. 돌아온 사람은 무엇을 잃었는지 듣는다.
#[test]
fn what_was_taken_while_one_was_away_is_told_on_return() {
    let mut room = open(None);
    let [mut first, mut second] = playing(&mut room);
    second.got();
    let theirs = second.token.clone();
    press(&mut room, Event::Leave { client: second.id });
    room.stop_awaiting(place(2));
    room.settle();
    let status = first.got().into_iter().rev().find_map(|m| match m {
        Outgoing::Status(status) => Some(status),
        _ => None,
    });
    assert!(matches!(status.unwrap().paused, Some(Pause::Lost(who)) if who.place == place(2)));
    hand(&mut room, &first, &corps(&[old(B)]), 1);
    press(
        &mut room,
        Event::SetPause {
            client: first.id,
            paused: false,
        },
    );
    tick(&mut room);

    let mut back = walk_in(&mut room, 7, "ben", &theirs);
    let got = back.got();
    let (one, two) = (seat(1), seat(2));
    let lost = HandedOver {
        by: one,
        from: two,
        to: one,
        what: corps(&[old(B)]),
        away: true,
    };
    let told = |m: &&Outgoing| matches!(m, Outgoing::HandedOver { .. });
    assert_eq!(
        got.iter().filter(told).collect::<Vec<_>>(),
        [&Outgoing::HandedOver {
            news: lost,
            number: 1
        }]
    );
    assert!(room.is_running());
    // 한 번만 듣는다.
    let again = back.token.clone();
    press(&mut room, Event::Leave { client: back.id });
    let mut back = walk_in(&mut room, 8, "ben", &again);
    assert!(!back.got().iter().any(|m| told(&m)));
}

/// 넘어갔다는 소식, 표에서 A와 B를 맡은 사람, 친구의 계획. 온 차례대로다.
#[derive(Debug, PartialEq, Eq)]
enum Heard {
    Handed(Vec<ArmyId>),
    Table(u8, u8),
    Plans(Vec<u8>),
    Snapshot,
}

fn heard(client: &mut Client) -> Vec<Heard> {
    let of = |message| match message {
        Outgoing::HandedOver { news, .. } => {
            Some(Heard::Handed(news.what.corps.iter().map(|c| c.0).collect()))
        }
        Outgoing::Charges(charges) => {
            let corps = holders(&charges).0;
            let whose = |army| corps.iter().find(|c| c.0 == army).map_or(0, |c| c.1);
            Some(Heard::Table(whose(A), whose(B)))
        }
        Outgoing::PartnerPlans { plans, .. } => Some(Heard::Plans(plans.to_vec())),
        Outgoing::Snapshot { .. } => Some(Heard::Snapshot),
        _ => None,
    };
    client.got().into_iter().filter_map(of).collect()
}

fn plan(serial: u32) -> Kept {
    let number = u8::try_from(serial).unwrap();
    Kept {
        serial,
        plans: [number].into(),
    }
}

/// 끊겼다가 제 토큰으로 돌아온다.
fn return_as(room: &mut Room, client: &Client, id: u64, name: &str) -> Client {
    let token = client.token.clone();
    press(room, Event::Leave { client: client.id });
    walk_in(room, id, name, &token)
}

/// 넘겨받은 것은 그것을 읽고 난 계획을 맡길 때까지, 돌아올 때마다 넘어오기 전의 표에서 시작해 하나씩 다시 들려준다(이슈 #352).
/// 읽기 전에 보낸 계획이 엇갈려 닿은 것으로는 읽었다고 치지 않는다.
#[test]
fn what_was_handed_over_is_told_again_until_it_is_in_the_plans() {
    use Heard::{Handed, Plans, Snapshot, Table};
    let mut room = open(None);
    let [first, mut second] = playing(&mut room); // B가 넘어갔다
    press(&mut room, keep(&first, &plan(1)));
    hand(&mut room, &first, &corps(&[old(A)]), 2);
    press(&mut room, keep(&first, &plan(2)));
    second.got();
    press(&mut room, keep(&second, &plan(1)));

    let mut second = return_as(&mut room, &second, 7, "ben");
    let all = [
        Table(1, 1),
        Plans(vec![2]),
        Snapshot,
        Plans(vec![]),
        Table(1, 2),
        Handed(vec![B]),
        Plans(vec![1]),
        Table(2, 2),
        Handed(vec![A]),
        Plans(vec![2]),
    ];
    let now = heard(&mut second);
    // B의 소식 뒤에 지금의 계획도 간다.
    assert_eq!(now[..6], all[..6]);
    assert_eq!(now[now.len() - 4..], all[6..]);

    // 첫째 것만 읽고 맡겼다.
    let (client, number) = (second.id, 1);
    press(&mut room, keep(&second, &plan(2)));
    press(&mut room, Event::ReadHandedOver { client, number });
    let mut second = return_as(&mut room, &second, 8, "ben");
    let again = heard(&mut second);
    assert_eq!(again[..3], [Table(1, 2), Plans(vec![2]), Snapshot]);
    assert_eq!(again[3..], all[6..]);

    let client = second.id;
    press(&mut room, keep(&second, &plan(3)));
    press(&mut room, Event::ReadHandedOver { client, number });
    let mut second = return_as(&mut room, &second, 9, "ben");
    let none = [Table(2, 2), Plans(vec![2]), Snapshot];
    assert_eq!(heard(&mut second), none);
}

/// 넘어간 표는 그 앞에 맡긴 넘긴 사람의 계획보다 먼저 가지 않는다. 받는 쪽은 그 계획에서 작전을 옮겨 온다.
#[test]
fn the_table_does_not_overtake_the_plans_it_is_about() {
    let mut room = open(None);
    let [first, mut second] = playing(&mut room);
    second.got();
    // 둘째가 읽지 않는 사이에 표가 한 번 바뀌고, 새 계획이 그 뒤에 선다.
    let first = return_as(&mut room, &first, 7, "ann");
    press(&mut room, keep(&first, &plan(5)));
    hand(&mut room, &first, &corps(&[old(A)]), 2);
    let got = heard(&mut second);
    let plans = got.iter().position(|m| *m == Heard::Plans(vec![5]));
    let table = got.iter().position(|m| *m == Heard::Table(2, 2));
    assert!(plans.unwrap() < table.unwrap(), "{got:?}");
}

/// 새 판에서는 앞 판에 넘겨받은 것을 말하지 않는다.
#[test]
fn what_was_handed_over_ends_with_the_match() {
    let mut room = open(None);
    let [first, mut second] = playing(&mut room);
    press(&mut room, Event::Rematch { client: first.id });
    room.rematch().unwrap();
    room.settle();
    second.got();
    let mut second = return_as(&mut room, &second, 8, "ben");
    let got = heard(&mut second);
    assert!(got.contains(&Heard::Snapshot));
    assert!(
        !got.iter().any(|m| matches!(m, Heard::Handed(_))),
        "{got:?}"
    );
}

/// 떠난 사람이 읽지 못한 것을 그 자리에 새로 앉은 사람에게 말하지 않는다. 그사이에 없어진 군단은 이어받는 사람에게도 가지 않는다.
#[test]
fn who_gets_a_seat_hears_nothing_of_what_was_handed_to_another() {
    let mut room = open(None);
    let [mut first, mut second] = playing(&mut room);
    let gone = Order::DissolveCorps { army: old(B) };
    assert_eq!(order(&mut room, &mut second, gone), Ok(()));
    press(
        &mut room,
        Event::SetPause {
            client: first.id,
            paused: false,
        },
    );
    tick(&mut room);
    press(&mut room, Event::Leave { client: second.id });
    press_all_lost(&mut room);
    let divisions = BTreeSet::from([IN_B]);
    let rest = Handed {
        divisions,
        ..Handed::default()
    };
    hand(&mut room, &first, &rest, 1);
    first.got();
    let mut third = let_in(&mut room, &mut first, 9, "cid");
    let got = heard(&mut third);
    assert!(got.contains(&Heard::Snapshot));
    assert!(
        !got.iter().any(|m| matches!(m, Heard::Handed(_))),
        "{got:?}"
    );
}

/// 나라에 아무도 없으면 누구나 앉는다. 그 이름의 자리가 있으면 그 자리, 없으면 총사령관의 자리이고, 그 뒤로 남은 토큰은 듣지
/// 않는다.
#[test]
fn an_empty_nation_takes_anybody() {
    let gone = |room: &mut Room| {
        let [mut first, second] = playing(room);
        first.got();
        let mine = first.token.clone();
        for client in [first.id, second.id] {
            press(room, Event::Leave { client });
        }
        mine
    };
    let mut room = open(None);
    gone(&mut room);
    let mut ben = walk_in(&mut room, 5, "ben", "");
    assert!(matches!(&ben.got()[0], Outgoing::Welcome { place: at, .. } if *at == place(2)));
    let mut room = open(None);
    let mine = gone(&mut room);
    let mut eve = walk_in(&mut room, 5, "eve", "");
    assert!(matches!(&eve.got()[0], Outgoing::Welcome { place: at, .. } if *at == place(1)));
    assert_eq!(
        walk_in(&mut room, 6, "ann", &mine).error(),
        Some(ErrorCode::FactionTaken)
    );
}

/// 아무도 없던 나라에 앉은 사람이 그 나라의 주인이다. 비어 있는 다른 자리의 토큰으로도 묻지 않고 들어오지 못하고, 떠난 사람이
/// 무엇을 잃었는지를 대신 듣지도 않는다.
#[test]
fn who_finds_a_nation_empty_owns_it() {
    let mut room = open(None);
    let [first, mut second] = playing(&mut room);
    second.got();
    let theirs = second.token.clone();
    press(&mut room, Event::Leave { client: first.id });
    room.stop_awaiting(place(1));
    hand(&mut room, &second, &corps(&[old(A)]), 2);
    press(&mut room, Event::Leave { client: second.id });
    let mut eve = walk_in(&mut room, 5, "eve", "");
    let got = eve.got();
    assert!(matches!(&got[0], Outgoing::Welcome { place: at, .. } if *at == place(1)));
    assert!(!got.iter().any(|m| matches!(m, Outgoing::HandedOver { .. })));
    let mut ben = walk_in(&mut room, 6, "ben", &theirs);
    assert_eq!(ben.error(), Some(ErrorCode::FactionTaken));
}

/// 빈 나라에 잠깐 앉았다 나간 남은, 앞에 앉던 사람이 이름으로 돌아온 뒤에 제 토큰으로 묻지 않고 들어오지 못한다.
#[test]
fn who_passed_through_an_empty_nation_has_to_ask_again() {
    let mut room = open(None);
    for client in playing(&mut room).map(|c| c.id) {
        press(&mut room, Event::Leave { client });
    }
    let mut zed = walk_in(&mut room, 5, "zed", "");
    zed.got();
    press(&mut room, Event::Leave { client: zed.id });
    let mut ben = walk_in(&mut room, 6, "ben", "");
    assert!(matches!(&ben.got()[0], Outgoing::Welcome { place: at, .. } if *at == place(2)));
    let mut again = walk_in(&mut room, 7, "zed", &zed.token);
    assert_eq!(again.error(), Some(ErrorCode::FactionTaken));
}

/// 터널이 끊기면 둘이 함께 끊긴다. 어느 차례로 돌아오든 저마다 제 토큰으로 묻지 않고 제자리에 앉는다.
#[test]
fn two_who_are_cut_off_together_both_return() {
    for (phase, turns) in [
        ("lobby", [0, 1]),
        ("lobby", [1, 0]),
        ("running", [0, 1]),
        ("running", [1, 0]),
        ("paused", [0, 1]),
        ("paused", [1, 0]),
    ] {
        for late in [false, true] {
            let mut room = open(None);
            let mut clients = match phase {
                "lobby" => lobby(&mut room),
                _ => playing(&mut room),
            };
            if phase == "paused" {
                let client = clients[0].id;
                let paused = true;
                press(&mut room, Event::SetPause { client, paused });
            }
            let before = holders(&clients[0].charges());
            for client in &mut clients {
                client.got();
                press(&mut room, Event::Leave { client: client.id });
            }
            if late {
                for at in [place(1), place(2)] {
                    room.stop_awaiting(at);
                    room.settle();
                }
            }
            let [_first, last] = turns.map(|who| {
                let (name, token) = (["ann", "ben"][who], &clients[who].token);
                let id = 10 + u64::try_from(who).unwrap();
                let mut client = walk_in(&mut room, id, name, token);
                let at = place(u8::try_from(who + 1).unwrap());
                let got = client.got();
                let seated =
                    |m: &Outgoing| matches!(m, Outgoing::Welcome { place, .. } if *place == at);
                assert!(
                    got.iter().any(seated),
                    "{phase}, {turns:?}, {name}: {got:?}"
                );
                (client, got)
            });
            // 맡은 것도 그대로다.
            let table = last.1.iter().rev().find_map(|m| match m {
                Outgoing::Charges(charges) => Some(holders(charges)),
                _ => None,
            });
            assert_eq!(table, Some(before), "{phase}, {turns:?}");
        }
    }
}

/// 나눠 주는 사람이 막 끊겨 돌아오기를 기다리는 동안에는 아무도 대신 답하지 못하고, 청이 온 것도 듣지 못한다.
#[test]
fn nobody_answers_in_place_of_who_is_about_to_return() {
    let mut room = open(None);
    let [mut first, mut second] = playing(&mut room);
    let _rest = fill(&mut room, &mut first, REST);
    first.got();
    let mine = first.token.clone();
    press(&mut room, Event::Leave { client: first.id });
    let mut asked = ask(&mut room, 5, "ann");
    second.got();
    answer(&mut room, &second, 5, true);
    assert_eq!(asked.got(), []);
    assert_eq!(requests(&second.got()), []);
    room.stop_awaiting(place(1));
    room.settle();
    assert_eq!(requests(&second.got()).len(), 1);
    // 그 사람이 제자리로 돌아오면 줄 자리가 없어 돌려보낸다.
    let mut first = walk_in(&mut room, 6, "ann", &mine);
    assert_eq!(asked.error(), Some(ErrorCode::FactionTaken));
    assert_eq!(requests(&first.got()), []);
    assert!(second.got().contains(&Outgoing::JoinRequests(Vec::new())));
}

/// 기다리는 청은 새 판이 열려도 남는다. 화면은 새 `Welcome`에 앞의 것을 잊으므로 다시 듣는다.
#[test]
fn a_request_outlives_the_match() {
    let mut room = open(None);
    let [mut first, second] = playing(&mut room);
    press(&mut room, Event::Leave { client: second.id });
    let mut asked = ask(&mut room, 5, "ben");
    first.got();
    press(&mut room, Event::Rematch { client: first.id });
    room.rematch().unwrap();
    room.settle();
    assert_eq!(requests(&first.got()), [(2, "ben".into())]);
    answer(&mut room, &first, 2, true);
    assert!(matches!(&asked.got()[0], Outgoing::Welcome { .. }));
}

/// 답할 사람이 모두 떠나면 기다리던 사람을 돌려보낸다. 서버가 멈출 때도 까닭을 듣는다.
#[test]
fn nobody_is_left_waiting_for_an_answer() {
    let mut room = open(None);
    let first = walk_in(&mut room, 1, "ann", "");
    let mut asked = ask(&mut room, 2, "ben");
    press(&mut room, Event::Quit { client: first.id });
    assert_eq!(asked.error(), Some(ErrorCode::JoinRefused));
    let first = walk_in(&mut room, 3, "ann", "");
    let mut asked = ask(&mut room, 4, "ben");
    let mut kicked = ask(&mut room, 5, "bad");
    let error = ErrorMessage {
        code: ErrorCode::BadMessage,
        message: "malformed".into(),
        fatal: true,
    };
    press(
        &mut room,
        Event::Kick {
            client: kicked.id,
            error,
        },
    );
    assert_eq!(kicked.error(), Some(ErrorCode::BadMessage));
    room.shutdown().unwrap();
    assert_eq!(asked.error(), Some(ErrorCode::ServerShutdown));
    drop(first);
}

/// 떠나는 길이 무엇이든 답할 사람이 없어지면 청이 풀린다: 대기실에서 창을 닫음, 조용하던 사람이 끊김. 남은 사람이 있으면 그 사람이
/// 청을 듣는다.
#[test]
fn a_request_is_answered_or_sent_back_however_the_others_leave() {
    let mut room = open(None);
    let first = walk_in(&mut room, 1, "ann", "");
    let mut asked = ask(&mut room, 2, "ben");
    press(&mut room, Event::Leave { client: first.id });
    assert_eq!(asked.got(), []); // 새로 고침일 수 있다
    assert_eq!(room.unanswered(), [us()]);
    let mut first = walk_in(&mut room, 3, "ann", "");
    assert_eq!(room.unanswered(), []);
    let (request, _) = requests(&first.got()).pop().unwrap();
    answer(&mut room, &first, request, true);
    assert!(matches!(&asked.got()[0], Outgoing::Welcome { .. }));

    let mut room = open(None);
    let first = walk_in(&mut room, 1, "ann", "");
    let mut asked = ask(&mut room, 2, "ben");
    press(&mut room, Event::Leave { client: first.id });
    room.turn_away_unanswered(us());
    assert_eq!(asked.error(), Some(ErrorCode::JoinRefused));

    let mut room = open(None);
    let [first, second] = playing(&mut room);
    press(&mut room, Event::Leave { client: second.id });
    let mut asked = ask(&mut room, 5, "ben");
    let (client, quiet) = (first.id, true);
    press(&mut room, Event::Quiet { client, quiet });
    room.stop_awaiting(place(2));
    room.settle();
    assert_eq!(asked.got(), []); // 조용할 뿐이면 답할 수도 있다
    press(&mut room, Event::Leave { client });
    assert_eq!(room.unanswered(), [us()]);
    room.turn_away_unanswered(us());
    assert_eq!(asked.error(), Some(ErrorCode::JoinRefused));

    let mut room = open(None);
    let [first, mut second] = lobby(&mut room);
    second.got();
    press(&mut room, Event::Leave { client: second.id });
    let mut asked = ask(&mut room, 5, "cat");
    press(&mut room, Event::Leave { client: first.id });
    let mut second = walk_in(&mut room, 6, "ben", &second.token);
    let waiting = requests(&second.got());
    assert_eq!(waiting.len(), 1, "이제 답할 사람이다");
    answer(&mut room, &second, waiting[0].0, true);
    assert!(matches!(&asked.got()[0], Outgoing::Welcome { .. }));
}

// ---- 대기실과 새 판 ----

/// 대기실에서 스스로 나가면 맡은 것과 총사령관의 일이 남은 사람의 것이 된다.
#[test]
fn who_quits_the_lobby_leaves_all_to_the_other() {
    let mut room = open(None);
    let [mut first, mut second] = lobby(&mut room);
    hand(&mut room, &first, &corps(&[old(B)]), 2);
    first.got();
    let mine = first.token.clone();
    second.got();
    press(&mut room, Event::Quit { client: first.id });
    let charges = second.charges();
    assert_eq!(names(&charges), [(2, "ben", true)]);
    assert_eq!(charges.commander, seat(2));
    let all = (vec![(A, 2), (B, 2)], vec![(LOOSE, 2)], 2);
    assert_eq!(holders(&charges), all);
    assert_eq!(
        walk_in(&mut room, 3, "ann", &mine).error(),
        Some(ErrorCode::FactionTaken)
    );
    // 빈 자리에 다른 사람을 받는다. 맡은 것 없이 앉는다.
    let mut third = let_in(&mut room, &mut second, 4, "cid");
    assert_eq!(
        names(&third.charges()),
        [(1, "cid", true), (2, "ben", true)]
    );
    press(&mut room, Event::Quit { client: third.id });
    press(&mut room, Event::Start { client: second.id });
    assert_eq!(order(&mut room, &mut second, Order::Surrender), Ok(()));
}

/// 자리의 사람이 바뀌면 앞 사람의 계획은 어디에도 남지 않는다: 친구에게는 비우라는 것이 가고, 서버를 껐다 켜도 새로 앉은 사람이 받지
/// 않는다. 스스로 나갔든, 떠난 자리에 남을 받았든, 대기실에서 서버가 꺼졌든 그렇다.
#[test]
fn the_plans_of_who_sat_there_before_are_forgotten() {
    for how in ["quit", "leave", "restart"] {
        let dir = match_dir();
        let mut room = open(Some(dir.path().into()));
        let [mut first, second] = lobby(&mut room);
        let _rest = fill(&mut room, &mut first, REST);
        let plans = [2].into();
        press(&mut room, keep(&second, &Kept { serial: 1, plans }));
        first.got();
        let mut first = if how == "restart" {
            room.shutdown().unwrap();
            room = open(Some(dir.path().into()));
            walk_in(&mut room, 3, "ann", "")
        } else {
            let client = second.id;
            let event = if how == "quit" {
                Event::Quit { client }
            } else {
                Event::Leave { client }
            };
            press(&mut room, event);
            first
        };
        let asked = ask(&mut room, 4, "cid");
        let mut got = first.got();
        let (request, _) = requests(&got).pop().unwrap();
        answer(&mut room, &first, request, true);
        got.extend(first.got());
        let emptied = Outgoing::PartnerPlans {
            seat: seat(2),
            plans: [].into(),
        };
        let times = got.iter().filter(|m| **m == emptied).count();
        assert_eq!(times, usize::from(how != "restart"), "{how}");
        // 넘어간 군단의 작전은 새 표를 볼 때 이 계획에서 옮겨 간다. 비우라는 것이 앞서면 옮길 것이 없다.
        if let Some(at) = got.iter().position(|m| *m == emptied) {
            let table = |m: &Outgoing| matches!(m, Outgoing::Charges(_));
            assert!(got[..at].iter().any(table), "{how}: {got:?}");
        }
        drop(asked);

        press(&mut room, Event::Start { client: first.id });
        tick(&mut room);
        room.shutdown().unwrap();
        drop(room);
        let mut room = open(Some(dir.path().into()));
        let got = walk_in(&mut room, 1, "cid", "").got();
        let Outgoing::Welcome {
            place: at,
            kept_plans,
            ..
        } = &got[0]
        else {
            panic!("{got:?}")
        };
        assert_eq!((*at, kept_plans), (place(2), &None), "{how}");
    }
}

/// 대기실에서 마지막 사람이 스스로 나간 나라에 새로 앉은 사람도 앞 사람들의 계획을 받지 않는다.
#[test]
fn the_plans_of_a_nation_all_left_are_forgotten() {
    let dir = match_dir();
    let mut room = open(Some(dir.path().into()));
    let [first, second] = lobby(&mut room);
    for client in [&first, &second] {
        let plans = [2].into();
        press(&mut room, keep(client, &Kept { serial: 1, plans }));
    }
    // 탭을 닫은 사람의 것은 남겨 두지만, 남은 사람이 스스로 나가면 나라가 처음으로 돌아간다.
    press(&mut room, Event::Leave { client: first.id });
    press(&mut room, Event::Quit { client: second.id });
    let third = walk_in(&mut room, 3, "cid", "");
    press(&mut room, Event::Start { client: third.id });
    tick(&mut room);
    room.shutdown().unwrap();
    drop(room);
    let mut room = open(Some(dir.path().into()));
    let got = walk_in(&mut room, 1, "cid", "").got();
    let Outgoing::Welcome { kept_plans, .. } = &got[0] else {
        panic!("{got:?}")
    };
    assert_eq!(*kept_plans, None);
}

/// 자리가 차면 기다리던 다른 청은 돌아간다. 답하는 사람에게도 남지 않는다.
#[test]
fn the_others_who_ask_are_sent_back_once_the_seat_is_taken() {
    let mut room = open(None);
    let mut first = walk_in(&mut room, 1, "ann", "");
    let _rest = fill(&mut room, &mut first, REST);
    let _ben = ask(&mut room, 2, "ben");
    let mut cid = ask(&mut room, 3, "cid");
    let (request, _) = requests(&first.got()).remove(0);
    answer(&mut room, &first, request, true);
    assert_eq!(cid.error(), Some(ErrorCode::FactionTaken));
    assert!(cid.is_closed());
    let got = first.got();
    assert!(got.contains(&Outgoing::JoinRequests(Vec::new())), "{got:?}");
}

/// 대기실에서 나갔다 돌아온 총사령관은 호스트와 함께 그 일을 되찾는다. 맡았던 것은 돌아오지 않는다.
#[test]
fn who_commanded_takes_it_back_as_the_host_does() {
    let mut room = open(None);
    let [first, mut second] = lobby(&mut room);
    press(&mut room, Event::Quit { client: first.id });
    assert_eq!(second.charges().commander, seat(2));
    let mut first = let_in(&mut room, &mut second, 3, "ann");
    let charges = first.charges();
    assert_eq!(charges.commander, seat(1));
    assert_eq!(holders(&charges).0, [(A, 2), (B, 2)]);
    assert_eq!(room.info().borrow().host.as_deref(), Some("ann"));
    // 둘째가 나갔다 와도 그대로다.
    press(&mut room, Event::Quit { client: second.id });
    let mut second = let_in(&mut room, &mut first, 4, "ben");
    assert_eq!(second.charges().commander, seat(1));
}

/// 다른 나라에서 온 사람은 먼저 들어와 호스트여도 총사령관이 되지 않는다.
#[test]
fn a_host_from_another_nation_does_not_take_command() {
    let mut room = open(None);
    let (id, name, faction, token) = (1, "ann", "f2", "");
    let ann = Hello {
        id,
        name,
        faction,
        token,
        beside: false,
    };
    let ann = hello(&mut room, &ann);
    let mut ben = walk_in(&mut room, 2, "ben", "");
    press(&mut room, Event::Quit { client: ann.id });
    let mut ann = let_in(&mut room, &mut ben, 3, "ann");
    assert_eq!(ann.charges().commander, seat(1));
    assert_eq!(room.info().borrow().host.as_deref(), Some("ann"));
    // 이 나라에서 나갔다 와도 그렇다. 먼저 온 사람이지만 총사령관이던 적이 없다.
    press(&mut room, Event::Quit { client: ann.id });
    let mut ann = let_in(&mut room, &mut ben, 4, "ann");
    assert_eq!(ann.charges().commander, seat(1));
}

/// 떠나온 나라에서 총사령관이었어도 여기서는 아니다.
#[test]
fn who_commanded_another_nation_does_not_take_command() {
    let mut room = open(None);
    let in_second = |id, name, beside| Hello {
        id,
        name,
        faction: "f2",
        token: "",
        beside,
    };
    let mut ann = hello(&mut room, &in_second(1, "ann", false));
    let _asked = hello(&mut room, &in_second(2, "cid", true));
    let (request, _) = requests(&ann.got()).pop().unwrap();
    answer(&mut room, &ann, request, true);
    let mut ben = walk_in(&mut room, 3, "ben", "");
    press(&mut room, Event::Quit { client: ann.id });
    let mut ann = let_in(&mut room, &mut ben, 4, "ann");
    assert_eq!(ann.charges().commander, seat(1));
}

/// 대기실에서 탭을 닫은 사람의 자리는 남는다. 그 자리에 다른 사람을 받으면 맡았던 것은 남은 사람의 것이 되고, 그대로 시작해도
/// 그렇다.
#[test]
fn the_charge_of_who_is_missing_goes_to_the_dealer() {
    for replaced in [true, false] {
        let mut room = open(None);
        let [mut first, second] = lobby(&mut room);
        let _rest = fill(&mut room, &mut first, REST);
        hand(&mut room, &first, &corps(&[old(B)]), 2);
        let plans = [2].into();
        press(&mut room, keep(&second, &Kept { serial: 1, plans }));
        press(&mut room, Event::Leave { client: second.id });
        assert_eq!(holders(&first.charges()).0, [(A, 1), (B, 2)]);
        if replaced {
            let mut third = let_in(&mut room, &mut first, 3, "cid");
            let got = third.got();
            let Outgoing::Welcome { kept_plans, .. } = &got[0] else {
                panic!("{got:?}")
            };
            assert_eq!(*kept_plans, None, "떠난 사람의 계획은 주지 않는다");
        } else {
            press(&mut room, Event::Start { client: first.id });
        }
        assert_eq!(holders(&first.charges()).0, [(A, 1), (B, 1)]);
    }
}

/// 새 판에서 앉은 사람과 자리는 그대로이고, 맡은 것은 모두 총사령관의 것이다.
#[test]
fn a_new_match_keeps_the_seats_and_starts_the_table_again() {
    let dir = match_dir();
    let mut room = open(Some(dir.path().into()));
    let [mut first, mut second] = playing(&mut room);
    let kept = Kept {
        serial: 1,
        plans: [9].into(),
    };
    press(&mut room, keep(&second, &kept));
    tick(&mut room);
    first.got();
    second.got();
    press(&mut room, Event::Rematch { client: first.id });
    assert!(room.rematch_wanted());
    room.rematch().unwrap();
    room.settle();
    let got = second.got();
    assert!(
        matches!(&got[0], Outgoing::Welcome { place: at, kept_plans: None, .. } if *at == place(2))
    );
    let Outgoing::Charges(charges) = &got[1] else {
        panic!("{got:?}")
    };
    assert_eq!(names(charges), [(1, "ann", true), (2, "ben", true)]);
    assert_eq!(holders(charges).0, [(A, 1), (B, 1)]);
    assert!(
        matches!(got[2], Outgoing::Snapshot { .. }),
        "앞 판의 계획은 없다"
    );
    press(&mut room, Event::Start { client: first.id });
    assert_eq!(
        order(&mut room, &mut second, Order::Halt { division: IN_B }),
        Err(RejectReason::NotYourCharge)
    );
}

/// 하던 판에서 스스로 나간 사람의 자리는 새 판에 없다. 그 사람이 총사령관이었으면 돌아왔을 때 그 일을 되찾는다. 끊긴 사람의 자리는
/// 남는다.
#[test]
fn a_new_match_has_no_seat_for_who_quit() {
    for quit in [true, false] {
        for ended in [true, false] {
            let mut room = open(None);
            let [first, mut second] = playing(&mut room);
            if ended {
                let foe = Hello {
                    id: 9,
                    name: "foe",
                    faction: "f2",
                    token: "",
                    beside: false,
                };
                let mut foe = hello(&mut room, &foe);
                assert_eq!(order(&mut room, &mut foe, Order::Surrender), Ok(()));
                tick(&mut room);
            }
            let client = first.id;
            let event = if quit {
                Event::Quit { client }
            } else {
                Event::Leave { client }
            };
            press(&mut room, event);
            room.stop_awaiting(place(1)); // 3초가 지났다
            room.rematch().unwrap();
            room.settle();
            assert_eq!(slot(&room).missing.is_empty(), quit);
            assert_eq!(second.charges().commander, seat(2));
            let mut first = let_in(&mut room, &mut second, 5, "ann");
            assert_eq!(first.charges().commander, seat(1));
            // 둘째가 나가면 혼자다.
            press(&mut room, Event::Start { client: first.id });
            press(&mut room, Event::Quit { client: second.id });
            room.rematch().unwrap();
            room.settle();
            let got = first.got();
            let welcome = got
                .iter()
                .rposition(|m| matches!(m, Outgoing::Welcome { .. }));
            let after = &got[welcome.unwrap()..];
            assert!(!after.iter().any(|m| matches!(m, Outgoing::Charges(_))));
        }
    }
}

// ---- 디스크 ----

/// 서버가 꺼질 때 마지막으로 달라진 표까지 적는다.
#[test]
fn what_was_handed_over_last_is_written_at_the_end() {
    let dir = match_dir();
    let mut room = open(Some(dir.path().into()));
    let [first, _second] = playing(&mut room);
    tick(&mut room);
    room.handle(Event::HandOver {
        client: first.id,
        what: corps(&[old(A)]),
        to: seat(2),
    });
    room.shutdown().unwrap();
    drop(room);
    let mut room = open(Some(dir.path().into()));
    let mut ann = walk_in(&mut room, 1, "ann", "");
    assert_eq!(holders(&ann.charges()).0, [(A, 2), (B, 2)]);
}

/// 서버를 껐다 켜도 자리와 맡은 것과 저마다의 계획이 남는다. 먼저 온 사람은 바로, 둘째는 청해서 제자리에 앉는다.
#[test]
fn a_restart_keeps_who_has_what() {
    let dir = match_dir();
    let mut room = open(Some(dir.path().into()));
    let [first, second] = playing(&mut room);
    for (client, byte) in [(&first, 1), (&second, 2)] {
        let plans = [byte].into();
        press(&mut room, keep(client, &Kept { serial: 1, plans }));
    }
    tick(&mut room);
    room.shutdown().unwrap();
    drop(room);

    let mut room = open(Some(dir.path().into()));
    let mut second = walk_in(&mut room, 1, "ben", "");
    let got = second.got();
    let Outgoing::Welcome {
        place: at,
        kept_plans,
        ..
    } = &got[0]
    else {
        panic!("{got:?}")
    };
    assert_eq!((*at, kept_plans.as_ref().unwrap().plans[0]), (place(2), 2));
    let Outgoing::Charges(charges) = &got[1] else {
        panic!("{got:?}")
    };
    assert_eq!(
        holders(charges),
        (vec![(A, 1), (B, 2)], vec![(LOOSE, 1)], 1)
    );
    assert_eq!(
        (charges.commander, charges.acting_commander),
        (seat(1), seat(2))
    );
    assert_eq!(slot(&room).missing, ["ann"]);
    let mut first = let_in(&mut room, &mut second, 2, "ann");
    assert_eq!(first.charges().acting_commander, seat(1));
}

/// 적힌 것이 없거나 깨졌으면 모두 먼저 온 사람의 것이다. 판은 그대로 열린다.
#[test]
fn a_lost_table_leaves_all_to_the_first_to_come() {
    for broken in [None, Some(&b"broken"[..])] {
        let dir = match_dir();
        let mut room = open(Some(dir.path().into()));
        playing(&mut room);
        tick(&mut room);
        room.shutdown().unwrap();
        let hash = room.state().hash();
        drop(room);
        let crew: &Path = &dir.path().join("crew");
        match broken {
            Some(bytes) => std::fs::write(crew, bytes).unwrap(),
            None => std::fs::remove_file(crew).unwrap(),
        }
        let mut room = open(Some(dir.path().into()));
        assert_eq!(room.state().hash(), hash);
        let mut ben = walk_in(&mut room, 1, "ben", "");
        let got = ben.got();
        assert!(!got.iter().any(|m| matches!(m, Outgoing::Charges(_))));
        press(
            &mut room,
            Event::SetPause {
                client: ben.id,
                paused: false,
            },
        );
        for division in [IN_A[0], IN_B, LOOSE] {
            assert_eq!(order(&mut room, &mut ben, Order::Halt { division }), Ok(()));
        }
    }
}

/// 시작하지 않은 판을 껐다 켜면 모두 떠난 것이다. 그때 나눈 것이 나중에 되살아나지 않는다.
#[test]
fn a_restart_in_the_lobby_forgets_who_sat_there() {
    let dir = match_dir();
    let mut room = open(Some(dir.path().into()));
    let [first, _second] = lobby(&mut room);
    hand(&mut room, &first, &corps(&[old(B)]), 2);
    room.shutdown().unwrap();
    drop(room);
    for _ in 0..2 {
        let mut room = open(Some(dir.path().into()));
        let mut ann = walk_in(&mut room, 1, "ann", "");
        let table = |m: &Outgoing| matches!(m, Outgoing::Charges(_));
        assert!(!ann.got().iter().any(table));
        press(&mut room, Event::Start { client: ann.id });
        press(
            &mut room,
            Event::SetPause {
                client: ann.id,
                paused: false,
            },
        );
        tick(&mut room);
        room.shutdown().unwrap();
    }
}

// ---- 상대 ----

/// 상대가 받는 것은 그 나라에 앉은 사람의 목록 말고는 혼자 맡은 나라와 맞설 때와 글자까지 같다.
#[test]
fn the_other_side_learns_nothing_but_the_names() {
    let play = |shared: bool| {
        let mut room = open(None);
        let mut first = walk_in(&mut room, 1, "ann", "");
        let (id, name, faction, token) = (3, "foe", "f2", "");
        let mut foe = hello(
            &mut room,
            &Hello {
                id,
                name,
                faction,
                token,
                beside: false,
            },
        );
        let mut second = shared.then(|| let_in(&mut room, &mut first, 2, "ben"));
        press(&mut room, Event::Start { client: first.id });
        if second.is_some() {
            hand(&mut room, &first, &corps(&[old(B)]), 2);
        }
        for n in 0..40 {
            let march = |division| Order::March {
                division,
                path: vec![ProvinceId(2)],
                afresh: false,
            };
            if n == 3 {
                order(&mut room, &mut first, march(IN_A[0])).unwrap();
                order(
                    &mut room,
                    second.as_mut().unwrap_or(&mut first),
                    march(IN_B),
                )
                .unwrap();
            }
            tick(&mut room);
        }
        let hash = room.state().hash();
        let mut got = foe.got();
        // 토큰과 판의 이름은 판마다 새로 짓는다.
        got.remove(0);
        for message in &mut got {
            if let Outgoing::Status(status) = message {
                status.players.retain(|p| p.place.seat == SeatId::FIRST);
            }
        }
        got.dedup(); // 둘째가 앉을 때의 상태가 하나 더 있다
        (hash, got)
    };
    let (alone, shared) = (play(false), play(true));
    assert_eq!(alone.0, shared.0);
    assert_eq!(alone.1, shared.1);
}

/// 둘 대 둘도 된다. 같은 나라 사람은 같은 것을 보고, 나라마다 저마다의 표를 받는다.
#[test]
fn two_against_two() {
    let mut room = open(None);
    let [mut first, mut second] = lobby(&mut room);
    let (token, faction) = ("", "f2");
    let mut third = hello(
        &mut room,
        &Hello {
            id: 3,
            name: "cid",
            faction,
            token,
            beside: false,
        },
    );
    let mut fourth = hello(
        &mut room,
        &Hello {
            id: 4,
            name: "dot",
            faction,
            token,
            beside: true,
        },
    );
    let (request, _) = requests(&third.got()).pop().unwrap();
    answer(&mut room, &third, request, true);
    press(&mut room, Event::Start { client: first.id });
    assert_eq!(holders(&fourth.charges()).0, [(THEIRS, 1)]);
    let all = [&mut first, &mut second, &mut third, &mut fourth];
    let deltas = all.map(|client| {
        client.got();
        room.tick().unwrap();
        room.settle();
        client.got()
    });
    assert!(
        deltas
            .iter()
            .all(|got| matches!(got[..], [Outgoing::Delta(_)]))
    );
    let status = room.info().borrow().clone();
    assert_eq!(status.phase, Phase::Running);
    assert_eq!(
        (&status.factions[1].player, &status.factions[1].partners[..]),
        (&Some("cid".into()), &["dot".to_string()][..])
    );
}

// ---- 셋 이상, 인사참모, 내보내기 ----

/// 셋이 앉아 흐르는 판. 둘째가 B를 맡았고 셋째는 맡은 것이 없다.
fn three(room: &mut Room) -> [Client; 3] {
    let [mut first, second] = lobby(room);
    let third = let_in(room, &mut first, 3, "cid");
    press(room, Event::Start { client: first.id });
    hand(room, &first, &corps(&[old(B)]), 2);
    [first, second, third]
}

/// `by`가 둘째 줄의 일을 시킨다: 임명하거나(자리의 번호), 해임한다(`None`).
fn appoint(room: &mut Room, by: &Client, number: Option<u8>) {
    let (client, seat) = (by.id, number.map(seat));
    press(room, Event::Appoint { client, seat });
}

fn remove(room: &mut Room, by: &Client, number: u8) {
    let (client, seat) = (by.id, seat(number));
    press(room, Event::RemovePartner { client, seat });
}

/// 끊기고 돌아오지 않는다.
fn lose(room: &mut Room, client: ClientId) {
    press(room, Event::Leave { client });
    press_all_lost(room);
}

/// 셋 이상이 맡은 나라는 누가 남아 있는 동안 멈추지 않는다. 모두 끊기면 멈춘다. 조용해진 사람도 같다.
#[test]
fn a_nation_of_three_plays_on_until_nobody_is_left() {
    for silent in [false, true] {
        let mut room = open(None);
        let people = three(&mut room);
        // 상대가 남아 있어도 그렇다.
        let (id, name, faction, token, beside) = (9, "foe", "f2", "", false);
        let foe = Hello {
            id,
            name,
            faction,
            token,
            beside,
        };
        let _foe = hello(&mut room, &foe);
        for (i, client) in people.iter().map(|c| c.id).enumerate() {
            assert!(room.is_running(), "{i}, silent {silent}");
            if silent {
                press(
                    &mut room,
                    Event::Quiet {
                        client,
                        quiet: true,
                    },
                );
            } else {
                lose(&mut room, client);
            }
        }
        assert!(!room.is_running(), "silent {silent}");
    }
}

/// 둘이면 지금까지처럼 멈추고, 셋이던 나라도 나가거나 내보내서 둘이 되면 그렇다.
#[test]
fn a_nation_that_is_two_again_waits_again() {
    for how in ["quit", "removed"] {
        let mut room = open(None);
        let [first, second, third] = three(&mut room);
        if how == "quit" {
            press(&mut room, Event::Quit { client: third.id });
        } else {
            lose(&mut room, third.id);
            remove(&mut room, &first, 3);
        }
        assert!(room.is_running(), "{how}");
        lose(&mut room, second.id);
        assert!(!room.is_running(), "{how}");
    }
}

/// 둘이 끊긴 나라에서 마지막 사람이 스스로 나가도, 아무도 없는 나라로 판이 흐르지 않는다. 막 끊긴 사람은 먼저 기다린다.
#[test]
fn the_last_of_three_who_quits_stops_the_match() {
    for soon in [false, true] {
        let mut room = open(None);
        let [first, second, third] = three(&mut room);
        let (id, name, faction, token, beside) = (9, "foe", "f2", "", false);
        let foe = Hello {
            id,
            name,
            faction,
            token,
            beside,
        };
        let _foe = hello(&mut room, &foe);
        lose(&mut room, second.id);
        press(&mut room, Event::Leave { client: third.id });
        if !soon {
            press_all_lost(&mut room);
        }
        press(&mut room, Event::Quit { client: first.id });
        assert_eq!(room.is_running(), soon);
        press_all_lost(&mut room);
        assert!(!room.is_running());
    }
}

/// 인사참모는 총사령관만 임명하고 해임한다. 임명된 사람은 총사령관의 것도 옮기고 청에 답하며, 해임되면 못 한다. 자리를 비우면
/// 총사령관이 겸하고, 돌아오면 되찾는다.
#[test]
fn the_commander_names_who_deals_out() {
    let mut room = open(None);
    let [mut first, mut second, mut third] = three(&mut room);
    let dealer = |client: &mut Client| {
        let charges = client.charges();
        (charges.personnel, charges.acting_personnel)
    };
    // 총사령관이 아닌 사람, 빈 자리, 저 자신은 임명하지 못한다.
    first.got();
    appoint(&mut room, &second, Some(2));
    appoint(&mut room, &second, Some(3));
    appoint(&mut room, &first, Some(4));
    appoint(&mut room, &first, Some(1));
    assert_eq!(first.got(), []);

    appoint(&mut room, &first, Some(2));
    for client in [&mut first, &mut second, &mut third] {
        assert_eq!(dealer(client), (Some(seat(2)), seat(2)));
    }
    hand(&mut room, &second, &corps(&[old(A)]), 3);
    assert_eq!(holders(&first.charges()).0, [(A, 3), (B, 2)]);
    // 총사령관이어도 이제 남의 것은 옮기지 못한다.
    hand(&mut room, &first, &corps(&[old(A)]), 1);
    assert_eq!(first.error(), Some(ErrorCode::NotYourCharge));
    let _asked = ask(&mut room, 4, "dan");
    assert_eq!(requests(&first.got()), []);
    assert_eq!(requests(&second.got()).len(), 1);

    let token = second.token.clone();
    lose(&mut room, second.id);
    assert_eq!(dealer(&mut first), (Some(seat(2)), seat(1)));
    let mut second = walk_in(&mut room, 5, "ben", &token);
    assert_eq!(dealer(&mut second), (Some(seat(2)), seat(2)));

    appoint(&mut room, &first, None);
    assert_eq!(dealer(&mut second), (None, seat(1)));
    hand(&mut room, &second, &corps(&[old(A)]), 2);
    assert_eq!(second.error(), Some(ErrorCode::NotYourCharge));
}

/// 상대는 누가 인사참모인지도, 누구에게 무엇이 갔는지도 듣지 못한다.
#[test]
fn the_enemy_hears_nothing_of_who_does_what() {
    let mut room = open(None);
    let [mut first, second] = lobby(&mut room);
    let _third = let_in(&mut room, &mut first, 3, "cid");
    let (id, name, faction, token, beside) = (9, "foe", "f2", "", false);
    let mut foe = hello(
        &mut room,
        &Hello {
            id,
            name,
            faction,
            token,
            beside,
        },
    );
    press(&mut room, Event::Start { client: first.id });
    foe.got();
    appoint(&mut room, &first, Some(2));
    hand(&mut room, &second, &corps(&[old(A)]), 3);
    appoint(&mut room, &first, None);
    assert_eq!(foe.got(), []);
}

/// 자리를 비운 사람만 내보낸다. 맡은 것은 내보낸 사람의 것이 되고, 그 사람은 토큰으로 돌아오지 못하고 새로 청한다.
#[test]
fn who_is_away_can_be_removed_and_asks_again() {
    let dir = match_dir();
    let mut room = open(Some(dir.path().into()));
    let [mut first, mut second, mut third] = three(&mut room);
    second.got();
    first.got();
    remove(&mut room, &first, 2);
    assert_eq!(first.got(), [], "앉아 있는 사람이다");
    lose(&mut room, second.id);
    first.got();
    remove(&mut room, &third, 2);
    assert_eq!(first.got(), [], "나눠 주는 사람이 아니다");
    remove(&mut room, &first, 2);
    let charges = third.charges();
    assert_eq!(names(&charges), [(1, "ann", true), (3, "cid", true)]);
    assert_eq!(holders(&charges).0, [(A, 1), (B, 1)]);
    let back = walk_in(&mut room, 5, "ben", &second.token).error();
    assert_eq!(back, Some(ErrorCode::FactionTaken));
    let mut back = let_in(&mut room, &mut first, 6, "ben");
    assert_eq!(holders(&back.charges()).0, [(A, 1), (B, 1)]);

    // 총사령관은 인사참모가 내보내지 못한다.
    appoint(&mut room, &first, Some(3));
    lose(&mut room, first.id);
    third.got();
    remove(&mut room, &third, 1);
    assert_eq!(third.got(), []);

    // 서버가 꺼졌다 켜져도 셋의 자리와 인사참모가 남는다.
    tick(&mut room);
    room.shutdown().unwrap();
    drop(room);
    let mut room = open(Some(dir.path().into()));
    let charges = walk_in(&mut room, 7, "cid", "").charges();
    let all = [(1, "ann", false), (2, "ben", false), (3, "cid", true)];
    assert_eq!(names(&charges), all);
    assert_eq!(charges.personnel, Some(seat(3)));
}

/// 답하는 사람은 그 청을 받으면 누구의 자리에 앉는지 듣는다. 빈 자리가 있는 동안에는 끊긴 사람의 자리를 내주지 않는다.
#[test]
fn who_answers_hears_whose_seat_it_would_be() {
    let seat_of = |client: &mut Client| {
        let got = client.got();
        let last = got.iter().rev().find_map(|m| match m {
            Outgoing::JoinRequests(asking) => asking.last().cloned(),
            _ => None,
        });
        last.unwrap().seat_of
    };
    let mut room = open(None);
    let [mut first, second, third] = three(&mut room);
    lose(&mut room, second.id);
    lose(&mut room, third.id);
    ask(&mut room, 4, "dan");
    assert_eq!(seat_of(&mut first), None);
    ask(&mut room, 5, "ben");
    assert_eq!(seat_of(&mut first), Some(seat(2)), "제자리다");
    let _rest = fill(&mut room, &mut first, 2);
    ask(&mut room, 6, "eve");
    assert_eq!(
        seat_of(&mut first),
        Some(seat(3)),
        "맡은 것이 없는 cid의 자리"
    );
}

/// 친구가 군단을 받았다가 스스로 나가 자리가 없어진 뒤에, 그 군단을 돌려받은 사람이 끊겼다 돌아온다. 대기실에서도, 시작한 뒤에도
/// 제자리이고 모두 제 것이다.
#[test]
fn who_got_it_back_from_one_who_left_can_reload() {
    for started in [false, true] {
        let mut room = open(None);
        let [first, second] = lobby(&mut room);
        hand(&mut room, &first, &corps(&[old(B)]), 2);
        press(&mut room, Event::Quit { client: second.id });
        if started {
            press(&mut room, Event::Start { client: first.id });
        }
        let mut first = first;
        first.got();
        for id in [5, 6] {
            first = return_as(&mut room, &first, id, "ann");
            let got = first.got();
            assert!(
                matches!(&got[0], Outgoing::Welcome { place: at, .. } if *at == place(1)),
                "started {started}"
            );
            // 마지막 표는 지금의 것이고, 떠난 사람의 자리는 넘어오기 전의 표에만 있다.
            let tables = got.iter().filter_map(|m| match m {
                Outgoing::Charges(charges) => Some((names(charges).len(), holders(charges).0)),
                _ => None,
            });
            let tables: Vec<_> = tables.collect();
            let (before, now) = (vec![(A, 1), (B, 2)], vec![(A, 1), (B, 1)]);
            assert_eq!(tables, [(2, before), (1, now)], "started {started}");
        }
        if started {
            let gone = Order::DissolveCorps { army: old(B) };
            assert_eq!(order(&mut room, &mut first, gone), Ok(()));
        }
    }
}

/// 넘어간 표를 받는 쪽이 읽기 전에 틱이 표를 또 바꿔도, 넘어간 표는 그대로 먼저 간다. 틱의 표는 아직 오지 않은 뷰의 것이라 받는
/// 쪽의 참모가 그것으로는 작전을 옮겨 오지 못한다.
#[test]
fn the_next_tick_does_not_replace_the_table_of_what_was_handed_over() {
    let mut room = open(None);
    let [mut first, mut second] = playing(&mut room);
    let gone = Order::DissolveCorps { army: old(A) };
    assert_eq!(order(&mut room, &mut first, gone), Ok(()));
    second.got();
    hand(&mut room, &first, &corps(&[old(B)]), 1);
    hand(&mut room, &first, &corps(&[old(B)]), 2);
    tick(&mut room);
    let got = heard(&mut second);
    let handed = got.iter().rposition(|m| matches!(m, Heard::Handed(_)));
    let before = &got[..handed.unwrap()];
    assert!(before.contains(&Heard::Table(1, 2)), "{got:?}");
    assert!(got.contains(&Heard::Table(0, 2)), "{got:?}");
}

/// 읽었다고 하기 전에는 계획을 몇 번을 맡겨도 다시 들려주고, 읽었으면 맡긴 것이 없어도 다시 말하지 않는다.
#[test]
fn only_what_was_read_is_let_go() {
    let mut room = open(None);
    let [first, mut second] = playing(&mut room);
    let works = Handed {
        works: true,
        ..Handed::default()
    };
    hand(&mut room, &first, &works, 2);
    let told = |client: &mut Client| {
        let got = heard(client);
        got.iter().filter(|m| matches!(m, Heard::Handed(_))).count()
    };
    assert_eq!(told(&mut second), 2);
    for (id, kept, read, again) in [
        (7, true, 0, 2),
        (8, false, 1, 1),
        (9, false, 1, 0),
        (10, false, 0, 0),
    ] {
        if kept {
            press(&mut room, keep(&second, &plan(1)));
        }
        if read > 0 {
            let (client, number) = (second.id, read);
            press(&mut room, Event::ReadHandedOver { client, number });
        }
        second = return_as(&mut room, &second, id, "ben");
        assert_eq!(told(&mut second), again, "{id}");
    }
}

/// 읽었다고 하지 않는 접속이라도, 넘겨받고 해체한 군단의 것은 쥐고 있지 않는다. 돌아와도 듣지 않는다.
#[test]
fn what_is_gone_is_not_kept_for_who_never_read_it() {
    let mut room = open(None);
    let [first, mut second] = playing(&mut room);
    let Kept { serial, plans } = plan(1);
    let held = Arc::downgrade(&plans);
    press(&mut room, keep(&first, &Kept { serial, plans }));
    hand(&mut room, &first, &corps(&[old(A)]), 2);
    press(&mut room, keep(&first, &plan(2)));
    second.got();
    assert!(held.upgrade().is_some(), "아직 읽지 않았다");
    let gone = Order::DissolveCorps { army: old(A) };
    assert_eq!(order(&mut room, &mut second, gone), Ok(()));
    tick(&mut room);
    let works = Handed {
        works: true,
        ..Handed::default()
    };
    hand(&mut room, &first, &works, 2);
    second.got();
    assert!(held.upgrade().is_none(), "다음 것을 받을 때 잊는다");

    let gone = Order::DissolveCorps { army: old(B) };
    assert_eq!(order(&mut room, &mut second, gone), Ok(()));
    tick(&mut room);
    let mut second = return_as(&mut room, &second, 7, "ben");
    let mut got = heard(&mut second);
    got.retain(|m| matches!(m, Heard::Handed(_)));
    assert_eq!(got, [Heard::Handed(vec![])], "생산만 듣는다");
}

/// 되풀이할 수 있는 무작위 수(splitmix64). 검사에서만 쓴다.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        usize::try_from((z ^ (z >> 31)) % u64::try_from(sides).unwrap()).unwrap()
    }
}

/// 몇 사람이 들어오고, 청하고, 받고, 넘기고, 인사참모를 정하고, 내보내고, 계획을 맡기고, 나가고, 끊기고, 돌아오고, 나라를 옮기고, 새 판을 연다. 어떤 차례로 섞여도
/// 방은 죽지 않고, 앉아 있는 사람이 마지막으로 들은 표는 새로 들어온 사람이 듣는 지금의 표와 같다.
#[test]
fn whatever_order_it_comes_in_the_room_lives() {
    const NAMES: [&str; 4] = ["ann", "ben", "cid", "dan"];
    for seed in 0..400 {
        let mut dice = Dice(seed);
        let mut room = open(None);
        let mut people: [Option<Client>; 4] = Default::default();
        let mut tokens = [const { String::new() }; 4];
        let mut tables: [Option<Charges>; 4] = Default::default();
        let mut did = Vec::new();
        for id in 1..=150 {
            let who = dice.roll(NAMES.len());
            let what = dice.roll(15);
            let number = u8::try_from(1 + dice.roll(5)).unwrap();
            did.push((who, what));
            let Some(client) = people[who].as_ref().map(|c| c.id) else {
                let faction = ["f1", "f1", "f1", "f2"][dice.roll(4)];
                let token = if what < 9 { &tokens[who] } else { "" };
                let (name, beside) = (NAMES[who], true);
                let asks = Hello {
                    id,
                    name,
                    faction,
                    token,
                    beside,
                };
                people[who] = Some(hello(&mut room, &asks));
                continue;
            };
            match what {
                0 => press(&mut room, Event::Quit { client }),
                1 | 2 => press(&mut room, Event::Leave { client }),
                3 | 4 => {
                    for request in 0..40 {
                        let accept = what == 3 || request % 2 == 0;
                        press(
                            &mut room,
                            Event::AnswerJoin {
                                client,
                                request,
                                accept,
                            },
                        );
                    }
                }
                5..=7 => {
                    let mut some = corps(&[[old(A)], [old(B)]][dice.roll(2)]);
                    some.works = dice.roll(2) == 0;
                    if dice.roll(3) == 0 {
                        some.divisions.insert(LOOSE);
                    }
                    let to = seat(number);
                    press(
                        &mut room,
                        Event::HandOver {
                            client,
                            what: some,
                            to,
                        },
                    );
                }
                8 => {
                    let number = u32::try_from(dice.roll(4)).unwrap();
                    press(&mut room, Event::ReadHandedOver { client, number });
                }
                9 => {
                    let plans = plan(u32::try_from(1 + dice.roll(200)).unwrap());
                    press(&mut room, keep(people[who].as_ref().unwrap(), &plans));
                }
                10 => press(&mut room, Event::Start { client }),
                13 => remove(&mut room, people[who].as_ref().unwrap(), number),
                14 => {
                    let named = (number != 1).then_some(number);
                    appoint(&mut room, people[who].as_ref().unwrap(), named);
                }
                11 => {
                    let faction = ["f1", "f2"][dice.roll(2)].into();
                    press(&mut room, Event::TakeFaction { client, faction });
                }
                _ if dice.roll(3) == 0 => press(&mut room, Event::Rematch { client }),
                _ => press_all_lost(&mut room),
            }
            if room.rematch_wanted() {
                room.rematch().unwrap();
                room.settle();
            } else if room.is_running() && dice.roll(3) == 0 {
                tick(&mut room);
            }
            for faction in room.unanswered() {
                room.turn_away_unanswered(faction);
            }
            for i in 0..NAMES.len() {
                let Some(client) = &mut people[i] else {
                    continue;
                };
                for message in client.got() {
                    match message {
                        Outgoing::Welcome { .. } => tables[i] = None,
                        Outgoing::Charges(charges) => tables[i] = Some(charges),
                        _ => {}
                    }
                }
                tokens[i].clone_from(&client.token);
                if client.is_closed() {
                    people[i] = None;
                    tables[i] = None;
                }
            }
        }
        // 첫 나라의 사람들이 들은 마지막 표는 서로 같다.
        let mut last = (0..NAMES.len()).filter_map(|i| {
            let token = &people[i].as_ref()?.token;
            let here = room.info().borrow().factions[0].clone();
            let seated = here.player.iter().chain(&here.partners);
            let seated = !token.is_empty() && seated.into_iter().any(|name| name == NAMES[i]);
            seated.then(|| tables[i].clone()).flatten()
        });
        if let Some(first) = last.next() {
            for other in last {
                assert_eq!(holders(&first), holders(&other), "{seed}: {did:?}");
                assert_eq!(names(&first), names(&other), "{seed}: {did:?}");
            }
        }
    }
}
