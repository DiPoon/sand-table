//! 코어·뷰의 타입과 와이어 메시지 사이의 변환(protocol.md §3, §5).
//!
//! **필드를 빠뜨리지 않는 방법.** 바꾸는 쪽의 구조체는 `..` 없이 필드마다 이름을 대어
//! 풀고, 만드는 쪽의 메시지는 `..Default::default()` 없이 모든 필드를 적는다. 어느 쪽에
//! 필드를 더해도 이 파일이 컴파일되지 않으므로, 와이어에 싣는 것을 잊을 수 없다
//! (docs/rust-plan.md §10). 보내지 않는 필드는 `_`로 받고 그 자리에 이유를 적는다.

use std::fmt;

use sim::{
    ArmyId, Build, BuildRules, Claimant, Commander, CommanderId, DivisionId, EconomyRules, Edge,
    Faction, FactionId, Halt, Job, Membership, ModeThreshold, Order, Province, ProvinceId, River,
    Shortage, Terrain, UnitType, UnitTypeId, Work, WorkId, World,
};
use view::{
    ArmyView, Delta, DivisionView, FactionView, OwnDetails, OwnProvince, ProvinceUpdate,
    ProvinceView, RailView, RemoveReason, Removed, View,
};

use crate::pb;

/// 진영을 와이어의 번호로: 0 = 없음.
pub fn faction_number(faction: Option<FactionId>) -> u32 {
    faction.map_or(0, |f| u32::from(f.get()))
}

/// 정적 데이터 전체(`Welcome.static`, `GET /api/map`). 판마다 한 번 만들어 두고 접속마다 보낸다.
///
/// 참가하지 않은 사람도 받는다. 시나리오와 지도([`World`])만 받아 만드므로, 지금의 사단이나 재고처럼
/// 숨기는 것이 실릴 수 없다.
pub fn static_data(world: &World) -> pb::StaticData {
    let World {
        scenario: _, // 클라이언트는 시나리오의 이름을 쓰지 않는다
        rules,       // 화면과 참모가 쓰는 것만 싣는다
        terrains,
        unit_types,
        provinces,
        geometry,
        factions,
        initial_control,      // 처음의 것. 지금의 통제는 뷰가 싣는다
        initial_divisions: _, // 진영마다 수만 싣는다(start_of)
        commanders,
        armies: _, // 군은 자기 진영에만 보이므로 뷰가 싣는다
        initial_stock: _,
        time_limit,
        surrender_below, // 화면이 남은 정도를 보이는 데 쓴다. 지는지는 서버가 정해 알린다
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
                let mut message = province_message(p, initial_control[i]);
                if let Some(shape) = geometry {
                    message.polygon.clone_from(&shape.polygons[i]);
                }
                message
            })
            .collect(),
        edges,
        factions: factions
            .iter()
            .enumerate()
            .map(|(i, f)| faction_message(f, &start_of(world, FactionId::from_index(i))))
            .collect(),
        commanders: commanders.iter().map(commander_message).collect(),
        max_queued: rules.operations.max_queued,
        economy: Some(economy_message(&rules.economy)),
        time_limit: time_limit.unwrap_or(0),
        operations: Some(pb::OperationRules {
            min_advance_org: rules.min_advance_org,
            vision_range: rules.vision_range,
            thresholds: rules
                .operations
                .modes
                .iter()
                .map(threshold_message)
                .collect(),
        }),
        surrender_below: surrender_below
            .map_or(0, |limit| u32::try_from(limit).expect("기준은 1~1000‰이다")),
    }
}

fn threshold_message(mode: &ModeThreshold) -> pb::Threshold {
    let ModeThreshold {
        min_org,
        min_strength,
    } = mode;
    pb::Threshold {
        min_org: *min_org,
        min_strength: *min_strength,
    }
}

/// 시설의 레벨마다의 값. 홉마다의 효율은 싣지 않는다: 칸마다의 효율을 뷰가 싣는다.
fn economy_message(economy: &EconomyRules) -> pb::EconomyRules {
    let EconomyRules {
        gathering: _,
        delivery: _,
        factory_output,
        hub_storage,
        hub_throughput,
        rail_capacity,
        repair_cost: _,
        factory_build,
        hub_build,
        rail_build,
    } = economy;
    let parts = |BuildRules { cost, pace }: &BuildRules| (cost.clone(), *pace);
    let (factory_cost, factory_pace) = parts(factory_build);
    let (hub_cost, hub_pace) = parts(hub_build);
    let (rail_cost, rail_pace) = parts(rail_build);
    pb::EconomyRules {
        factory_output: factory_output.clone(),
        hub_storage: hub_storage.clone(),
        hub_throughput: hub_throughput.clone(),
        rail_capacity: rail_capacity.clone(),
        factory_cost,
        factory_pace,
        hub_cost,
        hub_pace,
        rail_cost,
        rail_pace,
    }
}

