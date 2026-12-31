//! 바다 건너의 보급(economy.md §8의 "바다 건너"): 재고가 모자란 땅의 항구로, 재고가 남는 다른 땅의 항구에서 보낸다.
//!
//! **육지의 계산이 끝난 다음에, 땅과 땅 사이만 본다.** 어느 칸에 얼마가 모자란지는 `supply.rs`가 이어진 땅마다 이미
//! 셌다. 여기서는 이어진 땅 안의 재고로 채우지 못한 것만 항구까지 나르고, 거기서부터는 다시 육지의 보급이 나눈다. 이어진
//! 땅이 하나뿐인 나라에서는 아무것도 하지 않는다.
//!
//! **많이 잃는 바다는 쉰다.** 서버는 적 군함이 있는 바다로도 보내 주고, 거기서 가라앉은 것은 사라진다. 군함 하나는 견디고
//! 둘부터는 보내지 않는다. 한 칸에 둘이 있으면 그 칸을 지나는 길이 모두 쉬고, 한 척씩 두 칸에 있으면 두 칸을 다 지나는 길만
//! 쉰다. 그 가운데 한 칸만 지나는 길은 군함 하나를 만날 뿐이라 계속 흐른다.
//!
//! - **길에 적 군함이 보이면** 보내 보지 않고도 안다. 막고 서 있는 동안은 보내지 않고, 물러나거나 우리 군함이 함께 서면 바로
//!   잇는다.
//! - **보이지 않는 칸 하나에서 많이 잃으면**([`is_too_much`]) 그 칸이 하루를 쉰다. 그 칸이 보이고 적 군함이 없으면 쉴 까닭이
//!   없어 바로 연다.
//! - **적게 잃으면** 그 칸에 군함 하나가 있다고 보고 잇는다. 하루가 지나거나, 다른 보내기가 거기서 잃지 않고 지나가면 잊는다. 군함
//!   하나도 조금씩 지나가는 것은 모두 가라앉히므로, 그 칸으로는 한 틱에
//!   [`BULK`]씩 지나갈 수 있을 때만 보내고 자투리는 거둔다.
//!
//! **플레이어가 막은 바다로는 보내지 않는다**([`Seaways::forbid`]). 막은 칸을 피해 가장 짧은 길로 돌아가고, 돌아갈 길이 없으면 보내지 않고
//! 어느 항구인지를 알린다([`Supply::severed`]). 보급에만 거는 것이라 사단과 군함은 그대로 지난다.
//!
//! 하루를 쉰 다음에는 [`BULK`]만 보내 보고, 그것이 닿으면 다시 연다. 막힌 바다가 여럿이어도 시험은 나라 전체에서 한
//! 번에 하나이고, 잃으면 반나절([`RETRY`])을 기다려 가장 오래 기다린 곳을 시험한다.

use alloc::collections::{BTreeMap, BTreeSet, BinaryHeap};
use alloc::vec;
use alloc::vec::Vec;
use core::cmp::Reverse;

use sim::{FactionId, Job, ProvinceId, Send, WorkId};
use view::View;

use super::supply::{Lack, Shipping, Supply, missing, soon};
use crate::map::Map;
use crate::supply::{DAY, LOT, Pool, Way, sails};

/// 바닷길의 폭 가운데 이만큼(몇 분의 1)을 넘게 가라앉힐 적 군함이 길에 보이면 보내지 않는다. 성한 군함 하나가 꼭 이만큼이다.
const TOO_MANY: i64 = 4;
/// 적 군함에게 맞는 바다로 한 틱에 적어도 이만큼은 지나가게 한다. 군함 하나(한 틱에 많아야 72)는 다 가라앉히지 못하고 둘은
/// 거의 다 가라앉힌다. 쉬던 바다로 시험 삼아 보내는 양이기도 하다.
const BULK: i64 = 2 * LOT;
/// 시험 삼아 보낸 것을 잃은 다음에 다시 시험하기까지의 틱.
const RETRY: u64 = 12;
/// 땅 하나를 위해 한 번에 거는 보내기의 수.
const MOST_VOYAGES: usize = 4;

/// 하루 안에 보급을 잃은 바다 칸 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Water {
    pub phase: Phase,
    /// 이 단계에 들어선 틱. [`Phase::Raided`]면 마지막으로 잃은 틱이다.
    pub since: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Phase {
    /// 군함 하나가 가라앉힐 만큼 잃었다. 한꺼번에 많이 지나갈 때만 보낸다.
    Raided,
    /// 많이 잃어서 쉰다.
    Resting,
    /// 쉬고 나서, 조금만 보내 본다.
    Trial,
}

impl Water {
    pub(super) fn new(phase: Phase, since: u64) -> Self {
        Self { phase, since }
    }
}

/// 바다 칸 하나에서 한 틱에 잃은 양이 군함 하나의 것보다 많은가.
///
/// 군함 하나는 굴림이 가장 높아도 한 틱에 폭의 3할(240 가운데 72)을 가라앉히고, 둘은 가장 낮아도 4할이다.
fn is_too_much(map: &Map, sunk: i64) -> bool {
    sunk * 10 > map.rules.lane_capacity * 3
}

