//! 도시와 생산 시설(land-war-plan.md §4의 8번).

use sim::SplitMix64;

use crate::choose::pick;
use crate::map::{Map, Terrain};

/// 중심 도시가 없는 주가 도시를 가질 확률(100분의 몇).
const URBAN_PERCENT: i64 = 35;
/// 중심 도시가 더 받는 생산 시설의 레벨.
const CENTER_EXTRA_FACTORIES: i64 = 6;
/// 생산 시설의 가장 높은 레벨: 도시의 4에 중심 도시의 몫을 더한 것.
pub(crate) const MAX_FACTORY: u32 = 10;

/// 주마다 주도를 도시로 할지 정하고, 주도에 생산 시설을 준다. 중심 도시가 있는 주의 주도는
/// 늘 도시다.
pub(crate) fn economy(rng: &mut SplitMix64, map: &mut Map) {
    let mut holds_center = vec![false; map.states.len()];
    for faction in &map.factions {
        let state = map.provinces[faction.center]
            .state
            .expect("중심 도시는 육지다");
        holds_center[state] = true;
    }
    // 0..n에서 하나를 뽑아 i64로.
    let mut roll = |n: usize| i64::try_from(pick(rng, n)).expect("작은 수");

    for (state, central) in map.states.iter().zip(holds_center) {
        let urban = central || roll(100) < URBAN_PERCENT;
        let seat = state.capital;
        // 없어진 승점과 기반 시설과 인력의 몫도 뽑고 버려서, 이어지는 난수와 지도를 전과 같게 둔다.
        let factories = if urban {
            map.provinces[seat].terrain = Terrain::Urban;
            roll(4);
            2 + roll(3)
        } else {
            roll(2);
            let factories = roll(2);
            roll(2);
            factories
        };
        for &p in &state.provinces {
            if map.provinces[p].terrain != Terrain::Urban {
                roll(40_000);
            }
        }
        let factories = factories + if central { CENTER_EXTRA_FACTORIES } else { 0 };
        let factory = u32::try_from(factories).expect("작은 양수");
        debug_assert!(factory <= MAX_FACTORY);
        map.provinces[seat].factory = factory;
    }
}
