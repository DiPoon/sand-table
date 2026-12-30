//! 짓고 만들고 철거하는 일(docs/economy.md §2, §5).
#![allow(clippy::unwrap_used)]

mod common;

use common::{Game, line, p, side};
use sim::testkit::{add_army, add_division, add_rail, grid, idle_factories, order_to};
use sim::{
    ArmyId, Build, ByList, Command, DefeatCause, Hold, Job, MAX_WORKS, Order, PRODUCT, Planned,
    ProvinceId, RejectReason, SplitMix64, State, Structure, UnitTypeId, WorkId, World,
};

/// 칸 0의 허브에 재고가 가득한 한 줄. 다른 칸에는 저마다 500씩 있다.
fn rich(owners: &str) -> Game {
    let mut world = line(owners);
    world.provinces[0].hub = 5;
    fill(world)
}

fn fill(world: World) -> Game {
    let mut g = Game::new(world);
    for at in 0..g.state.provinces.len() {
        let storage = g
            .engine
            .world()
            .rules
            .economy
            .storage(g.state.provinces[at].hub);
        g.state.provinces[at].stock = storage;
    }
    g
}

/// 진영 `faction`의 명령들과 함께 한 틱. 거부된 까닭을 돌려준다.
fn give(g: &mut Game, faction: usize, orders: &[Order]) -> Vec<RejectReason> {
    let faction = side(faction);
    let orders = orders.iter().cloned();
    let commands: Vec<_> = orders.map(|order| Command { faction, order }).collect();
    g.give(&commands)
}

fn run(g: &mut Game, ticks: usize) {
    for _ in 0..ticks {
        g.step();
    }
}

/// 생산 시설의 (레벨, 진행량).
fn factory_at(g: &Game, at: usize) -> (u8, i64) {
    let p = &g.state.provinces[at];
    (p.factory, p.factory_work / PRODUCT)
}

fn rail_at(g: &Game, a: usize, b: usize) -> Option<(u8, i64)> {
    let rail = g.state.rails.iter().find(|r| (r.a, r.b) == (p(a), p(b)));
    rail.map(|r| (r.level, r.work / PRODUCT))
}

fn jobs(g: &Game) -> Vec<Job> {
    let works = g.state.factions[0].works.iter();
    works.map(|w| w.job.clone()).collect()
}

/// 일마다 지난 틱에 받은 양.
fn received(g: &Game) -> Vec<i64> {
    let works = g.state.factions[0].works.iter();
    works.map(|w| w.received / PRODUCT).collect()
}

fn build(facility: Build, at: &[usize], level: u8) -> Order {
    Order::Build {
        facility,
        provinces: at.iter().map(|&i| p(i)).collect(),
        level,
        by: None,
    }
}

fn factory(at: usize, level: u8) -> Order {
    build(Build::Factory, &[at], level)
}

fn rail(route: &[usize], level: u8) -> Order {
    Order::BuildRail {
        route: route.iter().map(|&i| p(i)).collect(),
        level,
        by: None,
    }
}

fn raise(at: usize, army: Option<ArmyId>, count: u8) -> Order {
    Order::Raise {
        at: p(at),
        unit_type: UnitTypeId(0),
        army: army.map(|id| id.since(0)),
        count,
        by: None,
    }
}

fn demolish(facility: Build, at: &[usize]) -> Order {
    Order::Demolish {
        facility,
        provinces: at.iter().map(|&i| p(i)).collect(),
    }
}

fn demolish_rail(route: &[usize]) -> Order {
    Order::DemolishRail {
        route: route.iter().map(|&i| p(i)).collect(),
    }
}

fn cancel(work: u32) -> Order {
    Order::CancelWorks {
        works: vec![WorkId(work)],
        by: None,
    }
}

fn pause(work: u32, paused: bool) -> Order {
    Order::PauseWorks {
        works: vec![WorkId(work)],
        paused,
        by: None,
    }
}

// ---- 건설

/// 받은 만큼 나아가고, 넉넉해도 틱당 한도를 넘지 않는다. 다 받으면 그 레벨이 되고, 목표에 닿으면
/// 일이 끝난다. 새 레벨은 다음 틱부터 만든다.
#[test]
fn a_factory_grows_with_what_its_province_has() {
    let mut g = rich("0001");
    g.order(vec![factory(0, 2)]);
    assert_eq!((factory_at(&g, 0), received(&g)), ((0, 30), vec![30]));
    run(&mut g, 58);
    assert_eq!(factory_at(&g, 0), (0, 1770));
    assert_eq!(
        g.state.factions[0].potential, 0,
        "완공 전에는 만들지 않는다"
    );
    g.step();
    assert_eq!(factory_at(&g, 0), (1, 0));
    assert_eq!(g.state.factions[0].potential, 0);
    g.step();
    assert_eq!(g.made(0), 3);
    assert_eq!(factory_at(&g, 0), (1, 30), "목표까지 이어 짓는다");
    run(&mut g, 59);
    assert_eq!(factory_at(&g, 0), (2, 0));
    assert!(jobs(&g).is_empty());
    assert_eq!(g.stock(0), 15_000 - 2 * 1800 + 60 * 3);
}

/// 그 칸의 재고로만 짓는다. 옆 칸에 많아도 오지 않고, 모자라면 있는 만큼만 나아간다.
#[test]
fn a_site_takes_only_what_is_there() {
    let mut g = rich("0001");
    g.set_stock(1, 40);
    g.order(vec![factory(1, 1)]);
    assert_eq!((factory_at(&g, 1), g.stock(1)), ((0, 30), 10));
    g.step();
    assert_eq!((factory_at(&g, 1), received(&g)), ((0, 40), vec![10]));
    g.step();
    assert_eq!((factory_at(&g, 1), received(&g)), ((0, 40), vec![0]));
    assert_eq!(g.stock(0), 15_000);
}

/// 한 칸의 재고는 사단, 사단 만들기, 짓기의 차례로 쓴다. 같은 것끼리는 먼저 시킨 것부터다.
#[test]
fn a_province_serves_divisions_then_raising_then_building() {
    for (stock, want) in [
        (100, (100, vec![0, 0])),
        (150, (100, vec![0, 50])),
        (210, (100, vec![10, 100])),
        (500, (100, vec![30, 100])),
    ] {
        let mut world = line("01");
        world.provinces[0].hub = 5;
        add_division(&mut world, 0, 0, None);
        let mut g = Game::new(world);
        g.set_stock(0, stock);
        g.hurt(1, 100);
        // 거꾸로 시킨다: 시킨 순서가 부류를 이기지 못한다.
        g.order(vec![factory(0, 1), raise(0, None, 1)]);
        let healed = g.d(1).strength - 9_900;
        assert_eq!((healed, received(&g)), want, "{stock}");
    }
    // 짓기끼리는 먼저 시킨 것부터.
    let mut world = line("01");
    world.provinces[0].hub = 1;
    let mut g = Game::new(world);
    g.set_stock(0, 50);
    g.order(vec![build(Build::Hub, &[0], 2), factory(0, 1)]);
    assert_eq!(received(&g), [40, 10]);
}

