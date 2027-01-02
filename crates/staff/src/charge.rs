//! 한 나라를 여럿이 맡았을 때 참모 하나가 맡은 것과, 그것을 넘겨주고 넘겨받기.
//!
//! 참모는 사람마다 하나이고 저마다의 브라우저에서 돈다. 같은 사단에 둘이 명령하지 않게, 책상([`Desk`])에는 맡은 군단과 사단만 둔다.
//! 남이 맡은 것은 뷰에서 아예 뺀다([`Charge::narrow`]): 군단 없는 사단이나 직접 명령을 받은 사단으로 두면 두 참모가 저마다 길을 낸다.
//!
//! 생산과 보급은 나라 전체를 보아야 하므로 뷰를 거르지 않고, 친구의 책상까지 되만들어 함께 본다([`Partner`]).

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec::Vec;

use sim::{ArmyId, DivisionId};
use view::{ArmyView, DivisionView, View};

use crate::army::{self, Army};
use crate::chase::Chase;
use crate::desk::Desk;
use crate::escort::Escort;
use crate::fleets::{Fleet, Fleets};
use crate::lifecycle::redeploy_corps;
use crate::map::Map;
use crate::orders::attach;
use crate::path::Pathfinder;
use crate::plans::Plans;
use crate::staff::Staff;

/// 한 사람이 맡은 것. 사람마다의 것을 합치면 나라 전체이고, 겹치는 것은 없다.
///
/// 사단은 따로 적혀 있으면 적힌 대로이고, 아니면 속한 군단을 맡은 사람의 것이다. 군단도 없고 적히지도 않은 사단은 생산을 맡은 사람의
/// 것이다.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Charge {
    /// 맡은 군단과 그것을 만든 틱. 해체한 번호로 새로 생긴 군단은 여기 적힌 군단이 아니다.
    pub corps: BTreeMap<ArmyId, u64>,
    /// 따로 적힌 사단과 군함 가운데 이 사람의 것.
    pub divisions: BTreeSet<DivisionId>,
    /// 따로 적힌 사단과 군함 가운데 다른 사람의 것.
    pub lent: BTreeSet<DivisionId>,
    /// 생산과 보급.
    pub works: bool,
}

impl Charge {
    /// 이 군단을 맡았는가.
    pub fn leads(&self, corps: &ArmyView) -> bool {
        self.corps.get(&corps.id) == Some(&corps.founded)
    }

    /// `view`에 있는 이 사단이나 군함을 맡았는가. 우리 나라의 것이 아니면 거짓이다.
    ///
    /// 사단에는 군단의 번호만 적혀 있다. 해체한 번호를 새 군단이 쓰고 있을 수 있어, 그 군단을 만든 틱까지 뷰에서 찾아 견준다.
    pub fn commands(&self, view: &View, division: &DivisionView) -> bool {
        let Some(own) = &division.own else {
            return false;
        };
        if self.lent.contains(&division.id) {
            return false;
        }
        self.divisions.contains(&division.id)
            || match own.army {
                Some(corps) => self.leads_in(view, corps),
                None => self.works,
            }
    }

    fn leads_in(&self, view: &View, corps: ArmyId) -> bool {
        let corps = view.armies.iter().find(|a| a.id == corps);
        corps.is_some_and(|a| self.leads(a))
    }

    /// 맡긴 계획의 호위 가운데 군함이나 사단이 모두 남에게 넘어가 이어 갈 수 없는 것의 남은 쪽과, 그
    /// 호위들에서 넘어간 군함과 사단. 잃은 것은 넘어간 것이 아니다.
    pub(crate) fn parted_escorts(
        &self,
        view: &View,
        escorts: &[Escort],
    ) -> (Vec<Escort>, Vec<DivisionId>) {
        let mine = |id: &DivisionId| view.division(*id).is_some_and(|d| self.commands(view, d));
        let given = |id: &DivisionId| {
            let ours = view.division(*id).filter(|d| d.own.is_some());
            ours.is_some_and(|d| !self.commands(view, d))
        };
        let (mut parted, mut gone) = (Vec::new(), Vec::new());
        for escort in escorts {
            let all = escort.ships.iter().chain(&escort.troops);
            gone.extend(all.copied().filter(given));
            let mut left = escort.clone();
            left.ships.retain(mine);
            left.troops.retain(mine);
            let no_ships = left.ships.is_empty() && escort.ships.iter().any(given);
            let no_troops = left.troops.is_empty() && escort.troops.iter().any(given);
            let none = left.ships.is_empty() && left.troops.is_empty();
            if (no_ships || no_troops) && !none {
                parted.push(left);
            }
        }
        (parted, gone)
    }

