//! 바닷길 지키기(operations.md §5.9): 함대가 제자리에 서 있다가, 가까운 바다에서 내 보급이나 해안이 위험하면 나섰다 돌아온다.
//!
//! 걸어 둔 명령이지만 서버가 받는 것은 군함마다의 이동뿐이다. 새 뷰를 볼 때마다 [`Desk::patrol`]이 함대마다 갈 바다 하나를 정하고,
//! 거기로 가고 있지 않은 군함만 보낸다. 가고 있는 군함에는 다시 내지 않으므로, 뷰가 늦어도 같은 이동을 되풀이하지 않는다.

use alloc::collections::{BTreeSet, VecDeque};
use alloc::vec::Vec;

use sim::{DivisionId, ProvinceId};
use view::{DivisionView, View};

use crate::desk::{Desk, org_permille};
use crate::fleets::Fleet;
use crate::map::Map;
use crate::order::Refusal;
use crate::path::Pathfinder;

/// 제자리에서 바다로 이만큼의 칸 안에서 생긴 일에만 나선다.
pub const WATCH_REACH: u32 = 12;
/// 적의 사단을 실은 배가 내 땅에서 바다로 이만큼의 칸 안에 보이면 나선다.
const NEAR_SHORE: u32 = 2;
/// 나선 바다에 이만큼의 틱 동안 적이 보이지 않으면 제자리로 돌아간다.
const QUIET: u64 = 6;
/// 더 센 적을 보고 돌아선 바다로는 이만큼의 틱(사흘) 동안 다시 가지 않는다. 열두 칸을 오가는 데 이틀이 넘어, 하루면 돌아오자마자 또 간다.
const WARY: u64 = 72;
/// 조직력이 최대의 이만큼(‰) 아래로 떨어진 군함은 지쳤다.
const WORN: i64 = 250;
/// 쉬는 군함은 이만큼(‰)을 되찾으면 다시 나선다.
const RESTED: i64 = 750;

/// 함대에 걸어 둔 지키기.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Watch {
    /// 제자리. 바다 칸이다.
    pub home: ProvinceId,
    /// 나서 있으면 그 일. 없으면 제자리에 있거나 돌아가는 중이다.
    pub out: Option<Sortie>,
    /// 지쳐서 쉬는 군함. 제자리로 돌아가 있고, 되찾을 때까지 나서지 않는다. 번호 순이다.
    pub resting: Vec<DivisionId>,
    /// 적이 우리보다 세서 가지 않기로 한 바다와 그렇게 정한 틱. 칸 번호 순이다. 사흘이 지나거나 약해진 것이 보이면 지운다.
    pub outmatched: Vec<(ProvinceId, u64)>,
    /// 마지막으로 나섰던 바다. 거기로 가고 있는 군함은 지키기가 보낸 것이라 돌려세운다. 다른 데로 가고 있으면 플레이어가 보낸 것이다.
    pub(crate) bound: Option<ProvinceId>,
}

/// 나서서 하는 일 하나.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sortie {
    /// 가는 바다.
    pub at: ProvinceId,
    /// 막으러 가는 적의 사단. 내 땅 가까이에 있는 동안은 그것을 따라 `at`을 옮긴다.
    pub(crate) transport: Option<DivisionId>,
    /// 거기 가서, 적이 없는 것을 보기 시작한 틱.
    pub(crate) quiet: Option<u64>,
}

impl Watch {
    pub(crate) fn at(home: ProvinceId) -> Self {
        Self {
            home,
            out: None,
            resting: Vec::new(),
            outmatched: Vec::new(),
            bound: None,
        }
    }

    /// 제자리를 옮긴다. 하던 일은 그만둔다.
    pub(crate) fn settle(&mut self, home: ProvinceId) {
        let resting = core::mem::take(&mut self.resting);
        *self = Self::at(home);
        self.resting = resting;
    }

