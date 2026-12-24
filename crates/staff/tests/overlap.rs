//! 군단은 다른 군단과 상관없이 제 전선에 선다(operations.md §4, 이슈 #124).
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

    /// 이 군단의 사단마다 맡은 칸.
    fn posts_of(&self, corps: ArmyId) -> BTreeMap<DivisionId, ProvinceId> {
        let mut posts = self.posts();
        posts.retain(|id, _| self.state.division(*id).unwrap().army == Some(corps));
        posts
    }

    /// 이 군단의 사단들이 맡은 칸의 집합.
    fn held_by(&self, corps: ArmyId) -> BTreeSet<ProvinceId> {
        self.posts_of(corps).into_values().collect()
    }

    /// 이 군단들의 사단이 무엇을 하고 있는가: 선 칸, 맡은 칸, 갈 길, 진행도.
    fn doing(&self, corps: &[ArmyId]) -> String {
        let all = self.state.divisions.iter();
        let own = all.filter(|d| d.army.is_some_and(|id| corps.contains(&id)));
        let own: Vec<_> = own
            .map(|d| (d.id, d.location, d.assignment, d.post, &d.path, d.progress))
            .collect();
        format!("{own:?}")
    }

    /// 군단들을 야전군 하나로 묶고 그 번호를 돌려준다.
    fn group(&mut self, corps: &[ArmyId]) -> ArmyId {
        self.step(vec![Order::CreateField { army: corps[0] }]);
        let field = self.state.armies.iter().find(|a| a.field && !a.dissolved);
        let field = field.unwrap().id;
        for &army in &corps[1..] {
            let field = Some(field);
            self.step(vec![Order::AttachCorps { army, field }]);
        }
        field
    }

    fn wait(&mut self, ticks: usize) {
        for _ in 0..ticks {
            self.step(Vec::new());
        }
    }
}

/// 장면 1. 국경이 두 칸이고 사단 둘씩인 군단 둘에 같은 전선을 맡기면, 군단마다 두 칸에 하나씩 선다.
#[test]
fn each_corps_covers_the_whole_of_its_front() {
    // 이미 저마다 한 칸에 모여 서 있다. 남이 선 칸을 채워진 것으로 보면 아무도 옮기지 않는다.
    let mut game = Game::grid(2, &[&[2, 2], &[8, 8]]);
    let corps = game.corps();
    let both = corps.iter().flat_map(|&army| {
        let task = Task::Front(p(0));
        let order_id = 1;
        let queue = Order::Queue {
            army,
            order_id,
            task,
        };
        [queue, Order::Start { army }]
    });
    game.step(both.collect());
    let front = game.cells(corps[0]);
    assert_eq!(front.len(), 2);
    for &army in &corps {
        assert_eq!(game.held_by(army), front);
    }
    game.wait(100);
    for d in &game.state.divisions {
        assert_eq!(d.post, Some(d.location));
    }
}

/// 군단 여럿이 유럽의 같은 국경을 맡아도, 저마다 그 국경을 혼자 맡았을 때와 같은 자리에 선다.
#[test]
fn corps_on_one_border_stand_as_if_each_were_alone() {
    for (country, point, count) in [("germany", "파리", 3), ("nordic", "스톡홀름", 2)] {
        let mut together = Game::europe(country);
        let point = together.named(point);
        let corps = together.corps()[..count].to_vec();
        for &army in &corps {
            together.hold(army, point);
        }
        for &army in &corps {
            let mut alone = Game::europe(country);
            for &other in &corps {
                match other == army {
                    true => alone.hold(army, point),
                    false => alone.wait(1),
                }
            }
            let (both, one) = (together.doing(&[army]), alone.doing(&[army]));
            assert_eq!(both, one, "{country}, {army:?}");
        }
    }
}

