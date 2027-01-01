//! 자동 보급(docs/economy.md §8). 이슈 #43의 2단계의 장면 1~8을 하나씩 본다.
//!
//! 나라마다 참모 하나가 진짜 엔진에 명령을 낸다. 서버는 보낼 곳을 정하지 않으므로, 여기서 움직이는 것은
//! 모두 참모가 보낸 것이다.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

use std::collections::{BTreeMap, BTreeSet};

use sim::testkit::{Script, add_army, add_division, add_rail, faction, grid, mixed_grid};
use sim::{
    ArmyId, Build, Command, DivisionId, Engine, Entry, FactionId, Order as Basic, PRODUCT,
    ProvinceId, SendId, State, UnitTypeId, World,
};
use staff::{Lack, Line, Map, Order, ProductionList, Staff};
use view::View;

fn side(index: usize) -> FactionId {
    FactionId::from_index(index)
}

fn p(index: usize) -> ProvinceId {
    ProvinceId::from_index(index)
}

/// 어느 군단에 넣는지는 여기서 보지 않는다. 모든 군단이 받는다.
fn new_staff(map: &Map, faction: usize) -> Staff {
    let mut staff = Staff::new(map.clone(), side(faction));
    staff.receive_everywhere();
    staff
}

struct Match {
    engine: Engine,
    state: State,
    staffs: Vec<Staff>,
    /// 진영 0의 참모가 낸 보급 명령의 수.
    shipped: usize,
    /// 한 틱에 가장 많이 낸 것.
    most: usize,
}

impl Match {
    /// 참모는 아직 아무것도 보지 않았다. 판을 꾸민 다음 [`Match::look`]으로 처음 보게 한다.
    fn new(world: World) -> Self {
        let map = Map::of(&world);
        let factions = 0..world.factions.len();
        let staffs = factions.map(|f| new_staff(&map, f)).collect();
        let mut engine = Engine::new(world);
        let state = engine.initial_state(5);
        let (shipped, most) = (0, 0);
        Self {
            engine,
            state,
            staffs,
            shipped,
            most,
        }
    }

    /// 첫 진영이 맡겨 둔 계획으로 다시 접속한다. `pending`은 서버가 접수했고 아직 적용하지 않은 명령이다.
    fn come_back(&mut self, view: &View, pending: &[Basic]) {
        let plans = self.staffs[0].plans();
        let map = Map::of(self.world());
        self.staffs[0] = Staff::restart(map, side(0), view, pending, Some(&plans));
    }

    fn world(&self) -> &World {
        self.engine.world()
    }

    fn look(&mut self) {
        for (index, staff) in self.staffs.iter_mut().enumerate() {
            let view = View::build(self.engine.world(), &self.state, side(index));
            staff.observe(&view);
        }
    }

    /// 한 틱. 진영 0의 플레이어가 서버로 바로 낸 명령이 먼저 닿는다.
    fn step(&mut self, by_hand: Vec<Basic>) {
        let mut commands: Vec<Command> = Vec::new();
        let ours = |order| Command {
            faction: side(0),
            order,
        };
        commands.extend(by_hand.into_iter().map(ours));
        for (index, staff) in self.staffs.iter_mut().enumerate() {
            let given = staff.commands();
            if index == 0 {
                let ships = given.iter().filter(|o| o.ships()).count();
                self.shipped += ships;
                self.most = self.most.max(ships);
            }
            let faction = side(index);
            commands.extend(given.into_iter().map(|order| Command { faction, order }));
        }
        let result = self.engine.step(&mut self.state, &commands);
        assert_eq!(result.rejections, [], "{commands:?}");
        self.state.check(self.engine.world()).unwrap();
        self.look();
    }

    fn run(&mut self, ticks: u64) {
        for _ in 0..ticks {
            self.step(Vec::new());
        }
    }

    fn until(&mut self, what: &str, most: u64, done: impl Fn(&Self) -> bool) {
        for _ in 0..most {
            if done(self) {
                return;
            }
            self.step(Vec::new());
        }
        panic!("{what}: not after {most} ticks");
    }

    fn stock(&self, at: usize) -> i64 {
        self.state.provinces[at].stock / PRODUCT
    }

    fn set_stock(&mut self, at: usize, products: i64) {
        self.state.provinces[at].stock = products * PRODUCT;
    }

    fn take(&mut self, at: usize, owner: usize) {
        self.state.provinces[at].controller = Some(side(owner));
    }

    fn d(&self, id: u32) -> &sim::Division {
        self.state.division(DivisionId(id)).expect("살아 있다")
    }

    fn hurt(&mut self, id: u32, lost: i32) {
        let at = self.state.division_index(DivisionId(id)).unwrap();
        self.state.divisions[at].strength = 10_000 - lost;
    }

    /// 진영 0의 보내기마다 (떠나는 칸, 받는 칸, 지난 틱에 옮긴 양).
    fn sends(&self) -> Vec<(usize, usize, i64)> {
        let sends = self.state.sends[0].list.iter();
        sends
            .map(|s| (s.from().index(), s.to().index(), s.moved / PRODUCT))
            .collect()
    }

    /// 지난 틱에 이 구간으로 지나간 양.
    fn carried(&self, a: usize, b: usize) -> i64 {
        let crosses = |s: &&sim::Send| {
            let mut pairs = s.path.windows(2);
            pairs.any(|w| w == [p(a), p(b)] || w == [p(b), p(a)])
        };
        let sends = self.state.sends[0].list.iter().filter(crosses);
        sends.map(|s| s.moved).sum::<i64>() / PRODUCT
    }

    fn lack(&self, id: u32) -> Option<Lack> {
        let lacks = self.staffs[0].lacking_divisions().iter();
        lacks.clone().find(|l| l.0 == DivisionId(id)).map(|l| l.1)
    }
}

/// `width` × 2 격자. 맨 오른쪽 열이 적의 땅이고 나머지가 우리 것이다.
///
/// 공장(레벨 10, 틱당 30)이 0에, 후방 허브가 1에, 전선 뒤의 허브가 `width - 3`에 있다. 윗줄에는 공장에서 전선
/// 뒤의 허브까지 레벨 1 철도(틱당 60)가 있고, 나머지는 철도가 없는 길(틱당 10)이다. 전선은 `width - 2`의 두
/// 칸이고, 윗칸을 사단 1이 지킨다. 적은 아무것도 하지 않는다.
fn field(width: usize) -> World {
    let mut world = grid(width, 2, 1, 0);
    world.factions.push(faction("f2".into(), "B".into()));
    world.initial_stock = 0;
    for (index, province) in world.provinces.iter_mut().enumerate() {
        let column = index % width;
        (province.factory, province.hub) = (0, 0);
        for edge in &mut province.edges {
            edge.rail = None;
        }
        if column == width - 1 {
            world.initial_control[index] = Some(side(1));
        }
    }
    world.provinces[0].factory = 10;
    world.provinces[2 * width - 1].factory = 1; // 적이 지지 않게
    world.provinces[1].hub = 2;
    world.provinces[width - 3].hub = 1;
    for at in 0..width - 3 {
        add_rail(&mut world, at, at + 1, 1);
    }
    add_division(&mut world, 0, width - 2, None);
    world
}

/// 장면 1. 공장이 만든 것이 그 칸에 쌓이고, 참모가 후방 허브로, 철도로 전선 뒤의 허브로, 거기서 전선의 칸으로
/// 보낸다. 전선의 사단이 병력을 채운다. 명령은 몇 개뿐이다.
#[test]
fn scene_1_products_travel_from_the_factory_to_the_front() {
    let mut game = Match::new(field(9));
    game.hurt(1, 400);
    game.step(Vec::new());
    assert_eq!(game.stock(0), 30, "만든 칸에 쌓인다");
    let leg = |g: &Match, to: usize| g.sends().iter().any(|s| (s.0, s.1) == (0, to));
    game.until("it goes to the front", 10, |g| leg(g, 8) || leg(g, 7));
    game.until("the division is whole", 200, |g| g.d(1).strength == 10_000);
    game.until("the rest goes to a hub", 50, |g| leg(g, 1) || leg(g, 6));
    // 채운 다음에도 전선의 칸과 그 뒤의 허브에 비축을 둔다.
    game.run(300);
    assert!(game.stock(7) >= 200, "{}", game.stock(7));
    assert!(game.stock(6) >= 2000, "{}", game.stock(6));
    assert!(game.shipped < 80, "{} orders", game.shipped);
}

/// 장면 2. 철도가 지나는 칸을 빼앗기면 그 너머로 가던 것이 멈춘다. 참모가 아랫줄로 돌아가는 길로 다시 보낸다.
/// 그 길도 끊기면 전선의 비축이 떨어지고 사단이 채우지 못한다.
#[test]
fn scene_2_a_cut_railway_is_gone_round_and_a_cut_land_starves() {
    let mut game = Match::new(field(9));
    game.set_stock(1, 6000);
    game.look();
    game.run(8);
    assert_eq!(game.carried(3, 4), 60, "철도로 간다");
    game.take(4, 1);
    game.step(Vec::new());
    assert_eq!(game.carried(3, 4), 0, "길이 끊기면 멈춘다");
    let rear = game.stock(1);
    game.run(7);
    assert!(game.carried(12, 13) > 0, "아랫줄로 돌아간다");
    // 건 것은 여럿이어도, 길이 끊긴 동안 떠나는 칸에서 사라진 것은 없다: 돌아간 만큼만 줄었다.
    let (made, round) = (7 * 30, 7 * 10);
    assert!(game.stock(1) >= rear - round && game.stock(1) <= rear + made);
    game.take(13, 1);
    for at in [5, 6, 7, 14, 15, 16] {
        game.set_stock(at, 0);
    }
    game.hurt(1, 1000);
    game.look();
    game.run(40);
    assert_eq!(game.d(1).strength, 9_000);
    assert_eq!(game.lack(1), Some(Lack::Empty), "허브는 있지만 비었다");
    assert!(game.sends().iter().all(|s| s.1 < 5), "{:?}", game.sends());
    // 길이 다시 열리면 잇는다.
    game.take(4, 0);
    game.until("the division is whole again", 200, |g| {
        g.d(1).strength == 10_000
    });
}

/// 장면 3. 포위된 사단은 그 칸에 쌓인 것을 다 쓰면 병력을 채우지 못하고, 조직력은 돌아오지 않는다.
#[test]
fn scene_3_a_pocket_lives_off_what_lies_there() {
    let mut game = Match::new(field(9));
    for at in [6, 16, 8] {
        game.take(at, 1);
    }
    game.set_stock(7, 300);
    game.hurt(1, 1000);
    let at = game.state.division_index(DivisionId(1)).unwrap();
    game.state.divisions[at].org = 100;
    game.look();
    game.step(Vec::new());
    assert_eq!((game.d(1).strength, game.stock(7)), (9_300, 0));
    game.run(40);
    assert_eq!((game.d(1).strength, game.d(1).org), (9_300, 100));
    assert_eq!(game.lack(1), Some(Lack::Cut));
}

/// 장면 4. 공장의 칸에서 나가는 길이 끊기면 그 칸이 가득 차 생산이 멈춘다. 점수는 가진 공장이라 그대로다.
#[test]
fn scene_4_a_factory_cut_off_stops_and_keeps_its_score() {
    let mut game = Match::new(field(9));
    let seen = |g: &Match| {
        let score = g.state.output(g.world())[0];
        (score / PRODUCT, g.state.factions[0].made / PRODUCT)
    };
    game.look();
    game.run(40);
    assert_eq!(seen(&game), (30, 30));
    for at in [1, 9] {
        game.take(at, 1);
    }
    game.look();
    game.until("the province is full", 40, |g| g.stock(0) == 500);
    game.step(Vec::new());
    assert_eq!(seen(&game), (30, 0));
    for at in [1, 9] {
        game.take(at, 0);
    }
    game.run(8);
    assert_eq!(seen(&game), (30, 30), "길이 열리면 다시 돈다");
}

