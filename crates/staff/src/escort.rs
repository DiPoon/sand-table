//! 호위(operations.md §5.11): 군함과 사단을 함께 골라 바다 건너를 우클릭하면 함께 건넌다.
//!
//! 사단은 배를 탈 해안에 모여 기다리고, 군함은 그 앞바다에 선다. 바다에서 모이면 뭍의 사단은 군함이 거기 닿을 때에 맞춰 배를 탄다. 모두
//! 모이면 한꺼번에 떠난다. 군함은 맨 앞 사단과 같은 바다에
//! 머물다가, 그 사단과 같은 틱에 다음 바다에 닿도록 나선다. 군함이 함께 있는 바다에서는 사단이 맞지 않는다(rules.md §11).
//!
//! 걸어 둔 명령이라 계획대로일 때만 저절로 잇는다. 나설 군함이 없어지면 사단의 명령을 거둔다: 땅에 있으면 멈추고, 바다에 있으면
//! 가던 해안에 내린 다음 멈춘다. 떠나기 전에 바다에서 모이던 중이면 가장 가까운 우리 해안에 내린다. 배를 탈 해안을 빼앗기면 걸어오던
//! 사단은 거기로 싸우러 들어가지 않는다. 왜 거뒀는지는 [`Broken`]으로 화면에 알린다.

use alloc::collections::{BTreeMap, BinaryHeap, VecDeque};
use alloc::vec;
use alloc::vec::Vec;
use core::cmp::Reverse;

use sim::{DivisionId, ProvinceId};

use crate::desk::{Desk, org_permille};
use crate::division::{Assignment, Division};
use crate::fleets::Fleets;
use crate::lifecycle::finish_orders;
use crate::map::Map;
use crate::order::Refusal;
use crate::path::Pathfinder;
use crate::watch::WORN;

/// 호위 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Escort {
    /// 지키는 군함. 번호 순이고 비어 있지 않다. 군함은 호위 하나에만 든다.
    pub ships: Vec<DivisionId>,
    /// 건너는 사단. 번호 순이고 비어 있지 않다. 사단도 호위 하나에만 든다.
    pub troops: Vec<DivisionId>,
    /// 사단이 모이는 곳: 배를 탈 해안이거나, 이미 바다에 있으면 그 바다.
    pub gather: ProvinceId,
    /// 군함이 먼저 서는 앞바다.
    pub waters: ProvinceId,
    /// 사단이 가려는 곳.
    pub to: ProvinceId,
    /// 모두 모여 떠났는가.
    pub sailing: bool,
}

/// 이번 뷰에 거둔 호위나, 두고 가기로 한 사단. [`Unguarded::ShoreLost`]인데 사단이 아직 호위에 들어 있으면 다른 길로 돌아가는 것이다. 화면이 한 번 알리는 데만 쓰므로 맡겨 두는 계획에는 넣지 않는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Broken {
    /// 더는 지켜지지 않는 사단. 번호 순이다.
    pub troops: Vec<DivisionId>,
    /// 왜 그런지.
    pub why: Unguarded,
}

/// 이번 뷰에 마지막 사단이 내려 끝난 호위. [`Broken`]처럼 화면이 한 번 알리는 데만 쓴다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Landed {
    /// 함께 건넌 군함. 번호 순이다.
    pub ships: Vec<DivisionId>,
    /// 마지막 사단이 내린 칸.
    pub at: ProvinceId,
}

/// 사단이 호위를 잃은 까닭.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unguarded {
    /// 군함이 모두 지거나 지쳤다.
    Worn,
    /// 플레이어가 군함에 다른 명령을 내렸다.
    SentAway,
    /// 군함이나 사단이 함께 갈 바닷길이 없어졌다.
    NoWay,
    /// 떠나기 전에 무너졌거나 길이 끊겨, 이 사단만 두고 간다.
    LeftBehind,
    /// 떠나기 전에 배를 탈 해안이나 거기까지의 길을 빼앗겼다. 우리 땅으로 돌아갈 길이 있으면 호위에 남아 그리로 가고, 없으면 빠진다.
    ShoreLost,
}

impl Fleets {
    /// 이 군함은 호위하고 있는가. 그동안 지키기는 부리지 않는다.
    pub(crate) fn is_escorting(&self, ship: DivisionId) -> bool {
        self.escorts
            .iter()
            .any(|escort| escort.ships.contains(&ship))
    }

    /// 이 사단은 군함과 나머지 사단을 기다리는가. 모이는 곳에서 기다리거나, 바다에서 모이면 배를 탈 해안에서 기다린다. 넘겨주며 군함을
    /// 잃은 사단은 어디서든 다음 명령을 기다린다.
    pub(crate) fn is_waiting(&self, d: &Division) -> bool {
        if !d.path.is_empty() || d.retreating {
            return false;
        }
        self.unguarded.binary_search(&d.id).is_ok()
            || self.escorts.iter().any(|escort| {
                // 뭍에서 모이면 모이는 곳과 앞바다가 다르다.
                let at_sea = escort.gather == escort.waters;
                let here = at_sea || d.location == escort.gather;
                !escort.sailing && here && escort.troops.binary_search(&d.id).is_ok()
            })
    }

    /// 군함을 잃은 사단을 다음 명령까지 기다리게 한다. 번호 순으로 둔다: 어긋나면 맡긴 계획이 읽히지 않는다.
    pub(crate) fn leave_waiting(&mut self, ids: &[DivisionId]) {
        self.unguarded.extend(ids);
        self.unguarded.sort_unstable();
        self.unguarded.dedup();
    }

    /// 호위에 든 사단.
    pub(crate) fn escorted(&self) -> Vec<DivisionId> {
        let troops = self.escorts.iter().flat_map(|escort| &escort.troops);
        troops.copied().collect()
    }

    /// 다른 명령을 받은 군함과 사단을 호위에서 뺀다. 군함이 남지 않은 호위는 다음 뷰에서 [`Desk::accompany`]가 거둔다. 군함을 잃고
    /// 기다리던 사단은 이제 기다리지 않는다.
    pub(crate) fn leave_escort(&mut self, ids: &[DivisionId]) {
        self.unguarded.retain(|id| !ids.contains(id));
        for escort in &mut self.escorts {
            escort.ships.retain(|id| !ids.contains(id));
            escort.troops.retain(|id| !ids.contains(id));
        }
        self.escorts.retain(|escort| !escort.troops.is_empty());
        // 첫 사단이 빠졌으면 차례가 달라진다. 이 차례가 아닌 계획은 다시 읽히지 않는다.
        self.escorts
            .sort_unstable_by(|a, b| a.troops.cmp(&b.troops));
    }
}