    fn give_up(&mut self, at: ProvinceId, tick: u64) {
        self.out = None;
        if let Err(i) = self.outmatched.binary_search_by_key(&at, |&(p, _)| p) {
            self.outmatched.insert(i, (at, tick));
        }
    }

    fn is_outmatched(&self, at: ProvinceId) -> bool {
        self.outmatched.iter().any(|&(p, _)| p == at)
    }
}

/// 군함 여럿의 힘. 병력의 합과 조직력의 합을 곱한다: 병력이 주는 피해이고 조직력이 버티는 시간이라, 수가 두 배면 네 배 세다.
fn might(ships: impl Iterator<Item = (i32, i32)>) -> i128 {
    let sum = ships.fold((0, 0), |sum, (strength, org)| {
        (sum.0 + i128::from(strength), sum.1 + i128::from(org))
    });
    sum.0 * sum.1
}

/// 새 뷰에서 지키기가 보는 것.
struct Lookout<'a> {
    map: &'a Map,
    view: &'a View,
}

impl Lookout<'_> {
    fn hostile(&self) -> impl Iterator<Item = &DivisionView> {
        let there = self.view.divisions.iter();
        there.filter(|d| d.own.is_none() && !d.retreating && self.map.is_sea(d.province))
    }

    fn is_ship(&self, d: &DivisionView) -> bool {
        self.map.unit_type(d.unit_type).naval
    }

    /// 이 바다에 보이는 적 군함의 힘.
    fn might_at(&self, at: ProvinceId) -> i128 {
        let ships = self.hostile().filter(|d| d.province == at);
        might(
            ships
                .filter(|d| self.is_ship(d))
                .map(|d| (d.strength, d.org)),
        )
    }

    /// `from`에서 바다로 `most`칸 안의 바다와 그 거리. 가까운 것부터다.
    fn seas(&self, from: ProvinceId, most: u32) -> Vec<(ProvinceId, u32)> {
        let mut seen = BTreeSet::from([from]);
        let mut queue = VecDeque::from([(from, 0)]);
        let mut seas = Vec::new();
        while let Some((at, far)) = queue.pop_front() {
            seas.push((at, far));
            for lane in self.map.lanes(at).iter().filter(|_| far < most) {
                if self.map.is_sea(lane.to) && seen.insert(lane.to) {
                    queue.push_back((lane.to, far + 1));
                }
            }
        }
        seas
    }
}

/// 나서야 할 바다 하나.
struct Trouble {
    at: ProvinceId,
    transport: Option<DivisionId>,
}

impl Desk {
    /// 지키기를 걸거나 그만둔다. 제자리는 지금 있는 바다이고, 어디로 가는 중이면 그곳이다. 이미 지키고 있으면 그대로 둔다.
    pub(crate) fn watch_fleet(&mut self, fleet: u32, on: bool) -> Result<(), Refusal> {
        let fleet = self.fleets.get(fleet).ok_or(Refusal::NotYourDivision)?;
        let (number, lead) = (fleet.number, fleet.ships[0]);
        let watch = match &fleet.watch {
            _ if !on => None,
            Some(watch) => Some(watch.clone()),
            None => {
                let lead = self.find_division(lead).ok_or(Refusal::NotYourDivision)?;
                let d = &self.divisions[lead];
                let goal = d.waypoints.last().or(d.path.back()).copied();
                Some(Watch::at(goal.unwrap_or(d.location)))
            }
        };
        if let Some(fleet) = self.fleets.get_mut(number) {
            fleet.watch = watch;
        }
        Ok(())
    }

