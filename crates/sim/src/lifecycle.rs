//! 병력 배치와 별개로 실제 통제권을 추적하고 선행 작전의 종료를 처리한다.
use crate::{
    Army, ArmyId, Assignment, Division, FactionId, Mission, ProvinceId, ProvinceState, State, Wait,
    World, objectives, operations,
};
use alloc::vec::Vec;

/// 점령마다 이전·이후의 통제권을 모두 사용한다. 같은 틱에 포위가 열렸다 닫혀도 실패한다.
pub(crate) fn capture(
    world: &World,
    armies: &mut [Army],
    provinces: &[ProvinceState],
    divisions: &[Division],
    at: ProvinceId,
    previous: Option<FactionId>,
) {
    if armies.iter().all(|a| a.queue.is_empty()) {
        return;
    }
    let after: Vec<_> = provinces.iter().map(|p| p.controller).collect();
    let mut before = after.clone();
    before[at.index()] = previous;
    for a in armies.iter_mut().filter(|a| !a.queue.is_empty()) {
        retarget(world, a, &before, &after, divisions);
    }
}

/// 견주는 검사만 쓴다: 한 틱의 통제권 변화를 틱의 끝에 한 번에 반영한다. `before`는 틱이 시작할
/// 때의 통제권이다([`crate::Engine::track_at_end_of_tick`]).
#[cfg(feature = "testkit")]
pub(crate) fn track_tick(world: &World, state: &mut State, before: &[Option<FactionId>]) {
    let after: Vec<_> = state.provinces.iter().map(|p| p.controller).collect();
    // 이 틱에 땅을 모두 잃은 진영의 사단은 틱이 끝나기 전에 사라진다. 참모의 뷰에는 이미 없다.
    let leaving = state
        .divisions
        .extract_if(.., |d| !after.contains(&Some(d.faction)));
    let leaving: Vec<_> = leaving.collect();
    if before != after {
        let armies = state.armies.iter_mut();
        for a in armies.filter(|a| !a.queue.is_empty()) {
            retarget(world, a, before, &after, &state.divisions);
        }
    }
    settle(state);
    state.divisions.extend(leaving);
    state.divisions.sort_unstable_by_key(|d| d.id);
}

/// 조직 하나의 모든 작전을 통제권의 변화에 맞게 고친다.
fn retarget(
    world: &World,
    a: &mut Army,
    before: &[Option<FactionId>],
    after: &[Option<FactionId>],
    divisions: &[Division],
) {
    a.redeploy = true;
    for mission in &mut a.queue {
        objectives::update(world, before, after, a.faction, mission, divisions);
    }
    if let Some(Mission::Front(edges)) = a.queue.first() {
        let present = |p: &ProvinceId| edges.binary_search_by_key(p, |e| e.0).is_ok();
        a.pins.retain(|(p, _)| present(p));
        a.sectors.retain(|(p, _)| present(p));
    }
    // 취소된 아군 소탕은 예약 중이라도 제거한다. 선행 임무에는 영향이 없다.
    if matches!(a.queue.last(),Some(Mission::Sweep{territory,..}) if territory.is_empty()) {
        a.remove_order(a.queue.len() - 1);
        if a.queue.is_empty() {
            finish_queue(a);
        }
        a.sweep_lost = true;
    }
}

// 자동 종료는 플레이어가 내린 중지나 이전 실패로 인한 대기를 해제하지 않는다.
fn finish_queue(a: &mut Army) {
    a.running = false;
    a.ready_tick = 0;
    if !a.blocked() {
        a.wait = None;
    }
}

fn advance(a: &mut Army) {
    // 실패한 명령은 한 번만 꺼내고, 사용자가 재개하기 전에는 그 뒤의 실패를 넘기지 않는다.
    if a.wait == Some(Wait::Failed) {
        return;
    }
    while let Some(head) = a.queue.first() {
        let failed = matches!(head, Mission::Breached);
        if !failed && !head.finished() {
            break;
        }
        a.remove_order(0);
        a.pins.clear();
        a.sectors.clear();
        a.redeploy = true;
        if failed {
            a.running = false;
            a.wait = Some(Wait::Failed);
            a.ready_tick = 0;
            break;
        }
        if a.queue.is_empty() {
            finish_queue(a);
        } else if a.running {
            a.wait = None;
        }
    }
}

