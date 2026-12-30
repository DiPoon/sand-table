//! 바다의 규칙(rules.md §11): 군함이 무엇을 치고, 어디서 고치고, 어디로 물러나는가.
//!
//! 군함은 사단과 같은 자료형([`Division`])이고 유닛 타입이 [`naval`](crate::UnitType::naval)이다. 늘 바다 칸에
//! 있다. 군함은 틱마다 한 번, 같은 칸에서 다음을 차례로 찾아 있는 것 하나를 친다.
//!
//! 1. 다른 나라의 군함
//! 2. 배를 탄 다른 나라의 사단
//! 3. 지나가는 다른 나라의 보급([`crate::sends`])
//!
//! 조직력이 나아갈 만큼([`combat::is_fit`])도 없는 군함은 1만 한다: 무너진 군함이 바다를 막으려면 항구에서 쉬고 와야 한다.
//!
//! **호위는 따로 둔 규칙이 아니다.** 내 군함이 한 칸에 있으면 적 군함에게는 칠 군함이 있으므로 2와 3까지 오지
//! 않는다. 공격하는 쪽과 지키는 쪽의 구분이 없고, 한 칸에 몇 척이 있든 모두 친다.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec::Vec;

use crate::combat;
use crate::id::{FactionId, ProvinceId};
use crate::occupancy::Occupancy;
use crate::rng::{Purpose, Rng};
use crate::state::{Division, ProvinceState, State};
use crate::world::World;

/// 바다 칸마다 거기 있는 부대(사단 목록의 칸 번호, 진영). 후퇴 중인 군함은 치지도 맞지도 않으므로 세지 않는다.
///
/// 저장하지 않는 파생 값이다. 부대가 움직인 뒤에는 다시 센다.
#[derive(Default)]
pub(crate) struct Waters {
    ships: BTreeMap<ProvinceId, Vec<(usize, FactionId)>>,
    /// 배를 탄 사단.
    troops: BTreeMap<ProvinceId, Vec<(usize, FactionId)>>,
    /// 조직력이 모자라 사단과 보급을 치지 못하는 군함.
    weary: BTreeSet<usize>,
}

impl Waters {
    /// 지금의 부대를 센다.
    pub(crate) fn of(world: &World, divisions: &[Division]) -> Self {
        let mut waters = Self::default();
        for (index, d) in divisions.iter().enumerate() {
            if !d.is_alive() || d.retreating || !world.is_sea(d.location) {
                continue;
            }
            let naval = world.unit_type(d.unit_type).naval;
            if naval && !combat::is_fit(world, d) {
                waters.weary.insert(index);
            }
            let cells = match naval {
                true => &mut waters.ships,
                false => &mut waters.troops,
            };
            cells
                .entry(d.location)
                .or_default()
                .push((index, d.faction));
        }
        waters
    }

    /// 칸에 `faction`과 적대인 군함이 있는가.
    pub(crate) fn hostile_to(&self, at: ProvinceId, faction: FactionId) -> bool {
        foes(&self.ships, at, faction).next().is_some()
    }

    /// 군함마다 칠 수 있는 부대들. 칠 부대가 없는 군함은 빈 목록이다. 군함의 칸 번호와 함께 돌려준다.
    pub(crate) fn targets(&self) -> impl Iterator<Item = (usize, Vec<usize>)> {
        self.ships.iter().flat_map(move |(&at, ships)| {
            ships.iter().map(move |&(ship, faction)| {
                let targets = match self.hostile_to(at, faction) {
                    true => foes(&self.ships, at, faction).collect(),
                    false if self.weary.contains(&ship) => Vec::new(),
                    false => foes(&self.troops, at, faction).collect(),
                };
                (ship, targets)
            })
        })
    }

    /// `from`과 이웃한 바다 가운데 `faction`의 부대가 나갈 곳. 한 칸뿐인 막힌 바다는 맨 뒤다: 거기서는 어디로도
    /// 가지 못한다. 그다음은 적 군함이 없는 곳, 비용, 번호 순이다. 모두 막혔어도 가장 가까운 곳으로 나간다. 이웃한 바다가 없으면 `None`이다.
    pub(crate) fn way_out(
        &self,
        world: &World,
        from: ProvinceId,
        faction: FactionId,
    ) -> Option<ProvinceId> {
        let lanes = world.province(from).lanes.iter();
        lanes
            .filter(|lane| world.is_sea(lane.to))
            .map(|lane| {
                let blocked = self.hostile_to(lane.to, faction);
                let shut = !world.leads_out(lane.to);
                (shut, blocked, world.lane_cost(lane), lane.to)
            })
            .min()
            .map(|(.., to)| to)
    }

    /// 군함이 고치고 쉬는 항구: 선 바다에 맞닿은, 교전이 없는 자기 허브. 여럿이면 재고가 가장 많은 곳, 같으면 번호가
    /// 작은 곳이다. 적 군함과 같은 칸에 있는 동안에는 없다.
    pub(crate) fn port(
        &self,
        world: &World,
        provinces: &[ProvinceState],
        occupancy: &Occupancy,
        ship: &Division,
    ) -> Option<ProvinceId> {
        if self.hostile_to(ship.location, ship.faction) {
            return None;
        }
        let shores = world.province(ship.location).lanes.iter().map(|l| l.to);
        shores
            .filter(|&p| {
                let port = &provinces[p.index()];
                port.hub > 0
                    && port.controller == Some(ship.faction)
                    && !occupancy.hostile_to(p, ship.faction)
            })
            .max_by_key(|&p| (provinces[p.index()].stock, core::cmp::Reverse(p)))
    }
}

