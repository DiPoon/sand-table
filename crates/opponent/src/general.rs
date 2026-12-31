//! 방침: 무엇을 기억하고, 언제 무엇을 따지는가.

use alloc::vec::Vec;

use sim::{ArmyId, FactionId, ProvinceId};
use staff::{Map, Order, Staff};
use view::View;

use crate::commanders::Duty;
use crate::ground::Ground;
use crate::lanes::Lanes;
use crate::navy::{Landing, Navy};
use crate::offensive::{self, Budget, Course, Goal, Offensive, Plan};
use crate::organize::{self, Corps};
use crate::pocket;
use crate::relief;
use crate::tuning;
use crate::{Policy, Start};

/// 빼앗긴 제 땅 한 칸.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Loss {
    tick: u64,
    at: ProvinceId,
    by: Option<FactionId>,
}

/// 나라 하나의 방침과 기억. 참모에게 지시만 하고, 서버로는 아무것도 보내지 않는다.
///
/// 저장하지 않는다. 서버를 껐다 켜면 그때의 상황에서 다시 시작한다: 국경을 다시 세우고, 하던 공세는 잊는다.
#[derive(Debug, Clone)]
pub struct General {
    us: FactionId,
    policy: Policy,
    /// 판을 시작할 때 칸마다 우리 땅이었는가.
    home: Vec<bool>,
    /// 그때 우리 생산 시설의 레벨을 더한 것.
    home_factories: i64,
    /// 지난번에 따질 때의 통제권.
    control: Vec<Option<FactionId>>,
    /// 지난번에 따진 틱.
    judged: Option<u64>,
    /// 벌이고 있는 공세. 한 번에 하나다.
    offensive: Option<Offensive>,
    /// 보급이 끊긴 제 사단을 구하는 공세. 위의 것과 다른 군단으로, 함께 벌인다.
    relief: Option<Offensive>,
    /// 보급이 끊긴 적을 치는 공세. 이것도 다른 군단으로 함께 벌인다.
    pocket: Option<Offensive>,
    /// 치고 있는 나라와, 마지막으로 치던 틱. 그 나라가 지거나, 꺾이거나, 다시 치지 못한 지 오래될 때까지
    /// 다른 나라를 고르지 않는다.
    target: Option<(FactionId, u64)>,
    /// 이때까지는 다른 나라를 치지 않는다.
    rest: u64,
    /// 이때까지는 제 땅을 되찾으러 나서지 않는다.
    home_rest: u64,
    /// 이때까지는 끊긴 사단을 구하러 나서지 않는다.
    relief_rest: u64,
    /// 이때까지는 끊긴 적을 치러 나서지 않는다.
    pocket_rest: u64,
    /// 꺾인 나라와, 다시 고를 수 있는 틱.
    shunned: Vec<(FactionId, u64)>,
    /// 마지막으로 공세를 벌이고 있었거나 우리 땅이 바뀐 틱. 지키는 동안은 세지 않는다.
    moved: u64,
    /// 얼마 전에 빼앗긴 제 땅.
    losses: Vec<Loss>,
    /// 자동 생산 목록을 다시 정할 틱.
    list_due: u64,
    /// 바다의 일.
    navy: Navy,
    /// 막아 둔 바닷길.
    lanes: Lanes,
}

impl General {
    /// 새로 앉는다.
    pub fn new(us: FactionId, policy: Policy, start: &Start) -> Self {
        let home: Vec<_> = start.owners.iter().map(|&o| o == Some(us)).collect();
        let factories = start.factories.iter().zip(&home);
        Self {
            us,
            policy,
            home_factories: factories
                .filter(|&(_, &home)| home)
                .map(|(&level, _)| i64::from(level))
                .sum(),
            home,
            control: Vec::new(),
            judged: None,
            offensive: None,
            relief: None,
            pocket: None,
            target: None,
            rest: 0,
            home_rest: 0,
            relief_rest: 0,
            pocket_rest: 0,
            shunned: Vec::new(),
            moved: 0,
            losses: Vec::new(),
            list_due: 0,
            navy: Navy::new(),
            lanes: Lanes::default(),
        }
    }

