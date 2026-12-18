//! 허브와 철도.
//!
//! 시설이 있는 도시마다 허브를 두고, 거기서 닿지 않는 땅에 허브를 더한다. 땅덩어리마다 뿌리가
//! 하나 있고(본토는 중심 도시, 바다 건너는 시설이 가장 큰 도시), 철도는 뿌리에서 허브마다 뻗는다.

use crate::choose::first_max_by_key;
use crate::graph::components;
use crate::map::Map;
use crate::supply::{faction_graph, lay_railways, level};

/// 어느 땅도 가장 가까운 허브에서 이 걸음보다 멀지 않다. 홉마다의 효율(economy.md §9)로 절반이
/// 닿는 거리다. 허브가 많을수록 생산품을 나누는 계산이 무거워서(economy.md §11), 지어낸 지도의
/// 생성기처럼 지형까지 치지는 않는다.
const SPAN: u64 = 4;

/// 나라마다 허브와 철도를 놓는다.
pub(crate) fn supply(map: &mut Map) {
    for f in 0..map.factions.len() {
        let hubs = place_hubs(map, f);
        for &h in &hubs {
            map.provinces[h].hub = level(map, f, h);
        }
        let roots = roots(map, f, &hubs);
        lay_railways(map, f, &hubs, &roots);
    }
}

/// 도시의 허브에서 시작해, 어느 땅도 허브에서 [`SPAN`]걸음보다 멀지 않을 때까지 더한다.
fn place_hubs(map: &Map, f: usize) -> Vec<usize> {
    let graph = faction_graph(map, f, |_, _| 1);
    let own: Vec<usize> = (map.land_provinces())
        .filter(|&p| map.faction_of(p) == Some(f))
        .collect();
    let mut hubs: Vec<usize> = (own.iter().copied())
        .filter(|&p| map.provinces[p].factory > 0)
        .collect();
    let mut distance = graph.shortest_from(&hubs).distance;
    loop {
        let far = |p: usize| distance[p].unwrap_or(u64::MAX);
        let Some(farthest) = first_max_by_key(own.iter().copied(), far) else {
            break;
        };
        if far(farthest) <= SPAN {
            break;
        }
        // 가장 먼 칸은 대개 바닷가나 국경의 끝이다. 거기까지 닿는 칸 가운데, 아직 닿지 않는
        // 칸을 가장 많이 덮는 곳에 둔다. 같으면 번호가 작은 것이다.
        let from_there = graph.shortest_from(&[farthest]).distance;
        let candidates =
            (own.iter().copied()).filter(|&p| from_there[p].is_some_and(|d| d <= SPAN));
        let covers = |p: usize| {
            let from_here = graph.shortest_from(&[p]).distance;
            let reached = |&&q: &&usize| far(q) > SPAN && from_here[q].is_some_and(|d| d <= SPAN);
            own.iter().filter(reached).count()
        };
        let hub = first_max_by_key(candidates, covers).expect("가장 먼 칸 자신이 있다");
        let hub = if covers(hub) > 0 { hub } else { farthest };
        hubs.push(hub);
        graph.add_source(&mut distance, hub);
    }
    hubs
}

/// 허브가 있는 땅덩어리마다 뿌리 하나: 중심 도시, 없으면 생산 시설이 가장 큰 허브.
fn roots(map: &Map, f: usize, hubs: &[usize]) -> Vec<usize> {
    let near: Vec<Vec<usize>> = (0..map.provinces.len())
        .map(|p| map.neighbours(p).map(|(_, n)| n).collect())
        .collect();
    let center = map.factions[f].center;
    components(&near, |p| map.faction_of(p) == Some(f))
        .iter()
        .filter_map(|piece| {
            let here = hubs.iter().copied().filter(|h| piece.contains(h));
            first_max_by_key(here, |h| (h == center, map.provinces[h].factory))
        })
        .collect()
}
