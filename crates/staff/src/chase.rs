//! 쫓기(operations.md §5.10): 바다에 있는 적을 우클릭하면 군함들이 그 뒤를 따라간다. 적의 군함이든 배를 탄
//! 사단이든 같다.
//!
//! 직접 내린 명령이라 함대에 묶이지 않은 군함도 한다. 서버가 받는 것은 군함마다의 이동뿐이다. 새 뷰를 볼 때마다 [`Desk::pursue`]가
//! 쫓기는 적이 보이는 바다를 찾고, 그 바다가 바뀌었을 때만 이동을 새로 낸다. 그대로면 길을 다시 찾지 않는다.
//!
//! 보이지 않게 되면 마지막으로 본 바다까지 가서 선다. 거기서도 보이지 않거나 져서 물러났으면 하루 동안 기다린다: 진 군함은 가라앉지 않고 두세
//! 시간 뒤에 돌아오곤 한다. 그 안에 다시 보이면 스스로 이어서 쫓는다. 배가 하루에 갈 수 있는 거리는 정해져 있으므로 얼마나 가까운지는 따로
//! 보지 않는다.

use alloc::collections::BTreeMap;
use alloc::vec::Vec;
use core::cmp::Reverse;

use sim::{DivisionId, ProvinceId};
use view::{DivisionView, View};

use crate::desk::{Desk, org_permille};
use crate::fleets::Fleets;
use crate::map::Map;
use crate::order::Refusal;
use crate::path::Pathfinder;
use crate::watch::WORN;

/// 쫓기 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chase {
    /// 쫓는 군함. 번호 순이고 비어 있지 않다. 군함은 쫓기 하나에만 든다.
    pub ships: Vec<DivisionId>,
    /// 쫓기는 적의 군함과 사단. 번호 순이고 비어 있지 않다. 흩어지면 가장 많이 보이는 쪽을, 수가 같으면 쫓던 쪽을 따라간다.
    pub prey: Vec<DivisionId>,
    /// 마지막으로 본 바다. 거기로 가고 있다.
    pub at: ProvinceId,
    /// 칠 적이 보이지 않아 거기 서서 기다리는 중이다.
    pub waits: Option<Waits>,
}

/// 적이 다시 보이기를 기다린다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Waits {
    /// 기다리기 시작한 틱.
    pub since: u64,
    /// 물리쳤는가. 아니면 놓친 것이다.
    pub beaten: bool,
}

