//! 조직 명령의 접수와 적용. 같은 틱의 선행 입력만 조직 목록에 반영한다.
//! 병력이나 영토가 미래에 어떻게 바뀔지는 가정하지 않는다.

use crate::{
    Army, ArmyId, Assignment, Command, Division, DivisionId, FactionId, MAX_WAYPOINTS, Membership,
    Mission, Order, ProvinceId, ProvinceState, RejectReason as Reject, State, Task, Wait, World,
    objectives, operations, path,
};
use alloc::string::String;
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
    if let Order::Assign { divisions, .. } = order {
        // 진영의 사단이 지금까지 받은 가장 큰 번호보다 길면 같은 사단을 되풀이해 적은 것이다.
        let raised = state.factions[faction.index()].total_raised();
        let DivisionId(most) = Division::raised_id(world, faction, raised);
        if divisions.len() > usize::try_from(most).expect("u32는 usize에 들어간다") {
            return Err(Reject::Malformed);
        }
        if !divisions
            .iter()
            .any(|&id| owned(state, id, faction).is_some())
        {
            return Err(Reject::NotYourDivision);
        }
    }
    let mut armies = state.armies.clone();
    let control: Vec<_> = state.provinces.iter().map(|p| p.controller).collect();
    for cmd in pending
        .filter(|o| o.organizes())
        .chain(core::iter::once(order))
    {
        register(world, state.tick, &control, &mut armies, faction, cmd)?;
    }
    Ok(armies)
}

