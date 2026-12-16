//! 조직 명령의 접수와 적용. 같은 틱의 선행 입력만 조직 목록에 반영한다.
//! 병력이나 영토가 미래에 어떻게 바뀔지는 가정하지 않는다.

use crate::{
    Army, ArmyId, Assignment, FactionId, Mission, Order, RejectReason as Reject, State, Task, Wait,
    World, objectives, operations,
};
use alloc::{format, vec::Vec};

pub(crate) fn check<'a>(
    world: &World,
    state: &State,
    faction: FactionId,
    order: &'a Order,
    pending: impl Iterator<Item = &'a Order>,
) -> Result<Vec<Army>, Reject> {
    // 아직 서버가 발급하지 않은 번호로 같은 틱의 새 야전군을 미리 지시할 수 없다.
    if let Some(id) = order.army() {
        own(&state.armies, id, faction)?;
    }
    if let Order::AttachCorps {
        field: Some(field), ..
    } = order
    {
        own(&state.armies, *field, faction).map_err(|_| Reject::InvalidFormation)?;
    }
    let mut armies = state.armies.clone();
    let control: Vec<_> = state.provinces.iter().map(|p| p.controller).collect();
    for cmd in pending
        .filter(|o| o.army().is_some())
        .chain(core::iter::once(order))
    {
        register(world, state.tick, &control, &mut armies, faction, cmd)?;
    }
    Ok(armies)
}

fn own(armies: &[Army], id: ArmyId, faction: FactionId) -> Result<usize, Reject> {
    id.index()
        .filter(|&i| {
            armies
                .get(i)
                .is_some_and(|a| !a.dissolved && a.faction == faction)
        })
        .ok_or(Reject::NotYourArmy)
}

fn attach(armies: &mut [Army], i: usize, field: Option<ArmyId>) {
    let id = armies[i].id;
    if let Some(old) = armies[i].parent.and_then(ArmyId::index) {
        let previous = &mut armies[old];
        previous.pins.retain(|&(_, c)| c != id);
        previous.sectors.retain(|&(_, c)| c != id);
        previous.redeploy = true;
    }
    armies[i].parent = field;
    armies[i].redeploy = true;
    if let Some(new) = field.and_then(ArmyId::index) {
        armies[new].redeploy = true;
    }
}

