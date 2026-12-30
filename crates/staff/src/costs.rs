//! 아군 땅 안의 이동 비용을 기억해 둔다.
//!
//! 자리를 나누려면 사단이 선 칸에서 모든 자리까지의 비용이 든다(operations.md §4). 그 비용은 선 칸과
//! **어느 칸이 아군 땅인가**에만 달려 있으므로, 땅이 그대로인 동안 다시 쓰고, 칸의 주인이 바뀌면 그
//! 둘레에서 달라진 곳만 고친다([`HomeCosts::follow`]).
//!
//! **답에 닿지 않는다.** 기억한 값은 언제나 그때의 땅에서 새로 구한 값과 같다. 그래서 언제 지워도 되고,
//! 저장하지도 않는다([`crate::codec`]).

use alloc::collections::{BinaryHeap, VecDeque};
use alloc::vec;
use alloc::vec::Vec;
use core::cmp::Ordering;

use sim::ProvinceId;

use crate::map::Map;

/// 갈 수 없는 칸의 비용.
const FAR: i64 = i64::MAX;

/// 기억하는 비용의 수의 한도(16MiB). 바다까지 5천 칸인 지도에서 출발점 400곳이다. 차면 가장 오래 쓰지 않은
/// 것의 자리를 쓰되, 이번과 지난번에 쓴 것은 지우지 않는다. 그래서 넘기도 하는데, 그때는 그 둘만 남긴다. 사단이 선 칸이 이보다 많을 때 그것까지 지우면, 틱마다
/// 다시 쓸 것을 쓰기 바로 앞에 지워 모두 새로 구하게 된다.
const CAPACITY: usize = 1 << 21;

/// 한 번에 이보다 많은 칸의 주인이 바뀌었으면 고치지 않고 다시 구한다. 처음 본 뷰이거나, 참모가 오래
/// 보지 못했거나, 땅이 한꺼번에 넘어간 때다.
const MAX_CHANGES: usize = 16;

/// 출발점마다, 아군 땅만 지나 닿는 칸까지의 가장 싼 비용.
#[derive(Clone)]
pub(crate) struct HomeCosts {
    roads: Roads,
    /// `rows`를 구한 땅. 프로빈스마다 아군 땅인가.
    ours: Vec<bool>,
    /// 출발점의 번호 순이다.
    rows: Vec<Row>,
    /// 땅을 따라간 횟수. 줄을 마지막으로 쓴 때를 여기에 맞춰 적는다.
    clock: u64,
    /// 마지막으로 땅이 바뀐 때(`clock`).
    changed: u64,
    /// 탐색의 임시 버퍼.
    queue: BinaryHeap<Reached>,
}

/// 출발점 하나.
#[derive(Clone)]
struct Row {
    from: ProvinceId,
    /// 마지막으로 쓴 때(`HomeCosts::clock`).
    used: u64,
    /// 프로빈스마다의 비용. 갈 수 없으면 [`FAR`]다.
    cost: Vec<i64>,
}

/// 넓힐 차례를 기다리는 칸. 힙(`BinaryHeap`)은 가장 큰 값을 먼저 꺼내므로 비용이 싼 것을 크다고 한다.
///
/// 비용만 견준다. 길이 아니라 비용을 구하는 탐색이라, 비용이 같은 칸의 차례는 답에 닿지 않는다.
#[derive(Clone, Copy)]
struct Reached {
    cost: i64,
    at: ProvinceId,
}

impl Ord for Reached {
    fn cmp(&self, other: &Self) -> Ordering {
        other.cost.cmp(&self.cost)
    }
}

impl PartialOrd for Reached {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Reached {
    fn eq(&self, other: &Self) -> bool {
        self.cost == other.cost
    }
}

impl Eq for Reached {}

/// 지도의 길을 벡터 하나에 이어 놓은 것. 탐색이 칸마다 다른 메모리를 오가지 않게 한다.
#[derive(Clone)]
struct Roads {
    /// 칸마다 `all`에서 그 칸의 길이 시작하는 자리. 맨 뒤에 전체의 길이가 하나 더 있다.
    start: Vec<usize>,
    /// 들어갈 수 있는 이웃과, 거기로 들어가는 비용.
    all: Vec<(ProvinceId, i64)>,
}

impl Roads {
    fn new(map: &Map) -> Self {
        let mut roads = Self {
            start: vec![0],
            all: Vec::new(),
        };
        for place in &map.provinces {
            let open = place.roads.iter().filter_map(|r| Some((r.to, r.cost?)));
            roads.all.extend(open);
            roads.start.push(roads.all.len());
        }
        roads
    }