/// 칸에 있는 부대 가운데 `faction`의 것이 아닌 것.
fn foes(
    cells: &BTreeMap<ProvinceId, Vec<(usize, FactionId)>>,
    at: ProvinceId,
    faction: FactionId,
) -> impl Iterator<Item = usize> {
    let here = cells.get(&at).into_iter().flatten();
    here.filter(move |&&(_, f)| f != faction).map(|&(i, _)| i)
}

/// 한 바다 칸에서 보급을 치는 군함들. 서로 다른 나라의 군함이 함께 있으면 서로를 치므로, 모두 한 나라의 것이다.
pub(crate) struct Raiders {
    pub faction: FactionId,
    /// 사단 목록의 칸 번호.
    pub ships: Vec<usize>,
    /// 이번 틱에 모두가 가라앉힐 수 있는 양(1,000분의 1 단위).
    pub power: i64,
}

/// 칠 부대가 없어 지나가는 보급을 치는 군함들을 바다 칸마다 모은다.
pub(crate) fn raiders(world: &World, state: &State) -> BTreeMap<ProvinceId, Raiders> {
    let rules = &world.rules;
    let mut raiders = BTreeMap::new();
    let waters = Waters::of(world, &state.divisions);
    for (ship, targets) in waters.targets() {
        if !targets.is_empty() || waters.weary.contains(&ship) {
            continue;
        }
        let d = &state.divisions[ship];
        let mut rng = Rng::new(state.seed, state.tick, Purpose::Raid, d.id.0);
        let roll = rules.roll_min + rng.below(rules.roll_max - rules.roll_min + 1);
        let full = i64::from(world.unit_type(d.unit_type).max_strength);
        let power = rules.naval.raid * i64::from(d.strength) / full * roll / 1000;
        let here = raiders.entry(d.location).or_insert_with(|| Raiders {
            faction: d.faction,
            ships: Vec::new(),
            power: 0,
        });
        here.ships.push(ship);
        here.power += power;
    }
    raiders
}

/// 부대가 되찾는 칸. 병력은 이 칸의 재고로 채우고, 조직력은 이 칸에 보급이 닿으면 재고 없이 돌아온다. 사단이면 선 칸,
/// 군함이면 항구다. 없으면 `None`이다.
pub(crate) fn depot(
    world: &World,
    provinces: &[ProvinceState],
    occupancy: &Occupancy,
    waters: &Waters,
    division: &Division,
) -> Option<ProvinceId> {
    if world.unit_type(division.unit_type).naval {
        return waters.port(world, provinces, occupancy, division);
    }
    let home = provinces[division.location.index()].controller == Some(division.faction);
    home.then_some(division.location)
}

/// 조직력이 바닥난 군함이 적 군함과 같은 칸에 있으면 이웃한 바다로 물러난다([`Waters::way_out`]). 물러나는 동안에는
/// 치지도 맞지도 않는다. 군함은 물러날 곳이 없어서 사라지지는 않는다.
///
/// 함께 무너진 군함을 모두 뺀 다음에 갈 곳을 고른다. 무너진 적이 먼저 고른 바다는 적 군함이 있는 곳으로 친다. 그러지
/// 않으면 둘이 늘 같은 바다를 골라, 닿자마자 조직력 없이 다시 싸우고 물러나기를 되풀이하며 명령도 받지 못한다. 누가 먼저
/// 고르는지는 틱마다 뽑는다. 그래서 번호가 결과에 닿지 않는다. 나갈 바다가 하나뿐이면 둘 다 거기로 간다.
pub(crate) fn break_off(
    world: &World,
    (seed, tick): (u64, u64),
    occupancy: &mut Occupancy,
    divisions: &mut [Division],
) {
    let waters = Waters::of(world, divisions);
    let ships = waters.ships.values().flatten();
    let mut broken: Vec<usize> = ships
        .map(|&(ship, _)| ship)
        .filter(|&ship| {
            let d = &divisions[ship];
            d.org <= 0 && waters.hostile_to(d.location, d.faction)
        })
        .filter(|&ship| {
            let lanes = &world.province(divisions[ship].location).lanes;
            lanes.iter().any(|lane| world.is_sea(lane.to))
        })
        .collect();
    for &ship in &broken {
        let d = &mut divisions[ship];
        occupancy.leave(d.location, d.faction);
        d.retreating = true;
    }
    broken.sort_by_cached_key(|&ship| {
        let faction = u32::from(divisions[ship].faction.get());
        let mut rng = Rng::new(seed, tick, Purpose::BreakOff, faction);
        (rng.below(1 << 32), faction, ship)
    });
    let mut waters = Waters::of(world, divisions);
    for &ship in &broken {
        let d = &mut divisions[ship];
        let to = waters.way_out(world, d.location, d.faction);
        if let Some(to) = to {
            waters.ships.entry(to).or_default().push((ship, d.faction));
        }
        d.progress = 0;
        d.path = to.into_iter().collect();
    }
}
