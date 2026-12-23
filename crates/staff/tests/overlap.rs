//! 같은 국경을 맡은 전선들은 서로 비켜 선다(operations.md §4, 이슈 #66의 "더함").
#![allow(clippy::unwrap_used)]
mod common;

use std::collections::{BTreeMap, BTreeSet};

use common::table::{Command, Engine, State};
use common::worlds::scenario;
use sim::testkit::{add_army, add_division, grid};
use sim::{ArmyId, DivisionId, FactionId, ProvinceId, World};
use staff::{Army, Assignment, Mission, Order, Task};

fn p(index: usize) -> ProvinceId {
    ProvinceId::from_index(index)
}

struct Game {
    us: FactionId,
    engine: Engine,
    state: State,
}

impl Game {
    fn new(world: World, us: FactionId) -> Self {
        let mut engine = Engine::new(world);
        let state = engine.initial_state(1);
        Self { us, engine, state }
    }

    /// `corps`마다 사단 몇을 둔 격자. 우리 땅은 왼쪽 반이고, 국경은 위아래로 선 줄 하나다. 적의 사단은 없다.
    fn grid(rows: usize, corps: &[&[usize]]) -> Self {
        let mut world = grid(6, rows, 2, 0);
        for at in corps {
            let army = add_army(&mut world, 0, "A");
            for &cell in *at {
                add_division(&mut world, 0, cell, Some(army));
            }
        }
        Self::new(world, FactionId::from_index(0))
    }

    /// 유럽의 한 나라. 다른 나라의 사단은 치운다: 적이 오지 않아야 자리만 본다.
    fn europe(country: &str) -> Self {
        let mut world = scenario("europe");
        let us = world.factions.iter().position(|f| f.key == country);
        let us = FactionId::from_index(us.unwrap());
        world.initial_divisions.retain(|d| d.faction == us);
        Self::new(world, us)
    }

    fn named(&self, name: &str) -> ProvinceId {
        let world = self.engine.world();
        let index = world.provinces.iter().position(|p| p.name == name);
        ProvinceId::from_index(index.unwrap())
    }

    fn step(&mut self, orders: Vec<Order>) {
        let faction = self.us;
        let commands = orders.into_iter().map(|order| Command { faction, order });
        let result = self
            .engine
            .step(&mut self.state, &commands.collect::<Vec<_>>());
        assert!(result.rejections.is_empty(), "{:?}", result.rejections);
    }

    /// 우리 군단의 번호.
    fn corps(&self) -> Vec<ArmyId> {
        let armies = self.state.armies.iter();
        let ours = armies.filter(|a| a.faction == self.us && !a.field && !a.dissolved);
        ours.map(|a| a.id).collect()
    }

    fn army(&self, id: ArmyId) -> &Army {
        self.state.armies.iter().find(|a| a.id == id).unwrap()
    }

    /// 전선을 맡기고 실행한다.
    fn hold(&mut self, army: ArmyId, point: ProvinceId) {
        let order_id = self.army(army).last_order_id + 1;
        let task = Task::Front(point);
        self.step(vec![
            Order::Queue {
                army,
                order_id,
                task,
            },
            Order::Start { army },
        ]);
    }

    fn cells(&self, army: ArmyId) -> BTreeSet<ProvinceId> {
        let Mission::Front { edges, .. } = &self.army(army).queue[0] else {
            panic!("{:?}", self.army(army).queue)
        };
        edges.iter().map(|e| e.0).collect()
    }

    /// 사단마다 맡은 칸.
    fn posts(&self) -> BTreeMap<DivisionId, ProvinceId> {
        let ours = self.state.divisions.iter().filter(|d| d.faction == self.us);
        let holding = ours.filter(|d| d.assignment == Assignment::Hold);
        holding.map(|d| (d.id, d.post.unwrap())).collect()
    }

    /// 칸마다 맡은 사단의 수. 맡은 사단이 없는 칸도 넣는다.
    fn crowds(&self) -> BTreeMap<ProvinceId, usize> {
        let mut crowds = BTreeMap::new();
        for id in self.corps() {
            if self.army(id).running {
                crowds.extend(self.cells(id).into_iter().map(|p| (p, 0)));
            }
        }
        for post in self.posts().into_values() {
            *crowds.entry(post).or_default() += 1;
        }
        crowds
    }
}