/// 장면 5. 철도가 없는 길로는 조금만 간다. 철도를 놓거나 넓히면 그 구간으로 더 많이 간다.
#[test]
fn scene_5_a_railway_lets_more_through() {
    // 전선 뒤의 허브에서 전선의 칸으로. 아랫줄도 끊어 길을 하나로 둔다.
    let rate = |level: u8| {
        let mut world = field(9);
        if level > 0 {
            add_rail(&mut world, 6, 7, level);
        }
        world.initial_control[15] = Some(side(1));
        world.initial_control[16] = Some(side(1));
        let mut game = Match::new(world);
        game.set_stock(6, 3000);
        game.hurt(1, 9000);
        game.look();
        game.run(3);
        game.carried(6, 7)
    };
    assert_eq!([0, 1, 2].map(rate), [10, 60, 120]);
}

/// 장면 6. 길이 이어져 있으면 싸우는 동안에도 들어와 더 오래 버틴다. 끊기면 미리 쌓아 둔 만큼만 더 버틴다.
#[test]
fn scene_6_an_open_way_or_a_store_holds_a_province_longer() {
    let hold = |store: i64, linked: bool| {
        let mut world = field(9);
        // 조직력이 먼저 무너지면 쌓아 둔 것과 상관없이 물러난다. 병력으로 갈리는 싸움을 본다.
        world.rules.org_damage = 100;
        world.rules.strength_damage = 1500;
        add_rail(&mut world, 6, 7, 3);
        for _ in 0..2 {
            add_division(&mut world, 1, 8, None);
        }
        let mut game = Match::new(world);
        game.set_stock(6, 3000);
        game.set_stock(7, store);
        for at in [6, 16] {
            game.take(at, usize::from(!linked));
        }
        for d in game.state.divisions.iter_mut().skip(1) {
            d.entry = Some(Entry {
                from: d.location,
                tick: 0,
            });
            d.location = p(7);
        }
        game.look();
        // 지키는 사단이 병력의 15%를 잃을 때까지.
        let mut ticks = 0;
        while game
            .state
            .division(DivisionId(1))
            .is_some_and(|d| d.strength > 8_500)
        {
            let comes = game.sends().iter().any(|s| s.1 == 7 && s.2 > 0);
            assert!(linked || !comes);
            game.step(Vec::new());
            ticks += 1;
            assert!(ticks < 300, "{:?}", game.state.divisions);
        }
        ticks
    };
    let [linked, stored, empty] = [(0, true), (500, false), (0, false)].map(|h| hold(h.0, h.1));
    assert!(
        linked >= empty + 3 && stored >= empty + 3,
        "{linked} {stored} {empty}"
    );
}

/// 장면 7. 사단 만들기와 짓기는 그 칸의 재고로 하고, 목록의 위쪽 줄이 먼저 받는다. 같은 칸에서도 그렇다: 서버는
/// 한 칸에서 사단 만들기를 먼저 하지만, 시설의 줄이 위면 사단 만들기를 멈춰 둔다.
#[test]
fn scene_7_the_upper_line_is_served_first() {
    for factories_first in [true, false] {
        let mut world = field(9);
        // 짓고 만들 수 있는 허브는 후방의 하나뿐이다.
        world.provinces[6].hub = 0;
        let army = add_army(&mut world, 0, "A");
        world.initial_divisions[0].army = Some(army);
        let mut game = Match::new(world);
        game.set_stock(1, 6000);
        game.look();
        let mut list = ProductionList::standard(&Map::of(game.world()));
        for (line, on) in &mut list.lines {
            *on = [Line::Factories, Line::Raise].contains(line) || *on && *line != Line::Stock;
        }
        list.per_corps = Some(3);
        list.works = 1;
        let order = Order::SetProduction(list.clone());
        game.staffs[0].order(&order).unwrap();
        let spent = |g: &Match| {
            let books = &g.state.factions[0];
            (books.built / PRODUCT, books.mustered / PRODUCT)
        };
        // 넉넉할 때 둘 다 벌여 놓고, 재고가 떨어져 공장이 만드는 대로 쓰게 한다.
        game.until("both have begun", 20, |g| {
            let raising = |w: &sim::Work| matches!(w.job, sim::Job::Raise { .. });
            let works = &g.state.factions[0].works;
            works.iter().any(raising) && !works.iter().all(raising)
        });
        if !factories_first {
            list.lines.swap(7, 8);
            let order = Order::SetProduction(list);
            game.staffs[0].order(&order).unwrap();
        }
        game.set_stock(1, 0);
        game.run(16);
        let (mut built, mut mustered) = (0, 0);
        for _ in 0..60 {
            game.step(Vec::new());
            built += spent(&game).0;
            mustered += spent(&game).1;
        }
        let (first, second) = match factories_first {
            true => (built, mustered),
            false => (mustered, built),
        };
        assert!(
            first > 0 && second * 2 < first,
            "{factories_first}: {built} {mustered}"
        );
    }
}

/// 위의 줄을 기다리느라 하루 내내 멈춘 일은 자리를 비켜 준다. 그 줄이 말한다.
#[test]
fn a_work_that_waits_for_the_lines_above_steps_aside_after_a_day() {
    let mut world = field(9);
    world.provinces[6].hub = 0;
    let army = add_army(&mut world, 0, "A");
    world.initial_divisions[0].army = Some(army);
    let mut game = Match::new(world);
    game.set_stock(1, 6000);
    game.look();
    let mut list = ProductionList::standard(&Map::of(game.world()));
    for (line, on) in &mut list.lines {
        *on |= *line == Line::Raise;
    }
    list.per_corps = Some(3);
    list.works = 1;
    let order = Order::SetProduction(list);
    game.staffs[0].order(&order).unwrap();
    let raising = |g: &Match| g.state.factions[0].works.len();
    game.until("a division is begun", 20, |g| raising(g) == 1);
    // 직접 시킨 일이 그 허브에 오는 것을 모두 쓴다.
    game.step(vec![Basic::Raise {
        at: p(1),
        unit_type: sim::UnitTypeId(0),
        army: None,
        count: 1,
        by: None,
    }]);
    game.set_stock(1, 0);
    game.run(12);
    assert_eq!(game.staffs[0].held_works().count(), 1);
    assert_eq!(game.staffs[0].standing(Line::Raise).starved, 0);
    game.run(30);
    assert_eq!(game.staffs[0].standing(Line::Raise).starved, 1);
}

/// 장면 8. 빼앗은 칸의 재고를 새 주인이 쓴다: 그 칸에 선 사단이 채우고, 전선이 지나가면 남은 것을 허브로 거둔다.
#[test]
fn scene_8_captured_stock_serves_its_new_owner() {
    let mut world = field(9);
    world.provinces[0].factory = 0;
    sim::testkit::add_island(&mut world, 1); // 적이 지지 않게
    let island = world.provinces.len() - 1;
    world.provinces[island].factory = 1;
    let mut game = Match::new(world);
    game.set_stock(8, 450);
    game.hurt(1, 200);
    game.look();
    let go = Order::Move {
        division: DivisionId(1),
        destination: p(8),
    };
    game.staffs[0].order(&go).unwrap();
    game.until("it is taken", 60, |g| {
        g.state.controller(p(8)) == Some(side(0))
    });
    game.step(Vec::new());
    assert_eq!((game.d(1).strength, game.stock(8)), (10_000, 250));
    // 적의 마지막 칸과 맞대고 있는 동안은 비축으로 둔다. 적이 다 물러나 사단이 떠나면 거둔다.
    let back = Order::Move {
        division: DivisionId(1),
        destination: p(3),
    };
    game.take(17, 0);
    game.staffs[0].order(&back).unwrap();
    // 100이 안 되는 자투리는 명령 하나의 값이 없어 둔다.
    game.until("it is gathered", 60, |g| g.stock(8) < 100);
    assert!(game.stock(6) >= 100, "{}", game.stock(6));
}

// ---- 공장의 칸과 쓸 곳이 있는 칸 ----

/// 한 틱에 같은 길로 다시 거는 일이 없는지 보며 돌린다. 보급의 명령의 수를 돌려준다.
fn orders_in(game: &mut Match, ticks: u64) -> usize {
    let before = game.shipped;
    game.run(ticks);
    game.shipped - before
}

/// 전선의 칸에 선 공장도 계속 돈다: 비축을 남기고 나머지를 내보낸다. 곁의 허브가 찼으면 그 너머로 간다.
#[test]
fn a_factory_on_the_front_keeps_running() {
    let mut world = field(9);
    (world.provinces[0].factory, world.provinces[7].factory) = (0, 2); // 나가는 길(틱당 10)보다 적게 만든다
    let mut game = Match::new(world);
    game.set_stock(6, 2900);
    game.look();
    game.run(100);
    let running = |g: &Match| g.state.output(g.world())[0] / PRODUCT;
    for _ in 0..48 {
        game.step(Vec::new());
        assert_eq!(running(&game), 6);
    }
    assert!(game.stock(7) >= 250, "비축은 남는다: {}", game.stock(7));
    assert!(game.stock(1) > 100, "{}", game.stock(1));
}

/// 옆 칸의 싸움으로 멈춘 철도 일이, 전선의 공장이 내보내는 것을 막지 않는다.
#[test]
fn a_railway_halted_by_a_battle_holds_nothing_back() {
    let mut world = field(9);
    (world.provinces[0].factory, world.provinces[7].factory) = (0, 2);
    add_division(&mut world, 0, 16, None);
    add_division(&mut world, 1, 17, None);
    let mut game = Match::new(world);
    game.set_stock(7, 450);
    game.look();
    game.step(vec![Basic::BuildRail {
        route: vec![p(7), p(16)],
        level: 2,
        by: None,
    }]);
    let tick = game.state.tick;
    let raider = &mut game.state.divisions[2];
    (raider.entry, raider.location) = (Some(Entry { from: p(17), tick }), p(16));
    for _ in 0..30 {
        // 싸움이 끝나지 않게 한다.
        for d in &mut game.state.divisions[1..] {
            (d.strength, d.org) = (10_000, 1000);
        }
        game.set_stock(16, 500); // 싸우는 칸이 옆 칸의 것을 받아 갈 일이 없게
        game.step(Vec::new());
    }
    assert!(game.state.embattled()[16]);
    assert!(game.stock(7) < 450, "{}", game.stock(7));
    assert!(game.sends().contains(&(7, 6, 10)), "{:?}", game.sends());
}

/// 끝나기 직전에 "여기에 먼저 모으기"를 걸어 가득 찬 공장의 칸에서 퍼내도 점수가 그대로다(이슈 #92).
#[test]
fn a_rally_at_the_end_does_not_raise_the_score() {
    let play = |rallies: bool| {
        let mut world = field(9);
        world.time_limit = Some(4);
        let mut game = Match::new(world);
        for (at, full) in [(0, 500), (1, 6000), (6, 3000), (7, 500), (16, 500)] {
            game.set_stock(at, full);
        }
        game.look();
        game.run(2);
        assert_eq!(game.stock(0), 500, "쓰는 곳이 없어 가득 차 있다");
        if rallies {
            let (province, on) = (p(9), true);
            let order = Order::Rally { province, on };
            game.staffs[0].order(&order).unwrap();
        }
        game.run(2);
        assert_eq!(game.stock(0) < 500, rallies);
        let outcome = game.state.outcome(game.world()).unwrap();
        outcome.output[0] / PRODUCT
    };
    assert_eq!([play(false), play(true)], [30, 30]);
}

/// 공장의 칸에 "먼저 모으기"를 걸어도 들어온 것이 도로 나가지 않고 찬다.
#[test]
fn a_rally_in_a_province_with_a_factory_fills() {
    let mut world = field(9);
    (world.provinces[0].factory, world.provinces[4].factory) = (0, 2);
    let mut game = Match::new(world);
    game.set_stock(1, 4000);
    game.look();
    game.run(12);
    let order = Order::Rally {
        province: p(4),
        on: true,
    };
    game.staffs[0].order(&order).unwrap();
    game.until("it is full", 30, |g| g.stock(4) >= 480);
    let given = orders_in(&mut game, 24);
    assert!(game.stock(4) >= 450 && given <= 8, "{given}");
    assert!(game.sends().iter().all(|s| s.0 != 4), "{:?}", game.sends());
}

