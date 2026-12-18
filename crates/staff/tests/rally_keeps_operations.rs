//! 이슈 #42의 2번. 군단의 우클릭은 하던 작전을 지우지 않고 모으는 동안만 멈춰 둔다. 다 모이면 그대로
//! 잇고, 모이지 못하면 기다린다(operations.md §5.6).

mod common;

use common::table::{Army, Command, Engine, State};
use sim::testkit::{add_army, add_division, grid};
use sim::{ArmyId, FactionId, ProvinceId, World};
use staff::{AfterRally, Assignment, Ending, Mission, Order, Task, Wait};

const A: ArmyId = ArmyId(1);

fn p(id: u32) -> ProvinceId {
    ProvinceId(id)
}

fn ours() -> FactionId {
    FactionId::from_index(0)
}

/// 8×2 평지의 왼쪽 반이 우리 땅이다. 틱마다 한 칸을 걷는다. 군단 A의 사단 둘이 국경(3, 11)에 선다.
fn board() -> World {
    let mut world = grid(8, 2, 2, 0);
    world.unit_types[0].speed = 40;
    world.provinces[15].factory = 1;
    assert_eq!(add_army(&mut world, 0, "A"), A);
    for at in [3, 11] {
        add_division(&mut world, 0, at, Some(A));
    }
    world
}

fn queue(order_id: u64, task: Task) -> Order {
    Order::Queue {
        army: A,
        order_id,
        task,
    }
}

struct Game {
    engine: Engine,
    state: State,
}

impl Game {
    /// 첫 명령으로 `task`를, 예약으로 5를 차지하는 지역 점령을 걸고 실행한 판.
    fn new(world: World, task: Task) -> Self {
        Self::with(world, vec![task, Task::Occupy(vec![p(5)])])
    }

    /// 작전들을 차례로 걸고 실행한 판. 없으면 명령도 없다.
    fn with(world: World, tasks: Vec<Task>) -> Self {
        let mut engine = Engine::new(world);
        let state = engine.initial_state(7);
        let mut game = Self { engine, state };
        let mut orders: Vec<_> = (1..).zip(tasks).map(|(id, t)| queue(id, t)).collect();
        if !orders.is_empty() {
            orders.push(Order::Start { army: A });
        }
        game.order(&orders);
        game.idle(2);
        game
    }

    fn order(&mut self, orders: &[Order]) {
        let faction = ours();
        let commands: Vec<_> = orders
            .iter()
            .cloned()
            .map(|order| Command { faction, order })
            .collect();
        let result = self.engine.step(&mut self.state, &commands);
        assert_eq!(result.rejections, [], "tick {}", self.state.tick);
        self.state
            .check(self.engine.world())
            .expect("틱 결과가 세계와 일치해야 한다");
    }

    fn idle(&mut self, ticks: usize) {
        for _ in 0..ticks {
            self.order(&[]);
        }
    }

    /// 군단 A를 `to`에 모은다.
    fn rally(&mut self, to: u32) {
        self.order(&[Order::MoveArmy {
            army: A,
            destination: p(to),
        }]);
    }

    fn a(&self) -> &Army {
        &self.state.armies[0]
    }

    /// 우리 사단이 있는 칸. 번호 순이다.
    fn stand(&self) -> Vec<u32> {
        let own = self.state.divisions.iter().filter(|d| d.faction == ours());
        let mut at: Vec<_> = own.map(|d| d.location.0).collect();
        at.sort_unstable();
        at
    }
}

#[test]
fn the_front_goes_on_once_all_have_gathered() {
    let mut g = Game::new(board(), Task::Front(p(3)));
    let queue = g.a().queue.clone();
    assert_eq!(g.stand(), [3, 11]);
    g.rally(1);
    assert_eq!((g.a().destination, g.a().running), (Some(p(1)), false));
    assert_eq!(g.a().after_rally, AfterRally::Resume);
    assert_eq!((&g.a().queue, &g.a().order_ids[..]), (&queue, &[1, 2][..]));
    assert!(!g.a().gathered);

    // 다 모인 틱에 알리고, 멈춰 둔 전선을 그대로 잇는다.
    while g.a().destination.is_some() {
        assert!(!g.a().running);
        g.idle(1);
    }
    assert_eq!(g.stand(), [1, 1]);
    assert!(g.a().gathered && g.a().running);
    g.idle(5);
    assert_eq!(g.stand(), [3, 11]);
    assert_eq!((g.a().wait, &g.a().order_ids[..]), (None, &[1, 2][..]));
}

