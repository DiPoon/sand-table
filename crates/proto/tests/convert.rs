//! 와이어를 한 번 오가도 뷰와 델타의 값이 그대로인가.
//!
//! 필드를 빠뜨리지 않는 것은 컴파일러가 지킨다(convert.rs의 맨 위 주석). 이 테스트는 값이
//! 제 칸으로 가는지를 본다: 모든 필드에 서로 다른, 0이 아닌 값을 넣어 오가게 한다.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

use std::path::Path;

use prost::Message as _;

use proto::convert::{
    delta_from_message, delta_message, order_from_message, order_message, snapshot_message,
    static_data, view_from_message,
};
use proto::{pb, staff as wire};
use sim::{
    ArmyId, Build, ByList, CommanderId, DivisionId, FactionId, Halt, Hold, Job, Membership, Order,
    ProvinceId, Send, SendId, Structure, UnitTypeId, Work, WorkId,
};
use staff::{Refusal, Task};
use view::{
    ArmyView, Delta, DivisionView, FactionView, OwnDetails, OwnProvince, ProvinceUpdate,
    ProvinceView, RailView, RemoveReason, Removed, SendUpdate, Stocked, View, Walked,
};

fn division(id: u32, own: bool) -> DivisionView {
    DivisionView {
        id: DivisionId(id),
        faction: FactionId::new(2).unwrap(),
        unit_type: UnitTypeId(3),
        name: format!("Division {id}"),
        province: ProvinceId(4),
        strength: 5,
        org: 6,
        retreating: true,
        own: own.then(|| OwnDetails {
            path: vec![ProvinceId(7), ProvinceId(8)],
            progress: 9,
            received: 23,
            army: Some(ArmyId(20)),
            halt: Some(if id.is_multiple_of(2) {
                Halt::Opposed
            } else {
                Halt::Organization
            }),
            entered_from: Some(ProvinceId(0)),
            raided: true,
        }),
    }
}

fn army(id: u32) -> ArmyView {
    ArmyView {
        id: ArmyId(id),
        name: format!("Army {id}"),
        commander: CommanderId::new(23).filter(|_| id.is_multiple_of(2)),
        founded: u64::from(id) + 40,
        place: 3,
    }
}

fn province(controller: u8) -> ProvinceView {
    ProvinceView {
        controller: FactionId::new(controller),
        visible: true,
        in_battle: true,
        factory: 9,
        hub: 4,
        own: (controller > 0).then_some(OwnProvince {
            factory_work: 61,
            hub_work: 62,
            stock: 1_234_567,
        }),
    }
}

fn rails() -> Vec<RailView> {
    let rail = |b, level, work| RailView {
        a: ProvinceId(0),
        b: ProvinceId(b),
        level,
        work,
    };
    // 짓는 것이 없는 것(0)과 볼 수 없는 것(없음)이 갈린다. 레벨 0은 짓는 중이거나 사라진 것이다.
    vec![
        rail(1, 3, Some(250)),
        rail(2, 3, Some(0)),
        rail(3, 2, None),
        rail(4, 0, Some(77)),
        RailView::gone(ProvinceId(0), ProvinceId(5)),
    ]
}

fn books(n: i64) -> FactionView {
    FactionView {
        potential: 4 * n,
        made: 3 * n,
        repaired: 2 * n,
        built: 5 * n,
        mustered: 6 * n,
        wasted: n,
        works: works(),
        sunk: vec![
            sim::Loss {
                at: ProvinceId(0),
                amount: 7 * n,
            },
            sim::Loss {
                at: ProvinceId(8),
                amount: 8 * n,
            },
        ],
    }
}

fn sends() -> Vec<Send> {
    let send = |id, path: [u32; 3], left, moved| Send {
        id: SendId(id),
        path: path.map(ProvinceId).to_vec(),
        left,
        moved,
        lost: moved / 2,
    };
    vec![send(51, [0, 1, 2], 52, 53), send(54, [3, 1, 0], 0, 55)]
}

