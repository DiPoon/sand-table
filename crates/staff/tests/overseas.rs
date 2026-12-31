//! 바다 건너의 보급(economy.md §8의 "바다 건너"): 재고가 남는 땅의 항구에서 모자란 땅의 항구로.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

use std::collections::BTreeSet;

use sim::testkit::{add_army, add_division, add_rail, flood, grid, infantry, warship};
use sim::{
    Command, DivisionId, Engine, FactionId, Order as Basic, PRODUCT, ProvinceId, State, UnitTypeId,
    World,
};
use staff::{Lack, Line, Map, Order, ProductionList, Staff};
use view::View;

/// 우리 나라의 본토와 섬. 한 줄에 한 칸씩 이어진다.
///
/// ```text
/// 0 공장  1 항구  2~4 바다  5 항구(섬)  6 섬  7 적의 땅
/// ```
///
/// 섬의 6에 다친 사단 1이 적과 맞대고 서 있다. 재고는 본토의 항구에만 있다.
const HOME: usize = 1;
const PORT: usize = 5;
const FRONT: usize = 6;

fn side(index: usize) -> FactionId {
    FactionId::from_index(index)
}

fn p(index: usize) -> ProvinceId {
    ProvinceId::from_index(index)
}

fn island() -> World {
    let mut world = grid(8, 1, 2, 0);
    world.unit_types = vec![infantry(), warship()];
    world.initial_stock = 0;
    for (index, province) in world.provinces.iter_mut().enumerate() {
        (province.factory, province.hub) = (0, 0);
        for edge in &mut province.edges {
            edge.rail = None;
        }
        world.initial_control[index] = Some(side(usize::from(index == 7)));
    }
    flood(&mut world, 2, &[1]);
    flood(&mut world, 3, &[2, 4]);
    flood(&mut world, 4, &[5]);
    (world.provinces[0].factory, world.provinces[7].factory) = (10, 1);
    (world.provinces[HOME].hub, world.provinces[PORT].hub) = (2, 1);
    // 땅에서 막히지 않게 철도를 놓는다.
    add_rail(&mut world, 0, HOME, 3);
    add_rail(&mut world, PORT, FRONT, 3);
    add_army(&mut world, 0, "A");
    add_division(&mut world, 0, FRONT, None);
    world
}

struct Match {
    engine: Engine,
    state: State,
    staff: Staff,
    /// 진영 0의 참모가 낸 보내기와 취소의 수.
    shipped: usize,
    /// 그 가운데 취소.
    cancelled: usize,
    /// 바다를 지나 보내라고 한 양의 합(생산품).
    sailed: i64,
}

impl Match {
    fn new(world: World) -> Self {
        let staff = Staff::new(Map::of(&world), side(0));
        let mut engine = Engine::new(world);
        let mut state = engine.initial_state(5);
        state.provinces[HOME].stock = 5000 * PRODUCT;
        Self {
            engine,
            state,
            staff,
            shipped: 0,
            cancelled: 0,
            sailed: 0,
        }
    }

    fn look(&mut self) {
        let view = View::build(self.engine.world(), &self.state, side(0));
        self.staff.observe(&view);
    }

    fn step(&mut self) {
        self.advance();
        self.look();
    }

    /// 참모의 명령으로 한 틱을 보낸다. 참모는 아직 그 결과를 보지 못했다.
    fn advance(&mut self) {
        let orders = self.staff.commands();
        self.shipped += orders.iter().filter(|o| o.ships()).count();
        for order in &orders {
            match order {
                Basic::CancelSends { .. } => self.cancelled += 1,
                Basic::Send { path, amount } if path.contains(&p(3)) => {
                    self.sailed += amount / PRODUCT;
                }
                _ => {}
            }
        }
        let commands: Vec<_> = orders
            .into_iter()
            .map(|order| Command {
                faction: side(0),
                order,
            })
            .collect();
        let result = self.engine.step(&mut self.state, &commands);
        assert_eq!(result.rejections, [], "{commands:?}");
        self.state.check(self.engine.world()).unwrap();
    }

    /// 다시 접속한다.
    fn reload(&mut self) {
        let map = Map::of(self.engine.world());
        let kept = self.staff.plans().write(&map, side(0));
        let kept = staff::Plans::read(&map, side(0), &kept).unwrap();
        let view = View::build(self.engine.world(), &self.state, side(0));
        self.staff = Staff::restart(map, side(0), &view, &[], Some(&kept));
    }

    fn run(&mut self, ticks: usize) {
        for _ in 0..ticks {
            self.step();
        }
    }

    fn until(&mut self, what: &str, most: usize, done: impl Fn(&Self) -> bool) {
        for _ in 0..most {
            if done(self) {
                return;
            }
            self.step();
        }
        panic!("{what}: not after {most} ticks");
    }

    fn index(&self, id: u32) -> usize {
        self.state.division_index(DivisionId(id)).unwrap()
    }

    fn hurt(&mut self, id: u32, strength: i32) {
        let index = self.index(id);
        self.state.divisions[index].strength = strength;
    }

    fn strength(&self, id: u32) -> i32 {
        self.state.divisions[self.index(id)].strength
    }

    /// 지금 걸려 있는, 바다를 지나는 보내기의 (떠나는 칸, 받는 칸).
    fn voyages(&self) -> Vec<(usize, usize)> {
        let world = self.engine.world();
        let sends = self.state.sends[0].list.iter();
        let sends = sends.filter(|s| s.left > 0 && s.path.iter().any(|&at| world.is_sea(at)));
        sends.map(|s| (s.from().index(), s.to().index())).collect()
    }

    fn lack(&self, id: u32) -> Option<Lack> {
        let lacks = self.staff.lacking_divisions().iter();
        lacks.clone().find(|l| l.0 == DivisionId(id)).map(|l| l.1)
    }
}

/// 섬에 재고가 없으면 본토의 항구에서 섬의 항구로 보내고, 거기서 전선의 칸으로 나눈다. 플레이어가 시키는 것은 없다.
#[test]
fn an_island_is_supplied_from_the_mainland() {
    let mut game = Match::new(island());
    game.hurt(1, 5000);
    game.look();
    game.until("a ship leaves", 10, |g| g.voyages() == [(HOME, PORT)]);
    assert_eq!(game.lack(1), Some(Lack::Coming));
    game.until("the division is whole", 400, |g| g.strength(1) == 10_000);
    // 채운 다음에는 전선의 칸과 그 뒤의 항구에 비축을 둔다. 거기까지다.
    game.run(300);
    assert!(game.state.provinces[FRONT].stock > 0);
    assert!(game.state.provinces[PORT].stock > 0);
    assert!(game.shipped < 80, "{} orders", game.shipped);
    assert_eq!(game.cancelled, 0);
}

/// 섬에 재고가 넉넉하거나 채울 것이 없으면 바다로 보내지 않는다.
#[test]
fn nothing_crosses_without_a_need() {
    let mut world = island();
    world.initial_control[7] = Some(side(0)); // 맞댄 적이 없다
    world.provinces[7].factory = 0;
    add_division(&mut world, 1, 7, None);
    let mut game = Match::new(world);
    game.state.divisions.truncate(1);
    game.state.divisions[0].strength = 10_000;
    game.look();
    for _ in 0..60 {
        let orders = game.staff.commands();
        assert!(
            orders
                .iter()
                .all(|o| !matches!(o, Basic::Send { path, .. } if path.len() > 3))
        );
        game.look();
        game.step();
    }
    // 섬의 항구에 이미 쓸 것이 있으면 다친 사단도 그것으로 채운다.
    let mut game = Match::new(island());
    game.state.provinces[PORT].stock = 3000 * PRODUCT;
    game.state.provinces[FRONT].stock = 500 * PRODUCT;
    game.look();
    for _ in 0..12 {
        assert_eq!(game.voyages(), []);
        game.step();
    }
}

/// 땅으로 둘러싸인 채 싸우는 항구에도 배로 보낸다. 바다가 막히면 그것이 까닭이다.
#[test]
fn a_port_besieged_by_land_is_supplied_by_sea() {
    let siege = |shut: bool| {
        let mut world = island();
        world.initial_divisions[0].location = p(PORT);
        add_division(&mut world, 1, 7, None);
        let mut game = Match::new(world);
        game.state.provinces[FRONT].controller = Some(side(1));
        let foe = &mut game.state.divisions[1];
        foe.location = p(PORT);
        foe.entry = Some(sim::Entry {
            from: p(FRONT),
            tick: 0,
        });
        game.look();
        game.forbid(&[3], shut);
        let mut received = 0;
        for tick in 0..40 {
            for d in &mut game.state.divisions {
                (d.org, d.strength) = (1000, 5000);
            }
            game.step();
            assert!(game.state.is_embattled(p(PORT)));
            // 막기 전에 떠난 것이 한 번 닿는다.
            if tick >= 3 {
                received += game.state.divisions[0].received / PRODUCT;
            }
        }
        (received, game.lack(1))
    };
    let (received, lack) = siege(false);
    assert!(received > 1000, "{received}");
    assert_eq!(lack, Some(Lack::Coming));
    assert_eq!(siege(true), (0, Some(Lack::Forbidden)));
}

/// 싸우는 항구에 내린 것은 더 나가지 못한다. 옆 땅의 몫은 멀어도 그 땅의 항구에 내린다.
#[test]
fn what_the_land_beside_needs_does_not_land_at_a_port_in_a_battle() {
    let mut world = island();
    world.provinces[FRONT].hub = 1;
    flood(&mut world, 4, &[3, PORT, FRONT]);
    add_division(&mut world, 0, PORT, None);
    add_division(&mut world, 1, 7, None);
    let mut game = Match::new(world);
    let foe = &mut game.state.divisions[2];
    foe.location = p(PORT);
    foe.entry = Some(sim::Entry {
        from: p(4), // 배로 왔다
        tick: 0,
    });
    game.look();
    let (mut received, mut voyages) = ([0, 0], Vec::new());
    for _ in 0..40 {
        for d in &mut game.state.divisions {
            (d.org, d.strength) = (1000, 5000);
        }
        game.step();
        for (sum, d) in received.iter_mut().zip(&game.state.divisions) {
            *sum += d.received / PRODUCT;
        }
        voyages.extend(game.voyages());
    }
    assert!(received.iter().all(|&sum| sum > 1000), "{received:?}");
    for port in [PORT, FRONT] {
        assert!(voyages.contains(&(HOME, port)), "{port}: {voyages:?}");
    }
}

/// 항구 없는 땅에는 바다로 보급하지 못한다. 까닭은 "끊겼다"이다.
#[test]
fn land_without_a_port_gets_nothing_by_sea() {
    let mut world = island();
    world.provinces[PORT].hub = 0;
    let mut game = Match::new(world);
    game.hurt(1, 5000);
    game.look();
    for _ in 0..40 {
        game.step();
        assert_eq!(game.voyages(), []);
    }
    assert_eq!((game.strength(1), game.lack(1)), (5000, Some(Lack::Cut)));
}

/// 항구에 재고가 없어도 그 땅의 안쪽에 있으면, 항구로 가져오면서 배에 싣는다. 배는 늘 항구에서 떠난다.
#[test]
fn what_lies_inland_goes_through_the_port() {
    let mut world = island();
    world.provinces[0].hub = 1;
    let mut game = Match::new(world);
    game.state.provinces[HOME].stock = 0;
    game.state.provinces[0].stock = 2000 * PRODUCT;
    game.hurt(1, 5000);
    game.look();
    game.until("a ship leaves", 10, |g| g.voyages() == [(HOME, PORT)]);
    assert_eq!(game.lack(1), Some(Lack::Coming));
    game.until("the division gets some", 100, |g| g.strength(1) > 5000);
    // 기다리는 배를 마른 것으로 보고 거두지 않는다.
    assert_eq!(game.cancelled, 0);
}

