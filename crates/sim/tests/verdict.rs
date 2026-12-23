//! 승패(docs/rules.md §10). 이슈 #37 §27.8의 검사 가운데 승패 판정을 작은 지도에서 하나씩 본다.
#![allow(clippy::unwrap_used)]

use sim::testkit::{add_army, add_division, add_rail, edge, empty_world, faction, province};
use sim::{
    Build, Command, Defeat, DefeatCause, DivisionId, Engine, Entry, FactionId, Membership, Order,
    Outcome, PRODUCT, Planned, ProvinceId, RejectReason, State, StepResult, UnitTypeId, World,
};

fn side(index: usize) -> FactionId {
    FactionId::from_index(index)
}

fn p(index: usize) -> ProvinceId {
    ProvinceId::from_index(index)
}

/// 한 줄로 이은 칸. 칸마다의 처음 주인을 글자로 적는다. 진영은 셋까지이고 적힌 만큼만 있다.
/// 생산 시설의 레벨 하나는 틱당 2를 만든다.
fn line(owners: &str) -> World {
    let mut world = empty_world("verdict");
    world.rules.economy.factory_output = (1..=10).map(|level| level * 2 * PRODUCT).collect();
    let factions = owners.bytes().map(|o| usize::from(o - b'0')).max().unwrap() + 1;
    world.factions = (0..factions)
        .map(|f| faction(format!("f{f}"), format!("F{f}")))
        .collect();
    for (i, owner) in owners.bytes().enumerate() {
        let mut cell = province(format!("c{i:02}"));
        if i > 0 {
            cell.edges.push(edge(i - 1));
        }
        if i + 1 < owners.len() {
            cell.edges.push(edge(i + 1));
        }
        world.provinces.push(cell);
        world
            .initial_control
            .push(Some(side(usize::from(owner - b'0'))));
    }
    world
}

/// 칸에 허브와 생산 시설을 놓는다.
fn site(world: &mut World, at: usize, hub: u8, factory: u8) {
    (world.provinces[at].hub, world.provinces[at].factory) = (hub, factory);
}

struct Game {
    engine: Engine,
    state: State,
}

impl Game {
    fn new(world: World) -> Self {
        let mut engine = Engine::new(world);
        let state = engine.initial_state(1);
        Self { engine, state }
    }

    fn step(&mut self) -> StepResult {
        self.give(&[])
    }

    fn give(&mut self, commands: &[Command]) -> StepResult {
        let result = self.engine.step(&mut self.state, commands);
        self.state.check(self.engine.world()).unwrap();
        result
    }

    fn outcome(&self) -> Option<Outcome> {
        self.state.outcome(self.engine.world())
    }

    /// 끝난 판의 이긴 진영(칸 번호).
    fn winner(&self) -> Option<usize> {
        let outcome = self.outcome().expect("끝난 판이다");
        outcome.winner.map(FactionId::index)
    }

    /// 끝난 판의, 진영마다의 생산량(생산품 1 단위).
    fn scores(&self) -> Vec<i64> {
        let outcome = self.outcome().expect("끝난 판이다");
        outcome.output.iter().map(|g| g / PRODUCT).collect()
    }

    /// 칸마다의 주인(칸 번호). 모두 주인이 있을 때만 쓴다.
    fn owners(&self) -> Vec<usize> {
        let owners = self.state.provinces.iter().map(|p| p.controller.unwrap());
        owners.map(FactionId::index).collect()
    }

    /// 사단 `id`를 이웃한 적의 칸 `at`에 이미 들어가 있는 것으로 놓는다.
    fn break_in(&mut self, id: u32, at: usize) {
        let index = self.state.division_index(DivisionId(id)).unwrap();
        let d = &mut self.state.divisions[index];
        d.entry = Some(Entry {
            from: d.location,
            tick: self.state.tick,
        });
        d.location = p(at);
    }
}

fn surrender(faction: usize) -> Command {
    Command {
        faction: side(faction),
        order: Order::Surrender,
    }
}

/// 사단을 이웃한 칸으로 보낸다.
fn go(faction: usize, division: u32, to: usize) -> Command {
    Command {
        faction: side(faction),
        order: Order::March {
            division: DivisionId(division),
            path: vec![p(to)],
            afresh: false,
        },
    }
}

/// 시간이 다 된 틱에 끝나고, 가진 시설의 생산량이 큰 쪽이 이긴다. 그 전에는 끝나지 않고, 끝난 뒤에는
/// 아무것도 바뀌지 않는다.
#[test]
fn the_larger_output_wins_when_time_runs_out() {
    let mut world = line("0011");
    site(&mut world, 0, 1, 2);
    site(&mut world, 3, 1, 3);
    world.time_limit = Some(5);
    let mut game = Game::new(world);
    for _ in 0..4 {
        game.step();
        assert_eq!(game.outcome(), None);
    }
    game.step();
    assert_eq!(game.state.tick, 5);
    assert_eq!(game.winner(), Some(1));
    assert_eq!(game.scores(), [4, 6]);

    let ended = game.state.clone();
    let result = game.give(&[surrender(1)]);
    assert_eq!(result, StepResult::default());
    assert_eq!(game.state, ended, "끝난 판은 나아가지 않는다");
}