/// 지난 틱에 지나간 것을 거의 다(4분의 3 넘게) 잃었는가. 조금씩 지나가 군함 하나에게도 그런 것이면 더 보낼 까닭이 없다.
fn is_wasted(send: &Send) -> bool {
    send.lost * 4 > send.moved * 3
}

/// 보이는 바다 칸마다, 거기 선 적 군함들이 한 틱에 가라앉힐 보급의 양. 치지 못하는 칸은 없다.
///
/// 서버의 규칙(rules.md §11.3)대로 두 나라의 군함이 함께 있으면 서로 싸우느라 보급을 치지 못하고, 조직력이 모자란 군함도 치지
/// 못한다. 건너는 사단을 치느라 보급을 놓치는 것은 잠깐이라 세지 않는다.
fn raiders(map: &Map, view: &View, us: FactionId) -> BTreeMap<ProvinceId, i64> {
    let mut ships: BTreeMap<ProvinceId, (FactionId, i64)> = BTreeMap::new();
    let mut contested = BTreeSet::new();
    for d in view.divisions.iter().filter(|d| !d.retreating) {
        let unit = map.unit_type(d.unit_type);
        if !unit.naval {
            continue;
        }
        let fit = i64::from(d.org) * 1000 >= i64::from(unit.max_org) * map.rules.min_advance_org;
        let power = map.rules.raid * i64::from(d.strength) / i64::from(unit.max_strength).max(1);
        let here = ships.entry(d.province).or_insert((d.faction, 0));
        if here.0 != d.faction {
            contested.insert(d.province);
        }
        here.1 += if fit { power } else { 0 };
    }
    ships
        .into_iter()
        .filter(|&(at, (faction, power))| faction != us && !contested.contains(&at) && power > 0)
        .map(|(at, (_, power))| (at, power))
        .collect()
}

impl Supply {
    /// 새 뷰에서, 지난 틱에 바다에서 잃은 것을 본다. 거둘 보내기가 있으면 바로 다시 따진다.
    pub(super) fn follow_waters(&mut self, map: &Map, us: FactionId, view: &View) {
        let tick = view.tick;
        self.raiders = raiders(map, view, us);
        let sunk = &view.faction.sunk;
        for send in view.sends.iter().filter(|s| s.moved > 0) {
            // 닿은 것이 있으면 길의 모든 칸을 지났다.
            let through = send.moved > send.lost;
            for &at in &send.path {
                let loss = sunk.iter().find(|loss| loss.at == at);
                match self.waters.get(&at).map(|w| w.phase) {
                    // 많이 잃었거나, 앞의 칸에서 다 가라앉아 여기는 가 보지도 못했다.
                    Some(Phase::Trial)
                        if loss.map_or(!through, |loss| is_too_much(map, loss.amount)) =>
                    {
                        self.failed = Some(tick);
                    }
                    Some(Phase::Trial) => {
                        self.waters.remove(&at);
                    }
                    // 거기서 잃은 것이 없으면 이제 군함이 없다.
                    Some(Phase::Raided) if through && loss.is_none() => {
                        self.waters.remove(&at);
                    }
                    _ => {}
                }
            }
        }
        for loss in sunk {
            let heavy = is_too_much(map, loss.amount);
            if heavy || !(self.is_in(loss.at, Phase::Resting) || self.is_in(loss.at, Phase::Trial))
            {
                let phase = if heavy { Phase::Resting } else { Phase::Raided };
                self.waters.insert(loss.at, Water::new(phase, tick));
            }
        }
        let day = DAY.unsigned_abs();
        let raiders = &self.raiders;
        self.waters.retain(|&at, water| {
            let old = tick >= water.since.saturating_add(day);
            if old && water.phase == Phase::Raided {
                return false;
            }
            if old && water.phase == Phase::Resting {
                *water = Water::new(Phase::Trial, tick);
            }
            !view.provinces[at.index()].visible || raiders.contains_key(&at)
        });
        let going = view.sends.iter().filter(|s| s.left > 0);
        if going.into_iter().any(|s| self.is_hopeless(map, s)) {
            self.judged = None;
        }
    }

    /// 이 길에서 적 군함이 보이는 바다.
    fn raiders_on(&self, path: &[ProvinceId]) -> impl Iterator<Item = ProvinceId> {
        let raided = |at: &ProvinceId| self.raiders.contains_key(at);
        path.iter().copied().filter(raided)
    }

