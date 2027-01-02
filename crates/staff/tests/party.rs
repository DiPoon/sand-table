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
use sim::testkit::{add_army, add_division, flood, grid, infantry, warship, without_products};
use sim::{
    ArmyId, Command, DivisionId, Engine, FactionId, Membership, Order as Basic, State, UnitTypeId,
    World,
};
use staff::{
    Change, Charge, Map, Order, Parted, Plans, ProductionList, Refusal, Share, Staff, Task,
};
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

/// 바다를 사이에 두고 마주 보는 두 나라. 첫 나라의 만 안은 바다 한 칸이 세 해안에 닿는다.
fn bay() -> World {
    // `A`는 첫 나라의 땅, `B`는 둘째 나라의 땅이다. 만 안의 바다 한 칸이 세 해안에 닿는다.
    let rows = ["AAAA~~B", "AAA~~~B", "AAAA~~B", "AAA~~~B", "AAAA~~B"];
    let cells: Vec<char> = rows.iter().flat_map(|row| row.chars()).collect();
    let mut world = grid(7, 5, 2, 0);
    without_products(&mut world);
    world.unit_types = vec![infantry(), warship()];
    for (at, cell) in cells.iter().enumerate() {
        let owner = match cell {
            'A' => Some(FactionId::from_index(0)),
            'B' => Some(FactionId::from_index(1)),
            _ => None,
        };
        world.initial_control[at] = owner;
        (world.provinces[at].hub, world.provinces[at].factory) = (0, u8::from(at % 7 == 0));
    }
    for at in (0..cells.len()).filter(|&at| cells[at] == '~') {
        let beside = |n: &usize| (n / 7).abs_diff(at / 7) + (n % 7).abs_diff(at % 7) == 1;
        let near: Vec<_> = (0..cells.len()).filter(beside).collect();
        flood(&mut world, at, &near);
    }
    world
}

/// 바닷가를 군단 둘이 지키는데, 적의 사단 둘이 앞바다를 오간다. 사단은 첫 나라에 `ours`개이고, 넷 가운데 `to_a`개씩이 첫 군단에
/// 든다. 첫 나라를 `seats`명이 맡고, `again`틱마다 모두 다시 접속한다(0이면 하지 않고,
/// 다시 접속하지 않는 혼자의 판과 틱마다 견준다).
fn guard_the_bay(ours: u32, to_a: u32, seats: usize, again: u64) -> Pair {
    let mut world = bay();
    let corps = ["A", "B"].map(|name| add_army(&mut world, 0, name));
    for i in 0..ours {
        add_division(&mut world, 0, 14, Some(corps[usize::from(i % 4 >= to_a)]));
    }
    for at in [12, 26] {
        add_division(&mut world, 1, at, None);
    }
    let mut pair = Pair::new(world, 1, seats, 0);
    for tick in 0..260 {
        let mut orders = Vec::new();
        if tick == 0 {
            for army in corps {
                let front = Order::Queue {
                    army,
                    order_id: 1,
                    task: Task::Front(sim::ProvinceId(0)),
                };
                orders.extend([front, Order::Start { army }].map(|o| (0, o)));
            }
        }
        for (at, division, to) in [(60, 1, 10), (120, 2, 24), (180, 1, 11)] {
            let sail = Order::Move {
                division: DivisionId(ours + division),
                destination: sim::ProvinceId(to),
            };
            orders.extend((tick == at).then_some((1, sail)));
        }
        let orders = orders.into_iter();
        let orders: Vec<_> = orders.map(|(f, o)| (FactionId::from_index(f), o)).collect();
        pair.step(&orders, &[]);
        if again > 0 && tick % again == again - 1 {
            let nation = &mut pair.shared.1[0];
            (0..seats).for_each(|seat| nation.keep(seat));
            (0..seats).for_each(|seat| nation.rejoin(seat, &[]));
        } else if again == 0 {
            let (alone, shared) = (pair.alone.0.hash(), pair.shared.0.hash());
            assert_eq!(alone, shared, "{ours} divisions, {to_a} to A, tick {tick}");
        }
    }
    pair
}