/// 여러 곳을 한 명령으로, 함께 짓는다. 같은 시설을 거듭 시키면 일이 늘지 않고 목표만 바뀐다.
#[test]
fn sites_are_built_in_parallel_and_only_once() {
    let mut g = rich("0001");
    g.order(vec![
        build(Build::Factory, &[0, 1, 3, 1], 1),
        factory(2, 1),
        factory(1, 3),
    ]);
    let job = |at: usize, level| Job::Factory { at: p(at), level };
    assert_eq!(
        jobs(&g),
        [job(0, 1), job(1, 3), job(2, 1)],
        "남의 칸은 건너뛴다"
    );
    assert_eq!(g.state.factions[0].built, 90 * PRODUCT);
    g.order(vec![build(Build::Hub, &[1], 1)]);
    assert_eq!(received(&g), [30, 30, 30, 40], "허브와 생산 시설은 따로다");
}

/// 증설하는 동안 지금 레벨은 그대로 돈다. 허브가 커져도 재고의 양은 그대로이고, 새 허브는 그 칸에 있던
/// 재고로 시작한다.
#[test]
fn a_facility_works_while_it_is_extended() {
    let mut world = line("0001");
    world.provinces[0].hub = 1;
    world.provinces[0].factory = 1;
    let mut g = Game::new(world);
    g.set_stock(0, 2900);
    g.order(vec![build(Build::Hub, &[0], 2)]);
    for _ in 0..73 {
        g.step();
        assert_eq!((g.made(0), g.state.provinces[0].hub), (3, 1));
    }
    let before = g.stock(0);
    g.step();
    assert_eq!(g.state.provinces[0].hub, 2);
    assert_eq!(g.stock(0), before + 3 - 40, "완공이 재고를 바꾸지 않는다");
}

/// 지을 수 있는 레벨은 값의 표까지다. 지도가 처음부터 놓은 더 높은 시설은 그대로 돌고, 더 넓히지는
/// 못한다.
#[test]
fn what_can_be_built_ends_before_what_can_stand() {
    let mut world = line("0001");
    world.rules.economy.factory_build.cost.truncate(3);
    world.provinces[0].hub = 5;
    world.provinces[0].factory = 8;
    let mut g = Game::new(world);
    for at in [0, 1] {
        assert_eq!(give(&mut g, 0, &[factory(at, 4)]), [RejectReason::MaxLevel]);
    }
    // 함께 시키면 더 오를 수 없는 칸만 빠진다.
    g.order(vec![build(Build::Factory, &[0, 1, 2], 3)]);
    let sites: Vec<_> = jobs(&g).iter().map(|job| job.sites().0).collect();
    assert_eq!(sites, [p(1), p(2)]);
    assert_eq!(g.made(0), 24);
}

/// 멈추면 받지 않고, 취소하면 일이 없어진다. 진행량은 어느 쪽이든 시설에 남고 돌려받는 것은 없다.
/// 다시 지으면 이어서 짓는다.
#[test]
fn progress_stays_with_the_facility() {
    let mut g = rich("0001");
    g.order(vec![factory(0, 1), rail(&[0, 1], 1)]);
    run(&mut g, 9);
    let stock = g.stock(0);
    assert_eq!(
        (factory_at(&g, 0), rail_at(&g, 0, 1)),
        ((0, 300), Some((0, 200)))
    );
    g.order(vec![pause(1, true), cancel(2)]);
    assert_eq!(received(&g), [0]);
    run(&mut g, 5);
    assert_eq!(g.stock(0), stock);
    assert_eq!(
        (factory_at(&g, 0), rail_at(&g, 0, 1)),
        ((0, 300), Some((0, 200)))
    );
    g.order(vec![pause(1, false), rail(&[1, 0], 1)]);
    assert_eq!(
        (factory_at(&g, 0), rail_at(&g, 0, 1)),
        ((0, 330), Some((0, 220)))
    );
    let works = &g.state.factions[0].works;
    assert_eq!(works[1].id, WorkId(3), "번호는 다시 쓰지 않는다");
}

/// 교전 중인 칸에서는 짓지 못하고, 끝나면 이어서 짓는다. 빼앗기면 명령은 사라지고 진행량은 남아,
/// 새 주인이 이어 짓는다.
#[test]
fn battles_halt_and_captures_hand_over() {
    let mut world = line("00011");
    idle_factories(&mut world, &[1]); // 사단을 잃어도 판에 남는다
    add_division(&mut world, 0, 2, None);
    add_division(&mut world, 1, 3, None);
    let mut g = fill(world);
    g.order(vec![factory(2, 1), rail(&[1, 2], 1)]);
    g.step();
    let built = ((0, 60), Some((0, 40)));
    assert_eq!((factory_at(&g, 2), rail_at(&g, 1, 2)), built);
    g.break_in(2, 2);
    g.step();
    assert_eq!(received(&g), [0, 0], "철도는 한쪽 끝에서만 싸워도 멈춘다");
    let invader = g.state.divisions.remove(1);
    g.step();
    assert_eq!(received(&g), [30, 20], "끝나면 저절로 이어진다");
    // 지키던 사단이 사라진다: 칸이 넘어간다.
    g.state.divisions = vec![invader];
    g.step();
    assert_eq!(g.state.controller(p(2)), Some(side(1)));
    assert!(jobs(&g).is_empty(), "옛 주인의 명령은 없어진다");
    let built = ((0, 90), Some((0, 60)));
    assert_eq!((factory_at(&g, 2), rail_at(&g, 1, 2)), built);
    // 철도는 양쪽을 다 가져야 짓는다.
    let both = give(&mut g, 1, &[rail(&[1, 2], 1), factory(2, 1)]);
    assert_eq!(both, [RejectReason::InvalidSite]);
    assert_eq!(factory_at(&g, 2), (0, 120), "이어서 짓는다");
}

