//! 후퇴 목적지 고르기(rules.md §3).
//!
//! 전투에서 조직력이 바닥난 사단이 물러날 곳을 고를 때와, 후퇴하는 도중에 목적지가 조건을
//! 잃어 다시 고를 때 쓴다.

use crate::id::ProvinceId;
use crate::occupancy::Occupancy;
use crate::state::{Division, ProvinceState};
use crate::world::World;

/// 물러날 곳.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Refuge {
    /// 이웃한 칸.
    pub to: ProvinceId,
    /// 배를 구하지 못하고 바다로 쫓겨나는가. 병력을 잃는다([`crate::NavalRules::rout_loss`]).
    pub rout: bool,
}

/// 사단이 물러날 이웃 프로빈스. 다음 차례로 찾는다.
///
/// 1. 적 칸에 들어가 싸우던 사단이 떠나온 칸(`division.entry`).
/// 2. 이웃한 아군 땅. 간선 비용이 가장 작은 곳, 같으면 번호가 작은 곳.
/// 3. 이웃한 바다. 적의 군함이 없는 곳, 비용, 번호의 순서다.
///
/// 셋 다 없으면 `None`이고, 그러면 후퇴하려던 사단은 포위되어 소멸한다. 1과 2는 물러날 수 있는 곳
/// ([`is_safe`])이어야 한다. 3으로 가는 사단은 선 칸이 아군 항구가 아니면 병력을 잃는다.
pub(crate) fn target(
    world: &World,
    provinces: &[ProvinceState],
    occupancy: &Occupancy,
    division: &Division,
) -> Option<Refuge> {
    let here = division.location;
    let safe = |&p: &ProvinceId| is_safe(world, provinces, occupancy, division, p);
    if let Some(from) = division.entry.map(|entry| entry.from).filter(safe) {
        return Some(Refuge {
            to: from,
            rout: false,
        });
    }
    let roads = world.province(here).edges.iter();
    let roads = roads.filter(|edge| safe(&edge.to));
    let home = roads
        .filter_map(|edge| Some((world.cost_into(edge)?, edge.to)))
        .min(); // 튜플은 앞 원소부터 비교한다. 비용, 번호 순이다.
    if let Some((_, to)) = home {
        return Some(Refuge { to, rout: false });
    }
    let port = &provinces[here.index()];
    let port = port.hub > 0 && port.controller == Some(division.faction);
    let lanes = world.province(here).lanes.iter();
    let sea = lanes
        .filter(|lane| world.is_sea(lane.to))
        .map(|lane| (world.lane_cost(lane), lane.to))
        .min();
    sea.map(|(_, to)| Refuge { to, rout: !port })
}

/// 물러나는 사단의 길을 정한다. 하던 이동은 거두고, 그 칸까지 처음부터 간다. 바다로 쫓겨나는 사단은 여기서 병력을 잃는다.
pub(crate) fn set_out(
    world: &World,
    occupancy: &mut Occupancy,
    division: &mut Division,
    refuge: Refuge,
) {
    division.entry = None;
    division.progress = 0;
    division.path.clear();
    division.path.push_back(refuge.to);
    if refuge.rout {
        let lost = i64::from(division.strength) * world.rules.naval.rout_loss / 1000;
        division.strength -= i32::try_from(lost).expect("병력보다 많이 잃지 않는다");
        if !division.is_alive() {
            occupancy.kill(division);
        }
    }
}

/// 프로빈스가 아직 물러날 수 있는 곳인가: 바다이거나, 자기 진영이 통제하고 적이 없다.
/// 갈 수 있는 이웃인지는 보지 않는다(이미 고른 목적지는 갈 수 있는 곳이다).
pub(crate) fn is_safe(
    world: &World,
    provinces: &[ProvinceState],
    occupancy: &Occupancy,
    division: &Division,
    province: ProvinceId,
) -> bool {
    let home = provinces[province.index()].controller == Some(division.faction);
    world.is_sea(province) || (home && !occupancy.hostile_to(province, division.faction))
}
