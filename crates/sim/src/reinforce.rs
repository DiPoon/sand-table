//! 증원(m2-plan.md §6.7), 틱의 단계 2.7(일일 처리).
//!
//! 하루에 한 번, 사단이 잃은 병력을 진영의 예비 병력에서 채운다. 보급이 닿는 사단만 받고,
//! 보급이 나쁠수록 느리게 받는다. 예비 병력에서 사단으로 옮기기만 하므로 진영의
//! (사단들의 병력 합 + 예비 병력)은 바뀌지 않는다.

use crate::state::State;
use crate::world::World;

/// 하루의 틱 수. 일일 처리는 틱 번호가 이것의 배수일 때 돈다(첫 번째는 틱 24다).
pub(crate) const TICKS_PER_DAY: u64 = 24;

/// 이 틱이 날이 바뀌는 틱인가.
pub(crate) fn is_new_day(tick: u64) -> bool {
    tick.is_multiple_of(TICKS_PER_DAY)
}

/// 사단을 번호 순으로 돌며 증원한다. 살아 있고 보급이 0보다 큰 사단만 받는다. 전투 중이거나
/// 후퇴 중인 사단도 받는다. 예비 병력이 모자라면 번호가 작은 사단이 먼저 받는다.
///
/// ```text
/// want = max_strength − strength
/// cap  = max_strength × reinforce_rate × supply / 1_000_000
/// give = min(want, cap, 예비 병력)
/// ```
///
/// 곱한 뒤 한 번 나누고, 나눗셈은 버림이다. 곱은 10^9 × 10^3 × 10^3 = 10^15까지라 `i64` 안이다.
pub(crate) fn run(world: &World, state: &mut State) {
    let rate = world.rules.reinforce_rate;
    // 사단 목록과 진영 목록을 따로 빌린다. 한 사단을 고치면서 그 진영의 풀을 고쳐야 한다.
    let State {
        divisions,
        factions,
        ..
    } = state;
    for division in divisions.iter_mut() {
        if !division.is_alive() || division.supply <= 0 {
            continue;
        }
        let max = i64::from(world.unit_type(division.unit_type).max_strength);
        let faction = &mut factions[division.faction.index()];
        let cap = max * rate * i64::from(division.supply) / 1_000_000;
        let give = (max - i64::from(division.strength))
            .min(cap)
            .min(faction.reserve);
        // 병력은 최대 병력(i32)을 넘지 않으므로 더한 값도 i32에 들어간다.
        division.strength += i32::try_from(give).expect("채우는 병력은 최대 병력보다 작다");
        faction.reserve -= give;
    }
}
