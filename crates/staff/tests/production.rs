//! 자동 생산 목록(economy.md §12). 이슈 #54의 장면을 하나씩 확인한다.
//!
//! 참모 하나가 진짜 엔진에 명령을 내고 그 뷰를 본다. 플레이어가 서버로 바로 보내는 명령(짓기, 취소,
//! 멈춤)은 참모를 거치지 않으므로 여기서도 엔진에 바로 준다. 접수된 취소만은 참모도 듣는다.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use sim::testkit::{add_army, add_division, add_rail, armor, flood, grid};
use sim::{
    ArmyId, Build, ByList, Command, Engine, FactionId, Job, Membership, Order as Basic, PRODUCT,
    ProvinceId, State, UnitTypeId, Work, WorkId, World,
};
use staff::{
    Assignment, CancelStage, FULL_FOR, JUDGE_EVERY, Line, Map, Order, Plans, ProductionList,
    Progress, Staff, Task,
};
use view::View;

fn us() -> FactionId {
    FactionId::from_index(0)
}

fn p(index: usize) -> ProvinceId {
    ProvinceId::from_index(index)
}

fn cancelled(order: &Basic) -> Option<Vec<WorkId>> {
    match order {
        Basic::CancelWorks { works, .. } => Some(works.clone()),
        _ => None,
    }
}

struct Match {
    us: FactionId,
    engine: Engine,
    state: State,
    staff: Staff,
    /// 목록이 낸 명령 모두. 사단의 이동과 정지는 뺀다.
    log: Vec<(u64, Basic)>,
}

impl Match {
    fn new(world: World) -> Self {
        Self::of(world, us())
    }

    fn of(world: World, us: FactionId) -> Self {
        let mut staff = Staff::new(Map::of(&world), us);
        staff.receive_everywhere();
        let mut engine = Engine::new(world);
        let state = engine.initial_state(5);
        let mut game = Self {
            us,
            engine,
            state,
            staff,
            log: Vec::new(),
        };
        game.look();
        game
    }

    fn world(&self) -> &World {
        self.engine.world()
    }

    fn look(&mut self) {
        let view = View::build(self.engine.world(), &self.state, self.us);
        self.staff.observe(&view);
    }

    /// 맡겨 둘 것을 바이트로 썼다가 되읽은 것.
    fn plans(&mut self) -> Plans {
        let map = Map::of(self.engine.world());
        let plans = self.staff.plans();
        let read = Plans::read(&map, self.us, &plans.write(&map, self.us)).unwrap();
        assert_eq!(read, plans);
        read
    }

    /// `plans`가 맡아 둔 것일 때 다시 접속한다. `accepted`는 서버가 접수했고 아직 적용하지 않은 명령이다.
    fn come_back(&mut self, plans: &Plans, accepted: &[Basic]) {
        let world = self.engine.world();
        let view = View::build(world, &self.state, self.us);
        self.staff = Staff::restart(Map::of(world), self.us, &view, accepted, Some(plans));
        self.staff.receive_everywhere();
    }

    /// 끊겼다가 바로 다시 접속한다.
    fn rejoin(&mut self, accepted: &[Basic]) {
        let plans = self.plans();
        self.come_back(&plans, accepted);
    }

    /// 참모가 낸 것을 접속이 끊겨 잃는다. 잃은 것 가운데 일에 대한 것을 돌려준다.
    fn lose(&mut self) -> Vec<Basic> {
        let given = self.staff.commands().into_iter();
        given.filter(Basic::plans_works).collect()
    }

    /// 한 틱. 플레이어가 서버로 바로 낸 명령(`by_hand`)이 먼저 닿는다.
    fn step(&mut self, by_hand: Vec<Basic>) {
        self.step_around(by_hand, Vec::new());
    }

    /// 한 틱. `before`는 참모의 명령보다 먼저, `after`는 뒤에 닿는다.
    fn step_around(&mut self, by_hand: Vec<Basic>, after: Vec<Basic>) {
        let given = self.staff.commands();
        let works = given.iter().filter(|o| o.plans_works()).cloned();
        self.log.extend(works.map(|o| (self.state.tick, o)));
        let cancelled: Vec<_> = by_hand.iter().filter_map(cancelled).collect();
        let orders = by_hand.into_iter().chain(given).chain(after);
        let commands: Vec<_> = orders
            .map(|order| Command {
                faction: self.us,
                order,
            })
            .collect();
        let result = self.engine.step(&mut self.state, &commands);
        assert_eq!(result.rejections, [], "{commands:?}");
        // 플레이어의 취소와 그 답은 접속의 줄이 참모에게 알린다(`client/src/line.ts`).
        for works in cancelled {
            let applied = CancelStage::Accepted(self.state.tick);
            for stage in [CancelStage::Sent, applied] {
                let works = works.clone();
                self.order(Order::Cancelled { works, stage });
            }
        }
        self.look();
    }

    fn run(&mut self, ticks: u64) {
        for _ in 0..ticks {
            self.step(Vec::new());
        }
    }

    /// 조건이 될 때까지 돌린다.
    fn until(&mut self, what: &str, most: u64, done: impl Fn(&Self) -> bool) {
        for _ in 0..most {
            if done(self) {
                return;
            }
            self.step(Vec::new());
        }
        panic!("{what}: not after {most} ticks");
    }

    /// 처음 차례에서 이 줄들만 켠 목록을 준다.
    fn turn_on(&mut self, lines: &[Line]) {
        let list = self.list(lines);
        self.give(&list);
    }

    fn list(&self, on: &[Line]) -> ProductionList {
        let mut list = ProductionList::standard(&Map::of(self.world()));
        for (line, switch) in &mut list.lines {
            *switch |= on.contains(line);
        }
        list
    }

    fn give(&mut self, list: &ProductionList) {
        let order = Order::SetProduction(list.clone());
        self.staff.order(&order).unwrap();
    }

    fn order(&mut self, order: Order) {
        self.staff.order(&order).unwrap();
    }

    /// 군단이 이 칸의 전선을 맡아 바로 실행한다.
    fn hold_front(&mut self, army: ArmyId, at: usize) {
        self.order(Order::Queue {
            army,
            order_id: 1,
            task: Task::Front(p(at)),
        });
        self.order(Order::Start { army });
    }

    fn works(&self) -> &[Work] {
        &self.state.factions[0].works
    }

    /// 이 줄이 시켜 서버에 있는 일.
    fn auto(&self, line: Line) -> Vec<&Work> {
        let own = self.staff.auto_works().iter().filter(|w| w.line == line);
        own.map(|own| self.works().iter().find(|w| w.id == own.id).unwrap())
            .collect()
    }

    fn progress(&self, line: Line) -> Progress {
        self.staff.standing(line).progress
    }

    fn troops(&self, army: ArmyId) -> usize {
        let of = |d: &&sim::Division| d.army == Some(army) && d.is_alive();
        self.state.divisions.iter().filter(of).count()
    }

    fn stock(&self) -> i64 {
        let ours = |p: &&sim::ProvinceState| p.controller == Some(us());
        self.state
            .provinces
            .iter()
            .filter(ours)
            .map(|p| p.stock)
            .sum()
    }

    fn storage(&self) -> i64 {
        let table = &self.world().rules.economy.hub_storage;
        let ours = |p: &&sim::ProvinceState| p.controller == Some(us()) && p.hub > 0;
        let hubs = self.state.provinces.iter().filter(ours);
        hubs.map(|p| table[usize::from(p.hub) - 1]).sum()
    }

    /// 이 구간으로 지난 틱에 지나간 양.
    fn carried(&self, a: usize, b: usize) -> i64 {
        let on = |s: &&sim::Send| {
            let pairs = s.path.windows(2);
            pairs
                .clone()
                .any(|w| w == [p(a), p(b)] || w == [p(b), p(a)])
        };
        let sends = self.state.sends[0].list.iter();
        sends.filter(on).map(|s| s.moved).sum()
    }

    fn level(&self, a: usize, b: usize) -> u8 {
        let rails = &self.state.rails;
        let at = rails.iter().find(|r| (r.a, r.b) == (p(a), p(b)));
        at.map_or(0, |r| r.level)
    }
}

/// 플레이어가 똑같은 것을 손으로 시킨다: 목록의 표지가 없다.
fn by_hand(orders: &[Basic]) -> Vec<Basic> {
    let mut orders = orders.to_vec();
    for order in &mut orders {
        if let Basic::Build { by, .. }
        | Basic::BuildRail { by, .. }
        | Basic::Raise { by, .. }
        | Basic::PauseWorks { by, .. }
        | Basic::CancelWorks { by, .. } = order
        {
            *by = None;
        }
    }
    orders
}

/// 8 × 4 격자. 왼쪽 반이 우리 땅이고, 전선은 3, 11, 19, 27의 네 칸이다. 재고와 생산은 넉넉하다.
/// 군단 하나에 사단 `troops`개.
fn rich(troops: usize) -> (World, ArmyId) {
    let mut world = grid(8, 4, 2, 0);
    let army = add_army(&mut world, 0, "A");
    for n in 0..troops {
        add_division(&mut world, 0, [3, 11, 19, 27][n % 4], Some(army));
    }
    add_division(&mut world, 1, 7, None);
    for (index, province) in world.provinces.iter_mut().enumerate() {
        if index % 8 < 4 {
            province.hub = if index % 8 == 1 { 5 } else { 0 };
            province.factory = if index % 8 == 0 { 10 } else { 0 };
        }
    }
    for row in 0..3 {
        add_rail(&mut world, row * 8 + 1, row * 8 + 9, 5);
    }
    world.initial_stock = 900;
    (world, army)
}

// ---- 처음 ----

#[test]
fn the_list_starts_in_the_standard_order_with_every_switch_off_and_orders_nothing() {
    let (world, _) = rich(1);
    let mut game = Match::new(world);
    let list = game.staff.production().clone();
    let lines: Vec<_> = list.lines.iter().map(|&(line, _)| line).collect();
    assert_eq!(lines, Line::STANDARD);
    for &(line, on) in &list.lines {
        assert_eq!(on, !line.switchable(), "{line:?}");
    }
    assert_eq!((list.stock, list.per_corps), (500, None));
    game.run(30);
    assert_eq!(game.log, []);
}

#[test]
fn a_list_with_a_line_missing_or_doubled_or_a_value_out_of_range_is_refused() {
    let (world, _) = rich(1);
    let mut game = Match::new(world);
    let good = game.list(&[Line::Stock]);
    let mut lines = good.lines.clone();
    lines.pop();
    let mut twice = good.lines.clone();
    twice[8] = twice[7];
    let mut recovery_off = good.lines.clone();
    recovery_off[0].1 = false;
    let bad = [
        ProductionList {
            lines,
            ..good.clone()
        },
        ProductionList {
            lines: twice,
            ..good.clone()
        },
        ProductionList {
            lines: recovery_off,
            ..good.clone()
        },
        ProductionList {
            stock: 1000,
            ..good.clone()
        },
        ProductionList {
            raise: UnitTypeId(9),
            ..good.clone()
        },
        ProductionList {
            per_corps: Some(0),
            ..good.clone()
        },
        ProductionList {
            works: 0,
            ..good.clone()
        },
    ];
    for list in bad {
        let refused = game.staff.order(&Order::SetProduction(list));
        assert_eq!(refused, Err(staff::Refusal::InvalidProduction));
    }
    assert!(!game.staff.production().lines.contains(&(Line::Stock, true)));
}

// ---- 장면 3: 전선 채우기 ----

#[test]
fn the_front_line_raises_as_many_as_there_are_empty_provinces_and_stops() {
    let (world, army) = rich(1);
    let mut game = Match::new(world);
    game.turn_on(&[Line::Front]);
    game.run(12);
    assert_eq!(game.progress(Line::Front), Progress::NoFront); // 전선을 맡은 군단이 없다
    assert_eq!(game.works(), []);
    game.hold_front(army, 3);
    game.run(JUDGE_EVERY + 2);
    // 네 칸에 사단 하나다. 셋을 만들어 이 군단에 넣는다.
    let into: Vec<_> = game
        .auto(Line::Front)
        .iter()
        .map(|w| match w.job {
            Job::Raise { army, .. } => army,
            _ => panic!("{w:?}"),
        })
        .collect();
    assert_eq!(into, [Some(army); 3]);
    let standing = game.staff.standing(Line::Front);
    assert_eq!(
        (standing.progress, standing.done, standing.goal),
        (Progress::Working, 3, 3)
    );
    assert!(standing.received > 0);
    game.until("the corps is full", 400, |g| g.troops(army) == 4);
    game.run(60);
    assert_eq!((game.troops(army), game.works()), (4, &[][..]));
    assert_eq!(game.progress(Line::Front), Progress::Met);
}

/// 섬의 전선에서는 꼭 지킬 항구도 빈 칸으로 센다. 항구 둘에 사단이 하나면 하나를 더 만들고 멈춘다.
#[test]
fn the_front_line_fills_the_ports_of_an_island() {
    let (mut world, army) = rich(1);
    for row in 0..4 {
        let at = row * 8 + 4;
        let next = (row < 3).then_some(at + 8);
        let near: Vec<_> = [at - 1, at + 1].into_iter().chain(next).collect();
        flood(&mut world, at, &near);
    }
    for at in [3, 19] {
        world.provinces[at].hub = 5;
    }
    let mut game = Match::new(world);
    game.turn_on(&[Line::Front]);
    game.hold_front(army, 0);
    game.until("both ports are held", 400, |g| g.troops(army) == 2);
    game.run(60);
    assert_eq!((game.troops(army), game.works()), (2, &[][..]));
    assert_eq!(game.progress(Line::Front), Progress::Met);
}

/// 아군 땅을 누른 전선은 국경 전체라, 군단 셋이 저마다 맡으면 네 칸을 셋이 함께 맡는다.
#[test]
fn the_front_line_counts_a_province_that_several_fronts_share_once() {
    let (mut world, a) = rich(1);
    let others = ["B", "C"].map(|name| add_army(&mut world, 0, name));
    add_division(&mut world, 0, 3, Some(others[0]));
    let mut game = Match::new(world);
    game.turn_on(&[Line::Front]);
    for army in [a, others[0], others[1]] {
        game.hold_front(army, 0);
    }
    game.run(JUDGE_EVERY + 2);
    let posts = |g: &mut Match| {
        let divisions = g.staff.divisions().iter();
        let posts: BTreeSet<_> = divisions.filter_map(|d| d.post).collect();
        posts
    };
    // 두 사단은 서로 보지 않고 같은 칸에 서 있고, 셋째 군단은 비어 있다. 따로 세면 3 + 3 + 4다.
    let empty = 4 - posts(&mut game).len();
    assert_eq!(empty, 3);
    assert_eq!(game.auto(Line::Front).len(), empty);
    let standing = game.staff.standing(Line::Front);
    assert_eq!((standing.done, standing.goal), (3, 3));
    game.run(400);
    // 네 칸에 모두 서고, 거기서 그친다.
    assert_eq!(posts(&mut game).len(), 4);
    assert_eq!(game.progress(Line::Front), Progress::Met);
    let all = game.state.divisions.iter().filter(|d| d.faction == us());
    assert_eq!(all.count(), 2 + empty);
}

/// 겹치지 않는 전선의 칸은 모두 센다.
#[test]
fn the_front_line_counts_the_provinces_of_separate_fronts_together() {
    let (mut world, a) = rich(1);
    let b = add_army(&mut world, 0, "B");
    add_division(&mut world, 0, 19, Some(b));
    let mut lake = world.terrains[0].clone();
    lake.passable = false;
    world.terrains.push(lake);
    // 적의 땅이 위의 한 줄과 아래의 두 줄로 갈라진다.
    for province in &mut world.provinces[12..16] {
        province.terrain = sim::TerrainId(1);
    }
    let mut game = Match::new(world);
    game.turn_on(&[Line::Front]);
    game.hold_front(a, 4);
    game.hold_front(b, 20);
    game.run(JUDGE_EVERY + 2);
    let standing = game.staff.standing(Line::Front);
    // 위는 한 칸에 사단 하나, 아래는 두 칸에 사단 하나다.
    assert_eq!((standing.done, standing.goal), (1, 1));
}

#[test]
fn the_front_line_raises_again_when_the_front_grows_longer() {
    let (world, army) = rich(4);
    let mut game = Match::new(world);
    game.turn_on(&[Line::Front]);
    game.hold_front(army, 3);
    game.run(20);
    assert_eq!(game.works(), []);
    // 적의 한 칸을 얻으면 4의 위아래로 접경이 는다: 11, 19, 27과 4다. 3은 이제 접경이 아니다.
    // 12까지 얻으면 4, 12, 19, 27에 더해 20과 맞댄 12가 접경이라, 5칸이 되도록 19도 남는다.
    for at in [12, 20] {
        game.state.provinces[at].controller = Some(us());
    }
    game.run(1);
    let edges = |g: &mut Match| {
        let armies: Vec<_> = g.staff.armies().cloned().collect();
        let staff::Mission::Front { edges, .. } = &armies[0].queue[0] else {
            panic!("a front")
        };
        let mut cells: Vec<_> = edges.iter().map(|e| e.0).collect();
        cells.dedup();
        cells.len()
    };
    let cells = edges(&mut game);
    let troops = game.troops(army);
    assert!(cells >= troops, "{cells} {troops}");
    // 사단을 하나 잃은 것으로 둔다.
    let lost = game
        .state
        .divisions
        .iter()
        .position(|d| d.army == Some(army));
    game.state.divisions.remove(lost.unwrap());
    game.run(JUDGE_EVERY + 2);
    assert_eq!(game.auto(Line::Front).len(), cells - (troops - 1));
}

#[test]
fn a_division_raised_by_hand_for_the_corps_counts() {
    let (world, army) = rich(2);
    let mut game = Match::new(world);
    game.hold_front(army, 3);
    game.step(vec![Basic::Raise {
        at: p(1),
        unit_type: UnitTypeId(0),
        army: Some(army.since(0)),
        count: 1,
        by: None,
    }]);
    game.turn_on(&[Line::Front]);
    game.run(JUDGE_EVERY + 2);
    assert_eq!(game.auto(Line::Front).len(), 1);
    assert_eq!(game.works().len(), 2);
}

#[test]
fn the_front_line_raises_the_best_defender_at_the_nearest_hub_joined_by_land() {
    let (mut world, army) = rich(3);
    world.unit_types.insert(0, armor()); // 이제 보병은 1번이다
    for d in &mut world.initial_divisions {
        d.unit_type = UnitTypeId(1);
    }
    // 가까운 허브는 북쪽(1)과 남쪽(25)이 아니라 전선 바로 뒤(18)다.
    world.provinces[18].hub = 3;
    let mut game = Match::new(world);
    game.turn_on(&[Line::Front]);
    game.hold_front(army, 3);
    game.run(JUDGE_EVERY + 2);
    let [work] = game.auto(Line::Front)[..] else {
        panic!("{:?}", game.works())
    };
    assert!(
        matches!(work.job, Job::Raise { at, unit_type: UnitTypeId(1), .. } if at == p(18)),
        "{work:?}"
    );
}

#[test]
fn a_corps_that_fights_in_enemy_land_still_gets_divisions() {
    let (world, army) = rich(1);
    let mut game = Match::new(world);
    let d = &mut game.state.divisions[0];
    d.location = p(4);
    d.entry = Some(sim::Entry {
        from: p(3),
        tick: 0,
    });
    game.look();
    game.turn_on(&[Line::Raise]);
    game.run(2);
    assert!(!game.auto(Line::Raise).is_empty());
    assert!(game.troops(army) == 1);
}

/// 가로 한 줄: 우리 땅이 적의 두 칸(2, 3)을 사이에 두고 본토(0, 1)와 먼 쪽(4부터)으로 갈라져 있다. 허브와 공장은
/// 본토의 0에 있고, `far_hub`면 먼 쪽의 5에도 있다. 군단의 사단 `troops`개는 본토의 1에 선다.
fn across(far_hub: bool, troops: usize) -> (World, ArmyId) {
    let mut world = grid(if far_hub { 6 } else { 5 }, 1, 2, 0);
    let army = add_army(&mut world, 0, "A");
    for _ in 0..troops {
        add_division(&mut world, 0, 1, Some(army));
    }
    add_division(&mut world, 1, 2, None);
    for (index, province) in world.provinces.iter_mut().enumerate() {
        let hub = index == 0 || index == 5;
        (province.hub, province.factory) = (if hub { 5 } else { 0 }, if hub { 10 } else { 0 });
        let enemy = index == 2 || index == 3;
        world.initial_control[index] = Some(FactionId::from_index(usize::from(enemy)));
    }
    world.provinces[2].factory = 1; // 적이 지지 않게
    world.initial_stock = 900;
    (world, army)
}

fn raised_at(game: &Match) -> Vec<ProvinceId> {
    let raised = game.log.iter().filter_map(|(_, order)| match order {
        Basic::Raise { at, .. } => Some(*at),
        _ => None,
    });
    raised.collect()
}

/// 걸어서 닿는 허브가 없는 빈 칸 때문에 만들지 않는다. 만들어도 거기에 서지 못해, 빈 칸은 그대로이고 군단만 끝없이
/// 커진다.
#[test]
fn no_division_is_raised_for_a_province_no_hub_can_reach() {
    let (world, army) = across(false, 1);
    let mut game = Match::new(world);
    game.turn_on(&[Line::Front]);
    game.hold_front(army, 2);
    game.run(1100);
    assert_eq!((raised_at(&game), game.troops(army)), (vec![], 1));
    let standing = game.staff.standing(Line::Front);
    assert_eq!((standing.progress, standing.goal), (Progress::NoHub, 1));
}

/// 빈 칸마다 거기까지 걸어갈 수 있는 허브에서 만든다.
#[test]
fn a_division_is_raised_at_a_hub_that_can_reach_the_empty_province() {
    let (world, army) = across(true, 1);
    let mut game = Match::new(world);
    game.turn_on(&[Line::Front]);
    game.hold_front(army, 2);
    game.run(600);
    assert_eq!((raised_at(&game), game.troops(army)), (vec![p(5)], 2));
    let posts: BTreeSet<_> = game
        .staff
        .divisions()
        .iter()
        .filter_map(|d| d.post)
        .collect();
    assert_eq!(posts, BTreeSet::from([p(1), p(4)]));
    assert_eq!(game.progress(Line::Front), Progress::Met);
}

/// 빈 칸까지 걸어갈 수 있는 허브가 있어도, 그 땅에 사단 하나를 만들 재고가 없고 공장도 없으면 기다려도 모이지 않는다.
/// 모이기를 기다린다고 하지 않는다. 공장이 있거나, 재고는 있는데 위의 줄이 남겨 두는 것이면 기다린다.
#[test]
fn a_hub_where_nothing_will_ever_pay_for_a_division_is_not_waited_for() {
    for (factory, stock, stock_first, says) in [
        (0, 300, false, Progress::Barren),
        (0, 300, true, Progress::Barren),
        (1, 0, false, Progress::Working),
        (1, 300, true, Progress::Waiting),
        (0, 9000, false, Progress::Working),
        (0, 5500, true, Progress::Waiting),
    ] {
        let (mut world, army) = across(true, 1);
        world.provinces[5].factory = factory;
        for unit in &mut world.unit_types {
            unit.raise_cost = 5000 * PRODUCT;
        }
        let mut game = Match::new(world);
        game.state.provinces[5].stock = stock * PRODUCT;
        game.state.provinces[4].stock = 0;
        game.look();
        let mut list = game.list(&[Line::Front, Line::Stock]);
        let at = |line| list.lines.iter().position(|l| l.0 == line).unwrap();
        let (front, filled) = (at(Line::Front), at(Line::Stock));
        if stock_first {
            list.lines.swap(front, filled);
        }
        game.give(&list);
        game.hold_front(army, 2);
        game.run(20);
        let case = (factory, stock, stock_first);
        assert_eq!(game.progress(Line::Front), says, "{case:?}");
    }
}

/// 닿는 쪽의 빈 칸은 채우고, 닿지 않는 쪽은 그렇다고 말한다.
#[test]
fn the_empty_provinces_in_reach_are_filled_though_others_are_not() {
    let (world, army) = across(false, 0);
    let mut game = Match::new(world);
    game.turn_on(&[Line::Front]);
    game.hold_front(army, 2);
    game.run(JUDGE_EVERY + 2);
    let standing = game.staff.standing(Line::Front);
    assert_eq!((standing.done, standing.goal), (1, 2));
    game.run(600);
    assert_eq!((raised_at(&game), game.troops(army)), (vec![p(0)], 1));
    assert_eq!(game.progress(Line::Front), Progress::NoHub);
}

/// 자리를 잃었거나 직접 명령을 받은 사단은 곧 돌아와 빈 칸에 설 것으로 본다. 걸어서 닿지 않는 칸까지 그러지는 않는다.
#[test]
fn a_division_without_a_post_counts_only_for_provinces_it_can_reach() {
    let (world, army) = across(true, 2);
    let mut game = Match::new(world);
    game.turn_on(&[Line::Front]);
    game.hold_front(army, 2);
    let division = game.state.divisions[0].id;
    game.order(Order::Move {
        division,
        destination: p(0),
    });
    game.run(JUDGE_EVERY + 2);
    assert_eq!(raised_at(&game), [p(5)]);
}

/// 만드는 중인 사단도 그 허브에서 걸어갈 수 있는 빈 칸만 채울 것으로 본다. 본토에서 직접 만들고 있어도 먼 쪽의 빈 칸은
/// 먼 쪽에서 채운다.
#[test]
fn a_division_being_raised_counts_only_for_provinces_it_can_reach() {
    let (world, army) = across(true, 1);
    let mut game = Match::new(world);
    game.step(vec![Basic::Raise {
        at: p(0),
        unit_type: UnitTypeId(0),
        army: Some(army.since(0)),
        count: 1,
        by: None,
    }]);
    game.turn_on(&[Line::Front]);
    game.hold_front(army, 2);
    game.run(JUDGE_EVERY + 2);
    let at: Vec<_> = game.works().iter().map(|w| w.job.clone()).collect();
    assert_eq!(at.len(), 2, "{at:?}"); // 직접 시킨 것은 아직 만드는 중이다
    assert_eq!(raised_at(&game), [p(5)]);
}

/// 두 줄짜리 평지를 적의 두 열(2, 3)이 왼쪽 두 열과 오른쪽 두 열로 가른다. 우리 칸마다 허브와 공장이 있고 재고도 넉넉하다.
/// 맡을 칸은 왼쪽의 1, 7과 오른쪽의 4, 10이다. `corps`마다 사단이 선 칸을 적는다.
fn split(corps: &[&[usize]]) -> (Match, Vec<ArmyId>) {
    let (world, ids) = split_world(corps);
    (Match::new(world), ids)
}

fn split_world(corps: &[&[usize]]) -> (World, Vec<ArmyId>) {
    split_rows(2, corps)
}

/// 같은 모양에 줄이 `rows`개다. 왼쪽의 전선은 1, 7, 13, … 번 칸이다.
fn split_rows(rows: usize, corps: &[&[usize]]) -> (World, Vec<ArmyId>) {
    let mut world = grid(6, rows, 2, 0);
    world.initial_divisions.clear();
    let ids = corps.iter().enumerate().map(|(n, at)| {
        let army = add_army(&mut world, 0, &format!("{n}"));
        for &at in *at {
            add_division(&mut world, 0, at, Some(army));
        }
        army
    });
    let ids = ids.collect();
    for (index, province) in world.provinces.iter_mut().enumerate() {
        let enemy = matches!(index % 6, 2 | 3);
        world.initial_control[index] = Some(FactionId::from_index(usize::from(enemy)));
        (province.hub, province.factory) = if enemy { (0, 1) } else { (5, 10) };
    }
    world.initial_stock = 900;
    (world, ids)
}

/// 이 군단들을 야전군 하나로 묶어 이 칸을 눌러 전선을 맡긴다.
fn hold_as_field(game: &mut Match, corps: &[ArmyId], at: ProvinceId) {
    game.order(Order::CreateField { army: corps[0] });
    let field = game.staff.armies().find(|a| a.field).unwrap().id;
    for &army in &corps[1..] {
        game.order(Order::AttachCorps {
            army,
            field: Some(field),
        });
    }
    game.hold_front(field, at.index());
}

/// 맡은 사단이 있는 칸.
fn manned(game: &mut Match) -> BTreeSet<ProvinceId> {
    game.staff
        .divisions()
        .iter()
        .filter_map(|d| d.post)
        .collect()
}

/// 전선 채우기만 켜고 1,500틱을 둔다. 네 칸이 모두 채워지고, 빈 칸이 있는 동안에는 채웠다고 하지 않고, 사단이 군단마다의
/// 칸보다 많이 나오지 않는다.
fn fills_all(game: &mut Match, what: &str) {
    let all = BTreeSet::from([1, 4, 7, 10].map(p));
    game.turn_on(&[Line::Front]);
    for tick in 0..1500 {
        game.run(1);
        if tick > 0 && game.progress(Line::Front) == Progress::Met {
            assert_eq!(
                manned(game),
                all,
                "{what}: 빈 칸을 두고 채웠다고 한다, {tick}"
            );
        }
    }
    assert_eq!(manned(game), all, "{what}");
    assert_eq!(game.progress(Line::Front), Progress::Met, "{what}");
}

/// 군단 둘을 묶은 야전군이 떨어진 두 땅을 맡는다. 빈 칸은 그 칸을 맡은 군단의 사단으로 채운다. 다른 군단에 넣으면 그 군단이
/// 두 땅에 걸치면서 구간이 뒤집히고, 있던 사단이 자리를 잃는다.
#[test]
fn a_field_army_on_two_lands_fills_both() {
    let (mut game, corps) = split(&[&[4], &[1]]);
    hold_as_field(&mut game, &corps, p(2));
    fills_all(&mut game, "서로 반대쪽");
    let raised: Vec<_> = game
        .log
        .iter()
        .filter_map(|(_, o)| match o {
            Basic::Raise { at, army, .. } => Some((at.index() % 6 > 2, army.unwrap().id)),
            _ => None,
        })
        .collect();
    assert_eq!(
        BTreeSet::from_iter(raised.clone()),
        BTreeSet::from([(true, corps[0]), (false, corps[1])])
    );
    assert_eq!(raised.len(), 2);
}

/// 사단이 어디에 서 있고 군단이 몇이든 네 칸을 모두 채우고, 필요한 만큼만 만든다.
#[test]
fn a_field_army_fills_both_lands_wherever_its_divisions_stand() {
    let scenes: [(&str, &[&[usize]], usize); 6] = [
        ("저마다 제 쪽", &[&[1], &[4]], 2),
        ("한 군단이 두 땅에", &[&[1, 4]], 2),
        ("한 군단이 두 땅에, 한 군단은 한쪽에", &[&[1, 4], &[4]], 1),
        ("셋이 양쪽에", &[&[4], &[1], &[4]], 1),
        ("한쪽에만", &[&[1]], 3),
        ("빈 군단 하나", &[&[]], 4),
    ];
    for (what, corps, raised) in scenes {
        let (mut game, ids) = split(corps);
        hold_as_field(&mut game, &ids, p(2));
        fills_all(&mut game, what);
        assert_eq!(raised_at(&game).len(), raised, "{what}");
    }
    // 저쪽 땅에 아무도 없으면 구간을 군단끼리 나눠 맡는다. 저마다 저쪽에도 사단이 생기면 야전군이 구간을 다시 나누고, 자리를
    // 잃은 사단 대신 몇을 더 만든다. 그래도 칸은 다 차고 거기서 그친다.
    for (what, corps, most) in [
        ("같은 쪽", [&[1][..], &[7]], 4),
        ("빈 군단 둘", [&[][..], &[]], 7),
    ] {
        let (mut game, ids) = split(&corps);
        hold_as_field(&mut game, &ids, p(2));
        fills_all(&mut game, what);
        assert!(
            raised_at(&game).len() <= most,
            "{what}: {:?}",
            raised_at(&game)
        );
    }
}

/// 야전군 없이 군단마다 전선을 맡아도 다 채운다. 한 군단은 왼쪽의 국경만, 다른 군단은 두 땅을 모두 맡아 칸이 일부만 겹친다. 첫
/// 장면에서는 새 사단이 다른 군단이 선 칸에 서서, 빈 칸보다 하나를 더 만든다.
#[test]
fn corps_with_fronts_of_their_own_fill_both_lands() {
    let scenes = [
        ([&[4][..], &[1]], [2, 2], 3),
        ([&[1], &[4]], [0, 2], 2),
        ([&[], &[]], [0, 2], 4),
    ];
    for (corps, points, raised) in scenes {
        let (mut game, ids) = split(&corps);
        for (&army, at) in ids.iter().zip(points) {
            game.hold_front(army, at);
        }
        let what = format!("{corps:?} {points:?}");
        fills_all(&mut game, &what);
        assert_eq!(raised_at(&game).len(), raised, "{what}");
    }
}

/// 한 땅의 두 국경(1과 3)을 두 군단이 하나씩 맡는다. 저마다 제 전선의 칸만 채운다: 다른 전선의 빈 칸을 제 것으로 보면, 만들어도
/// 줄지 않아 끝없이 시킨다.
#[test]
fn a_front_fills_only_provinces_of_its_own() {
    let mut world = grid(5, 1, 2, 0);
    let ids = ["A", "B"].map(|name| add_army(&mut world, 0, name));
    for (index, province) in world.provinces.iter_mut().enumerate() {
        let enemy = index == 0 || index == 4;
        world.initial_control[index] = Some(FactionId::from_index(usize::from(enemy)));
        (province.hub, province.factory) = if enemy { (0, 1) } else { (5, 10) };
    }
    world.initial_stock = 900;
    let mut game = Match::new(world);
    game.turn_on(&[Line::Front]);
    game.hold_front(ids[0], 0);
    game.hold_front(ids[1], 4);
    game.run(400);
    assert_eq!(raised_at(&game).len(), 2);
    assert_eq!(ids.map(|id| game.troops(id)), [1, 1]);
    assert_eq!(game.progress(Line::Front), Progress::Met);
}

/// 빈 칸을 채울 사단을 플레이어나 다른 줄이 만들고 있는 동안에도 채웠다고 하지 않는다. 왼쪽에 사단 둘, 오른쪽의 떨어진 땅에 허브 하나와
/// 맡을 칸 둘이 있다. 플레이어가 거기서 둘을 만들고 있어 전선 채우기는 시킬 것이 없다.
#[test]
fn a_division_raised_by_another_line_does_not_fill_the_front_before_it_is_there() {
    let (mut world, corps) = split_world(&[&[1, 7]]);
    for (index, province) in world.provinces.iter_mut().enumerate() {
        if ![0, 6, 11].contains(&index) {
            (province.hub, province.factory) = (0, 1);
        }
    }
    let mut game = Match::new(world);
    game.hold_front(corps[0], 2);
    let raise = Basic::Raise {
        at: p(11),
        unit_type: UnitTypeId(0),
        army: Some(corps[0].since(0)),
        count: 2,
        by: None,
    };
    game.step(vec![raise]);
    game.turn_on(&[Line::Front, Line::Raise]);
    let mut waited = 0;
    for _ in 0..1500 {
        game.run(1);
        let short = !unmanned(&mut game).is_empty();
        let standing = game.staff.standing(Line::Front);
        let own = !game.auto(Line::Front).is_empty();
        if short && !own && standing.done >= standing.goal {
            waited += 1;
            let said = standing.progress;
            assert_ne!(said, Progress::Met, "{}", game.state.tick);
        }
    }
    assert!(waited > 10, "{waited}");
}

/// 땅과 군단을 아무렇게나 놓아도 지켜야 하는 것: 맡은 칸에 사단이 없는데 걸어갈 수 있는 허브가 있으면 목표를 채웠다고
/// 하지 않고, 끝내 채운다. 어디서든 만드는 것은 언젠가 그친다.
#[test]
fn every_province_that_can_be_manned_is_manned_however_the_land_lies() {
    for lines in [&[Line::Front][..], &[Line::Front, Line::Stock]] {
        (1..=40).for_each(|seed| fills_a_random_land(seed, lines));
    }
}

/// 빈 칸을 채울 사단을 어느 줄이 만들고 있든, 빈 칸을 두고 채웠다고 하지 않는다.
#[test]
fn no_front_is_called_full_before_it_is_whatever_lines_are_on() {
    let list = ProductionList::standard(&Map::of(&rich(0).0));
    let all: Vec<_> = list.lines.iter().map(|l| l.0).collect();
    for lines in [&[Line::Front, Line::Raise][..], &all] {
        (1..=40).for_each(|seed| fills_a_random_land(seed, lines));
    }
}

/// 사단 창설은 끝없이 만든다. 새 사단은 사단이 가장 적은 군단에 들어가 빈 칸에서 먼 땅에 설 수도 있으므로, 그때는 줄의 말만
/// 본다.
fn fills_a_random_land(seed: u64, lines: &[Line]) {
    let endless = lines.contains(&Line::Raise);
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    // 선형 합동 생성기의 윗자리.
    let mut any = |n: usize| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        usize::try_from(state >> 33).unwrap() % n
    };
    let (width, height) = (5 + any(5), 1 + any(3));
    let (cut, wide) = (1 + any(width - 3), 1 + any(2));
    let mut world = grid(width, height, 2, 0);
    world.initial_divisions.clear();
    for (index, province) in world.provinces.iter_mut().enumerate() {
        // 적의 열 하나나 둘이 땅을 가르고, 드문드문 뒤집힌다. 허브가 없는 칸도 있다.
        let column = (cut..cut + wide).contains(&(index % width));
        let enemy = column != (any(12) == 0);
        world.initial_control[index] = Some(FactionId::from_index(usize::from(enemy)));
        let hub = !enemy && any(3) > 0;
        (province.hub, province.factory) = if hub { (5, 10) } else { (0, 1) };
    }
    if !endless {
        for unit in &mut world.unit_types {
            (unit.raise_cost, unit.raise_pace) = (2000 * PRODUCT, 100 * PRODUCT);
        }
    }
    world.initial_stock = 900;
    let ours = |p: &ProvinceId| world.initial_control[p.index()] == Some(us());
    let all: Vec<_> = (0..width * height).map(p).collect();
    let (own, enemy): (Vec<_>, Vec<_>) = all.into_iter().partition(ours);
    let mut corps = Vec::new();
    for n in 0..=any(3) {
        let army = add_army(&mut world, 0, &format!("{n}"));
        for _ in 0..any(4) {
            add_division(&mut world, 0, own[any(own.len())].index(), Some(army));
        }
        corps.push(army);
    }
    let mut game = Match::new(world);
    game.turn_on(lines);
    // 앞의 몇은 야전군으로 묶고, 나머지는 저마다 전선을 맡는다.
    let grouped = any(corps.len() + 1);
    if grouped > 0 {
        hold_as_field(&mut game, &corps[..grouped], enemy[any(enemy.len())]);
    }
    for &army in &corps[grouped..] {
        game.hold_front(army, enemy[any(enemy.len())].index());
    }
    let mut early = 0;
    for _ in 0..if endless { 600 } else { 400 } {
        game.run(1);
        let short = !unmanned(&mut game).is_empty();
        let met = game.progress(Line::Front) == Progress::Met;
        early = if short && met { early + 1 } else { 0 };
        assert!(
            early <= JUDGE_EVERY,
            "{seed} {lines:?}: 빈 칸을 두고 채웠다고 한다"
        );
    }
    if endless {
        return;
    }
    assert_eq!(unmanned(&mut game), BTreeSet::new(), "{seed}");
    let last = game
        .log
        .iter()
        .filter(|(_, o)| matches!(o, Basic::Raise { .. }))
        .map(|l| l.0)
        .max();
    assert!(last.unwrap_or(0) < 300, "{seed}: 아직도 만든다, {last:?}");
}

