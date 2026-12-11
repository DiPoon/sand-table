//! 회복(rules.md §6), 틱의 단계 2.6.

use crate::state::State;
use crate::world::World;

/// 전투에 참가하지 않았고 후퇴 중도 아닌 사단의 조직력을 보급에 비례해 되찾게 한다.
/// 병력은 여기서 회복하지 않는다. 인력과 장비는 날이 바뀔 때 증원으로 채운다(`reinforce.rs`).
pub(crate) fn run(world: &World, state: &mut State) {
    for division in &mut state.divisions {
        let resting = division.is_alive()
            && !division.retreating
            && division.attack_role.is_none()
            && division.defense_role.is_none();
        if !resting {
            continue;
        }
        let unit = world.unit_type(division.unit_type);
        let org = i64::from(division.org) + unit.org_recovery * i64::from(division.supply) / 1000;
        let org = org.min(i64::from(unit.max_org));
        division.org = i32::try_from(org).expect("조직력은 max_org(i32)를 넘지 않는다");
    }
}