#[test]
fn equal_outputs_are_a_draw() {
    let mut world = line("0011");
    site(&mut world, 0, 1, 2);
    site(&mut world, 3, 1, 2);
    world.time_limit = Some(1);
    let mut game = Game::new(world);
    game.step();
    assert_eq!(game.winner(), None);
    assert_eq!(game.scores(), [4, 4]);
}

/// 제한 시간이 없으면 시간으로는 끝나지 않는다.
#[test]
fn without_a_limit_time_does_not_end_the_match() {
    let mut game = Game::new(line("01"));
    for _ in 0..3000 {
        game.step();
    }
    assert_eq!(game.state.tick, 3000);
    assert_eq!(game.outcome(), None);
}

/// 견주는 것은 가진 시설의 생산량이다. 쌓아 둔 양과 쓴 양과 사단의 수와 땅의 넓이는 보지 않고, 칸이 가득
/// 차 멈춘 시설도 도는 시설과 똑같이 센다.
#[test]
fn only_factories_count_and_all_of_them() {
    // 진영 0: 가득 찬 칸의 레벨 1과, 도는 레벨 2. 땅, 재고, 사단이 모두 더 많다. 진영 1: 레벨 4.
    let mut world = line("0000000011");
    site(&mut world, 0, 5, 0);
    site(&mut world, 4, 0, 1);
    site(&mut world, 5, 0, 2);
    site(&mut world, 9, 1, 4);
    world.time_limit = Some(1);
    for _ in 0..4 {
        add_division(&mut world, 0, 0, None);
    }
    let mut game = Game::new(world);
    game.state.provinces[0].stock = 9_000 * PRODUCT;
    game.state.provinces[4].stock = 500 * PRODUCT;
    game.state.divisions[0].strength -= 100; // 채우느라 쓰는 양도 세지 않는다
    game.step();
    assert!(game.state.factions[0].repaired > 0);
    assert_eq!(game.scores(), [6, 8]);
    assert_eq!(game.winner(), Some(1));
}

/// 끝나는 틱에 가득 찬 공장의 칸에서 생산품을 내보내도 점수가 그대로다(이슈 #92).
#[test]
fn emptying_a_full_factory_at_the_end_changes_nothing() {
    let play = |sends: bool| {
        let mut world = line("0011");
        site(&mut world, 0, 0, 3);
        site(&mut world, 3, 0, 2);
        world.time_limit = Some(1);
        let mut game = Game::new(world);
        game.state.provinces[0].stock = 500 * PRODUCT;
        let order = Order::Send {
            path: vec![p(0), p(1)],
            amount: 1,
        };
        let faction = side(0);
        let given = sends.then_some(Command { faction, order });
        assert!(game.give(given.as_slice()).rejections.is_empty());
        let full = game.state.provinces[0].stock == 500 * PRODUCT;
        assert_eq!(full, !sends, "보냈으면 가득 차 있지 않다");
        game.scores()
    };
    assert_eq!(play(false), [6, 4]);
    assert_eq!(play(true), [6, 4]);
}

/// 떨어진 땅의 시설도 센다.
#[test]
fn an_isolated_region_counts() {
    let mut world = line("00100111");
    site(&mut world, 0, 1, 1);
    site(&mut world, 4, 1, 2); // 적의 칸 둘 사이의 외딴 땅
    site(&mut world, 7, 1, 2);
    world.time_limit = Some(1);
    let mut game = Game::new(world);
    game.step();
    assert_eq!(game.scores(), [6, 4]);
    assert_eq!(game.winner(), Some(0));
}

/// 끝나는 틱에 상대의 공장 칸에 들어가 싸우고 있어도 상대의 점수가 그대로다. 빼앗아야 내려간다(이슈 #92).
#[test]
fn a_battle_at_the_end_takes_no_factory_away() {
    let mut world = line("0011");
    site(&mut world, 0, 1, 2);
    site(&mut world, 2, 1, 3); // 국경의 허브
    add_division(&mut world, 0, 1, None);
    add_division(&mut world, 1, 2, None);
    world.time_limit = Some(11);
    let mut game = Game::new(world);
    // 보병은 40km를 열 틱에 걷는다. 열한째 틱에는 그 칸에서 싸우고 있다.
    game.give(&[go(0, 1, 2)]);
    while game.outcome().is_none() {
        game.step();
    }
    assert!(game.state.provinces[2].in_battle);
    assert_eq!(game.state.factions[1].made, 0, "그 시설은 멈춰 있다");
    assert_eq!(game.scores(), [4, 6]);
    assert_eq!(game.winner(), Some(1));
}

