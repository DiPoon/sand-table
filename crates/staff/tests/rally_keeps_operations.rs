//! 이슈 #42의 2번. 군단의 우클릭은 하던 작전을 지우지 않고 멈춰 둔다. 다 모이면 알리고 기다리며, 작전
//! 실행을 받으면 하던 작전으로 돌아간다(operations.md §5.6).

mod common;

use common::table::{Army, Command, Engine, State};
use sim::testkit::{add_army, add_division, grid};
use sim::{ArmyId, FactionId, ProvinceId, World};
use staff::{Assignment, Ending, Mission, Order, Task, Wait};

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

struct Game {
    engine: Engine,
    state: State,
}

impl Game {
    /// 첫 명령으로 `task`를, 예약으로 5를 차지하는 지역 점령을 걸고 실행한 판.
    fn new(world: World, task: Task) -> Self {
        let mut engine = Engine::new(world);
        let state = engine.initial_state(7);
        let mut game = Self { engine, state };
        let queue = |order_id, task| Order::Queue {
            army: A,
            order_id,
            task,
        };
        game.order(&[
            queue(1, task),
            queue(2, Task::Occupy(vec![p(5)])),
            Order::Start { army: A },
        ]);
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
fn the_front_waits_for_the_rally_and_for_the_player() {
    let mut g = Game::new(board(), Task::Front(p(3)));
    let queue = g.a().queue.clone();
    assert_eq!(g.stand(), [3, 11]);
    g.rally(1);
    assert_eq!((g.a().destination, g.a().running), (Some(p(1)), false));
    assert_eq!((&g.a().queue, &g.a().order_ids[..]), (&queue, &[1, 2][..]));
    assert!(!g.a().gathered);

    // 다 모이면 멈춘 채로 알린다. 저절로 전선으로 돌아가지 않는다.
    g.idle(4);
    assert_eq!(g.stand(), [1, 1]);
    assert_eq!((g.a().destination, g.a().running), (None, false));
    assert_eq!(g.a().wait, Some(Wait::Paused));
    assert!(g.a().gathered);
    assert_eq!(g.a().queue, queue);
    g.idle(20);
    assert_eq!(g.stand(), [1, 1]);

    // 작전 실행 하나로 하던 전선에 다시 선다.
    g.order(&[Order::Start { army: A }]);
    assert_eq!((g.a().wait, g.a().gathered), (None, false));
    g.idle(4);
    assert_eq!(g.stand(), [3, 11]);
    assert_eq!(g.a().order_ids, [1, 2]);
}

#[test]
fn a_rally_that_takes_a_province_stays_there_until_the_player_says() {
    let mut g = Game::new(board(), Task::Front(p(3)));
    g.rally(5);
    g.idle(8);
    assert_eq!(g.state.controller(p(5)), Some(ours()));
    assert_eq!(g.stand(), [5, 5]);
    assert!(g.a().gathered);
    // 모이는 동안에도 전선은 국경을 따라간다.
    let Mission::Front { edges, .. } = &g.a().queue[0] else {
        panic!("{:?}", g.a().queue)
    };
    assert!(edges.contains(&(p(5), p(6))) && !edges.contains(&(p(3), p(4))));
}

#[test]
fn start_and_stop_end_a_rally_on_the_way() {
    for stop in [false, true] {
        let mut world = board();
        world.unit_types[0].speed = 20; // 두 틱에 한 칸
        let mut g = Game::new(world, Task::Front(p(3)));
        g.rally(0);
        g.order(&[Order::MoveArmyNext {
            army: A,
            destination: p(1),
        }]);
        g.idle(2);
        assert_ne!(g.stand(), [3, 11]);
        let order = match stop {
            true => Order::Stop { army: A },
            false => Order::Start { army: A },
        };
        g.order(&[order]);
        assert_eq!((g.a().destination, g.a().running), (None, !stop));
        assert!(g.a().waypoints.is_empty());
        assert_eq!(g.a().order_ids, [1, 2]);
        let there = g.stand();
        g.idle(10);
        if stop {
            assert_eq!(g.stand(), there);
            assert_eq!((g.a().wait, g.a().gathered), (Some(Wait::Paused), false));
            let idle = |d: &common::table::Division| d.assignment == Assignment::Idle;
            assert!(g.state.divisions[..2].iter().all(idle));
        } else {
            assert_eq!(g.stand(), [3, 11]);
        }
    }
}

#[test]
fn without_operations_a_rally_ends_as_before_and_cancel_takes_everything() {
    let mut g = Game::new(board(), Task::Front(p(3)));
    g.rally(1);
    g.order(&[Order::Cancel { army: A }]);
    assert!(g.a().queue.is_empty() && g.a().destination.is_none());
    assert_eq!(g.a().wait, None);
    // 작전이 없는 군단도 모였다고 알린다. 기다릴 것은 없다.
    g.rally(1);
    g.idle(5);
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
