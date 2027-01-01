//! 다시 접속했을 때 새로 시작하기(operations.md §8): 서버가 맡아 둔 계획([`Plans`])과 돌아온 뷰, 아직 적용되지 않은 명령에서
//! 책상을 되만든다.
//!
//! 사단이 무엇을 하고 있었는지는 맡기지 않으므로 길에서 읽는다. 길의 끝이 군단의 작전이 맡은 칸이면 그 칸을 맡은 것이다. 자리를
//! 처음부터 다시 나누면 멈춘 판에서 새로고침만 해도 사단들이 서로 자리를 바꾼다.

use alloc::collections::{BTreeMap, VecDeque};
use alloc::vec::Vec;

use sim::{ArmyId, DivisionId, MAX_PATH, Order, ProvinceId};
use view::View;

use crate::army::{self, Army, Wait};
use crate::desk::Desk;
use crate::division::{Assignment, Division};
use crate::map::Map;
use crate::objectives::{Enemy, Mission};
use crate::path::Pathfinder;
use crate::plans::{Deferred, Plans, left_to_take, owners};

/// 돌아온 책상과, 그러면서 알게 된 것.
pub(crate) struct Resumed {
    pub desk: Desk,
    /// 그사이에 해체된 군단들. 해체를 기다리는 군단도 든다.
    pub gone: Vec<ArmyId>,
    /// 직접 보낸 곳까지 잇지 못한 사단. 번호 순이다.
    pub cut_short: Vec<DivisionId>,
    /// 닿지 않은 것도 달라진 땅도 없어, 자리를 다시 나눌 조직이 없다.
    pub settled: bool,
}

/// 기다리는 이동. 길과, 첫 걸음을 처음부터 걷게 하는가. 정지면 길이 비어 있다.
pub(crate) type Marches<'a> = BTreeMap<DivisionId, (&'a [ProvinceId], bool)>;

/// `pending`에서 사단마다 마지막 이동이나 정지.
pub(crate) fn marches(pending: &[Order]) -> Marches<'_> {
    let marches = pending.iter().filter_map(|order| match order {
        Order::March {
            division,
            path,
            afresh,
        } => Some((*division, (&path[..], *afresh))),
        Order::Halt { division } => Some((*division, (&[][..], false))),
        _ => None,
    });
    marches.collect()
}