pub(crate) fn permits(army: &Army, provinces: &[ProvinceState], d: &Division) -> bool {
    let Some(post) = d.post else {
        return false;
    };
    if !army.active() {
        return false;
    }
    if matches!(d.assignment, Assignment::Rally | Assignment::Recovering) {
        return army.destination == Some(post);
    }
    let Some(mission) = army.queue.first() else {
        return false;
    };
    let ours = |p: ProvinceId| provinces[p.index()].controller == Some(army.faction);
    if d.next_province()
        .is_some_and(|q| !ours(q) && (q != post || d.assignment != Assignment::Occupy))
    {
        return false;
    }
    match (d.assignment, mission) {
        (Assignment::Hold, Mission::Front(edges)) => {
            ours(post) && edges.binary_search_by_key(&post, |e| e.0).is_ok()
        }
        (Assignment::Hold, Mission::Occupy(cells)) => {
            ours(post) && cells.binary_search(&post).is_ok()
        }
        (Assignment::Occupy, _) => !ours(post) && mission.targets().binary_search(&post).is_ok(),
        _ => false,
    }
}

/// 군단부터 집결을 끝낸 다음 야전군의 가용 부대를 센다. 막 복귀한 군단도 포함한다.
///
/// 다 모인 조직은 쌓아 둔 다음 집결지로 간다. 없으면 직접 이동이 끝난다.
fn arrivals(state: &mut State) {
    // 판 중에 만든 군단의 번호는 야전군보다 클 수 있다.
    let mut order: Vec<usize> = (0..state.armies.len()).collect();
    order.sort_by_key(|&i| state.armies[i].field);
    for i in order {
        let Some(goal) = state.armies[i].destination else {
            continue;
        };
        let mut any = false;
        let done = state
            .divisions
            .iter()
            .filter(|d| d.is_alive() && !d.retreating && d.assignment != Assignment::Manual)
            .filter(|d| {
                d.army
                    .and_then(ArmyId::index)
                    .and_then(|j| Army::effective(&state.armies, j))
                    .is_some_and(|a| a.id == state.armies[i].id)
            })
            .all(|d| {
                any = true;
                // 목적지에서 아직 싸우고 있으면 닿은 것이 아니다.
                d.location == goal && d.path.is_empty() && d.entry.is_none()
            });
        if !any || !done {
            continue;
        }
        if state.armies[i].waypoints.is_empty() {
            state.armies[i].clear();
            continue;
        }
        let army = &mut state.armies[i];
        let next = army.waypoints.remove(0);
        army.destination = Some(next);
        army.redeploy = true;
        // 후퇴하는 중이라 세지 않은 사단은 회복한 다음에 새 집결지로 따라간다.
        for d in &mut state.divisions {
            let owner = d.army.and_then(ArmyId::index);
            let owner = owner.and_then(|j| Army::effective(&state.armies, j));
            if d.assignment == Assignment::Recovering
                && owner.is_some_and(|a| a.id.index() == Some(i))
            {
                d.post = Some(next);
            }
        }
    }
}

/// 새 명령을 배치하기 전에 종료 조건만 검사한다. 같은 첫 구간을 계속 걷는
/// 사단의 이동 진행도는 배치 단계에서 새 경로를 정한 뒤에 비교한다.
pub(crate) fn advance_orders(state: &mut State) {
    for a in &mut state.armies {
        // 적군의 후퇴가 끝날 때는 통제권 변화가 없어도 완료 조건이 달라진다.
        for mission in &mut a.queue {
            if let Mission::Pocket(area) | Mission::Mainland(area) = mission {
                area.retain(|&p| {
                    state.provinces[p.index()].controller != Some(a.faction)
                        || state.divisions.iter().any(|d| {
                            d.location == p
                                && d.faction != a.faction
                                && d.retreating
                                && d.is_alive()
                        })
                });
            }
        }
        advance(a);
    }
    if state.armies.iter().any(|a| a.destination.is_some()) {
        arrivals(state);
    }
}

/// 통제권이 바뀐 뒤에 종료 조건과, 맡은 자리와 남은 경로가 아직 유효한지 확인한다. 맡은
/// 자리를 잃은 사단은 멈추고, 적 칸에 있었으면 스스로 물러난다.
pub(crate) fn settle(state: &mut State) {
    advance_orders(state);
    for d in &mut state.divisions {
        if matches!(
            d.assignment,
            Assignment::Manual | Assignment::Idle | Assignment::Withdraw
        ) {
            continue;
        }
        let owner = d
            .army
            .and_then(ArmyId::index)
            .and_then(|i| Army::effective(&state.armies, i));
        if !owner.is_some_and(|a| state.tick >= a.ready_tick && permits(a, &state.provinces, d)) {
            // 후퇴하는 동안 집결이 끝났으면 회복 대기만 지운다.
            if d.retreating {
                operations::forget(d);
                continue;
            }
            operations::stop(d);
            if let Some(i) = owner.and_then(|a| a.id.index()) {
                state.armies[i].redeploy = true;
            }
        }
    }
}
