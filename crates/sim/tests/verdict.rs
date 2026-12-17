//! 승패(docs/rules.md §10). 이슈 #37 §27.8의 검사 가운데 승패 판정을 작은 지도에서 하나씩 본다.
#![allow(clippy::unwrap_used)]

use sim::economy::Reach;
use sim::testkit::{add_army, add_division, add_rail, edge, empty_world, faction, province};
use sim::{
    Build, Claimant, Command, Defeat, DivisionId, Engine, Entry, FactionId, Order, Outcome,
    PRODUCT, ProvinceId, RejectReason, State, StepResult, Task, UnitTypeId, World,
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

    /// 끝난 판의, 진영마다의 집결량(생산품 1 단위).
    fn scores(&self) -> Vec<i64> {
        let outcome = self.outcome().expect("끝난 판이다");
        outcome.gathered.iter().map(|g| g / PRODUCT).collect()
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

fn go(faction: usize, division: u32, to: usize) -> Command {
    Command {
        faction: side(faction),
        order: Order::Move {
            division: DivisionId(division),
            destination: p(to),
        },
    }
}

/// 시간이 다 된 틱에 끝나고, 실제 집결량이 큰 쪽이 이긴다. 그 전에는 끝나지 않고, 끝난 뒤에는
/// 아무것도 바뀌지 않는다.
#[test]
fn the_larger_gathering_wins_when_time_runs_out() {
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
fn equal_gatherings_are_a_draw() {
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

/// 견주는 것은 모인 양이다. 시설의 레벨이 높아도 허브에서 멀면 덜 세고, 쌓아 둔 양과 쓴 양과
/// 사단의 수와 땅의 넓이는 보지 않는다.
#[test]
fn only_what_arrives_at_hubs_counts() {
    // 진영 0: 허브에서 네 칸(500‰) 떨어진 레벨 5 = 5. 땅, 재고, 사단이 모두 더 많다.
    // 진영 1: 허브 위의 레벨 3 = 6.
    let mut world = line("0000000011");
    site(&mut world, 0, 5, 0);
    site(&mut world, 4, 0, 5);
    site(&mut world, 9, 1, 3);
    world.initial_stock = 0;
    world.time_limit = Some(1);
    for _ in 0..4 {
        add_division(&mut world, 0, 0, None);
    }
    let mut game = Game::new(world);
    game.state.provinces[0].stock = 9_000 * PRODUCT;
    game.state.divisions[0].strength -= 100; // 채우느라 쓰는 양도 세지 않는다
    game.step();
    assert!(game.state.factions[0].repaired > 0);
    assert_eq!(game.scores(), [5, 6]);
    assert_eq!(game.winner(), Some(1));
}

/// 떨어진 땅이라도 시설과 허브가 있으면 센다.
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

/// 마지막 틱에 벌어진 교전으로 멈춘 시설은 세지 않는다. 경제 단계에서는 이미 모인 뒤라도 그렇고,
/// 반대로 마지막 틱에 끝난 교전은 더 막지 않는다.
#[test]
fn the_last_tick_counts_its_battles() {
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
    assert_eq!(game.scores(), [4, 0]);
    assert_eq!(game.winner(), Some(0));

    // 같은 자리에서 마지막 틱에 공격 측이 바닥나 물러나면 그 허브는 다시 돈다.
    let mut world = line("0011");
    site(&mut world, 0, 1, 2);
    site(&mut world, 2, 1, 3);
    add_division(&mut world, 0, 1, None);
    add_division(&mut world, 1, 2, None);
    world.time_limit = Some(1);
    let mut game = Game::new(world);
    game.break_in(1, 2);
    game.state.divisions[0].org = 1;
    game.step();
    assert!(game.state.division(DivisionId(1)).unwrap().retreating);
    assert_eq!(
        game.state.factions[1].gathered, 0,
        "경제 단계에서는 멈춰 있었다"
    );
    assert_eq!(game.scores(), [4, 6]);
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
    world.initial_stock = 1000;
    // 레벨 하나에 1,200이고 틱당 20이라 예순 틱이 걸린다.
    world.time_limit = Some(60);
    let mut game = Game::new(world);
    let order = Order::Build {
        facility: Build::Factory,
        provinces: vec![p(0)],
        level: 2,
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
    assert_eq!(game.state.factions[0].gathered, 2 * PRODUCT);
    let before = game.state.clone();
    assert_eq!(game.scores(), [4, 2]);
    assert_eq!(game.state, before);
}

/// 사단, 생산 시설, 허브, 재고를 모두 잃어도 땅이 있으면 지지 않는다.
#[test]
fn ruin_is_not_defeat() {
    let mut world = line("0011");
    site(&mut world, 3, 1, 1);
    add_division(&mut world, 1, 2, None);
    let mut game = Game::new(world);
    for _ in 0..50 {
        game.step();
    }
    assert_eq!(game.outcome(), None);
    assert!(game.state.divisions.iter().all(|d| d.faction == side(1)));
    assert_eq!(game.state.factions[0].gathered, 0);

    // 하나뿐인 허브가 교전으로 멈춰 집결량이 0이 되어도 그렇다.
    let mut world = line("0011");
    site(&mut world, 1, 1, 1);
    add_division(&mut world, 0, 1, None);
    add_division(&mut world, 1, 2, None);
    let mut game = Game::new(world);
    game.break_in(2, 1);
    game.step();
    assert_eq!(game.state.factions[0].gathered, 0);
    assert_eq!(game.outcome(), None);
    assert_eq!(game.state.factions[0].defeat, None);
}

/// 마지막 프로빈스를 잃은 틱에 지고, 판이 끝난다. 적지에 남아 있던 사단도 사라진다.
#[test]
fn losing_the_last_province_ends_the_match() {
    let mut world = line("0111");
    site(&mut world, 0, 1, 3);
    add_division(&mut world, 1, 1, None);
    add_division(&mut world, 0, 0, None);
    add_division(&mut world, 1, 1, None);
    let mut game = Game::new(world);
    game.break_in(2, 1); // 진영 0의 사단은 적의 칸에서 싸운다
    game.step();
    assert!(game.state.provinces[1].in_battle);
    game.break_in(1, 0); // 그 사이에 빈 칸을 빼앗긴다
    let result = game.step();
    assert_eq!(game.state.controller(p(0)), Some(side(1)));
    assert_eq!(game.state.factions[0].defeat, Some(Defeat::NoLand));
    assert_eq!(game.winner(), Some(1));
    assert_eq!(result.deaths.len(), 1);
    assert_eq!(result.deaths[0].division, DivisionId(2));
    assert_eq!(game.state.factions[0].lost, 0, "싸우다 잃은 것이 아니다");
    assert_eq!(game.state.divisions.len(), 2);
    assert!(!game.state.provinces[1].in_battle, "교전도 끝난다");
    assert!(game.state.divisions.iter().all(|d| d.role.is_none()));
}

/// 항복하면 그 틱에 끝난다. 집결량이 많아도 진다.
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
            order: Order::Queue {
                army,
                order_id: 1,
                task: Task::Front(p(1)),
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
    assert_eq!(game.state.factions[0].defeat, Some(Defeat::Surrendered));
    assert_eq!(game.winner(), Some(1));
    assert_eq!(game.scores(), [18, 2]);
    assert!(game.state.divisions.iter().all(|d| d.faction == side(1)));

    // 진 진영의 명령은 접수할 때도 거부한다.
    let next = Command {
        faction: side(0),
        order: Order::MoveNext {
            division: DivisionId(1),
            destination: p(1),
        },
    };
    let front = commands[2].clone();
    for command in [go(0, 1, 1), next, front, raise(0, 0), surrender(0)] {
        let got = game.engine.validate(&game.state, &command);
        assert_eq!(got, Err(RejectReason::MatchOver));
        let nothing = std::iter::empty();
        let got = game.engine.validate_pending(&game.state, &command, nothing);
        assert_eq!(got, Err(RejectReason::MatchOver));
    }
    let got = game.engine.plan_works(&game.state, &raise(0, 0), &mut None);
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
/// 멈추며, 땅과 재고는 남아 들어간 쪽이 차지한다.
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
    game.give(&[
        raise(1, 3),
        order(Order::Prioritize {
            who: Claimant::Factories,
            before: None,
        }),
        order(Order::Prioritize {
            who: Claimant::Hubs,
            before: None,
        }),
        order(Order::Queue {
            army,
            order_id: 1,
            task: Task::Front(p(2)),
        }),
    ]);
    let before = &game.state.factions[1];
    assert!(before.works.len() == 1 && !before.order.is_empty());
    assert_eq!(game.state.armies[0].queue.len(), 1);
    let stock = game.state.provinces[3].stock;

    let result = game.give(&[surrender(1), go(0, 1, 2)]);
    let gone: Vec<_> = result.deaths.iter().map(|d| d.division.0).collect();
    assert_eq!(gone, [2, 3]);
    assert_eq!(game.outcome(), None);
    let fallen = &game.state.factions[1];
    assert!(fallen.works.is_empty() && fallen.potential == 0 && fallen.lost == 0);
    assert!(fallen.order.is_empty() && game.state.armies[0].queue.is_empty());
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
    // 진 진영은 집결량이 가장 커도 이기지 못한다. 남은 둘은 같아서 무승부다.
    assert_eq!(game.scores(), [4, 18, 4]);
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

/// 세 진영이 허브에서 싸우다 지키던 쪽이 물러나고 둘이 남으면, 새 주인의 허브는 그 틱부터 교전 중이다:
/// 물류의 범위도, 창설 명령의 접수도, 점수도 그렇게 본다.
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
    let reach = Reach::now(game.engine.world(), &game.state, owner);
    assert!(!reach.hubs().contains(&p(1)));
    let mut scores = [0, 2, 2];
    assert_eq!(
        game.state.gatherings(game.engine.world()),
        scores.map(|score| score * PRODUCT)
    );
    let raise = Command {
        faction: owner,
        order: Order::Raise {
            at: p(1),
            unit_type: UnitTypeId(0),
            army: None,
            count: 1,
        },
    };
    let accept = |game: &Game| game.engine.plan_works(&game.state, &raise, &mut None);
    assert_eq!(accept(&game), Err(RejectReason::NoHub));
    // 전의 엔진은 접수했다. 그 기록이 전과 같이 되살아나도록, 적용할 때는 여전히 받는다.
    let mut after = game.state.clone();
    let result = game.engine.step(&mut after, std::slice::from_ref(&raise));
    assert_eq!(result.rejections, []);
    assert_eq!(after.factions[owner.index()].works.len(), 1);

    // 다른 진영이 나가면 바로 돈다.
    game.state.divisions.retain(|d| d.faction == owner);
    scores[owner.index()] += 2;
    let reach = Reach::now(game.engine.world(), &game.state, owner);
    assert!(reach.hubs().contains(&p(1)));
    assert_eq!(
        game.state.gatherings(game.engine.world()),
        scores.map(|score| score * PRODUCT)
    );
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
