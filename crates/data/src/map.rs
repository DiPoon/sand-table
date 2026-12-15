//! `maps/<이름>.yaml`: 프로빈스, 간선, 강, 철도, 주.

use sim::{Edge, Province, ProvinceId, Region, RegionId, River, TerrainId, World};

use crate::error::Problems;
use crate::files::{MapFile, ProvinceFile, RiverFile, StateFile, key_or_none};
use crate::keys::Keys;
use crate::rules::RuleKeys;
use crate::{LoadError, MAX_PROVINCES, MAX_STATES};

/// 프로빈스와 주의 키 → 번호. 시나리오가 키로 가리키므로 넘긴다.
pub(crate) struct MapKeys {
    pub province: Keys,
    pub state: Keys,
}

/// 맵 파일을 검증해 `world`의 프로빈스와 주를 채운다.
pub(crate) fn build(
    world: &mut World,
    rule_keys: &RuleKeys,
    file: MapFile,
) -> Result<MapKeys, LoadError> {
    let mut p = Problems::default();
    p.at_most("states", file.states.len(), MAX_STATES);
    p.at_most("provinces", file.provinces.len(), MAX_PROVINCES);
    p.finish("")?;

    // 주의 번호를 먼저 정한다. 프로빈스가 주를 가리키기 때문이다.
    let state = Keys::new("state", file.states.iter().map(|s| s.id.as_str()).collect())?;
    let province = Keys::new(
        "province",
        file.provinces.iter().map(|p| p.id.as_str()).collect(),
    )?;
    if province.len() == 0 {
        return Err(LoadError::invalid("map has no provinces"));
    }

    world.provinces = provinces(world, rule_keys, &state, &province, &file.provinces)?;
    add_edges(world, &province, &file.edges)?;
    if let Some(shape) = file.geometry {
        let mut polygons = vec![Vec::new(); province.len()];
        for f in file.provinces {
            let id = province.get(&f.id).expect("검증한 키");
            polygons[id] = f.polygon;
        }
        let geometry = sim::world::MapGeometry {
            spacing: shape.spacing,
            vertices: shape.vertices,
            polygons,
        };
        let sites: Vec<_> = world.provinces.iter().map(|p| [p.x, p.y]).collect();
        let near = crate::validate_geometry(&geometry, &sites).map_err(LoadError::invalid)?;
        for (i, neighbours) in near.iter().enumerate() {
            let id = ProvinceId::from_index(i);
            let actual = world.province(id).edges.iter().map(|e| e.to);
            let expected = neighbours
                .iter()
                .copied()
                .map(ProvinceId::from_index)
                .filter(|&q| world.passable(q) && world.passable(id));
            if !actual.eq(expected) {
                return Err(LoadError::invalid(format!(
                    "province {:?}: polygon neighbours differ from edges",
                    world.province(id).key
                )));
            }
        }
        world.geometry = Some(geometry);
    } else if file.provinces.iter().any(|p| !p.polygon.is_empty()) {
        return Err(LoadError::invalid("polygons require map geometry"));
    }
    add_rivers(world, &province, &file.rivers)?;
    add_railways(world, &province, &file.railways)?;
    world.regions = regions(world, &province, &state, &file.states)?;
    Ok(MapKeys { province, state })
}

/// 프로빈스를 검증해 번호 순의 목록을 만든다. 간선은 아직 없다.
fn provinces(
    world: &World,
    rule_keys: &RuleKeys,
    states: &Keys,
    keys: &Keys,
    files: &[ProvinceFile],
) -> Result<Vec<Province>, LoadError> {
    let mut provinces: Vec<Option<Province>> = vec![None; keys.len()];
    for f in files {
        let terrain = rule_keys.terrain.get(&f.terrain).ok_or_else(|| {
            LoadError::invalid(format!(
                "province {:?}: unknown terrain {:?}",
                f.id, f.terrain
            ))
        })?;
        let Some([x, y]) = f.pos else {
            return Err(LoadError::invalid(format!(
                "province {:?}: pos must be [x, y]",
                f.id
            )));
        };
        let passable = world.terrains[terrain].passable;
        if f.hub && !passable {
            return Err(LoadError::invalid(format!(
                "province {:?}: a hub must be passable",
                f.id
            )));
        }
        if f.coast && !passable {
            return Err(LoadError::invalid(format!(
                "province {:?}: only land can be coast",
                f.id
            )));
        }
        let region = match key_or_none(&f.state) {
            None => None,
            Some(key) => {
                let index = states.get(key).ok_or_else(|| {
                    LoadError::invalid(format!("province {:?}: unknown state {key:?}", f.id))
                })?;
                if !passable {
                    return Err(LoadError::invalid(format!(
                        "province {:?}: an impassable province cannot belong to a state",
                        f.id
                    )));
                }
                Some(RegionId::from_index(index))
            }
        };
        let mut p = Problems::default();
        p.range("vp", i64::from(f.vp), 0, 1_000_000);
        p.finish(format_args!("province {:?}", f.id))?;
        if f.vp > 0 && !passable {
            return Err(LoadError::invalid(format!(
                "province {:?}: victory points need a passable province",
                f.id
            )));
        }

        let index = keys.get(&f.id).expect("Keys는 이 목록에서 만들었다");
        provinces[index] = Some(Province {
            key: f.id.clone(),
            name: f.name.clone(),
            terrain: TerrainId(u16::try_from(terrain).expect("지형 수는 위에서 제한했다")),
            x,
            y,
            hub: f.hub,
            coast: f.coast,
            region,
            victory_points: f.vp,
            edges: Vec::new(),
        });
    }
    Ok(provinces.into_iter().flatten().collect())
}

