//! 참모의 타입과 와이어 메시지 사이의 변환(operations.md §8).
//!
//! 참모는 접속하는 쪽에서 돈다. 지도는 서버가 `Welcome`에 실어 준 정적 데이터에서 만들고, 화면과는
//! `staff.proto`의 메시지로 말한다. 필드를 빠뜨리지 않는 방법은 [`crate::convert`]와 같다.

use sim::{
    ArmyId, DivisionId, FactionId, Hash, Membership, ModeThreshold, ProvinceId, Stance, UnitTypeId,
    WorkId,
};
use staff::{
    Against, Army, Broken, CancelStage, Chase, Division, Economy, Ending, Escort, Fleet, Lack,
    Landed, Line, Map, Mission, Order, Parted, Parting, Place, ProductionList, Progress, Refusal,
    Road, Rules, Staff, Standing, Task, Unguarded, UnitType, Wait, Waits,
};

use crate::convert::{WireError, assign_message, dissolve_message, ids, order_message, provinces};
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
            sea: terrain(id)?.sea,
            lanes: Vec::new(),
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
    for lane in &message.lanes {
        for (from, to) in [(lane.a, lane.b), (lane.b, lane.a)] {
            let cost = lane.distance.checked_mul(terrain(to)?.move_cost);
            let cost = cost.filter(|&c| c > 0).ok_or(WireError("lane cost"))?;
            let place = places.get_mut(index(from));
            place
                .ok_or(WireError("unknown province"))?
                .lanes
                .push(Road {
                    to: ProvinceId(to),
                    cost: Some(cost),
                });
        }
    }
    for place in &mut places {
        place.roads.sort_unstable_by_key(|road| road.to);
        place.lanes.sort_unstable_by_key(|lane| lane.to);
    }
    let mut unit_types = Vec::new();
    for unit in &message.unit_types {
        if unit.max_strength <= 0 || unit.max_org <= 0 {
            return Err(WireError("unit type without strength"));
        }
        if unit.raise_cost <= 0 || unit.raise_pace <= 0 {
            return Err(WireError("unit type without a cost"));
        }
        if unit.speed <= 0 {
            return Err(WireError("unit type without a speed"));
        }
        unit_types.push(UnitType {
            naval: unit.naval,
            speed: unit.speed,
            max_strength: unit.max_strength,
            max_org: unit.max_org,
            defense: unit.defense,
            raise_cost: unit.raise_cost,
            raise_pace: unit.raise_pace,
        });
    }
    let economy = message
        .economy
        .as_ref()
        .ok_or(WireError("static data without economy rules"))?;
    if economy.factory_pace <= 0 || economy.hub_pace <= 0 || economy.rail_pace <= 0 {
        return Err(WireError("building without a pace"));
    }
    let naval = (message.naval.as_ref()).ok_or(WireError("static data without naval rules"))?;
    if naval.transport_speed <= 0 || naval.lane_capacity <= 0 {
        return Err(WireError("a sea that nothing crosses"));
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
        landmass: staff::landmasses(&places),
        waters: staff::waters(&places),
        provinces: places,
        factions: message.factions.len(),
        unit_types,
        rules: Rules {
            max_queued: message.max_queued,
            min_advance_org: operations.min_advance_org,
            vision_range: operations.vision_range,
            transport_speed: naval.transport_speed,
            lane_capacity: naval.lane_capacity,
            raid: naval.raid,
            modes: modes
                .try_into()
                .map_err(|_| WireError("thresholds of the stances"))?,
            commanders: message
                .commanders
                .iter()
                .map(|c| stance(c.stance).ok_or(WireError("stance of a commander")))
                .collect::<Result<_, _>>()?,
        },
        economy: Economy {
            factory_output: economy.factory_output.clone(),
            hub_storage: economy.hub_storage.clone(),
            cell_storage: economy.cell_storage,
            rail_capacity: economy.rail_capacity.clone(),
            road_capacity: economy.road_capacity,
            repair_cost: economy.repair_cost,
            max_sends: index(economy.max_sends),
            max_send: economy.max_send,
            max_route: index(economy.max_route),
            factory_cost: economy.factory_cost.clone(),
            factory_pace: economy.factory_pace,
            hub_cost: economy.hub_cost.clone(),
            hub_pace: economy.hub_pace,
            rail_cost: economy.rail_cost.clone(),
            rail_pace: economy.rail_pace,
        },
    })
}

