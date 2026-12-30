//! 작전의 추적과 종료: 통제권이 바뀐 틱마다 대상을 고치고, 마친 작전을 빼고, 맡은 자리가 없어진
//! 사단을 세운다(operations.md §3, §5).

use alloc::vec::Vec;

use sim::{DivisionId, FactionId, ProvinceId};

use crate::army::{self, AfterRally, Army, Ending, Wait};
use crate::coast;
use crate::desk::Desk;
use crate::division::{Assignment, Division};
use crate::map::Map;
use crate::objectives::{self, Mission};

impl Desk {
    /// 통제권이 `before`에서 지금으로 바뀌었다. 예약과 중지 중인 것까지 모든 작전의 대상을 고친다.
    pub(crate) fn retarget(&mut self, map: &Map, before: &[Option<FactionId>]) {
        self.refit(|desk, mission| {
            let (control, sites, us) = (&desk.control, desk.sites(), desk.faction);
            objectives::update(map, before, control, sites, us, mission, &desk.enemies);
        });
    }

    /// 다시 접속했다. 모든 작전의 대상을 지금의 전황에 맞춘다. 앞의 통제권은 모른다([`objectives::resume`]).
    pub(crate) fn resume_missions(&mut self, map: &Map) {
        self.refit(|desk, mission| {
            let (control, sites, us) = (&desk.control, desk.sites(), desk.faction);
            objectives::resume(map, control, sites, us, mission, &desk.enemies);
        });
    }

    /// 시설이 달라졌다. 전선마다 맡은 해안에서 무엇이 값진지 다시 가린다. 달라진 전선만 자리를 다시 나눈다.
    pub(crate) fn appraise_coasts(&mut self, map: &Map) {
        let mut armies = core::mem::take(&mut self.armies);
        for army in &mut armies {
            for (place, mission) in army.queue.iter_mut().enumerate() {
                let (sites, us) = (self.sites(), self.faction);
                let changed = objectives::appraise(map, &self.control, sites, us, mission);
                army.redeploy |= changed && place == 0;
            }
        }
        self.armies = armies;
    }

    fn refit(&mut self, change: impl Fn(&Self, &mut Mission)) {
        let mut armies = core::mem::take(&mut self.armies);
        // 군단마다 같은 본토를 맡는 일이 흔하다. 같은 작전은 한 번만 구한다.
        let mut known: Vec<(Mission, Mission)> = Vec::new();
        for a in armies.iter_mut().filter(|a| !a.queue.is_empty()) {
            a.redeploy = true;
            for mission in &mut a.queue {
                if let Some((_, now)) = known.iter().find(|(old, _)| old == mission) {
                    mission.clone_from(now);
                    continue;
                }
                let old = mission.clone();
                change(self, mission);
                known.push((old, mission.clone()));
            }
            if let Some(front @ Mission::Front { .. }) = a.queue.first() {
                let present = |p: &ProvinceId| front.holds(*p);
                a.pins.retain(|(p, _)| present(p));
                a.sectors.retain(|(p, _)| present(p));
            }
            // 취소된 아군 소탕은 예약 중이라도 제거한다. 선행 임무에는 영향이 없다.
            if matches!(a.queue.last(), Some(Mission::Sweep { territory, .. }) if territory.is_empty())
            {
                a.remove_order(a.queue.len() - 1);
                if a.queue.is_empty() {
                    finish_queue(a);
                }
                a.sweep_lost = true;
            }
        }
        self.armies = armies;
    }

    /// 마친 작전을 목록에서 뺀다.
    pub(crate) fn advance_orders(&mut self) {
        let (control, faction) = (&self.control, Some(self.faction));
        for a in &mut self.armies {
            // 적군의 후퇴가 끝날 때는 통제권 변화가 없어도 완료 조건이 달라진다.
            for mission in &mut a.queue {
                if let Mission::Pocket { area, .. } | Mission::Mainland { area, .. } = mission {
                    area.retain(|&p| {
                        control[p.index()] != faction
                            || self
                                .enemies
                                .iter()
                                .any(|enemy| enemy.location == p && enemy.retreating)
                    });
                }
            }
            advance(a);
        }
    }