    fn of(&self, from: ProvinceId) -> &[(ProvinceId, i64)] {
        &self.all[self.start[from.index()]..self.start[from.index() + 1]]
    }
}

impl HomeCosts {
    pub(crate) fn new(map: &Map) -> Self {
        Self {
            roads: Roads::new(map),
            ours: vec![false; map.provinces.len()],
            rows: Vec::new(),
            clock: 0,
            changed: 0,
            queue: BinaryHeap::new(),
        }
    }

    /// 아군 땅이 `ours`가 되었다. 다음에 부를 때까지의 비용은 이 땅의 것이다. 칸 수는 지도와 같다.
    pub(crate) fn follow(&mut self, map: &Map, ours: &[bool]) {
        assert_eq!(ours.len(), self.ours.len(), "뷰의 칸 수는 지도와 같다");
        let changed = ours.iter().zip(&self.ours).enumerate();
        let changed = changed.filter_map(|(at, (now, was))| (now != was).then_some(at));
        let changed: Vec<usize> = changed.collect();
        self.clock += 1;
        if self.rows.len() * ours.len() > CAPACITY {
            self.rows.retain(|row| row.used + 1 >= self.clock);
        }
        if changed.is_empty() {
            return;
        }
        // 지난번에 땅이 바뀐 뒤로 쓰지 않은 줄은 고치지 않고 버린다. 대개 사단이 이미 지나간 칸이다.
        self.rows.retain(|row| row.used >= self.changed);
        self.changed = self.clock;
        if changed.len() > MAX_CHANGES {
            self.rows.clear();
        }
        // 한 칸씩 바꾼다. 칸마다 그 앞까지 바뀐 땅의 비용에서 시작한다.
        for at in changed {
            self.ours[at] = !self.ours[at];
            let gained = self.ours[at];
            let at = ProvinceId::from_index(at);
            if gained {
                self.gain(map, at);
            } else {
                self.lose(at);
            }
        }
    }

    /// `at`이 아군 땅이 되었다. 그 칸을 지나서 싸진 곳만 비용이 바뀐다.
    fn gain(&mut self, map: &Map, at: ProvinceId) {
        if self.rows.is_empty() {
            return;
        }
        let entries: Vec<_> = entries(map, at).collect();
        for row in self.rows.iter_mut().filter(|row| row.from != at) {
            let Some(cost) = cheapest(&row.cost, &entries) else {
                continue;
            };
            row.cost[at.index()] = cost;
            self.queue.push(Reached { cost, at });
            spread(&self.roads, &self.ours, &mut row.cost, &mut self.queue);
        }
    }

    /// `at`을 잃었다. 가장 싼 길이 그 칸을 지나던 곳이 있는 줄은 버린다. 그런 곳이 있으면 그 칸의
    /// 이웃 가운데에도 있다.
    fn lose(&mut self, at: ProvinceId) {
        self.rows.retain_mut(|row| {
            if row.from == at {
                return true;
            }
            let cost = core::mem::replace(&mut row.cost[at.index()], FAR);
            let passed = |&(to, step): &(ProvinceId, i64)| {
                let next = cost.checked_add(step);
                next.is_some_and(|next| row.cost[to.index()] == next)
            };
            !self.roads.of(at).iter().any(passed)
        });
    }

    /// `from`에서의 비용. 기억한 것이 없으면 구해서 기억한다.
    pub(crate) fn from(&mut self, from: ProvinceId) -> Costs<'_> {
        let index = match self.rows.binary_search_by_key(&from, |row| row.from) {
            Ok(index) => index,
            Err(_) => self.search(from),
        };
        let row = &mut self.rows[index];
        row.used = self.clock;
        Costs(row)
    }

    /// 출발점 하나의 비용을 구해 넣고 그 자리를 돌려준다. 한도에 닿았으면([`CAPACITY`]) 가장 오래 쓰지 않은
    /// 줄의 자리를 쓴다.
    fn search(&mut self, from: ProvinceId) -> usize {
        let provinces = self.ours.len();
        let full = (self.rows.len() + 1) * provinces > CAPACITY;
        let oldest = (0..self.rows.len()).min_by_key(|&i| self.rows[i].used);
        let oldest = oldest.filter(|&i| full && self.rows[i].used + 1 < self.clock);
        let mut cost = match oldest {
            Some(oldest) => self.rows.remove(oldest).cost,
            None => Vec::new(),
        };
        cost.clear();
        cost.resize(provinces, FAR);
        cost[from.index()] = 0;
        self.queue.push(Reached { cost: 0, at: from });
        spread(&self.roads, &self.ours, &mut cost, &mut self.queue);
        let index = self.rows.partition_point(|row| row.from < from);
        let used = self.clock;
        self.rows.insert(index, Row { from, used, cost });
        index
    }
}

/// 출발점 하나에서의 비용.
pub(crate) struct Costs<'a>(&'a Row);

