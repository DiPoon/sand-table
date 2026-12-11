//! 증원(m2-plan.md §6.7), 틱의 단계 2.7(일일 처리).
//!
//! 하루에 한 번, 잃은 인력과 장비를 진영의 인력 풀과 장비 비축에서 채운다. 보급이 닿는
//! 사단만 받고, 보급이 나쁠수록 느리게 받는다. 풀과 비축에서 사단으로 옮기기만 하므로 진영의
//! (사단들의 합 + 풀)은 바뀌지 않는다.

use crate::state::State;
use crate::world::World;

/// 하루의 틱 수. 일일 처리는 틱 번호가 이것의 배수일 때 돈다(첫 번째는 틱 24다).
pub(crate) const TICKS_PER_DAY: u64 = 24;

/// 이 틱이 날이 바뀌는 틱인가.
pub(crate) fn is_new_day(tick: u64) -> bool {
    tick.is_multiple_of(TICKS_PER_DAY)
}

/// 사단을 번호 순으로 돌며 증원한다. 살아 있고 보급이 0보다 큰 사단만 받는다. 전투 중이거나
/// 후퇴 중인 사단도 받는다. 풀이나 비축이 모자라면 번호가 작은 사단이 먼저 받는다.
///
/// ```text
/// 인력:    want = 정원 − 인력
///          cap  = 정원 × manpower_rate / 1000 × supply / 1000
///          give = min(want, cap, 풀)
/// 장비 k:  want = 정원[k] − 장비[k]                       (장비 종류 번호 순)
///          cap  = 정원[k] × equipment_rate / 1000 × supply / 1000
///          give = min(want, cap, 비축[k])
/// ```
///
/// 식은 왼쪽부터 차례로 곱하고 나누며, 나눗셈은 버림이다. 모두 포인트로 센다.
pub(crate) fn run(world: &World, state: &mut State) {
    let rules = &world.rules;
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
        let unit = world.unit_type(division.unit_type);
        let supply = i64::from(division.supply);
        let faction = &mut factions[division.faction.index()];

        let need = unit.manpower_points();
        let cap = need * rules.manpower_rate / 1000 * supply / 1000;
        let give = (need - division.manpower).min(cap).min(faction.manpower);
        division.manpower += give;
        faction.manpower -= give;

        for (kind, (have, store)) in division
            .equipment
            .iter_mut()
            .zip(&mut faction.stockpile)
            .enumerate()
        {
            let need = unit.equipment_points(kind);
            let cap = need * rules.equipment_rate / 1000 * supply / 1000;
            let give = (need - *have).min(cap).min(*store);
            *have += give;
            *store -= give;
        }
    }
}
