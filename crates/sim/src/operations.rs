//! 군단의 작전 실행. 명령 등록과 검증은 `orders`, 전선 이동은 `front`가 맡는다.
//!
//! 2.2a에서 맨 앞 명령과 전선 유지 임무로 사단을 배치한다. 2.3a에서는 실제로 바뀐
//! 통제권과 위치로 완료를 판정하고, 이어질 전투 전에 더는 허용되지 않는 경로를 거둔다.
//! 예상 전황은 어느 단계에서도 쓰지 않는다.

mod placement;

use crate::area;
use crate::front::Capture;
use crate::id::{ArmyId, FactionId, ProvinceId};
use crate::path::Pathfinder;
use crate::state::{
    Army, Assignment, Division, Front, FrontKind, ProvinceState, State, Task, Wait,
};
use crate::world::World;
use alloc::vec::Vec;

/// 지휘관이 군의 사단에 주는 다섯 수치(§5.7). 군의 사단이 `army_size`보다 많으면 비율만큼
/// 줄인 값이다. 지휘관이 없는 군과 군에 들지 않은 사단은 모두 0이다.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Effects {
    /// 공격 전선에 선 사단의 공격력(‰).
    pub attack_bonus: i64,
    /// 방어 측으로 받는 피해의 감소(‰).
    pub defense_bonus: i64,
    /// 계획 보너스의 상한에 더하는 값(‰).
    pub planning_max_bonus: i64,
    /// 계획 보너스가 쌓이는 속도에 더하는 비율(‰).
    pub planning_gain_bonus: i64,
    /// 실행 방식의 문턱을 옮기는 값(‰).
    pub mode_shift: i64,
}

/// 작전 단계의 임시 버퍼와, 틱마다 다시 세는 파생 값. 엔진이 들고 다시 쓴다.
pub(crate) struct OperationsScratch {
    /// 군마다 그 군의 살아 있는 사단(칸 번호, 사단 번호 순).
    members: Vec<Vec<usize>>,
    /// 군마다 지휘관의 효과. [`deploy`]가 그 틱의 처음에 센다.
    pub effects: Vec<Effects>,
    /// 자리를 나눌 때의 (비용, 사단 번호, 후보의 순번, 칸 번호).
    pairs: placement::Pairs,
}

impl OperationsScratch {
    /// 빈 버퍼.
    pub(crate) fn new() -> Self {
        Self {
            members: Vec::new(),
            effects: Vec::new(),
            pairs: placement::Pairs::default(),
        }
    }

    /// 사단 하나가 받는 지휘관의 효과. 군에 들지 않았으면 모두 0이다.
    pub(crate) fn effects_of(&self, division: &Division) -> Effects {
        division
            .army
            .and_then(ArmyId::index)
            .and_then(|index| self.effects.get(index))
            .copied()
            .unwrap_or_default()
    }
}

/// 군마다 살아 있는 사단을 모으고, 지휘관의 효과를 센다(§5.7). 사단 수는 이 틱의 처음
/// (명령을 적용한 뒤)에 센다.
fn count_members(world: &World, state: &State, scratch: &mut OperationsScratch) {
    let armies = state.armies.len();
    scratch.members.resize_with(armies, Vec::new);
    for list in &mut scratch.members {
        list.clear();
    }
    for (i, division) in state.divisions.iter().enumerate() {
        if let Some(index) = division.army.and_then(ArmyId::index)
            && division.is_alive()
        {
            scratch.members[index].push(i);
        }
    }
    let size = world.rules.operations.army_size;
    scratch.effects.clear();
    scratch
        .effects
        .extend(state.armies.iter().enumerate().map(|(index, army)| {
            let Some(id) = army.commander else {
                return Effects::default();
            };
            let commander = world.commander(id);
            let count = i64::try_from(scratch.members[index].len()).expect("사단 수는 작다");
            // 군이 크면 다섯 수치에 army_size / 사단 수를 곱한다.
            let scale = |value: i64| {
                if count > size {
                    value * size / count
                } else {
                    value
                }
            };
            Effects {
                attack_bonus: scale(commander.attack_bonus),
                defense_bonus: scale(commander.defense_bonus),
                planning_max_bonus: scale(commander.planning_max_bonus),
                planning_gain_bonus: scale(commander.planning_gain_bonus),
                mode_shift: scale(commander.mode_shift),
            }
        }));
}

