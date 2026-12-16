//! 조직력 회복(rules.md §6), 틱의 단계 2.6.

use crate::state::State;
use crate::world::World;

/// 싸우지 않고 후퇴 중도 아닌 사단은, 가동 중인 아군 허브가 닿으면 조직력을 되찾는다. 허브의
/// 재고나 남은 분배 능력은 보지 않고, 멀다고 느려지지도 않는다. 병력은 경제 단계에서 채운다
/// ([`crate::economy`]).
pub(crate) fn run(world: &World, state: &mut State) {
    for division in &mut state.divisions {
        let resting = division.is_alive()
            && !division.retreating
            && division.role.is_none()
            && division.supply > 0;
        if !resting {
            continue;
        }
        let unit = world.unit_type(division.unit_type);
        let org = i64::from(division.org) + unit.org_recovery;
        let org = org.min(i64::from(unit.max_org));
        division.org = i32::try_from(org).expect("조직력은 max_org(i32)를 넘지 않는다");
    }
}
