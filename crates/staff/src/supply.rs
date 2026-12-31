//! 자동 보급의 장부: 어느 칸에 얼마가 남아 있고, 어느 구간에 얼마가 더 지나갈 수 있는가(economy.md §8).
//!
//! 서버는 정해 준 길로 옮기기만 한다. 어디서 어디로 보낼지는 [`crate::production`]의 `supply.rs`가 필요한
//! 곳을 차례로 늘어놓아 정하고, 여기는 그 하나하나에 **남는 재고가 있는 가장 가까운 칸**과 거기서 오는 길을
//! 찾아 준다. 길은 필요한 곳마다 새로 찾지 않고 한 번 넓혀 둔 것을 따라간다([`crate::nearest`]).
//!
//! **하루 치로 센다.** 구간마다 하루([`DAY`]틱)에 나를 수 있는 만큼까지만 걸어 둔다. 덜 급한 것은 열 틱
//! 치까지만이고([`LEFT_FOR_URGENT`]), 남은 재고를 허브로 거두는 것은 4분의 3까지다. 서버는 먼저 건 것부터
//! 나르므로, 그래야 늦게 생긴 급한 것이 하루가 가기 전에 지나간다. 길이 찼으면 다른 길이나 다른 칸을 찾는다.

use alloc::collections::{BTreeMap, BinaryHeap};
use alloc::vec;
use alloc::vec::Vec;
use core::cmp::Reverse;

use sim::{PRODUCT, ProvinceId, Send};
use view::View;

use crate::map::Map;
use crate::nearest::{Ground, Nearest};

/// 구간에 걸어 두는 양을 세는 기간(틱).
pub(crate) const DAY: i64 = 24;
/// 덜 급한 것이 구간마다 급한 것에 남겨 두는 자리(틱). 나머지 열 틱 치면 구간은 쉬지 않는다: 여섯 틱마다 따지고, 낸 것은
/// 두 틱 뒤에 보인다. 더 걸어 봐야 먼저 건 것의 뒤에 줄을 설 뿐인데, 서 있는 동안 걸 수 있는 보내기를 하나씩 쥔다. 여덟
/// 틱 치면 구간이 나를 수 있는 것의 4분의 3밖에 나르지 못한다.
pub(crate) const LEFT_FOR_URGENT: i64 = DAY - 10;
/// 이보다 적게는 보내지 않는다. 남는 재고나 구간의 빈자리도 이만큼은 있어야 쓴다.
pub(crate) const LOT: i64 = 50 * PRODUCT;
/// 구간의 길이를 잴 때, 용량이 이만큼이면 1이다. 좁을수록 멀다.
const NARROWNESS: i64 = 3600 * PRODUCT;

/// 급하지 않은 것을 한 번에 보내는 가장 적은 양: 철도 없는 길이 하루에 나르는 양의 4분의 1. 길에 이만큼의 자리와
/// 재고가 있어야 건다. 조금씩 잘라 보내면 나르는 양에 견줘 거는 보내기가 많아져, 한 번 따질 때 걸 수 있는 수가 먼저
/// 떨어진다. 거기에 걸 수 있는 열 틱 치보다 크면 철도 없는 길로는 아무것도 보내지 못하므로, 길이 나르는 양에서 정한다.
pub(crate) fn least(map: &Map) -> i64 {
    (map.economy.capacity(0) * DAY / 4).max(LOT)
}

/// 배로 가는 길인가. 배는 항구에서 떠나 항구에 내리므로 첫 칸 다음이 바다다(rules.md §11.4).
pub(crate) fn sails(map: &Map, path: &[ProvinceId]) -> bool {
    path.get(1).is_some_and(|&p| map.is_sea(p))
}

/// 이어진 땅 하나의 번호. 바다 건너 땅의 재고로는 본토에서 아무것도 하지 못한다.
pub(crate) type Pool = usize;