/// 비축으로 잡아 둔 재고는 허브의 자리를 차지한다. 먼저 모으는 허브가 가득 차도 공장은 자리가 있는 먼 허브로 내보내고,
/// 가득 찬 곳으로 걸었다 거두기를 되풀이하지 않는다.
#[test]
fn a_hub_full_of_what_it_keeps_has_no_room() {
    let mut world = field(12);
    world.provinces[4].hub = 5;
    let mut game = Match::new(world);
    game.look();
    let order = Order::Rally {
        province: p(1),
        on: true,
    };
    game.staffs[0].order(&order).unwrap();
    let full = game.world().rules.economy.storage(2) / PRODUCT;
    let mut wasted = 0;
    for tick in 0..100 {
        game.set_stock(1, full);
        game.run(1);
        if tick >= 40 {
            wasted += game.state.factions[0].wasted;
            let into = |s: &(usize, usize, i64)| s.0 == 0 && s.1 == 1;
            assert!(!game.sends().iter().any(into), "{:?}", game.sends());
        }
    }
    assert_eq!(wasted, 0);
}

/// 전선 뒤의 허브가 공장에서 가장 가까운 허브이고 이어진 허브가 모두 찼으면, 걸지 않고 둔다.
#[test]
fn nothing_is_sent_round_in_circles_to_a_full_hub_behind_the_front() {
    let mut world = field(9);
    world.provinces[1].hub = 0;
    world.provinces[0].factory = 2;
    let mut game = Match::new(world);
    let full = game.world().rules.economy.storage(1) / PRODUCT;
    game.look();
    for _ in 0..40 {
        game.set_stock(6, full);
        game.run(1);
    }
    let mut given = 0;
    for _ in 0..60 {
        game.set_stock(6, full);
        given += orders_in(&mut game, 1);
    }
    assert!(given <= 2, "{given}");
}

/// 전선의 칸에서 남는 것을 다친 이웃에 보내는 일을 걸었다 거뒀다 하지 않는다.
#[test]
fn what_is_spare_on_the_front_is_not_sent_and_called_back() {
    let mut world = field(9);
    (world.provinces[0].factory, world.provinces[7].factory) = (0, 8);
    add_division(&mut world, 0, 16, None);
    let mut game = Match::new(world);
    game.set_stock(7, 500);
    game.hurt(2, 5000);
    game.look();
    let mut called_back = 0;
    for _ in 0..60 {
        let given = game.staffs[0].clone().commands();
        let cancels = |o: &&Basic| matches!(o, Basic::CancelSends { .. });
        called_back += given.iter().filter(cancels).count();
        game.step(Vec::new());
    }
    assert!(called_back <= 1, "{called_back}");
    assert!(game.d(2).strength > 5_300, "{}", game.d(2).strength);
}

/// 걸 수 있는 수가 덜 급한 것으로 차 있어도 급한 것의 자리는 남는다. 길이 끊겨 거두는 틱에도 거부되지 않는다.
#[test]
fn urgent_needs_have_room_among_the_sends_of_a_faction() {
    let mut world = field(9);
    world.rules.economy.max_sends = 8;
    let army = add_army(&mut world, 0, "A");
    world.initial_divisions[0].army = Some(army);
    for at in [3, 5] {
        world.provinces[at].hub = 1;
    }
    let mut game = Match::new(world);
    game.set_stock(1, 6000);
    game.look();
    // 여러 곳에 벌인 일이 자리를 다 쓰려 든다.
    let sites: Vec<_> = [2, 4, 10, 11, 12, 13, 14].map(p).to_vec();
    game.step(vec![Basic::Build {
        facility: Build::Factory,
        provinces: sites,
        level: 3,
        by: None,
    }]);
    game.run(30);
    assert!(game.state.sends[0].list.len() <= 6, "{:?}", game.sends());
    game.hurt(1, 5000);
    game.set_stock(7, 0);
    game.set_stock(6, 3000);
    game.until("it heals", 12, |g| g.d(1).strength > 5_000);
    // 길을 자꾸 끊었다 잇는다. 거부가 나면 `step`이 멈춘다.
    for _ in 0..6 {
        game.take(5, 1);
        game.run(7);
        game.take(5, 0);
        game.run(7);
    }
}

/// 여러 칸에서 한꺼번에 거둘 때도 길의 4분의 1은 급한 것의 자리로 남는다.
#[test]
fn gathering_leaves_room_on_the_way_for_what_is_urgent() {
    let mut world = field(9);
    world.provinces[0].factory = 0;
    for at in [3, 4, 5] {
        // 전선 뒤의 허브로 가는 마지막 구간을 철도 없는 길 하나로 둔다.
        world.initial_control[at + 9] = Some(side(1));
    }
    world.provinces[1].hub = 0;
    let mut game = Match::new(world);
    for at in [0, 1, 2, 9, 10] {
        game.set_stock(at, 500);
    }
    game.set_stock(7, 300);
    game.look();
    let total = bound_for(&game, 6);
    assert_eq!(total, 1080, "하루 치 1,440의 4분의 3");
}

/// 사단이 선 칸에 "먼저 모으기"를 걸고 다 찬 뒤에는, 걸었다 거뒀다를 되풀이하지 않는다.
#[test]
fn a_full_rally_under_a_division_asks_for_no_more() {
    let mut game = Match::new(field(9));
    game.set_stock(1, 6000);
    game.set_stock(6, 3000);
    game.look();
    game.run(6);
    let order = Order::Rally {
        province: p(7),
        on: true,
    };
    game.staffs[0].order(&order).unwrap();
    game.until("it is full", 60, |g| g.stock(7) == 500);
    game.run(12);
    let to_front = |g: &Match| -> std::collections::BTreeSet<sim::SendId> {
        let sends = g.state.sends[0].list.iter();
        sends.filter(|s| s.to() == p(7)).map(|s| s.id).collect()
    };
    let mut seen = to_front(&game);
    for _ in 0..48 {
        game.step(Vec::new());
        seen.extend(to_front(&game));
    }
    assert!(seen.len() <= 1, "{seen:?}");
}

// ---- 거두는 것 ----

/// 길 가운데에서 싸움이 나면 거두고 돌아간다.
#[test]
fn a_battle_on_the_way_is_gone_round() {
    let mut world = field(9);
    add_division(&mut world, 1, 8, None);
    add_division(&mut world, 0, 4, None);
    let mut game = Match::new(world);
    game.set_stock(1, 6000);
    game.look();
    game.run(8);
    assert!(game.carried(3, 4) > 0);
    // 적이 4에 들어왔다.
    let enemy = game.state.division_index(DivisionId(2)).unwrap();
    let tick = game.state.tick;
    let raider = &mut game.state.divisions[enemy];
    (raider.entry, raider.location) = (Some(Entry { from: p(5), tick }), p(4));
    game.run(7);
    assert!(game.state.embattled()[4]);
    let through = |g: &Match| {
        let sends = g.state.sends[0].list.iter();
        sends.filter(|s| s.path[1..].contains(&p(4))).count()
    };
    assert_eq!(through(&game), 0, "{:?}", game.sends());
    assert!(game.carried(12, 13) > 0);
}

/// 받을 까닭이 없어진 것과, 받는 허브가 이미 찬 것은 거둔다.
#[test]
fn what_nobody_waits_for_is_called_back() {
    let mut game = Match::new(field(9));
    game.hurt(1, 5000);
    game.set_stock(6, 3000);
    game.look();
    game.run(2);
    let to = |g: &Match, at: usize| g.sends().iter().filter(|s| s.1 == at).count();
    assert!(to(&game, 7) > 0);
    // 사단이 떠났다. 하루 치를 건 것이 끝나려면 아직 멀다.
    game.state.divisions[0].location = p(5);
    game.run(6);
    assert_eq!(to(&game, 7), 0, "{:?}", game.sends());

    let mut game = Match::new(field(9));
    game.set_stock(1, 6000);
    game.look();
    game.run(2);
    assert!(to(&game, 6) > 0);
    game.set_stock(6, 3000);
    game.run(8);
    assert_eq!(to(&game, 6), 0, "{:?}", game.sends());
}

/// 참모가 이번에 새로 보내기로 한 것 가운데 이 칸으로 가는 양.
fn bound_for(game: &Match, at: usize) -> i64 {
    let given = game.staffs[0].clone().commands();
    let amount = |o: &Basic| match o {
        Basic::Send { path, amount } if path.last() == Some(&p(at)) => *amount / PRODUCT,
        _ => 0,
    };
    given.iter().map(amount).sum()
}

/// 더 급한 칸이 먼저 따져도, 사단이 선 칸에서 그 사단이 쓸 몫은 가져가지 않는다.
#[test]
fn a_province_keeps_what_its_own_divisions_will_use() {
    let mut world = field(9);
    world.provinces[0].factory = 0;
    add_division(&mut world, 0, 16, None);
    let mut game = Match::new(world);
    game.set_stock(16, 500);
    game.hurt(1, 5000);
    game.hurt(2, 200);
    game.look();
    assert_eq!(bound_for(&game, 7), 0);
    // 다치지 않았으면 비축을 넘는 것은 보낸다.
    game.hurt(2, 0);
    game.staffs[0] = new_staff(&Map::of(game.world()), 0);
    game.look();
    assert_eq!(bound_for(&game, 7), 200);
}

/// 덜 급한 일이 구간의 열 틱 치를 다 썼어도, 사단의 회복은 하루 치의 나머지를 쓴다. 회복의 줄을 아래로 옮겨도 그렇다.
#[test]
fn recovery_has_the_rest_of_a_segment() {
    let mut world = field(9);
    world.provinces[0].factory = 0;
    add_division(&mut world, 0, 3, None);
    let mut game = Match::new(world);
    game.set_stock(1, 6000);
    game.look();
    let mut list = ProductionList::standard(&Map::of(game.world()));
    let resting = list.lines.remove(1);
    assert_eq!(resting.0, Line::Resting);
    list.lines.push(resting);
    game.staffs[0].order(&Order::SetProduction(list)).unwrap();
    game.step(vec![Basic::Build {
        facility: Build::Factory,
        provinces: vec![p(3)],
        level: 3,
        by: None,
    }]);
    game.set_stock(3, 0);
    game.hurt(2, 9000);
    // 걸어 둔 것이 없는 새 참모로 따진다.
    let mut list = game.staffs[0].production().clone();
    let resting = list.lines.iter().position(|l| l.0 == Line::Resting);
    assert_eq!(resting, Some(8));
    list.works = 1;
    game.state.sends[0].list.clear();
    game.staffs[0] = new_staff(&Map::of(game.world()), 0);
    game.staffs[0].order(&Order::SetProduction(list)).unwrap();
    game.look();
    let coming = bound_for(&game, 3);
    let given = game.staffs[0].clone().commands();
    let first = given.iter().find_map(|o| match o {
        Basic::Send { path, amount } if path.last() == Some(&p(3)) => Some(*amount / PRODUCT),
        _ => None,
    });
    assert_eq!(
        first,
        Some(360),
        "일은 열 틱 치(600)에서 전선의 몫을 뺀 만큼이다"
    );
    assert!(coming > 600, "{coming}");
}

/// 전선 뒤의 허브를 목표까지 채운 다음 끝까지 채울 때, 이미 있는 것을 다시 세어 넘치게 보내지 않는다.
#[test]
fn a_hub_is_not_sent_more_than_it_holds() {
    let mut world = field(9);
    for at in 0..6 {
        add_rail(&mut world, at, at + 1, 5);
    }
    world.initial_divisions.clear();
    add_division(&mut world, 0, 7, None);
    let mut game = Match::new(world);
    game.set_stock(1, 6000);
    game.set_stock(6, 1600);
    game.set_stock(7, 300);
    let mut list = ProductionList::standard(&Map::of(game.world()));
    list.lines[6].1 = true;
    assert_eq!(list.lines[6].0, Line::Stock);
    game.look();
    game.staffs[0] = new_staff(&Map::of(game.world()), 0);
    game.staffs[0].order(&Order::SetProduction(list)).unwrap();
    game.look();
    assert_eq!(bound_for(&game, 6), 2700 - 1600);
}

