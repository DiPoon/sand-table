//! 밖에서 읽어 들인 상태가 세계에 맞는지 본다.
//!
//! [`State::decode`](crate::State::decode)는 바이트열의 모양만 본다. 모양은 맞지만 값이
//! 세계와 맞지 않는 상태(없는 프로빈스에 선 사단, 없는 진영, 이웃이 아닌 곳으로 가는
//! 경로)를 이어 돌리면 [`Engine::step`](crate::Engine::step)이 범위 밖을 읽다가 멈춘다.
//! 스냅샷처럼 파일에서 온 상태는 엔진에 넘기기 전에 [`State::check`]를 거친다.

use core::fmt;

use crate::id::{ArmyId, FactionId, ProvinceId};
use crate::works::{Claimant, Job, MAX_WORKS};
use crate::world::{BuildRules, EconomyRules, World};
use crate::{Army, Division, FactionState, MAX_WAYPOINTS, Mission, State, Wait};

/// 상태가 세계와 맞지 않는 곳. 무엇이 틀렸는지를 담는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidState(pub &'static str);

impl fmt::Display for InvalidState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "sim: the state does not fit the world: {}", self.0)
    }
}

impl core::error::Error for InvalidState {}

/// 임무가 참조하는 칸과 조직은 파일을 읽을 때도 검증한다.
fn check_plan(world: &World, state: &State, army: &Army) -> Result<(), InvalidState> {
    let passable = |p: ProvinceId| p.index() < world.provinces.len() && world.passable(p);
    let set = |v: &[ProvinceId]| v.is_sorted_by(|a, b| a < b) && v.iter().copied().all(passable);
    if army.order_ids.len() != army.queue.len()
        || army.order_ids.first() == Some(&0)
        || !army.order_ids.windows(2).all(|pair| pair[0] < pair[1])
        || army
            .order_ids
            .last()
            .is_some_and(|&id| id > army.last_order_id)
    {
        return Err(InvalidState("army order IDs"));
    }
    if army.queue.len()
        > usize::try_from(world.rules.operations.max_queued).expect("예약 개수는 16 이하") + 1
        || (army.running
            && (army.queue.is_empty() || army.blocked() || army.wait == Some(Wait::Start)))
        || (army.destination.is_some() && (!army.queue.is_empty() || army.blocked()))
        || army.destination.is_some_and(|p| !passable(p))
        || (army.destination.is_none() && !army.waypoints.is_empty())
        || army.waypoints.len() > MAX_WAYPOINTS
        || !army.waypoints.iter().copied().all(passable)
        || (army.dissolved && army.independent())
    {
        return Err(InvalidState("army queue"));
    }
    for (i, m) in army.queue.iter().enumerate() {
        let valid = match m {
            Mission::Front(edges) => {
                edges.is_sorted_by(|a, b| a < b)
                    && edges.iter().all(|&(a, b)| {
                        passable(a)
                            && passable(b)
                            && world.edge_cost(a, b).is_some()
                            && state.controller(a) == Some(army.faction)
                            && state.controller(b) != Some(army.faction)
                    })
            }
            Mission::Occupy(cells) => !cells.is_empty() && set(cells),
            Mission::Sweep { territory, targets } => {
                !territory.is_empty()
                    && set(territory)
                    && set(targets)
                    && territory
                        .iter()
                        .all(|&p| state.controller(p) == Some(army.faction))
            }
            Mission::Pocket(cells) | Mission::Mainland(cells) => set(cells),
            Mission::Breached => true,
        };
        if !valid || (m.persistent() && i + 1 != army.queue.len()) {
            return Err(InvalidState("army mission"));
        }
    }
    for split in [&army.sectors, &army.pins] {
        if !split.is_sorted_by(|a, b| a.0 < b.0)
            || split.iter().any(|&(p, id)| {
                !passable(p)
                    || !army.field
                    || !state.army(id).is_some_and(|a| a.parent == Some(army.id))
            })
        {
            return Err(InvalidState("army sector"));
        }
    }
    Ok(())
}