/// 맡아 둔 계획에서 책상을 되만든다. 계획이 없으면 빈 계획이고, 이미 걷거나 싸우는 사단은 그 일을 직접 받은 명령처럼 마친다.
/// `beside`는 같은 나라의 다른 사람이 지키는 칸이다([`Desk::beside`]).
pub(crate) fn resume(
    map: &Map,
    pathfinder: &mut Pathfinder,
    faction: sim::FactionId,
    view: &View,
    pending: &[Order],
    plans: Option<&Plans>,
    beside: Vec<ProvinceId>,
) -> Resumed {
    let mut desk = Desk::new(faction);
    desk.beside = beside;
    desk.tick = Some(view.tick);
    desk.control = view.provinces.iter().map(|p| p.controller).collect();
    desk.see_sites(view);
    desk.see_landings(map, view);
    let enemies = view.divisions.iter().filter(|d| d.own.is_none());
    desk.enemies = enemies.map(Enemy::seen).collect();
    if let Some(plans) = plans {
        desk.armies.clone_from(&plans.armies);
        desk.fleets.clone_from(&plans.fleets);
    }

    // 서버가 죽었다 살아나 판이 계획보다 앞으로 되돌아갔으면, 자리를 나눠 준 명령도 없던 일이 됐다. 실행 중인 조직은 모두 지금의
    // 사단들에서 다시 나눈다.
    let rewound = plans.is_some_and(|plans| plans.tick > view.tick);
    // 끊기기 전의 참모가 해체하라고 한 군단. 그때 이미 남은 조직의 자리를 다시 정해 걷게 했다.
    let told = desk.armies.iter().filter(|a| !a.field && a.dissolved);
    let told: Vec<_> = told.map(|a| a.id).collect();
    // 소속 군단이 없어진 야전군은 남은 군단이 그 자리를 나눠 맡는다. 그사이에 성향이 다른 군단장이 앉은 군단도 자리를 다시 나눈다.
    let mut gone = desk.meet_corps(map, view);
    let bereft = |army: &Army| army.redeploy;
    let mut again: Vec<_> = desk
        .armies
        .iter()
        .filter(|a| bereft(a))
        .map(|a| a.id)
        .collect();
    // 그 군단이 아직 있으면 서버가 거부했거나, 해체가 틱을 기다리고 있다. 거부됐으면 군단이 있는 것으로 자리를 도로 나눠야 한다.
    for i in told.iter().filter_map(|&id| army::find(&desk.armies, id)) {
        let owner = army::effective(&desk.armies, desk.armies[i].id);
        again.extend(owner.map(|owner| desk.armies[owner].id));
    }

    // 맡던 땅이 달라졌거나 작전이 끝나 다음 것으로 넘어간 조직은 자리를 다시 나눈다.
    let current = |desk: &Desk| -> Vec<_> {
        let armies = desk.armies.iter();
        armies.map(|a| (a.id, a.queue.first().cloned())).collect()
    };
    let before = current(&desk);
    // 끊기지 않은 참모는 땅의 주인이 바뀔 때만 대상을 다시 구한다. 그대로인데 다시 구하면, 공장이 늘거나 줄어 상대의 본토가 달라진
    // 만큼 소탕의 대상이 바뀐다.
    let held = plans.and_then(|plans| plans.owners);
    if held.is_none() || held != owners(&desk) {
        desk.resume_missions(map);
    }
    desk.advance_orders();
    for (old, now) in before.iter().zip(current(&desk)) {
        if *old != now {
            again.push(now.0);
        }
    }
    for now in left_to_take(&desk) {
        let mut left = plans.iter().flat_map(|plans| &plans.left);
        if left.any(|old| old.0 == now.0 && *old != now) {
            again.push(now.0);
        }
    }

    // 기다리는 편성을 먼저 적용하고 길을 읽는다. 옛 군단의 작전으로는 새 군단이 준 길을 알아볼 수 없다.
    let own = view
        .divisions
        .iter()
        .filter_map(|d| Some((d, d.own.as_ref()?)));
    desk.divisions = own.map(|(d, own)| Division::seen(d, own)).collect();
    // 끊긴 사이에 나온 사단도 바다의 집결이 부르지 않는다. 기다리는 편입이 군단에 넣은 사단은 다시 부르므로 그보다 먼저 본다.
    if let Some(plans) = plans {
        for i in 0..desk.divisions.len() {
            if Some(desk.divisions[i].id) > plans.newest {
                let new = desk.divisions[i].clone();
                desk.leave_out(&new);
            }
        }
    }
    gone.extend(desk.realign(map, view, pending));
    let marches = marches(pending);
    let mut cut_short = Vec::new();
    let mut settled = true;
    // 참모가 내기로 한 이동이 없던 일이 된 군함. 서버가 되돌아갔으면 모두 그렇다.
    let mut astray = Vec::new();
    let mut divisions = core::mem::take(&mut desk.divisions);
    for d in &mut divisions {
        // 편성을 옮기며 바뀐 것은 소속만 쓴다.
        if let Some(own) = view.division(d.id).and_then(|seen| seen.own.as_ref()) {
            (d.path, d.progress) = (own.path.iter().copied().collect(), own.progress);
        }
        (d.assignment, d.post) = (Assignment::Idle, None);
        if d.retreating {
            d.path.clear(); // 물러나는 길은 서버의 것이다
        }
        if let Some(&(path, afresh)) = marches.get(&d.id) {
            if afresh {
                d.progress = 0;
            }
            d.walk(path.iter().copied().collect());
        }
        let Some(plans) = plans else {
            let busy = !d.path.is_empty() || d.entered_from.is_some();
            if busy && !d.retreating {
                d.assignment = Assignment::Manual;
            }
            continue;
        };
        let end = d.path.back().copied().unwrap_or(d.location);
        let halted =
            d.corps.is_some_and(|id| told.contains(&id)) && desk.halted(map, pathfinder, d);
        let unheard = halted || (!d.retreating && plans.unheard(d.id, end));
        if unheard || rewound {
            astray.push(d.id);
        }
        let goals = plans.goals(d.id).filter(|_| !d.retreating);
        let deferred = plans.deferred(d.id, end);
        if let Some(deferred) = deferred.filter(|_| !unheard && !d.retreating) {
            desk.turn_off(map, pathfinder, d, deferred, goals.is_some());
        }
        let lands = goals.is_some() && plans.lands(d.id);
        let by_hand = goals.map(|goals| desk.go_on(map, pathfinder, d, goals));
        if lands && d.assignment == Assignment::Manual {
            d.land_first(map);
        }
        // 물러나는 사단의 이동은 서버가 이미 거뒀다. 보낸 곳에 닿은 다음 밀려났는지는 여기서 알 수 없고, 어느 쪽이든 그
        // 사단은 거기 있지 않으므로 알린다. 다 물러난 다음에 돌아왔을 때와 같다.
        let repelled = d.retreating && plans.goals(d.id).is_some();
        // 처음 닿는 땅에서 멈출 사단의 길이 더 멀리 남아 있던 것은 끊긴 것이 아니다. 길이 바다에서 끝나면 내리지 못한다.
        let ashore = lands && !map.is_sea(d.path.back().copied().unwrap_or(d.location));
        // 쫓거나 호위하는 군함이 갈 바다는 참모가 고친다. 처음 보낸 곳과 다른 것은 끊긴 것이 아니다.
        let led = desk.fleets.is_led(d.id);
        if !led && (repelled || (by_hand == Some(Way::CutShort) && !ashore)) {
            cut_short.push(d.id);
        }
        // 배를 탈 해안에서 기다리던 사단은 군단이 데려가지 않는다.
        if desk.fleets.is_waiting(d) {
            d.assignment = Assignment::Manual;
        }
        if d.assignment != Assignment::Manual && desk.recognize(map, pathfinder, d, unheard) {
            let owner = army::followed(&desk.armies, d);
            again.extend(owner.map(|i| desk.armies[i].id));
        }
        // 직접 보낸 이동만 잃었으면 남은 길까지만 가고, 군단의 다른 사단은 그대로 둔다.
        if unheard && goals.is_none() {
            settled = false;
            if d.corps.is_some() {
                // 자리를 나눠 준 명령이 닿지 않았다. 그대로 두면 작전은 실행 중인데 사단은 선 자리를 제 자리로 안다.
                let owner = army::followed(&desk.armies, d);
                again.extend(owner.map(|i| desk.armies[i].id));
            } else {
                d.stop(); // 직접 멈춘 명령이 닿지 않았다. 싸우던 칸에서 물러나는 것은 그대로다
            }
        }
    }
    desk.divisions = divisions;
    // 어느 해안으로 올지는 사단을 어디로 보내 두었는지에도 달렸다.
    desk.landings = desk.landings(map, view);
    if plans.is_some() {
        // 판이 되돌아갔으면 그때의 군함은 아직 나오지 않았고, 다시 나올 때 같은 번호를 받는다.
        let last = desk.divisions.last().map(|d| d.id);
        desk.fleets.newest = desk.fleets.newest.min(last);
        desk.keep_fleets(map);
        desk.catch_up_chases(map, &astray);
        desk.leave_beaten(map, &astray);
    } else {
        desk.form_fleets(map);
    }

    for i in 0..desk.armies.len() {
        let army = &desk.armies[i];
        let holds = army.running && army.destination.is_none();
        // 야전군 안에서 따로 맡긴 작전을 실행하지 않고 있거나 나설 사단이 없는 군단의 표시는 내려가지 않는다. 끊기지 않은 참모도 그
        // 야전군의 자리를 틱마다 다시 나눈다.
        let idle = !army.active() || desk.troops(i).next().is_none();
        let idle_child = army.parent.is_some() && army.independent() && idle;
        let changed = holds && (rewound || again.contains(&army.id));
        settled &= !changed;
        let redeploy = changed || idle_child;
        // 끊기지 않은 참모라면 틱마다 다시 보고 있을 조직이다. 다음에 정할 때 진짜 까닭이 된다.
        let partial = holds && army.wait.is_none() && desk.open_ended(map, i);
        let army = &mut desk.armies[i];
        army.redeploy = redeploy;
        if partial {
            army.wait = Some(Wait::Partial);
        }
    }
    desk.advance_orders();
    // 다 모였는지도 끊기지 않은 참모처럼 새 뷰에서만 새로 본다. 이미 본 뷰에서 또 보면, 그 뒤에 거둔 길과 바뀐 편성까지 얹혀 있어
    // 집결이 한 틱 먼저 끝난다. 미룬 것은 다음 뷰가 오면 끝난다.
    if plans.is_some_and(|plans| plans.tick != view.tick) {
        desk.arrivals(map);
    } else {
        let gathering = desk.armies.iter().filter(|a| a.destination.is_some());
        desk.gathering = gathering.map(|a| a.id).collect();
    }
    desk.settle();
    desk.mark_losses(map);
    Resumed {
        desk,
        gone,
        cut_short,
        settled,
    }
}

