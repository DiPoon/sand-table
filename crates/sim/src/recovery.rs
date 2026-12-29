//! 조직력 회복(rules.md §6), 틱의 단계 2.6.

use crate::economy;
use crate::naval::{self, Waters};
use crate::occupancy::Occupancy;
use crate::reach;
use crate::sends::Roads;
use crate::state::State;
use crate::world::World;

/// 싸우지 않고 후퇴 중도 아닌 사단은 보급이 닿는 칸([`reach::supplied`])에 있으면 유닛의 빠르기 그대로 조직력을
/// 되찾는다. 끊긴 칸에서는 돌아오지 않는다. 선 칸의 재고는 보지 않고 쓰지도 않는다: 재고는 병력을 채운다
/// ([`crate::economy`]).
///
/// 바다 위의 사단은 되찾지 못하고, 군함은 자기 항구 앞에서만 되찾는다([`naval::depot`]).
pub(crate) fn run(world: &World, state: &mut State, occupancy: &Occupancy, roads: &Roads) {
    let embattled = economy::embattled(&state.provinces, occupancy);
    let supplied = reach::supplied(world, roads, &state.provinces, &embattled);
    let waters = Waters::of(world, &state.divisions);
    for d in &mut state.divisions {
        if !d.is_alive() || d.retreating || d.role.is_some() {
            continue;
        }
        let depot = naval::depot(world, &state.provinces, occupancy, &waters, d);
        if depot.is_some_and(|at| supplied[at.index()]) {
            let unit = world.unit_type(d.unit_type);
            let gain = i64::from(unit.max_org - d.org).min(unit.org_recovery);
            d.org += i32::try_from(gain).expect("조직력은 max_org(i32)를 넘지 않는다");
        }
    }
}