/// 집결지를 거쳐 다른 곳으로 이동하는 사단은 아직 도착한 것이 아니다.
fn arrived(division: &Division, destination: ProvinceId) -> bool {
    division.location == destination && !division.retreating && division.path.is_empty()
}

/// 이미 이룬 목표와 전선 등록만 맨 앞에서부터 처리한다. 실제 전황에서 더는 유효하지 않은
/// 예약 전선은 기존 전선을 덮어쓰지 않는다. 점령은 실행을 누르기 전에는 완료도 하지 않는다.
fn advance(
    army: &mut Army,
    provinces: &[ProvinceState],
    divisions: &[Division],
    members: &[usize],
) {
    let faction = army.faction;
    let ours = |p: &ProvinceId| provinces[p.index()].controller == Some(faction);
    while let Some(task) = army.queue.first() {
        match task {
            Task::Front { kind, provinces } if provinces.iter().all(ours) => {
                army.front = Some(Front::new(*kind, provinces));
            }
            Task::Occupy(targets) if army.running && targets.iter().all(ours) => {}
            Task::Rally(p) if ours(p) && members.iter().all(|&i| arrived(&divisions[i], *p)) => {}
            _ => break,
        }
        army.finish_task();
    }
}

/// 2.2a. 군마다 사단과 지휘관 보정을 다시 센다. 통제권·명령·소속 사단에 변화가 있거나
/// 출발을 기다리던 사단이 준비됐을 때만 배치 비용을 다시 계산한다.
pub(crate) fn deploy(
    world: &World,
    state: &mut State,
    scratch: &mut OperationsScratch,
    pathfinder: &mut Pathfinder,
) {
    if state.armies.is_empty() {
        scratch.effects.clear();
        return;
    }
    count_members(world, state, scratch);
    let State {
        tick,
        provinces,
        divisions,
        armies,
        ..
    } = state;
    let mut control = None;
    for (index, army) in armies.iter_mut().enumerate() {
        if *tick < army.ready_tick || (army.front.is_none() && army.queue.is_empty()) {
            continue;
        }
        let members = &scratch.members[index];
        if members.is_empty() {
            army.wait = Some(Wait::NoDivisions);
            continue;
        }
        let effects = scratch.effects[index];
        if !army.redeploy && army.wait != Some(Wait::NoDivisions) {
            // 대기 사유는 목록의 첫 명령을 가리킨다. 그 뒤에서 전선을 수복할 사단이
            // 준비되는 경우도 첫 명령의 대기 사유와 별개로 확인한다.
            let ours = |p: ProvinceId| provinces[p.index()].controller == Some(army.faction);
            let blocked = matches!(army.wait, Some(Wait::Start | Wait::FrontLost))
                || matches!(army.queue.first(), Some(Task::Rally(p)) if !ours(*p));
            let waiting_for_recovery = blocked
                && lost_fixed(army, ours).is_some()
                && !members
                    .iter()
                    .any(|&i| divisions[i].assignment == Assignment::Recover);
            let ready = |&i: &usize| {
                let d = &divisions[i];
                available(d)
                    && placement::ready(world, army, effects, d)
                    && (d.assignment != Assignment::Hold || d.path.is_empty())
            };
            if !(waiting_for_recovery || army.wait == Some(Wait::Recovering))
                || !members.iter().any(ready)
            {
                continue;
            }
        }
        advance(army, provinces, divisions, members);
        let control = control
            .get_or_insert_with(|| provinces.iter().map(|p| p.controller).collect::<Vec<_>>());
        army.redeploy = false;
        let deployment = placement::Deployment {
            world,
            control,
            members,
            effects,
            pathfinder,
            pairs: &mut scratch.pairs,
        };
        deployment.assign(army, divisions);
    }
}

/// 전술적인 후퇴와 직접 내린 이동은 마칠 때까지 작전 배치보다 우선한다.
fn available(division: &Division) -> bool {
    !division.retreating && division.assignment != Assignment::Manual
}

/// 이동이나 전투의 중단으로 경로와 함께 그 근거도 사라진다.
pub(crate) fn stop(division: &mut Division) {
    division.post = None;
    division.assignment = Assignment::Idle;
    crate::engine::apply_move(division, Default::default());
}