fn works() -> Vec<Work> {
    let p = ProvinceId;
    let jobs = [
        Job::Factory { at: p(0), level: 2 },
        Job::Hub { at: p(3), level: 1 },
        Job::Rail {
            a: p(4),
            b: p(5),
            level: 3,
        },
        Job::Raise {
            at: p(6),
            unit_type: UnitTypeId(1),
            army: Some(ArmyId(7)),
            progress: 800,
        },
        Job::Raise {
            at: p(9),
            unit_type: UnitTypeId(0),
            army: None,
            progress: 0,
        },
        Job::Demolish {
            what: Structure::Factory(p(10)),
            ticks: 11,
        },
        Job::Demolish {
            what: Structure::Hub(p(0)),
            ticks: 0,
        },
        Job::Demolish {
            what: Structure::Rail(p(0), p(12)),
            ticks: 13,
        },
    ];
    let work = |(job, id): (Job, u32)| Work {
        id: WorkId(id),
        job,
        by: (id > 1).then_some(ByList {
            mark: 30 + id,
            aim: [(id > 2).then_some(p(4)), (id > 3).then_some(p(0))],
        }),
        touched: id == 3,
        hold: match id {
            2 => Hold::ByHand,
            3 => Hold::ByList(9),
            4 => Hold::LetGo,
            _ => Hold::None,
        },
        received: i64::from(id) * 10,
    };
    jobs.into_iter().zip(1..).map(work).collect()
}

#[test]
fn a_view_survives_the_wire() {
    let view = View {
        tick: 11,
        provinces: vec![province(1), province(0), province(2)],
        divisions: vec![division(12, true), division(13, false)],
        armies: vec![army(32), army(33)],
        rails: rails(),
        faction: books(35),
        sends: sends(),
        scores: vec![41, 42],
    };
    let bytes = snapshot_message(&view).encode_to_vec();
    let snapshot = pb::Snapshot::decode(&bytes[..]).unwrap();
    assert_eq!(view_from_message(&snapshot).unwrap(), view);
    let mut broken = snapshot;
    broken.armies[0].commander = 70_000;
    assert!(view_from_message(&broken).is_err());
}

#[test]
fn a_delta_survives_the_wire() {
    let delta = Delta {
        tick: 14,
        provinces: vec![ProvinceUpdate {
            id: ProvinceId(15),
            view: province(1),
        }],
        stocked: vec![
            Stocked {
                id: ProvinceId(0),
                stock: u32::MAX,
            },
            Stocked {
                id: ProvinceId(24),
                stock: 0,
            },
        ],
        walked: vec![
            Walked {
                division: DivisionId(25),
                progress: 26,
            },
            Walked {
                division: DivisionId(27),
                progress: u32::MAX,
            },
        ],
        dissolved: vec![ArmyId(21), ArmyId(22)],
        divisions: vec![division(16, true), division(17, false)],
        removed: vec![
            Removed {
                division: DivisionId(18),
                reason: RemoveReason::Destroyed,
            },
            Removed {
                division: DivisionId(19),
                reason: RemoveReason::OutOfSight,
            },
        ],
        armies: vec![army(34)],
        rails: rails(),
        faction: Some(books(36)),
        // 처음 보이는 것은 길과 함께, 전부터 있던 것은 길 없이 간다.
        sends: vec![
            SendUpdate {
                id: SendId(56),
                path: Some(vec![ProvinceId(0), ProvinceId(57)]),
                left: 58,
                moved: 0,
                lost: 0,
            },
            SendUpdate {
                id: SendId(59),
                path: None,
                left: 60,
                moved: 61,
                lost: 62,
            },
        ],
        finished_sends: vec![SendId(62), SendId(63)],
        scores: Some(vec![43, 44]),
    };
    assert_eq!(delta_from_message(&delta_message(&delta)).unwrap(), delta);
    // 장부가 그대로인 델타에는 진영 부분이 없다. 0이 된 것과 가린다.
    let quiet = Delta {
        faction: None,
        scores: None,
        ..delta
    };
    let message = delta_message(&quiet);
    assert!(message.faction.is_none() && message.scores.is_empty());
    assert_eq!(delta_from_message(&message).unwrap(), quiet);
    let empty = Delta {
        faction: Some(books(0)),
        ..quiet
    };
    let message = delta_message(&empty);
    assert!(message.faction.is_some());
    assert_eq!(delta_from_message(&message).unwrap(), empty);
}

