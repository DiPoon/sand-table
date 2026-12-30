//! 어디서 가장 가까이 받는가: 남는 칸 모두에서 한꺼번에 넓힌 지도(economy.md §8).
//!
//! 필요한 곳마다 바깥으로 넓혀 가며 남는 칸을 찾으면, 가까이에 없을 때마다 땅을 처음부터 훑는다. 큰 나라의 후반에는
//! 그것이 수백 번이다. 그래서 거꾸로 한다: **남는 칸(목표) 모두에서 한 번에 넓혀**, 칸마다 가장 가까운 목표와 거기로
//! 가는 다음 칸을 적어 둔다. 필요한 곳은 그것을 따라가기만 한다.
//!
//! **한 번 따지는 동안 목표와 구간의 자리는 줄기만 한다.** 보낼 것을 정할 때마다 어느 칸의 재고가 떨어지거나 어느
//! 구간이 찬다. 그때 다시 재는 것은 그 칸이나 구간을 지나던 칸들뿐이다([`Nearest::settle`]). 나머지는 여전히 가장
//! 가깝다: 길이 없어지기만 하면 남은 길이 더 가까워질 수는 없다. 바뀔 때마다 재지 않고 다음에 물을 때 한꺼번에
//! 잰다.

use alloc::collections::BinaryHeap;
use alloc::vec;
use alloc::vec::Vec;
use core::cmp::Reverse;

use sim::ProvinceId;

use crate::map::Map;
use crate::supply::{Pool, Segments, length};

/// 길을 찾을 때 보는 것: 지도와, 지금의 장부에서 열린 칸과 구간의 자리.
#[derive(Clone, Copy)]
pub(crate) struct Ground<'b> {
    pub map: &'b Map,
    pub segments: &'b Segments,
    pub open: &'b [bool],
    /// 들어갈 수는 있는 칸. 열리지 않았으면 싸우는 칸이라 지나가지는 못한다.
    pub enterable: &'b [bool],
    pub pools: &'b [Option<Pool>],
    pub room: &'b [i64],
    pub rails: &'b [u8],
}

/// 자리가 없어 지나지 못하는 구간의 길이.
const CLOSED: i64 = i64::MAX;

/// 칸마다 가장 가까운 목표로 가는 길.
pub(crate) struct Nearest {
    /// 구간마다 이만큼(틱)의 자리는 쓰지 않고 남긴다.
    left: i64,
    /// 이만큼은 더 보낼 수 있는 구간만 지난다.
    least: i64,
    /// 구간마다 그 길이. 이만큼을 더 보낼 자리가 없으면 [`CLOSED`]다. 넓힐 때마다 칸의 모든 길을 보므로 미리 셈해 둔다.
    /// 자리는 줄기만 하고, 모자라게 되면 [`Nearest::close`]가 알려 준다.
    lengths: Vec<i64>,
    goal: Vec<bool>,
    /// 목표까지의 거리. 닿지 못하면 `i64::MAX`다.
    distance: Vec<i64>,
    /// 목표까지의 칸의 수. 양 끝을 넣는다.
    cells: Vec<usize>,
    /// 목표로 가는 다음 칸. 목표면 제자리다.
    next: Vec<ProvinceId>,
    /// 이어진 땅마다, 넓혀 가다 찬 구간을 만났는가.
    narrow: Vec<bool>,
    /// 목표로 가던 길이 끊긴 칸. 다음에 물을 때 이 칸들과 이리로 지나던 칸들을 다시 잰다.
    cut: Vec<ProvinceId>,
    queue: BinaryHeap<Reverse<(i64, ProvinceId)>>,
}

impl Nearest {
    /// `goal`인 칸 모두에서 넓힌다.
    pub(crate) fn new(ground: &Ground<'_>, left: i64, least: i64, goal: Vec<bool>) -> Self {
        let size = goal.len();
        let pools = ground.pools.iter().flatten().max().map_or(0, |&p| p + 1);
        let mut nearest = Self {
            left,
            least,
            lengths: Vec::new(),
            distance: vec![i64::MAX; size],
            cells: vec![0; size],
            next: (0..size).map(ProvinceId::from_index).collect(),
            narrow: vec![false; pools],
            cut: Vec::new(),
            queue: BinaryHeap::new(),
            goal,
        };
        let lengths = (0..ground.room.len()).map(|segment| {
            if nearest.fits(ground, segment) {
                length(ground.map, ground.rails[segment])
            } else {
                CLOSED
            }
        });
        nearest.lengths = lengths.collect();
        for index in 0..size {
            if nearest.goal[index] {
                (nearest.distance[index], nearest.cells[index]) = (0, 1);
                let at = ProvinceId::from_index(index);
                nearest.queue.push(Reverse((0, at)));
            }
        }
        nearest.widen(ground);
        nearest
    }

