//! 이동(rules.md §1), 틱의 단계 2.3의 앞.
//!
//! 사단은 틱마다 진행도를 쌓고, 진행도가 간선 비용에 닿으면 다음 프로빈스로 옮긴다. 거기에
//! 적이 있어도 들어간다. 적 칸에 들어간 사단을 공격자로 묶는 일은 전투 단계가 하고, 빈 칸의
//! 주인을 바꾸는 일은 [`crate::occupation`]이 한다. 이동 명령이 곧 공격인 셈이다.
//!
//! 나설 수 있는지는 **걷기 시작할 때 한 번만** 본다([`may_set_out`]). 걷는 사이에 조직력이
//! 떨어지거나 적이 다음 프로빈스에 들어와도 걸음은 이어진다.
//!
//! 모든 사단이 틱을 시작할 때의 전황으로 움직이고 통제권은 모두 움직인 뒤에 바뀐다. 그래서
//! 사단을 처리하는 순서가 결과에 닿지 않는다.

use alloc::vec::Vec;

use crate::combat;
use crate::id::{ArmyId, ProvinceId};
use crate::occupancy::Occupancy;
use crate::path::Pathfinder;
use crate::precedence::{self, Claims};
use crate::retreat;
use crate::state::{Army, Assignment, Division, Entry, ProvinceState, State};
use crate::world::World;

/// 모든 사단을 한 틱만큼 움직인다.
pub(crate) fn run(world: &World, state: &mut State, occupancy: &mut Occupancy) {
    // `state`를 필드별로 나눠 빌린다. 사단 하나를 고치는(`&mut`) 동안 프로빈스 목록을
    // 읽어야(`&`) 하는데, `state` 전체를 두 번 빌릴 수는 없지만 서로 다른 필드는 된다.
    let State {
        tick,
        seed,
        provinces,
        divisions,
        armies,
        ..
    } = state;

    plan_withdrawals(world, provinces, occupancy, divisions);
    // 물러날 곳은 아무도 움직이기 전의 전황으로 모두 정한다.
    for division in divisions.iter_mut().filter(|d| d.is_alive()) {
        check_retreat(world, provinces, occupancy, division);
    }
    let waiting = waiting(world, *seed, *tick, provinces, divisions);

    for (division, waiting) in divisions.iter_mut().zip(waiting) {
        let Some(next) = division.next_province() else {
            continue;
        };
        if !division.is_alive() || waiting {
            continue;
        }
        let need = world
            .edge_cost(division.location, next)
            .expect("경로는 이웃한, 들어갈 수 있는 프로빈스로만 이어진다");
        let speed = world.unit_type(division.unit_type).speed;
        division.progress = (division.progress + speed * 1000).min(need);
        if division.progress == need {
            arrive(*tick, provinces, occupancy, armies, division, next);
        }
    }
}

/// 직접 받은 명령을 마친 사단을 쌓아 둔 다음 목적지로 보낸다(rules.md §1). 길은 지금의 통제권으로
/// 찾는다. 땅으로 이어진 곳만 쌓이므로 길은 늘 있다.
pub(crate) fn start_next(world: &World, state: &mut State, pathfinder: &mut Pathfinder) {
    let State {
        provinces,
        divisions,
        armies,
        ..
    } = state;
    for d in divisions.iter_mut() {
        while !d.waypoints.is_empty() && d.path.is_empty() && d.entry.is_none() {
            let to = d.waypoints.remove(0);
            if let Some(path) = pathfinder.find_direct(world, provinces, d.faction, d.location, to)
            {
                crate::engine::apply_move(d, path);
            }
            // 이미 와 있는 곳이면 건너뛴다. 남은 곳이 없으면 명령을 마친 것이다.
            finish_orders(armies, d);
        }
    }
}

/// 적 칸에서 스스로 물러나는 사단([`Assignment::Withdraw`])의 길을 정한다. 떠나온 칸이 아직
/// 아군 땅이면 그리로 가고, 빼앗겼으면 후퇴와 같은 규칙으로 고른다. 갈 곳이 없으면 생길
/// 때까지 그 자리에서 싸운다.
fn plan_withdrawals(
    world: &World,
    provinces: &[ProvinceState],
    occupancy: &Occupancy,
    divisions: &mut [Division],
) {
    for division in divisions {
        if division.assignment != Assignment::Withdraw {
            continue;
        }
        let faction = division.faction;
        let ours = |p: &ProvinceId| provinces[p.index()].controller == Some(faction);
        if division.next_province().as_ref().is_some_and(ours) {
            continue;
        }
        let home = division
            .entry
            .map(|entry| entry.from)
            .filter(ours)
            .or_else(|| retreat::target(world, provinces, occupancy, division));
        crate::engine::apply_move(division, home.into_iter().collect());
    }
}

