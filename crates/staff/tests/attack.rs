//! 실제 이동과 점령으로 군단의 대기, 재개, 사단 배치와 목표 불변성을 확인한다.

mod common;

use common::table::{Army, Command, Engine, State};
use sim::testkit::{add_army, add_division, add_island, grid};
use sim::{ArmyId, DivisionId, FactionId, ProvinceId, World};
use staff::{Assignment, Mission, Order, Task, Wait};

const A: ArmyId = ArmyId(1);
/// 군단이 하나인 판에서 처음 만든 야전군.
const FIELD: ArmyId = ArmyId(20);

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
    world.unit_types[0].speed = 40;
    // 적은 사단이 없어도 남은 시설로 버틴다(rules.md §10).
    world.provinces[width * height - 1].factory = 1;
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
        queue(A, 1, Task::Destroy(p(4))),
        queue(A, 2, Task::Front(p(3))),
        queue(A, 3, occupy(&[1, 6])),
    ]);
    game.idle(3);
    assert!(!game.mine(4));
    assert_eq!(game.a().wait, Some(Wait::Start));
    game.step(&[start(A)]);
    assert!(game.mine(4));
    assert!(matches!(&game.a().queue[1],Mission::Front { edges, .. } if edges==&[(p(4),p(5))]));
    game.idle(14);
    assert!(game.a().running && game.mine(7));
    assert_eq!(game.a().queue, [Mission::Occupy(cells(&[1, 6]))]);
}

