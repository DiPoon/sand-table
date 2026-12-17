//! 나라, 칸의 이름, 주, 시설, 승점.

use std::collections::{BTreeMap, BTreeSet};

use crate::GenerateError;
use crate::earth::files::{GeoError, Geography};
use crate::earth::place::bodies;
use crate::earth::terrain::{HALF, Lens};
use crate::geometry::Point;
use crate::graph::{Graph, components};
use crate::map::{Faction, Map, State, Terrain};
use crate::supply::km;

/// 국경에서 떨어져 나온 조각이 이보다 작으면 둘레의 나라에 넣는다. 격자가 굵어 생기는 것이다.
const CRUMB: usize = 3;
/// 수도의 승점.
const CAPITAL_VICTORY_POINTS: u32 = 30;
/// 다른 도시의 승점: 사람이 이만큼 이상이면 이만큼. 도시가 큰 순이다.
const CITY_VICTORY_POINTS: [(i64, u32); 6] = [
    (5_000_000, 10),
    (2_000_000, 7),
    (1_000_000, 5),
    (700_000, 3),
    (400_000, 2),
    (200_000, 1),
];

/// 칸마다 나라를 정하고 이름을 붙이고, 나라마다 주와 시설을 둔다. 도시마다([`Geography::cities`]의
/// 차례) 그것이 든 칸을 돌려준다.
pub(crate) fn settle(
    geo: &Geography,
    owner: &[usize],
    straits: &[(usize, usize)],
    map: &mut Map,
) -> Result<Vec<Option<usize>>, GenerateError> {
    let city_cells = city_cells(geo, owner, map);
    // 해협의 칸은 표가 정한 이름이다.
    let strait_names: BTreeMap<usize, &String> = (geo.setup.straits.iter().zip(straits))
        .flat_map(|(strait, &(a, b))| [(a, &strait.names[0]), (b, &strait.names[1])])
        .collect();
    let country = countries(geo, owner, map);
    name_provinces(geo, &city_cells, &strait_names, &country, map);
    // 나라가 가진 큰 도시에는 사람의 수에 따라 승점이 있다. 수도의 것은 아래에서 덮어쓴다.
    for (city, cell) in geo.cities.iter().zip(&city_cells).rev() {
        let Some(cell) = *cell else { continue };
        let worth = (CITY_VICTORY_POINTS.iter()).find(|&&(people, _)| city.people >= people);
        if let Some(&(_, points)) = worth.filter(|_| country[cell].is_some()) {
            map.provinces[cell].victory_points = points;
        }
    }

    for (f, setup) in geo.setup.countries.iter().enumerate() {
        let cell = |name: &String| {
            let at = geo.cities.iter().position(|c| &c.key == name);
            let cell = city_cells[at.expect("읽을 때 확인한 도시")];
            cell.filter(|&cell| country[cell] == Some(f))
                .ok_or_else(|| {
                    GeoError::Setup(format!("{name} is not on the land of {}", setup.id))
                })
        };
        let capital = cell(&setup.capital)?;
        // 주의 씨앗: 수도와, 시설이 있는 도시들. 한 칸에 둘이 들면 뒤의 시설이 앞의 것을 덮어쓰므로
        // 거부한다.
        let mut seats = vec![(capital, &setup.capital)];
        for (name, &level) in &setup.factories {
            let seat = cell(name)?;
            if name != &setup.capital {
                if let Some((_, other)) = seats.iter().find(|&&(taken, _)| taken == seat) {
                    let text = format!(
                        "{}: {other} and {name} are in the same province; keep one of them",
                        setup.id
                    );
                    return Err(GeoError::Setup(text).into());
                }
                seats.push((seat, name));
            }
            let province = &mut map.provinces[seat];
            province.terrain = Terrain::Urban;
            province.factory = level;
        }
        map.provinces[capital].victory_points = CAPITAL_VICTORY_POINTS;
        let seats = seats.into_iter().map(|(seat, _)| seat).collect();
        let states = states(map, f, &country, seats);
        map.factions.push(Faction {
            key: setup.id.clone(),
            name: setup.name.clone(),
            capital,
            states,
        });
    }
    for (p, province) in map.provinces.iter_mut().enumerate() {
        province.key = format!("p{:04}", p + 1);
    }
    Ok(city_cells)
}