fn spread(crowds: &BTreeMap<ProvinceId, usize>) -> (usize, usize) {
    (
        *crowds.values().min().unwrap(),
        *crowds.values().max().unwrap(),
    )
}

/// 장면 1. 사단이 칸보다 많으면 빈 칸이 없고, 칸마다의 수가 하나 넘게 차이 나지 않는다.
#[test]
fn four_german_corps_on_one_border_leave_no_province_empty() {
    let mut game = Game::europe("germany");
    let corps = game.corps();
    let paris = game.named("파리");
    for &army in &corps[..4] {
        game.hold(army, paris);
    }
    let crowds = game.crowds();
    assert_eq!(game.posts().len(), 32);
    assert_eq!(crowds.len(), 14, "프랑스와의 국경은 열네 칸이다");
    let (least, most) = spread(&crowds);
    assert!(least >= 1 && most - least <= 1, "{crowds:?}");
    // 걷는 동안에도 자리를 바꾸지 않는다.
    let posts = game.posts();
    for _ in 0..60 {
        game.step(Vec::new());
    }
    assert_eq!(game.posts(), posts);
}

/// 장면 1의 다른 쪽과 장면 2. 사단이 칸보다 적으면 저마다 다른 칸에 서고, 넉넉하면 빈 칸이 없다.
#[test]
fn corps_that_hold_the_whole_border_leave_as_few_empty_as_they_can() {
    for (country, point, corps, cells, most) in [
        ("germany", "베를린", 4, 37, 1), // 사단 서른둘
        ("iberia", "마드리드", 2, 7, 3), // 사단 열여섯
    ] {
        let mut game = Game::europe(country);
        let point = game.named(point);
        for army in game.corps().into_iter().take(corps) {
            game.hold(army, point);
        }
        let crowds = game.crowds();
        let held = crowds.values().filter(|&&n| n > 0).count();
        assert_eq!(crowds.len(), cells, "{country}");
        assert_eq!(held, cells.min(8 * corps), "{country}");
        assert_eq!(spread(&crowds).1, most, "{country}");
    }
}

/// 장면 3. 한 군단은 이탈리아 본토의 국경 전체, 다른 군단은 프랑스와의 국경만 맡는다.
#[test]
fn corps_whose_fronts_overlap_in_part_make_way_there() {
    let mut game = Game::europe("italy");
    let (home, paris) = (game.named("로마"), game.named("파리"));
    let [first, second, _] = game.corps()[..] else {
        panic!("이탈리아에는 군단이 셋 있고, 셋째는 리비아에 있다")
    };
    game.hold(first, home);
    game.hold(second, paris);
    let (whole, part) = (game.cells(first), game.cells(second));
    assert!(part.is_subset(&whole) && part.len() < whole.len());
    let crowds = game.crowds();
    // 사단 열여섯이 열 칸에 선다.
    assert_eq!((crowds.len(), spread(&crowds)), (10, (1, 2)), "{crowds:?}");
}

/// 왼쪽 세 줄이 우리 땅이고, 국경(2, 8, 14, …) 너머의 위쪽 반과 아래쪽 반이 다른 두 나라인 격자.
fn divided(rows: usize) -> World {
    let mut world = grid(6, rows, 3, 0);
    for (cell, control) in world.initial_control.iter_mut().enumerate() {
        let owner = match (cell % 6, cell / 6) {
            (0..3, _) => 0,
            (_, row) if row < rows / 2 => 1,
            _ => 2,
        };
        *control = Some(FactionId::from_index(owner));
    }
    world
}

/// 좁은 칸만 맡은 군단이 넓은 국경을 맡은 군단과 겹쳤다. 넓은 쪽이 바깥으로 비켜야 빈 칸이 없다.
#[test]
fn the_corps_with_more_room_leaves_the_narrow_front_to_the_other() {
    let mut world = divided(6);
    let us = 0;
    let wide = add_army(&mut world, us, "A");
    let narrow = add_army(&mut world, us, "B");
    // 넓은 쪽이 좁은 쪽의 칸 바로 뒤에 서 있다.
    for (cell, army) in [
        (1, wide),
        (7, wide),
        (13, wide),
        (0, narrow),
        (6, narrow),
        (12, narrow),
    ] {
        add_division(&mut world, us, cell, Some(army));
    }
    let mut game = Game::new(world, FactionId::from_index(us));
    game.hold(wide, p(0));
    game.hold(narrow, p(3));
    assert_eq!(game.cells(narrow), [2, 8, 14].map(p).into());
    let crowds = game.crowds();
    assert_eq!((crowds.len(), spread(&crowds)), (6, (1, 1)), "{crowds:?}");
}

