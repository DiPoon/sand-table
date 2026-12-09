//! 경로 찾기(rules.md §1).
//!
//! 들어갈 수 있는 프로빈스만 지나는 가장 싼 경로를 다익스트라(Dijkstra) 알고리즘으로
//! 찾는다. 비용은 지형과 거리만으로 정해지는 정적인 값이라, 누가 어디를 통제하는지와
//! 무관하다. 그래서 경로를 보고 안개 뒤의 정보를 알아낼 수 없다.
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
        if from == to || !world.passable(to) {
            return None;
        }
        self.cost.fill(None);
        self.queue.clear();
        self.cost[from.index()] = Some(0);
        self.queue.push(Reverse((0, from)));

        while let Some(Reverse((cost, here))) = self.queue.pop() {
            // 같은 프로빈스가 더 싼 비용으로 이미 넓혀졌으면 이 항목은 낡은 것이다.
            if self.cost[here.index()] != Some(cost) {
                continue;
            }
            if here == to {
                break;
            }
            for edge in &world.province(here).edges {
                let Some(step) = world.cost_into(edge) else {
                    continue;
                };
                let next = cost + step;
                let known = self.cost[edge.to.index()];
                if known.is_none_or(|k| next < k) {
                    self.cost[edge.to.index()] = Some(next);
                    self.previous[edge.to.index()] = here;
                    self.queue.push(Reverse((next, edge.to)));
                }
            }
        }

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
