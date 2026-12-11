//! 와이어를 한 번 오가도 뷰와 델타의 값이 그대로인가.
//!
//! 필드를 빠뜨리지 않는 것은 컴파일러가 지킨다(convert.rs의 맨 위 주석). 이 테스트는 값이
//! 제 칸으로 가는지를 본다: 모든 필드에 서로 다른, 0이 아닌 값을 넣어 오가게 한다.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

use std::path::Path;

use proto::convert::{
    delta_from_message, delta_message, order_from_message, order_message, snapshot_message,
    static_data, view_from_message,
};
use proto::pb;
use sim::{
    ArmyId, CommanderId, DivisionId, Execution, FactionId, Mode, Order, ProvinceId, UnitTypeId,
};
use view::{
    ArmyView, Delta, DivisionView, FactionView, OwnDetails, ProvinceUpdate, ProvinceView,
    RemoveReason, Removed, View,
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
            supply: 10,
            army: Some(ArmyId(20)),
            post: Some(ProvinceId(21)),
            planning: 22,
            manpower: 35,
            equipment: vec![36, 37, 38],
        }),
    }
}

fn army(id: u32, executing: Execution, mode: Mode) -> ArmyView {
    let p = ProvinceId;
    ArmyView {
        id: ArmyId(id),
        name: format!("Army {id}"),
        commander: CommanderId::new(23),
        executing,
        mode,
        ready_tick: 24,
        front: vec![p(25), p(26)],
        offensives: vec![vec![p(27)], vec![p(28), p(29)]],
        fallback: vec![p(30), p(31)],
    }
}

fn reserves() -> FactionView {
    FactionView {
        manpower: 39,
        stockpile: vec![40, 41, 42],
    }
}

fn province(controller: u8) -> ProvinceView {
    ProvinceView {
        controller: FactionId::new(controller),
        visible: true,
        in_battle: true,
    }
}

#[test]
fn a_view_survives_the_wire() {
    let view = View {
        tick: 11,
        provinces: vec![province(1), province(0), province(2)],
        divisions: vec![division(12, true), division(13, false)],
        armies: vec![
            army(32, Execution::Offensive, Mode::Careful),
            army(33, Execution::Fallback, Mode::Aggressive),
        ],
        faction: reserves(),
    };
    assert_eq!(view_from_message(&snapshot_message(&view)).unwrap(), view);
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
        armies: vec![army(34, Execution::Hold, Mode::Balanced)],
        faction: Some(reserves()),
    };
    assert_eq!(delta_from_message(&delta_message(&delta)).unwrap(), delta);
    // 풀과 비축이 그대로인 델타에는 진영 부분이 없다. 0과 가린다.
    let quiet = Delta {
        faction: None,
        ..delta
    };
    let message = delta_message(&quiet);
    assert!(message.faction.is_none());
    assert_eq!(delta_from_message(&message).unwrap(), quiet);
    let empty = Delta {
        faction: Some(FactionView {
            manpower: 0,
            stockpile: vec![0, 0, 0],
        }),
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
        faction: reserves(),
    });
    let d = &message.divisions[0];
    assert!(!d.own && d.path.is_empty() && d.progress == 0 && d.supply == 0);
    assert!(d.army == 0 && !d.has_post && d.post == 0 && d.planning == 0);
    assert!(d.manpower == 0 && d.equipment.is_empty());
}