fn commander_message(commander: &Commander) -> pb::Commander {
    let Commander {
        key,
        name,
        attack_bonus,
        defense_bonus,
    } = commander;
    pb::Commander {
        key: key.clone(),
        name: name.clone(),
        attack_bonus: *attack_bonus,
        defense_bonus: *defense_bonus,
    }
}

pub(crate) fn ids(line: &[ProvinceId]) -> Vec<u32> {
    line.iter().map(|p| p.0).collect()
}

pub(crate) fn provinces(line: &[u32]) -> Vec<ProvinceId> {
    line.iter().copied().map(ProvinceId).collect()
}

fn halt_message(halt: Option<Halt>) -> pb::Halt {
    match halt {
        None => pb::Halt::Unspecified,
        Some(Halt::Organization) => pb::Halt::Organization,
        Some(Halt::Opposed) => pb::Halt::Opposed,
    }
}

fn halt_from_message(value: i32) -> Result<Option<Halt>, WireError> {
    Ok(
        match pb::Halt::try_from(value).map_err(|_| WireError("division halt"))? {
            pb::Halt::Unspecified => None,
            pb::Halt::Organization => Some(Halt::Organization),
            pb::Halt::Opposed => Some(Halt::Opposed),
        },
    )
}

/// 군단 하나의 뷰.
pub fn army_view_message(army: &ArmyView) -> pb::ArmyView {
    let ArmyView {
        id,
        name,
        commander,
    } = army;
    pb::ArmyView {
        id: id.0,
        name: name.clone(),
        commander: commander.map_or(0, |c| u32::from(c.get())),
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
        raise_cost,
        raise_pace,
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
        raise_cost: *raise_cost,
        raise_pace: *raise_pace,
    }
}

fn province_message(province: &Province, owner: Option<FactionId>) -> pb::Province {
    let Province {
        key,
        name,
        terrain,
        x,
        y,
        // 처음의 레벨이다. 지금의 레벨은 뷰가 싣는다.
        hub: _,
        factory: _,
        coast,
        edges: _, // 간선은 StaticData.edges에 따로 싣는다
    } = province;
    pb::Province {
        polygon: Vec::new(),
        key: key.clone(),
        name: name.clone(),
        terrain: u32::from(terrain.0),
        x: *x,
        y: *y,
        coast: *coast,
        start_controller: faction_number(owner),
    }
}

fn edge_message(from: ProvinceId, edge: &Edge) -> pb::Edge {
    let Edge {
        to,
        distance,
        river,
        rail: _, // 처음의 레벨이다. 지금의 철도는 뷰가 싣는다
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
    }
}

/// 시나리오가 한 진영에 주는 것.
struct Start {
    provinces: u32,
    factory_levels: u32,
    divisions: u32,
}

fn start_of(world: &World, faction: FactionId) -> Start {
    let held = world.provinces.iter().zip(&world.initial_control);
    let held: Vec<&Province> = held
        .filter(|(_, owner)| **owner == Some(faction))
        .map(|(province, _)| province)
        .collect();
    let divisions = world.initial_divisions.iter();
    let count = |n: usize| u32::try_from(n).expect("프로빈스와 사단의 번호는 u32에 든다");
    Start {
        provinces: count(held.len()),
        factory_levels: held.iter().map(|p| u32::from(p.factory)).sum(),
        divisions: count(divisions.filter(|d| d.faction == faction).count()),
    }
}

fn faction_message(faction: &Faction, start: &Start) -> pb::Faction {
    let Faction { key, name } = faction;
    let Start {
        provinces,
        factory_levels,
        divisions,
    } = start;
    pb::Faction {
        key: key.clone(),
        name: name.clone(),
        start_provinces: *provinces,
        start_factory_levels: *factory_levels,
        start_divisions: *divisions,
    }
}

