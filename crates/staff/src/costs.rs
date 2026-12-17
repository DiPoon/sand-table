//! 아군 땅 안의 이동 비용을 기억해 둔다.
//!
//! 자리를 나누려면 사단이 선 칸에서 모든 자리까지의 비용이 든다(operations.md §4). 그 비용은 선 칸과
//! **어느 칸이 아군 땅인가**에만 달려 있으므로, 땅이 그대로인 동안 다시 쓰고, 칸의 주인이 바뀌면 그
//! 둘레에서 달라진 곳만 고친다([`HomeCosts::follow`]).
//!
//! **답에 닿지 않는다.** 기억한 값은 언제나 그때의 땅에서 새로 구한 값과 같다. 그래서 언제 지워도 되고,
//! 저장하지도 않는다([`crate::codec`]).

use alloc::collections::{BinaryHeap, VecDeque};
use alloc::vec::Vec;
use core::cmp::Reverse;

use sim::ProvinceId;

use crate::map::{Map, Road};

/// 갈 수 없는 칸의 비용.
const FAR: i64 = i64::MAX;

/// 기억하는 비용의 수의 한도(8MiB). 칸이 3천인 지도에서 출발점 300곳 남짓이다.
const CAPACITY: usize = 1 << 20;

/// 한 번에 이보다 많은 칸의 주인이 바뀌었으면 고치지 않고 다시 구한다. 참모가 오래 보지 못한 때다.
const MAX_CHANGES: usize = 64;

/// 출발점마다, 아군 땅만 지나 닿는 칸까지의 가장 싼 비용.
#[derive(Clone, Default)]
pub(crate) struct HomeCosts {
    /// `rows`를 구한 땅. 프로빈스마다 아군 땅인가.
    ours: Vec<bool>,
    /// 출발점의 번호 순이다.
    rows: Vec<Row>,
    /// 지금까지 줄을 찾은 횟수. 오래 쓰지 않은 줄을 가린다.
    clock: u64,
    /// 탐색의 임시 버퍼. [`crate::path::Pathfinder`]의 것과 같다.
    queue: BinaryHeap<Reverse<(i64, ProvinceId)>>,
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

impl HomeCosts {
    /// 아군 땅이 `ours`가 되었다. 다음에 부를 때까지의 비용은 이 땅의 것이다.
    pub(crate) fn follow(&mut self, map: &Map, ours: impl Iterator<Item = bool>) {
        let now: Vec<bool> = ours.collect();
        let changed: Vec<usize> = (0..now.len())
            .filter(|&i| self.ours.get(i) != Some(&now[i]))
            .collect();
        if self.ours.len() != now.len() || changed.len() > MAX_CHANGES {
            self.rows.clear();
            self.ours = now;
            return;
        }
        // 한 칸씩 바꾼다. 칸마다 그 앞까지 바뀐 땅의 비용에서 시작한다.
        for at in changed {
            self.ours[at] = now[at];
            let at = ProvinceId::from_index(at);
            if now[at.index()] {
                self.gain(map, at);
            } else {
                self.lose(map, at);
            }
        }
    }

    /// `at`이 아군 땅이 되었다. 그 칸을 지나서 싸진 곳만 비용이 바뀐다.
    fn gain(&mut self, map: &Map, at: ProvinceId) {
        let entries: Vec<_> = entries(map, at).collect();
        for row in self.rows.iter_mut().filter(|row| row.from != at) {
            let Some(cost) = cheapest(&row.cost, &entries) else {
                continue;
            };
            row.cost[at.index()] = cost;
            self.queue.push(Reverse((cost, at)));
            spread(map, &self.ours, &mut row.cost, &mut self.queue);
        }
    }

    /// `at`을 잃었다. 가장 싼 길이 그 칸을 지나던 곳이 있는 줄은 버린다. 그런 곳이 있으면 그 칸의
    /// 이웃 가운데에도 있다.
    fn lose(&mut self, map: &Map, at: ProvinceId) {
        self.rows.retain_mut(|row| {
            if row.from == at {
                return true;
            }
            let cost = core::mem::replace(&mut row.cost[at.index()], FAR);
            let passed = |road: &Road| {
                let next = road.cost.and_then(|step| cost.checked_add(step));
                next.is_some_and(|next| row.cost[road.to.index()] == next)
            };
            !map.roads(at).iter().any(passed)
        });
    }