    /// 바다 `most`칸 안의 제 땅끼리 남는 사단을 나눈다. 0이면 나누지 않는다.
    pub(crate) fn share_over_sea(&mut self, most: u32) {
        self.navy.ferry = most;
    }

    /// 벌이고 있는 공세.
    pub fn offensive(&self) -> Option<&Offensive> {
        self.offensive.as_ref()
    }

    /// 보급이 끊긴 제 사단을 구하는 공세.
    pub fn relief(&self) -> Option<&Offensive> {
        self.relief.as_ref()
    }

    /// 보급이 끊긴 적을 치는 공세.
    pub fn pocket(&self) -> Option<&Offensive> {
        self.pocket.as_ref()
    }

    /// 벌이고 있는 상륙.
    pub fn landing(&self) -> Option<&Landing> {
        self.navy.landing.as_ref()
    }

    /// 따질 때가 아니어도 틱마다 보는 것.
    pub(crate) fn watch(&mut self, map: &Map, view: &View) {
        self.navy.watch(map, view, self.us);
        self.lanes.watch(map, view);
    }

    /// 따질 때까지 기다리면 늦는 것을 세운다.
    pub(crate) fn halt(&self, view: &View, staff: &mut Staff) {
        self.navy.halt(view, self.us, staff);
    }

    /// 이 뷰에서 따질 때인가.
    pub fn is_due(&self, view: &View) -> bool {
        match self.judged {
            None => true,
            // 따질 틱을 지났는가로 본다: 늦은 상대는 틱을 건너뛰어 보므로 꼭 그 틱을 보지 못할 수 있다.
            Some(judged) => {
                let turn = |tick: u64| (tick + u64::from(self.us.get())) / tuning::JUDGE_EVERY;
                turn(view.tick) != turn(judged)
            }
        }
    }

    /// 한 번 따져 참모에게 지시한다.
    pub(crate) fn judge(&mut self, ground: &Ground, staff: &mut Staff) {
        let tick = ground.view.tick;
        if self.judged.is_none() {
            self.rest = tick + tuning::SETTLE;
            self.pocket_rest = self.rest;
        }
        self.judged = Some(tick);
        let control: Vec<_> = ground.view.provinces.iter().map(|p| p.controller).collect();
        let before = core::mem::replace(&mut self.control, control);
        self.note_losses(ground, &before);
        let ours = |owner: &Option<FactionId>| *owner == Some(self.us);
        let changed = |(was, is): (_, _)| ours(was) != ours(is);
        let waits = !self.policy.strikes(tick);
        if waits || self.offensive.is_some() || before.iter().zip(&self.control).any(changed) {
            self.moved = tick;
        }

        let mut corps = organize::corps(ground);
        let busy = |id| self.attacks(id) || self.navy.uses(id);
        organize::enlist(ground, &mut corps, staff, busy);
        // 상륙하러 나간 군단은 땅에서 치는 데 부르지 않는다.
        for c in corps.iter_mut().filter(|c| self.navy.uses(c.id)) {
            c.moving = true;
        }
        organize::hold_borders(ground, &corps, staff, self.navy.alarmed);
        if ground.view.tick >= self.list_due {
            self.list_due = ground.view.tick + tuning::LIST_EVERY;
            let list = organize::production(ground, staff, self.home_factories);
            if *staff.production() != list {
                organize::press(staff, Order::SetProduction(list));
            }
        }
        self.rescue(ground, &corps, staff, &before);
        self.close_in(ground, &corps, staff, &before);
        // 구하러 가거나 끊긴 적을 치러 나간 군단은 다른 공세에 부르지 않는다.
        for c in corps.iter_mut() {
            c.moving |= self.relieves(c.id) || self.closes_in(c.id);
        }
        self.campaign(ground, &corps, staff, &before);
        let mut navy = core::mem::take(&mut self.navy);
        let attacks = |id| self.attacks(id);
        let home = |p: ProvinceId| self.home[p.index()];
        let strikes = self.policy.strikes(tick);
        navy.judge(ground, &corps, staff, strikes, attacks, home);
        self.navy = navy;
        self.lanes.judge(ground, staff);
        organize::release(staff, |id| self.attacks(id) || self.navy.uses(id));
    }