/// 짝인 두 줄의 길이가 다르면 어느 숫자가 누구의 것인지 알 수 없다. 어느 쪽이 길든 거부한다.
#[test]
fn rows_of_different_lengths_are_refused() {
    let rows = |walked: &[u32], progress: &[u32], stocked: &[u32], stock: &[u32]| {
        delta_from_message(&pb::Delta {
            walked: walked.to_vec(),
            progress: progress.to_vec(),
            stocked: stocked.to_vec(),
            stock: stock.to_vec(),
            ..Default::default()
        })
    };
    assert!(rows(&[1, 2], &[3, 4], &[5], &[6]).is_ok());
    assert!(rows(&[1, 2], &[3], &[], &[]).is_err());
    assert!(rows(&[1], &[3, 4], &[], &[]).is_err());
    assert!(rows(&[], &[], &[5, 6], &[7]).is_err());
    assert!(rows(&[], &[], &[5], &[7, 8]).is_err());
}

#[test]
fn a_foreign_division_carries_no_private_fields() {
    let message = snapshot_message(&View {
        tick: 1,
        provinces: Vec::new(),
        divisions: vec![division(1, false)],
        armies: Vec::new(),
        rails: Vec::new(),
        faction: books(1),
        sends: Vec::new(),
        scores: Vec::new(),
    });
    let d = &message.divisions[0];
    assert!(!d.own && d.path.is_empty() && d.progress == 0);
    assert!(d.army == 0 && d.halt == 0 && d.entered_from.is_none() && d.received == 0);
}

#[test]
fn a_march_comes_off_the_wire() {
    for afresh in [false, true] {
        let command = pb::Command {
            client_seq: 1,
            cmd: Some(pb::command::Cmd::MarchDivision(pb::MarchDivision {
                division_id: 2,
                path: vec![3, 0],
                afresh,
            })),
        };
        assert_eq!(
            order_from_message(&command),
            Some(Order::March {
                division: DivisionId(2),
                path: vec![ProvinceId(3), ProvinceId(0)],
                afresh,
            })
        );
    }
    let empty = pb::Command {
        client_seq: 1,
        cmd: None,
    };
    assert_eq!(order_from_message(&empty), None);
}

