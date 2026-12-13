//! 코어·뷰의 타입과 와이어 메시지 사이의 변환(protocol.md §3, §5).
//!
//! **필드를 빠뜨리지 않는 방법.** 바꾸는 쪽의 구조체는 `..` 없이 필드마다 이름을 대어
//! 풀고, 만드는 쪽의 메시지는 `..Default::default()` 없이 모든 필드를 적는다. 어느 쪽에
//! 필드를 더해도 이 파일이 컴파일되지 않으므로, 와이어에 싣는 것을 잊을 수 없다
//! (docs/rust-plan.md §10). 보내지 않는 필드는 `_`로 받고 그 자리에 이유를 적는다.
//!
//! proto3는 0인 값을 보내지 않으므로 받는 쪽은 "없음"과 0을 가리지 못한다. 그래서 0이
//! 뜻을 가지는 번호(진영의 수도)는 1을 더해 보낸다.

use std::fmt;

use sim::{
    ArmyId, Commander, CommanderId, DivisionId, Edge, Faction, FactionId, Front, FrontKind, Order,
    Province, ProvinceId, Region, River, Task, Terrain, UnitType, UnitTypeId, Wait, World,
};
use view::{
    ArmyView, Delta, DivisionView, FactionView, OwnDetails, ProvinceUpdate, ProvinceView,
    RemoveReason, Removed, View,
};

use crate::pb;

/// 진영을 와이어의 번호로: 0 = 없음.
pub fn faction_number(faction: Option<FactionId>) -> u32 {
    faction.map_or(0, |f| u32::from(f.get()))
}

/// 정적 데이터 전체(`Welcome.static`). 판마다 한 번 만들어 두고 접속마다 보낸다.
pub fn static_data(world: &World) -> pb::StaticData {
    let World {
        scenario: _, // 클라이언트는 시나리오의 이름을 쓰지 않는다
        rules,       // 대기열 한도만 화면에서 쓴다
        terrains,
        unit_types,
        provinces,
        geometry,
        regions,
        factions,
        initial_control: _, // 지금의 통제는 뷰가 싣는다
        initial_divisions: _,
        commanders,
        armies: _, // 군은 자기 진영에만 보이므로 뷰가 싣는다
    } = world;
    let mut edges = Vec::new();
    for (index, province) in provinces.iter().enumerate() {
        let from = ProvinceId::from_index(index);
        // 간선은 양쪽 프로빈스에 하나씩 있다. 와이어에는 번호가 작은 쪽에서 한 번만 싣는다.
        for edge in province.edges.iter().filter(|e| e.to > from) {
            edges.push(edge_message(from, edge));
        }
    }
    pb::StaticData {
        data_hash: world.data_hash().0.to_vec(),
        terrains: terrains.iter().map(terrain_message).collect(),
        unit_types: unit_types.iter().map(unit_type_message).collect(),
        geometry: geometry.as_ref().map(|shape| pb::MapGeometry {
            spacing: shape.spacing,
            vertices: shape
                .vertices
                .iter()
                .map(|&[x, y]| pb::Point { x, y })
                .collect(),
        }),
        provinces: provinces
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let mut message = province_message(p);
                if let Some(shape) = geometry {
                    message.polygon.clone_from(&shape.polygons[i]);
                }
                message
            })
            .collect(),
        edges,
        factions: factions.iter().map(faction_message).collect(),
        states: regions.iter().map(region_message).collect(),
        commanders: commanders.iter().map(commander_message).collect(),
        max_queued: rules.operations.max_queued,
    }
}

fn commander_message(commander: &Commander) -> pb::Commander {
    let Commander {
        key,
        name,
        attack_bonus,
        defense_bonus,
        planning_max_bonus,
        planning_gain_bonus,
        mode_shift,
    } = commander;
    pb::Commander {
        key: key.clone(),
        name: name.clone(),
        attack_bonus: *attack_bonus,
        defense_bonus: *defense_bonus,
        planning_max_bonus: *planning_max_bonus,
        planning_gain_bonus: *planning_gain_bonus,
        mode_shift: *mode_shift,
    }
}

