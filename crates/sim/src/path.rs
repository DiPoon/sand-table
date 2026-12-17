//! 경로 찾기(rules.md §1).
//!
//! 들어갈 수 있는 프로빈스만 지나는 가장 싼 경로를 다익스트라(Dijkstra) 알고리즘으로
//! 찾는다. 비용은 지형과 거리만으로 정해지는 정적인 값이고, 지날 수 있는 칸을 가릴 때
//! 쓰는 통제권은 모두에게 공개된 정보다. 그래서 경로를 보고 안개 뒤의 정보를 알아낼 수
//! 없다.
//!
//! **결과가 하나로 정해지는 이유.** 비용이 같은 경로가 여럿일 수 있다. 큐에서 꺼내는
//! 순서를 `(비용, 프로빈스 번호)`로 정해 비용이 같으면 번호가 작은 프로빈스를 먼저
//! 넓히고, 더 싼 경로를 찾았을 때만 이전 프로빈스를 바꾼다. 그러면 어떤 우선순위 큐를
//! 쓰든 같은 경로가 나온다.

use alloc::collections::{BinaryHeap, VecDeque};
use alloc::vec;
use alloc::vec::Vec;
use core::cmp::Reverse;

use crate::id::{FactionId, ProvinceId};
use crate::state::ProvinceState;
use crate::world::World;

/// 경로 찾기에 쓰는 임시 버퍼. 틱마다 새로 할당하지 않도록 엔진이 들고 다시 쓴다.
pub(crate) struct Pathfinder {
    /// 출발점에서의 가장 싼 비용. 아직 닿지 않았으면 `None`.
    cost: Vec<Option<i64>>,
    /// 가장 싼 경로에서 바로 앞의 프로빈스.
    previous: Vec<ProvinceId>,
    /// 넓힐 차례를 기다리는 `(비용, 프로빈스)`.
    ///
    /// 러스트의 `BinaryHeap`은 가장 큰 값을 먼저 꺼낸다. `Reverse`로 감싸 순서를 뒤집어
    /// 가장 작은 값을 먼저 꺼내게 한다.
    queue: BinaryHeap<Reverse<(i64, ProvinceId)>>,
}

/// 들어갈 수 있는 땅으로 이어져 있는가. 통제권을 보지 않으므로 판이 도는 동안 바뀌지 않는다.
/// 이어져 있으면 직접 이동의 길([`Pathfinder::find_direct`])이 언제나 있다.
pub(crate) fn connected(world: &World, from: ProvinceId, to: ProvinceId) -> bool {
    if !world.passable(to) {
        return false;
    }
    let mut seen = vec![false; world.provinces.len()];
    seen[from.index()] = true;
    let mut queue = vec![from];
    while let Some(here) = queue.pop() {
        if here == to {
            return true;
        }
        for edge in &world.province(here).edges {
            if !seen[edge.to.index()] && world.passable(edge.to) {
                seen[edge.to.index()] = true;
                queue.push(edge.to);
            }
        }
    }
    false
}

impl Pathfinder {
    /// 프로빈스 수에 맞춰 버퍼를 만든다.
    pub(crate) fn new(provinces: usize) -> Self {
        Self {
            cost: vec![None; provinces],
            previous: vec![ProvinceId(0); provinces],
            queue: BinaryHeap::new(),
        }
    }

    /// `from`에서 `to`까지 가장 싼 경로. `from`은 빼고 `to`는 넣는다.
    ///
    /// 경로가 없거나, `to`에 들어갈 수 없거나, `from`과 `to`가 같으면 `None`이다.
    pub(crate) fn find(
        &mut self,
        world: &World,
        from: ProvinceId,
        to: ProvinceId,
    ) -> Option<VecDeque<ProvinceId>> {
        self.find_within(world, from, to, |_| true)
    }

