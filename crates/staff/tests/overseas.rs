//! 바다 건너의 보급(economy.md §8의 "바다 건너"): 재고가 남는 땅의 항구에서 모자란 땅의 항구로.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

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
        self.look();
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

/// 항구에 재고가 없어도 그 땅의 안쪽에 있으면 거기서부터 실어 보낸다.
#[test]
fn it_loads_what_lies_inland() {
    let mut world = island();
    world.provinces[0].hub = 1;
    let mut game = Match::new(world);
    game.state.provinces[HOME].stock = 0;
    game.state.provinces[0].stock = 2000 * PRODUCT;
    game.hurt(1, 5000);
    game.look();
    game.until("it leaves the inland hub", 10, |g| {
        g.voyages().contains(&(0, PORT))
    });
    game.until("the division gets some", 100, |g| g.strength(1) > 5000);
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

/// 조금 잃는 것은 견딘다. 바닷길을 가득 채워 보내면 군함 하나는 그 4분의 1까지만 가라앉힌다.
#[test]
fn a_lane_with_small_losses_goes_on() {
    let mut world = island();
    add_division(&mut world, 1, 3, None);
    world.initial_divisions.last_mut().unwrap().unit_type = UnitTypeId(1);
    // 난수로 조금 넘을 수 있으므로 절반의 세기로 본다.
    let mut game = Match::new(world);
    game.state.divisions[1].strength = 2000;
    game.hurt(1, 1000);
    game.look();
    game.until("a ship leaves", 10, |g| !g.voyages().is_empty());
    let mut lost = false;
    for _ in 0..24 {
        game.step();
        lost |= !game.state.factions[0].sunk.is_empty();
        assert_ne!(game.lack(1), Some(Lack::Raided));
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