/// 다음 레벨까지의 진행량이 그 레벨의 값보다 적은가. 가장 높은 레벨이면 쌓일 것이 없다.
fn under_construction(rules: &BuildRules, level: u8, work: i64) -> bool {
    let next = rules.cost.get(usize::from(level)).copied().unwrap_or(1);
    (0..next).contains(&work)
}

/// 일과 차례는 엔진이 번호로 찾아 쓴다. 없는 칸, 군, 레벨을 가리키면 안 된다.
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
        let fits = work.received >= 0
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
                    state.provinces[at.index()].hub > 0
                        && unit.is_some_and(|u| (0..u.raise_cost).contains(&progress))
                        && army.is_none_or(|a| {
                            state
                                .army(a)
                                .is_some_and(|a| a.faction == faction && !a.field && !a.dissolved)
                        })
                }
            };
        if !fits {
            return Err(InvalidState("work"));
        }
    }
    let order = &book.order;
    let classes = Claimant::AUTOMATIC.iter().all(|c| order.contains(c));
    let repeated = (1..order.len()).any(|i| order[..i].contains(&order[i]));
    if !order.is_empty() && (!classes || repeated || order == &Claimant::AUTOMATIC) {
        return Err(InvalidState("order of claimants"));
    }
    Ok(())
}