    /// 직접 이동(우클릭)의 경로. 목적지가 아군 땅이면 아군 땅으로만 가는 가장 싼 길을 쓴다.
    /// 그런 길이 없거나(포위) 목적지가 적지면 적지를 지나는 길까지 본다. 멀리 돌더라도
    /// 아군 땅의 길이 먼저라, 물러나는 사단이 지름길의 적과 싸우지 않는다.
    ///
    /// 사단이 무엇을 하던 중인지는 보지 않고, 부를 때의 통제권으로 찾는다. 땅의 주인이 바뀌지
    /// 않는 동안에는 가는 도중에 같은 명령을 되풀이해도 길은 그대로이거나, 있는 자리에서 아군 땅의 길이 생겼으면 그 길로 한 번 바뀐다. 가장 싼 길의
    /// 뒷부분은 그 자리에서도 가장 싼 길이라, 왔다 갔다 하지는 않는다.
    pub(crate) fn find_direct(
        &mut self,
        world: &World,
        provinces: &[ProvinceState],
        faction: FactionId,
        from: ProvinceId,
        to: ProvinceId,
    ) -> Option<VecDeque<ProvinceId>> {
        let ours = |p: ProvinceId| provinces[p.index()].controller == Some(faction);
        self.find_within(world, from, to, ours)
            .or_else(|| self.find(world, from, to))
    }

    /// [`Pathfinder::find`]와 같되, `allowed`가 참인 프로빈스만 지난다(도착점 포함, 출발점
    /// 제외). 작전의 "자기가 통제하는 프로빈스만 지나는" 경로가 이것이다(operations-plan.md §5.4).
    /// 비용이 같을 때의 규칙은 `find`와 같다.
    pub(crate) fn find_within(
        &mut self,
        world: &World,
        from: ProvinceId,
        to: ProvinceId,
        allowed: impl Fn(ProvinceId) -> bool,
    ) -> Option<VecDeque<ProvinceId>> {
        if from == to || !world.passable(to) || !allowed(to) {
            return None;
        }
        self.search(world, from, Some(to), allowed);
        self.path_to(from, to)
    }

    /// `from`에서 `allowed`가 참인 프로빈스만 지나 닿는 모든 프로빈스까지의 가장 싼 비용을
    /// 구한다. 결과는 [`Pathfinder::cost`]로 읽는다. 자리를 나눌 때 사단마다 한 번 부른다
    /// (§5.3: 최단 경로 계산 한 번으로 후보 모두까지의 비용이 나온다).
    pub(crate) fn costs_from(
        &mut self,
        world: &World,
        from: ProvinceId,
        allowed: impl Fn(ProvinceId) -> bool,
    ) {
        self.search(world, from, None, allowed);
    }

    /// 마지막 탐색에서 프로빈스까지의 가장 싼 비용. 닿지 않았으면 `None`이다.
    pub(crate) fn cost(&self, to: ProvinceId) -> Option<i64> {
        self.cost[to.index()]
    }

    /// 다익스트라. `stop`에 닿으면 멈추고, `None`이면 닿는 곳을 모두 넓힌다.
    ///
    /// 멈추든 끝까지 가든 `stop`까지의 비용과 경로는 같다: 꺼낸 프로빈스의 비용과 이전
    /// 프로빈스는 그 뒤로 바뀌지 않는다(더 싼 경로를 찾았을 때만 바꾸므로).
    fn search(
        &mut self,
        world: &World,
        from: ProvinceId,
        stop: Option<ProvinceId>,
        allowed: impl Fn(ProvinceId) -> bool,
    ) {
        self.cost.fill(None);
        self.queue.clear();
        self.cost[from.index()] = Some(0);
        self.queue.push(Reverse((0, from)));

        while let Some(Reverse((cost, here))) = self.queue.pop() {
            // 같은 프로빈스가 더 싼 비용으로 이미 넓혀졌으면 이 항목은 낡은 것이다.
            if self.cost[here.index()] != Some(cost) {
                continue;
            }
            if Some(here) == stop {
                break;
            }
            for edge in &world.province(here).edges {
                let Some(step) = world.cost_into(edge) else {
                    continue;
                };
                if !allowed(edge.to) {
                    continue;
                }
                let next = cost + step;
                let known = self.cost[edge.to.index()];
                if known.is_none_or(|k| next < k) {
                    self.cost[edge.to.index()] = Some(next);
                    self.previous[edge.to.index()] = here;
                    self.queue.push(Reverse((next, edge.to)));
                }
            }
        }
    }

    /// 마지막 탐색의 결과로 `from`에서 `to`까지의 경로를 만든다. 닿지 않았으면 `None`이다.
    fn path_to(&self, from: ProvinceId, to: ProvinceId) -> Option<VecDeque<ProvinceId>> {
        self.cost[to.index()]?;
        // 도착점에서 `previous`를 따라 출발점까지 거슬러 오르며 앞쪽에 쌓는다.
        let mut path = VecDeque::new();
        let mut at = to;
        while at != from {
            path.push_front(at);
            at = self.previous[at.index()];
        }
        Some(path)
    }
}
