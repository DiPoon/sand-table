//! 작전 계층(operations-plan.md §5): 군에 내린 명령을 적용하고, 사단에 자리를 나눠 주고,
//! 자리로 가는 경로를 주고, 단계가 끝났는지 보고, 계획 보너스를 쌓는다. 단계의 구역은
//! [`crate::area`]가 정한다(attack-lines-plan.md).
//!
//! 틱 안에서의 자리(tick.md §2):
//! - 2.2 명령 적용: [`check`]가 검증하고 [`apply`]가 적용한다.
//! - 2.2a 작전: [`deploy`]. 군 번호 순으로, 지연이 끝난 군만 자리를 다시 나누고 경로를 준다.
//! - 2.3a 전선: `front::follow`가 전선을 따라가게 한 다음 [`end_stages`].
//! - 2.6a 계획 보너스: [`planning`].
//!
//! 군이 하나도 없는 판에서는 이 모듈이 아무것도 바꾸지 않는다. 그래서 작전을 쓰지 않는
//! 판은 이 단계 전과 같이 흘러간다(§7의 "작전이 없으면 판이 그대로다").
//!
//! 사단은 `state.divisions`의 칸 번호(`usize`)로 가리킨다(combat.rs의 맨 위 주석과 같은 까닭).

use alloc::collections::VecDeque;
use alloc::vec::Vec;

use crate::area;
use crate::command::{Order, RejectReason};
use crate::front::{self, Capture};
use crate::id::{ArmyId, FactionId, ProvinceId};
use crate::path::Pathfinder;
use crate::state::{
    Army, Division, Execution, Notice, ProvinceState, Stage, StageKind, State, Stop, Wait,
};
use crate::world::World;

/// 한 줄에 담을 수 있는 프로빈스의 수(§5.12).
pub const MAX_LINE: usize = 256;
/// 군 하나가 걸어 둘 수 있는 단계(공세선과 지역 점령)의 수(§5.12).
pub const MAX_OFFENSIVE_LINES: usize = 8;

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
    pairs: Vec<(i64, u32, usize, usize)>,
}

