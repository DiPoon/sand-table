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
use crate::desk::Desk;
use crate::fleets::{Fleet, Fleets};
use crate::lifecycle::redeploy_corps;
use crate::orders::attach;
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

    /// 이것을 조직과 함대에서 떼어 낸다.
    ///
    /// 군단이 모두 함께 넘어가는 야전군은 야전군째 넘어가고, 일부만 넘어가는 군단은 야전군에서 빠진다. 함대, 쫓기, 호위도 거기 든 것이
    /// 모두 넘어갈 때만 그대로 넘어간다.
    pub(crate) fn split(&self, armies: &mut Vec<Army>, fleets: &mut Fleets) -> (Vec<Army>, Fleets) {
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
        for i in 0..armies.len() {
            let parent = armies[i].parent;
            if goes(&armies[i]) && parent.is_some_and(|field| !whole.contains(&field)) {
                attach(armies, i, None);
            }
        }
        let all = core::mem::take(armies).into_iter();
        let (gone, left) = all.partition(|a| goes(a) || whole.contains(&a.id));
        *armies = left;
        (gone, self.split_fleets(fleets))
    }

    fn split_fleets(&self, fleets: &mut Fleets) -> Fleets {
        let goes = |id: &DivisionId| self.divisions.contains(id);
        let mut gone = Fleets {
            newest: fleets.newest,
            ..Fleets::default()
        };
        let list = core::mem::take(&mut fleets.list).into_iter();
        (gone.list, fleets.list) = list.partition(|fleet| fleet.ships.iter().all(goes));
        let chases = core::mem::take(&mut fleets.chases).into_iter();
        (gone.chases, fleets.chases) = chases.partition(|chase| chase.ships.iter().all(goes));
        let escorts = core::mem::take(&mut fleets.escorts).into_iter();
        (gone.escorts, fleets.escorts) =
            escorts.partition(|e| e.ships.iter().chain(&e.troops).all(goes));
        // 나머지에서는 넘어간 것만 빠진다.
        for &id in &self.divisions {
            fleets.detach(id);
        }
        for fleet in &mut fleets.list {
            fleet.ships.retain(|ship| !goes(ship));
        }
        gone
    }
}

impl Desk {
    /// 넘겨줄 것을 떼어 낸다. 떼어 낸 것만 놓인 책상을 돌려준다.
    pub(crate) fn part_with(&mut self, bundle: &Bundle) -> Desk {
        let mut gone = Desk::new(self.faction);
        (gone.armies, gone.fleets) = bundle.split(&mut self.armies, &mut self.fleets);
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
        gone
    }

    /// 다른 책상에 놓인 것을 이 책상에 더한다. 야전군과 함대는 이쪽의 빈 번호를 받고, 빈 번호가 없으면 흩어진다.
    pub(crate) fn take_in(&mut self, other: &Desk) {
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
        self.fleets.take_in(&other.fleets);
        self.leaving.extend(&other.leaving);
        self.put_off.extend(&other.put_off);
        self.gathering.extend(&other.gathering);
        self.returning.extend(&other.returning);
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
    fn take_in(&mut self, other: &Fleets) {
        for fleet in &other.list {
            let free = |number: &u32| self.get(*number).is_none();
            let number = Some(fleet.number).filter(free);
            let number = number.or_else(|| (1..=Fleet::MAX).find(free));
            if let Some(number) = number {
                let fleet = fleet.clone();
                self.list.push(Fleet { number, ..fleet });
            }
        }
        self.list.sort_unstable_by_key(|fleet| fleet.number);
        self.chases.extend(other.chases.iter().cloned());
        self.chases.sort_unstable_by(|a, b| a.ships.cmp(&b.ships));
        self.escorts.extend(other.escorts.iter().cloned());
        self.escorts
            .sort_unstable_by(|a, b| a.troops.cmp(&b.troops));
        self.newest = self.newest.max(other.newest);
    }
}