    /// 나라의 뷰에서 우리 것은 맡은 것만 남긴다. 적과 땅은 그대로다.
    pub(crate) fn narrow(&self, view: &View) -> View {
        let corps = view.armies.iter().filter(|a| self.leads(a));
        let mut seen = View {
            divisions: Vec::new(),
            armies: corps.cloned().collect(),
            ..view.clone()
        };
        let divisions = view.divisions.iter();
        let divisions = divisions.filter(|d| d.own.is_none() || self.commands(view, d));
        seen.divisions = divisions.cloned().collect();
        // 남의 군단에 든 사단 하나만 맡았으면 군단이 없는 것과 같다.
        for own in seen.divisions.iter_mut().filter_map(|d| d.own.as_mut()) {
            own.army = own.army.filter(|&army| self.leads_in(view, army));
        }
        seen
    }
}

/// 같은 나라를 맡은 다른 사람.
#[derive(Clone)]
pub(crate) struct Partner {
    /// 나라 안의 자리.
    pub seat: u32,
    /// 그 사람의 계획에서 되만든 참모. 명령은 내지 않고, 무엇을 지키고 어디로 가는지 아는 데만 쓴다.
    pub staff: Staff,
    /// 그 사람이 마지막으로 맡긴 계획.
    pub plans: Option<Plans>,
}

/// 같은 나라를 맡은 다른 사람의 자리, 맡은 것, 마지막으로 맡긴 계획.
#[derive(Debug, Clone)]
pub struct Share {
    /// 나라 안의 자리.
    pub seat: u32,
    /// 맡은 것.
    pub charge: Charge,
    /// 서버가 맡아 둔 계획. 아직 아무것도 맡기지 않았으면 없다.
    pub plans: Option<Plans>,
}

/// 무엇이 넘어가며 끝난 것과 그 까닭. 걸어 둔 것이 말없이 서지 않게 화면이 한 번 알린다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parting {
    /// 이 접속에서 몇 번째인가. 1부터다. 화면은 이것으로 이미 알린 것을 가린다.
    pub number: u32,
    /// 그때 마지막으로 본 틱.
    pub(crate) tick: u64,
    /// 무엇이 끝났는가.
    pub what: Parted,
}

impl Parting {
    /// 들고 있는 틱. 표와 뷰가 한꺼번에 와도 화면이 놓치지 않을 만큼이다.
    pub(crate) const KEPT: u64 = 24;
}

/// 넘어가며 끝난 것. 받은 사람과, 나머지를 쥔 사람이 저마다 제 것을 안다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Parted {
    /// 함대를 받았는데 빈 번호가 없어 함대 없는 군함이 됐다. 바닷길 지키기도 끝났다.
    Fleet(Vec<DivisionId>),
    /// 함께 건너던 군함과 사단이 다른 사람의 것이 됐다. 이쪽에 남은 군함이나 사단이다.
    Escort(Vec<DivisionId>),
    /// 야전군의 일을 하던 군단이 혼자 넘어와 야전군에서 빠졌고, 하던 일이 멈췄다.
    Corps(ArmyId),
}

/// 한 번에 넘어가는 군단과 사단.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Bundle {
    pub corps: BTreeSet<ArmyId>,
    pub divisions: BTreeSet<DivisionId>,
}

impl Bundle {
    pub(crate) fn is_empty(&self) -> bool {
        self.corps.is_empty() && self.divisions.is_empty()
    }

