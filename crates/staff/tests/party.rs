//! 한 나라를 여럿이 맡은 판(party-plan.md). 사람마다 참모가 하나이고, 저마다 맡은 것만 다룬다.
//!
//! 여기의 [`Nation`]이 서버의 방이 할 일을 대신한다: 누가 무엇을 맡았는지의 표를 들고, 맡긴 계획을 서로에게 나눠 준다.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

mod common;

use std::collections::{BTreeMap, VecDeque};

use common::script::{Mood, Script};
use common::worlds::{self, Dice};
use common::{check_kept, latest};
use sim::testkit::{add_division, flood, grid, infantry, warship, without_products};
use sim::{
    ArmyId, Command, DivisionId, Engine, FactionId, Membership, Order as Basic, State, UnitTypeId,
    World,
};
use staff::{Charge, Map, Order, Plans, ProductionList, Refusal, Share, Staff, Task};
use view::View;

/// 누가 무엇을 맡았는가. 값은 자리의 번호다.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Table {
    corps: BTreeMap<(ArmyId, u64), usize>,
    /// 사단마다 맡은 사람. 군단의 것을 따르는 사단도 적어 둔다.
    divisions: BTreeMap<DivisionId, usize>,
    works: usize,
}

impl Table {
    /// 군단을 번호 순으로 `seats`명이 돌아가며 맡는다. 군단 없는 사단과 생산은 첫 사람의 것이다.
    fn deal(view: &View, seats: usize) -> Self {
        let mut table = Self::default();
        for (i, army) in view.armies.iter().enumerate() {
            table.corps.insert((army.id, army.founded), i % seats);
        }
        table.follow(view);
        table
    }

    /// 새 뷰에 맞춘다: 새 군단은 그 사단을 맡던 사람의 것이고, 새 사단은 군단이나 생산을 맡은 사람의 것이다.
    fn follow(&mut self, view: &View) {
        let own = view.divisions.iter();
        let own: Vec<_> = own
            .filter_map(|d| Some((d.id, d.own.as_ref()?.army)))
            .collect();
        let before = self.corps.clone();
        self.corps.clear();
        for army in &view.armies {
            let key = (army.id, army.founded);
            let mut troops = own.iter().filter(|(_, corps)| *corps == Some(army.id));
            let founder = troops.find_map(|(id, _)| self.divisions.get(id));
            let holder = before.get(&key).or(founder).copied();
            self.corps.insert(key, holder.unwrap_or(self.works));
        }
        let leads = |corps| {
            let mut all = self.corps.iter();
            all.find(|((id, _), _)| *id == corps).map(|(_, &seat)| seat)
        };
        let holder = |&(id, corps): &(DivisionId, Option<ArmyId>)| {
            let alone = || self.divisions.get(&id).copied().unwrap_or(self.works);
            (id, corps.and_then(leads).unwrap_or_else(alone))
        };
        self.divisions = own.iter().map(holder).collect();
    }

    fn charge(&self, view: &View, seat: usize) -> Charge {
        let corps = self.corps.iter().filter(|&(_, &s)| s == seat);
        let loose = view.divisions.iter();
        let loose = loose.filter(|d| d.own.as_ref().is_some_and(|own| own.army.is_none()));
        let (mine, theirs) = loose
            .map(|d| d.id)
            .partition(|id| self.divisions.get(id) == Some(&seat));
        Charge {
            corps: corps.map(|(&key, _)| key).collect(),
            divisions: mine,
            lent: theirs,
            works: self.works == seat,
        }
    }
}

fn number(seat: usize) -> u32 {
    u32::try_from(seat).unwrap() + 1
}

/// 여럿이 맡은 나라 하나.
struct Nation {
    faction: FactionId,
    map: Map,
    staffs: Vec<Staff>,
    table: Table,
    kept: Vec<Option<Plans>>,
    view: View,
    /// 브라우저의 참모처럼, 서버의 답을 기다리고 먼 걸음을 미루는가.
    live: bool,
    /// 자리마다 몇 번째 접속이고 그 접속에서 이동과 편입과 해체를 몇 개 냈는가.
    given: Vec<(u32, u32)>,
    /// 아직 답하지 않은 것: 자리, 접속, 번호.
    asked: Vec<(usize, u32, u32)>,
}

impl Nation {
    fn new(map: &Map, faction: FactionId, view: View, seats: usize) -> Self {
        let mut nation = Self {
            faction,
            map: map.clone(),
            staffs: Vec::new(),
            table: Table::deal(&view, seats),
            kept: vec![None; seats],
            view,
            live: false,
            given: vec![(0, 0); seats],
            asked: Vec::new(),
        };
        nation.staffs = (0..seats).map(|seat| nation.joined(seat, &[])).collect();
        nation
    }

    fn others(&self, seat: usize) -> Vec<Share> {
        let others = (0..self.kept.len()).filter(|&s| s != seat);
        let share = |s| Share {
            seat: number(s),
            charge: self.table.charge(&self.view, s),
            plans: self.kept[s].clone(),
        };
        others.map(share).collect()
    }