/// 실행 중인 전선의 칸 가운데 맡은 사단이 없는데, 우리 허브에서 걸어갈 수 있는 것.
fn unmanned(game: &mut Match) -> BTreeSet<ProvinceId> {
    let ours = |p: ProvinceId| game.state.controller(p) == Some(us());
    let hubs = (0..game.state.provinces.len()).map(p);
    let mut near: Vec<_> = hubs
        .filter(|&p| ours(p) && game.state.provinces[p.index()].hub > 0)
        .collect();
    let mut reached: BTreeSet<_> = near.iter().copied().collect();
    while let Some(here) = near.pop() {
        for edge in &game.world().province(here).edges {
            if ours(edge.to) && reached.insert(edge.to) {
                near.push(edge.to);
            }
        }
    }
    let posts = manned(game);
    let fronts = game.staff.armies().filter(|a| a.running);
    let cells = fronts.filter_map(|a| match a.queue.first()? {
        staff::Mission::Front { edges, .. } => Some(edges.clone()),
        _ => None,
    });
    let cells = cells.flatten().map(|edge| edge.0);
    cells
        .filter(|p| reached.contains(p) && !posts.contains(p))
        .collect()
}

/// 직접 명령을 받고 자리를 비운 사단은 돌아올 것으로 보고 더 만들지 않는다. 그동안 칸은 비어 있으므로 채웠다고 하지도 않는다.
#[test]
fn a_province_that_waits_for_its_division_is_not_filled() {
    let (mut game, ids) = split(&[&[1, 7], &[4, 10]]);
    hold_as_field(&mut game, &ids, p(2));
    game.turn_on(&[Line::Front]);
    game.run(20);
    assert_eq!(game.progress(Line::Front), Progress::Met);
    let division = game.state.divisions[0].id;
    game.order(Order::Move {
        division,
        destination: p(0),
    });
    game.run(JUDGE_EVERY + 1);
    let standing = game.staff.standing(Line::Front);
    assert_eq!((standing.progress, standing.goal), (Progress::Working, 0));
    game.run(200); // 다 가면 군단의 자리로 돌아온다
    assert_eq!(game.progress(Line::Front), Progress::Met);
    assert_eq!(raised_at(&game), []);
}

/// 도나우가 소련의 것이 된 유럽에서 터키가 소련을 눌러 전선을 맡기면, 캅카스의 국경과 해협 너머 이스탄불 쪽의 국경을
/// 함께 맡는다. 아나톨리아의 사단이 남아도 해협 너머에는 서지 못한다. 그쪽의 빈 칸은 이스탄불에서 하나를 만들어 채우고 그친다.
#[test]
fn thrace_is_filled_from_istanbul() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let mut world = data::load(&data, "europe").unwrap();
    let nation = |key: &str| {
        let at = world.factions.iter().position(|f| f.key == key);
        FactionId::from_index(at.unwrap())
    };
    let [turkey, danube, soviet] = ["turkey", "danube", "soviet"].map(nation);
    for holder in &mut world.initial_control {
        if *holder == Some(danube) {
            *holder = Some(soviet);
        }
    }
    // 적이 오지 않아야 자리만 본다. 시리아 쪽의 셋째 군단까지 첫 군단에 넣어, 캅카스의 열세 칸은 채우고도 남는다.
    world.initial_divisions.retain(|d| d.faction == turkey);
    let corps = |nth: usize| {
        let mut ours = (0..world.armies.len()).filter(|&a| world.armies[a].faction == turkey);
        Some(ArmyId::from_index(ours.nth(nth).unwrap()))
    };
    // 이스탄불 쪽의 세 칸에는 둘째 군단에서 둘을 받는다. 그래서 거기 한 칸이 빈다.
    let (first, second, third) = (corps(0), corps(1), corps(2));
    let mut borrowed = 0;
    for d in &mut world.initial_divisions {
        if d.army == second && borrowed < 2 {
            borrowed += 1;
            d.army = first;
        } else if d.army == third {
            d.army = first;
        }
    }
    let named = |name: &str| {
        let at = world.provinces.iter().position(|p| p.name == name);
        ProvinceId::from_index(at.unwrap())
    };
    let (moscow, istanbul) = (named("모스크바"), named("이스탄불"));
    let mut game = Match::of(world, turkey);
    let army = game.staff.armies().next().unwrap().id;
    game.turn_on(&[Line::Front]);
    game.hold_front(army, moscow.index());
    game.run(1800);
    assert_eq!(raised_at(&game), [istanbul]);
    assert_eq!(game.progress(Line::Front), Progress::Met);
}

#[test]
fn without_a_hub_the_front_line_says_so() {
    let (mut world, army) = rich(1);
    for province in &mut world.provinces {
        province.hub = 0;
    }
    let mut game = Match::new(world);
    game.turn_on(&[Line::Front]);
    game.hold_front(army, 3);
    game.run(JUDGE_EVERY + 2);
    assert_eq!(game.progress(Line::Front), Progress::NoHub);
    assert_eq!(game.log, []);
}

// ---- 장면 4: 막힌 철도 ----

/// 가로 한 줄: 생산 시설과 허브가 0에, 빈 허브가 `far`에 있고 그 사이가 레벨 1 철도다. 그다음 칸은 적의
/// 것이고 `far`를 우리 사단이 지킨다. 그래서 보급은 그 허브를 채우려 한다.
fn narrow(far: usize) -> World {
    let mut world = grid(far + 2, 1, 1, 0);
    world
        .factions
        .push(sim::testkit::faction("f2".into(), "B".into()));
    world.initial_control[far + 1] = Some(FactionId::from_index(1));
    add_division(&mut world, 1, far + 1, None);
    add_division(&mut world, 0, far, None);
    for (index, province) in world.provinces.iter_mut().enumerate() {
        province.factory = if index == 0 { 10 } else { 0 };
        province.hub = match index {
            0 => 1,
            _ if index == far => 5,
            _ => 0,
        };
        for edge in &mut province.edges {
            edge.rail = None;
        }
    }
    for a in 0..far {
        add_rail(&mut world, a, a + 1, 1);
    }
    world.rules.economy.factory_output = vec![200 * PRODUCT; 10];
    // 먼 허브는 끝없이 받고, 0의 허브에 밀린 것은 넓힌 철도로 하루 안에 빠진다.
    world.rules.economy.hub_storage[0] = 500 * PRODUCT;
    world.rules.economy.hub_storage[4] = 1_000_000 * PRODUCT;
    world.initial_stock = 20;
    world
}

#[test]
fn a_railway_that_is_full_for_a_day_is_widened_one_level_until_none_is_full() {
    let mut game = Match::new(narrow(4));
    game.turn_on(&[Line::Rails]);
    game.run(FULL_FOR - 4);
    assert_eq!(game.works(), [], "not a day yet");
    game.run(JUDGE_EVERY + 6);
    let mut levels: Vec<_> = game
        .auto(Line::Rails)
        .iter()
        .map(|w| match w.job {
            Job::Rail { a, b, level } => (a, b, level),
            _ => panic!("{w:?}"),
        })
        .collect();
    levels.sort();
    // 한 줄로 이어진 네 변을 함께, 한 단계만.
    assert_eq!(levels, [0, 1, 2, 3].map(|a| (p(a), p(a + 1), 2)));
    assert_eq!(
        game.staff.standing(Line::Rails).goal,
        1,
        "one place is short"
    );
    game.until("the second level", 100, |g| g.level(0, 1) == 2);
    // 생산 200을 레벨 4(240)면 나른다. 거기서 멈춘다.
    game.until("the railway carries it all", 400, |g| g.level(3, 4) == 4);
    game.run(80);
    assert_eq!((game.level(0, 1), game.works()), (4, &[][..]));
    assert_eq!(game.progress(Line::Rails), Progress::Met);
}

/// 위의 줄이 철도에 막혀 다 받지 못하면, 생산품을 모으며 기다리지 않고 그 철도부터 넓힌다.
#[test]
fn a_line_held_up_by_a_railway_lets_the_railway_be_widened() {
    let mut world = narrow(8); // 0의 허브가 바로 나눠 주기에는 멀다
    world.rules.economy.factory_output = vec![90 * PRODUCT; 10];
    world.initial_stock = 0;
    let army = add_army(&mut world, 0, "A");
    add_division(&mut world, 0, 8, Some(army));
    let mut game = Match::new(world);
    let mut list = game.list(&[Line::Rails, Line::Raise]);
    list.per_corps = Some(9);
    let raise = list.lines.remove(8);
    list.lines.insert(3, raise); // 철도보다 위로
    game.give(&list);
    game.until("it is being widened", 120, |g| g.level(2, 3) == 2);
    assert_eq!(game.auto(Line::Raise)[0].job.sites().0, p(8));
}

/// 위의 줄이 막힌 철도로 오는 것을 다 가져가면 그 철도는 넓어지지 않는다. 그때만 철도를 푸는 일이 먼저 받는다.
#[test]
fn the_railway_that_holds_up_a_line_above_is_served_before_it() {
    let mut world = narrow(8);
    world.rules.economy.factory_output = vec![90 * PRODUCT; 10];
    world.initial_stock = 0;
    let army = add_army(&mut world, 0, "A");
    add_division(&mut world, 0, 8, Some(army));
    let mut game = Match::new(world);
    let mut list = game.list(&[Line::Rails, Line::Raise]);
    list.per_corps = Some(9);
    let raise = list.lines.remove(8);
    list.lines.insert(3, raise);
    game.give(&list);
    game.until("the list relieves the railway", 100, |g| {
        !g.auto(Line::Rails).is_empty()
    });
    game.run(JUDGE_EVERY + 2);
    assert!(game.staff.standing(Line::Rails).ahead);
    game.until("the whole railway is widened", 120, |g| {
        (0..8).all(|a| g.level(a, a + 1) >= 2)
    });
}

/// 두 줄짜리 땅. 윗줄 양 끝(0, `width - 1`)에 레벨 3 허브가 있고, 0의 것은 가득, 다른 것은 비어 있다. 오른쪽
/// 끝은 적의 칸과 맞댄 전선이고 우리 사단이 지킨다. `rails`에 레벨 1 철도를 놓는다.
fn detour(width: usize, rails: &[(usize, usize)]) -> Match {
    let mut world = grid(width, 2, 1, 0);
    world
        .factions
        .push(sim::testkit::faction("f2".into(), "B".into()));
    sim::testkit::add_island(&mut world, 1);
    let enemy = 2 * width;
    world.provinces[enemy]
        .edges
        .push(sim::testkit::edge(width - 1));
    world.provinces[width - 1]
        .edges
        .push(sim::testkit::edge(enemy));
    add_division(&mut world, 0, width - 1, None);
    for (index, province) in world.provinces.iter_mut().enumerate() {
        if index == enemy {
            continue;
        }
        province.factory = if index == 0 { 10 } else { 0 };
        province.hub = if index == 0 || index == width - 1 {
            3
        } else {
            0
        };
        for edge in &mut province.edges {
            edge.rail = None;
        }
    }
    for &(a, b) in rails {
        add_rail(&mut world, a.min(b), a.max(b), 1);
    }
    let full = world.rules.economy.hub_storage[2];
    let mut game = Match::new(world);
    game.state.provinces[0].stock = full;
    game.state.provinces[width - 1].stock = 0;
    game.look();
    game
}

/// 아랫줄로 돌아가는 철도: 0–w–…–(2w-1)–(w-1).
fn round(width: usize) -> Vec<(usize, usize)> {
    let mut rails = vec![(0, width)];
    rails.extend((width..2 * width - 1).map(|a| (a, a + 1)));
    rails.push((2 * width - 1, width - 1));
    rails
}

/// 목록이 막힌 철도를 푸느라 시킨 변과 레벨.
fn relief(game: &Match) -> Vec<(usize, usize, u8)> {
    let works = game.auto(Line::Rails).into_iter();
    let mut edges: Vec<_> = works
        .map(|w| match w.job {
            Job::Rail { a, b, level } => (a.index(), b.index(), level),
            _ => panic!("{w:?}"),
        })
        .collect();
    edges.sort_unstable();
    edges
}

/// 돌아가는 철도가 막혔고, 질러가는 새 철도가 그것을 모두 넓히는 것보다 싸다.
#[test]
fn a_shortcut_is_laid_when_it_costs_less_than_widening() {
    let mut game = detour(5, &round(5));
    game.turn_on(&[Line::Rails]);
    game.run(FULL_FOR - 4);
    assert_eq!(game.works(), [], "not a day yet");
    game.run(2 * JUDGE_EVERY);
    assert_eq!(relief(&game), [0, 1, 2, 3].map(|a| (a, a + 1, 1)));
    let standing = game.staff.standing(Line::Rails);
    assert_eq!((standing.goal, standing.done), (1, 1), "one place is short");
    game.until("the shortcut is there", 200, |g| {
        (0..4).all(|a| g.level(a, a + 1) == 1)
    });
    game.run(JUDGE_EVERY + 2);
    assert!(game.carried(3, 4) > 0, "and it is used");
    assert_eq!(game.level(5, 6), 1, "the way round is not widened too");
}

/// 막힌 철도가 가장 짧은 길이면 넓힌다.
#[test]
fn the_railway_is_widened_when_no_shortcut_costs_less() {
    let straight: Vec<_> = (0..4).map(|a| (a, a + 1)).collect();
    let mut game = detour(5, &straight);
    game.turn_on(&[Line::Rails]);
    game.run(FULL_FOR + 2 * JUDGE_EVERY);
    assert_eq!(relief(&game), [0, 1, 2, 3].map(|a| (a, a + 1, 2)));
}

/// 넓히기와 새로 놓기를 섞은 길이 가장 싸면 그렇게 한다.
#[test]
fn a_way_out_may_be_part_shortcut_and_part_widening() {
    // 0–1–2는 곧게 가고, 2에서 4까지만 아랫줄로 돌아간다.
    let mut game = detour(5, &[(0, 1), (1, 2), (2, 7), (7, 8), (8, 9), (9, 4)]);
    game.turn_on(&[Line::Rails]);
    game.run(FULL_FOR + 2 * JUDGE_EVERY);
    let want = [(0, 1, 2), (1, 2, 2), (2, 3, 1), (3, 4, 1)];
    assert_eq!(relief(&game), want);
}

/// 막힌 것이 없으면 질러갈 데가 있어도 놓지 않는다.
#[test]
fn no_shortcut_is_laid_where_nothing_is_jammed() {
    let mut game = detour(5, &round(5));
    game.state.provinces[4].stock = game.state.provinces[0].stock;
    game.look();
    game.turn_on(&[Line::Rails]);
    game.run(200);
    let laid = game.state.rails.iter().filter(|r| r.level > 0).count();
    assert_eq!((game.works(), laid), (&[][..], 6));
    assert_eq!(game.progress(Line::Rails), Progress::Met);
}

/// 지름길을 취소하면 그 옆으로 또 놓지도, 돌아가는 철도를 대신 넓히지도 않는다.
#[test]
fn a_cancelled_shortcut_is_not_replaced_by_another_way() {
    let mut game = detour(5, &round(5));
    game.turn_on(&[Line::Rails]);
    game.run(FULL_FOR + 2 * JUDGE_EVERY);
    let works: Vec<_> = game.works().iter().map(|w| w.id).collect();
    assert_eq!(works.len(), 4);
    game.step(vec![Basic::CancelWorks { works, by: None }]);
    game.run(40);
    let built = |g: &Match| {
        g.state
            .rails
            .iter()
            .map(|r| u32::from(r.level))
            .sum::<u32>()
    };
    assert_eq!((game.works(), built(&game)), (&[][..], 6));
    assert_eq!(game.staff.walled(), [p(4)], "취소한 길 말고는 없다");
    assert_eq!(game.staff.given_up(Line::Rails), 1);
    assert_eq!(game.progress(Line::Rails), Progress::GivenUp);
    game.turn_on(&[]);
    game.turn_on(&[Line::Rails]);
    game.run(2);
    assert_eq!(relief(&game).len(), 4);
}

/// 가운데 허브가 `half`칸씩 떨어진 양 끝의 허브로 나르는 한 줄. 레벨 1 철도가 모두 놓여 있다. 양 끝은 적의 칸과
/// 맞댄 전선이고 우리 사단이 하나씩 지킨다.
fn both_ways(half: usize) -> Match {
    let hubs = [0, half, 2 * half];
    let rails: Vec<usize> = (0..2 * half).collect();
    let mut world = strip(2 * half + 1, &hubs, &rails);
    world.provinces[0].factory = 0;
    world.provinces[half].factory = 10;
    world.rules.economy.factory_output = vec![200 * PRODUCT; 10];
    let enemy = 2 * half + 1;
    world.provinces[enemy].factory = 0;
    for end in [0, 2 * half] {
        world.provinces[enemy].edges.push(sim::testkit::edge(end));
        world.provinces[end].edges.push(sim::testkit::edge(enemy));
        add_division(&mut world, 0, end, None);
    }
    let full = world.rules.economy.hub_storage[2];
    let mut game = Match::new(world);
    for (hub, stock) in hubs.into_iter().zip([0, full, full]) {
        game.state.provinces[hub].stock = stock;
    }
    game.look();
    game
}

/// 만드는 것이 많은 허브 0과 자리가 있는 허브 `rooms`가 레벨 1 철도로 이어진 한 줄. 모자란 곳은 어디에도 없다.
fn outlet(width: usize, rooms: &[usize], rails: usize) -> Match {
    let mut hubs = vec![0];
    hubs.extend(rooms);
    let mut world = strip(width, &hubs, &(0..rails).collect::<Vec<_>>());
    world.rules.economy.factory_output = vec![200 * PRODUCT; 10];
    Match::new(world)
}

/// 허브 0을 가득 찬 채로, `rooms`를 절반으로 두고 흐르게 한다.
fn brim(game: &mut Match, rooms: &[usize], ticks: u64) {
    for _ in 0..ticks {
        game.state.provinces[0].stock = 9000 * PRODUCT;
        for &hub in rooms {
            game.state.provinces[hub].stock = 4500 * PRODUCT;
        }
        game.run(1);
    }
}

/// 가득 찬 허브에서 좁은 길로 다 내보내지 못해 공장이 서도 그 길을 넓힌다. 받는 쪽에 모자란 것이 없어도 그렇다.
/// 취소하면 다시 내지 않는다.
#[test]
fn what_cannot_get_out_of_a_full_hub_is_given_a_wider_railway() {
    let mut game = outlet(8, &[5], 5);
    game.turn_on(&[Line::Rails]);
    brim(&mut game, &[5], FULL_FOR + 3 * JUDGE_EVERY);
    assert_eq!(relief(&game), [0, 1, 2, 3, 4].map(|a| (a, a + 1, 2)));
    let works = game.works().iter().map(|w| w.id).collect();
    game.step(vec![Basic::CancelWorks { works, by: None }]);
    brim(&mut game, &[5], FULL_FOR + 12 * JUDGE_EVERY);
    assert_eq!(relief(&game), []);
    assert_eq!(game.staff.given_up(Line::Rails), 1);
}

/// 저쪽 끝에 더 나르는 길을 취소했으면, 이쪽 끝에서 내보낼 길이라며 다른 길을 내지 않는다.
#[test]
fn a_cancelled_relief_is_not_laid_again_from_its_other_end() {
    let mut game = detour(5, &round(5));
    game.turn_on(&[Line::Rails]);
    game.run(FULL_FOR + 2 * JUDGE_EVERY);
    let works: Vec<_> = game.works().iter().map(|w| w.id).collect();
    assert!(!works.is_empty());
    game.step(vec![Basic::CancelWorks { works, by: None }]);
    let full = game
        .world()
        .rules
        .economy
        .storage(game.state.provinces[0].hub);
    for _ in 0..FULL_FOR + 12 * JUDGE_EVERY {
        game.state.provinces[0].stock = full;
        let stock = &mut game.state.provinces[4].stock;
        *stock = (*stock).min(full / 2);
        game.run(1);
        assert_eq!(relief(&game), []);
    }
    assert!(
        game.staff.walled().contains(&p(0)),
        "{:?}",
        game.staff.walled()
    );
}

/// 내보낼 곳이 플레이어가 잇지 않기로 한 허브뿐이면 길을 내지 않는다.
#[test]
fn what_cannot_get_out_is_not_led_to_a_hub_the_player_keeps_apart() {
    let mut game = outlet(8, &[1, 5], 1);
    game.turn_on(&[Line::Connect]);
    game.run(3);
    let works: Vec<_> = game.works().iter().map(|w| w.id).collect();
    assert!(!works.is_empty());
    game.step(vec![Basic::CancelWorks { works, by: None }]);
    game.turn_on(&[Line::Connect, Line::Rails]);
    for _ in 0..FULL_FOR + 12 * JUDGE_EVERY {
        game.state.provinces[1].stock = 9000 * PRODUCT;
        brim(&mut game, &[5], 1);
    }
    let joined = (1..5).map(|a| game.level(a, a + 1)).max();
    assert_eq!((relief(&game), joined), (vec![], Some(0)));
    // 받을 허브가 하나도 없으면 길의 탓이 아니다.
    assert!(game.staff.standing(Line::Rails).goal > 0);
    assert_eq!(game.staff.walled(), []);
}

/// 닿는 것이 한 번에 보낼 만큼이 안 돼도, 아무것도 없는 일에는 그것이라도 보낸다.
#[test]
fn a_site_with_nothing_at_all_gets_even_a_little() {
    let mut world = strip(8, &[0], &[]);
    world.provinces[0].factory = 0;
    world.provinces[7].factory = 1; // 지지 않게
    world.rules.economy.road_capacity = 20 * PRODUCT;
    let mut game = Match::new(world);
    game.state.provinces[0].stock = 80 * PRODUCT;
    game.look();
    game.step(vec![Basic::Build {
        facility: Build::Factory,
        provinces: vec![p(2)],
        level: 1,
        by: None,
    }]);
    game.until("it gets some", 40, |g| g.works()[0].received > 0);
}

/// 공장이 멈춰 있는 동안에는 공장을 더 짓지 않고 그렇게 말한다. 남는 것은 아래의 창설이 쓴다. 풀리면 다시 짓는다. 창설이
/// 꺼져 있으면 짓기가 남은 쓸 곳이므로 짓는다.
#[test]
fn no_more_factories_are_built_while_some_stand_still() {
    let play = |raising: bool| {
        let mut world = strip(12, &[0, 5], &[0, 1, 2, 3, 4]);
        let army = add_army(&mut world, 0, "A");
        world.initial_divisions[0].army = Some(army);
        let mut game = Match::new(world);
        match raising {
            true => game.turn_on(&[Line::Factories, Line::Raise]),
            false => game.turn_on(&[Line::Factories]),
        }
        let fill = |game: &mut Match, ticks: u64| {
            for _ in 0..ticks {
                for hub in [0, 5] {
                    game.state.provinces[hub].stock = 9000 * PRODUCT;
                }
                game.run(1);
            }
        };
        fill(&mut game, 120);
        (game, fill)
    };
    let (mut game, _) = play(true);
    assert_eq!(game.progress(Line::Factories), Progress::Idle);
    let levels = |g: &Match| {
        g.state
            .provinces
            .iter()
            .map(|p| u32::from(p.factory))
            .sum::<u32>()
    };
    let going = game.auto(Line::Factories).len();
    let before = levels(&game);
    game.until("it goes on once there is room", 400, |g| {
        g.progress(Line::Factories) != Progress::Idle
    });
    assert!(levels(&game) <= before + u32::try_from(going).unwrap());
    let (game, _) = play(false);
    assert_ne!(game.progress(Line::Factories), Progress::Idle);

    // 쉬는 동안 다시 접속해도 쉰다.
    let (mut game, fill) = play(true);
    let going = game.auto(Line::Factories).len();
    game.rejoin(&[]);
    assert_eq!(game.progress(Line::Factories), Progress::Idle);
    fill(&mut game, 2 * JUDGE_EVERY);
    assert_eq!(game.progress(Line::Factories), Progress::Idle);
    assert!(game.auto(Line::Factories).len() <= going);
}

/// 길이 좁아 조금씩만 와도, 벌여 둔 사단을 두고 새것을 자꾸 벌이지 않는다. 흩뿌리면 모두 늦게 나온다.
#[test]
fn raising_is_not_scattered_because_the_ways_are_narrow() {
    let mut world = grid(16, 8, 1, 0);
    world
        .factions
        .push(sim::testkit::faction("f2".into(), "B".into()));
    sim::testkit::add_island(&mut world, 1);
    add_division(&mut world, 1, 128, None);
    for (index, province) in world.provinces.iter_mut().take(128).enumerate() {
        let (x, y) = (index % 16, index / 16);
        let site = x % 4 == 1 && y % 4 == 1;
        (province.hub, province.factory) = match site {
            true => (2, 4),
            false => (0, 0),
        };
    }
    world.rules.economy.factory_output = vec![16 * PRODUCT; 10];
    world.rules.economy.road_capacity = 20 * PRODUCT;
    world.initial_stock = 0;
    for name in ["A", "B", "C"] {
        add_army(&mut world, 0, name);
    }
    let mut game = Match::new(world);
    game.turn_on(&[Line::Raise]);
    let mut most = 0;
    let (mut sent, mut amount, mut last) = (0, 0, 0);
    for _ in 0..900 {
        game.run(1);
        most = most.max(game.auto(Line::Raise).len());
        let new = game.state.sends[0].list.iter().filter(|s| s.id.0 > last);
        for send in new {
            (sent, amount) = (sent + 1, amount + (send.left + send.moved) / PRODUCT);
        }
        last = game.state.sends[0].last;
    }
    assert!(most <= 4, "{most}");
    // 자투리로 나눠 보내지 않는다. 철도 없는 길 하나가 하루에 480을 나른다.
    assert!(amount / sent >= 130, "{sent} of {} each", amount / sent);
}

/// 작은 허브는 비축을 빼면 사단 하나가 반나절 쓸 만큼(1,200)이 쌓이지 않는다. 그래도 차례를 기다리던 창설이 이어진다.
#[test]
fn raising_that_waited_goes_on_at_a_small_hub() {
    let mut world = strip(7, &[0, 4], &[]);
    world.provinces[4].hub = 1;
    let enemy = 7;
    world.provinces[enemy].edges.push(sim::testkit::edge(6));
    world.provinces[6].edges.push(sim::testkit::edge(enemy));
    let army = add_army(&mut world, 0, "A");
    add_division(&mut world, 0, 6, Some(army));
    world.rules.economy.road_capacity = PRODUCT; // 허브 0의 것은 거의 오지 못한다
    let mut game = Match::new(world);
    game.state.provinces[0].stock = 9000 * PRODUCT;
    game.state.provinces[4].stock = 1500 * PRODUCT;
    game.look();
    game.turn_on(&[Line::Stock, Line::Raise]);
    game.until("it is begun", 60, |g| !g.auto(Line::Raise).is_empty());
    let hold = |game: &mut Match, stock: i64| {
        game.state.provinces[4].stock = stock * PRODUCT;
        game.run(1);
    };
    for _ in 0..60 {
        hold(&mut game, 900);
    }
    assert!(
        game.works().iter().any(|w| w.paused()),
        "{:?}",
        game.works()
    );
    for _ in 0..30 {
        hold(&mut game, 2400); // 목표를 떼면 900이 남는다
    }
    assert!(
        game.works().iter().any(|w| w.received > 0),
        "{:?}",
        game.works()
    );
}

/// 우리 땅이 다섯 칸이고 허브는 2에 하나뿐인 판. 적은 4의 옆에 있고, 거기 선 사단에 군단이 있다.
fn one_hub(rules: &sim::Rules, hub: u8, site: usize) -> Match {
    let mut world = strip(5, &[2], &[]);
    world.rules = rules.clone();
    world.provinces[0].factory = 0;
    world.provinces[site].factory = 3;
    world.provinces[2].hub = hub;
    let enemy = 5;
    world.provinces[enemy].edges.push(sim::testkit::edge(4));
    world.provinces[4].edges.push(sim::testkit::edge(enemy));
    let army = add_army(&mut world, 0, "A");
    add_division(&mut world, 0, 4, Some(army));
    Match::new(world)
}

/// 재고 목표가 무엇이든, 허브 하나뿐인 땅에서 멈춘 창설이 다시 이어져 사단이 나온다. 목표 위의 자리는 목표가 높을수록 좁다.
#[test]
fn raising_goes_on_whatever_the_goal_of_the_stock() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let rules = data::load(&dir, "europe").unwrap().rules;
    // 허브의 레벨, 공장이 선 칸(허브는 2다), 목표. 공장이 떨어져 있으면 허브는 끝까지 차지 않을 수 있다.
    for case in [
        (1, 1, 900),
        (2, 1, 850),
        (3, 1, 900),
        (1, 2, 100),
        (1, 2, 800),
        (1, 2, 900),
        (3, 2, 900),
    ] {
        let (hub, site, goal) = case;
        let mut game = one_hub(&rules, hub, site);
        let mut list = game.list(&[Line::Stock, Line::Raise]);
        list.stock = goal;
        game.give(&list);
        let before = game.state.divisions.len();
        let mut waited = 0;
        for _ in 0..4000 {
            game.run(1);
            let going = game.works().iter().any(|w| !w.paused());
            waited = if going { 0 } else { waited + 1 };
            assert!(waited < 700, "{case:?}: {:?}", game.works());
        }
        assert!(game.state.divisions.len() > before, "{case:?}");
    }
}

/// 허브가 둘이면 둘 다 조금씩 덜 찬 데서 멎을 수 있다. 목표 위가 그만큼 비어 있어도, 창설을 벌인다.
#[test]
fn raising_begins_though_each_of_two_hubs_stays_a_little_short() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let mut world = strip(7, &[2, 4], &[]);
    world.rules = data::load(&dir, "europe").unwrap().rules;
    for hub in [2, 4] {
        world.provinces[hub].hub = 1;
    }
    let enemy = 7;
    world.provinces[enemy].edges.push(sim::testkit::edge(6));
    world.provinces[6].edges.push(sim::testkit::edge(enemy));
    let army = add_army(&mut world, 0, "A");
    add_division(&mut world, 0, 6, Some(army));
    let mut game = Match::new(world);
    let mut list = game.list(&[Line::Stock, Line::Raise]);
    list.stock = 900;
    game.give(&list);
    // 허브는 저마다 2,000을 쌓고 목표는 둘이 합쳐 3,600이다.
    let hold = |game: &mut Match, stock: i64| {
        for hub in [2, 4] {
            game.state.provinces[hub].stock = stock * PRODUCT;
        }
        game.run(1);
    };
    for _ in 0..60 {
        hold(&mut game, 1800);
    }
    assert!(game.works().is_empty(), "{:?}", game.works());
    for _ in 0..60 {
        hold(&mut game, 1890); // 목표 위에 180이 있다. 빈 자리는 저마다 한 번에 보내는 가장 적은 양(120)보다 좁다
    }
    assert!(!game.works().is_empty());
}

/// 먼저 모으는 허브가 차고 나면, 목록이 거기에 벌인 창설은 그 재고를 헐지 않는다. 재고 목표가 무엇이든 그렇다.
#[test]
fn raising_leaves_a_hub_that_gathers_full() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let rules = data::load(&dir, "europe").unwrap().rules;
    // 허브의 레벨, 공장이 선 칸(허브는 2다), 목표.
    for case in [(2, 1, 500), (3, 1, 500), (2, 2, 500), (2, 1, 900)] {
        let (hub, site, goal) = case;
        let mut game = one_hub(&rules, hub, site);
        let mut list = game.list(&[Line::Stock, Line::Raise]);
        list.stock = goal;
        game.give(&list);
        game.run(400);
        assert!(!game.works().is_empty(), "{case:?}: 벌인 창설이 있다");
        let (province, on) = (p(2), true);
        let gather = Order::Rally { province, on };
        game.staff.order(&gather).unwrap();
        let full = game.world().rules.economy.storage(hub);
        let stock = |game: &Match| game.state.provinces[2].stock;
        for _ in 0..1000 {
            if stock(&game) >= full * 97 / 100 {
                break;
            }
            game.run(1);
        }
        for _ in 0..2000 {
            game.run(1);
            let now = stock(&game);
            assert!(now >= full * 95 / 100, "{case:?}: {}", now / PRODUCT);
        }
    }
}

/// 차례를 기다리느라 멈춘 일은, 값이 얼마 남았든 허브에 남는 것이 있고 길이 열려 있으면 이어져 끝난다(이슈 #264). 칸에 있는
/// 것으로는 모자라지만 모자란 것이 적어 보내지 않는 사이에 끼이지 않는다.
#[test]
fn what_waits_for_its_turn_is_finished_however_little_is_left() {
    // 일에 남은 값과, 전선의 칸에 사단의 비축을 넘어 있는 재고.
    let left = [10, 60, 100, 130, 160, 300];
    for case in left
        .into_iter()
        .flat_map(|left| [0, 10, 44].map(|spare| (left, spare)))
    {
        let (left, spare) = case;
        let (mut world, _) = rich(1);
        for (a, b) in [(1, 2), (2, 3), (3, 11)] {
            add_rail(&mut world, a, b, 1);
        }
        world.initial_stock = 0;
        let mut game = Match::new(world);
        let list = game.list(&[]);
        game.give(&list);
        // 우리 땅에 만드는 것도 쌓인 것도 없고, 전선의 칸에 있는 것은 모두 사단의 몫이다. 그러면 일이 차례를 기다린다.
        let dry = |game: &mut Match| {
            for province in &mut game.state.provinces {
                (province.stock, province.factory) = (0, 0);
            }
            game.state.sends[0].list.clear();
            game.state.provinces[3].stock = 150 * PRODUCT;
        };
        let remains = |game: &mut Match, left: i64| {
            let mut rails = game.state.rails.iter_mut();
            let rail = rails.find(|r| (r.a, r.b) == (p(3), p(11))).unwrap();
            rail.work = (500 - left) * PRODUCT;
        };
        // 멈추기 전에 끝나지 않게, 그때까지는 많이 남겨 둔다.
        remains(&mut game, 300);
        dry(&mut game);
        game.look();
        game.step(vec![Basic::BuildRail {
            route: vec![p(3), p(11)],
            level: 2,
            by: None,
        }]);
        for _ in 0..40 {
            if game.works()[0].paused() {
                break;
            }
            dry(&mut game);
            remains(&mut game, 300);
            game.look();
            game.step(Vec::new());
        }
        assert!(game.works()[0].paused(), "{case:?}");
        remains(&mut game, left);
        // 허브가 모두 가득 찬다.
        fill(&mut game);
        for at in [0, 8, 16, 24] {
            game.state.provinces[at].factory = 10;
        }
        let unit = game.world().unit_types[0].clone();
        for d in &mut game.state.divisions {
            (d.org, d.strength) = (unit.max_org, unit.max_strength);
        }
        game.state.provinces[11].stock = 0;
        game.state.provinces[3].stock = (300 + spare) * PRODUCT;
        game.look();
        let (mut stops, mut stood) = (0, true);
        for _ in 0..100 {
            let Some(work) = game.works().first() else {
                break;
            };
            stops += usize::from(work.paused() && !stood);
            stood = work.paused();
            game.step(Vec::new());
        }
        assert!(game.works().is_empty(), "{case:?}: {:?}", game.works());
        assert!(stops <= 1, "{case:?}: {stops}");
    }
}

/// 먼저 모으는 허브에서는 그렇게 잇지 않는다: 목록이 멈춰 둔 창설에 남은 값이 적고 모자란 것도 적지만, 이으면 모아 둔 것을
/// 헐어 끝낸다. 옆 허브에 조금 남은 것이 그 일의 몫으로 오는 때다.
#[test]
fn what_waits_at_a_hub_that_gathers_does_not_draw_on_it() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let rules = data::load(&dir, "europe").unwrap().rules;
    // 창설에 남은 값과, 옆 허브에 있는 재고.
    for case in [(100, 50), (200, 100)] {
        let (left, beside) = case;
        let mut world = strip(5, &[1, 2], &[0, 1, 2, 3]);
        world.rules = rules.clone();
        world.provinces[0].factory = 3;
        for hub in [1, 2] {
            world.provinces[hub].hub = 2;
        }
        let enemy = 5;
        world.provinces[enemy].edges.push(sim::testkit::edge(4));
        world.provinces[4].edges.push(sim::testkit::edge(enemy));
        let army = add_army(&mut world, 0, "A");
        add_division(&mut world, 0, 4, Some(army));
        let mut game = Match::new(world);
        let mut list = game.list(&[Line::Stock, Line::Raise]);
        list.stock = 300;
        game.give(&list);
        game.until("그 허브에서 만들기 시작한다", 400, |game| {
            raises_at(game, 2).first().is_some_and(|w| given(w) > 0)
        });
        let (province, on) = (p(2), true);
        game.staff.order(&Order::Rally { province, on }).unwrap();
        let waits = |w: &Work| matches!(w.job, Job::Raise { at, .. } if at == p(2)) && w.paused();
        game.until("모으는 허브의 창설이 멈춘다", 200, |game| {
            game.works().iter().any(waits)
        });
        // 그 일만 남기고, 모으는 허브는 가득 채운다. 더 만드는 것도, 다른 데서 쓰는 것도 없다.
        let unit = game.world().unit_types[0].clone();
        let full = game.world().rules.economy.storage(2);
        let works = &mut game.state.factions[0].works;
        let mut work = works.iter().find(|w| waits(w)).unwrap().clone();
        let Job::Raise { progress, .. } = &mut work.job else {
            unreachable!()
        };
        *progress = unit.raise_cost - left * PRODUCT;
        *works = vec![work.clone()];
        // 전선의 사단이 쓰는 것도 이 허브에서 나가므로, 창설이 헌 것만 보이게 사단을 치운다.
        game.state.divisions.clear();
        for province in &mut game.state.provinces[..5] {
            (province.stock, province.factory) = (0, 0);
        }
        game.state.sends[0].list.clear();
        game.state.provinces[1].stock = beside * PRODUCT;
        game.state.provinces[2].stock = full;
        game.look();
        for _ in 0..60 {
            game.step(Vec::new());
            let stock = game.state.provinces[2].stock;
            assert_eq!(stock, full, "{case:?}: {}", stock / PRODUCT);
        }
        let still = game.works().iter().find(|w| w.id == work.id);
        assert!(still.is_some_and(Work::paused), "{case:?}: {still:?}");
    }
}