/// 진영이 가진, 살아 있는 사단의 칸 번호.
fn owned(state: &State, id: DivisionId, faction: FactionId) -> Option<usize> {
    state.division_index(id).filter(|&i| {
        let d = &state.divisions[i];
        d.faction == faction && d.is_alive()
    })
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

/// 진영의 조직 가운데 아직 쓰지 않은 첫 자리에 새 조직을 만들고 칸 번호를 돌려준다.
/// 자리가 없으면 `None`이다. 해체한 야전군의 자리는 다시 쓰고, 명령 번호는 이어진다.
fn found(world: &World, armies: &mut Vec<Army>, faction: FactionId, field: bool) -> Option<usize> {
    // 시나리오가 준 군단도 진영의 군단 수에 든다.
    let given = if field {
        0
    } else {
        world.armies.iter().filter(|a| a.faction == faction).count()
    };
    let (nth, index) = (0..Army::MAX_CORPS.saturating_sub(given))
        .map(|nth| (nth, Army::slot(world, faction, field, nth)))
        .find(|&(_, index)| armies.get(index).is_none_or(|a| a.dissolved))?;
    while armies.len() <= index {
        armies.push(Army::vacant(world, armies.len()));
    }
    let name = if field {
        format!("제{}야전군", nth + 1)
    } else {
        format!("{} Corps", ordinal(given + nth + 1))
    };
    let mut army = Army::new(ArmyId::from_index(index), faction, name, field);
    army.last_order_id = armies[index].last_order_id;
    armies[index] = army;
    Some(index)
}

/// `last` 다음에 들를 곳으로 `to`를 더할 수 있는가. `queued`는 이미 쌓인 수다.
///
/// 땅으로 이어진 곳만 받는다. 그래서 떠날 때가 되어 길이 없는 일은 생기지 않는다.
pub(crate) fn check_waypoint(
    world: &World,
    last: ProvinceId,
    to: ProvinceId,
    queued: usize,
) -> Result<(), Reject> {
    if to.index() >= world.provinces.len() {
        return Err(Reject::UnknownProvince);
    }
    if !path::connected(world, last, to) {
        return Err(Reject::NoPath);
    }
    if last != to && queued >= MAX_WAYPOINTS {
        return Err(Reject::PlanFull);
    }
    Ok(())
}

/// 영어 서수: 1st, 2nd, 3rd, 4th, 11th, 21st. 사단과 군단의 이름에 쓴다.
pub fn ordinal(n: usize) -> String {
    let suffix = match (n % 10, n % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    format!("{n}{suffix}")
}

fn register(
    world: &World,
    tick: u64,
    control: &[Option<FactionId>],
    armies: &mut Vec<Army>,
    faction: FactionId,
    order: &Order,
) -> Result<(), Reject> {
    if let Order::Assign { to, .. } = order {
        match to {
            Membership::Independent => {}
            Membership::New => {
                found(world, armies, faction, false).ok_or(Reject::CorpsFull)?;
            }
            Membership::Corps(id) => {
                if armies[own(armies, *id, faction)?].field {
                    return Err(Reject::InvalidFormation);
                }
            }
        }
        return Ok(());
    }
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
                a.waypoints.clear();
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
        Order::MoveArmyNext { destination, .. } => {
            let Some(current) = army.destination else {
                let destination = *destination;
                let start = Order::MoveArmy {
                    army: id,
                    destination,
                };
                return register(world, tick, control, armies, faction, &start);
            };
            let last = army.waypoints.last().copied().unwrap_or(current);
            check_waypoint(world, last, *destination, army.waypoints.len())?;
            if last != *destination {
                armies[i].waypoints.push(*destination);
            }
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
            let slot = found(world, armies, faction, true).ok_or(Reject::InvalidFormation)?;
            attach(armies, i, Some(ArmyId::from_index(slot)));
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
        // 사단의 이동과 짓고 만드는 명령은 여기로 오지 않는다(`Order::organizes`).
        _ => return Err(Reject::Malformed),
    }
    if let Some(j) = armies[i].parent.and_then(ArmyId::index) {
        armies[j].redeploy = true;
    }
    Ok(())
}

/// 상위 명령이 바뀌어도 사단이 독립적으로 받은 경로와 강제 후퇴에는 손대지 않는다.
pub(crate) fn apply(state: &mut State, armies: Vec<Army>, command: &Command) {
    let Command { faction, order } = command;
    // 이 명령으로 새로 집결하기 시작하는 조직.
    let target = match order {
        Order::MoveArmy { army, .. } => Some(*army),
        // 이미 집결 중이면 뒤에 더할 뿐이고 지금 가는 길은 그대로다.
        Order::MoveArmyNext { army, .. } => state
            .army(*army)
            .is_some_and(|a| a.destination.is_none())
            .then_some(*army),
        _ => None,
    };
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
        let rallied = target.is_some() && new.map(|a| a.id) == target;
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
    if let Order::Assign { divisions, to } = order {
        let corps = match to {
            Membership::Independent => None,
            Membership::Corps(id) => Some(*id),
            // 방금 만든 군단: 전에는 없거나 빈 자리였다.
            Membership::New => armies
                .iter()
                .enumerate()
                .find(|(i, a)| {
                    !a.dissolved && !a.field && state.armies.get(*i).is_none_or(|old| old.dissolved)
                })
                .map(|(_, a)| a.id),
        };
        state.armies = armies;
        for &id in divisions {
            if let Some(index) = owned(state, id, *faction) {
                let division = &mut state.divisions[index];
                transfer(&mut state.armies, &state.provinces, division, corps);
            }
        }
        return;
    }
    state.armies = armies;
}

/// 사단을 군단으로 옮긴다(rules.md §9.1). 옛 군단에서 받은 자리는 버리고, 이 틱의 배치가 새
/// 군단의 자리를 준다. 적 칸으로 걷고 있거나 거기서 싸우던 사단은 그 일을 직접 받은 명령처럼
/// 마친 다음에 새 군단을 따른다.
fn transfer(
    armies: &mut [Army],
    provinces: &[ProvinceState],
    d: &mut Division,
    corps: Option<ArmyId>,
) {
    if d.army == corps {
        return;
    }
    for index in [d.army, corps]
        .into_iter()
        .flatten()
        .filter_map(ArmyId::index)
    {
        armies[index].redeploy = true;
    }
    d.army = corps;
    if matches!(
        d.assignment,
        Assignment::Manual | Assignment::Idle | Assignment::Withdraw
    ) {
        return;
    }
    let invading = d.progress > 0
        && d.next_province()
            .is_some_and(|p| provinces[p.index()].controller != Some(d.faction));
    if d.retreating {
        operations::forget(d);
    } else if d.entry.is_some() || invading {
        d.post = None;
        d.assignment = Assignment::Manual;
        d.path.truncate(usize::from(d.progress > 0));
    } else if corps.is_none() {
        operations::stop(d);
    } else {
        // 걷던 길은 남긴다. 새 자리로 가는 첫 걸음이 같으면 진행도가 이어진다.
        d.post = None;
        if d.assignment == Assignment::Recovering {
            d.assignment = Assignment::Rally;
        }
    }
}