/// 다른 군단에 일어나는 일. 두 군단에 같은 국경을 맡긴 뒤, 틱마다 하나씩 일어난다.
fn disturb(game: &mut Game, other: ArmyId, tick: usize) {
    let first = |game: &Game| {
        let own = game.state.divisions.iter();
        own.filter(|d| d.army == Some(other)).map(|d| d.id).next()
    };
    let army = other;
    let orders = match tick {
        3 => return game.hold(other, p(0)),
        8 => vec![Order::Move {
            division: first(game).unwrap(),
            destination: p(0),
        }],
        14 => vec![Order::Recall {
            division: first(game).unwrap(),
        }],
        20 => {
            // 사단 하나가 죽는다.
            let dead = first(game).unwrap();
            game.state.divisions.retain(|d| d.id != dead);
            Vec::new()
        }
        30 => vec![Order::Stop { army }],
        36 => vec![Order::Start { army }],
        44 => vec![Order::MoveArmy {
            army,
            destination: p(0),
        }],
        110 => vec![Order::DissolveCorps {
            army: other.since(0),
        }],
        _ => Vec::new(),
    };
    game.step(orders);
}

/// 장면 2. 다른 군단의 전선이 서거나 멈추거나, 그 군단이 사단을 잃거나 모이거나 해체돼도 움직이지 않는다. 그 군단에 아무 일도 없는
/// 판과 틱마다 같다. 어느 쪽의 번호가 앞서든 그렇다.
#[test]
fn whatever_becomes_of_another_corps_nobody_moves() {
    // 사단이 칸보다 많을 때, 같을 때, 모자랄 때.
    for rows in [2, 4, 11] {
        for (mine, other) in [(0, 1), (1, 0)] {
            let start = || {
                let below = 6 * (rows - 1);
                let mut game = Game::grid(rows, &[&[0, 0, 6, 1], &[below, below, 1, 7]]);
                let corps = game.corps();
                game.hold(corps[mine], p(0));
                (game, corps[mine], corps[other])
            };
            let ((mut game, army, other), (mut control, ..)) = (start(), start());
            for tick in 0..160 {
                disturb(&mut game, other, tick);
                control.wait(1);
                let (now, quiet) = (game.doing(&[army]), control.doing(&[army]));
                assert_eq!(now, quiet, "{rows}줄, {army:?}, {tick}틱");
            }
            assert!(game.state.divisions.iter().any(|d| d.army.is_none()));
        }
    }
}

/// 장면 3. 넓은 국경을 맡은 군단은, 그 일부만 맡은 군단이 있는 칸도 제 몫으로 채운다.
#[test]
fn the_wider_front_fills_the_provinces_of_the_narrow_one_as_well() {
    // 왼쪽 세 줄이 우리 땅이고, 국경 너머의 위쪽 반과 아래쪽 반이 다른 두 나라다.
    let mut world = grid(6, 6, 3, 0);
    for (cell, control) in world.initial_control.iter_mut().enumerate() {
        let owner = match (cell % 6, cell / 6) {
            (0..3, _) => 0,
            (_, 0..3) => 1,
            _ => 2,
        };
        *control = Some(FactionId::from_index(owner));
    }
    let [wide, narrow] = ["A", "B"].map(|name| add_army(&mut world, 0, name));
    // 넓은 쪽은 좁은 쪽이 맡지 않은 칸에 둘씩 서 있고, 좁은 쪽은 제 칸에 서 있다.
    for cell in [20, 20, 26, 26, 32, 32] {
        add_division(&mut world, 0, cell, Some(wide));
    }
    for cell in [2, 8, 14] {
        add_division(&mut world, 0, cell, Some(narrow));
    }
    let mut game = Game::new(world, FactionId::from_index(0));
    game.hold(narrow, p(3));
    game.hold(wide, p(0));
    assert_eq!(game.cells(narrow), [2, 8, 14].map(p).into());
    assert_eq!(game.held_by(narrow), game.cells(narrow));
    assert_eq!(game.cells(wide).len(), 6);
    assert_eq!(game.held_by(wide), game.cells(wide));
}