/// 철도는 길을 따라 한 번에 놓고, 변마다 저마다 나아간다. 이미 그만한 변은 건너뛴다. 자재는 재고가
/// 많은 쪽 끝에서 먼저 꺼내고 모자라면 다른 끝에서 마저 꺼낸다.
#[test]
fn a_railway_is_laid_along_a_route_from_either_end() {
    let mut world = line("00001");
    add_rail(&mut world, 1, 2, 2);
    let mut g = Game::new(world);
    for (at, stock) in [(0, 5), (1, 17), (3, 100)] {
        g.set_stock(at, stock);
    }
    g.order(vec![rail(&[3, 2, 1, 0], 1)]);
    let edges: Vec<_> = jobs(&g).iter().map(Job::sites).collect();
    assert_eq!(edges, [(p(2), Some(p(3))), (p(0), Some(p(1)))]);
    assert_eq!(received(&g), [20, 20]);
    assert_eq!((g.stock(0), g.stock(1), g.stock(3)), (2, 0, 80));
    g.step();
    assert_eq!(received(&g), [20, 2]);
}

/// 완공되지 않은 철도는 구간을 넓히지 않는다. 다 지은 틱의 보내기부터 더 지나간다.
#[test]
fn a_segment_widens_once_its_railway_is_done() {
    let mut g = rich("001");
    g.set_stock(1, 0);
    g.order(vec![rail(&[0, 1], 1), common::send(&[0, 1], 5000)]);
    for _ in 0..24 {
        assert_eq!(g.moved(), [10]);
        g.step();
    }
    assert_eq!((rail_at(&g, 0, 1), g.moved()), (Some((1, 0)), vec![60]));
}

/// 빼앗기거나 이웃하지 않는 칸, 없는 레벨은 거부한다.
#[test]
fn construction_orders_are_checked() {
    let mut g = rich("00011");
    g.state.provinces[1].factory = 10;
    let cases = [
        (factory(3, 1), RejectReason::InvalidSite),
        (factory(99, 1), RejectReason::InvalidSite),
        (build(Build::Factory, &[], 1), RejectReason::InvalidSite),
        (factory(0, 11), RejectReason::MaxLevel),
        (factory(0, 0), RejectReason::Malformed),
        (factory(1, 10), RejectReason::MaxLevel),
        (build(Build::Hub, &[0], 5), RejectReason::MaxLevel),
        (rail(&[0], 1), RejectReason::InvalidSite),
        (rail(&[1, 2, 3], 1), RejectReason::InvalidSite),
        (rail(&[0, 2], 1), RejectReason::InvalidRoute),
        (rail(&[0, 0], 1), RejectReason::InvalidRoute),
        (rail(&[0, 1], 6), RejectReason::MaxLevel),
        (demolish(Build::Factory, &[3]), RejectReason::InvalidSite),
        (demolish(Build::Factory, &[0]), RejectReason::InvalidSite),
        (demolish(Build::Hub, &[99]), RejectReason::InvalidSite),
        (demolish_rail(&[0, 1]), RejectReason::InvalidSite),
        (demolish_rail(&[2, 3]), RejectReason::InvalidSite),
        (demolish_rail(&[0, 2]), RejectReason::InvalidRoute),
        (
            demolish(Build::Hub, &[0; MAX_WORKS + 1]),
            RejectReason::Malformed,
        ),
        (pause(1, true), RejectReason::UnknownWork),
        (cancel(1), RejectReason::UnknownWork),
        // 같은 칸을 한없이 되풀이해 적은 것. 서버가 헛일을 하지 않는다.
        (
            build(Build::Hub, &[0; MAX_WORKS + 1], 5),
            RejectReason::Malformed,
        ),
        (
            rail(&[0, 1].repeat(MAX_WORKS / 2 + 1), 1),
            RejectReason::Malformed,
        ),
        (
            Order::CancelWorks {
                works: vec![WorkId(1); MAX_WORKS + 1],
                by: None,
            },
            RejectReason::Malformed,
        ),
        // 번호는 오름차순이고 겹치지 않아야 한다. 그래야 있는 일과 나란히 한 번만 훑는다.
        (
            Order::PauseWorks {
                works: vec![WorkId(2), WorkId(1)],
                paused: true,
                by: None,
            },
            RejectReason::Malformed,
        ),
        (
            Order::CancelWorks {
                works: vec![WorkId(1), WorkId(1)],
                by: None,
            },
            RejectReason::Malformed,
        ),
    ];
    for (order, reason) in cases {
        let given = give(&mut g, 0, std::slice::from_ref(&order));
        assert_eq!(given, [reason], "{order:?}");
    }
    assert!(jobs(&g).is_empty() && g.state.rails.is_empty());
    // 벌여 둘 수 있는 일에는 한도가 있다.
    for _ in 0..MAX_WORKS / 20 {
        g.order(vec![raise(0, None, 20)]);
    }
    assert_eq!(give(&mut g, 0, &[factory(0, 1)]), [RejectReason::WorksFull]);
}

/// 칸의 주인을 바꾸면서 거기 걸린 일을 거두지 않으면, 검사하는 빌드에서는 그 틱에 멈춘다.
#[test]
#[cfg(debug_assertions)]
#[should_panic(expected = "a work is left in a province that its faction does not control")]
fn a_work_left_in_a_province_of_another_is_caught() {
    let mut g = rich("0001");
    g.order(vec![factory(1, 1)]);
    g.state.provinces[1].controller = Some(side(1));
    g.step();
}

/// 일의 번호는 거둬도 다시 쓰지 않는다. 다 쓰면 멈추지 않고 거부한다: 접수할 때도, 적용할 때도.
#[test]
fn when_the_work_numbers_run_out_new_works_are_refused() {
    let mut g = rich("0001");
    g.state.factions[0].last_work = u32::MAX - 2;
    let faction = side(0);
    let mut planned = Planned::default();
    let mut plan = |order| {
        let command = Command { faction, order };
        g.engine.plan(&g.state, &command, &mut planned)
    };
    // 셋 가운데 둘만 붙일 수 있으면 하나도 시작하지 않는다.
    assert_eq!(plan(raise(0, None, 3)), Err(RejectReason::WorksFull));
    assert_eq!(plan(raise(0, None, 2)), Ok(()));
    assert_eq!(plan(factory(0, 1)), Err(RejectReason::WorksFull));

    let given = [raise(0, None, 3), raise(0, None, 2), factory(0, 1)];
    let full = RejectReason::WorksFull;
    assert_eq!(give(&mut g, 0, &given), [full, full]);
    let ids: Vec<_> = g.state.factions[0].works.iter().map(|w| w.id).collect();
    assert_eq!(ids, [WorkId(u32::MAX - 1), WorkId(u32::MAX)]);
    // 그런 상태도 다시 읽힌다.
    assert_eq!(g.state.check(g.engine.world()), Ok(()));
}

