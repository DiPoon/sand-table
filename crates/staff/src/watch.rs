//! 바닷길 지키기(operations.md §5.9): 함대가 제자리에 서 있다가, 가까운 바다에서 내 보급이나 해안이 위험하면 나섰다 돌아온다.
//!
//! 걸어 둔 명령이지만 서버가 받는 것은 군함마다의 이동뿐이다. 새 뷰를 볼 때마다 [`Desk::patrol`]이 함대마다 갈 바다 하나를 정하고,
//! 거기로 가고 있지 않은 군함만 보낸다. 가고 있는 군함에는 다시 내지 않으므로, 뷰가 늦어도 같은 이동을 되풀이하지 않는다.

use alloc::collections::{BTreeMap, BTreeSet, VecDeque};
use alloc::vec::Vec;

use sim::{DivisionId, ProvinceId};
use view::{DivisionView, View};

use crate::desk::{Desk, org_permille};
use crate::division::Division;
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
pub(crate) const WORN: i64 = 250;
/// 쉴 데가 없는 배가 적을 피해 비켜 서는 거리(바다의 칸).
const ASIDE: u32 = 4;
/// 쉬는 군함이 피하는 적은 이만큼의 틱(하루) 동안 기억한다. 상대의 다친 배와 같다.
const REMEMBER: u64 = 24;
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
    /// 적이 우리보다 세서 가지 않기로 한 바다. 칸 번호 순이다. 사흘이 지나거나 약해진 것이 보이면 지운다.
    pub outmatched: Vec<Outmatched>,
    /// 플레이어가 함대를 제자리로 보냈고 아직 가는 중이다. 다 갈 때까지 지키기는 끼어들지 않는다.
    pub(crate) ordered: bool,
    /// 마지막으로 나섰던 바다. 거기로 가고 있는 군함은 지키기가 보낸 것이라 돌려세운다. 다른 데로 가고 있으면 플레이어가 보낸 것이다.
    pub(crate) bound: Option<ProvinceId>,
    /// 쉬는 군함 가운데 지키기가 제자리 말고 다른 바다로 보낸 것과 그 바다. 번호 순이다.
    pub(crate) berths: Vec<(DivisionId, ProvinceId)>,
    /// 하루 안에 적 군함을 본 바다. 칸 번호 순이다. 쉬는 군함이 있을 때만 적는다: 배는 옆 칸까지만 보아, 비켜서면 적이 보이지 않는다.
    pub(crate) sighted: Vec<Sighted>,
}

/// 적 군함을 본 바다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Sighted {
    pub(crate) at: ProvinceId,
    /// 마지막으로 본 적의 힘([`might`]).
    pub(crate) might: i64,
    /// 마지막으로 본 틱.
    pub(crate) since: u64,
}

/// 더 센 적 때문에 가지 않기로 한 바다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Outmatched {
    /// 가려던 바다.
    pub at: ProvinceId,
    /// 더 센 적을 본 바다. `at`이거나 거기 가는 길에 있다.
    pub by: ProvinceId,
    /// 그때 본 적의 힘([`might`]).
    pub(crate) might: i64,
    /// 그렇게 정한 틱.
    pub(crate) since: u64,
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
            ordered: false,
            bound: None,
            berths: Vec::new(),
            sighted: Vec::new(),
        }
    }

    /// 플레이어가 함대를 `home`으로 보냈다. 거기가 제자리가 되고, 하던 일은 그만둔다.
    pub(crate) fn settle(&mut self, home: ProvinceId) {
        let resting = core::mem::take(&mut self.resting);
        *self = Self::at(home);
        (self.resting, self.ordered) = (resting, true);
    }

    fn give_up(&mut self, at: ProvinceId, peril: Peril, tick: u64) {
        if let Err(i) = self.outmatched.binary_search_by_key(&at, |o| o.at) {
            let (by, might) = (peril.at, peril.might);
            let since = tick;
            self.outmatched.insert(
                i,
                Outmatched {
                    at,
                    by,
                    might,
                    since,
                },
            );
        }
    }

    /// 함대가 세졌다. 적이 더 세서 가지 않기로 한 바다를 다시 견준다.
    pub(crate) fn reconsider(&mut self) {
        self.outmatched.clear();
    }

    /// 이 바다에 보이거나 하루 안에 본 적 군함의 힘.
    fn might_seen(&self, at: ProvinceId) -> i64 {
        let seen = self.sighted.binary_search_by_key(&at, |s| s.at);
        seen.map_or(0, |i| self.sighted[i].might)
    }

    /// 이 배를 지키기가 거기로 쉬러 보냈는가.
    fn sent_to_rest(&self, ship: DivisionId, to: ProvinceId) -> bool {
        self.berths.contains(&(ship, to))
    }

    fn is_outmatched(&self, at: ProvinceId) -> bool {
        self.outmatched.iter().any(|o| o.at == at)
    }
}