    /// 군단부터 집결을 끝낸 다음 야전군의 가용 부대를 센다. 막 복귀한 군단도 포함한다.
    ///
    /// 다 모인 조직은 쌓아 둔 다음 집결지로 간다. 없으면 집결이 끝나고 하던 작전을 잇는다. 바다의 집결이 부르는 사단이 이제 하나도
    /// 없어도 끝난다([`Desk::end_left_rally`]).
    pub(crate) fn arrivals(&mut self, map: &Map) {
        // 야전군은 군단 뒤에 늘어서 있다.
        for i in 0..self.armies.len() {
            if self.end_left_rally(i) {
                continue;
            }
            let Some(goal) = self.armies[i].destination else {
                continue;
            };
            if self.gathering.contains(&self.armies[i].id) {
                continue;
            }
            let follows = |armies: &[Army], d: &Division| army::followed(armies, d) == Some(i);
            let mut any = false;
            let done = self
                .divisions
                .iter()
                .filter(|d| d.is_alive() && d.available() && follows(&self.armies, d))
                .all(|d| {
                    any = true;
                    // 목적지에서 아직 싸우고 있으면 닿은 것이 아니다.
                    d.location == goal && d.path.is_empty() && d.entered_from.is_none()
                });
            if !any || !done {
                continue;
            }
            let army = &mut self.armies[i];
            if army.waypoints.is_empty() {
                match map.is_sea(goal) {
                    true => army.finish_rally_at(goal),
                    false => army.finish_rally(),
                }
                continue;
            }
            let next = army.waypoints.remove(0);
            army.destination = Some(next);
            if map.is_sea(next) {
                army.uncalled.get_or_insert_default();
            }
            army.redeploy = true;
            // 후퇴하는 중이라 세지 않은 사단은 회복한 다음에 새 집결지로 따라간다.
            for d in &mut self.divisions {
                if d.assignment == Assignment::Recovering && follows(&self.armies, d) {
                    d.post = Some(next);
                }
            }
        }
    }

    /// 이 사단의 군단이 따르는 조직. 군단이 야전군을 따르면 그 야전군이다. 바다의 집결이 이 사단을 부르지 않아도 그 조직이다.
    pub(crate) fn owner(&self, d: &Division) -> Option<usize> {
        let corps = d.corps?;
        army::effective(&self.armies, corps)
    }

    /// 이 사단을 모으거나, 모은 다음 바다에서 기다리는([`Army::lies_at`]) 조직. 따로 하는 일이 있으면 그 일을 맡긴 조직이다.
    fn gatherer(&self, d: &Division) -> Option<usize> {
        let lies = |id| army::find(&self.armies, id).filter(|&i| self.armies[i].lies_at.is_some());
        self.owner(d).or_else(|| {
            let corps = army::find(&self.armies, d.corps?)?;
            lies(d.corps?).or_else(|| lies(self.armies[corps].parent?))
        })
    }

    /// 바다에 모이거나 모여서 기다리는 조직이 이 사단을 부르지 않는가. 화면이 따로 기다리는 사단으로 보인다.
    pub(crate) fn leaves_out(&self, d: &Division) -> bool {
        let gatherer = self.gatherer(d);
        gatherer.is_some_and(|i| self.armies[i].leaves_out(d.id))
    }

    /// 이 사단이 따르는 조직이 바다에 모이는 중이면, 그 집결은 이제 이 사단을 부르지 않는다. 모여서 기다리는 중이어도 적어 둔다.
    pub(crate) fn leave_out(&mut self, d: &Division) {
        if let Some(owner) = self.gatherer(d) {
            self.armies[owner].leave_out(d.id);
        }
    }

    /// 이 사단들이 직접 명령을 받았다. 바다의 집결은 이제 그 사단들을 부르지 않는다: 건너편에 내린 다음 빈 바다로 돌아가지 않는다. 남은
    /// 사단이 없으면 그 집결은 여기서 끝난다.
    pub(crate) fn leave_gathering(&mut self, sent: &[DivisionId]) {
        for &id in sent {
            let index = self.find_division(id);
            if let Some(owner) = index.and_then(|i| self.gatherer(&self.divisions[i])) {
                self.armies[owner].leave_out(id);
                self.end_left_rally(owner);
            }
        }
    }

    /// 이 사단을 다시 부른다. 플레이어가 군단에 넣었거나 직접 명령을 거뒀다.
    pub(crate) fn call_back(&mut self, id: DivisionId) {
        for army in &mut self.armies {
            if let Some(uncalled) = &mut army.uncalled {
                uncalled.retain(|&other| other != id);
            }
        }
    }

