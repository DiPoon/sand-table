//! 실제 이동과 점령으로 군단의 대기, 재개, 사단 배치와 목표 불변성을 확인한다.

use sim::testkit::{add_army, add_division, grid, sample_commanders};
use sim::{
    Army, ArmyId, Assignment, Command, DivisionId, Engine, FactionId, Mission, Order, ProvinceId,
    State, Task, Wait, World,
};

const A: ArmyId = ArmyId(1);
const B: ArmyId = ArmyId(2);

fn p(id: u32) -> ProvinceId {
    ProvinceId(id)
}

fn cells(ids: &[u32]) -> Vec<ProvinceId> {
    ids.iter().copied().map(p).collect()
}

fn ours() -> FactionId {
    FactionId::from_index(0)
}

fn enemy() -> FactionId {
    FactionId::from_index(1)
}

fn occupy(targets: &[u32]) -> Task {
    Task::Occupy(cells(targets))
}

fn queue(army: ArmyId, order_id: u64, task: Task) -> Command {
    Command {
        faction: ours(),
        order: Order::Queue {
            army,
            order_id,
            task,
        },
    }
}

fn start(army: ArmyId) -> Command {
    Command {
        faction: ours(),
        order: Order::Start { army },
    }
}

fn direct(faction: FactionId, id: u32, to: u32) -> Command {
    Command {
        faction,
        order: Order::Move {
            division: DivisionId(id),
            destination: p(to),
        },
    }
}

/// 두 진영이 반씩 가진 평지다. 기본은 틱마다 한 칸, 군단 A에 지정한 수의 사단을 둔다.
fn field(width: usize, height: usize, troops: &[usize]) -> World {
    let mut world = grid(width, height, 2, 0);
    world.commanders = sample_commanders();
    world.rules.attrition = 0;
    world.unit_types[0].speed = 40;
    assert_eq!(add_army(&mut world, 0, "A"), A);
    for &at in troops {
        add_division(&mut world, 0, at, Some(A));
    }
    world
}

struct Game {
    engine: Engine,
    state: State,
}

impl Game {
    fn new(world: World) -> Self {
        let mut engine = Engine::new(world);
        let state = engine.initial_state(7);
        Self { engine, state }
    }

    fn step(&mut self, commands: &[Command]) {
        let result = self.engine.step(&mut self.state, commands);
        assert_eq!(result.rejections, [], "tick {}", self.state.tick);
        self.state
            .check(self.engine.world())
            .expect("틱 결과가 세계와 일치해야 한다");
    }

    fn idle(&mut self, n: usize) {
        for _ in 0..n {
            self.step(&[]);
        }
    }

    fn a(&self) -> &Army {
        &self.state.armies[0]
    }

    fn mine(&self, id: u32) -> bool {
        self.state.controller(p(id)) == Some(ours())
    }

    fn destroy(&self, seed: u32) -> Task {
        let control: Vec<_> = self.state.provinces.iter().map(|p| p.controller).collect();
        Task::destroy(self.engine.world(), &control, ours(), p(seed)).expect("valid target")
    }

    fn launch(&mut self, tasks: &[Task]) {
        let mut commands: Vec<_> = (self.a().last_order_id + 1..)
            .zip(tasks.iter().cloned())
            .map(|(id, t)| queue(A, id, t))
            .collect();
        commands.push(start(A));
        self.step(&commands);
    }
}

fn op(order: Order) -> Command {
    Command {
        faction: ours(),
        order,
    }
}