impl Desk {
    /// 군함과 사단을 함께 고른 우클릭. 바다를 건너야 하는 사단 가운데 가장 많은 수가 배를 타는 해안에 모두 모은다. 하나라도 이미 바다에
    /// 있으면 바다에서 모은다: 가장 많은 수가 있는 바다나, 가장 많은 수가 배를 타는 해안의 앞바다다. 거기까지 올 수 없는 사단과 목적지까지
    /// 걸어갈 수 있는 사단은 따로 우클릭한 것처럼 바로 간다. 아무도 가지 못하면 첫 까닭으로 거부한다.
    pub(crate) fn escort(
        &mut self,
        map: &Map,
        pathfinder: &mut Pathfinder,
        ships: &[DivisionId],
        troops: &[DivisionId],
        to: ProvinceId,
    ) -> Result<(), Refusal> {
        if to.index() >= map.provinces.len() {
            return Err(Refusal::UnknownProvince);
        }
        if map.is_sea(to) {
            return Err(Refusal::InvalidTarget);
        }
        let in_order = |mut ids: Vec<DivisionId>| {
            ids.sort_unstable();
            ids.dedup();
            ids
        };
        let troops = in_order(troops.to_vec());
        // 사단마다 배를 타는 곳과 그 앞바다. 걸어가는 사단은 없다.
        let boards: BTreeMap<_, _> = troops
            .iter()
            .filter_map(|&id| Some((id, self.boarding(map, pathfinder, id, to)?)))
            .collect();
        let count = |at: &(ProvinceId, ProvinceId)| boards.values().filter(|b| *b == at).count();
        // 같은 수면 번호가 작은 사단의 것이다(`max_by_key`는 뒤의 것을 고르므로 거꾸로 본다).
        let Some(&(gather, waters)) = boards.values().rev().max_by_key(|at| count(at)) else {
            return self.each_goes(map, pathfinder, &troops, to);
        };
        // 바다의 사단은 뭍에서 모일 수 없다. 뭍의 사단은 앞바다로 나올 수 있다.
        // 적의 칸에 들어가 싸우는 사단이 바로 배를 타면, 그 칸에 모여 기다릴 수 없으므로 역시 앞바다에서 모은다.
        let afloat = boards.values().any(|&(at, _)| map.is_sea(at)) || !self.ours(gather);
        let gather = if afloat { waters } else { gather };
        let reaches = |desk: &Self, pathfinder: &mut Pathfinder, ship: DivisionId| {
            let i = desk.commandable(ship).ok()?;
            let d = &desk.divisions[i];
            let unit = map.unit_type(d.unit_type);
            let there = d.location == waters
                || pathfinder
                    .find_direct(map, unit, |p| desk.ours(p), d.location, waters)
                    .is_some();
            (unit.naval && there).then_some(ship)
        };
        let ships = ships.iter();
        let ships: Vec<_> = ships
            .filter_map(|&ship| reaches(self, pathfinder, ship))
            .collect();
        if ships.is_empty() {
            return Err(Refusal::NoPath);
        }
        let (together, apart): (Vec<_>, Vec<_>) = troops.iter().partition(|&id| {
            boards.contains_key(id) && self.comes_to(map, pathfinder, *id, gather)
        });
        // 아직 아무도 나서지 않았으므로, 하던 이동은 보지 않고 있는 데서부터 센다.
        let come = together.iter().filter_map(|&id| self.find_division(id));
        let come = come.map(|i| self.comes_in(map, pathfinder, i, &VecDeque::new(), gather));
        let come = come.max().unwrap_or(0);
        let due = come.max(self.ships_come(map, pathfinder, &ships, waters));
        let mut resting = BTreeMap::new();
        for &id in &together {
            let rest = self.rest_ashore(map, pathfinder, id, gather, to, due);
            resting.extend(rest.map(|rest| (id, rest)));
        }
        // 내린 해안에서 걸어가는 것이 함께 건너는 것보다 늦지 않으면 되돌아 나올 까닭이 없다. 군함을 기다리지 않고 그대로 간다.
        let goes_on = |id: &DivisionId| matches!(resting.get(id), Some(Rest::GoesOn(_)));
        let (onward, together): (Vec<_>, Vec<_>) = together.into_iter().partition(goes_on);
        let left = self.each_goes(map, pathfinder, &apart, to);
        for id in &onward {
            if let Some(Rest::GoesOn(way)) = resting.remove(id) {
                let index = self.commandable(*id)?;
                self.set_out(map, index, way);
            }
        }
        self.fleets.leave_escort(&onward);
        if together.is_empty() {
            return if onward.is_empty() { left } else { Ok(()) };
        }
        self.fleets.end_chase(&ships);
        self.fleets.leave_escort(&ships);
        self.fleets.leave_escort(&troops);
        for &ship in &ships {
            self.send_division(map, pathfinder, ship, waters)?;
        }
        for &id in &together {
            if let Some(Rest::At(shore)) = resting.get(&id) {
                self.send_division(map, pathfinder, id, *shore)?;
            } else if self.comes_from_land(map, id, gather) {
                self.come_aboard(map, pathfinder, id, gather, due);
            } else {
                self.send_division(map, pathfinder, id, gather)?;
            }
        }
        let escort = Escort {
            ships: in_order(ships),
            troops: together,
            gather,
            waters,
            to,
            sailing: false,
        };
        let mut others = self.fleets.escorts.iter();
        let at = others.position(|other| other.troops > escort.troops);
        let at = at.unwrap_or(self.fleets.escorts.len());
        self.fleets.escorts.insert(at, escort);
        self.keep_waiting();
        Ok(())
    }

    /// 사단마다 우클릭한 것처럼 보낸다. 아무도 가지 못하면 첫 까닭이다.
    fn each_goes(
        &mut self,
        map: &Map,
        pathfinder: &mut Pathfinder,
        troops: &[DivisionId],
        to: ProvinceId,
    ) -> Result<(), Refusal> {
        let mut answers = Vec::new();
        for &id in troops {
            let answer = self.send_division(map, pathfinder, id, to);
            if answer.is_ok() {
                self.fleets.leave_escort(&[id]);
            }
            answers.push(answer);
        }
        if answers.contains(&Ok(())) {
            return Ok(());
        }
        answers
            .into_iter()
            .next()
            .unwrap_or(Err(Refusal::NotYourDivision))
    }

