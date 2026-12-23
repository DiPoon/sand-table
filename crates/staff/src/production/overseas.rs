//! 바다 건너의 보급(economy.md §8의 "바다 건너"): 재고가 모자란 땅의 항구로, 재고가 남는 다른 땅의 항구에서 보낸다.
//!
//! **육지의 계산이 끝난 다음에, 땅과 땅 사이만 본다.** 어느 칸에 얼마가 모자란지는 `supply.rs`가 이어진 땅마다 이미
//! 셌다. 여기서는 이어진 땅 안의 재고로 채우지 못한 것만 항구까지 나르고, 거기서부터는 다시 육지의 보급이 나눈다. 이어진
//! 땅이 하나뿐인 나라에서는 아무것도 하지 않는다.
//!
//! **많이 잃는 바닷길은 쉰다.** 서버는 적 군함이 있는 바다로도 보내 주고, 거기서 가라앉은 것은 사라진다. 하루 동안
//! 보낸 것의 4분의 1을 넘게 잃으면 그 두 항구 사이로는 하루를 보내지 않는다. 적 군함이 물러났는지는 보내 봐야 안다.

use alloc::collections::{BTreeMap, BinaryHeap};
use alloc::vec;
use alloc::vec::Vec;
use core::cmp::Reverse;

use sim::{ProvinceId, Send, WorkId};
use view::View;

use super::supply::{Lack, Shipping, Supply};
use crate::map::Map;
use crate::supply::{DAY, LOT, Pool, Way};

/// 보낸 것 가운데 이만큼(몇 분의 1)을 넘게 잃으면 쉰다.
const TOO_MUCH: i64 = 4;
/// 땅 하나를 위해 한 번에 거는 보내기의 수.
const MOST_VOYAGES: usize = 4;

/// 한 바닷길로 나른 것: 짐을 실은 항구와 내린 항구 사이다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Crossing {
    pub from: ProvinceId,
    pub to: ProvinceId,
    /// 세기 시작한 틱. 쉬고 있으면 쉬기 시작한 틱이다.
    pub since: u64,
    /// 그때부터 항구를 떠난 양과, 그 가운데 가라앉은 양.
    pub left: i64,
    pub sunk: i64,
    pub resting: bool,
}

/// 보내기가 배에 실리는 항구와 내리는 항구. 바다를 지나지 않으면 `None`이다.
fn ports(map: &Map, path: &[ProvinceId]) -> Option<(ProvinceId, ProvinceId)> {
    let first = path.iter().position(|&p| map.is_sea(p))?;
    let last = path.iter().rposition(|&p| map.is_sea(p))?;
    Some((*path.get(first.checked_sub(1)?)?, *path.get(last + 1)?))
}

impl Supply {
    /// 새 뷰에서, 바닷길마다 지난 틱에 떠난 것과 가라앉은 것을 센다.
    pub(super) fn follow_crossings(&mut self, map: &Map, view: &View) {
        for send in view.sends.iter().filter(|s| s.moved > 0) {
            let Some((from, to)) = ports(map, &send.path) else {
                continue;
            };
            let known = self.crossings.iter();
            let at = known.into_iter().position(|c| (c.from, c.to) == (from, to));
            let at = at.unwrap_or_else(|| {
                self.crossings.push(Crossing {
                    from,
                    to,
                    since: view.tick,
                    left: 0,
                    sunk: 0,
                    resting: false,
                });
                self.crossings.len() - 1
            });
            self.crossings[at].left += send.moved;
            self.crossings[at].sunk += send.lost;
        }
        let tick = view.tick;
        self.crossings
            .retain(|c| tick < c.since.saturating_add(DAY.unsigned_abs()));
        for crossing in self.crossings.iter_mut().filter(|c| !c.resting) {
            if crossing.left >= LOT && crossing.sunk * TOO_MUCH > crossing.left {
                (crossing.resting, crossing.since) = (true, tick);
            }
        }
    }