/// 본토의 항구 둘레에서 사단들이 쉬지 않고 재고를 써도 배는 날마다 떠난다. 항구로 가져온 배의 몫을 그 사단들에게 도로
/// 나누어 주거나, 그들이 쓸 것을 배의 몫으로 세면, 안쪽에 재고가 남아도는데도 섬은 비어 있게 된다.
#[test]
fn what_is_meant_for_the_ship_is_not_shared_out_at_home() {
    // 항구까지의 철도, 사단이 선 칸들, 적 군함, 날마다 닿아야 하는 양.
    for (rail, troops, warship, least) in [
        (3, &[20, 21, 22][..], 0, 2500),
        (3, &[20, 21, 22], 1, 1800),
        (1, &[20], 0, 900),
        (1, &[20], 1, 100), // 철도가 가늘어 항구에 모은 다음 떠난다
    ] {
        // 본토의 항구는 20 하나이고, 재고는 안쪽의 허브 23에만 있다.
        let mut world = archipelago(&[(4, warship)]);
        (world.provinces[0].factory, world.provinces[HOME].hub) = (0, 0);
        flood(&mut world, 2, &[20]);
        flood(&mut world, 15, &[]); // 섬과 본토는 땅으로 이어지지 않는다
        (world.provinces[20].hub, world.provinces[23].hub) = (2, 3);
        world.provinces[23].factory = 10;
        (20..23).for_each(|at| add_rail(&mut world, at, at + 1, rail));
        for &at in troops {
            add_division(&mut world, 0, at, None);
        }
        let mut game = Match::new(world);
        game.state.provinces[HOME].stock = 0;
        let mut days = Vec::new();
        for _ in 0..5 {
            days.push(day(&mut game, |g| {
                for d in g.state.divisions.iter_mut() {
                    // 본토의 사단은 조금씩만 쓴다. 철도가 나르는 것을 다 쓰면 섬에 갈 것이 없는 것이 맞다.
                    match d.location == p(4) {
                        true => d.strength = 1000,
                        false if d.faction == side(0) => d.strength -= 20,
                        false => {}
                    }
                }
                g.state.provinces[23].stock = 5000 * PRODUCT;
                g.state.provinces[4].stock = 0;
            }));
        }
        let least = days[1..].iter().all(|day| day.0 >= least);
        assert!(least, "rail {rail}, {warship} warships: {days:?}");
        // 배가 아직 싣지 못했어도 항구로 오는 것이 있으면 거두고 다시 걸지 않는다.
        assert!(
            warship > 0 || game.cancelled == 0,
            "{} cancelled",
            game.cancelled
        );
    }
}

/// 안쪽에서 항구까지와 항구에서 섬까지는 늘 짝으로 건다. 걸 수 있는 수가 하나만 남았으면 하나만 걸지 않고 기다린다.
#[test]
fn a_ship_and_what_feeds_it_are_ordered_together_or_not_at_all() {
    for (most, legs) in [(1, vec![]), (2, vec![(0, HOME), (HOME, PORT)])] {
        let mut world = island();
        world.rules.economy.max_sends = most;
        (world.provinces[0].factory, world.provinces[0].hub) = (0, 3);
        let mut game = Match::new(world);
        game.hurt(1, 1000);
        game.state.provinces[HOME].stock = 0;
        game.state.provinces[0].stock = 5000 * PRODUCT;
        game.look();
        game.step();
        let sends = game.state.sends[0].list.iter();
        let sends: Vec<_> = sends.map(|s| (s.from().index(), s.to().index())).collect();
        assert_eq!(sends, legs, "{most}");
    }
}

/// 항구에 닿는 대로 배에 실려 나가는 것은 항구의 자리를 차지하지 않는다. 창고의 세 배가 지나가는 동안에도 옆 칸의 공장에 쌓인 것을
/// 거기로 거둔다.
#[test]
fn what_goes_on_by_ship_takes_no_room_at_the_port() {
    let mut world = archipelago(&[(4, 0)]);
    (world.provinces[0].factory, world.provinces[HOME].hub) = (0, 0);
    flood(&mut world, 2, &[20]);
    flood(&mut world, 15, &[]); // 섬과 본토는 땅으로 이어지지 않는다
    (world.provinces[20].hub, world.provinces[21].hub) = (1, 3);
    world.provinces[4].hub = 3;
    world.provinces[19].factory = 5;
    world.rules.economy.hub_storage[0] = 600 * PRODUCT;
    add_rail(&mut world, 20, 21, 3);
    let mut game = Match::new(world);
    game.state.provinces[HOME].stock = 0;
    let mut gathered = BTreeSet::new();
    let mut passing = 0;
    for tick in 0..20 {
        game.state.divisions[0].strength = 1000;
        game.state.provinces[21].stock = 5000 * PRODUCT;
        game.state.provinces[4].stock = 0;
        if tick % 6 == 0 {
            game.state.provinces[19].stock = 400 * PRODUCT;
        }
        game.step();
        for send in &game.state.sends[0].list {
            match send.from() {
                at if at == p(19) => drop(gathered.insert(send.id)),
                at if at == p(21) => passing = passing.max(send.left / PRODUCT),
                _ => {}
            }
        }
        // 첫 것은 짝과 함께, 다음 것은 짝이 걸려 있는 동안 건다.
        assert!(tick != 1 || gathered.len() == 1, "{gathered:?}");
    }
    assert!(passing > 1500, "{passing}");
    assert_eq!(gathered.len(), 2, "{gathered:?}");
}

/// 바닷길에 하루에 지나갈 만큼만 걸고, 이미 바다에 있는 것을 세어 필요한 만큼만 보낸다.
#[test]
fn it_sends_no_more_than_the_lane_and_the_island_can_take() {
    let mut world = island();
    world.rules.naval.lane_capacity = 40 * PRODUCT;
    let mut game = Match::new(world);
    game.hurt(1, 9000);
    game.look();
    for _ in 0..300 {
        game.step();
        let sends = game.state.sends[0].list.iter();
        let afloat: i64 = sends
            .filter(|s| s.path.contains(&p(3)))
            .map(|s| s.left)
            .sum();
        assert!(afloat <= 24 * 40 * PRODUCT, "{}", afloat / PRODUCT);
    }
    // 잃은 병력 1,000과, 전선의 칸(500)과 항구(3,000)에 둘 것이다.
    assert!((2000..=4500).contains(&game.sailed), "{}", game.sailed);
}

/// 섬의 전선이 항구에서 떨어져 있다. 5가 항구, 6이 전선 뒤의 허브, 7이 사단 1이 선 전선, 8이 적의 땅이다.
fn long_island() -> World {
    let mut world = island();
    let mut last = sim::testkit::province("last".into());
    last.factory = 1;
    last.edges = vec![sim::testkit::edge(7)];
    world.provinces.push(last);
    world.provinces[7].edges.push(sim::testkit::edge(8));
    world.provinces[7].factory = 0;
    world.initial_control[7] = Some(side(0));
    world.initial_control.push(Some(side(1)));
    world.provinces[FRONT].hub = 1;
    add_rail(&mut world, FRONT, 7, 3);
    world.initial_divisions[0].location = p(7);
    world
}

/// 이미 바다에 있는 것을 센다. 다친 사단 하나를 채울 만큼만 건넌다.
#[test]
fn what_is_already_at_sea_is_not_sent_again() {
    let mut world = long_island();
    world.initial_divisions[0].location = p(FRONT); // 적과 맞대지 않아 비축을 두지 않는다
    world.provinces[FRONT].hub = 0;
    world.rules.naval.lane_capacity = 200 * PRODUCT; // 2,000이 지나가는 데 열 틱
    let mut game = Match::new(world);
    game.hurt(1, 8000);
    game.look();
    game.until("the division is whole", 100, |g| g.strength(1) == 10_000);
    game.run(20);
    assert!((2000..=2100).contains(&game.sailed), "{}", game.sailed);
}

/// 항구는 거쳐 가는 곳이다. 재고의 목표까지와 그 위로 더 채우는 것을 따로 따져도, 같은 모자람을 두 번 보내 항구에 쌓지
/// 않는다.
#[test]
fn a_port_on_the_way_does_not_pile_up() {
    let mut world = long_island();
    world.rules.naval.lane_capacity = 900 * PRODUCT;
    world.provinces[PORT].hub = 2; // 두 번 보내도 자리가 있다
    let map = Map::of(&world);
    let mut game = Match::new(world);
    let mut list = ProductionList::standard(&map);
    let stock = list.lines.iter_mut().find(|l| l.0 == Line::Stock).unwrap();
    stock.1 = true;
    game.staff.order(&Order::SetProduction(list)).unwrap();
    game.look();
    // 전선의 칸(300)과 전선 뒤의 허브(3,000의 90%)에 둘 것이다.
    game.run(100);
    assert!((2900..=3200).contains(&game.sailed), "{}", game.sailed);
}

/// 적 군함에게 많이 잃는 바닷길은 하루를 쉬고, 까닭을 알리고, 하루 뒤에 다시 보내 본다. 군함이 없어졌으면 다시 흐른다.
#[test]
fn a_lane_that_loses_too_much_rests_for_a_day() {
    let mut world = island();
    world.rules.naval.lane_capacity = 60 * PRODUCT; // 건 것이 다 지나가는 데 열 틱이 넘게
    for _ in 0..4 {
        add_division(&mut world, 1, 3, None);
        world.initial_divisions.last_mut().unwrap().unit_type = UnitTypeId(1);
    }
    let mut game = Match::new(world);
    game.hurt(1, 2000);
    game.look();
    game.until("a ship leaves", 10, |g| !g.voyages().is_empty());
    game.until("it stops", 9, |g| g.voyages().is_empty());
    let sunk = |g: &Match| g.state.factions[0].sunk.len();
    game.until("the staff has looked again", 7, |g| {
        g.lack(1) == Some(Lack::Raided)
    });
    // 하루 가까이는 조용하다.
    for _ in 0..12 {
        game.step();
        assert_eq!((game.voyages().len(), sunk(&game)), (0, 0));
    }
    game.state.divisions.truncate(1);
    game.until("it flows again", 24, |g| !g.voyages().is_empty());
    // 시험 삼아 보낸 것이 닿기까지는 아직 막힌 것으로 안다.
    game.until("the trial arrives", 20, |g| g.lack(1) != Some(Lack::Raided));
    let before = game.strength(1);
    for _ in 0..30 {
        game.step();
        assert_ne!(
            game.lack(1),
            Some(Lack::Raided),
            "잃은 것이 없는데 또 쉬었다"
        );
    }
    assert!(game.strength(1) > before + 500);
}

/// 본토의 두 항구(0, 1)에서 섬의 하나뿐인 항구(5)로 보낼 수 있고, 섬에서 사단을 여럿 만든다. 칸 `at`에 적 군함 다섯이 선다.
/// 섬에서 보이는 바다는 `vision`칸까지다.
fn blockaded_island(at: usize, vision: i32) -> Match {
    let mut world = island();
    world.rules.vision_range = vision;
    flood(&mut world, 2, &[0]);
    world.provinces[0].hub = 2;
    world.unit_types[0].raise_cost = 2000 * PRODUCT;
    for _ in 0..5 {
        add_division(&mut world, 1, at, None);
        world.initial_divisions.last_mut().unwrap().unit_type = UnitTypeId(1);
    }
    add_division(&mut world, 0, 2, None); // 7번은 우리 군함
    world.initial_divisions.last_mut().unwrap().unit_type = UnitTypeId(1);
    let mut game = Match::new(world);
    game.state.provinces[0].stock = 5000 * PRODUCT;
    game.hurt(1, 1000);
    let raise = Basic::Raise {
        at: p(PORT),
        unit_type: UnitTypeId(0),
        army: None,
        count: 3,
        by: None,
    };
    let command = Command {
        faction: side(0),
        order: raise,
    };
    let result = game.engine.step(&mut game.state, &[command]);
    assert_eq!(result.rejections, []);
    game.look();
    game
}

/// 적 군함이 보여 보내지 못하는 바닷길로도, 잃은 것이 없지만 지키는 함대가 나선다.
#[test]
fn a_fleet_clears_a_lane_that_is_shut() {
    let mut game = blockaded_island(4, 2);
    for d in &mut game.state.divisions {
        if d.location == p(4) {
            d.org = 1; // 우리 군함 하나보다 약하다
        }
    }
    let watch = Order::WatchFleet { fleet: 1, on: true };
    game.staff.order(&watch).unwrap();
    game.look();
    assert_eq!((game.sailed, game.staff.shut_ports().len()), (0, 1));
    let watch = game.staff.fleets()[0].watch.as_ref().unwrap();
    assert_eq!(watch.out.map(|out| out.at), Some(p(4)));
}

/// 적 군함이 보여 보내지 않은 바닷길은 뷰에 없다. 다시 접속해도 그 바다를 잊지 않아, 보급을 다시 따지기 전에도 함대가 나선다.
#[test]
fn a_fleet_clears_a_lane_that_was_shut_before_a_restart() {
    let mut game = blockaded_island(4, 2);
    // 우리 군함보다 약한 배 하나만 남긴다. 보급은 막는다.
    let mut foes = 0;
    game.state.divisions.retain(|d| {
        foes += usize::from(d.location == p(4));
        d.location != p(4) || foes == 1
    });
    let foe = game.state.divisions.iter_mut().find(|d| d.location == p(4));
    foe.unwrap().strength /= 2;
    game.look();
    game.reload();
    let watch = Order::WatchFleet { fleet: 1, on: true };
    game.staff.order(&watch).unwrap();
    game.look();
    let watch = game.staff.fleets()[0].watch.as_ref().unwrap();
    assert_eq!(watch.out.map(|out| out.at), Some(p(4)));
}

