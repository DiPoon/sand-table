//! 그래프 도구: 이어진 덩어리 찾기와 정수 비용의 최단 거리(다익스트라).

use std::cmp::Reverse;
use std::collections::BinaryHeap;

/// `neighbours`로 이어진 칸들 가운데 `inside`가 참인 것들의 덩어리. 덩어리는 가장 작은
/// 번호의 칸이 나오는 순서이고, 덩어리 안은 넓이 우선으로 닿은 순서다.
pub(crate) fn components(
    neighbours: &[Vec<usize>],
    inside: impl Fn(usize) -> bool,
) -> Vec<Vec<usize>> {
    let mut seen = vec![false; neighbours.len()];
    let mut out = Vec::new();
    for start in 0..neighbours.len() {
        if seen[start] || !inside(start) {
            continue;
        }
        seen[start] = true;
        let mut piece = vec![start];
        let mut i = 0;
        while i < piece.len() {
            for &n in &neighbours[piece[i]] {
                if !seen[n] && inside(n) {
                    seen[n] = true;
                    piece.push(n);
                }
            }
            i += 1;
        }
        out.push(piece);
    }
    out
}

/// 한 칸에서 이웃 칸으로 가는 길과 그 비용.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Link {
    pub to: usize,
    pub cost: u64,
}

/// 비용이 정수인 방향 없는 그래프. 칸마다 나가는 길의 목록이다.
#[derive(Debug, Clone, Default)]
pub(crate) struct Graph {
    pub links: Vec<Vec<Link>>,
}

/// 여러 출발점에서 잰 최단 거리.
#[derive(Debug, Clone)]
pub(crate) struct Reach {
    /// 칸마다 가장 가까운 출발점까지의 거리. 닿지 않으면 `None`.
    pub distance: Vec<Option<u64>>,
    /// 칸마다 가장 가까운 출발점이 출발점 목록의 몇 번째인가. 닿지 않으면 `None`.
    pub nearest: Vec<Option<usize>>,
}

impl Graph {
    /// 칸 `n`개의, 길이 없는 그래프.
    pub fn new(n: usize) -> Self {
        Graph {
            links: vec![Vec::new(); n],
        }
    }

    /// `a`와 `b` 사이에 비용 `cost`의 길을 양쪽으로 낸다.
    pub fn connect(&mut self, a: usize, b: usize, cost: u64) {
        self.links[a].push(Link { to: b, cost });
        self.links[b].push(Link { to: a, cost });
    }

    /// `sources`에서의 최단 거리와, 칸마다 가장 가까운 출발점.
    ///
    /// 거리가 같으면 먼저 정해진 쪽이 이긴다. 큐는 `(거리, 칸 번호)`의 순서라 같은 거리면
    /// 번호가 작은 칸을 먼저 꺼낸다. 그래서 결과는 늘 같다.
    pub fn shortest_from(&self, sources: &[usize]) -> Reach {
        let mut reach = Reach {
            distance: vec![None; self.links.len()],
            nearest: vec![None; self.links.len()],
        };
        let mut queue = BinaryHeap::new();
        for (k, &s) in sources.iter().enumerate() {
            reach.distance[s] = Some(0);
            reach.nearest[s] = Some(k);
            queue.push(Reverse((0, s)));
        }
        self.settle(queue, &mut reach.distance, Some(&mut reach.nearest));
        reach
    }

    /// 출발점 하나를 더한다: `distance`(지금까지의 출발점들에서 잰 거리)를, 새 출발점 `s`가
    /// 더 가까운 칸에서만 줄인다. 출발점이 늘면 거리는 줄기만 하므로, 모든 출발점에서 다시
    /// 잰 것과 같은 결과를 `s`가 더 가까운 칸만 다시 보고 얻는다.
    pub fn add_source(&self, distance: &mut [Option<u64>], s: usize) {
        if distance[s] == Some(0) {
            return;
        }
        distance[s] = Some(0);
        let queue = BinaryHeap::from([Reverse((0, s))]);
        self.settle(queue, distance, None);
    }