    /// `from`이 맡았던 것 가운데 이제 `to`가 맡은 것.
    pub(crate) fn between(view: &View, from: &Charge, to: &Charge) -> Self {
        let corps = view.armies.iter().filter(|a| from.leads(a) && to.leads(a));
        let divisions = view.divisions.iter();
        let divisions = divisions.filter(|d| from.commands(view, d) && to.commands(view, d));
        Self {
            corps: corps.map(|a| a.id).collect(),
            divisions: divisions.map(|d| d.id).collect(),
        }
    }

    /// 이것을 조직에서 떼어 낸다. 군단이 모두 함께 넘어가는 야전군은 야전군째 넘어가고, 일부만 넘어가는 군단은 야전군에서 빠진다.
    ///
    /// 야전군에서 빠지며 하던 일이 멈춘 군단들도 돌려준다.
    fn split(&self, armies: &mut Vec<Army>) -> (Vec<Army>, Vec<ArmyId>) {
        let goes = |army: &Army| !army.field && self.corps.contains(&army.id);
        let fields = armies.iter().filter(|a| a.field && !a.dissolved);
        let whole: BTreeSet<_> = fields
            .filter(|field| {
                let mut children = armies.iter().filter(|a| a.parent == Some(field.id));
                let first = children.next();
                first.is_some_and(goes) && children.all(goes)
            })
            .map(|field| field.id)
            .collect();
        let mut stopped = Vec::new();
        for i in 0..armies.len() {
            let parent = armies[i].parent.filter(|field| !whole.contains(field));
            let Some(parent) = parent.filter(|_| goes(&armies[i])) else {
                continue;
            };
            let works = army::find(armies, parent).is_some_and(|at| armies[at].active());
            if works && !armies[i].independent() {
                stopped.push(armies[i].id);
            }
            attach(armies, i, None);
        }
        let all = core::mem::take(armies).into_iter();
        let (gone, left) = all.partition(|a| goes(a) || whole.contains(&a.id));
        *armies = left;
        (gone, stopped)
    }

    /// 이것을 함대에서 떼어 낸다. 함대는 군함이 모두 넘어갈 때만 그대로 넘어간다. 쫓기와 호위는 갈라져, 넘어간 것끼리 그리고 남은
    /// 것끼리 이어 간다.
    ///
    /// 군함과 사단이 갈려 이어 갈 수 없는 호위는 어느 쪽에도 두지 않고 따로 돌려준다.
    fn split_fleets(&self, fleets: &mut Fleets) -> (Fleets, Split) {
        let goes = |id: &DivisionId| self.divisions.contains(id);
        let mut gone = Fleets {
            newest: fleets.newest,
            ..Fleets::default()
        };
        let list = core::mem::take(&mut fleets.list).into_iter();
        (gone.unguarded, fleets.unguarded) = core::mem::take(&mut fleets.unguarded)
            .into_iter()
            .partition(goes);
        (gone.list, fleets.list) = list.partition(|fleet| fleet.ships.iter().all(goes));
        let part = |ids: Vec<DivisionId>| ids.into_iter().partition::<Vec<_>, _>(goes);
        for chase in core::mem::take(&mut fleets.chases) {
            let (theirs, ours) = part(chase.ships.clone());
            for (ships, side) in [(theirs, &mut gone.chases), (ours, &mut fleets.chases)] {
                if !ships.is_empty() {
                    let chase = chase.clone();
                    side.push(Chase { ships, ..chase });
                }
            }
        }
        let mut split = Split::default();
        for escort in core::mem::take(&mut fleets.escorts) {
            if !escort.ships.iter().chain(&escort.troops).any(goes) {
                fleets.escorts.push(escort);
                continue;
            }
            let (their_ships, our_ships) = part(escort.ships.clone());
            let (their_troops, our_troops) = part(escort.troops.clone());
            for (ships, troops, side, apart) in [
                (
                    their_ships,
                    their_troops,
                    &mut gone.escorts,
                    &mut split.gone,
                ),
                (our_ships, our_troops, &mut fleets.escorts, &mut split.left),
            ] {
                let sound = !ships.is_empty() && !troops.is_empty();
                let none = ships.is_empty() && troops.is_empty();
                let escort = escort.clone();
                let piece = Escort {
                    ships,
                    troops,
                    ..escort
                };
                if sound {
                    side.push(piece);
                } else if !none {
                    apart.push(piece);
                }
            }
        }
        // 남은 함대에서는 넘어간 군함만 빠진다.
        for fleet in &mut fleets.list {
            fleet.ships.retain(|ship| !goes(ship));
            if let Some(watch) = &mut fleet.watch {
                watch.resting.retain(|ship| !goes(ship));
                watch.berths.retain(|(ship, _)| !goes(ship));
            }
        }
        // 앞 번호의 것이 넘어갔으면 차례가 달라진다. 이 차례가 아닌 계획은 다시 읽히지 않는다.
        fleets.chases.sort_unstable_by(|a, b| a.ships.cmp(&b.ships));
        fleets
            .escorts
            .sort_unstable_by(|a, b| a.troops.cmp(&b.troops));
        (gone, split)
    }
}