/// 막힌 항구로는 떠나는 항구를 바꿔 가며 다시 보내지 않는다. 막은 군함이 보이면 처음부터 보내지 않고, 보이지 않으면 하루에 조금만
/// 보내 본다. 군함이 없어지거나 내 군함이 함께 서면 하루 안에 다시 흐른다.
#[test]
fn nothing_more_is_thrown_into_a_blockade() {
    // 4는 섬의 앞바다라 한 칸만 봐도 보인다. 3은 제 칸만 보면 우리 군함이 가기 전에는 보이지 않는다.
    for (at, vision, seen) in [(4, 1, true), (3, 0, false)] {
        for escorted in [false, true] {
            let mut game = blockaded_island(at, vision);
            let view = View::build(game.engine.world(), &game.state, side(0));
            assert_eq!(view.provinces[at].visible, seen);
            let mut days = Vec::new();
            for _ in 0..5 {
                game.hurt(1, 1000);
                let mut lost = 0;
                for _ in 0..24 {
                    game.step();
                    let sunk = &game.state.factions[0].sunk;
                    lost += sunk.iter().map(|loss| loss.amount).sum::<i64>();
                }
                days.push(lost / PRODUCT);
            }
            if seen {
                assert_eq!(days, [0; 5]);
            } else {
                assert!((1..=700).contains(&days[0]), "{days:?}");
                assert!(days[1..].iter().all(|&day| day <= 100), "{days:?}");
                assert!(days[1..].iter().sum::<i64>() > 0, "{days:?}");
            }
            let raided = |g: &Match| g.lack(1) == Some(Lack::Raided);
            game.until("it says so", 7, raided);
            assert_eq!(game.staff.shut_ports(), [p(PORT)]);

            if escorted {
                let index = game.index(7);
                game.state.divisions[index].location = p(at);
            } else {
                game.state.divisions.retain(|d| d.faction == side(0));
            }
            let before = game.state.provinces[PORT].stock + game.state.provinces[FRONT].stock;
            let there = |g: &Match| g.state.provinces[PORT].stock + g.state.provinces[FRONT].stock;
            let (mut ticks, mut flowed) = (0, 0);
            while flowed < 8 {
                if escorted {
                    // 다섯을 상대로 버틴다.
                    let index = game.index(7);
                    let ship = &mut game.state.divisions[index];
                    (ship.org, ship.strength) = (600, 4000);
                }
                game.step();
                ticks += 1;
                flowed += usize::from(there(&game) > before);
                assert!(ticks <= 38, "{at} {escorted}: it does not flow again");
            }
            assert!(!raided(&game) && game.staff.shut_ports().is_empty());
        }
    }
}

/// 다시 접속해도 막힌 바다를 잊지 않는다. 몇 번을 새로고침해도 둘째 날부터는 조금만 잃는다.
#[test]
fn coming_back_does_not_forget_a_blockade() {
    for every in [24, 12, 5] {
        let mut game = blockaded_island(3, 0);
        let mut days = [0; 5];
        for tick in 0..120 {
            if tick % 24 == 0 {
                game.hurt(1, 1000);
            }
            game.step();
            let sunk = &game.state.factions[0].sunk;
            days[tick / 24] += sunk.iter().map(|loss| loss.amount).sum::<i64>() / PRODUCT;
            if tick >= 24 && tick % every == 0 {
                game.reload();
                assert_eq!(game.staff.shut_ports(), [p(PORT)], "{every} {tick}");
            }
        }
        assert!(days[1..].iter().all(|&day| day <= 200), "{every}: {days:?}");
        assert!(days[2..].iter().sum::<i64>() > 0, "{every}: {days:?}");
    }
}

/// 섬들이 저마다 제 앞바다를 두고 본토의 앞바다 2에 이어진다. 앞바다마다 적 군함이 `(섬, 척수)`만큼 서고, 섬에서는 보이지
/// 않는다. 섬마다 사단 하나가 있고 차례대로 번호 1, 2, …를 받는다.
fn archipelago(islands: &[(usize, usize)]) -> World {
    let mut world = grid(32, 1, 2, 0);
    world.unit_types = vec![infantry(), warship()];
    world.rules.vision_range = 0;
    world.initial_stock = 0;
    for (index, province) in world.provinces.iter_mut().enumerate() {
        (province.factory, province.hub) = (0, 0);
        for edge in &mut province.edges {
            edge.rail = None;
        }
        world.initial_control[index] = Some(side(usize::from(index == 31)));
    }
    flood(&mut world, 2, &[1]);
    for &(island, _) in islands {
        flood(&mut world, island - 1, &[2, island]);
        world.provinces[island].hub = 2;
    }
    (world.provinces[0].factory, world.provinces[31].factory) = (10, 1);
    world.provinces[HOME].hub = 2;
    add_rail(&mut world, 0, HOME, 3);
    for &(island, _) in islands {
        add_division(&mut world, 0, island, None);
    }
    for &(island, ships) in islands {
        for _ in 0..ships {
            add_division(&mut world, 1, island - 1, None);
            world.initial_divisions.last_mut().unwrap().unit_type = UnitTypeId(1);
        }
    }
    world
}

/// 한 바다에서 많이 잃어도, 같은 때 다른 바다에서 조금 잃은 길까지 쉬게 하지는 않는다.
#[test]
fn a_blockade_does_not_close_the_other_lanes() {
    let mut world = archipelago(&[(7, 1), (4, 4)]);
    flood(&mut world, 6, &[HOME]); // 본토에서 바로도 간다. 두 길이 같은 구간을 나눠 쓰지 않는다.
    let mut game = Match::new(world);
    (1..=2).for_each(|id| game.hurt(id, 1000));
    // 4를 막을 군함은 두 길이 함께 흐르기 시작한 다음에 온다.
    let blockade = game.state.divisions.split_off(3);
    assert!(blockade.iter().all(|d| d.location == p(3)));
    game.look();
    let both = |g: &Match| [(1, 4), (1, 7)].iter().all(|way| g.voyages().contains(way));
    game.until("both lanes are in use", 100, both);
    game.state.divisions.extend(blockade);
    game.look();
    let lost = |g: &Match| g.state.factions[0].sunk.len();
    game.until("both lose in one tick", 24, |g| lost(g) == 2);
    game.until("one rests", 24, |g| !g.staff.shut_ports().is_empty());
    assert_eq!(game.staff.shut_ports(), [p(4)]);
}

/// 막힌 항구가 여럿이어도 시험은 나라 전체에서 하나씩이다. 항구가 많다고 그만큼 더 잃지 않는다.
#[test]
fn many_blockaded_ports_do_not_multiply_the_losses() {
    let world = archipelago(&[4, 7, 10, 13, 16, 19, 22, 25].map(|island| (island, 2)));
    let mut game = Match::new(world);
    let mut days = [0; 16];
    for tick in 0..384 {
        if tick % 24 == 0 {
            (1..=8).for_each(|id| game.hurt(id, 1000));
        }
        if tick == 96 {
            // 가장 먼 섬의 바다만 열린다.
            game.state
                .divisions
                .retain(|d| d.faction == side(0) || d.location != p(24));
        }
        game.step();
        // 막힌 바다는 막힌 것으로 남는다. 시험할 것을 모으느라 열린 바다로 갈 재고를 쥐면, 재고가 없는 것으로 오락가락한다.
        assert!(
            tick < 200 || game.staff.shut_ports().contains(&p(4)),
            "{tick}"
        );
        let sunk = &game.state.factions[0].sunk;
        days[tick / 24] += sunk.iter().map(|loss| loss.amount).sum::<i64>() / PRODUCT;
    }
    assert!(days[1..].iter().all(|&day| day <= 200), "{days:?}");
    // 열린 곳은 차례가 와서 찾아낸다.
    assert!(!game.staff.shut_ports().contains(&p(25)), "{days:?}");
}

/// 군함 하나는 견딘다. 보이지 않아도, 보여도 그렇다.
#[test]
fn one_warship_does_not_stop_a_lane() {
    for (vision, seed) in [(0, 5), (0, 6), (0, 7), (3, 8)] {
        one_warship(vision, seed);
    }
}

fn one_warship(vision: i32, seed: u64) {
    let mut world = island();
    world.rules.vision_range = vision;
    add_division(&mut world, 1, 3, None);
    world.initial_divisions.last_mut().unwrap().unit_type = UnitTypeId(1);
    let mut game = Match::new(world);
    game.state.seed = seed;
    game.hurt(1, 1000);
    game.look();
    game.until("a ship leaves", 10, |g| !g.voyages().is_empty());
    let mut lost = false;
    for tick in 0..96 {
        if tick % 6 == 0 {
            game.hurt(1, 1000);
            game.state.provinces[HOME].stock = 5000 * PRODUCT;
        }
        game.step();
        lost |= !game.state.factions[0].sunk.is_empty();
        assert_ne!(game.lack(1), Some(Lack::Raided), "{vision} {seed} {tick}");
    }
    assert!(
        lost,
        "아무것도 잃지 않았으면 이 검사는 아무것도 보지 않는다"
    );
}

/// 항구 앞의 다친 군함은 그 항구의 재고로 고치므로, 참모가 그 항구를 채운다.
#[test]
fn a_port_with_a_damaged_warship_is_stocked() {
    let mut world = island();
    world.provinces[0].hub = 2;
    world.initial_divisions.clear();
    add_division(&mut world, 0, 0, None);
    add_division(&mut world, 0, 2, None);
    world.initial_divisions[1].unit_type = UnitTypeId(1);
    let mut game = Match::new(world);
    game.state.provinces[HOME].stock = 0;
    game.state.provinces[0].stock = 3500 * PRODUCT; // 넘쳐서 옮길 만큼은 아니다
    game.hurt(2, 1000);
    game.look();
    assert_eq!(game.lack(2), Some(Lack::Coming));
    game.until("the warship is whole", 200, |g| g.strength(2) == 4000);
    // 항구를 떠나 있으면 채울 곳이 없다. 모자란 것으로 세지 않는다.
    game.hurt(2, 1000);
    let index = game.index(2);
    game.state.divisions[index].location = p(3);
    game.look();
    game.run(10);
    assert_eq!((game.strength(2), game.lack(2)), (1000, None));
}

/// 다른 바다로 이어지지 않은 한 칸짜리 바다는 두 허브가 마주하고 있어도 건너 보내지 않는다. 거기는 항구가 아니다(rules.md §11.1).
#[test]
fn nothing_is_sent_over_a_closed_bay() {
    for closed in [false, true] {
        let mut world = island();
        flood(&mut world, 2, &[1, PORT]);
        for (sea, other) in [(2, 3), (3, 2)] {
            if closed {
                world.provinces[sea].lanes.retain(|l| l.to != p(other));
            }
        }
        let mut g = Match::new(world);
        g.hurt(1, 3000);
        g.look();
        let mut sailed = false;
        for _ in 0..100 {
            g.step();
            sailed |= !g.voyages().is_empty();
        }
        assert_eq!(sailed, !closed);
    }
}

/// 보낼 수 있는 항구가 여럿이면 가까운 데서 보낸다. 번호가 작은 데서가 아니다.
#[test]
fn it_sends_from_the_nearest_port() {
    let mut world = island();
    flood(&mut world, 2, &[0]);
    for (at, to) in [(0, 2), (2, 0)] {
        let lanes = &mut world.provinces[at].lanes;
        lanes.iter_mut().find(|l| l.to == p(to)).unwrap().distance = 90;
    }
    world.provinces[0].hub = 2;
    let mut game = Match::new(world);
    game.state.provinces[0].stock = 5000 * PRODUCT;
    game.hurt(1, 9000);
    game.look();
    game.until("a ship leaves", 10, |g| !g.voyages().is_empty());
    for path in game.voyages() {
        assert_eq!(path.0, HOME);
    }
}

/// 싸우고 있는 항구에서는 군함을 고치지 못한다. 배에 오르는 사단에게는 보내지 않는다. 떠난 항구에 보급이 와도 받지 못한다.
#[test]
fn what_cannot_be_reached_is_not_supplied() {
    let mut world = island();
    add_division(&mut world, 0, 4, None);
    world.initial_divisions.last_mut().unwrap().unit_type = UnitTypeId(1);
    add_division(&mut world, 1, 7, None);
    for fought in [false, true] {
        let mut game = Match::new(world.clone());
        game.hurt(2, 1000);
        if fought {
            let index = game.index(3);
            game.state.divisions[index].location = p(PORT);
        }
        game.look();
        assert_eq!(game.lack(2).is_none(), fought, "{:?}", game.lack(2));
    }
    for boards in [false, true] {
        let mut game = Match::new(world.clone());
        game.hurt(1, 1000);
        let index = game.index(1);
        game.state.divisions[index].location = p(PORT);
        if boards {
            game.state.divisions[index].path = [p(4)].into();
        }
        game.look();
        assert_eq!(game.lack(1).is_none(), boards, "{:?}", game.lack(1));
    }
}