/// 화면이 참모에게 주는 명령을 실제 protobuf 바이트까지 왕복시킨다.
#[test]
fn the_orders_of_the_plan_survive_the_wire() {
    use staff::Order;
    let p = ProvinceId;
    let army = ArmyId(9);
    let orders = [
        Order::Move {
            division: DivisionId(16),
            destination: p(0),
        },
        Order::MoveNext {
            division: DivisionId(17),
            destination: p(18),
        },
        Order::Recall {
            division: DivisionId(18),
        },
        Order::AssignShips {
            ships: vec![DivisionId(25), DivisionId(26)],
            fleet: Some(9),
        },
        Order::AssignShips {
            ships: vec![DivisionId(27)],
            fleet: None,
        },
        Order::MoveFleet {
            fleet: 2,
            destination: p(21),
        },
        Order::MoveFleetNext {
            fleet: 3,
            destination: p(22),
        },
        Order::RecallFleet { fleet: 4 },
        Order::WatchFleet { fleet: 4, on: true },
        Order::Chase {
            ships: vec![DivisionId(3), DivisionId(5)],
            prey: vec![DivisionId(9)],
            at: p(22),
        },
        Order::Escort {
            ships: vec![DivisionId(3), DivisionId(5)],
            troops: vec![DivisionId(8)],
            to: p(4),
        },
        Order::WatchFleet {
            fleet: 4,
            on: false,
        },
        Order::Queue {
            order_id: 1,
            army: ArmyId(1),
            task: Task::Front(p(0)),
        },
        Order::Queue {
            order_id: 2,
            army: ArmyId(4),
            task: Task::Destroy(p(5)),
        },
        Order::Queue {
            order_id: 3,
            army: ArmyId(6),
            task: Task::Occupy(vec![p(7), p(8)]),
        },
        Order::Replace {
            army,
            order_id: u64::MAX,
            task: Task::Occupy(vec![]),
        },
        Order::Start { army },
        Order::Stop { army },
        Order::Cancel { army },
        Order::MoveArmy {
            army,
            destination: p(0),
        },
        Order::MoveArmyNext {
            army,
            destination: p(20),
        },
        Order::CreateField { army },
        Order::DisbandField { army },
        Order::AttachCorps {
            army,
            field: Some(ArmyId(32)),
        },
        Order::AttachCorps { army, field: None },
        Order::AssignSector {
            army,
            province: p(0),
            corps: Some(ArmyId(10)),
        },
        Order::AssignSector {
            army,
            province: p(12),
            corps: None,
        },
        Order::Assign {
            divisions: vec![DivisionId(21), DivisionId(22)],
            to: Membership::Corps(ArmyId(16).since(0)),
        },
        Order::Assign {
            divisions: vec![DivisionId(23)],
            to: Membership::New,
        },
        Order::Assign {
            divisions: vec![DivisionId(24)],
            to: Membership::Independent,
        },
        Order::Rally {
            province: p(0),
            on: true,
        },
        Order::Rally {
            province: p(13),
            on: false,
        },
        Order::ForbidWaters {
            waters: vec![p(3), p(13)],
            on: true,
        },
        Order::ForbidWaters {
            waters: vec![],
            on: false,
        },
        Order::Favor { army, on: true },
        Order::Favor { army, on: false },
        Order::DissolveCorps {
            army: army.since(0),
        },
        Order::Receive { army, on: true },
        Order::Receive { army, on: false },
    ];
    for order in orders {
        let bytes = wire::staff_order_message(&order).encode_to_vec();
        let message = pb::StaffOrder::decode(&bytes[..]).unwrap();
        assert_eq!(wire::order_from_message(&message), Some(order));
    }
}

#[test]
fn malformed_orders_of_the_plan_are_refused() {
    use pb::staff_order::Order as Wire;
    let refused = |order| {
        let message = pb::StaffOrder { order };
        assert_eq!(wire::order_from_message(&message), None, "{message:?}");
    };
    refused(None);
    let queue = |task| {
        Some(Wire::QueueOrder(pb::QueueOrder {
            army_id: 1,
            order_id: 1,
            task,
        }))
    };
    refused(queue(None));
    refused(Some(Wire::ReplaceOrder(pb::ReplaceOrder {
        army_id: 1,
        order_id: 1,
        task: None,
    })));
    // 종류가 없거나 모르는 것이거나, 전선과 섬멸에 칸이 하나가 아니다.
    for (kind, provinces) in [
        (0, vec![0]),
        (5, vec![1]),
        (1, vec![]),
        (1, vec![1, 2]),
        (2, vec![]),
        (2, vec![1, 2]),
    ] {
        refused(queue(Some(pb::Task { kind, provinces })));
    }
}