/// 먼저 선 사단들이 줄줄이 한 칸씩 비켜야 모두 설 수 있다. 겹친 사단을 빈 칸으로 바로 옮기는 것으로는
/// 풀리지 않는다.
#[test]
fn those_who_stand_make_way_one_after_another() {
    // 우리 칸 셋이 바다 사이로 나와 있고, 그 사이마다 적의 땅이 한 칸씩 있다. 위의 둘(9, 21)은 b의 전선,
    // 아래의 둘(21, 33)은 c의 전선, 맨 아래(33)는 d의 전선이기도 하다.
    const TOP: usize = 9;
    const MIDDLE: usize = 21;
    const BOTTOM: usize = 33;
    let mut world = grid(6, 7, 4, 0);
    let mut sea = world.terrains[0].clone();
    sea.passable = false;
    world.terrains.push(sea);
    for (cell, control) in world.initial_control.iter_mut().enumerate() {
        let owner = match (cell, cell % 6) {
            (15, _) => Some(1),
            (27, _) => Some(2),
            (39, _) => Some(3),
            (8 | TOP | 20 | MIDDLE | 32 | BOTTOM, _) | (_, 0 | 1) => Some(0),
            _ => None,
        };
        *control = owner.map(FactionId::from_index);
        if owner.is_none() {
            let province = &mut world.provinces[cell];
            province.terrain = sim::TerrainId(1);
            (province.hub, province.factory) = (0, 0);
        }
    }
    let [a, b, c] = ["A", "B", "C"].map(|name| add_army(&mut world, 0, name));
    for army in [a, b, c] {
        add_division(&mut world, 0, 0, Some(army));
    }
    let mut game = Game::new(world, FactionId::from_index(0));
    game.hold(a, p(27));
    game.hold(b, p(15));
    let of = |game: &Game| game.posts().into_values().collect::<Vec<_>>();
    assert_eq!(of(&game), [BOTTOM, MIDDLE].map(p));
    // 셋째는 맨 아래에만 설 수 있다. 다음에 통제권이 바뀔 때(전선과 먼 구석이어도) 셋을 함께 정하고,
    // 첫째가 가운데로, 둘째가 맨 위로 비킨다.
    game.hold(c, p(39));
    game.state.provinces[36].controller = Some(FactionId::from_index(1));
    game.step(Vec::new());
    assert_eq!(of(&game), [MIDDLE, TOP, BOTTOM].map(p));
}

/// 장면 4. 다른 군단의 사단이 죽거나, 걷거나, 새로 와도 자리를 옮기지 않는다.
#[test]
fn the_losses_and_marches_of_another_corps_move_nobody() {
    let mut game = Game::grid(12, &[&[0, 6, 12, 18], &[36, 42, 48, 54]]);
    let [a, b] = game.corps()[..] else {
        panic!("군단 둘을 만들었다")
    };
    game.hold(a, p(0));
    game.hold(b, p(0));
    for _ in 0..200 {
        game.step(Vec::new());
    }
    let standing = |d: &common::table::Division| d.post == Some(d.location);
    assert!(game.state.divisions.iter().all(standing));
    let of = |game: &Game, corps: ArmyId| -> BTreeMap<_, _> {
        let mine = |id: &DivisionId| {
            let d = game.state.divisions.iter().find(|d| d.id == *id).unwrap();
            d.army == Some(corps)
        };
        game.posts()
            .into_iter()
            .filter(|(id, _)| mine(id))
            .collect()
    };
    let before = of(&game, a);
    assert_eq!(game.posts().values().collect::<BTreeSet<_>>().len(), 8);
    // 하나가 걸어 나가고, 하나는 죽는다.
    let gone = *of(&game, b).keys().next().unwrap();
    game.step(vec![Order::Move {
        division: gone,
        destination: p(0),
    }]);
    assert_eq!(of(&game, a), before);
    let dead = *of(&game, b).keys().next().unwrap();
    game.state.divisions.retain(|d| d.id != dead);
    let others = of(&game, b);
    game.step(Vec::new());
    assert_eq!(of(&game, a), before);
    // 같은 군단의 남은 사단도 선 자리에 그대로 있다.
    for (id, post) in of(&game, b) {
        assert_eq!(others.get(&id), Some(&post));
    }
    // 걸어 나갔던 사단은 돌아와 빈 칸을 맡는다.
    game.step(vec![Order::Recall { division: gone }]);
    for _ in 0..40 {
        game.step(Vec::new());
    }
    assert_eq!(of(&game, a), before);
    assert_eq!(spread(&game.crowds()), (0, 1));
    assert!(game.posts().contains_key(&gone));
}