impl Costs<'_> {
    /// `entries`([`entries`])로 들어가는 칸까지의 가장 싼 비용. 그 칸은 아군 땅이 아니어도 된다.
    pub(crate) fn through(&self, entries: &[Entry]) -> Option<i64> {
        cheapest(&self.0.cost, entries)
    }

    /// 아군 땅 `to`까지의 비용. 갈 수 없으면 `None`이다.
    pub(crate) fn to(&self, to: ProvinceId) -> Option<i64> {
        Some(self.0.cost[to.index()]).filter(|&cost| cost != FAR)
    }

    /// 아군 땅을 지나 `to`로 가는 가장 싼 길. 출발점은 빼고 `to`는 넣는다. `to`는 아군 땅이 아니어도
    /// 되고, 갈 수 없으면 `None`이다.
    ///
    /// [`crate::path::Pathfinder::find_within`]과 같은 길이다. 그 탐색은 `(비용, 번호)` 순으로 칸을
    /// 넓히고 더 싼 길을 찾았을 때만 앞 칸을 바꾸므로, 앞 칸은 가장 싼 비용을 주는 이웃 가운데
    /// `(비용, 번호)`가 가장 작은 것이다. 걸음마다의 비용이 0보다 크므로 거슬러 가면 출발점에 닿는다.
    pub(crate) fn path(&self, map: &Map, to: ProvinceId) -> Option<VecDeque<ProvinceId>> {
        let mut path = VecDeque::new();
        let mut at = to;
        while at != self.0.from {
            path.push_front(at);
            let before = entries(map, at).filter_map(|(p, step)| {
                let cost = self.to(p)?;
                Some((cost + step, cost, p))
            });
            at = before.min()?.2;
        }
        Some(path)
    }
}

/// 칸으로 들어가는 이웃과, 거기서 들어가는 비용.
pub(crate) type Entry = (ProvinceId, i64);

/// 칸으로 들어가는 이웃 모두. 길은 양쪽에서 이어져 있다.
pub(crate) fn entries(map: &Map, to: ProvinceId) -> impl Iterator<Item = Entry> {
    let roads = map.roads(to).iter();
    roads.filter_map(move |road| Some((road.to, map.step_cost(road.to, to)?)))
}

fn cheapest(cost: &[i64], entries: &[Entry]) -> Option<i64> {
    let reached = entries.iter().filter(|(p, _)| cost[p.index()] != FAR);
    reached.map(|&(p, step)| cost[p.index()] + step).min()
}