/// 받는 항구에 들어갈 만큼만 보낸다. 더 보내면 항구 앞에서 길을 막고 선다.
#[test]
fn no_more_is_sent_than_the_port_can_hold() {
    let mut world = island();
    let room = 300 * PRODUCT;
    world.rules.economy.hub_storage[0] = room;
    let mut game = Match::new(world);
    game.hurt(1, 1000);
    game.look();
    let mut sailed = false;
    for tick in 0..100 {
        game.step();
        let sends = game.state.sends[0].list.iter();
        let coming: i64 = sends
            .filter(|s| s.to() == p(PORT))
            .map(|s| s.left + s.moved - s.lost)
            .sum();
        sailed |= coming > 0;
        assert!(coming <= room, "tick {tick}: {coming}");
    }
    assert!(sailed);
}

/// 바닷길 전체로 센다. 군함이 한 척씩 여러 칸에 흩어져 있어도 한 칸에 모인 것과 같다. 다시 접속해도 잊지 않는다.
#[test]
fn warships_spread_over_a_lane_stop_it_together() {
    for vision in [0, 3] {
        let mut world = island();
        world.rules.vision_range = vision;
        for sea in [2, 3, 4] {
            add_division(&mut world, 1, sea, None);
            world.initial_divisions.last_mut().unwrap().unit_type = UnitTypeId(1);
        }
        let mut game = Match::new(world);
        let mut days = [0; 6];
        for tick in 0..144 {
            if tick % 24 == 0 {
                game.hurt(1, 1000);
            }
            game.step();
            let sunk = &game.state.factions[0].sunk;
            days[tick / 24] += sunk.iter().map(|loss| loss.amount).sum::<i64>() / PRODUCT;
        }
        assert_eq!(game.staff.shut_ports(), [p(PORT)], "{vision}");
        game.reload();
        assert_eq!(game.staff.shut_ports(), [p(PORT)], "{vision}");
        let most = if vision == 0 { 200 } else { 0 };
        assert!(
            days[1..].iter().all(|&day| day <= most),
            "{vision}: {days:?}"
        );
    }
}

/// 잃은 바다 칸에 내 군함을 세우면 바로 다시 보낸다. 다른 칸이 보이지 않아도 된다. 엉뚱한 칸에 세우면 시험할 때까지 기다린다.
#[test]
fn an_escort_where_it_was_lost_opens_the_lane_at_once() {
    for (escort, opens) in [(3, true), (4, false)] {
        let mut world = island();
        world.rules.vision_range = 0;
        for _ in 0..3 {
            add_division(&mut world, 1, 3, None);
        }
        add_division(&mut world, 0, escort, None);
        for division in &mut world.initial_divisions[1..] {
            division.unit_type = UnitTypeId(1);
        }
        let mut game = Match::new(world);
        game.hurt(1, 1000);
        let ours = game.state.divisions.split_off(4); // 아직 오지 않았다
        game.look();
        game.until("it rests", 20, |g| g.staff.shut_ports() == [p(PORT)]);
        game.state.divisions.extend(ours);
        game.look();
        let mut flows = false;
        for _ in 0..8 {
            game.step();
            flows |= !game.voyages().is_empty();
        }
        assert_eq!(flows, opens, "{escort}");
    }
}

/// 조금씩 지나가면 군함 하나도 모두 가라앉힌다. 한 틱에 잃는 것이 적어도, 닿는 것이 없으면 쉰다.
#[test]
fn a_trickle_that_never_arrives_is_stopped() {
    let mut world = island();
    world.rules.vision_range = 0;
    world.provinces[0].hub = 2;
    world.rules.economy.rail_capacity.fill(20 * PRODUCT);
    add_division(&mut world, 1, 3, None);
    world.initial_divisions.last_mut().unwrap().unit_type = UnitTypeId(1);
    let mut game = Match::new(world);
    game.state.provinces[HOME].stock = 0;
    game.state.provinces[0].stock = 5000 * PRODUCT;
    let mut days = [0; 5];
    for tick in 0..120 {
        if tick % 24 == 0 {
            game.hurt(1, 1000);
        }
        game.state.provinces[HOME].stock = 0; // 모아서 한꺼번에 싣지 못한다
        game.step();
        let sunk = &game.state.factions[0].sunk;
        days[tick / 24] += sunk.iter().map(|loss| loss.amount).sum::<i64>() / PRODUCT;
    }
    assert!(days[0] > 0, "{days:?}");
    assert!(days.iter().all(|&day| day <= 200), "{days:?}");
    // 군함이 떠나면, 한꺼번에 보낼 수 없는 길이라도 하루 뒤에는 다시 흐른다.
    game.state.divisions.truncate(1);
    game.hurt(1, 1000);
    game.until("it flows again", 40, |g| !g.voyages().is_empty());
}

/// 보이는 군함에게 잃은 것은 항구를 쉬게 하지 않는다. 그 군함이 물러나면, 길에 보이지 않는 바다가 있어도 바로 잇는다.
#[test]
fn a_loss_to_ships_in_sight_ends_with_them() {
    let mut world = island();
    world.rules.vision_range = 1; // 4는 보이고 3은 보이지 않는다
    add_division(&mut world, 0, FRONT, None);
    for _ in 0..4 {
        add_division(&mut world, 1, 4, None);
        world.initial_divisions.last_mut().unwrap().unit_type = UnitTypeId(1);
    }
    let mut game = Match::new(world);
    let ships = game.state.divisions.split_off(2);
    game.hurt(1, 1000);
    game.hurt(2, 1000);
    game.look();
    game.until("supplies are at sea", 10, |g| {
        let sends = &g.state.sends[0].list;
        sends.iter().any(|s| s.moved > 0 && s.left > 0)
    });
    game.state.divisions.extend(ships); // 바다에 있는 것을 친다
    game.step();
    assert!(!game.state.factions[0].sunk.is_empty());
    game.run(7);
    assert_eq!(game.staff.shut_ports(), [p(PORT)]);
    game.state.divisions.truncate(2);
    game.look();
    game.until("it flows again", 8, |g| !g.voyages().is_empty());
}

/// 모자란 것이 조금이라도 시험은 제 양만큼 보낸다. 덜 보내면 군함 하나가 다 가라앉혀, 견딜 만한 바다를 영영 막힌 것으로 안다.
#[test]
fn a_small_need_is_tried_with_a_full_trial() {
    let mut world = long_island();
    world.rules.vision_range = 0;
    world.initial_divisions[0].location = p(FRONT); // 적과 맞대지 않아 비축을 두지 않는다
    world.provinces[FRONT].hub = 0;
    for _ in 0..3 {
        add_division(&mut world, 1, 3, None);
        world.initial_divisions.last_mut().unwrap().unit_type = UnitTypeId(1);
    }
    let mut game = Match::new(world);
    game.hurt(1, 5000);
    game.look();
    game.until("it rests", 30, |g| g.staff.shut_ports() == [p(PORT)]);
    game.state.divisions.truncate(2); // 하나만 남는다
    for _ in 0..60 {
        game.hurt(1, 9945);
        game.state.provinces[PORT].stock = 0;
        game.step();
        if game.staff.shut_ports().is_empty() && game.lack(1) == Some(Lack::Coming) {
            return;
        }
    }
    panic!("시험이 닿지 않는다");
}

/// 하루 동안 섬에 닿은 양과 바다에서 잃은 양(생산품).
fn day(game: &mut Match, mut each: impl FnMut(&mut Match)) -> (i64, i64) {
    let (mut arrived, mut lost) = (0, 0);
    for _ in 0..24 {
        each(game);
        game.step();
        let world = game.engine.world();
        for send in &game.state.sends[0].list {
            if send.path.iter().any(|&at| world.is_sea(at)) {
                arrived += send.moved - send.lost;
                lost += send.lost;
            }
        }
    }
    (arrived / PRODUCT, lost / PRODUCT)
}

/// 보내는 항구에 재고가 조금씩만 들어와도 군함 하나에 길이 닫히지 않는다. 모아서 보내므로 날마다 닿는다.
#[test]
fn one_warship_does_not_stop_a_lane_from_a_dry_port() {
    for seed in 1..=6 {
        let mut world = island();
        world.rules.vision_range = 0;
        world.provinces[0].factory = 0;
        world.provinces[7].factory = 1;
        add_division(&mut world, 1, 3, None);
        world.initial_divisions.last_mut().unwrap().unit_type = UnitTypeId(1);
        let mut game = Match::new(world);
        game.state.seed = seed;
        game.state.provinces[HOME].stock = 1000 * PRODUCT;
        let mut days = Vec::new();
        for _ in 0..10 {
            days.push(day(&mut game, |g| {
                g.hurt(1, 1000);
                g.state.provinces[HOME].stock += 10 * PRODUCT;
                g.state.provinces[PORT].stock = 0;
                g.state.provinces[FRONT].stock = 0;
            }));
        }
        // 날마다 떠난 것의 셋에 하나는 닿는다.
        let flows = |&(arrived, lost): &(i64, i64)| arrived * 2 > lost;
        assert!(days.iter().all(flows), "{seed}: {days:?}");
    }
}

/// 항구의 공장이 많이 만들어도, 다 쌓인 다음에 보낸다. 만들 것을 믿고 보내면 틱마다 만든 만큼만 떠나 모두 가라앉는다.
#[test]
fn a_dry_port_that_makes_much_waits_for_a_full_load_too() {
    for seed in 1..=6 {
        let mut world = island();
        world.rules.vision_range = 0;
        (world.provinces[0].factory, world.provinces[HOME].factory) = (0, 3);
        add_division(&mut world, 1, 3, None);
        world.initial_divisions.last_mut().unwrap().unit_type = UnitTypeId(1);
        let mut game = Match::new(world);
        game.state.seed = seed;
        game.state.provinces[HOME].stock = 0;
        let mut days = Vec::new();
        for _ in 0..10 {
            days.push(day(&mut game, |g| {
                g.hurt(1, 1000);
                g.state.provinces[PORT].stock = 0;
                g.state.provinces[FRONT].stock = 0;
            }));
        }
        let flows = |&(arrived, lost): &(i64, i64)| arrived * 2 > lost;
        assert!(
            days[0].0 > 0 && days[1..].iter().all(flows),
            "{seed}: {days:?}"
        );
    }
}

/// 군함 하나가 길의 칸들을 옮겨 다녀도 둘로 세지 않는다. 앞에 있던 칸을 잃지 않고 지나가면 그 칸은 잊는다.
#[test]
fn a_warship_that_moves_along_the_lane_counts_once() {
    let mut world = island();
    world.rules.vision_range = 0;
    add_division(&mut world, 1, 3, None);
    world.initial_divisions.last_mut().unwrap().unit_type = UnitTypeId(1);
    let mut game = Match::new(world);
    let (mut at, mut arrived) = (0, 0);
    for _ in 0..6 {
        let (came, lost) = day(&mut game, |g| {
            g.hurt(1, 1000);
            g.state.provinces[HOME].stock = 5000 * PRODUCT;
            g.state.provinces[PORT].stock = 0;
            g.state.divisions[1].location = p([2, 3, 4][at / 9 % 3]);
            at += 1;
        });
        assert!(lost > 0 && game.staff.shut_ports().is_empty());
        arrived += came;
    }
    assert!(arrived > 6 * 24 * 100, "{arrived}");
}

/// 먼 길이 군함 하나씩 있는 두 칸을 지나면 그 길만 쉰다. 그 가운데 한 칸만 지나는 가까운 길은 군함 하나를 만날 뿐이라 계속
/// 흐른다. 두 척이 그 함께 지나는 칸에 모이면 둘 다 쉰다.
#[test]
fn a_long_way_past_two_warships_does_not_close_a_short_one_past_one() {
    for together in [false, true] {
        let mut world = grid(8, 1, 2, 0);
        world.unit_types = vec![infantry(), warship()];
        world.unit_types[0].raise_cost = 2000 * PRODUCT;
        world.rules.vision_range = 0;
        world.initial_stock = 0;
        for (index, province) in world.provinces.iter_mut().enumerate() {
            (province.factory, province.hub) = (0, 0);
            for edge in &mut province.edges {
                edge.rail = None;
            }
            world.initial_control[index] = Some(side(usize::from(index == 7)));
        }
        // 0 - 3 - 5와 1 - 2 - 3 - 5
        flood(&mut world, 2, &[1, 3]);
        flood(&mut world, 3, &[0, 5]);
        flood(&mut world, 4, &[]);
        (world.provinces[0].factory, world.provinces[7].factory) = (10, 1);
        for port in [0, 1, 5] {
            world.provinces[port].hub = 2;
        }
        add_division(&mut world, 0, 5, None);
        for at in [if together { 3 } else { 2 }, 3] {
            add_division(&mut world, 1, at, None);
            world.initial_divisions.last_mut().unwrap().unit_type = UnitTypeId(1);
        }
        let mut game = Match::new(world);
        let (mut long, mut shut) = (Vec::new(), 0);
        for tick in 0..120 {
            game.hurt(1, 1000);
            game.state.provinces[0].stock = 120 * PRODUCT;
            game.state.provinces[1].stock = 5000 * PRODUCT;
            game.state.provinces[5].stock = 0;
            game.step();
            let sends = &game.state.sends[0].list;
            if sends.iter().any(|s| s.moved > 0 && s.path.contains(&p(2))) {
                long.push(tick);
            }
            shut += usize::from(!game.staff.shut_ports().is_empty());
        }
        if together {
            assert!(shut > 90, "{shut}");
            continue;
        }
        assert_eq!(shut, 0);
        // 먼 길은 날마다 한두 틱 가 보고 쉰다.
        assert!((1..=12).contains(&long.len()), "{long:?}");
    }
}