    /// 땅에서 치러 나간 군단인가.
    fn attacks(&self, id: ArmyId) -> bool {
        self.strikes(id) || self.relieves(id) || self.closes_in(id)
    }

    fn strikes(&self, id: ArmyId) -> bool {
        self.offensive.as_ref().is_some_and(|o| o.uses(id))
    }

    /// 끊긴 사단을 구하러 나간 군단인가.
    fn relieves(&self, id: ArmyId) -> bool {
        self.relief.as_ref().is_some_and(|o| o.uses(id))
    }

    /// 끊긴 적을 치러 나간 군단인가.
    fn closes_in(&self, id: ArmyId) -> bool {
        self.pocket.as_ref().is_some_and(|o| o.uses(id))
    }

    /// 군단이 지금 맡은 일. 군단장을 고르는 데 쓴다.
    pub(crate) fn duty(&self, id: ArmyId) -> Duty {
        match &self.offensive {
            _ if self.navy.uses(id) => Duty::Strike,
            Some(offensive) if offensive.uses(id) => offensive.duty(),
            _ => Duty::Guard,
        }
    }

    /// 빼앗기고 있어 `target`을 치러 나서지 못하는가. 거두는 문턱보다 낮다([`tuning::CALM`]).
    fn unsafe_to_strike(&self, target: FactionId) -> bool {
        self.pressed(target, 0, tuning::CALM)
    }

    /// 얼마 전에 빼앗긴 제 땅을 적는다. 되찾은 것은 지운다.
    fn note_losses(&mut self, ground: &Ground, before: &[Option<FactionId>]) {
        let tick = ground.view.tick;
        self.losses
            .retain(|l| tick < l.tick + tuning::ALARM_WINDOW && !ground.ours(l.at));
        for (index, &owner) in before.iter().enumerate() {
            let at = ProvinceId::from_index(index);
            if owner == Some(self.us) && self.home[index] && !ground.ours(at) {
                let by = ground.owner(at);
                self.losses.push(Loss { tick, at, by });
            }
        }
    }

    /// 되찾으러 나선 뒤에 다른 곳을 또 빼앗겼는가.
    fn lost_elsewhere(&self, offensive: &Offensive) -> bool {
        let new = |l: &&Loss| l.tick > offensive.planned && !offensive.area.contains(&l.at);
        offensive.goal == Goal::Home
            && self.losses.iter().filter(new).count() >= tuning::ALARM_LOSSES
    }

    /// 침공을 받고 있는가. 치고 있는 나라가 되치는 것은 얻은 것보다 많이 잃을 때만 센다.
    fn invaded(&self, offensive: &Offensive, won: usize) -> bool {
        let Goal::Nation(target) = offensive.goal else {
            return false;
        };
        self.pressed(target, won, tuning::ALARM_LOSSES)
    }

    /// `target`을 치기에는 제 땅을 너무(`limit`칸) 빼앗기고 있는가. `won`은 그 나라에게서 얻은 칸이다.
    fn pressed(&self, target: FactionId, won: usize, limit: usize) -> bool {
        let by_target = self.losses.iter().filter(|l| l.by == Some(target)).count();
        let by_others = self.losses.len() - by_target;
        by_others >= limit || (by_target >= limit && by_target > won)
    }

