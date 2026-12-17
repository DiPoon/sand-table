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
use proto::pb;
use sim::{
    ArmyId, Build, Claimant, CommanderId, DivisionId, FactionId, Halt, Job, Membership, Mission,
    Order, ProvinceId, Shortage, Task, UnitTypeId, Wait, Work, WorkId,
};
use view::{
    ArmyView, Delta, DivisionView, FactionView, OwnDetails, OwnProvince, ProvinceUpdate,
    ProvinceView, RailView, RemoveReason, Removed, View,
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
            waypoints: vec![ProvinceId(10), ProvinceId(0)],
            progress: 9,
            supply: 10,
            shortage: Some(if id.is_multiple_of(2) {
                Shortage::Rail
            } else {
                Shortage::NoHub
            }),
            received: 23,
            army: Some(ArmyId(20)),
            post: Some(ProvinceId(21)),
            planning: 22,
            halt: Some(if id.is_multiple_of(2) {
                Halt::Opposed
            } else {
                Halt::Organization
            }),
            entered_from: Some(ProvinceId(0)),
        }),
    }
}

fn army(id: u32, wait: Option<Wait>) -> ArmyView {
    let p = ProvinceId;
    ArmyView {
        id: ArmyId(id),
        name: format!("Army {id}"),
        commander: CommanderId::new(23),
        ready_tick: 24,
        field: id % 2 == 1,
        dissolved: id == 34,
        parent: (id == 32).then_some(ArmyId(33)),
        destination: (id == 32).then_some(p(0)),
        waypoints: vec![p(14), p(0)],
        pins: vec![(p(21), ArmyId(22))],
        sectors: vec![(p(0), ArmyId(24)), (p(21), ArmyId(25))],
        sweep_lost: id == 33,
        last_order_id: u64::MAX,
        order_ids: vec![2, 3, 5, 7, 11, u64::MAX],
        queue: vec![
            Mission::Front(vec![(p(25), p(26)), (p(25), p(27))]),
            Mission::Mainland(vec![p(2), p(15)]),
            Mission::Pocket(vec![p(5)]),
            Mission::Breached,
            Mission::Sweep {
                territory: vec![p(0), p(8)],
                targets: vec![p(9)],
            },
            Mission::Occupy(vec![p(30), p(31)]),
        ],
        running: id % 2 == 1,
        wait,
    }
}

fn province(controller: u8) -> ProvinceView {
    ProvinceView {
        controller: FactionId::new(controller),
        visible: true,
        in_battle: true,
        factory: 9,
        hub: 4,
        // 프로빈스 0의 허브에 모이는 것과 모이지 않는 것이 와이어에서 갈린다.
        own: (controller > 0).then_some(OwnProvince {
            beyond: 63,
            factory_work: 61,
            hub_work: 62,
            stock: 1_234_567,
            load: 765,
            zone: (controller == 1).then_some(ProvinceId(0)),
            gathering: 750,
            delivery: 500,
        }),
    }
}

fn rails() -> Vec<RailView> {
    let rail = |b, level, flow, work| RailView {
        a: ProvinceId(0),
        b: ProvinceId(b),
        level,
        flow,
        work,
    };
    // 나르지 않는 것(0)과 볼 수 없는 것(없음)이 갈린다. 레벨 0은 짓는 중이거나 사라진 것이다.
    vec![
        rail(1, 3, Some(-4_321), Some(250)),
        rail(2, 3, Some(0), Some(0)),
        rail(3, 2, None, None),
        rail(4, 0, Some(0), Some(77)),
        RailView::gone(ProvinceId(0), ProvinceId(5)),
    ]
}

fn books(n: i64) -> FactionView {
    FactionView {
        potential: 4 * n,
        gathered: 3 * n,
        repaired: 2 * n,
        built: 5 * n,
        mustered: 6 * n,
        wasted: n,
        works: works(),
        order: vec![
            Claimant::Work(WorkId(2)),
            Claimant::Fighting,
            Claimant::Resting,
            Claimant::Raising,
            Claimant::Army(ArmyId(3)),
            Claimant::Hubs,
            Claimant::Rails,
            Claimant::Division(DivisionId(4)),
            Claimant::Factories,
        ],
    }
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
    ];
    let work = |(job, id): (Job, u32)| Work {
        id: WorkId(id),
        job,
        paused: id == 2,
        received: i64::from(id) * 10,
        shortage: (id == 3).then_some(Shortage::Throughput),
    };
    jobs.into_iter().zip(1..).map(work).collect()
}