/// 군함과 사단이 갈린 호위들. 저마다 군함만 있거나 사단만 있다.
#[derive(Default)]
struct Split {
    /// 넘어간 쪽.
    gone: Vec<Escort>,
    /// 남은 쪽.
    left: Vec<Escort>,
}

/// 떼어 낸 것.
pub(crate) struct Portion {
    /// 떼어 낸 것만 놓인 책상.
    desk: Desk,
    /// 야전군에서 빠지며 하던 일이 멈춘 군단.
    stopped: Vec<ArmyId>,
    split: Split,
}

impl Desk {
    /// 맡은 것 가운데 `bundle`을 `to`에게 넘긴다. 넘어가며 끝난 것을 돌려준다: 내 쪽의 것과, 받은 쪽의 것.
    pub(crate) fn hand(
        &mut self,
        to: &mut Self,
        bundle: &Bundle,
        map: &Map,
        pathfinder: &mut Pathfinder,
    ) -> (Vec<Parted>, Vec<Parted>) {
        let Portion {
            desk,
            stopped,
            split,
        } = self.part_with(bundle);
        let scattered = to.take_in(&desk);
        let left = self.call_off_escorts(map, pathfinder, &split.left);
        let mut gone: Vec<_> = scattered
            .into_iter()
            .map(|f| Parted::Fleet(f.ships))
            .collect();
        gone.extend(to.call_off_escorts(map, pathfinder, &split.gone));
        gone.extend(stopped.into_iter().map(Parted::Corps));
        (left, gone)
    }

    /// 군함을 잃은 사단의 명령을 거둔다. 사단을 잃은 군함은 가던 바다까지 가서 선다.
    pub(crate) fn call_off_escorts(
        &mut self,
        map: &Map,
        pathfinder: &mut Pathfinder,
        escorts: &[Escort],
    ) -> Vec<Parted> {
        let told = escorts.iter().map(|escort| {
            self.part_from_ships(map, pathfinder, escort);
            Parted::Escort([&escort.ships[..], &escort.troops].concat())
        });
        told.collect()
    }

    /// 넘겨줄 것을 떼어 낸다.
    fn part_with(&mut self, bundle: &Bundle) -> Portion {
        let mut gone = Desk::new(self.faction);
        let (stopped, split);
        (gone.armies, stopped) = bundle.split(&mut self.armies);
        (gone.fleets, split) = bundle.split_fleets(&mut self.fleets);
        let divisions = core::mem::take(&mut self.divisions).into_iter();
        (gone.divisions, self.divisions) =
            divisions.partition(|d| bundle.divisions.contains(&d.id));
        for d in &gone.divisions {
            redeploy_corps(&mut self.armies, d); // 군단은 남고 사단만 넘어갔으면 남은 사단이 자리를 메운다
        }
        for d in &mut gone.divisions {
            d.corps = d.corps.filter(|corps| bundle.corps.contains(corps));
        }
        let corps = |id: &ArmyId| bundle.corps.contains(id);
        (gone.leaving, self.leaving) = core::mem::take(&mut self.leaving)
            .into_iter()
            .partition(corps);
        (gone.put_off, self.put_off) = core::mem::take(&mut self.put_off)
            .into_iter()
            .partition(corps);
        (gone.gathering, self.gathering) = core::mem::take(&mut self.gathering)
            .into_iter()
            .partition(corps);
        (gone.returning, self.returning) = core::mem::take(&mut self.returning)
            .into_iter()
            .partition(|(id, _)| bundle.divisions.contains(id));
        Portion {
            desk: gone,
            stopped,
            split,
        }
    }