    /// 끊긴 제 사단을 구하러 나서거나, 잇거나, 거둔다. 하던 공세의 군단은 부르지 않는다.
    fn rescue(
        &mut self,
        ground: &Ground,
        corps: &[Corps],
        staff: &mut Staff,
        before: &[Option<FactionId>],
    ) {
        let tick = ground.view.tick;
        if let Some(mut relief) = self.relief.take() {
            let was_ours = |p: ProvinceId| before.get(p.index()) == Some(&Some(self.us));
            let course = relief.course(ground, staff, |p| ground.ours(p) && !was_ours(p));
            if course == Course::Going && relief::is_needed(ground, &relief.area) {
                self.relief = Some(relief);
                return;
            }
            relief.call_off(staff, |_| true);
            // 길목을 잃은 것은 힘에서 밀린 것이 아니다. 바로 다른 길을 찾는다.
            if course == Course::Beaten && relief::has_way(ground, &relief.area) {
                self.relief_rest = tick + tuning::REST;
            }
        }
        if tick < self.relief_rest {
            return;
        }
        let mut free = corps.to_vec();
        for c in &mut free {
            c.moving |= self.strikes(c.id) || self.closes_in(c.id);
        }
        if let Some(plan) = relief::plan(ground, &free) {
            self.relief = Offensive::launch(plan, None, tick, staff);
        }
    }

    /// 우리 땅에 닿은 끊긴 적을 치러 나서거나, 잇거나, 거둔다. 다른 공세의 군단은 부르지 않는다. 다른 데서 제 땅을
    /// 빼앗기고 있으면 그리로 군이 있어야 하므로 나서지 않고, 하던 것도 거둔다.
    fn close_in(
        &mut self,
        ground: &Ground,
        corps: &[Corps],
        staff: &mut Staff,
        before: &[Option<FactionId>],
    ) {
        let tick = ground.view.tick;
        if let Some(mut pocket) = self.pocket.take() {
            let was_ours = |p: ProvinceId| before.get(p.index()) == Some(&Some(self.us));
            let course = pocket.course(ground, staff, |p| ground.ours(p) && !was_ours(p));
            let pressed = self.lost_beyond(&pocket.area) >= tuning::ALARM_LOSSES;
            if course == Course::Going && !pressed && pocket::is_cut(ground, &pocket.area) {
                self.pocket = Some(pocket);
                return;
            }
            pocket.call_off(staff, |_| true);
            if course == Course::Beaten || pressed {
                self.pocket_rest = tick + tuning::REST;
            }
        }
        if !self.policy.strikes(tick) || tick < self.pocket_rest {
            return;
        }
        let mut free = corps.to_vec();
        for c in &mut free {
            c.moving |= self.strikes(c.id) || self.relieves(c.id);
        }
        let others = || self.offensive.iter().chain(&self.relief);
        let plan = pocket::plan(ground, &free, |p| others().any(|o| o.area.contains(&p)));
        if let Some(plan) = plan.filter(|plan| self.lost_beyond(&plan.area) < tuning::CALM) {
            self.pocket = Offensive::launch(plan, None, tick, staff);
        }
    }

    /// 얼마 전에 `area` 밖에서 빼앗긴 제 땅의 수.
    fn lost_beyond(&self, area: &[ProvinceId]) -> usize {
        let beyond = self.losses.iter().filter(|l| !area.contains(&l.at));
        beyond.count()
    }