/// 이 칸의 사단 창설.
fn raises_at(game: &Match, at: usize) -> Vec<&Work> {
    let here = |w: &&Work| matches!(w.job, Job::Raise { at: hub, .. } if hub == p(at));
    game.works().iter().filter(here).collect()
}

/// 창설에 지금까지 들어간 것.
fn given(work: &Work) -> i64 {
    match work.job {
        Job::Raise { progress, .. } => progress,
        _ => 0,
    }
}

/// 허브 둘이 이어진 땅(1과 2, 전선에서 가까운 것은 2)에서 목록이 2에 사단을 만들고 있다. `started`가 거짓이면 아직 들어간
/// 것이 없다.
fn raising_near_the_front(started: bool) -> Match {
    let mut game = raises_near_the_front();
    game.until("가까운 허브에서 만든다", 20, |game| {
        raises_at(game, 2).first().is_some_and(|w| given(w) > 0)
    });
    if !started {
        // 시킨 틱부터 받으므로, 들어간 것이 없는 일은 허브에 아무것도 없을 때 생긴다.
        for work in &mut game.state.factions[0].works {
            if let Job::Raise { progress, .. } = &mut work.job {
                *progress = 0;
            }
        }
        game.state.provinces[2].stock = 0;
        game.look();
    }
    game
}

/// 같은 땅에서, 목록이 첫 창설을 막 내려는 때.
fn raises_near_the_front() -> Match {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let mut world = strip(5, &[1, 2], &[0, 1, 2, 3]);
    world.rules = data::load(&dir, "europe").unwrap().rules;
    world.provinces[0].factory = 5;
    let enemy = 5;
    world.provinces[enemy].edges.push(sim::testkit::edge(4));
    world.provinces[4].edges.push(sim::testkit::edge(enemy));
    let army = add_army(&mut world, 0, "A");
    add_division(&mut world, 0, 4, Some(army));
    let mut game = Match::new(world);
    game.order(Order::Receive { army, on: true });
    let mut list = game.list(&[Line::Stock, Line::Raise]);
    list.stock = 300;
    list.per_corps = Some(2); // 하나만 더 만든다
    list.works = 1; // 공장이 적어 한 번에 하나만 벌인다
    game.give(&list);
    fill(&mut game);
    game.look();
    game
}

/// 플레이어가 먼저 모으기를 건 허브에 이미 만들던 사단이 있으면 멈춰 두고, 그 군단의 새 사단은 다른 허브에서 만든다. 아직 들어간 것이
/// 없으면 거둔다. 그동안 모은 것은 줄지 않고, 모으기를 거두면 멈춰 둔 것을 잇는다.
#[test]
fn what_was_raised_where_products_are_gathered_is_raised_elsewhere() {
    for started in [true, false] {
        let mut game = raising_near_the_front(started);
        let first = raises_at(&game, 2)[0].id;
        game.order(Order::Rally {
            province: p(2),
            on: true,
        });
        game.run(2); // 멈추라는 명령이 닿는다
        let full = game.world().rules.economy.storage(3);
        game.state.provinces[2].stock = full;
        let before = game.state.divisions.len();
        let mut elsewhere = false;
        for _ in 0..400 {
            game.step(Vec::new());
            let stock = game.state.provinces[2].stock;
            assert!(stock >= full * 95 / 100, "{started}: {}", stock / PRODUCT);
            elsewhere |= !raises_at(&game, 1).is_empty();
            // 멈춰 둔 것은 받지 못해 자리를 비켜 준 것이 아니다.
            assert_eq!(game.staff.standing(Line::Raise).starved, 0);
        }
        assert!(elsewhere, "{started}");
        assert!(game.state.divisions.len() > before, "{started}");
        let kept = raises_at(&game, 2);
        if !started {
            assert!(kept.is_empty(), "{kept:?}");
            continue;
        }
        assert!(kept.len() == 1 && kept[0].id == first && kept[0].paused());
        let stood = given(kept[0]);
        let (province, on) = (p(2), false);
        game.order(Order::Rally { province, on });
        game.until("멈춰 둔 것을 잇는다", 60, |game| {
            let first = raises_at(game, 2).into_iter().find(|w| w.id == first);
            first.is_some_and(|w| given(w) > stood)
        });
    }
}

/// 먼저 모으는 허브에서 아직 들어간 것이 없어 보이는 창설도, 멈춘 것이 뷰에 보인 다음에야 거둔다. 멈추라는 명령이 가는 사이에 받은
/// 것이 있으면 거두지 않고 멈춰 둔다: 만들던 사단을 거두면 들어간 것이 사라진다.
#[test]
fn what_arrives_while_the_order_to_stop_is_under_way_is_not_lost() {
    // 목록은 여섯 틱마다 따진다. 모으기를 거는 때가 그 가운데 어디든 같다.
    for wait in 0..6 {
        let mut game = raising_near_the_front(false);
        for _ in 0..wait {
            game.state.provinces[2].stock = 0;
            game.step(Vec::new());
        }
        let first = raises_at(&game, 2)[0].id;
        assert_eq!(given(raises_at(&game, 2)[0]), 0, "{wait}");
        let province = p(2);
        game.order(Order::Rally { province, on: true });
        game.state.provinces[2].stock = 0;
        game.run(1);
        let late = game.lose(); // 한 틱 늦게 닿는다
        game.state.provinces[2].stock = game.world().rules.economy.storage(3);
        game.step(Vec::new());
        let got = given(raises_at(&game, 2)[0]);
        assert!(got > 0, "{wait}");
        game.step(late);
        game.run(30);
        let kept = raises_at(&game, 2);
        assert!(kept.len() == 1 && kept[0].id == first, "{wait}: {kept:?}");
        assert!(kept[0].paused() && given(kept[0]) >= got, "{wait}");
    }
}

/// 군단까지 걸어갈 허브가 모두 먼저 모으는 곳이면 목록은 사단을 만들지 않고, 군단마다 그 까닭을 말한다. 아래의 줄은 기다리지 않는다.
#[test]
fn a_land_where_every_hub_gathers_raises_nothing_and_says_why() {
    let mut game = raising_near_the_front(false);
    let army = game.state.armies[0].id;
    for at in [1, 2] {
        let (province, on) = (p(at), true);
        game.order(Order::Rally { province, on });
    }
    game.run(30);
    assert!(raises_at(&game, 1).is_empty() && raises_at(&game, 2).is_empty());
    assert_eq!(game.progress(Line::Raise), Progress::Gathering);
    assert_eq!(receives(&game, army), Progress::Gathering);
    // 군단마다의 수가 없으면 사단 창설은 끝이 없지만, 만들 수 없는 동안에는 남는 것을 아래의 줄이 쓴다.
    let mut list = game.list(&[Line::Stock, Line::Raise, Line::Factories]);
    list.stock = 300;
    let raise = list.lines.iter().position(|l| l.0 == Line::Raise).unwrap();
    let raise = list.lines.remove(raise);
    let stock = list.lines.iter().position(|l| l.0 == Line::Stock).unwrap();
    list.lines.insert(stock + 1, raise);
    game.give(&list);
    game.run(30);
    assert_eq!(game.progress(Line::Raise), Progress::Gathering);
    assert!(!game.staff.standing(Line::Factories).unreached);
    assert!(!game.auto(Line::Factories).is_empty());
    let (province, on) = (p(1), false);
    game.order(Order::Rally { province, on });
    game.until("거둔 허브에서 만든다", 60, |game| {
        !raises_at(game, 1).is_empty()
    });
    assert!(raises_at(&game, 2).is_empty());
}

/// 먼저 모으는 허브가 가득 차 있다고 해서 다른 허브가 빈 것으로 보이지 않는다: 재고가 평균의 절반이 안 되는 허브에서는 만들지
/// 않는데, 그 평균에서 모으는 곳을 뺀다.
#[test]
fn a_hub_that_gathers_does_not_make_the_others_look_empty() {
    let mut game = raising_near_the_front(false);
    let (province, on) = (p(2), true);
    game.order(Order::Rally { province, on });
    let mut list = game.staff.production().clone();
    list.stock = 100;
    game.give(&list);
    let full = game.world().rules.economy.storage(3);
    let mut raised = false;
    for _ in 0..30 {
        (game.state.provinces[1].stock, game.state.provinces[2].stock) = (full / 5, full);
        game.step(Vec::new());
        raised |= !raises_at(&game, 1).is_empty();
    }
    assert!(raised, "{:?}", game.progress(Line::Raise));
}

/// 허브가 없는 생산 시설의 칸은 그 평균에 처음부터 들지 않는다. 거기에 모으기를 걸었다고 해서 그 재고까지 빼면 평균이 낮아져, 빈
/// 허브에서 만들기 시작한다.
#[test]
fn a_province_without_a_hub_that_gathers_does_not_lower_the_average() {
    let mut game = raises_near_the_front();
    let (province, on) = (p(0), true);
    game.order(Order::Rally { province, on });
    let mut list = game.staff.production().clone();
    list.stock = 100;
    game.give(&list);
    let full = game.world().rules.economy.storage(3);
    let storage = game.world().rules.economy.storage(0);
    let mut raised = false;
    for _ in 0..30 {
        let provinces = &mut game.state.provinces;
        assert_eq!(provinces[0].hub, 0);
        provinces[0].stock = storage;
        // 2번은 평균의 절반보다 조금 적다. 0번의 500까지 빼면 그 절반을 넘는다.
        (provinces[1].stock, provinces[2].stock) = (full, 1_900 * PRODUCT);
        game.step(Vec::new());
        assert!(raises_at(&game, 2).is_empty());
        raised |= !raises_at(&game, 1).is_empty();
    }
    assert!(raised, "{:?}", game.progress(Line::Raise));
}

/// 플레이어가 직접 시킨 창설은 먼저 모으는 허브에서도 그대로 간다. 목록이 멈추거나 거두지 않는다.
#[test]
fn what_the_player_raises_where_products_are_gathered_goes_on() {
    let mut game = raising_near_the_front(true);
    let (province, on) = (p(2), true);
    game.order(Order::Rally { province, on });
    game.run(30);
    fill(&mut game);
    game.look();
    let count = 1.try_into().unwrap();
    game.step(vec![Basic::Raise {
        at: p(2),
        unit_type: sim::UnitTypeId(0),
        count,
        army: None,
        by: None,
    }]);
    let id = game.works().iter().find(|w| w.by.is_none()).unwrap().id;
    game.until("직접 시킨 것이 나온다", 600, |game| {
        game.works().iter().all(|w| w.id != id)
    });
    let parked = raises_at(&game, 2);
    assert!(parked.len() == 1 && parked[0].paused());
    // 멈춰 둔 것을 플레이어가 다시 하게 하면 그 뒤로는 멈추지 않는다.
    let works = vec![parked[0].id];
    let (paused, by) = (false, None);
    game.step(vec![Basic::PauseWorks { works, paused, by }]);
    for _ in 0..30 {
        game.run(1);
        assert!(raises_at(&game, 2).iter().all(|w| !w.paused()));
    }
}

/// 플레이어가 먼저 모으는 칸에서는 목록이 생산 시설도 짓지 않는다. 짓던 것은 거두고, 들어간 것은 칸에 남아 모으기를 거두면 이어서
/// 짓는다. 지을 자리가 그런 칸뿐이면 그렇다고 말한다. 플레이어가 직접 시킨 것은 그대로 짓는다.
#[test]
fn no_factory_is_built_where_products_are_gathered() {
    let site = 2;
    let building = |game: &Match| {
        let here = |w: &&Work| matches!(w.job, Job::Factory { at, .. } if at == p(site));
        game.works().iter().filter(here).count()
    };
    let mut world = strip(5, &[1, 2], &[]);
    // 빈 칸은 모두 끝까지 지어 두고 한 칸만 남긴다.
    for (index, province) in world.provinces[..5].iter_mut().enumerate() {
        province.factory = if index == site { 1 } else { 10 };
    }
    let mut game = Match::new(world);
    fill(&mut game);
    game.look();
    game.turn_on(&[Line::Stock, Line::Factories]);
    let work = |game: &Match| game.state.provinces[site].factory_work;
    game.until("짓기 시작한다", 30, |game| work(game) > 0);
    let rally = |on| Order::Rally {
        province: p(site),
        on,
    };
    game.order(rally(true));
    game.run(1); // 멈추라는 명령이 닿는다
    let spent = work(&game);
    let full = game.world().rules.economy.storage(3);
    game.state.provinces[site].stock = full;
    game.run(30);
    assert_eq!((building(&game), work(&game)), (0, spent));
    assert!(game.state.provinces[site].stock >= full * 95 / 100);
    assert_eq!(game.progress(Line::Factories), Progress::Gathering);
    game.order(rally(false));
    game.until("이어서 짓는다", 30, |game| work(game) > spent);
    game.order(rally(true));
    game.run(10);
    let spent = work(&game);
    assert_eq!(building(&game), 0);
    game.step(vec![Basic::Build {
        facility: sim::Build::Factory,
        provinces: vec![p(site)],
        level: 2,
        by: None,
    }]);
    game.until("직접 시킨 것은 짓는다", 30, |game| {
        work(game) > spent
    });
}

/// 모으기를 건 다음에야 뷰에 보인 창설도 보이자마자 멈춘다: 다음에 따질 때까지 그 재고를 쓰지 않는다.
#[test]
fn a_division_seen_only_after_the_hub_gathers_stops_at_once() {
    let mut game = raises_near_the_front();
    game.run(1);
    assert!(game.works().is_empty());
    let late = game.lose();
    assert!(matches!(late[..], [Basic::Raise { at, .. }] if at == p(2)));
    let (province, on) = (p(2), true);
    game.order(Order::Rally { province, on });
    game.run(1); // 모으기를 건 것으로 한 번 따진다
    game.step(late);
    assert!(!game.works()[0].paused());
    game.run(1);
    assert!(game.works()[0].paused());
}

/// 떨어진 두 땅 가운데 하나의 허브를 모두 모으는 데 쓰면, 거기서 남는 것은 사단 창설의 아래 줄이 쓴다. 다른 땅에서는 여전히 사단
/// 창설이 남는 것을 다 쓴다.
#[test]
fn where_every_hub_gathers_the_lines_below_use_what_is_left() {
    for gathers in [false, true] {
        let (mut world, corps) = split_world(&[&[0, 1], &[4, 5]]);
        for province in &mut world.provinces {
            province.factory = province.factory.min(3); // 더 지을 자리가 있다
        }
        world.provinces[5].hub = 0; // 모으지 않는 칸 하나에 짓는다
        let mut game = Match::new(world);
        for &army in &corps {
            game.order(Order::Receive { army, on: true });
        }
        for at in [4, 10, 11] {
            let (province, on) = (p(at), gathers);
            game.order(Order::Rally { province, on });
        }
        let mut list = game.list(&[Line::Raise, Line::Factories]);
        let order = |line: &Line| match line {
            Line::Raise => 1,
            Line::Factories => 2,
            _ => 0,
        };
        list.lines.sort_by_key(|(line, _)| order(line));
        game.give(&list);
        fill(&mut game);
        game.look();
        game.run(40);
        assert!(!raises_at(&game, 0).is_empty() || !raises_at(&game, 1).is_empty());
        let unreached = game.staff.standing(Line::Factories).unreached;
        assert_eq!(unreached, !gathers);
    }
}

/// 많이 만드는 나라는 창고가 차 가면 그만큼 많은 사단을 함께 만든다. 재고 채우기의 아래에서도 그렇다.
#[test]
fn a_land_that_makes_much_raises_many_at_once() {
    let hubs: Vec<usize> = (0..12).collect();
    let mut world = strip(12, &hubs, &[]);
    for province in &mut world.provinces[..12] {
        province.factory = 10;
    }
    world.rules.economy.factory_output = vec![200 * PRODUCT; 10];
    add_army(&mut world, 0, "A");
    let mut game = Match::new(world);
    for province in &mut game.state.provinces[..12] {
        province.stock = 9000 * PRODUCT;
    }
    game.look();
    game.turn_on(&[Line::Stock, Line::Raise]);
    let mut most = 0;
    for _ in 0..100 {
        game.run(1);
        most = most.max(game.auto(Line::Raise).len());
    }
    assert!(most > 20, "{most}");
}

/// 만든 것이 갈 허브가 이미 넘치는 둘레에는 공장을 짓지 않고, 자리가 있는 허브의 둘레에 짓는다.
#[test]
fn factories_go_where_there_is_room_for_what_they_make() {
    let mut world = strip(12, &[1, 10], &[]);
    world.rules.economy.road_capacity = 0; // 둘은 서로 나르지 못한다
    add_army(&mut world, 0, "A");
    let mut game = Match::new(world);
    game.turn_on(&[Line::Factories, Line::Raise]);
    let mut sites = BTreeSet::new();
    for _ in 0..60 {
        game.state.provinces[1].stock = 9000 * PRODUCT;
        game.state.provinces[10].stock = 6000 * PRODUCT;
        game.run(1);
        sites.extend(
            game.auto(Line::Factories)
                .iter()
                .map(|w| w.job.sites().0.index()),
        );
    }
    assert!(
        !sites.is_empty() && sites.iter().all(|&at| at > 5),
        "{sites:?}"
    );
}

/// 재고 채우기의 아래에서 공장 짓기는 목표를 넘어 쌓인 것만 쓴다. 들어올 것까지 세면 공장이 끝없이 앞서 자란다.
#[test]
fn factories_use_only_what_has_piled_up_over_the_goal() {
    let hubs: Vec<usize> = (0..10).collect();
    let mut world = strip(24, &hubs, &[]);
    for province in &mut world.provinces[..10] {
        province.factory = 10;
    }
    world.rules.economy.factory_output = (1..=10).map(|n| n * 20 * PRODUCT).collect();
    add_army(&mut world, 0, "A");
    let mut game = Match::new(world);
    for province in &mut game.state.provinces[..10] {
        province.stock = 5000 * PRODUCT; // 목표는 4,500이다
    }
    game.look();
    game.turn_on(&[Line::Stock, Line::Factories, Line::Raise]);
    game.run(JUDGE_EVERY);
    let factories = game.auto(Line::Factories).len();
    assert!((1..=4).contains(&factories), "{factories}");
}

/// 막힌 곳마다 줄이 무엇을 찾았는지 따로 말한다: 더 나를 길이 없는 것과, 길은 있는데 값을 댈 생산품이 모자란 것.
/// 화면이 그것으로 말을 고른다. 넓힐 수 있는 철도를 두고 없다고 하지 않는다.
#[test]
fn a_full_railway_tells_whether_it_could_be_wider_and_whether_that_can_be_paid() {
    let found = |levels: usize, stock_first: bool| {
        let mut world = narrow(4);
        world.rules.economy.hub_storage[4] = 10_000 * PRODUCT;
        world.rules.economy.rail_build.cost = vec![1000 * PRODUCT; levels];
        let mut game = Match::new(world);
        let mut list = game.list(&[Line::Rails]);
        if stock_first {
            // 채울 만큼은 채웠지만 그 위에 쌓인 것으로는 아직 값을 대지 못한다.
            let at = |list: &ProductionList, line| list.lines.iter().position(|l| l.0 == line);
            let stock = list.lines.remove(at(&list, Line::Stock).unwrap()).0;
            let rails = at(&list, Line::Rails).unwrap();
            list.lines.insert(rails, (stock, true));
            list.stock = 100;
        }
        game.give(&list);
        game.run(FULL_FOR + 3 * JUDGE_EVERY);
        assert!(game.staff.standing(Line::Rails).goal > 0);
        let told = [game.staff.walled(), game.staff.unpaid()].map(|list| !list.is_empty());
        game.turn_on(&[]);
        game.run(JUDGE_EVERY);
        let off = [game.staff.walled(), game.staff.unpaid()];
        assert_eq!(off, [&[][..]; 2], "줄을 끄면 아무 말도 하지 않는다");
        told
    };
    assert_eq!(found(1, false), [true, false], "레벨 1이 끝이다");
    assert_eq!(found(5, true), [false, true]);
    assert_eq!(found(5, false), [false, false], "넓히고 있다");
}

/// 있는 것으로 값을 대지 못하고 만들지도 않으면, 길은 있는데 값을 대지 못한다고 한다.
#[test]
fn a_full_railway_that_nothing_will_ever_pay_for_is_unpaid() {
    let mut world = narrow(4);
    world.provinces[0].factory = 0;
    world.rules.economy.hub_storage[0] = 10_000 * PRODUCT;
    world.rules.economy.rail_build.cost = vec![5_000_000 * PRODUCT; 5];
    let mut game = Match::new(world);
    game.turn_on(&[Line::Rails]);
    let full = game.world().rules.economy.storage(1);
    for _ in 0..FULL_FOR + 3 * JUDGE_EVERY {
        game.state.provinces[0].stock = full;
        game.run(1);
    }
    assert_eq!(game.progress(Line::Rails), Progress::Barren);
    let told = [game.staff.walled(), game.staff.unpaid()];
    assert!(told[0].is_empty() && !told[1].is_empty(), "{told:?}");
}

/// 한쪽 길을 취소해도 다른 쪽이 막히면 푼다.
#[test]
fn a_cancelled_relief_keeps_no_other_hub_from_its_own() {
    let mut game = both_ways(4);
    let full = game.state.provinces[4].stock;
    game.turn_on(&[Line::Rails]);
    for _ in 0..FULL_FOR + 2 * JUDGE_EVERY {
        game.state.provinces[0].stock = 0;
        game.state.provinces[8].stock = full;
        game.run(1);
    }
    let left = relief(&game);
    assert!(
        !left.is_empty() && left.iter().all(|e| e.1 <= 4),
        "{left:?}"
    );
    let works = game.works().iter().map(|w| w.id).collect();
    game.step(vec![Basic::CancelWorks { works, by: None }]);
    // 왼쪽은 이제 찼고, 오른쪽에서 생산품을 쓴다.
    for _ in 0..FULL_FOR + 16 * JUDGE_EVERY {
        game.state.provinces[0].stock = full;
        let stock = &mut game.state.provinces[8].stock;
        *stock = (*stock).min(100 * PRODUCT);
        game.run(1);
    }
    assert_eq!(game.staff.given_up(Line::Rails), 1);
    assert!(
        (4..8).all(|a| game.level(a, a + 1) >= 2),
        "{:?}",
        relief(&game)
    );
    assert!((0..4).all(|a| game.level(a, a + 1) == 1));
}

/// 허브 잇기에서 잇지 않기로 한 허브에도, 거기에 이어진 철도에도 지름길이 닿지 않는다.
#[test]
fn a_shortcut_does_not_join_a_hub_the_player_keeps_apart() {
    for own_rail in [false, true] {
        let mut rails = round(6);
        if own_rail {
            rails.push((2, 3));
        }
        let mut game = detour(6, &rails);
        game.state.provinces[2].hub = 1;
        game.look();
        game.turn_on(&[Line::Connect]);
        game.run(3);
        let works: Vec<_> = game.works().iter().map(|w| w.id).collect();
        assert!(!works.is_empty());
        game.step(vec![Basic::CancelWorks { works, by: None }]);
        game.turn_on(&[Line::Connect, Line::Rails]);
        game.run(FULL_FOR + 12 * JUDGE_EVERY);
        let mut joined = vec![(1, 2), (2, 8)];
        if own_rail {
            joined.extend([(3, 4), (3, 9)]);
        }
        let joined = joined.into_iter().map(|(a, b)| game.level(a, b)).max();
        assert_eq!(joined, Some(0), "{own_rail}");
        let built = |g: &Match| {
            g.state
                .rails
                .iter()
                .map(|r| u32::from(r.level))
                .sum::<u32>()
        };
        assert!(built(&game) > 8, "but the jam is relieved round it");
    }
}

// ---- 허브 잇기 ----

/// `width`칸 한 줄을 모두 우리 땅으로 하고, 적은 바다 건너에 둔다. `hubs`에 레벨 3 허브를, `rails`에 레벨 1
/// 철도를 놓는다. 생산 시설은 0에만 있다.
fn strip(width: usize, hubs: &[usize], rails: &[usize]) -> World {
    let mut world = grid(width, 1, 1, 0);
    world
        .factions
        .push(sim::testkit::faction("f2".into(), "B".into()));
    sim::testkit::add_island(&mut world, 1);
    add_division(&mut world, 1, width, None);
    for (index, province) in world.provinces.iter_mut().enumerate() {
        province.factory = if index == 0 { 10 } else { 0 };
        province.hub = if hubs.contains(&index) { 3 } else { 0 };
        for edge in &mut province.edges {
            edge.rail = None;
        }
    }
    for &a in rails {
        add_rail(&mut world, a, a + 1, 1);
    }
    world
}

/// 목록이 놓는 변. 레벨은 늘 1이다.
fn laid(game: &Match) -> Vec<usize> {
    let mut edges: Vec<_> = game
        .auto(Line::Connect)
        .iter()
        .map(|w| match w.job {
            Job::Rail { a, b, level: 1 } if b.index() == a.index() + 1 => a.index(),
            _ => panic!("{w:?}"),
        })
        .collect();
    edges.sort_unstable();
    edges
}

#[test]
fn a_hub_no_railway_reaches_is_joined_to_the_others_and_then_the_line_stops() {
    // 0–1–2는 이어져 있고 6은 떨어져 있다.
    let mut game = Match::new(strip(8, &[0, 2, 6], &[0, 1]));
    game.turn_on(&[Line::Connect]);
    game.run(JUDGE_EVERY + 2);
    assert_eq!(laid(&game), [2, 3, 4, 5]);
    let standing = game.staff.standing(Line::Connect);
    assert_eq!(
        (standing.progress, standing.done, standing.goal),
        (Progress::Working, 1, 1)
    );
    game.until("the hub is joined", 400, |g| {
        (2..6).all(|a| g.level(a, a + 1) == 1)
    });
    game.run(60);
    assert_eq!(game.works(), []);
    assert_eq!(game.progress(Line::Connect), Progress::Met);
    // 이미 이어진 허브 사이에는 더 놓지 않고, 6 너머로도 가지 않는다.
    assert_eq!(game.level(6, 7), 0);
}

#[test]
fn pieces_are_joined_where_it_is_cheapest_and_the_cheapest_first() {
    // 조각 셋: {0}, {3, 4}, {9}. 0과 3은 세 변, 4와 9는 다섯 변이다.
    let mut world = strip(11, &[0, 3, 4, 9], &[3]);
    // 5와 6 사이에는 허브 없는 철도가 이미 있다. 거기는 다시 놓지 않는다.
    add_rail(&mut world, 5, 6, 1);
    let mut game = Match::new(world);
    let mut list = game.list(&[Line::Connect]);
    list.works = 3;
    game.give(&list);
    game.run(JUDGE_EVERY + 2);
    assert_eq!(
        laid(&game),
        [0, 1, 2],
        "three at once, the cheapest link first"
    );
    assert_eq!(game.staff.standing(Line::Connect).goal, 2);
    game.until("all in one piece", 900, |g| {
        (0..9).all(|a| g.level(a, a + 1) == 1)
    });
    game.run(JUDGE_EVERY + 2);
    assert_eq!(game.progress(Line::Connect), Progress::Met);
}

#[test]
fn a_link_the_player_cancelled_is_not_laid_again_nor_round_it() {
    // 두 줄이라 돌아갈 길이 있다.
    let mut world = grid(5, 2, 1, 0);
    world
        .factions
        .push(sim::testkit::faction("f2".into(), "B".into()));
    sim::testkit::add_island(&mut world, 1);
    for (index, province) in world.provinces.iter_mut().enumerate() {
        province.factory = if index == 0 { 10 } else { 0 };
        province.hub = if index == 0 || index == 4 { 3 } else { 0 };
        for edge in &mut province.edges {
            edge.rail = None;
        }
    }
    let mut game = Match::new(world);
    game.turn_on(&[Line::Connect]);
    game.run(3);
    let works: Vec<_> = game.works().iter().map(|w| w.id).collect();
    assert_eq!(works.len(), 4);
    game.step(vec![Basic::CancelWorks { works, by: None }]);
    game.run(60);
    assert_eq!(game.works(), []);
    assert_eq!(game.staff.given_up(Line::Connect), 1);
    assert_eq!(game.progress(Line::Connect), Progress::GivenUp);
    game.turn_on(&[]);
    game.turn_on(&[Line::Connect]);
    game.run(2);
    assert_eq!(game.works().len(), 4);
}

/// 갓 지은 허브와 갓 차지한 허브는 비어 있다. 값은 자재가 닿는 허브 가운데 넉넉한 쪽이 댄다.
#[test]
fn an_empty_hub_is_joined_with_the_stock_of_the_others() {
    for (rails, stock, works) in [
        (&[0, 1, 2, 3][..], false, 12), // 남은 변 하나는 빈 허브 곁이다
        (&[], false, 12),
        (&[], false, 2), // 나눠서 놓아도 끝까지 간다
        (&[], true, 12), // 재고 채우기의 아래에서도
    ] {
        let mut game = Match::new(strip(12, &[0, 5], rails));
        game.state.provinces[5].stock = 0;
        game.look();
        let mut list = game.list(&[Line::Connect]);
        list.works = works;
        if stock {
            list = ProductionList {
                lines: game.list(&[Line::Connect, Line::Stock]).lines,
                ..list
            };
            let connect = list.lines.remove(4);
            list.lines.insert(6, connect);
        }
        game.give(&list);
        game.until("the empty hub is joined", 900, |g| {
            (0..5).all(|a| g.level(a, a + 1) == 1)
        });
    }
}

/// 마지막 변의 한 끝에는 빈 허브의 것만 닿고, 다른 끝에는 넉넉한 허브의 것이 닿는다. 어느 끝으로 받아도 된다.
#[test]
fn a_railway_is_paid_for_at_its_richer_end() {
    let mut game = Match::new(strip(14, &[0, 6], &[]));
    game.state.provinces[6].stock = 0;
    game.look();
    game.turn_on(&[Line::Connect]);
    game.until("joined", 900, |g| (0..6).all(|a| g.level(a, a + 1) == 1));
}

/// 만드는 것도 없고 재고도 길의 값에 모자라면 앞토막도 놓지 않고, 그렇다고 말한다.
#[test]
fn a_link_nobody_can_finish_is_not_begun() {
    let mut world = strip(20, &[0, 10], &[]);
    world.provinces[0].factory = 0;
    let mut game = Match::new(world);
    for hub in [0, 10] {
        game.state.provinces[hub].stock = 1000 * PRODUCT; // 열 변의 값은 5,000이다
    }
    game.look();
    let mut list = game.list(&[Line::Connect]);
    list.works = 2;
    game.give(&list);
    game.run(60);
    let rail = |(_, order): &(_, Basic)| matches!(order, Basic::BuildRail { .. });
    assert!(!game.log.iter().any(rail));
    assert_eq!(game.progress(Line::Connect), Progress::Barren);
}

/// 싸우는 칸으로는 길을 내지 않는다. 싸움이 끝나면 놓는다.
#[test]
fn no_link_is_laid_through_a_battle() {
    let mut game = Match::new(strip(9, &[0, 8], &[]));
    let calm = game.state.divisions.clone();
    let mut fighting = calm.clone();
    for faction in [0, 1] {
        let mut d = calm[0].clone();
        d.id = sim::DivisionId(u32::try_from(400 + faction).unwrap());
        d.faction = FactionId::from_index(faction);
        d.location = p(4);
        d.entry = (faction == 1).then_some(sim::Entry {
            from: p(3),
            tick: 0,
        });
        fighting.push(d);
    }
    game.turn_on(&[Line::Connect]);
    for _ in 0..JUDGE_EVERY + 2 {
        game.state.divisions.clone_from(&fighting);
        game.run(1);
        assert!(game.state.embattled()[4]);
    }
    assert_eq!(game.works(), []);
    game.state.divisions.clone_from(&calm);
    game.look();
    game.until("joined after the battle", 900, |g| {
        (0..8).all(|a| g.level(a, a + 1) == 1)
    });
}

/// 남은 재고가 조금 있지만 모이지 않는 허브. 길의 값은 생산품이 모이는 쪽이 댄다: 그쪽이 지금은 비어 있어도,
/// 모일 동안 아래의 줄이 기다린다.
#[test]
fn a_hub_with_a_little_left_is_joined_before_the_lines_below_spend() {
    let mut world = strip(14, &[0, 2, 6], &[0, 1]);
    world.provinces[1].factory = 10;
    let mut game = Match::new(world);
    game.state.provinces[0].stock = 0;
    game.state.provinces[2].stock = 0;
    game.state.provinces[6].stock = 1900 * PRODUCT; // 네 변의 값 2,000에 조금 모자란다
    game.look();
    game.turn_on(&[Line::Connect, Line::Factories, Line::Raise]);
    game.run(2 * JUDGE_EVERY);
    assert_eq!(laid(&game), [2, 3, 4, 5]);
    game.until("joined", 1500, |g| (2..6).all(|a| g.level(a, a + 1) == 1));
}

/// 빈 허브끼리의 변에 자리를 다 쓰지 않는다. 생산품이 있는 쪽에서 하나씩 뻗어 간다.
#[test]
fn empty_hubs_far_away_do_not_take_the_place_of_those_that_can_be_joined() {
    let hubs = [0, 3, 7, 11, 14];
    let mut game = Match::new(strip(18, &hubs, &[]));
    for hub in &hubs[1..] {
        game.state.provinces[*hub].stock = 0;
    }
    game.look();
    game.turn_on(&[Line::Connect]);
    game.until("all joined", 3000, |g| {
        (0..14).all(|a| g.level(a, a + 1) == 1)
    });
}

/// 재고 채우기의 아래로 옮긴 허브 잇기.
fn connect_below_the_stock(game: &Match, also: &[Line]) -> ProductionList {
    let on: Vec<Line> = [&[Line::Stock, Line::Connect], also].concat();
    let mut list = game.list(&on);
    let connect = list.lines.remove(4);
    list.lines.insert(6, connect);
    assert_eq!(list.lines[5].0, Line::Stock);
    assert_eq!(list.lines[6].0, Line::Connect);
    list
}

/// 재고 채우기의 아래에서는 목표를 넘은 재고로만 잇는다. 허브들의 재고가 목표 아래로 내려가면 바로 멈춘다.
#[test]
fn joining_below_the_stock_spends_only_what_is_over_the_goal() {
    // 따지는 때와 겹치지 않도록 시작을 달리해 본다.
    for start in [100, 130, 160, 190, 220, 250] {
        let mut world = strip(12, &[0, 4], &[]);
        for hub in [0, 4] {
            world.provinces[hub].hub = 1; // 목표 위의 자리가 작아 길의 값에 못 미친다
        }
        world.provinces[0].factory = 1; // 쓰는 것보다 느리게 만든다
        let full = world.rules.economy.hub_storage[0];
        let mut game = Match::new(world);
        game.state.provinces[0].stock = full;
        game.state.provinces[4].stock = full / 2 + start * PRODUCT;
        game.look();
        let list = connect_below_the_stock(&game, &[]);
        game.give(&list);
        let low = spends_nothing_below(&mut game, 1800);
        assert!(low > 5, "it ran out on the way: {low}");
        assert!((0..4).all(|a| game.level(a, a + 1) == 1));
    }
}

/// 허브들의 재고가 목표(절반) 아래인 동안 벌인 일이 아무것도 받지 않는지 본다. 그런 틱의 수를 돌려준다.
fn spends_nothing_below(game: &mut Match, ticks: u64) -> u64 {
    let hubs = |g: &Match| {
        let ours = g.state.provinces.iter().filter(|p| p.hub > 0);
        ours.map(|p| p.stock).sum::<i64>()
    };
    let goal = game.storage() / 2;
    let mut before = hubs(game);
    let mut low = 0;
    for _ in 0..ticks {
        let now = hubs(game);
        game.step(Vec::new());
        let spent: i64 = game.works().iter().map(|w| w.received).sum();
        // 멈추라는 명령은 다음 틱에 닿는다.
        if before < goal && now < goal {
            assert_eq!(spent, 0, "{now} of {goal} at {}", game.state.tick);
            low += 1;
        }
        before = now;
    }
    low
}

/// 재고 채우기의 아래에 있는 시설은 허브들의 재고가 목표 아래로 내려가면 멈춘다. 그 칸에 이미 온 것이 있어도
/// 그렇다.
#[test]
fn factories_below_the_stock_do_not_drain_the_hubs() {
    let mut world = strip(8, &[0, 4], &[]);
    world.provinces[0].factory = 1; // 만드는 것보다 빨리 쓴다
    for hub in [0, 4] {
        world.provinces[hub].hub = 1;
    }
    let full = world.rules.economy.hub_storage[0];
    let mut game = Match::new(world);
    for hub in [0, 4] {
        game.state.provinces[hub].stock = full;
    }
    game.look();
    let mut list = game.list(&[Line::Stock]);
    let manual = list.lines.remove(2);
    list.lines.push(manual);
    game.give(&list);
    game.step(vec![Basic::Build {
        facility: Build::Factory,
        provinces: vec![p(0), p(1), p(4)],
        level: 5,
        by: None,
    }]);
    assert!(spends_nothing_below(&mut game, 900) > 5);
}

/// 취소한 길의 한쪽 허브를 잃어도, 그쪽의 다른 허브에서 돌아가는 길을 놓지 않는다.
#[test]
fn a_cancelled_link_is_remembered_when_one_of_its_hubs_is_lost() {
    let mut world = grid(8, 2, 1, 0);
    world
        .factions
        .push(sim::testkit::faction("f2".into(), "B".into()));
    sim::testkit::add_island(&mut world, 1);
    for (index, province) in world.provinces.iter_mut().enumerate() {
        province.factory = if index == 1 { 10 } else { 0 };
        province.hub = if [0, 1, 5].contains(&index) { 3 } else { 0 };
        for edge in &mut province.edges {
            edge.rail = None;
        }
    }
    add_rail(&mut world, 0, 1, 1);
    let mut game = Match::new(world);
    game.turn_on(&[Line::Connect]);
    game.run(3);
    let works: Vec<_> = game.works().iter().map(|w| w.id).collect();
    assert_eq!(works.len(), 4);
    game.step(vec![Basic::CancelWorks { works, by: None }]);
    game.run(2);
    assert_eq!(game.staff.given_up(Line::Connect), 1);
    game.state.provinces[0].controller = Some(FactionId::from_index(1));
    game.look();
    game.run(60);
    let rails = game.state.rails.iter().filter(|r| r.level > 0).count();
    assert_eq!((game.works(), rails), (&[][..], 1));
}