    /// 이 보내기가 쉬는 바닷길을 지나는가.
    pub(super) fn is_shut(&self, map: &Map, send: &Send) -> bool {
        ports(map, &send.path).is_some_and(|(from, to)| self.rests(from, to))
    }

    fn rests(&self, from: ProvinceId, to: ProvinceId) -> bool {
        let mut crossings = self.crossings.iter();
        crossings.any(|c| c.resting && (c.from, c.to) == (from, to))
    }
}

/// 항구마다, 거기서 다른 해안들로 가는 바닷길. 바다에는 주인이 없어 판이 도는 동안 바뀌지 않으므로, 처음 물을 때 한 번
/// 넓혀 두고 다시 쓴다.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Seaways {
    from: BTreeMap<ProvinceId, Seaway>,
}

/// 항구 하나에서 넓힌 길. 칸마다 바닷길의 길이와, 항구 쪽의 다음 칸이다.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Seaway {
    best: Vec<Option<(i64, ProvinceId)>>,
}

impl Seaways {
    fn to(&mut self, map: &Map, port: ProvinceId) -> &Seaway {
        let new = || Seaway::new(map, port);
        self.from.entry(port).or_insert_with(new)
    }
}

impl Seaway {
    fn new(map: &Map, port: ProvinceId) -> Self {
        let mut best = vec![None; map.provinces.len()];
        best[port.index()] = Some((0, port));
        let mut queue = BinaryHeap::from([Reverse((0, port))]);
        while let Some(Reverse((so_far, here))) = queue.pop() {
            // 다른 해안에 닿으면 거기서 끝난다. 땅을 건너 다시 타지 않는다.
            let ashore = here != port && !map.is_sea(here);
            if ashore || best[here.index()].is_none_or(|(known, _)| known != so_far) {
                continue;
            }
            for lane in map.lanes(here) {
                let total = so_far + lane.cost.unwrap_or(0);
                let known = &mut best[lane.to.index()];
                if known.is_none_or(|(known, _)| total < known) {
                    *known = Some((total, here));
                    queue.push(Reverse((total, lane.to)));
                }
            }
        }
        Self { best }
    }

    fn length(&self, from: ProvinceId) -> Option<i64> {
        self.best[from.index()].map(|(length, _)| length)
    }

    /// `from`의 다음 바다 칸부터 항구까지.
    fn way(&self, from: ProvinceId) -> Vec<ProvinceId> {
        let mut way = Vec::new();
        let mut here = from;
        while let Some((length, next)) = self.best[here.index()] {
            if length == 0 {
                break;
            }
            way.push(next);
            here = next;
        }
        way
    }
}

/// 땅 하나로 오는 바다 보급의 사정.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Passage {
    /// 오는 중이다.
    Coming,
    /// 남는 재고가 있는 땅은 있지만, 거기서 오는 길이 모두 쉰다.
    Resting,
}