/// 도시마다 그 도시가 든 육지 칸. 바닷가의 도시가 물의 칸에 들면 같은 땅덩어리의 가장 가까운 칸이다.
/// 칸이 없는 작은 섬의 도시는 어디에도 들지 않는다(로도스가 본토의 칸이 되지 않는다).
fn city_cells(geo: &Geography, owner: &[usize], map: &Map) -> Vec<Option<usize>> {
    let lens = Lens::of(geo);
    let grid = &geo.land;
    // 픽셀마다 속한 땅덩어리.
    let mut body = vec![None; grid.values.len()];
    for (k, pixels) in (bodies(geo, 1, |i| grid.values[i] >= HALF).iter()).enumerate() {
        for &i in pixels {
            body[i] = Some(k);
        }
    }
    // 자리 `at`의 땅덩어리. 바닷가라 물의 픽셀에 들면 두 걸음 안의 것을 본다.
    let body_at = |at: Point| {
        let mut around = vec![lens.pixel_at(grid, at)];
        for _ in 0..2 {
            let next: Vec<usize> = around.iter().flat_map(|&i| grid.beside(i)).collect();
            around.extend(next);
        }
        around.into_iter().find_map(|i| body[i])
    };
    let land: Vec<(usize, Option<usize>)> = (map.land_provinces())
        .map(|p| (p, body_at(map.provinces[p].at)))
        .collect();
    let body_of: BTreeMap<usize, Option<usize>> = land.iter().copied().collect();
    (geo.cities.iter())
        .map(|city| {
            let at = lens.scale.to_map(city.at);
            let home = body_at(at);
            let cell = owner[lens.pixel_at(grid, at)];
            if home.is_some() && body_of.get(&cell) == Some(&home) {
                return Some(cell);
            }
            (land.iter())
                .filter(|&&(_, body)| home.is_some() && body == home)
                .map(|&(p, _)| p)
                .min_by_key(|&p| (map.provinces[p].at.distance_squared(at), p))
        })
        .collect()
}

/// 육지 칸의 이름: 칸에 든 가장 큰 도시. 도시가 없으면 같은 나라의 가장 가까운 도시에서 본 방향을
/// 붙인다(`민스크 북동`). 호수는 자료의 이름이고, 바다에는 이름이 없다.
fn name_provinces(
    geo: &Geography,
    city_cells: &[Option<usize>],
    strait_names: &BTreeMap<usize, &String>,
    country: &[Option<usize>],
    map: &mut Map,
) {
    let scale = geo.setup.scale;
    // 도시는 사람이 많은 순이라, 먼저 나온 것이 칸의 이름이 된다.
    let mut called: BTreeMap<usize, String> = (strait_names.iter())
        .map(|(&cell, &name)| (cell, name.clone()))
        .collect();
    let mut taken: BTreeSet<String> = called.values().cloned().collect();
    for (city, cell) in geo.cities.iter().zip(city_cells) {
        let Some(cell) = cell.filter(|cell| !called.contains_key(cell)) else {
            continue;
        };
        let mut name = geo.shown(&city.name).clone();
        if taken.contains(&name) {
            // 같은 이름의 더 큰 도시가 있다: `트리폴리(북부주)`.
            name = format!("{name}({})", division(geo, city.at));
        }
        taken.insert(name.clone());
        called.insert(cell, name);
    }
    for p in 0..map.provinces.len() {
        let at = map.provinces[p].at;
        let name = match map.provinces[p].terrain {
            Terrain::Sea => String::new(),
            Terrain::Lake => (geo.frame.lakes.iter())
                .min_by_key(|lake| {
                    let middle = Point {
                        x: lake.1,
                        y: lake.2,
                    };
                    scale.to_map(middle).distance_squared(at)
                })
                .map_or_else(String::new, |lake| geo.shown(&lake.0).clone()),
            _ => match called.get(&p) {
                Some(name) => name.clone(),
                None => {
                    let nearest = (called.iter())
                        .min_by_key(|&(&cell, _)| {
                            let abroad = country[cell] != country[p];
                            (abroad, map.provinces[cell].at.distance_squared(at), cell)
                        })
                        .expect("도시가 있다");
                    let from = map.provinces[*nearest.0].at;
                    let base = format!("{} {}", nearest.1, direction(from, at));
                    // 같은 방향에 둘째가 있으면 번호를 붙인다.
                    (1..)
                        .map(|n| match n {
                            1 => base.clone(),
                            _ => format!("{base} {n}"),
                        })
                        .find(|name| !taken.contains(name))
                        .expect("번호는 끝이 없다")
                }
            },
        };
        taken.insert(name.clone());
        map.provinces[p].name = name;
    }
}

/// 실제 km의 자리 `at`이 든 행정구역의 이름.
fn division(geo: &Geography, at: Point) -> &str {
    let pixel = Lens::of(geo).pixel_at(&geo.region, geo.setup.scale.to_map(at));
    let region = usize::from(geo.region.values[pixel]);
    (region.checked_sub(2)).map_or("", |r| geo.frame.regions[r].2.as_str())
}

/// `from`에서 본 `to`의 방향. 지도의 위가 북쪽이다.
fn direction(from: Point, to: Point) -> &'static str {
    let (east, south) = (to.x - from.x, to.y - from.y);
    // 한 축이 다른 축의 5/12(tan 22.5°)보다 작으면 없는 것으로 친다.
    let counts = |n: i64, other: i64| n.abs() * 12 > other.abs() * 5;
    let (ew, ns) = (counts(east, south), counts(south, east));
    match (ew, ns) {
        (true, true) => match (south < 0, east > 0) {
            (true, true) => "북동",
            (true, false) => "북서",
            (false, true) => "남동",
            (false, false) => "남서",
        },
        (true, false) if east > 0 => "동쪽",
        (true, false) => "서쪽",
        _ if south < 0 => "북쪽",
        _ => "남쪽",
    }
}

