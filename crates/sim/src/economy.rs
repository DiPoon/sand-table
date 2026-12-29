//! 생산품의 흐름(economy.md), 틱의 단계 2.4.
//!
//! 이동과 점령이 끝나 교전 관계가 정해진 다음에, 전투보다 먼저 한다.
//!
//! 1. **만든다**: 생산 시설이 제 칸에 쌓는다. 칸이 가득 차면 만들지 못한다.
//! 2. **쓴다**: 칸마다 그 칸의 재고로 사단의 병력을 채우고, 사단을 만들고, 짓는다.
//! 3. **보낸다**: 남은 재고를 보내기가 옮긴다([`crate::sends`]).
//!
//! 어디로 얼마를 보낼지는 여기서 정하지 않는다. 보내는 쪽의 참모가 정한다.

use alloc::vec;
use alloc::vec::Vec;

use crate::id::{FactionId, ProvinceId};
use crate::naval::{self, Waters};
use crate::occupancy::Occupancy;
use crate::sends::{self, Roads};
use crate::state::{Division, ProvinceState, State};
use crate::works::{self, Job};
use crate::world::{EconomyRules, World};

/// 단계 2.4: 모든 진영의 경제를 한 번 돌린다. 철거가 생산 시설을 줄였으면 참이다.
pub(crate) fn run(
    world: &World,
    state: &mut State,
    occupancy: &Occupancy,
    roads: &mut Roads,
) -> bool {
    let embattled = embattled(&state.provinces, occupancy);
    for faction in &mut state.factions {
        faction.clear_ledger();
    }
    make(world, state, &embattled);
    replenish(world, state, occupancy, &embattled);
    let razed = work(world, state, &embattled);
    sends::run(world, state, &embattled, roads);
    razed
}

/// 칸마다, 지금 교전 중인가. 점령이 끝난 뒤에 부르므로, 적이 들어와 있으면 지키는 사단도 있다.
pub(crate) fn embattled(provinces: &[ProvinceState], occupancy: &Occupancy) -> Vec<bool> {
    let hostile = |(index, province): (usize, &ProvinceState)| {
        let owner = province.controller;
        owner.is_some_and(|c| occupancy.hostile_to(ProvinceId::from_index(index), c))
    };
    provinces.iter().enumerate().map(hostile).collect()
}

/// 생산 시설마다 제 칸에 쌓는다. 남은 자리만큼만 만든다. 이 틱에 진 진영의 것은 멈춘다.
fn make(world: &World, state: &mut State, embattled: &[bool]) {
    let rules = &world.rules.economy;
    for (province, embattled) in state.provinces.iter_mut().zip(embattled) {
        let Some(owner) = province.controller.filter(|_| province.factory > 0) else {
            continue;
        };
        let books = &mut state.factions[owner.index()];
        if books.defeat.is_some() {
            continue;
        }
        let output = EconomyRules::at_level(&rules.factory_output, province.factory);
        books.potential += output;
        if !embattled {
            let made = output.min(rules.storage(province.hub) - province.stock);
            province.stock += made;
            books.made += made;
            books.wasted += output - made;
        }
    }
}

/// 자기 칸에 있는 사단이 그 칸의 재고로 병력을 채운다. 교전 중이어도, 후퇴 중이어도 채운다. 군함은 맞닿은
/// 항구의 재고로 채운다([`naval::depot`]).
///
/// 적의 칸에 들어가 싸우는 사단은 떠나온 칸의 재고로 채운다([`base`]).
///
/// 모자라면 잃은 만큼에 비례해 나눈다. 차례로 나누면 번호가 작은 사단이 늘 먼저 받는다.
fn replenish(world: &World, state: &mut State, occupancy: &Occupancy, embattled: &[bool]) {
    let cost = world.rules.economy.repair_cost;
    let missing =
        |d: &Division| i64::from(world.unit_type(d.unit_type).max_strength) - i64::from(d.strength);
    // 칸마다, 거기 재고를 쓰는 사단이 잃은 병력의 합.
    let mut wanted = vec![0_i64; state.provinces.len()];
    let waters = Waters::of(world, &state.divisions);
    let mut depots = Vec::with_capacity(state.divisions.len());
    for d in &mut state.divisions {
        d.received = 0;
        let depot = naval::depot(world, &state.provinces, occupancy, &waters, d);
        let depot = depot.or_else(|| base(&state.provinces, embattled, d));
        let depot = depot.filter(|_| d.is_alive());
        if let Some(at) = depot {
            wanted[at.index()] += missing(d);
        }
        depots.push(depot);
    }
    // 칸마다, 재고로 채울 수 있는 병력.
    let able: Vec<i64> = state.provinces.iter().map(|p| p.stock / cost).collect();
    for (d, depot) in state.divisions.iter_mut().zip(depots) {
        let Some(at) = depot.map(ProvinceId::index).filter(|&at| able[at] > 0) else {
            continue;
        };
        let province = &mut state.provinces[at];
        let healed = match able[at] >= wanted[at] {
            true => missing(d),
            false => missing(d) * able[at] / wanted[at],
        };
        d.strength += i32::try_from(healed).expect("최대 병력을 넘지 않는다");
        d.received = healed * cost;
        province.stock -= d.received;
        state.factions[d.faction.index()].repaired += d.received;
    }
}