fn index(id: u32) -> usize {
    ProvinceId(id).index()
}

/// 뷰가 이 지도의 것인가. 맞지 않는 뷰를 참모에게 보이면 멈추므로 먼저 본다.
pub fn fits(map: &Map, view: &view::View) -> bool {
    let known = |p: &ProvinceId| p.index() < map.provinces.len();
    let faction = |f: &FactionId| f.index() < map.factions;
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
        && view
            .sends
            .iter()
            .all(|s| s.path.len() > 1 && s.path.iter().all(known))
        && view.rails.iter().all(|r| known(&r.a) && known(&r.b))
        && view.faction.works.iter().all(|w| {
            let (a, b) = w.job.sites();
            let raised = match &w.job {
                sim::Job::Raise { unit_type, .. } => unit(unit_type),
                _ => true,
            };
            known(&a) && b.as_ref().is_none_or(known) && raised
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
        Wire::RecallDivision(pb::RecallDivision { division_id }) => Order::Recall {
            division: DivisionId(*division_id),
        },
        Wire::AssignShips(pb::AssignShips {
            division_ids,
            fleet,
        }) => Order::AssignShips {
            ships: division_ids.iter().copied().map(DivisionId).collect(),
            fleet: (*fleet != 0).then_some(*fleet),
        },
        &Wire::MoveFleet(pb::MoveFleet {
            fleet,
            destination,
            append,
        }) => {
            let destination = ProvinceId(destination);
            match append {
                true => Order::MoveFleetNext { fleet, destination },
                false => Order::MoveFleet { fleet, destination },
            }
        }
        &Wire::RecallFleet(pb::RecallFleet { fleet }) => Order::RecallFleet { fleet },
        &Wire::WatchFleet(pb::WatchFleet { fleet, on }) => Order::WatchFleet { fleet, on },
        Wire::ChaseShips(pb::ChaseShips {
            division_ids,
            prey,
            province,
        }) => Order::Chase {
            ships: division_ids.iter().copied().map(DivisionId).collect(),
            prey: prey.iter().copied().map(DivisionId).collect(),
            at: ProvinceId(*province),
        },
        Wire::EscortShips(pb::EscortShips {
            ships,
            troops,
            province,
        }) => Order::Escort {
            ships: ships.iter().copied().map(DivisionId).collect(),
            troops: troops.iter().copied().map(DivisionId).collect(),
            to: ProvinceId(*province),
        },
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
            army_founded,
        }) => Order::Assign {
            divisions: division_ids.iter().copied().map(DivisionId).collect(),
            to: match (*new_corps, *army_id) {
                (true, 0) => Membership::New,
                (true, _) => return None,
                (false, 0) => Membership::Independent,
                (false, army) => Membership::Corps(ArmyId(army).since(*army_founded)),
            },
        },
        Wire::SetProduction(pb::SetProduction { list }) => {
            Order::SetProduction(production_from_message(list.as_ref()?)?)
        }
        Wire::TakeWorks(pb::TakeWorks { work_ids }) => Order::TakeWorks {
            works: work_ids.iter().copied().map(WorkId).collect(),
        },
        Wire::RallyStock(pb::RallyStock { province, on }) => Order::Rally {
            province: ProvinceId(*province),
            on: *on,
        },
        Wire::ForbidWaters(pb::ForbidWaters { provinces, on }) => Order::ForbidWaters {
            waters: provinces.iter().copied().map(ProvinceId).collect(),
            on: *on,
        },
        Wire::DissolveCorps(pb::DissolveCorps {
            army_id,
            army_founded,
        }) => Order::DissolveCorps {
            army: ArmyId(*army_id).since(*army_founded),
        },
        Wire::ReceiveDivisions(pb::ReceiveDivisions { army_id, on }) => Order::Receive {
            army: ArmyId(*army_id),
            on: *on,
        },
        Wire::FavorCorps(pb::FavorCorps { army_id, on }) => Order::Favor {
            army: ArmyId(*army_id),
            on: *on,
        },
        Wire::DroppedCommand(pb::DroppedCommand { command }) => {
            Order::Dropped(crate::convert::order_from_message(command.as_ref()?)?)
        }
        Wire::CancelledWorks(pb::CancelledWorks {
            work_ids,
            stage,
            apply_tick,
        }) => Order::Cancelled {
            works: work_ids.iter().copied().map(WorkId).collect(),
            stage: match pb::CancelStage::try_from(*stage).ok()? {
                pb::CancelStage::Unspecified => return None,
                pb::CancelStage::Sent => CancelStage::Sent,
                pb::CancelStage::Accepted => CancelStage::Accepted(*apply_tick),
                pb::CancelStage::Refused => CancelStage::Refused,
            },
        },
    })
}

