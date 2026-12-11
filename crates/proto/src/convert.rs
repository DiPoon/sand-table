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
    DivisionId, Edge, Faction, FactionId, Order, Province, ProvinceId, Region, River, Terrain,
    UnitType, UnitTypeId, World,
};
use view::{
    Delta, DivisionView, OwnDetails, ProvinceUpdate, ProvinceView, RemoveReason, Removed, View,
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
        rules: _,    // 규칙의 상수는 서버만 쓴다
        terrains,
        unit_types,
        provinces,
        regions,
        factions,
        initial_control: _, // 지금의 통제는 뷰가 싣는다
        initial_divisions: _,
        commanders: _, // 작전 계층의 정적 데이터는 아직 싣지 않는다(operations-plan.md §7의 A4)
        armies: _,     // 군은 뷰가 싣는다(A4)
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
        provinces: provinces.iter().map(province_message).collect(),
        edges,
        factions: factions.iter().map(faction_message).collect(),
        states: regions.iter().map(region_message).collect(),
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
        region,
        victory_points,
        edges: _, // 간선은 StaticData.edges에 따로 싣는다
    } = province;
    pb::Province {
        key: key.clone(),
        name: name.clone(),
        terrain: u32::from(terrain.0),
        x: *x,
        y: *y,
        hub: *hub,
        state: region.map_or(0, |r| u32::from(r.get())),
        vp: *victory_points,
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
    let Faction { key, name, capital } = faction;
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
    let (path, progress, supply) = match own {
        Some(OwnDetails {
            path,
            progress,
            supply,
        }) => (path.iter().map(|p| p.0).collect(), *progress, *supply),
        None => (Vec::new(), 0, 0),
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
    }
}

/// 뷰 전체(`Snapshot`).
pub fn snapshot_message(view: &View) -> pb::Snapshot {
    let View {
        tick,
        provinces,
        divisions,
    } = view;
    pb::Snapshot {
        tick: *tick,
        provinces: provinces
            .iter()
            .enumerate()
            .map(|(i, p)| province_view_message(ProvinceId::from_index(i), p))
            .collect(),
        divisions: divisions.iter().map(division_view_message).collect(),
    }
}

/// 델타.
pub fn delta_message(delta: &Delta) -> pb::Delta {
    let Delta {
        tick,
        provinces,
        divisions,
        removed,
    } = delta;
    pb::Delta {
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

/// 와이어의 명령을 코어의 명령 내용으로 바꾼다. 해석할 수 없으면(명령의 종류가 비었으면)
/// `None`이다. 서버는 그 명령을 `MALFORMED`로 거부한다.
///
/// 번호의 범위는 보지 않는다. 없는 사단이나 프로빈스는 엔진의 검증이 거부한다.
pub fn order_from_message(command: &pb::Command) -> Option<Order> {
    match command.cmd.as_ref()? {
        pb::command::Cmd::MoveDivision(pb::MoveDivision {
            division_id,
            destination,
        }) => Some(Order::Move {
            division: DivisionId(*division_id),
            destination: ProvinceId(*destination),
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
            path: path.iter().copied().map(ProvinceId).collect(),
            progress: *progress,
            supply: *supply,
        }),
    })
}

/// `Snapshot` 메시지를 뷰로 바꾼다.
pub fn view_from_message(message: &pb::Snapshot) -> Result<View, WireError> {
    let pb::Snapshot {
        tick,
        provinces,
        divisions,
    } = message;
    let mut views = vec![None; provinces.len()];
    for province in provinces {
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
    })
}

/// `Delta` 메시지를 델타로 바꾼다.
pub fn delta_from_message(message: &pb::Delta) -> Result<Delta, WireError> {
    let pb::Delta {
        tick,
        provinces,
        divisions,
        removed,
    } = message;
    Ok(Delta {
        tick: *tick,
        provinces: provinces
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