fn ids(line: &[ProvinceId]) -> Vec<u32> {
    line.iter().map(|p| p.0).collect()
}

fn provinces(line: &[u32]) -> Vec<ProvinceId> {
    line.iter().copied().map(ProvinceId).collect()
}

fn front_kind(kind: FrontKind) -> pb::TaskKind {
    match kind {
        FrontKind::Tracking => pb::TaskKind::Tracking,
        FrontKind::Fixed => pb::TaskKind::Fixed,
    }
}

/// 전선은 처음 그은 칸과 현재 지킬 칸을 모두 보낸다.
pub fn front_message(front: &Front) -> pb::Front {
    let Front {
        kind,
        original,
        current,
    } = front;
    pb::Front {
        kind: i32::from(front_kind(*kind)),
        original: ids(original),
        current: ids(current),
    }
}

fn front_from_message(message: &pb::Front) -> Result<Front, WireError> {
    let pb::Front {
        kind,
        original,
        current,
    } = message;
    let kind = match pb::TaskKind::try_from(*kind) {
        Ok(pb::TaskKind::Tracking) => FrontKind::Tracking,
        Ok(pb::TaskKind::Fixed) => FrontKind::Fixed,
        _ => return Err(WireError("army front kind")),
    };
    Ok(Front {
        kind,
        original: provinces(original),
        current: provinces(current),
    })
}

/// 명령과 군 뷰에 공통으로 쓰는 작업 하나.
pub fn task_message(task: &Task) -> pb::Task {
    let (kind, provinces) = match task {
        Task::Front { kind, provinces } => (front_kind(*kind), ids(provinces)),
        Task::Occupy(targets) => (pb::TaskKind::Occupy, ids(targets)),
        Task::Rally(point) => (pb::TaskKind::Rally, vec![point.0]),
    };
    pb::Task {
        kind: i32::from(kind),
        provinces,
    }
}

/// 집결지는 한 칸이어야 한다. 프로빈스 번호 0과 비어 있는 목록을 가린다.
fn task_from_message(message: &pb::Task) -> Option<Task> {
    let pb::Task {
        kind,
        provinces: cells,
    } = message;
    match pb::TaskKind::try_from(*kind).ok()? {
        pb::TaskKind::Unspecified => None,
        pb::TaskKind::Tracking => Some(Task::Front {
            kind: FrontKind::Tracking,
            provinces: provinces(cells),
        }),
        pb::TaskKind::Fixed => Some(Task::Front {
            kind: FrontKind::Fixed,
            provinces: provinces(cells),
        }),
        pb::TaskKind::Occupy => Some(Task::Occupy(provinces(cells))),
        pb::TaskKind::Rally => {
            let [point] = cells.as_slice() else {
                return None;
            };
            Some(Task::Rally(ProvinceId(*point)))
        }
    }
}

fn wait_message(wait: Option<Wait>) -> pb::Wait {
    match wait {
        None => pb::Wait::Unspecified,
        Some(Wait::Start) => pb::Wait::Start,
        Some(Wait::FrontLost) => pb::Wait::FrontLost,
        Some(Wait::CutOff) => pb::Wait::CutOff,
        Some(Wait::NoPath) => pb::Wait::NoPath,
        Some(Wait::NoDivisions) => pb::Wait::NoDivisions,
        Some(Wait::Partial) => pb::Wait::Partial,
        Some(Wait::Recovering) => pb::Wait::Recovering,
    }
}