    /// 이 사단이 `to`로 가면서 배를 타는 곳과 그 앞바다. 바다에 있으면 둘 다 그 바다다. 걸어서 가거나 갈 수 없으면 `None`이다. 바다에
    /// 있어도 갈 길을 찾아본다: 갈 수 없는 데로 보내면 하던 건너기까지 잃는다.
    fn boarding(
        &self,
        map: &Map,
        pathfinder: &mut Pathfinder,
        id: DivisionId,
        to: ProvinceId,
    ) -> Option<(ProvinceId, ProvinceId)> {
        let d = &self.divisions[self.commandable(id).ok()?];
        let unit = map.unit_type(d.unit_type);
        if unit.naval {
            return None;
        }
        let path = pathfinder.find_direct(map, unit, |p| self.ours(p), d.location, to)?;
        if map.is_sea(d.location) {
            return Some((d.location, d.location));
        }
        let sea = path.iter().position(|&p| map.is_sea(p))?;
        let gather = sea.checked_sub(1).map_or(d.location, |i| path[i]);
        Some((gather, path[sea]))
    }

    /// 모이는 곳까지 올 수 있는가. 뭍에서 모이면 우리 땅으로만 걸어서, 바다에서 모이면 어디서든 배를 타고 온다.
    fn comes_to(
        &self,
        map: &Map,
        pathfinder: &mut Pathfinder,
        id: DivisionId,
        gather: ProvinceId,
    ) -> bool {
        let Ok(i) = self.commandable(id) else {
            return false;
        };
        let d = &self.divisions[i];
        let unit = map.unit_type(d.unit_type);
        if unit.naval {
            return false;
        }
        let from = d.location;
        if from == gather {
            return true;
        }
        if map.is_sea(gather) {
            let way = pathfinder.find_direct(map, unit, |p| self.ours(p), from, gather);
            return way.is_some();
        }
        let way = pathfinder.find_within(map, from, gather, |p| self.ours(p));
        way.is_some()
    }

    /// 바다에서 모이는데 아직 뭍에 있는 사단인가.
    fn comes_from_land(&self, map: &Map, id: DivisionId, gather: ProvinceId) -> bool {
        let at = self.find_division(id);
        map.is_sea(gather) && at.is_some_and(|i| !map.is_sea(self.divisions[i].location))
    }

    /// 뭍의 사단을 모이는 바다로 부른다. 군함보다 먼저 닿으면 거기서 군함 없이 맞고 조직력도 돌아오지 않는다. 그래서 배를 탈 해안까지만
    /// 가서 기다리다가, 모두 모이기까지(`due`)보다 뱃길이 짧지 않을 때 배를 탄다. 갈 길이 없거나 할 일이 없으면 거짓이다.
    fn come_aboard(
        &mut self,
        map: &Map,
        pathfinder: &mut Pathfinder,
        id: DivisionId,
        gather: ProvinceId,
        due: i64,
    ) -> bool {
        let Ok(index) = self.commandable(id) else {
            return false;
        };
        let d = &self.divisions[index];
        let unit = map.unit_type(d.unit_type);
        let Some(mut path) =
            pathfinder.find_direct(map, unit, |p| self.ours(p), d.location, gather)
        else {
            return false;
        };
        let walk = path.iter().take_while(|&&p| !map.is_sea(p)).count();
        let sail = sea_ticks(map, d.location, &path, map.rules.transport_speed);
        // `due`에는 이 사단이 오는 시간도 들어 있다. 그래서 아직 걸을 데가 있으면 늘 해안까지만 간다: 그동안 다른 군함이나 사단이 늦어질 수
        // 있으므로, 배를 탈지는 해안에 닿은 다음에 정한다.
        // 적의 칸에서는 서서 기다릴 수 없다. 거기서 바로 타라는 것은 플레이어가 방금 누른 우클릭뿐이다.
        let waits = walk > 0 || self.ours(d.location);
        if sail < due && waits {
            path.truncate(walk);
        }
        if path == d.path {
            return false; // 기다리거나, 가던 대로 간다
        }
        self.set_out(map, index, path);
        true
    }

    /// 바다에 떠 있는 사단이 모이는 바다에서 나머지를 기다리는 대신 내릴 가까운 우리 해안. 바다에서는 조직력이 돌아오지 않고 적의 군함에
    /// 맞으므로, 내렸다가 다시 모이는 바다로 오는 시간보다 뭍에서 쉬는 시간이 더 길면 내린다. 조직력이 돌아오게 보급이 닿는 해안을 먼저 본다. 그렇지 않거나 내릴 데가 없으면 `None`이다.
    fn rest_ashore(
        &self,
        map: &Map,
        pathfinder: &mut Pathfinder,
        id: DivisionId,
        gather: ProvinceId,
        to: ProvinceId,
        due: i64,
    ) -> Option<Rest> {
        let d = &self.divisions[self.commandable(id).ok()?];
        if !map.is_sea(gather) || !map.is_sea(d.location) {
            return None;
        }
        let unit = map.unit_type(d.unit_type);
        let mut takes = |from, to| {
            let way = pathfinder.find_direct(map, unit, |p| self.ours(p), from, to)?;
            Some(way_ticks(map, unit.speed, from, &way))
        };
        let fed = self.supplied(map);
        let fed = self.nearest_shore(map, d.location, |p| fed[p.index()]);
        let near = self.nearest_shore(map, d.location, |_| true);
        let shore = [fed, near].into_iter().flatten().find(|&shore| {
            let trip = takes(d.location, shore)
                .zip(takes(shore, gather))
                .map(|(there, back)| there + back);
            trip.is_some_and(|trip| due > 2 * trip)
        })?;
        let together = due.saturating_add(takes(gather, to).unwrap_or(i64::MAX));
        let ours = |p| self.ours(p);
        let walk = match shore == to {
            true => Some(VecDeque::new()),
            false => pathfinder.find_within(map, shore, to, ours),
        };
        // 목적지까지의 가장 빠른 길은 이 해안을 지나쳐 배로 더 갈 수 있다. 그래서 여기까지의 뱃길에 뭍길을 이어 붙인다.
        let Some(walk) = walk else {
            return Some(Rest::At(shore));
        };
        let mut way = pathfinder.find_direct(map, unit, ours, d.location, shore)?;
        way.extend(walk);
        // 만을 멀리 돌아야 하면 나머지를 기다려 함께 건너는 것이 먼저 닿는다.
        if way_ticks(map, unit.speed, d.location, &way) > together {
            return Some(Rest::At(shore));
        }
        Some(Rest::GoesOn(way))
    }

