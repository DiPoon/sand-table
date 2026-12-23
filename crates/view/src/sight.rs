//! 시야: 진영에게 보이는 프로빈스(rules.md §7).

use alloc::vec;
use alloc::vec::Vec;

use sim::{FactionId, ProvinceId, State, World};

/// 진영 `faction`에게 보이는 프로빈스. 프로빈스 번호로 찾는 `Vec`이다.
///
/// 보이는 곳 = 그 진영이 통제하는 프로빈스 ∪ 그 진영의 사단이 있는 프로빈스 ∪ 거기서
/// `vision_range`칸 안의 프로빈스. 바다도 한 칸으로 센다: 해안에서 앞바다가, 배에서 해안이 보인다.
pub fn visible(world: &World, state: &State, faction: FactionId) -> Vec<bool> {
    let mut seen = vec![false; world.provinces.len()];
    // 이번 바퀴에 새로 보이게 된 프로빈스. 다음 바퀴는 이 프로빈스들의 이웃만 본다.
    let mut frontier = Vec::new();
    let mut mark = |province: ProvinceId, frontier: &mut Vec<ProvinceId>| {
        if !seen[province.index()] {
            seen[province.index()] = true;
            frontier.push(province);
        }
    };

    for (index, province) in state.provinces.iter().enumerate() {
        if province.controller == Some(faction) {
            mark(ProvinceId::from_index(index), &mut frontier);
        }
    }
    for division in &state.divisions {
        if division.faction == faction {
            mark(division.location, &mut frontier);
        }
    }
    for _ in 0..world.rules.vision_range {
        // 지난 바퀴의 목록을 꺼내고 빈 목록으로 다음 바퀴를 모은다.
        let current = core::mem::take(&mut frontier);
        for province in current {
            let sim::Province { edges, lanes, .. } = world.province(province);
            for edge in edges {
                mark(edge.to, &mut frontier);
            }
            for lane in lanes {
                mark(lane.to, &mut frontier);
            }
        }
    }
    seen
}