/// 서버로 가는 명령을 실제 protobuf 바이트까지 왕복시킨다.
#[test]
fn commands_survive_the_wire() {
    let p = ProvinceId;
    let orders = [
        Order::SetCommander {
            army: ArmyId(12).since(0),
            commander: CommanderId::new(13),
        },
        Order::SetCommander {
            army: ArmyId(14).since(0),
            commander: None,
        },
        Order::DissolveCorps {
            army: ArmyId(15).since(0),
        },
        Order::Build {
            facility: Build::Factory,
            provinces: vec![p(0), p(3)],
            level: 4,
            by: None,
        },
        Order::Build {
            facility: Build::Hub,
            provinces: vec![p(5)],
            level: 1,
            by: None,
        },
        Order::BuildRail {
            route: vec![p(7), p(0), p(2)],
            level: 2,
            by: None,
        },
        Order::Raise {
            at: p(0),
            unit_type: UnitTypeId(2),
            army: Some(ArmyId(3).since(0)),
            count: 5,
            by: None,
        },
        Order::Raise {
            at: p(1),
            unit_type: UnitTypeId(0),
            army: None,
            count: 1,
            by: None,
        },
        Order::PauseWorks {
            works: vec![WorkId(1), WorkId(4)],
            paused: true,
            by: None,
        },
        Order::PauseWorks {
            works: vec![WorkId(1)],
            paused: false,
            by: None,
        },
        Order::CancelWorks {
            works: vec![WorkId(9)],
            by: None,
        },
        Order::Send {
            path: vec![p(0), p(11), p(12)],
            amount: 13_000,
        },
        Order::CancelSends {
            sends: vec![SendId(14), SendId(15)],
        },
        Order::Demolish {
            facility: Build::Factory,
            provinces: vec![p(0), p(17)],
        },
        Order::Demolish {
            facility: Build::Hub,
            provinces: vec![p(18)],
        },
        Order::DemolishRail {
            route: vec![p(19), p(0)],
        },
        Order::Surrender,
        Order::March {
            division: DivisionId(25),
            path: vec![p(26), p(0)],
            afresh: true,
        },
        Order::Halt {
            division: DivisionId(27),
        },
        Order::Assign {
            divisions: vec![DivisionId(21), DivisionId(22)],
            to: Membership::Corps(ArmyId(16).since(0)),
        },
        Order::Assign {
            divisions: vec![DivisionId(23)],
            to: Membership::New,
        },
        Order::Assign {
            divisions: vec![DivisionId(24)],
            to: Membership::Independent,
        },
    ];
    for order in orders {
        let command = pb::Command {
            client_seq: 1,
            cmd: Some(order_message(&order)),
        };
        let bytes = command.encode_to_vec();
        let message = pb::Command::decode(&bytes[..]).unwrap();
        assert_eq!(order_from_message(&message), Some(order));
    }
}

#[test]
fn malformed_commands_are_refused() {
    let commander = pb::Command {
        client_seq: 1,
        cmd: Some(pb::command::Cmd::SetCommander(pb::SetCommander {
            army_id: 1,
            commander: 70_000,
            army_founded: 0,
        })),
    };
    assert_eq!(order_from_message(&commander), None);
    // 새 군단을 만들면서 있는 군단을 가리킬 수는 없다.
    let both = pb::Command {
        client_seq: 1,
        cmd: Some(pb::command::Cmd::AssignDivisions(pb::AssignDivisions {
            division_ids: vec![1],
            army_id: 1,
            new_corps: true,
            army_founded: 0,
        })),
    };
    assert_eq!(order_from_message(&both), None);
    // 비어 있거나 폭을 넘는 값은 다른 뜻으로 읽지 않는다.
    use pb::command::Cmd;
    let one = |facility, level| pb::Build {
        facility,
        provinces: vec![1],
        level,
        by_list: None,
    };
    let aims = |aim| pb::BuildRail {
        route: vec![1, 2],
        level: 1,
        by_list: Some(pb::ByList { mark: 1, aim }),
    };
    assert!(
        order_from_message(&pb::Command {
            client_seq: 1,
            cmd: Some(Cmd::BuildRail(aims(vec![1, 2]))),
        })
        .is_some()
    );
    for cmd in [
        Cmd::Build(one(0, 1)),
        Cmd::Build(one(1, 256)),
        Cmd::BuildRail(aims(vec![1, 2, 3])),
        Cmd::Raise(pb::Raise {
            province: 1,
            unit_type: 0,
            army_id: 0,
            count: 256,
            army_founded: 0,
            by_list: None,
        }),
        Cmd::Demolish(pb::Demolish {
            facility: 0,
            provinces: vec![1],
        }),
    ] {
        let command = pb::Command {
            client_seq: 1,
            cmd: Some(cmd),
        };
        assert_eq!(order_from_message(&command), None, "{command:?}");
    }
}

