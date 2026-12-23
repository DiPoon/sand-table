//! 허브와 철도.
//!
//! 시설이 있는 도시마다 허브를 두고, 거기서 닿지 않는 땅에 허브를 더한다. 땅덩어리마다 뿌리가 하나 있고(본토는 중심 도시,
//! 바다 건너는 시설이 가장 큰 도시), 철도는 뿌리에서 허브마다 뻗는다.
//!
//! 여기까지는 해협의 양쪽이 이어진 것으로 보고 정한 다음, 해협 위의 철도만 걷는다. 나라의 땅을 정할 때와 같다. 끊긴 것으로
//! 보고 정하면 해협에서 먼 허브와 철도까지 달라진다. 그다음에 바다가 있어야 하는 것만 더한다([`ports`]).

use crate::choose::first_max_by_key;
use crate::earth::fleet::Fleet;
use crate::earth::place::Strait;
use crate::graph::components;
use crate::map::{Edge, Map};
use crate::supply::{faction_graph, lay_railways, level};

/// 어느 땅도 가장 가까운 허브에서 이 걸음보다 멀지 않다. 전선 어디에나 쌓아 둘 곳이 하루
/// 남짓 걸어 닿는 데 있다. 지어낸 지도의 생성기처럼 지형까지 치지는 않는다.
const SPAN: u64 = 4;

/// 나라마다 허브와 철도를 놓는다.
pub(crate) fn supply(map: &mut Map, straits: &[Strait], fleets: &[Fleet]) {
    let roads = map.edges.len();
    for &Strait { ends: [a, b], .. } in straits {
        let distance = (map.provinces[a].at).distance(map.provinces[b].at).max(1);
        for p in [a, b] {
            map.edges_of[p].push(map.edges.len());
        }
        map.edges.push(Edge {
            a: a.min(b),
            b: a.max(b),
            distance,
            river: None,
            rail: None,
        });
    }
    for f in 0..map.factions.len() {
        let hubs = place_hubs(map, f);
        for &h in &hubs {
            map.provinces[h].hub = level(map, f, h);
        }
        let roots = roots(map, f, &hubs);
        lay_railways(map, f, &hubs, &roots);
    }
    // 해협은 다시 바다다.
    map.edges.truncate(roads);
    for edges in &mut map.edges_of {
        edges.retain(|&e| e < roads);
    }
    for f in 0..map.factions.len() {
        ports(map, f, fleets);
    }
}

/// 바다로 싣고 내릴 항구. 함대의 항구에는 허브가 있어야 하고, 나라의 땅이 여럿으로 갈라져 있으면 땅마다 항구가 하나는 있어야 바다
/// 건너로 보급을 보내고 받는다. 없는 곳에만 레벨 1의 허브를 더하고 가까운 철도에 잇는다. 한 칸뿐인 땅(핀섬)에는 두지 않는다.
fn ports(map: &mut Map, f: usize, fleets: &[Fleet]) {
    let near: Vec<Vec<usize>> = (0..map.provinces.len())
        .map(|p| map.neighbours(p).map(|(_, n)| n).collect())
        .collect();
    let pieces = components(&near, |p| map.faction_of(p) == Some(f));
    let mut added: Vec<usize> = (fleets.iter())
        .filter(|fleet| fleet.faction == f && map.provinces[fleet.port].hub == 0)
        .map(|fleet| fleet.port)
        .collect();
    let graph = faction_graph(map, f, |_, _| 1);
    for piece in pieces
        .iter()
        .filter(|piece| pieces.len() > 1 && piece.len() > 1)
    {
        let is_port = |&p: &usize| {
            let hub = map.provinces[p].hub > 0 || added.contains(&p);
            hub && !map.seas_of[p].is_empty()
        };
        if piece.iter().any(is_port) {
            continue;
        }
        // 그 땅의 어디서나 가까운 해안. 같으면 번호가 작은 것이다.
        let shores = piece.iter().filter(|&&p| !map.seas_of[p].is_empty());
        let port = shores.min_by_key(|&&p| {
            let steps = graph.shortest_from(&[p]).distance;
            (steps.into_iter().flatten().sum::<u64>(), p)
        });
        added.extend(port);
    }
    for port in added {
        // 철도가 지나거나 허브가 있는 칸까지.
        let served = |p: &usize| {
            let rail = |(e, _): (usize, usize)| map.edges[e].rail.is_some();
            map.provinces[*p].hub > 0 || map.neighbours(*p).any(rail)
        };
        let served: Vec<usize> = map.land_provinces().filter(served).collect();
        map.provinces[port].hub = level(map, f, port);
        let before: Vec<Option<u32>> = map.edges.iter().map(|edge| edge.rail).collect();
        lay_railways(map, f, &[port], &served);
        for (edge, before) in map.edges.iter_mut().zip(before) {
            edge.rail = before.or(edge.rail);
        }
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
