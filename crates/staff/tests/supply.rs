//! 자동 보급(docs/economy.md §8). 이슈 #43의 2단계의 장면 1~8을 하나씩 본다.
//!
//! 나라마다 참모 하나가 진짜 엔진에 명령을 낸다. 서버는 보낼 곳을 정하지 않으므로, 여기서 움직이는 것은
//! 모두 참모가 보낸 것이다.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

use sim::testkit::{add_army, add_division, add_rail, faction, grid};
use sim::{
    ArmyId, Build, Command, DivisionId, Engine, Entry, FactionId, Order as Basic, PRODUCT,
    ProvinceId, State, World,
};
use staff::{Lack, Line, Map, Order, ProductionList, Staff};
use view::View;

fn side(index: usize) -> FactionId {
    FactionId::from_index(index)
}

fn p(index: usize) -> ProvinceId {
    ProvinceId::from_index(index)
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
        let staffs = factions.map(|f| Staff::new(map.clone(), side(f))).collect();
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
    world.rules.economy.unsupplied_recovery = 250;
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
    game.step(Vec::new());
    assert_eq!(
        (game.stock(0), game.stock(1)),
        (0, 60),
        "그대로 허브로 간다"
    );
    game.until("the division is whole", 200, |g| g.d(1).strength == 10_000);
    let legs: Vec<_> = game.sends().iter().map(|s| (s.0, s.1)).collect();
    assert!(legs.contains(&(0, 1)), "{legs:?}");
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
    assert!(
        game.stock(1) < rear + 7 * 30,
        "떠나지 않은 것은 남아 있었다"
    );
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

/// 장면 3. 포위된 사단은 그 칸에 쌓인 것을 다 쓰면 병력을 채우지 못하고, 조직력도 느리게만 돌아온다.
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
    let org = game.d(1).org;
    game.run(40);
    assert_eq!(game.d(1).strength, 9_300);
    assert_eq!(game.d(1).org, org + 100, "온전하면 400이다");
    assert_eq!(game.lack(1), Some(Lack::Cut));
}

/// 장면 4. 공장의 칸에서 나가는 길이 끊기면 그 칸이 가득 차 생산이 멈추고, 점수가 내려간다.
#[test]
fn scene_4_a_factory_cut_off_stops_and_loses_the_score() {
    let mut game = Match::new(field(9));
    let score = |g: &Match| g.state.output(g.world())[0] / PRODUCT;
    game.look();
    game.run(40);
    assert_eq!(score(&game), 30);
    for at in [1, 9] {
        game.take(at, 1);
    }
    game.look();
    game.until("the province is full", 40, |g| g.stock(0) == 500);
    game.step(Vec::new());
    assert_eq!((score(&game), game.state.factions[0].made), (0, 0));
    for at in [1, 9] {
        game.take(at, 0);
    }
    game.run(8);
    assert_eq!(score(&game), 30, "길이 열리면 다시 돈다");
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

/// 장면 6. 싸움이 난 칸에는 들어가지 못한다. 미리 쌓아 둔 쪽이 더 오래 버틴다.
#[test]
fn scene_6_a_battle_shuts_the_province_and_a_store_holds_it_longer() {
    let hold = |store: i64| {
        let mut world = field(9);
        // 조직력이 먼저 무너지면 쌓아 둔 것과 상관없이 물러난다. 병력으로 갈리는 싸움을 본다.
        world.rules.org_damage = 100;
        world.rules.strength_damage = 1500;
        for _ in 0..2 {
            add_division(&mut world, 1, 8, None);
        }
        let mut game = Match::new(world);
        game.set_stock(6, 3000);
        game.set_stock(7, store);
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
            assert!(game.sends().iter().all(|s| s.1 != 7 || s.2 == 0));
            game.step(Vec::new());
            ticks += 1;
            assert!(ticks < 300, "{:?}", game.state.divisions);
        }
        ticks
    };
    let (stored, empty) = (hold(500), hold(0));
    assert!(stored >= empty + 3, "{stored} {empty}");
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

/// 장면 8. 빼앗은 칸의 재고를 새 주인이 쓴다: 그 칸에 선 사단이 채우고, 남는 것은 허브로 거둔다.
#[test]
fn scene_8_captured_stock_serves_its_new_owner() {
    let mut world = field(9);
    world.provinces[0].factory = 0;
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
    game.run(2);
    assert_eq!(game.d(1).strength, 10_000);
    assert!(game.stock(8) <= 250);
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

/// 채우지 못하는 까닭이 그 칸의 말로 나온다.
#[test]
fn the_staff_says_why_a_division_goes_without() {
    // 적의 칸에서 싸운다.
    let mut world = field(9);
    add_division(&mut world, 1, 8, None);
    let mut game = Match::new(world);
    game.set_stock(6, 3000);
    game.hurt(1, 500);
    game.state.divisions[0].entry = Some(Entry {
        from: p(7),
        tick: 0,
    });
    game.state.divisions[0].location = p(8);
    game.look();
    assert_eq!(game.lack(1), Some(Lack::Fighting));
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