fn wait_from_message(value: i32) -> Result<Option<Wait>, WireError> {
    Ok(
        match pb::Wait::try_from(value).map_err(|_| WireError("army wait"))? {
            pb::Wait::Unspecified => None,
            pb::Wait::Start => Some(Wait::Start),
            pb::Wait::FrontLost => Some(Wait::FrontLost),
            pb::Wait::CutOff => Some(Wait::CutOff),
            pb::Wait::NoPath => Some(Wait::NoPath),
            pb::Wait::NoDivisions => Some(Wait::NoDivisions),
            pb::Wait::Partial => Some(Wait::Partial),
            pb::Wait::Recovering => Some(Wait::Recovering),
        },
    )
}

/// 군 하나의 뷰.
pub fn army_view_message(army: &ArmyView) -> pb::ArmyView {
    let ArmyView {
        id,
        name,
        commander,
        ready_tick,
        front,
        queue,
        running,
        wait,
    } = army;
    pb::ArmyView {
        id: id.0,
        name: name.clone(),
        commander: commander.map_or(0, |c| u32::from(c.get())),
        ready_tick: *ready_tick,
        front: front.as_ref().map(front_message),
        queue: queue.iter().map(task_message).collect(),
        running: *running,
        wait: i32::from(wait_message(*wait)),
    }
}

fn terrain_message(terrain: &Terrain) -> pb::Terrain {
    let Terrain {
        key,
        name,
        move_cost,
        defense_bonus,
        combat_width,
        passable,
    } = terrain;
    pb::Terrain {
        key: key.clone(),
        name: name.clone(),
        move_cost: *move_cost,
        defense_bonus: *defense_bonus,
        combat_width: *combat_width,
        passable: *passable,
    }
}

fn unit_type_message(unit: &UnitType) -> pb::UnitType {
    let UnitType {
        key,
        name,
        max_strength,
        max_org,
        attack,
        defense,
        speed,
        org_recovery,
        width,
        reinforce_chance,
    } = unit;
    pb::UnitType {
        key: key.clone(),
        name: name.clone(),
        max_strength: *max_strength,
        max_org: *max_org,
        attack: *attack,
        defense: *defense,
        speed: *speed,
        org_recovery: *org_recovery,
        width: *width,
        reinforce_chance: *reinforce_chance,
    }
}

fn province_message(province: &Province) -> pb::Province {
    let Province {
        key,
        name,
        terrain,
        x,
        y,
        hub,
        coast,
        region,
        victory_points,
        edges: _, // 간선은 StaticData.edges에 따로 싣는다
    } = province;
    pb::Province {
        polygon: Vec::new(),
        key: key.clone(),
        name: name.clone(),
        terrain: u32::from(terrain.0),
        x: *x,
        y: *y,
        hub: *hub,
        state: region.map_or(0, |r| u32::from(r.get())),
        vp: *victory_points,
        coast: *coast,
    }
}

fn edge_message(from: ProvinceId, edge: &Edge) -> pb::Edge {
    let Edge {
        to,
        distance,
        river,
        rail,
    } = edge;
    pb::Edge {
        a: from.0,
        b: to.0,
        distance: *distance,
        river: match river {
            None => 0,
            Some(River::Small) => 1,
            Some(River::Large) => 2,
        },
        rail: rail.map_or(0, u32::from),
    }
}

fn region_message(region: &Region) -> pb::State {
    let Region {
        key,
        name,
        capital,
        provinces: _, // 클라이언트는 프로빈스의 `state`로 주를 안다
        manpower,
        factories,
        infrastructure,
    } = region;
    pb::State {
        key: key.clone(),
        name: name.clone(),
        capital: capital.0,
        manpower: *manpower,
        factories: *factories,
        infrastructure: *infrastructure,
    }
}

fn faction_message(faction: &Faction) -> pb::Faction {
    let Faction {
        key,
        name,
        capital,
        // 처음 예비 병력은 싣지 않는다. 정적 데이터는 모든 진영에 가므로, 실으면 다른 진영의
        // 예비 병력이 샌다. 자기 진영의 것은 뷰가 싣는다(m2-plan.md §8.1).
        reserve: _,
    } = faction;
    pb::Faction {
        key: key.clone(),
        name: name.clone(),
        // 프로빈스 0도 수도일 수 있어서 1을 더한다. 0은 "수도 없음"이다.
        capital: capital.map_or(0, |p| p.0 + 1),
    }
}

