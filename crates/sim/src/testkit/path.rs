//! 시험에 쓰는 길 찾기.
//!
//! 엔진은 길을 찾지 않고, 판에서는 참모(`staff` 크레이트)가 찾는다. 시험은 "여기로 가라"고 쓰는 편이
//! 읽기 쉬우므로, 같은 규칙(operations.md §4)으로 길을 찾아 [`Order::March`]로 바꿔 준다.
//!
//! 들어갈 수 있는 프로빈스만 지나는 가장 싼 경로를 다익스트라(Dijkstra) 알고리즘으로 찾는다.
//!
//! **결과가 하나로 정해지는 이유.** 비용이 같은 경로가 여럿일 수 있다. 큐에서 꺼내는
//! 순서를 `(비용, 프로빈스 번호)`로 정해 비용이 같으면 번호가 작은 프로빈스를 먼저
//! 넓히고, 더 싼 경로를 찾았을 때만 이전 프로빈스를 바꾼다. 그러면 어떤 우선순위 큐를
//! 쓰든 같은 경로가 나온다.

use alloc::collections::{BinaryHeap, VecDeque};
use alloc::vec;
use alloc::vec::Vec;
use core::cmp::Reverse;

use crate::command::Order;
use crate::id::{DivisionId, ProvinceId};
use crate::state::State;
use crate::world::World;

/// 사단을 `to`로 보내는 명령: 지금의 통제권으로 찾은 길의 [`Order::March`]이고, `to`가 지금 있는
/// 칸이면 [`Order::Halt`]다. 길이 없거나 없는 칸이면 `None`이다.
///
/// 목적지가 아군 땅이면 아군 땅으로만 가는 가장 싼 길이 먼저고, 그런 길이 없거나 목적지가 적지면
/// 적지를 지나는 길까지 본다. 없는 사단이면 멈춘다.
pub fn order_to(
    world: &World,
    state: &State,
    division: DivisionId,
    to: ProvinceId,
) -> Option<Order> {
    let d = state.division(division).expect("있는 사단이다");
    if d.location == to {
        return Some(Order::Halt { division });
    }
    if to.index() >= world.provinces.len() {
        return None;
    }
    let ours = |p: ProvinceId| state.controller(p) == Some(d.faction);
    let mut pathfinder = Pathfinder::new(world.provinces.len());
    let path = pathfinder
        .find_within(world, d.location, to, ours)
        .or_else(|| pathfinder.find_within(world, d.location, to, |_| true))?;
    Some(Order::March {
        division,
        path: path.into(),
        afresh: false,
    })
}

/// 경로 찾기에 쓰는 임시 버퍼.
struct Pathfinder {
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
    fn new(provinces: usize) -> Self {
        Self {
            cost: vec![None; provinces],
            previous: vec![ProvinceId(0); provinces],
            queue: BinaryHeap::new(),
        }
    }

    /// `from`에서 `to`까지, `allowed`가 참인 프로빈스만 지나는(도착점 포함, 출발점 제외) 가장 싼 경로.
    /// `from`은 빼고 `to`는 넣는다. 없으면 `None`이다.
    fn find_within(
        &mut self,
        world: &World,
        from: ProvinceId,
        to: ProvinceId,
        allowed: impl Fn(ProvinceId) -> bool,
    ) -> Option<VecDeque<ProvinceId>> {
        if from == to || !world.passable(to) || !allowed(to) {
            return None;
        }
        self.search(world, from, to, allowed);
        self.path_to(from, to)
    }

    /// 다익스트라. `to`를 꺼내면 멈춘다: 꺼낸 프로빈스의 비용과 이전 프로빈스는 그 뒤로 바뀌지 않는다.
    fn search(
        &mut self,
        world: &World,
        from: ProvinceId,
        to: ProvinceId,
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
            if here == to {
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