/// 마지막 틱에 차지한 땅의 시설은 새 주인의 것이다.
#[test]
fn the_last_tick_counts_its_captures() {
    let mut world = line("0011");
    site(&mut world, 0, 1, 1);
    site(&mut world, 2, 1, 3);
    site(&mut world, 3, 1, 1);
    add_division(&mut world, 0, 1, None);
    add_division(&mut world, 1, 2, None);
    world.time_limit = Some(1);
    let mut game = Game::new(world);
    game.break_in(1, 2);
    game.state.divisions[1].org = 1;
    game.step();
    assert_eq!(game.state.controller(p(2)), Some(side(0)));
    assert_eq!(game.scores(), [8, 2]);
}

/// 마지막 틱에 완공된 레벨로 센다. 다시 세는 것이 재고를 늘리지는 않는다.
#[test]
fn the_last_tick_counts_what_was_finished() {
    let mut world = line("01");
    site(&mut world, 0, 5, 1);
    site(&mut world, 1, 1, 1);
    world.initial_stock = 900;
    // 레벨 하나에 1,200이고 틱당 20이라 예순 틱이 걸린다.
    world.time_limit = Some(60);
    let mut game = Game::new(world);
    let order = Order::Build {
        facility: Build::Factory,
        provinces: vec![p(0)],
        level: 2,
        by: None,
    };
    game.give(&[Command {
        faction: side(0),
        order,
    }]);
    while game.outcome().is_none() {
        assert_eq!(game.state.provinces[0].factory, 1);
        game.step();
    }
    assert_eq!(game.state.provinces[0].factory, 2);
    assert_eq!(game.state.factions[0].made, 2 * PRODUCT);
    let before = game.state.clone();
    assert_eq!(game.scores(), [4, 2]);
    assert_eq!(game.state, before);
}

/// 사단만 없거나 생산 시설만 없는 것으로는 지지 않는다. 생산량이 0이어도 그렇다.
#[test]
fn half_a_ruin_is_not_defeat() {
    // 진영 0은 생산 시설만, 진영 1은 사단만 남는다. 두 쪽 모두 이 틱에 땅과 사단을 잃어 판정을 받는다.
    let mut world = line("00111");
    site(&mut world, 0, 1, 1);
    site(&mut world, 2, 1, 3);
    add_division(&mut world, 0, 1, None);
    add_division(&mut world, 1, 4, None);
    let mut game = Game::new(world);
    game.break_in(1, 2);
    let taken = game.step();
    assert_eq!(
        game.state.controller(p(2)),
        Some(side(0)),
        "시설을 빼앗았다"
    );
    assert!(taken.deaths.is_empty());
    game.state.divisions[0].strength = 1;
    game.break_in(2, 2);
    while game.state.divisions.len() == 2 {
        game.step();
    }
    assert_eq!(game.state.controller(p(2)), Some(side(1)), "되찾았다");
    game.state.provinces[2].factory = 0;
    game.step();
    assert!(game.state.divisions.iter().all(|d| d.faction == side(1)));
    assert_eq!(game.outcome(), None);
    assert!(game.state.factions.iter().all(|f| f.defeat.is_none()));
}

/// 사단과 생산 시설이 함께 없어진 틱에 진다. 땅과 허브와 재고가 남아 있어도 그렇다. 어느 쪽을 나중에
/// 잃든 같다. 남은 땅은 시설을 쥔 쪽에 넘어간다.
#[test]
fn losing_every_division_and_factory_is_defeat() {
    let destroyed = |left| {
        Some(Defeat {
            cause: DefeatCause::Destroyed,
            heir: Some(side(1)),
            left,
        })
    };
    // 마지막 생산 시설을 빼앗긴다. 사단은 처음부터 없다.
    let mut world = line("0001");
    site(&mut world, 0, 5, 0);
    site(&mut world, 2, 1, 2);
    world.initial_stock = 500;
    add_division(&mut world, 1, 3, None);
    let mut game = Game::new(world);
    let stock = game.state.provinces[0].stock;
    assert!(stock > 0);
    game.step();
    assert_eq!(game.state.factions[0].defeat, None);
    game.break_in(1, 2);
    game.step();
    assert_eq!(game.state.factions[0].defeat, destroyed(2));
    assert_eq!(game.winner(), Some(1));
    assert_eq!(game.owners(), [1; 4]);
    assert_eq!(
        (game.state.provinces[0].hub, game.state.provinces[0].stock),
        (5, stock),
        "허브와 재고는 땅과 함께 넘어간다"
    );

    // 마지막 사단이 싸우다 소멸한다. 생산 시설은 먼저 빼앗겼다.
    let mut world = line("0001");
    site(&mut world, 2, 1, 2);
    add_division(&mut world, 1, 3, None);
    add_division(&mut world, 0, 1, None);
    let mut game = Game::new(world);
    game.break_in(1, 2);
    game.step();
    assert_eq!(game.state.controller(p(2)), Some(side(1)));
    assert_eq!(game.state.factions[0].defeat, None, "사단이 남아 있다");
    game.break_in(2, 2);
    game.state.divisions[1].strength = 1;
    while game.state.divisions.len() == 2 {
        assert_eq!(game.state.factions[0].defeat, None);
        game.step();
    }
    assert_eq!(game.state.factions[0].defeat, destroyed(2));
    assert_eq!(game.state.factions[0].lost, 1);
}