/// 다익스트라 탐색. `queue`에 있는 칸에서 아군 땅으로 넓히며 싸진 비용을 고친다.
fn spread(roads: &Roads, ours: &[bool], cost: &mut [i64], queue: &mut BinaryHeap<Reached>) {
    while let Some(Reached { cost: reached, at }) = queue.pop() {
        // 같은 칸이 더 싼 비용으로 이미 넓혀졌으면 이 항목은 낡은 것이다.
        if cost[at.index()] != reached {
            continue;
        }
        for &(to, step) in roads.of(at) {
            let next = reached + step;
            if next < cost[to.index()] && ours[to.index()] {
                cost[to.index()] = next;
                queue.push(Reached { cost: next, at: to });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::path::Pathfinder;
    use sim::{SplitMix64, TerrainId, testkit};

    /// 지형 셋과 바다, 길이가 다른 길을 섞은 격자. 비용이 같은 길이 여럿 나오고, 그 앞 칸까지의 비용은
    /// 서로 다르기도 하다.
    fn board(width: usize, height: usize, dice: &mut SplitMix64) -> Map {
        let mut world = testkit::grid(width, height, 1, 0);
        for move_cost in [1500, 2000] {
            let mut rough = testkit::plains();
            rough.move_cost = move_cost;
            world.terrains.push(rough);
        }
        let mut sea = testkit::plains();
        sea.passable = false;
        world.terrains.push(sea);
        let salt = dice.next_u64();
        for (from, p) in world.provinces.iter_mut().enumerate() {
            p.terrain = TerrainId([0, 0, 0, 0, 0, 1, 2, 3][roll(dice, 8)]);
            for edge in &mut p.edges {
                // 길이는 양쪽에서 같다.
                let pair = u64::try_from(from * edge.to.index() + from + edge.to.index()).unwrap();
                edge.distance = [40, 40, 20, 60][roll(&mut SplitMix64::new(salt ^ pair), 4)];
            }
        }
        Map::of(&world)
    }

    fn roll(dice: &mut SplitMix64, n: usize) -> usize {
        usize::try_from(dice.below(u64::try_from(n).unwrap())).unwrap()
    }

    /// 기억한 비용과 길이 지금의 땅에서 새로 찾은 것과 모두 같은가.
    fn check(map: &Map, costs: &mut HomeCosts, ours: &[bool], from: ProvinceId) {
        let mut fresh = HomeCosts::new(map);
        fresh.follow(map, ours);
        let fresh = fresh.from(from);
        let kept = costs.from(from);
        assert_eq!(kept.0.cost, fresh.0.cost, "{from:?}에서의 비용");
        let mut pathfinder = Pathfinder::new(ours.len());
        for to in (0..ours.len()).map(ProvinceId::from_index) {
            if to == from || !map.passable(to) {
                continue;
            }
            let allowed = |p: ProvinceId| ours[p.index()] || p == to;
            let path = pathfinder.find_within(map, from, to, allowed);
            assert_eq!(kept.path(map, to), path, "{from:?}에서 {to:?}까지");
        }
    }

    #[test]
    fn remembered_costs_and_paths_are_those_of_a_fresh_search() {
        for seed in 0..20 {
            let mut dice = SplitMix64::new(seed);
            let map = board(9, 7, &mut dice);
            let n = map.provinces.len();
            let mut ours: Vec<bool> = (0..n).map(|_| roll(&mut dice, 4) > 0).collect();
            let mut costs = HomeCosts::new(&map);
            for _ in 0..60 {
                costs.follow(&map, &ours);
                for _ in 0..4 {
                    let from = ProvinceId::from_index(roll(&mut dice, n));
                    check(&map, &mut costs, &ours, from);
                }
                // 한 번에 여러 칸의 주인이 바뀌기도 한다. 얻고 잃는 것이 섞인다.
                for _ in 0..roll(&mut dice, 5) {
                    let at = roll(&mut dice, n);
                    ours[at] = !ours[at];
                }
            }
        }
    }

    fn origins(costs: &HomeCosts) -> Vec<u32> {
        costs.rows.iter().map(|row| row.from.0).collect()
    }

    #[test]
    fn rows_not_used_since_the_last_change_are_dropped() {
        let map = board(50, 30, &mut SplitMix64::new(3));
        let mut ours = vec![true; map.provinces.len()];
        ours[0] = false;
        ours[1] = false;
        let mut costs = HomeCosts::new(&map);
        costs.follow(&map, &ours);
        costs.from(ProvinceId(700));
        costs.from(ProvinceId(800));
        // 땅이 그대로인 동안에는 쓰지 않아도 남는다.
        for _ in 0..5 {
            costs.follow(&map, &ours);
            costs.from(ProvinceId(800));
        }
        ours[0] = true;
        costs.follow(&map, &ours);
        assert_eq!(origins(&costs), [700, 800]);
        costs.from(ProvinceId(800));
        ours[1] = true;
        costs.follow(&map, &ours);
        assert_eq!(origins(&costs), [800]);
    }

    #[test]
    fn the_memory_has_a_limit_and_forgetting_changes_nothing() {
        let mut dice = SplitMix64::new(1);
        let map = board(50, 30, &mut dice);
        let n = map.provinces.len();
        let mut ours: Vec<bool> = (0..n).map(|_| roll(&mut dice, 5) > 0).collect();
        let mut costs = HomeCosts::new(&map);
        costs.follow(&map, &ours);
        for from in (0..n).map(ProvinceId::from_index) {
            costs.follow(&map, &ours);
            costs.from(ProvinceId(0));
            costs.from(from);
        }
        // 계속 쓴 0번과, 마지막에 쓴 것들이 한도만큼 남는다.
        let limit = u32::try_from(CAPACITY / n).unwrap();
        let last = u32::try_from(n).unwrap();
        assert!(limit < last, "한도에 닿지 않았다");
        let recent = last - (limit - 1)..last;
        let expected: Vec<u32> = core::iter::once(0).chain(recent).collect();
        assert_eq!(origins(&costs), expected);
        // 한도보다 많아도 틱마다 쓰는 것은 모두 남는다.
        for _ in 0..3 {
            costs.follow(&map, &ours);
            for from in (0..n).map(ProvinceId::from_index) {
                costs.from(from);
            }
        }
        assert_eq!(costs.rows.len(), n);
        // 한도를 넘은 동안 두 번 내리 쓰지 않은 것은 지운다. 그래서 끝없이 늘지 않는다.
        costs.follow(&map, &ours);
        costs.from(ProvinceId(0));
        assert_eq!(costs.rows.len(), n);
        costs.follow(&map, &ours);
        assert_eq!(origins(&costs), [0]);
        // 지워진 것, 남은 것, 땅이 아주 많이 바뀐 다음의 것.
        check(&map, &mut costs, &ours, ProvinceId(1));
        check(&map, &mut costs, &ours, ProvinceId(0));
        check(&map, &mut costs, &ours, ProvinceId::from_index(n - 1));
        for at in ours.iter_mut().step_by(7) {
            *at = !*at;
        }
        costs.follow(&map, &ours);
        check(&map, &mut costs, &ours, ProvinceId::from_index(n - 1));
    }
}
