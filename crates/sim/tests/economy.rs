//! 생산품의 흐름(docs/economy.md): 칸의 재고, 만들기, 쓰는 차례, 회복, 점수. 보내기는 sends.rs가,
//! 짓고 만들고 철거하는 일은 works.rs가 본다.
#![allow(clippy::unwrap_used)]

mod common;

use common::{Game, line, p, side};
use sim::testkit::{Script, add_division, grid, mixed_grid};
use sim::{Command, Order, PRODUCT, State};

// ---- 만들기

/// 생산 시설은 제 칸에 쌓는다. 양은 레벨을 따른다. 허브가 없어도, 다른 칸에 허브가 있어도 같다.
#[test]
fn a_factory_piles_up_where_it_stands() {
    for level in [1u8, 2, 10] {
        let mut world = line("0001");
        world.provinces[0].hub = 5;
        world.provinces[2].factory = level;
        let mut g = Game::new(world);
        g.step();
        let made = 3 * i64::from(level);
        assert_eq!((g.stock(2), g.stock(0)), (made, 0));
        assert_eq!(g.made(0), made);
    }
}

/// 칸이 가득 차면 멈춘다. 만들지 못한 만큼이 버린 양이다. 허브가 있는 칸은 레벨만큼 더 쌓는다.
#[test]
fn a_full_province_stops_its_factory() {
    for (hub, storage) in [(0, 500), (1, 3000), (2, 6000)] {
        let mut world = line("01");
        world.provinces[0].hub = hub;
        world.provinces[0].factory = 4;
        let mut g = Game::new(world);
        g.set_stock(0, storage - 5);
        g.step();
        let book = &g.state.factions[0];
        assert_eq!((book.made, book.wasted), (5 * PRODUCT, 7 * PRODUCT));
        assert_eq!(g.stock(0), storage);
        g.step();
        assert_eq!((g.made(0), g.stock(0)), (0, storage));
        assert_eq!(g.state.factions[0].potential, 12 * PRODUCT);
    }
}

/// 싸움이 나면 그 칸의 생산만 멈추고, 끝나면 바로 돌아온다. 걸어오는 것만으로는 멈추지 않는다.
#[test]
fn a_battle_stops_the_factory_and_an_approach_does_not() {
    let mut world = line("0011");
    world.provinces[1].factory = 1;
    world.provinces[2].factory = 2;
    add_division(&mut world, 0, 1, None);
    add_division(&mut world, 1, 2, None);
    let mut g = Game::new(world);
    g.order(vec![g.march(1, &[2])]);
    while g.d(1).entry.is_none() {
        assert_eq!((g.made(0), g.made(1)), (3, 6));
        g.step();
    }
    assert_eq!((g.made(0), g.made(1)), (3, 0), "들어온 틱부터 멈춘다");
    g.state.divisions.remove(0);
    g.step();
    assert_eq!(g.made(1), 6, "끝나면 바로 돌아온다");
}

/// 처음 재고는 시나리오의 비율이고, 허브에만 있다.
#[test]
fn the_scenario_fills_the_hubs_only() {
    let mut world = line("001");
    world.provinces[0].hub = 2;
    world.initial_stock = 250;
    let g = Game::new(world);
    assert_eq!((g.stock(0), g.stock(1)), (1500, 0));
}

// ---- 쓰기

/// 사단은 선 칸의 재고로만 채운다. 옆 칸에 아무리 많아도 오지 않는다. 채운 만큼만 줄어든다.
#[test]
fn a_division_takes_from_the_province_it_is_in() {
    let mut world = line("0001");
    world.provinces[0].hub = 1;
    add_division(&mut world, 0, 1, None);
    let mut g = Game::new(world);
    g.set_stock(0, 1000);
    g.hurt(1, 150);
    g.step();
    assert_eq!((g.d(1).strength, g.stock(0)), (9_850, 1000));
    g.set_stock(1, 100);
    g.step();
    assert_eq!((g.d(1).strength, g.stock(1)), (9_950, 0));
    assert_eq!(g.d(1).received, 100 * PRODUCT);
    g.set_stock(1, 400);
    g.step();
    assert_eq!((g.d(1).strength, g.stock(1)), (10_000, 350));
    g.step();
    assert_eq!(
        (g.d(1).received, g.stock(1)),
        (0, 350),
        "서 있는 데는 들지 않는다"
    );
}