    /// 다른 책상에 놓인 것을 이 책상에 더한다. 야전군과 함대는 이쪽의 빈 번호를 받고, 빈 번호가 없으면 흩어진다. 흩어진 함대를
    /// 돌려준다.
    pub(crate) fn take_in(&mut self, other: &Desk) -> Vec<Fleet> {
        let mut armies = other.armies.clone();
        for i in 0..armies.len() {
            if armies[i].field {
                self.make_room(&mut armies, i);
            }
        }
        armies.retain(|a| !a.dissolved || !a.field);
        let met = |id| armies.iter().any(|a| a.id == id);
        self.armies.retain(|a| !met(a.id));
        self.armies.extend(armies);
        self.armies.sort_unstable_by_key(|a| a.id);
        self.divisions.extend(other.divisions.iter().cloned());
        self.divisions.sort_unstable_by_key(|d| d.id);
        self.divisions.dedup_by_key(|d| d.id);
        self.leaving.extend(&other.leaving);
        self.put_off.extend(&other.put_off);
        self.gathering.extend(&other.gathering);
        self.returning.extend(&other.returning);
        self.fleets.take_in(&other.fleets)
    }

    /// `armies[i]`의 야전군에 이 책상에서 쓰지 않는 번호를 준다.
    fn make_room(&self, armies: &mut [Army], i: usize) {
        let old = armies[i].id;
        if armies[i].dissolved {
            return;
        }
        let taken = |id| {
            let here = army::find(&self.armies, id).is_some_and(|at| !self.armies[at].dissolved);
            here || armies[..i].iter().any(|a| a.id == id && !a.dissolved)
        };
        let free = (0..Army::MAX_CORPS).find(|&nth| !taken(Army::field_id(nth)));
        let new = free.map(Army::field_id);
        for child in armies.iter_mut().filter(|a| a.parent == Some(old)) {
            child.parent = new;
        }
        let field = &mut armies[i];
        match (free, new) {
            (Some(nth), Some(id)) => {
                let before = army::find(&self.armies, id).map(|at| &self.armies[at]);
                let before = before.map_or(0, |a| a.last_order_id);
                // 해체한 야전군의 자리를 쓴다. 명령의 번호는 되풀이되지 않는다.
                field.last_order_id = field.last_order_id.max(before);
                (field.id, field.name) = (id, Army::field_army(nth).name);
            }
            _ => field.dissolved = true,
        }
    }
}