// ---- 철거

/// 한 레벨에 정해진 틱이 걸리고, 레벨이 하나씩 내려가 없어지면 끝난다. 생산품은 들지 않고 돌려받지도
/// 않는다. 쌓아 둔 건설 진행량은 사라진다.
#[test]
fn a_facility_comes_down_a_level_at_a_time() {
    let mut world = line("001");
    world.provinces[0].factory = 2;
    world.provinces[2].factory = 1; // 상대가 지지 않게
    add_rail(&mut world, 0, 1, 2);
    let mut g = Game::new(world);
    g.state.provinces[0].factory_work = 500 * PRODUCT;
    g.order(vec![demolish(Build::Factory, &[0]), demolish_rail(&[0, 1])]);
    run(&mut g, 22);
    assert_eq!(
        (factory_at(&g, 0), rail_at(&g, 0, 1)),
        ((2, 500), Some((2, 0)))
    );
    let before = g.stock(0);
    g.step();
    assert_eq!(
        (factory_at(&g, 0), rail_at(&g, 0, 1)),
        ((1, 0), Some((1, 0)))
    );
    assert_eq!(g.stock(0), before + 6, "그 틱까지는 앞의 레벨로 만든다");
    run(&mut g, 24);
    assert_eq!((factory_at(&g, 0), rail_at(&g, 0, 1)), ((0, 0), None));
    assert!(jobs(&g).is_empty());
    assert_eq!(g.state.factions[0].built, 0);
}

/// 교전 중이거나 멈춰 두면 나아가지 않는다. 거두면 지금 레벨에 들인 시간만 사라진다.
#[test]
fn demolition_halts_in_battle_and_starts_over_when_cancelled() {
    let mut world = line("0011");
    world.provinces[1].factory = 2;
    add_division(&mut world, 0, 1, None);
    add_division(&mut world, 1, 2, None);
    let mut g = Game::new(world);
    g.order(vec![demolish(Build::Factory, &[1])]);
    let ticks = |g: &Game| match jobs(g)[..] {
        [Job::Demolish { ticks, .. }] => ticks,
        _ => panic!("철거다"),
    };
    g.break_in(2, 1);
    g.step();
    assert_eq!(ticks(&g), 1);
    g.state.divisions.remove(1);
    g.step();
    assert_eq!(ticks(&g), 2);
    g.order(vec![pause(1, true)]);
    g.step();
    assert_eq!(ticks(&g), 2);
    g.order(vec![cancel(1)]);
    g.order(vec![demolish(Build::Factory, &[1])]);
    assert_eq!((ticks(&g), factory_at(&g, 1).0), (1, 2));
}

/// 짓기와 철거는 나중에 시킨 것이 앞의 것을 대신한다.
#[test]
fn building_and_demolishing_replace_each_other() {
    let mut world = line("001");
    world.provinces[0].factory = 1;
    let mut g = fill(world);
    g.order(vec![factory(0, 2)]);
    g.order(vec![demolish(Build::Factory, &[0])]);
    let razing = |ticks| Job::Demolish {
        what: Structure::Factory(p(0)),
        ticks,
    };
    assert_eq!(jobs(&g), [razing(1)]);
    g.order(vec![demolish(Build::Factory, &[0])]);
    assert_eq!(jobs(&g), [razing(2)], "거듭 시켜도 처음부터 하지 않는다");
    g.order(vec![factory(0, 2)]);
    let job = Job::Factory { at: p(0), level: 2 };
    assert_eq!(jobs(&g), [job]);
    // 지금의 레벨까지 지으라고 하면 철거만 그만둔다.
    g.order(vec![demolish(Build::Factory, &[0])]);
    g.order(vec![factory(0, 1)]);
    assert_eq!((jobs(&g), factory_at(&g, 0).0), (vec![], 1));
    let again = Command {
        faction: side(0),
        order: factory(0, 1),
    };
    assert_eq!(g.give(&[again]), [RejectReason::MaxLevel]);
}

/// 레벨이 내려가면 짓다 만 만큼도 사라진다. 생산 시설도, 허브도, 철도도 그렇다.
#[test]
fn demolition_takes_the_progress_towards_the_next_level() {
    let mut world = line("001");
    (world.provinces[0].factory, world.provinces[0].hub) = (2, 2);
    sim::testkit::add_rail(&mut world, 0, 1, 2);
    let mut g = fill(world);
    g.order(vec![
        factory(0, 3),
        build(Build::Hub, &[0], 3),
        rail(&[0, 1], 3),
    ]);
    g.order(vec![
        demolish(Build::Factory, &[0]),
        demolish(Build::Hub, &[0]),
        demolish_rail(&[0, 1]),
    ]);
    let site = &g.state.provinces[0];
    assert!(site.factory_work > 0 && site.hub_work > 0 && g.state.rails[0].work > 0);
    run(&mut g, 23);
    let site = &g.state.provinces[0];
    assert_eq!((site.factory, site.factory_work), (1, 0));
    assert_eq!((site.hub, site.hub_work), (1, 0));
    assert_eq!((g.state.rails[0].level, g.state.rails[0].work), (1, 0));
}

/// 허브가 없어지는 틱에 다 받은 사단은 나온다.
#[test]
fn a_division_finished_as_its_hub_goes_still_comes_out() {
    let mut world = line("001");
    world.provinces[0].hub = 1;
    let mut g = fill(world);
    g.order(vec![demolish(Build::Hub, &[0]), raise(0, None, 1)]);
    run(&mut g, 22);
    let work = g.state.factions[0].works.last_mut().unwrap();
    let Job::Raise { progress, .. } = &mut work.job else {
        panic!("창설이다")
    };
    *progress = 12_900 * PRODUCT;
    g.set_stock(0, 300); // 허브가 없어도 담는 만큼이다
    g.step();
    assert_eq!((g.state.provinces[0].hub, g.state.divisions.len()), (0, 1));
    assert!(jobs(&g).is_empty());
}

