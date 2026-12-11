//! 도시, 승점, 공업, 인력, 기반 시설(land-war-plan.md §4의 8번).

use sim::SplitMix64;

use crate::choose::pick;
use crate::map::{Map, Terrain};

/// 수도가 아닌 주가 도시를 가질 확률(100분의 몇).
const URBAN_PERCENT: i64 = 35;
/// 수도의 승점과 더 받는 공장.
const CAPITAL_VICTORY_POINTS: u32 = 30;
const CAPITAL_EXTRA_FACTORIES: i64 = 6;

/// 주마다 주도를 도시로 할지 정하고, 승점, 공장, 인력, 기반 시설을 준다. 수도의 주도는
/// 늘 도시다.
pub(crate) fn economy(rng: &mut SplitMix64, map: &mut Map) {
    let mut holds_capital = vec![false; map.states.len()];
    for faction in &map.factions {
        let state = map.provinces[faction.capital].state.expect("수도는 육지다");
        holds_capital[state] = true;
    }
    // 0..n에서 하나를 뽑아 i64로.
    let mut roll = |n: usize| i64::try_from(pick(rng, n)).expect("작은 수");

    for s in 0..map.states.len() {
        let capital_state = holds_capital[s];
        let urban = capital_state || roll(100) < URBAN_PERCENT;
        let seat = map.states[s].capital;
        let (victory_points, factories, infrastructure) = if urban {
            map.provinces[seat].terrain = Terrain::Urban;
            (3 + roll(4), 2 + roll(3), 4)
        } else {
            (1 + roll(2), roll(2), 2 + roll(2))
        };
        let mut manpower = 0;
        let mut rough = 0;
        for &p in &map.states[s].provinces {
            let terrain = map.provinces[p].terrain;
            if matches!(terrain, Terrain::Mountain | Terrain::Hills | Terrain::Marsh) {
                rough += 1;
            }
            manpower += if terrain == Terrain::Urban {
                300_000
            } else {
                40_000 + roll(40_000)
            };
        }
        let state = &mut map.states[s];
        state.manpower = manpower;
        state.factories = factories;
        // 거친 땅이 5분의 2를 넘는 시골 주는 기반 시설이 가장 낮다.
        state.infrastructure = if !urban && rough * 5 > state.provinces.len() * 2 {
            1
        } else {
            infrastructure
        };
        map.provinces[seat].victory_points = u32::try_from(victory_points).expect("작은 양수");
        if capital_state {
            map.provinces[seat].victory_points = CAPITAL_VICTORY_POINTS;
            map.states[s].factories += CAPITAL_EXTRA_FACTORIES;
        }
    }
}