/// 장면 4. 야전군은 군단마다 구간을 나누고, 그 국경을 따로 맡은 군단과는 서로 보지 않는다.
#[test]
fn a_field_army_divides_its_front_and_minds_no_corps_beside_it() {
    // 국경 열두 칸. 야전군의 두 군단이 셋씩, 따로 맡은 군단이 여섯이다.
    let corps: [&[usize]; 3] = [&[0, 6, 12], &[18, 24, 30], &[36, 42, 48, 54, 60, 66]];
    let begin = |with_field: bool, with_alone: bool| {
        let mut game = Game::grid(12, &corps);
        let [a, b, alone] = game.corps()[..] else {
            panic!("군단 셋을 만들었다")
        };
        let field = game.group(&[a, b]);
        match with_field {
            true => game.hold(field, p(0)),
            false => game.wait(1),
        }
        match with_alone {
            true => game.hold(alone, p(0)),
            false => game.wait(1),
        }
        (game, [a, b, alone], field)
    };
    let (mut both, [a, b, alone], field) = begin(true, true);
    let (mut grouped, ..) = begin(true, false);
    let (mut single, ..) = begin(false, true);
    for tick in 0..120 {
        let sectors = &both.army(field).sectors;
        let shares = |corps| sectors.iter().filter(|s| s.1 == corps).count();
        assert_eq!((shares(a), shares(b)), (6, 6));
        assert_eq!(sectors, &grouped.army(field).sectors);
        for (&division, &post) in both.posts_of(a).iter().chain(&both.posts_of(b)) {
            let own = both.state.division(division).unwrap().army.unwrap();
            assert!(
                sectors.contains(&(post, own)),
                "사단은 제 군단의 구간에 선다"
            );
        }
        assert_eq!(both.doing(&[a, b]), grouped.doing(&[a, b]), "{tick}");
        assert_eq!(both.doing(&[alone]), single.doing(&[alone]), "{tick}");
        for game in [&mut both, &mut grouped, &mut single] {
            game.wait(1);
        }
    }
}

/// 야전군에 들었지만 따로 전선을 맡은 군단이 사단을 잃거나 그 전선을 멈춰도, 야전군의 사단은 움직이지 않는다.
#[test]
fn a_member_with_orders_of_its_own_moves_nobody_of_its_field_army() {
    // 사단이 모자랄 때와, 야전군의 사단이 한 칸에 겹쳐 설 때.
    let scenes: [(usize, &[usize], &[usize]); 2] = [
        (17, &[0, 6, 12, 18], &[60, 66, 72, 78, 84]),
        (5, &[0, 1, 0, 1, 0, 1], &[18, 24]),
    ];
    for (rows, group, member) in scenes {
        let start = || {
            let mut game = Game::grid(rows, &[group, member]);
            let [a, b] = game.corps()[..] else {
                panic!("군단 둘을 만들었다")
            };
            let field = game.group(&[a, b]);
            game.hold(field, p(0));
            game.hold(b, p(0));
            (game, a, b)
        };
        let ((mut game, a, b), (mut control, ..)) = (start(), start());
        for tick in 0..120 {
            if tick % 10 == 0 {
                let mut own = game.state.divisions.iter();
                let dead = own.find(|d| d.army == Some(b)).map(|d| d.id);
                game.state.divisions.retain(|d| Some(d.id) != dead);
            }
            game.step(match tick {
                5 => vec![Order::Stop { army: b }],
                25 => vec![Order::Start { army: b }],
                _ => Vec::new(),
            });
            control.wait(1);
            let what = format!("{rows}줄, {tick}틱");
            assert_eq!(game.doing(&[a]), control.doing(&[a]), "{what}");
        }
        assert!(game.posts_of(b).is_empty());
    }
}