/// 취소한 길을 이은 것으로 치되, 가운데가 빈 철도를 놓지는 않는다.
#[test]
fn a_cancelled_edge_is_not_taken_for_a_railway() {
    // 길을 둘로 나눠 놓는 사이에 모두 취소한다. 남은 토막을 이어 놓지 않는다.
    let mut game = Match::new(strip(20, &[0, 8, 16], &[]));
    for hub in [0, 8, 16] {
        game.state.provinces[hub].stock = 9000 * PRODUCT;
    }
    game.look();
    game.turn_on(&[Line::Connect]);
    game.run(3);
    let works: Vec<_> = game.works().iter().map(|w| w.id).collect();
    assert_eq!(works.len(), 12);
    game.step(vec![Basic::CancelWorks { works, by: None }]);
    game.run(60);
    assert_eq!(game.works(), []);
    assert!(game.state.rails.iter().all(|r| r.level == 0), "laid again");

    // 플레이어가 제 변을 시켰다가 취소하면, 그 변만 피해 간다.
    let mut world = grid(6, 2, 1, 0);
    world
        .factions
        .push(sim::testkit::faction("f2".into(), "B".into()));
    sim::testkit::add_island(&mut world, 1);
    for (index, province) in world.provinces.iter_mut().enumerate() {
        province.factory = if index == 0 { 10 } else { 0 };
        province.hub = if index == 0 || index == 5 { 3 } else { 0 };
        for edge in &mut province.edges {
            edge.rail = None;
        }
    }
    let mut game = Match::new(world);
    let mut list = game.list(&[Line::Connect]);
    list.works = 1;
    game.give(&list);
    game.step(vec![Basic::BuildRail {
        route: vec![p(2), p(3)],
        level: 1,
        by: None,
    }]);
    let mine = game.works().iter().find(|w| w.job.sites().0 == p(2));
    let mine = mine.unwrap().id;
    game.step(vec![Basic::CancelWorks {
        works: vec![mine],
        by: None,
    }]);
    list.works = 12;
    game.give(&list);
    game.until("joined another way", 900, |g| {
        g.staff.standing(Line::Connect).progress == Progress::Met
    });
    assert_eq!(game.level(2, 3), 0);
    let rails = game.state.rails.iter().filter(|r| r.level > 0).count();
    assert_eq!(rails, 7, "round the cancelled edge and no more");
}

/// 직접 시킨 새 철도의 목표를 올렸다가 취소해도, 레벨 1로 다시 시키지 않는다.
#[test]
fn a_new_railway_the_player_cancelled_stays_cancelled_whatever_its_goal() {
    let mut game = Match::new(strip(8, &[0, 4], &[]));
    let route: Vec<_> = (0..5).map(p).collect();
    for level in [1, 2] {
        let route = route.clone();
        game.step(vec![Basic::BuildRail {
            route,
            level,
            by: None,
        }]);
    }
    game.turn_on(&[Line::Connect]);
    game.run(2);
    let works: Vec<_> = game.works().iter().map(|w| w.id).collect();
    assert_eq!(works.len(), 4);
    assert!(game.auto(Line::Connect).is_empty());
    game.step(vec![Basic::CancelWorks { works, by: None }]);
    game.run(60);
    assert_eq!(game.works(), []);
    assert!((0..4).all(|a| game.level(a, a + 1) == 0), "laid again");
}

/// 두 길이 한 변을 함께 지나도 한 번만 시킨다.
#[test]
fn an_edge_two_links_share_is_ordered_once() {
    // 십자: 가로줄의 양 끝과 세로줄의 아래 끝에 허브가 있다.
    let mut world = grid(5, 5, 1, 0);
    world
        .factions
        .push(sim::testkit::faction("f2".into(), "B".into()));
    sim::testkit::add_island(&mut world, 1);
    let cross = |i: usize| i / 5 == 2 || i % 5 == 2;
    for (index, province) in world.provinces.iter_mut().enumerate().take(25) {
        province.factory = if index == 10 { 10 } else { 0 };
        province.hub = if [10, 14, 22, 2].contains(&index) {
            3
        } else {
            0
        };
        for edge in &mut province.edges {
            edge.rail = None;
        }
        if !cross(index) {
            world.initial_control[index] = None;
        }
    }
    let mut game = Match::new(world);
    game.turn_on(&[Line::Connect]);
    game.run(200);
    let mut seen = std::collections::BTreeSet::new();
    for (_, order) in &game.log {
        if let Basic::BuildRail { route, .. } = order {
            assert!(seen.insert(route.clone()), "{route:?} twice");
        }
    }
    assert_eq!(game.progress(Line::Connect), Progress::Met);
}

#[test]
fn a_battle_on_a_railway_is_no_reason_to_lay_another_and_a_hub_in_battle_waits() {
    // 둘째 줄이 있어, 2를 돌아서 0과 4를 이을 길이 있다.
    let mut world = strip(9, &[0, 4, 8], &[0, 1, 2, 3]);
    let enemy = world.provinces.len() - 1;
    let second = world.provinces.len();
    for x in 0..9 {
        let mut below = sim::testkit::province(format!("y{x}"));
        below.edges.push(sim::testkit::edge(x));
        world.provinces[x]
            .edges
            .push(sim::testkit::edge(second + x));
        if x > 0 {
            below.edges.push(sim::testkit::edge(second + x - 1));
        }
        if x < 8 {
            below.edges.push(sim::testkit::edge(second + x + 1));
        }
        world.provinces.push(below);
        world.initial_control.push(Some(us()));
    }
    assert_eq!(world.initial_control[enemy], Some(FactionId::from_index(1)));
    let mut game = Match::new(world);
    let calm = game.state.divisions.clone();
    // 2에서는 철도 위에서, 8에서는 떨어진 허브에서 싸운다. 틱마다 다시 세워 싸움이 끝나지 않게 한다.
    let mut fighting = calm.clone();
    for at in [2, 8] {
        for faction in [0, 1] {
            let mut d = calm[0].clone();
            d.id = sim::DivisionId(u32::try_from(100 * at + faction).unwrap());
            d.faction = FactionId::from_index(faction);
            d.location = p(at);
            d.entry = (faction == 1).then_some(sim::Entry {
                from: p(at - 1),
                tick: 0,
            });
            fighting.push(d);
        }
    }
    game.turn_on(&[Line::Connect]);
    for _ in 0..JUDGE_EVERY + 2 {
        game.state.divisions.clone_from(&fighting);
        game.run(1);
        assert!(game.state.embattled()[2] && game.state.embattled()[8]);
    }
    assert_eq!(game.works(), []);
    game.state.divisions.clone_from(&calm);
    game.look();
    game.run(JUDGE_EVERY + 2);
    assert_eq!(laid(&game), [4, 5, 6, 7]);
}

#[test]
fn what_no_railway_can_join_is_left_alone() {
    let mut world = strip(16, &[0], &[]);
    let island = world.provinces.len();
    sim::testkit::add_island(&mut world, 0);
    world.provinces[island].hub = 3; // 바다 건너의 허브
    let mut game = Match::new(world);
    game.turn_on(&[Line::Connect]);
    game.run(30);
    assert_eq!(game.works(), []);
    assert_eq!(game.progress(Line::Connect), Progress::Met);
    assert_eq!(game.staff.standing(Line::Connect).apart, 1, "and says so");
}

// ---- 장면 5: 재고 채우기 ----

#[test]
fn the_lines_below_the_stock_spend_nothing_until_it_is_full_enough() {
    let (mut world, _) = rich(1);
    world.initial_stock = 300;
    let mut game = Match::new(world);
    game.turn_on(&[Line::Stock, Line::Factories]);
    let goal = game.storage() / 2;
    let mut filled = 0;
    for _ in 0..1500 {
        let before = game.stock();
        game.step(Vec::new());
        let spent: i64 = game.works().iter().map(|w| w.received).sum();
        if before < goal {
            assert_eq!(spent, 0, "{before} of {goal}");
            if game.state.tick % JUDGE_EVERY == 1 {
                let stock = game.staff.standing(Line::Stock);
                assert_eq!((stock.progress, stock.goal), (Progress::Working, goal));
            }
        } else if spent > 0 {
            filled += 1;
        }
    }
    assert!(filled > 100, "the factories got their turn: {filled}");
    assert_eq!(game.progress(Line::Stock), Progress::Met);
}

#[test]
fn works_below_are_paused_while_the_stock_fills_and_go_on_afterwards() {
    let (mut world, _) = rich(1);
    world.initial_stock = 400;
    let mut game = Match::new(world);
    // 직접 시킨 일도, 그 줄이 재고보다 아래에 있으면 기다린다.
    let mut list = game.list(&[Line::Stock]);
    let manual = list.lines.remove(2);
    list.lines.push(manual);
    game.step(vec![Basic::Build {
        facility: Build::Factory,
        provinces: vec![p(10)],
        level: 1,
        by: None,
    }]);
    game.give(&list);
    game.run(3);
    assert!(game.works()[0].paused());
    let held: Vec<_> = game.staff.held_works().collect();
    assert_eq!(held, [game.works()[0].id]);
    game.until("the factory is built", 1500, |g| {
        g.state.provinces[10].factory == 1
    });
    assert!(game.stock() >= game.storage() / 2 - 2000 * PRODUCT);
}

/// 재고를 채우는 줄의 아래에 직접 시킨 공장 하나가 있고, 참모가 방금 그것을 멈추라고 냈다.
fn one_below_the_stock() -> (Match, WorkId) {
    let (mut world, _) = rich(1);
    world.initial_stock = 100;
    let mut game = Match::new(world);
    let mut list = game.list(&[Line::Stock]);
    let manual = list.lines.remove(2);
    list.lines.push(manual);
    game.give(&list);
    game.step(vec![Basic::Build {
        facility: Build::Factory,
        provinces: vec![p(10)],
        level: 1,
        by: None,
    }]);
    let id = game.works()[0].id;
    game.until("it is about to be paused", 10, |g| {
        let mut given = g.staff.clone().commands().into_iter();
        given.any(|o| matches!(o, Basic::PauseWorks { paused: true, .. }))
    });
    (game, id)
}

/// 모든 칸의 재고가 찼다.
fn fill(game: &mut Match) {
    let economy = game.world().rules.economy.clone();
    for province in game.state.provinces.iter_mut() {
        if province.controller == Some(us()) {
            province.stock = economy.hub_storage[usize::from(province.hub).max(1) - 1];
        }
    }
}

/// 플레이어가 멈추거나 다시 하게 한 일에는 목록이 헛된 명령을 내지 않는다. 서버가 건너뛰더라도 내지 않고, 화면에도 목록이 멈춘
/// 것으로 보이지 않는다.
#[test]
fn the_list_says_nothing_to_a_work_the_player_has_paused_or_let_go_on() {
    for paused in [true, false] {
        let (mut game, id) = one_below_the_stock();
        game.run(1);
        assert_eq!(game.staff.held_works().collect::<Vec<_>>(), [id]);
        game.step(vec![Basic::PauseWorks {
            works: vec![id],
            paused,
            by: None,
        }]);
        let said = game.log.len();
        for full in [false, true] {
            if full {
                fill(&mut game);
            }
            for _ in 0..2 * JUDGE_EVERY {
                game.run(1);
                assert_eq!(game.staff.held_works().count(), 0, "{paused} {full}");
            }
        }
        assert_eq!(game.log[said..], [], "{paused}");
    }
}

#[test]
fn what_the_player_lets_go_on_is_not_paused_again() {
    let (mut world, _) = rich(1);
    world.initial_stock = 100;
    let mut game = Match::new(world);
    let mut list = game.list(&[Line::Stock]);
    let manual = list.lines.remove(2);
    list.lines.push(manual);
    game.give(&list);
    game.step(vec![Basic::Build {
        facility: Build::Factory,
        provinces: vec![p(10)],
        level: 1,
        by: None,
    }]);
    game.run(JUDGE_EVERY + 2);
    let id = game.works()[0].id;
    assert!(game.works()[0].paused());
    game.step(vec![Basic::PauseWorks {
        works: vec![id],
        paused: false,
        by: None,
    }]);
    game.run(20);
    assert!(!game.works()[0].paused() && game.works()[0].received > 0);
}

#[test]
fn the_stock_of_a_land_across_the_sea_is_counted_apart() {
    // 섬의 재고로는 본토에 아무것도 짓지 못한다. 본토의 재고가 비었으면, 섬이 가득해도 벌이지 않는다.
    let (mut world, _) = rich(1);
    for row in 0..4 {
        world.provinces[row * 8].factory = 0;
    }
    world.provinces[2].factory = 1;
    let island = world.provinces.len();
    sim::testkit::add_island(&mut world, 0);
    world.provinces[island].hub = 5;
    world.provinces[island].factory = 10;
    let mut game = Match::new(world);
    for (index, province) in game.state.provinces.iter_mut().enumerate() {
        province.stock = if index == island { 10_000 * PRODUCT } else { 0 };
    }
    game.turn_on(&[Line::Factories]);
    game.run(JUDGE_EVERY * 4);
    let sites: Vec<_> = game
        .auto(Line::Factories)
        .iter()
        .map(|w| w.job.sites().0)
        .collect();
    assert_eq!(sites.len(), 1, "one to take what comes in: {sites:?}");
    assert_ne!(sites[0], p(island));
}

/// 작은 지도에서는 가득 차도 목표를 넘은 재고가 사단 하나의 값에 못 미친다. 그래도 아래의 줄에 차례가
/// 온다.
#[test]
fn a_full_hub_is_enough_for_the_lines_below_however_small_it_is() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    for (name, stock) in [("lifeline", 500), ("sample", 500), ("lifeline", 900)] {
        let mut game = Match::new(data::load(&dir, name).unwrap());
        let mut list = game.list(&[Line::Stock, Line::Raise]);
        list.stock = stock;
        game.give(&list);
        let goal = game.storage() * stock / 1000;
        let before = game.state.divisions.len();
        let mut most = 0;
        for _ in 0..2500 {
            let held = game.stock();
            game.step(Vec::new());
            let spent: i64 = game.works().iter().map(|w| w.received).sum();
            assert!(held >= goal || spent == 0, "{name}: {held} of {goal}");
            most = most.max(game.state.divisions.len());
        }
        assert!(most > before, "{name} {stock}: {:?}", game.works());
    }
}

/// 허브마다 똑같이 나눠, 허브의 재고를 모두 이만큼으로 한다.
fn stock_up(game: &mut Match, whole: i64) {
    let ours = |p: &&mut sim::ProvinceState| p.controller == Some(us()) && p.hub > 0;
    let hubs = game.state.provinces.iter_mut().filter(ours);
    let hubs: Vec<_> = hubs.collect();
    let each = whole / i64::try_from(hubs.len()).unwrap();
    for hub in hubs {
        hub.stock = each;
    }
}

/// 재고를 `over`만큼 목표 위에 붙들어 둔 채 두 번 따질 때까지 둔다. 음수면 목표 아래다.
fn hold_stock(game: &mut Match, over: i64) {
    let goal = game.storage() * game.staff.production().stock / 1000;
    for _ in 0..2 * JUDGE_EVERY {
        stock_up(game, goal + over);
        game.look();
        game.step(Vec::new());
    }
}

/// 사단 창설의 줄이 재고 채우기의 아래에서 사단 여럿을 시작했고, 재고가 목표 아래로 내려가 모두 멈춘 판과 그 일들.
fn raising_held_for_stock(world: World, stock: i64) -> (Match, Vec<WorkId>) {
    let mut game = Match::new(world);
    let mut list = game.list(&[Line::Stock, Line::Raise]);
    list.stock = stock;
    game.give(&list);
    game.run(JUDGE_EVERY + 2);
    let begun: Vec<_> = game.works().iter().map(|w| w.id).collect();
    hold_stock(&mut game, -100 * PRODUCT);
    assert!(!begun.is_empty() && game.works().iter().all(Work::paused));
    (game, begun)
}

fn going(game: &Match) -> Vec<WorkId> {
    let going = game.works().iter().filter(|w| !w.paused());
    going.map(|w| w.id).collect()
}

/// 재고가 다시 차면 멈춰 둔 창설을 먼저 시킨 것부터 잇는다. 새것이 앞지르지 않는다(이슈 #135).
#[test]
fn a_held_division_goes_on_before_another_is_begun() {
    let (world, _) = rich(1);
    let (mut game, begun) = raising_held_for_stock(world, 500);
    let ids = |game: &Match| -> Vec<_> { game.works().iter().map(|w| w.id).collect() };
    assert!(begun.len() >= 2 && ids(&game) == begun, "{begun:?}");
    // 만드는 동안 들어올 것까지 세면 새것 하나의 값을 다 댄다. 그래도 반나절 치가 쌓일 때까지는 잇지도 시작하지도 않는다.
    hold_stock(&mut game, 1000 * PRODUCT);
    assert_eq!((going(&game), ids(&game)), (vec![], begun.clone()));
    // 하나가 반나절 받을 만큼. 남은 값을 다 대기에는 한참 모자란다.
    hold_stock(&mut game, 1300 * PRODUCT);
    assert_eq!((going(&game), ids(&game)), (vec![begun[0]], begun.clone()));
    // 그대로 두면 모두 이어서 만들고, 멈춘 것이 있는 동안에는 새로 시작하지 않는다.
    for _ in 0..1500 {
        game.step(Vec::new());
        let held = game.works().iter().any(Work::paused);
        let new = game.works().iter().any(|w| !begun.contains(&w.id));
        assert!(!(held && new), "{:?}", game.works());
        if new {
            return;
        }
    }
    panic!("nothing new was begun");
}

/// 들어오는 것이 만드는 데 드는 것에 못 미쳐 재고가 목표의 언저리를 오르내려도, 시작하거나 이은 사단은 반나절은 만든다.
/// 목표를 넘자마자 하면 몇 틱마다 멈추고 잇는다.
#[test]
fn a_division_that_goes_on_is_not_held_again_within_half_a_day() {
    let (world, _) = rich(1);
    let (mut game, _) = raising_held_for_stock(world, 500);
    let mut since: BTreeMap<WorkId, u64> = BTreeMap::new();
    let mut held_again = 0;
    for _ in 0..2000 {
        // 틱당 120을 만들고, 그 가운데 70은 다른 데서 쓴다. 사단 하나는 100을 받는다.
        let ours = |p: &&mut sim::ProvinceState| p.controller == Some(us()) && p.hub > 0;
        let fullest = game.state.provinces.iter_mut().filter(ours);
        fullest.max_by_key(|p| p.stock).unwrap().stock -= 70 * PRODUCT;
        game.look();
        game.step(Vec::new());
        let tick = game.state.tick;
        for id in going(&game) {
            since.entry(id).or_insert(tick);
        }
        for work in game.works().iter().filter(|w| w.paused()) {
            if let Some(since) = since.remove(&work.id) {
                held_again += 1;
                assert!(tick - since >= 12, "{since} to {tick}: {work:?}");
            }
        }
    }
    assert!(held_again >= 5, "{held_again}");
    assert!(game.state.divisions.len() >= 5, "and divisions come out");
}

/// 목표 위의 자리가 반나절 치에 못 미치는 작은 땅에서도, 그 절반이 차면 하나를 잇는다.
#[test]
fn a_held_division_goes_on_where_there_is_little_room_over_the_goal() {
    let (mut world, _) = rich(1);
    for province in &mut world.provinces {
        province.hub = province.hub.min(1);
    }
    world.initial_stock = 1000;
    // 허브 넷에 12,000, 목표 10,800, 그 위의 자리 1,200.
    let (mut game, begun) = raising_held_for_stock(world, 900);
    hold_stock(&mut game, 500 * PRODUCT);
    assert_eq!(going(&game), []);
    hold_stock(&mut game, 700 * PRODUCT);
    assert_eq!(going(&game), begun[..1]);
}

/// 재고가 찬 뒤로, 멈춰 둔 창설이 있는 동안 새로 시작하지 않는지 본다. 처음의 것이 모두 다 만들어져야 한다.
fn nothing_goes_past(game: &mut Match, begun: &[WorkId]) {
    let mut last = begun.iter().max().copied();
    for _ in 0..1500 {
        let held = game.works().iter().any(Work::paused);
        game.step(Vec::new());
        let now = game.works().iter().map(|w| w.id).max();
        assert!(!(held && now > last), "{:?}", game.works());
        last = last.max(now);
    }
    let left = game.works().iter().filter(|w| begun.contains(&w.id));
    assert_eq!(left.count(), 0, "{:?}", game.works());
}

/// 전선 채우기가 재고 채우기의 아래에 있고(컴퓨터 상대의 차례가 그렇다), 그 줄과 사단 창설이 시작한 것이 모두 재고를 기다리느라
/// 멈춘 판과 그 일들. 사단 창설은 `raise`를 만든다.
fn front_held_for_stock((world, army): (World, ArmyId), raise: UnitTypeId) -> (Match, Vec<WorkId>) {
    let mut game = Match::new(world);
    let mut list = game.list(&[Line::Stock, Line::Front, Line::Raise]);
    let front = list.lines.iter().position(|l| l.0 == Line::Front).unwrap();
    let front = list.lines.remove(front);
    list.lines.insert(list.lines.len() - 1, front);
    list.raise = raise;
    game.give(&list);
    game.hold_front(army, 7);
    game.run(JUDGE_EVERY + 2);
    let begun: Vec<_> = game.works().iter().map(|w| w.id).collect();
    assert_eq!(game.auto(Line::Front).len(), 1);
    hold_stock(&mut game, -100 * PRODUCT);
    assert!(game.works().iter().all(Work::paused));
    (game, begun)
}

/// 전선 채우기의 줄에서 멈춘 사단도 이어지고, 사단 창설의 새것이 앞지르지 않는다.
#[test]
fn a_held_division_of_the_front_line_goes_on_as_well() {
    let (mut game, begun) = front_held_for_stock(rich(3), UnitTypeId(0));
    assert!(begun.len() >= 2, "{begun:?}");
    nothing_goes_past(&mut game, &begun);
}

/// [`rich`]에서 생산을 반으로 줄이고, 값이 훨씬 싸고 잘 지키지 못하는 종류(1번)를 더한 것. 들어올 것을 세면 싼 것은 재고가 조금만
/// 넘어도 시작할 수 있고, 반쯤 만든 보병은 훨씬 더 쌓여야 이을 수 있다.
fn with_a_cheap_type(troops: usize) -> (World, ArmyId) {
    let (mut world, army) = rich(troops);
    for province in &mut world.provinces {
        province.factory /= 2;
    }
    let mut cheap = world.unit_types[0].clone();
    cheap.key = "cheap".into();
    cheap.raise_cost = 2000 * PRODUCT;
    cheap.defense /= 2;
    world.unit_types.push(cheap);
    (world, army)
}

/// 만들 종류를 훨씬 싼 것으로 바꿔도, 그 줄에서 멈춘 것을 새것이 앞지르지 않는다.
#[test]
fn a_cheaper_division_does_not_go_past_a_held_one() {
    let (mut game, begun) = raising_held_for_stock(with_a_cheap_type(1).0, 500);
    let mut list = game.staff.production().clone();
    list.raise = UnitTypeId(1);
    game.give(&list);
    nothing_goes_past(&mut game, &begun);
}

/// 위의 줄에서 멈춘 것도 마찬가지다.
#[test]
fn a_cheaper_division_does_not_go_past_a_held_one_of_the_front_line() {
    let (mut game, begun) = front_held_for_stock(with_a_cheap_type(3), UnitTypeId(1));
    nothing_goes_past(&mut game, &begun);
}

/// 줄이 좁은 철도에 막혀 있으면, 그 줄에 아직 잇지 못한 사단이 있어도 그 철도를 넓히는 아래의 줄은 기다리지 않는다.
#[test]
fn a_held_division_does_not_keep_a_jammed_railway_from_being_widened() {
    let mut world = narrow(8);
    let stores = [2000, 4000, 6000, 8000, 20_000];
    world.rules.economy.hub_storage = stores.map(|n| n * PRODUCT).to_vec();
    world.rules.economy.factory_output = vec![40 * PRODUCT; 10];
    (world.provinces[0].hub, world.provinces[8].hub) = (5, 2);
    let army = add_army(&mut world, 0, "A");
    add_division(&mut world, 0, 8, Some(army));
    let mut game = Match::new(world);
    // 만드는 곳의 허브와 전선의 허브에 쌓인 것.
    let set = |game: &mut Match, home: i64, front: i64| {
        game.state.provinces[0].stock = home * PRODUCT;
        game.state.provinces[8].stock = front * PRODUCT;
        game.look();
    };
    let mut list = game.list(&[Line::Raise]);
    // 재고 채우기, 사단 창설, 막힌 철도의 차례로 한다.
    let last = [Line::Stock, Line::Raise, Line::Rails];
    list.lines.retain(|l| !last.contains(&l.0));
    list.lines.extend(last.map(|l| (l, l != Line::Stock)));
    (list.per_corps, list.stock) = (Some(3), 800);
    game.give(&list);
    for _ in 0..12 {
        set(&mut game, 20_000, 4000);
        game.step(Vec::new());
    }
    let stock = list.lines.len() - 3;
    list.lines[stock].1 = true;
    game.give(&list);
    for _ in 0..12 {
        set(&mut game, 14_000, 4000);
        game.step(Vec::new());
    }
    assert_eq!(game.works().len(), 2);
    assert!(game.works().iter().all(Work::paused));
    // 목표를 조금 넘는다: 하나는 이어지지만 철도에 막히고, 하나는 값을 대지 못해 기다린다.
    set(&mut game, 19_700, 1000);
    game.until("the railway is widened", 100, |g| g.level(0, 1) >= 2);
    assert!(game.works().iter().any(Work::paused));
}

/// 그 줄이 철도에 막혀 있어도, 다른 줄의 새 사단은 멈춘 것을 앞지르지 않는다. 그 아래에 있는 철도의 줄은
/// 기다리지 않고 막힌 철도를 넓힌다.
#[test]
fn a_new_division_does_not_go_past_a_held_one_of_a_jammed_line() {
    let mut world = narrow(8);
    let stores = [2000, 4000, 6000, 8000, 60_000];
    world.rules.economy.hub_storage = stores.map(|n| n * PRODUCT).to_vec();
    world.rules.economy.factory_output = vec![40 * PRODUCT; 10];
    world.rules.economy.rail_capacity[0] = 50 * PRODUCT;
    world.rules.economy.road_capacity = PRODUCT;
    (world.provinces[0].hub, world.provinces[8].hub) = (5, 1);
    let army = add_army(&mut world, 0, "A");
    add_division(&mut world, 0, 0, Some(army));
    let mut game = Match::new(world);
    // 생산하는 곳의 허브에 이만큼 붙들어 두고 돌린다.
    let hold = |game: &mut Match, ticks: u64, home: i64, front: Option<i64>| {
        for _ in 0..ticks {
            game.state.provinces[0].stock = home * PRODUCT;
            if let Some(front) = front {
                game.state.provinces[8].stock = front * PRODUCT;
            }
            game.look();
            game.step(Vec::new());
        }
    };
    let mut list = game.list(&[]);
    let last = [Line::Stock, Line::Manual, Line::Raise, Line::Rails];
    list.lines.retain(|l| !last.contains(&l.0));
    list.lines.extend(last.map(|l| (l, true)));
    (list.per_corps, list.stock) = (Some(1), 500);
    game.give(&list);
    // 하나는 좁은 길의 끝에서, 하나는 생산하는 곳에서 만든다. 목표는 31,000이다.
    let raise = |at| Basic::Raise {
        at: p(at),
        unit_type: UnitTypeId(0),
        army: None,
        count: 1,
        by: None,
    };
    game.step(vec![raise(8), raise(0)]);
    hold(&mut game, 12, 60_000, Some(2000));
    hold(&mut game, 12, 20_000, Some(1000));
    assert!(game.works().iter().all(Work::paused));
    hold(&mut game, 6, 33_000, Some(100));
    hold(&mut game, 54, 33_000, None);
    list.per_corps = Some(3);
    game.give(&list);
    let [far, near] = [game.works()[0].id, game.works()[1].id];
    let (mut jammed, mut widened) = (false, false);
    for over in (2000..=28_000).step_by(1000) {
        hold(&mut game, 12, 31_000 + over, None);
        let paused = |id| game.works().iter().any(|w| w.id == id && w.paused());
        let newer = |w: &&Work| w.id > near && matches!(w.job, Job::Raise { .. });
        let newer = game.works().iter().any(|w| newer(&w));
        widened |= paused(near) && !game.auto(Line::Rails).is_empty();
        jammed |= !paused(far) && paused(near);
        assert!(!(paused(near) && newer), "{:?}", game.works());
        if newer {
            assert!(jammed, "the far one went on while the near one could not");
            assert!(widened, "the railway did not wait");
            return;
        }
    }
    panic!("nothing new was begun: {:?}", game.works());
}

/// 들어오는 것이 없는 땅에서는 멈춘 사단을 이을 만큼 쌓일 일이 없으므로, 있는 재고로 만들 수 있는 싼 사단을 막지 않는다.
#[test]
fn a_held_division_does_not_keep_a_new_one_from_a_land_that_makes_nothing() {
    let (mut game, begun) = raising_held_for_stock(with_a_cheap_type(1).0, 500);
    let mut list = game.staff.production().clone();
    list.raise = UnitTypeId(1);
    game.give(&list);
    for province in &mut game.state.provinces {
        if province.controller == Some(us()) {
            province.factory = 0;
        }
    }
    // 싼 것의 값(2,000)은 대지만, 멈춘 것의 남은 값(12,000쯤)에는 못 미친다.
    hold_stock(&mut game, 5000 * PRODUCT);
    let held = |id: &WorkId| game.works().iter().any(|w| w.id == *id && w.paused());
    assert!(begun.iter().all(held), "{:?}", game.works());
    assert!(!going(&game).is_empty(), "a cheap one is begun");
}

/// 재고 채우기, 사단 창설, 생산 시설의 차례로 하는 판. 사단은 군단마다의 수를 채워 더 시작하지 않고, 시작한 것은 모두 재고를
/// 기다리느라 멈춰 있다. 재고는 목표보다 5,000 많다: 공장은 지을 수 있지만, 들어오는 것이 적어 사단은 아직 잇지 못한다.
/// 공장은 `level`짜리 하나만 남긴다.
fn factories_below_held_divisions(level: u8) -> Match {
    let (world, _) = rich(1);
    let (mut game, begun) = raising_held_for_stock(world, 500);
    let mut list = game.staff.production().clone();
    list.per_corps = Some(u32::try_from(begun.len()).unwrap() + 1);
    list.lines.retain(|l| l.0 != Line::Factories);
    list.lines.push((Line::Factories, true));
    game.give(&list);
    for province in &mut game.state.provinces {
        if province.controller == Some(us()) {
            province.factory = 0;
        }
    }
    game.state.provinces[0].factory = level;
    hold_stock(&mut game, 5000 * PRODUCT);
    game
}

/// 들어오는 것이 있으면, 아래의 줄은 멈춘 사단이 이어질 만큼 쌓일 때까지 기다린다.
#[test]
fn lines_below_a_held_division_let_the_stock_pile_up_for_it() {
    let game = factories_below_held_divisions(1);
    assert_eq!(going(&game), []);
    assert_eq!(game.progress(Line::Factories), Progress::Waiting);
}

/// 들어오는 것이 없는 땅에서는 재고가 더 쌓이지 않으므로, 잇지 못하는 사단이 아래의 줄을 붙잡아 두지 않는다. 공장을 지어야 다시
/// 만들 수 있다.
#[test]
fn a_held_division_does_not_keep_factories_from_a_land_that_makes_nothing() {
    let game = factories_below_held_divisions(0);
    assert_eq!(going(&game).len(), game.auto(Line::Factories).len());
    assert!(!game.auto(Line::Factories).is_empty());
}

/// 많이 만드는 땅: 틱당 240이라, 만드는 동안 들어올 것이 사단 둘의 값을 댄다.
fn busy_land() -> World {
    let (mut world, _) = rich(1);
    for row in 0..4 {
        world.provinces[row * 8 + 2].factory = 10;
    }
    world
}

/// 목표 위에 하나의 반나절 치만 쌓였으면, 많이 만드는 땅에서도 하나씩만 시작하고 하나씩만 잇는다. 냈지만 아직 서버에 닿지 않은
/// 것도 센다.
#[test]
fn divisions_are_begun_and_go_on_one_by_one_as_the_stock_piles_up() {
    let raises = |orders: &[Basic]| {
        let raises = |o: &&Basic| matches!(o, Basic::Raise { .. });
        orders.iter().filter(raises).count()
    };
    let resumes = |orders: &[Basic]| -> usize {
        let resumed = orders.iter().map(|o| match o {
            Basic::PauseWorks {
                works,
                paused: false,
                ..
            } => works.len(),
            _ => 0,
        });
        resumed.sum()
    };
    // 두 번 따지는 동안 참모가 내는 것이 서버에 닿지 않는다. 재고는 목표보다 1,300 많다.
    let unheard = |game: &mut Match| -> Vec<Basic> {
        let goal = game.storage() / 2;
        let mut given = Vec::new();
        for _ in 0..2 * JUDGE_EVERY {
            stock_up(game, goal + 1300 * PRODUCT);
            game.look();
            given.extend(game.staff.commands());
            game.engine.step(&mut game.state, &[]);
        }
        given
    };
    let mut game = Match::new(busy_land());
    game.turn_on(&[Line::Stock, Line::Raise]);
    hold_stock(&mut game, 1300 * PRODUCT);
    assert_eq!(game.works().len(), 1);

    let mut game = Match::new(busy_land());
    game.turn_on(&[Line::Stock, Line::Raise]);
    assert_eq!(raises(&unheard(&mut game)), 1);

    let (mut game, begun) = raising_held_for_stock(busy_land(), 500);
    assert!(begun.len() >= 2, "{begun:?}");
    assert_eq!(resumes(&unheard(&mut game)), 1);
}

// ---- 장면 6: 생산 시설 ----

#[test]
fn factories_go_where_they_gain_most_and_not_beside_the_front() {
    let (world, _) = rich(1);
    let mut game = Match::new(world);
    game.turn_on(&[Line::Factories]);
    game.run(JUDGE_EVERY + 2);
    let sites: Vec<_> = game
        .auto(Line::Factories)
        .iter()
        .map(|w| match w.job {
            Job::Factory { at, level } => (at.index(), level),
            _ => panic!("{w:?}"),
        })
        .collect();
    // 허브의 칸(1열)과 그 옆의 빈 칸(2열)이다. 전선(3열)에는 짓지 않고, 이미 10인 0열은 더 오르지
    // 않는다. 값과 집결이 같으면 전선에서 먼 1열이 먼저다.
    let columns: Vec<_> = sites.iter().map(|&(at, level)| (at % 8, level)).collect();
    assert_eq!(columns[..4], [(1, 1); 4]);
    assert!(columns.iter().all(|&(column, _)| column != 3), "{sites:?}");
    game.until("every place is built as high as it goes", 6000, |g| {
        g.progress(Line::Factories) == Progress::Met
    });
    for row in 0..4 {
        for (column, level) in [(1, 10), (2, 10), (3, 0)] {
            assert_eq!(game.state.provinces[row * 8 + column].factory, level);
        }
    }
}

// ---- 장면 7: 사단 창설 ----

#[test]
fn raising_without_end_leaves_nothing_for_the_lines_below() {
    let (mut world, a) = rich(3);
    let b = add_army(&mut world, 0, "B");
    let mut game = Match::new(world);
    let mut list = game.list(&[Line::Raise, Line::Factories]);
    let raise = list.lines.remove(8);
    list.lines.insert(7, raise); // 생산 시설보다 위로
    game.give(&list);
    game.run(60);
    assert!(game.auto(Line::Factories).is_empty());
    assert!(game.staff.standing(Line::Factories).unreached);
    assert!(!game.staff.standing(Line::Raise).unreached);
    // 사단이 가장 적은 군단부터 넣는다.
    let first: Vec<_> = game
        .auto(Line::Raise)
        .iter()
        .take(3)
        .map(|w| match w.job {
            Job::Raise { army, .. } => army.unwrap(),
            _ => panic!("{w:?}"),
        })
        .collect();
    assert_eq!(first, [b, b, b]);
    let before = game.state.divisions.len();
    game.run(400);
    assert!(game.state.divisions.len() >= before + 4);
    assert!(!game.auto(Line::Raise).is_empty());

    // 군단마다의 수를 정하면 끝이 있는 줄이 되고, 남는 것이 아래로 간다.
    let most = game.troops(a).max(game.troops(b));
    let coming = game.works().len();
    list.per_corps = Some(u32::try_from(most + coming).unwrap());
    game.give(&list);
    game.until("the factories get their turn", 3000, |g| {
        !g.auto(Line::Factories).is_empty()
    });
    assert!(!game.staff.standing(Line::Factories).unreached);
    game.until("every corps has its number", 6000, |g| {
        g.progress(Line::Raise) == Progress::Met
    });
    assert_eq!(game.troops(a), most + coming);
    assert_eq!(game.troops(b), most + coming);
}

#[test]
fn without_a_corps_the_raising_line_says_so_and_does_not_block() {
    let (mut world, _) = rich(0);
    world.armies.clear();
    let mut game = Match::new(world);
    let mut list = game.list(&[Line::Raise, Line::Factories]);
    let raise = list.lines.remove(8);
    list.lines.insert(7, raise);
    game.give(&list);
    game.run(JUDGE_EVERY + 2);
    assert_eq!(game.progress(Line::Raise), Progress::NoCorps);
    assert!(!game.auto(Line::Factories).is_empty());
}

// ---- 장면 8: 직접 시킨 일 ----

#[test]
fn works_of_the_list_are_told_apart_from_those_ordered_by_hand() {
    let (world, army) = rich(1);
    let mut game = Match::new(world);
    game.turn_on(&[Line::Front, Line::Factories]);
    game.hold_front(army, 3);
    game.step(vec![Basic::Build {
        facility: Build::Hub,
        provinces: vec![p(10)],
        level: 1,
        by: None,
    }]);
    game.run(JUDGE_EVERY + 2);
    let own = game.staff.auto_works().len();
    assert_eq!(game.works().len(), own + 1);
    assert!(game.staff.standing(Line::Manual).received > 0);
}

// ---- 장면 9: 손으로 한 것 ----

#[test]
fn what_the_player_cancelled_is_not_ordered_again_until_the_line_is_switched_on_anew() {
    let (world, army) = rich(1);
    let mut game = Match::new(world);
    game.turn_on(&[Line::Front, Line::Factories]);
    game.hold_front(army, 3);
    game.run(JUDGE_EVERY + 2);
    let cancelled: Vec<_> = game.works().iter().map(|w| w.id).collect();
    let sites: Vec<_> = game
        .auto(Line::Factories)
        .iter()
        .map(|w| w.job.sites().0)
        .collect();
    assert!(!sites.is_empty());
    let more: Vec<_> = sites.clone();
    game.step(vec![Basic::CancelWorks {
        works: cancelled,
        by: None,
    }]);
    game.run(100);
    for work in game.works() {
        assert!(!matches!(work.job, Job::Raise { .. }), "{work:?}");
        assert!(!more.contains(&work.job.sites().0), "{work:?}");
    }
    assert_eq!(game.progress(Line::Front), Progress::GivenUp);
    assert_eq!(game.staff.given_up(Line::Front), 1);

    // 껐다가 다시 켜면 잊는다. 다른 줄의 것은 그대로다.
    game.turn_on(&[Line::Factories]);
    game.turn_on(&[Line::Front, Line::Factories]);
    assert_eq!(game.staff.given_up(Line::Front), 0);
    assert!(game.staff.given_up(Line::Factories) > 0);
    game.run(JUDGE_EVERY);
    assert!(!game.auto(Line::Front).is_empty());
}

