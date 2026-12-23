//! 길 찾기(rules.md §1).
//!
//! 들어갈 수 있는 칸만 지나는 가장 싼 길을 다익스트라(Dijkstra) 알고리즘으로 찾는다. 비용은 지형과
//! 거리만으로 정해지고 통제권은 모두에게 공개된 정보다.
//!
//! **결과가 하나로 정해지는 이유.** 큐에서 `(비용, 프로빈스 번호)` 순으로 꺼내고, 더 싼 길을
//! 찾았을 때만 앞 칸을 바꾼다. 그러면 비용이 같은 길이 여럿이어도 늘 같은 길이 나온다.

use alloc::collections::{BinaryHeap, VecDeque};
use alloc::vec;
use alloc::vec::Vec;
use core::cmp::Reverse;

use sim::{ProvinceId, UnitTypeId};

use crate::map::{Map, UnitType};

/// 경로 찾기에 쓰는 임시 버퍼. 틱마다 새로 할당하지 않도록 참모가 들고 다시 쓴다.
#[derive(Clone)]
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
    /// 바다를 건너는 길을 찾을 때만 쓴다.
    voyage: Voyage,
}

/// 바다를 건너는 길의 세 토막. 같은 칸이라도 배를 타기 전에 지나는 것과 내린 뒤에 지나는 것은 다르다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Leg {
    /// 배를 타러 제 땅을 걷는다.
    Boarding,
    /// 바다를 건넌다.
    Sailing,
    /// 내려서 걷는다. 다시 타지 않는다.
    Ashore,
}

impl Leg {
    /// [`Voyage::best`]에서의 자리.
    fn index(self) -> usize {
        match self {
            Leg::Boarding => 0,
            Leg::Sailing => 1,
            Leg::Ashore => 2,
        }
    }
}

/// 토막과 칸.
type Stop = (Leg, ProvinceId);

/// 바다를 건너는 길을 찾는 버퍼. [`Pathfinder`]의 것과 같고, 토막마다 따로 센다.
#[derive(Clone, Default)]
struct Voyage {
    /// 칸마다, 토막마다의 가장 싼 비용과 바로 앞의 자리.
    best: Vec<[Option<(i64, Stop)>; 3]>,
    queue: BinaryHeap<Reverse<(i64, Stop)>>,
}

/// 걸어서나 배로 이어져 있는가. 군함(`naval`)은 바다로만 본다. 통제권을 보지 않으므로 판이 도는 동안 바뀌지 않는다.
///
/// 걸어서 이어져 있으면 직접 이동의 길([`Pathfinder::find_direct`])이 언제나 있다. 바다를 건너야 하면 떠날 때 배를 탈
/// 제 해안이 없어 길이 없을 수 있다.
pub(crate) fn connected(map: &Map, naval: bool, from: ProvinceId, to: ProvinceId) -> bool {
    let open = |p: ProvinceId| map.is_sea(p) || (map.passable(p) && !naval);
    if !open(to) {
        return false;
    }
    let mut seen = vec![false; map.provinces.len()];
    seen[from.index()] = true;
    let mut queue = vec![from];
    while let Some(here) = queue.pop() {
        if here == to {
            return true;
        }
        for road in map.roads(here).iter().chain(map.lanes(here)) {
            if !seen[road.to.index()] && open(road.to) {
                seen[road.to.index()] = true;
                queue.push(road.to);
            }
        }
    }
    false
}

/// 직접 이동(우클릭)을 지금 시키면 갈 길([`Pathfinder::find_direct`]). `from`은 빼고 `to`는 넣는다. 화면이 명령을 내기 전에
/// 어디서 배를 타고 어디에 내리는지 보일 때 쓴다. 갈 수 없으면 `None`이다.
pub fn route(
    map: &Map,
    unit: UnitTypeId,
    ours: impl Fn(ProvinceId) -> bool,
    from: ProvinceId,
    to: ProvinceId,
) -> Option<Vec<ProvinceId>> {
    let unit = map.unit_type(unit);
    let path = Pathfinder::new(map.provinces.len()).find_direct(map, unit, ours, from, to)?;
    Some(path.into())
}

impl Pathfinder {
    /// 프로빈스 수에 맞춰 버퍼를 만든다.
    pub(crate) fn new(provinces: usize) -> Self {
        Self {
            cost: vec![None; provinces],
            previous: vec![ProvinceId(0); provinces],
            queue: BinaryHeap::new(),
            voyage: Voyage::default(),
        }
    }