/// 후퇴하는 사단은 가는 도중에 목적지가 조건을 잃으면 다시 고르고, 없으면 소멸한다.
fn check_retreat(
    world: &World,
    provinces: &[ProvinceState],
    occupancy: &mut Occupancy,
    division: &mut Division,
) {
    let safe = |p| retreat::is_safe(provinces, occupancy, division, p);
    if !division.retreating || division.next_province().is_some_and(safe) {
        return;
    }
    match retreat::target(world, provinces, occupancy, division) {
        Some(target) => {
            division.path.clear();
            division.path.push_back(target);
            division.progress = 0;
        }
        None => occupancy.kill(division),
    }
}

/// 이번 틱에 걷지 않고 기다리는 사단. 이미 걷고 있는 사단은 늘 이어 가고, 새로 나서는
/// 사단은 우선권 순으로 하나씩 변을 차지한다.
fn waiting(
    world: &World,
    seed: u64,
    tick: u64,
    provinces: &[ProvinceState],
    divisions: &[Division],
) -> Vec<bool> {
    let mut claims = Claims::of(divisions);
    let mut waiting = alloc::vec![false; divisions.len()];
    let mut starting = Vec::new();
    for (index, d) in divisions.iter().enumerate() {
        if d.retreating || d.progress > 0 || d.path.is_empty() {
            continue;
        }
        waiting[index] = true;
        if may_set_out(world, provinces, d) {
            starting.push((precedence::rank(world, seed, tick, d), index));
        }
    }
    starting.sort_unstable();
    for (_, index) in starting {
        let d = &divisions[index];
        if !claims.oppose(d) {
            claims.take(d);
            waiting[index] = false;
        }
    }
    waiting
}

/// 서 있는 사단이 다음 프로빈스로 걷기 시작할 수 있는가. 아군 땅으로는 언제나 나선다.
/// 적지로 나서려면 나아갈 조직력이 있어야 하고(rules.md §2), 지금 있는 칸이 아군 땅이어야
/// 한다. 적 칸에서 싸우는 동안에는 이겨야 더 깊이 간다.
fn may_set_out(world: &World, provinces: &[ProvinceState], division: &Division) -> bool {
    let ours = |p: ProvinceId| provinces[p.index()].controller == Some(division.faction);
    division.next_province().is_some_and(|next| {
        ours(next) || (ours(division.location) && combat::is_fit(world, division))
    })
}

/// 아군 칸에 서서 적지를 앞에 두고, 들어갈 조직력이 차기를 기다리는가.
pub(crate) fn is_held_back(
    world: &World,
    provinces: &[ProvinceState],
    division: &Division,
) -> bool {
    let ours = |p: ProvinceId| provinces[p.index()].controller == Some(division.faction);
    !division.retreating
        && division.progress == 0
        && ours(division.location)
        && division.next_province().is_some_and(|next| !ours(next))
        && !combat::is_fit(world, division)
}

/// 사단이 다음 프로빈스에 닿았다.
fn arrive(
    tick: u64,
    provinces: &[ProvinceState],
    occupancy: &mut Occupancy,
    armies: &mut [Army],
    division: &mut Division,
    next: ProvinceId,
) {
    // 후퇴 중인 사단은 점유에 세지 않으므로 떠날 때도 빼지 않는다.
    if !division.retreating {
        occupancy.leave(division.location, division.faction);
    }
    let from = division.location;
    division.location = next;
    division.path.pop_front();
    division.progress = 0;
    division.role = None;
    let hostile = provinces[next.index()].controller != Some(division.faction);
    division.entry = hostile.then_some(Entry { from, tick });
    // 후퇴의 길은 한 칸이다.
    let retreated = core::mem::take(&mut division.retreating);
    occupancy.enter(next, division.faction);
    if retreated {
        rejoin(armies, division);
    } else {
        finish_orders(armies, division);
    }
}

/// 직접 이동이나 물러나기를 마쳤으면 다음 틱부터 군단의 배치 대상에 다시 들어간다. 적 칸에
/// 닿은 직접 명령은 그 칸을 차지할 때까지 끝나지 않는다.
pub(crate) fn finish_orders(armies: &mut [Army], division: &mut Division) {
    let ordered = matches!(
        division.assignment,
        Assignment::Manual | Assignment::Withdraw
    );
    let done = division.path.is_empty() && division.waypoints.is_empty();
    if ordered && done && division.entry.is_none() {
        rejoin(armies, division);
    }
}

/// 군단의 배치 대상에 다시 넣는다. 집결 중에 끊긴 공격의 회복 대기는 남긴다.
fn rejoin(armies: &mut [Army], division: &mut Division) {
    if division.assignment != Assignment::Recovering {
        division.assignment = Assignment::Idle;
        division.post = None;
    }
    if let Some(index) = division.army.and_then(ArmyId::index) {
        armies[index].redeploy = true;
    }
}
