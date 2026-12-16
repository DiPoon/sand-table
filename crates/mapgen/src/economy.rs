//! 도시, 승점, 생산 시설(land-war-plan.md §4의 8번).

use sim::SplitMix64;

use crate::choose::pick;
use crate::map::{Map, Terrain};

/// 수도가 아닌 주가 도시를 가질 확률(100분의 몇).
const URBAN_PERCENT: i64 = 35;
/// 수도의 승점과 더 받는 생산 시설의 레벨.
const CAPITAL_VICTORY_POINTS: u32 = 30;
const CAPITAL_EXTRA_FACTORIES: i64 = 6;
/// 생산 시설의 가장 높은 레벨: 도시의 4에 수도의 몫을 더한 것.
pub(crate) const MAX_FACTORY: u32 = 10;

/// 주마다 주도를 도시로 할지 정하고, 주도에 승점과 생산 시설을 준다. 수도의 주도는 늘 도시다.
pub(crate) fn economy(rng: &mut SplitMix64, map: &mut Map) {
    let mut holds_capital = vec![false; map.states.len()];
    for faction in &map.factions {
        let state = map.provinces[faction.capital].state.expect("수도는 육지다");
        holds_capital[state] = true;
    }
    // 0..n에서 하나를 뽑아 i64로.
    let mut roll = |n: usize| i64::try_from(pick(rng, n)).expect("작은 수");

    for (state, capital_state) in map.states.iter().zip(holds_capital) {
        let urban = capital_state || roll(100) < URBAN_PERCENT;
        let seat = state.capital;
        let (victory_points, factories) = if urban {
            map.provinces[seat].terrain = Terrain::Urban;
            (3 + roll(4), 2 + roll(3))
        } else {
            let values = (1 + roll(2), roll(2));
            // 없어진 기반 시설의 몫이다. 뽑고 버려서, 이어지는 난수와 지도를 전과 같게 둔다.
            roll(2);
            values
        };
        // 없어진 인력의 몫이다(위와 같다).
        for &p in &state.provinces {
            if map.provinces[p].terrain != Terrain::Urban {
                roll(40_000);
            }
        }
        let (victory_points, factories) = if capital_state {
            (CAPITAL_VICTORY_POINTS, factories + CAPITAL_EXTRA_FACTORIES)
        } else {
            let points = u32::try_from(victory_points).expect("작은 양수");
            (points, factories)
        };
        map.provinces[seat].victory_points = victory_points;
        let factory = u32::try_from(factories).expect("작은 양수");
        debug_assert!(factory <= MAX_FACTORY);
        map.provinces[seat].factory = factory;
    }
}