#[test]
fn a_rally_that_takes_a_province_goes_back_to_the_border_as_it_is_now() {
    let mut g = Game::new(board(), Task::Front(p(3)));
    g.rally(5);
    while g.a().destination.is_some() {
        g.idle(1);
    }
    assert_eq!(g.state.controller(p(5)), Some(ours()));
    // 모으는 동안에도 전선은 국경을 따라간다.
    let Mission::Front { edges, .. } = &g.a().queue[0] else {
        panic!("{:?}", g.a().queue)
    };
    assert!(edges.contains(&(p(5), p(6))) && !edges.contains(&(p(3), p(4))));
    let border: Vec<u32> = edges.iter().map(|e| e.0.0).collect();
    g.idle(6);
    assert!(g.stand().iter().all(|at| border.contains(at)));
}

/// 뜻대로 되지 않은 집결은 작전을 잇지 않는다. 갈 길이 없거나, 지키는 적에게 막혀 물러난다.
#[test]
fn a_rally_that_does_not_come_off_waits_for_the_player() {
    let mut cut = board();
    // 5는 아무도 걸어 닿지 못하는 땅이다.
    for p in &mut cut.provinces {
        p.edges.retain(|e| e.to != ProvinceId(5));
    }
    cut.provinces[5].edges.clear();
    let mut held = board();
    for _ in 0..4 {
        add_division(&mut held, 1, 5, None);
    }
    for (world, task) in [(cut, "cut"), (held, "held")] {
        let mut g = Game::with(world, vec![Task::Front(p(3))]);
        g.rally(5);
        g.idle(60);
        assert_eq!(g.a().destination, Some(p(5)), "{task}");
        assert!(!g.a().running && !g.a().gathered, "{task}");
        assert!(g.a().wait.is_some(), "{task}");
        // 작전 실행으로 하던 작전으로 돌아간다.
        g.order(&[Order::Start { army: A }]);
        assert_eq!((g.a().destination, g.a().running), (None, true));
    }
}

#[test]
fn starting_goes_back_on_the_way_and_stopping_stays_there() {
    let mut world = board();
    world.unit_types[0].speed = 20; // 두 틱에 한 칸
    let rallied = || {
        let mut g = Game::new(world.clone(), Task::Front(p(3)));
        g.rally(0);
        g.order(&[Order::MoveArmyNext {
            army: A,
            destination: p(1),
        }]);
        g.idle(2);
        assert_ne!(g.stand(), [3, 11]);
        g
    };
    let mut g = rallied();
    g.order(&[Order::Start { army: A }]);
    assert_eq!((g.a().destination, g.a().running), (None, true));
    assert!(g.a().waypoints.is_empty() && !g.a().gathered);
    g.idle(10);
    assert_eq!(g.stand(), [3, 11]);

    // 도중에 중지하면 모으기는 끝까지 가고, 작전은 중지된 채로 남는다.
    let mut g = rallied();
    g.order(&[Order::Stop { army: A }]);
    assert_eq!(g.a().destination, Some(p(0)));
    g.idle(30);
    assert_eq!(g.stand(), [1, 1]);
    assert_eq!((g.a().destination, g.a().running), (None, false));
    assert_eq!((g.a().wait, g.a().gathered), (Some(Wait::Paused), true));
    assert_eq!(g.a().order_ids, [1, 2]);
    let idle = |d: &common::table::Division| d.assignment == Assignment::Idle;
    assert!(g.state.divisions[..2].iter().all(idle));
    g.order(&[Order::Start { army: A }]);
    g.idle(10);
    assert_eq!(g.stand(), [3, 11]);
}

/// 모으기 전에 중지한 작전도, 실행한 적이 없는 작전도 집결이 시작하지 않는다.
#[test]
fn a_rally_starts_nothing_that_did_not_run() {
    let mut g = Game::new(board(), Task::Front(p(3)));
    g.order(&[Order::Stop { army: A }]);
    g.rally(0);
    g.rally(1); // 갈 곳을 바꿔도 같다
    g.idle(10);
    assert_eq!(g.stand(), [1, 1]);
    assert_eq!((g.a().running, g.a().wait), (false, Some(Wait::Paused)));

    g.order(&[Order::Cancel { army: A }]);
    g.order(&[queue(3, Task::Front(p(3)))]);
    g.rally(0);
    g.idle(10);
    assert_eq!(g.stand(), [0, 0]);
    assert_eq!((g.a().running, g.a().wait), (false, Some(Wait::Start)));
}