/// 사단의 칸에 조금 모자랄 때마다 보내지 않는다.
#[test]
fn small_wants_wait_until_they_are_worth_an_order() {
    let mut world = field(9);
    world.provinces[0].factory = 0;
    let mut game = Match::new(world);
    game.set_stock(6, 2900);
    game.set_stock(7, 300);
    game.look();
    game.run(6);
    // 여섯 틱마다 병력을 30씩 잃는다.
    let mut given = 0;
    for _ in 0..20 {
        let lost = 10_000 - game.d(1).strength + 30;
        game.hurt(1, lost);
        given += orders_in(&mut game, 6);
    }
    assert!(given <= 8, "{given}");
    assert_eq!(game.d(1).strength, 10_000);
}

// ---- 플레이어가 정하는 것 ----

/// "여기에 먼저 모으기": 가리킨 칸을 다른 허브보다 먼저 채우고, 거두면 그만둔다. 칸을 잃으면 저절로 거둔다.
#[test]
fn a_rally_fills_its_province_before_the_other_hubs() {
    let mut world = field(12);
    world.provinces[5].hub = 1; // 전선 뒤가 아닌 허브
    world.provinces[0].factory = 0;
    let play = |rally: bool| {
        let mut game = Match::new(world.clone());
        game.set_stock(1, 3000);
        game.look();
        let order = Order::Rally {
            province: p(5),
            on: true,
        };
        if rally {
            game.staffs[0].order(&order).unwrap();
            assert_eq!(game.staffs[0].rally(), [p(5)]);
        }
        game.run(120);
        (game.stock(5), game.stock(9), game)
    };
    let (there, front, mut game) = play(true);
    assert!(there > 2000 && front < 500, "{there} {front}");
    let (there, front, _) = play(false);
    assert!(there < 500 && front > 1500, "{there} {front}");
    game.take(5, 1);
    game.look();
    game.step(Vec::new());
    assert_eq!(game.staffs[0].rally(), []);
    // 남의 칸은 가리키지 못한다.
    let order = Order::Rally {
        province: p(5),
        on: true,
    };
    let refused = game.staffs[0].order(&order);
    assert_eq!(refused, Err(staff::Refusal::InvalidTarget));
}

/// 먼저 모으는 허브에서도 직접 시킨 창설은 절반을 넘은 재고를 쓴다(이슈 #176). 절반은 늘 남고, 멈춤과 재개를 되풀이하지 않는다.
#[test]
fn a_division_ordered_where_products_are_gathered_is_raised() {
    // 목록을 한 번도 고치지 않은 판에서도 같다.
    for (hub, listed) in [(1, true), (3, true), (3, false)] {
        let mut world = field(12);
        world.provinces[5].hub = hub;
        let mut game = Match::new(world);
        let full = game.world().rules.economy.storage(hub) / PRODUCT;
        game.set_stock(1, 4000);
        game.set_stock(5, full);
        game.look();
        let list = ProductionList::standard(&Map::of(game.world()));
        if listed {
            game.staffs[0].order(&Order::SetProduction(list)).unwrap();
        }
        let (province, on) = (p(5), true);
        game.staffs[0]
            .order(&Order::Rally { province, on })
            .unwrap();
        game.step(vec![Basic::Raise {
            at: p(5),
            unit_type: UnitTypeId(0),
            count: 1,
            army: None,
            by: None,
        }]);
        let (mut ticks, mut least, mut turns, mut paused) = (0, full, 0, false);
        while let Some(work) = game.state.factions[0].works.first() {
            turns += u32::from(work.paused() != paused);
            paused = work.paused();
            least = least.min(game.stock(5));
            assert!(ticks < 1_000, "hub {hub}: {work:?}");
            game.run(1);
            ticks += 1;
        }
        // 여섯 틱마다 따지므로 그동안 쓰는 것(틱당 100)만큼은 절반 아래로 내려간다.
        assert!(least >= full / 2 - 600, "hub {hub}: {least} of {full}");
        assert!(turns <= 10, "hub {hub}: {turns}");
    }
}

/// 직접 시킨 일이 있어도 모아 둔 것은 그 일만 쓴다: 같은 칸에 목록이 시킨 일도, 다른 칸도 가져가지 않는다.
#[test]
fn only_what_the_player_orders_draws_on_what_is_gathered() {
    let mut world = field(12);
    world.provinces[5].hub = 3;
    let mut game = Match::new(world);
    let full = game.world().rules.economy.storage(3) / PRODUCT;
    game.set_stock(5, full);
    game.look();
    let list = ProductionList::standard(&Map::of(game.world()));
    let (province, on) = (p(5), true);
    for order in [Order::SetProduction(list), Order::Rally { province, on }] {
        game.staffs[0].order(&order).unwrap();
    }
    game.run(48); // 모으라고 하기 전에 거기서 보낸 것이 끝난다
    game.set_stock(5, full);
    let raise = |by| Basic::Raise {
        at: p(5),
        unit_type: UnitTypeId(0),
        count: 1,
        army: None,
        by,
    };
    // 목록의 것이 먼저다. 서버는 같은 일이면 먼저 시킨 것부터 준다.
    let aim = [None; 2];
    game.step(vec![raise(Some(sim::ByList { mark: 9, aim })), raise(None)]);
    let got = |game: &Match, by_list: bool| -> i64 {
        let works = game.state.factions[0].works.iter();
        let mine = works.filter(|w| w.by.is_some() == by_list);
        let spent = |w: &sim::Work| match w.job {
            sim::Job::Raise { progress, .. } => progress,
            _ => 0,
        };
        mine.map(spent).sum::<i64>() / PRODUCT
    };
    for _ in 0..60 {
        game.run(1);
        assert!(game.sends().iter().all(|s| s.0 != 5), "{:?}", game.sends());
        assert!(game.stock(5) >= full / 2 - 600, "{}", game.stock(5));
    }
    assert!(got(&game, true) <= 800, "{}", got(&game, true));
    assert!(got(&game, false) >= 3000, "{}", got(&game, false));
}

/// 먼저 모으는 작은 허브에 여럿을 시키면 먼저 시킨 것부터 끝난다. 한꺼번에 이어져 비축을 다 쓰지 않는다.
#[test]
fn works_take_turns_where_products_are_gathered() {
    let mut world = field(12);
    world.provinces[5].hub = 1;
    let mut game = Match::new(world);
    let full = game.world().rules.economy.storage(1) / PRODUCT;
    game.set_stock(1, 4000);
    game.set_stock(5, full);
    game.look();
    let (province, on) = (p(5), true);
    game.staffs[0]
        .order(&Order::Rally { province, on })
        .unwrap();
    let raise = || Basic::Raise {
        at: p(5),
        unit_type: UnitTypeId(0),
        count: 1,
        army: None,
        by: None,
    };
    let ids = |game: &Match| -> Vec<u32> {
        let works = game.state.factions[0].works.iter();
        works.map(|w| w.id.0).collect()
    };
    game.step(vec![raise(), raise(), raise()]);
    let all = ids(&game);
    let mut left = all.clone();
    for _ in 0..1_500 {
        game.run(1);
        // 첫 틱에는 셋이 다 쓴다. 멈추라는 명령이 닿기 전이다.
        assert!(game.stock(5) >= full / 2 - 600, "{}", game.stock(5));
        let now = ids(&game);
        assert!(all.ends_with(&now), "{now:?}");
        left = now;
    }
    assert!(left.is_empty(), "{left:?}");
}

/// 이을 때 더 쌓여야 하는 양은 일마다 다르다. 적게 쌓여도 이어지는 일을 나중에 시켜도, 먼저 시킨 창설을 앞지르지 않는다.
#[test]
fn a_later_work_that_needs_less_does_not_overtake_where_products_are_gathered() {
    let build = |facility, level| Basic::Build {
        facility,
        provinces: vec![p(5)],
        level,
        by: None,
    };
    let rail = Basic::BuildRail {
        route: vec![p(5), p(6)],
        level: 5,
        by: None,
    };
    let later = [
        None,
        Some(build(Build::Factory, 3)),
        Some(build(Build::Hub, 3)),
        Some(rail),
    ];
    let mut alone = 0;
    for order in later {
        let mut world = field(12);
        world.provinces[5].hub = 2;
        let mut game = Match::new(world);
        let full = game.world().rules.economy.storage(2) / PRODUCT;
        game.set_stock(1, 4000);
        game.set_stock(5, full);
        game.look();
        let (province, on) = (p(5), true);
        game.staffs[0]
            .order(&Order::Rally { province, on })
            .unwrap();
        game.step(vec![Basic::Raise {
            at: p(5),
            unit_type: UnitTypeId(0),
            count: 1,
            army: None,
            by: None,
        }]);
        let first = game.state.factions[0].works[0].id;
        game.run(24);
        let what = format!("{order:?}");
        game.step(order.into_iter().collect());
        let mut ticks = 0;
        let going = |game: &Match| {
            let mut works = game.state.factions[0].works.iter();
            works.any(|w| w.id == first)
        };
        while going(&game) {
            assert!(ticks < 1_000, "{what}");
            game.run(1);
            ticks += 1;
        }
        game.until("the later one is done too", 1_000, |g| {
            g.state.factions[0].works.is_empty()
        });
        if alone == 0 {
            alone = ticks;
        }
        assert!(ticks <= alone + 48, "{what}: {ticks}, alone {alone}");
    }
}

/// 직접 시킨 철도는 재고가 많은 끝에서 쓴다. 그 끝이 먼저 모으는 칸이면 거기서도 절반을 남긴다.
#[test]
fn a_railway_leaves_half_of_what_is_gathered_at_either_end() {
    let mut world = field(12);
    (world.provinces[4].hub, world.provinces[5].hub) = (1, 1);
    let mut game = Match::new(world);
    let full = game.world().rules.economy.storage(1) / PRODUCT;
    game.set_stock(1, 4000); // 보내 올 것이 있어 일이 재고 때문에 멈추지는 않는다
    game.set_stock(4, full / 2 - 300);
    game.set_stock(5, full / 2 - 200);
    game.look();
    let list = ProductionList::standard(&Map::of(game.world()));
    let (province, on) = (p(5), true);
    for order in [Order::SetProduction(list), Order::Rally { province, on }] {
        game.staffs[0].order(&order).unwrap();
    }
    game.step(vec![Basic::BuildRail {
        route: vec![p(4), p(5)],
        level: 5,
        by: None,
    }]);
    for tick in 0..400 {
        game.run(1);
        assert!(game.stock(5) >= full / 2 - 400, "{}", game.stock(5));
        // 멈추라는 명령이 닿은 뒤로는 절반 아래에서 받지 않는다.
        let works = &game.state.factions[0].works;
        let received = works.iter().any(|w| w.received > 0);
        assert!(tick < 3 || game.stock(5) >= full / 2 - 50 || !received);
    }
    assert!(game.state.factions[0].works.is_empty());
}

/// 사단이 선 전선의 칸은 허브가 없어 얼마 쌓이지 않는다. 거기 먼저 모으면서 시킨 일도 된다.
#[test]
fn a_work_goes_on_where_products_are_gathered_on_the_front() {
    // 재고는 그 칸의 공장이 만드는 것뿐이다. 앞서 그 칸의 사단이 쓸 비축과 모으기가 다 잡아 가득 찬 채로 멈췄다.
    let mut world = field(9);
    (world.provinces[0].factory, world.provinces[7].factory) = (0, 5);
    let mut game = Match::new(world);
    game.set_stock(7, 500);
    game.look();
    let (province, on) = (p(7), true);
    game.staffs[0]
        .order(&Order::Rally { province, on })
        .unwrap();
    game.step(vec![Basic::Build {
        facility: Build::Hub,
        provinces: vec![p(7)],
        level: 1,
        by: None,
    }]);
    game.until("it is built", 600, |g| g.state.provinces[7].hub == 1);
}