    /// 이 자리에 다시 접속한다. 서버가 맡아 둔 것만으로 시작한다.
    fn joined(&self, seat: usize, pending: &[Basic]) -> Staff {
        Staff::restart_sharing(
            self.map.clone(),
            self.faction,
            &self.view,
            pending,
            self.kept[seat].as_ref(),
            self.table.charge(&self.view, seat),
            self.others(seat),
        )
    }

    fn live(&mut self) {
        self.live = true;
        for staff in &mut self.staffs {
            staff.expect_answers();
            staff.defer_far_turns();
        }
    }

    /// 끊겼다가 다시 접속한다. 앞의 접속에 올 답은 오지 않는다.
    fn rejoin(&mut self, seat: usize, pending: &[Basic]) {
        self.staffs[seat] = self.joined(seat, pending);
        self.given[seat] = (self.given[seat].0 + 1, 0);
        if self.live {
            self.staffs[seat].expect_answers();
            self.staffs[seat].defer_far_turns();
        }
    }

    /// 서버가 답했다.
    fn answer(&mut self, asked: &[(usize, u32, u32)]) {
        for &(seat, join, number) in asked {
            if self.given[seat].0 == join {
                self.staffs[seat].hear(number);
            }
        }
    }

    /// 계획을 맡기고, 서버가 그것을 다른 사람들에게 나눠 준다.
    fn keep(&mut self, seat: usize) {
        check_kept(&mut self.staffs[seat], &self.map, self.faction);
        let plans = self.staffs[seat].plans();
        if self.kept[seat].as_ref() == Some(&plans) {
            return;
        }
        for other in (0..self.staffs.len()).filter(|&s| s != seat) {
            self.staffs[other].hear_plans(number(seat), plans.clone(), &self.view);
        }
        self.kept[seat] = Some(plans);
    }

    fn observe(&mut self, view: View) {
        self.table.follow(&view);
        self.view = view;
        for seat in 0..self.staffs.len() {
            let others = self.others(seat).into_iter();
            let others: Vec<_> = others.map(|share| (share.seat, share.charge)).collect();
            let charge = self.table.charge(&self.view, seat);
            self.staffs[seat].assume(Some(charge), &others);
            self.staffs[seat].observe(&self.view);
        }
    }

    /// 표를 `change`대로 고치고 모두에게 알린다.
    fn hand_over(&mut self, pending: &[Basic], change: impl FnOnce(&mut Table)) {
        for seat in 0..self.staffs.len() {
            self.keep(seat); // 넘겨주는 사람은 계획을 먼저 맡긴다
        }
        change(&mut self.table);
        self.table.follow(&self.view);
        for seat in 0..self.staffs.len() {
            let charge = self.table.charge(&self.view, seat);
            let others = self.others(seat);
            self.staffs[seat].share(&self.view, pending, Some(charge), others);
        }
        for seat in 0..self.staffs.len() {
            self.keep(seat);
        }
    }

    /// 자리마다 낼 명령. 계획을 먼저 맡긴다. 맡지 않은 것에 낸 것이 하나라도 있으면 실패다.
    fn commands(&mut self) -> Vec<Basic> {
        let mut out = Vec::new();
        for seat in 0..self.staffs.len() {
            self.keep(seat);
        }
        for seat in 0..self.staffs.len() {
            for order in self.staffs[seat].commands() {
                self.check(seat, &order);
                let grouped = matches!(order, Basic::Assign { .. } | Basic::DissolveCorps { .. });
                if grouped || order.division().is_some() {
                    let (join, number) = &mut self.given[seat];
                    *number += 1;
                    self.asked.push((seat, *join, *number));
                }
                out.push(order);
            }
        }
        out
    }

    fn check(&self, seat: usize, order: &Basic) {
        let mine = |id: &DivisionId| self.table.divisions.get(id) == Some(&seat);
        let tick = self.view.tick;
        if let Some(id) = order.division() {
            assert!(mine(&id), "tick {tick}: seat {seat} gave {order:?}");
        } else if let Basic::Assign { divisions, .. } = order {
            assert!(divisions.iter().all(mine), "tick {tick}: {order:?}");
        } else if let Basic::DissolveCorps { army } = order {
            let holder = self.table.corps.get(&(army.id, army.founded));
            assert_eq!(holder, Some(&seat), "tick {tick}: {order:?}");
        } else {
            assert_eq!(self.table.works, seat, "tick {tick}: {order:?}");
        }
    }

    /// 플레이어의 명령 하나를, 그것이 가리키는 것을 맡은 사람의 참모에게 준다. 여럿의 것이 섞였으면 아무에게도 주지 않는다.
    fn order(&mut self, order: &Order) {
        if let Some(seat) = self.holder(order) {
            let _ = self.staffs[seat].order(order);
        }
    }