/// 모으는 도중에 맡긴 작전은 목록 뒤에 붙을 뿐, 모으기를 끊지 않는다. 실행 중이던 목록이면 차례대로
/// 잇고, 비어 있던 목록이면 실행을 기다린다.
#[test]
fn an_order_given_on_the_way_joins_the_list_and_does_not_stop_the_rally() {
    let mut g = Game::with(board(), vec![Task::Front(p(3))]);
    g.rally(0);
    g.order(&[queue(2, Task::Occupy(vec![p(5)]))]);
    assert_eq!(g.a().destination, Some(p(0)));
    assert_eq!(g.a().after_rally, AfterRally::Resume);
    g.idle(10);
    assert!(g.a().running);
    assert_eq!(
        (g.stand(), &g.a().order_ids[..]),
        (vec![3, 11], &[1, 2][..])
    );

    let mut g = Game::with(board(), Vec::new());
    g.rally(0);
    g.order(&[queue(1, Task::Front(p(3)))]);
    assert_eq!(g.a().destination, Some(p(0)));
    g.idle(10);
    assert_eq!(g.stand(), [0, 0]);
    assert_eq!((g.a().running, g.a().wait), (false, Some(Wait::Start)));
    // 실행을 누르면 모으던 것을 그만두고 바로 시작한다.
    g.rally(2);
    g.order(&[Order::Start { army: A }]);
    g.idle(5);
    assert_eq!(g.stand(), [3, 11]);
}

#[test]
fn without_operations_a_rally_ends_where_it_was_sent_and_cancel_takes_everything() {
    let mut g = Game::new(board(), Task::Front(p(3)));
    g.rally(1);
    g.order(&[Order::Cancel { army: A }]);
    assert!(g.a().queue.is_empty() && g.a().destination.is_none());
    assert_eq!(g.a().wait, None);
    g.rally(1);
    g.idle(10);
    assert_eq!(g.stand(), [1, 1]);
    assert_eq!((g.a().wait, g.a().running), (None, false));
    assert!(g.a().gathered);
}

#[test]
fn a_corps_of_a_field_army_goes_back_to_it_after_a_rally() {
    let mut g = Game::new(board(), Task::Front(p(3)));
    g.order(&[Order::Cancel { army: A }, Order::CreateField { army: A }]);
    let field = g.a().parent.unwrap();
    g.order(&[
        Order::Queue {
            army: field,
            order_id: 1,
            task: Task::Front(p(3)),
        },
        Order::Start { army: field },
    ]);
    // 군단에 따로 맡긴 작전이 없으므로, 군단이 직접 받은 명령을 마치면 야전군의 작전으로 돌아간다(§5.1).
    g.rally(1);
    g.idle(8);
    assert!(g.a().gathered);
    assert_eq!(g.stand(), [3, 11]);
}

/// 따로 맡긴 작전이 없는 군단도, 모으는 도중에 중지하면 모인 자리에 머문다. 작전 실행이나 취소로 야전군의
/// 작전으로 돌아간다.
#[test]
fn a_corps_of_a_field_army_stays_where_it_gathered_when_stopped() {
    for back in [Order::Start { army: A }, Order::Cancel { army: A }] {
        let mut g = Game::new(board(), Task::Front(p(3)));
        g.order(&[Order::Cancel { army: A }, Order::CreateField { army: A }]);
        let field = g.a().parent.unwrap();
        g.order(&[
            Order::Queue {
                army: field,
                order_id: 1,
                task: Task::Front(p(3)),
            },
            Order::Start { army: field },
        ]);
        g.rally(0);
        assert!(g.a().resumes());
        g.order(&[Order::Stop { army: A }]);
        assert_eq!(g.a().destination, Some(p(0)));
        assert!(!g.a().resumes());
        g.idle(12);
        assert_eq!(g.stand(), [0, 0]);
        assert!(g.a().gathered && g.a().destination.is_none());

        // 머물던 군단을 다른 곳에 모아도 거기서 머문다.
        g.rally(1);
        assert!(!g.a().resumes());
        g.idle(12);
        assert_eq!(g.stand(), [1, 1]);
        assert_eq!(g.a().wait, Some(Wait::Paused));
        g.order(&[back]);
        g.idle(8);
        assert_eq!(g.stand(), [3, 11]);
    }
}