/// 조금씩 잘 지나가던 길이 막히면 바로 거둔다. 그때까지 닿은 것이 많아도 그렇다.
#[test]
fn a_trickle_that_is_cut_stops_at_once() {
    let mut world = island();
    world.rules.vision_range = 0;
    world.provinces[0].hub = 2;
    world.rules.economy.rail_capacity.fill(60 * PRODUCT);
    for _ in 0..3 {
        add_division(&mut world, 1, 3, None);
        world.initial_divisions.last_mut().unwrap().unit_type = UnitTypeId(1);
    }
    let mut game = Match::new(world);
    let ships = game.state.divisions.split_off(1);
    let need = |g: &mut Match| {
        g.hurt(1, 1000);
        g.state.provinces[HOME].stock = 0;
        g.state.provinces[0].stock = 5000 * PRODUCT;
        g.state.provinces[PORT].stock = 0;
    };
    let open = day(&mut game, need);
    game.state.divisions.extend(ships);
    let cut = day(&mut game, need);
    assert!(open.0 > 1000 && open.1 == 0, "{open:?}");
    assert!((1..=72).contains(&cut.1), "{cut:?}");
}

/// 한 항구에 바닷길이 둘이면 막힌 길만 쉰다. 다른 길로 많이 닿아도 막힌 길에서 잃는 것이 가려지지 않는다.
#[test]
fn a_port_with_two_lanes_closes_the_blockaded_one() {
    let mut world = grid(8, 1, 2, 0);
    world.unit_types = vec![infantry(), warship()];
    world.unit_types[0].raise_cost = 2000 * PRODUCT;
    world.rules.vision_range = 0;
    world.initial_stock = 0;
    for (index, province) in world.provinces.iter_mut().enumerate() {
        (province.factory, province.hub) = (0, 0);
        for edge in &mut province.edges {
            edge.rail = None;
        }
        world.initial_control[index] = Some(side(usize::from(index == 7)));
    }
    // 0 - 2 - 5, 1 - 3 - 5. 두 앞바다는 먼바다 4에서 만난다.
    flood(&mut world, 2, &[0, 5]);
    flood(&mut world, 3, &[1, 5]);
    flood(&mut world, 4, &[2, 3]);
    (world.provinces[0].factory, world.provinces[7].factory) = (10, 1);
    for port in [0, 1, 5] {
        world.provinces[port].hub = 2;
    }
    add_division(&mut world, 0, 5, None);
    for _ in 0..2 {
        add_division(&mut world, 1, 3, None);
        world.initial_divisions.last_mut().unwrap().unit_type = UnitTypeId(1);
    }
    let mut game = Match::new(world);
    let mut days = Vec::new();
    for _ in 0..3 {
        days.push(day(&mut game, |g| {
            g.hurt(1, 1000);
            g.state.provinces[0].stock = 240 * PRODUCT;
            g.state.provinces[1].stock = 5000 * PRODUCT;
            g.state.provinces[5].stock = 0;
        }));
    }
    assert!(days.iter().all(|day| day.0 > 2000), "{days:?}");
    assert!((1..=200).contains(&days[0].1), "{days:?}");
    assert!(days[1..].iter().all(|day| day.1 <= 100), "{days:?}");
}

/// 막혔던 바다에 군함이 하나만 남으면, 보내는 항구가 말라 있어도 시험이 닿는다. 한꺼번에 나갈 만큼 모인 다음에 시험하기 때문이다.
#[test]
fn a_trial_from_a_dry_port_waits_for_a_full_load() {
    let mut world = island();
    world.rules.vision_range = 0;
    world.provinces[0].factory = 0;
    for _ in 0..3 {
        add_division(&mut world, 1, 3, None);
        world.initial_divisions.last_mut().unwrap().unit_type = UnitTypeId(1);
    }
    let mut game = Match::new(world);
    let trickle = |g: &mut Match| {
        g.hurt(1, 1000);
        g.state.provinces[HOME].stock += 10 * PRODUCT;
        g.state.provinces[PORT].stock = 0;
        g.state.provinces[FRONT].stock = 0;
    };
    game.state.provinces[HOME].stock = 500 * PRODUCT;
    day(&mut game, trickle);
    assert_eq!(game.staff.shut_ports(), [p(PORT)]);
    game.state.divisions.truncate(2);
    // 한 번에 나갈 만큼이 없으면 시험하지 않는다.
    let little = |g: &mut Match| {
        trickle(g);
        g.state.provinces[HOME].stock = 60 * PRODUCT;
    };
    assert_eq!([(); 2].map(|()| day(&mut game, little)), [(0, 0); 2]);
    day(&mut game, trickle);
    for _ in 0..4 {
        let (arrived, lost) = day(&mut game, trickle);
        assert!(arrived * 2 > lost, "{arrived} {lost}");
    }
}

/// 철도가 가늘어, 군함이 있는 바다로 갈 것을 본토의 항구 20에 모았다가 보내는 판. 재고는 안쪽의 허브 23에 있고, 섬 4의 사단은 조금
/// 비어 있다. 하루가 지날 때마다 닿은 양을 돌려주고, 틱마다 `each`를 부른다.
fn gathering_days(warships: usize, mut each: impl FnMut(&Match)) -> Vec<i64> {
    let mut world = archipelago(&[(4, warships)]);
    (world.provinces[0].factory, world.provinces[HOME].hub) = (0, 0);
    flood(&mut world, 2, &[20]);
    flood(&mut world, 15, &[]); // 섬과 본토는 땅으로 이어지지 않는다
    (world.provinces[20].hub, world.provinces[23].hub) = (2, 3);
    (20..23).for_each(|at| add_rail(&mut world, at, at + 1, 1));
    add_division(&mut world, 0, 20, None);
    let mut game = Match::new(world);
    game.state.provinces[HOME].stock = 0;
    let mut one = |game: &mut Match| {
        let arrived = day(game, |g| {
            for d in &mut g.state.divisions {
                match d.location {
                    at if at == p(4) => d.strength = 9700,
                    at if at == p(20) => d.strength -= 20,
                    _ => {}
                }
            }
            g.state.provinces[23].stock = 5000 * PRODUCT;
            g.state.provinces[4].stock = 0;
            each(g);
        });
        arrived.0
    };
    (0..5).map(|_| one(&mut game)).collect()
}

/// 항구의 사단이 쓸 것으로 오고 있는 것을 배의 몫이 모인 것으로 세지 않는다. 세면 그만큼 덜 모아, 배가 늦게 떠난다.
#[test]
fn what_the_troops_at_the_port_will_use_is_not_gathered_for_the_ship() {
    let days = gathering_days(1, |_| {});
    assert!(days[1..].iter().all(|&day| day >= 150), "{days:?}");
}

/// 모았다가 보내는 동안에는 배가 없는 틱에도, 어느 항구에 어디로 갈 것을 모으는지 말한다. 군함이 없으면 모으지 않는다.
#[test]
fn a_port_tells_what_it_gathers_for() {
    let mut idle = 0;
    gathering_days(1, |game| {
        let sails = !game.voyages().is_empty();
        if game.state.tick > 24 && !sails {
            assert_eq!(game.staff.gathering_ports(), [(p(20), p(4))]);
            idle += 1;
        }
    });
    assert!(idle > 48, "{idle}");
    gathering_days(0, |game| assert_eq!(game.staff.gathering_ports(), []));
}

/// 모으는 중이라고 말한 두 항구 사이로는 하루 안에 배가 떠난다. 두 땅에 항구가 둘씩이어도, 다른 항구가 가져갈 것을 온다고
/// 말하지 않는다.
#[test]
fn a_ship_leaves_within_a_day_between_the_ports_that_are_told() {
    // 앞의 항구로 가는 철도, 섬의 두 허브, 레벨 1 허브의 창고, 섬의 사단에 남은 병력, 섬이 적과 맞닿는가.
    let scenes = [
        (1, [2, 2], 2000, 9700, false),
        (2, [2, 2], 2000, 9000, false), // 앞의 항구에서는 모으지 않고 바로 싣는다
        (1, [1, 1], 300, 9700, false),  // 첫 짝의 섬 쪽 항구가 곧 찬다
        (1, [1, 1], 300, 9700, true),   // 전선을 채우느라 한 번 더 모은다
        (1, [1, 3], 60, 9700, false),   // 첫 짝의 섬 쪽 항구에는 한꺼번에 받을 자리가 없다
    ];
    for (rail, hubs, storage, strength, front) in scenes {
        let mut world = archipelago(&[(4, 1)]);
        world.rules.economy.hub_storage[0] = storage * PRODUCT;
        (world.provinces[0].factory, world.provinces[HOME].hub) = (0, 0);
        flood(&mut world, 2, &[20, 24]);
        flood(&mut world, 3, &[5]);
        flood(&mut world, 15, &[]); // 섬과 본토는 땅으로 이어지지 않는다
        for (at, hub) in [(4, hubs[0]), (5, hubs[1]), (20, 2), (22, 3), (24, 1)] {
            world.provinces[at].hub = hub;
        }
        world.provinces[24].factory = 1;
        (20..22).for_each(|at| add_rail(&mut world, at, at + 1, rail));
        (22..24).for_each(|at| add_rail(&mut world, at, at + 1, 1));
        add_rail(&mut world, 4, 5, 1);
        add_division(&mut world, 0, 5, None);
        if front {
            world.initial_control[6] = Some(side(1));
        }
        let mut game = Match::new(world);
        game.state.provinces[HOME].stock = 0;
        let (mut told, mut left) = (Vec::new(), Vec::new());
        let mut seen = BTreeSet::new();
        for _ in 0..6 * 24 {
            for division in &mut game.state.divisions {
                if [p(4), p(5)].contains(&division.location) {
                    division.strength = strength;
                }
            }
            game.state.provinces[22].stock = 5000 * PRODUCT;
            (game.state.provinces[4].stock, game.state.provinces[5].stock) = (0, 0);
            game.step();
            let tick = game.state.tick;
            let pairs = game.staff.gathering_ports();
            assert!(pairs.len() <= 1, "{hubs:?} {storage}: {tick} {pairs:?}");
            told.extend(pairs.iter().map(|&pair| (tick, pair)));
            for send in &game.state.sends[0].list {
                let sails = send.path.contains(&p(2)) || send.path.contains(&p(3));
                if sails && seen.insert(send.id) {
                    left.push((tick, (send.from(), send.to())));
                }
            }
        }
        for (tick, pair) in told.iter().filter(|(tick, _)| *tick <= 5 * 24) {
            let mut ships = left.iter().filter(|(_, ship)| ship == pair);
            let soon = ships.any(|(at, _)| (tick + 1..=tick + 24).contains(at));
            assert!(soon, "{rail} {hubs:?} {storage}: {tick} {pair:?}");
        }
        if rail == 1 {
            assert!(told.len() > 100, "{hubs:?} {storage}: {}", told.len());
        }
    }
}

/// 시험할 만큼이 항구에 없고 안쪽의 철도가 가늘어도, 항구로 모은 다음에 시험한다. 그러지 않으면 군함이 떠난 뒤에도 바닷길이
/// 끝내 열리지 않는다. 항구에 조금 남아 있어도 같다.
#[test]
fn a_trial_is_gathered_at_a_dry_port() {
    // 섬에 자리가 100뿐이면, 60이 있을 때 채울 것이 가장 작은 보내기보다 적다.
    for (left_at_port, room) in [(0, 3000), (60, 3000), (60, 100)] {
        let mut world = island();
        world.rules.economy.hub_storage[0] = room * PRODUCT;
        world.rules.vision_range = 0;
        (world.provinces[0].factory, world.provinces[0].hub) = (0, 2);
        add_rail(&mut world, 0, HOME, 1);
        for _ in 0..3 {
            add_division(&mut world, 1, 3, None);
            world.initial_divisions.last_mut().unwrap().unit_type = UnitTypeId(1);
        }
        let mut game = Match::new(world);
        day(&mut game, |g| g.hurt(1, 1000));
        assert_eq!(game.staff.shut_ports(), [p(PORT)]);
        game.state.divisions.truncate(1);
        game.state.provinces[HOME].stock = left_at_port * PRODUCT;
        game.state.provinces[0].stock = 5000 * PRODUCT;
        let mut arrived = 0;
        for _ in 0..3 {
            arrived += day(&mut game, |g| {
                g.hurt(1, 1000);
                g.state.provinces[PORT].stock = 0;
                g.state.provinces[FRONT].stock = 0;
            })
            .0;
        }
        assert_eq!(game.staff.shut_ports(), [], "{left_at_port}");
        assert!(arrived > 200, "{left_at_port}: {arrived}");
    }
}