/// 손댄 다음에 취소해도, 처음부터 직접 시킨 일을 취소해도 같다.
#[test]
fn a_work_touched_first_or_ordered_by_hand_is_not_ordered_again_either() {
    let (world, army) = rich(1);
    for touch in ["pause", "take", "by hand"] {
        let mut game = Match::new(world.clone());
        game.turn_on(&[Line::Front, Line::Factories]);
        game.hold_front(army, 3);
        if touch == "by hand" {
            let raise = Basic::Raise {
                at: p(1),
                unit_type: UnitTypeId(0),
                army: Some(army.since(0)),
                count: 3,
                by: None,
            };
            let build = Basic::Build {
                facility: Build::Factory,
                provinces: vec![p(1), p(9)],
                level: 1,
                by: None,
            };
            game.step(vec![raise, build]);
        }
        game.run(JUDGE_EVERY + 2);
        let picked = |w: &&Work| match w.job {
            Job::Raise { .. } => true,
            Job::Factory { at, .. } => at == p(1) || at == p(9),
            _ => false,
        };
        let works: Vec<_> = game.works().iter().filter(picked).map(|w| w.id).collect();
        assert_eq!(works.len(), 5, "{touch}: {:?}", game.works());
        match touch {
            "pause" => game.step(vec![Basic::PauseWorks {
                works: works.clone(),
                paused: true,
                by: None,
            }]),
            "take" => {
                game.order(Order::TakeWorks {
                    works: works.clone(),
                });
                game.run(1);
            }
            _ => {}
        }
        game.step(vec![Basic::CancelWorks { works, by: None }]);
        game.run(40);
        let again: Vec<_> = game.works().iter().filter(picked).collect();
        assert!(again.is_empty(), "{touch}: {again:?}");
        assert_eq!(game.staff.given_up(Line::Front), 1, "{touch}");
        assert_eq!(game.staff.given_up(Line::Factories), 2, "{touch}");
    }
}

#[test]
fn a_line_switched_off_orders_nothing_new_and_its_works_go_on() {
    let (world, army) = rich(1);
    let mut game = Match::new(world);
    game.turn_on(&[Line::Front]);
    game.hold_front(army, 3);
    game.run(JUDGE_EVERY + 2);
    assert_eq!(game.auto(Line::Front).len(), 3);
    game.turn_on(&[]);
    game.until("what was ordered is done", 400, |g| g.troops(army) == 4);
    // 사단 하나를 잃어도 더 만들지 않는다.
    game.state.divisions.pop();
    game.look();
    game.run(60);
    assert_eq!(game.works(), []);
}

#[test]
fn a_work_the_player_touches_becomes_the_players() {
    let (world, _) = rich(1);
    for touch in ["pause", "goal", "take"] {
        let mut game = Match::new(world.clone());
        game.turn_on(&[Line::Factories]);
        game.run(JUDGE_EVERY + 2);
        let (id, at) = {
            let work = game.auto(Line::Factories)[0];
            (work.id, work.job.sites().0)
        };
        let by_hand = match touch {
            "pause" => vec![Basic::PauseWorks {
                works: vec![id],
                paused: true,
                by: None,
            }],
            "goal" => vec![Basic::Build {
                facility: Build::Factory,
                provinces: vec![at],
                level: 3,
                by: None,
            }],
            _ => {
                game.order(Order::TakeWorks { works: vec![id] });
                Vec::new()
            }
        };
        game.step(by_hand);
        game.run(2);
        let own = game.staff.auto_works();
        assert!(own.iter().all(|w| w.id != id), "{touch}");
        game.run(30);
        let work = game.works().iter().find(|w| w.id == id);
        assert_eq!(
            work.is_some_and(|w| w.paused()),
            touch == "pause",
            "{touch}"
        );
    }
}

#[test]
fn losing_the_land_is_not_cancelling() {
    let (world, _) = rich(1);
    let mut game = Match::new(world);
    game.turn_on(&[Line::Factories]);
    game.run(JUDGE_EVERY + 2);
    let lost = game.auto(Line::Factories)[0];
    let (id, at) = (lost.id, lost.job.sites().0);
    // 적의 사단이 빈 칸에 걸어 들어와 빼앗는다.
    let enemy = game.state.divisions.iter_mut().find(|d| d.faction != us());
    let enemy = enemy.unwrap();
    enemy.location = at;
    enemy.entry = Some(sim::Entry {
        from: p(at.index() + 1),
        tick: game.state.tick,
    });
    game.run(2);
    assert_ne!(game.state.provinces[at.index()].controller, Some(us()));
    assert!(game.works().iter().all(|w| w.id != id));
    assert_eq!(game.staff.given_up(Line::Factories), 0);
}

/// 플레이어가 이 칸의 허브를 철거하라고 낸다.
fn raze(at: ProvinceId) -> Basic {
    Basic::Demolish {
        facility: Build::Hub,
        provinces: vec![at],
    }
}

/// 이 줄 하나가 사단이 하나인 군단에 사단을 더 만들기 시작한 판. 허브는 모두 레벨 1이라 하루면 철거된다.
fn raising_by(line: Line) -> (Match, ArmyId) {
    let (mut world, army) = rich(1);
    for province in &mut world.provinces {
        province.hub = province.hub.min(1);
    }
    let mut game = Match::new(world);
    let mut list = game.list(&[line]);
    if line == Line::Raise {
        list.per_corps = Some(2);
    }
    game.give(&list);
    if line == Line::Front {
        game.hold_front(army, 3);
    }
    game.until("it is begun", 8, |g| !g.works().is_empty());
    (game, army)
}

/// 만들던 허브가 철거되어 사라진 창설은 플레이어가 취소한 것이 아니다. 다른 허브에서 다시 만든다.
#[test]
fn a_division_lost_with_its_razed_hub_is_raised_at_another() {
    for line in [Line::Raise, Line::Front] {
        let (mut game, army) = raising_by(line);
        let at = game.works()[0].job.sites().0;
        let goal = game.works().len() + 1;
        game.step(vec![raze(at)]);
        game.until("the hub is gone", 30, |g| {
            g.state.provinces[at.index()].hub == 0
        });
        assert!(game.troops(army) < goal, "{line:?}: 아직 다 만들지 못했다");
        game.until("the corps is full", 1000, |g| g.troops(army) == goal);
        assert_eq!(game.staff.given_up(line), 0, "{line:?}");
    }
}

/// 직접 시킨 사단이 허브와 함께 사라져도, 똑같은 것을 만드는 줄이 그 군단을 건너뛰지 않는다.
#[test]
fn a_division_ordered_by_hand_and_lost_with_its_hub_is_no_cancel_either() {
    let (mut world, army) = rich(1);
    world.provinces[1].hub = 1;
    let mut game = Match::new(world);
    let raise = Basic::Raise {
        at: p(1),
        unit_type: UnitTypeId(0),
        army: Some(army.since(0)),
        count: 1,
        by: None,
    };
    game.step(vec![raise]);
    game.step(vec![raze(p(1))]);
    let mut list = game.list(&[Line::Raise]);
    list.per_corps = Some(2);
    game.give(&list);
    game.until("the hub is gone", 30, |g| g.state.provinces[1].hub == 0);
    assert_eq!(game.staff.given_up(Line::Raise), 0);
    game.until("another is raised", 1000, |g| g.troops(army) == 2);
}

/// 허브를 철거하고 있어도, 없어진 그 틱이어도, 플레이어가 취소하라고 낸 사단은 취소한 것이다. 다시 접속해도 같다.
#[test]
fn a_division_cancelled_at_a_hub_being_razed_is_given_up() {
    for (at_the_end, reload) in [(false, false), (true, false), (true, true)] {
        let (mut game, army) = raising_by(Line::Raise);
        let (id, at) = (game.works()[0].id, game.works()[0].job.sites().0);
        game.step(vec![raze(at)]);
        if at_the_end {
            let last = game.world().rules.economy.demolish_ticks - 1;
            game.until("the hub is all but gone", 30, |g| {
                let razing =
                    |w: &Work| matches!(w.job, Job::Demolish { ticks, .. } if ticks == last);
                g.works().iter().any(razing)
            });
        }
        let cancel = Basic::CancelWorks {
            works: vec![id],
            by: None,
        };
        if reload {
            // 취소하라고 내고 답을 듣기 전에 새로고침했다. 돌아오니 허브도 사단도 없다.
            game.order(Order::Cancelled {
                works: vec![id],
                stage: CancelStage::Sent,
            });
            let plans = game.plans();
            let command = Command {
                faction: us(),
                order: cancel,
            };
            game.engine.step(&mut game.state, &[command]);
            game.come_back(&plans, &[]);
        } else {
            game.step(vec![cancel]);
        }
        assert_eq!(game.state.provinces[at.index()].hub == 0, at_the_end);
        let what = format!("at the end: {at_the_end}, reload: {reload}");
        game.run(60);
        assert_eq!(game.staff.given_up(Line::Raise), 1, "{what}");
        assert_eq!(game.progress(Line::Raise), Progress::GivenUp, "{what}");
        assert_eq!(game.troops(army), 1, "{what}");
    }
}

/// 허브를 철거하고 있어도 아직 있으면, 다른 브라우저에서 취소해 듣지 못한 사단도 취소한 것으로 본다.
#[test]
fn a_cancel_unheard_at_a_hub_still_being_razed_is_seen() {
    let (mut game, _) = raising_by(Line::Raise);
    let (id, at) = (game.works()[0].id, game.works()[0].job.sites().0);
    game.step(vec![raze(at)]);
    let elsewhere = Command {
        faction: us(),
        order: Basic::CancelWorks {
            works: vec![id],
            by: None,
        },
    };
    game.engine.step(&mut game.state, &[elsewhere]);
    game.look();
    assert!(game.state.provinces[at.index()].hub > 0);
    assert_eq!(game.staff.given_up(Line::Raise), 1);
}

/// 철거하는 허브에서는 새로 만들지 않는다. 다른 허브가 있으면 거기서 만들고, 없으면 허브가 없다고 말한다. 철거를 그만두면
/// 다시 쓴다.
#[test]
fn no_division_is_begun_at_a_hub_being_razed() {
    for line in [Line::Raise, Line::Front] {
        for army_receives in [true, false] {
            let (world, army) = rich(1);
            let mut game = Match::new(world);
            if !army_receives {
                let map = Map::of(game.world());
                game.staff = Staff::new(map, us()); // 아무 군단도 받지 않는다
                game.look();
            }
            let hubs = [1, 9, 17, 25].map(p);
            // 첫 허브는 전선과 사단에서 가장 가깝거나 번호가 가장 작다.
            game.step(vec![raze(hubs[0])]);
            if line == Line::Front {
                game.hold_front(army, 3);
            }
            game.turn_on(&[line]);
            game.run(JUDGE_EVERY + 2);
            let at = raised_at(&game);
            let what = format!("{line:?}, a corps receives: {army_receives}");
            assert!(!at.is_empty() && !at.contains(&hubs[0]), "{what}: {at:?}");
        }
    }

    let (mut world, _) = rich(1);
    for at in [9, 17, 25] {
        world.provinces[at].hub = 0;
    }
    let mut game = Match::new(world);
    game.step(vec![raze(p(1))]);
    game.turn_on(&[Line::Raise]);
    game.run(JUDGE_EVERY + 2);
    assert_eq!(raised_at(&game), []);
    assert_eq!(game.progress(Line::Raise), Progress::NoHub);
    let razing = game.works()[0].id;
    game.step(vec![Basic::CancelWorks {
        works: vec![razing],
        by: None,
    }]);
    game.run(JUDGE_EVERY + 2);
    assert!(!raised_at(&game).is_empty());
}

/// 목록의 사단에 손댄 뒤 취소하면, 시킨 줄만 그 군단을 건너뛴다.
#[test]
fn only_the_line_that_ordered_a_division_gives_the_corps_up() {
    let (world, army) = rich(4);
    let mut game = Match::new(world);
    game.turn_on(&[Line::Front, Line::Raise]);
    game.hold_front(army, 3);
    game.run(JUDGE_EVERY + 2);
    let id = game.auto(Line::Raise)[0].id;
    game.order(Order::TakeWorks { works: vec![id] });
    game.run(1);
    game.step(vec![Basic::CancelWorks {
        works: vec![id],
        by: None,
    }]);
    game.run(2);
    assert_eq!(game.staff.given_up(Line::Raise), 1);
    assert_eq!(game.staff.given_up(Line::Front), 0);
}

/// 사단이 하나인 군단을 둘까지 채운다. 사단 창설의 줄이 하나를 만든다.
fn one_to_raise() -> Match {
    let (world, _) = rich(1);
    let mut game = Match::new(world);
    let mut list = game.list(&[Line::Raise]);
    list.per_corps = Some(2);
    game.give(&list);
    game.until("it is begun", 5, |g| g.works().len() == 1);
    game
}

/// 첫 일이 다 되기 한 틱 전까지 둔다.
fn all_but_done(game: &mut Match) {
    let unit = &game.world().unit_types[0];
    let (cost, pace) = (unit.raise_cost, unit.raise_pace);
    game.until("it is all but done", 200, |g| match g.works()[0].job {
        Job::Raise { progress, .. } => cost - progress <= pace,
        _ => false,
    });
}

/// 언제 취소하든, 다 되기 한 틱 전이라도, 목록이 다시 만들지 않는다. 취소하지 않으면 하나를 만들고 그친다.
#[test]
fn a_division_cancelled_at_any_tick_is_not_raised_again() {
    let mut game = one_to_raise();
    let begun = game.state.tick;
    game.until("it is done", 400, |g| g.works().is_empty());
    let done = game.state.tick;
    game.run(40);
    assert_eq!((raised_at(&game).len(), game.troops(ArmyId(1))), (1, 2));
    assert_eq!(game.staff.given_up(Line::Raise), 0);
    assert_eq!(game.progress(Line::Raise), Progress::Met);

    let last = done - 1;
    for at in [begun + 1, (begun + last) / 2, last - 1, last] {
        let mut game = one_to_raise();
        game.run(at - game.state.tick);
        let works: Vec<_> = game.works().iter().map(|w| w.id).collect();
        assert_eq!(works.len(), 1, "{at}");
        game.step(vec![Basic::CancelWorks { works, by: None }]);
        game.run(40);
        let left = (raised_at(&game).len(), game.troops(ArmyId(1)));
        assert_eq!(left, (1, 1), "cancelled at {at}, done at {done}");
        assert_eq!(game.staff.given_up(Line::Raise), 1, "{at}");
        assert_eq!(game.progress(Line::Raise), Progress::GivenUp);
    }
}

/// 답이 뷰보다 늦게 와도, 적용하기로 한 그 틱에 없어졌으면 취소한 것이다.
#[test]
fn an_answer_that_comes_after_the_view_does_not_undo_the_cancel() {
    let mut game = one_to_raise();
    all_but_done(&mut game);
    let works: Vec<_> = game.works().iter().map(|w| w.id).collect();
    let tell = |game: &mut Match, stage| {
        let works = works.clone();
        game.order(Order::Cancelled { works, stage });
    };
    tell(&mut game, CancelStage::Sent);
    game.state.factions[0].works.clear(); // 이 틱에 적용됐다
    game.state.tick += 1;
    game.look();
    let applied = game.state.tick;
    tell(&mut game, CancelStage::Accepted(applied));
    assert_eq!(game.staff.given_up(Line::Raise), 1);
}

/// 같은 취소를 거듭 냈고 하나라도 접수됐으면, 답이 어떤 차례로 오든 취소한 것이다.
#[test]
fn one_cancel_that_was_taken_is_enough_in_whatever_order_the_answers_come() {
    use CancelStage::{Accepted, Refused, Sent};
    let mut before = one_to_raise();
    all_but_done(&mut before);
    let taken = Accepted(before.state.tick + 1);
    let heard: [&[CancelStage]; 7] = [
        &[Sent, Sent, taken, Refused],
        &[Sent, Sent, Refused, taken],
        &[Sent, taken, Sent, Refused],
        &[Sent, taken, Refused, Sent],
        &[Sent, taken, Sent, Refused, Sent, Refused],
        &[Sent, Refused, Sent, taken],
        &[Sent, taken, Sent],
    ];
    let begun = before.state.tick;
    for stages in heard {
        let mut game = one_to_raise();
        all_but_done(&mut game);
        assert_eq!(game.state.tick, begun);
        let works: Vec<_> = game.works().iter().map(|w| w.id).collect();
        for &stage in stages {
            let works = works.clone();
            game.order(Order::Cancelled { works, stage });
        }
        game.state.factions[0].works.clear(); // 이 틱에 적용됐다
        game.state.tick += 1;
        game.look();
        assert_eq!(game.staff.given_up(Line::Raise), 1, "{stages:?}");
    }
}

/// 여럿을 한꺼번에 취소하라고 냈는데 그사이에 하나는 다 됐다. 적용하기 전에 없어진 것은 다 된 것이다: 그 군단에는 하던 대로
/// 만든다.
#[test]
fn of_several_cancelled_what_was_done_before_is_done() {
    let (mut world, _) = rich(1);
    let late = add_army(&mut world, 0, "B");
    add_division(&mut world, 0, 11, Some(late));
    let mut game = Match::new(world);
    let mut list = game.list(&[Line::Raise]);
    list.per_corps = Some(2);
    game.give(&list);
    game.until("both are begun", 5, |g| g.works().len() == 2);
    if let Job::Raise { progress, .. } = &mut game.state.factions[0].works[0].job {
        *progress += 1000 * PRODUCT; // 첫째가 앞서 있다
    }
    let works: Vec<_> = game.works().iter().map(|w| w.id).collect();
    game.until("the first is all but done", 200, |g| {
        match g.works()[0].job {
            Job::Raise { progress, .. } => progress >= 12_900 * PRODUCT,
            _ => false,
        }
    });
    let tell = |game: &mut Match, stage| {
        let works = works.clone();
        game.order(Order::Cancelled { works, stage });
    };
    tell(&mut game, CancelStage::Sent);
    game.run(1);
    assert_eq!(game.works().len(), 1);
    assert_eq!(game.staff.given_up(Line::Raise), 1, "아직 모른다");
    let applied = game.state.tick + 1;
    tell(&mut game, CancelStage::Accepted(applied));
    assert_eq!(game.staff.given_up(Line::Raise), 0);
    game.step(vec![Basic::CancelWorks {
        works: works[1..].to_vec(),
        by: None,
    }]);
    assert_eq!(game.staff.given_up(Line::Raise), 1);
    let troops = [ArmyId(1), late].map(|army| game.troops(army));
    assert_eq!(troops, [2, 1]);
}

/// 닿지 않았다고 들은 것은 잊는다. 플레이어가 똑같이 시킨 것은 플레이어의 것이다.
#[test]
fn an_order_that_was_dropped_is_not_found_in_what_the_player_orders() {
    let (world, _) = rich(1);
    let mut game = Match::new(world);
    game.turn_on(&[Line::Factories]);
    game.run(1);
    let given = game.staff.commands();
    let builds: Vec<_> = given.into_iter().filter(Basic::plans_works).collect();
    assert!(builds.len() > 1);
    for order in &builds {
        game.order(Order::Dropped(order.clone()));
    }
    game.turn_on(&[]);
    game.step(by_hand(&builds));
    game.run(2);
    assert!(!game.works().is_empty());
    assert_eq!(game.staff.auto_works(), []);
}

// ---- 받지 못하는 일 ----

/// 군단은 8에 있고, 0과 8에 허브가 있다. 둘은 이어져 있지 않다.
fn far_corps(rails: &[usize]) -> (Match, ArmyId) {
    let mut world = strip(10, &[0, 8], rails);
    world.provinces[8].factory = 0;
    let army = add_army(&mut world, 0, "A");
    add_division(&mut world, 0, 8, Some(army));
    let full = world.rules.economy.hub_storage[2];
    let mut game = Match::new(world);
    game.state.provinces[0].stock = full;
    game.look();
    (game, army)
}

/// 8에 사단 여덟을 더 둔다.
fn crowd(game: &mut Match) {
    let healthy = game.state.divisions[1].clone();
    for n in 0..8 {
        let mut d = healthy.clone();
        d.id = sim::DivisionId(100 + n);
        d.army = None;
        game.state.divisions.push(d);
    }
}

/// 그 사단들이 크게 다쳤다. 8로 오는 것은 모두 그들의 몫이고, 철도가 없는 길로는 조금만 온다.
fn wound(game: &mut Match) {
    game.state.provinces[8].stock = 0;
    for d in game.state.divisions.iter_mut().filter(|d| d.id.0 >= 100) {
        d.strength = 100;
    }
}

/// 가까운 허브가 비어 있고 재고는 막힌 철도 너머에 있으면, 재고가 있는 허브에서 만든다.
#[test]
fn a_division_is_raised_where_the_products_are() {
    let (mut game, _) = far_corps(&[0, 1, 2, 3, 4, 5, 6, 7]);
    game.state.provinces[8].stock = 0;
    game.look();
    let mut list = game.list(&[Line::Raise]);
    list.per_corps = Some(2);
    game.give(&list);
    game.run(2);
    let at: Vec<_> = game
        .auto(Line::Raise)
        .iter()
        .map(|w| w.job.sites().0)
        .collect();
    assert_eq!(at, [p(0)]);
}

/// 하루 내내 하나도 받지 못한 창설은 거두고 다른 허브에서 만든다. 플레이어가 취소한 것으로 치지 않는다.
#[test]
fn a_division_nothing_reaches_is_taken_back_and_raised_elsewhere() {
    let (mut game, army) = far_corps(&[]);
    crowd(&mut game);
    let mut list = game.list(&[Line::Raise]);
    list.per_corps = Some(2);
    game.give(&list);
    game.state.provinces[8].stock = 9000 * PRODUCT;
    game.look();
    game.run(1);
    let mut first = None;
    let mut taken_back = false;
    for _ in 0..60 {
        wound(&mut game);
        game.run(1);
        first = first.or(game.works().first().map(|w| w.job.sites().0));
        taken_back |= game.staff.standing(Line::Raise).withdrawn == 1;
        assert!(game.works().len() <= 1);
    }
    assert_eq!((first, taken_back), (Some(p(8)), true));
    assert_eq!(game.staff.given_up(Line::Raise), 0);
    assert_eq!(game.auto(Line::Raise)[0].job.sites().0, p(0));
    // 하루가 지나기 전에는 거기서 다시 만들지 않는다.
    list.per_corps = None;
    game.give(&list);
    game.run(3);
    let sites: Vec<_> = game.works().iter().map(|w| w.job.sites().0).collect();
    assert!(!sites.contains(&p(8)), "{sites:?}");
    game.until("it is raised there", 200, |g| g.troops(army) >= 2);
}

/// 들어간 것이 있는 사단은 하루 내내 막혀도 거두지 않는다: 취소하면 들어간 것이 사라진다. 풀리면 이어서 만든다.
#[test]
fn a_division_that_has_taken_something_is_never_taken_back() {
    let (mut game, army) = far_corps(&[]);
    game.state.provinces[8].stock = 9000 * PRODUCT;
    game.look();
    let mut list = game.list(&[Line::Raise]);
    list.per_corps = Some(2);
    game.give(&list);
    let progress = |g: &Match| match g.works()[0].job {
        Job::Raise { progress, .. } => progress,
        ref job => panic!("{job:?}"),
    };
    game.run(5);
    assert_eq!(game.works()[0].job.sites().0, p(8));
    crowd(&mut game);
    wound(&mut game);
    game.run(1);
    let (id, spent) = (game.works()[0].id, progress(&game));
    assert!(spent > 0);
    for _ in 0..60 {
        wound(&mut game);
        game.run(1);
        assert_eq!(game.works()[0].received, 0, "nothing reaches it");
    }
    let standing = game.staff.standing(Line::Raise);
    assert_eq!((standing.starved, standing.withdrawn), (1, 0));
    assert_eq!((game.works()[0].id, progress(&game)), (id, spent));
    let taken_back = |o: &(u64, Basic)| matches!(o.1, Basic::CancelWorks { .. });
    assert!(!game.log.iter().any(taken_back));
    // 다친 사단들이 떠났다.
    game.state.divisions.retain(|d| d.id.0 < 100);
    for _ in 0..2 {
        game.state.provinces[8].stock = 9000 * PRODUCT;
        game.run(60);
    }
    game.until("it is finished", 60, |g| g.troops(army) == 2);
}

/// 거두라고 시킨 사단에 플레이어가 손대도, 그 군단을 취소한 것으로 치지 않는다.
#[test]
fn a_division_taken_back_is_not_given_up_though_the_player_touches_it() {
    let (mut game, _) = far_corps(&[]);
    crowd(&mut game);
    let mut list = game.list(&[Line::Raise]);
    list.per_corps = Some(2);
    game.give(&list);
    game.state.provinces[8].stock = 9000 * PRODUCT;
    game.look();
    game.run(1);
    for _ in 0..60 {
        wound(&mut game);
        game.run(1);
        if game.staff.standing(Line::Raise).withdrawn == 1 {
            break;
        }
    }
    let works = vec![game.works()[0].id];
    game.order(Order::TakeWorks { works });
    for _ in 0..4 {
        wound(&mut game);
        game.run(1);
    }
    assert_eq!(game.staff.given_up(Line::Raise), 0);
    assert_eq!(game.works()[0].job.sites().0, p(0));
}

/// 생산품이 모자랄 뿐이면 거두지 않는다. 어디서 만들어도 같다.
#[test]
fn a_division_that_only_waits_for_products_is_not_taken_back() {
    let (mut game, _) = far_corps(&[0, 1, 2, 3, 4, 5, 6, 7]);
    let mut list = game.list(&[Line::Raise]);
    list.per_corps = Some(2);
    game.give(&list);
    game.run(1);
    for _ in 0..80 {
        for province in &mut game.state.provinces[..10] {
            (province.stock, province.factory) = (0, 0);
        }
        game.run(1);
    }
    let taken_back = |o: &(u64, Basic)| matches!(o.1, Basic::CancelWorks { .. });
    assert!(!game.log.iter().any(taken_back));
    assert_eq!(game.works().len(), 1);
    assert_eq!(game.works()[0].received, 0);
}

/// 하루 내내 받지 못한 일은 줄의 자리를 비켜 준다.
#[test]
fn a_work_nothing_reaches_makes_room_for_another() {
    let mut world = strip(14, &[0, 10], &[]);
    world.provinces[0].factory = 0;
    let mut game = Match::new(world);
    let mut list = game.list(&[Line::Factories]);
    list.works = 1;
    game.give(&list);
    game.run(2);
    let first = game.works()[0].job.sites().0;
    assert!(first.index() < 5, "{first:?}");
    for _ in 0..40 {
        game.state.provinces[0].stock = 0;
        game.run(1);
    }
    assert_eq!(game.staff.standing(Line::Factories).starved, 1);
    let sites: Vec<_> = game
        .works()
        .iter()
        .map(|w| w.job.sites().0.index())
        .collect();
    assert_eq!(sites.len(), 2);
    assert!(sites[1] > 5, "{sites:?}");
}

// ---- 저장과 결정론 ----

/// 몇 틱마다 새로고침해도 목록과 취소한 것이 그대로이고, 줄은 하던 만큼 일을 시킨다.
#[test]
fn a_reloaded_staff_goes_on_with_the_same_list() {
    let (world, army) = rich(1);
    let play = |every: u64| {
        let mut game = Match::new(world.clone());
        // 모두 가득 차 있으면 공장을 짓지 않아 할 일이 적다.
        for province in &mut game.state.provinces {
            province.stock = province.stock * 6 / 10;
        }
        game.look();
        let mut list = game.list(&[Line::Front, Line::Stock, Line::Factories, Line::Raise]);
        list.stock = 300;
        list.lines.swap(3, 7);
        game.give(&list);
        game.hold_front(army, 3);
        for tick in 0..600 {
            let by_hand = match tick {
                20 => vec![Basic::CancelWorks {
                    works: vec![game.works()[0].id],
                    by: None,
                }],
                _ => Vec::new(),
            };
            game.step(by_hand);
            if tick % every == every - 1 {
                let skipped = skips(&game.staff);
                game.rejoin(&[]);
                assert_eq!(*game.staff.production(), list);
                assert_eq!(skips(&game.staff), skipped);
            }
        }
        let factories = game.state.provinces.iter().map(|p| usize::from(p.factory));
        (game.log.len(), factories.sum::<usize>())
    };
    let (orders, factories) = play(1000);
    for every in [2, 7, 50] {
        let (again, built) = play(every);
        // 판을 이어 하는 것과 꼭 같지는 않다: 따지는 때가 다르다. 시킨 일이 68개, 공장이 108레벨이다.
        assert!(again.abs_diff(orders) <= orders / 10, "{every}: {again}");
        assert!(built.abs_diff(factories) <= 3, "{every}: {built}");
    }
    assert!(orders > 20, "{orders}");
}

/// 재고를 채우느라 멈춰 둔 것은 일에 적혀 있다. 기억이 없는 참모도 목록이 멈춘 것을 알아보고, 재고가 찬 다음에 잇는다.
#[test]
fn a_work_held_for_the_stock_goes_on_even_without_the_memory() {
    let (mut world, _) = rich(1);
    world.initial_stock = 400;
    let built = |memory: bool| {
        let mut game = Match::new(world.clone());
        // 직접 시킨 일의 줄을 재고보다 아래로 옮겨, 일 하나가 재고를 기다리게 한다.
        let mut list = game.list(&[Line::Stock]);
        let manual = list.lines.remove(2);
        list.lines.push(manual);
        game.step(vec![Basic::Build {
            facility: Build::Factory,
            provinces: vec![p(10)],
            level: 1,
            by: None,
        }]);
        game.give(&list);
        game.run(3);
        assert!(game.works()[0].paused());
        if memory {
            game.rejoin(&[]);
        } else {
            game.staff = Staff::new(Map::of(game.world()), us());
            game.look();
        }
        game.give(&list);
        game.run(1500);
        assert!(game.stock() > 0);
        game.state.provinces[10].factory == 1
    };
    assert!(built(true));
    assert!(built(false));
}

/// 기억이 없는 참모도 어느 줄이 무엇을 시켰는지 일에서 읽는다. 플레이어가 손댄 것은 플레이어의 것이다.
#[test]
fn a_staff_without_its_memory_reads_whose_each_work_is() {
    let (world, army) = rich(1);
    let mut game = Match::new(world);
    game.turn_on(&[Line::Front, Line::Factories]);
    game.hold_front(army, 3);
    game.run(JUDGE_EVERY + 2);
    let first = game.works()[0].id;
    game.order(Order::TakeWorks { works: vec![first] });
    game.run(1);
    let own = |game: &Match| {
        let own = game.staff.auto_works().iter();
        own.map(|w| (w.id, w.line)).collect::<Vec<_>>()
    };
    let before = own(&game);
    let lines: BTreeSet<_> = before.iter().map(|w| w.1).collect();
    assert_eq!(lines.len(), 2, "{before:?}");
    assert!(before.iter().all(|w| w.0 != first));
    game.staff = Staff::new(Map::of(game.world()), us());
    game.look();
    assert_eq!(own(&game), before);
}

/// 철도로 무엇을 이으려던 것인지도 일에 적혀 있다. 기억이 없는 참모에서 취소해도 변마다가 아니라 그 길을 그만둔다.
#[test]
fn a_staff_without_its_memory_reads_what_a_railway_is_for() {
    for line in [Line::Connect, Line::Rails] {
        let mut game = match line {
            Line::Connect => Match::new(strip(6, &[0, 5], &[])),
            _ => detour(5, &round(5)),
        };
        game.turn_on(&[line]);
        game.until("it is being laid", 60, |g| !g.works().is_empty());
        let works: Vec<_> = game.works().iter().map(|w| w.id).collect();
        assert!(works.len() > 1, "{line:?}");
        game.staff = Staff::new(Map::of(game.world()), us());
        game.look();
        let list = game.list(&[line]);
        game.give(&list);
        game.step(vec![Basic::CancelWorks { works, by: None }]);
        assert_eq!(game.staff.given_up(line), 1, "{line:?}");
    }
}

/// 명령이 늦게 닿아도 같은 것을 두 번 시키지 않는다.
#[test]
fn orders_that_come_late_are_not_given_twice() {
    for late in [3, 6, 10, 20] {
        give_late(late);
    }
}

fn give_late(ticks: usize) {
    let (world, army) = rich(1);
    let mut game = Match::new(world);
    game.turn_on(&[Line::Front]);
    game.hold_front(army, 3);
    let mut late: Vec<Vec<Basic>> = vec![Vec::new(); ticks];
    for _ in 0..60 {
        late.push(game.staff.commands());
        let orders = late.remove(0);
        let commands = orders.into_iter().map(|order| Command {
            faction: us(),
            order,
        });
        let commands: Vec<_> = commands.collect();
        game.engine.step(&mut game.state, &commands);
        game.look();
    }
    let raised = |w: &&Work| matches!(w.job, Job::Raise { .. });
    assert_eq!(game.works().iter().filter(raised).count(), 3, "{ticks}");
    assert_eq!(game.auto(Line::Front).len(), 3, "{ticks}");
}

// ---- 로더가 허용하는 가장 큰 값 ----

/// 허브 `hubs`개가 최고 레벨의 철도로 이어진 줄. 칸마다 허브와 공장이 있다. 경제의 양을 모두 `scale`배로 한다.
fn vast(hubs: usize, scale: i64) -> World {
    let all: Vec<usize> = (0..hubs).collect();
    let mut world = strip(hubs, &all, &all[..hubs - 1]);
    let army = add_army(&mut world, 0, "A");
    add_division(&mut world, 0, 0, Some(army));
    for province in &mut world.provinces[..hubs] {
        (province.hub, province.factory) = (5, 9);
    }
    for edge in world.provinces.iter_mut().flat_map(|p| &mut p.edges) {
        edge.rail = edge.rail.map(|_| 5);
    }
    let economy = &mut world.rules.economy;
    economy.hub_storage = vec![1000 * scale * PRODUCT; 5];
    economy.cell_storage = 500 * scale * PRODUCT;
    economy.road_capacity = 20 * scale * PRODUCT;
    economy.max_send = 1000 * scale * PRODUCT;
    economy.rail_capacity = vec![1000 * scale * PRODUCT; 5];
    economy.factory_output = (1..=10).map(|n| 100 * n * scale * PRODUCT).collect();
    economy.factory_build.cost = vec![1000 * scale * PRODUCT; 10];
    economy.factory_build.pace = scale * PRODUCT;
    for unit in &mut world.unit_types {
        (unit.raise_cost, unit.raise_pace) = (100_000 * scale * PRODUCT, scale * PRODUCT);
    }
    world.initial_stock = 1000;
    world
}

/// 양이 모두 천 배로, 로더가 허용하는 끝까지 커도 목록은 똑같이 시킨다.
#[test]
fn the_list_orders_the_same_however_large_the_amounts() {
    let switches = [
        &[Line::Raise][..],
        &[Line::Stock, Line::Raise],
        &[Line::Factories],
    ];
    for lines in switches {
        let ordered = |scale: i64| {
            let mut game = Match::new(vast(120, scale));
            game.turn_on(lines);
            game.run(20);
            assert!(!game.log.is_empty(), "{lines:?}");
            game.log
        };
        assert_eq!(ordered(1), ordered(1000), "{lines:?}");
    }
}

/// 값이 가장 크고 가장 느린 사단이면 만드는 동안(1억 틱) 들어올 것이 i64를 넘는다.
#[test]
fn what_comes_in_while_the_slowest_division_is_raised_does_not_overflow() {
    let mut world = vast(120, 1000);
    for unit in &mut world.unit_types {
        unit.raise_pace = PRODUCT;
    }
    // 있는 것으로는 값을 대지 못한다. 재고를 채우는 줄의 아래에서도 창설은 들어올 것을 센다.
    for (lines, stock) in [(&[Line::Raise][..], 0), (&[Line::Stock, Line::Raise], 510)] {
        let mut game = Match::new(world.clone());
        for hub in &mut game.state.provinces[..120] {
            hub.stock = stock * 1000 * PRODUCT;
        }
        game.look();
        game.turn_on(lines);
        game.run(2);
        assert!(!game.log.is_empty(), "{lines:?}");
    }
}

/// 병력과 조직력이 가장 크고 조직력을 되찾는 값이 가장 비싼 사단이 한 칸에 많이 서도 채울 양이 i64를 넘지 않는다. 거기에
/// 전선의 비축이나 그 칸의 일이 쓸 것을 더해도 그렇다.
#[test]
fn what_many_of_the_costliest_divisions_lack_does_not_overflow() {
    for (front, building) in [(false, false), (true, false), (false, true)] {
        let mut world = vast(3, 1000);
        for unit in &mut world.unit_types {
            unit.max_org = 1_000_000_000;
        }
        world.provinces[0].hub = u8::from(!building) * 5;
        if front {
            world.initial_control[1] = Some(FactionId::from_index(1));
        }
        let army = world.initial_divisions.last().unwrap().army;
        for _ in 0..9300 {
            add_division(&mut world, 0, 0, army);
        }
        let mut game = Match::new(world);
        for d in &mut game.state.divisions {
            d.org = 0;
        }
        let hub = Basic::Build {
            facility: Build::Hub,
            provinces: vec![p(0)],
            level: 1,
            by: None,
        };
        game.step(if building { vec![hub] } else { vec![] });
        game.run(8); // 보급을 다시 따질 때까지
    }
}

/// 막힌 철도를 푸는 길의 값을 더하다 i64를 넘으면 낼 수 없는 길로 본다. 로더가 받는 값으로는 칸이 수백만은 이어져야 하므로,
/// 여기서는 값을 그만큼 키운다.
#[test]
fn a_way_too_dear_to_add_up_is_no_way() {
    let mut world = narrow(4);
    world.rules.economy.rail_build.cost = vec![i64::MAX / 1000 / 3; 5];
    let mut game = Match::new(world);
    game.turn_on(&[Line::Rails]);
    game.run(FULL_FOR + 3 * JUDGE_EVERY);
    assert!(game.staff.standing(Line::Rails).goal > 0);
    assert!(!game.staff.walled().is_empty());
}

// ---- 새 사단을 받을 군단 ----

/// 플레이어의 참모: 받게 한 군단에만 넣는다. 사단 창설의 줄만 켠다.
fn chosen(world: World, receive: &[ArmyId]) -> Match {
    let mut game = Match::new(world);
    game.staff = Staff::new(Map::of(game.world()), us());
    game.look();
    game.turn_on(&[Line::Raise]);
    for &army in receive {
        game.order(Order::Receive { army, on: true });
    }
    game
}

/// 이 군단에 넣으려고 만들게 시킨 칸. 왼쪽 땅이면 참이다([`split`]).
fn raised_for(game: &Match, corps: Option<ArmyId>) -> Vec<bool> {
    let raises = game.log.iter().filter_map(|(_, o)| match o {
        Basic::Raise { at, army, .. } if army.map(|c| c.id) == corps => Some(at.index() % 6 < 2),
        _ => None,
    });
    raises.collect()
}

fn receives(game: &Match, army: ArmyId) -> Progress {
    let mut receivers = game.staff.receivers().iter();
    receivers.find(|r| r.army == army).unwrap().progress
}