    /// 이 사단이 가던 길(`path`)을 마저 가고, 그 끝에서 모이는 곳까지 가는 데 드는 틱. 해안에서 기다리거나 내리러 가는 사단은 거기서 다시
    /// 나오는 데까지 센다. 갈 길이 없으면 0이다: 기다릴 사단이 아니다.
    fn comes_in(
        &self,
        map: &Map,
        pathfinder: &mut Pathfinder,
        i: usize,
        path: &VecDeque<ProvinceId>,
        gather: ProvinceId,
    ) -> i64 {
        let d = &self.divisions[i];
        let unit = map.unit_type(d.unit_type);
        let (sail, walk) = (map.rules.transport_speed, unit.speed);
        // 첫 칸에서 이미 간 만큼을 뺀다.
        let gone = match path.front() {
            Some(&next) if map.step_cost(d.location, next).is_some() => d.progress / (walk * 1000),
            Some(_) => d.progress / (sail * 1000),
            None => 0,
        };
        let left = way_ticks(map, walk, d.location, path) - gone;
        let end = path.back().copied().unwrap_or(d.location);
        if end == gather {
            return left;
        }
        let rest = pathfinder.find_direct(map, unit, |p| self.ours(p), end, gather);
        rest.map_or(0, |rest| left + way_ticks(map, walk, end, &rest))
    }

    /// 군함과 사단이 모두 모이기까지 남은 틱. 물러나는 사단은 두고 가므로 세지 않는다.
    fn all_come(&self, map: &Map, pathfinder: &mut Pathfinder, escort: &Escort) -> i64 {
        let troops = escort.troops.iter();
        let troops = troops.filter_map(|&id| self.commandable(id).ok());
        let come = troops.map(|i| {
            let path = &self.divisions[i].path;
            self.comes_in(map, pathfinder, i, path, escort.gather)
        });
        let come = come.max().unwrap_or(0);
        come.max(self.ships_due(map, &escort.ships, escort.waters))
    }

    /// 이 군함들이 `waters`로 가면 모두 닿기까지의 틱. 갈 수 없는 군함은 세지 않는다.
    fn ships_come(
        &self,
        map: &Map,
        pathfinder: &mut Pathfinder,
        ships: &[DivisionId],
        waters: ProvinceId,
    ) -> i64 {
        let ships = ships.iter().filter_map(|&id| self.find_division(id));
        let come = ships.filter_map(|i| {
            let d = &self.divisions[i];
            let unit = map.unit_type(d.unit_type);
            if d.location == waters {
                return Some(0);
            }
            let ours = |p| self.ours(p);
            let way = pathfinder.find_direct(map, unit, ours, d.location, waters)?;
            Some(sea_ticks(map, d.location, &way, unit.speed))
        });
        come.max().unwrap_or(0)
    }

    /// 군함이 모두 앞바다에 닿기까지 남은 틱. 거기로 가지 않는 군함이 있으면 알 수 없으므로 끝이 없는 것으로 본다.
    fn ships_due(&self, map: &Map, ships: &[DivisionId], waters: ProvinceId) -> i64 {
        let ships = ships.iter().filter_map(|&id| self.find_division(id));
        let due = ships.map(|i| {
            let d = &self.divisions[i];
            if d.path.back().copied().unwrap_or(d.location) != waters {
                return i64::MAX;
            }
            let speed = map.unit_type(d.unit_type).speed;
            let left = sea_ticks(map, d.location, &d.path, speed);
            // 첫 칸에서 이미 간 만큼을 뺀다.
            left - d.progress / (speed * 1000)
        });
        due.max().unwrap_or(0)
    }

    /// 모이는 곳에 먼저 닿아 기다리는 사단은 직접 받은 명령을 하고 있다. 그러지 않으면 군단이 제 작전으로 데려간다.
    /// 하나라도 붙들었으면 참이다.
    pub(crate) fn keep_waiting(&mut self) -> bool {
        let mut kept = false;
        for d in &mut self.divisions {
            if self.fleets.is_waiting(d) && d.assignment != Assignment::Manual {
                d.assignment = Assignment::Manual;
                kept = true;
            }
        }
        kept
    }

    /// 새 뷰를 봤다. 모두 모인 호위를 떠나보내고, 군함을 맨 앞 사단에 맞춰 옮기고, 끝난 것과 틀어진 것을 거둔다. 무엇이든 바뀌었으면
    /// 참이다.
    pub(crate) fn accompany(&mut self, map: &Map, pathfinder: &mut Pathfinder) -> bool {
        self.fleets.broken.clear();
        self.fleets.landed.clear();
        // 군단이 해체됐으면 혼자 바다로 내보낼 작전도 없다.
        self.rouse(|_, d| d.corps.is_none());
        if self.fleets.escorts.is_empty() {
            return self.keep_waiting();
        }
        let mut sent = false;
        let before = core::mem::take(&mut self.fleets.escorts);
        let mut escorts = Vec::new();
        for escort in &before {
            let mut escort = escort.clone();
            let mut turned = Vec::new();
            let goes_on = self.go_along(map, pathfinder, &mut escort, &mut sent, &mut turned);
            if goes_on {
                if !turned.is_empty() {
                    self.fleets.broken.push(Broken {
                        troops: turned,
                        why: Unguarded::ShoreLost,
                    });
                }
                escorts.push(escort);
            }
        }
        // 앞 번호의 사단을 잃었으면 차례가 달라진다.
        escorts.sort_unstable_by(|a, b| a.troops.cmp(&b.troops));
        let changed = escorts != before;
        self.fleets.escorts = escorts;
        let kept = self.keep_waiting();
        sent || changed || kept
    }