/// 허브가 작아져 담지 못하는 재고는 사라진다. 허브가 없어지면 거기서 만들던 사단도 사라진다.
#[test]
fn a_hub_takes_what_it_held_down_with_it() {
    let mut world = line("001");
    world.provinces[0].hub = 2;
    world.provinces[1].hub = 1;
    let mut g = Game::new(world);
    g.set_stock(0, 5600);
    let order = demolish(Build::Hub, &[0]);
    let command = Command {
        faction: side(0),
        order,
    };
    let raising = [raise(0, None, 1), raise(1, None, 1)].map(|order| Command {
        faction: side(0),
        order,
    });
    // 재고가 사라지므로 보존을 보지 않고 엔진에 바로 준다.
    let mut step = |commands: &[Command]| {
        let result = g.engine.step(&mut g.state, commands);
        assert_eq!(result.rejections, []);
        g.state.check(g.engine.world()).unwrap();
        (
            g.state.provinces[0].stock / PRODUCT,
            g.state.factions[0].works.len(),
        )
    };
    step(&raising);
    step(std::slice::from_ref(&command));
    for _ in 0..22 {
        step(&[]);
    }
    let (stock, works) = step(&[]);
    assert_eq!(
        (stock, works),
        (3000, 3),
        "3,100이 남았지만 3,000까지 담는다"
    );
    for _ in 0..23 {
        step(&[]);
    }
    let (stock, works) = step(&[]);
    assert_eq!((stock, works), (500, 1), "다른 허브에서 만드는 것만 남는다");
}

/// 생산 시설을 스스로 철거해 기준 아래로 줄어도 진다.
#[test]
fn razing_the_last_factory_can_lose_the_match() {
    let mut world = line("0011");
    world.provinces[0].factory = 1;
    world.provinces[3].factory = 1;
    let mut g = Game::new(world);
    g.order(vec![demolish(Build::Factory, &[0])]);
    run(&mut g, 22);
    assert_eq!(g.state.factions[0].defeat, None);
    g.step();
    let defeat = g.state.factions[0].defeat.unwrap();
    assert_eq!(defeat.cause, DefeatCause::Destroyed);
}

// ---- 창설

/// 13,000을 틱에 100씩 받아 130틱에 하나가 나온다. 병력은 가득하고 조직력은 0이다.
#[test]
fn a_division_is_raised_at_a_hub() {
    let mut world = line("0001");
    world.provinces[0].hub = 5;
    let army = add_army(&mut world, 0, "A");
    add_division(&mut world, 0, 2, Some(army));
    add_division(&mut world, 1, 3, None);
    let mut g = Game::new(world);
    g.set_stock(0, 15_000);
    g.order(vec![raise(0, Some(army), 1)]);
    assert_eq!(g.state.factions[0].mustered, 100 * PRODUCT);
    run(&mut g, 128);
    assert_eq!(g.state.divisions.len(), 2);
    g.step();
    assert!(jobs(&g).is_empty());
    let d = g.d(3);
    assert_eq!((d.strength, d.org, d.location), (10_000, 0, p(0)));
    assert_eq!((d.faction, d.army), (side(0), Some(army)));
    assert_eq!(d.name, "제2Infantry사단");
    assert_eq!(g.stock(0), 15_000 - 13_000);
    run(&mut g, 3);
    assert_eq!(
        (g.d(3).org, g.d(3).retreating),
        (30, false),
        "보통의 회복을 따른다"
    );
}

/// 군단을 고르지 않으면 독립 사단이고, 고른 군단에 들어 나온 사단도 명령이 올 때까지 그 자리에
/// 선다.
#[test]
fn a_new_division_stands_where_it_was_raised() {
    for army in [None, Some(ArmyId(1))] {
        let mut world = line("0001");
        world.provinces[0].hub = 5;
        add_army(&mut world, 0, "A");
        let mut g = fill(world);
        g.order(vec![raise(0, army, 1)]);
        run(&mut g, 135);
        let only = &g.state.divisions[0];
        assert_eq!((only.army, only.location), (army, p(0)));
        assert!(only.path.is_empty() && only.entry.is_none());
    }
}

/// 여럿을 함께 만든다. 번호는 진영마다 따로라, 자기 번호에 상대가 만든 수가 드러나지 않는다.
#[test]
fn several_are_raised_at_once_with_numbers_of_their_own() {
    let ids = |theirs: u8| {
        let mut world = line("0001");
        world.provinces[0].hub = 5;
        world.provinces[3].hub = 5;
        for unit in &mut world.unit_types {
            unit.raise_cost = 300 * PRODUCT;
        }
        let mut g = fill(world);
        if theirs > 0 {
            assert_eq!(give(&mut g, 1, &[raise(3, None, theirs)]), []);
        }
        g.order(vec![raise(0, None, 3)]);
        assert_eq!(received(&g), [100, 100, 100]);
        run(&mut g, 4);
        let ours = g.state.divisions.iter().filter(|d| d.faction == side(0));
        ours.map(|d| (d.id, d.name.clone())).collect::<Vec<_>>()
    };
    let alone = ids(0);
    let names: Vec<_> = alone.iter().map(|(_, name)| name.as_str()).collect();
    assert_eq!(
        names,
        ["제1Infantry사단", "제2Infantry사단", "제3Infantry사단"]
    );
    assert_eq!(ids(2), alone);
}

/// 전투가 나면 멈췄다가 이어서 만든다. 빼앗기면 진행량까지 사라지고, 새 주인이 이어받지 못한다.
#[test]
fn raising_stops_in_battle_and_is_lost_with_the_province() {
    let mut world = line("0011");
    world.provinces[1].hub = 5;
    idle_factories(&mut world, &[0]);
    add_division(&mut world, 0, 1, None);
    add_division(&mut world, 1, 2, None);
    let mut g = fill(world);
    g.order(vec![raise(1, None, 1)]);
    let progress = |g: &Game| match jobs(g)[..] {
        [Job::Raise { progress, .. }] => progress / PRODUCT,
        _ => panic!("창설이다"),
    };
    assert_eq!(progress(&g), 100);
    g.break_in(2, 1);
    g.step();
    assert_eq!(progress(&g), 100);
    assert_eq!(give(&mut g, 0, &[raise(1, None, 1)]), [RejectReason::NoHub]);
    let invader = g.state.divisions.remove(1);
    g.step();
    assert_eq!(progress(&g), 200);
    g.state.divisions = vec![invader];
    g.step();
    assert_eq!(g.state.controller(p(1)), Some(side(1)));
    assert!(g.state.factions.iter().all(|f| f.works.is_empty()));
}