    fn holder(&self, order: &Order) -> Option<usize> {
        let corps = |id: ArmyId| {
            let mut all = self.table.corps.iter();
            all.find(|((corps, _), _)| *corps == id).map(|(_, &s)| s)
        };
        let of = |id: &DivisionId| self.table.divisions.get(id).copied();
        match order {
            Order::Move { division, .. }
            | Order::MoveNext { division, .. }
            | Order::Recall { division } => of(division),
            Order::Queue { army, .. }
            | Order::Replace { army, .. }
            | Order::Start { army }
            | Order::Stop { army }
            | Order::Cancel { army }
            | Order::MoveArmy { army, .. }
            | Order::MoveArmyNext { army, .. }
            | Order::Receive { army, .. }
            | Order::Favor { army, .. } => corps(*army),
            Order::Assign { divisions, to } => {
                let mut all = divisions.iter().filter_map(of).collect::<Vec<_>>();
                if let Membership::Corps(army) = to {
                    all.push(corps(army.id)?);
                }
                let first = *all.first()?;
                all.iter().all(|&s| s == first).then_some(first)
            }
            Order::SetProduction(_) | Order::Rally { .. } => Some(self.table.works),
            _ => None,
        }
    }
}

/// 한 참모가 맡은 판과 여럿이 나눠 맡은 판을 나란히 돌린다.
struct Pair {
    world: World,
    map: Map,
    engine: Engine,
    /// 한 사람이 맡은 나라의 판과 그 참모들.
    alone: (State, Vec<Staff>),
    /// 여럿이 맡은 나라의 판.
    shared: (State, Vec<Nation>),
    /// 명령이 서버에 닿기까지의 틱.
    lag: usize,
    under_way: [VecDeque<Vec<Command>>; 2],
}

impl Pair {
    fn new(world: World, seed: u64, seats: usize, lag: usize) -> Self {
        let mut engine = Engine::new(world.clone());
        let state = engine.initial_state(seed);
        let map = Map::of(&world);
        let factions = (0..map.factions).map(FactionId::from_index);
        let views = factions.map(|f| (f, View::build(&world, &state, f)));
        let views: Vec<_> = views.collect();
        let whole = views.iter();
        let whole = whole.map(|(f, view)| Staff::restart(map.clone(), *f, view, &[], None));
        let nations = views.iter();
        let nations = nations.map(|(f, view)| Nation::new(&map, *f, view.clone(), seats));
        Self {
            alone: (state.clone(), whole.collect()),
            shared: (state, nations.collect()),
            world,
            map,
            engine,
            lag,
            under_way: Default::default(),
        }
    }

    /// 나라마다의 명령을 두 판에 똑같이 주고 한 틱을 돌린다.
    fn step(&mut self, orders: &[(FactionId, Order)], works: &[Command]) {
        for (faction, order) in orders {
            let nation = &mut self.shared.1[faction.index()];
            if nation.holder(order).is_some() {
                nation.order(order);
                let _ = self.alone.1[faction.index()].order(order);
            }
        }
        let mut given = [works.to_vec(), works.to_vec()];
        for f in 0..self.map.factions {
            let faction = FactionId::from_index(f);
            let command = |order| Command { faction, order };
            let whole = latest(self.alone.1[f].commands());
            given[0].extend(whole.into_iter().map(command));
            let split = latest(self.shared.1[f].commands());
            given[1].extend(split.into_iter().map(command));
        }
        let states = [&mut self.alone.0, &mut self.shared.0];
        for ((state, queue), given) in states.into_iter().zip(&mut self.under_way).zip(given) {
            queue.push_back(given);
            if queue.len() > self.lag {
                let commands = queue.pop_front().unwrap();
                self.engine.step(state, &commands);
            } else {
                self.engine.step(state, &[]);
            }
        }
        for f in 0..self.map.factions {
            let faction = FactionId::from_index(f);
            let view = View::build(&self.world, &self.alone.0, faction);
            self.alone.1[f].observe(&view);
            let view = View::build(&self.world, &self.shared.0, faction);
            self.shared.1[f].observe(view);
        }
    }

    fn is_over(&self) -> bool {
        self.alone.0.is_over(&self.world)
    }
}

/// 각본이 낸 것 가운데 이 검사에 쓰는 것. 야전군은 한 사람의 군단으로만 만들 수 있어, 나누면 다른 판이 된다.
fn plays_alike(order: &Order) -> bool {
    !matches!(
        order,
        Order::CreateField { .. }
            | Order::DisbandField { .. }
            | Order::AttachCorps { .. }
            | Order::AssignSector { .. }
    )
}

fn everything_on(map: &Map) -> Order {
    let mut list = ProductionList::standard(map);
    list.lines.iter_mut().for_each(|line| line.1 = true);
    Order::SetProduction(list)
}

