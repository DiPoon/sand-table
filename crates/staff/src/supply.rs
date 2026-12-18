//! 자동 보급의 장부: 어느 칸에 얼마가 남아 있고, 어느 구간에 얼마가 더 지나갈 수 있는가(economy.md §8).
//!
//! 서버는 정해 준 길로 옮기기만 한다. 어디서 어디로 보낼지는 [`crate::production`]의 `supply.rs`가 필요한
//! 곳을 차례로 늘어놓아 정하고, 여기는 그 하나하나에 **남는 재고가 있는 가장 가까운 칸**과 거기서 오는 길을
//! 찾아 준다.
//!
//! **하루 치로 센다.** 구간마다 하루([`DAY`]틱)에 나를 수 있는 만큼까지만 걸어 둔다. 덜 급한 것은 반나절
//! 치까지만이고([`Net::patient`]), 남은 재고를 허브로 거두는 것은 4분의 3까지다. 서버는 먼저 건 것부터
//! 나르므로, 그래야 늦게 생긴 급한 것이 하루가 가기 전에 지나간다. 길이 찼으면 다른 길이나 다른 칸을 찾는다.

use alloc::collections::BinaryHeap;
use alloc::vec;
use alloc::vec::Vec;
use core::cmp::Reverse;

use sim::{PRODUCT, ProvinceId, Send};
use view::View;

use crate::map::Map;

/// 구간에 걸어 두는 양을 세는 기간(틱).
pub(crate) const DAY: i64 = 24;
/// 이보다 적게는 보내지 않는다. 남는 재고나 구간의 빈자리도 이만큼은 있어야 쓴다.
pub(crate) const LOT: i64 = 50 * PRODUCT;
/// 한 번 따질 때 길 찾기가 꺼내 보는 칸의 수. 넘으면 남은 곳은 다음에 따진다.
const PATIENCE: usize = 20_000;
/// 구간의 길이를 잴 때, 용량이 이만큼이면 1이다. 좁을수록 멀다.
const NARROWNESS: i64 = 3600 * PRODUCT;

/// 이어진 땅 하나의 번호. 바다 건너 땅의 재고로는 본토에서 아무것도 하지 못한다.
pub(crate) type Pool = usize;

/// 지도의 구간마다의 번호. 판이 도는 동안 바뀌지 않는다.
#[derive(Clone)]
pub(crate) struct Segments {
    /// 칸마다, `of`에서 그 칸의 길들이 시작하는 자리.
    first: Vec<usize>,
    /// [`Map::roads`]의 차례로, 그 길이 지나는 구간. 양쪽에서 같은 번호다.
    of: Vec<usize>,
    count: usize,
}

impl Segments {
    pub(crate) fn new(map: &Map) -> Self {
        let mut segments = Self {
            first: Vec::with_capacity(map.provinces.len()),
            of: Vec::new(),
            count: 0,
        };
        for index in 0..map.provinces.len() {
            let here = ProvinceId::from_index(index);
            segments.first.push(segments.of.len());
            for road in map.roads(here) {
                // 번호가 작은 쪽에서 이미 번호를 줬다.
                let known = (road.to < here)
                    .then(|| segments.between(map, road.to, here))
                    .flatten();
                segments.of.push(known.unwrap_or(segments.count));
                segments.count += usize::from(known.is_none());
            }
        }
        segments
    }

    /// 이웃한 두 칸 사이의 구간.
    pub(crate) fn between(&self, map: &Map, from: ProvinceId, to: ProvinceId) -> Option<usize> {
        let at = map.roads(from).iter().position(|road| road.to == to)?;
        self.of.get(self.first[from.index()] + at).copied()
    }
}