/// 지도의 구간마다의 번호. 판이 도는 동안 바뀌지 않는다.
#[derive(Clone)]
pub(crate) struct Segments {
    /// 칸마다, `of`에서 그 칸의 길들이 시작하는 자리.
    first: Vec<usize>,
    /// [`Map::roads`]의 차례로, 이웃한 칸과 거기로 가는 길이 지나는 구간. 구간은 양쪽에서 같은 번호다. 넓혀 가는 탐색이
    /// 이것만 읽도록 칸마다의 것을 한 줄로 이어 둔다.
    of: Vec<(ProvinceId, usize)>,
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
                let segment = known.unwrap_or(segments.count);
                segments.of.push((road.to, segment));
                segments.count += usize::from(known.is_none());
            }
        }
        segments
    }

    /// 이 칸의 `nth`번째 길이 지나는 구간. 차례는 [`Map::roads`]의 것이다.
    pub(crate) fn at(&self, here: ProvinceId, nth: usize) -> usize {
        self.of[self.first[here.index()] + nth].1
    }

    /// 이 칸의 길마다 이웃한 칸과 그 길이 지나는 구간. 차례는 [`Map::roads`]의 것이다.
    pub(crate) fn from(&self, here: ProvinceId) -> &[(ProvinceId, usize)] {
        let index = here.index();
        let end = self.first.get(index + 1).copied();
        &self.of[self.first[index]..end.unwrap_or(self.of.len())]
    }

    /// 이웃한 두 칸 사이의 구간.
    pub(crate) fn between(&self, map: &Map, from: ProvinceId, to: ProvinceId) -> Option<usize> {
        let at = map.roads(from).iter().position(|road| road.to == to)?;
        let &(_, segment) = self.of.get(self.first[from.index()] + at)?;
        Some(segment)
    }
}

/// 지금 뷰의 장부. 보낼 것을 정할 때마다 고친다.
pub(crate) struct Net<'a> {
    map: &'a Map,
    segments: &'a Segments,
    /// 생산품이 지나갈 수 있는 칸인가: 우리 땅이고 교전이 없다.
    pub open: Vec<bool>,
    /// 생산품이 들어갈 수 있는 칸인가: 열린 칸과, 싸우는 우리 칸. 싸우는 칸은 지나가거나 거기서 떠나지 못한다.
    pub enterable: Vec<bool>,
    /// 열린 칸마다 이어진 땅의 번호.
    pub pools: Vec<Option<Pool>>,
    /// 싸우는 우리 칸마다, 거기로 보급이 들어올 맞닿은 이어진 땅. 여럿이면 남는 재고가 가장 많은 곳이다.
    gates: Vec<Option<Pool>>,
    /// 싸우는 우리 항구. 저마다 땅 하나로 친다: 배로 온 것은 거기서 더 나가지 못하므로, 거기서 쓸 만큼만 바로 보낸다.
    islets: BTreeMap<ProvinceId, Pool>,
    /// 이어진 땅마다, 보급의 근원([`sim::is_source`])이 있는가.
    alive: Vec<bool>,
    /// 이어진 땅마다의 남는 재고의 합.
    spare: Vec<i64>,
    /// 칸마다, 아직 쓸 곳을 정하지 않은 재고. 허브의 공장이 곧 만들 것(`soon`)까지 친다.
    pub free: Vec<i64>,
    /// 칸마다, `free`에 든 것 가운데 아직 만들지 않은 것.
    soon: Vec<i64>,
    /// 칸마다, 그 칸의 사단과 일이 쓸 몫으로 떼어 둔 재고. 다른 곳의 필요가 먼저 와도 가져가지 않는다.
    kept: Vec<i64>,
    /// 칸마다, 하루 안에 오고 있는 양 가운데 아직 쓸 곳을 정하지 않은 것.
    pub coming: Vec<i64>,
    /// 칸마다, 걸어 둔 것과 새로 거는 것을 모두 더해 오고 있는 양.
    pub bound: Vec<i64>,
    /// 칸마다, 지금의 재고에서 다른 데로 보내기로 한 양.
    pub leaving: Vec<i64>,
    /// 구간마다, 하루 안에 더 지나갈 수 있는 양.
    room: Vec<i64>,
    /// 배로 지나는 구간마다(번호가 작은 칸이 앞), 하루 안에 지나가기로 한 양. 나라마다 따로 세므로 우리 것만이다.
    afloat: BTreeMap<(ProvinceId, ProvinceId), i64>,
    /// 구간마다의 철도의 레벨. 없거나 짓다 말았으면 0이다.
    rails: Vec<u8>,
    /// 남는 재고가 있는 칸으로 가는 길. 급한 것과 덜 급한 것이 남기는 자리가 달라 따로 둔다. 처음 물을 때 만든다.
    spares: [Option<Nearest>; 3],
    /// 넘치는 것을 받을 자리가 있는 허브로 가는 길. [`Net::offer_room`]이 만든다.
    roomy: Option<Nearest>,
    /// 덜 급한 것을 보내는 중인가. 구간마다 [`LEFT_FOR_URGENT`]만큼은 급한 것의 자리로 남긴다.
    patient: bool,
}