    /// 호위 하나를 잇는다. 끝났거나 거뒀으면 거짓이다. 길을 빼앗겨 돌아가게 한 사단은 `turned`에 적는다.
    fn go_along(
        &mut self,
        map: &Map,
        pathfinder: &mut Pathfinder,
        escort: &mut Escort,
        sent: &mut bool,
        turned: &mut Vec<DivisionId>,
    ) -> bool {
        if escort.ships.is_empty() {
            return self.give_up(map, pathfinder, escort, Unguarded::SentAway);
        }
        let lives = |id: &DivisionId| self.find_division(*id).is_some();
        escort.ships.retain(lives);
        escort.troops.retain(lives);
        // 떠난 다음에는 내린 사단을 뺀다. 해안에서 싸우거나 져서 물러나는 사단은 바다로 밀려날 수 있어 아직 지킨다. 떠나기 전에는
        // 무너졌거나 모이는 곳까지 갈 길이 끊겨 멈춘 사단을 두고 간다.
        // 바다에서 모이면, 뭍에 선 사단은 군함이 가까워지기를 기다리는 것이다. 거기로 나갈 길이 있는 동안만 그렇다.
        let gather = escort.gather;
        // 배를 탈 해안을 빼앗겼으면 치러 들어가지 않는다. 바다에서 모이면 만날 곳은 그대로라 다른 우리 해안으로 돌린다. 뭍에서 모이면 모일
        // 곳이 없어진 것이라 모두 멈추고, 그러면 호위도 끝난다.
        let mut cut_off = Vec::new();
        if !escort.sailing {
            for &id in &escort.troops {
                match self.road_to_board(map, id) {
                    Road::Open => continue,
                    Road::Lost if self.comes_another_way(map, pathfinder, id, gather) => {
                        turned.push(id);
                    }
                    Road::Lost | Road::Fight => {
                        self.stand_or_fight_on(map, id);
                        cut_off.push(id);
                    }
                }
                *sent = true;
            }
        }
        let mut coming = Vec::new();
        if !escort.sailing {
            coming.extend(escort.troops.iter().copied().filter(|&id| {
                let at = self.find_division(id);
                at.is_some_and(|i| self.divisions[i].path.is_empty())
                    && !cut_off.contains(&id)
                    && self.comes_from_land(map, id, gather)
                    && self.comes_to(map, pathfinder, id, gather)
            }));
        }
        let stays = |id: &DivisionId| {
            self.find_division(*id).is_some_and(|i| {
                let d = &self.divisions[i];
                if escort.sailing {
                    let boards = d.path.iter().any(|&p| map.is_sea(p));
                    return boards || d.retreating || at_sea(map, d).is_some();
                }
                let comes = d.location == escort.gather || coming.contains(id);
                let comes = comes || !d.path.is_empty();
                !d.retreating && comes && !cut_off.contains(id)
            })
        };
        let (stay, gone): (Vec<_>, Vec<_>) = escort.troops.iter().partition(|id| stays(id));
        escort.troops = stay;
        // 내린 사단은 갈 데가 남았거나 다 왔다. 배를 타기 전에 무너진 사단은 그렇지 않다.
        let landed = |id: &DivisionId| {
            let d = self.find_division(*id).map(|i| &self.divisions[i]);
            d.is_some_and(|d| !d.path.is_empty() || d.location == escort.to)
        };
        let (ashore, left): (Vec<_>, Vec<_>) = gone
            .into_iter()
            .partition(|id| escort.sailing && landed(id));
        let (cut_off, left): (Vec<_>, Vec<_>) =
            left.into_iter().partition(|id| cut_off.contains(id));
        for (troops, why) in [
            (left, Unguarded::LeftBehind),
            (cut_off, Unguarded::ShoreLost),
        ] {
            if !troops.is_empty() {
                self.fleets.broken.push(Broken { troops, why });
            }
        }
        if escort.troops.is_empty() && !escort.sailing {
            // 떠나기도 전에 함께 갈 사단이 없어졌다. 군함도 함대의 `X`처럼 멈추거나, 지키던 자리로 돌아간다.
            for &ship in &escort.ships {
                let _ = self.recall(map, ship); // 물러나는 군함은 거둘 명령이 없다
            }
            *sent = true;
            return false;
        }
        if escort.troops.is_empty() {
            // 모두 내렸다. 지키던 함대는 이제 지키기가 제자리로 부르고, 나머지는 여기 앞바다에 선다.
            let last = ashore.first().and_then(|&id| self.find_division(id));
            if let Some(i) = last.filter(|_| !escort.ships.is_empty()) {
                self.fleets.landed.push(Landed {
                    ships: escort.ships.clone(),
                    at: self.divisions[i].location,
                });
            }
            return false;
        }
        // 지친 군함은 지나는 적을 치지 못한다. 모두 지쳤으면 지키는 배가 없는 것이다.
        let fit = |&ship: &DivisionId| {
            let at = self.find_division(ship);
            at.is_some_and(|i| org_permille(map, &self.divisions[i]) >= WORN)
        };
        if !escort.ships.iter().any(fit) {
            return self.give_up(map, pathfinder, escort, Unguarded::Worn);
        }
        if !escort.sailing && self.is_gathered(escort) {
            // 모이는 동안 땅의 주인이 바뀌었을 수 있어 길을 지금 찾는다.
            let Some(way) = self.way_over(map, pathfinder, escort) else {
                return self.give_up(map, pathfinder, escort, Unguarded::NoWay);
            };
            for &id in &escort.troops {
                if let Ok(index) = self.commandable(id) {
                    self.set_out(map, index, way.clone());
                    *sent = true;
                }
            }
            escort.sailing = true;
        }
        // 져서 물러나는 군함은 빠진다. 물러날 바다가 한 틱 거리면 다음 뷰에서는 이미 다 물러났으므로, 사단이 아직 배를 타는 중이어도 지금
        // 뺀다. 두면 다시 불려 간다.
        let before = escort.ships.clone();
        escort.ships.retain(|&ship| {
            let at = self.find_division(ship);
            at.is_some_and(|i| !self.divisions[i].retreating)
        });
        let beside = match escort.sailing {
            true => self.beside_the_first(map, escort),
            false => Some((escort.waters, Vec::new())),
        };
        let lag = i64::try_from(self.lag).map_or(MAX_LEAD, |lag| lag.min(MAX_LEAD));
        let Some((here, ahead)) = beside else {
            return true; // 떠 있는 사단이 없다. 군함은 있던 데서 기다린다.
        };
        // 거기로 갈 길이 없는 군함도 빠진다.
        escort.ships.retain(|&ship| {
            let Some(i) = self.find_division(ship) else {
                return false;
            };
            let d = &self.divisions[i];
            // 저마다 제 빠르기로 그 사단과 같은 틱에 닿게 나선다. 이미 나선 군함은 남은 틱이 함께 줄어 가던 대로 간다. 뷰가 늦으면 명령도 그만큼
            // 늦게 닿으므로 그만큼 먼저 낸다.
            let speed = map.unit_type(d.unit_type).speed;
            // 벌써 앞 바다에 가 있는 군함은 거기서부터 센다.
            let there = ahead.iter().position(|next| next.at == d.location);
            let start = there.map_or(0, |at| at + 1);
            // 군함이 닿은 것을 보고서 다음 걸음을 내면 늦으므로, 걸음을 더해 가며 쉬지 않고 가야 하는 데까지 센다.
            let mut takes = 0;
            let due = ahead.iter().enumerate().take_while(|(index, next)| {
                if *index < start {
                    return true;
                }
                takes += match *index == start {
                    true => ticks(next.cost, d, speed),
                    false => steps(next.cost, speed),
                };
                next.left <= takes + lag
            });
            // 뷰가 늦으면 다음 바다에 닿은 것을 보고 그다음으로 내보내서는 늦을 수 있어, 때가 된 데까지 한 번에 보낸다.
            let due = due.take(if lag > 0 { ahead.len() } else { 1 }).count();
            let at = due.checked_sub(1).map_or(here, |last| ahead[last].at);
            let bound = d.path.back().copied().unwrap_or(d.location);
            // 벌써 더 앞으로 간 군함을 도로 부르지 않는다.
            if bound == at || ahead[due..].iter().any(|next| next.at == bound) {
                return true;
            }
            let went = self.send_division(map, pathfinder, ship, at).is_ok();
            *sent |= went;
            went
        });
        if escort.ships.is_empty() {
            let beaten = |&ship: &DivisionId| {
                let at = self.find_division(ship);
                at.is_some_and(|i| self.divisions[i].retreating)
            };
            let why = match before.iter().any(beaten) {
                true => Unguarded::Worn,
                false => Unguarded::NoWay,
            };
            return self.give_up(map, pathfinder, escort, why);
        }
        if !escort.sailing {
            let due = self.all_come(map, pathfinder, escort);
            for id in coming {
                *sent |= self.come_aboard(map, pathfinder, id, gather, due);
            }
            // 군함이나 다른 사단이 늦어졌거나 내리려던 해안을 빼앗겼으면 바다의 사단이 어디서 기다릴지 다시 정한다. 우리 해안으로 가는 사단은 그대로 간다.
            let mut goes_on = Vec::new();
            for &id in &escort.troops {
                let Ok(i) = self.commandable(id) else {
                    continue;
                };
                let d = &self.divisions[i];
                let end = d.path.back().copied().unwrap_or(d.location);
                if !map.is_sea(gather) || !map.is_sea(d.location) || self.ours(end) {
                    continue;
                }
                let goal = match self.rest_ashore(map, pathfinder, id, gather, escort.to, due) {
                    Some(Rest::At(shore)) => shore,
                    Some(Rest::GoesOn(way)) => {
                        self.set_out(map, i, way);
                        *sent = true;
                        goes_on.push(id);
                        continue;
                    }
                    None => gather,
                };
                if goal != end {
                    *sent |= self.send_division(map, pathfinder, id, goal).is_ok();
                }
            }
            escort.troops.retain(|id| !goes_on.contains(id));
            if escort.troops.is_empty() {
                return false;
            }
        }
        true
    }