/// 같은 국경을 따로 맡은 군단이 해체되거나 야전군에서 빠지거나 들어와도, 야전군의 사단은 움직이지 않는다.
#[test]
fn a_corps_with_a_front_of_its_own_comes_and_goes_without_moving_the_field_army() {
    let dissolve = |b: ArmyId, _| Order::DissolveCorps { army: b.since(0) };
    let detach = |army, _| Order::AttachCorps { army, field: None };
    let attach = |army, field| Order::AttachCorps {
        army,
        field: Some(field),
    };
    type Change = fn(ArmyId, ArmyId) -> Order;
    let changes: [(&str, bool, Change); 3] = [
        ("해체", true, dissolve),
        ("떼어 냄", true, detach),
        ("넣음", false, attach),
    ];
    for (what, inside, change) in changes {
        for at in [5, 60] {
            let start = || {
                let member: &[usize] = &[60, 66, 72, 78, 84];
                let mut game = Game::grid(17, &[&[0, 6, 12, 18], member]);
                let [a, b] = game.corps()[..] else {
                    panic!("군단 둘을 만들었다")
                };
                let field = match inside {
                    true => game.group(&[a, b]),
                    false => game.group(&[a]),
                };
                game.hold(field, p(0));
                game.hold(b, p(0));
                (game, a, b, field)
            };
            let ((mut game, a, b, field), (mut control, ..)) = (start(), start());
            for tick in 0..100 {
                let orders = (tick == at).then(|| change(b, field));
                game.step(orders.into_iter().collect());
                control.wait(1);
                let what = format!("{what} {at}, {tick}틱");
                assert_eq!(game.doing(&[a]), control.doing(&[a]), "{what}");
            }
        }
    }
}

/// 야전군의 군단이 떨어진 두 땅에 있으면, 구간을 받지 못한 땅의 사단은 쉰다. 다시 접속해도 쉰다: 선 칸이 전선에 있다고 그 칸을
/// 지키는 것으로 읽지 않는다.
#[test]
fn a_division_without_a_place_rests_after_joining_again_as_well() {
    for (rows, first, second) in [
        (2, &[1, 1, 7, 4][..], &[4, 10, 10][..]),
        (4, &[1, 7, 13, 19, 4], &[4, 10, 16, 22, 10, 16]),
    ] {
        let mut world = grid(6, rows, 2, 0);
        for (cell, control) in world.initial_control.iter_mut().enumerate() {
            let enemy = matches!(cell % 6, 2 | 3);
            *control = Some(FactionId::from_index(usize::from(enemy)));
        }
        for cells in [first, second] {
            let army = add_army(&mut world, 0, "A");
            for &cell in cells {
                add_division(&mut world, 0, cell, Some(army));
            }
        }
        let mut game = Game::new(world, FactionId::from_index(0));
        let corps = game.corps();
        let field = game.group(&corps);
        game.hold(field, p(2));
        game.wait(40);
        let all = game.state.divisions.iter();
        let resting = all.filter(|d| d.assignment == Assignment::Idle).count();
        assert!(resting > 0, "쉬는 사단이 있어야 한다");
        let before = game.doing(&corps);
        game.state = game.state.reloaded();
        assert_eq!(game.doing(&corps), before);
        game.wait(5);
        assert_eq!(game.doing(&corps), before);
    }
}

/// 제 전선을 따로 맡은 군단은 야전군에 들어가거나 빠지거나 그 야전군이 해체돼도 하던 대로 한다. 걷던 사단끼리 자리를 바꾸지 않는다.
#[test]
fn a_corps_with_a_front_of_its_own_does_not_move_when_its_field_army_changes() {
    type Change = fn(ArmyId, ArmyId) -> Order;
    let changes: [(&str, bool, Change); 3] = [
        ("야전군 해체", true, |_, field| Order::DisbandField {
            army: field,
        }),
        ("떼어 냄", true, |army, _| Order::AttachCorps {
            army,
            field: None,
        }),
        ("넣음", false, |army, field| Order::AttachCorps {
            army,
            field: Some(field),
        }),
    ];
    for (what, inside, change) in changes {
        for at in 1..60 {
            let start = || {
                let mut game = Game::grid(17, &[&[60, 66, 72], &[0, 6, 12, 18]]);
                let [a, b] = game.corps()[..] else {
                    panic!("군단 둘을 만들었다")
                };
                let field = match inside {
                    true => game.group(&[a, b]),
                    false => game.group(&[a]),
                };
                game.hold(field, p(0));
                game.hold(b, p(0));
                (game, b, field)
            };
            let ((mut game, b, field), (mut control, ..)) = (start(), start());
            game.wait(at);
            control.wait(at);
            game.step(vec![change(b, field)]);
            control.wait(1);
            for tick in 0..5 {
                let what = format!("{what} {at}, {tick}틱 뒤");
                assert_eq!(game.doing(&[b]), control.doing(&[b]), "{what}");
                game.wait(1);
                control.wait(1);
            }
        }
    }
}
