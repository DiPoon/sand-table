//! 군단 명령의 접수와 등록. 진행 중의 판단은 operations에서 실제 전황으로 한다.

use crate::FactionId;
use crate::area;
use crate::command::{Order, RejectReason};
use crate::state::{Army, Assignment, Front, FrontKind, State, Task, Wait};
use crate::world::World;
use alloc::collections::VecDeque;

/// 연필 한 획의 최대 길이. 점령 집합과 전진하면서 늘어나는 전선에는 적용하지 않는다.
pub const MAX_LINE: usize = 256;

/// 접수 시점에는 같은 틱에 아직 적용되지 않은 선행 입력이 있을 수 있다. 이 군단의
/// 명령만 복사해 순서대로 얹는다. 방 큐에는 이미 검증한 명령만 들어 있다.
pub(crate) fn check<'a>(
    world: &World,
    state: &State,
    faction: FactionId,
    order: &Order,
    pending: impl Iterator<Item = &'a Order>,
) -> Result<(), RejectReason> {
    let id = order.army().expect("군단 명령이다");
    let army = state
        .army(id)
        .filter(|a| a.faction == faction)
        .ok_or(RejectReason::NotYourArmy)?;
    let mut shadow = None;
    for earlier in pending.filter(|p| p.army() == Some(id)) {
        register(
            world,
            state.tick + 1,
            shadow.get_or_insert_with(|| army.clone()),
            earlier,
        );
    }
    let army = shadow.as_ref().unwrap_or(army);
    match order {
        Order::Queue { task, .. } => {
            if army.queue.len()
                > usize::try_from(world.rules.operations.max_queued).expect("예약 한도")
            {
                return Err(RejectReason::PlanFull);
            }
            let picture = area::projection(world, state, army);
            // 고정 전선에서는 직접 닿는 한 작전만 받는다. 집결을 끼우거나 같은 틱에
            // 여러 번 제출해도 제한이 풀리지 않는다. 전선 전환은 예약 순서로 반영한다.
            if matches!(task, Task::Occupy(_))
                && picture
                    .front
                    .as_ref()
                    .is_some_and(|f| f.kind == FrontKind::Fixed)
                && army.queue.iter().any(|t| matches!(t, Task::Occupy(_)))
            {
                return Err(RejectReason::PlanFull);
            }
            picture.validate(world, faction, task)
        }
        Order::Start { .. } if !army.queue.iter().any(|t| matches!(t, Task::Occupy(_))) => {
            Err(RejectReason::NoObjective)
        }
        Order::SetCommander {
            commander: Some(c), ..
        } if c.index() >= world.commanders.len() => Err(RejectReason::UnknownCommander),
        _ => Ok(()),
    }
}

/// 등록은 한 군단에만 영향을 준다. 사단 정지 및 지휘관 이동은 실제 적용 때만 한다.
fn register(world: &World, tick: u64, army: &mut Army, order: &Order) {
    let ready = if tick == 1 {
        tick
    } else {
        tick + world.rules.operations.order_delay
    };
    match order {
        Order::Queue { task, .. } => {
            if army.queue.is_empty() {
                army.wait = None;
                army.redeploy = true;
                army.ready_tick = ready;
                match task {
                    Task::Front { kind, provinces } => {
                        // 유효성은 방금 실제 전황에서 확인했다. 등록은 즉시 끝나고 배치만 지연된다.
                        army.front = Some(Front::new(*kind, provinces));
                        return;
                    }
                    Task::Occupy(_) => army.wait = Some(Wait::Start),
                    Task::Rally(_) => {}
                }
            }
            let mut task = task.clone();
            if let Task::Occupy(cells) = &mut task {
                cells.sort_unstable();
                cells.dedup();
            }
            army.queue.push(task);
        }
        Order::Start { .. } if !army.running => {
            army.running = true;
            if matches!(army.queue.first(), Some(Task::Occupy(_))) {
                army.ready_tick = ready;
                army.wait = None;
                army.redeploy = true;
            }
        }
        Order::CancelOrders { .. } => {
            army.ready_tick = 0;
            army.queue.clear();
            army.front = None;
            army.running = false;
            army.wait = None;
            army.redeploy = false;
        }
        Order::SetCommander { commander, .. } => {
            army.redeploy |= army.commander != *commander;
            army.commander = *commander;
        }
        Order::Start { .. } => {}
        Order::Move { .. } => unreachable!("사단 명령은 엔진에서 적용한다"),
    }
}

pub(crate) fn apply(world: &World, state: &mut State, order: &Order) {
    let id = order.army().expect("군단 명령이다");
    let index = id.index().expect("검증된 군단 번호다");
    match order {
        Order::SetCommander {
            commander: Some(c), ..
        } => {
            let faction = state.armies[index].faction;
            for other in &mut state.armies {
                if other.id != id && other.faction == faction && other.commander == Some(*c) {
                    other.commander = None;
                    other.redeploy = true;
                }
            }
        }
        Order::CancelOrders { .. } => {
            for d in state.divisions.iter_mut().filter(|d| d.army == Some(id)) {
                d.post = None;
                d.assignment = Assignment::Idle;
                if !d.retreating {
                    crate::engine::apply_move(d, VecDeque::new());
                }
            }
        }
        _ => {}
    }
    register(world, state.tick, &mut state.armies[index], order);
}