/// 군단을 나눠 맡아도 한 사람이 맡은 판과 틱마다 똑같다. 생산과 보급은 한 사람이 맡는다.
#[test]
fn a_nation_that_is_shared_plays_as_if_one_had_it() {
    let moods = [Mood::Mainland, Mood::Everything, Mood::Sweep];
    let mut marches = 0;
    for seed in 0..30_usize {
        let (seats, lag) = (2 + usize::from(seed % 5 == 4), [0, 0, 2, 5][seed % 4]);
        let salt = u64::try_from(seed).unwrap();
        let world = worlds::random(salt);
        let mut pair = Pair::new(world, salt, seats, lag);
        let factions = (0..pair.map.factions).map(FactionId::from_index);
        let mut scripts: Vec<_> = factions
            .map(|f| Script::new(f, salt, moods[seed % 3]))
            .collect();
        while pair.alone.0.tick < 200 && !pair.is_over() {
            let (mut orders, mut works) = (Vec::new(), Vec::new());
            for (f, script) in scripts.iter_mut().enumerate() {
                let faction = FactionId::from_index(f);
                let view = pair.shared.1[f].view.clone();
                if pair.alone.0.tick == 0 && seed % 2 == 0 {
                    orders.push((faction, everything_on(&pair.map)));
                    for army in &view.armies {
                        let receive = Order::Receive {
                            army: army.id,
                            on: true,
                        };
                        orders.push((faction, receive));
                    }
                }
                let given = script.orders(&pair.world, &view, &mut pair.alone.1[f]);
                let given = given.into_iter().filter(plays_alike);
                orders.extend(given.map(|order| (faction, order)));
                works.extend(script.works(&pair.world, &view));
            }
            pair.step(&orders, &works);
            marches += pair.under_way[1].iter().flatten().count();
            let (alone, shared) = (&pair.alone.0, &pair.shared.0);
            assert_eq!(
                alone.hash(),
                shared.hash(),
                "seed {seed}, tick {}",
                alone.tick
            );
        }
    }
    assert!(marches > 100, "{marches}");
}

/// 진짜 지도에서도 같다. 판 도중에 생산을 넘기고, 다음에 군단을 넘겨도 그렇다.
#[test]
fn a_shared_nation_on_the_maps_of_the_game() {
    for (name, lag) in [("north-africa", 0), ("north-africa", 3), ("duel", 0)] {
        let world = worlds::scenario(name);
        let mut pair = Pair::new(world, 7, 2, lag);
        let places: Vec<_> = (0..2)
            .map(|f| {
                pair.alone
                    .0
                    .divisions
                    .iter()
                    .find(|d| d.faction.index() == f)
                    .unwrap()
                    .location
            })
            .collect();
        for tick in 0..400_u64 {
            let mut orders = Vec::new();
            for f in 0..2 {
                let faction = FactionId::from_index(f);
                let foe = places[1 - f];
                let corps: Vec<_> = pair.shared.1[f].view.armies.iter().map(|a| a.id).collect();
                if tick == 0 {
                    orders.push(everything_on(&pair.map));
                }
                for (i, &army) in corps.iter().enumerate() {
                    let queue = |order_id, task| Order::Queue {
                        army,
                        order_id,
                        task,
                    };
                    match (tick, i % 2) {
                        (0, 0) => orders.extend([
                            queue(1, Task::Front(foe)),
                            Order::Start { army },
                            Order::Receive { army, on: true },
                        ]),
                        (0, _) => orders.extend([
                            queue(1, Task::Destroy(foe)),
                            Order::Start { army },
                            Order::Receive { army, on: true },
                        ]),
                        (200, 0) => orders.extend([
                            Order::Cancel { army },
                            queue(2, Task::Destroy(foe)),
                            Order::Start { army },
                        ]),
                        _ => {}
                    }
                }
                let all: Vec<_> = orders.drain(..).map(|o| (faction, o)).collect();
                for (faction, order) in all {
                    pair.shared.1[f].order(&order);
                    let _ = pair.alone.1[faction.index()].order(&order);
                }
            }
            if tick == 150 {
                // 생산을 넘겨받은 참모는 맡긴 계획에서 새로 시작한다. 한 사람이 그 틱에 다시 접속한 것과 같아야 한다.
                for (f, staff) in pair.alone.1.iter_mut().enumerate() {
                    let faction = FactionId::from_index(f);
                    let view = View::build(&pair.world, &pair.alone.0, faction);
                    let waiting = pair.under_way[0].iter().flatten();
                    let waiting = waiting.filter(|c| c.faction == faction);
                    let pending = latest(waiting.map(|c| c.order.clone()).collect());
                    let plans = staff.plans();
                    let map = pair.map.clone();
                    *staff = Staff::restart(map, faction, &view, &pending, Some(&plans));
                }
            }
            for nation in &mut pair.shared.1 {
                let waiting = pair.under_way[1].iter().flatten();
                let waiting = waiting.filter(|c| c.faction == nation.faction);
                let pending = latest(waiting.map(|c| c.order.clone()).collect());
                match tick {
                    150 => nation.hand_over(&pending, |table| table.works = 1),
                    250 => nation.hand_over(&pending, |table| {
                        *table.corps.values_mut().next().unwrap() = 1;
                    }),
                    _ => {}
                }
            }
            pair.step(&[], &[]);
            assert_eq!(
                pair.alone.0.hash(),
                pair.shared.0.hash(),
                "{name}, lag {lag}, tick {tick}"
            );
        }
    }
}