/// 바다 건너의 군단에는 본토에서 만든 사단을 넣지 않는다. 거기에 허브가 없으면 그 군단은 만들지 않고 그렇다고 말하고, 본토의
/// 군단은 계속 받는다.
#[test]
fn a_corps_overseas_gets_no_division_that_could_not_walk_to_it() {
    for hub in [false, true] {
        let (mut world, corps) = split_world(&[&[0, 1], &[5]]);
        for at in [4, 5, 10, 11].into_iter().filter(|_| !hub) {
            world.provinces[at].hub = 0;
        }
        let (home, overseas) = (corps[0], corps[1]);
        let mut game = chosen(world, &corps);
        game.run(600);
        let there = raised_for(&game, Some(overseas));
        assert!(there.iter().all(|left| !left), "{there:?}");
        assert_eq!(there.is_empty(), !hub);
        let here = raised_for(&game, Some(home));
        assert!(here.len() > 3 && here.iter().all(|left| *left), "{here:?}");
        let says = if hub {
            Progress::Working
        } else {
            Progress::NoHub
        };
        assert_eq!(receives(&game, overseas), says);
        assert_eq!(receives(&game, home), Progress::Working);
        assert_eq!(game.progress(Line::Raise), Progress::Working);
    }
}

/// 사단이 두 땅에 나뉜 군단은 더 많이 선 땅에서만 만든다. 만들고 있는 것도 센다.
#[test]
fn a_corps_on_two_lands_gets_its_divisions_where_most_of_it_is() {
    for (troops, left) in [(&[1, 7, 4][..], true), (&[4, 10, 1], false)] {
        let (world, corps) = split_world(&[troops]);
        let mut game = chosen(world, &corps);
        game.run(600);
        let raised = raised_for(&game, Some(corps[0]));
        assert!(
            raised.len() > 3 && raised.iter().all(|&l| l == left),
            "{raised:?}"
        );
    }
}

/// 빈 군단은 큰 허브에서 시작하고, 그 땅이 그 군단의 땅이 된다. 그 허브가 한꺼번에 만들 수 있는 만큼을 넘어도 다른 땅에서
/// 만들지 않는다.
#[test]
fn the_first_division_of_an_empty_corps_decides_where_the_others_are_raised() {
    let (mut world, corps) = split_world(&[&[]]);
    for at in [0, 1, 6, 7, 5, 10, 11] {
        world.provinces[at].hub = 2;
    }
    for at in [5, 10, 11] {
        world.provinces[at].hub = 0;
    }
    let mut game = chosen(world, &corps);
    game.run(600);
    let raised = raised_for(&game, Some(corps[0]));
    assert!(
        raised.len() >= 5 && raised.iter().all(|left| !left),
        "{raised:?}"
    ); // 4의 허브가 레벨 5다
}

/// 맡은 전선이 있으면 사단이 어디 있든 그 전선까지 걸어갈 수 있는 곳에서 만든다.
#[test]
fn a_corps_whose_front_is_overseas_is_raised_there() {
    let (mut world, corps) = split_world(&[&[0, 1, 7]]);
    // 왼쪽의 국경을 없앤다: 적의 땅은 오른쪽에만 닿는다.
    for at in [2, 8] {
        world.terrains[0].passable = true;
        world.initial_control[at] = None;
    }
    let mut game = chosen(world, &corps);
    game.hold_front(corps[0], 3);
    game.run(600);
    let raised = raised_for(&game, Some(corps[0]));
    assert!(
        raised.len() > 3 && raised.iter().all(|left| !left),
        "{raised:?}"
    );
}

/// 맡은 전선이 떨어진 두 땅에 걸치면 군단의 사단이 가장 많이 선 땅에서만 만든다. 적의 땅 하나가 두 땅과 모두 맞닿아 있다. 수가
/// 같으면 번호가 작은 칸이 든 땅이고, 사단이 아직 없으면 첫 사단을 만들게 한 땅이다.
#[test]
fn a_front_on_two_lands_gets_the_divisions_where_the_corps_stands() {
    let scenes: [(&[usize], Option<bool>); 5] = [
        (&[0, 1, 7], Some(true)),
        (&[5, 4, 10], Some(false)),
        (&[1, 4, 10], Some(false)),
        (&[4, 1], Some(true)),
        (&[], None),
    ];
    for (troops, left) in scenes {
        let (world, corps) = split_world(&[troops]);
        let mut game = chosen(world, &corps);
        game.hold_front(corps[0], 2);
        game.run(600);
        let raised = raised_for(&game, Some(corps[0]));
        let left = left.unwrap_or(raised[0]);
        assert!(
            raised.len() > 5 && raised.iter().all(|&l| l == left),
            "{troops:?}: {raised:?}"
        );
    }
}

/// 전선 채우기가 건너편의 빈 칸 둘을 채우려고 둘을 시켜도, 그 사단들이 거기 서기 전까지 군단의 땅은 사단이 선 땅이다. 사단
/// 창설은 거기서만 만든다. 건너편이 번호가 작은 땅이라, 시킨 것까지 세면 둘씩으로 같아져 그쪽이 이긴다.
#[test]
fn what_the_front_line_raises_overseas_does_not_move_the_land_of_the_corps() {
    let (world, corps) = split_world(&[&[4, 10]]);
    let mut game = chosen(world, &corps);
    game.hold_front(corps[0], 2);
    game.turn_on(&[Line::Front, Line::Raise]);
    game.until("the front line raises overseas", 20, |g| {
        !g.auto(Line::Front).is_empty()
    });
    let overseas = |g: &Match| {
        let d = g.state.divisions.iter().filter(|d| d.army.is_some());
        d.filter(|d| d.location.index() % 6 < 2).count()
    };
    let mut raised = 0;
    while overseas(&game) == 0 {
        game.run(1);
        let works = game.auto(Line::Raise);
        let at = works.iter().filter_map(|w| match w.job {
            Job::Raise { at, .. } => Some(at.index() % 6),
            _ => None,
        });
        let at: Vec<_> = at.collect();
        raised = raised.max(at.len());
        assert!(at.iter().all(|&x| x > 3), "{}: {at:?}", game.state.tick);
    }
    assert!(raised > 2, "{raised}");
}

/// 야전군의 전선에서 구간을 받지 못한 군단도 그렇다: 아직 실행하지 않았거나, 실행 중이어도 칸보다 군단이 많을 때다.
#[test]
fn a_corps_without_a_sector_gets_its_divisions_where_it_stands() {
    let scenes: [(bool, &[&[usize]]); 2] = [
        (false, &[&[0, 1], &[4, 10]]),
        (true, &[&[1], &[7], &[0], &[4, 10]]),
    ];
    for (start, troops) in scenes {
        let (world, corps) = split_world(troops);
        let mut game = chosen(world, &corps);
        hold_as_field(&mut game, &corps, p(2));
        let field = game.staff.armies().find(|a| a.field).unwrap().id;
        if !start {
            game.order(Order::Stop { army: field });
        }
        game.run(2);
        let armies = game.staff.armies();
        let sectors: Vec<_> = armies.flat_map(|a| a.sectors.iter().map(|s| s.1)).collect();
        let without = corps.iter().filter(|c| !sectors.contains(c)).count();
        assert_eq!(without, if start { 1 } else { 2 }, "{sectors:?}");
        game.run(600);
        for (&army, at) in corps.iter().zip(troops) {
            let raised = raised_for(&game, Some(army));
            let left = at[0] % 6 < 2;
            assert!(
                raised.len() > 2 && raised.iter().all(|&l| l == left),
                "{start} {army:?}: {raised:?}"
            );
        }
    }
}

/// 받게 한 군단에만 넣는다. 여럿이면 사단이 적은 쪽부터, 군단마다의 수까지다.
#[test]
fn only_the_corps_that_receive_get_divisions() {
    let (world, corps) = split_world(&[&[0], &[1, 7], &[6, 0, 1], &[]]);
    let mut game = chosen(world, &corps[1..3]);
    let mut list = game.list(&[Line::Raise]);
    list.per_corps = Some(4);
    game.give(&list);
    game.run(900);
    let troops: Vec<_> = corps.iter().map(|&c| game.troops(c)).collect();
    assert_eq!(troops, [1, 4, 4, 0]);
    assert_eq!(raised_for(&game, None), []);
    assert_eq!(receives(&game, corps[1]), Progress::Met);
    assert_eq!(game.progress(Line::Raise), Progress::Met);
    // 그만 받게 한 군단의 구성은 더 바뀌지 않는다.
    game.order(Order::Receive {
        army: corps[1],
        on: false,
    });
    list.per_corps = Some(5);
    game.give(&list);
    game.run(400);
    let troops: Vec<_> = corps.iter().map(|&c| game.troops(c)).collect();
    assert_eq!(troops, [1, 4, 5, 0]);
}

/// 왼쪽 땅에만 군단이 있고, 오른쪽 땅에는 작은 공장과 지을 자리가 있는 판([`split_rows`]). `above`면 창설을 생산 시설보다
/// 위에 둔다.
fn overseas_land(above: bool) -> Match {
    overseas(above, &[])
}

/// 적이 `foes`에 선 같은 판.
fn overseas(above: bool, foes: &[usize]) -> Match {
    let (mut world, corps) = split_rows(4, &[&[0, 6]]);
    for &at in foes {
        add_division(&mut world, 1, at, None);
    }
    for (index, province) in world.provinces.iter_mut().enumerate() {
        if index % 6 > 3 {
            (province.hub, province.factory) = (1, 2);
        }
        if index % 6 < 2 {
            province.factory = 1;
        }
    }
    let mut game = chosen(world, &corps);
    let mut list = game.list(&[Line::Stock, Line::Raise, Line::Factories]);
    if above {
        let at = |line| list.lines.iter().position(|l| l.0 == line).unwrap();
        let (raise, factories) = (at(Line::Raise), at(Line::Factories));
        list.lines.swap(raise, factories);
    }
    game.give(&list);
    game
}

/// 군단이 없는 떨어진 땅에서는 사단을 만들지 못한다. 끝없는 창설의 줄이 거기서는 아래의 줄을 막지 않고, 거기 공장이 멈춘 것 때문에
/// 본토가 공장을 그만 짓지도 않는다(이슈 #168).
#[test]
fn a_land_without_a_corps_builds_factories_instead_of_waiting_for_divisions() {
    let levels = |game: &Match, right: bool| -> u32 {
        let provinces = game.state.provinces.iter().enumerate();
        let there = provinces.filter(|(at, p)| p.controller == Some(us()) && (at % 6 > 3) == right);
        there.map(|(_, p)| u32::from(p.factory)).sum()
    };
    for above in [true, false] {
        let mut game = overseas_land(above);
        // 떨어진 땅의 허브는 이미 가득 차 있다.
        let full = game.world().rules.economy.storage(1);
        for at in (0..24).filter(|at| at % 6 > 3) {
            game.state.provinces[at].stock = full;
        }
        assert_eq!([levels(&game, false), levels(&game, true)], [8, 16]);
        game.run(3_000);
        // 적과 맞댄 열에는 짓지 않는다. 다른 열의 네 칸은 끝까지 오른다.
        assert_eq!(levels(&game, true), 48, "{above}");
        // 본토에서는 위의 창설이 남는 것을 다 쓴다. 공장이 위면 본토도 끝까지 짓는다.
        assert_eq!(levels(&game, false), if above { 8 } else { 44 }, "{above}");
        let standing = game.staff.standing(Line::Factories);
        assert_eq!(standing.unreached, above);
        assert!(game.troops(ArmyId(1)) > 4);
        assert!(game.state.factions[0].wasted > 0, "떨어진 땅은 다 지었다");
    }
}

/// 군단이 없는 땅에서는 공장 짓기가 들어오는 것을 그때그때 다 쓴다. 목표 위에 쌓인 것만 세어 벌이면 들어오는 것보다 덜 써,
/// 지을 자리를 두고도 허브가 차서 공장이 선다.
#[test]
fn factories_use_all_that_comes_in_where_nothing_else_does() {
    let (mut world, corps) = split_rows(12, &[&[0, 6]]);
    for (index, province) in world.provinces.iter_mut().enumerate() {
        if index % 6 > 3 {
            let far = index % 6 == 5; // 적과 맞대지 않은 열
            (province.hub, province.factory) = if far { (1, 5) } else { (0, 0) };
        }
    }
    for row in 0..11 {
        add_rail(&mut world, row * 6 + 5, row * 6 + 11, 5);
    }
    let mut game = chosen(world, &corps);
    let list = game.list(&[Line::Stock, Line::Raise, Line::Factories]);
    game.give(&list);
    let rules = game.world().rules.economy.clone();
    for at in (0..72).filter(|at| at % 6 == 5) {
        game.state.provinces[at].stock = rules.storage(1) / 2; // 목표에 딱 찼다
    }
    game.run(48);
    let works = game.auto(Line::Factories).into_iter();
    let there = works.filter(|w| w.job.sites().0.index() % 6 == 5).count();
    let takes = i64::try_from(there).unwrap() * rules.factory_build.pace;
    let made = 12 * rules.factory_output[4];
    assert!(takes >= made, "{there}: {takes} < {made}");
}

/// 그렇게 벌인 공장 일이 곧 다시 멈추지 않는다: 이미 벌인 것이 모두 반나절 동안 받을 만큼 쌓였을 때만 더 벌이고 잇는다.
#[test]
fn factories_that_use_what_comes_in_are_not_paused_again_at_once() {
    let (mut world, corps) = split_rows(8, &[&[0, 6]]);
    for (index, province) in world.provinces.iter_mut().enumerate() {
        match index % 6 {
            0 | 1 => province.factory = 3,
            4 => (province.hub, province.factory) = (0, 1),
            5 => (province.hub, province.factory) = (1, 2),
            _ => {}
        }
    }
    for row in 0..7 {
        add_rail(&mut world, row * 6 + 5, row * 6 + 11, 5);
        add_rail(&mut world, row * 6 + 4, row * 6 + 5, 3);
    }
    let mut game = chosen(world, &corps);
    let mut list = game.list(&[Line::Stock, Line::Raise, Line::Factories]);
    list.stock = 800;
    game.give(&list);
    // 일마다 (멈췄는가, 그렇게 된 틱).
    let mut seen: BTreeMap<WorkId, (bool, u32)> = BTreeMap::new();
    let mut soon = 0;
    for tick in 0..3_000 {
        game.run(1);
        for work in game.auto(Line::Factories) {
            if work.job.sites().0.index() % 6 < 4 {
                continue;
            }
            let last = seen.entry(work.id).or_insert((work.paused(), tick));
            if last.0 != work.paused() {
                soon += u32::from(work.paused() && tick - last.1 < 12);
                *last = (work.paused(), tick);
            }
        }
    }
    assert!(seen.len() > 20, "{}", seen.len());
    assert_eq!(soon, 0);
}

/// 땅이 하나뿐이면, 플레이어가 창설 하나를 취소하거나 만들고 있는 허브를 철거시켜도 끝없는 줄의 아래에는 차례가 오지 않는다.
#[test]
fn in_one_land_nothing_below_the_raising_gets_a_turn_when_a_work_or_the_hub_goes() {
    for raze in [false, true] {
        let (mut world, corps) = rich(3);
        if raze {
            for (_, province) in (0..).zip(&mut world.provinces).filter(|(at, _)| *at != 1) {
                province.hub = 0;
            }
        }
        let mut game = chosen(world, &[corps]);
        let mut list = game.list(&[Line::Raise, Line::Factories]);
        let at = |line| list.lines.iter().position(|l| l.0 == line).unwrap();
        let (raise, factories) = (at(Line::Raise), at(Line::Factories));
        list.lines.swap(raise, factories);
        game.give(&list);
        game.run(20);
        assert!(game.staff.standing(Line::Factories).unreached);
        let running = game.auto(Line::Raise);
        assert!(running.len() > 1);
        game.step(vec![if raze {
            Basic::Demolish {
                facility: Build::Hub,
                provinces: vec![p(1)],
            }
        } else {
            Basic::CancelWorks {
                works: vec![running[0].id],
                by: None,
            }
        }]);
        for _ in 0..8 {
            game.run(6);
            if game.auto(Line::Raise).is_empty() {
                break; // 만들던 것이 끝났다. 이제 쓰는 것이 없다
            }
            assert!(game.staff.standing(Line::Factories).unreached, "{raze}");
            assert!(game.auto(Line::Factories).is_empty(), "{raze}");
        }
    }
}

/// 군단이 있어도, 플레이어가 그 군단의 창설을 취소했으면 그 땅에서는 아래의 줄에 차례가 온다.
#[test]
fn a_land_whose_corps_had_its_divisions_cancelled_builds_factories() {
    let (mut world, corps) = split_rows(4, &[&[0, 6], &[4, 10]]);
    for (index, province) in world.provinces.iter_mut().enumerate() {
        if index % 6 > 3 {
            (province.hub, province.factory) = (1, 2);
        }
    }
    let mut game = chosen(world, &corps);
    let mut list = game.list(&[Line::Stock, Line::Raise, Line::Factories]);
    let at = |line| list.lines.iter().position(|l| l.0 == line).unwrap();
    let (raise, factories) = (at(Line::Raise), at(Line::Factories));
    list.lines.swap(raise, factories);
    game.give(&list);
    let there = |game: &Match| -> Vec<WorkId> {
        let works = game.auto(Line::Raise);
        let right = works.iter().filter(|w| w.job.sites().0.index() % 6 > 3);
        right.map(|w| w.id).collect()
    };
    for _ in 0..600 {
        let works = there(&game);
        if works.is_empty() {
            game.run(1);
        } else {
            game.step(vec![Basic::CancelWorks { works, by: None }]);
        }
    }
    let right = (0..24).filter(|at| at % 6 > 3);
    let levels: u32 = right
        .map(|at| u32::from(game.state.provinces[at].factory))
        .sum();
    assert_eq!(game.staff.given_up(Line::Raise), 1);
    assert!(levels > 16, "{levels}");
}

/// 군단이 있어도, 하나뿐인 허브를 철거하는 땅에서는 사단을 만들지 못한다. 철거를 멈춰 둔 동안에도 아래의 줄에 차례가 온다.
#[test]
fn a_land_whose_only_hub_is_torn_down_builds_factories() {
    let (mut world, corps) = split_rows(4, &[&[0, 6], &[4, 10]]);
    for (index, province) in world.provinces.iter_mut().enumerate() {
        if index % 6 > 3 {
            (province.hub, province.factory) = (if index == 5 { 4 } else { 0 }, 2);
        }
    }
    let mut game = chosen(world, &corps);
    let mut list = game.list(&[Line::Stock, Line::Raise, Line::Factories]);
    let at = |line| list.lines.iter().position(|l| l.0 == line).unwrap();
    let (raise, factories) = (at(Line::Raise), at(Line::Factories));
    list.lines.swap(raise, factories);
    game.give(&list);
    game.step(vec![Basic::Demolish {
        facility: Build::Hub,
        provinces: vec![p(5)],
    }]);
    game.run(1);
    let razing = game.state.factions[0].works.iter();
    let razing = razing.filter(|w| matches!(w.job, Job::Demolish { .. }));
    let works: Vec<WorkId> = razing.map(|w| w.id).collect();
    assert_eq!(works.len(), 1);
    game.step(vec![Basic::PauseWorks {
        works,
        paused: true,
        by: None,
    }]);
    game.run(1_500);
    assert!(game.state.provinces[5].hub > 0);
    let right = (0..24).filter(|at| at % 6 > 3);
    let levels: u32 = right
        .map(|at| u32::from(game.state.provinces[at].factory))
        .sum();
    assert!(levels > 16, "{levels}");
}

/// 하나뿐인 허브에서 싸우는 동안에도 군단의 땅은 그대로다: 떨어진 땅의 줄이 섰다 갔다 하지 않는다.
#[test]
fn a_battle_at_the_hub_of_the_corps_leaves_the_turn_of_the_other_land() {
    let mut game = overseas(true, &[2]);
    for at in (0..24).filter(|at| at % 6 < 2 && *at != 1) {
        game.state.provinces[at].hub = 0;
    }
    game.run(60);
    assert!(!game.staff.standing(Line::Factories).unreached);
    let foe = game
        .state
        .divisions
        .iter()
        .position(|d| d.faction != us())
        .unwrap();
    let mine = game
        .state
        .divisions
        .iter()
        .position(|d| d.faction == us())
        .unwrap();
    let mut fought = 0;
    for _ in 0..60 {
        let full = game.world().unit_types[0].max_strength;
        let org = game.world().unit_types[0].max_org;
        for at in [foe, mine] {
            let d = &mut game.state.divisions[at];
            (d.location, d.strength, d.org, d.retreating) = (p(1), full, org, false);
        }
        game.run(1);
        if View::build(game.world(), &game.state, us()).provinces[1].in_battle {
            fought += 1;
            assert!(!game.staff.standing(Line::Factories).unreached, "{fought}");
        }
    }
    assert!(fought > 40, "{fought}");
}

/// 군단마다의 수를 정한 창설도 같다: 떨어진 땅에서 버리는 것이 본토의 공장 짓기를 멈추지 않는다.
#[test]
fn what_a_land_without_a_corps_wastes_does_not_stop_the_factories_at_home() {
    let mut game = overseas_land(false);
    for at in (0..24).filter(|at| at % 6 > 3) {
        game.state.provinces[at].factory = 10; // 더 지을 것이 없다
        game.state.provinces[at].stock = game.world().rules.economy.storage(1);
    }
    let mut list = game.staff.production().clone();
    list.per_corps = Some(8);
    game.give(&list);
    let home = |game: &Match| -> u32 {
        let cells = (0..24).filter(|at| at % 6 < 2);
        cells
            .map(|at| u32::from(game.state.provinces[at].factory))
            .sum()
    };
    let before = home(&game);
    game.run(1_000);
    assert!(home(&game) > before + 10, "{before} -> {}", home(&game));
}

/// 받는 군단이 없으면 만든 허브에 군단 없이 둔다. 군단의 구성은 바뀌지 않고, 군단마다의 수에 묶이지 않는다.
#[test]
fn with_no_corps_to_receive_them_divisions_stay_in_none() {
    let (world, corps) = split_world(&[&[0], &[4]]);
    let mut game = chosen(world, &[]);
    let mut list = game.list(&[Line::Raise, Line::Factories]);
    let at = |line| list.lines.iter().position(|l| l.0 == line).unwrap();
    let (raise, factories) = (at(Line::Raise), at(Line::Factories));
    list.lines.swap(raise, factories);
    list.per_corps = Some(2);
    game.give(&list);
    game.run(600);
    assert_eq!(corps.iter().map(|&c| game.troops(c)).sum::<usize>(), 2);
    let loose = game.state.divisions.iter().filter(|d| d.army.is_none());
    let loose: Vec<_> = loose.filter(|d| d.faction == us()).collect();
    assert!(loose.len() > 3, "{}", loose.len());
    let hub = |p: ProvinceId| game.state.provinces[p.index()].hub > 0;
    assert!(loose.iter().all(|d| hub(d.location) && d.path.is_empty()));
    assert_eq!(game.progress(Line::Raise), Progress::Working);
    assert!(game.staff.standing(Line::Factories).unreached); // 끝없이 만드는 줄의 아래다

    // 취소하면 더 만들지 않고, 받을 군단을 고르면 거기에 만든다.
    let works: Vec<_> = game.works().iter().map(|w| w.id).collect();
    game.step(vec![Basic::CancelWorks { works, by: None }]);
    let before = raised_for(&game, None).len();
    game.run(300);
    assert_eq!(raised_for(&game, None).len(), before);
    assert_eq!(game.progress(Line::Raise), Progress::GivenUp);
    let army = corps[0];
    game.order(Order::Receive { army, on: true });
    game.run(2);
    assert!(!raised_for(&game, Some(army)).is_empty());

    // 군단의 것을 취소해도 그 군단에는 더 만들지 않고, 받기를 껐다 켜면 잊는다.
    let works: Vec<_> = game.works().iter().map(|w| w.id).collect();
    game.step(vec![Basic::CancelWorks { works, by: None }]);
    game.run(20);
    assert_eq!(receives(&game, army), Progress::GivenUp);
    game.order(Order::Receive { army, on: false });
    game.run(2);
    assert!(raised_for(&game, None).len() > before);
    game.order(Order::Receive { army, on: true });
    game.run(2);
    assert_ne!(receives(&game, army), Progress::GivenUp); // 재고가 모이기를 기다린다
}

/// 전선 채우기는 받는 군단과 상관이 없다.
#[test]
fn the_front_is_filled_with_no_corps_to_receive_divisions() {
    let (world, corps) = split_world(&[&[1]]);
    let mut game = chosen(world, &[]);
    game.hold_front(corps[0], 2);
    fills_all(&mut game, "받는 군단 없음");
}

/// 받는 군단은 저장에 남는다. 없는 군단은 받게 할 수 없다.
#[test]
fn the_corps_that_receive_are_kept_over_a_reload() {
    let (world, corps) = split_world(&[&[0], &[1]]);
    let mut game = chosen(world, &corps);
    game.run(40);
    let before = game.staff.receivers().to_vec();
    assert_eq!(before.len(), 2);
    // 멈춘 판에서 새로고침해도 어떤 형편인지 바로 보인다.
    assert!(before.iter().all(|r| r.progress != Progress::Off));
    game.rejoin(&[]);
    assert_eq!(game.staff.receivers(), before);
    let unknown = Order::Receive {
        army: ArmyId(99),
        on: true,
    };
    assert!(game.staff.order(&unknown).is_err());
}

/// 두 땅에 군단이 하나씩 있다. 왼쪽의 군단에는 사단 하나와 허브 열여섯 곳이, 오른쪽의 군단에는 사단 열다섯이 있다. `hub`이면
/// 오른쪽에도 허브가 하나 있다.
fn lopsided(hub: bool) -> (World, [ArmyId; 2]) {
    let mut world = grid(6, 8, 2, 0);
    world.initial_divisions.clear();
    let corps = ["0", "1"].map(|name| add_army(&mut world, 0, name));
    add_division(&mut world, 0, 0, Some(corps[0]));
    for _ in 0..15 {
        add_division(&mut world, 0, 5, Some(corps[1]));
    }
    for (index, province) in world.provinces.iter_mut().enumerate() {
        let enemy = matches!(index % 6, 2 | 3);
        world.initial_control[index] = Some(FactionId::from_index(usize::from(enemy)));
        let left = index % 6 < 2;
        province.hub = if left || (hub && index == 5) { 5 } else { 0 };
        province.factory = if index == 0 || (hub && index == 5) {
            1
        } else {
            0
        };
    }
    world.initial_stock = 900;
    (world, corps)
}

/// 다른 군단이 한꺼번에 만들 수 있는 자리를 먼저 다 채워도, 허브가 없는 군단은 처음부터 허브가 없다고 말한다. 자리만 기다리는
/// 군단은 기다린다고 한다. 수를 채운 군단만 채웠다고 한다(이슈 #106).
#[test]
fn a_corps_whose_turn_does_not_come_does_not_say_that_it_is_full() {
    let cases = [
        (false, None, Progress::NoHub),
        (false, Some(20), Progress::NoHub),
        (false, Some(15), Progress::Met),
        (true, None, Progress::Crowded),
        (true, Some(20), Progress::Crowded),
        (true, Some(15), Progress::Met),
    ];
    for (hub, per_corps, expected) in cases {
        let (world, [first, second]) = lopsided(hub);
        let mut game = chosen(world, &[first, second]);
        let mut list = game.list(&[Line::Raise]);
        list.per_corps = per_corps;
        game.give(&list);
        let what = format!("허브 {hub}, 목표 {per_corps:?}");
        for tick in 1..=30 {
            game.run(1);
            assert_eq!(receives(&game, second), expected, "{what}, {tick}틱");
        }
        assert_eq!(raised_for(&game, Some(second)), [], "{what}");
        assert_eq!(raised_for(&game, Some(first)).len(), list.works, "{what}");
    }

    // 허브는 있는데 그 땅에 공장도 사단 하나의 값만 한 재고도 없으면, 기다린다고 하지 않는다.
    let (mut world, [first, second]) = lopsided(true);
    world.provinces[5].factory = 0;
    let mut game = chosen(world, &[first, second]);
    for (index, province) in game.state.provinces.iter_mut().enumerate() {
        if index % 6 > 3 {
            province.stock = 0;
        }
    }
    let list = game.list(&[Line::Raise]);
    game.give(&list);
    for tick in 1..=30 {
        game.run(1);
        assert_eq!(receives(&game, second), Progress::Barren, "{tick}틱");
    }

    // 그 땅의 허브가 모두 플레이어가 먼저 모으는 곳이면 그렇다고 말한다.
    let (world, [first, second]) = lopsided(true);
    let mut game = chosen(world, &[first, second]);
    for at in (0..game.state.provinces.len()).filter(|at| at % 6 > 3) {
        let (province, on) = (p(at), true);
        game.order(Order::Rally { province, on });
    }
    let list = game.list(&[Line::Raise]);
    game.give(&list);
    for tick in 1..=30 {
        game.run(1);
        assert_eq!(receives(&game, second), Progress::Gathering, "{tick}틱");
    }
}

// ---- 군단의 해체 ----

fn army(game: &mut Match, id: ArmyId) -> staff::Army {
    game.staff.armies().find(|a| a.id == id).unwrap().clone()
}

/// 해체한 군단의 작전과 야전군의 소속, 새 사단 받기, 회복 먼저가 모두 없어진다. 그 구간은 남은 군단이 맡는다. 사단은 군단 없이
/// 선다.
#[test]
fn a_dissolved_corps_leaves_its_field_army_and_all_that_was_set_for_it() {
    let (mut game, corps) = split(&[&[1, 7], &[4, 10]]);
    let (kept, gone) = (corps[0], corps[1]);
    hold_as_field(&mut game, &corps, p(2));
    for army in [kept, gone] {
        game.order(Order::Receive { army, on: true });
        game.order(Order::Favor { army, on: true });
    }
    game.run(10);
    let field = game.staff.armies().find(|a| a.field).unwrap().clone();
    let sectors: BTreeSet<_> = field.sectors.iter().map(|s| s.1).collect();
    assert_eq!(sectors, BTreeSet::from([kept, gone]));

    game.order(Order::DissolveCorps {
        army: gone.since(0),
    });
    // 서버가 해체하기 전이라도 계획에는 바로 보인다. 판이 멈춰 있을 수 있다.
    assert!(game.staff.armies().all(|a| a.id != gone));
    let waiting = game.staff.armies().find(|a| a.field).unwrap().clone();
    assert!(waiting.sectors.iter().all(|s| s.1 == kept));
    let receivers: Vec<_> = game.staff.receivers().iter().map(|r| r.army).collect();
    assert_eq!((receivers, game.staff.favored()), (vec![kept], &[kept][..]));
    game.run(10);
    assert_eq!(game.troops(gone), 0);
    assert!(game.state.armies.iter().all(|a| a.vacant == (a.id == gone)));
    let field = game.staff.armies().find(|a| a.field).unwrap().clone();
    assert!(field.running && field.sectors.iter().all(|s| s.1 == kept));
    let receivers: Vec<_> = game.staff.receivers().iter().map(|r| r.army).collect();
    assert_eq!((receivers, game.staff.favored()), (vec![kept], &[kept][..]));
    let loose: Vec<_> = game
        .staff
        .divisions()
        .iter()
        .filter(|d| d.corps.is_none())
        .collect();
    assert_eq!(loose.len(), 2);
    assert!(loose.iter().all(|d| d.post.is_none() && d.path.is_empty()));
    // 야전군의 마지막 군단을 해체해도 된다. 야전군은 남는다.
    game.order(Order::DissolveCorps {
        army: kept.since(0),
    });
    game.run(10);
    assert_eq!(
        game.staff.armies().map(|a| a.field).collect::<Vec<_>>(),
        [true]
    );
    let unknown = Order::DissolveCorps {
        army: kept.since(0),
    };
    assert!(game.staff.order(&unknown).is_err());
    let field = Order::DissolveCorps {
        army: field.id.since(0),
    };
    assert!(game.staff.order(&field).is_err());
}

/// 해체한 번호로 새로 생긴 군단은 앞의 군단이 하던 것을 잇지 않는다. 멈춰 둔 동안 둘을 함께 시켜 한 틱에 적용돼도, 보지 못한
/// 사이에 그랬어도 그렇다.
#[test]
fn a_new_corps_of_the_same_number_has_nothing_of_the_old_one() {
    for seen in [true, false] {
        let (mut game, corps) = split(&[&[1, 7], &[4, 10]]);
        let old = corps[0];
        game.hold_front(old, 2);
        let army = old;
        game.order(Order::Receive { army, on: true });
        game.order(Order::Favor { army, on: true });
        game.run(5);
        assert!(self::army(&mut game, old).running);
        let first = game.state.divisions[0].id;
        if seen {
            game.order(Order::DissolveCorps { army: old.since(0) });
            game.order(Order::Assign {
                divisions: vec![first],
                to: Membership::New,
            });
            game.run(1);
        } else {
            // 다른 브라우저에서 했고, 이 참모는 그 앞의 기억을 되읽는다.
            let saved = game.plans();
            let again = Basic::Assign {
                divisions: vec![first],
                to: Membership::New,
            };
            game.step(vec![Basic::DissolveCorps { army: old.since(0) }, again]);
            game.come_back(&saved, &[]);
        }
        let d = game.state.divisions[0].clone();
        assert_eq!(d.army, Some(old), "새 군단이 그 번호를 받았다");
        let new = self::army(&mut game, old);
        assert!(!new.running && new.queue.is_empty(), "{new:?}");
        assert!(game.staff.receivers().is_empty() && game.staff.favored().is_empty());
        game.run(5);
        let others = game.state.divisions.iter().filter(|d| d.army.is_none());
        assert_eq!(others.count(), 1);
    }
}

/// 걷던 사단은 군단 없이도 끝까지 걷는다. 다른 브라우저에서 해체했어도, 같은 틱에 그 번호의 새 군단에 들어가도 그렇다.
#[test]
fn divisions_on_the_march_go_on_after_their_corps_is_dissolved() {
    for case in 0..3 {
        let (mut game, corps) = split(&[&[1, 1], &[4]]);
        let army = corps[0];
        let destination = p(5);
        game.order(Order::MoveArmy { army, destination });
        game.run(3);
        let paths = |g: &Match| -> Vec<_> {
            let d = g.state.divisions.iter().take(2);
            d.map(|d| (d.path.back().copied(), d.progress > 0))
                .collect()
        };
        assert_eq!(paths(&game), [(Some(p(5)), true); 2]);
        let gone = Basic::DissolveCorps {
            army: army.since(0),
        };
        let first = game.state.divisions[0].id;
        match case {
            0 => {
                game.order(Order::DissolveCorps {
                    army: army.since(0),
                });
                game.run(1);
            }
            1 => game.step(vec![gone]),
            _ => {
                let to = Membership::New;
                let divisions = vec![first];
                game.step(vec![gone, Basic::Assign { divisions, to }]);
            }
        }
        assert_eq!(game.state.divisions[1].army, None);
        assert_eq!(paths(&game), [(Some(p(5)), true); 2], "{case}");
        game.until("they arrive", 400, |g| {
            g.state.divisions.iter().take(2).all(|d| d.location == p(5))
        });
        game.run(20);
        assert!(
            game.state
                .divisions
                .iter()
                .take(2)
                .all(|d| d.location == p(5))
        );
    }
}

/// 보지 못한 사이에 없어진 군단도 야전군에서 빠진다.
#[test]
fn a_corps_dissolved_out_of_sight_is_gone_from_its_field_army() {
    let (mut game, corps) = split(&[&[1, 7], &[4, 10]]);
    hold_as_field(&mut game, &corps, p(2));
    game.run(5);
    let saved = game.plans();
    game.step(vec![Basic::DissolveCorps {
        army: corps[1].since(0),
    }]);
    game.come_back(&saved, &[]);
    let field = game.staff.armies().find(|a| a.field).unwrap().clone();
    assert!(field.sectors.iter().all(|s| s.1 == corps[0]), "{field:?}");
}

/// 만들고 있던 사단은 목록의 일로 남아 군단 없이 나온다. 목록은 그 군단에 더 만들지 않고, 플레이어가 손댄 것으로 보지 않는다.
#[test]
fn what_is_raised_for_a_dissolved_corps_is_still_the_work_of_the_list() {
    let (world, corps) = split_world(&[&[0], &[1]]);
    let mut game = chosen(world, &corps);
    game.until("it raises for both", 20, |g| {
        corps.iter().all(|&c| !raised_for(g, Some(c)).is_empty())
    });
    game.run(2);
    let before: Vec<_> = game.auto(Line::Raise).iter().map(|w| w.id).collect();
    game.order(Order::DissolveCorps {
        army: corps[0].since(0),
    });
    game.run(2);
    let now: Vec<_> = game.auto(Line::Raise).iter().map(|w| w.id).collect();
    assert!(
        before.iter().all(|id| now.contains(id)),
        "{before:?} {now:?}"
    );
    let loose = game
        .works()
        .iter()
        .filter(|w| matches!(w.job, Job::Raise { army: None, .. }));
    assert!(loose.count() > 0);
    let (asked, had) = (
        raised_for(&game, Some(corps[0])).len(),
        game.state.divisions.len(),
    );
    game.run(300);
    assert_eq!(raised_for(&game, Some(corps[0])).len(), asked);
    assert!(game.state.divisions.len() > had);
    assert!(
        game.state
            .divisions
            .iter()
            .any(|d| d.army.is_none() && d.faction == us() && d.id.0 > 2)
    );
    assert_eq!(game.staff.given_up(Line::Raise), 0);
}

/// 군단이 아홉이면 하나를 해체해야 새로 만들 수 있다. 해체하라고 한 것이 서버에 닿기 전이라도 된다.
#[test]
fn a_tenth_corps_needs_one_to_be_dissolved() {
    let (world, corps) = split_world(&[&[0], &[0], &[0], &[0], &[0], &[0], &[0], &[0], &[0, 1]]);
    let mut game = Match::new(world);
    let last = game.state.divisions.last().unwrap().id;
    let new = Order::Assign {
        divisions: vec![last],
        to: Membership::New,
    };
    assert!(game.staff.order(&new).is_err());
    game.order(Order::DissolveCorps {
        army: corps[4].since(0),
    });
    game.order(new);
    game.run(1);
    assert_eq!(game.state.divisions.last().unwrap().army, Some(corps[4]));
}

/// 군단이 없어지는 길.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Leaving {
    /// 작전을 먼저 취소하고 해체한다. 나머지는 이것과 같아야 한다.
    CancelledFirst,
    Direct,
    /// 다른 브라우저에서 해체했다.
    Elsewhere,
    /// 해체를 서버가 접수한 채로 다시 접속한다.
    Waiting,
    /// 같은데, 서버에 닿은 것이 해체뿐이다. 맡아 둔 계획은 그 앞의 것이다.
    WaitingAlone,
}

const LEAVING: [Leaving; 5] = [
    Leaving::CancelledFirst,
    Leaving::Direct,
    Leaving::Elsewhere,
    Leaving::Waiting,
    Leaving::WaitingAlone,
];