/// 자동 생산 목록이 시킨 창설은 플레이어가 모아 둔 것을 쓰지 않는다. 거두면 쓴다.
#[test]
fn a_division_of_the_list_leaves_what_is_gathered() {
    let mut world = field(12);
    (world.provinces[1].hub, world.provinces[9].hub) = (0, 0);
    world.provinces[5].hub = 3;
    let army = add_army(&mut world, 0, "A");
    world.initial_divisions[0].army = Some(army);
    let mut game = Match::new(world);
    let full = game.world().rules.economy.storage(3) / PRODUCT;
    game.set_stock(5, full);
    game.look();
    let mut list = ProductionList::standard(&Map::of(game.world()));
    for (line, on) in &mut list.lines {
        *on |= *line == Line::Raise;
    }
    let order = Order::SetProduction(list);
    game.staffs[0].order(&order).unwrap();
    let rally = |on| Order::Rally { province: p(5), on };
    game.staffs[0].order(&rally(true)).unwrap();
    // 허브가 이것 하나뿐이라 아무것도 만들지 않고, 그 까닭을 말한다.
    let least = full * 95 / 100;
    for _ in 0..200 {
        game.run(1);
        assert!(game.stock(5) >= least, "{}", game.stock(5));
    }
    assert!(game.state.factions[0].works.is_empty());
    let standing = game.staffs[0].standing(Line::Raise);
    assert_eq!(standing.progress, staff::Progress::Gathering);
    game.staffs[0].order(&rally(false)).unwrap();
    game.until("it goes on", 96, |g| g.stock(5) < least);
}

/// 먼저 채울 군단의 사단이 선 칸에 먼저 보낸다.
#[test]
fn a_favored_corps_is_supplied_before_the_others() {
    let mut world = field(9);
    world.provinces[0].factory = 0;
    let armies = [add_army(&mut world, 0, "A"), add_army(&mut world, 0, "B")];
    world.initial_divisions[0].army = Some(armies[0]);
    add_division(&mut world, 0, 16, Some(armies[1]));
    let play = |favored: Option<ArmyId>| {
        let mut game = Match::new(world.clone());
        game.look();
        if let Some(army) = favored {
            let order = Order::Favor { army, on: true };
            game.staffs[0].order(&order).unwrap();
        }
        game.set_stock(6, 600);
        for id in [1, 2] {
            game.hurt(id, 2000);
        }
        game.run(40);
        [1, 2].map(|id| game.d(id).strength)
    };
    for (nth, army) in armies.into_iter().enumerate() {
        let healed = play(Some(army));
        assert!(healed[nth] > healed[1 - nth] + 200, "{nth}: {healed:?}");
    }
    let unknown = Order::Favor {
        army: ArmyId(99),
        on: true,
    };
    let mut game = Match::new(world.clone());
    game.look();
    let refused = game.staffs[0].order(&unknown);
    assert_eq!(refused, Err(staff::Refusal::NotYourArmy));
}

// ---- 까닭 ----

/// 사단 `id`가 `from`에서 `at`으로 들어가 싸우는 것으로 놓는다.
fn break_in(game: &mut Match, id: u32, from: usize, at: usize) {
    let index = game.state.division_index(DivisionId(id)).unwrap();
    let d = &mut game.state.divisions[index];
    d.location = p(at);
    d.entry = Some(Entry {
        from: p(from),
        tick: game.state.tick,
    });
}

/// 싸움이 끝나지 않게 모두의 조직력과 병력을 되돌리며 한 틱을 보내고, 사단 1이 받은 양을 돌려준다.
fn fight_on(game: &mut Match) -> i64 {
    for d in &mut game.state.divisions {
        (d.org, d.strength) = (1000, 5000);
    }
    game.step(Vec::new());
    game.d(1).received / PRODUCT
}

/// 싸움이 난 칸에도, 치는 사단이 떠나온 칸에도 참모가 보급을 계속 보낸다. 싸움이 났다고 보내던 것을 거두지 않는다.
#[test]
fn a_battle_is_fed_on_both_sides_of_the_border() {
    for attacking in [false, true] {
        let mut world = field(9);
        add_division(&mut world, 1, 8, None);
        let mut game = Match::new(world);
        game.set_stock(6, 3000);
        game.hurt(1, 5000);
        game.look();
        game.until("supply is on its way", 10, |g| g.carried(6, 7) > 0);
        if attacking {
            break_in(&mut game, 1, 7, 8);
        } else {
            break_in(&mut game, 2, 8, 7);
        }
        let first = game.sends();
        let received: i64 = (0..40).map(|_| fight_on(&mut game)).sum();
        assert!(received > 300, "{attacking}: {received}");
        // 잃은 것이 길이 하루에 나르는 양보다 많다. 막힌 것이 아니라 좁은 것이다.
        assert_eq!(game.lack(1), Some(Lack::Narrow), "{attacking}");
        assert!(first.iter().any(|s| s.1 == 7), "{attacking}: {first:?}");
    }
}

/// 싸우는 칸으로 가는 길이 좁아도 철도를 넓히려 들지 않는다: 거기에는 놓지 못한다. 싸우지 않으면 넓힌다.
#[test]
fn a_narrow_way_to_a_battle_is_not_widened() {
    for fighting in [false, true] {
        let mut world = field(9);
        add_division(&mut world, 1, 8, None);
        let mut game = Match::new(world);
        game.set_stock(6, 3000);
        game.look();
        let mut list = ProductionList::standard(&Map::of(game.world()));
        for (line, on) in &mut list.lines {
            if ![Line::Fighting, Line::Resting, Line::Manual].contains(line) {
                *on = *line == Line::Rails;
            }
        }
        game.staffs[0].order(&Order::SetProduction(list)).unwrap();
        if fighting {
            break_in(&mut game, 2, 8, 7);
        }
        let mut widened = false;
        for _ in 0..60 {
            fight_on(&mut game);
            game.set_stock(6, 3000);
            widened |= !game.state.factions[0].works.is_empty();
        }
        assert_eq!(widened, !fighting);
    }
}

/// 싸우는 칸을 지나는 길로는 보내지 않는다. 돌아가는 길이 있으면 그리로 간다.
#[test]
fn no_way_leads_through_a_battle() {
    let mut world = field(9);
    add_division(&mut world, 0, 4, None);
    add_division(&mut world, 1, 8, None);
    let mut game = Match::new(world);
    game.set_stock(1, 6000);
    break_in(&mut game, 3, 5, 4);
    game.look();
    for _ in 0..30 {
        fight_on(&mut game);
        let mut paths = game.state.sends[0].list.iter().map(|s| &s.path);
        assert!(paths.all(|path| !path[..path.len() - 1].contains(&p(4))));
    }
    assert!(game.carried(12, 13) > 0, "아랫줄로 돌아간다");
    let mut sends = game.sends().into_iter();
    assert!(sends.any(|s| s.1 == 4), "싸우는 칸으로도 간다");
}

/// "여기에 먼저 모으기"는 가리킨 칸이 싸우는 동안에도 채운다. 사단의 몫과 전선의 비축을 넘어 가득 채운다.
#[test]
fn a_rally_fills_its_province_in_a_battle_too() {
    let play = |rally: bool| {
        let mut world = field(9);
        world.provinces[7].hub = 1;
        add_division(&mut world, 1, 8, None);
        let mut game = Match::new(world);
        game.set_stock(1, 6000);
        break_in(&mut game, 2, 8, 7);
        game.look();
        if rally {
            let (province, on) = (p(7), true);
            game.staffs[0]
                .order(&Order::Rally { province, on })
                .unwrap();
        }
        for _ in 0..120 {
            // 아무도 다치지 않으므로 채우는 것은 비축뿐이다.
            for d in &mut game.state.divisions {
                (d.org, d.strength) = (1000, 10_000);
            }
            game.step(Vec::new());
            assert!(game.state.is_embattled(p(7)));
        }
        game.stock(7)
    };
    let (rallied, left) = (play(true), play(false));
    assert!(rallied > 1500 && left < 1300, "{rallied} {left}");
}

/// 적의 칸에서 싸우는 사단이 받지 못하는 까닭은 떠나온 칸이 정한다.
#[test]
fn the_staff_says_why_an_attacker_goes_without() {
    let attack = |change: &dyn Fn(&mut Match)| {
        let mut world = field(9);
        add_division(&mut world, 1, 8, None);
        add_division(&mut world, 1, 8, None);
        let mut game = Match::new(world);
        game.hurt(1, 100);
        break_in(&mut game, 1, 7, 8);
        change(&mut game);
        game.look();
        game.lack(1)
    };
    assert_eq!(attack(&|g| g.set_stock(7, 500)), None, "거기 재고로 채운다");
    assert_eq!(attack(&|g| g.set_stock(6, 3000)), Some(Lack::Coming));
    assert_eq!(attack(&|_| {}), Some(Lack::Empty));
    assert_eq!(attack(&|g| g.take(7, 1)), Some(Lack::Cut), "빼앗겼다");
    let fought = attack(&|g| {
        g.set_stock(7, 500);
        break_in(g, 2, 8, 7);
    });
    assert_eq!(fought, Some(Lack::Fighting), "거기서도 싸운다");
    let leaving = attack(&|g| {
        let d = &mut g.state.divisions[0];
        (d.retreating, d.entry) = (true, None);
        d.path.push_back(ProvinceId::from_index(7));
    });
    assert_eq!(leaving, Some(Lack::Fighting), "물러나는 중이다");
    let cut = attack(&|g| {
        for at in [6, 16] {
            g.take(at, 1);
        }
    });
    assert_eq!(cut, Some(Lack::Cut), "떠나온 칸이 끊겼다");
}

/// 끊긴 칸에서는 재고가 있어도, 조직력만 모자라도 끊겼다고 말한다: 조직력이 돌아오지 않는다.
#[test]
fn a_rested_division_is_told_that_it_is_cut_off() {
    let rest = |cut: bool, org: Option<i32>| {
        let mut game = Match::new(field(9));
        game.set_stock(7, 500);
        if let Some(org) = org {
            game.state.divisions[0].org = org;
        }
        for at in [6, 16] {
            game.take(at, usize::from(cut));
        }
        game.look();
        game.lack(1)
    };
    // 온전한 사단도 듣는다: 깎인 뒤에는 늦다.
    for org in [Some(200), None] {
        assert_eq!(rest(true, org), Some(Lack::Cut), "{org:?}");
        assert_eq!(rest(false, org), None, "{org:?}");
    }
}

/// 끊긴 칸의 사단은 싸우는 동안에도 끊겼다고 말한다. 온전하고 그 칸에 재고가 남아 있어도 그렇다. 이어진 땅이 맞닿아 있으면
/// 싸우는 칸은 끊긴 것이 아니다.
#[test]
fn a_division_that_fights_is_told_that_it_is_cut_off() {
    // 7에 선 사단이 8로 쳐 나가거나(`out`), 7에서 공격받는다.
    let fight = |cut: bool, out: bool| {
        let mut world = field(9);
        add_division(&mut world, 1, 8, None);
        let mut game = Match::new(world);
        // 7에 맞닿은 것은 허브로 이어지는 6과, 혼자 떨어져 재고만 많은 16이다.
        for at in [15, 17] {
            game.take(at, 1);
        }
        game.take(6, usize::from(cut));
        for at in [7, 16] {
            game.set_stock(at, 500);
        }
        match out {
            true => break_in(&mut game, 1, 7, 8),
            false => break_in(&mut game, 2, 8, 7),
        }
        game.look();
        game.lack(1)
    };
    for out in [false, true] {
        assert_eq!(fight(true, out), Some(Lack::Cut), "{out}");
        assert_eq!(fight(false, out), None, "{out}");
    }
}

/// 포위된 제 허브나 공장을 지키며 싸우는 사단은 끊긴 것이 아니다. 온전할 때는 말할 것이 없고, 다치면 재고가 없는 것이다.
#[test]
fn a_division_that_holds_its_own_source_is_not_told_that_it_is_cut_off() {
    let hold = |hub: u8, factory: u8, lost: i32| {
        let mut world = field(9);
        (world.provinces[7].hub, world.provinces[7].factory) = (hub, factory);
        add_division(&mut world, 1, 8, None);
        let mut game = Match::new(world);
        for at in [6, 16] {
            game.take(at, 1);
        }
        break_in(&mut game, 2, 8, 7);
        game.hurt(1, lost);
        game.look();
        game.lack(1)
    };
    for (hub, factory) in [(1, 0), (0, 1)] {
        assert_eq!(hold(hub, factory, 0), None, "{hub} {factory}");
        let lack = hold(hub, factory, 4_000);
        assert_eq!(lack, Some(Lack::Empty), "{hub} {factory}");
    }
    assert_eq!(hold(0, 0, 4_000), Some(Lack::Cut));
}