/// 모자라면 잃은 만큼에 비례해 나눈다. 번호가 작다고 먼저 받지 않는다.
#[test]
fn divisions_share_what_is_not_enough_by_their_losses() {
    let mut world = line("01");
    for _ in 0..3 {
        add_division(&mut world, 0, 0, None);
    }
    let mut g = Game::new(world);
    for (id, lost) in [(1, 300), (2, 600), (3, 0)] {
        g.hurt(id, lost);
    }
    g.set_stock(0, 90);
    g.step();
    let healed = [1, 2, 3].map(|id| g.d(id).received / PRODUCT);
    assert_eq!(healed, [30, 60, 0]);
    assert_eq!(g.stock(0), 0);
}

/// 병력 1을 채우는 값이 1이 아니면 그만큼 더 들고, 모자라면 그만큼 덜 채운다. 자투리는 칸에 남는다.
#[test]
fn strength_costs_what_the_rules_say() {
    let mut world = line("01");
    world.rules.economy.repair_cost = 2500;
    add_division(&mut world, 0, 0, None);
    let healed = |stock: i64, lost: i32| {
        let mut g = Game::new(world.clone());
        g.set_stock(0, stock);
        g.hurt(1, lost);
        g.step();
        let book = g.state.factions[0].repaired;
        (
            g.d(1).strength - (10_000 - lost),
            book,
            g.state.provinces[0].stock,
        )
    };
    assert_eq!(healed(400, 40), (40, 100 * PRODUCT, 300 * PRODUCT));
    assert_eq!(healed(99, 40), (39, 97_500, 1500));
}

/// 지키는 사단은 싸우면서도 그 칸의 재고로 채우고, 채운 다음에 싸운다. 들어가 싸우는 쪽은 받지 못한다.
#[test]
fn the_defender_heals_from_its_province_and_the_attacker_gets_nothing() {
    let fight = |stock: i64, lost: i32| {
        let mut world = line("0011");
        world.provinces[0].hub = 5;
        add_division(&mut world, 0, 1, None);
        add_division(&mut world, 1, 2, None);
        let mut g = Game::new(world);
        g.set_stock(1, 500);
        g.set_stock(2, stock);
        g.hurt(1, 100);
        g.hurt(2, lost);
        g.break_in(1, 2);
        g.step();
        g
    };
    let (healed, fresh, hurt) = (fight(500, 400), fight(500, 0), fight(0, 400));
    let blow = |g: &Game| 1000 - g.d(1).org;
    assert_eq!(blow(&healed), blow(&fresh), "채운 다음에 친다");
    assert!(blow(&hurt) < blow(&fresh));
    assert_eq!(healed.state.factions[1].repaired, 400 * PRODUCT);
    for g in [&healed, &fresh, &hurt] {
        assert_eq!(g.d(1).received, 0, "적의 칸에서는 받지 못한다");
        assert_eq!(g.stock(1), 500, "떠나온 칸의 것도 쓰지 못한다");
    }
}

/// 적의 칸을 지나 물러나는 동안에는 받지 못하고, 아군 칸에 닿으면 채운다.
#[test]
fn a_retreat_through_enemy_land_gets_nothing() {
    let mut world = line("0011");
    add_division(&mut world, 0, 1, None);
    add_division(&mut world, 1, 2, None);
    let mut g = Game::new(world);
    g.set_stock(1, 500);
    g.set_stock(2, 500);
    g.hurt(1, 100);
    let d = &mut g.state.divisions[0];
    (d.location, d.retreating, d.org) = (p(2), true, 0);
    d.path.push_back(p(1));
    g.step();
    while g.d(1).retreating {
        assert_eq!(g.d(1).strength, 9_900);
        g.step();
    }
    assert_eq!(g.d(1).strength, 10_000);
}