/// 판이 흐르는 동안 군단, 사단, 생산을 이리저리 넘긴다. 야전군이 있고, 명령이 늦게 닿고, 이따금 누가 다시 접속한다.
///
/// 어느 틱에도 맡지 않은 것에 명령하지 않고([`Nation::check`]), 넘긴 것만으로는 아무도 새로 움직이지 않는다.
#[test]
fn what_is_handed_over_goes_on_as_it_was() {
    let moods = [Mood::Everything, Mood::Field, Mood::Sectors, Mood::Mainland];
    let (mut handed, mut quiet, mut moved) = (0, 0, Vec::new());
    for seed in 0..80_usize {
        let salt = u64::try_from(seed).unwrap();
        let world = worlds::random(salt);
        let mut dice = Dice::new(salt ^ 0xBEEF);
        let lag = [0, 0, 1, 4][seed % 4];
        let seats = 2 + seed % 2;
        let mut pair = Pair::new(world, salt, seats, lag);
        let fielded = matches!(moods[seed % 4], Mood::Field | Mood::Sectors);
        let mut scripts: Vec<Vec<_>> = (0..pair.map.factions)
            .map(|f| {
                let script = |s| {
                    let salt = salt * 31 + u64::try_from(s).unwrap();
                    Script::new(FactionId::from_index(f), salt, moods[seed % 4])
                };
                (0..seats).map(script).collect()
            })
            .collect();
        if seed % 8 >= 4 {
            pair.shared.1.iter_mut().for_each(Nation::live);
        }
        let mut queue: VecDeque<Vec<Command>> = VecDeque::new();
        let mut answers: VecDeque<Vec<_>> = VecDeque::new();
        while pair.shared.0.tick < 200 && !pair.shared.0.is_over(&pair.world) {
            let mut given = Vec::new();
            for (f, scripts) in scripts.iter_mut().enumerate() {
                let faction = FactionId::from_index(f);
                let nation = &mut pair.shared.1[f];
                if pair.shared.0.tick == 0 {
                    let order = everything_on(&pair.map);
                    let other = 1 - nation.table.works;
                    assert_eq!(
                        nation.staffs[other].order(&order),
                        Err(Refusal::NotYourCharge)
                    );
                    nation.order(&order);
                }
                for (seat, script) in scripts.iter_mut().enumerate() {
                    let view = nation.view.clone();
                    let orders = script.orders(&pair.world, &view, &mut nation.staffs[seat]);
                    for order in orders {
                        let _ = nation.staffs[seat].order(&order);
                    }
                }
                let mut out = latest(nation.commands());
                if dice.roll(12) == 0 {
                    let waiting = queue.iter().flatten();
                    let waiting = waiting.filter(|c| c.faction == faction);
                    let waiting = waiting.map(|c| c.order.clone());
                    let pending = latest(waiting.chain(out.iter().cloned()).collect());
                    let before: usize = doing(nation);
                    let seats = nation.staffs.len();
                    let (corps, loose) = (dice.roll(3), dice.roll(4) == 0);
                    let (to, works) = (dice.roll(seats), dice.roll(3) == 0);
                    nation.hand_over(&pending, |table| {
                        let keys: Vec<_> = table.corps.keys().copied().collect();
                        for _ in 0..=corps {
                            if let Some(key) = dice.pick(&keys) {
                                table.corps.insert(*key, to);
                            }
                        }
                        if works {
                            table.works = to;
                        }
                        if loose {
                            table.divisions.values_mut().for_each(|s| *s = to);
                        }
                    });
                    let tick = nation.view.tick;
                    handed += 1;
                    let more = nation.commands();
                    let more = more.iter().filter(|o| o.division().is_some()).count();
                    if !fielded && lag == 0 {
                        assert_eq!(doing(nation), before, "seed {seed}, tick {tick}");
                        if more == 0 {
                            quiet += 1;
                        } else {
                            moved.push((seed, tick, more));
                        }
                    }
                } else if dice.roll(25) == 0 {
                    let seat = dice.roll(nation.staffs.len());
                    let waiting = queue.iter().flatten().filter(|c| c.faction == faction);
                    let waiting = waiting.map(|c| c.order.clone());
                    let pending = latest(waiting.chain(out.iter().cloned()).collect());
                    nation.rejoin(seat, &pending);
                }
                out.extend(nation.commands());
                let out = latest(out).into_iter();
                given.extend(out.map(|order| Command { faction, order }));
            }
            queue.push_back(given);
            let nations = pair.shared.1.iter_mut();
            answers.push_back(nations.map(|n| std::mem::take(&mut n.asked)).collect());
            let now = if queue.len() > lag {
                queue.pop_front()
            } else {
                None
            };
            pair.engine
                .step(&mut pair.shared.0, &now.unwrap_or_default());
            if answers.len() > lag {
                let heard = answers.pop_front().unwrap();
                for (nation, asked) in pair.shared.1.iter_mut().zip(&heard) {
                    nation.answer(asked);
                }
            }
            for nation in &mut pair.shared.1 {
                let view = View::build(&pair.world, &pair.shared.0, nation.faction);
                nation.observe(view);
            }
        }
    }
    println!("handed {handed}, quiet {quiet}, moved {moved:?}");
    assert!(handed > 100, "{handed}");
    assert!(quiet > 100 && moved.is_empty(), "{moved:?}");
}