impl Waits {
    /// 기다리는 틱. 그동안 보이지 않으면 끝난다.
    pub const TICKS: u64 = 24;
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
            waits: None,
        });
        self.sight_prey();
        Ok(())
    }

    /// 쫓기는 적이 지금 어디 보이는지 적어 둔다. 바로 다음 뷰에서 가라앉은 것과 달아난 것을 가린다.
    fn sight_prey(&mut self) {
        let chases = &self.fleets.chases;
        let is_prey = |id: DivisionId| chases.iter().any(|chase| chase.prey.contains(&id));
        let seen = self.enemies.iter().filter(|enemy| is_prey(enemy.id));
        self.fleets.sighted = seen.map(|enemy| (enemy.id, enemy.location)).collect();
    }

    /// 새 뷰를 봤다. 쫓는 군함마다 갈 바다를 고치고, 오래 놓친 쫓기를 끝낸다. 무엇이든 바뀌었으면 참이다.
    pub(crate) fn pursue(&mut self, map: &Map, pathfinder: &mut Pathfinder, view: &View) -> bool {
        let before = core::mem::take(&mut self.fleets.chases);
        let mut chases = Vec::new();
        let mut sent = false;
        let last = core::mem::take(&mut self.fleets.sighted);
        let last = |foe: DivisionId| Some(last.iter().find(|&&(id, _)| id == foe)?.1);
        for chase in &before {
            let mut chase = chase.clone();
            // 군함은 이웃 바다까지 본다. 우리가 선 바다에서 한 틱에 보이지 않게 된 적은 가라앉은 것이다.
            let sunk = |foe: DivisionId| {
                let here = last(foe).is_some_and(|at| self.stands_at(map, at));
                here && find(view, foe).is_none()
            };
            chase.prey.retain(|&foe| !sunk(foe));
            if chase.prey.is_empty() {
                continue;
            }
            let seen = seen_at(map, view, &chase.prey);
            let from = |foe: DivisionId| last(foe) == Some(chase.at);
            let came: Vec<_> = chase
                .prey
                .iter()
                .copied()
                .filter(|&foe| from(foe))
                .collect();
            let came = seen_at(map, view, &came);
            chase.at = follow(&seen, &came, chase.at, view.tick);
            chase.ships.retain(|&ship| {
                let Some(i) = self.find_division(ship) else {
                    return false;
                };
                let d = &self.divisions[i];
                // 져서 물러나는 배는 여기서 빠진다. 물러날 바다가 한 틱 거리면 다음 뷰에서는 이미 다 물러났다.
                if d.retreating {
                    return false;
                }
                if d.path.back().copied().unwrap_or(d.location) == chase.at {
                    return true;
                }
                let went = self.send_division(map, pathfinder, ship, chase.at);
                sent |= went.is_ok();
                went.is_ok() // 갈 길이 없는 배도 빠진다
            });
            let under_way = |&ship: &DivisionId| {
                let at = self.find_division(ship);
                at.is_some_and(|i| !self.divisions[i].path.is_empty())
            };
            let retreats = |&foe: &DivisionId| find(view, foe).is_some_and(|d| d.retreating);
            let beaten = chase.prey.iter().any(retreats);
            chase.waits = if !seen.is_empty() || chase.ships.iter().any(under_way) {
                None
            } else {
                let since = chase.waits.map_or(view.tick, |waits| waits.since);
                let since = since.min(view.tick); // 서버가 되돌아갔으면 지금부터 센다
                let beaten = beaten || chase.waits.is_some_and(|waits| waits.beaten);
                Some(Waits { since, beaten })
            };
            let over = |waits: Waits| view.tick >= waits.since.saturating_add(Waits::TICKS);
            if !chase.waits.is_some_and(over) && !chase.ships.is_empty() {
                chases.push(chase);
            }
        }
        let prey = chases.iter().flat_map(|chase| &chase.prey);
        let prey = prey.filter_map(|&foe| Some((foe, find(view, foe)?.province)));
        self.fleets.sighted = prey.collect();
        chases.sort_unstable_by(|a, b| a.ships.cmp(&b.ships));
        let changed = chases != before;
        self.fleets.chases = chases;
        sent || changed
    }

    /// 다시 접속했다. 맡겨 둔 계획이 몇 틱 묵었으면 쫓던 적은 그 뒤에 더 본 바다로 갔고, 군함들은 이미 거기로 가고 있다. 돌아서지 않게 가던 바다를
    /// 마지막으로 본 바다로 삼는다. `unheard`는 마지막 명령을 잃은 군함이다. 그 길은 쫓기 전의 것이라 보지 않는다.
    pub(crate) fn catch_up_chases(&mut self, map: &Map, unheard: &[DivisionId]) {
        self.sight_prey();
        for i in 0..self.fleets.chases.len() {
            let chase = &self.fleets.chases[i];
            let bound = chase.ships.iter().filter(|ship| !unheard.contains(ship));
            let bound = bound.filter_map(|&ship| {
                let d = &self.divisions[self.find_division(ship)?];
                (!d.retreating).then_some(*d.path.back()?)
            });
            let mut bound = bound.filter(|&end| map.is_sea(end));
            if let Some(end) = bound.next().filter(|&end| bound.all(|other| other == end)) {
                self.fleets.chases[i].at = end;
            }
        }
    }

    /// 다시 접속했다. 끊긴 사이에 져서 이미 다 물러난 군함은 쫓기와 호위에서 뺀다. 접속해 있었으면 물러날 때 빠졌다. 그런 군함은 가라고 한
    /// 바다가 아닌 곳에 지친 채로 서 있다. `unheard`는 마지막 명령을 잃은 군함이라, 가지 못하고 선 것이다.
    pub(crate) fn leave_beaten(&mut self, map: &Map, unheard: &[DivisionId]) {
        let beaten = |ship: DivisionId, wanted: &[ProvinceId]| {
            let d = self.find_division(ship).map(|i| &self.divisions[i]);
            d.is_some_and(|d| {
                let stands = d.path.is_empty() && !d.retreating && !unheard.contains(&ship);
                stands && !wanted.contains(&d.location) && org_permille(map, d) < WORN
            })
        };
        let mut left = Vec::new();
        for chase in &self.fleets.chases {
            // 맡겨 둔 계획이 묵었으면, 적이 보이는 바다에 선 배는 제대로 따라간 것이다.
            let seen = self.enemies.iter().filter(|e| chase.prey.contains(&e.id));
            let mut wanted: Vec<_> = seen.map(|e| e.location).collect();
            wanted.push(chase.at);
            left.extend(chase.ships.iter().filter(|&&ship| beaten(ship, &wanted)));
        }
        for escort in &self.fleets.escorts {
            let beside = match escort.sailing {
                true => self.beside_the_first(map, escort),
                false => Some((escort.waters, Vec::new())),
            };
            // 떠 있는 사단이 없으면 군함이 어디 있어야 하는지 알 수 없다.
            let Some((here, ahead)) = beside else {
                continue;
            };
            let wanted: Vec<_> = [here]
                .into_iter()
                .chain(ahead.iter().map(|next| next.at))
                .collect();
            // 끊긴 동안 길이 끝나 뒤처진 지친 배도 진 배와 가려지지 않아 함께 빠진다. 모두 그러면 두어서, 지쳐서 끝난 호위로 거두게 한다.
            let mut out = escort.ships.clone();
            out.retain(|&ship| beaten(ship, &wanted));
            if out.len() < escort.ships.len() {
                left.extend(out);
            }
        }
        self.fleets.end_chase(&left);
        self.fleets.leave_escort(&left);
    }

    /// 우리 군함이 그 바다에 있는가.
    fn stands_at(&self, map: &Map, sea: ProvinceId) -> bool {
        let mut ships = self.divisions.iter().filter(|d| map.is_sea(d.location));
        ships.any(|d| d.location == sea && map.unit_type(d.unit_type).naval)
    }
}