    /// 떠나기 전의 사단이 배를 탈 곳까지 갈 수 있는가. 그대로 두면 빼앗긴 칸을 치러 들어간다.
    fn road_to_board(&self, map: &Map, id: DivisionId) -> Road {
        let Ok(i) = self.commandable(id) else {
            return Road::Open; // 물러나는 사단은 두고 간다
        };
        let d = &self.divisions[i];
        if map.is_sea(d.location) {
            return Road::Open;
        }
        if !self.ours(d.location) {
            // 우리 땅이나 바다로 가던 길이 남았으면 서버의 사단은 이기지 않고도 그리로 나간다(rules.md §1). 그 길을 거두지 않는다: 뷰가 늦으면
            // 이미 나온 사단을 도로 들여보내게 된다.
            let leaves = d
                .next_province()
                .is_some_and(|p| self.ours(p) || map.is_sea(p));
            return if leaves { Road::Open } else { Road::Fight };
        }
        let mut walk = d.path.iter().take_while(|&&p| !map.is_sea(p));
        let lost = walk.any(|&p| !self.ours(p));
        if lost { Road::Lost } else { Road::Open }
    }

    /// 호위에서 빠지는 뭍의 사단을 멈춘다. 이미 적의 칸에 들어가 싸우고 있으면 그 싸움을 잇는다. [`Desk::recall`]은 플레이어의 `X`와 같아서
    /// 싸우던 칸에서 스스로 걸어 나오게 한다: 이기던 싸움을 버린다.
    ///
    /// 뷰가 늦으면 앞에 낸 길 가운데 하나가 이미 닿아 서버의 사단은 그 칸을 나왔을 수 있다. 어느 길이 그랬는지는 다 알 수 없으므로, 나온 것을 보면
    /// 도로 들여보내지 않고 거기 서게 표시한다.
    fn stand_or_fight_on(&mut self, map: &Map, id: DivisionId) {
        if let Ok(i) = self.commandable(id) {
            self.set_out(map, i, VecDeque::new());
            self.divisions[i].landing = self.divisions[i].entered_from.is_some();
        }
    }

    /// 우리 땅에서 길을 빼앗긴 사단을 우리 땅으로만 돌아서 모이는 곳으로 보낸다. 바다에서 모이면 다른 해안에서 타도 된다. 그런 길이 없으면
    /// 거짓이다.
    fn comes_another_way(
        &mut self,
        map: &Map,
        pathfinder: &mut Pathfinder,
        id: DivisionId,
        gather: ProvinceId,
    ) -> bool {
        let Ok(i) = self.commandable(id) else {
            return false;
        };
        let d = &self.divisions[i];
        let unit = map.unit_type(d.unit_type);
        let ours = |p| self.ours(p);
        let way = match map.is_sea(gather) {
            true => pathfinder.find_direct(map, unit, ours, d.location, gather),
            false => pathfinder.find_within(map, d.location, gather, ours),
        };
        let Some(mut way) = way else {
            return false;
        };
        // 해안에서 기다린다. 배를 언제 탈지는 거기 닿은 다음에 정한다([`Desk::come_aboard`]).
        let walk = way.iter().take_while(|&&p| !map.is_sea(p)).count();
        way.truncate(walk);
        self.set_out(map, i, way);
        true
    }

    /// 군함이 모두 앞바다에, 사단이 모두 모이는 곳에 섰는가.
    fn is_gathered(&self, escort: &Escort) -> bool {
        let stands = |ids: &[DivisionId], at: ProvinceId| {
            let mut all = ids.iter().filter_map(|&id| self.find_division(id));
            all.all(|i| self.divisions[i].location == at && self.divisions[i].path.is_empty())
        };
        stands(&escort.ships, escort.waters) && stands(&escort.troops, escort.gather)
    }

    /// 모인 곳에서 군함이 기다리는 바다를 지나 가는 길. 모두 이 길로 함께 간다. 사단마다 제 길을 찾으면, 빠른 병종은 옆 항구까지
    /// 걸어가 짧은 바다를 건너려고 갈라진다. 모인 곳으로 되돌아가지 않는, 번호가 가장 작은 사단의 길이다.
    fn way_over(
        &self,
        map: &Map,
        pathfinder: &mut Pathfinder,
        escort: &Escort,
    ) -> Option<VecDeque<ProvinceId>> {
        let Escort {
            gather, waters, to, ..
        } = *escort;
        let mut way = escort.troops.iter().find_map(|&id| {
            let unit = map.unit_type(self.divisions[self.find_division(id)?].unit_type);
            let way =
                pathfinder.find_direct(map, unit, |p| p != gather && self.ours(p), waters, to)?;
            (!way.contains(&gather)).then_some(way)
        })?;
        if gather != waters {
            way.push_front(waters);
        }
        Some(way)
    }