/// 프로빈스 하나의 뷰.
pub fn province_view_message(id: ProvinceId, province: &ProvinceView) -> pb::ProvinceView {
    let ProvinceView {
        controller,
        visible,
        in_battle,
    } = province;
    pb::ProvinceView {
        id: id.0,
        controller: faction_number(*controller),
        visible: *visible,
        in_battle: *in_battle,
    }
}

/// 사단 하나의 뷰. 다른 진영의 사단이면 경로·진행도·보급은 0이고 `own`은 거짓이다.
pub fn division_view_message(division: &DivisionView) -> pb::DivisionView {
    let DivisionView {
        id,
        faction,
        unit_type,
        name,
        province,
        strength,
        org,
        retreating,
        own,
    } = division;
    // 다른 진영의 사단이면 모두 0이다.
    let (path, progress, supply, army, post, planning) = match own {
        Some(OwnDetails {
            path,
            progress,
            supply,
            army,
            post,
            planning,
        }) => (ids(path), *progress, *supply, *army, *post, *planning),
        None => (Vec::new(), 0, 0, None, None, 0),
    };
    pb::DivisionView {
        id: id.0,
        faction: u32::from(faction.get()),
        r#type: u32::from(unit_type.0),
        name: name.clone(),
        province: province.0,
        strength: *strength,
        org: *org,
        retreating: *retreating,
        own: own.is_some(),
        path,
        progress,
        supply,
        army: army.map_or(0, |a| a.0),
        has_post: post.is_some(),
        post: post.map_or(0, |p| p.0),
        planning,
    }
}

/// 자기 진영의 예비 병력.
pub fn faction_view_message(faction: &FactionView) -> pb::FactionView {
    let FactionView { reserve } = faction;
    pb::FactionView { reserve: *reserve }
}

/// 뷰 전체(`Snapshot`).
pub fn snapshot_message(view: &View) -> pb::Snapshot {
    let View {
        tick,
        provinces,
        divisions,
        armies,
        faction,
    } = view;
    pb::Snapshot {
        faction: Some(faction_view_message(faction)),
        tick: *tick,
        provinces: provinces
            .iter()
            .enumerate()
            .map(|(i, p)| province_view_message(ProvinceId::from_index(i), p))
            .collect(),
        divisions: divisions.iter().map(division_view_message).collect(),
        armies: armies.iter().map(army_view_message).collect(),
    }
}

/// 델타.
pub fn delta_message(delta: &Delta) -> pb::Delta {
    let Delta {
        tick,
        provinces,
        divisions,
        removed,
        armies,
        faction,
    } = delta;
    pb::Delta {
        faction: faction.as_ref().map(faction_view_message),
        armies: armies.iter().map(army_view_message).collect(),
        tick: *tick,
        provinces: provinces
            .iter()
            .map(|ProvinceUpdate { id, view }| province_view_message(*id, view))
            .collect(),
        divisions: divisions.iter().map(division_view_message).collect(),
        removed: removed
            .iter()
            .map(|Removed { division, reason }| pb::RemovedDivision {
                id: division.0,
                reason: i32::from(match reason {
                    RemoveReason::Destroyed => pb::RemoveReason::Destroyed,
                    RemoveReason::OutOfSight => pb::RemoveReason::OutOfSight,
                }),
            })
            .collect(),
    }
}