/// 다른 군이 이미 수복한 곳을 향해 더 나아가지 않는다.
fn lost_fixed(army: &Army, ours: impl Fn(ProvinceId) -> bool) -> Option<&Front> {
    army.front
        .as_ref()
        .filter(|front| front.kind == FrontKind::Fixed && front.original.iter().any(|&p| !ours(p)))
}

/// 점령 명령에서 실제로 공격할 수 있는 칸만 뽑는다. 후속 명령은 보지 않는다.
fn candidates(
    world: &World,
    control: &[Option<FactionId>],
    army: &Army,
) -> (Vec<ProvinceId>, bool) {
    match army.queue.first() {
        Some(Task::Occupy(targets)) if army.running => {
            area::attack_candidates(world, control, army, targets)
        }
        _ => (Vec::new(), false),
    }
}

/// 같은 틱에 먼저 움직인 사단이 통제권을 바꾼 경우에만 공격 가능 구역을 다시 구한다.
/// 같은 전황을 보는 같은 군의 사단들은 한 번 구한 결과를 함께 쓴다.
#[derive(Default)]
pub(crate) struct RouteCheck {
    checked: Vec<Option<(usize, Vec<ProvinceId>)>>,
}

impl RouteCheck {
    /// 자동 이동의 도중에는 아군 땅만 지나며, 마지막 한 칸에 한해서만 공격이 가능하다.
    /// 수복하던 목표가 바뀌면 기존 경로를 거두고 다음 배치 때 다시 고른다.
    pub(crate) fn allows(
        &mut self,
        world: &World,
        provinces: &[ProvinceState],
        army: &Army,
        division: &Division,
        captures: &[Capture],
    ) -> bool {
        let ours = |p: ProvinceId| provinces[p.index()].controller == Some(army.faction);
        let Some(post) = division.post else {
            return false;
        };
        // 이동 중 한 구간만 확인하면 된다. 점령이 있었다면 이후 경로가 끊겼는지도 본다.
        if division.path.back().is_some_and(|&p| p != post)
            || (division.path.len() > 1 && !ours(division.path[0]))
            || (!captures.is_empty() && !division.path.iter().rev().skip(1).all(|&p| ours(p)))
        {
            return false;
        }
        match division.assignment {
            Assignment::Hold => {
                ours(post)
                    && army
                        .front
                        .as_ref()
                        .is_some_and(|front| front.current.binary_search(&post).is_ok())
            }
            Assignment::Rally => ours(post) && army.queue.first() == Some(&Task::Rally(post)),
            Assignment::Recover => {
                !ours(post)
                    && lost_fixed(army, ours).is_some_and(|front| {
                        // 같은 틱에 앞선 사단이 길을 열었다면 불필요해진 중간 적지로
                        // 진입하지 않는다. 현재 위치와 실제 통제권으로만 다시 판정한다.
                        !captures
                            .iter()
                            .any(|c| c.previous == Some(army.faction) || ours(c.province))
                            || placement::recovery_step(
                                world,
                                front,
                                core::iter::once(division.location),
                                ours,
                            ) == Some(post)
                    })
            }
            Assignment::Occupy => {
                let Some(Task::Occupy(targets)) = army.queue.first() else {
                    return false;
                };
                if !army.running || ours(post) || targets.binary_search(&post).is_err() {
                    return false;
                }
                if !captures.iter().any(|c| c.previous == Some(army.faction)) {
                    return true;
                }
                let index = army.id.index().expect("등록된 군의 번호다");
                if self.checked.len() <= index {
                    self.checked.resize_with(index + 1, || None);
                }
                let slot = &mut self.checked[index];
                if slot.as_ref().is_none_or(|(n, _)| *n != captures.len()) {
                    let control: Vec<_> = provinces.iter().map(|p| p.controller).collect();
                    *slot = Some((captures.len(), candidates(world, &control, army).0));
                }
                slot.as_ref()
                    .is_some_and(|(_, line)| line.binary_search(&post).is_ok())
            }
            Assignment::Idle | Assignment::Manual => false,
        }
    }
}