impl State {
    /// 외부에서 읽은 상태를 `world`에서 이어 돌려도 되는지 본다.
    ///
    /// 세계의 번호 범위, 사단의 정렬과 경로, 시설의 레벨과 재고, 군의 편성과 작전 형식을 확인한다.
    /// 규칙대로 돌린 상태라면 늘 통과한다.
    pub fn check(&self, world: &World) -> Result<(), InvalidState> {
        let fail = |what| Err(InvalidState(what));
        if self.provinces.len() != world.provinces.len() {
            return fail("province count");
        }
        let known_faction = |index: usize| index < world.factions.len();
        for province in &self.provinces {
            if province
                .controller
                .is_some_and(|f| !known_faction(f.index()))
            {
                return fail("province controller");
            }
            // 레벨은 규칙의 표를 찾는 번호로 쓴다. 표에 없는 레벨이면 엔진이 멈춘다.
            let known_level = |table: &[i64], level: u8| usize::from(level) <= table.len();
            let economy = &world.rules.economy;
            if !known_level(&economy.factory_output, province.factory)
                || !known_level(&economy.hub_storage, province.hub)
            {
                return fail("facility level");
            }
            let storage = EconomyRules::at_level(&economy.hub_storage, province.hub);
            let throughput = EconomyRules::at_level(&economy.hub_throughput, province.hub);
            if !under_construction(
                &economy.factory_build,
                province.factory,
                province.factory_work,
            ) || !under_construction(&economy.hub_build, province.hub, province.hub_work)
            {
                return fail("construction progress");
            }
            if !(0..=storage).contains(&province.stock)
                || !(0..=throughput).contains(&province.load)
            {
                return fail("hub stock or load");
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
                || rail.flow.abs() > EconomyRules::at_level(table, rail.level)
            {
                return fail("rail");
            }
        }

        // 시나리오의 군단은 늘 있고, 그 뒤로는 판 중에 만드는 자리가 이어진다.
        let slots = 2 * Army::MAX_CORPS * world.factions.len();
        if !(world.armies.len()..=world.armies.len() + slots).contains(&self.armies.len()) {
            return fail("army count");
        }
        let known_province = |p: ProvinceId| p.index() < world.provinces.len();
        for (index, army) in self.armies.iter().enumerate() {
            let given = index < world.armies.len();
            if army.id != ArmyId::from_index(index)
                || (army.faction, army.field) != Army::slot_owner(world, index)
                || (given && army.dissolved)
                || (!given && !army.dissolved && army.name.is_empty())
                || ((army.field || army.dissolved)
                    && (army.parent.is_some() || army.commander.is_some()))
                || army.parent.is_some_and(|p| {
                    !self
                        .army(p)
                        .is_some_and(|a| a.field && !a.dissolved && a.faction == army.faction)
                })
            {
                return fail("army number or faction");
            }
            if army
                .commander
                .is_some_and(|c| c.index() >= world.commanders.len())
            {
                return fail("army commander");
            }
            check_plan(world, self, army)?;
        }

        for faction in (0..world.factions.len()).map(FactionId::from_index) {
            let corps = |a: &&Army| a.faction == faction && !a.field && !a.dissolved;
            if self.armies.iter().filter(corps).count() > Army::MAX_CORPS {
                return fail("corps count");
            }
        }

        if self.factions.len() != world.factions.len() {
            return fail("faction count");
        }
        for (index, book) in self.factions.iter().enumerate() {
            let FactionState {
                potential,
                gathered,
                repaired,
                built,
                mustered,
                wasted,
                raised,
                last_work: _, // 일의 번호와 함께 본다
                works,
                order,
                lost: _, // 어떤 수든 된다
                defeat,
            } = book;
            // 진 진영에는 사단도 일도 남지 않는다. 남아 있으면 엔진이 그대로 움직인다.
            let faction = FactionId::from_index(index);
            if defeat.is_some()
                && (!works.is_empty()
                    || !order.is_empty()
                    || self.divisions.iter().any(|d| d.faction == faction))
            {
                return fail("defeated faction");
            }
            if [potential, gathered, repaired, built, mustered, wasted]
                .iter()
                .any(|&&v| v < 0)
                || raised.len() != world.unit_types.len()
            {
                return fail("faction ledger");
            }
        }
        for (index, faction) in self.factions.iter().enumerate() {
            check_works(world, self, FactionId::from_index(index), faction)?;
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
            // 후퇴 중이 아니면서 남의 칸에 있는 사단은 거기 들어와 싸우는 사단뿐이다.
            let at_home = self.controller(division.location) == Some(division.faction);
            let entry_fits = match division.entry {
                Some(entry) => {
                    !at_home
                        && !division.retreating
                        && entry.tick <= self.tick
                        && known_province(entry.from)
                        && world.edge(entry.from, division.location).is_some()
                }
                None => {
                    (at_home || division.retreating)
                        && division.assignment != crate::Assignment::Withdraw
                }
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
            if let Some(army) = division.army {
                let fits = self
                    .army(army)
                    .is_some_and(|a| !a.field && !a.dissolved && a.faction == division.faction);
                if !fits {
                    return fail("division army");
                }
            }
            if division.assignment == crate::Assignment::Recovering
                && (division.post.is_none()
                    || division
                        .army
                        .and_then(crate::ArmyId::index)
                        .and_then(|i| Army::effective(&self.armies, i))
                        .and_then(|a| a.destination)
                        != division.post)
            {
                return fail("division recovery");
            }
            if division.post.is_some_and(|p| !known_province(p)) || division.planning < 0 {
                return fail("division post or planning");
            }
            if division.waypoints.len() > MAX_WAYPOINTS
                || (!division.waypoints.is_empty()
                    && (division.assignment != crate::Assignment::Manual || division.retreating))
                || division
                    .waypoints
                    .iter()
                    .any(|&p| !known_province(p) || !world.passable(p))
            {
                return fail("division waypoints");
            }
            // 경로의 한 걸음마다 앞 칸에서 이웃으로 들어갈 수 있어야 한다. 이동 단계가
            // 이것을 믿고 간선 비용을 찾는다.
            let mut from = division.location;
            for &to in &division.path {
                if to.index() >= world.provinces.len() || world.edge_cost(from, to).is_none() {
                    return fail("division path");
                }
                from = to;
            }
        }
        Ok(())
    }
}