impl Fleets {
    /// 번호가 모자라 흩어진 함대들을 돌려준다.
    ///
    /// 표가 겹쳐 한 군함이나 사단이 두 사람의 것에 들어 있으면 이쪽의 것만 남긴다. 두 군데에 둔 계획은 서버에 맡겨도 다시 읽히지 않아,
    /// 정해 둔 것을 모두 잃는다.
    fn take_in(&mut self, other: &Fleets) -> Vec<Fleet> {
        let mut scattered = Vec::new();
        for fleet in &other.list {
            let mut fleet = fleet.clone();
            let met = |ship: &DivisionId| self.list.iter().any(|f| f.ships.contains(ship));
            fleet.ships.retain(|ship| !met(ship));
            if fleet.ships.is_empty() {
                continue;
            }
            let free = |number: &u32| self.get(*number).is_none();
            let number = Some(fleet.number).filter(free);
            match number.or_else(|| (1..=Fleet::MAX).find(free)) {
                Some(number) => self.list.push(Fleet { number, ..fleet }),
                None => scattered.push(fleet),
            }
        }
        self.list.sort_unstable_by_key(|fleet| fleet.number);
        let led: BTreeSet<_> = self.led().collect();
        let free = |id: &DivisionId| !led.contains(id);
        for chase in &other.chases {
            let mut chase = chase.clone();
            chase.ships.retain(free);
            if !chase.ships.is_empty() {
                self.chases.push(chase);
            }
        }
        self.chases.sort_unstable_by(|a, b| a.ships.cmp(&b.ships));
        for escort in &other.escorts {
            let mut escort = escort.clone();
            escort.ships.retain(free);
            escort.troops.retain(free);
            if !escort.troops.is_empty() {
                self.escorts.push(escort);
            }
        }
        self.escorts
            .sort_unstable_by(|a, b| a.troops.cmp(&b.troops));
        self.leave_waiting(&other.unguarded);
        self.newest = self.newest.max(other.newest);
        scattered
    }

    /// 쫓기나 호위에 든 군함과 사단.
    fn led(&self) -> impl Iterator<Item = DivisionId> {
        let chasing = self.chases.iter().flat_map(|chase| &chase.ships);
        let escorts = self.escorts.iter();
        let escorting = escorts.flat_map(|escort| escort.ships.iter().chain(&escort.troops));
        chasing.chain(escorting).copied()
    }
}

#[cfg(test)]
mod tests {
    use alloc::collections::VecDeque;
    use alloc::string::String;
    use alloc::vec;

    use sim::{FactionId, ProvinceId, UnitTypeId};

    use super::*;
    use crate::chase::Waits;
    use crate::division::{Assignment, Division};
    use crate::watch::Watch;

    fn division(id: u32, corps: Option<ArmyId>) -> Division {
        Division {
            id: DivisionId(id),
            unit_type: UnitTypeId(0),
            location: ProvinceId(0),
            strength: 1,
            org: 1,
            retreating: false,
            progress: 0,
            entered_from: None,
            corps,
            path: VecDeque::new(),
            waypoints: Vec::new(),
            post: None,
            assignment: Assignment::Idle,
            landing: false,
            onward: Vec::new(),
        }
    }

    /// 군단 둘과 사단 둘씩, 군함 여섯이 놓인 책상.
    fn desk() -> Desk {
        let mut desk = Desk::new(FactionId::from_index(0));
        let corps = [ArmyId(1), ArmyId(2)];
        desk.armies = corps.map(|id| Army::corps(id, String::new())).into();
        let troops = (1..=4).map(|id| division(id, Some(corps[usize::from(id > 2)])));
        desk.divisions = troops
            .chain((5..=10).map(|id| division(id, None)))
            .collect();
        desk
    }

    fn ids(ids: &[u32]) -> Vec<DivisionId> {
        ids.iter().copied().map(DivisionId).collect()
    }

    /// 계획은 번호 순이어야 다시 읽힌다.
    #[test]
    fn who_waits_is_kept_in_order() {
        let waits = |who: &[u32]| Fleets {
            unguarded: ids(who),
            ..Fleets::default()
        };
        let mut fleets = waits(&[3, 8]);
        fleets.take_in(&waits(&[2, 3, 5]));
        assert_eq!(fleets.unguarded, ids(&[2, 3, 5, 8]));
    }

    fn bundle(corps: &[u32], divisions: &[u32]) -> Bundle {
        Bundle {
            corps: corps.iter().copied().map(ArmyId).collect(),
            divisions: ids(divisions).into_iter().collect(),
        }
    }

    fn fleet(number: u32, ships: &[u32]) -> Fleet {
        let mut watch = Watch::at(ProvinceId(7));
        watch.resting = ids(ships);
        watch.berths = ids(ships)
            .into_iter()
            .map(|id| (id, ProvinceId(8)))
            .collect();
        Fleet {
            number,
            ships: ids(ships),
            watch: Some(watch),
        }
    }