/// 함께 서 있던 전선 하나가 멈추면 남은 군단이 다시 고르게 선다.
#[test]
fn stopping_one_front_gives_its_provinces_back_to_the_other() {
    let mut game = Game::grid(4, &[&[0, 6, 12, 18], &[1, 7, 13, 19]]);
    let [a, b] = game.corps()[..] else {
        panic!("군단 둘을 만들었다")
    };
    game.hold(a, p(0));
    game.hold(b, p(0));
    assert_eq!(spread(&game.crowds()), (2, 2));
    game.step(vec![Order::Stop { army: a }]);
    assert_eq!(game.posts().len(), 4);
    assert_eq!(spread(&game.crowds()), (1, 1));
}

/// 장면 5. 야전군은 군단마다 구간을 나누고, 그 국경을 따로 맡은 군단과는 서로 비켜 선다.
#[test]
fn a_field_army_keeps_its_sectors_and_shares_with_a_corps_of_its_own() {
    // 국경 열두 칸. 야전군의 두 군단이 셋씩, 따로 맡은 군단이 여섯이다.
    let mut game = Game::grid(12, &[&[0, 6, 12], &[18, 24, 30], &[36, 42, 48, 54, 60, 66]]);
    let [a, b, alone] = game.corps()[..] else {
        panic!("군단 셋을 만들었다")
    };
    game.step(vec![Order::CreateField { army: a }]);
    let field = game.state.armies.iter().find(|x| x.field && !x.dissolved);
    let field = field.unwrap().id;
    game.step(vec![Order::AttachCorps {
        army: b,
        field: Some(field),
    }]);
    game.hold(field, p(0));
    let sectors = game.army(field).sectors.clone();
    let shares = |corps| sectors.iter().filter(|s| s.1 == corps).count();
    assert_eq!((shares(a), shares(b)), (6, 6));
    game.hold(alone, p(0));
    assert_eq!(game.army(field).sectors, sectors, "나눔은 그대로다");
    assert_eq!(spread(&game.crowds()), (1, 1));
    for d in game
        .state
        .divisions
        .iter()
        .filter(|d| d.army != Some(alone))
    {
        let sector = sectors.iter().find(|s| Some(s.0) == d.post).unwrap();
        assert_eq!(Some(sector.1), d.army, "사단은 제 군단의 구간에 선다");
    }
}

/// 사단이 모자라면 모두 한쪽에서 오더라도 국경을 고르게 나눠 선다.
#[test]
fn too_few_divisions_are_spread_along_the_whole_border() {
    let mut game = Game::grid(12, &[&[0, 1], &[0, 1]]);
    for army in game.corps() {
        game.hold(army, p(0));
    }
    // 국경은 열두 줄이고, 세 줄마다 하나씩 선다.
    let rows: BTreeSet<_> = game.posts().values().map(|p| p.index() / 6 / 3).collect();
    assert_eq!(rows, (0..4).collect());
}

/// 한 조직의 사단이 하나 죽으면, 어느 사단이든 남은 사단은 모두 제자리에 선다.
#[test]
fn whoever_is_lost_the_others_stay_where_they_are() {
    let mut game = Game::grid(17, &[&[0, 6, 12, 18], &[60, 66, 72, 78, 84]]);
    for army in game.corps() {
        game.hold(army, p(0));
    }
    let posts = game.posts();
    assert_eq!(posts.len(), 9);
    for dead in posts.keys() {
        let mut after = Game {
            us: game.us,
            engine: Engine::new(game.engine.world().clone()),
            state: game.state.reloaded(),
        };
        after.state.divisions.retain(|d| d.id != *dead);
        after.step(Vec::new());
        let mut left = posts.clone();
        left.remove(dead);
        assert_eq!(after.posts(), left, "{dead:?}");
    }
}