/// 보이는 적.
fn find(view: &View, foe: DivisionId) -> Option<&DivisionView> {
    let at = view.divisions.binary_search_by_key(&foe, |d| d.id).ok()?;
    Some(&view.divisions[at])
}

/// 바다마다 거기 보이는 적의 수.
type Seen = BTreeMap<ProvinceId, usize>;

/// 쫓기는 적이 보이는 바다와 거기 보이는 수. 져서 물러나는 적은 더 칠 수 없고, 뭍에 내린 사단은 따라갈 수 없다.
fn seen_at(map: &Map, view: &View, prey: &[DivisionId]) -> Seen {
    let mut seen = BTreeMap::new();
    for d in view.divisions.iter().filter(|d| d.own.is_none()) {
        if prey.contains(&d.id) && !d.retreating && map.is_sea(d.province) {
            *seen.entry(d.province).or_default() += 1;
        }
    }
    seen
}

/// 가장 많이 보이는 바다. 가던 곳에도 그만큼 보이면 거기로 이어서 가고, 하나도 보이지 않으면 마지막으로 본 바다다.
///
/// 수가 같으면 가던 바다에 있던 적(`came`)이 많이 옮겨 간 쪽이다. 그것도 같으면 틱에 따라 번호가 작은 쪽이나 큰 쪽이다. 늘 한쪽이면 번호가
/// 작은 바다가 유리해진다.
fn follow(seen: &Seen, came: &Seen, at: ProvinceId, tick: u64) -> ProvinceId {
    let score = |sea: &ProvinceId| (seen[sea], *sea == at, came.get(sea).copied().unwrap_or(0));
    let best = if tick.is_multiple_of(2) {
        seen.keys().max_by_key(|&sea| (score(sea), *sea))
    } else {
        seen.keys().max_by_key(|&sea| (score(sea), Reverse(*sea)))
    };
    best.copied().unwrap_or(at)
}