#[test]
fn automatic_fifo_skips_already_finished_front_and_preserves_occupation() {
    let mut game = Game::new(field(8, 1, &[3, 3]));
    game.step(&[
        queue(A, 1, game.destroy(4)),
        queue(A, 2, Task::Front(p(3))),
        queue(A, 3, occupy(&[1, 6])),
    ]);
    game.idle(3);
    assert!(!game.mine(4));
    assert_eq!(game.a().wait, Some(Wait::Start));
    game.step(&[start(A)]);
    let ready = game.a().ready_tick;
    while game.state.tick + 1 < ready {
        game.step(&[]);
        assert!(!game.mine(4));
    }
    game.step(&[]);
    assert!(game.mine(4));
    assert!(matches!(&game.a().queue[1],Mission::Front(v) if v==&[(p(4),p(5))]));
    game.idle(14);
    assert!(game.a().running && game.mine(7));
    assert_eq!(game.a().queue, [Mission::Occupy(cells(&[1, 6]))]);
}

#[test]
fn lost_pocket_fails_even_if_resealed_while_waiting() {
    let mut w = field(10, 2, &[]);
    w.initial_control[1] = Some(enemy());
    w.initial_control[3] = Some(enemy());
    w.factions[1].capital = Some(p(5));
    // 1과 3은 독립된 포위 지역이다. 4를 잃을 때만 3에서 수도 5로 통한다.
    add_division(&mut w, 1, 5, None);
    add_division(&mut w, 0, 14, None);
    add_division(&mut w, 0, 0, None);
    let mut g = Game::new(w);
    g.launch(&[g.destroy(1), g.destroy(3), occupy(&[2])]);
    g.step(&[direct(enemy(), 1, 4)]);
    assert_eq!(g.a().queue[1], Mission::Breached);
    assert!(g.a().running);
    let bytes = g.state.to_bytes();
    g.state = State::decode(&bytes).expect("scheduled failure");
    g.step(&[direct(enemy(), 1, 5), direct(ours(), 2, 4)]);
    assert!(g.mine(4));
    assert_eq!(g.a().queue[1], Mission::Breached);
    g.step(&[direct(ours(), 3, 1)]);
    assert_eq!(g.a().wait, Some(Wait::Failed));
    assert_eq!(g.a().queue, [Mission::Occupy(cells(&[2]))]);
    g.idle(7);
    assert!(!g.a().running);
    g.step(&[start(A)]);
    assert!(g.a().running);
}

#[test]
fn losing_the_last_sweep_cell_cancels_only_that_order() {
    let mut w = field(6, 1, &[]);
    w.initial_control[1] = Some(enemy());
    add_division(&mut w, 1, 1, None);
    add_army(&mut w, 0, "B");
    let mut g = Game::new(w);
    g.step(&[
        queue(A, 1, g.destroy(0)),
        start(A),
        queue(B, 1, Task::Front(p(2))),
        queue(B, 2, g.destroy(0)),
    ]);
    assert!(matches!(g.a().queue[0], Mission::Sweep { .. }));
    g.step(&[direct(enemy(), 1, 0)]);
    assert!(g.a().queue.is_empty() && g.a().sweep_lost);
    let b = &g.state.armies[1];
    assert!(b.sweep_lost && matches!(b.queue.as_slice(), [Mission::Front(_)]));
    assert!(g.mine(2));
}

#[test]
fn losing_a_sweep_does_not_release_a_blocked_corps_to_its_parent() {
    for wait in [Wait::Failed, Wait::Paused] {
        let mut w = field(10, 1, &[]);
        w.initial_control[1] = Some(enemy());
        w.initial_control[3] = Some(enemy());
        w.factions[1].capital = Some(p(5));
        add_division(&mut w, 1, 5, None);
        add_division(&mut w, 0, 2, Some(A));
        add_division(&mut w, 1, 1, None);
        let mut g = Game::new(w);
        g.step(&[op(Order::CreateField { army: A })]);
        let mut commands = vec![op(Order::MoveArmy {
            army: B,
            destination: p(1),
        })];
        if wait == Wait::Failed {
            commands.extend([queue(A, 1, g.destroy(3)), direct(enemy(), 1, 4)]);
        }
        commands.extend([
            queue(A, if wait == Wait::Failed { 2 } else { 1 }, g.destroy(0)),
            start(A),
        ]);
        if wait == Wait::Paused {
            commands.push(op(Order::Stop { army: A }));
        }
        g.step(&commands);
        assert_eq!(g.a().wait, Some(wait));
        g.step(&[direct(enemy(), 3, 0)]);
        g.idle(3);
        assert!(g.a().queue.is_empty() && g.a().sweep_lost);
        assert_eq!(g.a().wait, Some(wait));
        assert!(!g.mine(1));
        g.step(&[start(A)]);
        g.idle(3);
        assert!(g.mine(1));
    }
}