    /// 공세를 거두거나, 잇거나, 새로 벌인다.
    fn campaign(
        &mut self,
        ground: &Ground,
        corps: &[Corps],
        staff: &mut Staff,
        before: &[Option<FactionId>],
    ) {
        let tick = ground.view.tick;
        let was_ours = |p: ProvinceId| before.get(p.index()) == Some(&Some(self.us));
        let mut carried = None;
        if let Some(mut offensive) = self.offensive.take() {
            let course = offensive.course(ground, staff, |p| ground.ours(p) && !was_ours(p));
            let won = offensive.area.iter().filter(|&&p| ground.ours(p)).count();
            if course == Course::Beaten {
                offensive.call_off(staff, |_| true);
                self.rest = tick + tuning::REST;
                match offensive.goal {
                    Goal::Nation(nation) => {
                        self.shunned.push((nation, tick + tuning::SHUN));
                        self.target = None;
                    }
                    _ => self.home_rest = tick + tuning::REST,
                }
            } else if self.invaded(&offensive, won) {
                offensive.call_off(staff, |_| true);
                self.rest = tick + tuning::REST;
            } else if course == Course::Going {
                // 다른 곳을 또 빼앗겼으면 어디부터 되찾을지 다시 고른다. 나은 것이 없으면 하던 것을 잇는다.
                if self.lost_elsewhere(&offensive) {
                    offensive.planned = tick;
                    if let Some(plan) = self.recover(ground, corps)
                        && plan.area != offensive.area
                    {
                        self.offensive = Offensive::launch(plan, Some(offensive), tick, staff);
                        return;
                    }
                }
                if let (Goal::Nation(_), Some((_, last))) = (offensive.goal, &mut self.target) {
                    *last = tick;
                }
                self.offensive = Some(offensive);
                return;
            } else {
                carried = Some(offensive);
            }
        }
        self.shunned.retain(|&(_, until)| tick < until);
        let plan = self.choose(ground, corps);
        match plan {
            Some(plan) => {
                if let Goal::Nation(nation) = plan.goal {
                    self.target = Some((nation, tick));
                }
                self.offensive = Offensive::launch(plan, carried, tick, staff);
            }
            None => {
                if let Some(carried) = carried {
                    carried.call_off(staff, |_| true);
                }
            }
        }
    }

    fn recover(&self, ground: &Ground, corps: &[Corps]) -> Option<Plan> {
        // 끊긴 적을 치러 나간 곳은 거기 맡긴다.
        let clearing = |p: &ProvinceId| self.pocket.iter().any(|o| o.area.contains(p));
        offensive::recover(ground, corps, |p| self.home[p.index()] && !clearing(&p))
    }

    /// 맞닿은 나라가 `beside`개일 때 남의 나라를 치는 데 쓰는 군. 하나뿐인 전선에서 남겨 둔 군은 치는 앞에 선
    /// 같은 적을 볼 뿐이다. 서로 오래 서 있었으면 다 쓴다.
    fn budget(&self, tick: u64, beside: usize) -> Budget {
        if beside == 1 && tick >= self.moved + tuning::STANDOFF {
            Budget::standoff()
        } else {
            Budget::abroad()
        }
    }

    /// 다음 공세. 빼앗긴 제 땅이 먼저다.
    fn choose(&self, ground: &Ground, corps: &[Corps]) -> Option<Plan> {
        let tick = ground.view.tick;
        if tick >= self.home_rest
            && let Some(plan) = self.recover(ground, corps)
        {
            return Some(plan);
        }
        if !self.policy.strikes(tick) || tick < self.rest {
            return None;
        }
        let nations = ground.map.factions;
        let others = (1..nations).map(|step| {
            // 우리 다음 번호부터 한 바퀴 돈다: 값이 같을 때 번호가 작은 나라가 늘 뽑히지 않는다.
            FactionId::from_index((self.us.index() + step) % nations)
        });
        let beside: Vec<_> = others.filter(|&n| ground.borders(n)).collect();
        let budget = self.budget(tick, beside.len());
        if let Some((target, last)) = self.target {
            if self.unsafe_to_strike(target) {
                return None;
            }
            if let Some(plan) = offensive::against(ground, corps, target, budget) {
                return Some(plan);
            }
            if tick < last + tuning::PATIENCE && ground.borders(target) {
                return None;
            }
        }
        let shunned = |n: FactionId| self.shunned.iter().any(|&(shunned, _)| shunned == n);
        // 꺾인 나라 말고는 맞닿은 나라가 없으면 눈을 돌릴 데가 없다. 쉬고 나서 그 나라를 다시 본다.
        let elsewhere = beside.iter().any(|&n| !shunned(n));
        let open = beside.into_iter();
        open.filter(|&n| !elsewhere || !shunned(n))
            .filter(|&n| !self.unsafe_to_strike(n))
            .filter_map(|nation| offensive::against(ground, corps, nation, budget))
            .reduce(|a, b| if b.worth > a.worth { b } else { a })
    }
}