/// 짓는 중인 생산 시설과 창설 중인 사단은 세지 않는다.
#[test]
fn unfinished_works_do_not_hold_off_defeat() {
    let mut world = line("0001");
    site(&mut world, 0, 5, 0);
    site(&mut world, 2, 1, 2);
    world.initial_stock = 1000;
    add_division(&mut world, 1, 3, None);
    let mut game = Game::new(world);
    let build = Command {
        faction: side(0),
        order: Order::Build {
            facility: Build::Factory,
            provinces: vec![p(0)],
            level: 1,
            by: None,
        },
    };
    assert_eq!(game.give(&[build, raise(0, 0)]).rejections, []);
    game.step();
    assert_eq!(game.state.factions[0].works.len(), 2);
    let work = game.state.provinces[0].factory_work;
    assert!(work > 0);
    game.break_in(1, 2);
    game.step();
    let book = &game.state.factions[0];
    assert_eq!(book.defeat.unwrap().cause, DefeatCause::Destroyed);
    assert!(book.works.is_empty(), "벌여 둔 일은 사라진다");
    assert!(
        game.state.provinces[0].factory_work >= work,
        "칸에 쌓인 진행량은 빼앗긴 칸에서처럼 남는다"
    );
}

/// 지는 세계: 진영 0이 레벨 10의 시설을 5, 3, 2로 나눠 가졌고, 사단은 넉넉하다.
fn ten_levels(surrender_below: Option<i64>) -> World {
    let mut world = line("000000012");
    for (at, factory) in [(1, 5), (2, 3), (3, 2), (7, 1), (8, 1)] {
        site(&mut world, at, 1, factory);
    }
    world.surrender_below = surrender_below;
    for _ in 0..3 {
        add_division(&mut world, 0, 5, None);
    }
    world
}

/// 칸의 주인을 바꾼다. 다음 틱에 사단 하나를 잃게 해서 판정을 받는다.
fn take(game: &mut Game, cells: &[(usize, usize)]) {
    for &(at, faction) in cells {
        game.state.provinces[at].controller = Some(side(faction));
    }
    game.state.divisions[0].strength = 0;
    game.step();
}

/// 가진 생산 시설의 레벨의 합이 시작할 때의 20% **아래**로 내려가면 항복한다. 20%와 같을 때까지는
/// 아니다. 기준이 없는 시나리오에서는 하나도 없어도 항복하지 않는다.
#[test]
fn a_nation_that_lost_its_factories_surrenders_where_the_scenario_says_so() {
    let mut game = Game::new(ten_levels(Some(200)));
    take(&mut game, &[(1, 1), (2, 1)]);
    assert_eq!(game.state.factions[0].defeat, None, "열에 둘이 남았다");
    take(&mut game, &[(3, 2)]);
    assert_eq!(
        game.state.factions[0].defeat,
        Some(Defeat {
            cause: DefeatCause::Overrun,
            heir: Some(side(1)),
            left: 4,
        })
    );
    assert!(game.state.divisions.is_empty(), "남은 사단이 사라진다");
    assert_eq!(
        game.state.controller(p(3)),
        Some(side(2)),
        "남의 땅은 그대로다"
    );
    assert_eq!(game.outcome(), None, "둘이 남아 이어 간다");

    let mut game = Game::new(ten_levels(None));
    take(&mut game, &[(1, 1), (2, 1), (3, 2)]);
    assert_eq!(game.state.factions[0].defeat, None);

    // 빼앗은 시설과 올린 레벨도 가진 것이다.
    let mut game = Game::new(ten_levels(Some(200)));
    game.state.provinces[3].factory = 1;
    take(&mut game, &[(1, 1), (2, 1), (7, 0)]);
    assert_eq!(game.state.factions[0].defeat, None);
}