    /// 직접 이동(우클릭)의 경로. 앞의 것이 없을 때만 다음을 본다(operations.md §5).
    ///
    /// 1. 목적지가 아군 땅이면 아군 땅으로만 걷는 가장 싼 길. 멀리 돌더라도 먼저라, 물러나는 사단이 지름길의 적과
    ///    싸우지 않는다.
    /// 2. 목적지가 아군 땅이면 아군 해안에서 배를 타고 아군 해안에 내리는 길.
    /// 3. 적지를 지나 걷는 길.
    /// 4. 아군 해안에서 배를 타고 그 땅의 아무 해안에나 내려 걷는 길.
    ///
    /// 목적지가 바다면 아군 해안에서 배를 타고 거기로 간다. 군함은 바다로만 간다.
    ///
    /// 사단이 무엇을 하던 중인지는 보지 않고, 부를 때의 통제권으로 찾는다. 땅의 주인이 바뀌지
    /// 않는 동안에는 가는 도중에 같은 명령을 되풀이해도 길은 그대로이거나, 있는 자리에서 아군 땅의 길이 생겼으면 그 길로 한 번 바뀐다. 가장 싼 길의
    /// 뒷부분은 그 자리에서도 가장 싼 길이라, 왔다 갔다 하지는 않는다.
    pub(crate) fn find_direct(
        &mut self,
        map: &Map,
        unit: UnitType,
        ours: impl Fn(ProvinceId) -> bool,
        from: ProvinceId,
        to: ProvinceId,
    ) -> Option<VecDeque<ProvinceId>> {
        if map.is_sea(to) {
            return self.sail(map, unit, &ours, &ours, from, to);
        }
        let home = ours(to);
        (self.find_within(map, from, to, &ours))
            .or_else(|| home.then(|| self.sail(map, unit, &ours, &ours, from, to))?)
            .or_else(|| self.find_within(map, from, to, |_| true))
            .or_else(|| self.sail(map, unit, &ours, &|_| true, from, to))
    }

    /// 아군 땅(`ours`)을 걸어 배를 타고, 바다를 건너, `ashore`인 땅에 내려 걷는 가장 빠른 길. `to`가 바다면 거기서
    /// 멈춘다. 한 번 내리면 다시 타지 않는다.
    ///
    /// 걷는 빠르기와 배의 빠르기가 달라, 비용이 아니라 걸리는 시간을 견준다. 시간은 비용 ÷ 빠르기이고, 나누지 않으려고
    /// 양쪽에 두 빠르기를 곱한다([`Map::pace`]). 보이는 적 군함을 피해 돌지는 않는다. 어디로 건널지는 바다 칸을 찍어 정한다.
    fn sail(
        &mut self,
        map: &Map,
        unit: UnitType,
        ours: &impl Fn(ProvinceId) -> bool,
        ashore: &impl Fn(ProvinceId) -> bool,
        from: ProvinceId,
        to: ProvinceId,
    ) -> Option<VecDeque<ProvinceId>> {
        if from == to {
            return None;
        }
        let Voyage { best, queue } = &mut self.voyage;
        best.clear();
        best.resize(map.provinces.len(), [None; 3]);
        queue.clear();
        let start = match map.is_sea(from) {
            true => (Leg::Sailing, from),
            false => (Leg::Boarding, from),
        };
        let goal = match map.is_sea(to) {
            true => (Leg::Sailing, to),
            false => (Leg::Ashore, to),
        };
        best[from.index()][start.0.index()] = Some((0, start));
        queue.push(Reverse((0, start)));
        while let Some(Reverse((cost, stop))) = queue.pop() {
            let (leg, here) = stop;
            if best[here.index()][leg.index()].is_none_or(|(known, _)| known != cost) {
                continue;
            }
            if stop == goal {
                break;
            }
            let roads = map.roads(here).iter().filter(|road| road.passable());
            let walks = roads.filter_map(|road| {
                let open = match leg {
                    Leg::Boarding => ours(road.to),
                    Leg::Sailing => false,
                    Leg::Ashore => ashore(road.to),
                };
                open.then_some((leg, road.to))
            });
            let sails =
                map.lanes(here)
                    .iter()
                    .filter_map(|lane| match (leg, map.is_sea(lane.to)) {
                        (Leg::Boarding | Leg::Sailing, true) => Some((Leg::Sailing, lane.to)),
                        (Leg::Sailing, false) => {
                            (!unit.naval && ashore(lane.to)).then_some((Leg::Ashore, lane.to))
                        }
                        _ => None,
                    });
            for next in walks.chain(sails) {
                let Some(pace) = map.pace(unit, here, next.1) else {
                    continue;
                };
                let known = &mut best[next.1.index()][next.0.index()];
                if known.is_none_or(|(known, _)| cost + pace < known) {
                    *known = Some((cost + pace, stop));
                    queue.push(Reverse((cost + pace, next)));
                }
            }
        }
        let mut path = VecDeque::new();
        let mut at = goal;
        while at != start {
            let (_, before) = best[at.1.index()][at.0.index()]?;
            path.push_front(at.1);
            at = before;
        }
        Some(path)
    }

    /// `allowed`가 참인 프로빈스만 지나는(도착점 포함, 출발점 제외) 가장 싼 경로. `from`은 빼고
    /// `to`는 넣는다. 경로가 없거나, `to`에 들어갈 수 없거나, 둘이 같으면 `None`이다.
    pub(crate) fn find_within(
        &mut self,
        map: &Map,
        from: ProvinceId,
        to: ProvinceId,
        allowed: impl Fn(ProvinceId) -> bool,
    ) -> Option<VecDeque<ProvinceId>> {
        if from == to || !map.passable(to) || !allowed(to) {
            return None;
        }
        self.search(map, from, to, allowed);
        self.path_to(from, to)
    }

    /// 다익스트라. `stop`에 닿으면 멈춘다.
    ///
    /// 멈추든 끝까지 가든 `stop`까지의 비용과 경로는 같다: 꺼낸 프로빈스의 비용과 이전
    /// 프로빈스는 그 뒤로 바뀌지 않는다(더 싼 경로를 찾았을 때만 바꾸므로).
    fn search(
        &mut self,
        map: &Map,
        from: ProvinceId,
        stop: ProvinceId,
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
            if here == stop {
                break;
            }
            for edge in map.roads(here) {
                let Some(step) = edge.cost else {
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