/// 취소하면 진행량이 사라지고 돌려받지 못한다.
#[test]
fn cancelling_a_division_loses_what_was_spent() {
    let mut g = rich("0001");
    g.order(vec![raise(0, None, 1)]);
    g.order(vec![cancel(1)]);
    assert!(jobs(&g).is_empty());
    assert_eq!(g.stock(0), 15_000 - 100);
    g.order(vec![raise(0, None, 1)]);
    assert_eq!(g.state.factions[0].mustered, 100 * PRODUCT);
    assert_eq!(g.state.factions[0].works[0].id, WorkId(2));
}

/// 자기 허브에서만, 있는 자기 군단으로만 만든다.
#[test]
fn raising_orders_are_checked() {
    let mut world = line("0001");
    world.provinces[0].hub = 1;
    world.provinces[3].hub = 1;
    add_army(&mut world, 0, "A");
    let theirs = add_army(&mut world, 1, "B");
    let mut g = Game::new(world);
    let unknown = Order::Raise {
        at: p(0),
        unit_type: UnitTypeId(9),
        army: None,
        count: 1,
        by: None,
    };
    let cases = [
        (raise(1, None, 1), RejectReason::NoHub),
        (raise(3, None, 1), RejectReason::NoHub),
        (raise(99, None, 1), RejectReason::NoHub),
        (raise(0, Some(theirs), 1), RejectReason::NotYourArmy),
        (raise(0, None, 0), RejectReason::Malformed),
        (raise(0, None, 21), RejectReason::Malformed),
        (unknown, RejectReason::Malformed),
    ];
    for (order, reason) in cases {
        let given = give(&mut g, 0, std::slice::from_ref(&order));
        assert_eq!(given, [reason], "{order:?}");
    }
}

/// 멈춰 둔 동안 받은 명령은 앞의 것까지 적용한 뒤에 대고 검사한다. 일의 한도도 함께 센다.
#[test]
fn orders_are_checked_after_those_still_pending() {
    let g = rich("0001");
    let command = |faction: usize, order| Command {
        faction: side(faction),
        order,
    };
    let check = |pending: &[Command], order: &Command| {
        g.engine.validate_pending(&g.state, order, pending.iter())
    };
    let first = command(0, raise(0, None, 1));
    let pause = command(0, pause(1, true));
    assert_eq!(check(&[], &pause), Err(RejectReason::UnknownWork));
    assert_eq!(check(std::slice::from_ref(&first), &pause), Ok(()));
    let stop = command(0, cancel(1));
    let cancelled = [first.clone(), stop];
    assert_eq!(check(&cancelled, &pause), Err(RejectReason::UnknownWork));
    // 다른 진영의 명령은 세지 않는다.
    let theirs = command(1, cancel(1));
    assert_eq!(check(&[theirs, first.clone()], &pause), Ok(()));

    let full: Vec<_> = (0..MAX_WORKS / 20)
        .map(|_| command(0, raise(0, None, 20)))
        .collect();
    assert_eq!(check(&full[1..], &first), Ok(()));
    assert_eq!(check(&full, &first), Err(RejectReason::WorksFull));
}

// ---- 지켜야 할 것

/// 짓고, 만들고, 철거하고, 멈추고, 보내고, 싸우는 무작위 판. 틱마다 생산품이 맞고, 상태가 세계에
/// 맞고, 인코딩을 왕복한다(`give`가 앞의 둘을 본다). 끝난 상태의 해시는 고정해 두어, 어느
/// 플랫폼에서나 같은 판이 되는지 본다. 규칙이나 인코딩을 일부러 바꿨으면 실패가 보여 주는 값으로
/// 고친다.
#[test]
fn random_economies_hold_together() {
    let mut finished = [0; 4];
    let mut ends = Vec::new();
    for seed in 1..=6 {
        let mut rng = SplitMix64::new(seed);
        let mut roll = |n: usize| usize::try_from(rng.below(u64::try_from(n).unwrap())).unwrap();
        let mut world = grid(9, 6, 2, 8);
        for unit in &mut world.unit_types {
            unit.raise_cost = 900 * PRODUCT;
        }
        let economy = &mut world.rules.economy;
        for rules in [
            &mut economy.factory_build,
            &mut economy.hub_build,
            &mut economy.rail_build,
        ] {
            rules.cost.fill(200 * PRODUCT);
        }
        // 허브가 작아지며 재고가 사라지면 보존을 볼 수 없다. 허브는 철거하지 않는다.
        economy.demolish_ticks = 5;
        let mut script = sim::testkit::Script::new(&world, seed);
        let mut g = fill(world);
        let given = g.state.divisions.len();
        let sum = |s: &State| {
            let provinces = s.provinces.iter();
            let levels: u64 = provinces.map(|p| u64::from(p.factory + p.hub)).sum();
            let rails: u64 = s.rails.iter().map(|r| u64::from(r.level)).sum();
            (levels, rails)
        };
        for _ in 0..400 {
            let f = roll(2);
            let at = roll(54);
            let works = g.state.factions[f].works.clone();
            let some_work = works.get(roll(works.len().max(1))).map(|w| w.id);
            let level = u8::try_from(roll(5) + 1).unwrap();
            let order = match (roll(14), some_work) {
                (0..=2, _) => build(Build::Factory, &[at, roll(54)], level),
                (3, _) => build(Build::Hub, &[at], level),
                (4..=6, _) => rail(&[at, at + 1, (at + 10) % 54], level),
                (7 | 8, _) => raise(at, None, 1),
                (9, Some(WorkId(id))) => pause(id, roll(2) == 0),
                (10, Some(WorkId(id))) => cancel(id),
                (11, _) => demolish(Build::Factory, &[at]),
                (12, _) => demolish_rail(&[at, (at + 1) % 54]),
                _ => continue,
            };
            let before = sum(&g.state);
            give(&mut g, f, &[order]);
            let mover = g.state.divisions.get(roll(g.state.divisions.len().max(1)));
            let mut commands = script.sends(g.engine.world(), &g.state, 5);
            if let Some(d) = mover {
                let (faction, division) = (d.faction, d.id);
                let order = order_to(g.engine.world(), &g.state, division, p(roll(54)));
                commands.extend(order.map(|order| Command { faction, order }));
            }
            g.give(&commands);
            let after = sum(&g.state);
            finished[0] += u64::from(after.0 > before.0);
            finished[1] += u64::from(after.1 > before.1);
            finished[2] += u64::from(after.0 < before.0 || after.1 < before.1);
            let bytes = g.state.to_bytes();
            assert_eq!(State::decode(&bytes).unwrap(), g.state);
        }
        let raised = |d: &&sim::Division| d.id.0 > u32::try_from(given).unwrap();
        finished[3] += u64::try_from(g.state.divisions.iter().filter(raised).count()).unwrap();
        ends.push(g.state.hash().to_string()[..8].to_owned());
    }
    let expected = [
        "fd5e491b", "e1d3c7d5", "cd51855f", "0e32804b", "76dc3d62", "4974ae1d",
    ];
    assert!(finished.iter().all(|&n| n > 10), "{finished:?}");
    assert_eq!(ends, expected);
}