/// 서버가 조직력을 되돌려 주는 사단과, 참모가 끊겼다고 하지 않는 사단은 언제나 같다. 규칙이 두 곳에 있으므로 아무렇게나 도는
/// 판에서 틱마다 견준다.
#[test]
fn the_staff_and_the_server_agree_on_who_is_cut_off() {
    let mut seen = [0, 0];
    for (seed, offset) in (0..12).zip(0..) {
        let mut world = mixed_grid();
        // 싸움이 조직력을 깎지 않게 하고 모두 지친 채 시작한다. 그러면 조직력이 달라지는 것은 회복뿐이다.
        world.rules.org_damage = 0;
        for unit in &mut world.unit_types {
            unit.org_recovery = 1;
        }
        for (at, province) in world.provinces.iter_mut().enumerate() {
            let source = (at + offset) % 17 == 0;
            province.hub = u8::from(source && at % 2 == 0);
            province.factory = u8::from(source && at % 2 == 1);
        }
        let map = Map::of(&world);
        let mut script = Script::new(&world, 40 + seed);
        let mut engine = Engine::new(world);
        let mut state = engine.initial_state(seed);
        for d in &mut state.divisions {
            d.org /= 2;
        }
        for _ in 0..150 {
            let before = state.clone();
            let commands = script.commands(engine.world(), &state, 30);
            engine.step(&mut state, &commands);
            for faction in 0..state.factions.len() {
                let view = View::build(engine.world(), &state, side(faction));
                let mut staff = new_staff(&map, faction);
                staff.observe(&view);
                for d in state
                    .divisions
                    .iter()
                    .filter(|d| d.faction == side(faction))
                {
                    let here = &view.provinces[d.location.index()];
                    let rests = here.own.is_some() && !here.in_battle && !d.retreating;
                    let whole = engine.world().unit_type(d.unit_type).max_org;
                    let Some(old) = before.division(d.id).filter(|_| rests && d.org < whole) else {
                        continue;
                    };
                    let lacks = staff.lacking_divisions();
                    let cut = lacks.contains(&(d.id, Lack::Cut));
                    assert_eq!(d.org > old.org, !cut, "{seed} {} {:?}", state.tick, d.id);
                    seen[usize::from(cut)] += 1;
                }
            }
        }
    }
    assert!(seen.iter().all(|&n| n > 200), "{seen:?}");
}

/// 채우지 못하는 까닭이 그 칸의 말로 나온다.
#[test]
fn the_staff_says_why_a_division_goes_without() {
    // 보내는 중이다.
    let mut game = Match::new(field(9));
    game.set_stock(6, 3000);
    game.hurt(1, 100);
    game.look();
    assert_eq!(game.lack(1), Some(Lack::Coming));
    game.run(6);
    assert_eq!(game.lack(1), None, "칸에 온 것으로 채우고 있다");
    // 재고는 많은데 길이 좁다.
    let mut world = field(9);
    for _ in 0..6 {
        add_division(&mut world, 0, 7, None);
    }
    let mut game = Match::new(world);
    game.set_stock(6, 3000);
    game.set_stock(1, 6000);
    for id in 1..=7 {
        game.hurt(id, 5000);
    }
    game.look();
    game.run(13);
    assert_eq!(game.lack(1), Some(Lack::Narrow));
}

// ---- 명령의 수 ----

/// 커밋된 지도에서 모두 다친 채로 시작해도, 한 틱에 내는 보급의 명령이 방이 쌓아 두는 한도(256)에 한참 못 미치고,
/// 걸어 둔 것이 서버의 한도 안이다.
#[test]
fn supply_never_floods_the_server() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    for name in ["duel", "europe"] {
        let mut game = Match::new(data::load(&dir, name).unwrap());
        for d in &mut game.state.divisions {
            d.strength /= 2;
        }
        game.look();
        let limit = game.world().rules.economy.max_sends;
        for _ in 0..60 {
            game.step(Vec::new());
            assert!(game.state.sends.iter().all(|s| s.list.len() < limit));
        }
        assert!(game.most <= 129, "{name}: {}", game.most);
        assert!(game.shipped < 60 * 8, "{name}: {}", game.shipped);
    }
}

/// 플레이어가 철거하는 시설은 목록이 그 자리에 다시 짓지 않는다.
#[test]
fn what_the_player_tears_down_is_not_built_again() {
    let mut world = field(9);
    world.provinces[1].factory = 1;
    let mut game = Match::new(world);
    game.set_stock(1, 6000);
    game.look();
    let mut list = ProductionList::standard(&Map::of(game.world()));
    list.lines[7].1 = true;
    game.staffs[0].order(&Order::SetProduction(list)).unwrap();
    game.step(vec![Basic::Demolish {
        facility: Build::Factory,
        provinces: vec![p(1)],
    }]);
    game.until("it is gone", 40, |g| g.state.provinces[1].factory == 0);
    game.run(40);
    assert_eq!(game.state.provinces[1].factory_work, 0);
    assert_eq!(game.staffs[0].given_up(Line::Factories), 1);
}

/// 큰 나라의 후방이 가득 차도, 자리가 남은 길과 빈 허브가 있는 동안에는 공장이 멈춰 있지 않는다. 칸이 이천 개가
/// 넘고 넘치는 허브가 수십 곳이면, 필요한 곳마다 땅을 훑는 길 찾기는 정해 둔 만큼을 앞에서 다 써 버린다.
#[test]
fn no_factory_of_a_large_land_waits_while_a_way_and_room_are_left() {
    const WIDTH: usize = 60;
    const HEIGHT: usize = 40;
    let mut world = grid(WIDTH, HEIGHT, 1, 0);
    world.factions.push(faction("f2".into(), "B".into()));
    world.initial_stock = 0;
    for (index, province) in world.provinces.iter_mut().enumerate() {
        let (x, y) = (index % WIDTH, index / WIDTH);
        for edge in &mut province.edges {
            edge.rail = None;
        }
        // 후방의 절반에는 공장이 딸린 허브가, 나머지에는 빈 허브가 성기게 있다.
        let site = x % 4 == 1 && y % 4 == 1;
        (province.hub, province.factory) = match site {
            true if x < WIDTH / 2 => (1, 3),
            true if y % 8 == 1 => (3, 0),
            _ => (0, 0),
        };
        if x == WIDTH - 1 {
            world.initial_control[index] = Some(side(1));
        }
    }
    world.provinces[WIDTH - 1].factory = 1; // 적이 지지 않게
    for y in (1..HEIGHT).step_by(4) {
        for x in 0..WIDTH - 2 {
            add_rail(&mut world, y * WIDTH + x, y * WIDTH + x + 1, 2);
        }
    }
    add_division(&mut world, 0, WIDTH - 2, None);
    let mut game = Match::new(world);
    for index in 0..WIDTH * HEIGHT {
        if game.state.provinces[index].factory > 0 && index % WIDTH < WIDTH / 2 {
            let storage = game.world().rules.economy.storage(1);
            game.state.provinces[index].stock = storage;
        }
    }
    game.look();
    let mut waiting = vec![0; WIDTH * HEIGHT];
    for tick in 0..160 {
        game.step(Vec::new());
        for at in stopped_for_nothing(&game) {
            waiting[at] += 1;
            assert!(waiting[at] < 24, "{tick}틱: {at}의 공장이 멈춰 있다");
        }
    }
    let books = &game.state.factions[0];
    assert!(10 * books.wasted < books.potential, "{books:?}");
}

/// 가득 차 멈춘 공장 가운데, 이번 틱에 자리가 남은 구간만 지나 반도 차지 않은 허브에 닿는 곳.
fn stopped_for_nothing(game: &Match) -> Vec<usize> {
    let economy = &game.world().rules.economy;
    let mut used: BTreeMap<(ProvinceId, ProvinceId), i64> = BTreeMap::new();
    for send in &game.state.sends[0].list {
        for pair in send.path.windows(2) {
            let key = (pair[0].min(pair[1]), pair[0].max(pair[1]));
            *used.entry(key).or_default() += send.moved;
        }
    }
    let provinces = &game.state.provinces;
    let full = |at: usize| provinces[at].stock >= economy.storage(provinces[at].hub);
    let ours = |p: ProvinceId| game.state.controller(p) == Some(side(0));
    let stopped =
        (0..provinces.len()).filter(|&at| provinces[at].factory > 0 && ours(p(at)) && full(at));
    let reaches = |from: usize| {
        let mut seen = BTreeSet::from([p(from)]);
        let mut queue = vec![p(from)];
        while let Some(here) = queue.pop() {
            let there = &provinces[here.index()];
            if there.hub > 0 && 2 * there.stock < economy.storage(there.hub) {
                return true;
            }
            for edge in &game.world().province(here).edges {
                let key = (here.min(edge.to), here.max(edge.to));
                let rail = game.state.rails.iter().find(|r| (r.a, r.b) == key);
                let level = rail.map_or(0, |r| r.level);
                let left = economy.capacity(level) - used.get(&key).copied().unwrap_or(0);
                if ours(edge.to) && left > 0 && seen.insert(edge.to) {
                    queue.push(edge.to);
                }
            }
        }
        false
    };
    stopped.filter(|&at| reaches(at)).collect()
}

/// 공장이 늘어도 공장의 칸에서 거두는 것이 보내기의 자리를 쥐고 있지 않는다. 칸이 반쯤 찼을 때 보내고 놓으므로, 쥔 수는
/// 공장의 수보다 훨씬 적고 쥔 시간은 공장의 수와 상관없다. 늘 걸어 두면 쥔 수가 공장의 수와 같아진다.
#[test]
fn factories_let_go_of_their_sends_however_many_there_are() {
    const WIDTH: usize = 41;
    let hold = |rows: usize| {
        let mut world = grid(WIDTH, rows, 1, 0);
        world.factions.push(faction("f2".into(), "B".into()));
        world.initial_stock = 0;
        for (index, province) in world.provinces.iter_mut().enumerate() {
            (province.hub, province.factory) = match index % WIDTH {
                40 => (0, 0),
                x if x % 4 == 1 => (5, 0),
                _ => (0, 1),
            };
            if index % WIDTH == WIDTH - 1 {
                world.initial_control[index] = Some(side(1));
            }
        }
        world.provinces[WIDTH - 1].factory = 1; // 적이 지지 않게
        add_division(&mut world, 0, WIDTH - 2, None);
        let factories = rows * 30;
        let mut game = Match::new(world);
        let mut since: BTreeMap<SendId, u64> = BTreeMap::new();
        let (mut held, mut longest) = (0, 0);
        for _ in 0..600 {
            game.step(Vec::new());
            let tick = game.state.tick;
            let hub = |p: ProvinceId| game.state.provinces[p.index()].hub > 0;
            let list = game.state.sends[0].list.iter();
            let live: Vec<_> = list.filter(|s| !hub(s.from())).map(|s| s.id).collect();
            since.retain(|id, _| live.contains(id));
            for id in &live {
                longest = longest.max(tick - *since.entry(*id).or_insert(tick));
            }
            held += live.len();
        }
        let books = &game.state.factions[0];
        assert!(20 * books.wasted < books.potential, "{books:?}");
        assert!(3 * held / 600 < factories, "{held} {factories}");
        longest
    };
    let (few, many) = (hold(3), hold(12));
    assert!(few <= 48 && many <= 48, "{few} {many}");
}

/// 하루 내내 하나도 옮기지 못한 보내기는 까닭과 상관없이 거둔다. 앞의 것이 구간을 다 쓰고 있는 것도 그렇다.
#[test]
fn a_send_that_stands_still_for_a_day_is_called_back() {
    let mut world = field(9);
    world.provinces[0].factory = 0;
    let mut game = Match::new(world);
    game.set_stock(1, 6000);
    let way = |amount| Basic::Send {
        path: (1..=6).map(p).collect(),
        amount: amount * PRODUCT,
    };
    game.step(vec![way(5000), way(400)]);
    game.run(2);
    let second = game.state.sends[0].list[1].id;
    let there = |g: &Match| g.state.sends[0].list.iter().any(|s| s.id == second);
    assert!(there(&game) && game.state.sends[0].list[1].moved == 0);
    game.until("it is called back", 40, |g| !there(g));
}