    /// 떠 있는 사단 가운데 맨 앞의 것이 있는 바다와, 거기서 바다로 더 가면 지날 바다들.
    pub(crate) fn beside_the_first(
        &self,
        map: &Map,
        escort: &Escort,
    ) -> Option<(ProvinceId, Vec<Ahead>)> {
        let troops = escort.troops.iter();
        let troops = troops.filter_map(|&id| self.find_division(id));
        let troops: Vec<_> = troops.map(|i| &self.divisions[i]).collect();
        let afloat = troops.iter().filter_map(|d| Some((*d, at_sea(map, d)?)));
        // 갈 길이 남은 사단 가운데 가장 앞선 것. 모두 서 있으면 번호가 가장 작은 것이다.
        let first = afloat.min_by_key(|(d, _)| (d.path.is_empty(), d.path.len(), d.id));
        // 뷰가 늦으면 배에 탄 것을 보았을 때는 이미 얼마쯤 간 뒤다. 그래서 타고 있는 사단부터 본다.
        let boards = |d: &&&Division| d.next_province().is_some_and(|p| map.is_sea(p));
        let boarding = match first {
            None if self.lag > 0 => troops.iter().filter(boards).min_by_key(|d| d.path.len()),
            _ => None,
        };
        let (first, start) = first.or(boarding.map(|d| (*d, d.location)))?;
        let speed = map.rules.transport_speed;
        let (mut ahead, mut from, mut left) = (Vec::new(), start, 0);
        for &at in first.path.iter().take_while(|&&p| map.is_sea(p)) {
            let cost = map.lanes(from).iter().find(|lane| lane.to == at);
            let Some(cost) = cost.and_then(|lane| lane.cost) else {
                break;
            };
            left += match ahead.is_empty() {
                true => ticks(cost, first, speed),
                false => steps(cost, speed),
            };
            ahead.push(Ahead { at, cost, left });
            from = at;
        }
        // 타고 있는 사단에게는 곧 뜰 바다가 지금 있는 바다다.
        let here = match boarding {
            Some(_) if !ahead.is_empty() => ahead.remove(0).at,
            _ => start,
        };
        Some((here, ahead))
    }

    /// 사단의 `X`. 호위에 든 사단이면 [`Desk::call_ashore`]처럼 거둔다. 호위에서 빼는 것은 [`Desk::recall_ship`]이 한다.
    pub(crate) fn recall_from_escort(
        &mut self,
        map: &Map,
        pathfinder: &mut Pathfinder,
        id: DivisionId,
    ) -> Result<(), Refusal> {
        let mut escorts = self.fleets.escorts.iter();
        let escort = escorts.find(|escort| escort.troops.contains(&id)).cloned();
        match escort {
            Some(escort) => self.call_ashore(map, pathfinder, id, &escort),
            None => self.recall(map, id),
        }
    }

    /// 호위에 든 사단 하나의 명령을 거둔다.
    ///
    /// 바다에서 모이던 사단은 아직 건너기 시작하지 않았다. 군함 없이 건너편으로 보내지 않고, 가장 가까운 우리 해안에 내려 멈추게 한다.
    /// 그런 해안이 없거나 가는 도중에 빼앗기면 바다에 선다. 떠난 다음이면 가던 해안에 내린 다음 멈춘다.
    fn call_ashore(
        &mut self,
        map: &Map,
        pathfinder: &mut Pathfinder,
        id: DivisionId,
        escort: &Escort,
    ) -> Result<(), Refusal> {
        let at = self.divisions[self.commandable(id)?].location;
        if escort.sailing || !map.is_sea(at) {
            return self.recall(map, id);
        }
        let shore = self.nearest_shore(map, at, |_| true);
        if let Some(shore) = shore {
            self.send_division(map, pathfinder, id, shore)?;
        }
        self.recall(map, id)?;
        self.returning.extend(shore.map(|shore| (id, shore)));
        Ok(())
    }

    /// 이 바다에서 뱃길로 가장 가까운, `fits`인 우리 해안. 같은 거리면 적과 맞닿지 않은 곳이, 그다음은 번호가 작은 곳이 먼저다.
    fn nearest_shore(
        &self,
        map: &Map,
        from: ProvinceId,
        fits: impl Fn(ProvinceId) -> bool,
    ) -> Option<ProvinceId> {
        let foe = |p: ProvinceId| self.control[p.index()].is_some_and(|of| of != self.faction);
        let mut seen = vec![false; map.provinces.len()];
        // 가까운 것부터 꺼내려고 거리를 뒤집어 넣는다.
        let mut queue = BinaryHeap::from([Reverse((0, false, from))]);
        while let Some(Reverse((far, _, at))) = queue.pop() {
            if core::mem::replace(&mut seen[at.index()], true) {
                continue;
            }
            if !map.is_sea(at) {
                if fits(at) {
                    return Some(at);
                }
                continue;
            }
            for lane in map.lanes(at) {
                let open = map.is_sea(lane.to) || self.ours(lane.to);
                if let Some(cost) = lane.cost.filter(|_| open) {
                    let front = map.roads(lane.to).iter().any(|road| foe(road.to));
                    queue.push(Reverse((far + cost, front, lane.to)));
                }
            }
        }
        None
    }

    /// 칸마다, 우리 땅으로 이어 보급의 근원에 닿는가. 닿지 않는 땅에서는 조직력이 돌아오지 않는다.
    fn supplied(&self, map: &Map) -> Vec<bool> {
        let mut fed = vec![false; map.provinces.len()];
        let all = (0..fed.len()).map(ProvinceId::from_index);
        let mut queue: Vec<_> = all
            .filter(|&p| {
                self.ours(p) && sim::is_source(self.hubs[p.index()], self.factories[p.index()])
            })
            .collect();
        while let Some(at) = queue.pop() {
            if core::mem::replace(&mut fed[at.index()], true) {
                continue;
            }
            let roads = map.roads(at).iter().filter(|road| road.passable());
            queue.extend(roads.map(|road| road.to).filter(|&p| self.ours(p)));
        }
        fed
    }

    /// 군함을 잃었다. 적의 칸에서 싸우다 나오던 사단은 다음 칸에 서고, 거기서부터 뭍이 이어지면 해안까지만 간다. 나오는 걸음은 거두지 않는다:
    /// 뷰가 늦을 때 이미 나온 사단을 도로 들여보내게 된다.
    fn come_out_alone(&mut self, map: &Map, i: usize) {
        let path = &mut self.divisions[i].path;
        let walk = path.iter().take_while(|&&p| !map.is_sea(p)).count();
        path.truncate(walk.max(1));
    }