/// 시험 삼아 보낸 것이 앞의 칸에서 다 가라앉으면, 가 보지 못한 뒤의 칸은 열린 것이 아니다. 그 칸만 지나는 다른 길도 시험부터
/// 한다.
#[test]
fn a_trial_lost_on_the_way_opens_nothing_beyond() {
    const OTHER: usize = 20;
    let mut world = archipelago(&[(10, 2)]);
    flood(&mut world, 9, &[OTHER]);
    flood(&mut world, 15, &[]); // 섬과 다른 항구는 땅으로 이어지지 않는다
    world.provinces[OTHER].hub = 2;
    for _ in 0..5 {
        add_division(&mut world, 1, 2, None);
        world.initial_divisions.last_mut().unwrap().unit_type = UnitTypeId(1);
    }
    let mut game = Match::new(world);
    // 앞의 칸은 첫날에 둘이고, 시험할 때는 다섯이라 남김없이 가라앉힌다.
    let mut more = game.state.divisions.split_off(5);
    game.look();
    let mut crossed = false;
    for tick in 0..96 {
        game.hurt(1, 1000);
        game.state.provinces[10].stock = 0;
        if tick == 12 {
            game.state.divisions.append(&mut more);
            game.look();
        }
        game.step();
        let sunk = &game.state.factions[0].sunk;
        if crossed && !sunk.is_empty() {
            assert!(sunk[0].amount <= 100 * PRODUCT, "{sunk:?}");
            return;
        }
        // 첫 시험을 잃은 다음에야 다른 항구에 재고가 생긴다.
        if tick > 24 && !crossed && !sunk.is_empty() {
            assert_eq!((sunk.len(), sunk[0].at), (1, p(2)), "다 가라앉아야 한다");
            crossed = true;
            game.state.provinces[HOME].stock = 0;
            game.state.provinces[0].stock = 0;
            game.state.provinces[OTHER].stock = 3000 * PRODUCT;
        }
    }
    panic!("다시 시험하지 않았다");
}

/// 받는 항구에 자리가 조금뿐이면 적 군함이 보이는 바다로 보내지 않는다. 조금씩 지나가는 것은 모두 가라앉는다.
#[test]
fn a_port_with_little_room_gets_nothing_past_a_warship() {
    for (room, sails) in [(80, false), (300, true)] {
        let mut world = island();
        world.rules.vision_range = 3;
        world.rules.economy.hub_storage[0] = room * PRODUCT;
        add_division(&mut world, 1, 3, None);
        world.initial_divisions.last_mut().unwrap().unit_type = UnitTypeId(1);
        let mut game = Match::new(world);
        let (arrived, lost) = day(&mut game, |g| g.hurt(1, 1000));
        assert_eq!((arrived > 0, lost > 0), (sails, sails), "{room}");
    }
}

/// 땅 하나로 보낼 것은 항구 하나에 모은다. 항구마다 조금씩 나누어 모으면 어디서도 늦게 떠난다.
#[test]
fn what_goes_to_one_land_is_gathered_at_one_port() {
    let mut world = archipelago(&[(10, 1)]);
    world.provinces[0].factory = 0;
    flood(&mut world, 15, &[]); // 섬과 본토는 땅으로 이어지지 않는다
    for port in [20, 22] {
        flood(&mut world, 2, &[port]);
        world.provinces[port].hub = 2;
        add_rail(&mut world, port.min(21), port.max(21), 1);
    }
    world.provinces[21].hub = 2;
    let mut game = Match::new(world);
    game.state.provinces[HOME].stock = 0;
    game.state.provinces[21].stock = 3000 * PRODUCT;
    game.hurt(1, 1000);
    let gathered = |g: &Match| [20, 22].map(|port| g.state.provinces[port].stock > 0);
    game.until("the first gathering", 24, |g| gathered(g) != [false; 2]);
    while game.state.provinces[20].stock < 100 * PRODUCT {
        assert_eq!(gathered(&game), [true, false]);
        game.step();
    }
}

/// 같은 항구에서 다른 섬으로 먼저 실어 가서 시험할 만큼이 남지 않으면, 모자란 채로 시험하지 않는다.
#[test]
fn a_trial_is_never_smaller_than_it_must_be() {
    let mut world = archipelago(&[(4, 3), (7, 0)]);
    world.rules.economy.hub_storage[0] = 130 * PRODUCT;
    world.provinces[7].hub = 1;
    world.provinces[0].factory = 0;
    flood(&mut world, 6, &[HOME]);
    let mut game = Match::new(world);
    day(&mut game, |g| {
        (1..=2).for_each(|id| g.hurt(id, 1000));
        g.state.provinces[HOME].stock = 3000 * PRODUCT;
    });
    // 7의 창고가 작아서 다 가져가지 않고 70을 남긴다.
    assert_eq!(game.staff.shut_ports(), [p(4)]);
    let mut both = false;
    for tick in 0..72 {
        game.hurt(1, 1000);
        game.hurt(2, 1000);
        for island in [4, 7] {
            game.state.provinces[island].stock = 0;
        }
        game.state.provinces[HOME].stock = 200 * PRODUCT;
        game.step();
        let sends = &game.state.sends[0].list;
        for send in sends.iter().filter(|s| s.path.contains(&p(3))) {
            let all = send.moved + send.left;
            assert!(all == 0 || all >= 100 * PRODUCT, "{tick}: {send:?}");
        }
        both |= sends.iter().any(|s| s.to() == p(7));
    }
    assert!(both);
}

// ---- 첫 항구

/// 항구가 없는 섬에서 다친 사단이 해안에 서 있고, 거기에 허브를 짓게 했다. 하나에 2,000이 들고 한 틱에 25까지 받는다.
fn first_port(change: impl FnOnce(&mut World)) -> Match {
    let mut world = island();
    world.provinces[PORT].hub = 0;
    world.rules.economy.hub_build.cost.fill(2000 * PRODUCT);
    world.rules.economy.hub_build.pace = 25 * PRODUCT;
    add_division(&mut world, 0, PORT, None);
    change(&mut world);
    let mut game = Match::new(world);
    game.hurt(1, 5000);
    game.hurt(2, 5000);
    let build = Command {
        faction: side(0),
        order: Basic::Build {
            facility: sim::Build::Hub,
            provinces: vec![p(PORT)],
            level: 1,
            by: None,
        },
    };
    let result = game.engine.step(&mut game.state, &[build]);
    assert_eq!(result.rejections, []);
    game.look();
    game
}

fn is_port(game: &Match) -> bool {
    game.state.provinces[PORT].hub > 0
}

fn work_lack(game: &Match) -> Option<Lack> {
    game.staff.lacking_works().first().map(|l| l.1)
}

/// 항구가 없는 땅에도 해안에 허브를 짓게 하면 공사의 몫이 배로 온다. 다 지어지면 거기로 사단의 보급이 이어진다.
#[test]
fn the_first_port_of_an_island_is_built_from_the_mainland() {
    let mut game = first_port(|_| {});
    game.until("a ship leaves", 10, |g| g.voyages() == [(HOME, PORT)]);
    game.until("the port is built", 100, is_port);
    // 공사의 몫만 보낸다.
    assert!(game.sailed <= 2100, "{}", game.sailed);
    assert_eq!((game.strength(1), game.strength(2)), (5000, 5000));
    game.until("the divisions are whole", 600, |g| {
        g.strength(1) == 10_000 && g.strength(2) == 10_000
    });
    // 안쪽의 것은 항구까지와 배로, 둘씩 건다.
    assert!(game.shipped < 100, "{} orders", game.shipped);
}

/// 거기 선 사단이 칸의 재고를 모두 쓰고 있어도, 자동 생산은 그 공사를 멈춰 두지 않는다. 멈춘 공사에는 배가 내리지 못한다.
#[test]
fn a_hungry_division_does_not_hold_the_first_port_up() {
    // 적과 맞댄 사단의 줄은 손으로 시킨 공사보다 위에 있다.
    let mut game = first_port(|world| {
        world.initial_control[FRONT] = Some(side(1));
        world.initial_divisions[0].location = p(PORT);
    });
    let list = ProductionList::standard(&Map::of(game.engine.world()));
    assert!(game.staff.order(&Order::SetProduction(list)).is_ok());
    for _ in 0..100 {
        if is_port(&game) {
            return;
        }
        game.advance();
        // 섬의 안쪽에서 조금씩 온다. 참모가 볼 때 재고는 있지만 모두 사단의 몫이다.
        game.state.provinces[PORT].stock = 100 * PRODUCT;
        game.hurt(2, 1000);
        game.look();
        let works = &game.state.factions[0].works;
        assert!(works.iter().all(|w| !w.paused()));
    }
    panic!("no port");
}

/// 다친 군함이 조금씩 가라앉혀도, 배가 내리는 동안에는 공사를 멈춰 두지 않는다.
/// 첫 항구를 짓는 동안 같은 본토의 항구에서 다른 섬으로도 배가 떠나는 장면에서, 첫 항구가 서는 틱.
///
/// ```text
/// 0 공장과 재고  1  2  3 항구  4 바다  5 바다  6 항구(섬)  7 섬  8 바다  9 첫 항구를 지을 섬  10 바다  11 적의 땅
/// ```
///
/// 바다 4에서 5와 8로 갈라진다. 본토의 항구에 선 사단은 하나마다 틱에 26씩 잃는다.
fn first_port_beside(rail: u8, others: usize, at_home: usize) -> Option<u64> {
    let mut world = grid(12, 1, 2, 0);
    world.unit_types = vec![infantry()];
    world.initial_stock = 0;
    for (index, province) in world.provinces.iter_mut().enumerate() {
        (province.factory, province.hub) = (0, 0);
        for edge in &mut province.edges {
            edge.rail = None;
        }
        world.initial_control[index] = Some(side(usize::from(index == 11)));
    }
    flood(&mut world, 4, &[3]);
    flood(&mut world, 5, &[4, 6]);
    flood(&mut world, 8, &[4, 9]);
    flood(&mut world, 10, &[]);
    (world.provinces[0].factory, world.provinces[0].hub) = (5, 5);
    (world.provinces[3].hub, world.provinces[6].hub) = (2, 2);
    world.provinces[11].factory = 1;
    (0..3).for_each(|at| add_rail(&mut world, at, at + 1, rail));
    add_rail(&mut world, 6, 7, 3);
    add_army(&mut world, 0, "A");
    (0..others).for_each(|_| add_division(&mut world, 0, 7, None));
    add_division(&mut world, 0, 9, None);
    (0..at_home).for_each(|_| add_division(&mut world, 0, 3, None));
    let mut game = Match::new(world);
    game.state.provinces[HOME].stock = 0;
    game.state.provinces[0].stock = 10_000 * PRODUCT;
    for division in &mut game.state.divisions {
        if division.location != p(3) {
            division.strength = 3000;
        }
    }
    let build = Basic::Build {
        facility: sim::Build::Hub,
        provinces: vec![p(9)],
        level: 1,
        by: None,
    };
    let build = Command {
        faction: side(0),
        order: build,
    };
    let result = game.engine.step(&mut game.state, &[build]);
    assert_eq!(result.rejections, []);
    game.look();
    for _ in 0..240 {
        if game.state.provinces[9].hub > 0 {
            return Some(game.state.tick);
        }
        for division in &mut game.state.divisions {
            if division.location == p(3) {
                division.strength -= 26;
            }
        }
        game.state.provinces[0].stock = 10_000 * PRODUCT; // 재고가 모자라서 늦는 것은 여기서 묻지 않는다
        game.step();
    }
    None
}

/// 본토에서 가져온 첫 항구의 몫을 다른 섬으로 가는 배나 항구의 사단이 먼저 써도, 다시 걸어 제때 짓는다. 혼자면 76틱이다.
#[test]
fn a_first_port_is_not_starved_by_others_at_the_port_it_ships_from() {
    // 항구까지의 철도, 다른 섬의 사단, 본토의 항구에 선 사단.
    for (rail, others, at_home) in [
        (1, 1, 0),
        (2, 1, 0),
        (2, 3, 0),
        (3, 3, 0),
        (2, 0, 3),
        (3, 0, 3),
        (2, 3, 1),
        (3, 3, 1),
        (3, 3, 3),
    ] {
        let built = first_port_beside(rail, others, at_home);
        assert!(
            built.is_some_and(|tick| tick <= 90),
            "rail {rail}, {others} beside, {at_home} at home: {built:?}"
        );
    }
}