    /// 내 보급이 위험한 바다: 지난 하루에 잃은 바다와, 보내고 있거나 보내려던 길에 적 군함이 보이는 바다. 막은 바다는
    /// 뺀다.
    pub(crate) fn troubled(&self, view: &View, forbidden: &[ProvinceId]) -> BTreeSet<ProvinceId> {
        let going = view.sends.iter().filter(|send| send.left > 0);
        // 시험할 차례를 기다리는 바다는 잃은 지 하루가 넘었다.
        let lost = self.waters.iter().filter(|(_, w)| w.phase != Phase::Trial);
        let mut troubled: BTreeSet<_> = lost.map(|(&at, _)| at).collect();
        troubled.extend(going.flat_map(|send| self.raiders_on(&send.path)));
        let barred = self.barred.iter().copied();
        troubled.extend(barred.filter(|at| self.raiders.contains_key(at)));
        // 플레이어가 막은 바다로는 이제 보급이 지나지 않는다.
        troubled.retain(|at| forbidden.binary_search(at).is_err());
        troubled
    }

    fn is_in(&self, at: ProvinceId, phase: Phase) -> bool {
        self.waters.get(&at).is_some_and(|w| w.phase == phase)
    }

    /// 걸어 둔 보내기가 바다에서 버려지는가. 길이 막혔거나, 지나가는 것을 거의 다 잃고 있다.
    pub(super) fn is_hopeless(&self, map: &Map, send: &Send) -> bool {
        is_wasted(send) || self.is_shut(map, &send.path)
    }

    /// 이 길에서 적 군함에게 맞을 것으로 보는가. 그러면 한꺼번에 보내야 한다.
    fn is_raided(&self, map: &Map, path: &[ProvinceId]) -> bool {
        self.raid_on(map, path) > 0
    }

    /// 이 길의 적 군함들이 한 틱에 가라앉힐 양. 보이지 않아도 지난 하루에 적게 잃은 칸에는 군함이 하나씩 있다고 본다.
    fn raid_on(&self, map: &Map, path: &[ProvinceId]) -> i64 {
        let unseen = |at| self.is_in(at, Phase::Raided).then_some(map.rules.raid);
        path.iter()
            .filter_map(|&at| self.raiders.get(&at).copied().or_else(|| unseen(at)))
            .sum()
    }

    /// 이 길이 쉬는 바다를 지나거나, 지나는 칸들의 적 군함을 더하면 둘이 넘는가.
    pub(super) fn is_shut(&self, map: &Map, path: &[ProvinceId]) -> bool {
        let resting = |at: &ProvinceId| self.is_in(*at, Phase::Resting);
        path.iter().any(resting) || is_heavy(map, self.raid_on(map, path))
    }

    /// 첫 항구의 공사로 보낼 수 없는 길인가. 조금씩 가는 것은 군함 하나가 다 가라앉힌다.
    fn is_closed(&self, map: &Map, path: &[ProvinceId]) -> bool {
        self.is_shut(map, path) || self.is_raided(map, path)
    }

    /// 이 길이 시험 삼아 보내 볼 바다를 지나면, 거기가 시험할 차례가 된 틱.
    fn trial(&self, path: &[ProvinceId]) -> Option<u64> {
        let waters = path.iter().filter_map(|at| self.waters.get(at));
        let trials = waters.filter(|w| w.phase == Phase::Trial);
        trials.map(|w| w.since).max()
    }

    /// 지금 시험해 봐도 되는가.
    fn may_try(&self, tick: u64) -> bool {
        self.failed
            .is_none_or(|failed| tick >= failed.saturating_add(RETRY))
    }
}

/// 한 틱에 이만큼 가라앉힐 군함들이 바닷길을 막은 것인가. 성한 하나는 아니고 둘부터다.
fn is_heavy(map: &Map, power: i64) -> bool {
    power * TOO_MANY > map.rules.lane_capacity
}

/// 항구마다, 거기서 다른 해안들로 가는 바닷길. 바다에는 주인이 없어 막은 칸이 달라질 때만 바뀌므로, 처음 물을 때 한 번 넓혀
/// 두고 다시 쓴다.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Seaways {
    /// 플레이어가 보급을 막은 바다. 번호 순.
    forbidden: Vec<ProvinceId>,
    from: BTreeMap<ProvinceId, Seaway>,
    /// 막은 칸이 없다면 갔을 길. 막아서 끊긴 것인지를 가릴 때만 넓힌다.
    unbound: BTreeMap<ProvinceId, Seaway>,
}

/// 항구 하나에서 넓힌 길. 칸마다 바닷길의 길이와, 항구 쪽의 다음 칸이다.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Seaway {
    best: Vec<Option<(i64, ProvinceId)>>,
}

impl Seaways {
    fn to(&mut self, map: &Map, port: ProvinceId) -> &Seaway {
        let new = || Seaway::new(map, port, &self.forbidden);
        self.from.entry(port).or_insert_with(new)
    }

    pub(crate) fn forbidden(&self) -> &[ProvinceId] {
        &self.forbidden
    }

    /// 이 바다들로 보급을 보내지 않거나, 다시 보낸다.
    pub(crate) fn forbid(&mut self, waters: &[ProvinceId], on: bool) {
        let mut forbidden: BTreeSet<_> = self.forbidden.iter().copied().collect();
        for at in waters {
            if on {
                forbidden.insert(*at);
            } else {
                forbidden.remove(at);
            }
        }
        self.forbidden = forbidden.into_iter().collect();
        self.from.clear();
    }