/// 목록의 줄과 값. 줄이 하나씩 다 있는지는 참모가 본다.
fn production_from_message(message: &pb::ProductionList) -> Option<ProductionList> {
    let pb::ProductionList {
        lines,
        stock,
        raise_type,
        per_corps,
        works,
    } = message;
    let line = |line: &pb::ProductionLine| {
        use pb::ProductionKind as Wire;
        let kind = match Wire::try_from(line.kind).ok()? {
            Wire::Unspecified => return None,
            Wire::Fighting => Line::Fighting,
            Wire::Resting => Line::Resting,
            Wire::Manual => Line::Manual,
            Wire::Front => Line::Front,
            Wire::Connect => Line::Connect,
            Wire::Rails => Line::Rails,
            Wire::Stock => Line::Stock,
            Wire::Factories => Line::Factories,
            Wire::Raise => Line::Raise,
        };
        Some((kind, line.on))
    };
    Some(ProductionList {
        lines: lines.iter().map(line).collect::<Option<_>>()?,
        stock: i64::from(*stock),
        raise: UnitTypeId(u16::try_from(*raise_type).ok()?),
        per_corps: Some(*per_corps).filter(|&n| n > 0),
        works: usize::try_from(*works).ok()?,
    })
}

fn line_message(line: Line) -> i32 {
    i32::from(match line {
        Line::Fighting => pb::ProductionKind::Fighting,
        Line::Resting => pb::ProductionKind::Resting,
        Line::Manual => pb::ProductionKind::Manual,
        Line::Front => pb::ProductionKind::Front,
        Line::Connect => pb::ProductionKind::Connect,
        Line::Rails => pb::ProductionKind::Rails,
        Line::Stock => pb::ProductionKind::Stock,
        Line::Factories => pb::ProductionKind::Factories,
        Line::Raise => pb::ProductionKind::Raise,
    })
}

