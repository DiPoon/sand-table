//! 참모의 타입과 와이어 메시지 사이의 변환(operations.md §8).
//!
//! 참모는 접속하는 쪽에서 돈다. 지도는 서버가 `Welcome`에 실어 준 정적 데이터에서 만들고, 화면과는
//! `staff.proto`의 메시지로 말한다. 필드를 빠뜨리지 않는 방법은 [`crate::convert`]와 같다.

use sim::{ArmyId, DivisionId, FactionId, Hash, Membership, ModeThreshold, ProvinceId, UnitTypeId};
use staff::{
    Army, DestroyKind, Division, Map, Mission, Order, Place, Refusal, Road, Rules, Staff, Stance,
    Task, UnitType, Wait,
};

use crate::convert::{WireError, ids, order_message, provinces};
use crate::pb;

// ---- 지도 ----

/// 서버가 준 정적 데이터에서 참모의 지도를 만든다. 서버의 세계에서 바로 만든 것([`Map::of`])과 같다.
pub fn map_from_message(message: &pb::StaticData) -> Result<Map, WireError> {
    let operations = message
        .operations
        .as_ref()
        .ok_or(WireError("static data without operation rules"))?;
    let data_hash = message.data_hash.as_slice().try_into();
    let terrain = |p: u32| {
        let terrain = message.provinces.get(index(p)).map(|p| index(p.terrain));
        terrain
            .and_then(|t| message.terrains.get(t))
            .ok_or(WireError("unknown province or terrain"))
    };
    let mut places = Vec::with_capacity(message.provinces.len());
    for id in 0..message.provinces.len() {
        let id = u32::try_from(id).map_err(|_| WireError("too many provinces"))?;
        places.push(Place {
            passable: terrain(id)?.passable,
            roads: Vec::new(),
        });
    }
    // 간선은 한 번만 실려 온다. 양쪽 칸에 하나씩 놓는다.
    for edge in &message.edges {
        for (from, to) in [(edge.a, edge.b), (edge.b, edge.a)] {
            let into = terrain(to)?;
            let cost = into
                .passable
                .then(|| edge.distance.checked_mul(into.move_cost))
                .map(|cost| cost.filter(|&c| c > 0).ok_or(WireError("edge cost")))
                .transpose()?;
            let place = places.get_mut(index(from));
            place
                .ok_or(WireError("unknown province"))?
                .roads
                .push(Road {
                    to: ProvinceId(to),
                    cost,
                });
        }
    }
    for place in &mut places {
        place.roads.sort_unstable_by_key(|road| road.to);
    }
    let mut unit_types = Vec::new();
    for unit in &message.unit_types {
        if unit.max_strength <= 0 || unit.max_org <= 0 {
            return Err(WireError("unit type without strength"));
        }
        unit_types.push(UnitType {
            max_strength: unit.max_strength,
            max_org: unit.max_org,
        });
    }
    let modes: Vec<_> = operations
        .thresholds
        .iter()
        .map(
            |&pb::Threshold {
                 min_org,
                 min_strength,
             }| ModeThreshold {
                min_org,
                min_strength,
            },
        )
        .collect();
    Ok(Map {
        data_hash: Hash(data_hash.map_err(|_| WireError("data hash"))?),
        provinces: places,
        // 수도는 1을 더해 온다.
        capitals: message
            .factions
            .iter()
            .map(|f| f.capital.checked_sub(1).map(ProvinceId))
            .collect(),
        unit_types,
        rules: Rules {
            max_queued: message.max_queued,
            min_advance_org: operations.min_advance_org,
            vision_range: operations.vision_range,
            modes: modes
                .try_into()
                .map_err(|_| WireError("thresholds of the stances"))?,
        },
    })
}

fn index(id: u32) -> usize {
    ProvinceId(id).index()
}

/// 뷰가 이 지도의 것인가. 맞지 않는 뷰를 참모에게 보이면 멈추므로 먼저 본다.
pub fn fits(map: &Map, view: &view::View) -> bool {
    let known = |p: &ProvinceId| p.index() < map.provinces.len();
    let faction = |f: &FactionId| f.index() < map.capitals.len();
    let unit = |u: &UnitTypeId| u.index() < map.unit_types.len();
    view.provinces.len() == map.provinces.len()
        && view
            .provinces
            .iter()
            .all(|p| p.controller.as_ref().is_none_or(faction))
        && view.divisions.iter().all(|d| {
            known(&d.province)
                && faction(&d.faction)
                && unit(&d.unit_type)
                && d.own.as_ref().is_none_or(|own| {
                    own.path.iter().all(known) && own.entered_from.as_ref().is_none_or(known)
                })
        })
}

