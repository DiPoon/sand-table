//! 호위(operations.md §5.11): 군함과 사단을 함께 골라 바다 건너를 우클릭하면 함께 건넌다.
//!
//! 사단은 배를 탈 해안에 모여 기다리고, 군함은 그 앞바다에 선다. 모두 모이면 한꺼번에 떠난다. 군함은 맨 앞 사단과 같은 바다에
//! 머물다가, 그 사단과 같은 틱에 다음 바다에 닿도록 나선다. 군함이 함께 있는 바다에서는 사단이 맞지 않는다(rules.md §11).
//!
//! 걸어 둔 명령이라 계획대로일 때만 저절로 잇는다. 나설 군함이 없어지면 사단의 명령을 거둔다: 땅에 있으면 멈추고, 바다에 있으면
//! 가던 해안에 내린 다음 멈춘다.

use alloc::vec::Vec;

use sim::{DivisionId, ProvinceId};

use crate::desk::{Desk, org_permille};
use crate::division::{Assignment, Division};
use crate::fleets::Fleets;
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

impl Fleets {
    /// 이 군함은 호위하고 있는가. 그동안 지키기는 부리지 않는다.
    pub(crate) fn is_escorting(&self, ship: DivisionId) -> bool {
        self.escorts
            .iter()
            .any(|escort| escort.ships.contains(&ship))
    }

    /// 이 사단은 모이는 곳에서 군함과 나머지 사단을 기다리는가.
    pub(crate) fn is_waiting(&self, d: &Division) -> bool {
        d.path.is_empty()
            && !d.retreating
            && self.escorts.iter().any(|escort| {
                let here = !escort.sailing && d.location == escort.gather;
                here && escort.troops.binary_search(&d.id).is_ok()
            })
    }

    /// 다른 명령을 받은 군함과 사단을 호위에서 뺀다. 군함이 남지 않은 호위는 다음 뷰에서 [`Desk::accompany`]가 거둔다.
    pub(crate) fn leave_escort(&mut self, ids: &[DivisionId]) {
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
    /// 군함과 사단을 함께 고른 우클릭. 바다를 건너야 하는 사단 가운데 가장 많은 수가 배를 타는 해안에 모두 모은다. 거기로 걸어갈 수
    /// 없는 사단과 걸어서 갈 수 있는 사단은 따로 우클릭한 것처럼 바로 간다. 아무도 가지 못하면 첫 까닭으로 거부한다.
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
        let boards: Vec<_> = troops
            .iter()
            .filter_map(|&id| self.boarding(map, pathfinder, id, to))
            .collect();
        let count = |at: &(ProvinceId, ProvinceId)| boards.iter().filter(|b| *b == at).count();
        // 같은 수면 번호가 작은 사단의 것이다(`max_by_key`는 뒤의 것을 고르므로 거꾸로 본다).
        let Some(&(gather, waters)) = boards.iter().rev().max_by_key(|at| count(at)) else {
            return self.each_goes(map, pathfinder, &troops, to);
        };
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
        let (together, apart): (Vec<_>, Vec<_>) = troops
            .iter()
            .partition(|&&id| self.walks_to(map, pathfinder, id, gather));
        let left = self.each_goes(map, pathfinder, &apart, to);
        if together.is_empty() {
            return left;
        }
        self.fleets.end_chase(&ships);
        self.fleets.leave_escort(&ships);
        self.fleets.leave_escort(&troops);
        for &ship in &ships {
            self.send_division(map, pathfinder, ship, waters)?;
        }
        for &id in &together {
            self.send_division(map, pathfinder, id, gather)?;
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

    /// 이 사단이 `to`로 가면서 배를 타는 곳과 그 앞바다. 바다에 있으면 둘 다 그 바다다. 걸어서 가거나 갈 수 없으면 `None`이다.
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
        if map.is_sea(d.location) {
            return Some((d.location, d.location));
        }
        let path = pathfinder.find_direct(map, unit, |p| self.ours(p), d.location, to)?;
        let sea = path.iter().position(|&p| map.is_sea(p))?;
        let gather = sea.checked_sub(1).map_or(d.location, |i| path[i]);
        Some((gather, path[sea]))
    }

    /// 배를 타는 곳까지 우리 땅으로만, 바다에서 모이면 바다로만 갈 수 있는가.
    fn walks_to(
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
            return map.is_sea(from) && way.is_some();
        }
        let way = pathfinder.find_within(map, from, gather, |p| self.ours(p));
        way.is_some()
    }