fn production_message(list: &ProductionList) -> pb::ProductionList {
    let ProductionList {
        lines,
        stock,
        raise,
        per_corps,
        works,
    } = list;
    let line = |&(line, on): &(Line, bool)| pb::ProductionLine {
        kind: line_message(line),
        on,
    };
    pb::ProductionList {
        lines: lines.iter().map(line).collect(),
        stock: u32::try_from(*stock).unwrap_or(0),
        raise_type: u32::from(raise.0),
        per_corps: per_corps.unwrap_or(0),
        works: u32::try_from(*works).unwrap_or(0),
    }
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
            Order::AssignShips { ships, fleet } => Wire::AssignShips(pb::AssignShips {
                division_ids: ships.iter().map(|ship| ship.0).collect(),
                fleet: fleet.unwrap_or(0),
            }),
            &(Order::MoveFleet { fleet, destination }
            | Order::MoveFleetNext { fleet, destination }) => Wire::MoveFleet(pb::MoveFleet {
                fleet,
                destination: destination.0,
                append: matches!(order, Order::MoveFleetNext { .. }),
            }),
            &Order::RecallFleet { fleet } => Wire::RecallFleet(pb::RecallFleet { fleet }),
            &Order::WatchFleet { fleet, on } => Wire::WatchFleet(pb::WatchFleet { fleet, on }),
            Order::Chase { ships, prey, at } => Wire::ChaseShips(pb::ChaseShips {
                division_ids: ships.iter().map(|ship| ship.0).collect(),
                prey: prey.iter().map(|ship| ship.0).collect(),
                province: at.0,
            }),
            Order::Escort { ships, troops, to } => Wire::EscortShips(pb::EscortShips {
                ships: ships.iter().map(|ship| ship.0).collect(),
                troops: troops.iter().map(|id| id.0).collect(),
                province: to.0,
            }),
            Order::Recall { division } => Wire::RecallDivision(pb::RecallDivision {
                division_id: division.0,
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
            Order::Assign { divisions, to } => {
                Wire::AssignDivisions(assign_message(divisions, *to))
            }
            Order::SetProduction(list) => Wire::SetProduction(pb::SetProduction {
                list: Some(production_message(list)),
            }),
            Order::TakeWorks { works } => Wire::TakeWorks(pb::TakeWorks {
                work_ids: works.iter().map(|w| w.0).collect(),
            }),
            Order::Rally { province, on } => Wire::RallyStock(pb::RallyStock {
                province: province.0,
                on: *on,
            }),
            Order::ForbidWaters { waters, on } => Wire::ForbidWaters(pb::ForbidWaters {
                provinces: ids(waters),
                on: *on,
            }),
            Order::DissolveCorps { army } => Wire::DissolveCorps(dissolve_message(*army)),
            Order::Receive { army, on } => Wire::ReceiveDivisions(pb::ReceiveDivisions {
                army_id: army.0,
                on: *on,
            }),
            Order::Favor { army, on } => Wire::FavorCorps(pb::FavorCorps {
                army_id: army.0,
                on: *on,
            }),
            Order::Cancelled { works, stage } => {
                let (stage, apply_tick) = match *stage {
                    CancelStage::Sent => (pb::CancelStage::Sent, 0),
                    CancelStage::Accepted(tick) => (pb::CancelStage::Accepted, tick),
                    CancelStage::Refused => (pb::CancelStage::Refused, 0),
                };
                Wire::CancelledWorks(pb::CancelledWorks {
                    work_ids: works.iter().map(|w| w.0).collect(),
                    stage: i32::from(stage),
                    apply_tick,
                })
            }
            Order::Dropped(order) => Wire::DroppedCommand(pb::DroppedCommand {
                command: Some(pb::Command {
                    client_seq: 0,
                    cmd: Some(order_message(order)),
                }),
            }),
        }),
    }
}

/// 군단장의 성향. 모르는 값을 균형으로 읽지 않는다: 군단이 조용히 다르게 싸운다.
fn stance(stance: i32) -> Option<Stance> {
    match pb::Stance::try_from(stance).ok()? {
        pb::Stance::Unspecified => None,
        pb::Stance::Cautious => Some(Stance::Cautious),
        pb::Stance::Balanced => Some(Stance::Balanced),
        pb::Stance::Aggressive => Some(Stance::Aggressive),
    }
}

/// 플레이어가 지정한 작전.
pub fn task_message(task: &Task) -> pb::Task {
    let (kind, provinces) = match task {
        Task::Front(point) => (pb::TaskKind::Front, vec![point.0]),
        Task::Border(point) => (pb::TaskKind::Border, vec![point.0]),
        Task::Occupy(area) => (pb::TaskKind::Occupy, ids(area)),
        Task::Destroy(point) => (pb::TaskKind::Destroy, vec![point.0]),
    };
    pb::Task {
        kind: i32::from(kind),
        provinces,
    }
}