/// 와이어의 명령을 코어의 명령 내용으로 바꾼다. 해석할 수 없으면 `None`이다: 명령의 종류가
/// 비었거나, 작업이 없거나 잘못됐거나, 지휘관 번호가 지휘관 번호의 폭(u16)을 넘는다. 서버는 그 명령을 `MALFORMED`로 거부한다.
///
/// 번호의 범위는 보지 않는다. 없는 사단, 군, 프로빈스, 지휘관은 엔진의 검증이 거부한다.
pub fn order_from_message(command: &pb::Command) -> Option<Order> {
    use pb::command::Cmd;
    let order = match command.cmd.as_ref()? {
        Cmd::MoveDivision(pb::MoveDivision {
            division_id,
            destination,
        }) => Order::Move {
            division: DivisionId(*division_id),
            destination: ProvinceId(*destination),
        },
        Cmd::QueueOrder(pb::QueueOrder { army_id, task }) => Order::Queue {
            army: ArmyId(*army_id),
            task: task_from_message(task.as_ref()?)?,
        },
        Cmd::StartOperations(pb::StartOperations { army_id }) => Order::Start {
            army: ArmyId(*army_id),
        },
        Cmd::SetCommander(pb::SetCommander { army_id, commander }) => Order::SetCommander {
            army: ArmyId(*army_id),
            commander: CommanderId::new(u16::try_from(*commander).ok()?),
        },
        Cmd::CancelOrders(pb::CancelOrders { army_id }) => Order::CancelOrders {
            army: ArmyId(*army_id),
        },
    };
    Some(order)
}

/// 코어의 명령 내용을 와이어의 명령으로. 클라이언트 쪽(`sandtable-cli`와 시험)이 쓴다.
pub fn order_message(order: &Order) -> pb::command::Cmd {
    use pb::command::Cmd;
    match order {
        Order::Move {
            division,
            destination,
        } => Cmd::MoveDivision(pb::MoveDivision {
            division_id: division.0,
            destination: destination.0,
        }),
        Order::Queue { army, task } => Cmd::QueueOrder(pb::QueueOrder {
            army_id: army.0,
            task: Some(task_message(task)),
        }),
        Order::Start { army } => Cmd::StartOperations(pb::StartOperations { army_id: army.0 }),
        Order::SetCommander { army, commander } => Cmd::SetCommander(pb::SetCommander {
            army_id: army.0,
            commander: commander.map_or(0, |c| u32::from(c.get())),
        }),
        Order::CancelOrders { army } => Cmd::CancelOrders(pb::CancelOrders { army_id: army.0 }),
    }
}

// ---- 클라이언트 쪽: 와이어에서 뷰로 ----

/// 서버가 보낸 메시지를 뷰로 바꿀 수 없을 때의 오류. 무엇이 틀렸는지를 담는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WireError(pub &'static str);

impl fmt::Display for WireError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "malformed message from the server: {}", self.0)
    }
}

impl std::error::Error for WireError {}

fn faction_from_number(number: u32) -> Result<Option<FactionId>, WireError> {
    let number = u8::try_from(number).map_err(|_| WireError("faction number"))?;
    Ok(FactionId::new(number))
}

fn province_view_from_message(
    message: &pb::ProvinceView,
) -> Result<(ProvinceId, ProvinceView), WireError> {
    let pb::ProvinceView {
        id,
        controller,
        visible,
        in_battle,
    } = message;
    let view = ProvinceView {
        controller: faction_from_number(*controller)?,
        visible: *visible,
        in_battle: *in_battle,
    };
    Ok((ProvinceId(*id), view))
}