/// 나라에서 실행 중인 작전과 집결의 수.
fn doing(nation: &mut Nation) -> usize {
    let staffs = nation.staffs.iter_mut();
    staffs
        .map(|staff| staff.armies().filter(|a| !a.field && a.active()).count())
        .sum()
}

/// 사단을 군단에서 빼고 친구의 군단에 넣는다. 닿기 전에는 여전히 내 것이고, 닿으면 친구가 부린다.
#[test]
fn a_division_goes_into_the_corps_of_a_friend() {
    let world = worlds::scenario("north-africa");
    let mut pair = Pair::new(world, 7, 2, 0);
    let nation = &mut pair.shared.1[0];
    let corps = |seat| {
        let mut all = nation.table.corps.iter();
        all.find(|&(_, &s)| s == seat)
            .map(|(&(id, founded), _)| id.since(founded))
            .unwrap()
    };
    let (mine, theirs) = (corps(0), corps(1));
    let member = |d: &&view::DivisionView| d.own.as_ref().is_some_and(|o| o.army == Some(mine.id));
    let id = nation.view.divisions.iter().find(member).unwrap().id;
    let to = Membership::Corps(theirs);
    let divisions = vec![id];
    let stranger = nation.staffs[1].order(&Order::Assign {
        divisions: divisions.clone(),
        to,
    });
    assert_eq!(stranger, Err(Refusal::NotYourDivision));
    nation.staffs[0]
        .order(&Order::Assign { divisions, to })
        .unwrap();
    for _ in 0..3 {
        pair.step(&[], &[]);
    }
    let nation = &mut pair.shared.1[0];
    assert_eq!(nation.table.divisions[&id], 1);
    let mut has = |seat: usize| nation.staffs[seat].divisions().iter().any(|d| d.id == id);
    assert!(!has(0) && has(1));
}

/// 친구가 떠나 혼자가 되면 모두 내 것이고, 걸어 둔 것이 그대로 이어진다.
#[test]
fn the_one_who_is_left_goes_on_with_everything() {
    let world = worlds::scenario("north-africa");
    let mut pair = Pair::new(world, 7, 2, 0);
    let foe = pair
        .shared
        .0
        .divisions
        .iter()
        .find(|d| d.faction.index() == 1)
        .unwrap()
        .location;
    let nation = &mut pair.shared.1[0];
    let all: Vec<_> = nation.view.armies.iter().map(|a| a.id).collect();
    for &army in &all {
        nation.order(&Order::Queue {
            army,
            order_id: 1,
            task: Task::Destroy(foe),
        });
        nation.order(&Order::Start { army });
    }
    for _ in 0..60 {
        pair.step(&[], &[]);
    }
    let nation = &mut pair.shared.1[0];
    nation.commands();
    nation.keep(0);
    nation.keep(1);
    let active = doing(nation);
    let view = nation.view.clone();
    nation.staffs[0].share(&view, &[], None, Vec::new());
    let left = &mut nation.staffs[0];
    let moves = left
        .commands()
        .iter()
        .filter(|o| o.division().is_some())
        .count();
    assert_eq!(moves, 0);
    assert_eq!(left.armies().filter(|a| a.active()).count(), active);
    assert!(active > 1);
    let own = view.divisions.iter().filter(|d| d.own.is_some()).count();
    assert_eq!(left.divisions().len(), own);
}

/// 첫 나라의 첫 사람에게 넷째까지의 군단을 주고, 앞의 둘을 야전군으로 묶는다.
fn with_field(pair: &mut Pair) -> (Vec<ArmyId>, ArmyId) {
    let nation = &mut pair.shared.1[0];
    let corps: Vec<_> = nation.view.armies.iter().map(|a| a.id).take(4).collect();
    nation.hand_over(&[], |table| {
        for ((id, _), seat) in &mut table.corps {
            *seat = usize::from(*id == corps[2] || *id == corps[3]);
        }
    });
    let mut fields = Vec::new();
    for (seat, pair) in [(0, [corps[0], corps[1]]), (1, [corps[2], corps[3]])] {
        let staff = &mut nation.staffs[seat];
        staff.order(&Order::CreateField { army: pair[0] }).unwrap();
        let field = staff.armies().find(|a| a.field).unwrap().id;
        let army = pair[1];
        let field = Some(field);
        staff.order(&Order::AttachCorps { army, field }).unwrap();
        fields.extend(field);
    }
    assert_eq!(fields[0], fields[1]); // 번호는 사람마다 따로 센다
    (corps, fields[0])
}

fn parents(staff: &mut Staff, corps: &[ArmyId]) -> Vec<Option<ArmyId>> {
    let all: BTreeMap<_, _> = staff.armies().map(|a| (a.id, a.parent)).collect();
    corps.iter().map(|id| all[id]).collect()
}