impl Shipping<'_, '_> {
    /// 모자란 땅마다 바다 건너에서 보낸다. 가장 많이 모자란 땅부터 본다.
    pub(super) fn cross(
        &mut self,
        supply: &Supply,
        seaways: &mut Seaways,
        stale: impl Fn(&Send) -> bool,
        cells: &mut BTreeMap<ProvinceId, Option<Lack>>,
        works: &mut [(WorkId, Lack)],
    ) {
        if self.unmet.is_empty() {
            return;
        }
        let mut coming: BTreeMap<Pool, i64> = BTreeMap::new();
        for (pool, coming_here) in self.net.pools.iter().zip(&self.net.coming) {
            if let Some(pool) = pool {
                *coming.entry(*pool).or_default() += coming_here;
            }
        }
        let provinces = self.view.provinces.iter().enumerate();
        let provinces = provinces.map(|(index, p)| (ProvinceId::from_index(index), p));
        let harbours: Vec<(ProvinceId, Pool)> = provinces
            .filter(|(at, p)| p.hub > 0 && !self.map.lanes(*at).is_empty())
            .filter_map(|(at, _)| Some((at, self.net.pools[at.index()]?)))
            .collect();
        let mut states: BTreeMap<Pool, Passage> = BTreeMap::new();
        let going = self.view.sends.iter().filter(|s| s.left > 0 && !stale(s));
        let going = going.map(|s| &s.path);
        for path in going.chain(supply.asked.iter().map(|a| &a.path)) {
            if let Some((_, to)) = ports(self.map, path)
                && let Some(pool) = self.net.pools[to.index()]
            {
                states.insert(pool, Passage::Coming);
            }
        }
        let mut wants: Vec<(i64, Pool)> = Vec::new();
        for (pool, unmet) in core::mem::take(&mut self.unmet) {
            let coming = coming.get(&pool).copied().unwrap_or(0);
            let crossed = self.crossed.get(&pool).copied().unwrap_or(0);
            wants.push((unmet - coming - crossed, pool));
        }
        wants.sort_unstable_by_key(|&(missing, pool)| (Reverse(missing), pool));
        for (missing, pool) in wants {
            let state = self.supply_land(pool, missing, &harbours, supply, seaways);
            if let Some(state) = state.or(states.get(&pool).copied()) {
                states.insert(pool, state);
            }
        }
        let explain = |at: ProvinceId, lack: &mut Lack| {
            let state = self.net.pools[at.index()].and_then(|pool| states.get(&pool));
            match (state, &lack) {
                (Some(Passage::Coming), Lack::Empty) => *lack = Lack::Coming,
                (Some(Passage::Resting), Lack::Empty) => *lack = Lack::Raided,
                _ => {}
            }
        };
        for (&at, lack) in cells.iter_mut() {
            if let Some(lack) = lack {
                explain(at, lack);
            }
        }
        for (id, lack) in works {
            if let Some(work) = self.view.faction.works.iter().find(|w| w.id == *id) {
                explain(work.job.sites().0, lack);
            }
        }
    }

    /// 땅 하나에 `missing`만큼을 보낸다. 가장 가까운 두 항구 사이부터 쓴다. 새로 걸었거나 모든 길이 쉬면 그렇다고
    /// 돌려준다.
    fn supply_land(
        &mut self,
        pool: Pool,
        mut missing: i64,
        harbours: &[(ProvinceId, Pool)],
        supply: &Supply,
        seaways: &mut Seaways,
    ) -> Option<Passage> {
        if missing < LOT {
            return None;
        }
        let mut pairs: Vec<(i64, ProvinceId, ProvinceId)> = Vec::new();
        for &(to, _) in harbours.iter().filter(|h| h.1 == pool) {
            let abroad = harbours
                .iter()
                .filter(|h| h.1 != pool && self.net.has_spare(h.1));
            let seaway = seaways.to(self.map, to);
            pairs.extend(abroad.filter_map(|&(from, _)| Some((seaway.length(from)?, from, to))));
        }
        pairs.sort_unstable();
        let open: Vec<_> = pairs
            .iter()
            .filter(|(_, from, to)| !supply.rests(*from, *to))
            .collect();
        if open.is_empty() {
            return (!pairs.is_empty()).then_some(Passage::Resting);
        }
        let mut sent = 0;
        for &&(_, from, to) in &open {
            if missing < LOT || sent == MOST_VOYAGES {
                break;
            }
            if !self.may_send() {
                self.passed.push(to);
                break;
            }
            // 항구에 남은 것이 없으면 그 땅의 안쪽에서 바로 싣고 온다.
            let mut path = match self.net.free[from.index()] >= LOT {
                true => vec![from],
                false => match self.net.nearest_spare(from, false) {
                    Way::Found(path) => path,
                    Way::Narrow | Way::Empty => continue,
                },
            };
            path.extend(seaways.to(self.map, to).way(from));
            let most = missing.min(self.space(to));
            if path.len() > self.map.economy.max_route || most < LOT {
                continue;
            }
            let amount = self.send(path, most);
            missing -= amount;
            *self.crossed.entry(pool).or_default() += amount;
            sent += usize::from(amount > 0);
        }
        (sent > 0).then_some(Passage::Coming)
    }
}