#[test]
fn lost_pocket_fails_even_if_resealed_while_waiting() {
    let mut w = field(10, 2, &[]);
    w.initial_control[1] = Some(enemy());
    w.initial_control[3] = Some(enemy());
    // 1과 3은 독립된 포위 지역이다. 4를 잃을 때만 3에서 5 쪽의 본토로 통한다.
    add_division(&mut w, 1, 5, None);
    add_division(&mut w, 0, 14, None);
    add_division(&mut w, 0, 0, None);
    let mut g = Game::new(w);
    g.launch(&[Task::Destroy(p(1)), Task::Destroy(p(3)), occupy(&[2])]);
    g.step(&[direct(enemy(), 1, 4)]);
    assert_eq!(g.a().queue[1], Mission::Breached);
    assert!(g.a().running);
    g.state = g.state.reloaded();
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

/// 이슈 #34의 1. 다른 군단이 적의 본토를 가르는 길을 내는 중에 본토를 누르면, 그때 이어져 있는 본토
/// 전체를 바로 친다. 화면이 칠해 보이는 것도 지금의 통제권에서 구한 이 땅이다(화면도 같은
/// `designate`를 부른다. `crates/staff-client/tests/designator.rs`). 길이 난 뒤에는 갈라진 양쪽을 모두 계속 친다.
#[test]
fn a_mainland_clicked_while_another_corps_opens_a_way_is_hit_as_it_stands() {
    let mut w = field(6, 5, &[2]);
    let b = add_army(&mut w, 0, "B");
    add_division(&mut w, 0, 14, Some(b));
    w.unit_types[0].speed = 10;
    let mut g = Game::new(w);
    g.step(&[queue(b, 1, occupy(&[15, 16, 17])), start(b)]);
    g.idle(1);
    assert!((15..18).all(|at| !g.mine(at)), "길은 아직 나지 않았다");

    let area = |g: &Game| match &g.a().queue[0] {
        Mission::Mainland { area, .. } => area.clone(),
        other => panic!("{other:?}"),
    };
    let hostile =
        |g: &Game| -> Vec<ProvinceId> { (0..30).filter(|&at| !g.mine(at)).map(p).collect() };
    g.launch(&[Task::Destroy(p(5))]);
    assert_eq!(area(&g), hostile(&g));
    assert_eq!(area(&g).len(), 15);
    assert_eq!(g.state.divisions[0].assignment, Assignment::Occupy);

    while !(15..18).all(|at| g.mine(at)) {
        assert!(g.state.tick < 200, "길이 나지 않는다");
        g.idle(1);
        assert_eq!(area(&g), hostile(&g));
    }
    let rows: Vec<u32> = area(&g).iter().map(|at| at.0 / 6).collect();
    assert!(rows.contains(&1) && rows.contains(&3), "{rows:?}");
}

#[test]
fn losing_the_last_sweep_cell_cancels_only_that_order() {
    let mut w = field(6, 1, &[]);
    w.initial_control[1] = Some(enemy());
    w.provinces[2].factory = 1; // 사단이 없는 우리도 남은 시설로 버틴다
    add_division(&mut w, 1, 1, None);
    let b = add_army(&mut w, 0, "B");
    let mut g = Game::new(w);
    g.step(&[
        queue(A, 1, Task::Destroy(p(0))),
        start(A),
        queue(b, 1, Task::Front(p(2))),
        queue(b, 2, Task::Destroy(p(0))),
    ]);
    assert!(matches!(g.a().queue[0], Mission::Sweep { .. }));
    g.step(&[direct(enemy(), 1, 0)]);
    assert!(g.a().queue.is_empty() && g.a().sweep_lost);
    let b = &g.state.armies[1];
    assert!(b.sweep_lost && matches!(b.queue.as_slice(), [Mission::Front { .. }]));
    assert!(g.mine(2));
}

#[test]
fn losing_a_sweep_does_not_release_a_blocked_corps_to_its_parent() {
    for wait in [Wait::Failed, Wait::Paused] {
        let mut w = field(10, 1, &[]);
        w.initial_control[1] = Some(enemy());
        w.initial_control[3] = Some(enemy());
        add_division(&mut w, 1, 5, None);
        add_division(&mut w, 0, 2, Some(A));
        add_division(&mut w, 1, 1, None);
        let mut g = Game::new(w);
        g.step(&[op(Order::CreateField { army: A })]);
        let mut commands = vec![op(Order::MoveArmy {
            army: FIELD,
            destination: p(1),
        })];
        if wait == Wait::Failed {
            commands.extend([queue(A, 1, Task::Destroy(p(3))), direct(enemy(), 1, 4)]);
        }
        commands.push(queue(
            A,
            if wait == Wait::Failed { 2 } else { 1 },
            Task::Destroy(p(0)),
        ));
        if wait == Wait::Paused {
            commands.extend([start(A), op(Order::Stop { army: A })]);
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
    add_island(&mut w, 1);
    let mut g = Game::new(w);
    g.step(&[op(Order::CreateField { army: A })]);
    g.step(&[
        op(Order::MoveArmy {
            army: FIELD,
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
    g.step(&[op(Order::Cancel { army: A })]);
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
            for faction in &mut g.state.factions {
                faction.raised.push(0);
            }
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
    let mut g = Game::new(field(6, 1, &[0]));
    g.launch(&[Task::Front(p(2)), occupy(&[5])]);
    g.state.divisions.clear();
    g.idle(1);
    assert_eq!(g.a().wait, Some(Wait::NoDivisions));
    assert_eq!(g.a().queue.len(), 2);
    g.step(&[op(Order::MoveArmy {
        army: A,
        destination: p(0),
    })]);
    assert_eq!(g.a().destination, Some(p(0)));
    assert_eq!((g.a().queue.len(), g.a().running), (2, false));
    assert_eq!(g.a().wait, Some(Wait::NoDivisions));
}

#[test]
fn a_soldier_with_direct_orders_retains_its_path_after_corps_cancel() {
    let mut g = Game::new(field(8, 1, &[0]));
    g.step(&[queue(A, 1, occupy(&[1])), start(A), direct(ours(), 1, 6)]);
    g.step(&[op(Order::Cancel { army: A })]);
    assert_eq!(g.state.divisions[0].assignment, Assignment::Manual);
    g.idle(6);
    assert!(g.mine(6));
}

#[test]
fn destroy_waits_for_the_last_retreating_defender_without_chasing_it() {
    for mainland in [false, true] {
        let mut w = field(8, 1, &[]);
        // 공장이 있는 3이 본토면 5·6은 포위 지역이다.
        w.provinces[3].factory = u8::from(!mainland);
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
        g.launch(&[Task::Destroy(p(5)), occupy(&[7])]);
        assert!(g.state.divisions[0].retreating);
        // 5·6을 확보하지만 적 사단은 아직 5에 있다. 4는 뒤늦게 열린 별개 적지다.
        g.step(&[direct(ours(), 3, 6), direct(enemy(), 4, 4)]);
        assert!(g.mine(5) && g.mine(6) && !g.mine(4));
        let (nation, area) = (enemy(), cells(&[5]));
        let expected = if mainland {
            Mission::Mainland { nation, area }
        } else {
            Mission::Pocket {
                nation: Some(nation),
                area,
            }
        };
        assert_eq!(g.a().queue, [expected, Mission::Occupy(cells(&[7]))]);
        g.state = g.state.reloaded();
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

#[test]
fn a_front_ends_with_its_nation_and_does_not_move_to_another() {
    // 0~2는 우리, 3은 b, 4·5는 우리, 6~8은 c다. 3을 누른 전선은 b와의 국경만, 양쪽에서 맡는다.
    let mut w = grid(9, 1, 3, 0);
    w.unit_types[0].speed = 40;
    assert_eq!(add_army(&mut w, 0, "A"), A);
    for at in [4, 5] {
        w.initial_control[at] = Some(ours());
    }
    add_division(&mut w, 0, 1, Some(A));
    add_division(&mut w, 0, 5, Some(A));
    let mut g = Game::new(w);
    g.launch(&[Task::Front(p(3)), occupy(&[4])]);
    let front = &g.a().queue[0];
    let Mission::Front { edges, .. } = front else {
        panic!("{front:?}")
    };
    assert_eq!(front.nations(), [enemy()]);
    assert_eq!(edges, &[(p(2), p(3)), (p(4), p(3))]);
    assert_eq!(g.a().ended, None);
    // b의 마지막 칸을 빼앗으면 전선은 끝났다고 알리고 다음 명령으로 간다. c와의 국경으로 옮겨 가지 않는다.
    g.step(&[direct(ours(), 1, 3)]);
    g.idle(3);
    assert!(g.mine(3));
    assert_eq!(g.a().ended, Some((1, staff::Ending::Front)));
    assert_eq!(g.a().queue, [Mission::Occupy(cells(&[4]))]);
    // 새 작전을 주면 알림을 지운다.
    g.step(&[op(Order::Replace {
        army: A,
        order_id: 2,
        task: Task::Front(p(5)),
    })]);
    assert_eq!(g.a().ended, None);
}

#[test]
fn a_destroy_ends_with_its_nation_and_a_new_operation_forgets_it() {
    // 0~2는 우리, 3은 b, 4·5는 우리, 6~8은 c다. b의 땅은 3 한 칸이다.
    let mut w = grid(9, 1, 3, 0);
    w.unit_types[0].speed = 40;
    assert_eq!(add_army(&mut w, 0, "A"), A);
    for at in [4, 5] {
        w.initial_control[at] = Some(ours());
    }
    add_division(&mut w, 0, 0, Some(A));
    let mut g = Game::new(w);
    g.launch(&[Task::Destroy(p(3))]);
    assert!(matches!(&g.a().queue[0], Mission::Mainland { nation, .. } if *nation == enemy()));
    assert_eq!(g.a().ended, None);
    g.idle(6);
    assert!(g.mine(3));
    assert_eq!(g.a().ended, Some((1, staff::Ending::Destroy)));
    assert!(g.a().queue.is_empty());
    g.step(&[queue(A, 2, Task::Front(p(5)))]);
    assert_eq!(g.a().ended, None);
}

/// 항복한 나라를 맡았던 전선은 끝났다고 알린다. 넘겨받은 땅의 끝에 맞닿은 다음 나라로 옮겨 가지
/// 않고, 사단은 서 있던 자리에 남는다(이슈 #46의 장면 8).
#[test]
fn operations_against_a_nation_that_surrendered_are_over() {
    // 0~3은 우리, 4~7은 b, 8~11은 c다. b의 시설은 4에 다섯, 7에 하나라 4를 잃으면 항복한다.
    let mut w = grid(12, 1, 3, 0);
    w.unit_types[0].speed = 40;
    w.surrender_below = Some(200);
    for (at, level) in [(4, 5), (5, 0), (6, 0), (7, 1)] {
        w.provinces[at].factory = level;
    }
    assert_eq!(add_army(&mut w, 0, "A"), A);
    let b = add_army(&mut w, 0, "B");
    add_division(&mut w, 0, 3, Some(A));
    add_division(&mut w, 0, 2, Some(b));
    add_division(&mut w, 0, 3, None);
    add_division(&mut w, 1, 7, None);
    let mut g = Game::new(w);
    g.launch(&[Task::Front(p(4))]);
    g.step(&[queue(b, 1, Task::Destroy(p(7))), direct(ours(), 3, 4)]);
    let defeat = g.state.factions[enemy().index()].defeat;
    let defeat = defeat.expect("4를 빼앗긴 틱에 항복한다");
    assert_eq!((defeat.heir, defeat.left), (Some(ours()), 3));
    assert!((5..8).all(|at| g.mine(at)));
    assert_eq!(g.state.divisions.len(), 3);

    g.idle(2);
    assert_eq!(g.a().ended, Some((1, staff::Ending::Front)));
    assert_eq!(g.state.armies[1].ended, Some((1, staff::Ending::Destroy)));
    assert!(g.state.armies[..2].iter().all(|a| a.queue.is_empty()));
    let stand: Vec<_> = g.state.divisions.iter().map(|d| d.location).collect();
    g.idle(5);
    let still: Vec<_> = g.state.divisions.iter().map(|d| d.location).collect();
    assert_eq!(still, stand);
    assert_eq!((stand[0], stand[2]), (p(3), p(4)));
}