/// 남이 비운 칸 때문에 다른 조직의 사단이 옮기지는 않는다. 그 조직이 다시 정할 때에는 겹쳐 선 사단이
/// 빈 칸으로 간다.
#[test]
fn a_crowded_corps_fills_the_gap_when_its_own_turn_comes() {
    // 국경 네 칸 가운데 아래 둘에 좁은 군단이 둘씩, 위 둘에 넓은 군단의 셋이 겹쳐 선다.
    let mut world = divided(4);
    let narrow = add_army(&mut world, 0, "A");
    let wide = add_army(&mut world, 0, "B");
    for (cell, army) in [(12, narrow), (12, narrow), (18, narrow), (18, narrow)] {
        add_division(&mut world, 0, cell, Some(army));
    }
    for _ in 0..3 {
        add_division(&mut world, 0, 0, Some(wide));
    }
    let mut game = Game::new(world, FactionId::from_index(0));
    game.hold(narrow, p(21));
    game.hold(wide, p(0));
    assert_eq!(spread(&game.crowds()), (1, 2));
    // 좁은 군단의 셋이 떠나면 아래에 빈 칸이 하나 생긴다.
    let away = |id| Order::Move {
        division: DivisionId(id),
        destination: p(0),
    };
    game.step((1..4).map(away).collect());
    let first = game.posts();
    assert_eq!(spread(&game.crowds()), (0, 2));
    game.step(Vec::new());
    assert_eq!(game.posts(), first);
    let stance = staff::Stance::Cautious;
    game.step(vec![Order::SetStance { army: wide, stance }]);
    assert_eq!(spread(&game.crowds()), (1, 1));
    let moved = |(id, post): &(&DivisionId, &ProvinceId)| first[*id] != **post;
    assert_eq!(game.posts().iter().filter(moved).count(), 1);
}

/// 장면 4. 국경의 한쪽에서 땅을 얻어도 다른 곳에 선 사단과 걷고 있는 사단은 자리를 바꾸지 않는다.
#[test]
fn ground_taken_at_one_end_moves_few() {
    // 모자랄 때(사단 일곱에 열여섯 칸)와 넉넉할 때(열둘에 여섯 칸).
    for (rows, each) in [(16, 4), (6, 6)] {
        let from: Vec<_> = (0..each).map(|row| 6 * row % (6 * rows)).collect();
        let mut game = Game::grid(rows, &[&from, &from[..each - 1]]);
        for army in game.corps() {
            game.hold(army, p(0));
        }
        let mut moved = 0;
        for turn in 0..rows - 1 {
            // 걷는 도중에 위에서부터 한 칸씩 얻는다.
            for _ in 0..3 {
                game.step(Vec::new());
            }
            let before = game.posts();
            let us = Some(game.us);
            game.state.provinces[6 * turn + 3].controller = us;
            game.step(Vec::new());
            let after = game.posts();
            moved += before
                .iter()
                .filter(|(id, post)| after[id] != **post)
                .count();
        }
        assert!(moved <= 2 * (rows - 1), "{rows}줄에서 {moved}번 옮겼다");
    }
}

/// 하나씩 물러났다가 돌아온 사단은 제가 비운 자리 가까이에 선다. 모두 한 번씩 다녀와도 국경은 고르다.
#[test]
fn divisions_that_come_back_stand_near_where_they_were() {
    // 군단마다의 사단 수. 둘째 판은 사단 하나가 여섯 칸을 맡고, 먼저 선 셋은 토막의 끝에 있지 않다.
    for (first, second) in [(6, 6), (3, 1)] {
        let from = |n| (0..n).map(|k| 6 * (24 / n * k)).collect::<Vec<_>>();
        let mut game = Game::grid(24, &[&from(first), &from(second)]);
        for army in game.corps() {
            game.hold(army, p(0));
        }
        for _ in 0..250 {
            game.step(Vec::new());
        }
        let row = |post: ProvinceId| post.index() / 6;
        for (&division, &post) in &game.posts() {
            // 한 칸 뒤로 걸어 나갔다가 거둬진다.
            let destination = p(post.index() - 1);
            game.step(vec![Order::Move {
                division,
                destination,
            }]);
            assert!(!game.posts().contains_key(&division));
            game.step(vec![Order::Recall { division }]);
            let back = game.posts()[&division];
            assert!(row(back).abs_diff(row(post)) <= 1, "{post:?} -> {back:?}");
        }
        let mut halves = [0; 2];
        for &post in game.posts().values() {
            halves[row(post) / 12] += 1;
        }
        assert_eq!(halves, [(first + second) / 2; 2]);
        // 맨 아래의 사단이 맨 위까지 갔다가 군단으로 돌아와도, 가까운 위가 아니라 비어 있는 아래를 맡는다.
        let posts = game.posts();
        let (&last, &bottom) = posts.iter().max_by_key(|(_, post)| **post).unwrap();
        game.step(vec![Order::Move {
            division: last,
            destination: p(0),
        }]);
        while !game.posts().contains_key(&last) {
            assert!(game.state.tick < 3000);
            game.step(Vec::new());
        }
        assert!(row(game.state.division(last).unwrap().location) <= 1);
        let back = game.posts()[&last];
        assert!(row(back).abs_diff(row(bottom)) <= 24 / (first + second));
    }
}