/// 직접 받은 이동이 어떻게 됐는가.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    /// 잇는다. 다 갔으면 마친 것이다.
    GoesOn,
    /// 명령이 닿지 않았거나, 공격이 깨져 길이 달라졌다. 서버에 남은 길까지만 간다.
    CutShort,
}

impl Desk {
    /// 끊기기 전의 참모가 내지 않은 이동을 되살린다: 서버에 남은 길을 갈라지는 칸까지 가고, 거기서 바라던 끝으로 간다. 갈 길이 그새 없어졌으면
    /// 서버의 길을 그대로 둔다. 새로 낼 것인지는 다음에 정할 때 늘 하던 대로 견준다.
    fn turn_off(
        &self,
        map: &Map,
        pathfinder: &mut Pathfinder,
        d: &mut Division,
        deferred: &Deferred,
        by_hand: bool,
    ) {
        let &Deferred { from, to, .. } = deferred;
        let mut path = d.path.clone();
        // 갈라지는 칸을 이미 지났으면 지금 선 칸에서 찾는다.
        let shared = path.iter().position(|&p| p == from).map_or(0, |i| i + 1);
        path.truncate(shared);
        let start = path.back().copied().unwrap_or(d.location);
        let owner = army::followed(&self.armies, d);
        let gathers = owner.is_some_and(|i| self.armies[i].destination.is_some());
        let mut find = |start| {
            if start == to {
                Some(VecDeque::new())
            } else if by_hand || gathers {
                let unit = map.unit_type(d.unit_type);
                pathfinder.find_direct(map, unit, |p| self.ours(p), start, to)
            } else {
                // 작전은 우리 땅으로만 걷고 배를 타지 않는다. 칠 칸이면 그 칸만 적의 것이다.
                pathfinder.find_within(map, start, to, |p| p == to || self.ours(p))
            }
        };
        let Some(mut rest) = find(start) else {
            return;
        };
        // 땅의 주인이 바뀌어 거기서 되돌아오게 됐으면 갔다가 오지 않고 여기서 바로 간다.
        if rest.iter().any(|p| *p == d.location || path.contains(p)) {
            let Some(straight) = find(d.location) else {
                return;
            };
            path.clear();
            rest = straight;
        }
        path.extend(rest);
        d.walk(path);
    }

