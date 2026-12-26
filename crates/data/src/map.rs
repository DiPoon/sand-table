//! `maps/<이름>.yaml`: 프로빈스(생산 시설과 허브 포함), 간선, 강, 철도. 바닷길은 파일에 없고 다각형에서 만든다.

use sim::{Edge, Lane, Province, ProvinceId, River, TerrainId, World};

use crate::error::Problems;
use crate::files::{MapFile, ProvinceFile, RiverFile};
use crate::keys::Keys;
use crate::rules::RuleKeys;
use crate::{LoadError, MAX_PROVINCES};

/// 맵 파일을 검증해 `world`의 프로빈스를 채운다. 프로빈스의 키 → 번호를 돌려준다. 시나리오가
/// 키로 가리키기 때문이다.
pub(crate) fn build(
    world: &mut World,
    rule_keys: &RuleKeys,
    file: MapFile,
) -> Result<Keys, LoadError> {
    let mut p = Problems::default();
    p.at_most("provinces", file.provinces.len(), MAX_PROVINCES);
    p.finish("")?;

    let province = Keys::new(
        "province",
        file.provinces.iter().map(|p| p.id.as_str()).collect(),
    )?;
    if province.len() == 0 {
        return Err(LoadError::invalid("map has no provinces"));
    }

    world.provinces = provinces(world, rule_keys, &province, &file.provinces)?;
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
        add_lanes(world, &near);
    } else if file.provinces.iter().any(|p| !p.polygon.is_empty()) {
        return Err(LoadError::invalid("polygons require map geometry"));
    }
    add_rivers(world, &province, &file.rivers)?;
    add_railways(world, &province, &file.railways)?;
    Ok(province)
}

/// 프로빈스를 검증해 번호 순의 목록을 만든다. 간선은 아직 없다.
fn provinces(
    world: &World,
    rule_keys: &RuleKeys,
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
        let economy = &world.rules.economy;
        let hub = level(f, "hub", f.hub, economy.hub_storage.len())?;
        let factory = level(f, "factory", f.factory, economy.factory_output.len())?;
        if (hub > 0 || factory > 0) && !passable {
            return Err(LoadError::invalid(format!(
                "province {:?}: a hub or a factory must be passable",
                f.id
            )));
        }
        if f.coast && !passable {
            return Err(LoadError::invalid(format!(
                "province {:?}: only land can be coast",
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
            hub,
            factory,
            coast: f.coast,
            edges: Vec::new(),
            lanes: Vec::new(),
        });
    }
    Ok(provinces.into_iter().flatten().collect())
}

/// 시설의 레벨. 0은 시설이 없다는 뜻이고, `most`는 규칙의 표에 있는 가장 높은 레벨이다.
fn level(f: &ProvinceFile, what: &str, level: i64, most: usize) -> Result<u8, LoadError> {
    u8::try_from(level)
        .ok()
        .filter(|&l| usize::from(l) <= most)
        .ok_or_else(|| {
            LoadError::invalid(format!(
                "province {:?}: {what} level {level} out of range [0, {most}]",
                f.id
            ))
        })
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

/// 바닷길: 변을 맞댄 두 칸 가운데 하나라도 바다이고, 다른 하나가 바다나 걸을 수 있는 땅인 것. `near`는 칸마다
/// 변을 맞댄 칸이고 번호 순이다.
fn add_lanes(world: &mut World, near: &[Vec<usize>]) {
    for (index, neighbours) in near.iter().enumerate() {
        let from = ProvinceId::from_index(index);
        let open = |p| world.is_sea(p) || world.passable(p);
        let by_ship = |to| (world.is_sea(from) || world.is_sea(to)) && open(from) && open(to);
        let (x, y) = (world.province(from).x, world.province(from).y);
        let lanes = neighbours.iter().copied().map(ProvinceId::from_index);
        let lanes = lanes.filter(|&to| by_ship(to)).map(|to| {
            let there = world.province(to);
            let (dx, dy) = (i64::from(there.x - x), i64::from(there.y - y));
            Lane {
                to,
                distance: rounded_root(dx * dx + dy * dy).max(1),
            }
        });
        let lanes = lanes.collect();
        world.provinces[index].lanes = lanes;
    }
}

/// 가장 가까운 정수의 제곱근. 간선의 거리를 재는 생성기와 같은 식이다.
fn rounded_root(square: i64) -> i64 {
    let root = square.isqrt();
    // (root + 0.5)² = root² + root + 0.25라, 나머지가 root를 넘으면 위의 정수가 더 가깝다.
    root + i64::from(square - root * root > root)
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
        let most = world.rules.economy.rail_capacity.len();
        let level = u8::try_from(*level)
            .ok()
            .filter(|&l| l > 0 && usize::from(l) <= most)
            .ok_or_else(|| {
                LoadError::invalid(format!(
                    "railway {n}: level {level} out of range [1, {most}]"
                ))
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