/// 서버가 거부하는 까닭과 참모가 거부하는 까닭은 같은 번호표를 쓴다. 이름과 번호가 스키마와 같아야 한다.
#[test]
fn reasons_agree_with_the_schema() {
    use sim::RejectReason as R;
    for reason in [
        R::Malformed,
        R::NotYourDivision,
        R::DivisionRetreating,
        R::UnknownProvince,
        R::QueueFull,
        R::MatchNotStarted,
        R::NotYourArmy,
        R::UnknownCommander,
        R::CorpsFull,
        R::InvalidSite,
        R::MaxLevel,
        R::InvalidRoute,
        R::NoHub,
        R::NoPort,
        R::UnknownWork,
        R::WorksFull,
        R::MatchOver,
        R::SendsFull,
        R::UnknownSend,
    ] {
        let wire = pb::RejectReason::try_from(i32::from(reason.code())).unwrap();
        assert_eq!(wire.as_str_name(), format!("REJECT_REASON_{reason}"));
    }
    for (refusal, name) in [
        (Refusal::NotYourDivision, "NOT_YOUR_DIVISION"),
        (Refusal::DivisionRetreating, "DIVISION_RETREATING"),
        (Refusal::UnknownProvince, "UNKNOWN_PROVINCE"),
        (Refusal::NoPath, "NO_PATH"),
        (Refusal::NotYourArmy, "NOT_YOUR_ARMY"),
        (Refusal::InvalidLine, "INVALID_LINE"),
        (Refusal::InvalidTarget, "INVALID_TARGET"),
        (Refusal::PlanFull, "PLAN_FULL"),
        (Refusal::NoObjective, "NO_OBJECTIVE"),
        (Refusal::Persistent, "PERSISTENT"),
        (Refusal::InvalidFormation, "INVALID_FORMATION"),
        (Refusal::StaleOrder, "STALE_ORDER"),
        (Refusal::CorpsFull, "CORPS_FULL"),
    ] {
        let wire = wire::refusal_message(refusal);
        assert_eq!(wire.as_str_name(), format!("REJECT_REASON_{name}"));
    }
}

/// 시작할 때의 것과 항복의 기준: 시나리오에 적힌 그대로다.
#[test]
fn the_start_of_each_faction() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let world = data::load(&dir, "europe").unwrap();
    let message = static_data(&world);
    assert_eq!(message.surrender_below, 200);
    assert_eq!(
        static_data(&data::load(&dir, "duel").unwrap()).surrender_below,
        0,
        "기준이 없는 판"
    );
    let owner = |p: &pb::Province| p.start_controller;
    let owners = world.initial_control.iter();
    assert!(
        message
            .provinces
            .iter()
            .map(owner)
            .eq(owners.map(|f| f.map_or(0, |f| u32::from(f.get()))))
    );
    for (number, faction) in (1..).zip(&message.factions) {
        let mine = message.provinces.iter().zip(&world.provinces);
        let mine: Vec<_> = mine.filter(|(p, _)| owner(p) == number).collect();
        let levels: u32 = mine.iter().map(|(_, p)| u32::from(p.factory)).sum();
        let divisions = world.initial_divisions.iter();
        let divisions = divisions.filter(|d| u32::from(d.faction.get()) == number);
        // 군함은 사단이 아니다.
        let divisions = divisions.filter(|d| !world.unit_type(d.unit_type).naval);
        assert!(levels > 0, "{}", faction.name);
        assert_eq!(
            (
                usize::try_from(faction.start_provinces).unwrap(),
                faction.start_factory_levels,
                usize::try_from(faction.start_divisions).unwrap(),
            ),
            (mine.len(), levels, divisions.count()),
            "{}",
            faction.name
        );
    }
}