    /// 직접 받은 이동을 잇는다. `d.path`는 서버에 있는 길이고, `goals`는 지금 가는 곳과 그다음에 들를 곳이다.
    ///
    /// 걸어 둔 명령은 계획대로일 때만 저절로 잇는다. 그래서 길의 끝이 가려던 곳이 아니면 명령을 다시 내지 않는다.
    fn go_on(
        &self,
        map: &Map,
        pathfinder: &mut Pathfinder,
        d: &mut Division,
        goals: &[ProvinceId],
    ) -> Way {
        let Some(&end) = d.path.back() else {
            let here = goals.iter().position(|&goal| goal == d.location);
            if let Some(at) = here {
                d.waypoints = goals[at + 1..].to_vec();
            }
            // 적 칸에서 싸우고 있으면 차지할 때까지 끝나지 않는다.
            if d.entered_from.is_some() || !d.waypoints.is_empty() {
                d.assignment = Assignment::Manual;
            }
            return match here {
                Some(_) => Way::GoesOn,
                None => Way::CutShort,
            };
        };
        d.assignment = Assignment::Manual;
        if let Some(at) = goals.iter().position(|&goal| goal == end) {
            d.waypoints = goals[at + 1..].to_vec();
            return Way::GoesOn;
        }
        let Some(rest) = self.rest_of_the_way(map, pathfinder, d, end, goals[0]) else {
            return Way::CutShort;
        };
        d.path.extend(rest);
        d.waypoints = goals[1..].to_vec();
        Way::GoesOn
    }

    /// 서버에는 길의 앞부분([`MAX_PATH`])만 있을 수 있다. 서버에 남은 길이 `to`로 가는 가장 싼 길의 앞부분이면 그 나머지다.
    fn rest_of_the_way(
        &self,
        map: &Map,
        pathfinder: &mut Pathfinder,
        d: &Division,
        end: ProvinceId,
        to: ProvinceId,
    ) -> Option<Vec<ProvinceId>> {
        let ours = |p: ProvinceId| self.ours(p);
        let unit = map.unit_type(d.unit_type);
        let whole = pathfinder.find_direct(map, unit, ours, d.location, to)?;
        let rest: Vec<_> = pathfinder.find_direct(map, unit, ours, end, to)?.into();
        let cost = |path: &mut dyn Iterator<Item = ProvinceId>| -> Option<i64> {
            let mut at = d.location;
            let mut cost = 0;
            for next in path {
                cost += map.pace(unit, at, next)?;
                at = next;
            }
            Some(cost)
        };
        let whole = cost(&mut whole.into_iter())?;
        let joined = cost(&mut d.path.iter().chain(&rest).copied())?;
        (joined == whole).then_some(rest)
    }