/// 시설을 지키던 사단이 소멸하지 않고 물러나기만 해도, 칸이 넘어간 그 틱에 항복한다.
#[test]
fn a_retreat_from_the_last_factories_is_enough() {
    let mut world = line("0011");
    site(&mut world, 2, 1, 9);
    site(&mut world, 3, 1, 1);
    world.surrender_below = Some(200);
    add_division(&mut world, 0, 1, None);
    add_division(&mut world, 1, 2, None);
    let mut game = Game::new(world);
    game.break_in(1, 2);
    game.state.divisions[1].org = 1;
    game.step();
    assert_eq!(game.state.controller(p(2)), Some(side(0)));
    assert_eq!(game.state.factions[1].lost, 0, "싸우다 소멸하지 않았다");
    let defeat = game.state.factions[1].defeat.expect("그 틱에 항복한다");
    assert_eq!(defeat.cause, DefeatCause::Overrun);
    assert_eq!((defeat.heir, defeat.left), (Some(side(0)), 1));
}

/// 생산 시설이 처음부터 없던 나라에는 항복의 기준이 없다. 사단이 모두 없어져야 진다.
#[test]
fn a_nation_without_factories_at_the_start_does_not_surrender() {
    let mut world = line("0012");
    site(&mut world, 2, 1, 1);
    site(&mut world, 3, 1, 1);
    world.surrender_below = Some(200);
    for _ in 0..2 {
        add_division(&mut world, 0, 0, None);
    }
    let mut game = Game::new(world);
    take(&mut game, &[(1, 1)]);
    assert_eq!(game.state.factions[0].defeat, None);
    take(&mut game, &[]);
    let defeat = game.state.factions[0].defeat.unwrap();
    assert_eq!(defeat.cause, DefeatCause::Destroyed);
    // 처음의 시설이 없으니 처음의 칸을 쥔 나라가 받는다.
    assert_eq!((defeat.heir, defeat.left), (Some(side(1)), 1));
    assert_eq!(game.state.controller(p(0)), Some(side(1)));
}

/// 받는 나라는 진 나라의 처음 시설을, 처음의 레벨로 쳐서 가장 많이 쥔 나라다. 그 뒤에 올린 레벨도,
/// 자기가 처음부터 가진 시설도 보지 않는다. 같으면 진 나라의 처음 칸을 더 많이 쥔 쪽이고, 그것도 같으면
/// 틱마다 돌아가며 고른다.
#[test]
fn the_land_goes_to_who_holds_most_of_the_first_factories() {
    let heir = |cells: &[(usize, usize)], change: fn(&mut State)| {
        let mut game = Game::new(ten_levels(Some(999)));
        change(&mut game.state);
        take(&mut game, cells);
        let defeat = game.state.factions[0].defeat.unwrap();
        for at in (0..7).filter(|at| cells.iter().all(|(taken, _)| taken != at)) {
            assert_eq!(game.state.provinces[at].controller, defeat.heir);
        }
        assert_eq!(defeat.left, u32::try_from(7 - cells.len()).unwrap());
        assert_eq!(game.state.check(game.engine.world()), Ok(()));
        defeat.heir.map(FactionId::index)
    };
    assert_eq!(heir(&[(2, 1), (3, 2)], |_| ()), Some(1));
    assert_eq!(heir(&[(2, 2), (3, 1)], |_| ()), Some(2));
    // 땅이 더 많아도 시설이 적으면 아니다.
    assert_eq!(heir(&[(2, 2), (3, 1), (0, 1), (4, 1)], |_| ()), Some(2));
    // 빼앗은 쪽이 더 지어도 처음의 레벨로 친다.
    let built = |s: &mut State| s.provinces[3].factory = 9;
    assert_eq!(heir(&[(2, 1), (3, 2)], built), Some(1));
    // 자기 시설의 크기는 상관없다.
    let rich = |s: &mut State| s.provinces[8].factory = 10;
    assert_eq!(heir(&[(2, 1), (3, 2)], rich), Some(1));
    // 5 대 3 + 2로 시설이 같으면, 칸을 더 많이 쥔 쪽이다.
    assert_eq!(heir(&[(1, 1), (2, 2), (3, 2)], |_| ()), Some(2));
    assert_eq!(heir(&[(1, 2), (2, 1), (3, 1)], |_| ()), Some(1));
    // 칸까지 같으면 번호가 작은 쪽이 늘 받지 않는다. 같은 틱이면 늘 같다.
    let even = [(1, 1), (0, 1), (2, 2), (3, 2)];
    let at_tick = |s: &mut State| s.tick = 1;
    assert_eq!(heir(&even, |_| ()), Some(2));
    assert_eq!(heir(&even, at_tick), Some(1));
    assert_eq!(heir(&even, at_tick), Some(1));
}