/// 한 틱에 적을 수 있는 곳의 합에 한도가 있다. 거부된 명령의 것도 세고, 틱이 지나면 다시 센다.
#[test]
fn the_sites_of_a_tick_are_limited_refused_or_not() {
    let mut g = Game::new(grid(100, 10, 2, 1));
    let ours = (0..1000)
        .filter(|p| p % 100 < 50)
        .map(ProvinceId::from_index);
    let sites: Vec<_> = ours.clone().take(MAX_WORKS).collect();
    let build = |facility, level| Command {
        faction: side(0),
        order: Order::Build {
            facility,
            provinces: sites.clone(),
            level,
            by: None,
        },
    };
    let mut planned = sim::Planned::default();
    let mut plan = |order: &Command| g.engine.plan(&g.state, order, &mut planned);
    assert_eq!(plan(&build(Build::Factory, 1)), Ok(()));
    // 한도까지 벌였으므로 다른 것은 더 시작하지 못한다. 그래도 적은 만큼은 센다.
    assert_eq!(plan(&build(Build::Hub, 3)), Err(RejectReason::WorksFull));
    assert_eq!(
        plan(&build(Build::Factory, 2)),
        Err(RejectReason::QueueFull)
    );
    let mut planned = sim::Planned::default();
    let next = g
        .engine
        .plan(&g.state, &build(Build::Factory, 2), &mut planned);
    assert_eq!(next, Ok(()));
    // 하나에 적는 수와 레벨 0도 막는다.
    let mut many = sites.clone();
    many.extend(ours.skip(MAX_WORKS).take(1));
    for (provinces, level) in [(many, 1), (sites.clone(), 0)] {
        let facility = Build::Factory;
        let order = Order::Build {
            facility,
            provinces,
            level,
            by: None,
        };
        assert_eq!(give(&mut g, 0, &[order]), [RejectReason::Malformed]);
    }
}

/// 가리킨 군단 때문에 거부된 창설도 적은 곳으로 센다. 무엇으로 거부됐는가에 따라 한도가 달라지지 않는다.
#[test]
fn a_raise_refused_for_its_corps_still_counts_its_site() {
    let mut world = grid(100, 10, 2, 1);
    let corps = add_army(&mut world, 0, "A");
    let g = Game::new(world);
    let plan = |order: Order, planned: &mut sim::Planned| {
        let faction = side(0);
        let command = Command { faction, order };
        g.engine.plan(&g.state, &command, planned)
    };
    let sites: Vec<_> = (0..1000)
        .filter(|p| p % 100 < 50)
        .take(333)
        .map(ProvinceId::from_index)
        .collect();
    // 같은 333곳의 목표를 세 번 고쳐, 한도에서 하나 모자라게 적어 둔다. 해체는 적는 곳이 없는 명령이다.
    let nearly_full = |dissolved: bool| {
        let mut planned = sim::Planned::default();
        for level in 1..=3 {
            let order = Order::Build {
                facility: Build::Factory,
                provinces: sites.clone(),
                level,
                by: None,
            };
            assert_eq!(plan(order, &mut planned), Ok(()));
        }
        if dissolved {
            let army = corps.since(0);
            assert_eq!(plan(Order::DissolveCorps { army }, &mut planned), Ok(()));
        }
        planned
    };
    let last = || raise(0, None, 1);
    assert_eq!(plan(last(), &mut nearly_full(true)), Ok(()));

    let unknown = raise(0, Some(ArmyId(999)), 1);
    let stale = Order::Raise {
        at: p(0),
        unit_type: UnitTypeId(0),
        army: Some(corps.since(7)),
        count: 1,
        by: None,
    };
    let cases = [
        // 허브가 없는 칸: 군단과 상관없이 거부되는 것과 견준다.
        (raise(1, None, 1), true, RejectReason::NoHub),
        // 같은 틱에 먼저 해체한 군단, 있던 적이 없는 군단, 만든 틱이 다른 군단.
        (raise(0, Some(corps), 1), true, RejectReason::NotYourArmy),
        (unknown, false, RejectReason::NotYourArmy),
        (stale, false, RejectReason::Stale),
    ];
    for (refused, dissolved, reason) in cases {
        let mut planned = nearly_full(dissolved);
        // 한도 안에서는 거부 사유가 그대로다.
        let checked = plan(refused.clone(), &mut planned);
        assert_eq!(checked, Err(reason), "{refused:?}");
        let full = Err(RejectReason::QueueFull);
        assert_eq!(plan(last(), &mut planned), full, "{refused:?}");
    }
    // 틱이 지나면 다시 센다.
    assert_eq!(plan(last(), &mut sim::Planned::default()), Ok(()));
}

/// 한 곳씩 시키는 것과 한꺼번에 시키는 것은 같다. 적힌 곳이 많을 때만 일을 찾는 표를 만든다.
#[test]
fn one_at_a_time_is_the_same_as_all_at_once() {
    let all: Vec<usize> = (1..60).collect();
    let after = |each: usize| {
        let mut g = rich(&format!("{}1", "0".repeat(60)));
        let mut order = |make: &dyn Fn(&[usize]) -> Order| {
            let orders: Vec<_> = all.chunks(each).map(make).collect();
            assert_eq!(give(&mut g, 0, &orders), []);
            jobs(&g)
        };
        vec![
            order(&|at| build(Build::Factory, at, 2)),
            order(&|at| build(Build::Factory, at, 3)), // 목표만 바뀐다
            order(&|at| build(Build::Hub, at, 5)),
        ]
    };
    let once = after(59);
    assert_eq!((once[1].len(), once[2].len()), (59, 118));
    assert_eq!(after(1), once);
}

// ---- 누가 시켰고 누가 멈췄는가