fn register(
    world: &World,
    tick: u64,
    control: &[Option<FactionId>],
    armies: &mut Vec<Army>,
    faction: FactionId,
    order: &Order,
) -> Result<(), Reject> {
    let id = order.army().ok_or(Reject::Malformed)?;
    let i = own(armies, id, faction)?;
    let army = &armies[i];
    let designate = |task: &Task| {
        objectives::designate(world, control, faction, task).ok_or_else(|| match task {
            Task::Front(_) => Reject::InvalidLine,
            Task::Destroy { point, .. }
                if point.index() < control.len() && world.passable(*point) =>
            {
                Reject::TargetChanged
            }
            _ => Reject::InvalidTarget,
        })
    };
    match order {
        Order::Queue { order_id, task, .. } => {
            if army.queue.last().is_some_and(Mission::persistent) {
                return Err(Reject::Persistent);
            }
            if army.queue.len()
                > usize::try_from(world.rules.operations.max_queued).expect("예약 개수는 16 이하")
            {
                return Err(Reject::PlanFull);
            }
            // 미접수 입력이 먼저 거부돼도 연속 편집이 다른 임무로 옮겨가지 않게 한다.
            let next = army
                .last_order_id
                .checked_add(1)
                .ok_or(Reject::StaleOrder)?;
            if next != *order_id {
                return Err(Reject::StaleOrder);
            }
            let m = designate(task)?;
            let a = &mut armies[i];
            if a.queue.is_empty() {
                a.destination = None;
                a.redeploy = true;
                if !a.blocked() {
                    a.wait = Some(Wait::Start);
                }
            }
            a.sweep_lost = false;
            a.push_order(next, m);
        }
        Order::Replace { order_id, task, .. } => {
            let at = army
                .order_ids
                .binary_search(order_id)
                .map_err(|_| Reject::StaleOrder)?;
            let previous = &army.queue[at];
            if matches!(previous, Mission::Breached) {
                return Err(Reject::NoObjective);
            }
            if matches!(previous, Mission::Occupy(_))
                && matches!(task,Task::Occupy(v) if v.is_empty())
            {
                if at == 0 {
                    armies[i].clear();
                } else {
                    armies[i].remove_order(at);
                }
            } else {
                let m = designate(task)?;
                if m.persistent() && at + 1 < army.queue.len() {
                    return Err(Reject::Persistent);
                }
                let a = &mut armies[i];
                if at == 0 {
                    a.redeploy = true;
                    a.pins.clear();
                    a.sectors.clear();
                }
                a.queue[at] = m;
                a.sweep_lost = false;
            }
        }
        Order::Start { .. } => {
            if army.queue.is_empty() && !army.blocked() {
                return Err(Reject::NoObjective);
            }
            let a = &mut armies[i];
            if !a.running {
                a.running = !a.queue.is_empty();
                a.ready_tick = if tick <= 1 || !a.running {
                    0
                } else {
                    tick.saturating_add(world.rules.operations.order_delay)
                };
                a.wait = None;
                a.redeploy = true;
                a.sweep_lost = false;
            }
        }
        Order::Stop { .. } => {
            if army.queue.is_empty() || army.wait == Some(Wait::Failed) {
                return Err(Reject::NoObjective);
            }
            armies[i].running = false;
            armies[i].wait = Some(Wait::Paused);
            armies[i].redeploy = true;
        }
        Order::CancelOrders { .. } => armies[i].clear(),
        Order::MoveArmy { destination, .. } => {
            if destination.index() >= control.len() {
                return Err(Reject::UnknownProvince);
            }
            if !world.passable(*destination) {
                return Err(Reject::NoPath);
            }
            armies[i].clear();
            armies[i].destination = Some(*destination);
        }
        Order::SetCommander { commander, .. } => {
            if army.field {
                return Err(Reject::InvalidFormation);
            }
            if let Some(c) = commander {
                if c.index() >= world.commanders.len() {
                    return Err(Reject::UnknownCommander);
                }
                for other in armies
                    .iter_mut()
                    .filter(|a| a.faction == faction && a.commander == Some(*c))
                {
                    other.commander = None;
                    other.redeploy = true;
                }
            }
            armies[i].commander = *commander;
            armies[i].redeploy = true;
        }
        Order::CreateField { .. } => {
            if army.field {
                return Err(Reject::InvalidFormation);
            }
            // 초기 군단별로 같은 진영의 야전군 자리를 하나씩 예약한다. 번호와 이름에
            // 다른 진영이 먼저 야전군을 만들었는지 드러나지 않도록 한다.
            let n = world.armies.len();
            let (ordinal, slot) = world
                .armies
                .iter()
                .enumerate()
                .filter(|(_, a)| a.faction == faction)
                .map(|(index, _)| n + index)
                .enumerate()
                .find(|&(_, slot)| armies.get(slot).is_none_or(|a| a.dissolved))
                .ok_or(Reject::InvalidFormation)?;
            // 중간의 미발급 번호는 이름을 비워 진영 뷰에서도 숨긴다.
            while armies.len() <= slot {
                let index = armies.len();
                let owner = world.armies[index - n].faction;
                let mut vacant =
                    Army::new(ArmyId::from_index(index), owner, Default::default(), true);
                vacant.dissolved = true;
                armies.push(vacant);
            }
            let field = ArmyId::from_index(slot);
            let mut created = Army::new(field, faction, format!("제{}야전군", ordinal + 1), true);
            created.last_order_id = armies[slot].last_order_id;
            armies[slot] = created;
            attach(armies, i, Some(field));
        }
        Order::DisbandField { .. } => {
            if !army.field {
                return Err(Reject::InvalidFormation);
            }
            for child in armies.iter_mut().filter(|a| a.parent == Some(id)) {
                child.parent = None;
                child.redeploy = true;
            }
            armies[i].clear();
            armies[i].dissolved = true;
        }
        Order::AttachCorps { field, .. } => {
            if army.field
                || field.is_some_and(|f| !own(armies, f, faction).is_ok_and(|j| armies[j].field))
            {
                return Err(Reject::InvalidFormation);
            }
            if army.parent != *field {
                attach(armies, i, *field);
            }
        }
        Order::AssignSector {
            province, corps, ..
        } => {
            if !army.field
                || corps.is_some_and(|c| {
                    !own(armies, c, faction).is_ok_and(|j| armies[j].parent == Some(id))
                })
            {
                return Err(Reject::InvalidFormation);
            }
            if !matches!(army.queue.first(),Some(Mission::Front(edges)) if edges.binary_search_by_key(province, |e|e.0).is_ok())
            {
                return Err(Reject::InvalidTarget);
            }
            let a = &mut armies[i];
            a.pins.retain(|&(p, _)| p != *province);
            if let Some(c) = corps {
                a.pins.push((*province, *c));
                a.pins.sort_unstable();
            }
            a.redeploy = true;
        }
        Order::Move { .. } => return Err(Reject::Malformed),
    }
    if let Some(j) = armies[i].parent.and_then(ArmyId::index) {
        armies[j].redeploy = true;
    }
    Ok(())
}

/// 상위 명령이 바뀌어도 사단이 독립적으로 받은 경로와 강제 후퇴에는 손대지 않는다.
pub(crate) fn apply(state: &mut State, armies: Vec<Army>, order: &Order) {
    for d in &mut state.divisions {
        let Some(i) = d.army.and_then(ArmyId::index) else {
            continue;
        };
        // 후퇴 중인 사단에 남은 것은 집결에 복귀할 때의 회복 대기뿐이다.
        if matches!(
            d.assignment,
            Assignment::Manual | Assignment::Idle | Assignment::Withdraw
        ) {
            continue;
        }
        let old = Army::effective(&state.armies, i);
        let new = Army::effective(&armies, i);
        // 이 명령으로 집결하는 사단의 경로는 이번 틱의 배치가 새로 정한다. 여기서 세우면
        // 같은 적을 계속 치라는 명령에도 하던 공격이 끊긴다.
        let rallied =
            matches!(order, Order::MoveArmy { army, .. } if new.is_some_and(|a| a.id == *army));
        if rallied {
            // 새 명령을 받으면 군단장의 문턱을 기다리지 않고 공통의 최소 조직력부터 나선다.
            if d.retreating {
                operations::forget(d);
            } else {
                if d.assignment == Assignment::Recovering {
                    d.assignment = Assignment::Rally;
                }
                // 같은 목적지를 다시 눌러도 지금의 통제권으로 길을 새로 찾는다.
                d.post = None;
            }
        } else if new.is_none_or(|a| !a.active()) || old.zip(new).is_none_or(|(a, b)| a.id != b.id)
        {
            if d.retreating {
                operations::forget(d);
            } else {
                operations::stop(d);
            }
        }
    }
    state.armies = armies;
}
