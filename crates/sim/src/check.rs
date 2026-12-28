//! 밖에서 읽어 들인 상태가 세계에 맞는지 본다.
//!
//! [`State::decode`](crate::State::decode)는 바이트열의 모양만 본다. 모양은 맞지만 값이
//! 세계와 맞지 않는 상태(없는 프로빈스에 선 사단, 없는 진영, 이웃이 아닌 곳으로 가는
//! 경로)를 이어 돌리면 [`Engine::step`](crate::Engine::step)이 범위 밖을 읽다가 멈춘다.
//! 스냅샷처럼 파일에서 온 상태는 엔진에 넘기기 전에 [`State::check`]를 거친다.

use core::fmt;

use crate::id::{ArmyId, FactionId, ProvinceId};
use crate::sends::Sends;
use crate::verdict::Defeat;
use crate::works::{Job, MAX_WORKS, Structure};
use crate::world::{BuildRules, World};
use crate::{Army, Division, FactionState, State};

/// 상태가 세계와 맞지 않는 곳. 무엇이 틀렸는지를 담는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidState(pub &'static str);

impl fmt::Display for InvalidState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "sim: the state does not fit the world: {}", self.0)
    }
}

impl core::error::Error for InvalidState {}

/// 다음 레벨까지의 진행량이 그 레벨의 값보다 적은가. 가장 높은 레벨이면 쌓일 것이 없다.
fn under_construction(rules: &BuildRules, level: u8, work: i64) -> bool {
    let next = rules.cost.get(usize::from(level)).copied().unwrap_or(1);
    (0..next).contains(&work)
}

/// 일은 엔진이 번호로 찾아 쓴다. 없는 칸, 군, 레벨을 가리키면 안 된다.
fn check_works(
    world: &World,
    state: &State,
    faction: FactionId,
    book: &FactionState,
) -> Result<(), InvalidState> {
    let works = &book.works;
    if works.len() > MAX_WORKS
        || !works.is_sorted_by(|x, y| x.id < y.id)
        || works.first().is_some_and(|w| w.id.0 == 0)
        || works.last().is_some_and(|w| w.id.0 > book.last_work)
    {
        return Err(InvalidState("work numbers"));
    }
    let economy = &world.rules.economy;
    for work in works {
        let ours = |p: ProvinceId| {
            p.index() < world.provinces.len()
                && world.passable(p)
                && state.controller(p) == Some(faction)
        };
        let goal = |built: u8, level: u8, table: &[i64]| {
            level > built && usize::from(level) <= table.len()
        };
        // 한 시설에는 일이 하나다. 둘이 함께 철거하면 없는 레벨을 내리게 된다.
        let what = work.job.structure();
        let alone = |w: &&crate::Work| w.job.structure() == what;
        let alone = what.is_none() || works.iter().filter(alone).count() == 1;
        let fits = work.received >= 0
            && alone
            && work.job.all_sites(ours)
            && match work.job {
                Job::Factory { at, level } => {
                    let built = state.provinces[at.index()].factory;
                    goal(built, level, &economy.factory_build.cost)
                }
                Job::Hub { at, level } => {
                    let built = state.provinces[at.index()].hub;
                    goal(built, level, &economy.hub_build.cost)
                }
                Job::Rail { a, b, level } => {
                    let rail = state.rails.iter().find(|r| (r.a, r.b) == (a, b));
                    a < b
                        && world.edge(a, b).is_some()
                        && goal(rail.map_or(0, |r| r.level), level, &economy.rail_build.cost)
                }
                Job::Raise {
                    at,
                    unit_type,
                    army,
                    progress,
                } => {
                    let unit = world.unit_types.get(unit_type.index());
                    let ship = unit.is_some_and(|u| u.naval);
                    state.provinces[at.index()].hub > 0
                        && unit.is_some_and(|u| (0..u.raise_cost).contains(&progress))
                        && (!ship || (army.is_none() && world.is_harbor(at)))
                        && army.is_none_or(|a| {
                            state
                                .army(a)
                                .is_some_and(|a| a.faction == faction && !a.vacant)
                        })
                }
                Job::Demolish { what, ticks } => {
                    let level = match what {
                        Structure::Factory(at) => state.provinces[at.index()].factory,
                        Structure::Hub(at) => state.provinces[at.index()].hub,
                        Structure::Rail(a, b) => {
                            let rail = state.rails.iter().find(|r| (r.a, r.b) == (a, b));
                            rail.map_or(0, |r| r.level)
                        }
                    };
                    level > 0 && (0..economy.demolish_ticks).contains(&ticks)
                }
            };
        if !fits {
            return Err(InvalidState("work"));
        }
    }
    Ok(())
}