/// 야전군의 군단이 모두 넘어가면 야전군째 넘어가고, 받는 사람의 야전군과 번호가 겹치지 않는다.
#[test]
fn a_field_army_goes_whole() {
    let mut pair = Pair::new(worlds::scenario("north-africa"), 7, 2, 0);
    let (corps, field) = with_field(&mut pair);
    let nation = &mut pair.shared.1[0];
    nation.hand_over(&[], |table| table.corps.values_mut().for_each(|s| *s = 1));
    let parents = parents(&mut nation.staffs[1], &corps);
    assert_eq!(parents[2..], [Some(field); 2]);
    assert!(parents[0].is_some() && parents[0] == parents[1] && parents[0] != Some(field));
    assert!(nation.staffs[0].armies().all(|a| a.dissolved || a.field));
    assert_eq!(
        nation.staffs[0].armies().filter(|a| !a.dissolved).count(),
        0
    );
}

/// 일부만 넘어가는 군단은 야전군에서 빠지고, 야전군은 남은 군단과 함께 남는다.
#[test]
fn a_corps_that_goes_alone_leaves_its_field_army() {
    let mut pair = Pair::new(worlds::scenario("north-africa"), 7, 2, 0);
    let (corps, field) = with_field(&mut pair);
    let nation = &mut pair.shared.1[0];
    nation.hand_over(&[], |table| {
        let mut all = table.corps.iter_mut();
        *all.find(|((id, _), _)| *id == corps[1]).unwrap().1 = 1;
    });
    assert_eq!(
        parents(&mut nation.staffs[1], &corps[1..]),
        [None, Some(field), Some(field)]
    );
    assert_eq!(parents(&mut nation.staffs[0], &corps[..1]), [Some(field)]);
}

/// 넘겨받은 그 틱에 바로 명령할 수 있다. 멈춘 판에서는 다음 뷰가 오지 않는다.
#[test]
fn what_was_just_received_can_be_ordered_at_once() {
    let mut pair = Pair::new(worlds::scenario("north-africa"), 7, 2, 0);
    let nation = &mut pair.shared.1[0];
    nation.hand_over(&[], |table| table.corps.values_mut().for_each(|s| *s = 1));
    let own = nation.view.divisions.iter();
    let mut own = own.filter(|d| d.own.as_ref().is_some_and(|o| o.army.is_some()));
    let moved = own.find_map(|d| {
        let edges = &pair.world.province(d.province).edges;
        edges.iter().find_map(|e| {
            let to = Order::Move {
                division: d.id,
                destination: e.to,
            };
            nation.staffs[1].order(&to).ok().map(|()| d.id)
        })
    });
    let moved = moved.unwrap();
    let orders = nation.staffs[1].commands();
    assert!(
        orders.iter().any(|o| o.division() == Some(moved)),
        "{orders:?}"
    );
}

/// 바다를 건너던 호위와 지키던 함대가 그대로 넘어간다.
#[test]
fn an_escort_and_a_fleet_go_on_at_sea() {
    // 한 줄: 우리 땅 0~2, 바다 3~8, 우리 땅 9, 적의 땅 10~11.
    let side = FactionId::from_index;
    let at = sim::ProvinceId::from_index;
    let mut world = grid(12, 1, 2, 0);
    world.initial_control.fill(Some(side(0)));
    for p in [10, 11] {
        world.initial_control[p] = Some(side(1));
    }
    for p in 3..=8 {
        flood(&mut world, p, &[p - 1, p + 1]);
    }
    without_products(&mut world);
    world.unit_types = vec![infantry(), warship()];
    for (faction, p) in [(0, 2), (0, 3), (0, 4), (0, 0), (1, 11)] {
        add_division(&mut world, faction, p, None);
        let naval = (3..=8).contains(&p);
        world.initial_divisions.last_mut().unwrap().unit_type = UnitTypeId(u16::from(naval));
    }
    let mut pair = Pair::new(world, 1, 2, 0);
    let (troop, ship, guard) = (DivisionId(1), DivisionId(2), DivisionId(3));
    let staff = &mut pair.shared.1[0].staffs[0];
    let order = Order::AssignShips {
        ships: vec![guard],
        fleet: Some(9),
    };
    staff.order(&order).unwrap();
    let order = Order::Escort {
        ships: vec![ship],
        troops: vec![troop],
        to: at(9),
    };
    staff.order(&order).unwrap();
    for _ in 0..12 {
        pair.step(&[], &[]);
    }
    let nation = &mut pair.shared.1[0];
    let before = nation.staffs[0].escorts().to_vec();
    assert!(before.len() == 1 && before[0].sailing, "{before:?}");
    nation.hand_over(&[], |table| {
        table.divisions.values_mut().for_each(|s| *s = 1)
    });
    assert_eq!(nation.staffs[1].escorts(), before);
    assert_eq!(nation.staffs[0].escorts(), []);
    let ships: Vec<_> = nation.staffs[1]
        .fleets()
        .iter()
        .flat_map(|f| f.ships.clone())
        .collect();
    assert!(ships.contains(&guard), "{ships:?}");
    assert!(nation.staffs[0].fleets().iter().all(|f| f.ships.is_empty()));
    for _ in 0..150 {
        pair.step(&[], &[]);
    }
    let landed = pair
        .shared
        .0
        .divisions
        .iter()
        .find(|d| d.id == troop)
        .unwrap();
    assert_eq!(landed.location, at(9));
}