    /// `from`에서의 비용. 기억한 것이 없으면 구해서 기억한다.
    pub(crate) fn from(&mut self, map: &Map, from: ProvinceId) -> Costs<'_> {
        self.clock += 1;
        let index = match self.rows.binary_search_by_key(&from, |row| row.from) {
            Ok(index) => index,
            Err(_) => self.search(map, from),
        };
        let row = &mut self.rows[index];
        row.used = self.clock;
        Costs(row)
    }

    /// 출발점 하나의 비용을 구해 넣고 그 자리를 돌려준다. 한도에 닿았으면 가장 오래 쓰지 않은 줄의
    /// 자리를 쓴다.
    fn search(&mut self, map: &Map, from: ProvinceId) -> usize {
        let provinces = self.ours.len();
        let full = (self.rows.len() + 1) * provinces > CAPACITY;
        let oldest = (0..self.rows.len()).min_by_key(|&i| self.rows[i].used);
        let mut cost = match oldest.filter(|_| full) {
            Some(oldest) => self.rows.remove(oldest).cost,
            None => Vec::new(),
        };
        cost.clear();
        cost.resize(provinces, FAR);
        cost[from.index()] = 0;
        self.queue.push(Reverse((0, from)));
        spread(map, &self.ours, &mut cost, &mut self.queue);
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
    /// `(비용, 번호)`가 가장 작은 것이다.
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
fn spread(
    map: &Map,
    ours: &[bool],
    cost: &mut [i64],
    queue: &mut BinaryHeap<Reverse<(i64, ProvinceId)>>,
) {
    while let Some(Reverse((reached, here))) = queue.pop() {
        // 같은 칸이 더 싼 비용으로 이미 넓혀졌으면 이 항목은 낡은 것이다.
        if cost[here.index()] != reached {
            continue;
        }
        for road in map.roads(here).iter().filter(|road| ours[road.to.index()]) {
            let known = &mut cost[road.to.index()];
            let next = road.cost.map(|step| reached + step);
            if let Some(next) = next.filter(|next| next < known) {
                *known = next;
                queue.push(Reverse((next, road.to)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::path::Pathfinder;
    use sim::{SplitMix64, TerrainId, testkit};

    /// 지형 셋과 바다를 섞은 격자. 평지가 많아 비용이 같은 길이 여럿 나온다.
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
        for p in &mut world.provinces {
            p.terrain = TerrainId([0, 0, 0, 0, 0, 1, 2, 3][roll(dice, 8)]);
        }
        Map::of(&world)
    }

    fn roll(dice: &mut SplitMix64, n: usize) -> usize {
        usize::try_from(dice.below(u64::try_from(n).unwrap())).unwrap()
    }

    /// 기억한 비용과 길이 지금의 땅에서 새로 찾은 것과 모두 같은가.
    fn check(map: &Map, costs: &mut HomeCosts, ours: &[bool], from: ProvinceId) {
        let mut fresh = HomeCosts::default();
        fresh.follow(map, ours.iter().copied());
        let fresh = fresh.from(map, from);
        let kept = costs.from(map, from);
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
            let mut costs = HomeCosts::default();
            for _ in 0..60 {
                costs.follow(&map, ours.iter().copied());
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

    #[test]
    fn the_memory_has_a_limit_and_forgetting_changes_nothing() {
        let mut dice = SplitMix64::new(1);
        let map = board(50, 30, &mut dice);
        let n = map.provinces.len();
        let mut ours: Vec<bool> = (0..n).map(|_| roll(&mut dice, 5) > 0).collect();
        let mut costs = HomeCosts::default();
        costs.follow(&map, ours.iter().copied());
        for from in (0..n).map(ProvinceId::from_index) {
            costs.from(&map, from);
            assert!(costs.rows.len() * n <= CAPACITY);
        }
        assert!(costs.rows.len() < n, "한도에 닿지 않았다");
        assert!(costs.rows.is_sorted_by_key(|row| row.from));
        // 지워진 것, 남은 것, 땅이 아주 많이 바뀐 다음의 것.
        check(&map, &mut costs, &ours, ProvinceId(0));
        check(&map, &mut costs, &ours, ProvinceId::from_index(n - 1));
        for at in ours.iter_mut().step_by(7) {
            *at = !*at;
        }
        costs.follow(&map, ours.iter().copied());
        check(&map, &mut costs, &ours, ProvinceId::from_index(n - 1));
    }
}
