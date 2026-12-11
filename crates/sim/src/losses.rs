//! 병력 피해가 인력과 장비를 줄이는 규칙(m2-plan.md §6.4).
//!
//! 전투(`combat.rs`)와 보급 0의 소모(`supply.rs`)는 피해를 병력(HP) 단위로 계산한다. 병력은
//! 상태에 없고 인력과 장비에서 계산하는 값이라([`Division::strength`]), 피해는 인력과 장비를
//! 줄이는 것으로 적용한다. 두 곳이 모두 이 파일의 [`take`]를 부른다.

use crate::occupancy::Occupancy;
use crate::state::Division;
use crate::world::World;

/// 사단에 병력 피해 `damage`(HP)를 준다. 인력이 0이 되면 소멸한다.
///
/// ```text
/// D            = min(D, max_strength)
/// manpower     −= 인력 정원 × D / max_strength
/// equipment[k] −= 장비 정원[k] × D × equipment_loss / (max_strength × 1000)    (장비 종류 번호 순)
/// ```
///
/// 둘 다 0 아래로 내려가지 않는다. 인력 정원(포인트)은 최대 병력의 배수라(로더가 지킨다)
/// 병력 피해 1은 인력을 정확히 정해진 만큼 줄이고, 증원이 없으면 계산한 병력은 "최대 병력 −
/// 받은 피해"와 같다.
///
/// 소멸은 [`Occupancy::kill`]이 한다. 인력에 0만 넣으면 프로빈스의 점유 수가 틀어진다.
pub(crate) fn take(world: &World, occupancy: &mut Occupancy, division: &mut Division, damage: i64) {
    let unit = world.unit_type(division.unit_type);
    let max = i64::from(unit.max_strength);
    // 자르지 않으면 큰 피해에서 아래의 곱이 i64를 넘는다.
    let damage = damage.min(max);
    let loss = world.rules.equipment_loss;
    for (kind, equipment) in division.equipment.iter_mut().enumerate() {
        let lost = unit.equipment_points(kind) * damage * loss / (max * 1000);
        *equipment = (*equipment - lost).max(0);
    }
    let lost = unit.manpower_points() * damage / max;
    if division.manpower <= lost {
        occupancy.kill(division);
    } else {
        division.manpower -= lost;
    }
}