/// 그 순간 들어가 싸우던 칸은 그 사단의 나라가 갖는다. 두 나라가 함께 들어와 있으면 먼저 들어온
/// 쪽이다(rules.md §4). 나머지만 시설을 쥔 나라에 넘어간다. 사단들은 서 있던 자리에 그대로 있고
/// 싸움이 끝난다.
#[test]
fn a_battle_decides_the_cell_it_is_fought_in() {
    let mut world = line("00000012");
    for (at, factory) in [(0, 8), (3, 1), (6, 1), (7, 1)] {
        site(&mut world, at, 1, factory);
    }
    world.surrender_below = Some(200);
    for (faction, at) in [(0, 1), (0, 5), (0, 5), (1, 6), (2, 7), (2, 7)] {
        add_division(&mut world, faction, at, None);
    }
    let mut game = Game::new(world);
    let enter = |game: &mut Game, id: u32, at: usize, tick: u64| {
        game.break_in(id, at);
        let index = game.state.division_index(DivisionId(id)).unwrap();
        let d = &mut game.state.divisions[index];
        d.entry = Some(Entry {
            from: p(at + 1),
            tick,
        });
    };
    game.state.tick = 10;
    enter(&mut game, 5, 1, 1); // 2의 사단 혼자
    enter(&mut game, 6, 5, 3); // 2가 먼저
    enter(&mut game, 4, 5, 5);
    game.step();
    assert!(game.state.provinces[1].in_battle && game.state.provinces[5].in_battle);
    assert_eq!(game.state.factions[0].defeat, None);

    // 다른 나라(1)가 큰 시설을 빼앗아 무너진다. 판정은 땅이나 사단을 잃은 틱에 본다.
    game.state.provinces[0].controller = Some(side(1));
    let give_up = game.state.division_index(DivisionId(1)).unwrap();
    game.state.divisions[give_up].location = p(4);
    let result = game.step();
    assert_eq!(
        game.state.factions[0].defeat,
        Some(Defeat {
            cause: DefeatCause::Overrun,
            heir: Some(side(1)),
            left: 3,
        })
    );
    assert_eq!(game.owners(), [1, 2, 1, 1, 1, 2, 1, 2]);
    let gone: Vec<_> = result.deaths.iter().map(|d| d.division.0).collect();
    assert_eq!(gone, [1, 2, 3]);
    for (id, at) in [(4, 5), (5, 1), (6, 5)] {
        let d = game.state.division(DivisionId(id)).unwrap();
        assert_eq!(d.location, p(at), "그 자리에 서 있다");
        assert_eq!(d.role, None);
    }
    assert!(game.state.provinces.iter().all(|p| !p.in_battle));
    assert_eq!(game.state.check(game.engine.world()), Ok(()));
    // 이어서 도는 판에서 둘은 이제 서로 싸운다.
    game.step();
    assert!(game.state.provinces[5].in_battle);
}

/// 한 틱에 여럿이 지면 모두 그 틱의 같은 상태에서 정한다. 함께 진 나라는 받지 못하고, 서로 빼앗은
/// 땅도 남은 나라에 간다. 번호의 차례를 뒤집어도 같다.
#[test]
fn nations_that_fall_together_leave_nothing_to_each_other() {
    // 진영 a와 b가 서로의 큰 시설을 빼앗은 채 함께 항복한다. c는 a의 것을, d는 b의 것을 조금 쥐었다.
    // `big`가 1이면 함께 진 나라와 남은 나라가 똑같이 쥐었다. 진 나라와의 동률은 동률이 아니다.
    let play = |order: [usize; 4], big: u8| {
        let [a, b, c, d] = order;
        let owners: String = [a, a, a, b, b, b, c, d]
            .iter()
            .map(usize::to_string)
            .collect();
        let mut world = line(&owners);
        for (at, factory) in [(0, big), (1, 1), (3, big), (4, 1), (6, 1), (7, 1)] {
            site(&mut world, at, 1, factory);
        }
        let mut game = Game::new(world);
        for (at, faction) in [(0, b), (1, c), (3, a), (4, d)] {
            game.state.provinces[at].controller = Some(side(faction));
        }
        let result = game.give(&[surrender(a), surrender(b)]);
        assert_eq!(result.rejections, []);
        let fell = |f: usize| game.state.factions[f].defeat.unwrap();
        assert_eq!(fell(a).heir, Some(side(c)));
        assert_eq!(fell(b).heir, Some(side(d)));
        // a가 쥔 것(3번, 2번 칸)은 c에게, b가 쥔 것(0번, 5번 칸)은 d에게 간다.
        assert_eq!(game.owners(), [d, c, c, c, d, d, c, d]);
    };
    for big in [5, 1] {
        play([0, 1, 2, 3], big);
        play([1, 0, 3, 2], big);
        play([3, 2, 1, 0], big);
    }
}