/// 엔진은 보내기의 길을 믿고 구간을 찾는다. 이웃이 아닌 칸을 지나면 안 된다.
fn check_sends(world: &World, sends: &Sends, defeated: bool) -> Result<(), InvalidState> {
    let Sends { last, list } = sends;
    let rules = &world.rules.economy;
    if list.len() > rules.max_sends
        || !list.is_sorted_by(|x, y| x.id < y.id)
        || list.first().is_some_and(|s| s.id.0 == 0)
        || list.last().is_some_and(|s| s.id.0 > *last)
        || (defeated && !list.is_empty())
    {
        return Err(InvalidState("send numbers"));
    }
    for send in list {
        // 다 옮긴 것은 다음 틱까지 0으로 남는다.
        let fits = (0..=rules.max_send).contains(&send.left)
            && (0..=rules.max_send).contains(&send.moved)
            && (0..=send.moved).contains(&send.lost)
            && crate::sends::check(world, &send.path, 1).is_ok();
        if !fits {
            return Err(InvalidState("send"));
        }
    }
    Ok(())
}

impl State {
    /// 외부에서 읽은 상태를 `world`에서 이어 돌려도 되는지 본다.
    ///
    /// 세계의 번호 범위, 사단의 정렬과 경로, 시설의 레벨과 재고, 보내기의 길, 군단의 번호와 편성을 확인한다.
    /// 규칙대로 돌린 상태라면 늘 통과한다.
    pub fn check(&self, world: &World) -> Result<(), InvalidState> {
        let fail = |what| Err(InvalidState(what));
        if self.provinces.len() != world.provinces.len() {
            return fail("province count");
        }
        let known_faction = |index: usize| index < world.factions.len();
        for (index, province) in self.provinces.iter().enumerate() {
            let id = ProvinceId::from_index(index);
            if province
                .controller
                .is_some_and(|f| !known_faction(f.index()))
            {
                return fail("province controller");
            }
            // 바다에는 주인도 시설도 재고도 없다.
            if world.is_sea(id)
                && (province.controller.is_some()
                    || province.factory > 0
                    || province.hub > 0
                    || province.factory_work > 0
                    || province.hub_work > 0
                    || province.in_battle
                    || province.stock > 0)
            {
                return fail("sea province");
            }
            // 레벨은 규칙의 표를 찾는 번호로 쓴다. 표에 없는 레벨이면 엔진이 멈춘다.
            let known_level = |table: &[i64], level: u8| usize::from(level) <= table.len();
            let economy = &world.rules.economy;
            if !known_level(&economy.factory_output, province.factory)
                || !known_level(&economy.hub_storage, province.hub)
            {
                return fail("facility level");
            }
            if !under_construction(
                &economy.factory_build,
                province.factory,
                province.factory_work,
            ) || !under_construction(&economy.hub_build, province.hub, province.hub_work)
            {
                return fail("construction progress");
            }
            if !(0..=economy.storage(province.hub)).contains(&province.stock) {
                return fail("stock");
            }
        }
        if !self.rails.is_sorted_by(|x, y| (x.a, x.b) < (y.a, y.b)) {
            return fail("rail order");
        }
        for rail in &self.rails {
            let table = &world.rules.economy.rail_capacity;
            let costs = &world.rules.economy.rail_build;
            if rail.a >= rail.b
                || rail.b.index() >= world.provinces.len()
                || world.edge(rail.a, rail.b).is_none()
                || usize::from(rail.level) > table.len()
                // 완공되지 않은 철도는 진행량이 있을 때만 적는다.
                || (rail.level == 0 && rail.work == 0)
                || !under_construction(costs, rail.level, rail.work)
            {
                return fail("rail");
            }
        }

        // 시나리오의 군단의 자리가 앞이고, 그 뒤로는 판 중에 만드는 자리가 이어진다. 해체하면 어느 자리든 빈다.
        let slots = Army::MAX_CORPS * world.factions.len();
        if !(world.armies.len()..=world.armies.len() + slots).contains(&self.armies.len()) {
            return fail("army count");
        }
        let known_province = |p: ProvinceId| p.index() < world.provinces.len();
        for (index, army) in self.armies.iter().enumerate() {
            // 시나리오가 준 군단은 이름이 비어 있어도 된다. 판 중에 만든 군단은 늘 이름이 있다. 시나리오의 자리에 다시 만든 것도
            // 그렇다.
            let made = !army.vacant && (index >= world.armies.len() || army.founded > 0);
            if army.id != ArmyId::from_index(index)
                || army.faction != Army::slot_owner(world, index)
                || (army.vacant && !army.name.is_empty())
                || (made && army.name.is_empty())
                || (army.vacant && (army.commander.is_some() || army.founded > 0))
                || army.founded > self.tick
            {
                return fail("army number or faction");
            }
            if army
                .commander
                .is_some_and(|c| c.index() >= world.commanders.len())
            {
                return fail("army commander");
            }
        }

        for faction in (0..world.factions.len()).map(FactionId::from_index) {
            let corps = |a: &&Army| a.faction == faction && !a.vacant;
            if self.armies.iter().filter(corps).count() > Army::MAX_CORPS {
                return fail("corps count");
            }
        }

        if self.factions.len() != world.factions.len() || self.sends.len() != world.factions.len() {
            return fail("faction count");
        }
        for (index, book) in self.factions.iter().enumerate() {
            let FactionState {
                potential,
                made,
                repaired,
                built,
                mustered,
                wasted,
                raised,
                last_work: _, // 일의 번호와 함께 본다
                works,
                lost: _, // 어떤 수든 된다
                defeat,
                sunk,
            } = book;
            let faction = FactionId::from_index(index);
            if let Some(Defeat {
                cause: _,
                heir,
                left,
            }) = *defeat
            {
                let fits =
                    heir.is_none_or(|h| known_faction(h.index()) && h != faction && left > 0);
                if !fits {
                    return fail("defeat");
                }
            }
            let at_sea = |l: &crate::Loss| {
                l.at.index() < world.provinces.len() && world.is_sea(l.at) && l.amount > 0
            };
            if !sunk.is_sorted_by(|a, b| a.at < b.at) || !sunk.iter().all(at_sea) {
                return fail("losses at sea");
            }
            // 진 진영에는 사단도 일도 땅도 남지 않는다. 남아 있으면 엔진이 그대로 움직인다.
            if defeat.is_some()
                && (!works.is_empty()
                    || self.divisions.iter().any(|d| d.faction == faction)
                    || self.provinces.iter().any(|p| p.controller == Some(faction)))
            {
                return fail("defeated faction");
            }
            if [potential, made, repaired, built, mustered, wasted]
                .iter()
                .any(|&&v| v < 0)
                || raised.len() != world.unit_types.len()
            {
                return fail("faction ledger");
            }
        }
        for (index, faction) in self.factions.iter().enumerate() {
            check_works(world, self, FactionId::from_index(index), faction)?;
            check_sends(world, &self.sends[index], faction.defeat.is_some())?;
        }

        let mut previous_id = 0;
        for division in &self.divisions {
            if !known_faction(division.faction.index()) {
                return fail("division faction");
            }
            // 사단 번호는 1부터 오름차순이고, 처음 사단이거나 그 진영이 이미 만든 사단의 것이다.
            let first = Division::raised_id(world, FactionId::from_index(0), 0).0;
            let issued = division.id.0 < first || {
                let slot = division.id.0 - first;
                let factions = u32::try_from(world.factions.len()).expect("진영은 200개까지");
                let raised = self.factions[division.faction.index()].total_raised();
                slot % factions + 1 == u32::from(division.faction.get()) && slot / factions < raised
            };
            if division.id.0 <= previous_id || !issued {
                return fail("division numbers");
            }
            previous_id = division.id.0;
            if division.unit_type.index() >= world.unit_types.len() {
                return fail("division unit type");
            }
            if division.location.index() >= world.provinces.len() {
                return fail("division location");
            }
            // 후퇴 중이 아니면서 남의 칸에 있는 사단은 거기 들어와 싸우는 사단뿐이다. 바다에는 주인이 없다.
            let at_home = self.controller(division.location) == Some(division.faction)
                || world.is_sea(division.location);
            let entry_fits = match division.entry {
                Some(entry) => {
                    !at_home
                        && !division.retreating
                        && entry.tick <= self.tick
                        && known_province(entry.from)
                        && world.step(entry.from, division.location).is_some()
                }
                None => at_home || division.retreating,
            };
            if !entry_fits {
                return fail("division entry");
            }
            let max = world.unit_type(division.unit_type).max_strength;
            if division.received < 0 {
                return fail("division ledger");
            }
            if !division.is_alive() || division.strength > max {
                return fail("division strength");
            }
            // 군함은 바다를 떠나지 않고, 군단에 들지 않는다.
            let ship = world.unit_type(division.unit_type).naval;
            let at_sea = |p: ProvinceId| known_province(p) && world.is_sea(p);
            if ship
                && (division.army.is_some()
                    || !at_sea(division.location)
                    || !division.path.iter().all(|&p| at_sea(p)))
            {
                return fail("warship");
            }
            if division.raided && !ship {
                return fail("raider");
            }
            if let Some(army) = division.army {
                let fits = self
                    .army(army)
                    .is_some_and(|a| !a.vacant && a.faction == division.faction);
                if !fits {
                    return fail("division army");
                }
            }
            // 경로의 한 걸음마다 앞 칸에서 이웃으로 들어갈 수 있어야 한다. 이동 단계가
            // 이것을 믿고 걸음의 비용을 찾는다.
            let mut from = division.location;
            for &to in &division.path {
                if to.index() >= world.provinces.len() || world.step(from, to).is_none() {
                    return fail("division path");
                }
                from = to;
            }
        }
        Ok(())
    }
}
