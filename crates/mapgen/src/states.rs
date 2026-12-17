//! 주. 서로 멀리 떨어진 씨앗에서 영역을 키워, 이어진 육지 프로빈스를 평균 아홉
//! 개씩 묶는다(land-war-plan.md §4의 6번, §12의 M1 기록).

use sim::SplitMix64;

use crate::choose::pick;
use crate::graph::Graph;
use crate::map::{Map, State};

/// 주 하나의 평균 프로빈스 수.
const STATE_SIZE: usize = 9;
/// 이보다 작은 주는 이웃 주에 합친다.
const MIN_STATE_SIZE: usize = 3;

/// 주를 만든다. 주의 키, 이름, 경제, 진영은 뒤의 단계가 채운다.
pub(crate) fn states(rng: &mut SplitMix64, map: &mut Map, factions: u32) {
    let land: Vec<usize> = map.land_provinces().collect();
    let factions = usize::try_from(factions).expect("진영은 여덟까지");
    divide(rng, map, &land, 2 * factions);
}

/// 이어진 육지 `land`를 적어도 `fewest`개의 주로 나눈다.
pub(crate) fn divide(rng: &mut SplitMix64, map: &mut Map, land: &[usize], fewest: usize) {
    let count = ((land.len() + STATE_SIZE / 2) / STATE_SIZE).max(fewest);

    // 씨앗: 무작위로 하나, 그다음부터는 이미 고른 씨앗들에서 가장 먼 육지(먼 점 고르기).
    // 거리끼리 견주기만 하므로 제곱을 쓴다.
    let mut seeds = vec![land[pick(rng, land.len())]];
    let mut nearest_seed = vec![i64::MAX; map.provinces.len()];
    while seeds.len() < count {
        let last = map.provinces[seeds[seeds.len() - 1]].at;
        let mut farthest = land[0];
        for &p in land {
            let d = map.provinces[p].at.distance_squared(last);
            nearest_seed[p] = nearest_seed[p].min(d);
            if nearest_seed[p] > nearest_seed[farthest] {
                farthest = p;
            }
        }
        seeds.push(farthest);
    }

    // 씨앗마다 그 씨앗이 가장 가까운(육지 간선의 km로) 육지를 모은다.
    let mut inside = vec![false; map.provinces.len()];
    for &p in land {
        inside[p] = true;
    }
    let mut roads = road_graph(map);
    for (p, links) in roads.links.iter_mut().enumerate() {
        links.retain(|link| inside[p] && inside[link.to]);
    }
    let nearest = roads.shortest_from(&seeds).nearest;
    // 프로빈스마다 속한 주(씨앗의 차례). 물은 어느 주에도 속하지 않는다.
    let mut owner: Vec<Option<usize>> = vec![None; map.provinces.len()];
    let mut members: Vec<Vec<usize>> = vec![Vec::new(); count];
    for &p in land {
        let s = nearest[p].expect("육지는 한 덩어리라 모든 씨앗에서 닿는다");
        owner[p] = Some(s);
        members[s].push(p);
    }
    merge_small_states(map, &mut owner, &mut members);

    for mut provinces in members.into_iter().filter(|m| !m.is_empty()) {
        provinces.sort_unstable();
        let capital = closest_to_centroid(map, &provinces);
        let id = map.states.len();
        for &p in &provinces {
            map.provinces[p].state = Some(id);
        }
        map.states.push(State {
            key: String::new(),
            name: String::new(),
            capital,
            provinces,
            faction: 0,
        });
    }
}

/// 육지 간선의 그래프. 비용은 km다.
pub(crate) fn road_graph(map: &Map) -> Graph {
    let mut graph = Graph::new(map.provinces.len());
    for edge in &map.edges {
        graph.connect(
            edge.a,
            edge.b,
            u64::try_from(edge.distance).expect("거리는 양수다"),
        );
    }
    graph
}

/// 너무 작은 주(프로빈스 셋 미만)를 가장 작은 이웃 주에 합친다. 합치면 다른 주가 다시
/// 작아질 일은 없지만, 합쳐서 큰 이웃이 생기는 순서에 따라 결과가 달라지므로 바뀌는 것이
/// 없을 때까지 처음부터 되풀이한다.
fn merge_small_states(map: &Map, owner: &mut [Option<usize>], members: &mut [Vec<usize>]) {
    let mut changed = true;
    while changed {
        changed = false;
        for s in 0..members.len() {
            if members[s].is_empty() || members[s].len() >= MIN_STATE_SIZE {
                continue;
            }
            // 이웃한 주 가운데 가장 작은 것(크기가 같으면 먼저 만난 것).
            let mut smallest: Option<usize> = None;
            for &p in &members[s] {
                for (_, n) in map.neighbours(p) {
                    let Some(o) = owner[n] else {
                        continue; // 나누지 않는 땅
                    };
                    if o != s && smallest.is_none_or(|b| members[o].len() < members[b].len()) {
                        smallest = Some(o);
                    }
                }
            }
            let Some(into) = smallest else { continue };
            let moved = std::mem::take(&mut members[s]);
            for &p in &moved {
                owner[p] = Some(into);
            }
            members[into].extend(moved);
            changed = true;
        }
    }
}

/// 프로빈스들의 무게중심에 가장 가까운 프로빈스(같으면 번호가 작은 것).
///
/// 무게중심은 좌표의 합 ÷ 개수라 정수가 아닐 수 있다. 모든 좌표에 개수를 곱해서 견주면
/// 나눗셈 없이 정확하다: `|n·p − Σ|²`가 가장 작은 `p`.
fn closest_to_centroid(map: &Map, provinces: &[usize]) -> usize {
    let n = i64::try_from(provinces.len()).expect("작은 수");
    let sum_x: i64 = provinces.iter().map(|&p| map.provinces[p].at.x).sum();
    let sum_y: i64 = provinces.iter().map(|&p| map.provinces[p].at.y).sum();
    let off = |p: usize| {
        let at = map.provinces[p].at;
        let (dx, dy) = (n * at.x - sum_x, n * at.y - sum_y);
        (dx * dx + dy * dy, p)
    };
    provinces
        .iter()
        .copied()
        .min_by_key(|&p| off(p))
        .expect("주에는 프로빈스가 있다")
}
