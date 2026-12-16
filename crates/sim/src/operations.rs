//! 사단의 직접 명령, 군단의 명령, 야전군의 명령 순으로 배치를 정한다.
//!
//! 소속과 이번 틱의 임무는 구별한다. 야전군에 차출된 사단도 군단장의 효과와 성향을
//! 적용받는다. 명령 목록과 전황에 따른 목표 추적은 배치와 독립적으로 진행된다.

mod placement;

use alloc::vec::Vec;

use crate::path::Pathfinder;
use crate::{
    Army, ArmyId, Assignment, Division, Mission, ProvinceState, State, Wait, World, movement,
};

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
    /// 실제 명령을 내리는 조직별 가용 사단(상태의 칸 번호).
    members: Vec<Vec<usize>>,
    /// 직접 이동이나 후퇴 중인 사단도 군단장의 지휘 규모에 포함한다.
    strength: Vec<usize>,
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
            strength: Vec::new(),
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

/// 이번 틱에 쓸 군단장 보정과 가용 사단 목록을 다시 계산한다.
fn count_members(world: &World, state: &mut State, scratch: &mut OperationsScratch) {
    let armies = &state.armies;
    scratch.members.resize_with(armies.len(), Vec::new);
    for list in &mut scratch.members {
        list.clear();
    }
    scratch.strength.clear();
    scratch.strength.resize(armies.len(), 0);
    for (i, division) in state.divisions.iter_mut().enumerate() {
        let Some(corps) = division.army.and_then(ArmyId::index) else {
            continue;
        };
        if !division.is_alive() {
            continue;
        }
        scratch.strength[corps] += 1;
        if !available(division) {
            continue;
        }
        let command = Army::effective(armies, corps)
            .filter(|a| a.active() && (a.destination.is_some() || state.tick >= a.ready_tick));
        if let Some(owner) = command.and_then(|a| a.id.index()) {
            scratch.members[owner].push(i);
        } else if division.assignment != Assignment::Idle {
            // 중지된 군단은 야전군으로 복귀하지 않는다. 이전 자동 이동만 거둔다.
            stop(division);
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
            let count = i64::try_from(scratch.strength[index]).expect("사단 수는 작다");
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

/// 2.2a. 실행 중인 첫 임무나 즉시 이동할 집결지를 가용 사단에 배분한다.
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
    // 직접 이동을 마치거나 전투에서 이탈한 사단의 군단에 표시된 변경을 야전군도 반영한다.
    for i in 0..armies.len() {
        if armies[i].redeploy
            && let Some(parent) = armies[i].parent.and_then(ArmyId::index)
        {
            armies[parent].redeploy = true;
            if !armies[i].independent() {
                armies[i].redeploy = false;
            }
        }
    }
    for index in 0..armies.len() {
        let army = &armies[index];
        if army.dissolved
            || !army.active()
            || (army.destination.is_none() && *tick < army.ready_tick)
        {
            continue;
        }
        let members = &mut scratch.members[index];
        if members.is_empty() {
            armies[index].wait = Some(Wait::NoDivisions);
            armies[index].sectors.clear();
            continue;
        }
        // 통제권·편성·명령이 그대로면 전선과 확보한 지역을 지키던 사단은 계속 그 자리로
        // 간다. 출발 대기 중이거나 섬멸할 적의 배치가 달라질 수 있으면 다시 판단한다.
        if !army.redeploy
            && army.wait.is_none()
            && matches!(
                army.queue.first(),
                Some(Mission::Front(_) | Mission::Occupy(_))
            )
            && members
                .iter()
                .all(|&i| divisions[i].assignment == Assignment::Hold)
        {
            continue;
        }
        members.sort_unstable_by_key(|&i| (divisions[i].army, divisions[i].id));
        let mut deployment = placement::Deployment {
            world,
            provinces,
            armies,
            effects: &scratch.effects,
            pathfinder,
            pairs: &mut scratch.pairs,
        };
        let (wait, sectors) = deployment.assign(army, members, divisions);
        let army = &mut armies[index];
        army.wait = wait;
        army.sectors = sectors;
        army.redeploy = false;
    }
}

/// 전술적 후퇴와 사단 직접 명령은 자동 배치보다 우선한다.
fn available(division: &Division) -> bool {
    !division.retreating && division.assignment != Assignment::Manual
}

/// 조직에서 받은 자리를 지운다. 경로는 그대로라 후퇴 중인 사단에도 쓴다.
pub(crate) fn forget(division: &mut Division) {
    division.post = None;
    division.assignment = Assignment::Idle;
}

/// 이동이나 전투의 중단으로 경로와 함께 그 근거도 사라진다.
///
/// 적 칸에 들어가 있는 사단은 서 있을 수 없으므로 스스로 물러난다. 이미 걸어 나오고 있으면
/// (적 칸에서는 아군 칸으로만 나설 수 있다) 어느 명령으로 나섰든 그 걸음을 잇고, 아니면
/// 이동 단계가 길을 정한다.
pub(crate) fn stop(division: &mut Division) {
    forget(division);
    if division.entry.is_none() {
        crate::engine::apply_move(division, Default::default());
        return;
    }
    division.assignment = Assignment::Withdraw;
    division.path.truncate(usize::from(division.progress > 0));
}

/// 계획 보너스를 쓰는 중인가(rules.md §9.6). 소모의 조건은 이 함수 하나에 둔다.
///
/// 우클릭이든 작전이든 적을 공격하거나 아군 땅이 아닌 칸으로 나아가면 쓴다. 점령·섬멸을
/// 맡은 사단은 아군 땅을 지나 목표로 가는 동안과 공격받는 동안에도 쓴다. 적지 앞에서
/// 조직력이 차거나 길이 열리기를 기다리는 것은 이동도 공격도 아니다.
fn spends_planning(provinces: &[ProvinceState], d: &Division) -> bool {
    if d.retreating {
        return false;
    }
    let advancing = d.next_province().is_some_and(|next| {
        if provinces[next.index()].controller == Some(d.faction) {
            d.assignment == Assignment::Occupy
        } else {
            // 적지 앞에서 기다리는 사단은 진행도가 0이다.
            d.progress > 0
        }
    });
    d.entry.is_some() || advancing || (d.assignment == Assignment::Occupy && d.role.is_some())
}

/// 2.6a. 점령 계획이 있는 조직의 방어 위치에서 대기하면 계획 보너스가 쌓인다.
/// 공격에 나선 사단은 어느 명령으로 나섰든 보너스를 같은 빠르기로 소모한다.
pub(crate) fn planning(world: &World, state: &mut State, scratch: &OperationsScratch) {
    let rules = &world.rules.operations;
    for division in &mut state.divisions {
        // 군단에 들지 않은 사단은 쌓지 못하지만, 군단에서 쌓아 온 것은 똑같이 쓴다.
        let army = division.army.and_then(ArmyId::index);
        if !division.is_alive() {
            continue;
        }
        let effects = scratch.effects_of(division);
        let mut planning = i64::from(division.planning);
        let waiting = division.assignment == Assignment::Hold
            && army
                .and_then(|index| Army::effective(&state.armies, index))
                .is_some_and(|army| {
                    army.queue
                        .iter()
                        .any(|mission| matches!(mission, Mission::Occupy(_)))
                })
            && division.post == Some(division.location)
            && division.path.is_empty()
            && !division.retreating
            && division.role.is_none();
        if waiting {
            planning += rules.planning_gain * (1000 + effects.planning_gain_bonus) / 1000;
        } else if spends_planning(&state.provinces, division) {
            planning -= rules.planning_decay;
        }
        let cap = ((rules.planning_max + effects.planning_max_bonus) * 24).max(0);
        division.planning = i32::try_from(planning.clamp(0, cap))
            .expect("계획 보너스는 상한 안이라 i32에 들어간다");
    }
}

/// 전투 후 가용 병력과 집결 대기를 반영한다. 전멸해도 편성과 명령은 유지한다.
pub(crate) fn mark_losses(world: &World, state: &mut State) {
    let State {
        provinces,
        divisions,
        armies,
        ..
    } = state;
    // 공격이 끊긴 틱에는 경로가 없고, 다음 틱의 배치가 다시 길을 준다.
    let waiting = |d: &Division| {
        movement::is_held_back(world, provinces, d)
            || (d.assignment == Assignment::Recovering
                && d.path.is_empty()
                && d.post != Some(d.location))
    };
    if armies.is_empty() || divisions.iter().all(|d| d.is_alive() && !waiting(d)) {
        return;
    }
    #[derive(Clone, Default)]
    struct Status {
        lost: bool,
        available: bool,
        moving: bool,
        waiting: bool,
    }
    let mut status = alloc::vec![Status::default(); armies.len()];
    for division in divisions {
        let Some(index) = division.army.and_then(ArmyId::index) else {
            continue;
        };
        let Some(owner) = Army::effective(armies, index).and_then(|a| a.id.index()) else {
            continue;
        };
        if !division.is_alive() {
            status[owner].lost = true;
            armies[owner].redeploy = true;
        } else if available(division) {
            let group = &mut status[owner];
            group.available = true;
            let waits = waiting(division);
            // 적 칸에서 싸우는 사단은 경로가 없어도 하던 일을 하고 있다.
            group.moving |= !waits && (!division.path.is_empty() || division.entry.is_some());
            group.waiting |= waits;
        }
    }
    for (army, group) in armies.iter_mut().zip(status) {
        // 다른 조직의 손실·회복 때문에 이 조직의 대기 사유나 분담이 바뀌면 안 된다.
        if group.lost && !group.available && army.active() {
            army.wait = Some(Wait::NoDivisions);
            army.sectors.clear();
        } else if group.waiting && (army.destination.is_some() || !group.moving) {
            army.wait = Some(if group.moving {
                Wait::Partial
            } else {
                Wait::Recovering
            });
        }
    }
}