/// 길을 찾은 결과.
pub(crate) enum Way {
    /// 남는 칸에서 필요한 칸까지.
    Found(Vec<ProvinceId>),
    /// 남는 재고는 있지만 구간이 찼다.
    Narrow,
    /// 이어진 땅에 남는 재고가 없다. 있어도 한 번에 보낼 수 있는 길이보다 먼 것은 없는 셈이다.
    Empty,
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
        let enterable = view
            .provinces
            .iter()
            .enumerate()
            .map(|(index, p)| p.own.is_some() && map.passable(ProvinceId::from_index(index)));
        let enterable = enterable.collect();
        let pools = joined(map, &open);
        let count = pools.iter().flatten().max().map_or(0, |&last| last + 1);
        let mut alive = vec![false; count];
        for (province, pool) in view.provinces.iter().zip(&pools) {
            if let Some(pool) = pool {
                alive[*pool] |= sim::is_source(province.hub, province.factory);
            }
        }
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
            soon: vec![0; size],
            kept: vec![0; size],
            coming: vec![0; size],
            bound: vec![0; size],
            leaving: vec![0; size],
            room: rails.iter().map(|&r| economy.capacity(r) * DAY).collect(),
            afloat: BTreeMap::new(),
            rails,
            open,
            enterable,
            pools,
            gates: vec![None; size],
            islets: BTreeMap::new(),
            alive,
            spares: [None, None, None],
            roomy: None,
            patient: false,
        };
        for (index, province) in view.provinces.iter().enumerate() {
            if let Some(own) = province.own.filter(|_| net.enterable[index]) {
                net.free[index] = own.stock;
            }
        }
        // 공장의 칸은 하루 동안 만들 것까지 내보낸다.
        let mut making: Vec<i64> = view
            .provinces
            .iter()
            .map(|p| Map::at_level(&economy.factory_output, p.factory) * DAY)
            .collect();
        // 배로 떠나는 것은 땅의 것을 다 본 다음에 센다: 항구로 오고 있는 것까지 실어 간다([`Net::relay`]).
        let (sailing, by_land): (Vec<_>, Vec<_>) = sends.partition(|s| sails(map, &s.path));
        let mut arriving = vec![0; size];
        for send in by_land.into_iter().chain(sailing) {
            let from = send.from().index();
            let sails = sails(map, &send.path);
            let relayed = if sails { arriving[from] } else { 0 };
            let amount = send.left.min(net.free[from] + making[from] + relayed);
            let way = &send.path[..send.path.len() - 1];
            let runs = way.iter().all(|&p| net.open[p.index()] || map.is_sea(p));
            // 배로 와서 아직 항구가 아닌 해안에 내리는 것은 거기 짓는 항구에 바로 들어간다. 칸의 재고가 되지 않고, 싸우는 동안에는
            // 공사가 멈춰 내리지도 못한다.
            let founds = view.provinces[send.to().index()].hub == 0 && sails;
            let ends = if founds { &net.open } else { &net.enterable };
            if amount <= 0 || !runs || !ends[send.to().index()] {
                continue;
            }
            // 받는 칸이 차서 서 있는 것은 구간도 떠나는 칸의 재고도 쓰지 않는다. 자리가 나면 간다.
            let to = &view.provinces[send.to().index()];
            let full = to.own.is_some_and(|o| o.stock >= economy.storage(to.hub));
            if !founds {
                net.coming[send.to().index()] += amount;
                net.bound[send.to().index()] += amount;
            }
            if full && send.moved == 0 && send.id.0 > 0 {
                continue;
            }
            net.carry(&send.path, amount);
            if !sails && to.hub > 0 {
                arriving[send.to().index()] += amount;
            }
            // 항구에 닿는 대로 실려 나가는 것은 항구에 남지 않는다.
            let relayed = amount.min(relayed);
            arriving[from] -= relayed;
            net.coming[from] -= relayed;
            net.bound[from] -= relayed;
            let amount = amount - relayed;
            // 앞으로 만들 것부터 내보내는 것으로 센다. 그래야 쌓인 것이 남는 것으로 보인다.
            let made = amount.min(making[from]);
            making[from] -= made;
            net.free[from] -= amount - made;
            net.leaving[from] += amount - made;
        }
        // 허브에 있는 공장이 반나절 동안 만들 것은 그 허브의 재고로 친다. 다른 공장의 것은 허브로 오는 중이다.
        for (index, province) in view.provinces.iter().enumerate() {
            if province.hub > 0 && net.open[index] {
                net.soon[index] = making[index] / 2;
                net.free[index] += net.soon[index];
            }
        }
        for (index, &free) in net.free.iter().enumerate() {
            if let Some(pool) = net.pools[index].filter(|_| free >= LOT) {
                net.spare[pool] += free;
            }
        }
        net.find_gates(view);
        net
    }

    /// 싸우는 우리 칸마다 보급이 어디로 들어올지 정한다.
    fn find_gates(&mut self, view: &View) {
        let is_port = |at: ProvinceId| view.provinces[at.index()].hub > 0 && self.map.is_harbor(at);
        let cells = (0..self.open.len()).map(ProvinceId::from_index);
        for at in cells.filter(|at| self.enterable[at.index()] && !self.open[at.index()]) {
            let roads = self.map.roads(at).iter().filter(|road| road.passable());
            let beside = roads.filter_map(|road| self.pools[road.to.index()]);
            let gate = beside.max_by_key(|&pool| (self.spare[pool], Reverse(pool)));
            self.gates[at.index()] = gate;
            if is_port(at) {
                self.islets.insert(at, self.spare.len());
                self.spare.push(0);
            }
        }
    }

    /// 이 칸이 땅으로 받을 수 있는 이어진 땅. 싸우는 칸이면 맞닿은 땅이다.
    pub(crate) fn source(&self, at: ProvinceId) -> Option<Pool> {
        self.pools[at.index()].or(self.gates[at.index()])
    }

    /// 이 칸에 모자란 것을 바다 건너에서 보낼 때, 어느 땅의 것으로 세는가.
    pub(crate) fn shore(&self, at: ProvinceId) -> Option<Pool> {
        self.islets.get(&at).copied().or_else(|| self.source(at))
    }

    /// 이 칸이 받을 땅에 보급의 근원이 있는가. 없으면 길이 끊긴 것이다. 교전이 없는 우리 칸이면 거기서 쉬는 사단이
    /// 조직력을 되찾는다는 뜻이고, 서버의 규칙과 같아야 한다(rules.md §6).
    pub(crate) fn is_joined(&self, at: ProvinceId) -> bool {
        self.source(at).is_some_and(|pool| self.alive[pool])
    }

    /// 이 칸에 보급이 닿는가. 싸우는 칸은 맞닿은 이어진 땅 가운데 하나에라도 근원이 있으면 닿는다: 고른 문([`Self::source`])이
    /// 재고만 남은 끊긴 땅일 수 있다. 제가 근원이면 끊긴 것이 아니다.
    pub(crate) fn is_reached(&self, view: &View, at: ProvinceId) -> bool {
        if self.open[at.index()] {
            return self.is_joined(at);
        }
        let here = &view.provinces[at.index()];
        let roads = self.map.roads(at).iter().filter(|road| road.passable());
        let mut beside = roads.filter_map(|road| self.pools[road.to.index()]);
        sim::is_source(here.hub, here.factory) || beside.any(|pool| self.alive[pool])
    }

    /// 이제부터 정하는 것이 덜 급한 것인가.
    pub(crate) fn set_patient(&mut self, patient: bool) {
        self.patient = patient;
    }

    pub(crate) fn is_patient(&self) -> bool {
        self.patient
    }

    /// 구간에 더 걸 수 있는 양.
    fn room_in(&self, segment: usize, left: i64) -> i64 {
        self.room[segment] - self.map.economy.capacity(self.rails[segment]) * left
    }

    /// 지금 따지는 것이 구간마다 급한 것에 남겨 둘 틱 수. 급한 것이면 없다.
    fn left(&self) -> i64 {
        if self.patient { LEFT_FOR_URGENT } else { 0 }
    }

    /// 길의 구간마다 자리를 쓴다. 다 찬 구간은 알아 둔 길들에서 뺀다.
    fn carry(&mut self, path: &[ProvinceId], amount: i64) {
        for pair in path.windows(2) {
            let Some(segment) = self.segments.between(self.map, pair[0], pair[1]) else {
                *self.afloat.entry(lane(pair)).or_default() += amount;
                continue;
            };
            let before = self.fitting(segment);
            self.room[segment] -= amount;
            let after = self.fitting(segment);
            self.mend(|nth, nearest, ground| {
                if before[nth] && !after[nth] {
                    nearest.close(ground, segment, (pair[0], pair[1]));
                }
            });
        }
    }

    /// 알아 둔 길들이 저마다 이 구간을 쓸 수 있는가.
    fn fitting(&self, segment: usize) -> [bool; 4] {
        let ground = self.ground();
        let [urgent, patient, bare] = &self.spares;
        [urgent, patient, bare, &self.roomy]
            .map(|nearest| nearest.as_ref().is_some_and(|r| r.fits(&ground, segment)))
    }

    fn ground(&self) -> Ground<'_> {
        Ground {
            map: self.map,
            segments: self.segments,
            open: &self.open,
            enterable: &self.enterable,
            pools: &self.pools,
            room: &self.room,
            rails: &self.rails,
        }
    }

    /// 알아 둔 길들을 장부에 맞춰 고친다.
    fn mend(&mut self, mut change: impl FnMut(usize, &mut Nearest, &Ground<'_>)) {
        let mut spares = core::mem::take(&mut self.spares);
        let mut roomy = self.roomy.take();
        let all = spares.iter_mut().chain([&mut roomy]);
        let ground = self.ground();
        for (nth, nearest) in all.enumerate() {
            if let Some(nearest) = nearest {
                change(nth, nearest, &ground);
            }
        }
        (self.spares, self.roomy) = (spares, roomy);
    }

    /// 이 칸에 지금 쌓여 있는, 쓸 곳을 정하지 않은 재고. 앞으로 만들 것은 세지 않는다.
    pub(crate) fn in_hand(&self, at: ProvinceId) -> i64 {
        (self.free[at.index()] - self.soon[at.index()]).max(0)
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
        let free = self.free[at.index()];
        let taken = most.min(free).max(0);
        let left = free - taken;
        self.free[at.index()] = left;
        if let Some(pool) = self.pools[at.index()].filter(|_| free >= LOT) {
            // 조금만 남으면 남는 것으로 세지 않는다.
            self.spare[pool] -= if left >= LOT { taken } else { free };
            let leasts = self.leasts();
            self.mend(|nth, nearest, _| {
                if leasts.get(nth).is_some_and(|&least| left < least) {
                    nearest.drop_goal(at);
                }
            });
        }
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

    /// 안쪽에서 항구까지(`land`)와 거기서 배로 가는 길(`sea`)에 같은 양을 `most`까지 함께 건다. 항구에 닿는 대로 실려
    /// 나가므로 항구의 재고로도 자리로도 세지 않는다.
    pub(crate) fn relay(&mut self, land: &[ProvinceId], sea: &[ProvinceId], most: i64) -> i64 {
        let left = self.left();
        let most = most.min(self.room_along(sea, left));
        let most = most.min(self.free[land[0].index()].max(0));
        let amount = self.dispatch_with(land, most, 0, left);
        self.bound[sea[0].index()] -= amount;
        self.carry(sea, amount);
        self.bound[sea[sea.len() - 1].index()] += amount;
        amount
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
        let most = self.room_along(path, left).min(self.map.economy.max_send);
        let amount = (stock + soon).min(most).max(0);
        let gone = self.take(path[0], stock.min(amount));
        self.leaving[path[0].index()] += gone;
        self.carry(path, amount);
        self.bound[path[path.len() - 1].index()] += amount;
        amount
    }

    /// 길의 가장 좁은 구간에 더 걸 수 있는 양.
    pub(crate) fn room_along(&self, path: &[ProvinceId], left: i64) -> i64 {
        let room = |pair: &[ProvinceId]| match self.segments.between(self.map, pair[0], pair[1]) {
            Some(segment) => self.room_in(segment, left),
            None => {
                let used = self.afloat.get(&lane(pair)).copied().unwrap_or(0);
                self.map.rules.lane_capacity * (DAY - left) - used
            }
        };
        path.windows(2).map(room).min().unwrap_or(0)
    }

    /// 이웃한 두 칸 사이로 한 틱에 지나가는 양. 땅이면 철도의 레벨이, 바다면 바닷길의 폭이 정한다.
    pub(crate) fn width(&self, from: ProvinceId, to: ProvinceId) -> i64 {
        match self.segments.between(self.map, from, to) {
            Some(segment) => self.map.economy.capacity(self.rails[segment]),
            None => self.map.rules.lane_capacity,
        }
    }

    /// 재고가 [`LOT`]만큼은 남는 가장 가까운 다른 칸에서 `at`까지의 길.
    ///
    /// `bare`면 그 칸에 쓸 것이 하나도 없으므로 조금이라도 있는 곳을 찾는다.
    pub(crate) fn nearest_spare(&mut self, at: ProvinceId, bare: bool) -> Way {
        let Some(pool) = self.source(at) else {
            return Way::Empty;
        };
        if self.spare[pool] < LOT {
            return Way::Empty;
        }
        let nth = match (self.patient, bare) {
            (false, _) => 0,
            (true, false) => 1,
            (true, true) => 2,
        };
        if self.spares[nth].is_none() {
            let cells = self.free.iter().zip(&self.pools);
            let least = self.leasts()[nth];
            let goal = cells.map(|(&free, pool)| free >= least && pool.is_some());
            let goal = goal.collect();
            self.spares[nth] = Some(Nearest::new(&self.ground(), self.left(), least, goal));
        }
        let Some(mut nearest) = self.spares[nth].take() else {
            return Way::Empty;
        };
        let way = match nearest.way(&self.ground(), at) {
            Some(way) if way.len() > 1 => Way::Found(way.into_iter().rev().collect()),
            Some(_) => Way::Empty, // 제 칸에 남은 것이다
            None if nearest.is_narrow(pool) => Way::Narrow,
            None => Way::Empty,
        };
        self.spares[nth] = Some(nearest);
        way
    }

    /// 넘치는 것을 받을 자리가 있는 허브들(`roomy`)로 가는 길을 만든다.
    /// 길의 구간마다 `left`틱 치는 남긴다.
    pub(crate) fn offer_room(&mut self, roomy: Vec<bool>, left: i64) {
        self.roomy = Some(Nearest::new(&self.ground(), left, least(self.map), roomy));
    }

    /// [`Self::nearest_spare`]가 보는 가장 적은 양: 급할 때, 아닐 때, 급하지 않지만 그 칸에 아무것도 없을 때.
    fn leasts(&self) -> [i64; 3] {
        [LOT, least(self.map), LOT]
    }

    /// 이 허브에는 이제 자리가 없다.
    pub(crate) fn fill_up(&mut self, at: ProvinceId) {
        if let Some(roomy) = &mut self.roomy {
            roomy.drop_goal(at);
        }
    }

    /// `at`에서 자리가 있는 가장 가까운 다른 허브까지의 길.
    pub(crate) fn way_to_room(&mut self, at: ProvinceId) -> Way {
        let (Some(pool), Some(mut roomy)) = (self.pools[at.index()], self.roomy.take()) else {
            return Way::Empty;
        };
        let way = match roomy.way(&self.ground(), at) {
            Some(way) if way.len() > 1 => Way::Found(way),
            Some(_) => Way::Empty,
            None if roomy.is_narrow(pool) && self.is_goal_left(&roomy, pool) => Way::Narrow,
            None => Way::Empty,
        };
        self.roomy = Some(roomy);
        way
    }

    /// 이어진 땅에 아직 목표가 남았는가. 길이 좁아서 닿지 못하는 것과 받을 곳이 없는 것을 가린다.
    fn is_goal_left(&self, nearest: &Nearest, pool: Pool) -> bool {
        let mut goals = nearest.goals().iter().zip(&self.pools);
        goals.any(|(&goal, p)| goal && *p == Some(pool))
    }

    /// `at`과 이어진 땅에, 철도 한 단계가 반나절에 나를 만큼은 재고가 남았는가. 그보다 적으면 길을 넓혀도 보낼
    /// 것이 없다.
    pub(crate) fn plenty(&self, at: ProvinceId) -> bool {
        let spare = self.source(at).map_or(0, |pool| self.spare[pool]);
        2 * spare >= self.map.economy.capacity(1) * DAY
    }

    /// 남은 재고가 있는 칸들. 번호 순이다.
    pub(crate) fn with_spares(&self, pool: Pool) -> Vec<ProvinceId> {
        let all = (0..self.free.len()).filter(|&p| self.pools[p] == Some(pool));
        all.filter(|&p| self.free[p] >= LOT)
            .map(ProvinceId::from_index)
            .collect()
    }

    /// 덜 급한 것으로도 철도 한 단계의 절반만큼은 자리가 남았는가. 막힌 곳으로 더 나를 길을 낼 때 본다: 그보다
    /// 좁은 구간으로 돌아가 봐야 거의 나아지지 않는다.
    pub(crate) fn is_loose(&self, from: ProvinceId, to: ProvinceId) -> bool {
        let segment = self.segments.between(self.map, from, to);
        segment.is_some_and(|s| {
            4 * self.room_in(s, LEFT_FOR_URGENT) >= self.map.economy.capacity(1) * DAY
        })
    }

    /// 이어진 땅에 아직 쓸 곳을 정하지 않은 재고가 있는가.
    pub(crate) fn has_spare(&self, pool: Pool) -> bool {
        self.spare[pool] >= LOT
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
            for (nth, road) in self.map.roads(here).iter().enumerate() {
                let to = road.to.index();
                let rail = self.rails[self.segments.at(here, nth)];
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

/// 뱃길 하나의 두 칸. 어느 쪽으로 지나든 같은 구간이다.
fn lane(pair: &[ProvinceId]) -> (ProvinceId, ProvinceId) {
    (pair[0].min(pair[1]), pair[0].max(pair[1]))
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
pub(crate) fn length(map: &Map, rail: u8) -> i64 {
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