/// 군함 여럿의 힘. 병력의 합과 조직력의 합을 곱한다: 병력이 주는 피해이고 조직력이 버티는 시간이라, 수가 두 배면 네 배 세다.
///
/// 조직력이 없는 배도 없는 배가 아니다. 물러나기 전에 한 번은 되받아치므로, 똑같이 지친 배는 거기서 또 진다. 그래서 가장 약하게라도 센다.
fn might(ships: impl Iterator<Item = (i32, i32)>) -> i64 {
    let sum = ships.fold((0_i64, 0_i64), |sum, (strength, org)| {
        (sum.0 + i64::from(strength), sum.1 + i64::from(org))
    });
    sum.0.saturating_mul(sum.1.max(1))
}

/// 가는 길에서 가장 센 적과 그 바다.
#[derive(Clone, Copy)]
struct Peril {
    at: ProvinceId,
    might: i64,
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
    fn might_at(&self, at: ProvinceId) -> i64 {
        let ships = self.hostile().filter(|d| d.province == at);
        might(
            ships
                .filter(|d| self.is_ship(d))
                .map(|d| (d.strength, d.org)),
        )
    }

    /// 이 칸들을 지날 때 만나는 것. 센 것이 둘이면 먼저 만나는 쪽이다. 보이지 않는 칸은 비었다고 본다.
    fn peril(&self, route: impl IntoIterator<Item = ProvinceId>) -> Option<Peril> {
        let perils = route.into_iter().map(|at| Peril {
            at,
            might: self.might_at(at),
        });
        perils.reduce(|worst, next| {
            if next.might > worst.might {
                next
            } else {
                worst
            }
        })
    }

    /// 이 바다와 이웃 바다.
    fn around(&self, sea: ProvinceId) -> impl Iterator<Item = ProvinceId> {
        self.seas(sea, 1).into_iter().map(|(at, _)| at)
    }

