//! 쫓기(operations.md §5.10): 바다에 있는 적을 우클릭하면 군함들이 그 뒤를 따라간다. 적의 군함이든 배를 탄
//! 사단이든 같다.
//!
//! 직접 내린 명령이라 함대에 묶이지 않은 군함도 한다. 서버가 받는 것은 군함마다의 이동뿐이다. 새 뷰를 볼 때마다 [`Desk::pursue`]가
//! 쫓기는 적이 보이는 바다를 찾고, 그 바다가 바뀌었을 때만 이동을 새로 낸다. 늦은 뷰에서 같은 이동을 되풀이하지 않기 위해서다.
//! 보이지 않게 되면 마지막으로 본 바다까지 가서 서고, 거기서도 보이지 않으면 끝난다.

use alloc::collections::BTreeMap;
use alloc::vec::Vec;

use sim::{DivisionId, ProvinceId};
use view::View;

use crate::desk::Desk;
use crate::fleets::Fleets;
use crate::map::Map;
use crate::order::Refusal;
use crate::path::Pathfinder;

/// 쫓기 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chase {
    /// 쫓는 군함. 번호 순이고 비어 있지 않다. 군함은 쫓기 하나에만 든다.
    pub ships: Vec<DivisionId>,
    /// 쫓기는 적의 군함과 사단. 번호 순이고 비어 있지 않다. 흩어지면 가장 많이 보이는 쪽을 따라간다.
    pub prey: Vec<DivisionId>,
    /// 마지막으로 본 바다. 거기로 가고 있다.
    pub at: ProvinceId,
}

impl Fleets {
    /// 이 군함은 쫓고 있는가. 그동안 지키기는 부리지 않는다.
    pub(crate) fn is_chasing(&self, ship: DivisionId) -> bool {
        self.chases.iter().any(|chase| chase.ships.contains(&ship))
    }

    /// 군함들을 쫓기에서 뺀다. 가던 길은 그대로다.
    pub(crate) fn end_chase(&mut self, ships: &[DivisionId]) {
        for chase in &mut self.chases {
            chase.ships.retain(|ship| !ships.contains(ship));
        }
        self.chases.retain(|chase| !chase.ships.is_empty());
        // 첫 군함이 빠졌으면 차례가 달라진다. 이 차례가 아닌 계획은 다시 읽히지 않는다.
        self.chases.sort_unstable_by(|a, b| a.ships.cmp(&b.ships));
    }

    /// 첫 군함의 번호 순으로 넣는다.
    fn begin_chase(&mut self, chase: Chase) {
        let at = self
            .chases
            .partition_point(|other| other.ships < chase.ships);
        self.chases.insert(at, chase);
    }
}

impl Desk {
    /// 바다에 있는 적의 우클릭. `at`은 지금 그 적들이 보이는 바다다. 후퇴하는 배와 거기 갈 수 없는 배는 두고 간다. 아무도 가지 못하면
    /// 첫 까닭으로 거부한다.
    ///
    /// 지키던 함대의 제자리는 그대로 둔다. 쫓기가 끝나면 돌아가 이어서 지킨다.
    pub(crate) fn chase(
        &mut self,
        map: &Map,
        pathfinder: &mut Pathfinder,
        ships: &[DivisionId],
        prey: &[DivisionId],
        at: ProvinceId,
    ) -> Result<(), Refusal> {
        if at.index() >= map.provinces.len() {
            return Err(Refusal::UnknownProvince);
        }
        if prey.is_empty() || !map.is_sea(at) {
            return Err(Refusal::InvalidTarget);
        }
        let (mut went, mut refused) = (Vec::new(), Refusal::NotYourDivision);
        for &ship in ships {
            if !self.is_ship(map, ship) {
                continue;
            }
            match self.send_division(map, pathfinder, ship, at) {
                Ok(()) => went.push(ship),
                Err(why) if refused == Refusal::NotYourDivision => refused = why,
                Err(_) => {}
            }
        }
        if went.is_empty() {
            return Err(refused);
        }
        self.fleets.end_chase(&went);
        self.fleets.leave_escort(&went);
        let in_order = |mut ids: Vec<DivisionId>| {
            ids.sort_unstable();
            ids.dedup();
            ids
        };
        self.fleets.begin_chase(Chase {
            ships: in_order(went),
            prey: in_order(prey.to_vec()),
            at,
        });
        Ok(())
    }

    /// 새 뷰를 봤다. 쫓는 군함마다 갈 바다를 고치고, 놓친 쫓기를 끝낸다. 무엇이든 바뀌었으면 참이다.
    pub(crate) fn pursue(&mut self, map: &Map, pathfinder: &mut Pathfinder, view: &View) -> bool {
        let before = core::mem::take(&mut self.fleets.chases);
        let mut chases = Vec::new();
        let mut sent = false;
        for chase in &before {
            let mut chase = chase.clone();
            let seen = seen_at(map, view, &chase.prey);
            chase.at = follow(&seen, chase.at);
            chase.ships.retain(|&ship| {
                let Some(i) = self.find_division(ship) else {
                    return false;
                };
                let d = &self.divisions[i];
                if d.path.back().copied().unwrap_or(d.location) == chase.at {
                    return true;
                }
                let went = self.send_division(map, pathfinder, ship, chase.at);
                sent |= went.is_ok();
                went.is_ok() // 갈 길이 없는 배와 져서 물러나는 배는 빠진다
            });
            let under_way = |&ship: &DivisionId| {
                let at = self.find_division(ship);
                at.is_some_and(|i| !self.divisions[i].path.is_empty())
            };
            let lost = seen.is_empty() && !chase.ships.iter().any(under_way);
            if !lost && !chase.ships.is_empty() {
                chases.push(chase);
            }
        }
        chases.sort_unstable_by(|a, b| a.ships.cmp(&b.ships));
        let changed = chases != before;
        self.fleets.chases = chases;
        sent || changed
    }
}

/// 쫓기는 적이 보이는 바다와 거기 보이는 수. 져서 물러나는 적은 더 칠 수 없고, 뭍에 내린 사단은 따라갈 수 없다.
fn seen_at(map: &Map, view: &View, prey: &[DivisionId]) -> BTreeMap<ProvinceId, usize> {
    let mut seen = BTreeMap::new();
    for d in view.divisions.iter().filter(|d| d.own.is_none()) {
        if prey.contains(&d.id) && !d.retreating && map.is_sea(d.province) {
            *seen.entry(d.province).or_default() += 1;
        }
    }
    seen
}

/// 가장 많이 보이는 바다. 가던 곳에도 그만큼 보이면 거기로 이어서 간다. 하나도 보이지 않으면 마지막으로 본 바다다.
fn follow(seen: &BTreeMap<ProvinceId, usize>, at: ProvinceId) -> ProvinceId {
    let most = seen.values().max();
    if seen.get(&at) == most {
        return at;
    }
    let there = seen.iter().find(|&(_, count)| Some(count) == most);
    there.map_or(at, |(&sea, _)| sea)
}