    /// 바다의 집결에 부르는 사단이 하나도 남지 않았으면 끝낸다: 모두 직접 명령으로 떠났거나 그 뒤에 새로 나온 사단이다. 끝냈으면
    /// 참이다. 사단이 아예 없는 조직의 집결은 그대로 둔다. 다 모여 기다리던 바다에 부른 사단이 남지 않았으면 그 기다림을 끝낸다.
    pub(crate) fn end_left_rally(&mut self, owner: usize) -> bool {
        if let Some(sea) = self.armies[owner].lies_at {
            let army = &self.armies[owner];
            let lies = |d: &Division| d.location == sea && d.path.is_empty() && !d.retreating;
            let mut troops = self.divisions.iter().filter(|d| d.is_alive() && lies(d));
            if !troops.any(|d| self.gatherer(d) == Some(owner) && !army.leaves_out(d.id)) {
                self.armies[owner].stop_gathering();
            }
            return false;
        }
        let troops = self.divisions.iter().filter(|d| d.is_alive());
        let mut troops = troops.filter(|d| self.owner(d) == Some(owner)).peekable();
        let army = &self.armies[owner];
        let left = troops.peek().is_some() && troops.all(|d| army.leaves_out(d.id));
        if left {
            let army = &mut self.armies[owner];
            army.finish_rally();
            army.gathered = false; // 모인 것이 아니라 떠났다
        }
        left
    }

    /// 종료 조건과, 맡은 자리와 남은 길이 아직 유효한지 확인한다. 맡은 자리를 잃은 사단은 멈추고,
    /// 적 칸에 있었으면 스스로 물러난다.
    pub(crate) fn settle(&mut self) {
        for i in 0..self.divisions.len() {
            let d = &self.divisions[i];
            if d.off_duty() {
                continue;
            }
            let owner = army::followed(&self.armies, d);
            if owner.is_some_and(|owner| self.permits(&self.armies[owner], d)) {
                continue;
            }
            let d = &mut self.divisions[i];
            // 후퇴하는 동안 집결이 끝났으면 회복 대기만 지운다.
            if d.retreating {
                d.forget();
                continue;
            }
            // 해안을 지키는 전선에서 가던 칸만 잃었으면 걷던 길을 남겨 둔다. 곧 새 자리를 받고, 같은 쪽이면 걸음을 잇는다.
            // 새 자리를 받지 못하더라도 적의 칸으로 걷거나 싸우던 데서 버티지 않게, 그런 길은 남기지 않는다.
            let guards = owner.is_some_and(|owner| {
                let army = &self.armies[owner];
                let coast = coast::guarded(army.queue.first());
                army.active() && army.destination.is_none() && coast.is_some_and(|c| !c.is_empty())
            });
            let ours = |p: ProvinceId| self.control[p.index()] == Some(self.faction);
            let goes_on = guards
                && d.assignment == Assignment::Hold
                && d.entered_from.is_none()
                && d.next_province().is_some_and(ours);
            if goes_on {
                d.post = None;
            } else {
                d.stop();
            }
            if let Some(owner) = owner {
                // 집결지만 다음 곳으로 바뀌었으면 아직 가는 중이다.
                d.onward = self.armies[owner].bound_for();
                self.armies[owner].redeploy = true;
            }
        }
    }

    /// 사단이 맡은 자리와 다음 걸음이 조직의 지금 작전에 맞는가.
    fn permits(&self, army: &Army, d: &Division) -> bool {
        let Some(post) = d.post else {
            return false;
        };
        if !army.active() {
            return false;
        }
        // 집결하는 동안 작전의 자리는 쓰지 않는다.
        if matches!(d.assignment, Assignment::Rally | Assignment::Recovering)
            || army.destination.is_some()
        {
            return army.destination == Some(post)
                && matches!(d.assignment, Assignment::Rally | Assignment::Recovering);
        }
        let Some(mission) = army.queue.first() else {
            return false;
        };
        if d.next_province()
            .is_some_and(|q| !self.ours(q) && (q != post || d.assignment != Assignment::Occupy))
        {
            return false;
        }
        match (d.assignment, mission) {
            (Assignment::Hold, Mission::Front { .. } | Mission::Occupy(_)) => {
                self.ours(post) && self.holds(mission, post)
            }
            (Assignment::Occupy, _) => {
                !self.ours(post) && mission.targets().binary_search(&post).is_ok()
            }
            _ => false,
        }
    }
}