    /// 이 구간을 지날 수 있는가.
    pub(crate) fn fits(&self, ground: &Ground<'_>, segment: usize) -> bool {
        let kept = ground.map.economy.capacity(ground.rails[segment]) * self.left;
        ground.room[segment] - kept >= self.least
    }

    /// `at`에서 가장 가까운 목표까지의 칸들. 닿지 못하면 없다.
    pub(crate) fn way(&mut self, ground: &Ground<'_>, at: ProvinceId) -> Option<Vec<ProvinceId>> {
        self.settle(ground);
        if self.distance[at.index()] == i64::MAX {
            return None;
        }
        let mut way = Vec::with_capacity(self.cells[at.index()]);
        way.push(at);
        let mut here = at;
        while self.next[here.index()] != here {
            here = self.next[here.index()];
            way.push(here);
        }
        Some(way)
    }

    /// 이 땅에 자리가 없는 구간이 있는가. 닿지 못하는 까닭이 그것인지, 너무 멀어서인지를 가린다.
    pub(crate) fn is_narrow(&self, pool: Pool) -> bool {
        self.narrow[pool]
    }

    /// 칸마다, 아직 목표인가.
    pub(crate) fn goals(&self) -> &[bool] {
        &self.goal
    }

    /// 이 칸은 더는 목표가 아니다.
    pub(crate) fn drop_goal(&mut self, at: ProvinceId) {
        if core::mem::take(&mut self.goal[at.index()]) {
            self.cut.push(at);
        }
    }

    /// 두 칸 사이의 구간(`segment`)이 찼다.
    pub(crate) fn close(
        &mut self,
        ground: &Ground<'_>,
        segment: usize,
        (a, b): (ProvinceId, ProvinceId),
    ) {
        self.lengths[segment] = CLOSED;
        if let Some(pool) = ground.pools[a.index()] {
            self.narrow[pool] = true;
        }
        for (from, to) in [(a, b), (b, a)] {
            if self.next[from.index()] == to {
                self.cut.push(from);
            }
        }
    }

    /// 길이 끊긴 칸들과, 그 칸들을 지나 목표로 가던 칸들만 다시 잰다.
    fn settle(&mut self, ground: &Ground<'_>) {
        if self.cut.is_empty() {
            return;
        }
        let mut lost = core::mem::take(&mut self.cut);
        // 끊긴 칸이 겹치거나, 이미 닿지 못하던 칸일 수 있다.
        lost.retain(|at| {
            let distance = &mut self.distance[at.index()];
            core::mem::replace(distance, i64::MAX) != i64::MAX
        });
        let mut nth = 0;
        while let Some(&here) = lost.get(nth) {
            nth += 1;
            for &(to, _) in ground.segments.from(here) {
                let follows = self.next[to.index()] == here && to != here;
                if follows && self.distance[to.index()] != i64::MAX {
                    self.distance[to.index()] = i64::MAX;
                    lost.push(to);
                }
            }
        }
        // 다시 재지 않는 이웃에서 들어오는 길부터 놓고, 거기서 넓힌다.
        for &here in &lost {
            self.next[here.index()] = here;
            self.enter(ground, here);
        }
        self.widen(ground);
    }

    /// 거리를 아는 이웃을 지나 이 칸에서 목표로 가는 가장 짧은 길.
    fn enter(&mut self, ground: &Ground<'_>, here: ProvinceId) {
        for &(beside, segment) in ground.segments.from(here) {
            let so_far = self.distance[beside.index()];
            if so_far == i64::MAX || !self.passes(ground, beside) {
                continue;
            }
            let length = self.lengths[segment];
            if length == CLOSED {
                continue;
            }
            let total = so_far + length;
            if total < self.distance[here.index()] {
                self.lead(here, beside, total);
            }
        }
        if self.distance[here.index()] != i64::MAX {
            let found = self.distance[here.index()];
            self.queue.push(Reverse((found, here)));
        }
    }

    /// 이 칸을 지나 한 칸 더 갈 수 있는가: 싸우는 칸이 아니고, 한 번에 보낼 수 있는 길이 안이다.
    fn passes(&self, ground: &Ground<'_>, at: ProvinceId) -> bool {
        ground.open[at.index()] && self.cells[at.index()] < ground.map.economy.max_route
    }

    fn lead(&mut self, from: ProvinceId, to: ProvinceId, total: i64) {
        self.distance[from.index()] = total;
        self.cells[from.index()] = self.cells[to.index()] + 1;
        self.next[from.index()] = to;
    }