fn division_view_from_message(message: &pb::DivisionView) -> Result<DivisionView, WireError> {
    let pb::DivisionView {
        id,
        faction,
        r#type,
        name,
        province,
        strength,
        org,
        retreating,
        own,
        path,
        progress,
        supply,
        army,
        has_post,
        post,
        planning,
    } = message;
    Ok(DivisionView {
        id: DivisionId(*id),
        faction: faction_from_number(*faction)?.ok_or(WireError("division without a faction"))?,
        unit_type: UnitTypeId(u16::try_from(*r#type).map_err(|_| WireError("unit type"))?),
        name: name.clone(),
        province: ProvinceId(*province),
        strength: *strength,
        org: *org,
        retreating: *retreating,
        own: own.then(|| OwnDetails {
            path: provinces(path),
            progress: *progress,
            supply: *supply,
            army: (*army != 0).then_some(ArmyId(*army)),
            post: has_post.then_some(ProvinceId(*post)),
            planning: *planning,
        }),
    })
}

fn army_view_from_message(message: &pb::ArmyView) -> Result<ArmyView, WireError> {
    let pb::ArmyView {
        id,
        name,
        commander,
        ready_tick,
        front,
        queue,
        running,
        wait,
    } = message;
    let commander = u16::try_from(*commander).map_err(|_| WireError("commander number"))?;
    Ok(ArmyView {
        id: ArmyId(*id),
        name: name.clone(),
        commander: CommanderId::new(commander),
        ready_tick: *ready_tick,
        front: front.as_ref().map(front_from_message).transpose()?,
        queue: queue
            .iter()
            .map(task_from_message)
            .collect::<Option<_>>()
            .ok_or(WireError("army task"))?,
        running: *running,
        wait: wait_from_message(*wait)?,
    })
}

fn armies_from_messages(messages: &[pb::ArmyView]) -> Result<Vec<ArmyView>, WireError> {
    messages.iter().map(army_view_from_message).collect()
}

/// `Snapshot` 메시지를 뷰로 바꾼다.
pub fn view_from_message(message: &pb::Snapshot) -> Result<View, WireError> {
    let pb::Snapshot {
        tick,
        provinces: province_views,
        divisions,
        armies,
        faction,
    } = message;
    let faction = faction
        .as_ref()
        .ok_or(WireError("a snapshot without the faction"))?;
    let mut views = vec![None; province_views.len()];
    for province in province_views {
        let (id, view) = province_view_from_message(province)?;
        let slot = views
            .get_mut(id.index())
            .ok_or(WireError("province number"))?;
        *slot = Some(view);
    }
    Ok(View {
        tick: *tick,
        provinces: views
            .into_iter()
            .collect::<Option<Vec<_>>>()
            .ok_or(WireError("a province is missing"))?,
        divisions: divisions
            .iter()
            .map(division_view_from_message)
            .collect::<Result<_, _>>()?,
        armies: armies_from_messages(armies)?,
        faction: faction_view_from_message(faction),
    })
}

fn faction_view_from_message(message: &pb::FactionView) -> FactionView {
    let pb::FactionView { reserve } = message;
    FactionView { reserve: *reserve }
}

/// `Delta` 메시지를 델타로 바꾼다.
pub fn delta_from_message(message: &pb::Delta) -> Result<Delta, WireError> {
    let pb::Delta {
        tick,
        provinces: updates,
        divisions,
        removed,
        armies,
        faction,
    } = message;
    Ok(Delta {
        // 없으면 "그대로"다. 예비 병력이 0이 된 것과는 메시지가 있는지로 가린다.
        faction: faction.as_ref().map(faction_view_from_message),
        armies: armies_from_messages(armies)?,
        tick: *tick,
        provinces: updates
            .iter()
            .map(|p| province_view_from_message(p).map(|(id, view)| ProvinceUpdate { id, view }))
            .collect::<Result<_, _>>()?,
        divisions: divisions
            .iter()
            .map(division_view_from_message)
            .collect::<Result<_, _>>()?,
        removed: removed
            .iter()
            .map(|pb::RemovedDivision { id, reason }| {
                let reason = match pb::RemoveReason::try_from(*reason) {
                    Ok(pb::RemoveReason::Destroyed) => RemoveReason::Destroyed,
                    Ok(pb::RemoveReason::OutOfSight) => RemoveReason::OutOfSight,
                    _ => return Err(WireError("remove reason")),
                };
                Ok(Removed {
                    division: DivisionId(*id),
                    reason,
                })
            })
            .collect::<Result<_, _>>()?,
    })
}