/// 2.3a. 같은 틱에 늦게 이동한 적이 아군 경로를 끊어도 그 칸을 자동으로 공격하지 않게
/// 전투 전에 다시 검사한다. 완료한 명령의 경로와 자리는 바로 거두고 다음 틱에 배치한다.
pub(crate) fn end_stages(world: &World, state: &mut State, captures: &[Capture]) {
    let State {
        tick,
        provinces,
        divisions,
        armies,
        ..
    } = state;
    if armies.is_empty()
        || (captures.is_empty()
            && !armies
                .iter()
                .any(|a| matches!(a.queue.first(), Some(Task::Rally(_)))))
    {
        return;
    }
    // 군단마다 전체 사단을 다시 훑지 않는다. 후퇴 중인 사단도 생존자 수에는 든다.
    let mut present = alloc::vec![false; armies.len()];
    let mut completed = alloc::vec![true; armies.len()];
    for division in divisions.iter().filter(|d| d.is_alive()) {
        if let Some(index) = division.army.and_then(ArmyId::index) {
            present[index] = true;
            if let Some(Task::Rally(p)) = armies[index].queue.first() {
                completed[index] &= arrived(division, *p);
            }
        }
    }
    for (index, army) in armies.iter_mut().enumerate() {
        let ours = |p: &ProvinceId| provinces[p.index()].controller == Some(army.faction);
        completed[index] = completed[index]
            && present[index]
            && *tick >= army.ready_tick
            && match army.queue.first() {
                Some(Task::Occupy(targets)) if army.running && !captures.is_empty() => {
                    targets.iter().all(ours)
                }
                Some(Task::Rally(p)) => ours(p),
                _ => false,
            };
        if completed[index] {
            army.finish_task();
            if !army.running && matches!(army.queue.first(), Some(Task::Occupy(_))) {
                army.wait = Some(Wait::Start);
            }
        }
    }
    let mut check = RouteCheck::default();
    for division in divisions.iter_mut() {
        let Some(index) = division.army.and_then(ArmyId::index) else {
            continue;
        };
        if !available(division) || division.assignment == Assignment::Idle {
            continue;
        }
        let army = &mut armies[index];
        if completed[index]
            || (!captures.is_empty() && !check.allows(world, provinces, army, division, captures))
        {
            stop(division);
            army.redeploy = true;
        }
    }
}

/// 2.6a. 점령 계획이 있고 전선을 지키며 기다리면 계획 보너스가 쌓인다.
/// 점령·수복을 위해 이동하거나 싸우는 사단은 보너스를 소모한다.
pub(crate) fn planning(world: &World, state: &mut State, scratch: &OperationsScratch) {
    let rules = &world.rules.operations;
    for division in &mut state.divisions {
        let Some(index) = division.army.and_then(ArmyId::index) else {
            continue;
        };
        if !division.is_alive() {
            continue;
        }
        let army = &state.armies[index];
        let effects = scratch.effects_of(division);
        let in_battle = division.attack_role.is_some() || division.defense_role.is_some();
        let mut planning = i64::from(division.planning);
        let waiting = division.assignment == Assignment::Hold
            && army
                .queue
                .iter()
                .any(|task| matches!(task, Task::Occupy(_)))
            && division.post == Some(division.location)
            && division.path.is_empty()
            && !division.retreating
            && !in_battle;
        if waiting {
            planning += rules.planning_gain * (1000 + effects.planning_gain_bonus) / 1000;
        } else if matches!(
            division.assignment,
            Assignment::Occupy | Assignment::Recover
        ) && (!division.path.is_empty() || in_battle)
        {
            planning -= rules.planning_decay;
        }
        let cap = ((rules.planning_max + effects.planning_max_bonus) * 24).max(0);
        division.planning = i32::try_from(planning.clamp(0, cap))
            .expect("계획 보너스는 상한 안이라 i32에 들어간다");
    }
}

/// 사단을 잃은 군은 다음 틱에 남은 사단에게 다시 자리를 나눠 준다.
pub(crate) fn mark_losses(state: &mut State) {
    let State {
        divisions, armies, ..
    } = state;
    if armies.is_empty() || divisions.iter().all(Division::is_alive) {
        return;
    }
    let mut survivors = alloc::vec![false; armies.len()];
    for division in divisions.iter() {
        if let Some(index) = division.army.and_then(ArmyId::index) {
            survivors[index] |= division.is_alive();
            armies[index].redeploy |= !division.is_alive();
        }
    }
    for (army, alive) in armies.iter_mut().zip(survivors) {
        if !alive && (army.front.is_some() || !army.queue.is_empty()) {
            army.wait = Some(Wait::NoDivisions);
        }
    }
}