    /// 모이는 곳에 먼저 닿아 기다리는 사단은 직접 받은 명령을 하고 있다. 그러지 않으면 군단이 제 작전으로 데려간다.
    pub(crate) fn keep_waiting(&mut self) {
        for d in &mut self.divisions {
            if self.fleets.is_waiting(d) {
                d.assignment = Assignment::Manual;
            }
        }
    }

    /// 새 뷰를 봤다. 모두 모인 호위를 떠나보내고, 군함을 맨 앞 사단에 맞춰 옮기고, 끝난 것과 틀어진 것을 거둔다. 무엇이든 바뀌었으면
    /// 참이다.
    pub(crate) fn accompany(&mut self, map: &Map, pathfinder: &mut Pathfinder) -> bool {
        if self.fleets.escorts.is_empty() {
            return false;
        }
        let mut sent = false;
        let before = core::mem::take(&mut self.fleets.escorts);
        let mut escorts = Vec::new();
        for escort in &before {
            let mut escort = escort.clone();
            let goes_on = self.go_along(map, pathfinder, &mut escort, &mut sent);
            if goes_on {
                escorts.push(escort);
            }
        }
        // 앞 번호의 사단을 잃었으면 차례가 달라진다.
        escorts.sort_unstable_by(|a, b| a.troops.cmp(&b.troops));
        let changed = escorts != before;
        self.fleets.escorts = escorts;
        self.keep_waiting();
        sent || changed
    }