impl OperationsScratch {
    /// 빈 버퍼.
    pub(crate) fn new() -> Self {
        Self {
            members: Vec::new(),
            effects: Vec::new(),
            pairs: Vec::new(),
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

// ---- 2.2 검증과 적용 ----

/// 군에 내린 명령을 검증한다(operations-plan.md §5.12, attack-lines-plan.md §5.3). 사단에
/// 내리는 명령(`Order::Move`)은 받지 않는다.
///
/// 검사의 순서: 군, 길이(`MALFORMED`), 없는 프로빈스, 들어갈 수 없거나 겹치거나 끊긴 줄
/// (`INVALID_LINE`), 없는 지휘관, 그리고 단계마다 끝과 갇힘(`OPEN_LINE`, `NOT_TRAPPED`).
/// 통제자를 보는 것은 마지막의 끝과 갇힘뿐이다. 전선처럼 통제자에 따라 달라지는 나머지는
/// 적용한 뒤에 걸러진다.
pub(crate) fn check(
    world: &World,
    state: &State,
    faction: FactionId,
    order: &Order,
) -> Result<(), RejectReason> {
    let army = order.army().expect("군에 내린 명령이다");
    // "없음"과 "남의 것"을 구분하지 않는다. 구분하면 보이지 않는 적 군의 있고 없음이 샌다.
    state
        .army(army)
        .filter(|a| a.faction == faction)
        .ok_or(RejectReason::NotYourArmy)?;
    let lines: Vec<&Vec<ProvinceId>> = match order {
        Order::Move { .. } => unreachable!("사단에 내리는 명령은 엔진이 따로 본다"),
        Order::SetFrontLine { provinces, .. } | Order::SetFallbackLine { provinces, .. } => {
            Vec::from([provinces])
        }
        Order::SetOffensiveLines { lines, .. } => {
            let malformed = lines.len() > MAX_OFFENSIVE_LINES
                || lines.iter().any(|stage| match stage.kind {
                    StageKind::Line => stage.provinces.is_empty(),
                    StageKind::Pocket | StageKind::Mainland => stage.provinces.len() != 1,
                });
            if malformed {
                return Err(RejectReason::Malformed);
            }
            lines.iter().map(|stage| &stage.provinces).collect()
        }
        Order::SetExecution { .. } | Order::CancelOrders { .. } => Vec::new(),
        Order::SetCommander { commander, .. } => {
            if commander.is_some_and(|c| c.index() >= world.commanders.len()) {
                return Err(RejectReason::UnknownCommander);
            }
            Vec::new()
        }
    };
    if lines.iter().any(|line| line.len() > MAX_LINE) {
        return Err(RejectReason::Malformed);
    }
    let count = world.provinces.len();
    if lines.iter().copied().flatten().any(|p| p.index() >= count) {
        return Err(RejectReason::UnknownProvince);
    }
    if lines.iter().copied().flatten().any(|&p| !world.passable(p)) {
        return Err(RejectReason::InvalidLine);
    }
    match order {
        // 전선과 물러날 선에는 같은 칸이 두 번 들 수 없다.
        Order::SetFrontLine { provinces, .. } | Order::SetFallbackLine { provinces, .. } => {
            let mut sorted = provinces.clone();
            sorted.sort_unstable();
            if sorted.windows(2).any(|pair| pair[0] == pair[1]) {
                return Err(RejectReason::InvalidLine);
            }
        }
        // 공세선은 같은 칸을 다시 지나도 되지만, 이웃한 두 칸이 지도에서도 이웃해야 한다
        // (칸 하나를 건너뛴 틈으로 구역이 샌다, §5.3).
        Order::SetOffensiveLines { lines: stages, .. } => {
            let broken = stages
                .iter()
                .filter(|stage| stage.kind == StageKind::Line)
                .any(|stage| {
                    stage
                        .provinces
                        .windows(2)
                        .any(|pair| world.edge(pair[0], pair[1]).is_none())
                });
            if broken {
                return Err(RejectReason::InvalidLine);
            }
            let index = army.index().expect("위에서 찾은 군이다");
            check_stages(world, state, faction, index, stages)?;
        }
        _ => {}
    }
    Ok(())
}

/// 단계마다 끝과 갇힘을 본다(attack-lines-plan.md §5.3). 그 군이 지금 가진 단계와 종류와
/// 줄이 같은 단계는 다시 보지 않는다: 앞서 받은 명령이 그 뒤에 전황이 바뀌어도, 그것을 실은
/// 채 다음 단계를 더하는 명령이 거부되지 않게 한다.
///
/// `k`번째 단계는 예상 모습 `P(A, k)`([`area::projection`])에서 본다. 그래서 앞 단계나 다른
/// 군의 공세선이 차지할 땅에 끝을 댈 수 있고, 그 공세가 끝나면 갇힐 땅을 지목할 수 있다.
fn check_stages(
    world: &World,
    state: &State,
    faction: FactionId,
    army: usize,
    stages: &[Stage],
) -> Result<(), RejectReason> {
    let held = &state.armies[army].stages;
    let stages = &as_held(held, stages);
    for (k, stage) in stages.iter().enumerate() {
        if held.contains(stage) {
            continue;
        }
        let control = area::projection(world, state, faction, army, stages, k);
        match stage.kind {
            StageKind::Line => {
                area::check_line(world, &control, faction, &stage.provinces)
                    .map_err(|_| RejectReason::OpenLine)?;
            }
            StageKind::Pocket | StageKind::Mainland => {
                // 이미 우리 땅이면 받는다: 끝난 지역 점령이 다시 실려 와도 거부하지 않는다. 본토로
                // 지목한 땅이 그사이 갇힌 땅이 되었어도 받는다: 그 땅을 그대로 차지하면 된다.
                match area::pocket(world, &control, faction, stage.provinces[0]) {
                    area::Pocket::OutOfReach => return Err(RejectReason::OutOfReach),
                    // 끊길 땅으로 지목했는데 본토다. 본토로 진격하는 명령으로 바꿔 받지 않는다.
                    area::Pocket::Mainland(_) if stage.kind == StageKind::Pocket => {
                        return Err(RejectReason::NotTrapped);
                    }
                    _ => {}
                }
            }
        }
    }
    Ok(())
}

/// 명령에 실린 단계를, 군이 가진 단계의 지금 종류로 읽는다: 본토의 지목으로 바뀐 단계
/// ([`rename_pockets`])를 클라이언트가 아직 끊길 땅의 지목으로 알고 실어 보냈으면 가진 단계다.
/// 같은 칸의 본토의 지목도 함께 실려 있으면 클라이언트가 새 종류를 아는 것이므로, 끊길 땅의 지목은
/// 새 지목이라 그대로 둔다.
fn as_held(held: &[Stage], stages: &[Stage]) -> Vec<Stage> {
    stages
        .iter()
        .map(|stage| {
            if stage.kind == StageKind::Pocket && !held.contains(stage) {
                let renamed = Stage::mainland(stage.provinces[0]);
                if held.contains(&renamed) && !stages.contains(&renamed) {
                    return renamed;
                }
            }
            stage.clone()
        })
        .collect()
}

/// 검증을 통과한 군의 명령을 적용한다.
///
/// 선, 실행, 실행 방식을 **실제로 바꾼** 명령은 명령 전달 지연을 건다(§5.8). 틱 1에 적용된
/// 명령(시작하기 전에 그은 선)과 지휘관을 바꾸는 명령에는 지연이 없다. 선이나 실행이
/// 바뀌면 자리를 다시 나눠야 한다는 표시를 세운다(§5.3).
pub(crate) fn apply(world: &World, state: &mut State, order: &Order) {
    let tick = state.tick;
    let index = order
        .army()
        .and_then(ArmyId::index)
        .expect("검증을 통과한 명령의 군은 있다");
    let State {
        provinces,
        divisions,
        armies,
        ..
    } = state;

    // 바뀐 것: (선이나 실행, 실행 방식)
    let (lines_or_execution, mode) = match order {
        Order::Move { .. } => unreachable!("사단에 내리는 명령은 엔진이 따로 적용한다"),
        Order::SetFrontLine {
            provinces: line, ..
        } => {
            let army = &mut armies[index];
            let mut front = line.clone();
            front.sort_unstable();
            front.retain(|&p| front::is_contact(world, provinces, army.faction, p));
            let changed = front != army.front;
            army.front = front;
            (changed, false)
        }
        Order::SetOffensiveLines { lines, .. } => {
            let army = &mut armies[index];
            let lines = as_held(&army.stages, lines);
            let changed = lines != army.stages;
            clear_stop_notice(army);
            // 맨 앞 단계의 내용(종류와 줄)이 바뀌었을 때만 구역을 다시 정한다. 뒤에 단계를 붙이거나
            // 뒤의 단계를 바꾸는 것으로는 구역이 그대로다(attack-lines-plan.md §5.2).
            if lines.first() != army.stages.first() {
                army.area = None;
                army.notice = None;
            }
            army.stages = lines;
            (changed, false)
        }
        Order::SetFallbackLine {
            provinces: line, ..
        } => {
            let army = &mut armies[index];
            let changed = *line != army.fallback;
            army.fallback.clone_from(line);
            (changed, false)
        }
        Order::SetExecution {
            executing, mode, ..
        } => {
            let army = &mut armies[index];
            let changed = (*executing != army.executing, *mode != army.mode);
            army.executing = *executing;
            army.mode = *mode;
            clear_stop_notice(army);
            if *executing != Execution::Offensive {
                army.area = None;
                army.notice = None;
            }
            changed
        }
        Order::SetCommander { commander, .. } => {
            // 같은 진영의 다른 군에 앉아 있던 지휘관이면 그 군에서 빠진다.
            let faction = armies[index].faction;
            if commander.is_some() {
                for other in armies.iter_mut() {
                    if other.faction == faction && other.commander == *commander {
                        other.commander = None;
                    }
                }
            }
            armies[index].commander = *commander;
            (false, false)
        }
        Order::CancelOrders { army: id } => {
            let army = &mut armies[index];
            clear_stop_notice(army);
            let lines_empty =
                army.front.is_empty() && army.stages.is_empty() && army.fallback.is_empty();
            let moving = divisions
                .iter()
                .any(|d| d.army == Some(*id) && !d.path.is_empty());
            // 바꿀 것이 없으면 아무것도 하지 않는다. 멈춤이 이미 걸려 있고 선이 비었을 때도
            // 그렇다: 다시 누를 때마다 지연을 새로 걸면 멈춤이 미뤄진다(§5.8).
            let idle = lines_empty && army.executing == Execution::Hold && !moving;
            if idle || (army.halt && lines_empty) {
                (false, false)
            } else {
                army.front.clear();
                army.stages.clear();
                army.fallback.clear();
                army.area = None;
                army.notice = None;
                army.executing = Execution::Hold;
                army.halt = true;
                (true, false)
            }
        }
    };
    let army = &mut armies[index];
    if lines_or_execution {
        army.redeploy = true;
    }
    if (lines_or_execution || mode) && tick != 1 {
        army.ready_tick = tick + world.rules.operations.order_delay;
    }
}

/// 계획이 틀어져 멈췄다는 알림은 플레이어가 그 군에 단계, 실행, 전부 취소를 내리면 지운다.
/// 기다리는 중이라는 알림(갇히기를 기다림)은 그대로 둔다: 지금도 기다리는 중이다.
fn clear_stop_notice(army: &mut Army) {
    if matches!(army.notice, Some(Notice::Stopped(_))) {
        army.notice = None;
    }
}

// ---- 2.2a 작전 ----

/// 단계 2.2a: 군마다(번호 순) 지연이 끝났으면 표시를 보고 자리를 다시 나누고, 사단에 경로를
/// 준다. 그 전에 군마다 살아 있는 사단과 지휘관의 효과를 센다.
pub(crate) fn deploy(
    world: &World,
    state: &mut State,
    scratch: &mut OperationsScratch,
    pathfinder: &mut Pathfinder,
) {
    if state.armies.is_empty() {
        // 군이 없는 판: 사단을 훑지 않는다. 효과의 표도 비운다(전투가 읽는다).
        scratch.effects.clear();
        return;
    }
    count_members(world, state, scratch);
    let tick = state.tick;
    // 맨 앞 단계를 시작할 군: 지연이 끝났고, 공격이고, 땅을 아직 정하지 않았고, "다시 나눠야 함"
    // 표시가 섰거나 기다리는 중이다. 기다리는 군은 틱마다 다시 본다: 기다림이 풀리거나 틀어지는
    // 것은 점령 없이 같은 진영의 다른 군의 단계가 바뀌는 것으로도 일어난다.
    let starting: Vec<bool> = state
        .armies
        .iter()
        .map(|army| {
            tick >= army.ready_tick
                && (army.redeploy || army.waiting())
                && army.executing == Execution::Offensive
                && army.area.is_none()
        })
        .collect();
    let pictures = start_pictures(world, state, &starting, false);
    let State {
        provinces,
        divisions,
        armies,
        ..
    } = state;
    // 땅과 갇힘은 이 틱의 통제자로 정한다(§5.4). 정할 군이 있을 때만 뽑는다.
    let mut control: Option<Vec<Option<FactionId>>> = None;
    for (index, army) in armies.iter_mut().enumerate() {
        if tick < army.ready_tick {
            continue;
        }
        let members = &scratch.members[index];
        if army.halt {
            // 전부 취소(§5.8): 자리를 나누기 전에 멈춘다. 뒤에 하면 지연 안에 그은 새 선으로
            // 준 경로까지 지운다. 후퇴 중인 사단은 후퇴를 마친다.
            army.halt = false;
            for &i in members {
                let division = &mut divisions[i];
                if !division.retreating {
                    division.post = None;
                    crate::engine::apply_move(division, VecDeque::new());
                }
            }
        }
        if starting[index] {
            let control = control
                .get_or_insert_with(|| provinces.iter().map(|p| p.controller).collect::<Vec<_>>());
            settle(world, control, pictures[index].as_deref(), army);
        }
        if army.redeploy {
            army.redeploy = false;
            redeploy(
                world,
                provinces,
                divisions,
                army,
                members,
                &mut scratch.pairs,
                pathfinder,
            );
        }
        let effects = scratch.effects[index];
        give_paths(
            world, provinces, divisions, army, members, effects, pathfinder,
        );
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

/// 예상 모습 P(A, 0)을 군을 고치기 전에 상태 전체에서 읽어 둔다. `wanted`가 참인 군 가운데, 공세선
/// 단계의 끝이 지금의 통제자로 이어지지 않는 것이 있는 군만 계산한다. `front_only`면 맨 앞 단계만
/// 본다(치는 중의 판정. 단계를 건너뛰는 것은 땅을 정할 때뿐이라 그때는 뒤의 단계도 본다).
///
/// 끝의 판정은 우리 땅이 늘수록 이어지기만 하므로(끊기지 않는다), 지금의 통제자로 이어진 끝은
/// 예상 모습에서도 이어진다. 그래서 대부분의 틱에는 예상 모습이 필요 없다. 같은 틱 안에서 앞 번호의
/// 군이 단계를 잃어도 뒤 군의 예상 모습은 틱의 처음 것이다. 단계는 그사이 줄기만 하므로, 틀어진
/// 것을 다음 틱에 알게 될 뿐 틀어지지 않은 것을 틀어졌다고 보지는 않는다.
fn start_pictures(
    world: &World,
    state: &State,
    wanted: &[bool],
    front_only: bool,
) -> Vec<Option<Vec<Option<FactionId>>>> {
    if !wanted.contains(&true) {
        return alloc::vec![None; wanted.len()];
    }
    let control = area::control_of(state);
    state
        .armies
        .iter()
        .enumerate()
        .map(|(index, army)| {
            let looked = if front_only { 1 } else { army.stages.len() };
            // 끊길 땅의 지목은 지금의 통제자로 아직 갇히지 않았을 때 예상 모습에서 갇히는지를 본다.
            let cut_now = army
                .stages
                .iter()
                .take(looked)
                .any(|stage| match stage.kind {
                    StageKind::Line => {
                        area::check_line(world, &control, army.faction, &stage.provinces).is_err()
                    }
                    // 치는 중의 지역 점령은 그림을 쓰지 않는다(`broken`).
                    StageKind::Pocket => {
                        !front_only
                            && matches!(
                                area::pocket(world, &control, army.faction, stage.provinces[0]),
                                area::Pocket::Mainland(_)
                            )
                    }
                    // 본토의 지목은 기다리지 않는다.
                    StageKind::Mainland => false,
                });
            (wanted[index] && cut_now)
                .then(|| area::projection(world, state, army.faction, index, &army.stages, 0))
        })
        .collect()
}

/// 공격 중인 군이 맨 앞 단계를 시작할 수 있는지 보고 땅을 정한다(attack-lines-plan.md
/// §5.2, §5.4). 2.2a에서 "다시 나눠야 함" 표시가 선 공격 중인 군 가운데 땅을 아직 정하지 않은
/// 군과 기다리는 군마다, 자리를 나누기 전에 부른다. `picture`는 그 군의 예상 모습 P(A, 0)이고,
/// 끝이 지금의 통제자로 모두 이어졌으면 없다([`start_pictures`]).
///
/// - 계획이 틀어졌으면([`broken`]) [`on_broken`].
/// - 공세선: 끝이 지금의 통제자로도 이어졌으면 그때의 통제자로 땅([`area::line_ground`])을
///   정한다. 예상 모습에서만 이어졌으면(다른 군이 아직 차지하지 않은 땅에 끝이 닿았다) 전선을
///   지키며 기다린다.
/// - 지역 점령: 지목한 칸이 든 땅이 갇혔거나 본토를 지목한 것이면, 지금 그 칸이 든 덩어리가 땅이다.
///   끊길 땅을 지목했는데 아직 갇히지 않았으면 전선을 지키며 기다린다(제안 15). 우리 땅과 맞닿은
///   칸이 없으면 칠 수 없어 틀어진 것이다.
/// - 차지할 남의 칸이 없는 단계(우리 땅에 그은 선, 이미 차지한 칸의 지목)는 건너뛰고 다음
///   단계를 본다.
fn settle(
    world: &World,
    control: &[Option<FactionId>],
    picture: Option<&[Option<FactionId>]>,
    army: &mut Army,
) {
    let faction = army.faction;
    while army.area.is_none() {
        let Some(stage) = army.stages.first() else {
            return;
        };
        if let Some(why) = broken(world, control, picture, army) {
            on_broken(army, why);
            return;
        }
        let area = match stage.kind {
            StageKind::Line => {
                if area::check_line(world, control, faction, &stage.provinces).is_err() {
                    army.notice = Some(Notice::Waiting(Wait::LineNotReady));
                    return;
                }
                area::line_ground(world, control, faction, &stage.provinces)
            }
            StageKind::Pocket | StageKind::Mainland => {
                match area::pocket(world, control, faction, stage.provinces[0]) {
                    area::Pocket::Ours => Vec::new(),
                    area::Pocket::Trapped(area) => area,
                    area::Pocket::Mainland(area) if stage.kind == StageKind::Mainland => area,
                    area::Pocket::Mainland(_) => {
                        // 기다림은 그 일이 일어날 수 있을 때만 기다림이다: 걸어 둔 공세가 다 끝난
                        // 모습(예상 모습)에서도 갇히지 않으면 틀어진 것이다(이슈 #29의 넷째 댓글).
                        let later = picture.map(|picture| {
                            area::pocket(world, picture, faction, stage.provinces[0])
                        });
                        if matches!(later, Some(area::Pocket::Trapped(_) | area::Pocket::Ours)) {
                            army.notice = Some(Notice::Waiting(Wait::NotTrapped));
                        } else {
                            on_broken(army, Stop::Untrappable);
                        }
                        return;
                    }
                    area::Pocket::OutOfReach => {
                        on_broken(army, Stop::CutOff);
                        return;
                    }
                }
            }
        };
        if area.iter().all(|p| control[p.index()] == Some(faction)) {
            army.stages.remove(0);
            army.redeploy = true;
            continue;
        }
        army.area = Some(area);
        army.notice = None;
        army.redeploy = true;
        // 정한 땅에 칠 칸이 없으면(남은 칸이 우리 땅과 맞닿지 않는다) 그것도 틀어진 것이다.
        if let Some(why) = broken(world, control, picture, army) {
            on_broken(army, why);
        }
    }
}

// ---- 갈래: 계획이 틀어진 때(제안 10, 16)와 단계를 마친 뒤(제안 11) ----
//
// 사용자가 정했다(이슈 #29의 총괄 댓글 둘, 2026-12-11): 원래 계획과 틀어졌을 때 군은 미리 받은
// 임무를 그대로 따르지 않고 알림을 띄우고 명령을 취소한다. 조금 밀린 것은 임무 안의 일이다(A).
// 나중에 이 기준을 군단장의 자율성 옵션과 지휘관의 성향으로 조절할 수 있게 한다(이번에는 하지
// 않는다, 이슈 #32). 그때 고칠 곳이 이 세 함수다.

/// 맨 앞 단계의 계획이 틀어졌는가. 틀어졌으면 그 까닭이다. `control`은 지금의 통제자, `picture`는
/// 그 군의 예상 모습 P(A, 0)이다(공세선만 쓴다).
///
/// - 공세선: 실행할 차례에, 또는 치는 중에, 받을 때의 판정([`area::check_line`]을 예상 모습에서)이
///   더는 서지 않는다. 선과 그 안쪽에서 우리 칸을 잃었어도 끝이 이어져 있으면 틀어진 것이 아니다:
///   그 칸도 정해 둔 땅이라 되찾는다.
/// - 끊길 땅의 지목: 치는 중에 그 땅의 남은 칸이 더는 갇힌 땅이 아니다. 차례가 왔는데 아직 갇히지
///   않은 것은 틀어진 것이 아니다(아직 때가 아니다, [`settle`]에서 기다린다).
/// - 본토의 지목: 갇힘을 보지 않는다. 치는 중에 그 땅이 갈려도 처음 정한 땅을 계속 친다.
/// - 땅을 정해 치는 중인데, 남은 남의 칸 가운데 우리 땅과 맞닿은 것이 하나도 없다(칠 수 있는
///   칸이 없어 군이 그대로 서 버린다).
fn broken(
    world: &World,
    control: &[Option<FactionId>],
    picture: Option<&[Option<FactionId>]>,
    army: &Army,
) -> Option<Stop> {
    let stage = army.stages.first()?;
    let faction = army.faction;
    let ours = |p: ProvinceId| control[p.index()] == Some(faction);
    match (stage.kind, &army.area) {
        (StageKind::Line, _) => {
            // 지금의 통제자로 이어졌으면 예상 모습에서도 이어졌다([`start_pictures`]). 그렇지
            // 않을 때만 예상 모습을 본다. 예상 모습이 없으면(계산해 두지 않았다) 끊긴 것으로 본다.
            let cut = area::check_line(world, control, faction, &stage.provinces).is_err()
                && picture.is_none_or(|picture| {
                    area::check_line(world, picture, faction, &stage.provinces).is_err()
                });
            if cut {
                return Some(Stop::LineCut);
            }
        }
        (StageKind::Pocket, Some(area)) => {
            let lumps = area::Lumps::new(world, control, faction);
            if area.iter().any(|&p| !ours(p) && !lumps.trapped(p)) {
                return Some(Stop::Reopened);
            }
        }
        (StageKind::Pocket, None) | (StageKind::Mainland, _) => {}
    }
    let area = army.area.as_ref()?;
    let reachable = |p: ProvinceId| {
        world
            .province(p)
            .edges
            .iter()
            .any(|e| world.passable(e.to) && ours(e.to))
    };
    let left: Vec<ProvinceId> = area.iter().copied().filter(|&p| !ours(p)).collect();
    (!left.is_empty() && !left.iter().any(|&p| reachable(p))).then_some(Stop::CutOff)
}

/// 계획이 틀어졌다: 그 공세를 멈추고, 걸어 둔 공세 명령(공세선과 지역 점령의 단계)을 모두 지우고,
/// 알린다. 뒤의 단계까지 지우는 것은 앞의 것이 된다는 전제로 걸어 둔 것이기 때문이다. 전선과
/// 물러날 선은 그대로 두고 전선을 지킨다. 저절로 다시 시작하지 않는다.
///
/// 다른 갈래(계획서의 처음 제안 10): 그래도 실행한다(구역은 선이 지나는 칸뿐이고, 다가가기가
/// 있어야 한다). 앞의 총괄 댓글의 갈래: 단계를 남기고 기다렸다가 끝이 이어지면 이어서 한다.
fn on_broken(army: &mut Army, why: Stop) {
    army.stages.clear();
    army.area = None;
    army.executing = Execution::Hold;
    army.notice = Some(Notice::Stopped(why));
    army.redeploy = true;
}

/// 제안 11: 맨 앞 단계를 마쳤다. 다음 단계가 있으면 저절로 이어서 간다(공격 그대로). 없으면
/// 전선 지키기로 돌아간다.
///
/// 다른 갈래(계획서의 처음 제안): 늘 전선 지키기로 돌아가고, 다음 단계는 다시 실행해야 간다.
fn after_stage(army: &mut Army) {
    if army.stages.is_empty() {
        army.executing = Execution::Hold;
    }
}

/// 경로의 종류.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Route {
    /// 자기가 통제하는 프로빈스만 지난다(전선 지키기, 물러나기, 기다리는 공격).
    Own,
    /// 자기가 통제하는 프로빈스만 지나 남의 칸 하나로 들어간다(단계를 치는 공격, §5.5).
    Attack,
}

fn route(army: &Army) -> Route {
    if army.attacking() {
        Route::Attack
    } else {
        Route::Own
    }
}

/// 군의 경로 종류에 맞는 경로를 찾는다. 경로가 없으면 `None`이다.
fn find(
    world: &World,
    provinces: &[ProvinceState],
    pathfinder: &mut Pathfinder,
    army: &Army,
    from: ProvinceId,
    to: ProvinceId,
) -> Option<VecDeque<ProvinceId>> {
    let faction = army.faction;
    let ours = |p: ProvinceId| provinces[p.index()].controller == Some(faction);
    match route(army) {
        Route::Own => pathfinder.find_within(world, from, to, ours),
        Route::Attack => pathfinder.find_within(world, from, to, |p| p == to || ours(p)),
    }
}

/// 실행에 맞는 후보의 줄(operations-plan.md §5.4, attack-lines-plan.md §5.5).
///
/// 단계를 치는 공격이면 구역의 칸 가운데 남의 칸이고 우리 땅과 맞닿은 것이다. 기다리는 공격과
/// 아직 구역을 정하지 않은 공격은 전선 지키기와 같다.
fn candidates(world: &World, provinces: &[ProvinceState], army: &Army) -> Vec<ProvinceId> {
    let faction = army.faction;
    let ours = |p: ProvinceId| provinces[p.index()].controller == Some(faction);
    match (army.executing, &army.area) {
        (Execution::Offensive, Some(area)) if !army.waiting() => {
            let front: Vec<ProvinceId> = area
                .iter()
                .copied()
                .filter(|&p| {
                    !ours(p)
                        && world
                            .province(p)
                            .edges
                            .iter()
                            .any(|e| world.passable(e.to) && ours(e.to))
                })
                .collect();
            front::line_up_provinces(world, &front)
        }
        (Execution::Hold | Execution::Offensive, _) => front::line_up_provinces(world, &army.front),
        (Execution::Fallback, _) => army.fallback.iter().copied().filter(|&p| ours(p)).collect(),
    }
}

/// 자리 나누기(§5.3).
///
/// 1. 정원: 줄의 `j`번째 프로빈스는 `(j+1) × D / P − j × D / P`개를 받는다.
/// 2. 비용: 사단마다 지금 위치에서 후보들까지의 최소 이동 비용. 갈 수 없는 후보는 뺀다.
/// 3. 짝짓기: (비용, 사단 번호, 줄에서의 순번)이 작은 쌍부터, 사단에 아직 자리가 없고
///    프로빈스에 정원이 남았으면 그 쌍으로 정한다.
/// 4. 자리를 받지 못한 사단은 자리가 없다.
/// 5. 자리가 바뀐 사단 가운데 경로가 있는 사단은 새 자리로 가는 경로로 바꾼다.
fn redeploy(
    world: &World,
    provinces: &[ProvinceState],
    divisions: &mut [Division],
    army: &Army,
    members: &[usize],
    pairs: &mut Vec<(i64, u32, usize, usize)>,
    pathfinder: &mut Pathfinder,
) {
    let line = candidates(world, provinces, army);
    let (d, p) = (members.len(), line.len());
    let mut posts: Vec<Option<ProvinceId>> = alloc::vec![None; d];
    if p > 0 && d > 0 {
        let mut quota: Vec<usize> = (0..p).map(|j| (j + 1) * d / p - j * d / p).collect();
        pairs.clear();
        let attack = route(army) == Route::Attack;
        let faction = army.faction;
        for (slot, &i) in members.iter().enumerate() {
            let division = &divisions[i];
            // 우리 땅만의 다익스트라 한 번. 단계를 치는 공격이면 후보(남의 칸)의 비용은 맞닿은
            // 칸(우리 땅이거나 사단이 선 칸)의 비용 + 그 칸에서 후보로 가는 비용의 최솟값이다.
            // 경로 찾기([`find`])와 같은 규칙이라 짝지은 사단에게 늘 경로가 있다(§5.5).
            pathfinder.costs_from(world, division.location, |q| {
                provinces[q.index()].controller == Some(faction)
            });
            for (rank, &candidate) in line.iter().enumerate() {
                let cost = if attack {
                    attack_cost(world, pathfinder, candidate)
                } else {
                    pathfinder.cost(candidate)
                };
                if let Some(cost) = cost {
                    pairs.push((cost, division.id.0, rank, slot));
                }
            }
        }
        // (비용, 사단 번호, 순번)은 쌍마다 다르므로 같은 값끼리의 순서가 결과에 닿지 않는다.
        pairs.sort_unstable();
        for &(_, _, rank, slot) in pairs.iter() {
            if posts[slot].is_none() && quota[rank] > 0 {
                posts[slot] = Some(line[rank]);
                quota[rank] -= 1;
            }
        }
    }
    for (slot, &i) in members.iter().enumerate() {
        set_post(
            world,
            provinces,
            &mut divisions[i],
            army,
            posts[slot],
            pathfinder,
        );
    }
}

/// 남의 칸 `to`로 들어가는 비용: 맞닿은 칸 가운데 마지막 탐색이 닿은 것(우리 땅이거나 출발한
/// 칸)의 비용 + 그 칸에서 `to`로 가는 비용의 최솟값. 닿은 이웃이 없으면 `None`이다.
fn attack_cost(world: &World, pathfinder: &Pathfinder, to: ProvinceId) -> Option<i64> {
    world
        .province(to)
        .edges
        .iter()
        .filter_map(|edge| {
            let reached = pathfinder.cost(edge.to)?;
            Some(reached + world.edge_cost(edge.to, to)?)
        })
        .min()
}

/// 사단의 자리를 바꾼다. 자리가 그대로면 아무것도 하지 않는다(경로를 바꾸면 하던 공격이
/// 끝날 수 있다). 자리가 바뀌었고 경로가 있으면 새 자리로 가는 경로로 바꾸고, 새 자리가
/// 없거나 지금 위치면 멈춘다. 경로가 없는 사단은 경로 주기가 맡는다. 후퇴 중인 사단의
/// 경로는 건드리지 않는다.
fn set_post(
    world: &World,
    provinces: &[ProvinceState],
    division: &mut Division,
    army: &Army,
    post: Option<ProvinceId>,
    pathfinder: &mut Pathfinder,
) {
    if division.post == post {
        return;
    }
    division.post = post;
    if division.path.is_empty() || division.retreating {
        return;
    }
    let path = match post {
        Some(to) if to != division.location => {
            find(world, provinces, pathfinder, army, division.location, to)
        }
        _ => None,
    };
    if path.is_none() && post.is_some_and(|to| to != division.location) {
        // 비용을 구한 경로의 종류와 같으므로 생기지 않는다. 생기면 제자리에 있는다.
        division.post = None;
    }
    crate::engine::apply_move(division, path.unwrap_or_default());
}

/// 경로 주기(§5.3): 자리가 있고, 자리에 있지 않고, 경로가 없고, 후퇴 중이 아닌 사단에
/// 자리로 가는 경로를 준다. 공세에서는 실행 방식의 문턱을 넘을 때만 준다(§5.5). 자리로
/// 가는 길이 없으면 자리를 없앤다. 그래서 같은 길을 틱마다 다시 찾지 않는다.
fn give_paths(
    world: &World,
    provinces: &[ProvinceState],
    divisions: &mut [Division],
    army: &Army,
    members: &[usize],
    effects: Effects,
    pathfinder: &mut Pathfinder,
) {
    for &i in members {
        let division = &mut divisions[i];
        let Some(post) = division.post else {
            continue;
        };
        if division.retreating || !division.path.is_empty() || division.location == post {
            continue;
        }
        if army.attacking() && !ready_to_go(world, army, effects, division) {
            continue;
        }
        match find(world, provinces, pathfinder, army, division.location, post) {
            Some(path) => crate::engine::apply_move(division, path),
            None => division.post = None,
        }
    }
}

/// 실행 방식의 문턱(§5.5): 조직력과 병력이 모두 문턱 이상이어야 새로 출발한다.
fn ready_to_go(world: &World, army: &Army, effects: Effects, division: &Division) -> bool {
    let mode = world.rules.operations.modes[army.mode.index()];
    let threshold = |base: i64| (base + effects.mode_shift).clamp(0, 1000);
    let unit = world.unit_type(division.unit_type);
    let org = i64::from(division.org) * 1000 / i64::from(unit.max_org);
    let strength = i64::from(division.strength) * 1000 / i64::from(unit.max_strength);
    org >= threshold(mode.min_org) && strength >= threshold(mode.min_strength)
}

// ---- 2.3a 단계가 끝나는 때, 틀어진 때 ----

/// 걸어 둔 끊길 땅의 지목 가운데, 이미 갇힌 그 땅이 이 틱의 점령으로 이름만 본토가 된 것을
/// ([`area::Lumps::renamed`]) 본토의 지목으로 바꾼다.
///
/// 끊기는 일은 이미 일어났으니 기다릴 것이 없고, 그 땅을 그대로 차지하면 된다. 바꾸지 않으면 길,
/// 본토, 갇힌 땅을 차례로 걸어 둔 군이 본토를 다 차지한 순간 갇힌 땅의 지목이 "갇히지 않게 됨"으로,
/// 그 땅을 치던 군은 "다시 열림"으로 멈춘다. 나중에 모습만 보고는 아직 끊기지 않은 땅과 가를 수
/// 없으므로, 바뀌는 그 틱에 단계에 적는다. 아직 끊기지 않은 땅의 지목은 바뀌지 않는다.
fn rename_pockets(world: &World, state: &mut State, captures: &[Capture]) {
    let waits_for_cut = |stage: &Stage| stage.kind == StageKind::Pocket;
    if captures.is_empty()
        || !state
            .armies
            .iter()
            .any(|army| army.stages.iter().any(waits_for_cut))
    {
        return;
    }
    let control = area::control_of(state);
    let mut before = control.clone();
    for capture in captures {
        before[capture.province.index()] = capture.previous;
    }
    for index in 0..world.factions.len() {
        let faction = FactionId::from_index(index);
        let mut pockets = state
            .armies
            .iter_mut()
            .filter(|army| army.faction == faction && army.stages.iter().any(waits_for_cut))
            .peekable();
        if pockets.peek().is_none() {
            continue;
        }
        let now = area::Lumps::new(world, &control, faction);
        let before = area::Lumps::new(world, &before, faction);
        for army in pockets {
            for k in 0..army.stages.len() {
                if !waits_for_cut(&army.stages[k]) {
                    continue;
                }
                // 치는 중인 단계는 정해 둔 땅에 남은 칸 모두로 본다: 지목한 칸은 이미 차지했을 수 있고,
                // 땅이 여러 조각으로 갈렸을 수 있다([`broken`]도 남은 칸을 모두 본다).
                let left: Vec<ProvinceId> = match &army.area {
                    Some(area) if k == 0 => area
                        .iter()
                        .copied()
                        .filter(|p| control[p.index()] != Some(faction))
                        .collect(),
                    _ => army.stages[k].provinces.clone(),
                };
                let still_cut = |&p: &ProvinceId| now.trapped(p) || now.renamed(&before, p);
                if !left.iter().all(still_cut) || left.iter().all(|&p| now.trapped(p)) {
                    continue;
                }
                army.stages[k].kind = StageKind::Mainland;
                if k == 0 && army.waiting() {
                    // 기다리던 일이 이미 일어났다. 다음 2.2a에서 시작한다.
                    army.notice = None;
                    army.redeploy = true;
                }
            }
        }
    }
}

/// 단계가 끝났는지, 치는 중에 계획이 틀어졌는지 본다(attack-lines-plan.md §5.5, 이슈 #29의 총괄
/// 댓글). 공격 중인 군마다:
///
/// 1. 단계가 하나도 없으면 곧바로 끝난다.
/// 2. 구역을 정했고 그 칸이 모두 우리 땅이면 그 단계를 목록에서 빼고 [`after_stage`]로 간다.
/// 3. 이 틱에 통제자가 바뀐 칸이 있고(`captured`) 땅을 정해 치는 중이면, 그 군의 예상 모습
///    P(A, 0)과 지금의 통제자로 계획이 틀어졌는지 본다([`broken`]). 틀어졌으면 [`on_broken`].
///
/// 구역을 아직 정하지 않은 동안(지연 중, 기다리는 중)은 끝났는지 보지 않는다: 빈 구역이 "모두
/// 우리 땅"을 공허하게 만족해 공세가 곧바로 끝나 버리기 때문이다(§8). 끝나거나 멈춘 군은 자리를
/// 다시 나눈다. 명령이 아니므로 지연은 걸지 않는다.
pub(crate) fn end_stages(world: &World, state: &mut State, captures: &[Capture]) {
    let captured = !captures.is_empty();
    rename_pockets(world, state, captures);
    // 치는 중인 군마다 계획이 틀어졌는지 본다. 통제자가 바뀐 틱에만, 군을 고치기 전에 읽어 둔다.
    let checking: Vec<bool> = state
        .armies
        .iter()
        .map(|army| captured && army.attacking())
        .collect();
    let pictures = start_pictures(world, state, &checking, true);
    let control: Vec<Option<FactionId>> = if checking.contains(&true) {
        area::control_of(state)
    } else {
        Vec::new()
    };
    let State {
        provinces, armies, ..
    } = state;
    for (index, army) in armies.iter_mut().enumerate() {
        if army.executing != Execution::Offensive {
            continue;
        }
        let faction = army.faction;
        let Some(area) = &army.area else {
            if army.stages.is_empty() {
                army.notice = None;
                after_stage(army);
                army.redeploy = true;
            }
            continue;
        };
        if area
            .iter()
            .all(|p| provinces[p.index()].controller == Some(faction))
        {
            army.stages.remove(0);
            army.area = None;
            army.notice = None;
            after_stage(army);
            army.redeploy = true;
            continue;
        }
        if checking[index]
            && let Some(why) = broken(world, &control, pictures[index].as_deref(), army)
        {
            on_broken(army, why);
        }
    }
}

// ---- 2.6a 계획 보너스 ----

/// 단계 2.6a(§5.6). 사단마다:
/// - 군의 실행이 전선 지키기이거나 기다리는 공격이고, 군에 단계가 있고, 사단이 자리에 있고,
///   경로가 없고, 전투에 참가하지 않았으면 `planning_gain × (1000 + 속도 보정) / 1000`만큼 오른다.
/// - 군의 실행이 기다리지 않는 공격이고, 사단에 경로가 있거나 전투에 참가했으면
///   `planning_decay`만큼 준다.
///
/// 상한은 `(planning_max + 상한 보정) × 24`, 하한은 0이다. "전투에 참가했다"는 회복 단계와
/// 같은 판정이다.
pub(crate) fn planning(world: &World, state: &mut State, scratch: &OperationsScratch) {
    if state.armies.is_empty() {
        return;
    }
    let rules = &world.rules.operations;
    let State {
        divisions, armies, ..
    } = state;
    for division in divisions.iter_mut() {
        let Some(index) = division.army.and_then(ArmyId::index) else {
            continue;
        };
        if !division.is_alive() {
            continue;
        }
        let army = &armies[index];
        let effects = scratch.effects_of(division);
        let in_battle = division.attack_role.is_some() || division.defense_role.is_some();
        let mut planning = i64::from(division.planning);
        // 기다리는 공격은 전선 지키기와 똑같이 다룬다(attack-lines-plan.md §5.4).
        let holding = army.executing == Execution::Hold || army.waiting();
        let waiting = holding
            && !army.stages.is_empty()
            && division.post == Some(division.location)
            && division.path.is_empty()
            && !division.retreating
            && !in_battle;
        if waiting {
            planning += rules.planning_gain * (1000 + effects.planning_gain_bonus) / 1000;
        } else if army.executing == Execution::Offensive
            && !army.waiting()
            && (!division.path.is_empty() || in_battle)
        {
            planning -= rules.planning_decay;
        }
        let cap = ((rules.planning_max + effects.planning_max_bonus) * 24).max(0);
        division.planning = i32::try_from(planning.clamp(0, cap))
            .expect("계획 보너스는 상한 안이라 i32에 들어간다");
    }
}

/// 틱 동안 사단이 소멸한 군에 "다시 나눠야 함" 표시를 세운다(§5.3).
pub(crate) fn mark_losses(state: &mut State) {
    if state.armies.is_empty() {
        return;
    }
    let State {
        divisions, armies, ..
    } = state;
    for division in divisions.iter().filter(|d| !d.is_alive()) {
        if let Some(index) = division.army.and_then(ArmyId::index) {
            armies[index].redeploy = true;
        }
    }
}