    /// 해체하라고 했던 군단의 사단이, 모이러 나서기 전에 그 때문에 서 있는가. 끊기기 전의 참모는 나서지 않은 사단을 세운다.
    ///
    /// 적지 앞에서 쉬는 사단도 길이 비어 있다. 그런 사단은 집결지로 가는 다음 칸이 적지다. 배를 탈 차례면 바다 건너 처음 닿는 땅을 본다: 적의 해안에 내릴 사단은 부두에서 쉰다. 서버의 길만으로는 둘을 가리지 못하므로,
    /// 해체와 상관없는 군단의 사단에는 묻지 않는다.
    fn halted(&self, map: &Map, pathfinder: &mut Pathfinder, d: &Division) -> bool {
        if !d.path.is_empty() || d.entered_from.is_some() || d.retreating {
            return false;
        }
        let owner = army::followed(&self.armies, d);
        let Some(to) = owner.and_then(|i| self.armies[i].destination) else {
            return false;
        };
        let unit = map.unit_type(d.unit_type);
        let way = pathfinder.find_direct(map, unit, |p| self.ours(p), d.location, to);
        way.is_some_and(|way| {
            let shore = way.iter().find(|&&p| !map.is_sea(p));
            shore.is_some_and(|&p| self.ours(p))
        })
    }

    /// 직접 받은 이동이 아닌 사단이 무엇을 하고 있었는지, 군단의 작전과 길의 끝에서 읽는다. 맡은 자리를 어림했으면 참이다: 그 조직은
    /// 자리를 다시 나눠야 한다.
    fn recognize(
        &self,
        map: &Map,
        pathfinder: &mut Pathfinder,
        d: &mut Division,
        unheard: bool,
    ) -> bool {
        let owner = army::followed(&self.armies, d);
        let owner = owner.map(|i| &self.armies[i]).filter(|a| a.active());
        if let Some(owner) = owner.filter(|_| !d.retreating) {
            d.onward = owner.bound_for();
        }
        if let Some(to) = owner.and_then(|owner| owner.destination) {
            if unheard {
                return false; // 마지막 명령을 잃었다. 서버의 길은 집결지와 상관이 없으므로 지금 있는 칸에서 새로 찾는다
            }
            if self.rallies(map, pathfinder, d, to) || d.retreating {
                return false;
            }
        } else if d.retreating {
            return false;
        } else if let Some(mission) = owner.and_then(|owner| owner.queue.first()) {
            let end = d.path.back().copied().unwrap_or(d.location);
            let assignment = if self.ours(end) {
                self.holds(mission, end).then_some(Assignment::Hold)
            } else {
                let target = mission.targets().binary_search(&end).is_ok();
                target.then_some(Assignment::Occupy)
            };
            if let Some(assignment) = assignment {
                (d.assignment, d.post) = (assignment, Some(end));
                return false;
            }
            // 이만큼 긴 길은 서버가 받는 길이([`MAX_PATH`])에 잘린 앞부분이다. 어느 자리로 가던 것인지는 알 수 없으므로, 멈춰 세우지 않고
            // 거기서 가장 가까운 자리까지 걷게 둔다.
            if d.path.len() >= MAX_PATH / 2
                && let Some(rest) = self.to_nearest_post(map, mission, end)
            {
                d.post = rest.last().copied();
                d.path.extend(rest);
                d.assignment = Assignment::Hold;
                return true;
            }
        }
        if d.entered_from.is_some() {
            d.assignment = Assignment::Withdraw;
        } else if d.corps.is_some() {
            d.stop(); // 군단이 거둔 길이다. 정지가 닿지 않았다
        } else if !d.path.is_empty() {
            // 해체한 군단의 사단은 걷던 길을 마저 걷는다.
            d.assignment = Assignment::Manual;
        }
        false
    }