/// 지금 뷰의 장부. 보낼 것을 정할 때마다 고친다.
pub(crate) struct Net<'a> {
    map: &'a Map,
    segments: &'a Segments,
    /// 생산품이 지나갈 수 있는 칸인가: 우리 땅이고 교전이 없다.
    pub open: Vec<bool>,
    /// 열린 칸마다 이어진 땅의 번호.
    pub pools: Vec<Option<Pool>>,
    /// 이어진 땅마다의 남는 재고의 합.
    spare: Vec<i64>,
    /// 칸마다, 아직 쓸 곳을 정하지 않은 재고.
    pub free: Vec<i64>,
    /// 칸마다, 그 칸의 사단과 일이 쓸 몫으로 떼어 둔 재고. 다른 곳의 필요가 먼저 와도 가져가지 않는다.
    kept: Vec<i64>,
    /// 칸마다, 하루 안에 오고 있는 양 가운데 아직 쓸 곳을 정하지 않은 것.
    pub coming: Vec<i64>,
    /// 칸마다, 걸어 둔 것과 새로 거는 것을 모두 더해 오고 있는 양.
    pub bound: Vec<i64>,
    /// 구간마다, 하루 안에 더 지나갈 수 있는 양.
    room: Vec<i64>,
    /// 구간마다의 철도의 레벨. 없거나 짓다 말았으면 0이다.
    rails: Vec<u8>,
    /// 길 찾기가 이번에 본 칸인지 가리는 표시. 찾을 때마다 1씩 커진다.
    stamp: u32,
    seen: Vec<u32>,
    cost: Vec<i64>,
    hops: Vec<usize>,
    from: Vec<ProvinceId>,
    queue: BinaryHeap<Reverse<(i64, ProvinceId)>>,
    /// 여기서는 남는 재고에 닿지 못한다는 것을 이미 안다. 재고도 자리도 줄기만 하므로 이번에는 다시 찾지 않는다.
    barren: Vec<bool>,
    patience: usize,
    /// 덜 급한 것을 보내는 중인가. 구간마다 하루 치의 절반은 급한 것의 자리로 남긴다.
    patient: bool,
    /// 마지막 탐색이 이어진 땅을 끝까지 봤는가. 길이의 한도에서 잘리지 않았다.
    whole: bool,
}

/// 길을 찾은 결과.
pub(crate) enum Way {
    /// 남는 칸에서 필요한 칸까지.
    Found(Vec<ProvinceId>),
    /// 남는 재고는 있지만 구간이 찼다.
    Narrow,
    /// 이어진 땅에 남는 재고가 없다. 있어도 한 번에 보낼 수 있는 길이보다 먼 것은 없는 셈이다.
    Empty,
    /// 이번에는 더 찾지 않는다. 다음에 따진다.
    Later,
}