    /// 새 뷰를 봤다. 지키는 함대마다 갈 곳을 정하고 군함을 보낸다. `troubled`는 내 보급이 위험한 바다다. 무엇이든 보냈거나 정한 것이 바뀌었으면 참이다.
    pub(crate) fn patrol(
        &mut self,
        map: &Map,
        pathfinder: &mut Pathfinder,
        view: &View,
        troubled: &BTreeSet<ProvinceId>,
    ) -> bool {
        if self.fleets.list.iter().all(|fleet| fleet.watch.is_none()) {
            return false;
        }
        let look = Lookout { map, view };
        let before = self.fleets.list.clone();
        let mut fleets = before.clone();
        for fleet in &mut fleets {
            let Some(mut watch) = fleet.watch.take() else {
                continue;
            };
            self.follow(&look, &fleet.ships, &mut watch);
            fleet.watch = Some(watch);
        }
        self.scramble(&look, troubled, &mut fleets);
        let mut sent = false;
        for fleet in &mut fleets {
            if let Some(mut watch) = fleet.watch.take() {
                sent |= self.steer(&look, pathfinder, &fleet.ships, &mut watch);
                fleet.watch = Some(watch);
            }
        }
        let changed = fleets != before;
        self.fleets.list = fleets;
        sent || changed
    }

    /// 지키기가 부릴 수 있는 군함인가: 물러나는 중이 아니고, 플레이어가 따로 보낸 데로 가고 있지 않다.
    fn on_watch(&self, ship: DivisionId, watch: &Watch) -> Option<usize> {
        let index = self.find_division(ship)?;
        let d = &self.divisions[index];
        let ours = d.path.back().is_none_or(|&to| {
            to == watch.home || Some(to) == watch.bound // 지키기가 보낸 길이다
        });
        (!d.retreating && d.waypoints.is_empty() && ours).then_some(index)
    }

    /// 나설 수 있는 군함들.
    fn ready(&self, ships: &[DivisionId], watch: &Watch) -> Vec<usize> {
        let ships = ships.iter().filter(|ship| !watch.resting.contains(ship));
        ships.filter_map(|&s| self.on_watch(s, watch)).collect()
    }

    fn might_of(&self, ships: &[usize]) -> i128 {
        let ships = ships.iter().map(|&i| &self.divisions[i]);
        might(ships.map(|d| (d.strength, d.org)))
    }

    /// `at`으로 갈 때 견줄 우리의 힘. 제자리로는 쉬는 군함까지 모두 돌아간다.
    fn might_for(&self, ships: &[DivisionId], watch: &Watch, at: ProvinceId) -> i128 {
        if at != watch.home {
            return self.might_of(&self.ready(ships, watch));
        }
        let all = ships.iter().filter_map(|&ship| self.on_watch(ship, watch));
        self.might_of(&all.collect::<Vec<_>>())
    }

    /// 지친 군함을 가리고, 나서 있는 일을 이어 갈지 정한다.
    fn follow(&self, look: &Lookout<'_>, ships: &[DivisionId], watch: &mut Watch) {
        let tick = look.view.tick;
        let visible = |at: ProvinceId| look.view.provinces[at.index()].visible;
        self.wear_out(look, ships, watch);
        let mut outmatched = core::mem::take(&mut watch.outmatched);
        let weaker = |watch: &Watch, at| look.might_at(at) > self.might_for(ships, watch, at);
        outmatched.retain(|&(at, since)| {
            tick < since.saturating_add(WARY) && (!visible(at) || weaker(watch, at))
        });
        watch.outmatched = outmatched;

        let Some(mut sortie) = watch.out else { return };
        let ready = self.ready(ships, watch);
        if ready.is_empty() {
            watch.out = None;
            return;
        }
        let transport = sortie.transport;
        let transport = transport.and_then(|id| look.hostile().find(|d| d.id == id));
        if let Some(d) = transport.filter(|d| self.is_near_shore(look, d.province)) {
            let near = d.province == sortie.at || {
                let seas = look.seas(watch.home, WATCH_REACH);
                seas.iter().any(|&(at, _)| at == d.province)
            };
            if near {
                sortie.at = d.province;
            }
        }
        let there = |&i: &usize| self.divisions[i].location == sortie.at;
        let arrived = ready.iter().any(there);
        if !arrived && weaker(watch, sortie.at) {
            watch.give_up(sortie.at, tick);
            return;
        }
        if !arrived || look.hostile().any(|d| d.province == sortie.at) {
            sortie.quiet = None;
        } else if tick >= sortie.quiet.get_or_insert(tick).saturating_add(QUIET) {
            watch.out = None;
            if self.is_haven(look, watch.home) {
                self.rest(look, ships, watch); // 돌아간 김에 고친다
            }
            return;
        }
        watch.out = Some(sortie);
    }