    /// `from`에서 우리 땅으로만 걸어, 이 작전이 지키고 설 칸 가운데 걸음 수가 가장 적은 곳까지 가는 길. 없으면 `None`이다.
    fn to_nearest_post(
        &self,
        map: &Map,
        mission: &Mission,
        from: ProvinceId,
    ) -> Option<Vec<ProvinceId>> {
        let mut came: BTreeMap<ProvinceId, ProvinceId> = BTreeMap::new();
        let mut queue = VecDeque::from([from]);
        while let Some(here) = queue.pop_front() {
            if here != from && self.holds(mission, here) {
                let back = core::iter::successors(Some(here), |p| came.get(p).copied());
                let mut way: Vec<_> = back.take_while(|&p| p != from).collect();
                way.reverse();
                return Some(way);
            }
            for road in map.roads(here).iter().filter(|road| self.ours(road.to)) {
                if road.to != from && !came.contains_key(&road.to) {
                    came.insert(road.to, here);
                    queue.push_back(road.to);
                }
            }
        }
        None
    }

    /// 군단이 `to`에 모이는 중이다. 갈 길이 없으면 거짓이다.
    ///
    /// 길이 집결지까지 있으면 가는 중이고, 못 미치면 군단의 문턱까지 쉬는 중이다. 서버에는 적지 앞까지의 길만 주기 때문이다
    /// ([`Desk::route`]).
    fn rallies(
        &self,
        map: &Map,
        pathfinder: &mut Pathfinder,
        d: &mut Division,
        to: ProvinceId,
    ) -> bool {
        if d.retreating {
            (d.assignment, d.post) = (Assignment::Recovering, Some(to));
            return true;
        }
        let end = d.path.back().copied().unwrap_or(d.location);
        // 적지 앞이 아닌 데서 끝나는 길은 서버가 받는 길이([`MAX_PATH`])에 잘린 것이다. 그 뒤로 걸은 만큼은 더 짧다.
        let hostile = |p: ProvinceId| !self.ours(p) && !map.is_sea(p);
        let halts = |at| {
            let mut roads = map.roads(at).iter().filter(|r| r.passable());
            roads.any(|road| hostile(road.to))
        };
        let mut cut = d.path.len() >= MAX_PATH;
        if end != to {
            let ours = |p: ProvinceId| self.ours(p);
            let unit = map.unit_type(d.unit_type);
            let Some(mut rest) = pathfinder.find_direct(map, unit, ours, end, to) else {
                return false;
            };
            cut |= !d.path.is_empty() && rest.front().is_some_and(|&p| self.ours(p)) && !halts(end);
            if !cut && rest.front().is_some_and(|&p| self.ours(p)) {
                // 아군 칸에서 멈춘 까닭은 다음 칸이 적지라는 것이다. 다시 찾은 길이 아군 땅으로 돌아가면 그 길이 아니다.
                let beyond = map.roads(end).iter().filter(|r| r.passable());
                let beyond = beyond.map(|r| r.to).filter(|&p| !self.ours(p));
                let through = beyond.filter_map(|p| {
                    let mut way = match p == to {
                        true => Default::default(),
                        false => pathfinder.find_direct(map, unit, ours, p, to)?,
                    };
                    way.push_front(p);
                    Some(way)
                });
                if let Some(way) = through.min_by_key(|way| way.len()) {
                    rest = way;
                }
            }
            d.path.extend(rest);
        }
        let whole = end == to || cut;
        d.assignment = match whole {
            true => Assignment::Rally,
            false => Assignment::Recovering,
        };
        d.post = Some(to);
        true
    }

    /// 자리를 다 채우지 못해 틱마다 다시 볼 조직인가: 칠 칸이 남았거나, 닿지 않는 칸이 있다.
    fn open_ended(&self, map: &Map, index: usize) -> bool {
        let area = match self.armies[index].queue.first() {
            Some(Mission::Occupy(area)) => area.clone(),
            _ => self.wanted(map, index).unwrap_or_default(),
        };
        if area.iter().any(|&p| !self.ours(p)) {
            return true;
        }
        let mut reached = alloc::vec![false; self.control.len()];
        let mut queue: Vec<_> = self
            .troops(index)
            .map(|i| self.divisions[i].location)
            .collect();
        if queue.is_empty() {
            return false;
        }
        while let Some(here) = queue.pop() {
            if core::mem::replace(&mut reached[here.index()], true) {
                continue;
            }
            let roads = map.roads(here).iter().filter(|r| r.passable());
            queue.extend(roads.map(|r| r.to).filter(|&p| self.ours(p)));
        }
        area.iter().any(|p| !reached[p.index()])
    }
}