    /// 큐에 든 칸에서 다익스트라를 돌려, 더 짧은 길을 찾은 곳의 거리를 줄인다. `nearest`가
    /// 있으면 가장 가까운 출발점도 함께 옮겨 적는다.
    ///
    /// 큐는 가장 작은 것을 먼저 꺼내야 해서 `Reverse`로 감싼다. 러스트의 `BinaryHeap`은
    /// 가장 큰 것을 먼저 꺼낸다.
    fn settle(
        &self,
        mut queue: BinaryHeap<Reverse<(u64, usize)>>,
        distance: &mut [Option<u64>],
        mut nearest: Option<&mut Vec<Option<usize>>>,
    ) {
        while let Some(Reverse((d, p))) = queue.pop() {
            if distance[p].is_some_and(|known| d > known) {
                continue; // 더 짧은 길로 이미 정해졌다
            }
            for link in &self.links[p] {
                let through = d + link.cost;
                if distance[link.to].is_none_or(|known| through < known) {
                    distance[link.to] = Some(through);
                    if let Some(nearest) = nearest.as_deref_mut() {
                        nearest[link.to] = nearest[p];
                    }
                    queue.push(Reverse((through, link.to)));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 0 - 1 - 2 - 3 의 줄과, 0에서 3으로 가는 비싼 지름길.
    fn line() -> Graph {
        let mut g = Graph::new(4);
        g.connect(0, 1, 2);
        g.connect(1, 2, 2);
        g.connect(2, 3, 2);
        g.connect(0, 3, 10);
        g
    }

    #[test]
    fn shortest_paths_and_nearest_sources() {
        let reach = line().shortest_from(&[0]);
        assert_eq!(reach.distance, vec![Some(0), Some(2), Some(4), Some(6)]);
        let reach = line().shortest_from(&[0, 3]);
        assert_eq!(reach.distance, vec![Some(0), Some(2), Some(2), Some(0)]);
        assert_eq!(reach.nearest, vec![Some(0), Some(0), Some(1), Some(1)]);
    }

    #[test]
    fn adding_a_source_matches_running_again() {
        let g = line();
        let mut distance = g.shortest_from(&[0]).distance;
        g.add_source(&mut distance, 3);
        assert_eq!(distance, g.shortest_from(&[0, 3]).distance);
        g.add_source(&mut distance, 3); // 같은 출발점을 또 더해도 그대로다
        assert_eq!(distance, g.shortest_from(&[0, 3]).distance);
    }

    /// 무작위로 이은 큰 그래프에서도, 출발점을 하나씩 더한 거리가 그 출발점들로 처음부터 잰
    /// 거리와 같다(옛 Go의 `TestAddSourceMatchesDijkstra`가 생성 맵에서 보던 것). 위의 작은 줄은
    /// 갱신이 거의 번지지 않아 이것을 보지 못한다.
    #[test]
    fn adding_sources_one_by_one_matches_running_again() {
        let mut random = sim::SplitMix64::new(99);
        let mut pick = |n: u64| usize::try_from(random.next_u64() % n).unwrap();
        let n = 300;
        let mut g = Graph::new(n);
        // 줄로 모두 잇고(그래야 모든 곳에 닿는다), 지름길을 더한다.
        for a in 1..n {
            g.connect(a - 1, a, u64::try_from(1 + pick(50)).unwrap());
        }
        for _ in 0..600 {
            let (a, b) = (pick(300), pick(300));
            if a != b {
                g.connect(a, b, u64::try_from(1 + pick(200)).unwrap());
            }
        }
        let mut sources = vec![pick(300)];
        let mut distance = g.shortest_from(&sources).distance;
        for _ in 0..12 {
            let s = pick(300);
            sources.push(s);
            g.add_source(&mut distance, s);
            assert_eq!(distance, g.shortest_from(&sources).distance, "{sources:?}");
        }
        let again = sources[3];
        g.add_source(&mut distance, again);
        assert_eq!(distance, g.shortest_from(&sources).distance);
    }

    #[test]
    fn pieces() {
        let neighbours = vec![vec![1], vec![0], vec![3], vec![2], vec![]];
        assert_eq!(
            components(&neighbours, |_| true),
            vec![vec![0, 1], vec![2, 3], vec![4]]
        );
        assert_eq!(
            components(&neighbours, |p| p != 1),
            vec![vec![0], vec![2, 3], vec![4]]
        );
    }
}