/// 정적 데이터: 간선은 한 번씩, 강의 번호는 와이어의 약속대로.
#[test]
fn the_static_data_of_the_generated_map() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let mut world = data::load(&dir, "generated").unwrap();
    assert_eq!(static_data(&world).time_limit, 0, "제한 시간이 없다");
    world.time_limit = Some(77);
    let bytes = static_data(&world).encode_to_vec();
    let message = pb::StaticData::decode(&bytes[..]).unwrap();
    let mesh = world.geometry.as_ref().unwrap();
    let wire = message.geometry.as_ref().unwrap();
    assert_eq!(wire.spacing, mesh.spacing);
    assert!(
        wire.vertices
            .iter()
            .map(|p| [p.x, p.y])
            .eq(mesh.vertices.iter().copied())
    );
    assert!(
        message
            .provinces
            .iter()
            .map(|p| &p.polygon)
            .eq(&mesh.polygons)
    );
    assert_eq!(message.data_hash, world.data_hash().0.to_vec());
    assert_eq!(message.max_queued, world.rules.operations.max_queued);
    assert_eq!(message.time_limit, 77);
    assert_eq!(message.provinces.len(), world.provinces.len());
    assert_eq!(message.terrains.len(), world.terrains.len());
    assert_eq!(message.unit_types.len(), world.unit_types.len());
    let economy = message.economy.as_ref().unwrap();
    let rules = &world.rules.economy;
    assert_eq!(economy.factory_output, rules.factory_output);
    assert_eq!(economy.hub_storage, rules.hub_storage);
    assert_eq!(economy.rail_capacity, rules.rail_capacity);
    assert_eq!(
        (
            economy.cell_storage,
            economy.road_capacity,
            economy.demolish_ticks,
            economy.max_send,
        ),
        (
            rules.cell_storage,
            rules.road_capacity,
            rules.demolish_ticks,
            rules.max_send,
        )
    );
    assert_eq!(
        [economy.max_sends, economy.max_route].map(|n| usize::try_from(n).unwrap()),
        [rules.max_sends, rules.max_route]
    );
    assert_eq!(message.factions.len(), world.factions.len());
    // 지휘관은 키의 사전순이고, 와이어의 번호는 칸 번호 + 1이다.
    assert_eq!(message.commanders.len(), world.commanders.len());
    let first_of_each: Vec<_> = message.commanders.iter().step_by(3).collect();
    let given = first_of_each.iter().map(|c| {
        let numbers = (c.attack_bonus, c.defense_bonus);
        (c.key.as_str(), c.stance(), numbers)
    });
    assert_eq!(
        given.collect::<Vec<_>>(),
        [
            ("aggressive_1", pb::Stance::Aggressive, (60, 0)),
            ("balanced_1", pb::Stance::Balanced, (30, 25)),
            ("careful_1", pb::Stance::Cautious, (0, 50)),
        ]
    );
    // 모르는 성향을 균형으로 읽지 않는다.
    for stance in [0, 4] {
        let mut broken = message.clone();
        broken.commanders[1].stance = stance;
        assert!(proto::staff::map_from_message(&broken).is_err(), "{stance}");
    }

    let edge_ends: usize = world.provinces.iter().map(|p| p.edges.len()).sum();
    assert_eq!(message.edges.len() * 2, edge_ends);
    assert!(message.edges.iter().all(|e| e.a < e.b));
    assert!(message.edges.iter().any(|e| e.river != 0));
    // 강의 번호가 제 값인지, 간선마다 대조한다(작은 강 1, 큰 강 2, 없음 0).
    let (mut small, mut large) = (0, 0);
    for wire in &message.edges {
        let edge = world
            .edge(sim::ProvinceId(wire.a), sim::ProvinceId(wire.b))
            .unwrap();
        let river = match edge.river {
            None => 0,
            Some(sim::River::Small) => 1,
            Some(sim::River::Large) => 2,
        };
        assert_eq!(wire.river, river, "river of {}-{}", wire.a, wire.b);
        assert_eq!(wire.distance, edge.distance);
        match river {
            1 => small += 1,
            2 => large += 1,
            _ => {}
        }
    }
    assert!(
        small > 0 && large > 0,
        "both river sizes appear: {small} small, {large} large"
    );

    for (faction, wire) in world.factions.iter().zip(&message.factions) {
        assert_eq!((&wire.key, &wire.name), (&faction.key, &faction.name));
    }
    for (index, province) in world.provinces.iter().enumerate() {
        assert_eq!(message.provinces[index].key, province.key);
    }
}

/// 다각형이 없는 지도(격자)에서는 경계를 싣지 않는다.
#[test]
fn the_static_data_without_geometry() {
    let message = static_data(&sim::testkit::grid(4, 3, 2, 4));
    assert!(message.geometry.is_none());
    assert!(message.provinces.iter().all(|p| p.polygon.is_empty()));
    assert_eq!(message.factions.len(), 2);
}
