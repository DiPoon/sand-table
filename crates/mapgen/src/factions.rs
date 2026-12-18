//! 진영. 서로 먼 주에 중심 도시를 두고, 주마다 가장 가까운 중심 도시의 진영에 준다. 그러면
//! 가운데에 전선이 생긴다. 진영이 많으면 몫이 벌어지므로 국경의 주를 넘겨 맞춘다
//! (land-war-plan.md §4의 7번).

use std::collections::BTreeSet;

use crate::GenerateError;
use crate::choose::first_max_by_key;
use crate::graph::Graph;
use crate::map::{Faction, Map};

/// 맞추기가 목표로 하는 몫의 범위: 공정한 몫의 3/4배에서 13/10배.
const SHARE_LOW: (usize, usize) = (3, 4);
const SHARE_HIGH: (usize, usize) = (13, 10);

/// 진영 `count`개를 만들고 주를 나눠 준다. 진영의 키와 이름은 [`crate::names`]가 채운다.
pub(crate) fn factions(map: &mut Map, count: u32) -> Result<(), GenerateError> {
    let count = usize::try_from(count).expect("진영은 여덟까지");
    let graph = state_graph(map);

    let mut centers = vec![outermost(map)];
    // 그다음부터는 이미 고른 중심 도시들에서 (주의 그래프로) 가장 먼 주.
    while centers.len() < count {
        let distance = graph.shortest_from(&centers).distance;
        let farthest = first_max_by_key(
            (0..map.states.len()).filter(|&s| distance[s].is_some()),
            |s| distance[s],
        );
        match farthest {
            Some(s) if !centers.contains(&s) => centers.push(s),
            _ => return Err(GenerateError::NotEnoughStates),
        }
    }
    if count == 2 {
        // 첫 중심 도시를 둘째에서 가장 먼 주로 옮겨, 둘이 맵이 허락하는 만큼 멀어지게 한다.
        let distance = graph.shortest_from(&centers[1..]).distance;
        let farthest = first_max_by_key(
            (0..map.states.len()).filter(|&s| distance[s].is_some()),
            |s| distance[s],
        );
        centers[0] = farthest.expect("둘째 중심 도시에서는 적어도 그 자신에 닿는다");
    }

    let nearest = graph.shortest_from(&centers).nearest;
    let mut owner: Vec<usize> = nearest
        .iter()
        .map(|n| n.expect("육지는 한 덩어리라 주의 그래프도 이어져 있다"))
        .collect();
    balance(map, &graph, &mut owner, &centers);

    map.factions = centers
        .iter()
        .map(|&s| Faction {
            key: String::new(),
            name: String::new(),
            policy: None,
            center: map.states[s].capital,
            states: Vec::new(),
        })
        .collect();
    for (s, &f) in owner.iter().enumerate() {
        map.states[s].faction = f;
        map.factions[f].states.push(s);
    }
    Ok(())
}

/// 주도가 맵의 가운데에서 가장 먼 주. 첫 중심 도시다. 가운데는 (가로/2, 세로/2)라 정수가 아닐 수
/// 있으므로 좌표를 두 배로 해서 견준다.
fn outermost(map: &Map) -> usize {
    let from_middle = |s: usize| {
        let at = map.provinces[map.states[s].capital].at;
        let (dx, dy) = (2 * at.x - map.width, 2 * at.y - map.height);
        dx * dx + dy * dy
    };
    first_max_by_key(0..map.states.len(), from_middle).expect("주가 둘 이상이다")
}

/// 지금까지 나눈 주를 모두 가진 진영 하나를 만든다(점대칭 지도의 절반).
pub(crate) fn alone(map: &mut Map) {
    map.factions = vec![Faction {
        key: String::new(),
        name: String::new(),
        policy: None,
        center: map.states[outermost(map)].capital,
        states: (0..map.states.len()).collect(),
    }];
}

/// 주의 그래프: 경계를 맞댄 주끼리, 두 주도 사이의 거리(km)를 비용으로 잇는다.
fn state_graph(map: &Map) -> Graph {
    let mut graph = Graph::new(map.states.len());
    let mut joined = BTreeSet::new();
    for edge in &map.edges {
        let a = map.provinces[edge.a]
            .state
            .expect("간선은 육지끼리만 잇는다");
        let b = map.provinces[edge.b]
            .state
            .expect("간선은 육지끼리만 잇는다");
        if a == b || !joined.insert((a.min(b), a.max(b))) {
            continue;
        }
        let (ca, cb) = (map.states[a].capital, map.states[b].capital);
        let km = map.provinces[ca].at.distance(map.provinces[cb].at);
        graph.connect(a, b, u64::try_from(km).expect("거리는 0 이상이다"));
    }
    graph
}