#[test]
fn a_hub_that_ships_land_at_is_not_held_back() {
    let mut game = first_port(|world| {
        world.initial_control[FRONT] = Some(side(1));
        world.initial_divisions[0].location = p(PORT);
        world.rules.vision_range = 0;
        world.rules.naval.raid = 10 * PRODUCT;
        add_division(world, 1, 3, None);
        world.initial_divisions.last_mut().unwrap().unit_type = UnitTypeId(1);
    });
    let list = ProductionList::standard(&Map::of(game.engine.world()));
    assert!(game.staff.order(&Order::SetProduction(list)).is_ok());
    let mut lost = 0;
    for _ in 0..40 {
        game.advance();
        game.state.provinces[PORT].stock = 100 * PRODUCT;
        game.hurt(2, 1000);
        game.look();
        lost += game.state.factions[0].sunk.len();
        let landing = game.state.sends[0].list.iter();
        if landing.clone().any(|s| s.left > 0 && s.moved > s.lost) {
            let works = &game.state.factions[0].works;
            assert!(works.iter().all(|w| !w.paused()));
        }
    }
    assert!(lost > 10, "{lost}");
}

/// 배가 올 수 없으면 여느 공사다: 위의 줄이 칸의 재고를 다 쓰는 동안 멈춰 둔다. 땅이 하나뿐인 나라의 명령은 그래서 전과 같다.
#[test]
fn without_a_ship_to_come_the_first_port_waits_its_turn() {
    for cut in ["no port", "a lake", "a warship"] {
        let mut game = first_port(|world| {
            world.initial_control[FRONT] = Some(side(1));
            world.initial_divisions[0].location = p(PORT);
            match cut {
                "no port" => world.provinces[HOME].hub = 0,
                "a lake" => {
                    world.provinces[2].lanes.retain(|l| l.to != p(3));
                    world.provinces[3].lanes.retain(|l| l.to != p(2));
                }
                _ => {
                    add_division(world, 1, 3, None);
                    world.initial_divisions.last_mut().unwrap().unit_type = UnitTypeId(1);
                }
            }
        });
        if cut == "no port" {
            game.state.provinces[HOME].stock = 100 * PRODUCT; // 허브가 없으면 쌓을 수 있는 만큼
        }
        let list = ProductionList::standard(&Map::of(game.engine.world()));
        assert!(game.staff.order(&Order::SetProduction(list)).is_ok());
        let mut paused = false;
        for _ in 0..30 {
            game.advance();
            game.state.provinces[PORT].stock = 100 * PRODUCT;
            game.hurt(2, 1000);
            game.look();
            paused |= game.state.factions[0].works.iter().any(|w| w.paused());
        }
        assert!(paused, "{cut}");
        if cut == "a warship" {
            game.state.divisions.retain(|d| d.faction == side(0));
            game.look();
            game.until("the port is built", 150, is_port);
        }
    }
}

/// 공사로 가는 배는 거기 선 사단의 보급이 아니다. 사단은 다른 데서 올 것을 그대로 받고, 없으면 없다고 한다.
#[test]
fn ships_for_the_first_port_bring_the_divisions_nothing() {
    // 섬에 허브가 없으면 길이 끊긴 것이고, 안쪽에 빈 허브가 있으면 재고가 없는 것이다.
    for (hub, why) in [(1, Lack::Empty), (0, Lack::Cut)] {
        let mut game = first_port(|world| {
            flood(world, 7, &[FRONT, 4]); // 안쪽 허브가 전선에 닿지 않게
            world.initial_control[7] = None;
            world.provinces[7].factory = 0;
            world.provinces[7].lanes.clear();
            world.provinces[FRONT].lanes.clear();
            world.provinces[FRONT].hub = hub;
        });
        game.until("a ship leaves", 10, |g| !g.voyages().is_empty());
        for _ in 0..24 {
            game.step();
            let lacking = game.staff.lacking_divisions();
            assert!(!lacking.is_empty());
            assert!(lacking.iter().all(|l| l.1 == why), "{lacking:?}");
        }
    }
    let mut game = first_port(|_| {});
    game.until("a ship leaves", 10, |g| !g.voyages().is_empty());
    // 섬의 안쪽에 재고가 생기면 땅으로 온다.
    game.hurt(1, 10_000);
    game.state.provinces[FRONT].stock = 400 * PRODUCT;
    game.until("the division is fed by land", 48, |g| g.strength(2) > 5000);
    assert!(!is_port(&game));
}

/// 공사가 받는 만큼은 군함 하나가 다 가라앉힌다. 보이면 보내지 않고, 보이지 않으면 조금 잃고 그친다. 물러나면 다시 보낸다.
#[test]
fn a_warship_keeps_the_first_port_from_being_built() {
    for vision in [3, 0] {
        let mut game = first_port(|world| {
            world.rules.vision_range = vision;
            add_division(world, 1, 3, None);
            world.initial_divisions.last_mut().unwrap().unit_type = UnitTypeId(1);
        });
        let mut lost = 0;
        for _ in 0..240 {
            game.step();
            let sunk = game.state.factions[0].sunk.iter();
            lost += sunk.map(|l| l.amount / PRODUCT).sum::<i64>();
        }
        assert!(!is_port(&game));
        assert_eq!(work_lack(&game), Some(Lack::Raided), "{vision}");
        assert_eq!(game.staff.shut_ports(), [p(PORT)]);
        // 열흘 동안 하루에 한두 틱 치.
        assert!(lost <= if vision == 3 { 0 } else { 25 * 2 * 10 }, "{lost}");
        assert!(vision == 3 || lost > 0);
        game.state.divisions.retain(|d| d.faction == side(0));
        game.look();
        game.until("the port is built", 150, is_port);
    }
}

/// 땅으로 이어진 항구가 있으면 여느 공사다. 배는 그 항구로 간다.
#[test]
fn land_with_a_port_builds_the_next_hub_by_land() {
    let mut game = first_port(|world| {
        world.provinces[FRONT].hub = 1;
        world.provinces[PORT].hub = 0;
        flood(world, 7, &[FRONT, 4]);
        world.provinces[7].factory = 0;
        world.initial_control[7] = None;
    });
    for _ in 0..60 {
        game.step();
        assert!(game.voyages().iter().all(|v| v.1 == FRONT));
    }
    assert!(game.sailed > 0);
}

/// 항구에 보낼 재고가 없으면 까닭은 재고이고, 바다로 이어진 항구가 하나도 없으면 길이다.
#[test]
fn the_first_port_tells_what_it_waits_for() {
    let mut game = first_port(|world| world.provinces[0].factory = 0);
    game.state.provinces[HOME].stock = 0;
    game.look();
    game.run(8);
    assert_eq!(work_lack(&game), Some(Lack::Empty));
    game.state.provinces[HOME].stock = 1000 * PRODUCT;
    game.until("a ship leaves", 10, |g| !g.voyages().is_empty());
    assert_eq!(work_lack(&game), Some(Lack::Coming));

    let mut game = first_port(|world| world.provinces[HOME].hub = 0);
    game.state.provinces[HOME].stock = 100 * PRODUCT;
    game.run(8);
    assert_eq!(work_lack(&game), Some(Lack::Cut));
}

/// 짓던 해안에서 싸움이 나면 첫 항구로 가던 배는 내리지 못해 떠나지 않는다. 그 몫으로 본토의 재고를 묶어 두지 않는다.
#[test]
fn a_battle_at_a_first_port_frees_what_was_meant_for_it() {
    let mut game = first_port(|world| {
        world.provinces[0].factory = 0;
        add_division(world, 1, 7, None);
        add_division(world, 0, 0, None);
    });
    game.until("a ship leaves", 10, |g| !g.voyages().is_empty());
    let foe = &mut game.state.divisions[2];
    foe.location = p(PORT);
    foe.entry = Some(sim::Entry {
        from: p(4), // 배로 왔다
        tick: 0,
    });
    // 본토에 남은 것은 모두 그 배의 몫이다.
    let meant = game.state.sends[0].list.iter().map(|s| s.left).sum();
    game.state.provinces[HOME].stock = meant;
    game.hurt(4, 5000);
    for _ in 0..12 {
        for d in &mut game.state.divisions[..3] {
            (d.org, d.strength) = (1000, 5000);
        }
        game.step();
        assert!(game.state.is_embattled(p(PORT)));
    }
    assert!(!game.voyages().is_empty(), "걸어 둔 것은 그대로 있다");
    assert!(game.strength(4) > 5000, "{:?}", game.lack(4));
}

/// 짓는 동안 칸을 잃으면 보내기를 거둔다.
#[test]
fn nothing_goes_to_a_lost_shore() {
    let mut game = first_port(|_| {});
    game.until("a ship leaves", 10, |g| !g.voyages().is_empty());
    game.state.provinces[PORT].controller = Some(side(1));
    game.state.factions[0].works.clear(); // 서버도 빼앗긴 칸의 일을 거둔다
    game.state.divisions.clear();
    game.look();
    game.run(8);
    assert_eq!(game.voyages(), []);
}

/// 보급을 잃은 지 하루가 지난 바다로는 나서지 않는다. 그 뒤로 보낸 것이 없어 아직 시험할 차례를 기다리고 있어도 그렇다.
#[test]
fn a_fleet_does_not_go_after_old_losses() {
    let mut game = blockaded_island(4, 0);
    let out = |game: &mut Match| {
        for on in [false, true] {
            let watch = Order::WatchFleet { fleet: 1, on };
            game.staff.order(&watch).unwrap();
        }
        game.look();
        let watch = game.staff.fleets()[0].watch.as_ref().unwrap();
        watch.out.map(|out| out.at)
    };
    game.until("something is lost", 40, |g| {
        !g.state.factions[0].sunk.is_empty()
    });
    assert_eq!(out(&mut game), Some(p(4)));
    // 그 바다를 막으면 보급이 지나지 않으니 나설 까닭이 없다.
    let home = |game: &mut Match| {
        let off = Order::WatchFleet {
            fleet: 1,
            on: false,
        };
        game.staff.order(&off).unwrap();
        game.staff.order(&Order::RecallFleet { fleet: 1 }).unwrap();
    };
    for (closed, goes) in [(true, None), (false, Some(p(4)))] {
        home(&mut game);
        game.forbid(&[4], closed);
        assert_eq!(out(&mut game), goes);
    }
    home(&mut game);
    // 이제 본토에는 보낼 것이 없다.
    for _ in 0..72 {
        for at in [0, HOME] {
            game.state.provinces[at].stock = 0;
        }
        game.step();
    }
    assert_eq!(out(&mut game), None);
}

/// 첫 항구를 지을 것이 갈 길을 막은 군함에게도 지키는 함대가 나선다.
#[test]
fn a_fleet_clears_the_way_to_a_first_port() {
    let mut game = first_port(|world| {
        world.rules.vision_range = 3;
        for (faction, at) in [(0, 2), (1, 3)] {
            add_division(world, faction, at, None);
            world.initial_divisions.last_mut().unwrap().unit_type = UnitTypeId(1);
        }
    });
    let foe = game.state.divisions.last_mut().unwrap();
    assert_eq!(foe.faction, side(1));
    foe.org = 1;
    // 섬의 사단은 채울 것이 없다. 바다를 건널 것은 공사의 몫뿐이다.
    for d in &mut game.state.divisions {
        d.strength = game.engine.world().unit_types[d.unit_type.index()].max_strength;
    }
    let watch = Order::WatchFleet { fleet: 1, on: true };
    game.staff.order(&watch).unwrap();
    game.look();
    let watch = game.staff.fleets()[0].watch.as_ref().unwrap();
    assert_eq!(watch.out.map(|out| out.at), Some(p(3)));
}

// ---- 막은 바다

/// [`island`]에, 곧은 길보다 한 칸 먼 바닷길을 하나 더 놓는다.
///
/// ```text
///   ┌ 2 ─ 3 ─ 4 ┐
/// 1 ┤            ├ 5
///   └ 8 9 10 11 ┘
/// ```
fn two_ways() -> World {
    let mut world = island();
    add_way(&mut world);
    world
}

fn add_way(world: &mut World) {
    for index in 8..12 {
        world
            .provinces
            .push(sim::testkit::province(format!("sea{index}")));
        world.initial_control.push(None);
    }
    flood(world, 8, &[HOME]);
    for index in 9..12 {
        flood(world, index, &[index - 1]);
    }
    flood(world, 11, &[PORT]);
}