    /// 호위 하나를 잇는다. 끝났거나 거뒀으면 거짓이다.
    fn go_along(
        &mut self,
        map: &Map,
        pathfinder: &mut Pathfinder,
        escort: &mut Escort,
        sent: &mut bool,
    ) -> bool {
        escort
            .ships
            .retain(|&ship| self.find_division(ship).is_some());
        // 떠나기 전에 무너졌거나 모이는 곳까지 갈 길이 끊겨 멈춘 사단은 두고 간다. 떠난 다음에는 내리다 져 바다로 밀려난 사단도 지킨다.
        escort.troops.retain(|&id| {
            let at = self.find_division(id);
            at.is_some_and(|i| {
                let d = &self.divisions[i];
                let comes = d.location == escort.gather || !d.path.is_empty();
                escort.sailing || (comes && !d.retreating)
            })
        });
        if escort.troops.is_empty() {
            return false;
        }
        // 지친 군함은 지나는 적을 치지 못한다. 모두 지쳤으면 지키는 배가 없는 것이다.
        let fit = |&ship: &DivisionId| {
            let at = self.find_division(ship);
            at.is_some_and(|i| org_permille(map, &self.divisions[i]) >= WORN)
        };
        if !escort.ships.iter().any(fit) {
            self.give_up(map, &escort.troops);
            return false;
        }
        if !escort.sailing && self.is_gathered(escort) {
            // 모이는 동안 땅의 주인이 바뀌었을 수 있어 길을 지금 찾는다.
            let Some(waters) = self.first_waters(map, pathfinder, escort) else {
                self.give_up(map, &escort.troops);
                return false;
            };
            if waters == escort.waters {
                for &id in &escort.troops {
                    *sent |= self.send_division(map, pathfinder, id, escort.to).is_ok();
                }
                escort.sailing = true;
            } else {
                escort.waters = waters;
            }
        }
        let at = if escort.sailing {
            let Some(at) = self.beside_the_first(map, escort) else {
                // 모두 내렸다. 지키던 함대는 여기를 제자리로 삼아 이어서 지킨다.
                self.settle_fleets(escort);
                return false;
            };
            at
        } else {
            escort.waters
        };
        // 거기로 갈 길이 없는 군함과 져서 물러나는 군함은 빠진다.
        escort.ships.retain(|&ship| {
            let Some(i) = self.find_division(ship) else {
                return false;
            };
            let d = &self.divisions[i];
            if d.path.back().copied().unwrap_or(d.location) == at {
                return true;
            }
            let went = self.send_division(map, pathfinder, ship, at).is_ok();
            *sent |= went;
            went
        });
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

    /// 모인 곳에서 지금 떠나면 처음 들어서는 바다.
    fn first_waters(
        &self,
        map: &Map,
        pathfinder: &mut Pathfinder,
        escort: &Escort,
    ) -> Option<ProvinceId> {
        let first = *escort.troops.first()?;
        let (gather, waters) = self.boarding(map, pathfinder, first, escort.to)?;
        (gather == escort.gather).then_some(waters)
    }

    /// 군함이 지금 있어야 할 바다. 아직 배를 타거나 바다에 있는 사단이 없으면 `None`이다.
    fn beside_the_first(&self, map: &Map, escort: &Escort) -> Option<ProvinceId> {
        let troops = escort.troops.iter();
        let troops = troops.filter_map(|&id| self.find_division(id));
        let troops = troops.map(|i| &self.divisions[i]);
        // 내리려고 해안에서 싸우는 사단은 떠나온 바다로 센다.
        let sea = |p: ProvinceId| map.is_sea(p).then_some(p);
        let on = |d: &Division| sea(d.location).or_else(|| d.entered_from.and_then(sea));
        let boards = |d: &Division| d.path.iter().any(|&p| map.is_sea(p));
        let crossing = troops.filter(|d| on(d).is_some() || boards(d));
        // 갈 길이 남은 사단 가운데 가장 앞선 것. 모두 서 있으면 번호가 가장 작은 것이다.
        let first = crossing.min_by_key(|d| (d.path.is_empty(), d.path.len(), d.id))?;
        let Some(here) = on(first) else {
            return Some(escort.waters);
        };
        let next = first.next_province().filter(|&p| map.is_sea(p));
        let Some(next) = next else {
            return Some(here);
        };
        let ticks = |d: &Division, speed: i64| {
            let lane = map.lanes(here).iter().find(|lane| lane.to == next)?;
            let step = speed * 1000;
            Some((lane.cost? - d.progress + step - 1) / step) // 올림
        };
        let left = ticks(first, map.rules.transport_speed)?;
        // 가장 느린 군함에 맞춘다. 이미 나선 군함은 가던 대로 간다.
        let ships = escort.ships.iter();
        let ships = ships.filter_map(|&ship| self.find_division(ship));
        let needed = ships.filter_map(|i| {
            let d = &self.divisions[i];
            (d.location == here)
                .then(|| ticks(d, map.unit_type(d.unit_type).speed))
                .flatten()
        });
        let goes = needed.max().is_none_or(|needed| left <= needed);
        let under_way = |&ship: &DivisionId| {
            let at = self.find_division(ship);
            at.is_some_and(|i| {
                let d = &self.divisions[i];
                d.location == next || d.path.back() == Some(&next)
            })
        };
        let goes = goes || escort.ships.iter().any(under_way);
        Some(if goes { next } else { here })
    }

    /// 지킬 군함이 없다. 사단마다 `X`를 누른 것과 같다.
    fn give_up(&mut self, map: &Map, troops: &[DivisionId]) {
        for &id in troops {
            // 물러나는 사단은 거둘 명령이 없다.
            let _ = self.recall(map, id);
        }
    }

    fn settle_fleets(&mut self, escort: &Escort) {
        let lead = escort
            .ships
            .iter()
            .find_map(|&ship| self.find_division(ship));
        let Some(at) = lead.map(|i| self.divisions[i].location) else {
            return;
        };
        for fleet in &mut self.fleets.list {
            let all = fleet.ships.iter().all(|ship| escort.ships.contains(ship));
            if let Some(watch) = fleet.watch.as_mut().filter(|_| all) {
                watch.settle(at);
            }
        }
    }
}
