//! 점대칭 지도(이슈 #37 §22.1): 두 진영이 똑같은 조건에서 시작하는 대전의 지도다.
//!
//! 맵을 가운데 점에서 반 바퀴 돌리면 자기 자신과 겹친다. 자리 `(x, y)`의 짝은
//! `(가로 − x, 세로 − y)`다. 자리를 뿌릴 때 짝을 바로 다음 번호로 함께 놓으므로, 번호 `p`의 짝은
//! 늘 `p ^ 1`이다([`twin`]).
//!
//! **번호가 한쪽을 편들지 않는다.** 시뮬레이션은 같은 값이면 번호가 작은 쪽을 먼저 고른다(같은
//! 거리의 허브, 같은 비용의 길). 짝끼리 붙은 번호에서는 `p < q`이면 `p ^ 1 < q ^ 1`이다(서로
//! 짝인 둘만 빼고). 그래서 한 진영이 번호로 고른 것의 짝을 상대 진영도 고른다. 군단과 사단의
//! 번호도 두 진영이 번갈아 받는다.
//!
//! 만드는 순서는 이렇다. 자리, 높이, 지형, 강은 맵 전체를 만들면서 짝을 맞춘다. 진영의 몫은
//! 절반([`split`])만 보통의 단계로 채운 다음 짝에 그대로 옮긴다([`complete`]).

use crate::GenerateError;
use crate::choose::first_max_by_key;
use crate::map::{Division, Edge, Faction, Map, State, Terrain};
use crate::states::road_graph;

/// 프로빈스 `p`의 짝.
pub(crate) fn twin(p: usize) -> usize {
    p ^ 1
}

fn broken(what: &str) -> GenerateError {
    GenerateError::Asymmetric(what.to_string())
}

/// 프로빈스마다의 이웃이 짝을 이루는가. 경계의 좌표를 반올림하다가 아주 짧은 변이 한쪽에서만
/// 사라질 수 있다. 그런 시드는 쓰지 않는다.
pub(crate) fn check_neighbours(near: &[Vec<usize>]) -> Result<(), GenerateError> {
    let matches = near.iter().enumerate().all(|(p, neighbours)| {
        let mut twins: Vec<usize> = neighbours.iter().map(|&n| twin(n)).collect();
        twins.sort_unstable();
        twins == near[twin(p)]
    });
    matches.then_some(()).ok_or_else(|| broken("borders"))
}

/// 짝끼리 같은 지형을 준다. 높이가 같은 둘 사이에서 지형의 몫이 끊기면 한쪽만 받기 때문이다.
/// 물과 육지는 이미 짝이 맞아야 한다: 가장 큰 육지 덩어리가 둘로 갈라진 맵은 쓰지 않는다.
pub(crate) fn pair_terrain(terrain: &mut [Terrain]) -> Result<(), GenerateError> {
    for [first, second] in terrain.as_chunks_mut::<2>().0 {
        if first.is_land() != second.is_land() {
            return Err(broken("land"));
        }
        *second = *first;
    }
    Ok(())
}

/// 강이 흐르는 변의 짝에도 강을 낸다. 크기가 다르면 큰 쪽이다.
pub(crate) fn pair_rivers(map: &mut Map) {
    let rivers: Vec<_> = map
        .edges
        .iter()
        .map(|edge| edge.river.max(map.edges[twin_edge(map, edge)].river))
        .collect();
    for (edge, river) in map.edges.iter_mut().zip(rivers) {
        edge.river = river;
    }
}

/// 짝인 두 프로빈스를 잇는 변의 번호.
fn twin_edge(map: &Map, edge: &Edge) -> usize {
    map.edge_between(twin(edge.a), twin(edge.b))
        .expect("이웃은 짝이 맞는다")
}

/// 첫 진영의 육지: 가운데에서 가장 먼 육지와 그 짝 가운데 앞의 것이 더 가까운 절반. 나머지는 모두
/// 그 짝이다.
pub(crate) fn split(map: &Map) -> Result<Vec<usize>, GenerateError> {
    let far = |p: usize| {
        let at = map.provinces[p].at;
        let (dx, dy) = (2 * at.x - map.width, 2 * at.y - map.height);
        dx * dx + dy * dy
    };
    let start = first_max_by_key(map.land_provinces(), far).ok_or_else(|| broken("land"))?;
    let distance = road_graph(map).shortest_from(&[start]).distance;
    // 짝에서 잰 거리는 짝의 거리다.
    let nearer = |p: usize| (distance[p], p) < (distance[twin(p)], twin(p));
    let half: Vec<usize> = map.land_provinces().filter(|&p| nearer(p)).collect();

    let mut seen = vec![false; map.provinces.len()];
    seen[start] = true;
    let mut reached = vec![start];
    let mut next = 0;
    while let Some(&here) = reached.get(next) {
        next += 1;
        for (_, n) in map.neighbours(here) {
            if !seen[n] && nearer(n) {
                seen[n] = true;
                reached.push(n);
            }
        }
    }
    if reached.len() != half.len() {
        return Err(broken("territory"));
    }
    Ok(half)
}

/// 첫 진영의 것을 모두 짝에 옮겨 둘째 진영을 만든다.
pub(crate) fn complete(map: &mut Map) {
    let states = map.states.len();
    for p in 0..map.provinces.len() {
        let Some(state) = map.provinces[p].state.filter(|&s| s < states) else {
            continue;
        };
        let (terrain, victory_points, hub, factory) = {
            let p = &map.provinces[p];
            (p.terrain, p.victory_points, p.hub, p.factory)
        };
        let other = &mut map.provinces[twin(p)];
        other.state = Some(states + state);
        other.terrain = terrain;
        other.victory_points = victory_points;
        other.hub = hub;
        other.factory = factory;
    }
    for e in 0..map.edges.len() {
        if let Some(level) = map.edges[e].rail {
            let other = twin_edge(map, &map.edges[e]);
            map.edges[other].rail = Some(level);
        }
    }
    for s in 0..states {
        let State {
            capital, provinces, ..
        } = &map.states[s];
        let state = State {
            key: String::new(),
            name: String::new(),
            capital: twin(*capital),
            provinces: provinces.iter().map(|&p| twin(p)).collect(),
            faction: 1,
        };
        map.states.push(state);
    }
    let first = &map.factions[0];
    let second = Faction {
        key: String::new(),
        name: String::new(),
        capital: twin(first.capital),
        states: first.states.iter().map(|&s| states + s).collect(),
    };
    map.factions.push(second);
    // 두 진영이 번갈아 번호를 받는다: 첫 진영의 k번째는 2k, 둘째의 k번째는 2k + 1이다.
    let armies = std::mem::take(&mut map.armies);
    for (k, army) in armies.into_iter().enumerate() {
        for faction in 0..2 {
            let mut army = army.clone();
            army.key = format!("a{}", 2 * k + faction + 1);
            army.faction = faction;
            map.armies.push(army);
        }
    }
    let divisions = std::mem::take(&mut map.divisions);
    for division in divisions {
        let other = Division {
            faction: 1,
            unit: division.unit,
            name: division.name.clone(),
            at: twin(division.at),
            army: 2 * division.army + 1,
        };
        map.divisions.push(Division {
            army: 2 * division.army,
            ..division
        });
        map.divisions.push(other);
    }
}