/// 앞바다의 적이 어느 해안으로 올지를 두 사람이 똑같이 본다: 사단을 많이 보낸 쪽인데, 친구의 사단도 센다. 바닷가를 함께 지키는 판도 한
/// 사람이 맡은 판과 같다. 자꾸 다시 접속해도 그렇다.
#[test]
fn two_who_guard_the_coast_see_the_enemy_come_to_the_same_shore() {
    for (ours, to_a) in (2..8).flat_map(|n| [(n, 1), (n, 2), (n, 3)]) {
        guard_the_bay(ours, to_a, 2, 0);
        let again = [1, 2].map(|seats| guard_the_bay(ours, to_a, seats, 1));
        let [one, two] = again.map(|pair| pair.shared.0.hash());
        assert_eq!(one, two, "{ours} divisions, {to_a} to A, joining again");
    }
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

/// 혼자 하던 판에 늦게 온 친구가 맡은 것 없이 앉아도, 하던 작전은 틱마다 그대로다. 친구의 참모는 아무 명령도 내지 않는다.
#[test]
fn a_friend_who_comes_late_changes_nothing_of_what_goes_on() {
    let mut marches = 0;
    for seed in 0..12_u64 {
        let world = worlds::random(seed);
        let map = Map::of(&world);
        let mut engine = Engine::new(world.clone());
        let us = FactionId::from_index(0);
        // 친구가 오지 않는 판과 오는 판.
        let mut games = [false, true].map(|comes| {
            let state = engine.initial_state(seed);
            let view = View::build(&world, &state, us);
            let staff = Staff::restart(map.clone(), us, &view, &[], None);
            (comes, state, staff)
        });
        let mut script = Script::new(us, seed, Mood::Everything);
        let mut friend: Option<Staff> = None;
        for tick in 0..200 {
            let view = View::build(&world, &games[0].1, us);
            let orders = script.orders(&world, &view, &mut games[0].2);
            for (comes, state, staff) in &mut games {
                for order in &orders {
                    let _ = staff.order(order);
                }
                if *comes && tick == 60 + seed {
                    let table = Table::deal(&view, 1);
                    let [all, nothing] = [0, 1].map(|seat| table.charge(&view, seat));
                    let second = Share {
                        seat: number(1),
                        charge: nothing.clone(),
                        plans: None,
                    };
                    let first = Share {
                        seat: number(0),
                        charge: all.clone(),
                        plans: Some(staff.plans()),
                    };
                    staff.share(&view, &[], Some(all), vec![second]);
                    let (map, first) = (map.clone(), vec![first]);
                    let came = Staff::restart_sharing(map, us, &view, &[], None, nothing, first);
                    friend = Some(came);
                }
                if let (true, Some(friend)) = (*comes, &mut friend) {
                    friend.hear_plans(number(0), staff.plans(), &view);
                    let _ = friend.plans();
                    let given = friend.commands();
                    assert!(given.is_empty(), "seed {seed}, tick {tick}: {given:?}");
                }
                let given = latest(staff.commands()).into_iter();
                let given: Vec<_> = given.map(|order| Command { faction: us, order }).collect();
                marches += given.len();
                engine.step(state, &given);
                let view = View::build(&world, state, us);
                staff.observe(&view);
                if let (true, Some(friend)) = (*comes, &mut friend) {
                    let table = Table::deal(&view, 1);
                    let [all, nothing] = [0, 1].map(|seat| table.charge(&view, seat));
                    friend.assume(Some(nothing), &[(number(0), all)]);
                    friend.observe(&view);
                }
            }
            let [alone, joined] = &games;
            assert_eq!(alone.1.hash(), joined.1.hash(), "seed {seed}, tick {tick}");
        }
    }
    assert!(marches > 100, "{marches}");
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
    // 야전군이 하던 일이 없었으면 멈춘 것도 없다.
    assert_eq!(partings(&nation.staffs[1]), []);
}

/// 야전군의 일을 하던 군단이 혼자 넘어와 멈추면, 받은 사람이 까닭을 안다. 제 작전이 있던 군단은 그것을 이어 간다.
#[test]
fn a_corps_that_stops_when_it_leaves_its_field_army_is_told() {
    for own in [false, true] {
        let mut pair = Pair::new(worlds::scenario("north-africa"), 7, 2, 0);
        let (corps, field) = with_field(&mut pair);
        let foe = foe(&pair);
        let nation = &mut pair.shared.1[0];
        operate(&mut nation.staffs[0], field, foe);
        if own {
            operate(&mut nation.staffs[0], corps[1], foe);
        }
        for _ in 0..5 {
            pair.step(&[], &[]);
        }
        let nation = &mut pair.shared.1[0];
        nation.hand_over(&[], |table| {
            let mut all = table.corps.iter_mut();
            *all.find(|((id, _), _)| *id == corps[1]).unwrap().1 = 1;
        });
        let told: &[_] = if own { &[] } else { &[Parted::Corps(corps[1])] };
        assert_eq!(partings(&nation.staffs[1]), told);
        assert_eq!(partings(&nation.staffs[0]), []);
        let plan = proto::staff::plan_message(&mut nation.staffs[1]);
        assert_eq!(plan.partings.len(), told.len());
        assert!(plan.partings.iter().all(|p| p.army_id == corps[1].0));
        let received = nation.staffs[1].armies().find(|a| a.id == corps[1]);
        assert_eq!(received.unwrap().running, own);
    }
}

/// 받은 야전군이 해체한 야전군의 자리를 쓰면 명령의 번호는 거기서 이어진다. 화면은 번호로 작전을 가린다.
#[test]
fn orders_of_a_field_army_never_get_an_old_number() {
    let mut pair = Pair::new(worlds::scenario("north-africa"), 7, 2, 0);
    let (_, field) = with_field(&mut pair);
    let foe = foe(&pair);
    let nation = &mut pair.shared.1[0];
    operate(&mut nation.staffs[1], field, foe);
    let disband = Order::DisbandField { army: field };
    nation.staffs[1].order(&disband).unwrap();
    nation.hand_over(&[], |table| table.corps.values_mut().for_each(|s| *s = 1));
    let received = nation.staffs[1].armies().find(|a| a.id == field);
    assert_eq!(received.unwrap().last_order_id, 1);
}

/// 적의 사단 하나가 있는 칸.
fn foe(pair: &Pair) -> sim::ProvinceId {
    let mut all = pair.shared.0.divisions.iter();
    all.find(|d| d.faction.index() == 1).unwrap().location
}

/// 상대를 섬멸하는 첫 작전을 주고 실행한다.
fn operate(staff: &mut Staff, army: ArmyId, foe: sim::ProvinceId) {
    let order = Order::Queue {
        army,
        order_id: 1,
        task: Task::Destroy(foe),
    };
    staff.order(&order).unwrap();
    staff.order(&Order::Start { army }).unwrap();
}

/// 해체하라고 한 군단을 넘겼다. 명령이 기다리는 동안은 받은 사람도 해체된 것으로 알고, 서버가 거부했으면 걸어 둔 작전이 돌아온다.
#[test]
fn a_corps_that_was_to_be_disbanded_comes_back_to_the_one_who_has_it_now() {
    let mut pair = Pair::new(worlds::scenario("north-africa"), 7, 2, 0);
    let foe = foe(&pair);
    let nation = &mut pair.shared.1[0];
    let &(id, founded) = nation.table.corps.iter().find(|&(_, &s)| s == 0).unwrap().0;
    operate(&mut nation.staffs[0], id, foe);
    let army = id.since(founded);
    nation.staffs[0]
        .order(&Order::DissolveCorps { army })
        .unwrap();
    nation.commands();
    let view = nation.view.clone();
    nation.keep(0);
    nation.table.corps.insert((id, founded), 1);
    nation.table.follow(&view);
    for (pending, refused) in [(vec![Basic::DissolveCorps { army }], false), (vec![], true)] {
        let (charge, others) = (nation.table.charge(&view, 1), nation.others(1));
        let mut staff = nation.staffs[1].clone();
        staff.share(&view, &pending, Some(charge), others);
        let received = staff.armies().find(|a| a.id == id);
        assert_eq!(received.is_some_and(|a| a.running), refused);
    }
}

/// 참모들이 낸 것을 모두 잃고 한 틱이 지난다.
fn pass(pair: &mut Pair) {
    pair.engine.step(&mut pair.shared.0, &[]);
    for nation in &mut pair.shared.1 {
        let view = View::build(&pair.world, &pair.shared.0, nation.faction);
        nation.observe(view);
    }
}

/// 잃은 이동은, 그사이에 그 사단이 오갔거나 친구의 것을 넘겨받았어도 다시 낸다. 서버의 답은 낸 사람이 센 번호로 온다: 친구의 참모를
/// 되만들며 센 번호나, 넘겨주어 답을 듣지 못하게 된 이동과 섞이면 답을 끝없이 기다린다.
#[test]
fn a_march_that_was_lost_is_given_again_after_hand_overs() {
    for returned in [false, true] {
        let mut pair = Pair::new(worlds::scenario("north-africa"), 7, 2, 0);
        let foe = foe(&pair);
        let nation = &mut pair.shared.1[0];
        let keys: Vec<_> = nation.table.corps.keys().copied().collect();
        nation.hand_over(&[], |table| {
            // 친구의 사단이 내 것보다 번호가 앞선다.
            for (i, seat) in table.corps.values_mut().enumerate() {
                *seat = usize::from(i == 0);
            }
        });
        nation.live();
        operate(&mut nation.staffs[1], keys[0].0, foe);
        nation.keep(1);
        pass(&mut pair);
        let nation = &mut pair.shared.1[0];
        operate(&mut nation.staffs[0], keys[1].0, foe);
        let lost = nation.staffs[0].commands();
        let lost: Vec<_> = lost.iter().filter_map(Basic::division).collect();
        assert!(!lost.is_empty());
        let view = nation.view.clone();
        if returned {
            nation.table.corps.insert(keys[1], 1);
            nation.table.follow(&view);
            let (charge, others) = (nation.table.charge(&view, 0), nation.others(0));
            nation.staffs[0].share(&view, &[], Some(charge), others);
        }
        nation.staffs[0].share(&view, &[], None, Vec::new());
        for number in 1..=u32::try_from(lost.len()).unwrap() {
            nation.staffs[0].hear(number);
        }
        let mut again = Vec::new();
        for _ in 0..3 {
            pair.engine.step(&mut pair.shared.0, &[]);
            let nation = &mut pair.shared.1[0];
            let view = View::build(&pair.world, &pair.shared.0, nation.faction);
            nation.staffs[0].observe(&view);
            let orders = nation.staffs[0].commands();
            again.extend(orders.iter().filter_map(Basic::division));
        }
        let all = lost.iter().all(|id| again.contains(id));
        assert!(all, "returned {returned}: {lost:?} {again:?}");
    }
}

/// 셋이 맡은 나라에서 둘이 주고받은 것도, 셋째가 바로 안다. 계획을 다시 받기 전이다.
#[test]
fn the_third_follows_what_two_others_hand_over() {
    let mut pair = Pair::new(worlds::scenario("north-africa"), 7, 3, 0);
    let foe = foe(&pair);
    let nation = &mut pair.shared.1[0];
    let &key = nation.table.corps.iter().find(|&(_, &s)| s == 0).unwrap().0;
    operate(&mut nation.staffs[0], key.0, foe);
    nation.keep(0);
    nation.table.corps.insert(key, 1);
    nation.table.follow(&nation.view);
    let (charge, others) = (nation.table.charge(&nation.view, 2), nation.others(2));
    let view = nation.view.clone();
    let third = &mut nation.staffs[2];
    third.share(&view, &[], Some(charge), others);
    for (seat, friend) in third.friends() {
        let has = friend.armies().any(|a| a.id == key.0 && a.running);
        assert_eq!(has, seat == number(1), "seat {seat}");
    }
}

/// 나라의 군단이 아홉이면, 제 군단이 몇이든 새 군단을 만들지 못한다.
#[test]
fn the_corps_of_all_count_toward_the_most_there_can_be() {
    let mut pair = Pair::new(worlds::scenario("north-africa"), 7, 2, 0);
    for seat in [0, 1].into_iter().cycle() {
        let nation = &mut pair.shared.1[0];
        let count = nation.view.armies.len();
        let troops = nation.staffs[seat].divisions().iter();
        let land: Vec<_> = troops.filter(|d| d.corps.is_some()).map(|d| d.id).collect();
        let order = Order::Assign {
            divisions: vec![land[count % land.len()]],
            to: Membership::New,
        };
        let answer = nation.staffs[seat].order(&order);
        if count == 9 {
            assert_eq!(answer, Err(Refusal::CorpsFull));
            break;
        }
        answer.unwrap();
        pair.step(&[], &[]);
    }
}

/// 생산을 맡지 않은 사람도 맡은 사람이 정한 목록을 본다. 군단에 정해 둔 것은 저마다의 것이라, 생산이 넘어가도 남고 남의 것 때문에 계획을
/// 다시 맡기지 않는다.
#[test]
fn what_is_set_for_production_is_seen_and_kept_by_all() {
    let mut pair = Pair::new(worlds::scenario("north-africa"), 7, 2, 0);
    let order = everything_on(&pair.map);
    let nation = &mut pair.shared.1[0];
    let corps = |seat| {
        let mut all = nation.table.corps.iter();
        all.find(|&(_, &s)| s == seat).unwrap().0.0
    };
    let (mine, theirs) = (corps(0), corps(1));
    nation.keep(0);
    nation.keep(1);
    nation.staffs[0].order(&order).unwrap();
    nation.keep(0);
    assert_eq!(nation.staffs[1].production(), nation.staffs[0].production());
    let favor = |army| Order::Favor { army, on: true };
    nation.staffs[0].order(&favor(mine)).unwrap();
    nation.keep(0);
    let kept = nation.kept[1].clone().unwrap();
    assert_eq!(nation.staffs[1].plans().since(&kept), Change::Nothing);
    // 아직 맡기지 않은 것도 생산을 넘겨받으며 잃지 않는다.
    nation.staffs[1].order(&favor(theirs)).unwrap();
    nation.table.works = 1;
    let (charge, others) = (nation.table.charge(&nation.view, 1), nation.others(1));
    let view = nation.view.clone();
    nation.staffs[1].share(&view, &[], Some(charge), others);
    let mut both = [mine, theirs];
    both.sort_unstable();
    assert_eq!(nation.staffs[1].favored(), both);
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

/// 첫 나라의 사단 하나(1번)와 군함 하나(2번)가 2에서 9로 함께 건너고, 다른 군함(3번)은 9번 함대로 바다를 지킨다.
///
/// 한 줄: 우리 땅 0~2, 바다 3~8, 우리 땅 9, 적의 땅 10~11.
fn crossing(ticks: u64) -> Pair {
    crossing_of(None, ticks)
}

/// [`crossing`]과 같되, `gathers`가 있으면 1번 사단이 군단에 들고 그 군단은 거기에 모인다.
fn crossing_of(gathers: Option<sim::ProvinceId>, ticks: u64) -> Pair {
    crossing_from(gathers, 2, ticks)
}

/// [`crossing_of`]과 같되, 사단이 `from`에서 나선다. 바다의 칸이면 이미 바다에 나와 있다.
fn crossing_from(gathers: Option<sim::ProvinceId>, from: usize, ticks: u64) -> Pair {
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
    let army = gathers.map(|_| add_army(&mut world, 0, "A"));
    let units = [
        (0, from, false),
        (0, 3, true),
        (0, 4, true),
        (0, 0, false),
        (1, 11, false),
    ];
    for (i, (faction, p, naval)) in units.into_iter().enumerate() {
        add_division(&mut world, faction, p, army.filter(|_| i == 0));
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
    if let Some((army, destination)) = army.zip(gathers) {
        let order = Order::MoveArmy { army, destination };
        staff.order(&order).unwrap();
    }
    let order = Order::Escort {
        ships: vec![ship],
        troops: vec![troop],
        to: at(9),
    };
    staff.order(&order).unwrap();
    for _ in 0..ticks {
        pair.step(&[], &[]);
    }
    pair
}

fn partings(staff: &Staff) -> Vec<Parted> {
    staff.partings().iter().map(|p| p.what.clone()).collect()
}

/// 바다를 건너던 호위와 지키던 함대가 그대로 넘어간다.
#[test]
fn an_escort_and_a_fleet_go_on_at_sea() {
    let (troop, guard) = (DivisionId(1), DivisionId(3));
    let mut pair = crossing(12);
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
    assert_eq!(landed.location.index(), 9);
    let nation = &pair.shared.1[0];
    assert!(nation.staffs.iter().all(|s| s.partings().is_empty()));
}

/// 호위의 사단이나 군함만 넘어가면 호위가 끝난다. 사단은 가던 해안에 내려 멈추고, 떠나기 전이면 그 자리에 선다. 두 사람 모두 까닭을
/// 안다.
#[test]
fn an_escort_that_is_split_ends_and_both_are_told() {
    for (ticks, goes) in [(12, 1), (12, 2), (1, 1), (1, 2)] {
        let mut pair = crossing(ticks);
        let goes = DivisionId(goes);
        let other = DivisionId(3 - goes.0);
        let nation = &mut pair.shared.1[0];
        let place = nation.view.division(DivisionId(1)).unwrap().province;
        nation.hand_over(&[], |table| {
            table.divisions.insert(goes, 1);
        });
        for (seat, id) in [(0, other), (1, goes)] {
            let staff = &nation.staffs[seat];
            assert_eq!(staff.escorts(), []);
            assert_eq!(partings(staff), [Parted::Escort(vec![id])]);
            assert_eq!(staff.partings()[0].number, 1);
        }
        for tick in 0..150 {
            pair.step(&[], &[]);
            let told = pair.shared.1[0].staffs.iter().map(|s| s.partings().len());
            assert!(told.eq([usize::from(tick < 23); 2]), "{tick}");
            assert!(pair.shared.1[0].staffs[0].broken_escorts().is_empty());
        }
        let d = pair
            .shared
            .0
            .divisions
            .iter()
            .find(|d| d.id.0 == 1)
            .unwrap();
        let end = if ticks == 1 { place.index() } else { 9 };
        assert_eq!(
            d.location.index(),
            end,
            "after {ticks} ticks, {goes:?} went"
        );
    }
}

/// 군단이 바다 건너에 모이고 있어도, 떠나기 전에 군함과 갈린 사단은 혼자 바다로 나가지 않는다. 새로 고쳐도, 도로 넘겨도 그렇다.
/// 사단이나 군단에 다시 시키면 나간다.
#[test]
fn a_division_that_lost_its_ships_waits_to_be_told() {
    let at = sim::ProvinceId::from_index;
    let (troop, ship) = (DivisionId(1), DivisionId(2));
    // 누가 사단을 갖는가: 군단을 넘기면 받은 사람, 군함을 넘기면 넘긴 사람이다.
    for holder in [1, 0] {
        // 아직 모이는 중에도, 떠나기로 하고 배에 오르기 전에도 그렇다.
        for (ticks, told) in [(0, 0), (1, 0), (0, 1), (1, 1), (0, 2), (1, 2)] {
            let mut pair = crossing_of(Some(at(9)), ticks);
            let nation = &mut pair.shared.1[0];
            let corps = *nation.table.corps.keys().next().unwrap();
            let army = corps.0;
            assert_eq!(nation.staffs[0].escorts()[0].sailing, ticks == 1);
            let place = nation.view.division(troop).unwrap().province;
            nation.hand_over(&[], |table| {
                if holder == 1 {
                    table.corps.insert(corps, 1);
                } else {
                    table.divisions.insert(ship, 1);
                }
            });
            assert_eq!(
                partings(&nation.staffs[holder]),
                [Parted::Escort(vec![troop])]
            );
            assert_eq!(nation.staffs[holder].unguarded(), [troop]);
            let stays = |pair: &mut Pair, ticks| {
                for _ in 0..ticks {
                    pair.step(&[], &[]);
                    let d = pair.shared.1[0].view.division(troop).unwrap();
                    assert_eq!(d.province, place);
                }
            };
            stays(&mut pair, 40);
            pair.shared.1[0].keep(holder);
            pair.shared.1[0].rejoin(holder, &[]);
            assert_eq!(pair.shared.1[0].staffs[holder].unguarded(), [troop]);
            stays(&mut pair, 40);
            let staff = &mut pair.shared.1[0].staffs[holder];
            let order = match told {
                0 => Order::Recall { division: troop },
                1 => Order::MoveArmy {
                    army,
                    destination: at(9),
                },
                _ => Order::Move {
                    division: troop,
                    destination: at(9),
                },
            };
            staff.order(&order).unwrap();
            assert_eq!(staff.unguarded(), []);
            let gone = (0..60).any(|_| {
                pair.step(&[], &[]);
                pair.shared.1[0].view.division(troop).unwrap().province != place
            });
            assert!(gone, "{order:?} by {holder}");
        }
    }
}

/// 바다에서 모이던 사단도 그렇다: 군함과 갈리면 군단이 바다 건너로 부르고 있어도 가까운 우리 해안으로 돌아가 기다린다.
#[test]
fn a_division_that_lost_its_ships_at_sea_comes_back_ashore() {
    let at = sim::ProvinceId::from_index;
    let (troop, ship) = (DivisionId(1), DivisionId(2));
    for holder in [1, 0] {
        for again in [false, true] {
            let mut pair = crossing_from(Some(at(9)), 5, 1);
            let nation = &mut pair.shared.1[0];
            let escorts = nation.staffs[0].escorts();
            assert!(escorts.len() == 1 && !escorts[0].sailing, "{escorts:?}");
            let corps = *nation.table.corps.keys().next().unwrap();
            nation.hand_over(&[], |table| {
                if holder == 1 {
                    table.corps.insert(corps, 1);
                } else {
                    table.divisions.insert(ship, 1);
                }
            });
            assert_eq!(nation.staffs[holder].unguarded(), [troop]);
            for tick in 0..200 {
                pair.step(&[], &[]);
                if again && tick % 20 == 3 {
                    pair.shared.1[0].keep(holder);
                    pair.shared.1[0].rejoin(holder, &[]);
                }
                let nation = &pair.shared.1[0];
                let province = nation.view.division(troop).unwrap().province;
                assert!(province.index() <= 5, "{province:?} on tick {tick}");
            }
            let nation = &pair.shared.1[0];
            assert_eq!(nation.view.division(troop).unwrap().province, at(2));
            assert_eq!(nation.staffs[holder].unguarded(), [troop]);
        }
    }
}

/// 끊긴 사이에 군함만 넘어가도 그렇다: 돌아온 사람의 사단은 기다리고, 그 사람이 까닭을 안다. 사단만 넘어갔으면 군함이 선 까닭을
/// 안다.
#[test]
fn ships_taken_while_their_leader_is_away_leave_the_division_waiting() {
    let at = sim::ProvinceId::from_index;
    let (troop, ship) = (DivisionId(1), DivisionId(2));
    // 사단이 어디서 나섰고, 얼마나 지나 군함이 넘어갔는가. 모이는 중, 떠나기로 하고 배에 오르기 전, 이미 바다에서 모이는 중이다.
    for (from, ticks) in [(2, 0), (2, 1), (5, 1)] {
        let mut pair = crossing_from(Some(at(9)), from, ticks);
        let nation = &mut pair.shared.1[0];
        nation.keep(0);
        nation.table.divisions.insert(ship, 1);
        nation.rejoin(0, &[]);
        nation.rejoin(1, &[]);
        let told = partings(&nation.staffs[0]);
        assert_eq!(told, [Parted::Escort(vec![troop])], "{from} {ticks}");
        assert_eq!(nation.staffs[0].escorts(), []);
        for tick in 0..200 {
            if tick % 50 == 3 {
                pair.shared.1[0].keep(0);
                pair.shared.1[0].rejoin(0, &[]);
            }
            assert_eq!(pair.shared.1[0].staffs[0].unguarded(), [troop]);
            pair.step(&[], &[]);
            let province = pair.shared.1[0].view.division(troop).unwrap().province;
            assert!(province.index() <= from, "{province:?} on tick {tick}");
        }
        let d = pair.shared.1[0].view.division(troop).unwrap();
        assert_eq!(d.province, at(2));
    }

    let mut pair = crossing_from(Some(at(9)), 2, 1);
    let nation = &mut pair.shared.1[0];
    nation.keep(0);
    nation.table.corps.values_mut().for_each(|s| *s = 1);
    nation.table.follow(&nation.view);
    nation.rejoin(0, &[]);
    assert_eq!(partings(&nation.staffs[0]), [Parted::Escort(vec![ship])]);
}

/// 끊긴 사이에 군함과 사단이 함께 넘어갔으면 호위는 받은 사람의 것이다. 돌아온 사람에게는 틱이 지나기 전에도 보이지 않는다.
#[test]
fn an_escort_taken_while_its_leader_is_away_is_not_seen_twice() {
    let mut pair = crossing_from(Some(sim::ProvinceId::from_index(9)), 2, 1);
    let nation = &mut pair.shared.1[0];
    nation.keep(0);
    nation.table.divisions.insert(DivisionId(2), 1);
    nation.table.corps.values_mut().for_each(|s| *s = 1);
    nation.table.follow(&nation.view);
    nation.rejoin(0, &[]);
    assert_eq!(nation.staffs[0].escorts(), []);
    assert_eq!(partings(&nation.staffs[0]), []);
}

/// 끊긴 사이에 가라앉은 군함은 넘어간 것이 아니다. 혼자 맡은 나라에서처럼 호위가 깨진 것이고, 사단은 기다리지 않는다.
#[test]
fn ships_lost_while_their_leader_is_away_were_not_taken() {
    let mut pair = crossing_from(Some(sim::ProvinceId::from_index(9)), 2, 1);
    let nation = &mut pair.shared.1[0];
    nation.keep(0);
    nation.view.divisions.retain(|d| d.id != DivisionId(2));
    nation.table.follow(&nation.view);
    nation.rejoin(0, &[]);
    assert_eq!(partings(&nation.staffs[0]), []);
    assert_eq!(nation.staffs[0].unguarded(), []);
}

/// 이미 떠난 사단은 기다리지 않는다: 내린 다음 군단의 일을 한다.
#[test]
fn a_division_under_way_is_not_made_to_wait() {
    let mut pair = crossing_of(Some(sim::ProvinceId::from_index(9)), 12);
    let nation = &mut pair.shared.1[0];
    assert!(nation.staffs[0].escorts()[0].sailing);
    nation.hand_over(&[], |table| {
        table.divisions.insert(DivisionId(2), 1);
    });
    assert_eq!(nation.staffs[0].unguarded(), []);
}

/// 기다리는 사단은 도로 넘겨도 기다리고, 다른 군단에 넣으면 그 군단의 일을 한다. 받은 사람이 이미 가진 것과 섞여도 차례가 맞아 맡긴
/// 계획이 읽힌다.
#[test]
fn a_division_that_waits_goes_from_hand_to_hand() {
    let (troop, ship) = (DivisionId(1), DivisionId(2));
    let mut pair = crossing_of(Some(sim::ProvinceId::from_index(9)), 0);
    let nation = &mut pair.shared.1[0];
    let corps = *nation.table.corps.keys().next().unwrap();
    nation.hand_over(&[], |table| {
        table.divisions.insert(ship, 1);
    });
    for to in [1, 0] {
        nation.hand_over(&[], |table| {
            table.corps.insert(corps, to);
        });
        assert_eq!(nation.staffs[to].unguarded(), [troop]);
        assert_eq!(nation.staffs[1 - to].unguarded(), []);
        // 셋째 사람이 처음 들어올 때처럼 남의 계획을 합쳐 읽어도 남는다.
        nation.keep(to);
        nation.rejoin(to, &[]);
        assert_eq!(nation.staffs[to].unguarded(), [troop]);
    }
    let order = Order::Assign {
        divisions: vec![troop],
        to: Membership::Independent,
    };
    nation.staffs[0].order(&order).unwrap();
    assert_eq!(nation.staffs[0].unguarded(), []);
}

/// 군단이 해체되면 데려갈 작전도 없으니 기다리지 않는다.
#[test]
fn a_division_that_waits_is_free_once_its_corps_is_gone() {
    let mut pair = crossing_of(Some(sim::ProvinceId::from_index(9)), 0);
    let nation = &mut pair.shared.1[0];
    let corps = *nation.table.corps.keys().next().unwrap();
    nation.hand_over(&[], |table| {
        table.divisions.insert(DivisionId(2), 1);
    });
    let (id, founded) = corps;
    let army = sim::CorpsRef { id, founded };
    let order = Order::DissolveCorps { army };
    nation.staffs[0].order(&order).unwrap();
    for _ in 0..5 {
        pair.step(&[], &[]);
    }
    let nation = &pair.shared.1[0];
    let d = nation.view.division(DivisionId(1)).unwrap();
    assert_eq!(nation.staffs[0].unguarded(), []);
    assert_eq!(d.province.index(), 2);
}

/// 받는 사람의 함대가 아홉이면 넘긴 함대는 풀리고, 받은 사람이 그것을 안다.
#[test]
fn a_fleet_that_finds_no_number_is_told() {
    let side = FactionId::from_index;
    let mut world = grid(6, 1, 2, 0);
    world.initial_control.fill(Some(side(0)));
    for p in 1..=4 {
        flood(&mut world, p, &[p - 1, p + 1]);
    }
    world.initial_control[5] = Some(side(1));
    without_products(&mut world);
    world.unit_types = vec![infantry(), warship()];
    for i in 0..12 {
        add_division(&mut world, i / 11, if i == 11 { 5 } else { 2 }, None);
        world.initial_divisions.last_mut().unwrap().unit_type = UnitTypeId(u16::from(i < 11));
    }
    let mut pair = Pair::new(world, 1, 2, 0);
    let nation = &mut pair.shared.1[0];
    nation.hand_over(&[], |table| {
        for id in 1..=9 {
            table.divisions.insert(DivisionId(id), 1);
        }
    });
    let fleet = |staff: &mut Staff, ship: u32, number: u32| {
        let order = Order::AssignShips {
            ships: vec![DivisionId(ship)],
            fleet: Some(number),
        };
        staff.order(&order).unwrap();
    };
    for n in 1..=9 {
        fleet(&mut nation.staffs[1], n, n);
    }
    fleet(&mut nation.staffs[0], 10, 1);
    fleet(&mut nation.staffs[0], 11, 2);
    for ship in [10, 11] {
        nation.hand_over(&[], |table| {
            table.divisions.insert(DivisionId(ship), 1);
        });
    }
    assert_eq!(nation.staffs[1].fleets().len(), 9);
    assert_eq!(nation.staffs[0].fleets(), []);
    assert_eq!(partings(&nation.staffs[0]), []);
    assert_eq!(
        partings(&nation.staffs[1]),
        [10, 11].map(|ship| Parted::Fleet(vec![DivisionId(ship)]))
    );
    // 화면은 번호로 이미 알린 것을 가린다. 같은 번호가 둘이면 둘째는 알리지 않는다.
    let numbers = nation.staffs[1].partings().iter().map(|p| p.number);
    assert!(numbers.eq([1, 2]));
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

/// 화면이 받는 계획에는 친구의 군단이 하는 일도 친구가 보는 그대로 있다. 야전군의 번호만 내 것과 겹치지 않게 다르다. 친구의 사단은 없다:
/// 화면이 뷰에 있는 길로 그린다.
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
    for (seat, plan) in plans.iter().enumerate() {
        let mine = nation.table.divisions.iter().filter(|&(_, &s)| s == seat);
        let mine: Vec<_> = mine.map(|(id, _)| id.0).collect();
        assert_eq!(
            plan.divisions.iter().map(|d| d.id).collect::<Vec<_>>(),
            mine
        );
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
    }
}

/// 친구의 함대와 호위도 보인다. 함대의 번호만 내 것과 겹치지 않게 다르다.
#[test]
fn the_screen_is_told_what_the_ships_of_a_friend_do() {
    let mut pair = crossing(12);
    let nation = &mut pair.shared.1[0];
    nation.keep(0);
    let [first, second] = &mut nation.staffs[..] else {
        unreachable!("two of them")
    };
    let own = proto::staff::plan_message(first);
    let seen = proto::staff::plan_message(second);
    assert_eq!(own.escorts.len(), 1);
    assert_eq!(seen.escorts, own.escorts);
    let numbers = |plan: &proto::pb::StaffPlan| -> Vec<_> {
        let fleets = plan.fleets.iter();
        fleets.map(|f| (f.number, f.ships.clone())).collect()
    };
    let moved: Vec<_> = numbers(&own)
        .into_iter()
        .map(|(number, ships)| (number + 9, ships))
        .collect();
    assert!(moved.iter().any(|(number, _)| *number == 18));
    assert_eq!(numbers(&seen), moved);
}

/// 혼자 맡은 나라의 화면도 전선이 꼭 지킬 항구를 안다.
#[test]
fn the_screen_is_told_which_ports_are_guarded() {
    let mut world = bay();
    (world.provinces[17].hub, world.provinces[17].factory) = (3, 2);
    let army = add_army(&mut world, 0, "A");
    for _ in 0..3 {
        add_division(&mut world, 0, 14, Some(army));
    }
    let mut pair = Pair::new(world, 1, 1, 0);
    let staff = &mut pair.alone.1[0];
    let task = Task::Front(sim::ProvinceId(0));
    let order_id = 1;
    let front = Order::Queue {
        army,
        order_id,
        task,
    };
    staff.order(&front).unwrap();
    staff.order(&Order::Start { army }).unwrap();
    let due = staff.due_ports();
    assert_eq!(due, [(army, vec![sim::ProvinceId(17)])]);
    let plan = proto::staff::plan_message(staff);
    assert_eq!(plan.armies[0].due, [17]);
}