/// 간선을 양쪽 프로빈스에 하나씩 더하고, 프로빈스마다 이웃의 번호 순으로 정렬한다.
fn add_edges(
    world: &mut World,
    keys: &Keys,
    edges: &[(String, String, i64)],
) -> Result<(), LoadError> {
    for (n, (a_key, b_key, distance)) in edges.iter().enumerate() {
        let (Some(a), Some(b)) = (keys.get(a_key), keys.get(b_key)) else {
            return Err(LoadError::invalid(format!(
                "edge {n}: unknown province or bad distance: [{a_key} {b_key} {distance}]"
            )));
        };
        if a == b {
            return Err(LoadError::invalid(format!(
                "edge {n}: self edge on {a_key:?}"
            )));
        }
        let mut p = Problems::default();
        p.range("distance", *distance, 1, 100_000);
        p.finish(format_args!("edge {n}"))?;
        let (a, b) = (ProvinceId::from_index(a), ProvinceId::from_index(b));
        if world.province(a).edges.iter().any(|e| e.to == b) {
            return Err(LoadError::invalid(format!(
                "edge {n}: duplicate edge {a_key}-{b_key}"
            )));
        }
        for (from, to) in [(a, b), (b, a)] {
            world.provinces[from.index()].edges.push(Edge {
                to,
                distance: *distance,
                river: None,
                rail: None,
            });
        }
    }
    for province in &mut world.provinces {
        province.edges.sort_unstable_by_key(|e| e.to);
    }
    Ok(())
}

/// 이웃한 두 프로빈스 `[a, b]`를 찾는다. 없는 키이거나 이웃이 아니면 오류다.
fn find_pair(
    world: &World,
    keys: &Keys,
    what: &str,
    n: usize,
    a_key: &str,
    b_key: &str,
    value: &str,
) -> Result<(ProvinceId, ProvinceId), LoadError> {
    let (Some(a), Some(b)) = (keys.get(a_key), keys.get(b_key)) else {
        // 항목 전체를 `[a b 값]`으로 보인다. 옛 Go 로더의 문구와 같다.
        return Err(LoadError::invalid(format!(
            "{what} {n}: unknown province in [{a_key} {b_key} {value}]"
        )));
    };
    let (a, b) = (ProvinceId::from_index(a), ProvinceId::from_index(b));
    if !world.province(a).edges.iter().any(|e| e.to == b) {
        return Err(LoadError::invalid(format!(
            "{what} {n}: {a_key} and {b_key} are not adjacent"
        )));
    }
    Ok((a, b))
}

/// 간선 `a-b`의 두 방향을 고친다.
fn edit_edge(world: &mut World, a: ProvinceId, b: ProvinceId, mut edit: impl FnMut(&mut Edge)) {
    for (from, to) in [(a, b), (b, a)] {
        let edge = world.provinces[from.index()]
            .edges
            .iter_mut()
            .find(|e| e.to == to)
            .expect("find_pair가 이웃임을 확인했다");
        edit(edge);
    }
}

fn add_rivers(
    world: &mut World,
    keys: &Keys,
    rivers: &[(String, String, RiverFile)],
) -> Result<(), LoadError> {
    for (n, (a_key, b_key, kind)) in rivers.iter().enumerate() {
        let (river, name) = match kind {
            RiverFile::Small => (River::Small, "small"),
            RiverFile::Large => (River::Large, "large"),
        };
        let (a, b) = find_pair(world, keys, "river", n, a_key, b_key, name)?;
        if world.edge(a, b).is_some_and(|e| e.river.is_some()) {
            return Err(LoadError::invalid(format!(
                "river {n}: duplicate river on [{a_key} {b_key}]"
            )));
        }
        if !world.passable(a) || !world.passable(b) {
            return Err(LoadError::invalid(format!(
                "river {n}: both sides must be passable"
            )));
        }
        edit_edge(world, a, b, |e| e.river = Some(river));
    }
    Ok(())
}