/// 군단 `gone`을 해체하고, 남은 사단을 후방인 0번 칸으로 보낸다.
fn dissolve_and_clear(game: &mut Match, gone: ArmyId, how: Leaving) {
    let left = game.state.divisions.iter();
    let left: Vec<_> = left.filter(|d| d.army == Some(gone)).collect();
    let left: Vec<_> = left.into_iter().map(|d| d.id).collect();
    let army = gone.since(0);
    if how == Leaving::CancelledFirst {
        game.order(Order::Cancel { army: gone });
    }
    match how {
        Leaving::Elsewhere => game.step(vec![Basic::DissolveCorps { army }]),
        Leaving::Waiting => {
            game.order(Order::DissolveCorps { army });
            let accepted = game.staff.commands();
            game.rejoin(&accepted);
            game.step(accepted);
        }
        Leaving::WaitingAlone => {
            let before = game.plans();
            let accepted = vec![Basic::DissolveCorps { army }];
            game.come_back(&before, &accepted);
            game.step(accepted);
        }
        Leaving::CancelledFirst | Leaving::Direct => {
            game.order(Order::DissolveCorps { army });
            game.run(1);
        }
    }
    for division in left {
        let destination = p(0);
        game.order(Order::Move {
            division,
            destination,
        });
    }
}

/// 군단의 사단들이 선 칸. 번호 순이다.
fn stands(game: &Match, army: ArmyId) -> Vec<ProvinceId> {
    let of = game.state.divisions.iter();
    let of = of.filter(|d| d.army == Some(army));
    let mut at: Vec<_> = of.map(|d| d.location).collect();
    at.sort_unstable();
    at
}

/// 같은 전선을 맡은 군단 하나가 없어져도, 남은 군단은 처음부터 그 칸까지 맡고 있었다. 그래서 전선 채우기는 사단을 더 만들지
/// 않는다. 어떻게 해체했든 작전을 먼저 취소한 것과 같다(이슈 #103).
#[test]
fn the_corps_that_stays_holds_the_whole_front_when_another_is_dissolved() {
    for how in LEAVING {
        for fill in [false, true] {
            let (mut game, corps) = split(&[&[1, 1], &[7, 7]]);
            for &army in &corps {
                game.hold_front(army, 0);
            }
            if fill {
                game.turn_on(&[Line::Front]);
            }
            game.run(5);
            dissolve_and_clear(&mut game, corps[1], how);
            game.run(150);
            let what = format!("{how:?}, 전선 채우기 {fill}");
            assert_eq!(stands(&game, corps[0]), [p(1), p(7)], "{what}");
            assert_eq!(raised_at(&game), [], "{what}");
            let left = army(&mut game, corps[0]);
            assert!(left.running && left.wait.is_none(), "{what}: {left:?}");
        }
    }
}

/// 야전군 안의 군단 하나가 없어져도 같다. 남은 군단이 구간을 모두 맡고, 전선 채우기는 더 만들지 않는다.
#[test]
fn the_corps_that_stays_takes_over_the_sector_of_a_dissolved_one() {
    for how in LEAVING {
        let (mut game, corps) = split(&[&[1, 1], &[7, 7]]);
        hold_as_field(&mut game, &corps, p(0));
        game.turn_on(&[Line::Front]);
        game.run(5);
        dissolve_and_clear(&mut game, corps[1], how);
        game.run(150);
        assert_eq!(stands(&game, corps[0]), [p(1), p(7)], "{how:?}");
        assert_eq!(raised_at(&game), [], "{how:?}");
    }
}

/// 야전군의 마지막 군단이 없어져도, 같은 전선을 따로 맡은 군단은 처음부터 그 전선 전체에 서 있다.
#[test]
fn a_front_is_still_whole_when_a_field_army_beside_it_is_left_without_corps() {
    for how in LEAVING {
        if how == Leaving::CancelledFirst {
            continue; // 작전은 야전군의 것이다
        }
        let (mut game, corps) = split(&[&[1, 1], &[7, 7]]);
        game.hold_front(corps[0], 0);
        hold_as_field(&mut game, &corps[1..], p(0));
        game.turn_on(&[Line::Front]);
        game.run(5);
        dissolve_and_clear(&mut game, corps[1], how);
        game.run(150);
        assert_eq!(stands(&game, corps[0]), [p(1), p(7)], "{how:?}");
        assert_eq!(raised_at(&game), [], "{how:?}");
    }
}

/// 겹치지 않는 전선은 다시 나누지 않는다. 한 칸에 겹쳐 선 사단들도 그대로다.
#[test]
fn a_front_apart_from_that_of_a_dissolved_corps_stays_as_it_is() {
    for how in LEAVING {
        // 오른쪽 땅의 군단은 네 사단이 두 칸을 지키다가, 하나를 잃어 둘과 하나가 된다.
        let (mut game, corps) = split(&[&[4, 4, 10, 10], &[7, 7]]);
        game.hold_front(corps[0], 5);
        game.hold_front(corps[1], 0);
        game.run(5);
        let posts = |g: &mut Match| -> Vec<_> {
            let all = g.staff.divisions().iter();
            let own = all.filter(|d| d.corps == Some(corps[0]));
            own.map(|d| (d.id, d.post, d.path.clone())).collect()
        };
        let before = posts(&mut game);
        dissolve_and_clear(&mut game, corps[1], how);
        for _ in 0..30 {
            game.run(1);
            assert_eq!(posts(&mut game), before, "{how:?}");
        }
    }
}

/// 거부된 해체를 볼 군단에 걸어 둔 것.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Set {
    /// 군단을 멀리 보냈다.
    Rally,
    /// 다른 군단과 같은 전선을 맡겼다.
    Front,
    /// 야전군에 넣고, 야전군의 전선에서 구간을 손으로 정했다.
    Sector,
}

/// 왼쪽 땅에 군단 둘. 둘째에 `set`을 걸고 새 사단 받기와 회복 먼저를 켰다.
fn with_plans(set: Set) -> (Match, [ArmyId; 2]) {
    let start = if set == Set::Rally { 0 } else { 7 };
    let (world, corps) = split_world(&[&[1, 1], &[start, start]]);
    let [first, second] = corps[..] else {
        panic!("군단은 둘이다")
    };
    let mut game = chosen(world, &[second]);
    let (army, on) = (second, true);
    game.order(Order::Favor { army, on });
    match set {
        Set::Rally => {
            game.hold_front(first, 0);
            let destination = p(6);
            game.order(Order::MoveArmy { army, destination });
        }
        Set::Front => {
            game.hold_front(first, 0);
            game.hold_front(second, 0);
        }
        Set::Sector => {
            hold_as_field(&mut game, &corps, p(0));
            let field = army_of_field(&mut game);
            game.order(Order::AssignSector {
                army: field,
                province: p(7),
                corps: Some(second),
            });
        }
    }
    (game, [first, second])
}

fn army_of_field(game: &mut Match) -> ArmyId {
    game.staff.armies().find(|a| a.field).unwrap().id
}

/// 해체를 뺀 나머지 명령. 서버가 해체만 거부했다.
fn without_dissolving(orders: Vec<Basic>) -> Vec<Basic> {
    let kept = |o: &Basic| !matches!(o, Basic::DissolveCorps { .. });
    let all = orders.len();
    let orders: Vec<_> = orders.into_iter().filter(kept).collect();
    assert_eq!(orders.len() + 1, all, "해체는 한 번 나간다");
    orders
}

/// 참모가 화면에 보이는 것과 맡기는 것. 맡기는 것 가운데 이미 낸 이동의 기록(`waiting`)은 뺀다: 해체하라고 하면서 낸 이동도 서버에
/// 닿았으므로 다르다.
fn shown(game: &mut Match) -> String {
    let armies: Vec<_> = game.staff.armies().cloned().collect();
    let divisions = game.staff.divisions().to_vec();
    let receivers = game.staff.receivers().to_vec();
    let (favored, plans) = (game.staff.favored().to_vec(), game.plans());
    let plans = format!("{plans:#?}");
    let (decided, rest) = plans.split_once("\n    waiting: ").unwrap();
    let (_, wishes) = rest.split_once("\n    wishes: ").unwrap();
    format!("{armies:#?} {divisions:#?} {receivers:?} {favored:?} {decided} {wishes}")
}

/// 두 참모가 같은 것을 보이고 맡긴다. 다르면 처음 다른 줄을 적는다.
fn same(a: &mut Match, b: &mut Match, what: &str) {
    let (a, b) = (shown(a), shown(b));
    for (n, (x, y)) in a.lines().zip(b.lines()).enumerate() {
        assert_eq!(x, y, "{what}: {n}째 줄");
    }
    assert_eq!(a.len(), b.len(), "{what}");
}

/// 서버가 해체를 거부하면 해체하라고 하지 않은 것과 같다: 군단의 작전, 사단의 자리, 새 사단 받기, 회복 먼저가 거부됐다는 말을 들은
/// 때부터 그대로다. 그사이 다른 군단과 사단에 내린 명령은 남는다(이슈 #104).
#[test]
fn a_corps_the_server_would_not_dissolve_goes_on_as_if_nobody_had_asked() {
    for set in [Set::Rally, Set::Front, Set::Sector] {
        // 0이면 군단을 만든 틱에, 판이 멈춘 채로 시킨 것까지 아직 서버에 닿지 않았다.
        for ticks in [0, 3, 40] {
            let (mut game, [first, second]) = with_plans(set);
            let (mut control, _) = with_plans(set);
            for g in [&mut game, &mut control] {
                g.run(ticks);
            }
            let army = second.since(0);
            game.order(Order::DissolveCorps { army });
            // 해체하라고 한 군단에는 답이 오기 전까지 더 명령하지 못한다.
            let cancel = Order::Cancel { army: second };
            assert!(game.staff.order(&cancel).is_err());
            let given = without_dissolving(game.staff.commands());
            let division = game.state.divisions[0].id;
            for g in [&mut game, &mut control] {
                let army = first;
                g.order(Order::Receive { army, on: true });
                g.order(Order::Move {
                    division,
                    destination: p(0),
                });
            }
            let refused = Basic::DissolveCorps { army };
            game.order(Order::Dropped(refused));
            let what = format!("{set:?}, {ticks}틱");
            same(&mut game, &mut control, &what);
            game.step(given);
            control.step(Vec::new());
            for tick in 0..100 {
                assert_eq!(game.state, control.state, "{what}, {tick}");
                same(&mut game, &mut control, &format!("{what}, {tick}"));
                game.run(1);
                control.run(1);
            }
            game.order(cancel);
        }
    }
}

/// 거부됐다는 말이 다음 뷰보다 늦게 와도, 끝내 오지 않아도 군단에 걸어 둔 것은 남는다. 거부된 채로 다시 접속해도 그렇다.
#[test]
fn a_corps_that_is_still_there_keeps_its_plans_whatever_was_heard() {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Heard {
        Late,
        Never,
        /// 듣기 전에 끊겼다. 서버에는 해체하라고 한 뒤의 계획이 있다.
        CutOff,
    }
    for set in [Set::Rally, Set::Front, Set::Sector] {
        for heard in [Heard::Late, Heard::Never, Heard::CutOff] {
            let (mut game, [_, second]) = with_plans(set);
            game.run(3);
            let plan = |g: &mut Match| {
                let army = army(g, second);
                let field = g.staff.armies().find(|a| a.field).cloned();
                let pins = field.map(|f| f.pins);
                let (receivers, favored) = (g.staff.receivers().len(), g.staff.favored().len());
                let orders = (army.queue, army.running, army.destination, army.parent);
                (orders, pins, receivers, favored)
            };
            let before = plan(&mut game);
            let army = second.since(0);
            game.order(Order::DissolveCorps { army });
            let given = without_dissolving(game.staff.commands());
            if heard == Heard::CutOff {
                game.rejoin(&given);
            }
            game.step(given);
            let what = format!("{set:?}, {heard:?}");
            assert_eq!(plan(&mut game), before, "{what}");
            if heard == Heard::Late {
                game.order(Order::Dropped(Basic::DissolveCorps { army }));
            }
            game.run(5);
            assert_eq!(plan(&mut game), before, "{what}");
            game.run(150);
            match set {
                Set::Rally => {
                    // 그사이에 새로 만든 사단은 군단이 다 모인 뒤에 나온다.
                    let there = stands(&game, second).into_iter().filter(|&at| at == p(6));
                    assert_eq!(there.count(), 2, "{what}");
                }
                Set::Front | Set::Sector => {
                    let all: BTreeSet<_> =
                        game.state.divisions.iter().map(|d| d.location).collect();
                    assert!(
                        all.contains(&p(1)) && all.contains(&p(7)),
                        "{what}: {all:?}"
                    );
                }
            }
        }
    }
}

/// 사단마다 맡은 칸.
fn posts_of(game: &mut Match, army: ArmyId) -> Vec<(sim::DivisionId, Option<ProvinceId>)> {
    let own = game.staff.divisions().iter();
    let own = own.filter(|d| d.corps == Some(army));
    own.map(|d| (d.id, d.post)).collect()
}

/// 야전군의 군단이 해체돼도, 같은 칸을 맡은 야전군 밖의 군단은 자리를 바꾸지 않는다. 어떻게 해체했든, 그사이에 끊겼든 같다.
#[test]
fn a_corps_beside_a_field_army_stays_when_one_of_the_field_is_dissolved() {
    let cases: [(usize, [&[usize]; 3]); 2] = [
        (2, [&[1, 1], &[7, 7], &[]]),
        (6, [&[1, 1, 13, 31], &[7, 7, 13, 19], &[25]]),
    ];
    for (rows, corps) in cases {
        for how in LEAVING {
            if how == Leaving::CancelledFirst {
                continue; // 야전군의 작전은 그대로다
            }
            let (world, corps) = split_rows(rows, &corps);
            let mut game = Match::new(world);
            game.hold_front(corps[0], 0);
            hold_as_field(&mut game, &corps[1..], p(0));
            game.run(5);
            let before = posts_of(&mut game, corps[0]);
            dissolve_and_clear(&mut game, corps[1], how);
            for tick in 0..100 {
                game.run(1);
                let now = posts_of(&mut game, corps[0]);
                assert_eq!(now, before, "{rows}줄, {how:?}, {tick}");
            }
        }
    }
}

/// 해체가 거부된 것을 듣기 전에 끊겨도, 같은 전선을 맡은 군단은 해체하라고 한 때에도 돌아온 뒤에도 움직이지 않는다. 아무 명령도
/// 없었던 판과 틱마다 같다.
#[test]
fn a_dissolution_nobody_heard_refused_moves_no_corps_on_the_same_front() {
    let begin = || {
        let (world, corps) = split_rows(4, &[&[1, 7], &[13, 19]]);
        let mut game = Match::new(world);
        for &army in &corps {
            game.hold_front(army, 0);
        }
        game.run(5);
        (game, corps)
    };
    let ((mut game, corps), (mut control, _)) = (begin(), begin());
    let army = corps[1].since(0);
    game.order(Order::DissolveCorps { army });
    let given = without_dissolving(game.staff.commands());
    game.rejoin(&given);
    game.step(given);
    control.run(1);
    for tick in 0..200 {
        let of = |g: &Match| -> Vec<_> {
            let all = g.state.divisions.iter();
            all.filter(|d| d.army == Some(corps[0])).cloned().collect()
        };
        assert_eq!(of(&game), of(&control), "{tick}");
        game.run(1);
        control.run(1);
    }
}

/// 야전군이 지역 점령을 맡았을 때도 같다. 접수됐으면 남은 군단이 모두 맡고, 거부됐으면 둘이 나눠 맡아, 어느 쪽이든 다 차지한다.
#[test]
fn a_field_army_goes_on_to_occupy_after_joining_again_whatever_became_of_the_dissolution() {
    for refused in [false, true] {
        let (world, corps) = split_rows(4, &[&[1, 1, 7, 7], &[13, 13, 19, 19]]);
        let mut game = Match::new(world);
        game.order(Order::CreateField { army: corps[0] });
        let field = army_of_field(&mut game);
        game.order(Order::AttachCorps {
            army: corps[1],
            field: Some(field),
        });
        let targets = [2, 8, 14, 20].map(p);
        game.order(Order::Queue {
            army: field,
            order_id: 1,
            task: Task::Occupy(targets.to_vec()),
        });
        game.order(Order::Start { army: field });
        game.run(2);
        let before = game.plans();
        let army = corps[1].since(0);
        game.order(Order::DissolveCorps { army });
        if refused {
            let given = without_dissolving(game.staff.commands());
            game.rejoin(&given);
            game.step(given);
        } else {
            let accepted = vec![Basic::DissolveCorps { army }];
            game.come_back(&before, &accepted);
            game.step(accepted);
        }
        game.run(600);
        let ours = targets.map(|at| game.state.provinces[at.index()].controller == Some(us()));
        assert_eq!(ours, [true; 4], "거부됨 {refused}");
    }
}

/// 지역 점령을 맡아 지키던 야전군도, 거부를 듣지 못하고 다시 접속하면 네 칸을 도로 나눠 선다.
#[test]
fn a_field_army_holding_an_area_shares_it_again_after_a_refusal_nobody_heard() {
    let (world, corps) = split_rows(4, &[&[1, 7], &[13, 19]]);
    let mut game = Match::new(world);
    game.order(Order::CreateField { army: corps[0] });
    let field = army_of_field(&mut game);
    game.order(Order::AttachCorps {
        army: corps[1],
        field: Some(field),
    });
    let area = [1, 7, 13, 19].map(p);
    game.order(Order::Queue {
        army: field,
        order_id: 1,
        task: Task::Occupy(area.to_vec()),
    });
    game.order(Order::Start { army: field });
    game.run(5);
    let army = corps[1].since(0);
    game.order(Order::DissolveCorps { army });
    let given = without_dissolving(game.staff.commands());
    assert!(given.iter().any(|o| matches!(o, Basic::March { .. })));
    game.rejoin(&given);
    game.step(given);
    game.run(200);
    let all: BTreeSet<_> = corps.iter().flat_map(|&a| stands(&game, a)).collect();
    assert_eq!(all, area.into());
}

/// 모이라고 하자마자 해체하라고 하면 참모는 아직 나서지 않은 사단들을 세운다. 해체가 거부된 것을 듣지 못하고 다시 접속해도, 그
/// 사단들을 적지 앞에서 쉬던 것으로 알고 이웃 나라의 칸으로 보내지 않는다.
#[test]
fn a_corps_told_to_gather_and_to_dissolve_at_once_keeps_to_its_own_land() {
    // 다시 접속했을 때 서버가 어디까지 했는가.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Met {
        Waiting,
        Applied,
        Nothing,
    }
    for met in [Met::Waiting, Met::Applied, Met::Nothing] {
        // 0틱은 판이 막 시작됐을 때다. `sent`면 이동이 나간 뒤에 해체를 시켰다: 멈춘 판이거나, 같은 틱 안이다.
        for (ticks, sent) in [(0, false), (0, true), (5, false), (5, true)] {
            let what = format!("{met:?}, {ticks}틱, 이동이 나감 {sent}");
            let (world, corps) = split_rows(6, &[&[1, 1, 7]]);
            let mut game = Match::new(world);
            game.run(ticks);
            let (army, destination) = (corps[0], p(31));
            game.order(Order::MoveArmy { army, destination });
            let mut given = if sent { game.staff.commands() } else { vec![] };
            let army = corps[0].since(0);
            game.order(Order::DissolveCorps { army });
            given.extend(without_dissolving(game.staff.commands()));
            let plans = game.plans();
            match met {
                Met::Waiting => {
                    game.come_back(&plans, &given);
                    game.step(given);
                }
                Met::Applied => {
                    game.step(given);
                    game.come_back(&plans, &[]);
                }
                Met::Nothing => game.come_back(&plans, &[]),
            }
            let ours = |g: &Match| {
                let own = g.state.provinces.iter();
                own.filter(|p| p.controller == Some(us())).count()
            };
            let before = ours(&game);
            for tick in 0..150 {
                game.run(1);
                for d in game.state.divisions.iter().filter(|d| d.faction == us()) {
                    let abroad = |at: &ProvinceId| matches!(at.index() % 6, 2 | 3);
                    let way = d.path.iter().chain([&d.location]);
                    assert_eq!(way.copied().find(|at| abroad(at)), None, "{what}, {tick}");
                }
            }
            assert_eq!(ours(&game), before, "{what}");
            assert_eq!(stands(&game, corps[0]), [destination; 3], "{what}");
        }
    }
}

/// 적지를 지나 모이다가 밀려난 사단은 적지 앞에서 회복을 기다린다. 해체가 거부된 것을 듣지 못하고 다시 접속해도, 덜 회복한 채로
/// 나서지 않는다.
#[test]
fn a_division_resting_before_enemy_land_goes_on_resting_after_a_refusal_nobody_heard() {
    let mut left = Vec::new();
    for heard in [true, false] {
        let (mut world, corps) = split_rows(2, &[&[1]]);
        for at in [2, 8].repeat(3) {
            add_division(&mut world, 1, at, None);
        }
        let mut game = Match::new(world);
        let (army, destination) = (corps[0], p(4));
        game.order(Order::MoveArmy { army, destination });
        let resting = (0..200).any(|_| {
            game.run(1);
            let (seen, own) = (&game.state.divisions[0], &game.staff.divisions()[0]);
            own.assignment == Assignment::Recovering && !seen.retreating && seen.path.is_empty()
        });
        assert!(resting);
        let army = corps[0].since(0);
        game.order(Order::DissolveCorps { army });
        let given = without_dissolving(game.staff.commands());
        if heard {
            game.order(Order::Dropped(Basic::DissolveCorps { army }));
        } else {
            game.rejoin(&given);
        }
        game.step(given);
        let rested = (0..500).find(|_| {
            game.run(1);
            !game.state.divisions[0].path.is_empty()
        });
        left.push((rested.unwrap(), game.state.divisions[0].org));
    }
    assert!(left[0].0 > 20, "{left:?}"); // 들었을 때는 쉬고 나선다
    assert_eq!(left[0], left[1]);
}

/// 야전군의 군단을 해체하라고 한 것이 거부됐는데 듣지 못하고 다시 접속하면, 야전군은 구간을 도로 나눈다. 같은 전선을 맡은
/// 야전군 밖의 군단은 그동안에도 뒤에도 그대로다.
#[test]
fn a_refusal_nobody_heard_divides_the_field_army_again_and_leaves_the_corps_beside_it() {
    let cases: [(u64, [&[usize]; 3]); 2] = [
        (3, [&[13, 1], &[7, 19, 19, 7], &[31]]),
        (30, [&[13, 19], &[31, 1], &[7, 19]]),
    ];
    let mut marched = false;
    for (ticks, at) in cases {
        let (world, corps) = split_rows(6, &at);
        let mut game = Match::new(world);
        game.hold_front(corps[0], 0);
        hold_as_field(&mut game, &corps[1..], p(0));
        game.run(ticks);
        let before = posts_of(&mut game, corps[0]);
        let army = corps[1].since(0);
        game.order(Order::DissolveCorps { army });
        let given = without_dissolving(game.staff.commands());
        marched |= given.iter().any(|o| matches!(o, Basic::March { .. }));
        game.rejoin(&given);
        game.step(given);
        for tick in 0..200 {
            game.run(1);
            assert_eq!(posts_of(&mut game, corps[0]), before, "{at:?}, {tick}");
        }
        let own = [stands(&game, corps[1]), stands(&game, corps[2])].concat();
        let held: BTreeSet<_> = own.iter().collect();
        assert_eq!(held.len(), own.len(), "{at:?}: {own:?}");
    }
    assert!(marched, "남은 군단이 걷기 시작한 뒤라야 한다");
}

/// 해체를 접수시킨 채 다시 접속해도, 남은 사단들은 끊기지 않았을 때와 같은 자리로 간다.
#[test]
fn a_page_that_joins_again_while_a_corps_dissolves_gives_out_the_same_posts() {
    let begin = || {
        let (world, corps) = split_rows(4, &[&[1, 7], &[13, 19]]);
        let mut game = Match::new(world);
        for &army in &corps {
            game.hold_front(army, 0);
        }
        game.run(5);
        let army = corps[1].since(0);
        game.order(Order::DissolveCorps { army });
        game
    };
    let (mut stayed, mut away) = (begin(), begin());
    let given = away.staff.commands();
    away.rejoin(&given);
    away.step(given);
    stayed.run(1);
    for tick in 0..100 {
        assert_eq!(away.state.divisions, stayed.state.divisions, "{tick}");
        away.run(1);
        stayed.run(1);
    }
}

/// 해체를 기다리는 군단의 사단에 따로 내린 명령은 해체가 거부돼도 남는다. 접수되면 군단 없는 사단에 내린 것과 같다.
#[test]
fn an_order_to_a_division_of_a_corps_being_dissolved_stays() {
    for refused in [false, true] {
        let (mut game, [first, second]) = with_plans(Set::Rally);
        game.run(3);
        let of = game.state.divisions.iter();
        let of = of.filter(|d| d.army == Some(second)).map(|d| d.id);
        let [moved, joined] = of.collect::<Vec<_>>()[..] else {
            panic!("둘이다")
        };
        let army = second.since(0);
        game.order(Order::DissolveCorps { army });
        let destination = p(1);
        game.order(Order::Move {
            division: moved,
            destination,
        });
        game.order(Order::Assign {
            divisions: vec![joined],
            to: Membership::Corps(first.since(0)),
        });
        if refused {
            let given = without_dissolving(game.staff.commands());
            game.order(Order::Dropped(Basic::DissolveCorps { army }));
            game.step(given);
        }
        let at = |g: &Match, id| {
            let d = g.state.divisions.iter().find(|d| d.id == id).unwrap();
            (d.army, d.location)
        };
        game.until("the one sent arrives", 100, |g| at(g, moved).1 == p(1));
        let corps = refused.then_some(second);
        assert_eq!(at(&game, moved).0, corps);
        assert_eq!(at(&game, joined).0, Some(first));
        assert_eq!(game.staff.receivers().len(), usize::from(refused));
        let still = game.staff.armies().any(|a| a.id == second);
        assert_eq!(still, refused);
    }
}

/// 해체를 기다리는 사이에 다른 조직의 작전을 바꿔도, 해체가 거부되면 군단은 그 바뀐 판에서 제 전선을 잇는다.
#[test]
fn what_others_are_told_meanwhile_holds_for_a_corps_that_stays() {
    for (set, ticks) in [
        (Set::Rally, 3),
        (Set::Front, 3),
        (Set::Front, 40),
        (Set::Sector, 3),
    ] {
        let (mut game, [first, second]) = with_plans(set);
        let (mut control, _) = with_plans(set);
        for g in [&mut game, &mut control] {
            g.run(ticks);
        }
        let army = second.since(0);
        game.order(Order::DissolveCorps { army });
        let given = without_dissolving(game.staff.commands());
        for g in [&mut game, &mut control] {
            // 생산과 보급은 군단에 정해 둔 것이 달라지면 때를 기다리지 않고 다시 따진다. 두 판이 같은 때에 따지게 한다.
            let army = first;
            g.order(Order::Receive { army, on: true });
            // 함께 맡은 전선을 첫째가 내놓는다. 야전군이면 멈췄다가 다시 시작한다.
            if set != Set::Sector {
                g.order(Order::Cancel { army: first });
            } else {
                let army = army_of_field(g);
                g.order(Order::Stop { army });
                g.order(Order::Start { army });
            }
        }
        game.order(Order::Dropped(Basic::DissolveCorps { army }));
        game.step(given);
        control.step(Vec::new());
        for tick in 0..100 {
            assert_eq!(game.state, control.state, "{set:?}, {tick}");
            same(&mut game, &mut control, &format!("{set:?}, {tick}"));
            game.run(1);
            control.run(1);
        }
    }
}

/// 해체하라고 한 군단의 걷던 사단에 다음 목적지를 더하면 걷던 길에 잇는다. 갈 수 없는 곳이면 아무것도 바뀌지 않는다.
#[test]
fn a_stop_added_after_the_corps_was_told_to_dissolve_follows_the_march() {
    let (mut game, [_, second]) = with_plans(Set::Rally);
    game.run(3);
    let walking = game.staff.divisions().iter();
    let mut walking = walking.filter(|d| d.corps == Some(second) && !d.path.is_empty());
    let division = walking.next().unwrap().id;
    let army = second.since(0);
    game.order(Order::DissolveCorps { army });
    let before = shown(&mut game);
    let nowhere = Order::MoveNext {
        division,
        destination: p(9999),
    };
    assert!(game.staff.order(&nowhere).is_err());
    assert_eq!(shown(&mut game), before);
    game.order(Order::MoveNext {
        division,
        destination: p(1),
    });
    let at = |g: &Match| {
        let d = g.state.divisions.iter().find(|d| d.id == division);
        d.unwrap().location
    };
    game.until("the goal of the corps", 100, |g| at(g) == p(6));
    game.until("then the one added", 100, |g| at(g) == p(1));
}

/// 해체된 군단에 정해 둔 것은 치워 둔 것까지 없어진다. 같은 번호의 새 군단이 다시 접속한 뒤에도 물려받지 않는다.
#[test]
fn a_new_corps_with_the_number_of_a_dissolved_one_starts_with_nothing() {
    // 해체를 낸 뒤에 다른 명령을 더 내렸는가. 그러면 참모는 이 틱의 일을 다시 정해야 한다.
    for more in [false, true] {
        let (mut game, [first, second]) = with_plans(Set::Front);
        game.run(40);
        game.order(Order::DissolveCorps {
            army: second.since(0),
        });
        if more {
            let given = game.staff.commands();
            let of = game.state.divisions.iter();
            let division = of.filter(|d| d.army == Some(second)).map(|d| d.id);
            let division = division.min().unwrap();
            let destination = p(7);
            game.order(Order::Move {
                division,
                destination,
            });
            // 새로 정하기 전에 다음 뷰가 오고, 해체와 함께 낸 이동은 아직 닿지 않았다.
            let faction = game.us;
            let commands: Vec<_> = given
                .into_iter()
                .filter(|o| matches!(o, Basic::DissolveCorps { .. }))
                .map(|order| Command { faction, order })
                .collect();
            game.engine.step(&mut game.state, &commands);
            game.look();
            game.run(100);
            assert_eq!(stands(&game, first), [p(1), p(7)]);
        } else {
            game.run(1);
        }
        let of = game.state.divisions.iter().find(|d| d.army.is_none());
        let divisions = vec![of.unwrap().id];
        let to = Membership::New;
        game.order(Order::Assign { divisions, to });
        game.run(2);
        let new = army(&mut game, second);
        assert!(game.state.divisions.iter().any(|d| d.army == Some(second)));
        assert_eq!((new.queue.len(), new.destination), (0, None));
        game.rejoin(&[]);
        game.run(2);
        assert!(game.staff.receivers().is_empty(), "{more}");
        assert!(game.staff.favored().is_empty(), "{more}");
        assert_eq!(army(&mut game, second).queue, []);
    }
}

/// 야전군의 구간을 손으로 정해 두었으면, 다른 군단이 새 사단을 받아 늘어도 그 칸들은 정해 둔 군단이 채운다. 리뷰에서 나온 장면:
/// 네 칸 가운데 셋을 앞 군단에, 하나를 뒤 군단에 맡기고 뒤 군단만 새 사단을 받는다.
#[test]
fn provinces_given_by_hand_are_filled_while_another_corps_receives() {
    // 우리 땅은 왼쪽 두 열이고, 둘째 열의 네 칸이 국경이다.
    let mut world = grid(4, 4, 2, 0);
    world.initial_divisions.clear();
    let corps = ["A", "B"].map(|name| add_army(&mut world, 0, name));
    for (index, province) in world.provinces.iter_mut().enumerate() {
        let enemy = index % 4 > 1;
        world.initial_control[index] = Some(FactionId::from_index(usize::from(enemy)));
        (province.hub, province.factory) = if enemy { (0, 1) } else { (5, 10) };
    }
    world.initial_stock = 900;
    add_division(&mut world, 0, 0, Some(corps[0]));
    add_division(&mut world, 0, 4, Some(corps[1]));
    let mut game = chosen(world, &corps[1..]);
    hold_as_field(&mut game, &corps, p(1));
    let army = game.staff.armies().find(|a| a.field).unwrap().id;
    for (province, corps) in [(1, corps[0]), (5, corps[0]), (9, corps[0]), (13, corps[1])] {
        let province = p(province);
        game.order(Order::AssignSector {
            army,
            province,
            corps: Some(corps),
        });
    }
    game.run(6);
    game.turn_on(&[Line::Front, Line::Raise]);
    game.run(2000);
    assert_eq!(manned(&mut game), BTreeSet::from([1, 5, 9, 13].map(p)));
}

/// 전선 채우기가 만들던 것을 취소하고 같은 틱에 그 군단을 해체해도, 그 번호로 새로 생긴 군단의 전선은 채운다. 취소한 기록은
/// 앞의 군단과 함께 없어진다. 해체를 한 틱 늦춘 것도, 새 군단을 바로 만드는 것도 같다.
#[test]
fn what_was_cancelled_for_a_dissolved_corps_does_not_stay_with_the_next_of_its_number() {
    for (later, wait) in [(false, 30), (true, 30), (false, 1)] {
        let (world, army) = rich(1);
        let mut game = Match::new(world);
        game.turn_on(&[Line::Front]);
        game.hold_front(army, 3);
        game.until("the front line raises", 40, |g| {
            !g.auto(Line::Front).is_empty()
        });
        let works: Vec<_> = game.auto(Line::Front).iter().map(|w| w.id).collect();
        let dissolve = Basic::DissolveCorps {
            army: army.since(0),
        };
        if later {
            game.step(vec![Basic::CancelWorks { works, by: None }]);
            game.step(vec![dissolve]);
        } else {
            game.step(vec![Basic::CancelWorks { works, by: None }, dissolve]);
        }
        game.run(wait);
        assert!(game.state.army(army).is_none_or(|a| a.vacant));
        let divisions = vec![game.state.divisions[0].id];
        game.order(Order::Assign {
            divisions,
            to: Membership::New,
        });
        game.run(2);
        assert_eq!(game.state.divisions[0].army, Some(army), "the same number");
        game.hold_front(army, 3);
        game.run(JUDGE_EVERY + 2);
        assert_eq!(game.staff.given_up(Line::Front), 0, "{later} {wait}");
        assert!(!game.auto(Line::Front).is_empty(), "{later} {wait}");
    }
}

/// 적의 칸에서 싸우는 사단은 거기에 맞닿은 우리 땅에 한 번만 센다. 왼쪽 땅에 그런 사단 하나, 오른쪽 땅에 둘이면 군단의 땅은
/// 오른쪽이다.
#[test]
fn a_division_in_enemy_land_counts_once_for_the_land_beside_it() {
    // 왼쪽 땅 한가운데의 적의 칸 6이 우리 칸 여럿에 맞닿는다.
    let mut world = grid(6, 3, 2, 0);
    world.initial_divisions.clear();
    let corps = add_army(&mut world, 0, "A");
    for (index, province) in world.provinces.iter_mut().enumerate() {
        let enemy = matches!(index % 6, 2 | 3) || index == 6;
        world.initial_control[index] = Some(FactionId::from_index(usize::from(enemy)));
        (province.hub, province.factory) = if enemy { (0, 1) } else { (5, 10) };
    }
    world.initial_stock = 900;
    let beside = Map::of(&world).provinces[6].roads.clone();
    let ours = beside.iter().filter(|r| r.to.index() % 6 < 2).count();
    assert!(ours >= 2, "{beside:?}");
    for at in [4, 10, 6] {
        add_division(&mut world, 0, at, Some(corps));
    }
    add_division(&mut world, 1, 6, None);
    let mut game = chosen(world, &[corps]);
    game.run(40);
    let at = game.log.iter().filter_map(|(_, o)| match o {
        Basic::Raise { at, .. } => Some(at.index() % 6),
        _ => None,
    });
    let at: Vec<_> = at.collect();
    assert!(!at.is_empty() && at.iter().all(|&x| x > 3), "{at:?}");
}

/// 받는 군단에 넣으라고 시킨 창설이 접수된 바로 그 틱에 군단을 해체하면, 그 일은 군단 없이 나오지만 여전히 목록의 일이다. 같은
/// 허브에서 플레이어가 따로 시킨 창설은 손으로 시킨 일로 남는다. 군단이 그대로면 군단 없는 창설을 목록의 것으로 잡지 않는다.
#[test]
fn a_raise_asked_for_a_corps_dissolved_in_the_same_tick_is_still_the_lists() {
    let (world, corps) = split_world(&[&[0], &[1]]);
    let mut game = chosen(world, &corps[..1]);
    game.until("it is about to raise", 40, |g| {
        let mut staff = g.staff.clone();
        staff
            .commands()
            .iter()
            .any(|o| matches!(o, Basic::Raise { .. }))
    });
    let hub = |g: &Match| {
        let raises = g.staff.clone().commands();
        raises.iter().find_map(|o| match o {
            Basic::Raise { at, .. } => Some(*at),
            _ => None,
        })
    };
    let at = hub(&game).unwrap();
    let by_hand = Basic::Raise {
        at,
        unit_type: UnitTypeId(0),
        army: None,
        count: 1,
        by: None,
    };
    let dissolve = Basic::DissolveCorps {
        army: corps[0].since(0),
    };
    game.step_around(vec![by_hand], vec![dissolve]);
    let works = game.works();
    let raises = works
        .iter()
        .filter(|w| matches!(w.job, Job::Raise { army: None, .. }));
    let all: Vec<_> = raises.map(|w| w.id).collect();
    let ours: Vec<_> = game.auto(Line::Raise).iter().map(|w| w.id).collect();
    assert!(all.len() >= 2, "{all:?}");
    // 군단 없이 같은 허브에서 만드는 둘은 뷰에서 똑같다. 어느 것이 플레이어의 것인지는 가리지 않고, 수만 맞춘다.
    assert_eq!(ours.len(), all.len() - 1, "{all:?} {ours:?}");
    // 해체하지 않으면 플레이어의 군단 없는 창설은 목록의 것이 아니다.
    let (world, corps) = split_world(&[&[0], &[1]]);
    let mut game = chosen(world, &corps[..1]);
    game.until("it is about to raise", 40, |g| {
        let mut staff = g.staff.clone();
        staff
            .commands()
            .iter()
            .any(|o| matches!(o, Basic::Raise { .. }))
    });
    let at = hub(&game).unwrap();
    let by_hand = Basic::Raise {
        at,
        unit_type: UnitTypeId(0),
        army: None,
        count: 1,
        by: None,
    };
    game.step_around(vec![by_hand], Vec::new());
    let ours = game.auto(Line::Raise);
    assert!(
        ours.iter()
            .all(|w| matches!(w.job, Job::Raise { army: Some(_), .. }))
    );
    assert!(!ours.is_empty());
}