#[test]
fn paused_completion_never_starts_a_successor_or_issues_orders_from_parent() {
    let mut w = field(4, 1, &[0]);
    add_division(&mut w, 0, 1, None);
    let mut g = Game::new(w);
    g.step(&[op(Order::CreateField { army: A })]);
    g.step(&[
        op(Order::MoveArmy {
            army: B,
            destination: p(3),
        }),
        queue(A, 1, Task::Front(p(1))),
        queue(A, 2, occupy(&[3])),
        start(A),
        op(Order::Stop { army: A }),
        direct(ours(), 2, 3),
    ]);
    g.idle(7);
    assert!(g.mine(3));
    assert_eq!(g.a().wait, Some(Wait::Paused));
    assert!(!g.a().running);
    assert_eq!(g.a().queue, [Mission::Occupy(cells(&[3]))]);
    assert_eq!(g.state.divisions[0].location, p(0));
    g.step(&[op(Order::CancelOrders { army: A })]);
    g.idle(4);
    assert_eq!(g.state.divisions[0].location, p(3));
    assert!(g.state.armies[1].destination.is_none());
}

#[test]
fn changing_the_area_keeps_execution_and_cancel_never_returns_land() {
    let mut g = Game::new(field(10, 1, &[4]));
    let replace = |target: &[u32]| {
        op(Order::Replace {
            army: A,
            order_id: 1,
            task: occupy(target),
        })
    };
    g.launch(&[occupy(&[5])]);
    assert!(g.mine(5));
    g.step(&[replace(&[5, 6])]);
    assert!(g.a().running && g.mine(6));
    g.step(&[op(Order::Stop { army: A }), replace(&[7])]);
    g.idle(10);
    assert!(!g.mine(7));
    assert_eq!(g.a().wait, Some(Wait::Paused));
    g.step(&[replace(&[])]);
    assert!(g.a().queue.is_empty() && g.mine(6));
    assert!(!g.a().independent());
}

#[test]
fn uncontrolled_or_detached_goals_never_open_an_unpainted_corridor() {
    let mut w = field(10, 1, &[4]);
    w.initial_control[5] = None;
    add_division(&mut w, 0, 3, None);
    let mut g = Game::new(w);
    g.launch(&[occupy(&[5, 7])]);
    g.idle(10);
    assert!(g.mine(5) && !g.mine(6) && !g.mine(7));
    assert_eq!(g.a().wait, Some(Wait::Partial));
    g.step(&[direct(ours(), 2, 6)]);
    g.idle(9);
    assert!(g.mine(7));
    assert!(g.a().running);
}

#[test]
fn capture_of_transit_cell_cannot_turn_an_automatic_path_into_an_attack() {
    for enemy_first in [true, false] {
        let mut w = field(4, 2, &[]);
        w.initial_control[2] = Some(ours());
        w.initial_control[5] = Some(enemy());
        if enemy_first {
            add_division(&mut w, 1, 5, None);
        }
        add_division(&mut w, 0, 0, Some(A));
        if !enemy_first {
            add_division(&mut w, 1, 5, None);
        }
        let mut g = Game::new(w);
        let hostile = if enemy_first { 1 } else { 2 };
        g.engine = {
            let mut w = g.engine.world().clone();
            w.unit_types.push(w.unit_types[0].clone());
            w.unit_types[0].speed = 20;
            g.state.divisions[usize::try_from(hostile).expect("사단 번호") - 1].unit_type =
                sim::UnitTypeId(1);
            Engine::new(w)
        };
        g.step(&[
            queue(A, 1, occupy(&[2])),
            start(A),
            direct(enemy(), hostile, 1),
        ]);
        assert!(!g.mine(1));
        assert!(!g.state.provinces[1].in_battle);
        g.idle(6);
        assert_eq!(g.a().wait, Some(Wait::NoPath));
        assert!(!g.mine(1));
    }
}

