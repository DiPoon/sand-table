//! 조직력 회복(rules.md §6), 틱의 단계 2.6.

use alloc::vec;

use crate::state::{Division, State};
use crate::world::World;

/// 싸우지 않고 후퇴 중도 아닌 사단은 조직력을 되찾는다. 선 칸에 재고가 있으면 그것을 조금 쓰면서 유닛의
/// 빠르기 그대로, 없으면 느리게다([`crate::EconomyRules::unsupplied_recovery`]).
///
/// 그 칸에서 쉬는 사단 모두의 몫이 있어야 온전히 돌아온다. 하나씩 꺼내면 번호가 작은 사단이 늘 먼저
/// 받는다. 병력은 경제 단계에서 채운다([`crate::economy`]). 바다 위의 사단은 되찾지 못한다.
pub(crate) fn run(world: &World, state: &mut State) {
    let rules = &world.rules.economy;
    let ashore = |d: &Division| !world.is_sea(d.location);
    let resting = |d: &Division| d.is_alive() && !d.retreating && d.role.is_none() && ashore(d);
    let full_gain = |d: &Division| {
        let unit = world.unit_type(d.unit_type);
        let room = i64::from(unit.max_org) - i64::from(d.org);
        unit.org_recovery.min(room)
    };
    // 칸마다, 거기서 쉬는 주인의 사단이 온전히 되찾는 데 드는 양.
    let mut wanted = vec![0_i64; state.provinces.len()];
    let at_home = |d: &Division, state: &State| state.controller(d.location) == Some(d.faction);
    for d in state.divisions.iter().filter(|d| resting(d)) {
        if at_home(d, state) {
            wanted[d.location.index()] += full_gain(d) * rules.org_cost;
        }
    }
    let supplied: alloc::vec::Vec<bool> = state
        .provinces
        .iter()
        .zip(&wanted)
        .map(|(p, &wanted)| p.stock > 0 && p.stock >= wanted)
        .collect();
    for d in &mut state.divisions {
        if !resting(d) {
            continue;
        }
        let gain = full_gain(d);
        let province = &mut state.provinces[d.location.index()];
        let org = if province.controller == Some(d.faction) && supplied[d.location.index()] {
            let cost = gain * rules.org_cost;
            province.stock -= cost;
            d.received += cost;
            state.factions[d.faction.index()].repaired += cost;
            gain
        } else {
            let rate = world.unit_type(d.unit_type).org_recovery * rules.unsupplied_recovery;
            // 한 틱의 몫이 1로 나누어떨어지지 않아도, 여러 틱을 더하면 빠르기가 맞는다.
            let by = |tick: u64| i64::try_from(tick).expect("틱은 i64에 들어간다") * rate / 1000;
            gain.min(by(state.tick) - by(state.tick - 1))
        };
        d.org += i32::try_from(org).expect("조직력은 max_org(i32)를 넘지 않는다");
    }
}