/// 프로빈스 하나의 뷰.
pub fn province_view_message(id: ProvinceId, province: &ProvinceView) -> pb::ProvinceView {
    let ProvinceView {
        controller,
        visible,
        in_battle,
        factory,
        hub,
        own,
    } = province;
    pb::ProvinceView {
        id: id.0,
        controller: faction_number(*controller),
        visible: *visible,
        in_battle: *in_battle,
        factory: u32::from(*factory),
        hub: u32::from(*hub),
        own: own.as_ref().map(own_province_message),
    }
}

fn own_province_message(own: &OwnProvince) -> pb::OwnProvince {
    let OwnProvince {
        factory_work,
        hub_work,
        stock,
        load,
        zone,
        gathering,
        delivery,
        beyond,
    } = own;
    pb::OwnProvince {
        stock: *stock,
        load: *load,
        zone: zone.map(|p| p.0),
        gathering: *gathering,
        delivery: *delivery,
        beyond: *beyond,
        factory_work: *factory_work,
        hub_work: *hub_work,
    }
}

fn rail_view_message(rail: &RailView) -> pb::RailView {
    let RailView {
        a,
        b,
        level,
        flow,
        work,
    } = rail;
    pb::RailView {
        a: a.0,
        b: b.0,
        level: u32::from(*level),
        flow: *flow,
        work: *work,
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
    let (path, progress, supply, shortage, received, army, halt, entered_from) = match own {
        Some(OwnDetails {
            path,
            progress,
            supply,
            shortage,
            received,
            army,
            halt,
            entered_from,
        }) => (
            ids(path),
            *progress,
            *supply,
            *shortage,
            *received,
            *army,
            *halt,
            *entered_from,
        ),
        None => (Vec::new(), 0, 0, None, 0, None, None, None),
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
        halt: halt_message(halt).into(),
        entered_from: entered_from.map(|p| p.0),
        shortage: shortage_message(shortage).into(),
        received,
    }
}

fn shortage_message(shortage: Option<Shortage>) -> pb::Shortage {
    match shortage {
        None => pb::Shortage::Unspecified,
        Some(Shortage::NoHub) => pb::Shortage::NoHub,
        Some(Shortage::Severed) => pb::Shortage::Severed,
        Some(Shortage::Stock) => pb::Shortage::Stock,
        Some(Shortage::Throughput) => pb::Shortage::Throughput,
        Some(Shortage::Rail) => pb::Shortage::Rail,
        Some(Shortage::Retreating) => pb::Shortage::Retreating,
    }
}

fn shortage_from_message(shortage: i32) -> Result<Option<Shortage>, WireError> {
    let shortage = pb::Shortage::try_from(shortage).map_err(|_| WireError("shortage"))?;
    Ok(match shortage {
        pb::Shortage::Unspecified => None,
        pb::Shortage::NoHub => Some(Shortage::NoHub),
        pb::Shortage::Severed => Some(Shortage::Severed),
        pb::Shortage::Stock => Some(Shortage::Stock),
        pb::Shortage::Throughput => Some(Shortage::Throughput),
        pb::Shortage::Rail => Some(Shortage::Rail),
        pb::Shortage::Retreating => Some(Shortage::Retreating),
    })
}

/// 자기 진영의 경제 장부.
pub fn faction_view_message(faction: &FactionView) -> pb::FactionView {
    let FactionView {
        potential,
        gathered,
        repaired,
        built,
        mustered,
        wasted,
        works,
        order,
    } = faction;
    pb::FactionView {
        potential: *potential,
        gathered: *gathered,
        repaired: *repaired,
        built: *built,
        mustered: *mustered,
        wasted: *wasted,
        works: works.iter().map(work_message).collect(),
        order: order.iter().copied().map(claimant_message).collect(),
    }
}

fn work_message(work: &Work) -> pb::Work {
    let Work {
        id,
        job,
        paused,
        received,
        shortage,
    } = work;
    let (at, other) = job.sites();
    let (kind, level, unit_type, army, progress) = match *job {
        Job::Factory { at: _, level } => (pb::WorkKind::Factory, level, 0, 0, 0),
        Job::Hub { at: _, level } => (pb::WorkKind::Hub, level, 0, 0, 0),
        Job::Rail { a: _, b: _, level } => (pb::WorkKind::Rail, level, 0, 0, 0),
        Job::Raise {
            at: _,
            unit_type,
            army,
            progress,
        } => {
            let army = army.map_or(0, |a| a.0);
            (
                pb::WorkKind::Raise,
                0,
                u32::from(unit_type.0),
                army,
                progress,
            )
        }
    };
    pb::Work {
        id: id.0,
        kind: i32::from(kind),
        province: at.0,
        other: other.map_or(0, |p| p.0),
        level: u32::from(level),
        unit_type,
        army,
        progress,
        paused: *paused,
        received: *received,
        shortage: shortage_message(*shortage).into(),
    }
}

fn work_from_message(message: &pb::Work) -> Result<Work, WireError> {
    let pb::Work {
        id,
        kind,
        province,
        other,
        level,
        unit_type,
        army,
        progress,
        paused,
        received,
        shortage,
    } = message;
    let at = ProvinceId(*province);
    let level = level_from_message(*level)?;
    let job = match pb::WorkKind::try_from(*kind) {
        Ok(pb::WorkKind::Factory) => Job::Factory { at, level },
        Ok(pb::WorkKind::Hub) => Job::Hub { at, level },
        Ok(pb::WorkKind::Rail) => Job::Rail {
            a: at,
            b: ProvinceId(*other),
            level,
        },
        Ok(pb::WorkKind::Raise) => Job::Raise {
            at,
            unit_type: UnitTypeId(u16::try_from(*unit_type).map_err(|_| WireError("unit type"))?),
            army: (*army != 0).then_some(ArmyId(*army)),
            progress: *progress,
        },
        _ => return Err(WireError("work kind")),
    };
    Ok(Work {
        id: WorkId(*id),
        job,
        paused: *paused,
        received: *received,
        shortage: shortage_from_message(*shortage)?,
    })
}

fn claimant_message(claimant: Claimant) -> pb::Claimant {
    use pb::ClaimantKind as Kind;
    let (kind, id) = match claimant {
        Claimant::Fighting => (Kind::Fighting, 0),
        Claimant::Resting => (Kind::Resting, 0),
        Claimant::Raising => (Kind::Raising, 0),
        Claimant::Hubs => (Kind::Hubs, 0),
        Claimant::Rails => (Kind::Rails, 0),
        Claimant::Factories => (Kind::Factories, 0),
        Claimant::Army(id) => (Kind::Army, id.0),
        Claimant::Division(id) => (Kind::Division, id.0),
        Claimant::Work(id) => (Kind::Work, id.0),
    };
    pb::Claimant {
        kind: i32::from(kind),
        id,
    }
}

fn claimant_from_message(message: &pb::Claimant) -> Option<Claimant> {
    use pb::ClaimantKind as Kind;
    let pb::Claimant { kind, id } = *message;
    Some(match Kind::try_from(kind).ok()? {
        Kind::Unspecified => return None,
        Kind::Fighting => Claimant::Fighting,
        Kind::Resting => Claimant::Resting,
        Kind::Raising => Claimant::Raising,
        Kind::Hubs => Claimant::Hubs,
        Kind::Rails => Claimant::Rails,
        Kind::Factories => Claimant::Factories,
        Kind::Army => Claimant::Army(ArmyId(id)),
        Kind::Division => Claimant::Division(DivisionId(id)),
        Kind::Work => Claimant::Work(WorkId(id)),
    })
}

/// 있을 수도 없을 수도 있는 자리. 있는데 해석할 수 없으면 `None`이다.
fn optional_claimant(message: &Option<pb::Claimant>) -> Option<Option<Claimant>> {
    match message {
        None => Some(None),
        Some(message) => claimant_from_message(message).map(Some),
    }
}

/// 뷰 전체(`Snapshot`).
pub fn snapshot_message(view: &View) -> pb::Snapshot {
    let View {
        tick,
        provinces,
        rails,
        divisions,
        armies,
        faction,
        scores,
    } = view;
    pb::Snapshot {
        scores: scores.clone(),
        rails: rails.iter().map(rail_view_message).collect(),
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
        rails,
        divisions,
        removed,
        armies,
        faction,
        scores,
    } = delta;
    pb::Delta {
        scores: scores.clone().unwrap_or_default(),
        rails: rails.iter().map(rail_view_message).collect(),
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
/// 비었거나, 값이 코어의 타입에 들어가지 않는다(지휘관 번호가 u16을 넘는 따위). 서버는 그 명령을
/// `MALFORMED`로 거부한다.
///
/// 번호의 범위는 보지 않는다. 없는 사단, 군, 프로빈스, 지휘관은 엔진의 검증이 거부한다.
pub fn order_from_message(command: &pb::Command) -> Option<Order> {
    use pb::command::Cmd;
    let order = match command.cmd.as_ref()? {
        Cmd::AssignDivisions(pb::AssignDivisions {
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
        Cmd::Build(pb::Build {
            facility,
            provinces: cells,
            level,
        }) => Order::Build {
            facility: match pb::Facility::try_from(*facility).ok()? {
                pb::Facility::Unspecified => return None,
                pb::Facility::Factory => Build::Factory,
                pb::Facility::Hub => Build::Hub,
            },
            provinces: provinces(cells),
            level: u8::try_from(*level).ok()?,
        },
        Cmd::BuildRail(pb::BuildRail { route, level }) => Order::BuildRail {
            route: provinces(route),
            level: u8::try_from(*level).ok()?,
        },
        Cmd::Raise(pb::Raise {
            province,
            unit_type,
            army_id,
            count,
        }) => Order::Raise {
            at: ProvinceId(*province),
            unit_type: UnitTypeId(u16::try_from(*unit_type).ok()?),
            army: (*army_id != 0).then_some(ArmyId(*army_id)),
            count: u8::try_from(*count).ok()?,
        },
        Cmd::PauseWorks(pb::PauseWorks { work_ids, paused }) => Order::PauseWorks {
            works: work_ids.iter().copied().map(WorkId).collect(),
            paused: *paused,
        },
        Cmd::CancelWorks(pb::CancelWorks { work_ids }) => Order::CancelWorks {
            works: work_ids.iter().copied().map(WorkId).collect(),
        },
        Cmd::Prioritize(pb::Prioritize { who, before }) => Order::Prioritize {
            who: claimant_from_message(who.as_ref()?)?,
            before: optional_claimant(before)?,
        },
        Cmd::ResetPriority(pb::ResetPriority { who }) => Order::ResetPriority {
            who: optional_claimant(who)?,
        },
        Cmd::Surrender(pb::Surrender {}) => Order::Surrender,
        Cmd::MarchDivision(pb::MarchDivision {
            division_id,
            path,
            afresh,
        }) => Order::March {
            division: DivisionId(*division_id),
            path: provinces(path),
            afresh: *afresh,
        },
        Cmd::HaltDivision(pb::HaltDivision { division_id }) => Order::Halt {
            division: DivisionId(*division_id),
        },
        Cmd::SetCommander(pb::SetCommander { army_id, commander }) => Order::SetCommander {
            army: ArmyId(*army_id),
            commander: CommanderId::new(u16::try_from(*commander).ok()?),
        },
    };
    Some(order)
}

/// 코어의 명령 내용을 와이어의 명령으로. 클라이언트 쪽(`sandtable-cli`와 시험)이 쓴다.
pub fn order_message(order: &Order) -> pb::command::Cmd {
    use pb::command::Cmd;
    match order {
        Order::Assign { divisions, to } => Cmd::AssignDivisions(pb::AssignDivisions {
            division_ids: divisions.iter().map(|d| d.0).collect(),
            army_id: match to {
                Membership::Corps(army) => army.0,
                Membership::Independent | Membership::New => 0,
            },
            new_corps: *to == Membership::New,
        }),
        Order::Build {
            facility,
            provinces,
            level,
        } => Cmd::Build(pb::Build {
            facility: i32::from(match facility {
                Build::Factory => pb::Facility::Factory,
                Build::Hub => pb::Facility::Hub,
            }),
            provinces: ids(provinces),
            level: u32::from(*level),
        }),
        Order::BuildRail { route, level } => Cmd::BuildRail(pb::BuildRail {
            route: ids(route),
            level: u32::from(*level),
        }),
        Order::Raise {
            at,
            unit_type,
            army,
            count,
        } => Cmd::Raise(pb::Raise {
            province: at.0,
            unit_type: u32::from(unit_type.0),
            army_id: army.map_or(0, |a| a.0),
            count: u32::from(*count),
        }),
        Order::PauseWorks { works, paused } => Cmd::PauseWorks(pb::PauseWorks {
            work_ids: works.iter().map(|w| w.0).collect(),
            paused: *paused,
        }),
        Order::CancelWorks { works } => Cmd::CancelWorks(pb::CancelWorks {
            work_ids: works.iter().map(|w| w.0).collect(),
        }),
        Order::Prioritize { who, before } => Cmd::Prioritize(pb::Prioritize {
            who: Some(claimant_message(*who)),
            before: before.map(claimant_message),
        }),
        Order::ResetPriority { who } => Cmd::ResetPriority(pb::ResetPriority {
            who: who.map(claimant_message),
        }),
        Order::Surrender => Cmd::Surrender(pb::Surrender {}),
        Order::March {
            division,
            path,
            afresh,
        } => Cmd::MarchDivision(pb::MarchDivision {
            division_id: division.0,
            path: ids(path),
            afresh: *afresh,
        }),
        Order::Halt { division } => Cmd::HaltDivision(pb::HaltDivision {
            division_id: division.0,
        }),
        Order::SetCommander { army, commander } => Cmd::SetCommander(pb::SetCommander {
            army_id: army.0,
            commander: commander.map_or(0, |c| u32::from(c.get())),
        }),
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
        factory,
        hub,
        own,
    } = message;
    let view = ProvinceView {
        controller: faction_from_number(*controller)?,
        visible: *visible,
        in_battle: *in_battle,
        factory: level_from_message(*factory)?,
        hub: level_from_message(*hub)?,
        own: own.as_ref().map(|own| {
            let pb::OwnProvince {
                stock,
                load,
                zone,
                gathering,
                delivery,
                beyond,
                factory_work,
                hub_work,
            } = own;
            OwnProvince {
                factory_work: *factory_work,
                hub_work: *hub_work,
                stock: *stock,
                load: *load,
                zone: zone.map(ProvinceId),
                gathering: *gathering,
                delivery: *delivery,
                beyond: *beyond,
            }
        }),
    };
    Ok((ProvinceId(*id), view))
}

fn level_from_message(level: u32) -> Result<u8, WireError> {
    u8::try_from(level).map_err(|_| WireError("facility level"))
}

fn rails_from_messages(messages: &[pb::RailView]) -> Result<Vec<RailView>, WireError> {
    messages
        .iter()
        .map(|message| {
            let pb::RailView {
                a,
                b,
                level,
                flow,
                work,
            } = message;
            Ok(RailView {
                a: ProvinceId(*a),
                b: ProvinceId(*b),
                level: level_from_message(*level)?,
                flow: *flow,
                work: *work,
            })
        })
        .collect()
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
        halt,
        entered_from,
        shortage,
        received,
    } = message;
    let halt = halt_from_message(*halt)?;
    let shortage = shortage_from_message(*shortage)?;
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
            shortage,
            received: *received,
            army: (*army != 0).then_some(ArmyId(*army)),
            halt,
            entered_from: entered_from.map(ProvinceId),
        }),
    })
}