impl<'a> Net<'a> {
    /// 뷰의 재고에서, 걸어 둔 보내기(`sends`)가 하루 안에 옮길 것을 뺀 장부.
    pub(crate) fn of<'s>(
        map: &'a Map,
        segments: &'a Segments,
        view: &View,
        sends: impl Iterator<Item = &'s Send>,
    ) -> Self {
        let size = view.provinces.len();
        let open: Vec<bool> = view
            .provinces
            .iter()
            .enumerate()
            .map(|(index, p)| {
                p.own.is_some() && !p.in_battle && map.passable(ProvinceId::from_index(index))
            })
            .collect();
        let pools = joined(map, &open);
        let count = pools.iter().flatten().max().map_or(0, |&last| last + 1);
        let economy = &map.economy;
        let mut rails = vec![0; segments.count];
        for rail in view.rails.iter().filter(|r| r.level > 0) {
            if let Some(segment) = segments.between(map, rail.a, rail.b) {
                rails[segment] = rail.level;
            }
        }
        let mut net = Self {
            map,
            segments,
            spare: vec![0; count],
            free: vec![0; size],
            kept: vec![0; size],
            coming: vec![0; size],
            bound: vec![0; size],
            room: rails.iter().map(|&r| economy.capacity(r) * DAY).collect(),
            rails,
            open,
            pools,
            stamp: 0,
            seen: vec![0; size],
            cost: vec![0; size],
            hops: vec![0; size],
            from: vec![ProvinceId(0); size],
            queue: BinaryHeap::new(),
            barren: vec![false; size],
            patience: PATIENCE,
            patient: false,
            whole: true,
        };
        for (index, province) in view.provinces.iter().enumerate() {
            if let Some(own) = province.own.filter(|_| net.open[index]) {
                net.free[index] = own.stock;
            }
        }
        // 공장의 칸은 하루 동안 만들 것까지 내보낸다.
        let mut making: Vec<i64> = view
            .provinces
            .iter()
            .map(|p| Map::at_level(&economy.factory_output, p.factory) * DAY)
            .collect();
        for send in sends {
            let from = send.from().index();
            let amount = send.left.min(net.free[from] + making[from]);
            if amount <= 0 || !send.path.iter().all(|p| net.open[p.index()]) {
                continue;
            }
            // 받는 칸이 차서 서 있는 것은 구간도 떠나는 칸의 재고도 쓰지 않는다. 자리가 나면 간다.
            let to = &view.provinces[send.to().index()];
            let full = to.own.is_some_and(|o| o.stock >= economy.storage(to.hub));
            net.coming[send.to().index()] += amount;
            net.bound[send.to().index()] += amount;
            if full && send.moved == 0 && send.id.0 > 0 {
                continue;
            }
            net.carry(&send.path, amount);
            // 앞으로 만들 것부터 내보내는 것으로 센다. 그래야 쌓인 것이 남는 것으로 보인다.
            let made = amount.min(making[from]);
            making[from] -= made;
            net.free[from] -= amount - made;
        }
        // 허브에 있는 공장이 반나절 동안 만들 것은 그 허브의 재고로 친다. 다른 공장의 것은 허브로 오는 중이다.
        for (index, province) in view.provinces.iter().enumerate() {
            if province.hub > 0 && net.open[index] {
                net.free[index] += making[index] / 2;
            }
        }
        for (index, &free) in net.free.iter().enumerate() {
            if let Some(pool) = net.pools[index].filter(|_| free >= LOT) {
                net.spare[pool] += free;
            }
        }
        net
    }

    /// 이제부터 정하는 것이 덜 급한 것인가.
    pub(crate) fn set_patient(&mut self, patient: bool) {
        if self.patient && !patient {
            self.barren.fill(false); // 급한 것에는 자리가 더 있다
        }
        self.patient = patient;
    }

    pub(crate) fn is_patient(&self) -> bool {
        self.patient
    }

    /// 구간에 더 걸 수 있는 양.
    fn room_in(&self, segment: usize, left: i64) -> i64 {
        self.room[segment] - self.map.economy.capacity(self.rails[segment]) * left
    }

    /// 지금 따지는 것이 구간마다 급한 것에 남겨 둘 틱 수. 덜 급한 것은 하루의 반을 남긴다.
    fn left(&self) -> i64 {
        if self.patient { DAY / 2 } else { 0 }
    }

    /// 길의 구간마다 자리를 쓴다.
    fn carry(&mut self, path: &[ProvinceId], amount: i64) {
        for pair in path.windows(2) {
            if let Some(segment) = self.segments.between(self.map, pair[0], pair[1]) {
                self.room[segment] -= amount;
            }
        }
    }

    /// 이 칸의 재고에서 `most`까지, 그 칸에서 쓸 몫으로 떼어 둔다.
    pub(crate) fn keep(&mut self, at: ProvinceId, most: i64) {
        let taken = self.take(at, most);
        self.kept[at.index()] += taken;
    }

    /// 이 칸에 있는 것과 오고 있는 것 가운데, 아직 쓸 곳을 정하지 않았거나 그 칸의 몫으로 떼어 둔 것.
    pub(crate) fn near(&self, at: ProvinceId) -> i64 {
        let at = at.index();
        self.free[at] + self.kept[at] + self.coming[at]
    }

    /// 이 칸에서 쓸 것을 `most`까지 정한다. 떼어 둔 몫부터 쓴다.
    pub(crate) fn use_here(&mut self, at: ProvinceId, most: i64) -> i64 {
        let kept = &mut self.kept[at.index()];
        let taken = most.min(*kept).max(0);
        *kept -= taken;
        taken + self.take(at, most - taken)
    }

    /// 이 칸의 남는 재고를 `most`까지 쓸 것으로 정한다. 정한 양을 돌려준다.
    pub(crate) fn take(&mut self, at: ProvinceId, most: i64) -> i64 {
        let free = &mut self.free[at.index()];
        let taken = most.min(*free).max(0);
        if let Some(pool) = self.pools[at.index()].filter(|_| *free >= LOT) {
            // 조금만 남으면 남는 것으로 세지 않는다.
            let left = *free - taken;
            self.spare[pool] -= if left >= LOT { taken } else { *free };
        }
        *free -= taken;
        taken
    }

    /// 이 칸으로 오고 있는 것을 `most`까지 쓸 것으로 정한다.
    pub(crate) fn claim(&mut self, at: ProvinceId, most: i64) -> i64 {
        let coming = &mut self.coming[at.index()];
        let taken = most.min(*coming).max(0);
        *coming -= taken;
        taken
    }

    /// 길을 따라 `most`까지 보낼 것으로 정한다. 떠나는 칸의 재고와 좁은 구간이 허락하는 만큼이다.
    pub(crate) fn dispatch(&mut self, path: &[ProvinceId], most: i64) -> i64 {
        let most = most.min(self.free[path[0].index()].max(0));
        self.dispatch_with(path, most, 0, self.left())
    }

    /// 떠나는 칸의 재고 `stock`에, 나르는 동안 거기서 만들 것 `soon`을 더해 보낼 것으로 정한다.
    /// 구간마다 `left`틱 치는 남긴다.
    pub(crate) fn dispatch_with(
        &mut self,
        path: &[ProvinceId],
        stock: i64,
        soon: i64,
        left: i64,
    ) -> i64 {
        let narrowest = path
            .windows(2)
            .filter_map(|pair| self.segments.between(self.map, pair[0], pair[1]))
            .map(|segment| self.room_in(segment, left))
            .min();
        let most = narrowest.unwrap_or(0).min(self.map.economy.max_send);
        let amount = (stock + soon).min(most).max(0);
        self.take(path[0], stock.min(amount));
        self.carry(path, amount);
        self.bound[path[path.len() - 1].index()] += amount;
        amount
    }

    /// `at`에서 바깥으로 넓혀 가며, 재고가 [`LOT`]만큼은 남는 가장 가까운 칸을 찾는다.
    pub(crate) fn nearest_spare(&mut self, at: ProvinceId) -> Way {
        let Some(pool) = self.pools[at.index()] else {
            return Way::Empty;
        };
        if self.spare[pool] < LOT {
            return Way::Empty;
        }
        if self.barren[at.index()] {
            return Way::Narrow;
        }
        let way = self.nearest(at, |net, p| net.free[p.index()] >= LOT);
        // 길이의 한도에서 잘린 탐색으로는, 본 칸들이 정말 닿지 못하는지 모른다.
        if matches!(way, Way::Narrow) && self.whole {
            for (seen, barren) in self.seen.iter().zip(&mut self.barren) {
                *barren |= *seen == self.stamp;
            }
        }
        way
    }

    /// `at`에서 가장 가까운, `wanted`에 맞는 다른 칸. 찾은 칸에서 `at`까지의 길을 돌려준다. 찬 구간은 지나지
    /// 않는다.
    pub(crate) fn nearest(
        &mut self,
        at: ProvinceId,
        wanted: impl Fn(&Self, ProvinceId) -> bool,
    ) -> Way {
        self.stamp += 1;
        self.queue.clear();
        self.queue.push(Reverse((0, at)));
        (
            self.seen[at.index()],
            self.cost[at.index()],
            self.hops[at.index()],
        ) = (self.stamp, 0, 1);
        let (mut too_long, mut narrow) = (false, false);
        while let Some(Reverse((so_far, here))) = self.queue.pop() {
            if so_far > self.cost[here.index()] {
                continue;
            }
            if here != at && wanted(self, here) {
                let mut way = vec![here];
                let mut p = here;
                while p != at {
                    p = self.from[p.index()];
                    way.push(p);
                }
                return Way::Found(way);
            }
            if self.patience == 0 {
                return Way::Later;
            }
            self.patience -= 1;
            if self.hops[here.index()] >= self.map.economy.max_route {
                too_long = true;
                continue;
            }
            let first = self.segments.first[here.index()];
            for (nth, road) in self.map.roads(here).iter().enumerate() {
                let to = road.to.index();
                let segment = self.segments.of[first + nth];
                if !self.open[to] {
                    continue;
                }
                if self.room_in(segment, self.left()) < LOT {
                    narrow = true;
                    continue;
                }
                let total = so_far + length(self.map, self.rails[segment]);
                if self.seen[to] != self.stamp || total < self.cost[to] {
                    self.seen[to] = self.stamp;
                    self.cost[to] = total;
                    self.hops[to] = self.hops[here.index()] + 1;
                    self.from[to] = here;
                    self.queue.push(Reverse((total, road.to)));
                }
            }
        }
        self.whole = !too_long;
        match too_long && !narrow {
            true => Way::Empty,
            false => Way::Narrow,
        }
    }

    /// `at`과 이어진 땅에, 철도 한 단계가 반나절에 나를 만큼은 재고가 남았는가. 그보다 적으면 길을 넓혀도 보낼
    /// 것이 없다.
    pub(crate) fn plenty(&self, at: ProvinceId) -> bool {
        let spare = self.pools[at.index()].map_or(0, |pool| self.spare[pool]);
        2 * spare >= self.map.economy.capacity(1) * DAY
    }

    /// 남은 재고가 있는 칸들. 번호 순이다.
    pub(crate) fn spares(&self, pool: Pool) -> Vec<ProvinceId> {
        let all = (0..self.free.len()).filter(|&p| self.pools[p] == Some(pool));
        all.filter(|&p| self.free[p] >= LOT)
            .map(ProvinceId::from_index)
            .collect()
    }

    /// 덜 급한 것으로도 철도 한 단계의 절반만큼은 자리가 남았는가. 막힌 곳으로 더 나를 길을 낼 때 본다: 그보다
    /// 좁은 구간으로 돌아가 봐야 거의 나아지지 않는다.
    pub(crate) fn is_loose(&self, from: ProvinceId, to: ProvinceId) -> bool {
        let segment = self.segments.between(self.map, from, to);
        segment.is_some_and(|s| 4 * self.room_in(s, DAY / 2) >= self.map.economy.capacity(1) * DAY)
    }

    /// 이 구간의 철도의 레벨.
    pub(crate) fn rail(&self, from: ProvinceId, to: ProvinceId) -> u8 {
        let segment = self.segments.between(self.map, from, to);
        segment.map_or(0, |s| self.rails[s])
    }

    /// 열린 칸마다 가장 가까운 허브와 거기까지의 길.
    pub(crate) fn homes(&self, view: &View) -> Homes {
        let size = self.open.len();
        let mut homes = Homes {
            hub: vec![None; size],
            next: vec![ProvinceId(0); size],
            distance: vec![i64::MAX; size],
        };
        let mut queue = BinaryHeap::new();
        for (index, province) in view.provinces.iter().enumerate() {
            if province.hub > 0 && self.open[index] {
                let hub = ProvinceId::from_index(index);
                (homes.hub[index], homes.next[index]) = (Some(hub), hub);
                homes.distance[index] = 0;
                queue.push(Reverse((0, hub)));
            }
        }
        while let Some(Reverse((so_far, here))) = queue.pop() {
            if so_far > homes.distance[here.index()] {
                continue;
            }
            let first = self.segments.first[here.index()];
            for (nth, road) in self.map.roads(here).iter().enumerate() {
                let to = road.to.index();
                let rail = self.rails[self.segments.of[first + nth]];
                let total = so_far + length(self.map, rail);
                if self.open[to] && total < homes.distance[to] {
                    homes.distance[to] = total;
                    homes.hub[to] = homes.hub[here.index()];
                    homes.next[to] = here;
                    queue.push(Reverse((total, road.to)));
                }
            }
        }
        homes
    }
}