/// 자동 생산 목록이 낸 명령으로 만든다.
fn by_list(mut order: Order, mark: u32) -> Order {
    match &mut order {
        Order::Build { by, .. }
        | Order::BuildRail { by, .. }
        | Order::Raise { by, .. }
        | Order::PauseWorks { by, .. }
        | Order::CancelWorks { by, .. } => {
            let aim = [Some(ProvinceId(mark)), None];
            *by = Some(ByList { mark, aim });
        }
        other => panic!("목록이 내지 않는 명령이다: {other:?}"),
    }
    order
}

/// 일 하나: 시킨 줄, 손댔는가, 멈춤.
fn origin(g: &Game, work: u32) -> (Option<u32>, bool, Hold) {
    let mut works = g.state.factions[0].works.iter();
    let work = works.find(|w| w.id == WorkId(work)).unwrap();
    (work.by.map(|by| by.mark), work.touched, work.hold)
}

/// 목록이 낸 명령이 만든 일에는 표지가 그대로 남고, 손으로 낸 것에는 없다. 똑같은 둘이 한 틱에 와도 가려진다.
#[test]
fn a_work_remembers_whether_the_list_ordered_it() {
    let mut g = rich("0001");
    let same = raise(0, None, 1);
    g.order(vec![
        by_list(same.clone(), 9),
        same,
        by_list(rail(&[1, 2], 1), 5),
    ]);
    let works = &g.state.factions[0].works;
    let aim = [Some(p(9)), None];
    assert_eq!(works[0].by, Some(ByList { mark: 9, aim }));
    assert_eq!(works[1].by, None);
    assert_eq!(works[2].by.unwrap().mark, 5);
    assert!(works.iter().all(|w| !w.touched && w.hold == Hold::None));
}

/// 멈추고 잇는 모든 짝. 플레이어가 정한 것은 목록이 바꾸지 않는다.
#[test]
fn the_list_does_not_undo_what_the_player_held_or_let_go() {
    use Hold::{ByHand, LetGo, None as Free};
    // (먼저 낸 것들, 그다음의 멈춤). 낸 것은 (목록의 것인가, 멈추는가)다.
    let (hand, list) = (false, true);
    let cases: [(&[(bool, bool)], Hold); 10] = [
        (&[], Free),
        (&[(list, true)], Hold::ByList(2)),
        (&[(list, true), (list, false)], Free),
        (&[(list, false)], Free),
        (&[(hand, true)], ByHand),
        (&[(hand, true), (list, false)], ByHand),
        (&[(hand, true), (list, true)], ByHand),
        (&[(list, true), (hand, true), (list, false)], ByHand),
        (&[(list, true), (hand, false), (list, true)], LetGo),
        (&[(hand, false), (list, true)], LetGo),
    ];
    for ordered_by_list in [false, true] {
        for (steps, hold) in cases {
            let mut g = rich("0001");
            let order = raise(0, None, 1);
            g.order(vec![if ordered_by_list {
                by_list(order, 9)
            } else {
                order
            }]);
            for &(by, paused) in steps {
                let order = pause(1, paused);
                g.order(vec![if by { by_list(order, 2) } else { order }]);
            }
            let touched = steps.iter().any(|s| s.0 == hand);
            let line = ordered_by_list.then_some(9);
            assert_eq!(origin(&g, 1), (line, touched, hold), "{steps:?}");
            let paused = matches!(hold, ByHand | Hold::ByList(_));
            assert_eq!(received(&g)[0] == 0, paused, "{steps:?}");
        }
    }
}

/// 목록은 손으로 시킨 일과 손댄 일을 거두지 못한다. 제 일은 거둔다. 손으로는 무엇이든 거둔다.
#[test]
fn the_list_takes_back_only_what_is_still_its_own() {
    let mut g = rich("0001");
    let raise = || raise(0, None, 1);
    g.order(vec![raise(), by_list(raise(), 9), by_list(raise(), 9)]);
    g.order(vec![pause(3, false)]);
    let all = |by| Order::CancelWorks {
        works: [1, 2, 3].map(WorkId).into(),
        by,
    };
    g.order(vec![by_list(all(None), 9)]);
    let left = |g: &Game| -> Vec<u32> {
        let works = g.state.factions[0].works.iter();
        works.map(|w| w.id.0).collect()
    };
    assert_eq!(left(&g), [1, 3]);
    g.order(vec![all(None)]);
    assert_eq!(left(&g), []);
}

/// 목록이 짓게 한 것은 손의 일과 손댄 일의 목표를 바꾸지 못하고, 철거를 거두지 못한다. 할 것이 없으면 거부된다.
#[test]
fn the_list_does_not_build_over_what_the_player_wants_there() {
    let mut g = rich("0001");
    g.order(vec![factory(0, 2)]);
    let raised = |level| by_list(factory(0, level), 8);
    assert_eq!(give(&mut g, 0, &[raised(5)]), [RejectReason::MaxLevel]);
    assert_eq!(jobs(&g), [Job::Factory { at: p(0), level: 2 }]);

    // 제 일의 목표는 올린다. 플레이어가 올리면 그때부터 플레이어의 것이고, 처음의 표지는 남는다.
    let mut g = rich("0001");
    g.order(vec![raised(2)]);
    g.order(vec![raised(3)]);
    assert_eq!(origin(&g, 1), (Some(8), false, Hold::None));
    g.order(vec![factory(0, 3)]); // 바뀌는 것이 없으면 손댄 것이 아니다
    assert_eq!(origin(&g, 1), (Some(8), false, Hold::None));
    g.order(vec![factory(0, 4)]);
    assert_eq!(origin(&g, 1), (Some(8), true, Hold::None));
    assert_eq!(give(&mut g, 0, &[raised(5)]), [RejectReason::MaxLevel]);
    assert_eq!(jobs(&g), [Job::Factory { at: p(0), level: 4 }]);

    // 철거하는 것을 도로 짓지 않는다. 함께 적은 다른 칸에는 짓는다.
    let mut world = line("0001");
    world.provinces[1].factory = 1;
    world.provinces[0].hub = 5;
    let mut g = fill(world);
    g.order(vec![demolish(Build::Factory, &[1])]);
    g.order(vec![by_list(build(Build::Factory, &[1, 2], 2), 8)]);
    assert!(matches!(jobs(&g)[0], Job::Demolish { .. }));
    assert_eq!(jobs(&g)[1..], [Job::Factory { at: p(2), level: 2 }]);
    g.order(vec![build(Build::Factory, &[1], 2)]);
    assert!(!jobs(&g).iter().any(|j| matches!(j, Job::Demolish { .. })));
}