    fn escort(ships: &[u32], troops: &[u32]) -> Escort {
        Escort {
            ships: ids(ships),
            troops: ids(troops),
            gather: ProvinceId(1),
            waters: ProvinceId(2),
            to: ProvinceId(3),
            sailing: true,
        }
    }

    fn chase(ships: &[u32]) -> Chase {
        Chase {
            ships: ids(ships),
            prey: ids(&[99]),
            at: ProvinceId(2),
            waits: Some(Waits {
                since: 3,
                beaten: false,
            }),
        }
    }

    /// 군단과 사단에 딸린 표시는 그것과 함께 간다. 남은 것의 표시는 남는다.
    #[test]
    fn what_is_noted_of_a_corps_goes_with_it() {
        let mut desk = desk();
        let both = vec![ArmyId(1), ArmyId(2)];
        desk.leaving.clone_from(&both);
        desk.put_off.clone_from(&both);
        desk.gathering = both;
        desk.returning = vec![
            (DivisionId(1), ProvinceId(4)),
            (DivisionId(3), ProvinceId(5)),
        ];
        let gone = desk.part_with(&bundle(&[2], &[3, 4])).desk;
        for (desk, corps, home) in [
            (&desk, ArmyId(1), (DivisionId(1), ProvinceId(4))),
            (&gone, ArmyId(2), (DivisionId(3), ProvinceId(5))),
        ] {
            assert_eq!(
                desk.armies.iter().map(|a| a.id).collect::<Vec<_>>(),
                [corps]
            );
            assert!(
                desk.divisions
                    .iter()
                    .all(|d| d.corps.is_none_or(|c| c == corps))
            );
            assert_eq!(
                [&desk.leaving, &desk.put_off, &desk.gathering],
                [&[corps]; 3]
            );
            assert_eq!(desk.returning, [home]);
        }
        let mut whole = Desk::new(desk.faction);
        whole.take_in(&gone);
        assert_eq!(
            [&whole.leaving, &whole.put_off, &whole.gathering],
            [&[ArmyId(2)]; 3]
        );
        assert_eq!(whole.returning, gone.returning);
    }

    /// 군단은 남고 사단만 넘어가면 군단이 그 자리를 다시 나눈다. 남의 군단에 든 사단은 군단이 없는 것과 같다.
    #[test]
    fn a_corps_fills_the_place_of_a_division_that_goes_alone() {
        let mut desk = desk();
        let gone = desk.part_with(&bundle(&[], &[3])).desk;
        assert_eq!(
            desk.armies.iter().map(|a| a.redeploy).collect::<Vec<_>>(),
            [false, true]
        );
        assert!(gone.armies.is_empty());
        assert_eq!(gone.divisions[0].corps, None);
    }

    /// 함대는 군함이 모두 넘어갈 때만 넘어간다. 아니면 남은 군함의 함대이고, 넘어간 군함은 흔적이 없다.
    #[test]
    fn a_fleet_goes_when_all_its_ships_go() {
        let mut fleets = Fleets {
            list: vec![fleet(1, &[5, 6]), fleet(2, &[7, 8])],
            ..Fleets::default()
        };
        let (gone, _) = bundle(&[], &[5, 6, 7]).split_fleets(&mut fleets);
        assert_eq!(gone.list, [fleet(1, &[5, 6])]);
        assert_eq!(fleets.list, [fleet(2, &[8])]);
    }

    /// 쫓기와 호위는 넘어간 것끼리, 남은 것끼리 이어 간다.
    #[test]
    fn a_chase_and_an_escort_go_on_in_two_parts() {
        let mut fleets = Fleets {
            chases: vec![chase(&[5, 6]), chase(&[7])],
            escorts: vec![escort(&[8, 9], &[1, 2]), escort(&[10], &[3])],
            ..Fleets::default()
        };
        let (gone, split) = bundle(&[], &[1, 5, 8]).split_fleets(&mut fleets);
        assert_eq!(gone.chases, [chase(&[5])]);
        assert_eq!(fleets.chases, [chase(&[6]), chase(&[7])]);
        assert_eq!(gone.escorts, [escort(&[8], &[1])]);
        assert_eq!(fleets.escorts, [escort(&[9], &[2]), escort(&[10], &[3])]);
        assert!(split.gone.is_empty() && split.left.is_empty());
    }

