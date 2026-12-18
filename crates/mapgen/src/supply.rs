//! 보급 허브와 철도(land-war-plan.md §4의 8번, §12의 M1 기록).
//!
//! 많이 쌓아 둘 수 있는 칸은 허브뿐이다(economy.md §3). 그래서 진영의 어느 육지도 가장 가까운
//! 허브에서 [`HUB_SPAN`]칸보다 멀지 않게 허브를 놓고, 중심 도시에서 허브마다 철도를 놓는다.

use crate::choose::first_max_by_key;
use crate::graph::{Graph, Link};
use crate::map::{Edge, Map};
use crate::options::{HUB_SPAN, Rules};

/// 철도 하나를 이만큼 이상의 허브가 지나 쓰면 2등급이다.
const BUSY_RAIL: u32 = 3;
/// 철도의 가장 높은 레벨.
pub(crate) const MAX_RAIL: u32 = 2;

/// 허브의 가장 높은 레벨: 중심 도시의 것이다.
pub(crate) const MAX_HUB: u32 = 3;
/// 생산 시설이 이 레벨 이상인 칸(도시)의 허브는 레벨 2다.
const CITY_FACTORY: u32 = 2;

/// 허브의 처음 레벨. 생산품이 많이 나는 곳의 허브가 많이 쌓는다.
pub(crate) fn level(map: &Map, f: usize, hub: usize) -> u32 {
    if hub == map.factions[f].center {
        MAX_HUB
    } else if map.provinces[hub].factory >= CITY_FACTORY {
        2
    } else {
        1
    }
}

/// 진영마다 보급 허브와 철도를 놓는다.
pub(crate) fn supply(map: &mut Map, rules: &Rules) {
    // 거리는 평지로 친 km의 1,000분의 1(이동 비용이 ‰라서)이다.
    let reach = HUB_SPAN * u64::from(map.geometry.spacing) * 1_000;
    for f in 0..map.factions.len() {
        let hubs = place_hubs(map, rules, f, reach);
        for &h in &hubs {
            map.provinces[h].hub = level(map, f, h);
        }
        let center = map.factions[f].center;
        lay_railways(map, f, &hubs, &[center]);
    }
}

/// 진영 `f`의 육지만 지나는 그래프. `cost(간선, 들어가는 프로빈스)`가 길의 비용이다. 길은
/// 양쪽으로 비용이 다를 수 있다(들어가는 쪽의 지형을 따른다).
pub(crate) fn faction_graph(map: &Map, f: usize, cost: impl Fn(&Edge, usize) -> u64) -> Graph {
    let mut graph = Graph::new(map.provinces.len());
    for edge in &map.edges {
        if map.faction_of(edge.a) == Some(f) && map.faction_of(edge.b) == Some(f) {
            graph.links[edge.a].push(Link {
                to: edge.b,
                cost: cost(edge, edge.b),
            });
            graph.links[edge.b].push(Link {
                to: edge.a,
                cost: cost(edge, edge.a),
            });
        }
    }
    graph
}

/// 간선의 km.
pub(crate) fn km(edge: &Edge) -> u64 {
    u64::try_from(edge.distance).expect("거리는 양수다")
}

/// 진영 `f`의 허브들. 첫 허브는 중심 도시다. 그다음부터는 허브에서 가장 먼 육지가 `reach`보다
/// 멀면 그 육지가 속한 주의 주도에 허브를 둔다. 그 주도가 이미 허브이거나 이미 있는 허브에서
/// `reach`의 절반 안이면, 그 육지 자체에 둔다.
fn place_hubs(map: &Map, rules: &Rules, f: usize, reach: u64) -> Vec<usize> {
    // 비용: km × 들어가는 프로빈스의 이동 비용(‰).
    let graph = faction_graph(map, f, |edge, into| {
        let cost = rules.cost_of(map.provinces[into].terrain.key());
        km(edge) * u64::try_from(cost).expect("이동 비용은 양수다")
    });
    let own: Vec<usize> = map
        .land_provinces()
        .filter(|&p| map.faction_of(p) == Some(f))
        .collect();
    let mut hubs = vec![map.factions[f].center];
    let mut distance = graph.shortest_from(&hubs).distance;
    loop {
        // 가장 먼 육지(같으면 번호가 작은 것). 닿지 않는 육지는 무엇보다 멀다.
        let far = |p: usize| distance[p].unwrap_or(u64::MAX);
        let Some(farthest) = first_max_by_key(own.iter().copied(), far) else {
            break;
        };
        if far(farthest) <= reach {
            break;
        }
        let state = map.provinces[farthest].state.expect("육지는 주에 속한다");
        let seat = map.states[state].capital;
        let near_a_hub = distance[seat].is_some_and(|d| d < reach / 2);
        let hub = if hubs.contains(&seat) || near_a_hub {
            farthest
        } else {
            seat
        };
        hubs.push(hub);
        graph.add_source(&mut distance, hub);
    }
    hubs
}

/// 허브마다 가장 가까운 뿌리(`roots`. 보통 중심 도시)까지, 진영 안의 가장 짧은 길(km)을 따라 철도를
/// 놓는다. 길이 같으면 번호가 작은 프로빈스 쪽으로 간다. 허브 셋 이상이 지나는 구간은
/// 2등급이다.
pub(crate) fn lay_railways(map: &mut Map, f: usize, hubs: &[usize], roots: &[usize]) {
    let to_root = faction_graph(map, f, |edge, _| km(edge))
        .shortest_from(roots)
        .distance;
    let mut uses = vec![0u32; map.edges.len()];
    for &hub in hubs {
        let mut here = hub;
        while to_root[here] != Some(0) {
            // 뿌리 쪽으로 한 걸음: 거기까지의 거리 + 간선 = 여기까지의 거리인 이웃.
            let Some(here_km) = to_root[here] else {
                break;
            };
            let step = map
                .neighbours(here)
                .filter(|&(e, n)| to_root[n].is_some_and(|d| d + km(&map.edges[e]) == here_km))
                .min_by_key(|&(_, n)| n);
            let Some((e, next)) = step else { break };
            uses[e] += 1;
            here = next;
        }
    }
    for (edge, &n) in map.edges.iter_mut().zip(&uses) {
        if n > 0 {
            edge.rail = Some(if n >= BUSY_RAIL { MAX_RAIL } else { 1 });
        }
    }
}
