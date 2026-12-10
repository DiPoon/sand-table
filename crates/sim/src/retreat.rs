//! 후퇴 목적지 고르기(rules.md §3).
//!
//! 전투에서 조직력이 바닥난 방어 측이 물러날 곳을 고를 때, 그리고 후퇴하는 도중에
//! 목적지가 조건을 잃어 다시 고를 때 쓴다.

use crate::id::ProvinceId;
use crate::occupancy::Occupancy;
use crate::state::{Division, ProvinceState};
use crate::world::World;

/// 사단이 물러날 수 있는 이웃 프로빈스 가운데 간선 비용이 가장 작은 곳. 비용이 같으면
/// 번호가 작은 곳. 없으면 `None`이고, 그러면 사단은 포위되어 소멸한다.
///
/// 물러날 수 있는 곳: 들어갈 수 있고, 자기 진영이 통제하고, 후퇴 중이 아닌 적이 없다.
pub(crate) fn target(
    world: &World,
    provinces: &[ProvinceState],
    occupancy: &Occupancy,
    division: &Division,
) -> Option<ProvinceId> {
    world
        .province(division.location)
        .edges
        .iter()
        .filter(|edge| is_safe(provinces, occupancy, division, edge.to))
        .filter_map(|edge| Some((world.cost_into(edge)?, edge.to)))
        // 튜플은 앞 원소부터 비교하므로 (비용, 번호)가 가장 작은 것을 고른다.
        .min()
        .map(|(_, to)| to)
}

/// 프로빈스가 아직 물러날 수 있는 곳인가: 자기 진영이 통제하고 적이 없다.
/// 들어갈 수 있는지는 보지 않는다(이미 고른 목적지는 들어갈 수 있는 곳이다).
pub(crate) fn is_safe(
    provinces: &[ProvinceState],
    occupancy: &Occupancy,
    division: &Division,
    province: ProvinceId,
) -> bool {
    provinces[province.index()].controller == Some(division.faction)
        && !occupancy.hostile_to(province, division.faction)
}