// ---- 계획을 고치는 명령 ----

/// 와이어의 명령을 참모의 명령으로. 종류가 없거나 값이 맞지 않으면 `None`이다.
pub fn order_from_message(message: &pb::StaffOrder) -> Option<Order> {
    use pb::staff_order::Order as Wire;
    let field = |id: u32| (id != 0).then_some(ArmyId(id));
    Some(match message.order.as_ref()? {
        Wire::MoveDivision(pb::MoveDivision {
            division_id,
            destination,
            append,
        }) => {
            let (division, destination) = (DivisionId(*division_id), ProvinceId(*destination));
            match append {
                true => Order::MoveNext {
                    division,
                    destination,
                },
                false => Order::Move {
                    division,
                    destination,
                },
            }
        }
        Wire::QueueOrder(pb::QueueOrder {
            army_id,
            task,
            order_id,
        }) => Order::Queue {
            army: ArmyId(*army_id),
            order_id: *order_id,
            task: task_from_message(task.as_ref()?)?,
        },
        Wire::ReplaceOrder(pb::ReplaceOrder {
            army_id,
            task,
            order_id,
        }) => Order::Replace {
            army: ArmyId(*army_id),
            order_id: *order_id,
            task: task_from_message(task.as_ref()?)?,
        },
        Wire::StartOperations(pb::StartOperations { army_id }) => Order::Start {
            army: ArmyId(*army_id),
        },
        Wire::StopOperations(pb::StopOperations { army_id }) => Order::Stop {
            army: ArmyId(*army_id),
        },
        Wire::CancelOrders(pb::CancelOrders { army_id }) => Order::Cancel {
            army: ArmyId(*army_id),
        },
        Wire::MoveArmy(pb::MoveArmy {
            army_id,
            destination,
            append,
        }) => {
            let (army, destination) = (ArmyId(*army_id), ProvinceId(*destination));
            match append {
                true => Order::MoveArmyNext { army, destination },
                false => Order::MoveArmy { army, destination },
            }
        }
        Wire::CreateField(pb::CreateField { army_id }) => Order::CreateField {
            army: ArmyId(*army_id),
        },
        Wire::DisbandField(pb::DisbandField { army_id }) => Order::DisbandField {
            army: ArmyId(*army_id),
        },
        Wire::AttachCorps(pb::AttachCorps { army_id, field: to }) => Order::AttachCorps {
            army: ArmyId(*army_id),
            field: field(*to),
        },
        Wire::AssignSector(pb::AssignSector {
            army_id,
            province,
            corps,
        }) => Order::AssignSector {
            army: ArmyId(*army_id),
            province: ProvinceId(*province),
            corps: field(*corps),
        },
        Wire::AssignDivisions(pb::AssignDivisions {
            division_ids,
            army_id,
            new_corps,
        }) => Order::Assign {
            divisions: division_ids.iter().copied().map(DivisionId).collect(),
            to: match (*new_corps, *army_id) {
                (true, 0) => Membership::New,
                (true, _) => return None,
                (false, 0) => Membership::Independent,
                (false, army) => Membership::Corps(ArmyId(army)),
            },
        },
        Wire::SetStance(pb::SetStance { army_id, stance }) => Order::SetStance {
            army: ArmyId(*army_id),
            stance: match pb::Stance::try_from(*stance).ok()? {
                pb::Stance::Unspecified => return None,
                pb::Stance::Cautious => Stance::Cautious,
                pb::Stance::Balanced => Stance::Balanced,
                pb::Stance::Aggressive => Stance::Aggressive,
            },
        },
    })
}