/// 닿지 않은 창설을, 그 군단을 해체하고 같은 번호로 다시 만든 군단에 플레이어가 똑같이 시킨 창설과 섞지 않는다. 닿지 않았다고
/// 들은 참모와 같다. 다시 만들지 않고 군단만 그대로여도, 기한이 지난 뒤의 것은 플레이어의 것이다.
#[test]
fn what_is_raised_by_hand_for_a_new_corps_is_not_what_was_asked_for_the_old_one() {
    let raises = |orders: &[Basic]| {
        let all = orders.iter().filter(|o| matches!(o, Basic::Raise { .. }));
        all.cloned().collect::<Vec<_>>()
    };
    for (replaced, seen) in [(true, 4), (true, 34), (false, 34)] {
        for told in [false, true] {
            let (world, corps) = split_world(&[&[0], &[1]]);
            let mut game = chosen(world, &corps[..1]);
            game.until("it is about to raise", 40, |g| {
                !raises(&g.staff.clone().commands()).is_empty()
            });
            let start = game.state.tick;
            let lost = raises(&game.staff.commands());
            if told {
                for order in &lost {
                    game.order(Order::Dropped(order.clone()));
                }
            }
            let saved = game.plans();
            // 다른 브라우저에서 이어 한다.
            let mut act = |orders: Vec<Basic>| {
                let commands = orders.into_iter().map(|order| Command {
                    faction: us(),
                    order,
                });
                let commands: Vec<_> = commands.collect();
                let result = game.engine.step(&mut game.state, &commands);
                assert_eq!(result.rejections, []);
            };
            if replaced {
                act(vec![Basic::DissolveCorps {
                    army: corps[0].since(0),
                }]);
                act(vec![Basic::Assign {
                    divisions: vec![sim::DivisionId(1)],
                    to: Membership::New,
                }]);
            } else {
                act(Vec::new());
                act(Vec::new());
            }
            for _ in 3..seen {
                act(Vec::new());
            }
            let mut again = lost[0].clone();
            if let Basic::Raise { army, by, .. } = &mut again {
                *army = army.map(|a| a.id.since(if replaced { start + 2 } else { 0 }));
                *by = None;
            }
            act(vec![again]);
            assert_eq!(game.state.tick, start + seen);
            assert_eq!(game.state.divisions[0].army, Some(corps[0]));
            game.come_back(&saved, &[]);
            let by_hand =
                |w: &&Work| matches!(w.job, Job::Raise { army, .. } if army == Some(corps[0]));
            assert_eq!(game.works().iter().filter(by_hand).count(), 1);
            let ours = game.auto(Line::Raise).len();
            assert_eq!(
                ours, 0,
                "replaced {replaced}, seen after {seen}, told {told}"
            );
        }
    }
}

// ---- 다시 접속하기: 서버가 접수한 것만 남긴다 ----

/// 목록이 시킨 것이 닿지 않은 채 다시 접속한 뒤 플레이어가 똑같이 시키면 플레이어의 것이다. 줄을 꺼도 켜 두어도, 같은 틱에
/// 돌아와도 몇 틱 뒤에 돌아와도 그렇다. 서버가 접수한 것이면 목록의 것이고, 여럿 가운데 일부만 접수됐으면 그 수만큼이다.
#[test]
fn only_what_the_server_took_of_the_lists_orders_is_still_the_lists() {
    for line in [Line::Raise, Line::Factories, Line::Connect] {
        for (later, off) in [(0, false), (0, true), (3, true)] {
            let begin = || {
                let mut game = match line {
                    Line::Connect => Match::new(strip(6, &[0, 5], &[])),
                    _ => Match::new(rich(1).0),
                };
                game.turn_on(&[line]);
                game.until("it is about to order", 40, |g| {
                    let mut given = g.staff.clone().commands().into_iter();
                    given.any(|o| o.plans_works())
                });
                let given = game.lose();
                (game, given)
            };
            let what = format!("{line:?}, {later} ticks later, off {off}");
            let (mut game, lost) = begin();
            for _ in 0..later {
                game.engine.step(&mut game.state, &[]);
            }
            game.rejoin(&[]);
            if off {
                game.turn_on(&[]);
            }
            game.lose(); // 돌아온 뒤에 따로 시킨 것이 있으면 섞이지 않게 버린다
            let ids = |game: &Match| {
                game.staff
                    .auto_works()
                    .iter()
                    .map(|w| w.id)
                    .collect::<Vec<_>>()
            };
            if later == 0 || off {
                game.step(by_hand(&lost));
                assert!(!game.works().is_empty(), "{what}");
                let theirs = game.works().iter().filter(|w| !ids(&game).contains(&w.id));
                assert_eq!(theirs.count(), game.works().len(), "{what}");
            }

            let (mut game, given) = begin();
            game.rejoin(&given);
            game.step(given.clone());
            assert_eq!(ids(&game).len(), game.works().len(), "{what}");

            let (mut game, mut given) = begin();
            given.truncate(1);
            game.rejoin(&given);
            game.step([given.clone(), by_hand(&given)].concat());
            assert!(!game.works().is_empty(), "{what}");
        }
    }
}

/// 정해 두고 아직 내지 않은 것은 다시 접속한 뒤에 다시 정해져 나간다. 목록의 것이다.
#[test]
fn what_was_not_given_out_yet_goes_out_after_joining_again() {
    let mut game = Match::new(rich(1).0);
    game.turn_on(&[Line::Factories]);
    game.until("it is about to build", 10, |g| {
        let mut given = g.staff.clone().commands().into_iter();
        given.any(|o| o.plans_works())
    });
    game.rejoin(&[]);
    game.run(2); // 돌아온 뷰로는 시키지 않는다
    assert!(!game.works().is_empty());
    assert_eq!(game.auto(Line::Factories).len(), game.works().len());
}

/// 허브를 이으려던 철도가 닿지 않은 뒤 플레이어가 놓다가 취소한 변은, 그 변만 건너뛴다. 목록이 놓던 길을 취소한 것이면 두 허브를
/// 다시 잇지 않는다.
#[test]
fn a_link_that_never_arrived_is_not_refused_when_the_player_cancels_a_rail() {
    for arrived in [false, true] {
        let mut game = Match::new(strip(6, &[0, 5], &[]));
        game.turn_on(&[Line::Connect]);
        game.until("it is about to lay", 40, |g| {
            let mut given = g.staff.clone().commands().into_iter();
            given.any(|o| o.plans_works())
        });
        let given = game.lose();
        assert!(given.len() > 1);
        game.rejoin(if arrived { &given } else { &[] });
        game.step(if arrived {
            given.clone()
        } else {
            by_hand(&given)
        });
        let works = game.works().iter().map(|w| w.id).collect();
        game.step(vec![Basic::CancelWorks { works, by: None }]);
        let skipped = if arrived { 1 } else { given.len() };
        assert_eq!(game.staff.given_up(Line::Connect), skipped, "{arrived}");
    }
}

/// 표지의 뜻은 참모만 알고 서버는 무엇이든 받는다. 누가 꾸민 표지가 붙은 일을 보거나 거두거나 이어받아도 참모는 멈추지 않는다.
#[test]
fn a_made_up_mark_never_stops_the_staff() {
    let places = [
        None,
        Some(p(0)),
        Some(p(5)),
        Some(p(6)),
        Some(ProvinceId(u32::MAX)),
    ];
    let ends = places
        .iter()
        .flat_map(|&a| places.iter().map(move |&b| [a, b]));
    for aim in ends {
        for mark in (0..=12).chain([u32::MAX]) {
            for rejoins in [false, true] {
                let mut game = Match::new(strip(6, &[0, 5], &[]));
                game.turn_on(&Line::STANDARD);
                let by = Some(ByList { mark, aim });
                let rail = Basic::BuildRail {
                    route: vec![p(2), p(3)],
                    level: 1,
                    by,
                };
                let factory = Basic::Build {
                    facility: Build::Factory,
                    provinces: vec![p(1)],
                    level: 1,
                    by,
                };
                game.step(vec![rail, factory]);
                if rejoins {
                    game.rejoin(&[]);
                }
                game.run(2);
                // 같은 틱에 참모가 낸 것은 없어진 일을 가리킬 수 있으므로 취소만 닿게 한다.
                let _ = game.lose();
                let works: Vec<_> = game.works().iter().map(|w| w.id).collect();
                let order = Basic::CancelWorks {
                    works: works.clone(),
                    by: None,
                };
                let faction = game.us;
                game.engine
                    .step(&mut game.state, &[Command { faction, order }]);
                let stage = CancelStage::Accepted(game.state.tick - 1);
                game.order(Order::Cancelled { works, stage });
                game.look();
                game.run(JUDGE_EVERY + 1);
            }
        }
    }
}

/// 하루 내내 받지 못한 일을 세는 것은 돌아온 틱부터 다시 센다. 그사이에 취소된 일이 있어도, 보지 못한 틱만큼 늦어지지 않는다.
#[test]
fn a_cancel_kept_over_a_gap_does_not_put_off_the_works_that_get_nothing() {
    for away in [1, 200] {
        let mut game = Match::new(rich(1).0);
        game.turn_on(&[Line::Factories]);
        game.until("it builds three", 40, |g| g.works().len() >= 3);
        let cancel = Basic::CancelWorks {
            works: vec![game.works()[0].id],
            by: None,
        };
        let works = vec![game.works()[0].id];
        let stage = CancelStage::Sent;
        game.staff
            .order(&Order::Cancelled { works, stage })
            .unwrap();
        let plans = game.plans();
        let dry = |game: &mut Match| {
            for p in &mut game.state.provinces {
                (p.stock, p.factory) = (0, 0);
            }
        };
        for tick in 0..away {
            dry(&mut game);
            let order = cancel.clone();
            let faction = game.us;
            let orders = (tick == 0).then_some(Command { faction, order });
            game.engine
                .step(&mut game.state, &orders.into_iter().collect::<Vec<_>>());
        }
        game.come_back(&plans, &[]);
        let starved = |game: &Match| game.staff.standing(Line::Factories).starved;
        assert_eq!(starved(&game), 0, "{away}");
        for _ in 0..30 {
            dry(&mut game);
            game.run(1);
        }
        assert!(starved(&game) > 0, "{away}");
    }
}

/// 막힌 철도를 풀려던 길도 같다: 닿지 않았으면 플레이어가 취소한 변만 건너뛰고, 목록이 놓던 길을 취소한 것이면 그 칸으로는 길을 더
/// 내지 않는다.
#[test]
fn a_relief_that_never_arrived_is_not_refused_when_the_player_cancels_a_rail() {
    for arrived in [false, true] {
        let mut game = detour(5, &round(5));
        game.turn_on(&[Line::Rails]);
        game.until("it is about to lay", 60, |g| {
            let mut given = g.staff.clone().commands().into_iter();
            given.any(|o| o.plans_works())
        });
        let given = game.lose();
        assert!(given.len() > 1, "{given:?}");
        game.rejoin(if arrived { &given } else { &[] });
        game.step(if arrived {
            given.clone()
        } else {
            by_hand(&given)
        });
        let works = game.works().iter().map(|w| w.id).collect();
        game.step(vec![Basic::CancelWorks { works, by: None }]);
        let skipped = if arrived { 1 } else { given.len() };
        assert_eq!(game.staff.given_up(Line::Rails), skipped, "{arrived}");
    }
}

/// 닿지 않은 창설 대신 플레이어가 시킨 것은, 생산품이 막혀 오지 않아도 참모가 거두지 않는다.
#[test]
fn a_division_ordered_by_hand_after_joining_again_is_never_taken_back() {
    for told in [false, true] {
        let (mut game, _) = far_corps(&[]);
        crowd(&mut game);
        let mut list = game.list(&[Line::Raise]);
        list.per_corps = Some(2);
        game.give(&list);
        game.state.provinces[8].stock = 9000 * PRODUCT;
        game.look();
        game.until("it is about to raise", 10, |g| {
            let mut given = g.staff.clone().commands().into_iter();
            given.any(|o| matches!(o, Basic::Raise { .. }))
        });
        let lost = game.lose();
        if told {
            for order in &lost {
                game.order(Order::Dropped(order.clone()));
            }
        } else {
            game.rejoin(&[]);
        }
        wound(&mut game);
        game.step(by_hand(&lost));
        let id = game.works()[0].id;
        for _ in 0..60 {
            wound(&mut game);
            game.run(1);
        }
        let works: Vec<_> = game
            .works()
            .iter()
            .map(|w| (w.id, w.job.sites().0))
            .collect();
        assert_eq!(works[0], (id, p(8)), "told {told}: {works:?}");
        assert!(game.log.iter().all(|(_, o)| cancelled(o).is_none()));
    }
}

/// 재고를 채우느라 낸 멈춤이 닿지 않았으면 멈춰 두지 않은 것이다. 그 뒤에 플레이어가 멈춘 것은 재고가 차도 잇지 않는다.
/// 서버가 접수한 멈춤이면 참모가 잇는다.
#[test]
fn a_pause_that_never_arrived_is_not_taken_for_the_players() {
    for arrived in [false, true] {
        let (mut game, id) = one_below_the_stock();
        let pause = game.lose();
        let paused = Basic::PauseWorks {
            works: vec![id],
            paused: true,
            by: None,
        };
        assert!(
            matches!(&pause[..], [Basic::PauseWorks { works, paused: true, by: Some(_) }] if *works == [id])
        );
        game.rejoin(if arrived { &pause } else { &[] });
        assert_eq!(game.staff.held_works().count(), usize::from(arrived));
        game.step(if arrived { pause } else { vec![paused] });
        assert!(game.works()[0].paused());
        fill(&mut game);
        game.run(30);
        assert_eq!(
            game.works().is_empty() || !game.works()[0].paused(),
            arrived
        );
    }
}

/// 이으라고 낸 것이 닿지 않았으면 다음에 따질 때 다시 낸다. 아니면 그 일은 하루 더 멈춰 있다.
#[test]
fn a_work_told_to_go_on_in_vain_is_told_again() {
    let (mut game, id) = one_below_the_stock();
    game.run(1);
    assert!(game.works()[0].paused());
    fill(&mut game);
    game.look();
    let goes = |orders: Vec<Basic>| matches!(&orders[..], [Basic::PauseWorks { works, paused: false, by: Some(_) }] if *works == [id]);
    game.until("it is about to go on", 10, |g| {
        let given = g.staff.clone().commands().into_iter();
        goes(given.filter(Basic::plans_works).collect())
    });
    assert!(goes(game.lose()));
    game.rejoin(&[]);
    game.run(JUDGE_EVERY + 1);
    let work = game.works().iter().find(|w| w.id == id);
    assert!(work.is_none_or(|w| !w.paused()), "{work:?}");
}

/// 목록이 거두라고 낸 것이 닿지 않았으면 그 일은 하던 대로 간다. 그 뒤에 플레이어가 취소하면 플레이어가 취소한 것이다.
#[test]
fn a_division_taken_back_in_vain_is_still_there() {
    for arrived in [false, true] {
        let (mut game, _) = far_corps(&[]);
        crowd(&mut game);
        let mut list = game.list(&[Line::Raise]);
        list.per_corps = Some(2);
        game.give(&list);
        game.state.provinces[8].stock = 9000 * PRODUCT;
        game.look();
        game.run(1);
        let lost = loop {
            wound(&mut game);
            let given = game.staff.clone().commands();
            if let Some(works) = given.iter().find_map(cancelled) {
                break works;
            }
            game.run(1);
            assert!(game.state.tick < 60);
        };
        let given = game.lose();
        game.rejoin(if arrived { &given } else { &[] });
        game.step(if arrived { given } else { Vec::new() });
        assert_eq!(game.works().iter().any(|w| lost.contains(&w.id)), !arrived);
        assert_eq!(game.staff.given_up(Line::Raise), 0, "{arrived}");
        if !arrived {
            game.step(vec![Basic::CancelWorks {
                works: lost,
                by: None,
            }]);
            assert_eq!(game.staff.given_up(Line::Raise), 1);
        }
    }
}

/// 줄마다, 플레이어가 취소해 건너뛰는 것의 수.
fn skips(staff: &Staff) -> Vec<usize> {
    let lines = staff.production().lines.iter();
    lines.map(|&(line, _)| staff.given_up(line)).collect()
}

/// 자동 생산이 기억하는 것 가운데 밖에서 보이는 것.
fn remembers(staff: &mut Staff) -> impl PartialEq + std::fmt::Debug + use<> {
    let auto = staff.auto_works().iter().map(|w| (w.id, w.line));
    let auto: Vec<_> = auto.collect();
    let held: Vec<_> = staff.held_works().collect();
    let skipped = skips(staff);
    let receivers: Vec<_> = staff.receivers().iter().map(|r| r.army).collect();
    (staff.plans(), auto, held, skipped, receivers)
}

/// 틱마다, 낸 것을 서버가 모두 접수한 다음 다시 접속해 본다: 답이 새 일이나 보내기를 담지 않고, 어느 일이 어느 줄의 것이고 무엇을
/// 멈추고 건너뛰는지가 끊기지 않은 참모와 같다. 적용된 뒤에도 같다.
#[test]
fn joining_again_orders_nothing_new() {
    let factories = || {
        let mut game = Match::new(rich(1).0);
        game.turn_on(&[Line::Factories, Line::Stock, Line::Raise]);
        game
    };
    let waiting = || one_below_the_stock().0;
    let rails = || {
        let mut game = detour(5, &round(5));
        game.state.provinces[7].hub = 1;
        game.look();
        game.turn_on(&[Line::Connect, Line::Rails]);
        game
    };
    let blocked = || {
        let (mut game, _) = far_corps(&[]);
        crowd(&mut game);
        let mut list = game.list(&[Line::Raise]);
        list.per_corps = Some(2);
        game.give(&list);
        game.state.provinces[8].stock = 9000 * PRODUCT;
        game.look();
        game.run(1);
        game
    };
    let mut kinds = BTreeSet::new();
    let mut play = |mut game: Match, wounded: bool| {
        for index in 0..game.world().armies.len() {
            let army = ArmyId::from_index(index);
            game.order(Order::Receive { army, on: true });
        }
        let mut skipped = 0;
        for tick in 0..300 {
            if wounded {
                wound(&mut game);
            }
            let mut given = game.staff.commands();
            if tick == 60 {
                // 플레이어가 첫 일을 취소한다.
                let works: Vec<_> = game.works().iter().take(1).map(|w| w.id).collect();
                let stage = CancelStage::Sent;
                game.order(Order::Cancelled {
                    works: works.clone(),
                    stage,
                });
                if !works.is_empty() {
                    given.push(Basic::CancelWorks { works, by: None });
                }
            }
            for order in given.iter().filter(|o| o.plans_works() || o.ships()) {
                let paused = matches!(order, Basic::PauseWorks { paused: true, .. });
                kinds.insert((order.kind(), paused));
            }
            let before = game.staff.clone();
            game.rejoin(&given);
            let more = game.staff.commands();
            assert!(
                more.iter().all(|o| !o.plans_works() && !o.ships()),
                "{tick}: {more:?}"
            );
            let mut again = core::mem::replace(&mut game.staff, before);
            assert_eq!(remembers(&mut again), remembers(&mut game.staff), "{tick}");
            // 줄의 형편도 보인다. 하루를 세어야 아는 것(막힌 철도, 놀리는 생산)만 처음부터 다시 센다.
            for &(line, _) in &game.staff.production().lines {
                let progress = |staff: &Staff| staff.standing(line).progress;
                let (now, then) = (progress(&again), progress(&game.staff));
                let told = match line {
                    Line::Raise | Line::Connect => now == then,
                    Line::Rails => now != Progress::Met || then != Progress::Working,
                    _ => true,
                };
                assert!(told || tick == 0, "{tick} {line:?}: {now:?}, {then:?}");
            }
            let commands = given.into_iter().map(|order| Command {
                faction: us(),
                order,
            });
            let commands: Vec<_> = commands.collect();
            game.engine.step(&mut game.state, &commands);
            game.look();
            let view = View::build(game.engine.world(), &game.state, us());
            again.observe(&view);
            let auto =
                |s: &Staff| -> Vec<_> { s.auto_works().iter().map(|w| (w.id, w.line)).collect() };
            assert_eq!(auto(&again), auto(&game.staff), "after {tick}");
            skipped += skips(&again).iter().sum::<usize>();
            assert_eq!(skips(&again), skips(&game.staff), "after {tick}");
        }
        skipped
    };
    let games = [(factories(), false), (waiting(), false), (rails(), false)];
    let skipped = games.map(|(game, wounded)| play(game, wounded));
    assert!(skipped.iter().sum::<usize>() > 0, "{skipped:?}");
    play(blocked(), true);
    // 짓기, 철도, 창설, 멈춤, 잇기, 거두기, 보내기, 보내기 거두기.
    assert_eq!(kinds.len(), 8, "{kinds:?}");
}

/// 적용되는 것을 보지 못한 채 돌아와도, 얼마나 지났든 목록이 시킨 일은 목록의 것이고 손으로 시킨 똑같은 일은 플레이어의 것이다.
#[test]
fn what_was_applied_unseen_is_told_apart_by_its_mark() {
    let play = |away: u64, hand: bool| {
        let mut game = Match::new(rich(1).0);
        game.turn_on(&[Line::Factories]);
        game.until("it is about to build", 10, |g| {
            let mut given = g.staff.clone().commands().into_iter();
            given.any(|o| o.plans_works())
        });
        let mut given = game.lose();
        if hand {
            given = by_hand(&given);
        }
        if away == 0 {
            game.rejoin(&given);
            game.step(given);
        } else {
            let commands = given.into_iter().map(|order| Command {
                faction: us(),
                order,
            });
            let commands: Vec<_> = commands.collect();
            game.engine.step(&mut game.state, &commands);
            for _ in 1..away {
                game.engine.step(&mut game.state, &[]);
            }
            game.rejoin(&[]);
        }
        assert!(!game.works().is_empty(), "{away}");
        let ours = game.staff.auto_works().len();
        let expected = if hand { 0 } else { game.works().len() };
        assert_eq!(ours, expected, "{away} {hand}");
    };
    for away in [0, 1, 23, 24] {
        play(away, false);
        play(away, true);
    }
}

/// 한 틱 늦게 닿아 서버에서 기다리는 동안 돌아오면, 틱이 흘렀어도 `Welcome`에 있으므로 목록의 일로 이어진다.
#[test]
fn what_arrived_late_and_waits_is_still_the_lists() {
    let mut game = Match::new(rich(1).0);
    game.turn_on(&[Line::Factories]);
    game.until("it is about to build", 10, |g| {
        let mut given = g.staff.clone().commands().into_iter();
        given.any(|o| o.plans_works())
    });
    let given = game.lose();
    game.engine.step(&mut game.state, &[]);
    game.rejoin(&given);
    game.step(given);
    assert!(!game.works().is_empty());
    assert_eq!(game.staff.auto_works().len(), game.works().len());
}

/// 서버가 죽었다 살아나 판이 되돌아가면, 취소했던 일은 없어진 것이 아니라 아직 시키지 않은 것이다. 건너뛰지 않는다.
#[test]
fn a_cancel_that_was_undone_by_going_back_is_forgotten() {
    for back in [false, true] {
        let mut game = Match::new(rich(1).0);
        let before = game.state.clone();
        game.turn_on(&[Line::Factories]);
        game.until("it builds", 20, |g| !g.works().is_empty());
        let (works, stage) = (vec![game.works()[0].id], CancelStage::Sent);
        let cancel = Basic::CancelWorks {
            works: works.clone(),
            by: None,
        };
        game.order(Order::Cancelled { works, stage });
        let kept = game.plans();
        if back {
            game.state = before;
        } else {
            game.engine.step(
                &mut game.state,
                &[Command {
                    faction: us(),
                    order: cancel,
                }],
            );
        }
        game.come_back(&kept, &[]);
        assert_eq!(game.staff.given_up(Line::Factories), usize::from(!back));
        assert!(
            game.staff
                .production()
                .lines
                .contains(&(Line::Factories, true))
        );
    }
}

/// 다른 브라우저가 한 번에 시킨 둘 가운데 하나를, 닿지 않은 제 것으로 알지 않는다. 적용되기 전에 돌아와도, 적용된 뒤에 돌아와도,
/// 먼저 돌아온 뒤에 시켜도 같다. 생산품이 막혀도 멈추거나 거두지 않는다. 제 것도 함께 접수됐으면 하나만 제 것이다.
#[test]
fn one_of_two_ordered_at_once_elsewhere_is_not_the_one_that_was_lost() {
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Back {
        Before,
        After,
        First,
        BothTaken,
    }
    for swapped in [false, true] {
        for back in [Back::Before, Back::After, Back::First, Back::BothTaken] {
            let what = format!("{back:?}, swapped {swapped}");
            let (mut game, _) = far_corps(&[]);
            crowd(&mut game);
            let mut list = game.list(&[Line::Raise]);
            list.per_corps = Some(4);
            list.works = 1;
            if swapped {
                let raise = list.lines.iter().position(|l| l.0 == Line::Raise).unwrap();
                let manual = list.lines.iter().position(|l| l.0 == Line::Manual).unwrap();
                list.lines.swap(raise, manual);
            }
            game.give(&list);
            game.state.provinces[8].stock = 9000 * PRODUCT;
            game.look();
            game.until("it is about to raise", 10, |g| {
                let mut given = g.staff.clone().commands().into_iter();
                given.any(|o| matches!(o, Basic::Raise { .. }))
            });
            let lost = game.lose();
            let own = lost.iter().filter(|o| matches!(o, Basic::Raise { .. }));
            let own: Vec<_> = own.cloned().collect();
            let mut two = own[0].clone();
            if let Basic::Raise { count, .. } = &mut two {
                *count = 2;
            }
            two = by_hand(&[two]).remove(0);
            let mut orders = vec![two];
            if back == Back::BothTaken {
                orders.insert(0, own[0].clone());
            }
            wound(&mut game);
            match back {
                Back::Before | Back::BothTaken => {
                    game.rejoin(&orders);
                    game.step(orders);
                }
                Back::After => {
                    let commands = orders.into_iter().map(|order| Command {
                        faction: us(),
                        order,
                    });
                    let commands: Vec<_> = commands.collect();
                    game.engine.step(&mut game.state, &commands);
                    game.rejoin(&[]);
                }
                Back::First => {
                    game.rejoin(&[]);
                    game.step(orders);
                }
            }
            let ours = |g: &Match| g.auto(Line::Raise).len();
            assert_eq!(ours(&game), usize::from(back == Back::BothTaken), "{what}");
            if back == Back::BothTaken {
                assert_eq!(game.works().len(), 3, "{what}");
                continue;
            }
            let by_hand: Vec<_> = game.works().iter().map(|w| w.id).collect();
            assert_eq!(by_hand.len(), 2, "{what}");
            for _ in 0..60 {
                wound(&mut game);
                game.run(1);
                for id in &by_hand {
                    let work = game.works().iter().find(|w| w.id == *id);
                    let work =
                        work.unwrap_or_else(|| panic!("{what}: gone at {}", game.state.tick));
                    assert!(!work.paused(), "{what}: paused at {}", game.state.tick);
                }
            }
        }
    }
}

/// 다른 브라우저가 이 군단에 넣으라고 시켰고 서버가 접수만 한 창설도 군단마다의 수에 든다. 그 수로 목표가 차면 더 만들지
/// 않고, 모자라면 모자란 만큼만 만든다. 적용된 뒤에 돌아온 것과 같다. 목록이 똑같이 시켜 함께 기다리던 것이 있어도 한 번씩만
/// 센다.
#[test]
fn divisions_ordered_elsewhere_and_not_yet_begun_count_for_the_corps() {
    for (goal, by_hand, asked) in [
        (3, 2, false),
        (4, 2, false),
        (3, 1, true),
        (4, 1, true),
        (5, 2, true),
    ] {
        for applied in [false, true] {
            let most = usize::try_from(goal).unwrap();
            let what = format!("goal {goal}, {by_hand} by hand, asked {asked}, applied {applied}");
            let (world, army) = rich(1);
            let hub = (0..world.provinces.len())
                .find(|&at| world.provinces[at].hub > 0 && world.initial_control[at] == Some(us()));
            let mut game = Match::new(world);
            game.run(2); // 처음 건 보내기가 보인다
            let mut list = game.list(&[Line::Raise]);
            game.order(Order::Receive { army, on: true });
            let mut waiting = Vec::new();
            if asked {
                list.per_corps = Some(2);
                game.give(&list);
                game.until("it is about to raise", 10, |g| {
                    let mut given = g.staff.clone().commands().into_iter();
                    given.any(|o| matches!(o, Basic::Raise { .. }))
                });
                waiting = game.lose(); // 한 틱 늦게 닿는다
                assert_eq!(waiting.len(), 1, "{what}");
            }
            // 목표를 정하고 바로 나간다. 돌아오면 그 뷰에서 따질 때다.
            list.per_corps = Some(goal);
            game.give(&list);
            let like = waiting.iter().find_map(|o| match o {
                Basic::Raise { at, unit_type, .. } => Some((*at, *unit_type)),
                _ => None,
            });
            let (at, unit_type) = like.unwrap_or((p(hub.unwrap()), UnitTypeId(0)));
            waiting.push(Basic::Raise {
                at,
                unit_type,
                army: Some(army.since(0)),
                count: by_hand,
                by: None,
            });
            game.engine.step(&mut game.state, &[]);
            if applied {
                let commands = waiting.drain(..).map(|order| Command {
                    faction: us(),
                    order,
                });
                let commands: Vec<_> = commands.collect();
                game.engine.step(&mut game.state, &commands);
            }
            game.rejoin(&waiting);
            game.step(waiting);
            for _ in 0..600 {
                game.run(1);
                let raising = game
                    .works()
                    .iter()
                    .filter(|w| matches!(w.job, Job::Raise { .. }));
                let all = game.troops(army) + raising.count();
                assert!(all <= most, "{what}: {all} at {}", game.state.tick);
            }
            assert_eq!(game.troops(army), most, "{what}");
        }
    }
}

/// 서버가 접수했고 아직 적용하지 않은 일의 명령이 있으면, 돌아온 뷰로는 아무것도 시키지 않고 그것이 보이는 다음 뷰부터 따진다.
/// 무엇이 기다리든 그 뒤로는 적용된 다음에 돌아온 판과 똑같다. 기다리는 것이 없어도 그렇다.
#[test]
fn nothing_is_ordered_by_a_view_that_lacks_what_the_server_took() {
    for kind in [
        "none", "factory", "rail", "raise", "pause", "cancel", "demolish",
    ] {
        let play = |applied: bool| {
            let mut game = Match::new(rich(1).0);
            game.turn_on(&[Line::Factories]);
            game.run(JUDGE_EVERY + 2);
            let work = game.works()[0].id;
            let build = |at| Basic::Build {
                facility: Build::Factory,
                provinces: vec![at],
                level: 2,
                by: None,
            };
            let free = (0..32).map(p).find(|at| {
                let province = &game.state.provinces[at.index()];
                let taken = game.works().iter().any(|w| w.job.sites().0 == *at);
                province.controller == Some(us()) && province.factory == 0 && !taken
            });
            let hub = (0..32).map(p).find(|at| {
                let province = &game.state.provinces[at.index()];
                province.controller == Some(us()) && province.hub > 0
            });
            let built = (0..32).map(p).find(|at| {
                let province = &game.state.provinces[at.index()];
                province.controller == Some(us()) && province.factory > 0
            });
            let mut waiting = match kind {
                "factory" => vec![build(free.unwrap())],
                "rail" => vec![Basic::BuildRail {
                    route: vec![p(0), p(1)],
                    level: 2,
                    by: None,
                }],
                "raise" => vec![Basic::Raise {
                    at: hub.unwrap(),
                    unit_type: UnitTypeId(0),
                    army: None,
                    count: 2,
                    by: None,
                }],
                "pause" => vec![Basic::PauseWorks {
                    works: vec![work],
                    paused: true,
                    by: None,
                }],
                "cancel" => vec![Basic::CancelWorks {
                    works: vec![work],
                    by: None,
                }],
                "demolish" => vec![Basic::Demolish {
                    facility: Build::Factory,
                    provinces: vec![built.unwrap()],
                }],
                _ => Vec::new(),
            };
            // 목록을 고치고 바로 나갔다. 돌아오면 그 뷰에서 따질 때다.
            game.turn_on(&[Line::Connect, Line::Rails, Line::Factories, Line::Raise]);
            if kind == "cancel" {
                let (works, stage) = (vec![work], CancelStage::Sent);
                game.order(Order::Cancelled { works, stage });
            }
            game.lose();
            game.engine.step(&mut game.state, &[]);
            if applied {
                let commands = waiting.drain(..).map(|order| Command {
                    faction: us(),
                    order,
                });
                let commands: Vec<_> = commands.collect();
                let result = game.engine.step(&mut game.state, &commands);
                assert_eq!(result.rejections, [], "{kind}");
                game.rejoin(&[]);
            } else {
                game.rejoin(&waiting);
                let given = game.staff.clone().commands();
                let given = given.iter().any(|o| o.plans_works() || o.ships());
                assert!(!given, "{kind}");
                game.step(waiting);
            }
            // 처음 따져 시킨 것이 보일 때까지. 더 두면 따지는 때가 달라 갈린다.
            game.run(3);
            // 적용된 다음에 돌아오면 한 틱 늦게 따지므로, 얼마나 됐는지는 견주지 않는다.
            let works = game.works().iter().map(|w| (w.job.sites(), w.paused()));
            let works: Vec<_> = works.collect();
            (
                works,
                [Line::Connect, Line::Rails, Line::Factories, Line::Raise]
                    .map(|line| game.staff.given_up(line)),
            )
        };
        if kind != "none" {
            assert_eq!(play(false), play(true), "{kind}");
        } else {
            play(false);
        }
    }
}

/// 군단 하나가 왼쪽 땅에만 서서 떨어진 두 땅의 전선을 맡고, 새 사단도 받는다. 사단 창설이 왼쪽에 사단을 쌓아도 오른쪽의 칸은
/// 전선 채우기가 만든 것이 하나씩 지키고, 전선 채우기는 빈 칸만큼 만들고 그친다. 정원을 두 땅에서 함께 나누면, 왼쪽에 사단이
/// 쌓일수록 칸마다의 정원이 커져 오른쪽의 사단이 한 칸에 몰린다.
#[test]
fn divisions_piling_up_on_one_land_leave_no_province_of_the_other_empty() {
    // 땅마다 전선이 세 칸이다: 왼쪽은 1, 7, 13이고 오른쪽은 4, 10, 16이다.
    let mut world = grid(6, 3, 2, 0);
    world.initial_divisions.clear();
    let army = add_army(&mut world, 0, "A");
    for (index, province) in world.provinces.iter_mut().enumerate() {
        let enemy = matches!(index % 6, 2 | 3);
        world.initial_control[index] = Some(FactionId::from_index(usize::from(enemy)));
        (province.hub, province.factory) = if enemy { (0, 1) } else { (5, 10) };
    }
    world.initial_stock = 900;
    for at in [1, 7, 13] {
        add_division(&mut world, 0, at, Some(army));
    }
    let mut game = chosen(world, &[army]);
    game.hold_front(army, 2);
    game.turn_on(&[Line::Front, Line::Raise]);
    game.run(400);
    let all = BTreeSet::from([1, 4, 7, 10, 13, 16].map(p));
    for _ in 0..2000 {
        game.run(1);
        assert_eq!(manned(&mut game), all, "{}", game.state.tick);
    }
    let overseas = raised_for(&game, Some(army));
    let overseas = overseas.iter().filter(|left| !**left).count();
    assert_eq!(overseas, 3);
    assert_eq!(game.progress(Line::Front), Progress::Met);
}

/// 떨어진 두 땅을 맡으면 구간을 땅마다 따로 나눈다. 저쪽 땅에 사단이 하나 는다고 이쪽의 구간이 바뀌지 않고, 이쪽에 사단이 많은
/// 군단이 저쪽까지 차지하지도 않는다.
#[test]
fn a_field_army_divides_each_land_by_the_divisions_that_stand_there() {
    let sectors = |game: &mut Match| {
        let field = game.staff.armies().find(|a| a.field).unwrap();
        field.sectors.clone()
    };
    // 왼쪽(1, 7)에 저마다 하나씩, 오른쪽(4, 10)에 뒤 군단만 넷.
    let (mut game, corps) = split(&[&[7], &[1, 4, 4, 4, 4]]);
    hold_as_field(&mut game, &corps, p(2));
    game.run(2);
    let (a, b) = (corps[0], corps[1]);
    let want = [(p(1), a), (p(4), b), (p(7), b), (p(10), b)];
    assert_eq!(sectors(&mut game), want);
    // 뒤 군단도 오른쪽에 하나를 둔다. 왼쪽은 그대로다.
    let (mut game, corps) = split(&[&[1, 4], &[7, 10]]);
    hold_as_field(&mut game, &corps, p(2));
    game.run(2);
    let (a, b) = (corps[0], corps[1]);
    let want = [(p(1), a), (p(4), a), (p(7), b), (p(10), b)];
    assert_eq!(sectors(&mut game), want);
}

/// 한 군단이 두 땅을 맡고 왼쪽에 사단이 많아도, 오른쪽의 사단은 그 땅의 두 칸에 하나씩 선다.
#[test]
fn many_divisions_on_one_land_do_not_empty_the_other() {
    let left = [1; 24];
    let (mut game, corps) = split(&[&[&left[..], &[4, 4]].concat()]);
    game.hold_front(corps[0], 2);
    game.run(30);
    assert_eq!(manned(&mut game), BTreeSet::from([1, 4, 7, 10].map(p)));
    let (mut game, corps) = split(&[&left]);
    game.hold_front(corps[0], 2);
    fills_all(&mut game, "왼쪽에 많이");
    assert_eq!(raised_at(&game).len(), 2);
}

/// 손으로 정한 구간은 떨어진 두 땅에 걸쳐도 정한 대로다. 받는 군단이 하나뿐이고 그 군단이 한쪽에 쌓여도, 저마다 정한 칸을 모두
/// 지킨다.
#[test]
fn provinces_given_by_hand_on_two_lands_stay_as_they_were_given() {
    for receiver in [0, 1] {
        let (mut world, corps) = split_world(&[&[1, 4], &[7, 10]]);
        world.initial_stock = 900;
        let mut game = chosen(world, &corps[receiver..=receiver]);
        hold_as_field(&mut game, &corps, p(2));
        let army = game.staff.armies().find(|a| a.field).unwrap().id;
        // 땅마다의 사단 수대로면 앞 군단이 1과 4, 뒤 군단이 7과 10이다. 거꾸로 정한다.
        let given = [(1, 1), (4, 0), (7, 0), (10, 1)].map(|(at, n)| (p(at), corps[n]));
        for (province, corps) in given {
            game.order(Order::AssignSector {
                army,
                province,
                corps: Some(corps),
            });
        }
        game.turn_on(&[Line::Front, Line::Raise]);
        game.run(300);
        for _ in 0..1000 {
            game.run(1);
            let field = game.staff.armies().find(|a| a.field).unwrap();
            assert_eq!(field.sectors, given, "{receiver}: {}", game.state.tick);
            assert_eq!(
                manned(&mut game).len(),
                4,
                "{receiver}: {}",
                game.state.tick
            );
        }
    }
}