/// 열린 칸마다 가장 가까운 허브.
pub(crate) struct Homes {
    pub hub: Vec<Option<ProvinceId>>,
    /// 허브로 가는 다음 칸. 허브면 제자리다.
    next: Vec<ProvinceId>,
    /// 허브까지의 거리. 좁은 구간일수록 멀다.
    pub distance: Vec<i64>,
}

impl Homes {
    /// `at`에서 그 허브까지의 길.
    pub(crate) fn way(&self, at: ProvinceId) -> Vec<ProvinceId> {
        let mut way = vec![at];
        let mut here = at;
        while self.next[here.index()] != here {
            here = self.next[here.index()];
            way.push(here);
        }
        way
    }
}

/// 구간의 길이: 좁을수록 멀다. 그래서 길이 저절로 철도를 탄다.
fn length(map: &Map, rail: u8) -> i64 {
    NARROWNESS / map.economy.capacity(rail).max(1) + 1
}

/// 열린 칸을 이어진 것끼리 묶는다.
pub(crate) fn joined(map: &Map, open: &[bool]) -> Vec<Option<Pool>> {
    let mut pools = vec![None; open.len()];
    let mut count = 0;
    for start in 0..open.len() {
        if !open[start] || pools[start].is_some() {
            continue;
        }
        pools[start] = Some(count);
        let mut queue = vec![ProvinceId::from_index(start)];
        while let Some(here) = queue.pop() {
            for road in map.roads(here) {
                let to = road.to.index();
                if open[to] && pools[to].is_none() && road.passable() {
                    pools[to] = Some(count);
                    queue.push(road.to);
                }
            }
        }
        count += 1;
    }
    pools
}