#[test]
fn a_move_order_comes_off_the_wire() {
    let command = pb::Command {
        client_seq: 1,
        cmd: Some(pb::command::Cmd::MoveDivision(pb::MoveDivision {
            division_id: 2,
            destination: 3,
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

/// 군에 내리는 명령 다섯이 와이어를 오간다. 실행과 실행 방식의 `UNSPECIFIED`나 모르는 값,
/// 지휘관 번호의 폭을 넘는 값은 해석할 수 없는 명령이다.
#[test]
fn operation_orders_survive_the_wire() {
    let p = ProvinceId;
    let orders = [
        Order::SetFrontLine {
            army: ArmyId(1),
            provinces: vec![p(2), p(3)],
        },
        Order::SetOffensiveLines {
            army: ArmyId(4),
            lines: vec![vec![p(5)], vec![p(6), p(7)]],
        },
        Order::SetFallbackLine {
            army: ArmyId(8),
            provinces: vec![p(9), p(10)],
        },
        Order::SetExecution {
            army: ArmyId(11),
            executing: Execution::Fallback,
            mode: Mode::Careful,
        },
        Order::SetCommander {
            army: ArmyId(12),
            commander: CommanderId::new(13),
        },
        Order::SetCommander {
            army: ArmyId(14),
            commander: None,
        },
    ];
    for order in orders {
        let command = pb::Command {
            client_seq: 1,
            cmd: Some(order_message(&order)),
        };
        assert_eq!(order_from_message(&command), Some(order));
    }
    let execution = |executing, mode| pb::Command {
        client_seq: 1,
        cmd: Some(pb::command::Cmd::SetExecution(pb::SetExecution {
            army_id: 1,
            executing,
            mode,
        })),
    };
    assert_eq!(order_from_message(&execution(0, 1)), None);
    assert_eq!(order_from_message(&execution(1, 0)), None);
    assert_eq!(order_from_message(&execution(9, 1)), None);
    assert!(order_from_message(&execution(1, 1)).is_some());
    let commander = pb::Command {
        client_seq: 1,
        cmd: Some(pb::command::Cmd::SetCommander(pb::SetCommander {
            army_id: 1,
            commander: 70_000,
        })),
    };
    assert_eq!(order_from_message(&commander), None);
}

/// 정적 데이터: 간선은 한 번씩, 주와 수도의 번호는 와이어의 약속대로.
#[test]
fn the_static_data_of_the_generated_map() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let world = data::load(&dir, "generated").unwrap();
    let message = static_data(&world);
    assert_eq!(message.data_hash, world.data_hash().0.to_vec());
    assert_eq!(message.provinces.len(), world.provinces.len());
    assert_eq!(message.terrains.len(), world.terrains.len());
    assert_eq!(message.unit_types.len(), world.unit_types.len());
    assert_eq!(message.states.len(), world.regions.len());
    assert_eq!(message.factions.len(), world.factions.len());
    // 장비 종류와 종류의 정원(m2-plan.md §8.2). 정원의 목록은 장비 종류 번호 순이다.
    let equipment: Vec<(&str, i64)> = message
        .equipment
        .iter()
        .map(|e| (e.key.as_str(), e.weight))
        .collect();
    assert_eq!(
        equipment,
        [("artillery", 10), ("small_arms", 1), ("tanks", 25)]
    );
    assert_eq!(message.equipment[1].name, "Small Arms");
    for (unit, wire) in world.unit_types.iter().zip(&message.unit_types) {
        assert_eq!(wire.manpower, unit.manpower, "{}", unit.key);
        assert_eq!(wire.equipment, unit.equipment, "{}", unit.key);
    }
    let breakthrough = message
        .unit_types
        .iter()
        .find(|u| u.key == "breakthrough")
        .unwrap();
    assert_eq!(
        (breakthrough.manpower, breakthrough.equipment.as_slice()),
        (9000, &[144, 700, 0][..])
    );
    // 정적 데이터는 모든 진영에 간다. 진영의 처음 풀과 비축은 싣지 않는다(Faction 메시지에
    // 그 필드가 없다). 자기 진영의 것은 뷰의 FactionView로 간다.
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
    // 강과 철도의 번호가 제 값인지, 간선마다 대조한다(작은 강 1, 큰 강 2, 없음 0).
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
        assert_eq!(wire.rail, edge.rail.map_or(0, u32::from));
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
    assert!(message.edges.iter().any(|e| e.rail != 0));

    for (faction, wire) in world.factions.iter().zip(&message.factions) {
        let capital = faction.capital.unwrap();
        assert_eq!(wire.capital, capital.0 + 1, "capital is sent as ID + 1");
    }
    for (index, province) in world.provinces.iter().enumerate() {
        let wire = &message.provinces[index];
        assert_eq!(wire.key, province.key);
        assert_eq!(
            wire.state,
            province.region.map_or(0, |r| u32::from(r.get()))
        );
        assert_eq!(wire.vp, province.victory_points);
    }
    for (region, wire) in world.regions.iter().zip(&message.states) {
        assert_eq!(wire.capital, region.capital.0);
        assert_eq!(wire.manpower, region.manpower);
    }
}

/// 주도 수도도 없는 세계(격자)는 주를 보내지 않고, 수도는 0("없음")이다. 수도가 프로빈스 0이면
/// 와이어에는 1이 간다: 0은 "없음"의 자리라서 번호에 1을 더해 보낸다(`proto/sandtable/v1/sandtable.proto`).
#[test]
fn the_static_data_without_states_or_capitals() {
    let mut world = sim::testkit::grid(4, 3, 2, 4);
    assert!(world.regions.is_empty());
    let message = static_data(&world);
    assert!(message.states.is_empty());
    assert_eq!(message.factions.len(), 2);
    assert!(message.factions.iter().all(|f| f.capital == 0));
    assert!(message.provinces.iter().all(|p| p.state == 0));

    world.factions[0].capital = Some(ProvinceId(0));
    world.factions[1].capital = Some(ProvinceId(7));
    let capitals: Vec<u32> = static_data(&world)
        .factions
        .iter()
        .map(|f| f.capital)
        .collect();
    assert_eq!(capitals, [1, 8]);
}
