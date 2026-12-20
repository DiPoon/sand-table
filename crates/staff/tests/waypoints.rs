//! 우클릭으로 쌓아 두는 목적지(rules.md §1).

mod common;

use common::table::{Command, Engine, State};
use sim::testkit::{add_army, add_division, grid, idle_factories, without_products};
use sim::{ArmyId, DivisionId, FactionId, Membership, ProvinceId, World};
use staff::{Assignment, MAX_WAYPOINTS, Order, Refusal, Task, Wait};

const A: ArmyId = ArmyId(1);

fn p(id: u32) -> ProvinceId {
    ProvinceId(id)
}

fn side(index: usize) -> FactionId {
    FactionId::from_index(index)
}

fn go(division: u32, to: u32) -> Order {
    Order::Move {
        division: DivisionId(division),
        destination: p(to),
    }
}

fn then(division: u32, to: u32) -> Order {
    Order::MoveNext {
        division: DivisionId(division),
        destination: p(to),
    }
}

fn gather(army: ArmyId, to: u32) -> Order {
    Order::MoveArmy {
        army,
        destination: p(to),
    }
}

fn then_gather(army: ArmyId, to: u32) -> Order {
    Order::MoveArmyNext {
        army,
        destination: p(to),
    }
}

/// `width × height`의 평지. 왼쪽 반이 진영 0의 것이고, 네 귀퉁이에 허브가 있다. 사단은 (진영, 칸)
/// 순서대로 번호 1, 2, …를 받고, 진영 0의 사단은 군단 A에 든다.
fn board(width: usize, height: usize, troops: &[(usize, usize)]) -> World {
    let mut world = grid(width, height, 2, 0);
    for at in [0, width - 1, width * (height - 1), width * height - 1] {
        world.provinces[at].hub = 1;
    }
    without_products(&mut world);
    idle_factories(&mut world, &[0, width - 1]); // 사단이 없는 쪽도 판에 남는다
    assert_eq!(add_army(&mut world, 0, "A"), A);
    for &(faction, at) in troops {
        add_division(&mut world, faction, at, (faction == 0).then_some(A));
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

    fn step(&mut self, orders: &[Order]) {
        assert_eq!(self.try_step(orders), []);
    }

    fn try_step(&mut self, orders: &[Order]) -> Vec<Refusal> {
        let commands: Vec<_> = orders.iter().cloned().map(ours).collect();
        let result = self.engine.step(&mut self.state, &commands);
        self.state.check(self.engine.world()).expect("유효한 상태");
        result.rejections.iter().map(|r| r.reason).collect()
    }

    fn until(&mut self, what: &str, done: impl Fn(&State) -> bool) {
        let limit = self.state.tick + 400;
        while !done(&self.state) {
            assert!(self.state.tick < limit, "{what}: {:?}", self.state);
            self.step(&[]);
        }
    }

    fn d(&self, id: u32) -> &common::table::Division {
        self.state.division(DivisionId(id)).expect("살아 있다")
    }

    fn d_mut(&mut self, id: u32) -> &mut common::table::Division {
        let index = self.state.division_index(DivisionId(id));
        &mut self.state.divisions[index.expect("살아 있다")]
    }
}

fn ours(order: Order) -> Command {
    Command {
        faction: side(0),
        order,
    }
}

/// 쌓은 차례로 들른다. 40km를 보병이 10틱에 걷고, 닿은 다음 틱에 바로 다음으로 나선다.
#[test]
fn a_division_visits_the_queued_provinces_in_turn() {
    let mut g = Game::new(board(8, 1, &[(0, 0)]));
    g.step(&[go(1, 1), then(1, 3), then(1, 2), then(1, 2)]);
    assert_eq!(g.d(1).waypoints, [p(3), p(2)], "같은 곳을 거듭 쌓지 않는다");
    let mut visited = Vec::new();
    while g.d(1).assignment == Assignment::Manual {
        assert!(g.state.tick < 100);
        g.step(&[]);
        if visited.last().map(|&(_, at)| at) != Some(g.d(1).location) {
            visited.push((g.state.tick, g.d(1).location));
        }
    }
    let walked: Vec<_> = visited[1..].to_vec();
    assert_eq!(walked, [(10, p(1)), (20, p(2)), (30, p(3)), (40, p(2))]);
    assert_eq!(g.d(1).path, []);
}

/// 적 칸은 이긴 뒤에 다음으로 간다. 그다음 적지 앞에서는 조직력이 차기를 기다렸다가 이어 간다.
#[test]
fn an_enemy_province_is_won_before_the_next() {
    let mut g = Game::new(board(8, 1, &[(0, 3), (0, 3), (1, 4)]));
    g.step(&[go(1, 4), go(2, 4), then(1, 5)]);
    g.until("in battle", |s| s.provinces[4].in_battle);
    for _ in 0..5 {
        g.step(&[]);
        assert_eq!((g.d(1).location, g.d(1).waypoints.len()), (p(4), 1));
    }
    g.until("won", |s| s.controller(p(4)) == Some(side(0)));
    g.d_mut(1).org = 100;
    g.step(&[]);
    assert_eq!((g.d(1).path.front(), g.d(1).progress), (Some(&p(5)), 0));
    assert!(g.d(1).org < 250, "조직력이 모자라면 기다린다");
    g.until("it goes on by itself", |s| {
        s.controller(p(5)) == Some(side(0))
    });
    assert!(g.d(1).waypoints.is_empty());
}

/// 쌓지 않는 명령과 정지는 쌓아 둔 것을 모두 지운다. 직접 받은 명령이 없으면 쌓는 명령도 바로
/// 떠나는 명령이다.
#[test]
fn a_plain_order_replaces_everything() {
    for (order, path) in [(go(1, 3), vec![p(1), p(2), p(3)]), (go(1, 0), vec![])] {
        let mut g = Game::new(board(8, 1, &[(0, 0)]));
        g.step(&[then(1, 1), then(1, 3)]);
        assert_eq!((g.d(1).path.len(), g.d(1).waypoints.len()), (1, 1));
        g.step(&[order]);
        assert_eq!(g.d(1).path, path);
        assert!(g.d(1).waypoints.is_empty());
    }
    // 군단의 작전을 따르던 사단이면 작전을 떠나 바로 간다.
    let mut g = Game::new(board(8, 1, &[(0, 0)]));
    let queue = Order::Queue {
        army: A,
        order_id: 1,
        task: Task::Front(p(3)),
    };
    g.step(&[queue, Order::Start { army: A }]);
    g.step(&[then(1, 1)]);
    assert_eq!(
        (g.d(1).assignment, g.d(1).path.back()),
        (Assignment::Manual, Some(&p(1)))
    );
}

/// 후퇴하게 되면 쌓아 둔 것을 지운다.
#[test]
fn a_retreat_drops_the_queue() {
    let mut g = Game::new(board(8, 1, &[(0, 3), (1, 4)]));
    g.step(&[go(1, 4), then(1, 5), then(1, 0)]);
    g.until("in battle", |s| s.provinces[4].in_battle);
    g.d_mut(1).org = 1;
    g.until("it falls back", |s| s.divisions[0].retreating);
    assert!(g.d(1).waypoints.is_empty());
    g.until("it is back", |s| !s.divisions[0].retreating);
    for _ in 0..40 {
        g.step(&[]);
    }
    assert_eq!((g.d(1).location, g.d(1).path.len()), (p(3), 0));
}

/// 길은 쌓을 때가 아니라 떠날 때의 통제권으로 찾는다.
#[test]
fn the_route_is_found_when_it_sets_out() {
    let route = |taken: bool| {
        let mut g = Game::new(board(6, 2, &[(0, 0)]));
        g.step(&[go(1, 6), then(1, 2)]);
        if taken {
            // 아군 땅으로 가는 가장 싼 길(7, 8 또는 0, 1) 가운데 아래쪽이 적의 것이 된다.
            g.state.provinces[7].controller = Some(side(1));
        }
        g.until("it sets out", |s| s.divisions[0].waypoints.is_empty());
        g.d(1).path.iter().copied().collect::<Vec<_>>()
    };
    assert_eq!(route(true), [p(0), p(1), p(2)]);
    assert!(route(false).len() == 3);
}

/// 군단도 같다. 가용 사단이 모두 모여야 다음으로 간다.
#[test]
fn an_army_gathers_before_it_goes_on() {
    let mut g = Game::new(board(8, 1, &[(0, 0), (0, 1)]));
    g.step(&[gather(A, 2), then_gather(A, 3), then_gather(A, 1)]);
    assert_eq!(g.state.armies[0].waypoints, [p(3), p(1)]);
    g.until("the first is there", |s| s.divisions[1].location == p(2));
    assert_eq!(
        g.state.armies[0].destination,
        Some(p(2)),
        "나머지를 기다린다"
    );
    g.until("the next", |s| s.armies[0].destination == Some(p(3)));
    assert!(g.state.divisions.iter().all(|d| d.location == p(2)));
    g.until("the last", |s| s.armies[0].destination == Some(p(1)));
    g.until("the end", |s| s.armies[0].destination.is_none());
    assert!(g.state.divisions.iter().all(|d| d.location == p(1)));
    // 취소하거나 새로 우클릭하면 모두 지워진다. 작전을 등록하는 것은 목록에 더할 뿐이고, 실행해야 지워진다.
    let queue = Order::Queue {
        army: A,
        order_id: 1,
        task: Task::Front(p(3)),
    };
    for (order, left) in [
        (gather(A, 0), 0),
        (Order::Cancel { army: A }, 0),
        (queue, 1),
        (Order::Start { army: A }, 0),
    ] {
        g.step(&[gather(A, 2), then_gather(A, 3)]);
        assert_eq!(g.state.armies[0].waypoints.len(), 1);
        g.step(&[order]);
        assert_eq!(g.state.armies[0].waypoints.len(), left);
    }
}

/// 집결하다 물러난 사단은 군단이 다음으로 가도 회복한 다음에 새 집결지로 따라간다.
#[test]
fn a_division_that_fell_back_follows_to_the_next_goal() {
    let mut g = Game::new(board(8, 1, &[(0, 3), (0, 3), (0, 3), (1, 4)]));
    g.step(&[gather(A, 4), then_gather(A, 3), then_gather(A, 5)]);
    g.until("in battle", |s| s.divisions[0].entry.is_some());
    g.d_mut(1).org = 1;
    g.until("it falls back", |s| s.divisions[0].retreating);
    // 물러나는 동안 나머지가 이긴 것으로 한다.
    g.state.divisions.retain(|d| d.faction == side(0));
    g.until("the army goes on", |s| {
        s.armies[0].destination == Some(p(3))
    });
    let d = g.d(1);
    assert!(d.retreating);
    assert_eq!((d.assignment, d.post), (Assignment::Recovering, Some(p(3))));
    g.until("all reach the last goal", |s| {
        s.armies[0].destination.is_none()
    });
    assert!(g.state.divisions.iter().all(|d| d.location == p(5)));
}

/// 군단의 집결을 먼저 끝내고 나서 야전군이 다 모였는지 본다: 막 복귀한 군단을 두고 야전군만 떠나지
/// 않는다.
#[test]
fn a_field_army_counts_a_new_corps_that_just_returned() {
    let mut g = Game::new(board(8, 1, &[(0, 1), (0, 2)]));
    let new = Order::Assign {
        divisions: vec![DivisionId(2)],
        to: Membership::New,
    };
    g.step(&[new, Order::CreateField { army: A }]);
    let corps = g.d(2).army.expect("새 군단");
    let field = g.state.armies[0].parent.expect("야전군");
    let attach = Order::AttachCorps {
        army: corps,
        field: Some(field),
    };
    // 둘은 같은 틱에 저마다의 집결지에 닿는다.
    g.step(&[
        attach,
        gather(field, 2),
        then_gather(field, 0),
        gather(corps, 3),
    ]);
    g.until("the corps is back", |s| {
        s.army(corps).unwrap().destination.is_none()
    });
    assert_eq!(g.state.army(field).unwrap().destination, Some(p(2)));
    assert_eq!(g.d(1).location, p(2));
}

/// 여덟까지 쌓는다. 없는 곳과 땅으로 이어지지 않은 곳은 받지 않는다.
#[test]
fn the_queue_is_checked() {
    let mut world = board(8, 2, &[(0, 0), (1, 7)]);
    // 칸 2와 10을 물로 만들어 왼쪽의 네 칸을 섬으로 떼어 낸다.
    let mut lake = world.terrains[0].clone();
    lake.passable = false;
    world.terrains.push(lake);
    for at in [2, 10] {
        world.provinces[at].terrain = sim::TerrainId(1);
    }
    let mut g = Game::new(world);
    let full = [Refusal::PlanFull];
    let next_of_army = |_, to| then_gather(A, to);
    type Next = fn(u32, u32) -> Order;
    let cases: [(Order, Next); 2] = [(go(1, 1), then), (gather(A, 1), next_of_army)];
    for (first, next) in cases {
        g.step(&[first]);
        assert_eq!(g.try_step(&[next(1, 3)]), [Refusal::NoPath]);
        assert_eq!(g.try_step(&[next(1, 2)]), [Refusal::NoPath]);
        assert_eq!(g.try_step(&[next(1, 99)]), [Refusal::UnknownProvince]);
        let tour = [9, 8, 9, 8, 9, 8, 9, 8];
        assert_eq!(tour.len(), MAX_WAYPOINTS);
        g.step(&tour.map(|to| next(1, to)));
        assert_eq!(g.try_step(&[next(1, 9)]), full);
        g.step(&[next(1, 8)]); // 마지막과 같은 곳은 새로 쌓이지 않는다
    }
    assert_eq!(g.try_step(&[then(2, 1)]), [Refusal::NotYourDivision]);
}

/// 멈춘 동안 접수한 것 뒤에 쌓는 것으로 보고 검증한다.
#[test]
fn pending_moves_count() {
    let mut g = Game::new(board(8, 1, &[(0, 0), (0, 0)]));
    let mut pending = vec![ours(go(1, 1))];
    let mut to = [3, 2].into_iter().cycle();
    for _ in 0..MAX_WAYPOINTS {
        let next = ours(then(1, to.next().expect("끝이 없다")));
        let checked = g.engine.validate_pending(&g.state, &next, pending.iter());
        assert_eq!(checked, Ok(()));
        pending.push(next);
    }
    let check = |g: &mut Game, pending: &[Command], order| {
        let command = ours(order);
        g.engine
            .validate_pending(&g.state, &command, pending.iter())
    };
    let last = to.next().expect("끝이 없다");
    assert_eq!(
        check(&mut g, &pending, then(1, last)),
        Err(Refusal::PlanFull)
    );
    assert_eq!(
        check(&mut g, &pending, then(2, last)),
        Ok(()),
        "다른 사단은 따로다"
    );
    pending.push(ours(go(1, 1)));
    assert_eq!(
        check(&mut g, &pending, then(1, last)),
        Ok(()),
        "새 명령이 모두 지웠다"
    );
    let commands = pending.clone();
    assert!(g.engine.step(&mut g.state, &commands).rejections.is_empty());
}

/// 갈 수 있는 사단이 하나도 없는 집결은 지금처럼 까닭을 보이고 기다린다.
#[test]
fn an_unreachable_first_goal_still_waits() {
    let mut world = board(8, 1, &[(0, 0)]);
    let mut lake = world.terrains[0].clone();
    lake.passable = false;
    world.terrains.push(lake);
    world.provinces[2].terrain = sim::TerrainId(1);
    let mut g = Game::new(world);
    g.step(&[gather(A, 3)]);
    assert_eq!(g.state.armies[0].wait, Some(Wait::NoPath));
}