#[test]
fn all_divisions_lost_preserves_orders_and_does_not_complete_a_direct_rally() {
    let mut w = field(6, 1, &[0]);
    w.rules.attrition = 100_000;
    for tile in &mut w.provinces {
        tile.hub = false;
    }
    let mut g = Game::new(w);
    g.launch(&[Task::Front(p(2)), occupy(&[5])]);
    assert!(g.state.divisions.is_empty());
    assert_eq!(g.a().wait, Some(Wait::NoDivisions));
    assert_eq!(g.a().queue.len(), 2);
    g.step(&[op(Order::MoveArmy {
        army: A,
        destination: p(0),
    })]);
    assert_eq!(g.a().destination, Some(p(0)));
    assert!(g.a().queue.is_empty());
    assert_eq!(g.a().wait, Some(Wait::NoDivisions));
}

#[test]
fn a_soldier_with_direct_orders_retains_its_path_after_corps_cancel() {
    let mut g = Game::new(field(8, 1, &[0]));
    g.step(&[queue(A, 1, occupy(&[1])), start(A), direct(ours(), 1, 6)]);
    g.step(&[op(Order::CancelOrders { army: A })]);
    assert_eq!(g.state.divisions[0].assignment, Assignment::Manual);
    g.idle(6);
    assert!(g.mine(6));
}

#[test]
fn destroy_waits_for_the_last_retreating_defender_without_chasing_it() {
    for capital in [None, Some(p(5))] {
        let mut w = field(8, 1, &[]);
        w.factions[1].capital = capital;
        w.initial_control[3] = Some(enemy());
        w.initial_control[4] = Some(ours());
        w.initial_control[7] = Some(ours());
        let mut slow = w.unit_types[0].clone();
        slow.speed = 4;
        w.unit_types.push(slow);
        add_division(&mut w, 1, 5, None);
        w.initial_divisions[0].unit_type = sim::UnitTypeId(1);
        add_division(&mut w, 0, 4, Some(A));
        add_division(&mut w, 0, 7, None);
        add_division(&mut w, 1, 3, None);
        let mut g = Game::new(w);
        g.state.divisions[0].org = 1;
        g.launch(&[g.destroy(5), occupy(&[7])]);
        assert!(g.state.divisions[0].retreating);
        // 5·6을 확보하지만 적 사단은 아직 5에 있다. 4는 뒤늦게 열린 별개 적지다.
        g.step(&[direct(ours(), 3, 6), direct(enemy(), 4, 4)]);
        assert!(g.mine(5) && g.mine(6) && !g.mine(4));
        let expected = if capital.is_some() {
            Mission::Mainland(cells(&[5]))
        } else {
            Mission::Pocket(cells(&[5]))
        };
        assert_eq!(g.a().queue, [expected, Mission::Occupy(cells(&[7]))]);
        g.state = State::decode(&g.state.to_bytes()).expect("defender in captured province");
        for _ in 0..12 {
            if !g.state.divisions[0].retreating {
                break;
            }
            assert_eq!(g.a().queue.len(), 2);
            // 남은 대상지를 차지하고, 후퇴하는 적은 쫓지 않는다.
            assert_eq!(g.state.divisions[1].location, p(6));
            g.step(&[]);
        }
        assert_eq!(g.state.divisions[0].location, p(4));
        assert_eq!(g.a().queue, [Mission::Occupy(cells(&[7]))]);
        g.idle(3);
        assert!(g.mine(5) && !g.mine(4));
    }
}