    /// 막은 바다를 지나는 길인가.
    pub(super) fn is_forbidden(&self, path: &[ProvinceId]) -> bool {
        path.iter()
            .any(|at| self.forbidden.binary_search(at).is_ok())
    }

    /// `from`에서 이 항구까지의 길이. 막은 바다를 돌아가는 길이 서버가 받는 것보다 길어지면 길이 없는 것이다.
    fn length(&mut self, map: &Map, port: ProvinceId, from: ProvinceId) -> Option<i64> {
        // 막은 바다가 없으면 재지 않는다. 가장 짧은 길도 너무 길 때 어떻게 할지는 전과 같다.
        let free = self.forbidden.is_empty();
        let seaway = self.to(map, port);
        let length = seaway.length(from)?;
        (free || seaway.way(from).len() < map.economy.max_route).then_some(length)
    }

    /// 막은 바다만 아니면 `from`에서 이 항구로 갈 수 있는가. 다 풀어도 서버가 받는 것보다 긴 길은, 막아서 끊긴 것이 아니다.
    fn is_severed(&mut self, map: &Map, port: ProvinceId, from: ProvinceId) -> bool {
        if self.forbidden.is_empty() || self.length(map, port, from).is_some() {
            return false;
        }
        let way = self.unbound(map, port).way(from).len();
        way > 0 && way < map.economy.max_route
    }

    fn unbound(&mut self, map: &Map, port: ProvinceId) -> &Seaway {
        let new = || Seaway::new(map, port, &[]);
        self.unbound.entry(port).or_insert_with(new)
    }
}