    /// 호위를 거두고 까닭을 적는다. 사단마다 `X`를 누른 것과 같다. 다만 적의 칸에 들어가 싸우고 있으면 스스로 물러나게 하지 않는다: 갈 길이
    /// 없으면 그 칸을 차지할 때까지 싸우고, 나오던 길이 있으면 나와서 선다. 플레이어가 그 싸움을 거두라고 한 것이 아니고,
    /// 배에서 내렸으면 바다에는 군함을 이긴 적이 있다.
    fn give_up(
        &mut self,
        map: &Map,
        pathfinder: &mut Pathfinder,
        escort: &Escort,
        why: Unguarded,
    ) -> bool {
        self.stand_down(map, pathfinder, escort);
        self.fleets.broken.push(Broken {
            troops: escort.troops.clone(),
            why,
        });
        false
    }

    /// 군함이 다른 사람에게 넘어갔다. 사단의 명령을 거두되, 아직 떠나지 않은 사단은 군단의 작전으로 돌아가지 않고 다음 명령을 기다린다:
    /// 돌아가면 그 작전이 군함 없이 바다로 내보낸다. 이미 바다를 건너는 사단은 가던 해안에 내린 다음 군단의 일을 한다.
    pub(crate) fn part_from_ships(
        &mut self,
        map: &Map,
        pathfinder: &mut Pathfinder,
        escort: &Escort,
    ) {
        self.stand_down(map, pathfinder, escort);
        let waits = |id: &DivisionId| {
            let d = self.find_division(*id).map(|i| &self.divisions[i]);
            d.is_some_and(|d| d.corps.is_some() && !(escort.sailing && at_sea(map, d).is_some()))
        };
        let waiting: Vec<_> = escort.troops.iter().copied().filter(waits).collect();
        for &id in &waiting {
            // 모이는 군단은 바다에 있는 사단도 불러 건너편으로 데려간다. 이 사단은 부름을 따르지 않고 돌아가던 해안에 내린다.
            let i = self.find_division(id);
            let d = i.map(|i| &mut self.divisions[i]);
            if let Some(d) =
                d.filter(|d| d.assignment == Assignment::Rally && map.is_sea(d.location))
            {
                d.finish_crossing(map);
            }
        }
        self.fleets.leave_waiting(&waiting);
        self.keep_waiting();
    }

    /// 군함을 잃고 기다리던 사단 가운데 `told`인 것은 이제 군단의 일을 한다.
    pub(crate) fn rouse(&mut self, told: impl Fn(&Self, &Division) -> bool) {
        for id in self.fleets.unguarded.clone() {
            let Some(i) = self.find_division(id) else {
                self.fleets.leave_escort(&[id]); // 잃은 사단이다
                continue;
            };
            if told(self, &self.divisions[i]) {
                self.fleets.leave_escort(&[id]);
                finish_orders(&mut self.armies, &mut self.divisions[i]);
            }
        }
    }

    /// 호위를 잃은 사단의 명령을 거둔다.
    pub(crate) fn stand_down(&mut self, map: &Map, pathfinder: &mut Pathfinder, escort: &Escort) {
        for &id in &escort.troops {
            let Some(i) = self.find_division(id) else {
                continue;
            };
            // 물러나는 사단은 거둘 명령이 없다.
            if self.divisions[i].entered_from.is_none() {
                let _ = self.call_ashore(map, pathfinder, id, escort);
            } else if matches!(self.road_to_board(map, id), Road::Fight) {
                self.stand_or_fight_on(map, id);
            } else if self.commandable(id).is_ok() {
                self.come_out_alone(map, i);
            }
        }
    }
}

/// 이 사단이 떠 있는 바다. 내리려고 해안에서 싸우고 있으면 떠나온 바다다. 땅에 있으면 `None`이다.
fn at_sea(map: &Map, d: &Division) -> Option<ProvinceId> {
    let sea = |p: ProvinceId| map.is_sea(p).then_some(p);
    sea(d.location).or_else(|| d.entered_from.and_then(sea))
}

/// 뷰가 늦을 때 군함이 먼저 나서는 틱의 한도. 먼저 나선 만큼 사단이 앞 바다에 군함 없이 남으므로, 늦음을 크게 잘못 재거나 접속이 잠깐
/// 멎었던 뒤에도 군함이 멀리 앞서지 않게 한다. 가장 빠른 배속(초당 20틱)에서 0.4초다.
const MAX_LEAD: i64 = 8;

/// 맨 앞의 사단이 지날 바다.
pub(crate) struct Ahead {
    pub at: ProvinceId,
    /// 바로 앞 칸에서 거기까지의 거리에 든 비용.
    cost: i64,
    /// 그 사단이 닿기까지 남은 틱.
    left: i64,
}

/// `cost`인 구간을 이만큼의 빠르기로 마저 가는 데 드는 틱.
fn ticks(cost: i64, d: &Division, speed: i64) -> i64 {
    steps(cost - d.progress, speed)
}

/// 떠나기 전의 사단이 배를 탈 곳까지 가는 길.
enum Road {
    /// 그대로 간다.
    Open,
    /// 우리 땅에 서 있는데 앞의 칸을 빼앗겼다.
    Lost,
    /// 적의 칸에 들어가 싸우는데 거기서 나갈 길을 받아 두지 않았다. 새 길을 주어 불러내지 않고 싸움을 잇게 한다.
    Fight,
}

/// 나머지가 모이려면 멀었을 때 바다의 사단이 하는 일.
enum Rest {
    /// 이 해안에 내려 기다린다.
    At(ProvinceId),
    /// 내린 데서 목적지까지 걸어가는 것이 함께 건너는 것보다 늦지 않다. 가까운 해안에 내려 거기서 걷는 길이다.
    GoesOn(VecDeque<ProvinceId>),
}

/// `from`에서 이 길을 걷고 배로 지나는 데 드는 틱. `speed`는 걷는 빠르기다.
fn way_ticks(map: &Map, speed: i64, from: ProvinceId, path: &VecDeque<ProvinceId>) -> i64 {
    let starts = core::iter::once(&from).chain(path);
    let walks = starts
        .zip(path)
        .filter_map(|(&at, &next)| map.step_cost(at, next));
    let walk: i64 = walks.map(|cost| steps(cost, speed)).sum();
    walk + sea_ticks(map, from, path, map.rules.transport_speed)
}

/// `from`에서 이 길을 가며 배로 지나는 데 드는 틱. 걷는 구간은 세지 않는다.
fn sea_ticks(map: &Map, from: ProvinceId, path: &VecDeque<ProvinceId>, speed: i64) -> i64 {
    let starts = core::iter::once(&from).chain(path);
    let legs = starts.zip(path).filter_map(|(&at, &next)| {
        let lane = map.lanes(at).iter().find(|lane| lane.to == next)?;
        lane.cost
    });
    legs.map(|cost| steps(cost, speed)).sum()
}

/// 처음부터 끝까지 가는 데 드는 틱.
fn steps(cost: i64, speed: i64) -> i64 {
    let step = speed * 1000;
    (cost + step - 1) / step // 올림
}