/// 새 사단 받기와 먼저 채우기는 그 군단을 맡은 사람이 정하고, 생산을 맡은 사람의 참모가 따른다.
#[test]
fn the_marks_of_a_friend_reach_the_one_who_runs_production() {
    let mut pair = Pair::new(worlds::scenario("north-africa"), 7, 2, 0);
    let nation = &mut pair.shared.1[0];
    let army = *nation.table.corps.iter().find(|&(_, &s)| s == 1).unwrap().0;
    let army = army.0;
    for on in [true, false] {
        nation.staffs[1]
            .order(&Order::Receive { army, on })
            .unwrap();
        nation.staffs[1].order(&Order::Favor { army, on }).unwrap();
        nation.keep(1);
        let works = &nation.staffs[0];
        assert_eq!(works.receivers().iter().any(|r| r.army == army), on);
        assert_eq!(works.favored().contains(&army), on);
    }
}

/// 해체한 군단의 번호는 새 군단이 다시 쓴다. 표가 늦게 와도, 내가 맡던 번호라고 친구의 새 군단에 든 사단을 부리지 않는다.
#[test]
fn a_new_corps_with_an_old_number_is_not_mine() {
    let mut pair = Pair::new(worlds::scenario("north-africa"), 7, 2, 0);
    let nation = &mut pair.shared.1[0];
    let (&(army, founded), _) = nation.table.corps.iter().find(|&(_, &s)| s == 0).unwrap();
    let mut view = nation.view.clone();
    view.tick += 1;
    let reborn = view.armies.iter_mut().find(|a| a.id == army).unwrap();
    reborn.founded = founded + 1;
    let own = view.divisions.iter();
    let own = own.filter(|d| d.own.as_ref().is_some_and(|o| o.army == Some(army)));
    let troops: Vec<_> = own.map(|d| d.id).collect();
    assert!(!troops.is_empty());
    for staff in &mut nation.staffs {
        staff.observe(&view);
        assert!(staff.divisions().iter().all(|d| !troops.contains(&d.id)));
        assert!(staff.armies().all(|a| a.id != army || a.dissolved));
    }
}

/// 화면이 받는 계획에는 친구의 군단이 하는 일도 친구가 보는 그대로 있다. 야전군의 번호만 내 것과 겹치지 않게 다르다.
#[test]
fn the_screen_is_told_what_the_corps_of_a_friend_do() {
    let mut pair = Pair::new(worlds::scenario("north-africa"), 7, 2, 0);
    let (corps, field) = with_field(&mut pair);
    let own = |d: &&sim::Division| d.faction.index() == 1;
    let foe = pair.shared.0.divisions.iter().find(own).unwrap().location;
    let nation = &mut pair.shared.1[0];
    for (seat, army) in [(0, field), (1, field)] {
        let task = Task::Destroy(foe);
        let order_id = 1;
        let queue = Order::Queue {
            army,
            order_id,
            task,
        };
        nation.staffs[seat].order(&queue).unwrap();
        nation.staffs[seat].order(&Order::Start { army }).unwrap();
    }
    for _ in 0..30 {
        pair.step(&[], &[]);
    }
    let nation = &mut pair.shared.1[0];
    nation.commands();
    let plans: Vec<_> = nation
        .staffs
        .iter_mut()
        .map(proto::staff::plan_message)
        .collect();
    let mut late = 0;
    for (seat, plan) in plans.iter().enumerate() {
        let own = nation.view.divisions.iter().filter(|d| d.own.is_some());
        assert_eq!(plan.divisions.len(), own.count());
        assert!(plan.armies.is_sorted_by_key(|a| a.id));
        for (nth, &id) in corps.iter().enumerate() {
            let find = |plan: &proto::pb::StaffPlan, id| {
                plan.armies.iter().find(|a| a.id == id).cloned().unwrap()
            };
            let (here, there) = (find(plan, id.0), find(&plans[1 - seat], id.0));
            assert_eq!(here.parent == field.0, nth / 2 == seat);
            let mut shown = find(plan, here.parent);
            let theirs = find(&plans[1 - seat], there.parent);
            assert!(shown.running && !shown.queue.is_empty());
            shown.id = theirs.id;
            assert_eq!(shown, theirs);
        }
        for d in &plan.divisions {
            let there = plans[1 - seat]
                .divisions
                .iter()
                .find(|o| o.id == d.id)
                .unwrap();
            let seen = nation.view.division(DivisionId(d.id)).unwrap();
            let now = seen.own.as_ref().unwrap().path.iter().map(|p| p.0);
            let now: Vec<_> = now.collect();
            let mut shown = d.clone();
            // 친구가 이 틱에 막 정한 이동은 다음 뷰부터 보인다. 그때까지는 서버에서 지금 걷는 길이다. 후퇴의 길은 화면이 뷰에서 읽는다.
            if seen.retreating || shown.path == now {
                late += usize::from(!seen.retreating && now != there.path);
                shown.path.clone_from(&there.path);
            }
            assert_eq!(&shown, there, "seat {seat}");
        }
    }
    assert!(late < 4, "{late}");
}
