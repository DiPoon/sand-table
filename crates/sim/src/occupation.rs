//! 점령(rules.md §4), 틱의 단계 2.3의 뒤와 2.5의 뒤.
//!
//! 적 칸에 들어간 것만으로는 주인이 바뀌지 않는다. 그 칸에 통제하는 진영의 사단이 하나도
//! 남지 않았을 때(이겼거나, 물러났거나, 처음부터 비어 있었거나) 들어와 있는 사단이 차지한다.
//! 여러 진영이 들어와 있으면 먼저 들어온 쪽이 차지하고, 남은 쪽은 그 칸의 공격자가 된다.

use alloc::vec::Vec;

use crate::id::{FactionId, ProvinceId};
use crate::lifecycle;
use crate::movement;
use crate::occupancy::Occupancy;
use crate::precedence::{self, Rank};
use crate::state::{Assignment, State};
use crate::works;
use crate::world::World;

/// 지키는 사단이 없는 칸의 주인을 프로빈스 번호 순으로 바꾼다. 바뀐 칸이 있으면 참이다.
/// `track`이면 바뀔 때마다 작전의 대상을 고친다(견주는 검사만 끈다).
pub(crate) fn run(world: &World, state: &mut State, occupancy: &Occupancy, track: bool) -> bool {
    let State {
        seed,
        provinces,
        divisions,
        armies,
        factions,
        ..
    } = state;
    let mut takers: Vec<(ProvinceId, u64, Rank, FactionId)> = divisions
        .iter()
        .filter(|d| d.is_alive() && !d.retreating)
        .filter_map(|d| {
            let controller = provinces[d.location.index()].controller;
            let defended = controller.is_some_and(|c| occupancy.present(d.location, c));
            if controller == Some(d.faction) || defended {
                return None;
            }
            let arrived = d.entry.map_or(0, |entry| entry.tick);
            let rank = precedence::rank(world, *seed, arrived, d);
            Some((d.location, arrived, rank, d.faction))
        })
        .collect();
    takers.sort_unstable();
    takers.dedup_by_key(|taker| taker.0);

    for &(at, _, _, faction) in &takers {
        let province = &mut provinces[at.index()];
        let previous = province.controller.replace(faction);
        // 남은 진영과의 싸움은 편이 바뀐 새 전투다.
        province.in_battle = false;
        for d in divisions.iter_mut().filter(|d| d.location == at) {
            d.role = None;
            if d.retreating || d.faction != faction {
                continue;
            }
            d.entry = None;
            // 스스로 물러나던 사단은 더 나갈 까닭이 없다.
            if d.assignment == Assignment::Withdraw {
                crate::engine::apply_move(d, Default::default());
            }
            movement::finish_orders(armies, d);
        }
        if track {
            lifecycle::capture(world, armies, provinces, divisions, at, previous);
        }
    }
    if !takers.is_empty() {
        works::release_lost(provinces, factions);
    }
    !takers.is_empty()
}