/// 자동 종료는 플레이어가 내린 중지나 이전 실패로 인한 대기를 해제하지 않는다. 모으는 동안 하던 작전이 다
/// 끝났으면, 그 뒤에 맡기는 것은 새 작전이라 실행을 기다린다.
pub(crate) fn finish_queue(a: &mut Army) {
    a.running = false;
    if a.after_rally == AfterRally::Resume {
        a.after_rally = AfterRally::Start;
    }
    if !a.blocked() {
        a.wait = None;
    }
}

/// 목록 맨 앞의 마친 작전을 뺀다.
fn advance(a: &mut Army) {
    // 실패한 작전은 한 번만 꺼내고, 플레이어가 재개하기 전에는 그 뒤의 실패를 넘기지 않는다.
    if a.wait == Some(Wait::Failed) {
        return;
    }
    let mut told = false;
    while let Some(head) = a.queue.first() {
        let failed = matches!(head, Mission::Breached);
        // 집결하는 동안은 작전의 차례가 아니다. 실패는 집결이 끝나면 알린다.
        if !(head.finished() || failed && a.destination.is_none()) {
            break;
        }
        // 맡은 국경이 없어진 전선과 그 나라의 땅이 남지 않은 섬멸. 다른 땅으로 옮겨 가지 않고 끝났다고
        // 알린다.
        let ending = match head {
            Mission::Front { .. } => Some(Ending::Front),
            Mission::Pocket { .. } | Mission::Mainland { .. } => Some(Ending::Destroy),
            _ => None,
        };
        // 한 틱에 여럿이 끝나면 앞의 것을 알린다: 전선 뒤에 예약한 섬멸이 같은 틱에 끝나는 일이 흔하다.
        if let Some(ending) = ending
            && !told
        {
            a.ended = Some((a.order_ids[0], ending));
            told = true;
        }
        a.remove_order(0);
        a.pins.clear();
        a.sectors.clear();
        a.redeploy = true;
        if failed {
            a.running = false;
            a.wait = Some(Wait::Failed);
            break;
        }
        if a.queue.is_empty() {
            finish_queue(a);
        } else if a.running {
            a.wait = None;
        }
    }
}

/// 직접 이동이나 물러나기를 마쳤으면 군단의 배치 대상에 다시 들어간다. 적 칸에 닿은 직접 명령은 그
/// 칸을 차지할 때까지 끝나지 않는다.
pub(crate) fn finish_orders(armies: &mut [Army], d: &mut Division) {
    let ordered = matches!(d.assignment, Assignment::Manual | Assignment::Withdraw);
    if ordered && d.path.is_empty() && d.waypoints.is_empty() && d.entered_from.is_none() {
        rejoin(armies, d);
    }
}

/// 군단의 배치 대상에 다시 넣는다. 집결 중에 끊긴 공격의 회복 대기는 남긴다.
pub(crate) fn rejoin(armies: &mut [Army], d: &mut Division) {
    if d.assignment != Assignment::Recovering {
        d.forget();
    }
    redeploy_corps(armies, d);
}

/// 사단이 속한 군단의 배치를 다시 계산하게 한다.
pub(crate) fn redeploy_corps(armies: &mut [Army], d: &Division) {
    if let Some(corps) = d.corps.and_then(|id| army::find(armies, id)) {
        armies[corps].redeploy = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::objectives::Against;
    use alloc::string::String;
    use alloc::vec;
    use sim::ArmyId;

    #[test]
    fn of_two_operations_that_end_in_one_tick_the_first_is_told() {
        let mut a = Army::corps(ArmyId(1), String::from("A"));

        a.push_order(
            1,
            Mission::Front {
                against: Against::Everyone,
                edges: Vec::new(),
                coast: objectives::Coast::default(),
            },
        );
        a.push_order(
            2,
            Mission::Pocket {
                nation: Some(FactionId::from_index(1)),
                area: Vec::new(),
            },
        );
        a.push_order(3, Mission::Occupy(vec![ProvinceId(0)]));
        a.running = true;
        advance(&mut a);
        assert_eq!(a.ended, Some((1, Ending::Front)));
        assert_eq!(a.order_ids, [3]);
        assert!(a.running);
    }
}