/// 모든 진영의 몫(`held`, 육지 프로빈스의 수)이 공정한 몫의 3/4배에서 13/10배 사이인가.
pub(crate) fn shares_in_range(held: &[usize], total: usize) -> bool {
    // 몫 ÷ (전체 ÷ 진영 수)를 분수 그대로 견준다: h·n·4 ≥ 3·전체, h·n·10 ≤ 13·전체.
    let n = held.len();
    held.iter().all(|&h| {
        h * n * SHARE_LOW.1 >= SHARE_LOW.0 * total && h * n * SHARE_HIGH.1 <= SHARE_HIGH.0 * total
    })
}

/// 큰 진영의 국경 주를 이웃한 작은 진영에 넘겨, 모든 진영의 몫이 범위 안에 들 때까지(또는
/// 중심 도시의 주를 넘기거나 진영을 둘로 쪼개지 않고는 더 고르게 할 수 없을 때까지) 맞춘다.
///
/// 가장 가까운 중심 도시로만 나누면 진영이 늘수록 몫이 벌어진다. 진영 하나에 육지가 50쯤보다
/// 적으면 주가 넘기기에 너무 굵어서 모두를 범위에 넣지 못할 수 있다. 그때도 맵은 쓰고,
/// 명령줄 도구가 경고한다([`Map::balanced`]).
fn balance(map: &Map, graph: &Graph, owner: &mut [usize], centers: &[usize]) {
    let size: Vec<usize> = map
        .states
        .iter()
        .map(|s| s.provinces.len()) // 주의 프로빈스는 모두 육지다
        .collect();
    let mut held = vec![0; centers.len()];
    for (s, &f) in owner.iter().enumerate() {
        held[f] += size[s];
    }
    let total: usize = held.iter().sum();

    // 넘길 때마다 몫이 고르게 되므로(아래의 이득), 이만큼이면 넉넉하다.
    for _ in 0..map.states.len() * centers.len() {
        if shares_in_range(&held, total) {
            return;
        }
        // 주 하나(프로빈스 a개)를 몫이 L인 진영에서 F인 진영으로 넘기면, 몫의 제곱의 합이
        // 2a(F + a − L)만큼 변한다. 많이 줄수록 고르게 된다. 줄어드는 양 a(L − F − a)를
        // 이득으로 삼아 큰 것부터 해 본다.
        let mut moves: Vec<(usize, usize, usize)> = Vec::new(); // (이득, 주, 받을 진영)
        for (s, &from) in owner.iter().enumerate() {
            if centers.contains(&s) {
                continue;
            }
            for link in &graph.links[s] {
                let to = owner[link.to];
                let gain = held[from]
                    .checked_sub(held[to] + size[s])
                    .map(|d| d * size[s]);
                if let Some(gain) = gain.filter(|&g| to != from && g > 0) {
                    moves.push((gain, s, to));
                }
            }
        }
        // 이득이 큰 순. 같으면 만든 순서 그대로(정렬이 안정적이다).
        moves.sort_by_key(|&(gain, _, _)| std::cmp::Reverse(gain));
        let made = moves.into_iter().find(|&(_, s, _)| {
            let from = owner[s];
            whole_without(graph, owner, centers[from], s)
        });
        let Some((_, s, to)) = made else { return };
        let from = owner[s];
        owner[s] = to;
        held[from] -= size[s];
        held[to] += size[s];
    }
}

/// 주 `center`와 같은 진영의 주들이, 주 `s`를 빼도 한 덩어리로 이어지는가.
fn whole_without(graph: &Graph, owner: &[usize], center: usize, s: usize) -> bool {
    let faction = owner[center];
    let wanted = (0..owner.len())
        .filter(|&t| owner[t] == faction && t != s)
        .count();
    let mut seen = vec![false; owner.len()];
    seen[center] = true;
    seen[s] = true;
    let mut queue = vec![center];
    let mut reached = 0;
    while let Some(t) = queue.pop() {
        reached += 1;
        for link in &graph.links[t] {
            if !seen[link.to] && owner[link.to] == faction {
                seen[link.to] = true;
                queue.push(link.to);
            }
        }
    }
    reached == wanted
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn share_bounds() {
        // 두 진영, 육지 100: 공정한 몫 50. 37.5 ~ 65가 범위다.
        assert!(shares_in_range(&[50, 50], 100));
        assert!(shares_in_range(&[38, 62], 100));
        assert!(!shares_in_range(&[37, 63], 100));
        assert!(!shares_in_range(&[34, 66], 100));
        // 세 진영, 육지 90: 공정한 몫 30, 22.5 ~ 39.
        assert!(shares_in_range(&[23, 28, 39], 90));
        assert!(!shares_in_range(&[22, 28, 40], 90));
    }
}