    /// 맨 앞 번호의 것이 넘어가도 남은 쫓기와 호위는 번호 순이다. 아니면 맡긴 계획이 다시 읽히지 않는다.
    #[test]
    fn what_is_left_stays_in_order() {
        let mut fleets = Fleets {
            chases: vec![chase(&[4, 9]), chase(&[6])],
            escorts: vec![escort(&[7, 10], &[1, 3]), escort(&[8], &[2])],
            ..Fleets::default()
        };
        let _ = bundle(&[], &[1, 4, 7]).split_fleets(&mut fleets);
        assert_eq!(fleets.chases, [chase(&[6]), chase(&[9])]);
        assert_eq!(fleets.escorts, [escort(&[8], &[2]), escort(&[10], &[3])]);
    }

    /// 군함과 사단이 갈린 호위는 어느 쪽에도 남지 않는다.
    #[test]
    fn an_escort_ends_when_its_ships_and_its_divisions_part() {
        for goes in [&[1, 2][..], &[8, 9]] {
            let mut fleets = Fleets {
                escorts: vec![escort(&[8, 9], &[1, 2])],
                ..Fleets::default()
            };
            let (gone, split) = bundle(&[], goes).split_fleets(&mut fleets);
            assert!(gone.escorts.is_empty() && fleets.escorts.is_empty());
            let all = |e: &Escort| [&e.ships[..], &e.troops].concat();
            assert_eq!(split.gone.iter().map(all).collect::<Vec<_>>(), [ids(goes)]);
            assert_eq!(split.left.len(), 1);
        }
    }

    /// 받은 함대의 번호를 이미 쓰고 있으면 빈 번호를 주고, 빈 번호가 없으면 흩어진 것을 알린다.
    #[test]
    fn a_fleet_gets_a_number_that_is_free() {
        let list = |numbers: core::ops::RangeInclusive<u32>| Fleets {
            list: numbers.map(|n| fleet(n, &[n + 20])).collect(),
            ..Fleets::default()
        };
        let new = Fleets {
            list: vec![fleet(1, &[5])],
            ..Fleets::default()
        };
        let mut fleets = list(1..=3);
        assert_eq!(fleets.take_in(&new), []);
        assert_eq!(fleets.list[3], fleet(4, &[5]));
        let mut fleets = list(1..=9);
        assert_eq!(fleets.take_in(&new), new.list);
        assert_eq!(fleets, list(1..=9));
    }

    /// 표가 겹쳐 같은 것을 두 사람이 맡았어도, 군함과 사단은 한 군데에만 든다.
    #[test]
    fn nothing_is_in_two_places_when_tables_overlap() {
        let fleets = |ships: &[u32], chasing: &[u32], escorts: Vec<Escort>| Fleets {
            list: vec![fleet(1, ships)],
            chases: vec![chase(chasing)],
            escorts,
            ..Fleets::default()
        };
        let mut mine = fleets(&[5, 6], &[7], vec![escort(&[8], &[1, 2])]);
        let before = mine.clone();
        assert_eq!(mine.take_in(&before), []);
        assert_eq!(mine, before);
        mine.take_in(&fleets(&[6, 9], &[8, 10], vec![escort(&[7, 9], &[2, 3])]));
        assert_eq!(
            mine.list,
            [
                fleet(1, &[5, 6]),
                Fleet {
                    number: 2,
                    ships: ids(&[9]),
                    ..fleet(1, &[6, 9])
                }
            ]
        );
        assert_eq!(mine.chases, [chase(&[7]), chase(&[10])]);
        assert_eq!(mine.escorts, [escort(&[8], &[1, 2]), escort(&[9], &[3])]);
    }
}
