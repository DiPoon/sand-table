//! 보급이 닿는 칸(economy.md §6). 거기서 쉬는 사단은 조직력을 되찾는다.
//!
//! 명령마다 하는 일이 아니라 틱마다 한 번 하는 계산이다. 길을 고르지도, 어디가 더 가까운지 견주지도 않고 이어졌는지만 본다.

use alloc::vec;
use alloc::vec::Vec;

use crate::id::ProvinceId;
use crate::sends::Roads;
use crate::state::ProvinceState;
use crate::world::World;

/// 보급의 근원인가: 생산품이 모이거나 나오는 칸이다. 교전이 없어야 근원 노릇을 하고, 그것은 부르는 쪽이 본다.
///
/// 무엇이 근원인지는 여기서만 정한다. 참모도 이것으로 "길이 끊겼다"를 가린다.
pub fn is_source(hub: u8, factory: u8) -> bool {
    hub > 0 || factory > 0
}

/// 칸마다, 보급이 닿는가: 주인의 열린 칸(교전이 없는 칸)으로만 이어서 [근원](is_source)에 닿는다. 바다는 잇지 않는다.
///
/// 주인마다 따로 훑지 않고 모든 근원에서 한꺼번에 넓힌다. 같은 주인의 칸으로만 넓히므로 섞이지 않는다.
pub(crate) fn supplied(
    world: &World,
    roads: &Roads,
    provinces: &[ProvinceState],
    embattled: &[bool],
) -> Vec<bool> {
    // 열린 칸이면 그 주인. 넓히는 동안 큰 상태를 다시 읽지 않게 옮겨 적는다.
    let open: Vec<_> = provinces
        .iter()
        .zip(embattled)
        .enumerate()
        .map(|(index, (p, embattled))| {
            let passable = world.passable(ProvinceId::from_index(index));
            p.controller.filter(|_| !embattled && passable)
        })
        .collect();
    let mut supplied = vec![false; provinces.len()];
    let mut reached = Vec::new();
    for (index, province) in provinces.iter().enumerate() {
        if open[index].is_some() && is_source(province.hub, province.factory) {
            supplied[index] = true;
            reached.push(ProvinceId::from_index(index));
        }
    }
    while let Some(here) = reached.pop() {
        for &next in roads.neighbours(here) {
            if !supplied[next.index()] && open[next.index()] == open[here.index()] {
                supplied[next.index()] = true;
                reached.push(next);
            }
        }
    }
    supplied
}