    /// 새로 지친 군함을 쉬게 하고, 되찾은 군함을 다시 부린다. 나가서 지쳤으면 되찾을 것이 많은 배도 함께 돌아간다.
    fn wear_out(&self, look: &Lookout<'_>, ships: &[DivisionId], watch: &mut Watch) {
        let below = |ship: DivisionId, least: i64| {
            let d = &self.divisions[self.find_division(ship)?];
            (d.retreating || org_permille(look.map, d) < least).then_some(d)
        };
        watch
            .resting
            .retain(|&ship| ships.contains(&ship) && below(ship, RESTED).is_some());
        let worn = ships.iter().copied();
        let worn = worn.filter(|ship| !watch.resting.contains(ship));
        let worn: Vec<_> = worn.filter_map(|ship| below(ship, WORN)).collect();
        // 갓 만든 군함은 조직력 없이 제자리에 나온다. 그것 때문에 나가 있는 배를 부르지 않는다.
        let together = watch.out.is_some()
            && worn
                .iter()
                .any(|d| d.retreating || d.location != watch.home);
        watch.resting.extend(worn.iter().map(|d| d.id));
        watch.resting.sort_unstable();
        if together {
            self.rest(look, ships, watch);
        }
    }

    /// 되찾을 것이 많은 군함은 쉬게 한다.
    fn rest(&self, look: &Lookout<'_>, ships: &[DivisionId], watch: &mut Watch) {
        let tired = |ship: &&DivisionId| {
            let at = self.find_division(**ship);
            at.is_some_and(|i| org_permille(look.map, &self.divisions[i]) < RESTED)
        };
        watch.resting.extend(ships.iter().filter(tired));
        watch.resting.sort_unstable();
        watch.resting.dedup();
    }

    /// 거기 서 있으면 병력과 조직력을 되찾는 바다인가.
    fn is_haven(&self, look: &Lookout<'_>, sea: ProvinceId) -> bool {
        let shores = look.map.lanes(sea).iter().map(|lane| lane.to);
        shores
            .filter(|&p| self.ours(p))
            .any(|p| look.view.provinces[p.index()].hub > 0)
    }

    /// 내 땅에서 바다로 [`NEAR_SHORE`]칸 안의 바다인가.
    fn is_near_shore(&self, look: &Lookout<'_>, sea: ProvinceId) -> bool {
        let seas = look.seas(sea, NEAR_SHORE - 1);
        let mut lanes = seas.iter().flat_map(|&(at, _)| look.map.lanes(at));
        lanes.any(|lane| self.ours(lane.to))
    }