/// 적의 칸에서 싸우는 사단이 재고를 쓰는 칸: 떠나온 칸이다. 그 칸이 자기 것이고 교전이 없는 동안이다. 거기서도 싸우고
/// 있으면 보급이 싸우는 칸을 지나와야 하므로 받지 못한다. 배로 왔으면 떠나온 칸이 바다라 받을 것이 없다.
fn base(provinces: &[ProvinceState], embattled: &[bool], d: &Division) -> Option<ProvinceId> {
    let from = d.entry?.from;
    let ours = provinces[from.index()].controller == Some(d.faction);
    (ours && !embattled[from.index()]).then_some(from)
}

/// 사단 만들기, 그다음 짓기. 저마다 먼저 시킨 것부터 제 칸의 재고를 받는다. 철거가 생산 시설을 줄였으면 참이다.
fn work(world: &World, state: &mut State, embattled: &[bool]) -> bool {
    let mut razed = false;
    for index in 0..state.factions.len() {
        // 잃은 칸의 일은 이미 거뒀다([`works::release_lost`]). 칸의 주인을 바꾸면서 그것을 빠뜨리면 남의 재고를 쓰고 남의
        // 시설을 철거하다가 한참 뒤에 엉뚱한 곳에서 멈춘다. 검사할 때는 여기서 바로 멈춘다.
        debug_assert!(
            works::all_at_home(state, FactionId::from_index(index)),
            "a work is left in a province that its faction does not control"
        );
        let open = |p: ProvinceId| !embattled[p.index()];
        for raising in [true, false] {
            for number in 0..state.factions[index].works.len() {
                let work = &mut state.factions[index].works[number];
                if matches!(work.job, Job::Raise { .. }) != raising {
                    continue;
                }
                work.received = 0;
                if work.paused() || !work.job.all_sites(open) {
                    continue;
                }
                let need = works::need(world, &state.provinces, &state.rails, &work.job);
                let (a, b) = work.job.sites();
                let received = draw(&mut state.provinces, need, a, b);
                work.received = received;
                let books = &mut state.factions[index];
                match raising {
                    true => books.mustered += received,
                    false => books.built += received,
                }
            }
        }
        // 새 레벨은 이 틱의 보내기부터 쓰인다. 만드는 것은 이미 지났으므로 다음 틱부터다.
        razed |= works::progress(world, state, FactionId::from_index(index), embattled);
    }
    razed
}

/// 한 칸이나 두 칸의 재고에서 `need`까지 꺼낸다. 두 칸이면 재고가 많은 쪽에서 먼저다.
fn draw(provinces: &mut [ProvinceState], need: i64, a: ProvinceId, b: Option<ProvinceId>) -> i64 {
    let stock = |p: ProvinceId| provinces[p.index()].stock;
    let ends = match b {
        None => [Some(a), None],
        Some(b) if stock(b) > stock(a) => [Some(b), Some(a)],
        Some(b) => [Some(a), Some(b)],
    };
    let mut left = need;
    for p in ends.into_iter().flatten() {
        let taken = left.min(provinces[p.index()].stock);
        provinces[p.index()].stock -= taken;
        left -= taken;
    }
    need - left
}

/// 진영마다 가진 생산 시설의 생산량 합(틱당, economy.md §7). 칸이 가득 찼거나 교전 중이라 멈춘 시설도
/// 센다.
pub(crate) fn output(world: &World, state: &State) -> Vec<i64> {
    let rules = &world.rules.economy;
    let mut sums = vec![0; world.factions.len()];
    for province in &state.provinces {
        if let Some(owner) = province.controller {
            sums[owner.index()] += EconomyRules::at_level(&rules.factory_output, province.factory);
        }
    }
    sums
}