/// 걸 수 있는 수가 `sends`이고, `x < bare`인 공장의 칸마다 거둘 것이 쌓여 있다. 거기는 철도가 없어 하나가 오래 걸린다.
fn many_factories_and_few_sends(sends: usize, rows: usize, bare: usize) -> Match {
    const WIDTH: usize = 81;
    let mut world = grid(WIDTH, rows, 1, 0);
    world.factions.push(faction("f2".into(), "B".into()));
    world.initial_stock = 0;
    world.rules.economy.max_sends = sends;
    for (index, province) in world.provinces.iter_mut().enumerate() {
        let x = index % WIDTH;
        for edge in province.edges.iter_mut().filter(|_| x < bare) {
            edge.rail = None;
        }
        (province.hub, province.factory) = match x {
            80 => (0, 1),
            _ if x % 4 == 1 => (5, 0),
            _ => (0, u8::from(x < bare)),
        };
        if index % WIDTH == WIDTH - 1 {
            world.initial_control[index] = Some(side(1));
        }
    }
    let mut game = Match::new(world);
    for (index, province) in game.state.provinces.iter_mut().enumerate() {
        if province.hub == 0 && index % WIDTH < bare.min(80) {
            province.stock = 400 * PRODUCT;
        }
    }
    game
}

/// 공장의 칸에서 거두는 보내기의 수. 다 옮긴 것은 다음 틱까지 0으로 남으므로 세지 않는다.
fn gathering(game: &Match) -> usize {
    let hub = |at: usize| game.state.provinces[at].hub > 0;
    let sends = game.sends();
    sends.iter().filter(|s| s.2 > 0 && !hub(s.0)).count()
}

/// 공장의 칸에서 거두는 것은 걸 수 있는 수의 4분의 1(150)까지는 늘 쥐고, 그 위로는 남는 자리를 쓴다. 급한 것(150)과
/// 일(60)의 자리는 비워 둔다.
#[test]
fn factories_take_the_sends_that_nothing_else_needs() {
    let mut game = many_factories_and_few_sends(600, 15, 81);
    game.look();
    let mut most = 0;
    for _ in 0..60 {
        game.run(1);
        most = most.max(gathering(&game));
    }
    assert!((370..=600 - 150 - 60).contains(&most), "{most}");
}

/// 거두는 것이 남는 자리를 다 쥔 동안에도, 새로 시킨 일에 보낼 자리가 있다.
#[test]
fn factories_that_wait_do_not_keep_a_work_from_its_products() {
    let mut game = many_factories_and_few_sends(600, 15, 81);
    game.look();
    game.until("they hold all they may", 60, |g| gathering(g) > 370);
    let hubs = [1, 5, 9, 13];
    for hub in hubs {
        game.set_stock(hub, 0);
    }
    let works = hubs.map(|hub| Basic::Raise {
        at: p(hub),
        unit_type: UnitTypeId(0),
        army: None,
        count: 1,
        by: None,
    });
    game.step(works.to_vec());
    let all_coming = |g: &Match| {
        let lacks = g.staffs[0].lacking_works();
        lacks.len() == 4 && lacks.iter().all(|l| l.1 == Lack::Coming)
    };
    game.until("all four are sent to", 8, all_coming);
    assert!(gathering(&game) > 350);
}

/// 일에 가는 것이 자리를 다 쓰는 동안에도, 공장의 칸은 제 몫의 안에서 거둔다.
#[test]
fn works_do_not_keep_the_factories_from_their_share() {
    let mut game = many_factories_and_few_sends(80, 2, 40);
    let stock = |game: &mut Match, products| {
        for at in (0..162).filter(|at| at % 81 < 40 && at % 81 % 4 != 1) {
            game.set_stock(at, products);
        }
    };
    stock(&mut game, 0);
    for x in (41..80).step_by(4) {
        game.set_stock(x, 10_000);
        game.set_stock(x + 81, 10_000);
    }
    game.look();
    let sites = (0..162).filter(|at| (40..80).contains(&(at % 81)) && at % 81 % 4 != 1);
    game.step(vec![Basic::Build {
        facility: Build::Factory,
        provinces: sites.map(p).collect(),
        level: 1,
        by: None,
    }]);
    game.run(8);
    let to_sites = game.sends().len();
    stock(&mut game, 500);
    game.look();
    game.run(6);
    assert!(
        to_sites > 45 && gathering(&game) > 0,
        "{to_sites} {}",
        gathering(&game)
    );
}

/// 걸어 둘 수 있는 보내기를 다 써서 기다리는 공장의 칸은 그렇다고 말한다. 길이 좁은 것으로 적지 않으므로, 막힌 철도를
/// 푸는 줄이 소용없는 철도를 놓지 않는다.
#[test]
fn a_factory_that_waits_for_a_send_says_so() {
    let mut world = grid(41, 2, 1, 0);
    world.factions.push(faction("f2".into(), "B".into()));
    world.initial_stock = 0;
    world.rules.economy.max_sends = 1;
    for (index, province) in world.provinces.iter_mut().enumerate() {
        for edge in &mut province.edges {
            edge.rail = None;
        }
        (province.hub, province.factory) = match index % 41 {
            40 => (0, 1),
            x if x % 4 == 1 => (5, 0),
            _ => (0, 1),
        };
        if index % 41 == 40 {
            world.initial_control[index] = Some(side(1));
        }
    }
    let mut game = Match::new(world);
    for (index, province) in game.state.provinces.iter_mut().enumerate() {
        if province.hub == 0 && index % 41 != 40 {
            province.stock = 500 * PRODUCT;
        }
    }
    game.look();
    let mut list = ProductionList::standard(&Map::of(game.world()));
    for (line, on) in &mut list.lines {
        *on |= *line == Line::Rails;
    }
    game.staffs[0].order(&Order::SetProduction(list)).unwrap();
    for _ in 0..60 {
        game.run(1);
        assert!(game.staffs[0].auto_works().is_empty());
    }
    assert!(
        game.staffs[0].queued().len() > 40,
        "{:?}",
        game.staffs[0].queued()
    );
}

/// 공장이 많은 땅에서 허브가 모두 찼을 때. 걸 것이 한 번에 걸 수 있는 수보다 많아도 이어서 걸고, 찬 허브부터 비운다.
/// 넘치던 것이 빈 허브로 다 빠져 공장이 다시 돈다.
#[test]
fn a_land_of_full_hubs_gets_rid_of_what_it_makes() {
    const WIDTH: usize = 60;
    const HEIGHT: usize = 40;
    let mut world = grid(WIDTH, HEIGHT, 1, 0);
    world.factions.push(faction("f2".into(), "B".into()));
    world.initial_stock = 0;
    world.rules.economy.road_capacity = 20 * PRODUCT;
    for (index, province) in world.provinces.iter_mut().enumerate() {
        let (x, y) = (index % WIDTH, index / WIDTH);
        for edge in &mut province.edges {
            edge.rail = None;
        }
        let site = x % 4 == 1 && y % 4 == 1;
        let beside = (x % 4 == 1) != (y % 4 == 1) && x % 2 + y % 2 == 1;
        (province.hub, province.factory) = match (x < WIDTH / 2, site, beside) {
            (true, true, _) => (1, 0),
            (true, _, true) => (0, 2),
            (false, true, _) => (5, 0),
            _ => (0, 0),
        };
        if x == WIDTH - 1 {
            world.initial_control[index] = Some(side(1));
        }
    }
    world.provinces[WIDTH - 1].factory = 1; // 적이 지지 않게
    for y in (1..HEIGHT).step_by(4) {
        for x in 0..WIDTH - 2 {
            add_rail(&mut world, y * WIDTH + x, y * WIDTH + x + 1, 5);
        }
    }
    add_division(&mut world, 0, WIDTH - 2, None);
    let mut game = Match::new(world);
    for index in 0..WIDTH * HEIGHT {
        if index % WIDTH < WIDTH / 2 {
            let hub = game.state.provinces[index].hub;
            let full = game.world().rules.economy.storage(hub);
            game.state.provinces[index].stock = full;
        }
    }
    game.look();
    let is_hub = |g: &Match, at: usize| g.state.provinces[at].hub > 0;
    let first = orders_in(&mut game, 1);
    let sends = game.sends();
    let from_hubs = sends.iter().filter(|s| is_hub(&game, s.0)).count();
    assert!(from_hubs >= 20, "{from_hubs} of {first}");
    assert!(sends.len() > from_hubs, "and the provinces send too");
    let lost = |game: &mut Match, ticks| {
        let (mut wasted, mut potential) = (0, 0);
        for _ in 0..ticks {
            game.run(1);
            wasted += game.state.factions[0].wasted;
            potential += game.state.factions[0].potential;
        }
        1000 * wasted / potential
    };
    // 넘치던 것이 빠지면서 멈췄던 공장이 다시 돈다. 쓰는 곳이 없으므로, 그 뒤로 빈 허브까지 다 차면 도로 멈춘다.
    let each: Vec<i64> = (0..5).map(|_| lost(&mut game, 50)).collect();
    assert!(each.is_sorted_by(|a, b| a > b), "{each:?}");
    assert!(each[0] > 500 && each[4] < 50, "{each:?}");
}

/// 허브가 없는 공장의 칸 이백사십이 저마다 쌓인 것을 내보내려는 땅. 허브에는 자리가 있다.
fn many_factories() -> Match {
    const WIDTH: usize = 41;
    const ROWS: usize = 12;
    let mut world = grid(WIDTH, ROWS, 1, 0);
    world.factions.push(faction("f2".into(), "B".into()));
    world.initial_stock = 0;
    for (index, province) in world.provinces.iter_mut().enumerate() {
        (province.hub, province.factory) = match index % WIDTH {
            40 => (0, 1),
            x if x % 2 == 1 => (5, 0),
            _ => (0, 1),
        };
        if index % WIDTH == WIDTH - 1 {
            world.initial_control[index] = Some(side(1));
        }
    }
    let mut game = Match::new(world);
    game.run(6);
    for (index, province) in game.state.provinces.iter_mut().enumerate() {
        if province.hub == 0 && index % WIDTH != WIDTH - 1 {
            province.stock = 400 * PRODUCT;
        }
    }
    game.look();
    game
}

/// 걸 것이 한 번에 걸 수 있는 수보다 많으면 여섯 틱을 기다리지 않고 잇는다. 한 틱에 내는 수는 그대로다.
#[test]
fn what_did_not_fit_in_one_go_follows_soon() {
    let mut game = many_factories();
    // 다음에 따지는 틱부터 다섯 틱.
    while orders_in(&mut game, 1) == 0 {}
    let each: Vec<usize> = (0..5).map(|_| orders_in(&mut game, 1)).collect();
    assert!(each.iter().all(|&n| n <= 128), "{each:?}");
    assert!(each.iter().sum::<usize>() >= 80, "{each:?}");
}

/// 허브의 남은 자리 하나를 여러 칸이 함께 노리지 않는다. 먼저 온 것이 채우면 나머지는 거둬야 하고, 그것을 되풀이한다.
#[test]
fn no_more_is_sent_to_a_hub_than_it_has_room_for() {
    let mut world = grid(3, 4, 1, 0);
    world.factions.push(faction("f2".into(), "B".into()));
    world.initial_stock = 0;
    for (index, province) in world.provinces.iter_mut().enumerate() {
        for edge in &mut province.edges {
            edge.rail = None;
        }
        (province.hub, province.factory) = match index {
            4 => (1, 0),
            1 | 3 | 5 | 7 => (0, 1),
            _ => (0, 0),
        };
    }
    world.initial_control[11] = Some(side(1));
    world.provinces[11].factory = 1; // 적이 지지 않게
    let mut game = Match::new(world);
    let storage = game.world().rules.economy.storage(1);
    game.state.provinces[4].stock = storage - 300 * PRODUCT;
    for at in [1, 3, 5, 7] {
        game.set_stock(at, 400);
    }
    game.look();
    game.run(1);
    let list = game.state.sends[0].list.iter().filter(|s| s.to() == p(4));
    let coming: i64 = list.map(|s| s.left + s.moved).sum();
    assert!(coming > 0 && coming <= 300 * PRODUCT, "{coming}");
}