    /// 나서야 할 바다마다 함대 하나를 보낸다. 내 땅으로 오는 적의 사단이 먼저고, 그다음은 제자리에서 가까운 것부터다.
    fn scramble(&self, look: &Lookout<'_>, troubled: &BTreeSet<ProvinceId>, fleets: &mut [Fleet]) {
        let mut troubles: Vec<Trouble> = Vec::new();
        for d in look.hostile().filter(|d| !look.is_ship(d)) {
            let known = troubles.iter().any(|t| t.at == d.province);
            if !known && self.is_near_shore(look, d.province) {
                let transport = Some(d.id);
                let at = d.province;
                troubles.push(Trouble { at, transport });
            }
        }
        for &at in troubled {
            if !troubles.iter().any(|t| t.at == at) {
                let transport = None;
                troubles.push(Trouble { at, transport });
            }
        }
        // 바다마다, 거기까지의 거리와 함께 나설 수 있는 함대. 가까운 것부터다.
        let mut calls = Vec::new();
        for trouble in troubles {
            let seas = look.seas(trouble.at, WATCH_REACH);
            let far = |home| {
                seas.iter()
                    .find(|&&(at, _)| at == home)
                    .map(|&(_, far)| far)
            };
            let near = fleets.iter().enumerate().filter_map(|(i, fleet)| {
                let watch = fleet.watch.as_ref()?;
                let able = !self.ready(&fleet.ships, watch).is_empty();
                far(watch.home).filter(|_| able).map(|far| (far, i))
            });
            let mut near: Vec<_> = near.collect();
            near.sort_unstable();
            if let Some(&(nearest, _)) = near.first() {
                let urgent = trouble.transport.is_some();
                calls.push((!urgent, nearest, trouble.at, trouble.transport, near));
            }
        }
        calls.sort_unstable();
        for (_, nearest, at, transport, near) in calls {
            let watching = |i: usize| fleets[i].watch.as_ref();
            let mut out = (0..fleets.len()).filter_map(|i| watching(i)?.out);
            // 이미 나선 함대가 있거나, 거기가 제자리인 함대가 맡는다.
            if nearest == 0 || out.any(|sortie| sortie.at == at) {
                continue;
            }
            let foes = look.might_at(at);
            let mut free = near.iter().map(|&(_, i)| i);
            let able = free.find(|&i| {
                watching(i).is_some_and(|watch| {
                    let might = self.might_of(&self.ready(&fleets[i].ships, watch));
                    watch.out.is_none() && !watch.is_outmatched(at) && foes <= might
                })
            });
            let told = near
                .iter()
                .any(|&(_, i)| watching(i).is_some_and(|w| w.is_outmatched(at)));
            let idle = near
                .iter()
                .map(|&(_, i)| i)
                .find(|&i| watching(i).is_some_and(|w| w.out.is_none()));
            let (tick, quiet) = (look.view.tick, None);
            if let Some(watch) = able.and_then(|i| fleets[i].watch.as_mut()) {
                watch.out = Some(Sortie {
                    at,
                    transport,
                    quiet,
                });
            } else if !told && let Some(watch) = idle.and_then(|i| fleets[i].watch.as_mut()) {
                watch.give_up(at, tick);
            }
        }
    }

    /// 군함마다 갈 바다로 보낸다. 이미 가고 있으면 그대로 둔다. 하나라도 새로 보냈으면 참이다.
    fn steer(
        &mut self,
        look: &Lookout<'_>,
        pathfinder: &mut Pathfinder,
        ships: &[DivisionId],
        watch: &mut Watch,
    ) -> bool {
        let home = watch.home;
        let holds = |desk: &Self, i: &usize| desk.divisions[*i].location == home;
        let on_watch: Vec<_> = ships
            .iter()
            .filter_map(|&ship| Some((ship, self.on_watch(ship, watch)?)))
            .collect();
        // 제자리에 더 센 적이 있으면 하나씩 돌아가 맞지 않고 밖에서 기다린다. 거기 남은 군함이 있으면 도우러 간다.
        if look.might_at(home) > self.might_for(ships, watch, home)
            && !on_watch.iter().any(|(_, i)| holds(self, i))
        {
            let out = watch.out;
            watch.give_up(home, look.view.tick);
            watch.out = out;
        }
        let mut sent = false;
        for (ship, i) in on_watch {
            let out = watch.out.filter(|_| !watch.resting.contains(&ship));
            let d = &self.divisions[i];
            let goal = match out {
                Some(sortie) => sortie.at,
                None if watch.is_outmatched(home) && d.location != home => d.location,
                None => home,
            };
            let bound = d.path.back().copied().unwrap_or(d.location);
            if bound == goal {
                continue;
            }
            match self.send_division(look.map, pathfinder, ship, goal) {
                Ok(()) => sent = true,
                Err(_) if out.is_some() => watch.out = None, // 갈 길이 없다
                Err(_) => {}
            }
        }
        watch.bound = watch.out.map(|sortie| sortie.at);
        sent
    }
}
