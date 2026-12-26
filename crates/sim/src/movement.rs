//! 이동(rules.md §1), 틱의 단계 2.3의 앞.
//!
//! 사단은 틱마다 진행도를 쌓고, 진행도가 간선 비용에 닿으면 다음 프로빈스로 옮긴다. 거기에
//! 적이 있어도 들어간다. 적 칸에 들어간 사단을 공격자로 묶는 일은 전투 단계가 하고, 빈 칸의
//! 주인을 바꾸는 일은 [`crate::occupation`]이 한다. 이동 명령이 곧 공격인 셈이다.
//!
//! 나설 수 있는지는 **걷기 시작할 때 한 번만** 본다([`may_set_out`]). 걷는 사이에 조직력이
//! 떨어지거나 적이 다음 프로빈스에 들어와도 걸음은 이어진다. 바다에서 남의 땅에 내릴 때만 발을 딛는 순간에 한 번 더
//! 본다([`cannot_land`]).
//!
//! 바다는 바닷길([`crate::Lane`])로 간다. 두 끝 가운데 하나라도 바다인 걸음은 어느 사단이나 같은 빠르기이고,
//! 바다로는 언제나 나선다. 바다에서는 적과 마주쳐도 서로 지나친다(rules.md §11).
//!
//! 모든 사단이 틱을 시작할 때의 전황으로 움직이고 통제권은 모두 움직인 뒤에 바뀐다. 그래서
//! 사단을 처리하는 순서가 결과에 닿지 않는다.

use alloc::vec::Vec;

use crate::combat;
use crate::id::ProvinceId;
use crate::naval::Waters;
use crate::occupancy::Occupancy;
use crate::precedence::{self, Claims};
use crate::retreat;
use crate::state::{Division, Entry, ProvinceState, State};
use crate::world::World;

/// 모든 사단을 한 틱만큼 움직인다. 땅을 떠나 바다로 나간 사단이 있으면 참이다.
pub(crate) fn run(world: &World, state: &mut State, occupancy: &mut Occupancy) -> bool {
    // `state`를 필드별로 나눠 빌린다. 사단 하나를 고치는(`&mut`) 동안 프로빈스 목록을
    // 읽어야(`&`) 하는데, `state` 전체를 두 번 빌릴 수는 없지만 서로 다른 필드는 된다.
    let State {
        tick,
        seed,
        provinces,
        divisions,
        ..
    } = state;

    let waters = Waters::of(world, divisions);
    // 물러날 곳은 아무도 움직이기 전의 전황으로 모두 정한다.
    for division in divisions.iter_mut().filter(|d| d.is_alive()) {
        check_retreat(world, provinces, occupancy, &waters, division);
    }
    let waiting = waiting(world, *seed, *tick, provinces, divisions);

    let mut embarked = false;
    for (division, waiting) in divisions.iter_mut().zip(waiting) {
        let Some(next) = division.next_province() else {
            continue;
        };
        if !division.is_alive() || waiting {
            continue;
        }
        let step = world
            .step(division.location, next)
            .expect("경로는 이웃한, 갈 수 있는 프로빈스로만 이어진다");
        let unit = world.unit_type(division.unit_type);
        let speed = match step.by_ship && !unit.naval {
            true => world.rules.naval.transport_speed,
            false => unit.speed,
        };
        division.progress = (division.progress + speed * 1000).min(step.cost);
        // 배에서 맞아 지친 사단은 남의 해안에 발을 딛지 못한다. 그 바다에 선다.
        if division.progress == step.cost && cannot_land(world, provinces, division, next) {
            division.progress = 0;
        } else if division.progress == step.cost {
            embarked |= world.is_sea(next) && !world.is_sea(division.location);
            arrive(world, *tick, provinces, occupancy, division, next);
        }
    }
    embarked
}

/// 후퇴하는 사단은 가는 도중에 목적지가 조건을 잃으면 다시 고르고, 없으면 소멸한다.
fn check_retreat(
    world: &World,
    provinces: &[ProvinceState],
    occupancy: &mut Occupancy,
    waters: &Waters,
    division: &mut Division,
) {
    let safe = |p| retreat::is_safe(world, provinces, occupancy, division, p);
    if !division.retreating || division.next_province().is_some_and(safe) {
        return;
    }
    match retreat::target(world, provinces, occupancy, waters, division) {
        Some(refuge) => retreat::set_out(world, occupancy, division, refuge),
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
    let mut claims = Claims::of(world, divisions);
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
            claims.take(world, d);
            waiting[index] = false;
        }
    }
    waiting
}

/// 서 있는 사단이 다음 프로빈스로 걷기 시작할 수 있는가. 아군 땅과 바다로는 언제나 나선다.
/// 적지로 나서려면 나아갈 조직력이 있어야 하고(rules.md §2), 지금 있는 칸이 아군 땅이거나 바다여야
/// 한다. 적 칸에서 싸우는 동안에는 이겨야 더 깊이 간다.
fn may_set_out(world: &World, provinces: &[ProvinceState], division: &Division) -> bool {
    let free = |p| is_free(world, provinces, division, p);
    division.next_province().is_some_and(|next| {
        free(next) || (free(division.location) && combat::is_fit(world, division))
    })
}

/// 바다에서 남의 땅으로 내리려는데 나아갈 조직력이 없는가. 땅에서는 떠날 때 한 번만 보지만, 배에 탄 사단은 싸우지 못한 채
/// 맞기만 하므로 내릴 때 다시 본다. 그러지 않으면 해안 앞의 군함이 빈 해안을 지키지 못한다.
fn cannot_land(
    world: &World,
    provinces: &[ProvinceState],
    division: &Division,
    next: ProvinceId,
) -> bool {
    world.is_sea(division.location)
        && !is_free(world, provinces, division, next)
        && !combat::is_fit(world, division)
}

/// 싸우지 않고 드나드는 칸인가: 아군 땅이거나 바다다.
fn is_free(
    world: &World,
    provinces: &[ProvinceState],
    division: &Division,
    province: ProvinceId,
) -> bool {
    provinces[province.index()].controller == Some(division.faction) || world.is_sea(province)
}

/// 아군 칸이나 바다에서 적지를 앞에 두고, 들어갈 조직력이 차기를 기다리는가.
pub(crate) fn is_held_back(
    world: &World,
    provinces: &[ProvinceState],
    division: &Division,
) -> bool {
    let free = |p| is_free(world, provinces, division, p);
    !division.retreating
        && division.progress == 0
        && free(division.location)
        && division.next_province().is_some_and(|next| !free(next))
        && !combat::is_fit(world, division)
}

/// 사단이 다음 프로빈스에 닿았다.
fn arrive(
    world: &World,
    tick: u64,
    provinces: &[ProvinceState],
    occupancy: &mut Occupancy,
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
    // 바다에는 주인이 없어 싸워서 차지할 것도 없다.
    let hostile = !is_free(world, provinces, division, next);
    division.entry = hostile.then_some(Entry { from, tick });
    // 후퇴의 길은 한 칸이다.
    division.retreating = false;
    occupancy.enter(next, division.faction);
}