// ---- 조직력

/// 선 칸에 재고가 있으면 온전한 빠르기로 돌아오며 조금 쓰고, 없으면 4분의 1로 돌아오며 쓰지 않는다.
#[test]
fn organization_comes_back_fully_only_where_there_are_products() {
    let mut world = line("01");
    add_division(&mut world, 0, 0, None);
    let run = |stock: i64, ticks: usize| {
        let mut g = Game::new(world.clone());
        g.state.divisions[0].org = 300;
        g.set_stock(0, stock);
        for _ in 0..ticks {
            g.step();
        }
        (g.d(1).org, g.state.provinces[0].stock)
    };
    assert_eq!(run(100, 1), (310, 98 * PRODUCT), "10을 되찾는 데 2가 든다");
    assert_eq!(run(100, 40), (700, 20 * PRODUCT));
    assert_eq!(run(0, 40), (400, 0), "한 틱에 2.5씩이라 네 틱에 10이다");
    let mut g = Game::new(world.clone());
    g.set_stock(0, 100);
    g.step();
    assert_eq!(g.stock(0), 100, "다 찬 사단은 쓰지 않는다");
}

/// 그 칸에서 쉬는 사단 모두의 몫이 있어야 한다. 모자라면 모두 느리다: 번호가 작은 사단만 빨라지지 않는다.
#[test]
fn a_province_supplies_the_rest_of_all_its_divisions_or_of_none() {
    let mut world = line("01");
    for _ in 0..3 {
        add_division(&mut world, 0, 0, None);
    }
    let orgs = |stock: i64| {
        let mut g = Game::new(world.clone());
        for d in &mut g.state.divisions {
            d.org = 300;
        }
        g.state.tick = 3; // 다음 틱에 느린 쪽의 몫이 3이다(2.5씩, 네 틱에 10)
        g.set_stock(0, stock);
        g.step();
        ([1, 2, 3].map(|id| g.d(id).org), g.stock(0))
    };
    assert_eq!(orgs(6), ([310; 3], 0));
    assert_eq!(orgs(5), ([303; 3], 5));
}

/// 병력이 먼저다. 병력을 채우고 남은 것이 있어야 조직력이 온전히 돌아온다.
#[test]
fn strength_is_served_before_organization() {
    let mut world = line("01");
    add_division(&mut world, 0, 0, None);
    let mut g = Game::new(world);
    g.hurt(1, 50);
    g.state.divisions[0].org = 300;
    g.state.tick = 3;
    g.set_stock(0, 50);
    g.step();
    assert_eq!((g.d(1).strength, g.d(1).org), (10_000, 303));
}

/// 포위돼도 저절로 줄지 않는다. 쌓인 것을 다 쓰면 병력은 그대로이고 조직력은 느리게 돌아온다.
#[test]
fn isolation_takes_nothing_away() {
    let mut world = line("101");
    add_division(&mut world, 0, 1, None);
    let mut g = Game::new(world);
    g.hurt(1, 1000);
    g.state.divisions[0].org = 100;
    g.set_stock(1, 300);
    g.step();
    assert_eq!((g.d(1).strength, g.stock(1)), (9_300, 0));
    for _ in 0..40 {
        g.step();
    }
    assert_eq!(g.d(1).strength, 9_300);
    assert!((200..=205).contains(&g.d(1).org), "{}", g.d(1).org);
}

/// 전투력에 재고는 들지 않는다: 병력이 같으면 똑같이 친다.
#[test]
fn an_empty_province_does_not_weaken_the_blow() {
    let blow = |stock: i64| {
        let mut world = line("0011");
        add_division(&mut world, 0, 1, None);
        add_division(&mut world, 1, 2, None);
        let mut g = Game::new(world);
        g.set_stock(2, stock);
        g.break_in(1, 2);
        g.step();
        g.d(1).org
    };
    assert_eq!(blow(500), blow(0));
}