fn add_railways(
    world: &mut World,
    keys: &Keys,
    railways: &[(String, String, i64)],
) -> Result<(), LoadError> {
    for (n, (a_key, b_key, level)) in railways.iter().enumerate() {
        let (a, b) = find_pair(world, keys, "railway", n, a_key, b_key, &level.to_string())?;
        let level = u8::try_from(*level)
            .ok()
            .filter(|l| (1..=10).contains(l))
            .ok_or_else(|| {
                LoadError::invalid(format!("railway {n}: level must be 1..10, not {level}"))
            })?;
        if world.edge(a, b).is_some_and(|e| e.rail.is_some()) {
            return Err(LoadError::invalid(format!(
                "railway {n}: duplicate railway on [{a_key} {b_key}]"
            )));
        }
        if !world.passable(a) || !world.passable(b) {
            return Err(LoadError::invalid(format!(
                "railway {n}: both ends must be passable"
            )));
        }
        edit_edge(world, a, b, |e| e.rail = Some(level));
    }
    Ok(())
}

/// 주를 검증해 번호 순의 목록을 만든다. 주는 비어 있지 않고 한 덩어리여야 하며,
/// 주도가 그 주 안에 있어야 한다.
fn regions(
    world: &World,
    provinces: &Keys,
    keys: &Keys,
    files: &[StateFile],
) -> Result<Vec<Region>, LoadError> {
    let mut regions: Vec<Option<Region>> = vec![None; keys.len()];
    for f in files {
        let capital = provinces.get(&f.capital).ok_or_else(|| {
            LoadError::invalid(format!("state {:?}: unknown capital {:?}", f.id, f.capital))
        })?;
        let mut p = Problems::default();
        p.range("manpower", f.manpower, 0, 1_000_000_000_000);
        p.range("factories", i64::from(f.factories), 0, 100_000);
        p.range("infrastructure", i64::from(f.infrastructure), 0, 100);
        p.finish(format_args!("state {:?}", f.id))?;

        let index = keys.get(&f.id).expect("Keys는 이 목록에서 만들었다");
        regions[index] = Some(Region {
            key: f.id.clone(),
            name: f.name.clone(),
            capital: ProvinceId::from_index(capital),
            provinces: Vec::new(),
            manpower: f.manpower,
            factories: f.factories,
            infrastructure: f.infrastructure,
        });
    }
    let mut regions: Vec<Region> = regions.into_iter().flatten().collect();

    for (index, province) in world.provinces.iter().enumerate() {
        if let Some(region) = province.region {
            regions[region.index()]
                .provinces
                .push(ProvinceId::from_index(index));
        }
    }
    // 연결 검사의 "가 본 곳" 표는 한 번만 만들어 주마다 다시 쓴다. 주마다 맵 크기의 표를
    // 새로 만들면 주가 많은 큰 맵에서 검사가 (주의 수 × 프로빈스의 수)가 된다.
    let mut seen = vec![false; world.provinces.len()];
    for (index, region) in regions.iter().enumerate() {
        check_region(world, RegionId::from_index(index), region, &mut seen)?;
    }
    Ok(regions)
}

/// 주 하나를 검사한다. `seen`은 모두 `false`인 채로 받고, 모두 `false`로 되돌려 놓는다.
fn check_region(
    world: &World,
    id: RegionId,
    region: &Region,
    seen: &mut [bool],
) -> Result<(), LoadError> {
    if region.provinces.is_empty() {
        return Err(LoadError::invalid(format!(
            "state {:?} has no provinces",
            region.key
        )));
    }
    let capital = world.province(region.capital);
    match capital.region {
        Some(r) if r == id => {}
        None => {
            return Err(LoadError::invalid(format!(
                "state {:?}: capital {:?} belongs to no state",
                region.key, capital.key
            )));
        }
        Some(_) => {
            return Err(LoadError::invalid(format!(
                "state {:?}: capital {:?} lies in another state",
                region.key, capital.key
            )));
        }
    }

    // 한 덩어리인가: 주도에서 주 안으로만 걸어 모든 프로빈스에 닿는가(너비 우선 탐색).
    seen[region.capital.index()] = true;
    let mut queue = std::collections::VecDeque::from([region.capital]);
    let mut reached = 1;
    while let Some(p) = queue.pop_front() {
        for edge in &world.province(p).edges {
            let inside = world.province(edge.to).region == Some(id);
            if inside && !seen[edge.to.index()] {
                seen[edge.to.index()] = true;
                reached += 1;
                queue.push_back(edge.to);
            }
        }
    }
    // 걸어 본 곳은 모두 이 주의 프로빈스다. 그 칸만 되돌리면 표 전체가 다시 비어 있다.
    for p in &region.provinces {
        seen[p.index()] = false;
    }
    if reached != region.provinces.len() {
        return Err(LoadError::invalid(format!(
            "state {:?} is not connected",
            region.key
        )));
    }
    Ok(())
}
