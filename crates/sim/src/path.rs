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

use crate::id::ProvinceId;
use crate::state::{Division, ProvinceState};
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
    /// 적 칸에서 싸우는 사단은 아군 칸으로만 나올 수 있다(rules.md §1). 아군 땅의 길이 없으면
    /// 이웃한 아군 칸으로 먼저 빠져나와 돌아가는 길을 찾는다. 그런 길도 없으면 목적지는 싸우는
    /// 칸의 너머에 있는 것이므로, 이겨서 지나가는 길을 받는다. 이미 그 목적지로 뚫고 가던
    /// 중이면 같은 명령을 되풀이한 것이라, 빠져나오지 않고 계속 뚫는다.
    pub(crate) fn find_direct(
        &mut self,
        world: &World,
        provinces: &[ProvinceState],
        division: &Division,
        to: ProvinceId,
    ) -> Option<VecDeque<ProvinceId>> {
        let from = division.location;
        let ours = |p: ProvinceId| provinces[p.index()].controller == Some(division.faction);
        let breaking_through = division.path.back() == Some(&to)
            && division.next_province().is_some_and(|next| !ours(next));
        self.find_within(world, from, to, ours)
            .or_else(|| {
                (ours(to) && !ours(from) && !breaking_through)
                    .then(|| self.find_way_out(world, from, to, ours))
                    .flatten()
            })
            .or_else(|| self.find(world, from, to))
    }

    /// 첫 걸음이 `ours`인 이웃이고 `from`으로 되돌아오지 않는 가장 싼 길. 비용이 같으면 첫
    /// 걸음의 번호가 작은 길이다.
    fn find_way_out(
        &mut self,
        world: &World,
        from: ProvinceId,
        to: ProvinceId,
        ours: impl Fn(ProvinceId) -> bool,
    ) -> Option<VecDeque<ProvinceId>> {
        let mut best: Option<(i64, VecDeque<ProvinceId>)> = None;
        for edge in world.province(from).edges.iter().filter(|e| ours(e.to)) {
            let Some(step) = world.cost_into(edge) else {
                continue;
            };
            let Some(mut path) = self.find_within(world, edge.to, to, |p| p != from) else {
                continue;
            };
            let cost = step + self.cost(to).expect("길을 찾은 목적지에는 비용이 있다");
            if best.as_ref().is_none_or(|(known, _)| cost < *known) {
                path.push_front(edge.to);
                best = Some((cost, path));
            }
        }
        best.map(|(_, path)| path)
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