/// 세 전선이 일부만 겹쳐도, 다른 칸이 비어 있는데 한 칸에 둘이 서지 않는다.
#[test]
fn three_fronts_that_meet_leave_no_gap_beside_a_crowd() {
    // 왼쪽 세 줄과 33이 우리 땅이다. 33은 위의 b, 아래의 c, 오른쪽의 d와 모두 맞댄다.
    const CORNER: usize = 33;
    let mut world = grid(6, 12, 4, 0);
    for (cell, control) in world.initial_control.iter_mut().enumerate() {
        let owner = match (cell % 6, cell / 6) {
            (0..3, _) => 0,
            _ if cell == CORNER => 0,
            (_, 0..5) => 1,
            (_, 5) => 3,
            _ => 2,
        };
        *control = Some(FactionId::from_index(owner));
    }
    let [a, b, c] = ["A", "B", "C"].map(|name| add_army(&mut world, 0, name));
    for (cell, army) in [
        (0, a),
        (6, a),
        (12, a),
        (18, a),
        (CORNER, a),
        (48, b),
        (31, c),
    ] {
        add_division(&mut world, 0, cell, Some(army));
    }
    let mut game = Game::new(world, FactionId::from_index(0));
    game.hold(a, p(3));
    assert!(game.posts().values().any(|&post| post == p(CORNER)));
    game.hold(b, p(39));
    game.hold(c, p(34));
    // 셋째 군단은 33에만 설 수 있다. 거기 있던 첫 군단의 사단이 빈 칸으로 비킨다.
    assert_eq!(game.cells(c), [p(CORNER)].into());
    let crowds = game.crowds();
    assert_eq!(spread(&crowds).1, 1, "{crowds:?}");
}

/// 야전군에 들었지만 따로 전선을 맡은 군단이 사단을 잃어도, 야전군의 사단은 움직이지 않는다.
#[test]
fn a_member_with_orders_of_its_own_moves_nobody_of_its_field_army() {
    // 사단이 모자랄 때와, 야전군의 사단이 한 칸에 겹쳐 설 때.
    a_member_loses(17, &[0, 6, 12, 18], &[60, 66, 72, 78, 84]);
    a_member_loses(5, &[0, 1, 0, 1, 0, 1], &[18, 24]);
}

fn a_member_loses(rows: usize, field: &[usize], member: &[usize]) {
    let mut game = Game::grid(rows, &[field, member]);
    let [a, b] = game.corps()[..] else {
        panic!("군단 둘을 만들었다")
    };
    game.step(vec![Order::CreateField { army: a }]);
    let field = game.state.armies.iter().find(|x| x.field && !x.dissolved);
    let field = field.unwrap().id;
    game.step(vec![Order::AttachCorps {
        army: b,
        field: Some(field),
    }]);
    game.hold(field, p(0));
    game.hold(b, p(0));
    let posts = game.posts();
    assert_eq!(posts.len(), game.state.divisions.len());
    for dead in game
        .state
        .divisions
        .clone()
        .iter()
        .filter(|d| d.army == Some(b))
    {
        let mut after = Game {
            us: game.us,
            engine: Engine::new(game.engine.world().clone()),
            state: game.state.reloaded(),
        };
        after.state.divisions.retain(|d| d.id != dead.id);
        after.step(Vec::new());
        let mut left = posts.clone();
        left.remove(&dead.id);
        assert_eq!(after.posts(), left, "{:?}", dead.id);
    }
}