/// 항복하면 그 틱에 끝난다. 생산량이 많아도 진다.
#[test]
fn surrender_ends_the_match_at_once() {
    let mut world = line("0011");
    site(&mut world, 0, 1, 9);
    site(&mut world, 3, 1, 1);
    world.time_limit = Some(1); // 시간이 함께 다 되어도 항복이 먼저다
    let army = add_army(&mut world, 0, "1st Corps");
    add_division(&mut world, 0, 0, Some(army));
    add_division(&mut world, 1, 3, None);
    let mut game = Game::new(world);
    // 항복한 뒤에 접수한 명령은 거부한다.
    let late = [
        go(0, 1, 1),
        Command {
            faction: side(0),
            order: Order::Assign {
                divisions: vec![DivisionId(1)],
                to: Membership::Corps(army.since(0)),
            },
        },
        raise(0, 0),
        surrender(0),
    ];
    let commands: Vec<_> = [surrender(0)].into_iter().chain(late).collect();
    let result = game.give(&commands);
    assert!(
        result
            .rejections
            .iter()
            .all(|r| r.reason == RejectReason::MatchOver)
    );
    assert_eq!(result.rejections.len(), 4);
    assert_eq!(
        game.state.factions[0].defeat,
        Some(Defeat {
            cause: DefeatCause::Surrendered,
            heir: None, // 아무도 빼앗지 않았다
            left: 2,
        })
    );
    assert_eq!(game.winner(), Some(1));
    assert_eq!(game.scores(), [0, 2], "진 진영에는 땅이 없다");
    assert!(game.state.divisions.iter().all(|d| d.faction == side(1)));

    // 진 진영의 명령은 접수할 때도 거부한다.
    let halt = Command {
        faction: side(0),
        order: Order::Halt {
            division: DivisionId(1),
        },
    };
    let assign = commands[2].clone();
    for command in [go(0, 1, 1), halt, assign, raise(0, 0), surrender(0)] {
        let got = game.engine.validate(&game.state, &command);
        assert_eq!(got, Err(RejectReason::MatchOver));
        let nothing = std::iter::empty();
        let got = game.engine.validate_pending(&game.state, &command, nothing);
        assert_eq!(got, Err(RejectReason::MatchOver));
    }
    let got = game
        .engine
        .plan(&game.state, &raise(0, 0), &mut Planned::default());
    assert_eq!(got, Err(RejectReason::MatchOver));
}

fn raise(faction: usize, at: usize) -> Command {
    Command {
        faction: side(faction),
        order: Order::Raise {
            at: p(at),
            unit_type: UnitTypeId(0),
            army: None,
            count: 1,
            by: None,
        },
    }
}

/// 한 틱에 모두 항복하면 이긴 쪽이 없다.
#[test]
fn surrendering_together_is_a_draw() {
    let mut world = line("0011");
    site(&mut world, 0, 1, 1);
    let mut game = Game::new(world);
    game.give(&[surrender(1), surrender(0)]);
    assert_eq!(game.winner(), None);
}

/// 진영이 셋이면 하나가 항복해도 나머지가 이어 간다. 항복한 진영은 사단과 일이 사라지고 경제가
/// 멈춘다. 그 시설을 빼앗은 쪽이 없었으면 땅은 재고와 함께 주인 없이 남아, 들어간 쪽이 차지한다.
#[test]
fn the_others_play_on() {
    let mut world = line("001122");
    for (at, factory) in [(0, 2), (3, 9), (5, 2)] {
        site(&mut world, at, 1, factory);
    }
    world.initial_stock = 500;
    world.time_limit = Some(40);
    let army = add_army(&mut world, 1, "1st Corps");
    add_division(&mut world, 0, 1, None);
    add_division(&mut world, 1, 2, Some(army));
    add_division(&mut world, 1, 3, Some(army));
    add_division(&mut world, 2, 4, None);
    let mut game = Game::new(world);
    let order = |order| Command {
        faction: side(1),
        order,
    };
    let send = Order::Send {
        path: vec![p(3), p(2)],
        amount: 5 * PRODUCT,
    };
    game.give(&[raise(1, 3), order(send)]);
    assert_eq!(game.state.factions[1].works.len(), 1);
    assert_eq!(game.state.sends[1].list.len(), 1);
    let stock = game.state.provinces[3].stock;

    let result = game.give(&[surrender(1), go(0, 1, 2)]);
    let gone: Vec<_> = result.deaths.iter().map(|d| d.division.0).collect();
    assert_eq!(gone, [2, 3]);
    assert_eq!(game.outcome(), None);
    let fallen = &game.state.factions[1];
    assert!(
        fallen.works.is_empty() && fallen.potential == 0 && fallen.lost == 0,
        "{fallen:?}"
    );
    assert!(game.state.sends[1].list.is_empty());
    assert_eq!(
        game.state.provinces[3].stock, stock,
        "진 진영의 시설은 멈춘다"
    );

    while game.outcome().is_none() {
        game.step();
    }
    assert_eq!(game.state.tick, 40);
    assert_eq!(
        game.state.controller(p(2)),
        Some(side(0)),
        "빈 땅을 차지한다"
    );
    // 주인 없는 시설은 아무도 돌리지 않는다. 남은 둘은 같아서 무승부다.
    assert_eq!(game.state.controller(p(3)), None);
    assert_eq!(game.scores(), [4, 0, 4]);
    assert_eq!(game.winner(), None);

    // 둘째까지 빠지면 남은 하나가 이긴다.
    let mut game = Game::new(line("001122"));
    game.give(&[surrender(1)]);
    assert_eq!(game.outcome(), None);
    game.give(&[surrender(0)]);
    assert_eq!(game.winner(), Some(2));
}