fn army_view_from_message(message: &pb::ArmyView) -> Result<ArmyView, WireError> {
    let pb::ArmyView {
        id,
        name,
        commander,
    } = message;
    let commander = u16::try_from(*commander).map_err(|_| WireError("commander number"))?;
    Ok(ArmyView {
        id: ArmyId(*id),
        name: name.clone(),
        commander: CommanderId::new(commander),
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
        rails,
        scores,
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
        rails: rails_from_messages(rails)?,
        divisions: divisions
            .iter()
            .map(division_view_from_message)
            .collect::<Result<_, _>>()?,
        armies: armies_from_messages(armies)?,
        faction: faction_view_from_message(faction)?,
        scores: scores.clone(),
    })
}

fn faction_view_from_message(message: &pb::FactionView) -> Result<FactionView, WireError> {
    let pb::FactionView {
        potential,
        gathered,
        repaired,
        wasted,
        built,
        mustered,
        works,
        order,
    } = message;
    let claimant = |c| claimant_from_message(c).ok_or(WireError("claimant"));
    Ok(FactionView {
        potential: *potential,
        gathered: *gathered,
        repaired: *repaired,
        built: *built,
        mustered: *mustered,
        wasted: *wasted,
        works: works
            .iter()
            .map(work_from_message)
            .collect::<Result<_, _>>()?,
        order: order.iter().map(claimant).collect::<Result<_, _>>()?,
    })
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
        rails,
        scores,
    } = message;
    Ok(Delta {
        // 판 도중에 비는 일은 없으므로, 비어 있으면 "그대로"다.
        scores: (!scores.is_empty()).then(|| scores.clone()),
        rails: rails_from_messages(rails)?,
        // 없으면 "그대로"다. 장부가 모두 0이 된 것과는 메시지가 있는지로 가린다.
        faction: faction
            .as_ref()
            .map(faction_view_from_message)
            .transpose()?,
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