impl Match {
    fn forbid(&mut self, waters: &[usize], on: bool) {
        let waters = waters.iter().map(|&at| p(at)).collect();
        let order = Order::ForbidWaters { waters, on };
        self.staff.order(&order).unwrap();
    }

    /// 지금 보급이 지나는 바다 칸들.
    fn waters(&self) -> Vec<usize> {
        let world = self.engine.world();
        let sends = self.state.sends[0].list.iter().filter(|s| s.left > 0);
        let cells = sends.flat_map(|s| s.path.iter().filter(|&&at| world.is_sea(at)));
        let cells: std::collections::BTreeSet<_> = cells.map(|at| at.index()).collect();
        cells.into_iter().collect()
    }
}

/// 막은 바다로는 보내지 않고 돌아간다. 이미 걸어 둔 것도 거두고 돌아가는 길로 다시 건다. 풀면 곧은 길로 돌아온다. 군함은 그대로 지난다.
#[test]
fn supplies_go_around_the_seas_the_player_closed() {
    let mut world = two_ways();
    world.rules.naval.lane_capacity = 20 * PRODUCT; // 건 것이 오래 걸려 있게
    add_division(&mut world, 0, 2, None);
    world.initial_divisions[1].unit_type = UnitTypeId(1);
    let mut game = Match::new(world);
    game.hurt(1, 2000);
    game.look();
    game.until("a ship leaves", 10, |g| g.waters() == [2, 3, 4]);
    game.forbid(&[3], true);
    assert_eq!(game.staff.forbidden_waters(), [p(3)]);
    // 다음에 따질 차례를 기다리지 않는다.
    game.run(3);
    assert!(!game.waters().contains(&3), "{:?}", game.waters());
    game.until("it goes around", 10, |g| g.waters() == [8, 9, 10, 11]);
    for _ in 0..60 {
        game.step();
        assert!(!game.waters().contains(&3), "{:?}", game.waters());
    }
    assert_eq!(game.staff.severed_ports(), []);
    let goal = Order::Move {
        division: DivisionId(2),
        destination: p(4),
    };
    game.staff.order(&goal).unwrap();
    game.until("the warship passes", 60, |g| {
        g.state.divisions[g.index(2)].location == p(4)
    });
    game.forbid(&[3], false);
    game.until("it goes straight again", 60, |g| g.waters().contains(&3));
}

/// 막기 전에 낸 보내기가 막은 뒤에 서버에 닿아도, 보이는 대로 거둔다. 다음에 따질 차례를 기다리지 않는다.
#[test]
fn what_was_sent_before_the_sea_was_closed_is_called_back() {
    let mut world = two_ways();
    world.rules.naval.lane_capacity = 20 * PRODUCT;
    let mut game = Match::new(world);
    game.hurt(1, 2000);
    game.look();
    game.until("a ship leaves", 10, |g| g.waters() == [2, 3, 4]);
    let late = game.state.sends[0].list.clone();
    game.forbid(&[3], true);
    game.run(3);
    assert!(!game.waters().contains(&3), "{:?}", game.waters());
    // 서버가 그 명령을 이제야 받았다. 번호도 이제 붙는다.
    for mut send in late {
        let sends = &mut game.state.sends[0];
        sends.last += 1;
        send.id.0 = sends.last;
        sends.list.push(send);
    }
    assert!(game.waters().contains(&3));
    game.look();
    game.run(2);
    assert!(!game.waters().contains(&3), "{:?}", game.waters());
}

/// 막거나 풀면 여섯 틱마다 따지는 차례를 기다리지 않는다. 어느 틱에 하든 같다.
#[test]
fn closing_and_opening_take_effect_at_once() {
    for wait in 0..6 {
        let mut world = two_ways();
        world.rules.naval.lane_capacity = 20 * PRODUCT; // 건 것이 오래 걸려 있게
        let mut game = Match::new(world);
        game.hurt(1, 2000);
        game.look();
        game.until("a ship leaves", 10, |g| g.waters() == [2, 3, 4]);
        game.run(wait);
        game.forbid(&[3, 9], true);
        game.run(2);
        assert_eq!(game.voyages(), [], "{wait}");
        assert_eq!(game.staff.severed_ports(), [p(PORT)], "{wait}");
        game.run(6 + wait);
        game.forbid(&[9], false);
        game.run(2);
        assert_eq!(game.staff.severed_ports(), [], "{wait}");
        assert!(!game.voyages().is_empty(), "{wait}");
    }
}

/// 막은 바다가 없으면, 가장 짧은 길도 서버가 받는 것보다 길 때 끊긴 것이 아니라 재고가 없는 것과 같다.
#[test]
fn a_store_too_far_away_is_no_store() {
    let mut game = first_port(|world| world.rules.economy.max_route = 4);
    game.run(12);
    assert_eq!(game.voyages(), []);
    assert_eq!(work_lack(&game), Some(Lack::Empty));
    assert_eq!(game.staff.severed_ports(), []);
}

/// 돌아갈 길이 없으면 보내지 않고, 끊긴 항구와 까닭을 말한다. 다시 접속해도 막은 채이고, 풀면 저절로 이어진다.
#[test]
fn a_port_cut_off_by_closed_seas_is_named_and_waits() {
    let mut game = Match::new(two_ways());
    game.hurt(1, 2000);
    game.look();
    game.until("a ship leaves", 10, |g| !g.voyages().is_empty());
    game.forbid(&[3, 9], true);
    game.until("nothing sails", 10, |g| g.voyages().is_empty());
    game.run(12);
    for _ in 0..2 {
        assert_eq!(game.voyages(), []);
        assert_eq!(game.staff.severed_ports(), [p(PORT)]);
        assert_eq!(game.lack(1), Some(Lack::Forbidden));
        assert_eq!(game.staff.shut_ports(), [], "군함이 막은 것이 아니다");
        game.reload();
        assert_eq!(game.staff.severed_ports(), [p(PORT)], "다시 접속한 바로 뒤");
        game.run(12);
    }
    game.forbid(&[9], false);
    game.until("it sails again", 12, |g| g.waters() == [8, 9, 10, 11]);
    assert_eq!(game.staff.severed_ports(), []);
}

/// 다 풀어도 배가 갈 수 없는 항구도 그렇다.
#[test]
fn a_port_that_no_ship_reaches_is_not_cut_off_by_closing() {
    let mut world = two_ways();
    // 두 길 모두 바다 가운데에서 끊는다.
    for (a, b) in [(3, 4), (4, 3), (9, 10), (10, 9)] {
        world.provinces[a].lanes.retain(|lane| lane.to != p(b));
    }
    let mut game = Match::new(world);
    game.hurt(1, 2000);
    game.look();
    game.forbid(&[3], true);
    game.run(12);
    assert_eq!(game.staff.severed_ports(), []);
}

/// 다 풀어도 너무 먼 항구는 막아서 끊긴 것이 아니다. 풀라고 하면 틀린다.
#[test]
fn a_port_too_far_away_is_not_cut_off_by_closing() {
    for (most, cut) in [(5, true), (4, false)] {
        let mut world = two_ways();
        world.rules.economy.max_route = most;
        let mut game = Match::new(world);
        game.hurt(1, 2000);
        game.look();
        game.forbid(&[3], true);
        game.run(12);
        assert_eq!(game.voyages(), []);
        assert_eq!(!game.staff.severed_ports().is_empty(), cut, "{most}");
        assert_eq!(game.lack(1) == Some(Lack::Forbidden), cut, "{most}");
    }
}

/// 서버는 정해진 칸 수보다 긴 길을 받지 않는다. 돌아가는 길이 그보다 길면 길이 없는 것과 같다.
#[test]
fn a_way_around_too_long_for_the_server_is_no_way() {
    for (most, around) in [(6, true), (5, false)] {
        let mut world = two_ways();
        world.rules.economy.max_route = most;
        let mut game = Match::new(world);
        game.hurt(1, 2000);
        game.look();
        game.forbid(&[3], true);
        game.run(12);
        assert_eq!(game.waters().contains(&9), around);
        assert_eq!(game.staff.severed_ports().is_empty(), around);
    }
}

/// 첫 항구를 짓는 해안도 같다. 풀면 배가 온다.
#[test]
fn a_first_port_waits_behind_closed_seas() {
    let mut game = first_port(add_way);
    game.forbid(&[3, 9], true);
    game.run(30);
    assert_eq!(game.voyages(), []);
    assert_eq!(game.staff.severed_ports(), [p(PORT)]);
    assert_eq!(work_lack(&game), Some(Lack::Forbidden));
    game.forbid(&[9], false);
    game.until("the ships come", 12, |g| g.waters() == [8, 9, 10, 11]);
}

/// PORT의 앞바다로 이어진 작은 섬(10)을 더한다. 항구가 있고, 3을 막아도 거기로는 길이 열려 있다.
fn add_near_isle(world: &mut World) {
    for name in ["near", "far", "isle"] {
        let province = sim::testkit::province(name.into());
        world.provinces.push(province);
        world.initial_control.push(Some(side(0)));
    }
    world.provinces[10].hub = 1;
    flood(world, 8, &[PORT]);
    flood(world, 9, &[8, 10]);
}

/// 열린 길로 조금이라도 오고 있으면 끊긴 것이 아니다. 그것이 다 오고 나면, 남은 재고는 막은 바다 너머에만 있다.
#[test]
fn what_little_still_comes_is_not_cut_off() {
    let slow = |world: &mut World| {
        add_near_isle(world);
        world.rules.naval.lane_capacity = 10 * PRODUCT; // 건 것이 오래 걸려 있게
    };
    let mut near = island();
    slow(&mut near);
    let mut near = Match::new(near);
    near.hurt(1, 2000);
    for mut game in [near, first_port(slow)] {
        game.state.provinces[10].stock = 100 * PRODUCT;
        game.forbid(&[3], true);
        let sails = |g: &Match| g.state.sends[0].list.iter().any(|s| s.left > 0);
        game.until("something sails", 12, sails);
        game.until("only the closed way is left", 200, |g| {
            let cut = !g.staff.severed_ports().is_empty();
            assert!(!(sails(g) && cut), "{:?}", g.voyages());
            assert!(!sails(g) || work_lack(g) != Some(Lack::Empty));
            cut
        });
    }
}

/// 가까운 항구로 길이 열려 있어도 거기 재고가 없고, 재고가 있는 항구가 막은 바다 너머에 있으면 막은 것이 까닭이다.
#[test]
fn an_empty_port_nearby_does_not_hide_that_the_full_one_is_cut_off() {
    let mut game = first_port(add_near_isle);
    game.forbid(&[3], true);
    game.run(12);
    assert_eq!(game.voyages(), []);
    assert_eq!(work_lack(&game), Some(Lack::Forbidden));
    assert_eq!(game.staff.severed_ports(), [p(PORT)]);
    // 어디에도 재고가 없으면 재고가 까닭이다.
    for province in &mut game.state.provinces {
        province.stock = 0;
    }
    game.state.provinces[0].factory = 0;
    game.look();
    game.run(12);
    assert_eq!(work_lack(&game), Some(Lack::Empty));
    assert_eq!(game.staff.severed_ports(), []);
}

/// 바다가 아닌 칸은 막지 못한다. 하나라도 섞이면 아무것도 막지 않는다.
#[test]
fn only_seas_can_be_closed() {
    let mut game = Match::new(two_ways());
    for (at, why) in [
        (PORT, staff::Refusal::InvalidTarget),
        (99, staff::Refusal::UnknownProvince),
    ] {
        let order = Order::ForbidWaters {
            waters: vec![p(3), p(at)],
            on: true,
        };
        assert_eq!(game.staff.order(&order), Err(why));
    }
    assert_eq!(game.staff.forbidden_waters(), []);
}

/// 막은 바다 건너의 군단이 없는 땅은, 받지도 보내지도 못하는 동안 제 공장이 만든 것으로 공장을 짓는다. 바다가 열려 있을 때와 같다.
#[test]
fn a_land_behind_closed_seas_builds_with_what_it_makes() {
    for closed in [true, false] {
        let mut world = two_ways();
        world.provinces[FRONT].factory = 3;
        world.initial_divisions[0].location = p(HOME);
        let mut game = Match::new(world);
        let map = Map::of(game.engine.world());
        let mut list = ProductionList::standard(&map);
        for (line, on) in &mut list.lines {
            *on |= matches!(line, Line::Raise | Line::Factories);
        }
        game.staff.order(&Order::SetProduction(list)).unwrap();
        if closed {
            game.forbid(&[3, 9], true);
        }
        let levels = |g: &Match| -> u32 {
            let there = g.state.provinces[PORT..=FRONT].iter();
            there.map(|p| u32::from(p.factory)).sum()
        };
        let before = levels(&game);
        game.until("a factory rises", 1_500, |g| levels(g) >= before + 2);
        assert!(!closed || game.voyages().is_empty());
    }
}