/// 가장 큰 쪽이 하나면 진영이 셋이어도 그쪽이 이긴다.
#[test]
fn the_largest_of_three_wins() {
    let mut world = line("012");
    for (at, factory) in [(0, 2), (1, 3), (2, 2)] {
        site(&mut world, at, 1, factory);
    }
    world.time_limit = Some(1);
    let mut game = Game::new(world);
    game.step();
    assert_eq!(game.winner(), Some(1));
}

/// 세 진영이 허브에서 싸우다 지키던 쪽이 물러나고 둘이 남으면, 새 주인의 허브는 그 틱부터 교전 중이라
/// 창설을 받지 않는다. 점수는 교전과 상관없이 새 주인의 것이다.
#[test]
fn a_hub_taken_with_another_enemy_inside_stands_still() {
    let mut world = line("102");
    for at in 0..3 {
        site(&mut world, at, 1, 1);
    }
    for (faction, at) in [(0, 1), (1, 0), (2, 2)] {
        add_division(&mut world, faction, at, None);
    }
    let mut game = Game::new(world);
    game.break_in(2, 1);
    game.break_in(3, 1);
    game.state.divisions[0].org = 1;
    game.step();
    let owner = game.state.controller(p(1)).unwrap();
    assert_ne!(owner, side(0), "지키던 쪽이 졌다");
    let mut scores = [0, 2, 2];
    scores[owner.index()] += 2;
    assert_eq!(
        game.state.output(game.engine.world()),
        scores.map(|score| score * PRODUCT)
    );
    let raise = Command {
        faction: owner,
        order: Order::Raise {
            at: p(1),
            unit_type: UnitTypeId(0),
            army: None,
            count: 1,
            by: None,
        },
    };
    let accept = |game: &Game| {
        game.engine
            .plan(&game.state, &raise, &mut Planned::default())
    };
    assert_eq!(accept(&game), Err(RejectReason::NoHub));
    // 적용할 때도 같은 교전을 본다(버전 10에서 두 검증을 합쳤다).
    let mut after = game.state.clone();
    let result = game.engine.step(&mut after, std::slice::from_ref(&raise));
    assert_eq!(
        result
            .rejections
            .iter()
            .map(|r| r.reason)
            .collect::<Vec<_>>(),
        [RejectReason::NoHub]
    );
    assert!(after.factions[owner.index()].works.is_empty());

    // 다른 진영이 나가면 바로 받는다.
    game.state.divisions.retain(|d| d.faction == owner);
    assert_eq!(accept(&game), Ok(()));
    assert_eq!(game.give(&[raise]).rejections, []);
}

/// 싸우다 소멸한 사단을 진영마다 센다.
#[test]
fn divisions_lost_in_battle_are_counted() {
    let mut world = line("0011");
    add_rail(&mut world, 0, 1, 1);
    add_division(&mut world, 0, 1, None);
    for _ in 0..2 {
        add_division(&mut world, 1, 2, None);
    }
    let mut game = Game::new(world);
    game.break_in(1, 2);
    game.state.divisions[0].strength = 1;
    let mut deaths = 0;
    for _ in 0..100 {
        deaths += game.step().deaths.len();
    }
    assert_eq!(deaths, 1);
    let lost: Vec<_> = game.state.factions.iter().map(|f| f.lost).collect();
    assert_eq!(lost, [1, 0]);
}

/// 항복으로 사라진 사단과 같은 틱에 싸우다 소멸한 사단을 함께 번호 순으로 알린다.
#[test]
fn deaths_are_told_in_order() {
    let mut world = line("001122");
    add_division(&mut world, 0, 1, None);
    add_division(&mut world, 1, 2, None);
    add_division(&mut world, 2, 5, None);
    let mut game = Game::new(world);
    game.break_in(1, 2);
    game.state.divisions[0].strength = 1;
    let result = game.give(&[surrender(2)]);
    let gone: Vec<_> = result.deaths.iter().map(|d| d.division.0).collect();
    assert_eq!(gone, [1, 3]);
    let lost: Vec<_> = game.state.factions.iter().map(|f| f.lost).collect();
    assert_eq!(lost, [1, 0, 0]);
}