// ---- 빼앗기

/// 빼앗은 칸의 재고는 새 주인이 쓴다.
#[test]
fn the_stock_of_a_taken_province_feeds_its_new_owner() {
    let mut world = line("0011");
    add_division(&mut world, 1, 2, None);
    let mut g = Game::new(world);
    g.set_stock(1, 400);
    g.hurt(1, 300);
    g.order(vec![g.march(1, &[1])]);
    while g.state.controller(p(1)) != Some(side(1)) {
        assert_eq!(g.stock(1), 400);
        g.step();
    }
    assert_eq!(g.d(1).strength, 10_000, "들어선 틱에 그 칸의 것으로 채운다");
    assert_eq!(g.stock(1), 100);
}

// ---- 점수

/// 가진 시설을 모두 센다: 교전 중이거나 칸이 가득 차 멈춘 시설도 든다. 빼앗은 것은 새 주인의 것이다.
#[test]
fn the_score_counts_the_factories_that_are_held() {
    let mut world = line("00011");
    for (at, level) in [(0, 1), (1, 2), (2, 4), (3, 1)] {
        world.provinces[at].factory = level;
    }
    add_division(&mut world, 1, 3, None);
    add_division(&mut world, 0, 2, None);
    let mut g = Game::new(world);
    let score = |g: &Game| {
        g.state
            .output(g.engine.world())
            .iter()
            .map(|s| s / PRODUCT)
            .collect::<Vec<_>>()
    };
    assert_eq!(score(&g), [21, 3]);
    g.set_stock(1, 500);
    assert_eq!(score(&g), [21, 3], "가득 찬 칸도 센다");
    g.break_in(1, 2);
    assert_eq!(score(&g), [21, 3], "싸우는 칸도 센다");
    g.state.divisions.clear();
    g.state.provinces[2].controller = Some(side(1));
    assert_eq!(score(&g), [9, 15]);
}

// ---- 무작위 판

/// 무작위 판에서 생산품이 생기거나 사라지지 않고, 상태가 늘 규칙 안에 있다. 보내기도 무작위로 건다.
#[test]
fn random_matches_never_create_or_lose_products() {
    for (world, seed) in [
        (grid(12, 8, 3, 20), 1),
        (grid(12, 8, 2, 30), 2),
        (mixed_grid(), 3),
    ] {
        let mut script = Script::new(&world, seed);
        let mut g = Game::new(world.clone());
        let (mut repaired, mut moved, mut slow) = (0, 0, 0);
        for _ in 0..600 {
            let mut commands = script.commands(&world, &g.state, 40);
            commands.extend(script.sends(&world, &g.state, 8));
            g.give(&commands);
            repaired += g.state.factions.iter().map(|f| f.repaired).sum::<i64>();
            let sends = |s: &State| {
                s.sends
                    .iter()
                    .flat_map(|s| s.list.clone())
                    .collect::<Vec<_>>()
            };
            let now = sends(&g.state);
            moved += now.iter().map(|s| s.moved).sum::<i64>();
            slow += now.iter().filter(|s| s.moved == 0).count();
        }
        assert!(repaired > 0 && moved > 0 && slow > 0, "볼 것이 있는 판이다");
    }
}

/// 명령의 자리표: 무작위 판이 내는 명령에 이동이 아닌 것도 있다.
#[test]
fn the_random_script_sends_products() {
    let world = grid(12, 8, 3, 20);
    let state = Game::new(world.clone()).state;
    let sends: Vec<Command> = Script::new(&world, 1).sends(&world, &state, 50);
    assert!(sends.len() > 5);
    let ships = |c: &Command| matches!(c.order, Order::Send { .. } | Order::CancelSends { .. });
    assert!(sends.iter().all(ships));
}