#[test]
fn erasing_the_last_occupation_does_not_stop_a_rally() {
    let mut g = Game::new(board(), Task::Front(p(3)));
    let replace = |order_id, cells| Order::Replace {
        army: A,
        order_id,
        task: Task::Occupy(cells),
    };
    g.order(&[replace(2, Vec::new()), replace(1, vec![p(4)])]);
    g.rally(0);
    g.order(&[replace(1, Vec::new())]);
    assert_eq!(g.a().destination, Some(p(0)));
    assert!(g.a().queue.is_empty());
    g.idle(6);
    assert_eq!(g.stand(), [0, 0]);
}

/// 추적하던 포위가 모이는 동안 풀렸으면, 모인 다음에 실패를 알린다.
#[test]
fn a_pocket_that_opened_during_the_rally_fails_when_its_turn_comes() {
    // 적의 12는 우리 땅 안에 갇힌 포위 지역이다. 13을 적에게 주면 적의 본토와 이어진다.
    let mut world = board();
    for at in [4, 5, 13] {
        world.initial_control[at] = Some(ours());
    }
    let mut engine = Engine::new(world);
    let state = engine.initial_state(7);
    let mut g = Game { engine, state };
    g.order(&[
        Order::Queue {
            army: A,
            order_id: 1,
            task: Task::Destroy(p(12)),
        },
        Order::Queue {
            army: A,
            order_id: 2,
            task: Task::Front(p(3)),
        },
    ]);
    assert!(matches!(g.a().queue[0], Mission::Pocket { .. }));
    g.rally(0);
    g.state.provinces[13].controller = Some(FactionId::from_index(1));
    g.idle(1);
    assert!(matches!(g.a().queue[0], Mission::Breached));
    assert_eq!(g.a().destination, Some(p(0)));
    while g.a().destination.is_some() {
        assert_ne!(g.a().wait, Some(Wait::Failed));
        g.idle(1);
    }
    g.idle(1);
    assert_eq!(g.a().wait, Some(Wait::Failed));
    assert_eq!(g.a().order_ids, [2]);
    assert_eq!(g.stand(), [0, 0]);
}

/// 포위한 땅의 마지막 칸에 모이면 섬멸과 집결이 한 틱에 끝난다. 둘 다 알린다.
#[test]
fn an_operation_that_ends_with_the_rally_is_told_too() {
    // 적의 12는 우리 땅에 갇힌 한 칸이다. 적의 본토는 6, 7, 14, 15다.
    let mut world = board();
    for at in [4, 5, 13] {
        world.initial_control[at] = Some(ours());
    }
    let mut engine = Engine::new(world);
    let state = engine.initial_state(7);
    let mut g = Game { engine, state };
    g.order(&[Order::Queue {
        army: A,
        order_id: 1,
        task: Task::Destroy(p(12)),
    }]);
    assert!(matches!(g.a().queue[0], Mission::Pocket { .. }));
    g.rally(12);
    g.idle(8);
    assert_eq!(g.a().destination, None);
    assert!(g.a().gathered);
    assert_eq!(g.a().ended, Some((1, Ending::Destroy)));
}

/// 화면이 그리는 계획([`staff::Staff::armies`])에, 모이지 못하는 까닭이 보인다.
#[test]
fn the_plan_says_why_a_rally_does_not_come_off() {
    let mut world = board();
    for _ in 0..4 {
        add_division(&mut world, 1, 5, None);
    }
    let mut game = common::Game::new(world, 7);
    let plan = |game: &mut common::Game| {
        let mut armies = game.staffs[0].armies();
        armies.next().expect("군단 하나").clone()
    };
    let orders = [queue(1, Task::Front(p(3))), Order::Start { army: A }];
    game.step(&orders.map(|order| (ours(), order)), &[]);
    let rally = Order::MoveArmy {
        army: A,
        destination: p(5),
    };
    game.step(&[(ours(), rally)], &[]);
    let mut seen = Vec::new();
    for _ in 0..80 {
        game.step(&[], &[]);
        let army = plan(&mut game);
        assert!(army.destination.is_some() && !army.running);
        if let Some(wait) = army.wait.filter(|wait| !seen.contains(wait)) {
            seen.push(wait);
        }
    }
    assert!(seen.contains(&Wait::Recovering), "{seen:?}");
}