    fn visible(&self, at: ProvinceId) -> bool {
        self.view.provinces[at.index()].visible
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
                let mut watch = Watch::at(goal.unwrap_or(d.location));
                watch.ordered = goal.is_some();
                Some(watch)
            }
        };
        if on && fleet.watch.is_none() {
            self.leave_chase(number); // 가던 바다가 제자리가 된다
        }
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
        for i in 0..fleets.len() {
            let Some(mut watch) = fleets[i].watch.take() else {
                continue;
            };
            let others = fleets.iter().filter_map(|f| f.watch.as_ref()?.out);
            let taken: Vec<_> = others.map(|sortie| sortie.at).collect();
            self.follow(&look, &fleets[i].ships, &mut watch, &taken);
            fleets[i].watch = Some(watch);
        }
        self.scramble(&look, pathfinder, troubled, &mut fleets);
        let mut sent = false;
        for fleet in &mut fleets {
            if let Some(mut watch) = fleet.watch.take() {
                sent |= self.steer(&look, pathfinder, &fleet.ships, &mut watch);
                fleet.watch = Some(watch);
            }
        }
        // 본 적은 보이는 동안 틱마다 다시 적는다. 그것만으로는 정한 것이 바뀌지 않는다.
        let decided = |fleets: &[Fleet]| {
            let mut fleets = fleets.to_vec();
            fleets.iter_mut().for_each(Fleet::forget_sighted);
            fleets
        };
        let changed = decided(&fleets) != decided(&before);
        self.fleets.list = fleets;
        sent || changed
    }

    /// 지키기가 부릴 수 있는 군함인가: 물러나는 중도 적을 쫓는 중도 사단과 함께 건너는 중도 아니고, 플레이어가 따로 보낸 데로 가고 있지 않다.
    fn on_watch(&self, ship: DivisionId, watch: &Watch) -> Option<usize> {
        let index = self.find_division(ship)?;
        let d = &self.divisions[index];
        let ours = d.path.back().is_none_or(|&to| {
            // 지키기가 보낸 길이다
            to == watch.home || Some(to) == watch.bound || watch.sent_to_rest(ship, to)
        });
        let busy = self.fleets.is_led(ship);
        let free = d.waypoints.is_empty() && !busy;
        (!d.retreating && free && ours).then_some(index)
    }

    /// 나설 수 있는 군함들. 플레이어가 보낸 데로 가는 동안에는 없다.
    fn ready(&self, ships: &[DivisionId], watch: &Watch) -> Vec<usize> {
        if watch.ordered {
            return Vec::new();
        }
        let ships = ships.iter().filter(|ship| !watch.resting.contains(ship));
        ships.filter_map(|&s| self.on_watch(s, watch)).collect()
    }

    fn might_of(&self, ships: &[usize]) -> i64 {
        let ships = ships.iter().map(|&i| &self.divisions[i]);
        might(ships.map(|d| (d.strength, d.org)))
    }

    /// `at`으로 갈 때 견줄 우리의 힘. 제자리로는 함께 돌아가는 무리 가운데 가장 센 것이다.
    fn might_for(
        &self,
        look: &Lookout<'_>,
        ships: &[DivisionId],
        watch: &Watch,
        at: ProvinceId,
    ) -> i64 {
        if at != watch.home {
            return self.might_of(&self.ready(ships, watch));
        }
        let groups = self.homeward(look, ships, watch).into_values();
        groups.map(|g| self.might_of(&g)).max().unwrap_or(0)
    }

    /// 제자리로 돌아갈 때 함께 싸울 무리. 선 칸마다 하나이고, 거기 선 배와 이미 제자리나 그 옆에 가 있는 배다. 딴 항구에서 저마다 쉬다가
    /// 나은 배들은 따로 도착하므로, 함대의 힘을 다 더해 견주면 하나씩 들어가 하나씩 진다.
    ///
    /// 성한 배만 센다. 모두 쉬는 중이면 모두가 한 무리다: 쉬는 배가 갈 데는 [`Desk::berth`]가 저마다 따로 정한다.
    fn homeward(
        &self,
        look: &Lookout<'_>,
        ships: &[DivisionId],
        watch: &Watch,
    ) -> BTreeMap<ProvinceId, Vec<usize>> {
        let on_watch = ships
            .iter()
            .filter_map(|&s| Some((s, self.on_watch(s, watch)?)));
        let (fit, worn): (Vec<_>, Vec<_>) = on_watch.partition(|(s, _)| !watch.resting.contains(s));
        let numbers = |ships: Vec<(DivisionId, usize)>| -> Vec<_> {
            ships.into_iter().map(|(_, i)| i).collect()
        };
        let (fit, worn) = (numbers(fit), numbers(worn));
        let place = |i: usize| self.divisions[i].location;
        if fit.is_empty() {
            let at = worn.first().map(|&i| place(i));
            return at.into_iter().map(|at| (at, worn.clone())).collect();
        }
        let near: BTreeSet<_> = look.around(watch.home).collect();
        let mut groups = BTreeMap::new();
        for at in fit.iter().map(|&i| place(i)) {
            let together = |&i: &usize| place(i) == at || near.contains(&place(i));
            groups
                .entry(at)
                .or_insert_with(|| fit.iter().copied().filter(together).collect());
        }
        groups
    }

    /// 이 군함들 가운데 갈 수 있는 첫 배가 `to`까지 지날 칸들. 이미 거기로 가고 있으면 남은 길이고, 거기 서 있으면 비어 있다. 아무도 못 가면 `None`이다.
    fn way_to(
        &self,
        look: &Lookout<'_>,
        pathfinder: &mut Pathfinder,
        ships: &[usize],
        to: ProvinceId,
    ) -> Option<Vec<ProvinceId>> {
        ships.iter().find_map(|&i| {
            let d = &self.divisions[i];
            if d.location == to {
                return Some(Vec::new()); // 다른 데로 가던 길은 세지 않는다
            }
            if d.path.back() == Some(&to) {
                return Some(d.path.iter().copied().collect());
            }
            let unit = look.map.unit_type(d.unit_type);
            let way = pathfinder.find_direct(look.map, unit, |p| self.ours(p), d.location, to)?;
            Some(way.into_iter().collect())
        })
    }

    /// 지친 군함을 가리고, 나서 있는 일을 이어 갈지 정한다. `taken`은 다른 함대가 나서 있는 바다다.
    fn follow(
        &self,
        look: &Lookout<'_>,
        ships: &[DivisionId],
        watch: &mut Watch,
        taken: &[ProvinceId],
    ) {
        let tick = look.view.tick;
        if watch.ordered {
            let under_way = |&ship: &DivisionId| {
                let d = self.find_division(ship).map(|i| &self.divisions[i]);
                let berth = |d: &Division| d.path.back().copied().unwrap_or(d.location);
                let rests = d.is_some_and(|d| watch.sent_to_rest(ship, berth(d)));
                let goes = |d: &Division| !(d.path.is_empty() && d.waypoints.is_empty());
                !rests && d.is_some_and(|d| !d.retreating && goes(d))
            };
            watch.ordered = ships.iter().any(under_way);
        }
        self.wear_out(look, ships, watch);
        let mut outmatched = core::mem::take(&mut watch.outmatched);
        outmatched.retain(|o| {
            let ours = self.might_for(look, ships, watch, o.at);
            let stronger = !look.visible(o.by) || look.might_at(o.by) > ours;
            tick < o.since.saturating_add(WARY) && stronger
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
            let seas = look.seas(watch.home, WATCH_REACH);
            let near = seas.iter().any(|&(at, _)| at == d.province);
            if near && !taken.contains(&d.province) {
                sortie.at = d.province;
            }
        }
        let there = |&i: &usize| self.divisions[i].location == sortie.at;
        let arrived = ready.iter().any(there);
        if !arrived {
            let ways = ready.iter().flat_map(|&i| &self.divisions[i].path);
            let peril = look.peril(ways.copied().chain([sortie.at]));
            if let Some(peril) = peril.filter(|p| p.might > self.might_of(&ready)) {
                watch.out = None;
                watch.give_up(sortie.at, peril, tick);
                return;
            }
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

    /// 쉬는 군함이 있으면 적 군함을 본 바다를 적는다. 비어 있는 것이 보이면 바로 지운다.
    fn remember(look: &Lookout<'_>, watch: &mut Watch) {
        let resting = &watch.resting;
        watch.berths.retain(|(ship, _)| resting.contains(ship));
        if resting.is_empty() {
            watch.sighted.clear();
            return;
        }
        let since = look.view.tick;
        let mut sighted = core::mem::take(&mut watch.sighted);
        // 비어 보여도 그 옆 바다가 보이지 않으면, 적은 거기로 비켰다가 다시 들어올 수 있다.
        let searched = |sea| look.around(sea).all(|sea| look.visible(sea));
        sighted.retain(|s| !searched(s.at) && since < s.since.saturating_add(REMEMBER));
        let seas: BTreeSet<_> = look.hostile().map(|d| d.province).collect();
        for at in seas {
            let might = look.might_at(at);
            if might > 0 {
                sighted.retain(|s| s.at != at);
                sighted.push(Sighted { at, might, since });
            }
        }
        sighted.sort_unstable_by_key(|s| s.at);
        watch.sighted = sighted;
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
    fn scramble(
        &self,
        look: &Lookout<'_>,
        pathfinder: &mut Pathfinder,
        troubled: &BTreeSet<ProvinceId>,
        fleets: &mut [Fleet],
    ) {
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
        if troubles.is_empty() {
            return;
        }
        // 부를 수 있는 함대마다, 맡는 바다와 거기까지의 거리.
        let mut reach: Vec<(usize, BTreeMap<ProvinceId, u32>)> = Vec::new();
        for (i, fleet) in fleets.iter().enumerate() {
            let Some(watch) = &fleet.watch else { continue };
            if watch.out.is_none() && !self.ready(&fleet.ships, watch).is_empty() {
                reach.push((i, look.seas(watch.home, WATCH_REACH).into_iter().collect()));
            }
        }
        // 바다마다, 거기 갈 수 있는 함대. 가까운 것부터다.
        let mut calls = Vec::new();
        for trouble in troubles {
            let near = reach.iter();
            let near = near.filter_map(|(i, seas)| Some((*seas.get(&trouble.at)?, *i)));
            let mut near: Vec<_> = near.collect();
            near.sort_unstable();
            if let Some(&(nearest, _)) = near.first() {
                let urgent = trouble.transport.is_some();
                calls.push((!urgent, nearest, trouble.at, trouble.transport, near));
            }
        }
        calls.sort_unstable();
        for (_, _, at, transport, near) in calls {
            let watching = |i: usize| fleets[i].watch.as_ref();
            let all = || (0..fleets.len()).filter_map(watching);
            // 이미 나선 함대가 있거나, 거기가 제자리인 함대가 돌아와 있거나 돌아오고 있으면 그 함대가 맡는다.
            let at_home = |&(far, i): &(u32, usize)| {
                far == 0 && watching(i).is_some_and(|watch| !watch.is_outmatched(at))
            };
            if near.iter().any(at_home) || all().any(|w| w.out.is_some_and(|out| out.at == at)) {
                continue;
            }
            // 어느 함대든 전에 돌아서며 본 것을 안다. 보이지 않게 되었다고 비었다고 보지 않는다.
            let seen = all().flat_map(|watch| &watch.outmatched);
            let seen = seen.filter(|o| !look.visible(o.by)).map(|o| Peril {
                at: o.by,
                might: o.might,
            });
            let seen: Vec<_> = seen.collect();
            let told = near
                .iter()
                .any(|&(_, i)| watching(i).is_some_and(|w| w.is_outmatched(at)));
            let (mut able, mut refused) = (None, None);
            for (_, i) in near {
                let Some(watch) = watching(i).filter(|w| w.out.is_none() && !w.is_outmatched(at))
                else {
                    continue;
                };
                let ready = self.ready(&fleets[i].ships, watch);
                let Some(way) = self.way_to(look, pathfinder, &ready, at) else {
                    continue;
                };
                let known = seen.iter().filter(|p| p.at == at || way.contains(&p.at));
                let known = known.copied();
                let peril = look.peril(way.iter().copied().chain([at])).into_iter();
                let peril = peril.chain(known).max_by_key(|peril| peril.might);
                match peril.filter(|peril| peril.might > self.might_of(&ready)) {
                    Some(peril) => refused = refused.or(Some((i, peril))),
                    None => {
                        able = Some(i);
                        break;
                    }
                }
            }
            if let Some(watch) = able.and_then(|i| fleets[i].watch.as_mut()) {
                watch.out = Some(Sortie {
                    at,
                    transport,
                    quiet: None,
                });
            } else if !told
                && let Some((i, peril)) = refused
                && let Some(watch) = fleets[i].watch.as_mut()
            {
                watch.give_up(at, peril, look.view.tick);
            }
        }
    }

    /// 쉬어야 하는 배(`index`)가 갈 바다. 지금 쉴 수 있으면 선 자리이고, 아니면 제자리, 거기로 갈 수 없으면 가까운 다른 내 항구의 앞바다,
    /// 그것도 없으면 선 자리다. 다만 항구도 아닌 자리에서 맞게 생겼으면 비켜 선다.
    ///
    /// 갈 수 있다는 것은 거기와 그 이웃과 가는 길에, 이기지 못할 적이 없다는 뜻이다. 보이는 적과 하루 안에 본 적을 센다
    /// ([`Watch::sighted`]). `beside`는 같은 칸에서 함께 움직이는 배들이다.
    fn berth(
        &self,
        look: &Lookout<'_>,
        pathfinder: &mut Pathfinder,
        beside: &[usize],
        index: usize,
        watch: &Watch,
    ) -> ProvinceId {
        let d = &self.divisions[index];
        let (at, home) = (d.location, watch.home);
        let worn = |i: &usize| org_permille(look.map, &self.divisions[*i]) < WORN;
        let fit: Vec<_> = beside.iter().copied().filter(|i| !worn(i)).collect();
        let ours = self.might_of(&fit);
        let foes = |sea: ProvinceId| watch.might_seen(sea);
        // 서 있을 때는 곁의 성한 배들이 지켜 준다. 길에서는, 싸우지 못할 만큼 지친 배는 어떤 적도 지나지 않는다. 번번이 져서 가라앉는다.
        let safe = |sea: ProvinceId| look.around(sea).all(|sea| foes(sea) <= ours);
        let passes = |sea: ProvinceId| foes(sea) == 0 || (!worn(&index) && foes(sea) <= ours);
        let rests_at = |sea| self.is_haven(look, sea);
        let mut open = |sea| {
            let way = self.way_to(look, pathfinder, &[index], sea);
            way.is_some_and(|way| way.into_iter().chain(look.around(sea)).all(passes))
        };

        let resting = d.path.is_empty() && rests_at(at) && foes(at) == 0;
        if resting && safe(at) {
            return at;
        }
        // 다른 항구로 가던 길이면 그대로 간다. 도중에 제자리가 비었다고 돌아서면, 옆으로 비켜난 적이 다시 들어온다.
        let bound = watch.berths.iter().find(|(ship, _)| *ship == d.id);
        if let Some(&(_, bound)) = bound
            && rests_at(bound)
            && open(bound)
        {
            return bound;
        }
        let returns = if at == home { safe(at) } else { open(home) };
        if returns {
            return home;
        }
        let seas = look.seas(at, WATCH_REACH).into_iter().map(|(sea, _)| sea);
        let mut havens = seas.filter(|&sea| sea != home && rests_at(sea));
        if let Some(haven) = havens.find(|&sea| open(sea)) {
            return haven;
        }
        if resting || safe(at) {
            return at;
        }
        let mut near = look.seas(at, ASIDE).into_iter().map(|(sea, _)| sea);
        near.find(|&sea| open(sea)).unwrap_or(at)
    }

    /// 군함마다 갈 바다로 보낸다. 이미 가고 있으면 그대로 둔다. 하나라도 새로 보냈으면 참이다.
    fn steer(
        &mut self,
        look: &Lookout<'_>,
        pathfinder: &mut Pathfinder,
        ships: &[DivisionId],
        watch: &mut Watch,
    ) -> bool {
        Self::remember(look, watch);
        let home = watch.home;
        let holds = |desk: &Self, i: &usize| desk.divisions[*i].location == home;
        let on_watch: Vec<_> = ships
            .iter()
            .filter_map(|&ship| Some((ship, self.on_watch(ship, watch)?)))
            .collect();
        // 제자리나 그 이웃, 돌아가는 길에 더 센 적이 있으면 하나씩 돌아가 맞지 않고 밖에서 기다린다. 제자리에 남은 군함과 함께 이길 만하면
        // 도우러 간다. 플레이어가 보낸 길이면 끼어들지 않는다.
        let mut kept_out = BTreeMap::new();
        let mut groups = BTreeMap::new();
        if watch.out.is_none() && !watch.ordered {
            groups = self.homeward(look, ships, watch);
        }
        for (&at, group) in &groups {
            let there = |i: &usize| self.divisions[*i].location == at;
            let there: Vec<_> = group.iter().copied().filter(there).collect();
            let way = self.way_to(look, pathfinder, &there, home);
            let seas = way.map(|way| way.into_iter().chain(look.around(home)));
            let peril = seas.and_then(|seas| look.peril(seas));
            if let Some(peril) = peril.filter(|p| at != home && p.might > self.might_of(group)) {
                kept_out.insert(at, peril);
            }
        }
        let none_home = !groups.values().flatten().any(|i| holds(self, i));
        if let Some(&peril) = kept_out.values().next()
            && kept_out.len() == groups.len()
            && none_home
        {
            watch.give_up(home, peril, look.view.tick);
        }
        let mut sent = false;
        for &(ship, i) in &on_watch {
            let rests = watch.resting.contains(&ship);
            let d = &self.divisions[i];
            let bound = d.path.back().copied().unwrap_or(d.location);
            // 플레이어가 보낸 길은 그대로 둔다. 다만 가다가 져서 길을 잃은 배는 아래처럼 기다린다.
            if watch.ordered && bound == home {
                continue;
            }
            let goal = match watch.out {
                _ if rests => {
                    // 나서 있는 배는 함께 돌아가지 않는다.
                    let beside = on_watch.iter().filter(|&&(s, i)| {
                        let goes = watch.out.is_none() || watch.resting.contains(&s);
                        goes && self.divisions[i].location == d.location
                    });
                    let beside: Vec<_> = beside.map(|&(_, i)| i).collect();
                    self.berth(look, pathfinder, &beside, i, watch)
                }
                Some(sortie) => sortie.at,
                None if watch.is_outmatched(home) && d.location != home => d.location,
                None if kept_out.contains_key(&d.location) => d.location,
                None => home,
            };
            if bound == goal {
                continue;
            }
            if rests {
                watch.berths.retain(|&(id, _)| id != ship);
                if goal != home && goal != d.location {
                    watch.berths.push((ship, goal));
                    watch.berths.sort_unstable();
                }
            }
            // 거기로 갈 길이 없는 배는 남는다.
            let went = self.send_division(look.map, pathfinder, ship, goal);
            sent |= went.is_ok();
        }
        // 돌아오라고 한 뒤에도 남겨 둔다. 그 명령을 잃으면 배가 아직 거기로 가고 있다.
        if let Some(sortie) = watch.out {
            watch.bound = Some(sortie.at);
        }
        sent
    }
}