/// 육지 칸마다 가진 나라(표의 차례). 칸이 덮는 땅에서 가장 넓은 나라다. 걸어서 닿을 수 없는
/// 섬은 누구의 것도 아니다: 나라는 땅이 한 칸도 없어야 지는데(rules.md §10), 닿을 수 없는 칸을
/// 가진 나라는 질 수 없기 때문이다.
fn countries(geo: &Geography, owner: &[usize], map: &Map) -> Vec<Option<usize>> {
    // 격자의 행정구역 번호 → 나라. 행정구역의 부호가 나라의 부호보다 먼저다.
    let given = |code: &String| {
        let countries = &geo.setup.countries;
        countries.iter().position(|c| c.land.contains(code))
    };
    let holder: Vec<Option<usize>> = (geo.frame.regions.iter())
        .map(|(country, division, _)| given(division).or_else(|| given(country)))
        .collect();
    let mut votes: Vec<BTreeMap<Option<usize>, usize>> = vec![BTreeMap::new(); map.provinces.len()];
    for (i, &cell) in owner.iter().enumerate() {
        let region = usize::from(geo.region.values[i]);
        if geo.land.values[i] >= HALF && region >= 2 {
            *votes[cell].entry(holder[region - 2]).or_default() += 1;
        }
    }
    let near: Vec<Vec<usize>> = (0..map.provinces.len())
        .map(|p| map.neighbours(p).map(|(_, n)| n).collect())
        .collect();
    let is_land = |p: usize| map.provinces[p].terrain.is_land();
    let mainland = components(&near, is_land)
        .into_iter()
        .max_by_key(Vec::len)
        .unwrap_or_default();
    let mut country = vec![None; map.provinces.len()];
    for &p in &mainland {
        let most = votes[p]
            .iter()
            .max_by_key(|&(f, n)| (n, std::cmp::Reverse(f)));
        country[p] = most.and_then(|(&f, _)| f);
    }

    // 부스러기를 둘레에서 가장 많이 맞닿은 나라에 넣는다.
    for f in (0..geo.setup.countries.len()).map(Some) {
        for piece in components(&near, |p| country[p] == f) {
            if piece.len() >= CRUMB {
                continue;
            }
            let mut around: BTreeMap<Option<usize>, usize> = BTreeMap::new();
            for &n in piece.iter().flat_map(|&p| &near[p]) {
                if country[n] != f {
                    *around.entry(country[n]).or_default() += 1;
                }
            }
            if let Some((&other, _)) = around
                .iter()
                .max_by_key(|&(f, n)| (n, std::cmp::Reverse(f)))
            {
                for p in piece {
                    country[p] = other;
                }
            }
        }
    }
    country
}

/// 나라의 땅을, 걸어서 가장 가까운 씨앗에 따라 주로 나눈다. 씨앗이 없는 땅덩어리는 통째로 한
/// 주이고, 번호가 가장 작은 칸이 주도다. 만든 주의 번호를 돌려준다.
fn states(map: &mut Map, f: usize, country: &[Option<usize>], mut seats: Vec<usize>) -> Vec<usize> {
    let mut roads = Graph::new(map.provinces.len());
    for edge in &map.edges {
        if country[edge.a] == Some(f) && country[edge.b] == Some(f) {
            roads.connect(edge.a, edge.b, km(edge));
        }
    }
    let nearest = loop {
        let nearest = roads.shortest_from(&seats).nearest;
        let lone = (0..country.len()).find(|&p| country[p] == Some(f) && nearest[p].is_none());
        match lone {
            Some(p) => seats.push(p),
            None => break nearest,
        }
    };
    let first = map.states.len();
    for &seat in &seats {
        map.states.push(State {
            key: format!("s{:02}", map.states.len() + 1),
            name: map.provinces[seat].name.clone(),
            capital: seat,
            provinces: Vec::new(),
            faction: f,
        });
    }
    for p in (0..country.len()).filter(|&p| country[p] == Some(f)) {
        let state = first + nearest[p].expect("모든 칸에 닿을 때까지 씨앗을 더했다");
        map.states[state].provinces.push(p);
        map.provinces[p].state = Some(state);
    }
    (first..map.states.len()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directions() {
        let origin = Point { x: 0, y: 0 };
        let of = |x, y| direction(origin, Point { x, y });
        assert_eq!([of(0, -9), of(9, -9), of(9, 1)], ["북쪽", "북동", "동쪽"]);
        assert_eq!([of(9, 9), of(1, 9), of(-9, 9)], ["남동", "남쪽", "남서"]);
        assert_eq!([of(-9, 0), of(-9, -9)], ["서쪽", "북서"]);
    }
}