/// 참모의 명령을 와이어의 명령으로. [`order_from_message`]의 반대다.
pub fn staff_order_message(order: &Order) -> pb::StaffOrder {
    use pb::staff_order::Order as Wire;
    let number = |id: &Option<ArmyId>| id.map_or(0, |id| id.0);
    pb::StaffOrder {
        order: Some(match order {
            Order::Move {
                division,
                destination,
            } => Wire::MoveDivision(pb::MoveDivision {
                division_id: division.0,
                destination: destination.0,
                append: false,
            }),
            Order::MoveNext {
                division,
                destination,
            } => Wire::MoveDivision(pb::MoveDivision {
                division_id: division.0,
                destination: destination.0,
                append: true,
            }),
            Order::Queue {
                army,
                order_id,
                task,
            } => Wire::QueueOrder(pb::QueueOrder {
                army_id: army.0,
                task: Some(task_message(task)),
                order_id: *order_id,
            }),
            Order::Replace {
                army,
                order_id,
                task,
            } => Wire::ReplaceOrder(pb::ReplaceOrder {
                army_id: army.0,
                task: Some(task_message(task)),
                order_id: *order_id,
            }),
            Order::Start { army } => Wire::StartOperations(pb::StartOperations { army_id: army.0 }),
            Order::Stop { army } => Wire::StopOperations(pb::StopOperations { army_id: army.0 }),
            Order::Cancel { army } => Wire::CancelOrders(pb::CancelOrders { army_id: army.0 }),
            Order::MoveArmy { army, destination } => Wire::MoveArmy(pb::MoveArmy {
                army_id: army.0,
                destination: destination.0,
                append: false,
            }),
            Order::MoveArmyNext { army, destination } => Wire::MoveArmy(pb::MoveArmy {
                army_id: army.0,
                destination: destination.0,
                append: true,
            }),
            Order::CreateField { army } => Wire::CreateField(pb::CreateField { army_id: army.0 }),
            Order::DisbandField { army } => {
                Wire::DisbandField(pb::DisbandField { army_id: army.0 })
            }
            Order::AttachCorps { army, field } => Wire::AttachCorps(pb::AttachCorps {
                army_id: army.0,
                field: number(field),
            }),
            Order::AssignSector {
                army,
                province,
                corps,
            } => Wire::AssignSector(pb::AssignSector {
                army_id: army.0,
                province: province.0,
                corps: number(corps),
            }),
            Order::Assign { divisions, to } => Wire::AssignDivisions(pb::AssignDivisions {
                division_ids: divisions.iter().map(|d| d.0).collect(),
                army_id: match to {
                    Membership::Corps(army) => army.0,
                    Membership::Independent | Membership::New => 0,
                },
                new_corps: *to == Membership::New,
            }),
            Order::SetStance { army, stance } => Wire::SetStance(pb::SetStance {
                army_id: army.0,
                stance: i32::from(stance_message(*stance)),
            }),
        }),
    }
}

fn stance_message(stance: Stance) -> pb::Stance {
    match stance {
        Stance::Cautious => pb::Stance::Cautious,
        Stance::Balanced => pb::Stance::Balanced,
        Stance::Aggressive => pb::Stance::Aggressive,
    }
}

fn task_message(task: &Task) -> pb::Task {
    use pb::MissionKind as Kind;
    let (kind, provinces, expected_kind, area_hash) = match task {
        Task::Front(point) => (pb::TaskKind::Front, vec![point.0], Kind::Unspecified, None),
        Task::Occupy(area) => (pb::TaskKind::Occupy, ids(area), Kind::Unspecified, None),
        Task::Destroy {
            point,
            kind,
            area_hash,
        } => {
            let kind = match kind {
                DestroyKind::Sweep => Kind::Sweep,
                DestroyKind::Pocket => Kind::Pocket,
                DestroyKind::Mainland => Kind::Mainland,
            };
            (pb::TaskKind::Destroy, vec![point.0], kind, Some(*area_hash))
        }
    };
    pb::Task {
        kind: i32::from(kind),
        provinces,
        expected_kind: i32::from(expected_kind),
        area_hash,
    }
}

/// 섬멸에는 클릭 지점, 유형과 영역 확인 값이 모두 필요하다.
fn task_from_message(message: &pb::Task) -> Option<Task> {
    use pb::MissionKind as Kind;
    let pb::Task {
        kind,
        provinces: cells,
        expected_kind,
        area_hash,
    } = message;
    let expected = Kind::try_from(*expected_kind).ok()?;
    match (
        pb::TaskKind::try_from(*kind).ok()?,
        cells.as_slice(),
        expected,
        *area_hash,
    ) {
        (pb::TaskKind::Front, &[point], Kind::Unspecified, None) => {
            Some(Task::Front(ProvinceId(point)))
        }
        (pb::TaskKind::Occupy, cells, Kind::Unspecified, None) => {
            Some(Task::Occupy(provinces(cells)))
        }
        (pb::TaskKind::Destroy, &[point], kind, Some(area_hash)) => Some(Task::Destroy {
            point: ProvinceId(point),
            kind: match kind {
                Kind::Sweep => DestroyKind::Sweep,
                Kind::Pocket => DestroyKind::Pocket,
                Kind::Mainland => DestroyKind::Mainland,
                _ => return None,
            },
            area_hash,
        }),
        _ => None,
    }
}