/// 가득 차 멈춘 공장의 칸이 길 때문인지 허브가 모두 차서인지를 가린다. 화면이 무엇을 하면 되는지를 이것으로 고른다.
#[test]
fn a_full_factory_tells_a_full_way_from_full_hubs() {
    // 칸 0에서 나가는 길은 철도가 없어 틱당 20을 나르는데 30을 만든다.
    let mut world = field(9);
    for edge in world.provinces.iter_mut().flat_map(|p| &mut p.edges) {
        edge.rail = None;
    }
    world.provinces[9].factory = 10;
    let held_up = |hubs_full: bool| {
        let mut game = Match::new(world.clone());
        game.look();
        let mut seen = (0, 0);
        for tick in 0..200 {
            if hubs_full && tick >= 100 {
                for at in [1, 6] {
                    let hub = game.state.provinces[at].hub;
                    let full = game.world().rules.economy.storage(hub) / PRODUCT;
                    game.set_stock(at, full);
                }
            }
            game.run(1);
            let full = [0, 9].iter().filter(|&&at| game.stock(at) >= 500).count();
            if tick >= 100 && full > 0 {
                let pent = game.staffs[0].pent();
                assert_eq!(game.staffs[0].saving(), [], "여기서 쓸 것이 아니다");
                assert!(pent.iter().all(|p| [0, 9].contains(&p.index())));
                seen = (seen.0 + full, seen.1 + pent.len());
            }
        }
        seen
    };
    let (full, pent) = held_up(false);
    assert!(full > 50 && 10 * pent >= 9 * full, "{pent} of {full}");
    let (full, pent) = held_up(true);
    assert!(full > 50 && pent == 0, "{pent} of {full}");
}

/// 공장을 넓히는 칸에는 쓸 것이 계속 들어와 칸이 가득 차고, 그동안 공장이 멈춘다. 쓸 몫이므로 내보내지 않는다. 가까운
/// 허브에 자리가 있으니 허브가 찼다고도, 길이 좁다고도 하지 않고 쌓아 둔다고 한다.
#[test]
fn a_full_factory_that_keeps_its_stock_for_a_work_says_so() {
    let mut world = field(9);
    world.provinces[0].factory = 1;
    add_rail(&mut world, 0, 1, 5); // 쓰는 것보다 빨리 들어온다
    let mut game = Match::new(world);
    game.set_stock(0, 500);
    game.set_stock(1, 3000);
    game.look();
    game.step(vec![Basic::Build {
        facility: Build::Factory,
        provinces: vec![p(0)],
        level: 3,
        by: None,
    }]);
    let (mut full, mut told) = (0, 0);
    for _ in 0..36 {
        game.run(1);
        let staff = &game.staffs[0];
        if game.stock(0) >= 500 {
            full += 1;
            told += usize::from(staff.saving() == [p(0)]);
            assert_eq!((staff.queued(), staff.pent()), (&[][..], &[][..]));
        }
        assert!(game.stock(1) < 3500, "허브에는 자리가 있다");
    }
    assert!(full >= 12 && told + 6 >= full, "{told} of {full}");
}

/// 허브에 선 공장이 넘치는 것을 넘기다가 길이 막혀 서 있을 때도 길 때문이라고 말한다.
#[test]
fn a_factory_at_a_full_hub_whose_send_stands_still_tells_of_the_way() {
    let mut world = field(9);
    world.initial_divisions.clear();
    world.provinces[0].factory = 0;
    world.provinces[1].factory = 5;
    for at in 0..6 {
        add_rail(&mut world, at, at + 1, 5); // 하루 치에는 아직 자리가 많다
    }
    add_division(&mut world, 0, 7, None);
    let mut game = Match::new(world);
    let full = game.world().rules.economy.storage(2) / PRODUCT;
    game.set_stock(1, full);
    // 길 앞쪽의 칸에서 손으로 건 것이 길을 다 쓰고, 허브에서 넘기는 것은 그 뒤에 선다.
    let way = |from: usize, amount| Basic::Send {
        path: (from..=6).map(p).collect(),
        amount: amount * PRODUCT,
    };
    game.set_stock(2, 500);
    game.step(vec![way(2, 5000), way(1, 400)]);
    let mut told = 0;
    for _ in 0..12 {
        game.set_stock(2, 500);
        game.set_stock(1, full);
        game.run(1);
        told += usize::from(game.staffs[0].pent() == [p(1)]);
    }
    assert!(told >= 6, "{told}");
}

/// 허브에 선 공장이 넘치는 것을 넘길 차례를 기다릴 때도 그렇다고 말한다.
#[test]
fn a_factory_at_a_full_hub_that_waits_for_a_send_says_so() {
    let mut world = field(9);
    world.provinces[0].factory = 0;
    world.provinces[1].factory = 5;
    world.provinces[4].hub = 5;
    world.rules.economy.max_sends = 0;
    let mut game = Match::new(world);
    let full = game.world().rules.economy.storage(2) / PRODUCT;
    game.set_stock(1, full);
    game.look();
    game.run(8);
    assert_eq!(game.staffs[0].queued(), [p(1)]);
    assert_eq!(game.staffs[0].pent(), []);
}

/// 허브에 선 공장이, 여기에 먼저 모으기로 한 것으로 가득 차 멈췄으면 쌓아 두고 있다고 말한다. 자리가 있는 허브가 있어도
/// 넘기지 않는다. 아직 가득 차지 않았으면 말하지 않는다.
#[test]
fn a_factory_at_a_full_hub_that_is_being_filled_says_so() {
    let mut world = field(9);
    world.provinces[0].factory = 0;
    world.provinces[1].factory = 1; // 크면 앞으로 만들 것을 넘긴다
    world.provinces[4].hub = 5;
    let mut game = Match::new(world);
    let full = game.world().rules.economy.storage(2) / PRODUCT;
    let rally = Order::Rally {
        province: p(1),
        on: true,
    };
    game.look();
    game.staffs[0].order(&rally).unwrap();
    for (stock, told) in [(full * 19 / 20, &[][..]), (full, &[p(1)][..])] {
        for _ in 0..12 {
            for (at, stock) in [(1, stock), (6, 3000), (7, 500)] {
                game.set_stock(at, stock); // 전선은 차 있다
            }
            game.run(1);
        }
        assert_eq!(game.staffs[0].saving(), told, "{stock} of {full}");
        assert_eq!(game.staffs[0].pent(), []);
    }
}

/// 방이 밀려 낸 것이 닿지 않는 동안에도 한없이 내지 않는다: 아직 보지 못한 것까지 더해 정한 만큼까지다. 밀린 것이 한 틱에
/// 닿아도 플레이어가 낸 명령의 자리가 남는다.
#[test]
fn what_has_not_been_seen_yet_counts_against_what_is_given() {
    let mut game = many_factories();
    let mut given = 0;
    for _ in 0..10 {
        given += game.staffs[0]
            .commands()
            .iter()
            .filter(|o| o.ships())
            .count();
        game.state.tick += 1; // 낸 것은 방에 닿지 않는다
        game.look();
    }
    assert_eq!(given, 176);
}

/// 건 보내기가 닿지 않은 채 다시 접속하면, 오고 있다고 하루를 기다리지 않고 다음에 따질 때 다시 건다. 서버가 접수한 것은
/// 다음 뷰에 보이므로 두 번 걸지 않는다.
#[test]
fn sends_that_never_arrived_are_given_again_soon_after_joining_again() {
    // 허브의 재고를 가리킨 칸으로 보낸다. `lost`면 그것이 닿지 않고, `again`이면 그 뒤에 다시 접속한다.
    let play = |lost: bool, again: bool| {
        let mut world = field(9);
        world.provinces[0].factory = 0;
        let mut game = Match::new(world);
        game.set_stock(1, 3000);
        game.look();
        game.run(1);
        let order = Order::Rally {
            province: p(4),
            on: true,
        };
        game.staffs[0].order(&order).unwrap();
        game.until("it is about to send there", 10, |g| bound_for(g, 4) > 0);
        let given = game.staffs[0].commands();
        if again {
            let view = View::build(game.world(), &game.state, side(0));
            game.come_back(&view, if lost { &[] } else { &given });
            assert_eq!(bound_for(&game, 4), 0, "같은 틱에는 다시 따지지 않는다");
        }
        game.step(if lost { Vec::new() } else { given });
        game.run(6);
        let to = game.state.sends[0].list.iter().filter(|s| s.to() == p(4));
        to.map(|s| s.left).sum::<i64>() + game.state.provinces[4].stock
    };
    let there = play(false, false);
    assert!(there > 400 * PRODUCT, "{there}");
    assert_eq!(play(false, true), there);
    assert_eq!(play(true, true), there);
    assert!(play(true, false) < there / 2, "끊긴 줄 모르면 오는 줄 안다");
}

/// 건 보내기가 한 틱 늦게 닿아 서버에서 다음 틱을 기다리는 동안 다시 접속하면, 돌아온 뷰에도 `Welcome`에도 그것이 없다. 그 뷰로
/// 바로 따지면 같은 것을 또 건다. 다음 뷰까지 기다리면 끊기지 않은 판과 같다.
#[test]
fn sends_that_wait_at_the_server_are_not_given_twice_after_joining_again() {
    let play = |again: bool| {
        let mut world = field(9);
        world.provinces[0].factory = 0;
        let mut game = Match::new(world);
        game.set_stock(1, 3000);
        game.look();
        game.run(1);
        let rally = |at| Order::Rally {
            province: p(at),
            on: true,
        };
        game.staffs[0].order(&rally(4)).unwrap();
        game.until("it is about to send there", 10, |g| bound_for(g, 4) > 0);
        let late = game.staffs[0].commands();
        game.staffs[0].order(&rally(3)).unwrap(); // 다음 뷰에서 바로 따진다
        game.engine.step(&mut game.state, &[]); // 이 틱이 지나서야 닿는다
        let view = View::build(game.world(), &game.state, side(0));
        if again {
            game.come_back(&view, &late);
        } else {
            game.staffs[0].observe(&view);
        }
        assert_eq!(bound_for(&game, 4), 0, "{again}");
        game.step(late);
        game.run(6);
        let to = |at| {
            let sends = game.state.sends[0].list.iter().filter(|s| s.to() == p(at));
            sends.map(|s| s.left).sum::<i64>() + game.state.provinces[at].stock
        };
        (to(4), to(3))
    };
    let (there, next) = play(false);
    assert!(there > 400 * PRODUCT && next > 0, "{there} {next}");
    assert_eq!(play(true).0, there);
    assert!(play(true).1 > 0, "그다음 뷰부터는 하던 대로 따진다");
}

/// 받을 허브가 다른 데서 온 것으로 가득 차면 걸어 둔 것을 곧 거둔다. 하루를 기다리게 두면 움직이지 않으면서 걸 수 있는
/// 수를 차지한다.
#[test]
fn a_send_to_a_hub_that_filled_up_is_called_back_soon() {
    // 허브에서 전선 뒤의 허브로 가는 것과, 공장의 칸에서 허브로 거두는 것.
    for (from, to, factory) in [(1, 6, 0), (0, 1, 10)] {
        let mut world = field(9);
        world.provinces[0].factory = factory;
        let hub = world.provinces[to].hub;
        let mut game = Match::new(world);
        match from {
            1 => game.set_stock(1, 4000),
            _ => [(6, 3000), (7, 500)]
                .map(|(at, n)| game.set_stock(at, n))
                .into_iter()
                .collect(), // 전선은 차 있다
        }
        game.look();
        game.until("it is under way", 30, |g| {
            let there = |s: &(usize, usize, i64)| (s.0, s.1) == (from, to) && s.2 > 0;
            g.sends().iter().any(there)
        });
        let full = game.world().rules.economy.storage(hub) / PRODUCT;
        for _ in 0..10 {
            game.set_stock(to, full);
            game.run(1);
        }
        let there = game.sends().iter().any(|s| (s.0, s.1) == (from, to));
        assert!(!there, "{:?}", game.sends());
    }
}