#[test]
fn a_view_survives_the_wire() {
    let view = View {
        tick: 11,
        provinces: vec![province(1), province(0), province(2)],
        divisions: vec![division(12, true), division(13, false)],
        armies: vec![army(32, None), army(33, Some(Wait::NoPath))],
        rails: rails(),
        faction: books(35),
        scores: vec![41, 42],
    };
    let bytes = snapshot_message(&view).encode_to_vec();
    let snapshot = pb::Snapshot::decode(&bytes[..]).unwrap();
    assert_eq!(view_from_message(&snapshot).unwrap(), view);
    assert_eq!(snapshot.armies[0].destination, Some(0));
    assert_eq!(snapshot.armies[1].destination, None);
    for bad in [
        0,
        i32::from(pb::MissionKind::Occupy),
        i32::from(pb::MissionKind::Breached),
        99,
    ] {
        let mut broken = snapshot.clone();
        broken.armies[1].queue[0].kind = bad;
        assert!(view_from_message(&broken).is_err());
    }
    let mut broken = snapshot.clone();
    broken.armies[1].order_ids.pop();
    assert!(view_from_message(&broken).is_err());
    let mut broken = snapshot.clone();
    broken.armies[0].sectors[0].corps = 0;
    assert!(view_from_message(&broken).is_err());
    let mut broken = snapshot;
    broken.armies[1].wait = 99;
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
        armies: vec![army(34, Some(Wait::NoDivisions))],
        rails: rails(),
        faction: Some(books(36)),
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

#[test]
fn a_foreign_division_carries_no_private_fields() {
    let message = snapshot_message(&View {
        tick: 1,
        provinces: Vec::new(),
        divisions: vec![division(1, false)],
        armies: Vec::new(),
        rails: Vec::new(),
        faction: books(1),
        scores: Vec::new(),
    });
    let d = &message.divisions[0];
    assert!(!d.own && d.path.is_empty() && d.progress == 0 && d.supply == 0);
    assert!(d.army == 0 && !d.has_post && d.post == 0 && d.planning == 0);
    assert!(d.halt == 0 && d.entered_from.is_none() && d.shortage == 0 && d.received == 0);
}

#[test]
fn a_move_order_comes_off_the_wire() {
    let command = pb::Command {
        client_seq: 1,
        cmd: Some(pb::command::Cmd::MoveDivision(pb::MoveDivision {
            division_id: 2,
            destination: 3,
            append: false,
        })),
    };
    assert_eq!(
        order_from_message(&command),
        Some(Order::Move {
            division: DivisionId(2),
            destination: ProvinceId(3)
        })
    );
    let empty = pb::Command {
        client_seq: 1,
        cmd: None,
    };
    assert_eq!(order_from_message(&empty), None);
}

/// 작업 종류와 대기열의 명령을 실제 protobuf 바이트까지 왕복시킨다.
#[test]
fn operation_orders_survive_the_wire() {
    let p = ProvinceId;
    let orders = [
        Order::Queue {
            order_id: 1,
            army: ArmyId(1),
            task: Task::Front(p(0)),
        },
        Order::Queue {
            order_id: 2,
            army: ArmyId(4),
            task: Task::Destroy {
                point: p(5),
                kind: sim::DestroyKind::Pocket,
                area_hash: 0,
            },
        },
        Order::Queue {
            order_id: 3,
            army: ArmyId(6),
            task: Task::Occupy(vec![p(7), p(8)]),
        },
        Order::Replace {
            army: ArmyId(9),
            order_id: 1,
            task: Task::Occupy(vec![]),
        },
        Order::Replace {
            army: ArmyId(9),
            order_id: u64::MAX,
            task: Task::Destroy {
                point: p(0),
                kind: sim::DestroyKind::Sweep,
                area_hash: u64::MAX,
            },
        },
        Order::MoveArmy {
            army: ArmyId(9),
            destination: p(0),
        },
        Order::Stop { army: ArmyId(10) },
        Order::CreateField { army: ArmyId(10) },
        Order::DisbandField { army: ArmyId(32) },
        Order::AttachCorps {
            army: ArmyId(10),
            field: Some(ArmyId(32)),
        },
        Order::AttachCorps {
            army: ArmyId(10),
            field: None,
        },
        Order::AssignSector {
            army: ArmyId(32),
            province: p(0),
            corps: Some(ArmyId(10)),
        },
        Order::AssignSector {
            army: ArmyId(32),
            province: p(12),
            corps: None,
        },
        Order::Start { army: ArmyId(11) },
        Order::SetCommander {
            army: ArmyId(12),
            commander: CommanderId::new(13),
        },
        Order::SetCommander {
            army: ArmyId(14),
            commander: None,
        },
        Order::CancelOrders { army: ArmyId(15) },
        Order::MoveNext {
            division: DivisionId(17),
            destination: p(18),
        },
        Order::MoveArmyNext {
            army: ArmyId(19),
            destination: p(20),
        },
        Order::Build {
            facility: Build::Factory,
            provinces: vec![p(0), p(3)],
            level: 4,
        },
        Order::Build {
            facility: Build::Hub,
            provinces: vec![p(5)],
            level: 1,
        },
        Order::BuildRail {
            route: vec![p(7), p(0), p(2)],
            level: 2,
        },
        Order::Raise {
            at: p(0),
            unit_type: UnitTypeId(2),
            army: Some(ArmyId(3)),
            count: 5,
        },
        Order::Raise {
            at: p(1),
            unit_type: UnitTypeId(0),
            army: None,
            count: 1,
        },
        Order::PauseWorks {
            works: vec![WorkId(1), WorkId(4)],
            paused: true,
        },
        Order::PauseWorks {
            works: vec![WorkId(1)],
            paused: false,
        },
        Order::CancelWorks {
            works: vec![WorkId(9)],
        },
        Order::Prioritize {
            who: Claimant::Army(ArmyId(2)),
            before: Some(Claimant::Raising),
        },
        Order::Prioritize {
            who: Claimant::Factories,
            before: None,
        },
        Order::ResetPriority { who: None },
        Order::ResetPriority {
            who: Some(Claimant::Division(DivisionId(8))),
        },
        Order::Surrender,
        Order::March {
            division: DivisionId(25),
            path: vec![p(26), p(0)],
        },
        Order::Halt {
            division: DivisionId(27),
        },
        Order::Assign {
            divisions: vec![DivisionId(21), DivisionId(22)],
            to: Membership::Corps(ArmyId(16)),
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
fn malformed_operation_orders_are_refused() {
    let queue = |task| pb::Command {
        client_seq: 1,
        cmd: Some(pb::command::Cmd::QueueOrder(pb::QueueOrder {
            army_id: 1,
            order_id: 1,
            task,
        })),
    };
    assert_eq!(order_from_message(&queue(None)), None);
    let replace = pb::Command {
        client_seq: 2,
        cmd: Some(pb::command::Cmd::ReplaceOrder(pb::ReplaceOrder {
            army_id: 1,
            order_id: 1,
            task: None,
        })),
    };
    assert_eq!(order_from_message(&replace), None);
    for (kind, provinces) in [
        (0, vec![0]),
        (5, vec![1]),
        (1, vec![]),
        (1, vec![1, 2]),
        (2, vec![]),
        (2, vec![0]),
        (2, vec![1, 2]),
    ] {
        assert_eq!(
            order_from_message(&queue(Some(pb::Task {
                kind,
                provinces,
                ..Default::default()
            }))),
            None
        );
    }
    for (kind, expected_kind, area_hash) in [
        (2, 0, Some(0)),
        (2, 4, None),
        (2, 1, Some(12)),
        (2, 6, Some(12)),
        (2, 98, Some(1)),
        (1, 4, None),
        (3, 0, Some(0)),
    ] {
        let task = pb::Task {
            kind,
            provinces: vec![1],
            expected_kind,
            area_hash,
        };
        assert_eq!(order_from_message(&queue(Some(task))), None);
    }
    let commander = pb::Command {
        client_seq: 1,
        cmd: Some(pb::command::Cmd::SetCommander(pb::SetCommander {
            army_id: 1,
            commander: 70_000,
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
        })),
    };
    assert_eq!(order_from_message(&both), None);
    // 비어 있거나 폭을 넘는 값은 다른 뜻으로 읽지 않는다.
    use pb::command::Cmd;
    let before = Some(pb::Claimant { kind: 0, id: 0 });
    let who = Some(pb::Claimant { kind: 1, id: 0 });
    let one = |facility, level| pb::Build {
        facility,
        provinces: vec![1],
        level,
    };
    for cmd in [
        Cmd::Build(one(0, 1)),
        Cmd::Build(one(1, 256)),
        Cmd::Raise(pb::Raise {
            province: 1,
            unit_type: 0,
            army_id: 0,
            count: 256,
        }),
        Cmd::Prioritize(pb::Prioritize { who: None, before }),
        Cmd::Prioritize(pb::Prioritize { who, before }),
        Cmd::ResetPriority(pb::ResetPriority { who: before }),
    ] {
        let command = pb::Command {
            client_seq: 1,
            cmd: Some(cmd),
        };
        assert_eq!(order_from_message(&command), None, "{command:?}");
    }
}

/// 서버가 보내는 거부 번호와 대기 사유를 클라이언트가 같은 이름으로 읽어야 한다.
#[test]
fn operation_codes_agree_with_the_schema() {
    use sim::RejectReason as R;
    for reason in [
        R::InvalidLine,
        R::UnknownCommander,
        R::InvalidTarget,
        R::PlanFull,
        R::NoObjective,
        R::Persistent,
        R::InvalidFormation,
        R::StaleOrder,
        R::TargetChanged,
    ] {
        let wire = pb::RejectReason::try_from(i32::from(reason.code())).unwrap();
        assert_eq!(wire.as_str_name(), format!("REJECT_REASON_{reason}"));
    }
    for wait in [
        Wait::Start,
        Wait::Paused,
        Wait::Failed,
        Wait::NoPath,
        Wait::NoDivisions,
        Wait::Partial,
        Wait::Recovering,
        Wait::NoTargets,
    ] {
        let value = army(33, Some(wait));
        let wire = proto::convert::army_view_message(&value);
        assert_eq!(wire.wait, i32::from(sim::codec::wait_code(Some(wait))));
        let delta = pb::Delta {
            armies: vec![wire],
            ..Default::default()
        };
        assert_eq!(delta_from_message(&delta).unwrap().armies, [value]);
    }
}

/// 정적 데이터: 간선은 한 번씩, 수도의 번호는 와이어의 약속대로.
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
    assert_eq!(economy.hub_throughput, rules.hub_throughput);
    assert_eq!(economy.rail_capacity, rules.rail_capacity);
    assert_eq!(message.factions.len(), world.factions.len());
    // 지휘관은 키의 사전순이고, 와이어의 번호는 칸 번호 + 1이다.
    let commanders: Vec<(&str, i64)> = message
        .commanders
        .iter()
        .map(|c| (c.key.as_str(), c.attack_bonus))
        .collect();
    assert_eq!(commanders, [("bold", 60), ("planner", 0), ("steady", 0)]);
    assert_eq!(message.commanders[2].defense_bonus, 50);
    assert_eq!(message.commanders[1].planning_max_bonus, 100);
    assert_eq!(message.commanders[0].planning_gain_bonus, 200);
    assert_eq!(message.commanders[0].mode_shift, -100);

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
        let capital = faction.capital.unwrap();
        assert_eq!(wire.capital, capital.0 + 1, "capital is sent as ID + 1");
    }
    for (index, province) in world.provinces.iter().enumerate() {
        let wire = &message.provinces[index];
        assert_eq!(wire.key, province.key);
        assert_eq!(wire.vp, province.victory_points);
    }
}

/// 수도가 없는 세계(격자)에서 수도는 0("없음")이다. 수도가 프로빈스 0이면
/// 와이어에는 1이 간다: 0은 "없음"의 자리라서 번호에 1을 더해 보낸다(`proto/sandtable/v1/sandtable.proto`).
#[test]
fn the_static_data_without_capitals() {
    let mut world = sim::testkit::grid(4, 3, 2, 4);
    let message = static_data(&world);
    assert!(message.geometry.is_none());
    assert!(message.provinces.iter().all(|p| p.polygon.is_empty()));
    assert_eq!(message.factions.len(), 2);
    assert!(message.factions.iter().all(|f| f.capital == 0));

    world.factions[0].capital = Some(ProvinceId(0));
    world.factions[1].capital = Some(ProvinceId(7));
    let capitals: Vec<u32> = static_data(&world)
        .factions
        .iter()
        .map(|f| f.capital)
        .collect();
    assert_eq!(capitals, [1, 8]);
}