/// 와이어의 지정을 참모의 지정으로. 전선과 국경과 섬멸은 클릭한 칸 하나를 받고, 칸의 수가 종류와 맞지 않으면
/// `None`이다.
pub fn task_from_message(message: &pb::Task) -> Option<Task> {
    let pb::Task {
        kind,
        provinces: cells,
    } = message;
    match (pb::TaskKind::try_from(*kind).ok()?, cells.as_slice()) {
        (pb::TaskKind::Front, &[point]) => Some(Task::Front(ProvinceId(point))),
        (pb::TaskKind::Border, &[point]) => Some(Task::Border(ProvinceId(point))),
        (pb::TaskKind::Occupy, cells) => Some(Task::Occupy(provinces(cells))),
        (pb::TaskKind::Destroy, &[point]) => Some(Task::Destroy(ProvinceId(point))),
        _ => None,
    }
}

/// 계획을 고치지 못한 까닭. 서버가 거부하는 까닭과 같은 번호를 쓴다.
pub fn refusal_message(refusal: Refusal) -> pb::RejectReason {
    use pb::RejectReason as Wire;
    match refusal {
        Refusal::NotYourDivision => Wire::NotYourDivision,
        Refusal::DivisionRetreating => Wire::DivisionRetreating,
        Refusal::NotYourCharge => Wire::NotYourCharge,
        Refusal::UnknownProvince => Wire::UnknownProvince,
        Refusal::NoPath => Wire::NoPath,
        Refusal::NotYourArmy => Wire::NotYourArmy,
        Refusal::Stale => Wire::Stale,
        Refusal::InvalidLine => Wire::InvalidLine,
        Refusal::InvalidTarget => Wire::InvalidTarget,
        Refusal::PlanFull => Wire::PlanFull,
        Refusal::NoObjective => Wire::NoObjective,
        Refusal::Persistent => Wire::Persistent,
        Refusal::InvalidFormation => Wire::InvalidFormation,
        Refusal::StaleOrder => Wire::StaleOrder,
        Refusal::CorpsFull => Wire::CorpsFull,
        // 화면은 이런 목록을 만들지 않는다.
        Refusal::InvalidProduction => Wire::Malformed,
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
///
/// 한 나라를 여럿이 맡았으면 친구들의 군단이 하는 일도 들어 있다. 보이기만 하는 것이라 생산과 보급, 알림은 내 것만 넣는다.
/// 친구의 사단은 넣지 않는다: 되만든 참모는 같은 값의 자리를 친구와 다르게 고르기도 해서, 사단이 실제로 가는 곳과 다를 수 있다. 화면은
/// 계획이 없는 사단을 뷰에 있는 서버의 길로 그린다.
/// 야전군과 함대는 사람마다 1부터 세므로, 친구의 것은 자리마다 겹치지 않는 번호로 바꾼다. 이름은 그대로다.
pub fn plan_message(staff: &mut Staff) -> pb::StaffPlan {
    let mut plan = pb::StaffPlan {
        production: Some(production_plan(staff)),
        supply: Some(supply_plan(staff)),
        broken_escorts: staff.broken_escorts().iter().map(broken_message).collect(),
        landed_escorts: staff.landed_escorts().iter().map(landed_message).collect(),
        partings: staff.partings().iter().map(parting_message).collect(),
        ..operations_plan(staff)
    };
    let mut shared = false;
    for (seat, friend) in staff.friends() {
        shared = true;
        let mut theirs = operations_plan(friend);
        for army in &mut theirs.armies {
            if army.field {
                army.id += seat * FIELDS;
            } else if army.parent != 0 {
                army.parent += seat * FIELDS;
            }
        }
        for fleet in &mut theirs.fleets {
            fleet.number += seat * Fleet::MAX;
        }
        plan.armies.extend(theirs.armies);
        plan.fleets.extend(theirs.fleets);
        plan.chases.extend(theirs.chases);
        plan.escorts.extend(theirs.escorts);
    }
    if shared {
        plan.armies.sort_by_key(|army| army.id);
        plan.fleets.sort_by_key(|fleet| fleet.number);
        plan.chases.sort_by(|a, b| a.ships.cmp(&b.ships));
        plan.escorts.sort_by(|a, b| a.troops.cmp(&b.troops));
    }
    plan
}

/// 한 사람이 가질 수 있는 야전군의 수. 친구의 야전군에 다른 번호를 줄 때 쓴다.
const FIELDS: u32 = 9;
const _: () = assert!(Army::MAX_CORPS == 9);

/// 참모 하나가 맡은 군단과 사단과 함대가 하는 일.
fn operations_plan(staff: &mut Staff) -> pb::StaffPlan {
    let resting = staff.resting();
    let due = staff.due_ports();
    let uncalled = staff.uncalled();
    let unguarded = staff.unguarded().to_vec();
    pb::StaffPlan {
        armies: staff
            .armies()
            .map(|army| {
                let at = due.binary_search_by_key(&army.id, |(id, _)| *id);
                army_message(army, at.map_or(&[], |i| due[i].1.as_slice()))
            })
            .collect(),
        divisions: staff
            .divisions()
            .iter()
            .map(|d| pb::DivisionPlan {
                resting: resting.binary_search(&d.id).is_ok(),
                uncalled: uncalled.binary_search(&d.id).is_ok(),
                unguarded: unguarded.binary_search(&d.id).is_ok(),
                ..division_message(d)
            })
            .collect(),
        fleets: staff.fleets().iter().map(fleet_message).collect(),
        chases: staff.chases().iter().map(chase_message).collect(),
        escorts: staff.escorts().iter().map(escort_message).collect(),
        ..Default::default()
    }
}

fn landed_message(landed: &Landed) -> pb::LandedEscort {
    let Landed { ships, at } = landed;
    pb::LandedEscort {
        ships: ships.iter().map(|id| id.0).collect(),
        at: at.0,
    }
}

fn parting_message(parting: &Parting) -> pb::Parting {
    use pb::parting::What;
    let all = |ids: &[DivisionId]| ids.iter().map(|id| id.0).collect();
    let (what, divisions, army_id) = match &parting.what {
        Parted::Fleet(ships) => (What::Fleet, all(ships), 0),
        Parted::Escort(ids) => (What::Escort, all(ids), 0),
        Parted::Corps(army) => (What::Corps, Vec::new(), army.0),
    };
    pb::Parting {
        number: parting.number,
        what: what.into(),
        divisions,
        army_id,
    }
}

fn broken_message(broken: &Broken) -> pb::BrokenEscort {
    use pb::broken_escort::Reason;
    let Broken { troops, why } = broken;
    let reason = match why {
        Unguarded::Worn => Reason::Worn,
        Unguarded::SentAway => Reason::SentAway,
        Unguarded::NoWay => Reason::NoWay,
        Unguarded::LeftBehind => Reason::LeftBehind,
        Unguarded::ShoreLost => Reason::ShoreLost,
    };
    pb::BrokenEscort {
        troops: troops.iter().map(|id| id.0).collect(),
        reason: reason.into(),
    }
}

fn escort_message(escort: &Escort) -> pb::EscortPlan {
    let Escort {
        ships,
        troops,
        gather,
        waters,
        to,
        sailing,
    } = escort;
    pb::EscortPlan {
        ships: ships.iter().map(|ship| ship.0).collect(),
        troops: troops.iter().map(|id| id.0).collect(),
        gather: gather.0,
        waters: waters.0,
        to: to.0,
        sailing: *sailing,
    }
}

fn chase_message(chase: &Chase) -> pb::ChasePlan {
    let Chase {
        ships,
        prey,
        at,
        waits,
    } = chase;
    pb::ChasePlan {
        ships: ships.iter().map(|ship| ship.0).collect(),
        prey: prey.iter().map(|ship| ship.0).collect(),
        at: at.0,
        wait: waits.map(|Waits { since, beaten }| pb::chase_plan::Wait {
            until: since.saturating_add(Waits::TICKS),
            beaten,
        }),
    }
}

fn fleet_message(fleet: &Fleet) -> pb::FleetPlan {
    let Fleet {
        number,
        ships,
        watch,
    } = fleet;
    let watch = watch.as_ref().map(|watch| pb::WatchPlan {
        home: watch.home.0,
        reach: staff::WATCH_REACH,
        out: watch.out.map(|sortie| sortie.at.0),
        resting: watch.resting.iter().map(|ship| ship.0).collect(),
        outmatched: {
            let abroad = watch.outmatched.iter().filter(|o| o.at != watch.home);
            let mut seas: Vec<_> = abroad.map(|o| o.by.0).collect();
            seas.sort_unstable();
            seas.dedup();
            seas
        },
        barred: watch.outmatched.iter().any(|o| o.at == watch.home),
    });
    pb::FleetPlan {
        number: *number,
        ships: ships.iter().map(|ship| ship.0).collect(),
        watch,
    }
}

/// 자동 보급이 따르는 것과, 다 받지 못하는 까닭.
fn supply_plan(staff: &Staff) -> pb::SupplyPlan {
    let lacking = |id: u32, lack: Lack| pb::Lacking {
        id,
        why: i32::from(match lack {
            Lack::Empty => pb::Lack::Empty,
            Lack::Cut => pb::Lack::Cut,
            Lack::Narrow => pb::Lack::Narrow,
            Lack::Fighting => pb::Lack::Fighting,
            Lack::Coming => pb::Lack::Coming,
            Lack::Waiting => pb::Lack::Waiting,
            Lack::Raided => pb::Lack::Raided,
            Lack::Forbidden => pb::Lack::Forbidden,
        }),
    };
    let divisions = staff.lacking_divisions().iter();
    let works = staff.lacking_works().iter();
    let gathering = staff.gathering_ports().iter();
    pb::SupplyPlan {
        rally: ids(staff.rally()),
        favored: staff.favored().iter().map(|a| a.0).collect(),
        divisions: divisions.map(|&(id, lack)| lacking(id.0, lack)).collect(),
        works: works.map(|&(id, lack)| lacking(id.0, lack)).collect(),
        queued: ids(staff.queued()),
        pent: ids(staff.pent()),
        saving: ids(staff.saving()),
        walled: ids(staff.walled()),
        unpaid: ids(staff.unpaid()),
        shut: ids(staff.shut_ports()),
        forbidden: ids(staff.forbidden_waters()),
        severed: ids(staff.severed_ports()),
        gathering: gathering
            .map(|&(from, to)| pb::Gathering {
                from: from.0,
                to: to.0,
            })
            .collect(),
    }
}

fn progress_message(progress: Progress) -> i32 {
    i32::from(match progress {
        Progress::Off => pb::ProductionProgress::Unspecified,
        Progress::Met => pb::ProductionProgress::Met,
        Progress::Working => pb::ProductionProgress::Working,
        Progress::Saving => pb::ProductionProgress::Saving,
        Progress::Waiting => pb::ProductionProgress::Waiting,
        Progress::NoHub => pb::ProductionProgress::NoHub,
        Progress::Gathering => pb::ProductionProgress::Gathering,
        Progress::NoCorps => pb::ProductionProgress::NoCorps,
        Progress::NoFront => pb::ProductionProgress::NoFront,
        Progress::Crowded => pb::ProductionProgress::Crowded,
        Progress::GivenUp => pb::ProductionProgress::GivenUp,
        Progress::Barren => pb::ProductionProgress::Barren,
        Progress::Idle => pb::ProductionProgress::Idle,
    })
}

/// 자동 생산 목록과, 그것이 지금 어떤가.
fn production_plan(staff: &Staff) -> pb::ProductionPlan {
    let list = staff.production();
    let standing = |&(line, _): &(Line, bool)| {
        let Standing {
            progress,
            received: _, // 화면은 뷰의 일에서 센다
            done,
            goal,
            unreached,
            starved,
            withdrawn,
            ahead,
            apart,
        } = staff.standing(line);
        let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
        pb::ProductionStanding {
            progress: progress_message(progress),
            unreached,
            done,
            goal,
            given_up: count(staff.given_up(line)),
            starved: count(starved),
            withdrawn: count(withdrawn),
            ahead,
            apart: u32::try_from(apart).unwrap_or(0),
        }
    };
    let work = |work: &staff::AutoWork| pb::AutoWork {
        id: work.id.0,
        line: line_message(work.line),
    };
    let receiver = |receiver: &staff::Receiver| pb::Receiver {
        army_id: receiver.army.0,
        progress: progress_message(receiver.progress),
    };
    pb::ProductionPlan {
        list: Some(production_message(list)),
        standings: list.lines.iter().map(standing).collect(),
        receivers: staff.receivers().iter().map(receiver).collect(),
        works: staff.auto_works().iter().map(work).collect(),
        held: staff.held_works().map(|id| id.0).collect(),
    }
}

fn army_message(army: &Army, due: &[ProvinceId]) -> pb::ArmyPlan {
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
        gathered: army.gathered,
        lies_at: army.lies_at.map(|p| p.0),
        resumes: army.resumes(),
        due: ids(due),
        ended_order: army.ended.map_or(0, |(order_id, _)| order_id),
        ending: i32::from(match army.ended {
            None => pb::Ending::Unspecified,
            Some((_, Ending::Front)) => pb::Ending::Front,
            Some((_, Ending::Destroy)) => pb::Ending::Destroy,
        }),
    }
}

/// 사단이 스스로 아는 것. 나머지는 [`operations_plan`]이 더한다.
fn division_message(division: &Division) -> pb::DivisionPlan {
    pb::DivisionPlan {
        id: division.id.0,
        path: division.path.iter().map(|p| p.0).collect(),
        waypoints: ids(&division.waypoints),
        post: division.post.map(|p| p.0),
        landing: division.landing(),
        ..Default::default()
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
        Some(Wait::Apart) => pb::Wait::Apart,
    }
}

/// 지금 추적하는 작전의 대상.
pub fn mission_message(mission: &Mission) -> pb::Mission {
    use pb::MissionKind as Kind;
    let (kind, targets, territory, borders) = match mission {
        Mission::Front { edges, .. } => (Kind::Front, &[][..], &[][..], edges.as_slice()),
        Mission::Occupy(area) => (Kind::Occupy, area.as_slice(), &[][..], &[][..]),
        Mission::Sweep { territory, targets } => (
            Kind::Sweep,
            targets.as_slice(),
            territory.as_slice(),
            &[][..],
        ),
        Mission::Pocket { area, .. } => (Kind::Pocket, area.as_slice(), &[][..], &[][..]),
        Mission::Mainland { area, .. } => (Kind::Mainland, area.as_slice(), &[][..], &[][..]),
        Mission::Breached => (Kind::Breached, &[][..], &[][..], &[][..]),
    };
    let border = |&(friendly, hostile): &(ProvinceId, ProvinceId)| pb::Border {
        friendly: friendly.0,
        hostile: hostile.0,
    };
    let (everyone, shore, coast) = match mission {
        Mission::Front { against, coast, .. } => (
            matches!(against, Against::Everyone | Against::Border),
            matches!(against, Against::Shore),
            Some(coast),
        ),
        _ => (false, false, None),
    };
    pb::Mission {
        everyone,
        shore,
        ports: coast.map_or_else(Vec::new, |c| ids(&c.ports)),
        coast: coast.map_or_else(Vec::new, |c| ids(&[&c.near[..], &c.rest].concat())),
        kind: i32::from(kind),
        targets: ids(targets),
        territory: ids(territory),
        borders: borders.iter().map(border).collect(),
        nations: mission
            .nations()
            .iter()
            .map(|f| u32::from(f.get()))
            .collect(),
    }
}