/// 계획을 고치지 못한 까닭. 서버가 거부하는 까닭과 같은 번호를 쓴다.
pub fn refusal_message(refusal: Refusal) -> pb::RejectReason {
    use pb::RejectReason as Wire;
    match refusal {
        Refusal::NotYourDivision => Wire::NotYourDivision,
        Refusal::DivisionRetreating => Wire::DivisionRetreating,
        Refusal::UnknownProvince => Wire::UnknownProvince,
        Refusal::NoPath => Wire::NoPath,
        Refusal::NotYourArmy => Wire::NotYourArmy,
        Refusal::InvalidLine => Wire::InvalidLine,
        Refusal::InvalidTarget => Wire::InvalidTarget,
        Refusal::PlanFull => Wire::PlanFull,
        Refusal::NoObjective => Wire::NoObjective,
        Refusal::Persistent => Wire::Persistent,
        Refusal::InvalidFormation => Wire::InvalidFormation,
        Refusal::StaleOrder => Wire::StaleOrder,
        Refusal::TargetChanged => Wire::TargetChanged,
        Refusal::CorpsFull => Wire::CorpsFull,
    }
}

// ---- 참모가 내는 것 ----

/// 서버로 보낼 명령들.
pub fn commands_message(orders: &[sim::Order]) -> pb::StaffCommands {
    let command = |order| pb::Command {
        client_seq: 0, // 보내는 쪽이 붙인다
        cmd: Some(order_message(order)),
    };
    pb::StaffCommands {
        commands: orders.iter().map(command).collect(),
    }
}

/// 화면이 그릴 계획 전부.
pub fn plan_message(staff: &mut Staff) -> pb::StaffPlan {
    let resting = staff.resting();
    pb::StaffPlan {
        armies: staff.armies().map(army_message).collect(),
        divisions: staff
            .divisions()
            .iter()
            .map(|d| division_message(d, resting.binary_search(&d.id).is_ok()))
            .collect(),
    }
}

fn army_message(army: &Army) -> pb::ArmyPlan {
    let sectors = |shares: &[(ProvinceId, ArmyId)]| {
        let sector = |&(p, corps): &(ProvinceId, ArmyId)| pb::Sector {
            province: p.0,
            corps: corps.0,
        };
        shares.iter().map(sector).collect()
    };
    pb::ArmyPlan {
        id: army.id.0,
        name: army.name.clone(),
        field: army.field,
        parent: army.parent.map_or(0, |p| p.0),
        stance: i32::from(stance_message(army.stance)),
        queue: army.queue.iter().map(mission_message).collect(),
        order_ids: army.order_ids.clone(),
        last_order_id: army.last_order_id,
        running: army.running,
        wait: i32::from(wait_message(army.wait)),
        destination: army.destination.map(|p| p.0),
        waypoints: ids(&army.waypoints),
        pins: sectors(&army.pins),
        sectors: sectors(&army.sectors),
        sweep_lost: army.sweep_lost,
    }
}

fn division_message(division: &Division, resting: bool) -> pb::DivisionPlan {
    pb::DivisionPlan {
        id: division.id.0,
        path: division.path.iter().map(|p| p.0).collect(),
        waypoints: ids(&division.waypoints),
        post: division.post.map(|p| p.0),
        resting,
    }
}

fn wait_message(wait: Option<Wait>) -> pb::Wait {
    match wait {
        None => pb::Wait::Unspecified,
        Some(Wait::Start) => pb::Wait::Start,
        Some(Wait::Paused) => pb::Wait::Paused,
        Some(Wait::Failed) => pb::Wait::Failed,
        Some(Wait::NoPath) => pb::Wait::NoPath,
        Some(Wait::NoDivisions) => pb::Wait::NoDivisions,
        Some(Wait::Partial) => pb::Wait::Partial,
        Some(Wait::Recovering) => pb::Wait::Recovering,
        Some(Wait::NoTargets) => pb::Wait::NoTargets,
    }
}

fn mission_message(mission: &Mission) -> pb::Mission {
    use pb::MissionKind as Kind;
    let (kind, targets, territory, borders) = match mission {
        Mission::Front(edges) => (Kind::Front, &[][..], &[][..], edges.as_slice()),
        Mission::Occupy(area) => (Kind::Occupy, area.as_slice(), &[][..], &[][..]),
        Mission::Sweep { territory, targets } => (
            Kind::Sweep,
            targets.as_slice(),
            territory.as_slice(),
            &[][..],
        ),
        Mission::Pocket(area) => (Kind::Pocket, area.as_slice(), &[][..], &[][..]),
        Mission::Mainland(area) => (Kind::Mainland, area.as_slice(), &[][..], &[][..]),
        Mission::Breached => (Kind::Breached, &[][..], &[][..], &[][..]),
    };
    let border = |&(friendly, hostile): &(ProvinceId, ProvinceId)| pb::Border {
        friendly: friendly.0,
        hostile: hostile.0,
    };
    pb::Mission {
        kind: i32::from(kind),
        targets: ids(targets),
        territory: ids(territory),
        borders: borders.iter().map(border).collect(),
    }
}