    /// 놓아 둔 칸들에서 가까운 차례로 넓혀 간다(다익스트라).
    fn widen(&mut self, ground: &Ground<'_>) {
        while let Some(Reverse((so_far, here))) = self.queue.pop() {
            if so_far > self.distance[here.index()] || !self.passes(ground, here) {
                continue;
            }
            for &(beside, segment) in ground.segments.from(here) {
                let to = beside.index();
                if !ground.enterable[to] {
                    continue;
                }
                let length = self.lengths[segment];
                if length == CLOSED {
                    if let Some(pool) = ground.pools[here.index()] {
                        self.narrow[pool] = true;
                    }
                    continue;
                }
                let total = so_far + length;
                if total < self.distance[to] {
                    self.lead(beside, here, total);
                    self.queue.push(Reverse((total, beside)));
                }
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::supply::{DAY, LOT};
    use sim::testkit::grid;

    /// 목표를 하나씩 빼고 구간을 하나씩 닫으며 고쳐 온 길이, 그때마다 처음부터 다시 만든 것과 거리가 같다.
    #[test]
    fn mending_gives_what_starting_over_would() {
        let map = Map::of(&grid(14, 9, 2, 0));
        let segments = Segments::new(&map);
        let size = map.provinces.len();
        let ends = (0..size).map(ProvinceId::from_index);
        let of = ends.flat_map(|p| (0..map.roads(p).len()).map(move |nth| (p, nth)));
        let count = 1 + of.map(|(p, nth)| segments.at(p, nth)).max().unwrap();
        // 아무렇게나, 그러나 늘 같게: 선형 합동.
        let mut seed = 7_usize;
        let mut pick = |n: usize| {
            seed = (seed * 1_103_515_245 + 12_345) % (1 << 31);
            seed / 64 % n
        };
        let open: Vec<bool> = (0..size).map(|_| pick(9) > 0).collect();
        // 닫힌 칸의 절반은 싸우는 우리 칸이다: 들어가되 지나가지 못한다.
        let enterable: Vec<bool> = open.iter().map(|&open| open || pick(2) == 0).collect();
        let pools = crate::supply::joined(&map, &open);
        let rails: Vec<u8> = (0..count).map(|_| u8::from(pick(3) == 0)).collect();
        let full = |rail: u8| map.economy.capacity(rail) * DAY;
        let mut room: Vec<i64> = rails.iter().map(|&r| full(r)).collect();
        let mut goal: Vec<bool> = open.iter().map(|&open| open && pick(14) == 0).collect();
        type Land = (Vec<bool>, Vec<bool>, Vec<Option<Pool>>, Vec<u8>);
        fn look<'b>(
            map: &'b Map,
            segments: &'b Segments,
            (open, enterable, pools, rails): &'b Land,
            room: &'b [i64],
        ) -> Ground<'b> {
            Ground {
                map,
                segments,
                open,
                enterable,
                pools,
                room,
                rails,
            }
        }
        let land = (open, enterable, pools, rails);
        let ground = look(&map, &segments, &land, &room);
        let mut nearest = Nearest::new(&ground, DAY / 2, LOT, goal.clone());
        let mut reached = Vec::new();
        for step in 0..700 {
            let at = pick(size);
            let here = ProvinceId::from_index(at);
            if step % 20 == 0 {
                goal[at] = false;
                nearest.drop_goal(here);
            } else {
                let roads = map.roads(here);
                let nth = pick(roads.len());
                let segment = segments.at(here, nth);
                let fitted = room[segment] > 0;
                room[segment] = 0;
                let ground = look(&map, &segments, &land, &room);
                if fitted {
                    nearest.close(&ground, segment, (here, roads[nth].to));
                }
            }
            let ground = look(&map, &segments, &land, &room);
            let fresh = Nearest::new(&ground, DAY / 2, LOT, goal.clone());
            if pick(3) == 0 {
                continue; // 여러 번 바뀐 다음에 한꺼번에 묻기도 한다
            }
            nearest.settle(&ground);
            assert_eq!(nearest.distance, fresh.distance, "걸음 {step}");
            for (segment, &length) in nearest.lengths.iter().enumerate() {
                let fits = nearest.fits(&ground, segment);
                assert_eq!(length != CLOSED, fits, "구간 {segment}, 걸음 {step}");
            }
            for p in (0..size).map(ProvinceId::from_index) {
                let Some(way) = nearest.way(&ground, p) else {
                    continue;
                };
                assert!(goal[way.last().unwrap().index()], "길의 끝은 목표다");
                let fits = |pair: &[ProvinceId]| {
                    let segment = segments.between(&map, pair[0], pair[1]).unwrap();
                    nearest.fits(&ground, segment)
                };
                assert!(way.windows(2).all(fits), "찬 구간을 지나지 않는다");
                let through = way[1..].iter().all(|p| land.0[p.index()]);
                assert!(through, "싸우는 칸을 지나지 않는다");
            }
            reached.push(fresh.distance.iter().filter(|&&d| d != i64::MAX).count());
        }
        // 처음에는 거의 다 닿고 끝에는 얼마 남지 않는, 할 일이 있는 판이었다.
        assert!(
            reached[0] > size / 2 && reached[219] < reached[0] / 2,
            "{reached:?}"
        );
    }
}