impl Seaway {
    fn new(map: &Map, port: ProvinceId, forbidden: &[ProvinceId]) -> Self {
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
                if forbidden.binary_search(&lane.to).is_ok() {
                    continue;
                }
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

/// 쉬던 바다로 시험 삼아 보내 볼 것.
pub(super) struct Trial {
    /// 시험할 차례가 된 틱.
    since: u64,
    path: Vec<ProvinceId>,
    /// 항구에 시험할 만큼이 없을 때 거기 모을 양.
    gather: i64,
    pool: Pool,
}

/// 항구가 하나도 없는 땅의 해안에 짓고 있는 허브. 서버는 공사가 받는 만큼을 배에서 바로 내려 준다(rules.md §11.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Quay {
    work: WorkId,
    at: ProvinceId,
    /// 땅에서 얻지 못해 배로 더 와야 할 양. 이미 배로 오고 있는 것은 빼지 않았다.
    missing: i64,
    /// 땅에서 얻은 양. 서버의 공사는 이것부터 쓰고, 그동안 배는 내리지 못하고 서 있다.
    by_land: i64,
    /// 배가 올 수 있는가. 길이 모두 막혔고 내리고 있는 배도 없으면 아니다.
    pub open: bool,
}

/// 땅 하나로 오는 바다 보급의 사정.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Passage {
    /// 오는 중이다.
    Coming,
    /// 남는 재고가 있는 땅은 있지만, 거기서 오는 길이 모두 쉰다.
    Resting,
    /// 남는 재고가 있는 땅은 있지만, 플레이어가 막은 바다를 지나지 않고는 오지 못한다.
    Forbidden,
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
        self.found_ports(supply, seaways, &stale, works);
        if self.unmet.is_empty() {
            return;
        }
        let mut coming: BTreeMap<Pool, i64> = BTreeMap::new();
        for (index, coming_here) in self.net.coming.iter().enumerate() {
            if let Some(pool) = self.net.shore(ProvinceId::from_index(index)) {
                *coming.entry(pool).or_default() += coming_here;
            }
        }
        let harbours = self.harbours();
        let mut states: BTreeMap<Pool, Passage> = BTreeMap::new();
        let going = self.view.sends.iter().filter(|s| s.left > 0 && !stale(s));
        let going = going.map(|s| &s.path);
        for path in going.chain(supply.asked.iter().map(|a| &a.path)) {
            // 첫 항구를 짓는 데로 가는 것은 그 땅의 다른 곳에 쓰이지 않는다.
            if sails(self.map, path)
                && let Some(&to) = path.last()
                && self.view.provinces[to.index()].hub > 0
                && let Some(pool) = self.net.shore(to)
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
            // 방금 앞의 차례에서 건 것도 오고 있는 것이다.
            let coming = states.get(&pool) == Some(&Passage::Coming)
                || self.crossed.get(&pool).is_some_and(|sent| *sent > 0);
            let state = self.supply_land(pool, missing, coming, &harbours, supply, seaways);
            if let Some(state) = state.or(states.get(&pool).copied()) {
                states.insert(pool, state);
            }
        }
        self.probe();
        let explain = |at: ProvinceId, lack: &mut Lack| {
            let state = self.net.shore(at).and_then(|pool| states.get(&pool));
            // 땅으로 끊긴 곳에도 배가 닿는 데가 있다: 포위된 채 싸우는 항구다.
            if matches!(lack, Lack::Empty | Lack::Cut) {
                *lack = match state {
                    Some(Passage::Coming) => Lack::Coming,
                    Some(Passage::Resting) => Lack::Raided,
                    Some(Passage::Forbidden) => Lack::Forbidden,
                    None => *lack,
                };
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

    /// 우리 항구와, 그것이 있는 이어진 땅([`Net::shore`]). 싸우는 항구도 든다: 배가 떠나지는 못해도 내린다.
    fn harbours(&self) -> Vec<(ProvinceId, Pool)> {
        let provinces = self.view.provinces.iter().enumerate();
        let provinces = provinces.map(|(index, p)| (ProvinceId::from_index(index), p));
        provinces
            .filter(|(at, p)| p.hub > 0 && self.map.is_harbor(*at))
            .filter_map(|(at, _)| Some((at, self.net.shore(at)?)))
            .collect()
    }

    /// 첫 항구를 짓고 있는 해안마다, 거기로 배가 올 수 있는가. 바다로 이어진 우리 항구가 다른 땅에 있을 때만 적는다: 없으면
    /// 올 배도 없어 여느 공사다. 그 땅에 항구가 하나라도 있어도 여느 공사다: 거기로 내린 것을 땅으로 나른다.
    pub(super) fn landings(
        &self,
        supply: &Supply,
        seaways: &mut Seaways,
    ) -> BTreeMap<ProvinceId, bool> {
        let mut landings = BTreeMap::new();
        let shore = |work: &sim::Work| match work.job {
            Job::Hub { at, .. } => {
                let first = self.view.provinces[at.index()].hub == 0 && self.map.is_harbor(at);
                first.then_some(at)
            }
            _ => None,
        };
        let shores: BTreeSet<_> = self.view.faction.works.iter().filter_map(shore).collect();
        if shores.is_empty() {
            return landings;
        }
        let harbours = self.harbours();
        for at in shores {
            let Some(pool) = self.net.pools[at.index()] else {
                continue;
            };
            if harbours.iter().any(|h| h.1 == pool) {
                continue;
            }
            // 막은 바다 때문에 끊긴 것도 배를 기다리는 공사다. 풀면 이어진다.
            let ways = harbours.iter().filter_map(|&(from, _)| {
                if seaways.length(self.map, at, from).is_some() {
                    return Some(Some(seaways.to(self.map, at).way(from)));
                }
                seaways.is_severed(self.map, at, from).then_some(None)
            });
            let mut open = ways.map(|way| way.is_some_and(|way| !supply.is_closed(self.map, &way)));
            // 조금씩 잃어도 내리고 있는 배가 있으면 그것이 다 내릴 때까지는 열린 것이다.
            let to_here = |s: &&Send| s.path.last() == Some(&at) && sails(self.map, &s.path);
            let mut ships = self.view.sends.iter().filter(to_here);
            let landing = ships.any(|s| s.left > 0 && s.moved > s.lost);
            if let Some(first) = open.next() {
                landings.insert(at, landing || first || open.any(|open| open));
            }
        }
        landings
    }

    /// 이 일이 [`Quay`]인가.
    pub(super) fn quay(&self, work: &sim::Work, want: i64, by_land: i64) -> Option<Quay> {
        let Job::Hub { at, .. } = work.job else {
            return None;
        };
        let open = *self.landings.get(&at)?;
        let province = &self.view.provinces[at.index()];
        // 첫 레벨이 서면 항구가 된다. 그다음 레벨의 몫은 여느 바다 보급이 나른다.
        let work_done = province.own.map_or(0, |own| own.hub_work);
        let first = self.map.economy.hub_cost.first().copied().unwrap_or(0) - work_done;
        let missing = want.min(first) - by_land;
        (missing > 0).then_some(Quay {
            work: work.id,
            at,
            missing,
            by_land,
            open,
        })
    }

    /// 첫 항구를 짓는 해안마다, 가장 가까운 항구에서 공사의 몫을 보낸다.
    ///
    /// 공사가 한 틱에 받는 양은 군함 하나가 다 가라앉힌다. 그래서 적 군함이 있거나 얼마 전에 잃은 바다로는 보내지 않는다.
    fn found_ports(
        &mut self,
        supply: &Supply,
        seaways: &mut Seaways,
        stale: &impl Fn(&Send) -> bool,
        works: &mut [(WorkId, Lack)],
    ) {
        if self.quays.is_empty() {
            return;
        }
        let harbours = self.harbours();
        for quay in core::mem::take(&mut self.quays) {
            let going = self.view.sends.iter().filter(|s| !stale(s));
            let going = going.map(|s| (&s.path, s.left.min(self.fed(s, stale))));
            let going = going.chain(supply.asked.iter().map(|a| (&a.path, a.amount)));
            let going = going.chain(self.sends.iter().map(|(path, amount)| (path, *amount)));
            let bound = going.filter(|(path, _)| path.last() == Some(&quay.at));
            let coming: i64 = bound.map(|(_, amount)| amount).sum();
            let missing = quay.missing - coming;
            let mut passage = (coming > 0).then_some(Lack::Coming);
            // 공사는 한 틱에 조금씩만 받는다. 앞의 것이 반나절 치도 남지 않았을 때 다음 것을 건다: 일찍 걸면 서서 기다리다 거둬진다.
            if missing > 0 && coming + quay.by_land < self.map.economy.hub_pace * DAY / 2 {
                passage = self
                    .found_port(quay.at, missing, coming > 0, &harbours, supply, seaways)
                    .or(passage);
            }
            let here = works.iter_mut().find(|w| w.0 == quay.work);
            if let (Some((_, lack)), Some(passage)) = (here, passage) {
                *lack = passage;
            }
        }
    }

    /// 이 배가 실을 수 있다고 볼 양: 떠나는 항구에 있거나 이 배보다 먼저 걸려 거기로 오는 것에서, 남이 먼저 가져갈 것을 뺀다.
    ///
    /// 서버는 항구에 닿은 것을 거기 선 사단에게 먼저 주고, 나머지를 번호 순으로 싣는다. 짝으로 건 것이라도 앞선 배가 실어 가고
    /// 나면 이 배는 빈 항구에 서 있는다. 그런 배까지 오고 있는 것으로 세면 모자란 것을 다시 걸지 못한다.
    fn fed(&self, ship: &Send, stale: &impl Fn(&Send) -> bool) -> i64 {
        let from = ship.from();
        let ahead = self.view.sends.iter();
        let ahead = ahead.filter(|s| s.id < ship.id && !stale(s));
        let into = ahead.clone().filter(|s| s.to() == from).map(|s| s.left);
        let out = ahead.filter(|s| s.from() == from).map(|s| s.left);
        let troops = self.view.divisions.iter();
        let troops = troops.filter(|d| d.province == from && d.own.is_some());
        let eaten = troops.map(|d| missing(self.map, d));
        let factory = self.view.provinces[from.index()].factory;
        let comes = self.stock(from) + soon(self.map, factory) + into.sum::<i64>();
        (comes - eaten.sum::<i64>() - out.sum::<i64>()).max(0)
    }

    /// 해안 하나로 보낸다. 공사가 어떻게 되고 있는지를 돌려준다. 바다로 이어진 항구가 없으면 할 말이 없다.
    fn found_port(
        &mut self,
        to: ProvinceId,
        missing: i64,
        coming: bool,
        harbours: &[(ProvinceId, Pool)],
        supply: &Supply,
        seaways: &mut Seaways,
    ) -> Option<Lack> {
        let reached = harbours
            .iter()
            .filter_map(|&(from, pool)| Some((seaways.length(self.map, to, from)?, from, pool)));
        let mut froms: Vec<_> = reached.collect();
        // 이어진 항구가 있으면, 못 보내는 까닭은 길이 아니라 재고다. 다만 재고가 막은 바다 너머에 있으면 막은 것이 까닭이다.
        // 오고 있는 것이 있으면 그것을 말하면 된다.
        let mut why = (!coming && !froms.is_empty()).then_some(Lack::Empty);
        froms.retain(|f| self.net.has_spare(f.2));
        let severed = |&(from, pool): &(ProvinceId, Pool)| {
            (why.is_none() || self.net.has_spare(pool)) && seaways.is_severed(self.map, to, from)
        };
        // 조금이라도 오고 있으면 끊긴 것이 아니다.
        if !coming && froms.is_empty() && harbours.iter().any(severed) {
            self.severed.insert(to);
            return Some(Lack::Forbidden);
        }
        froms.sort_unstable();
        let mut shut = false;
        for (_, from, _) in froms {
            let way = seaways.to(self.map, to).way(from);
            let untried = supply.trial(&way).is_some()
                && (!supply.may_try(self.view.tick) || self.is_trying(supply));
            self.barred.extend(supply.raiders_on(&way));
            if supply.is_closed(self.map, &way) || untried {
                shut = true;
                continue;
            }
            if !self.may_send() {
                self.passed.push(to);
                return Some(Lack::Waiting);
            }
            let sea = [vec![from], way].concat();
            if sea.len() > self.map.economy.max_route {
                continue;
            }
            let sent = if self.net.free[from.index()] >= LOT {
                self.send(sea, missing)
            } else {
                match self.net.nearest_spare(from, false) {
                    Way::Found(land) => self.relay(land, sea, missing),
                    Way::Narrow => 0,
                    Way::Empty => continue,
                }
            };
            if sent > 0 {
                self.net.bound[to.index()] -= sent; // 칸의 재고가 되지 않는다
                return Some(Lack::Coming);
            }
            why = Some(Lack::Narrow);
        }
        if shut {
            self.shut.insert(to);
            return Some(Lack::Raided);
        }
        why
    }

    /// 땅 하나에 `missing`만큼을 보낸다. `coming`이면 이미 오고 있는 것이 있다. 가장 가까운 두 항구 사이부터 쓴다.
    /// 새로 걸었거나 모든 길이 막혔으면 그렇다고 돌려준다.
    fn supply_land(
        &mut self,
        pool: Pool,
        mut missing: i64,
        coming: bool,
        harbours: &[(ProvinceId, Pool)],
        supply: &Supply,
        seaways: &mut Seaways,
    ) -> Option<Passage> {
        if missing < LOT {
            return None;
        }
        let mut pairs: Vec<(i64, ProvinceId, ProvinceId)> = Vec::new();
        let mut severed: Vec<ProvinceId> = Vec::new();
        for &(to, _) in harbours.iter().filter(|h| h.1 == pool) {
            let abroad = harbours
                .iter()
                .filter(|h| h.1 != pool && self.net.has_spare(h.1));
            for &(from, _) in abroad {
                if let Some(length) = seaways.length(self.map, to, from) {
                    pairs.push((length, from, to));
                } else if seaways.is_severed(self.map, to, from) {
                    severed.push(to);
                }
            }
        }
        // 조금이라도 오고 있으면 끊긴 것이 아니다.
        if !coming && pairs.is_empty() && !severed.is_empty() {
            self.severed.extend(severed);
            return Some(Passage::Forbidden);
        }
        pairs.sort_unstable();
        let (mut sent, mut open, mut gathering) = (0, false, None);
        // 모인 것이 다음에 떠날 두 항구. 땅마다 하나만 알린다: 배는 늘 앞의 짝이 가져간다.
        let mut next = None;
        for &(_, from, to) in &pairs {
            if missing < LOT || sent == MOST_VOYAGES {
                break;
            }
            let way = seaways.to(self.map, to).way(from);
            self.barred.extend(supply.raiders_on(&way));
            if supply.is_shut(self.map, &way) {
                continue;
            }
            // 시험하는 동안에는 아직 막힌 것이다.
            let trial = supply.trial(&way);
            open |= trial.is_none();
            if trial.is_some() && (!supply.may_try(self.view.tick) || self.is_trying(supply)) {
                continue;
            }
            if trial.is_none() && !self.may_send() {
                self.passed.push(to);
                break;
            }
            let mut most = missing.min(self.space(to));
            let sea = [vec![from], way].concat();
            if sea.len() > self.map.economy.max_route {
                continue;
            }
            // 모자란 것이 그보다 적어도 이만큼 보낸다.
            let whole = most.max(self.bulk()).min(self.space(to));
            if let Some(since) = trial {
                // 시험은 모든 땅을 본 다음에 하나만 고른다([`Shipping::probe`]).
                if !self.is_thin(&sea, whole) {
                    self.trials.push(Trial {
                        since,
                        path: sea,
                        gather: whole,
                        pool,
                    });
                }
                continue;
            }
            let mut inland = None;
            let raided = supply.is_raided(self.map, &sea);
            if raided {
                most = whole;
                if self.is_loaded(from) {
                    // 지금 쌓여 있는 것만 싣는다: 앞으로 만들 것은 조금씩 따라가다 가라앉는다.
                    most = most.min(self.net.in_hand(from));
                } else if gathering.is_some_and(|at| at != from) {
                    continue; // 땅 하나를 위해서는 항구 하나에만 모은다
                } else {
                    let here = self.gathered(from);
                    match self.net.nearest_spare(from, false) {
                        // 한 틱에 넉넉히 들어올 길이면 모으지 않는다: 닿는 대로 실어도 한꺼번에 나간다.
                        Way::Found(land) if self.is_steady(&land) => {
                            most = most.min(self.net.in_hand(land[0]));
                            inland = Some(land);
                        }
                        _ => {
                            if self.gather_at(from, whole, here) {
                                gathering = Some(from);
                                // 다른 배가 이미 떠났으면 이 배는 떠나지 않을 수도 있다.
                                if sent == 0 && next.is_none() && !self.is_thin(&sea, whole) {
                                    next = Some((from, to));
                                }
                            }
                            continue;
                        }
                    }
                }
                if self.is_thin(&sea, most) {
                    continue;
                }
            } else if self.net.free[from.index()] < LOT {
                // 항구에 남은 것이 없으면 그 땅의 안쪽에서 항구로 가져오면서 싣는다.
                match self.net.nearest_spare(from, false) {
                    Way::Found(path) => inland = Some(path),
                    Way::Narrow | Way::Empty => continue,
                }
            }
            if most < LOT {
                continue;
            }
            let in_bursts = raided && inland.is_none();
            let amount = match inland {
                Some(land) => self.relay(land, sea, most),
                None => self.send(sea, most),
            };
            missing -= amount;
            // 이것이 한꺼번에 떠나고 나면, 같은 두 항구 사이의 다음 배가 다시 쌓이기를 기다린다.
            if sent == 0 && amount > 0 {
                next = (in_bursts && missing >= LOT).then_some((from, to));
            }
            *self.crossed.entry(pool).or_default() += amount;
            sent += usize::from(amount > 0);
        }
        if let Some(next) = next {
            // 전선을 채우려고 한 번 더 볼 때에도 먼저 적은 것을 남긴다.
            self.gathering.entry(pool).or_insert(next);
        }
        if !open && !pairs.is_empty() {
            self.shut.extend(pairs.iter().map(|pair| pair.2));
            return Some(Passage::Resting);
        }
        // 항구에 모으는 것도 보내는 중이다.
        (sent > 0 || gathering.is_some()).then_some(Passage::Coming)
    }

    /// 적 군함에게 맞는 바다로 한꺼번에 나갈 만큼이 항구에 쌓였는가.
    fn is_loaded(&self, port: ProvinceId) -> bool {
        self.net.in_hand(port) >= self.bulk()
    }

    /// 항구에 있거나 오고 있는 것 가운데 아무도 쓰지 않을 것을, 모으는 몫으로 떼어 둔다. 항구의 사단과 일이 쓸 것까지 세면, 그것을
    /// 다 써 버린 뒤에도 모은 줄 알고 영영 떠나지 못한다.
    fn gathered(&mut self, port: ProvinceId) -> i64 {
        self.net.take(port, i64::MAX) + self.net.claim(port, i64::MAX)
    }

    /// 이 길로 항구에 닿는 대로 실어도, 적 군함에게 맞는 바다로 한꺼번에 나갈 만큼씩 되는가.
    fn is_steady(&self, land: &[ProvinceId]) -> bool {
        self.net.in_hand(land[0]) >= self.bulk() && !self.is_thin(land, i64::MAX)
    }

    /// 적 군함에게 맞는 바다로 나갈 것을 안쪽에서 항구로 `most`까지 모은다. `here`는 이미 모인 몫이다([`Self::gathered`]).
    /// 떠날 만큼 모였거나 모으러 보냈으면 참이다.
    fn gather_at(&mut self, port: ProvinceId, most: i64, here: i64) -> bool {
        let short = (most - here).max(LOT).min(self.space(port)); // 조금만 모자라도 가장 작은 보내기로 채운다
        let sent = here < most
            && short >= LOT
            && self.may_send()
            && match self.net.nearest_spare(port, false) {
                Way::Found(path) => self.send(path, short) > 0,
                Way::Narrow | Way::Empty => false,
            };
        sent || here >= self.bulk()
    }

    /// 이 길로 나가는 것이 적 군함 하나에게도 다 가라앉을 만큼 적은가.
    fn is_thin(&self, path: &[ProvinceId], most: i64) -> bool {
        most.min(self.pace(path)) < self.bulk()
    }

    /// 적 군함에게 맞는 바다로 한 틱에 지나가야 하는 양. 바닷길이 그보다 좁으면 그 폭이다.
    fn bulk(&self) -> i64 {
        BULK.min(self.map.rules.lane_capacity)
    }

    /// 이 길로 한 틱에 지나갈 수 있는 양. 가장 좁은 구간의 폭이다.
    fn pace(&self, path: &[ProvinceId]) -> i64 {
        let pairs = path.windows(2);
        let widths = pairs.map(|pair| self.net.width(pair[0], pair[1]));
        widths.min().unwrap_or(0)
    }

    /// 시험 삼아 보낸 것이 이미 걸려 있거나, 이번에 걸었는가.
    fn is_trying(&self, supply: &Supply) -> bool {
        let going = self.view.sends.iter().filter(|s| s.left > 0);
        let going = going.map(|s| &s.path);
        let going = going.chain(supply.asked.iter().map(|a| &a.path));
        let mut going = going.chain(self.sends.iter().map(|(path, _)| path));
        going.any(|path| supply.trial(path).is_some())
    }

    /// 쉬고 난 곳 가운데 가장 오래 기다린 하나로 조금 보내 본다. 가까운 곳부터 고르면 그곳만 되풀이해 시험하고, 먼 곳이 열린 것은
    /// 끝내 모른다. 시험할 만큼이 쌓인 항구가 없으면, 다른 땅이 가져가고 남은 것으로 한 곳에 모은다.
    fn probe(&mut self) {
        let mut trials = core::mem::take(&mut self.trials);
        trials.sort_by_key(|t| t.since); // 같으면 본 차례로 남는다
        let bulk = self.bulk();
        for Trial { path, pool, .. } in &trials {
            if self.may_send() && self.is_loaded(path[0]) {
                *self.crossed.entry(*pool).or_default() += self.send(path.clone(), bulk);
                return;
            }
        }
        for Trial { path, gather, .. } in trials {
            let here = self.gathered(path[0]);
            if self.gather_at(path[0], gather, here) {
                return;
            }
        }
    }
}
