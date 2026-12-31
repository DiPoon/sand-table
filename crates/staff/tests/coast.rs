//! 내 땅의 전선이 해안도 지키는 것(operations.md §5.2): 어디에 몇이 서는가, 앞바다에 온 적에게 누가 가는가.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

mod common;

use common::table::{Command, Engine, State};
use sim::testkit::{add_army, add_division, flood, grid, infantry, warship, without_products};
use sim::{ArmyId, DivisionId, FactionId, ProvinceId, World};
use staff::{Mission, Order, Refusal, Task};

const A: ArmyId = ArmyId(1);
/// 진영 1의 군단.
const FOE: ArmyId = ArmyId(2);

fn p(id: usize) -> ProvinceId {
    ProvinceId::from_index(id)
}

/// 줄마다 한 글자가 한 칸이다: `A`는 진영 0의 땅, `B`는 진영 1의 땅, `~`는 바다. 위아래와 옆으로 이어진다. 시설은
/// `built`(칸, 공장, 허브)에만 있다.
fn chart(rows: &[&str], built: &[(usize, u8, u8)]) -> World {
    let width = rows[0].len();
    let mut world = grid(width, rows.len(), 2, 0);
    without_products(&mut world);
    world.unit_types = vec![infantry(), warship()];
    let cells: Vec<char> = rows.iter().flat_map(|row| row.chars()).collect();
    for (at, cell) in cells.iter().enumerate() {
        world.provinces[at].hub = 0;
        world.provinces[at].factory = 0;
        world.initial_control[at] = match cell {
            'A' => Some(FactionId::from_index(0)),
            'B' => Some(FactionId::from_index(1)),
            _ => None,
        };
    }
    for at in (0..cells.len()).filter(|&at| cells[at] == '~') {
        let (row, column) = (at / width, at % width);
        let beside = |n: usize| (n / width).abs_diff(row) + (n % width).abs_diff(column) == 1;
        let near: Vec<usize> = (0..cells.len()).filter(|&n| beside(n)).collect();
        flood(&mut world, at, &near);
    }
    for &(at, factory, hub) in built {
        world.provinces[at].factory = factory;
        world.provinces[at].hub = hub;
    }
    add_army(&mut world, 0, "A");
    add_army(&mut world, 1, "B");
    world
}

struct Game {
    engine: Engine,
    state: State,
    ours: usize,
}

impl Game {
    /// 진영 0의 군단 A의 사단들이 1번부터, 진영 1의 사단들이 그다음 번호를 받는다.
    fn new(mut world: World, ours: &[usize], theirs: &[usize]) -> Self {
        for &at in ours {
            add_division(&mut world, 0, at, Some(A));
        }
        for &at in theirs {
            add_division(&mut world, 1, at, Some(FOE));
        }
        let mut engine = Engine::new(world);
        let state = engine.initial_state(1);
        let ours = ours.len();
        Self {
            engine,
            state,
            ours,
        }
    }

    fn order(&mut self, faction: usize, order: Order) -> Vec<Refusal> {
        let faction = FactionId::from_index(faction);
        let command = Command { faction, order };
        let result = self.engine.step(&mut self.state, &[command]);
        result.rejections.into_iter().map(|r| r.reason).collect()
    }

    /// 군단 A에 작전을 맡기고 실행한다.
    fn operate(&mut self, task: Task) -> Vec<Refusal> {
        let order_id = 1;
        let army = A;
        let refused = self.order(
            0,
            Order::Queue {
                army,
                order_id,
                task,
            },
        );
        if refused.is_empty() {
            assert_eq!(self.order(0, Order::Start { army }), []);
        }
        refused
    }

    fn wait(&mut self, ticks: usize) {
        for _ in 0..ticks {
            self.engine.step(&mut self.state, &[]);
        }
    }

    /// 우리 사단이 선 칸. 번호 순으로 가지런히 한 것이다.
    fn stands(&self) -> Vec<usize> {
        let ours = (1..=self.ours).map(|id| DivisionId(u32::try_from(id).unwrap()));
        let ours = ours.filter_map(|id| self.state.division(id));
        let mut at: Vec<_> = ours.map(|d| d.location.index()).collect();
        at.sort_unstable();
        at
    }

    fn count(&self, at: usize) -> usize {
        self.stands().iter().filter(|&&p| p == at).count()
    }

    fn mission(&self) -> &Mission {
        let army = self.state.armies.iter().find(|a| a.id == A).unwrap();
        army.queue.first().unwrap()
    }

    /// 전선이 맡은 해안: 값진 항구, 먼저 채울 해안, 나머지.
    fn coast(&self) -> [Vec<usize>; 3] {
        let Mission::Front { coast, .. } = self.mission() else {
            panic!("{:?}", self.mission())
        };
        [&coast.ports, &coast.near, &coast.rest]
            .map(|cells| cells.iter().map(|p| p.index()).collect())
    }

    fn due(&self) -> Vec<usize> {
        let due = self.state.due_ports(FactionId::from_index(0));
        due.iter().map(|p| p.index()).collect()
    }
}

/// 국경이 없는 땅. 해안은 3, 10, 17, 24, 31이고, 항구는 17이다.
fn island() -> World {
    let rows = ["AAAA~~B"; 5];
    chart(&rows, &[(17, 1, 1), (7, 1, 0), (6, 1, 0)])
}

/// 국경이 없으면 값진 항구, 그 둘레, 나머지 해안의 차례로 서고, 남으면 다시 항구부터 겹친다.
#[test]
fn an_island_is_held_from_its_port_outwards() {
    let stands = |n: usize| {
        let mut g = Game::new(island(), &vec![15; n], &[]);
        assert_eq!(g.operate(Task::Front(p(0))), []);
        g.wait(200);
        assert_eq!(g.coast(), [vec![17], vec![10, 24], vec![3, 31]]);
        assert_eq!(g.state.told(A), None, "{n}");
        g.stands()
    };
    assert_eq!(stands(1), [17]);
    assert_eq!(stands(3), [10, 17, 24]);
    assert_eq!(stands(5), [3, 10, 17, 24, 31]);
    assert_eq!(stands(7), [3, 10, 10, 17, 17, 24, 31]);
}

/// 위는 적과의 국경 여섯 칸(6~11), 아래는 해안 여섯 칸(12~17)이다. 항구는 13(공장 1)과 16(공장 2)이다.
fn mixed() -> World {
    let rows = ["BBBBBB", "AAAAAA", "AAAAAA", "~~~~~~", "~~~~~~", "BBBBBB"];
    chart(&rows, &[(13, 1, 3), (16, 2, 3), (0, 1, 0)])
}

/// 국경이 있으면 사단의 15%(버림)를 값진 항구부터 먼저 떼어 두고, 나머지는 국경에 선다. 국경의 칸마다 둘이 되면 그다음이 해안에
/// 선다.
#[test]
fn a_land_with_a_border_sets_a_share_aside_for_its_ports() {
    let stands = |n: usize| {
        let mut g = Game::new(mixed(), &vec![8; n], &[]);
        assert_eq!(g.operate(Task::Front(p(6))), []);
        g.wait(200);
        let border = (6..12).map(|at| g.count(at)).sum::<usize>();
        (border, g.count(16), g.count(13), g.due())
    };
    // 일곱보다 적으면 국경에만 선다. 몫 밖의 항구는 빈 곳으로 세지 않는다.
    assert_eq!(stands(6), (6, 0, 0, vec![]));
    assert_eq!(stands(7), (6, 1, 0, vec![16]));
    assert_eq!(stands(13), (12, 1, 0, vec![16]));
    assert_eq!(stands(14), (12, 1, 1, vec![16, 13]));
    // 국경에 둘씩 서고 남은 둘은 항구의 둘레로 간다.
    let mut g = Game::new(mixed(), &[8; 16], &[]);
    assert_eq!(g.operate(Task::Front(p(6))), []);
    g.wait(200);
    let shore: Vec<_> = (12..18).map(|at| g.count(at)).collect();
    assert_eq!(shore.iter().sum::<usize>(), 4, "{shore:?}");
    assert_eq!((g.count(13), g.count(16)), (1, 1));
}

/// 적의 땅을 누른 전선과 국경만 맡는 전선은 해안에 서지 않는다.
#[test]
fn other_fronts_leave_the_coast_alone() {
    for task in [Task::Front(p(0)), Task::Border(p(6))] {
        let mut g = Game::new(mixed(), &[8; 16], &[]);
        assert_eq!(g.operate(task), []);
        g.wait(200);
        assert_eq!(g.coast(), [vec![], vec![], vec![]]);
        assert_eq!((6..12).map(|at| g.count(at)).sum::<usize>(), 16);
        assert_eq!(g.due(), []);
    }
}

/// 바다를 누르면 거기에 닿은 내 땅의 해안만 맡고, 모든 사단이 거기 선다. 내 땅에 닿지 않는 바다는 거부한다.
#[test]
fn a_front_of_the_sea_holds_only_the_coast() {
    let mut g = Game::new(mixed(), &[8; 6], &[]);
    assert_eq!(g.operate(Task::Front(p(26))), [Refusal::InvalidLine]);
    assert_eq!(g.operate(Task::Front(p(20))), []);
    g.wait(200);
    assert_eq!(g.stands(), [12, 13, 14, 15, 16, 17]);
    assert!(matches!(g.mission(), Mission::Front { edges, .. } if edges.is_empty()));
    assert_eq!(g.due(), [16, 13]);
}

/// 다른 나라의 해안에 닿지 않는 바다로는 올 적이 없다. 지키지 않는다.
#[test]
fn a_closed_sea_is_not_guarded() {
    let rows = ["AAAAB", "A~~AB", "AAAAB"];
    let mut g = Game::new(chart(&rows, &[(0, 1, 1), (4, 1, 0)]), &[0; 6], &[]);
    assert_eq!(g.operate(Task::Front(p(0))), []);
    assert_eq!(g.coast(), [vec![], vec![], vec![]]);
}

/// 막힌 바다와 열린 바다가 함께 있으면 열린 바다의 해안만 지킨다. 다른 나라에 바로 닿지 않는 바다 칸(11)도 배로 이어져 있으면 열린
/// 바다다. 두 바다 사이의 내 땅(10)은 둘을 잇지 않는다.
#[test]
fn only_the_sea_that_leads_to_others_is_guarded() {
    let rows = ["AAAAAAA", "A~~A~~B", "AAAAAAA"];
    let mut g = Game::new(chart(&rows, &[(0, 1, 1), (13, 1, 0)]), &[0; 6], &[]);
    assert_eq!(g.operate(Task::Front(p(0))), []);
    let mut coast = g.coast().concat();
    coast.sort_unstable();
    assert_eq!(coast, [4, 5, 10, 18, 19]);
}

/// 앞바다에 적의 사단이 보이면 하나 많이 부르고, 돌아가면 저마다 제자리로 돌아간다.
#[test]
fn those_near_by_go_where_the_enemy_is_seen_at_sea() {
    let mut g = Game::new(island(), &[15; 5], &[6, 6]);
    assert_eq!(g.operate(Task::Front(p(0))), []);
    g.wait(200);
    assert_eq!(g.stands(), [3, 10, 17, 24, 31]);
    let sail = |to: usize| Order::MoveArmy {
        army: FOE,
        destination: p(to),
    };
    assert_eq!(g.order(1, sail(4)), []);
    g.wait(60);
    // 바다 4는 해안 3에 닿는다. 적이 둘이므로 셋이 선다.
    assert_eq!(g.state.division(DivisionId(6)).unwrap().location, p(4));
    assert_eq!(g.count(3), 3);
    // 나머지 둘은 항구부터 지킨다.
    assert_eq!(g.count(17), 1);
    assert_eq!(g.order(1, sail(6)), []);
    g.wait(200);
    assert_eq!(g.stands(), [3, 10, 17, 24, 31]);
}

/// 다섯 칸보다 먼 사단은 부르지 않는다. 멀리 있으면 국경의 제자리에 남는다.
#[test]
fn those_far_away_are_not_called() {
    // 국경은 6과 7 사이, 해안은 0이다. 항구가 없어서 사단은 모두 국경에 선다.
    let rows = |land: usize| ["~", "~", &"A".repeat(land), "B"].concat();
    let called = |land: usize| {
        let row = format!("B{}", rows(land));
        let world = chart(&[&row], &[(3, 1, 0), (0, 1, 0)]);
        let border = 2 + land;
        let mut g = Game::new(world, &[border; 2], &[2]);
        assert_eq!(g.operate(Task::Front(p(border))), []);
        g.wait(100);
        g.count(3)
    };
    assert_eq!(called(6), 2);
    assert_eq!(called(7), 0);
}

/// 국경이 모두 없어져도 해안이 남아 있으면 전선은 끝나지 않고, 사단은 해안으로 간다.
#[test]
fn it_goes_on_with_the_coast_when_the_border_is_gone() {
    let rows = ["BAAA~~B"];
    let world = chart(&rows, &[(1, 1, 0), (3, 1, 1), (6, 1, 0)]);
    let mut g = Game::new(world, &[2, 2], &[]);
    assert_eq!(g.operate(Task::Front(p(2))), []);
    g.wait(60);
    assert_eq!(g.stands(), [1, 1]);
    g.state.provinces[0].controller = Some(FactionId::from_index(0));
    g.wait(60);
    assert_eq!(g.stands(), [3, 3]);
    assert_eq!(g.state.told(A), None);
}

/// 항구를 새로 지으면 거기에도 선다.
#[test]
fn a_new_port_is_manned() {
    let rows = ["AAAAAA", "~~~~~~", "~~~~~~", "BBBBBB"];
    let world = chart(&rows, &[(0, 1, 1), (18, 1, 0)]);
    let mut g = Game::new(world, &[2], &[]);
    assert_eq!(g.operate(Task::Front(p(2))), []);
    g.wait(100);
    assert_eq!(g.stands(), [0]);
    g.state.provinces[0].hub = 0;
    g.state.provinces[5].hub = 3;
    g.state.provinces[5].factory = 1;
    g.wait(150);
    assert_eq!(g.coast()[0], [5]);
    assert_eq!(g.stands(), [5]);
}

/// 다시 접속해도 항구와 해안에 선 사단은 움직이지 않는다. 적이 앞바다에 있어 불려 간 사단도 그렇다.
#[test]
fn a_return_moves_nobody_off_the_coast() {
    for (world, from, foes) in [
        (island(), 15, vec![]),
        (island(), 15, vec![4, 4]),
        (mixed(), 8, vec![]),
        (mixed(), 8, vec![18]),
    ] {
        for n in [5, 9, 16] {
            let mut g = Game::new(world.clone(), &vec![from; n], &foes);
            let at = p(if from == 8 { 6 } else { 0 });
            assert_eq!(g.operate(Task::Front(at)), []);
            g.wait(200);
            let before = g.stands();
            for _ in 0..3 {
                g.state = g.state.reloaded();
                g.wait(1);
                let walking = g.state.divisions.iter().filter(|d| !d.path.is_empty());
                assert_eq!(walking.count(), 0, "{n} {foes:?}");
            }
            g.wait(50);
            assert_eq!(g.stands(), before, "{n} {foes:?}");
        }
    }
}

/// 야전군이면 국경과 해안을 군단끼리 나눈다. 군단이 둘이어도 자리는 하나일 때와 같다.
#[test]
fn a_field_army_shares_the_coast_out() {
    let mut world = island();
    let b = add_army(&mut world, 0, "C");
    for at in [15, 15] {
        add_division(&mut world, 0, at, Some(b));
    }
    for at in [15, 15, 15] {
        add_division(&mut world, 0, at, Some(A));
    }
    let mut g = Game::new(world, &[], &[]);
    g.ours = 5;
    assert_eq!(g.order(0, Order::CreateField { army: A }), []);
    let field = g
        .state
        .armies
        .iter()
        .find(|a| a.field && !a.dissolved)
        .unwrap()
        .id;
    let attach = Order::AttachCorps {
        army: b,
        field: Some(field),
    };
    assert_eq!(g.order(0, attach), []);
    let queue = Order::Queue {
        army: field,
        order_id: 1,
        task: Task::Front(p(0)),
    };
    assert_eq!(g.order(0, queue), []);
    assert_eq!(g.order(0, Order::Start { army: field }), []);
    g.wait(200);
    assert_eq!(g.stands(), [3, 10, 17, 24, 31]);
}

/// 국경이 한 칸뿐이어서 해안의 구간만 받은 군단도, 해안에 하나씩 세우고 남는 사단은 국경에 선다. 다시 접속해도 그대로다.
#[test]
fn a_corps_with_only_coast_sends_its_rest_to_the_border() {
    let mut world = chart(&["AAAB", "~~~~", "~~~~", "BBBB"], &[(0, 1, 3), (3, 1, 0)]);
    let b = add_army(&mut world, 0, "C");
    for corps in [A, b] {
        for _ in 0..7 {
            add_division(&mut world, 0, 1, Some(corps));
        }
    }
    let mut g = Game::new(world, &[], &[]);
    g.ours = 14;
    assert_eq!(g.order(0, Order::CreateField { army: A }), []);
    let armies = g.state.armies.iter();
    let field = armies.clone().find(|a| a.field && !a.dissolved).unwrap().id;
    let attach = Order::AttachCorps {
        army: b,
        field: Some(field),
    };
    assert_eq!(g.order(0, attach), []);
    let queue = Order::Queue {
        army: field,
        order_id: 1,
        task: Task::Front(p(0)),
    };
    assert_eq!(g.order(0, queue), []);
    assert_eq!(g.order(0, Order::Start { army: field }), []);
    g.wait(100);
    assert_eq!([0, 1, 2].map(|at| g.count(at)), [1, 1, 12]);
    g.state = g.state.reloaded();
    g.wait(1);
    let walking = g.state.divisions.iter().filter(|d| !d.path.is_empty());
    assert_eq!(walking.count(), 0);
    assert_eq!([0, 1, 2].map(|at| g.count(at)), [1, 1, 12]);
}

/// 군단마다의 사단 수로 야전군을 세우고 전선을 맡긴다. 사단은 모두 `from`에서 떠난다.
fn field(mut world: World, corps: &[usize], from: usize, at: usize, foes: &[usize]) -> Game {
    let more: Vec<_> = (1..corps.len())
        .map(|_| add_army(&mut world, 0, "C"))
        .collect();
    let ids: Vec<_> = [A].into_iter().chain(more.iter().copied()).collect();
    for (&id, &n) in ids.iter().zip(corps) {
        for _ in 0..n {
            add_division(&mut world, 0, from, Some(id));
        }
    }
    let mut g = Game::new(world, &[], foes);
    g.ours = corps.iter().sum();
    assert_eq!(g.order(0, Order::CreateField { army: A }), []);
    let mut armies = g.state.armies.iter();
    let army = armies.find(|a| a.field && !a.dissolved).unwrap().id;
    for b in more {
        let attach = Order::AttachCorps {
            army: b,
            field: Some(army),
        };
        assert_eq!(g.order(0, attach), []);
    }
    let queue = Order::Queue {
        army,
        order_id: 1,
        task: Task::Front(p(at)),
    };
    assert_eq!(g.order(0, queue), []);
    assert_eq!(g.order(0, Order::Start { army }), []);
    g.wait(300);
    g
}

/// 적의 첫 사단을 이 칸에 놓는다.
fn put(g: &mut Game, to: usize) {
    let mut divisions = g.state.divisions.iter_mut();
    let foe = divisions.find(|d| d.faction.index() == 1).unwrap();
    foe.location = p(to);
}

/// 다시 접속해도 아무도 움직이지 않는다.
fn returns_quietly(g: &mut Game, note: &str) {
    let before = g.stands();
    g.state = g.state.reloaded();
    g.wait(1);
    let mut walking = g.state.divisions.iter().filter(|d| !d.path.is_empty());
    assert_eq!(walking.next().map(|d| d.id), None, "{note}");
    g.wait(20);
    assert_eq!(g.stands(), before, "{note}");
}

/// 군단이 몇이든 국경과 해안에는 군단 하나일 때와 같은 수가 선다. 작은 군단도 놀지 않는다.
#[test]
fn corps_of_any_size_stand_as_one_would() {
    for (n, splits) in [
        (18, [vec![9, 9], vec![2, 16], vec![1, 8, 9]]),
        (16, [vec![8, 8], vec![1, 15], vec![5, 5, 6]]),
        (7, [vec![1, 6], vec![4, 3], vec![1, 2, 4]]),
    ] {
        for (world, from, at) in [(mixed(), 8, 6), (island(), 15, 0)] {
            let mut one = Game::new(world.clone(), &vec![from; n], &[]);
            assert_eq!(one.operate(Task::Front(p(at))), []);
            one.wait(300);
            for corps in &splits {
                let mut g = field(world.clone(), corps, from, at, &[]);
                assert_eq!(g.stands(), one.stands(), "{corps:?}");
                returns_quietly(&mut g, &format!("{corps:?}"));
            }
        }
    }
    // 국경의 여섯 칸에 둘씩 차고 나서 해안에 선다.
    let g = field(mixed(), &[9, 9], 8, 6, &[]);
    assert_eq!((6..12).map(|at| g.count(at)).collect::<Vec<_>>(), [2; 6]);
}

/// 땅으로 국경을 친 적에게는 해안으로 부르지 않는다. 바다로 온 적이 그 칸에 내렸으면 부른 사단이 남는다.
#[test]
fn an_attack_over_land_is_no_landing() {
    // 국경은 2, 8, 14, 20, 26이고, 26은 바다(32)에도 닿는다.
    let rows = ["AAABBB", "AAABBB", "AAABBB", "AAABBB", "AAABBB", "~~~~~~"];
    let world = chart(&rows, &[(3, 1, 0), (0, 1, 0)]);
    let mut g = Game::new(world, &[7; 5], &[5]);
    assert_eq!(g.operate(Task::Front(p(0))), []);
    g.wait(100);
    assert_eq!(g.stands(), [2, 8, 14, 20, 26]);
    put(&mut g, 26);
    g.wait(1);
    let walking = |g: &Game| {
        let ours = g.state.divisions.iter().filter(|d| d.faction.index() == 0);
        ours.filter(|d| !d.path.is_empty()).count()
    };
    assert_eq!(walking(&g), 0);
    put(&mut g, 5);
    g.wait(30);
    put(&mut g, 32);
    g.wait(3);
    let called = walking(&g);
    assert!(called > 0);
    put(&mut g, 26);
    g.wait(1);
    assert_eq!(walking(&g), called);
}

/// 부른 해안이 항구여도 보이는 적보다 하나만 많다. 나머지는 그 항구를 채워진 것으로 본다.
#[test]
fn a_port_under_alarm_is_not_manned_twice() {
    for n in [6, 7, 13, 14, 16] {
        let mut g = Game::new(mixed(), &vec![8; n], &[2]);
        assert_eq!(g.operate(Task::Front(p(6))), []);
        g.wait(200);
        put(&mut g, 22);
        g.wait(100);
        assert_eq!(g.count(16), 2, "{n}");
        returns_quietly(&mut g, &format!("{n}"));
    }
}

/// 이미 여럿이 선 칸의 앞바다에 적이 와도 수비를 줄이지 않는다. 바다에도 닿은 국경이 한 칸뿐이어도 육지의 국경을 비우지 않는다.
#[test]
fn an_alarm_never_thins_out_those_who_stand_there() {
    let narrow = || chart(&["AAAB", "~~~~", "~~~~", "BBBB"], &[(0, 1, 3), (3, 1, 0)]);
    let long = || {
        let rows = ["AAABBB", "AAABBB", "AAABBB", "AAABBB", "AAABBB", "~~~~~~"];
        chart(&rows, &[(3, 1, 0), (0, 1, 0)])
    };
    // 지도, 떠나는 칸, 적이 처음 있는 칸, 적이 오는 바다, 그 바다가 닿은 칸
    let cases = [
        (narrow(), 1, 12, 6, 2),
        (long(), 7, 5, 32, 26),
        (island(), 15, 6, 18, 17),
    ];
    for (world, from, home, sea, shore) in cases {
        for corps in [vec![10], vec![20], vec![7, 13]] {
            let mut g = field(world.clone(), &corps, from, from, &[home]);
            let before = g.stands();
            assert!(g.count(shore) > 1);
            put(&mut g, sea);
            g.wait(100);
            assert_eq!(g.stands(), before, "{shore} {corps:?}");
        }
    }
}

/// 야전군에서 부른 칸의 구간도 거기 선 군단의 것이다. 구간이 없으면 화면이 그 칸을 빈 곳으로 본다.
#[test]
fn a_shore_under_alarm_has_a_corps() {
    let mut g = field(mixed(), &[7, 7], 8, 6, &[2]);
    put(&mut g, 22);
    g.wait(100);
    assert_eq!(g.count(16), 2);
    let field = g.state.armies.iter().find(|a| a.field && !a.dissolved);
    let mut sectors = field.unwrap().sectors.iter();
    let corps = sectors.find(|s| s.0 == p(16)).unwrap().1;
    let mut there = g.state.divisions.iter().filter(|d| d.location == p(16));
    assert!(there.any(|d| d.army == Some(corps)));
}

/// 적이 앞바다에 머무는 동안 다섯 칸 안으로 온 사단도 부른다. 그래서 다시 접속해도 달라질 것이 없다.
#[test]
fn those_who_come_near_later_are_called_too() {
    let rows = ["BAAAAAAA~~B"; 6];
    let world = chart(&rows, &[(7, 1, 3), (29, 2, 3), (62, 1, 3), (1, 1, 0)]);
    // 국경은 여섯 칸 떨어져 있어, 항구에 선 사단만 부른다. 사단이 적으면 항구마다 하나뿐이라 더 부를 사단이 없다.
    for (corps, there) in [
        (vec![7], 1),
        (vec![12], 1),
        (vec![14], 1),
        (vec![3, 11], 1),
        (vec![8, 8, 4], 2),
    ] {
        // 적이 처음부터 떠 있을 때와, 자리를 잡은 뒤에 왔을 때.
        let mut g = field(world.clone(), &corps, 1, 1, &[30]);
        assert_eq!(g.count(29), there, "{corps:?}");
        returns_quietly(&mut g, &format!("{corps:?}"));
        put(&mut g, 65);
        g.wait(200);
        put(&mut g, 30);
        g.wait(200);
        assert_eq!(g.count(29), there, "{corps:?}");
        returns_quietly(&mut g, &format!("{corps:?} again"));
    }
}

/// 해안의 칸을 어느 군단에 지정하면 그 군단의 사단이 거기 선다.
#[test]
fn a_port_is_held_by_the_corps_it_is_assigned_to() {
    let mut g = field(mixed(), &[9, 9], 8, 6, &[]);
    let armies = g.state.armies.iter();
    let army = armies.clone().find(|a| a.field && !a.dissolved).unwrap().id;
    let corps: Vec<_> = armies.filter(|a| a.parent == Some(army)).collect();
    let corps: Vec<_> = corps.iter().map(|a| a.id).collect();
    let before = g.stands();
    for corps in corps {
        let assign = Order::AssignSector {
            army,
            province: p(16),
            corps: Some(corps),
        };
        assert_eq!(g.order(0, assign), []);
        g.wait(200);
        let at_port = g.state.divisions.iter().filter(|d| d.location == p(16));
        let at_port: Vec<_> = at_port.map(|d| d.army).collect();
        assert_eq!(at_port, [Some(corps)]);
        assert_eq!(g.stands(), before);
    }
}

/// 한 해안으로 부른 사단은 옆 해안에 다른 적이 와도 그대로 있는다.
#[test]
fn those_called_to_one_shore_stay_when_another_is_in_danger() {
    for n in [5, 6, 9] {
        let mut g = Game::new(island(), &vec![15; n], &[6, 6]);
        assert_eq!(g.operate(Task::Front(p(0))), []);
        g.wait(200);
        put(&mut g, 18);
        g.wait(100);
        let there = |g: &Game| -> Vec<_> {
            let ours = g.state.divisions.iter().filter(|d| d.faction.index() == 0);
            let there = ours.filter(|d| d.location == p(17) && d.path.is_empty());
            there.map(|d| d.id).collect()
        };
        let called = there(&g);
        assert_eq!(called.len(), 2);
        // 번호가 더 작은 해안이라 먼저 부른다.
        let mut foes = g.state.divisions.iter_mut();
        let second = foes.rfind(|d| d.faction.index() == 1).unwrap();
        second.location = p(11);
        g.wait(1);
        assert_eq!(there(&g), called, "{n}");
        g.wait(100);
        assert_eq!((g.count(10), there(&g)), (2, called), "{n}");
    }
}

/// 스무 줄짜리 섬. 해안은 줄마다 네 번째 칸이고 값진 항구가 셋이다. 바다도 줄마다 하나씩 해안에 닿는다.
fn long_island() -> World {
    let ports = [(17, 2, 1), (73, 2, 1), (129, 2, 1), (6, 1, 0)];
    chart(&["AAAA~~B"; 20], &ports)
}

/// 우리 사단마다 있는 칸.
fn places(g: &Game) -> Vec<ProvinceId> {
    let ours = g.state.divisions.iter().take(g.ours);
    ours.map(|d| d.location).collect()
}

/// 사단마다 어디로 가는가. 서 있으면 선 칸이다.
fn goals(g: &Game) -> Vec<ProvinceId> {
    let ours = g.state.divisions.iter().take(g.ours);
    ours.map(|d| d.path.back().copied().unwrap_or(d.location))
        .collect()
}

/// 배가 해안을 따라 움직여도, 부르지 않은 사단은 가던 곳으로 간다. 먼 데서 오던 사단이 걸음을 잃지 않는다.
#[test]
fn those_not_called_walk_on_while_the_enemy_sails_along() {
    let mut g = Game::new(long_island(), &[15; 8], &[6]);
    assert_eq!(g.operate(Task::Front(p(0))), []);
    g.wait(5);
    let mut before = goals(&g);
    let mut turned = 0;
    for row in [2, 3, 4, 5, 6, 7, 8] {
        put(&mut g, row * 7 + 4);
        g.wait(8);
        let now = goals(&g);
        // 배가 닿는 해안으로 가는 둘과, 그들이 비운 항구를 메우는 하나까지다.
        let changed = before.iter().zip(&now).filter(|(a, b)| a != b).count();
        assert!(changed <= 3, "{row}: {before:?} -> {now:?}");
        turned += changed;
        before = now;
    }
    assert!(turned <= 14, "{turned}");
    // 맨 아래의 항구로 가던 사단은 그대로 닿는다.
    g.wait(150);
    assert_eq!(g.count(129), 1);
}

/// 배가 두 해안에 닿으면 이미 사단을 보낸 쪽을 지킨다. 다시 접속해도 그렇다.
#[test]
fn a_ship_between_two_shores_does_not_send_them_to_and_fro() {
    let rows = ["AAAAAAB", "A~~~~~B", "AAAAAAB", "AAAAAAB"];
    let world = chart(&rows, &[(27, 1, 0), (6, 1, 0)]);
    let mut g = Game::new(world, &[21; 6], &[6]);
    assert_eq!(g.operate(Task::Front(p(8))), []);
    g.wait(100);
    put(&mut g, 10);
    g.wait(2);
    let before = goals(&g);
    assert_eq!(before.iter().filter(|&&to| to == p(3)).count(), 2);
    g.state.provinces[17].factory = 5;
    for _ in 0..3 {
        g.wait(3);
        assert_eq!(goals(&g), before);
        g.state = g.state.reloaded();
    }
}

/// 배가 왔다 가도, 자리가 그대로인 사단은 가던 곳으로 간다.
#[test]
fn places_are_not_swapped_when_the_enemy_has_gone() {
    let mut g = Game::new(long_island(), &[15, 15, 71, 71, 71, 130, 131, 15], &[6]);
    assert_eq!(g.operate(Task::Front(p(0))), []);
    let mut before = vec![];
    for round in 0..12 {
        g.wait(9);
        put(&mut g, 19 * 7 + 4);
        g.wait(9);
        put(&mut g, 6);
        g.wait(9);
        let now = goals(&g);
        assert!(round == 0 || now == before, "{round} {before:?} {now:?}");
        before = now;
    }
}

/// 다시 접속한 바로 그때에도, 배가 두 해안에 닿는 바다의 구간은 끊기기 전과 같다.
#[test]
fn a_return_draws_the_same_sectors_for_a_ship_between_two_shores() {
    let rows = ["AAAAAAB", "A~~~~~B", "AAAAAAB", "AAAAAAB"];
    let world = chart(&rows, &[(27, 1, 0), (6, 1, 0)]);
    let mut g = field(world, &[3, 3], 21, 8, &[6]);
    put(&mut g, 10);
    g.wait(2);
    g.state.provinces[17].factory = 5;
    g.wait(3);
    let sectors = |g: &Game| {
        let mut armies = g.state.armies.iter();
        let field = armies.find(|a| a.field && !a.dissolved).unwrap();
        field.sectors.clone()
    };
    let before = sectors(&g);
    assert!(!before.is_empty());
    g.state = g.state.reloaded();
    assert_eq!(sectors(&g), before);
}

/// 옆 해안으로 부를 때도 값진 항구에 하나뿐인 사단은 데려가지 않는다. 적이 옆에 내려 걸어 들어올 항구를 비우지 않는다.
#[test]
fn a_call_leaves_the_last_one_in_each_port() {
    for (ours, foes) in [(8, 5), (6, 5), (4, 2), (3, 1)] {
        let mut g = Game::new(long_island(), &vec![73; ours], &vec![6; foes]);
        assert_eq!(g.operate(Task::Front(p(0))), []);
        g.wait(400);
        for d in &mut g.state.divisions[ours..] {
            d.location = p(9 * 7 + 4);
        }
        for tick in 0..200 {
            g.wait(1);
            assert!(g.count(73) > 0, "{ours} {foes} {tick}");
        }
        assert_eq!([17, 129].map(|port| g.count(port).min(1)), [1, 1]);
        // 항구마다 하나를 남기고도 가까이에 사단이 있으면 간다.
        if ours > 4 {
            assert!(g.count(66) > 0, "{ours} {foes} {:?}", g.stands());
        }
    }
}

/// 앞바다의 적에게 다 가 있는 동안 항구를 지키던 사단이 없어지면, 부른 사단 가운데 가까운 하나가 거기로 간다.
#[test]
fn one_of_those_called_takes_an_empty_port() {
    let mut g = Game::new(long_island(), &[73; 6], &[6; 5]);
    assert_eq!(g.operate(Task::Front(p(0))), []);
    g.wait(400);
    for d in &mut g.state.divisions[6..] {
        d.location = p(9 * 7 + 4);
    }
    g.wait(100);
    // 항구에 하나씩 남고 셋이 모두 가까이 와 있다.
    let mut held = vec![17, 73, 129];
    for d in g.state.divisions.iter_mut().take(6) {
        match held.iter().position(|&port| d.location == p(port)) {
            Some(at) => drop(held.remove(at)),
            None => d.location = p(66),
        }
    }
    g.wait(100);
    assert_eq!([17, 66, 73, 129].map(|at| g.count(at)), [1, 3, 1, 1]);
    // 잃은 칸과, 그 뒤에 서는 수. 바다의 적보다 항구가 먼저라, 적이 온 해안의 마지막 하나도 데려온다.
    for (lost, then) in [(73, [1, 2, 1, 1]), (66, [1, 1, 1, 1]), (73, [1, 0, 1, 1])] {
        let ours = g.state.divisions.iter().position(|d| d.location == p(lost));
        g.state.divisions.remove(ours.unwrap());
        g.wait(60);
        assert_eq!([17, 66, 73, 129].map(|at| g.count(at)), then, "{lost}");
        returns_quietly(&mut g, "after");
    }
}

/// 항구에 남는 것은 거기 서 있는 사단이다. 그리로 오는 중인 사단을 믿고 서 있던 사단을 부르지 않는다.
#[test]
fn the_one_that_stands_in_the_port_stays() {
    let world = chart(&["AAAA~B", "AAAA~B"], &[(3, 2, 1), (5, 1, 0)]);
    let mut g = Game::new(world, &[3; 4], &[5; 5]);
    assert_eq!(g.operate(Task::Front(p(0))), []);
    g.wait(100);
    assert_eq!([3, 9].map(|at| g.count(at)), [2, 2]);
    let first = g.state.divisions.iter_mut().find(|d| d.location == p(3));
    first.unwrap().location = p(0);
    g.wait(2);
    for d in &mut g.state.divisions[4..] {
        d.location = p(10);
    }
    for tick in 0..100 {
        g.wait(1);
        assert!(g.count(3) > 0, "{tick}");
    }
}

/// 가던 해안을 적이 먼저 차지해 다른 곳으로 가게 되어도, 다음 칸이 그대로면 걸어온 만큼을 잇는다.
#[test]
fn a_shore_lost_on_the_way_costs_no_steps_on_the_same_road() {
    let mut g = Game::new(long_island(), &[15; 8], &[6]);
    assert_eq!(g.operate(Task::Front(p(0))), []);
    let mut checked = 0;
    for _ in 0..60 {
        g.wait(1);
        let ours = g.state.divisions.iter().take(g.ours);
        let far = ours.clone().find(|d| d.path.len() > 3 && d.progress > 0);
        let Some(goal) = far.and_then(|d| d.path.back().copied()) else {
            continue;
        };
        let before: Vec<_> = ours
            .map(|d| (d.location, d.path.clone(), d.progress))
            .collect();
        let mut state = g.state.clone();
        state.provinces[goal.index()].controller = Some(FactionId::from_index(1));
        core::mem::swap(&mut g.state, &mut state);
        g.wait(2);
        for (d, (at, path, progress)) in g.state.divisions.iter().zip(before) {
            if path.back() == Some(&goal) && d.location == at && d.path.front() == path.front() {
                assert!(d.progress > progress, "{:?}", d.id);
                checked += 1;
            }
        }
        g.state = state;
    }
    assert!(checked > 0);
}

/// 적이 앞바다에 있는 동안 새 사단이 들어 꼭 지킬 항구가 늘면, 부른 사단 가운데 하나가 거기로 간다. 새 사단은 국경의 빈칸으로 간다.
#[test]
fn a_port_that_begins_to_matter_under_alarm_is_manned() {
    let mut g = Game::new(mixed(), &[8; 7], &[6]);
    let last = g.state.divisions.iter_mut().find(|d| d.id.0 == 7);
    last.unwrap().army = None;
    assert_eq!(g.operate(Task::Front(p(8))), []);
    put(&mut g, 18);
    g.wait(100);
    assert_eq!((g.due(), g.count(12)), (vec![], 2));
    let last = g.state.divisions.iter_mut().find(|d| d.id.0 == 7);
    last.unwrap().army = Some(A);
    g.wait(100);
    assert_eq!(g.due(), [16]);
    assert_eq!([12, 16].map(|at| g.count(at)), [2, 1]);
    returns_quietly(&mut g, "after");
}

/// 항구로 가던 사단의 앞이 끊기면, 그 사단을 믿지 않고 항구 쪽 땅에서 부른 사단 하나가 메운다.
#[test]
fn a_port_whose_keeper_is_cut_off_takes_another() {
    let world = chart(
        &["AAAAAAAAAAAA", "~~~~~~~~~~~~", "BBBBBBBBBBBB"],
        &[(10, 2, 1), (24, 1, 0)],
    );
    let mut g = Game::new(world, &[0, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8], &[24; 10]);
    for d in g.state.divisions.iter_mut().skip(1).take(10) {
        d.army = None;
    }
    assert_eq!(g.operate(Task::Front(p(0))), []);
    g.wait(5);
    for d in &mut g.state.divisions[11..] {
        d.location = p(21);
    }
    g.wait(2);
    for d in g.state.divisions.iter_mut().skip(1).take(10) {
        d.army = Some(A);
    }
    g.wait(3);
    assert_eq!(goals(&g)[0], p(10));
    g.state.provinces[5].controller = Some(FactionId::from_index(1));
    g.wait(60);
    assert_eq!([9, 10].map(|at| g.count(at)), [9, 1]);
}

/// 칸의 주인을 바꾼다.
fn give(g: &mut Game, at: usize, to: usize) {
    g.state.provinces[at].controller = Some(FactionId::from_index(to));
}

/// 섬에 내린 적이 칸을 남겨도 값진 항구가 먼저다. 사단이 몇이든, 적이 다시 오든, 칸을 되찾든 항구에 하나는 남는다.
#[test]
fn a_foothold_on_an_island_empties_no_port() {
    // 잃은 칸은 가운데 항구의 옆이거나, 항구에서 한 칸 떨어진 곳이다.
    for (ours, lost) in [(3, 66), (4, 80), (6, 59), (8, 66), (8, 59)] {
        let note = format!("{ours} {lost}");
        let mut g = Game::new(long_island(), &vec![73; ours], &[6]);
        assert_eq!(g.operate(Task::Front(p(0))), []);
        g.wait(400);
        let held = |g: &mut Game| {
            for tick in 0..200 {
                g.wait(1);
                let ports = [17, 73, 129].map(|port| g.count(port).min(1));
                assert_eq!(ports, [1, 1, 1], "{note} {tick} {:?}", g.stands());
            }
        };
        // 거기 선 사단이 그대로 있으면 바로 되찾는다.
        for d in g
            .state
            .divisions
            .iter_mut()
            .filter(|d| d.location == p(lost))
        {
            d.location = p(73);
        }
        give(&mut g, lost, 1);
        held(&mut g);
        assert_eq!(g.due().len(), 3, "{note}");
        // 남는 사단은 잃은 칸의 둘레로 간다.
        if ours > 3 {
            let around = [lost - 7, lost - 1, lost + 7];
            let near = around.iter().filter(|&&at| at != 73 && g.count(at) > 0);
            assert!(near.count() > 0, "{note} {:?}", g.stands());
        }
        put(&mut g, 12 * 7 + 4);
        held(&mut g);
        put(&mut g, 6);
        give(&mut g, lost, 0);
        held(&mut g);
    }
}

/// 섬에서는 멀리 있는 사단도 부른다. 보이는 적보다 하나 많아야 하는데 모자라면, 항구의 마지막 사단만 남기고 모두 간다.
#[test]
fn an_island_calls_from_afar() {
    for (foes, there) in [(1, 2), (3, 4), (6, 5)] {
        let mut g = Game::new(long_island(), &[73; 8], &vec![6; foes]);
        assert_eq!(g.operate(Task::Front(p(0))), []);
        g.wait(400);
        for d in &mut g.state.divisions[8..] {
            d.location = p(9 * 7 + 4);
        }
        g.wait(250);
        assert_eq!(g.count(66), there, "{foes} {:?}", g.stands());
        assert_eq!([17, 73, 129].map(|port| g.count(port).min(1)), [1, 1, 1]);
    }
}

/// 부를 사단이 없어도, 적의 배가 떠 있는 동안에는 저마다 선 항구를 지킨다. 더 값진 항구가 새로 생겨도 하나뿐인 항구를 비우고 옮겨 가지
/// 않는다.
#[test]
fn too_few_to_be_called_stay_in_their_ports() {
    let ports = [(17, 2, 1), (73, 0, 1), (129, 2, 1), (6, 1, 0)];
    let mut g = Game::new(chart(&["AAAA~~B"; 20], &ports), &[17, 129], &[6]);
    assert_eq!(g.operate(Task::Front(p(0))), []);
    g.wait(5);
    put(&mut g, 4);
    g.wait(3);
    g.state.provinces[73].factory = 5;
    for row in [0, 3, 5, 9, 12, 17, 18, 19] {
        put(&mut g, row * 7 + 4);
        g.wait(6);
        assert_eq!(g.due(), [73, 17, 129]);
        assert_eq!(goals(&g), [p(17), p(129)], "{row}");
    }
    // 배가 떠나면 값진 항구부터 다시 선다.
    put(&mut g, 6);
    g.wait(3);
    assert!(goals(&g).contains(&p(73)));
}

/// 섬에서는 배가 떠 있는 동안에도 항구가 경계보다 먼저다. 항구의 사단이 없어지면 경계에 하나뿐인 사단이 메운다.
#[test]
fn on_an_island_the_edge_gives_way_to_an_empty_port() {
    for ours in [4, 5] {
        let mut g = Game::new(long_island(), &vec![73; ours], &[6]);
        assert_eq!(g.operate(Task::Front(p(0))), []);
        g.wait(400);
        for d in g.state.divisions.iter_mut().filter(|d| d.location == p(80)) {
            d.location = p(73);
        }
        give(&mut g, 80, 1);
        g.wait(200);
        put(&mut g, 4);
        g.wait(3);
        let at_port = g.state.divisions.iter().position(|d| d.location == p(73));
        g.state.divisions.remove(at_port.unwrap());
        g.wait(100);
        let ports = [17, 73, 129].map(|port| g.count(port).min(1));
        assert_eq!(ports, [1, 1, 1], "{ours} {:?}", g.stands());
    }
}

/// 경계의 사단이 항구로 가서 비운 칸은, 남는 사단이 있으면 그 사단이 메운다. 그때 다시 접속해도 같다.
#[test]
fn the_edge_left_for_a_port_is_filled_again() {
    let mut g = Game::new(long_island(), &[73; 8], &[6]);
    assert_eq!(g.operate(Task::Front(p(0))), []);
    g.wait(400);
    for d in g
        .state
        .divisions
        .iter_mut()
        .filter(|d| d.location == p(114))
    {
        d.location = p(121);
    }
    give(&mut g, 114, 1);
    g.wait(200);
    put(&mut g, 4);
    g.wait(3);
    let edge = [107, 113, 115, 121];
    assert!(edge.iter().all(|&at| g.count(at) > 0), "{:?}", g.stands());
    let at_port = g.state.divisions.iter().position(|d| d.location == p(73));
    g.state.divisions.remove(at_port.unwrap());
    let mut returned = Game {
        engine: Engine::new(long_island()),
        state: g.state.reloaded(),
        ours: g.ours,
    };
    for g in [&mut g, &mut returned] {
        g.wait(150);
        let held = |at: usize| g.count(at) > 0;
        assert!([17, 73, 129].into_iter().all(held), "{:?}", g.stands());
        assert!(edge.into_iter().all(held), "{:?}", g.stands());
    }
}

/// 앞바다에 적이 있는 동안 국경의 두 칸이 비면, 그 사이에 겹쳐 선 둘 가운데 하나만 간다. 다른 칸은 해안의 사단이 메운다.
#[test]
fn two_holes_in_the_border_do_not_empty_the_cell_between() {
    let mut g = Game::new(mixed(), &[8; 14], &[2]);
    assert_eq!(g.operate(Task::Front(p(6))), []);
    g.wait(200);
    put(&mut g, 22);
    g.wait(100);
    // 7과 9는 비우고, 8에는 둘, 나머지 국경에는 하나씩 남긴다.
    let mut stood = [0; 12];
    g.state.divisions.retain(|d| {
        let at = d.location.index();
        if d.faction != FactionId::from_index(0) || at >= 12 {
            return true;
        }
        stood[at] += 1;
        let most = [0, 0, 0, 0, 0, 0, 1, 0, 2, 0, 1, 1];
        stood[at] <= most[at]
    });
    let border: Vec<_> = (6..12).map(|at| g.count(at)).collect();
    assert_eq!(border, [1, 0, 2, 0, 1, 1]);
    for _ in 0..60 {
        g.wait(1);
        assert!(g.count(8) > 0, "{:?}", g.stands());
    }
    assert!((6..12).all(|at| g.count(at) == 1), "{:?}", g.stands());
}

/// 적의 사단 가운데 `foes`(순번)를 이 칸에 놓는다.
fn sail(g: &mut Game, foes: core::ops::Range<usize>, to: usize) {
    let ours = g.ours;
    for d in &mut g.state.divisions[ours + foes.start..ours + foes.end] {
        d.location = p(to);
    }
}

/// 칸을 빼앗은 적은 바다의 적보다 먼저다. 그리로 가던 사단은 내린 틱에 돌아서지 않는다. 다른 바다의 적에게는 남는 사단만 가고, 내린 적이
/// 떠나면 마저 간다.
#[test]
fn a_landing_comes_before_the_enemy_at_sea() {
    // 앞의 일곱은 북쪽 바다에 떠 있고, 뒤의 넷이 가운데 항구의 남쪽 80에 내린다.
    let mut g = Game::new(long_island(), &[73; 9], &[6; 11]);
    assert_eq!(g.operate(Task::Front(p(0))), []);
    g.wait(400);
    sail(&mut g, 7..11, 11 * 7 + 4);
    g.wait(6);
    let to = |g: &Game, cells: &[usize]| {
        let goals = goals(g).into_iter();
        goals.filter(|to| cells.contains(&to.index())).count()
    };
    assert_eq!(to(&g, &[80]), 5);
    // 내렸다: 거기 있던 우리 사단은 밀려나고 칸은 적의 것이 된다.
    for d in g.state.divisions.iter_mut().take(9) {
        if d.location == p(80) {
            d.location = p(79);
        }
    }
    give(&mut g, 80, 1);
    sail(&mut g, 7..11, 80);
    sail(&mut g, 0..7, 5 * 7 + 4);
    let around = [73, 79, 87];
    for tick in 0..150 {
        g.wait(1);
        assert!(to(&g, &around) >= 5, "{tick} {:?}", goals(&g));
        assert_eq!([17, 73, 129].map(|port| g.count(port).min(1)), [1; 3]);
    }
    // 항구 하나가 둘레에 든다. 남는 둘은 바다의 적에게 간다.
    assert_eq!((to(&g, &around), to(&g, &[38])), (5, 2));
    // 둘레의 세 칸에 고루 선다. 항구는 다른 칸의 다음에 겹쳐 선다.
    assert_eq!(around.map(|at| to(&g, &[at])), [1, 2, 2]);
    g.wait(60);
    returns_quietly(&mut g, "ashore");
    sail(&mut g, 7..11, 6);
    g.wait(2);
    assert_eq!(to(&g, &[38]), 6, "{:?}", goals(&g));
}

/// 항구에 선 사단은, 그 항구를 맡으러 오는 사단이 닿기 전에는 떠나지 않는다. 옆에 적이 내려도 그렇다.
#[test]
fn a_port_is_never_left_to_one_still_on_the_way() {
    for (ours, foes) in [(4, 8), (6, 8), (8, 8), (8, 3)] {
        let mut g = Game::new(long_island(), &vec![73; ours], &vec![6; foes]);
        assert_eq!(g.operate(Task::Front(p(0))), []);
        g.wait(400);
        // 멀리서 가운데 항구로 오는 사단이 있다.
        let far = g.state.divisions.iter_mut().take(ours);
        let far = far
            .rev()
            .find(|d| ![17, 73, 129].contains(&d.location.index()));
        far.unwrap().location = p(136);
        let old = g.state.divisions.iter().position(|d| d.location == p(73));
        give(&mut g, 80, 1);
        for (from, to) in [(0, 80), (0, 11 * 7 + 4), (foes / 2, 17 * 7 + 4)] {
            sail(&mut g, from..foes, to);
            for tick in 0..60 {
                g.wait(1);
                let at = g.state.divisions[old.unwrap()].location;
                assert_eq!(at, p(73), "{ours} {foes} {to} {tick}");
                assert_eq!([17, 129].map(|port| g.count(port).min(1)), [1; 2]);
            }
        }
    }
}

/// 두 무리가 아무렇게나 뜨고, 내리고, 칸을 넓히고, 물러나도, 한 번 선 항구에는 늘 서 있는 사단이 있다. 내린 적이 있는데 바다의 적에게만
/// 가지 않는다.
#[test]
fn two_landings_at_random_empty_no_port() {
    for seed in 0..60 {
        let mut dice = seed * 7919 + 13;
        let mut roll = |n: usize| {
            dice = (dice * 1_103_515_245 + 12_345) % 2_147_483_648_usize;
            dice / 65_536 % n
        };
        let ours = 4 + roll(6);
        let mut g = Game::new(long_island(), &vec![73; ours], &[6; 8]);
        assert_eq!(g.operate(Task::Front(p(0))), []);
        g.wait(400);
        for round in 0..12 {
            let group = roll(2) * 4;
            // 우리 사단이 없는 해안에 내리면 칸을 빼앗는다.
            let row = roll(20);
            let (shore, sea) = (row * 7 + 3, row * 7 + 4);
            let to = match roll(4) {
                0 => 6,
                1 | 2 => sea,
                _ if g.count(shore) == 0 && ![17, 73, 129].contains(&shore) => {
                    give(&mut g, shore, 1);
                    shore
                }
                _ => sea,
            };
            sail(&mut g, group..group + 4, to);
            for tick in 0..=roll(30) {
                g.wait(1);
                let note = format!("{seed} {round} {tick} {:?}", g.stands());
                assert_eq!([17, 73, 129].map(|at| g.count(at).min(1)), [1; 3], "{note}");
            }
        }
    }
}

/// 다른 나라와 맞댄 국경의 칸에 하나뿐인 사단은, 적이 떠 있는 동안 빈 항구로 가지 않는다. 겹쳐 선 사단이 멀어도 그 사단이 간다.
#[test]
fn a_border_with_a_nation_is_not_left_for_a_port() {
    let mut g = Game::new(mixed(), &[8; 8], &[2]);
    assert_eq!(g.operate(Task::Front(p(6))), []);
    g.wait(200);
    // 겹쳐 선 사단을 항구(16)에서 가장 먼 6으로 옮긴다.
    let twice = (6..12).find(|&at| g.count(at) == 2).unwrap();
    let mut there = g.state.divisions.iter_mut();
    let spare = there.rfind(|d| d.location == p(twice)).unwrap();
    spare.location = p(6);
    let spare = spare.id;
    put(&mut g, 23);
    let keeper = g.state.divisions.iter().position(|d| d.location == p(16));
    g.state.divisions.remove(keeper.unwrap());
    g.wait(1);
    let mut ours = g.state.divisions.iter().filter(|d| d.faction.index() == 0);
    let goes = ours.find(|d| d.path.back() == Some(&p(16)));
    assert_eq!(goes.map(|d| d.id), Some(spare));
}

/// 거기 선 사단이 싸우느라 남으면, 그 칸으로 오던 사단은 하나뿐인 것이 아니다. 빈 항구로 간다.
#[test]
fn who_comes_to_a_cell_where_another_fights_may_go_to_the_port() {
    for fights in [true, false] {
        let mut g = Game::new(mixed(), &[8; 7], &[2, 2]);
        assert_eq!(g.operate(Task::Front(p(6))), []);
        g.wait(200);
        let keeper = g.state.divisions.iter().position(|d| d.location == p(16));
        let keeper = keeper.unwrap();
        // 지킬 항구가 없어지면 거기 있던 사단은 국경의 한 칸을 함께 맡으러 간다.
        for port in [13, 16] {
            g.state.provinces[port].hub = 0;
        }
        g.wait(1);
        let cell = goals(&g)[keeper];
        assert!((6..12).contains(&cell.index()), "{cell:?}");
        while places(&g)[keeper] == p(16) {
            g.wait(1);
        }
        assert_ne!(places(&g)[keeper], cell);
        // 그사이 항구가 다시 생기고 앞바다에 적이 왔다.
        g.state.provinces[16].hub = 3;
        sail(&mut g, 0..1, 23);
        if fights {
            sail(&mut g, 1..2, cell.index());
        }
        g.wait(1);
        assert_eq!(goals(&g)[keeper], p(16), "{fights}");
    }
}

/// 가운데 항구의 남쪽 칸들(`lost`)을 빼앗기고, 적의 첫 `foes`가 `at`에 내려 있는 섬.
fn landed(ours: usize, lost: &[usize], foes: usize, at: usize) -> Game {
    let mut g = Game::new(long_island(), &vec![73; ours], &vec![6; foes]);
    assert_eq!(g.operate(Task::Front(p(0))), []);
    // 앞바다에 먼저 보여, 남는 사단이 모두 항구(73)에 모인다.
    g.wait(400);
    sail(&mut g, 0..foes, 74);
    g.wait(200);
    for d in &g.state.divisions[..ours] {
        assert!(!lost.contains(&d.location.index()));
    }
    for &p in lost {
        give(&mut g, p, 1);
    }
    sail(&mut g, 0..foes, at);
    g.wait(2);
    g
}

fn to(g: &Game, at: usize) -> usize {
    goals(g).iter().filter(|&&to| to == p(at)).count()
}

/// 항구에 모여 있다가 옆에 적이 내리면, 있는 사단을 둘레의 칸에 고루 나눈다. 항구에 겹쳐 서서 옆을 비워 두지 않는다.
#[test]
fn those_who_crowd_a_port_spread_around_a_landing() {
    for (ours, spread) in [(5, [1, 1, 1]), (7, [1, 2, 2]), (8, [2, 2, 2])] {
        let mut g = landed(ours, &[80], 8, 80);
        assert_eq!([73, 79, 87].map(|at| to(&g, at)), spread, "{ours}");
        // 적이 그대로면 아무도 갈 곳을 바꾸지 않는다.
        let before = goals(&g);
        for tick in 0..60 {
            g.wait(1);
            assert_eq!(goals(&g), before, "{ours} {tick}");
        }
    }
}

/// 둘레를 다 막지 못하면 적의 바로 옆에 선다. 적이 빼앗은 땅 안에서 옮겨 가면 따라 옮긴다.
#[test]
fn too_few_for_the_ring_stand_beside_the_enemy() {
    let mut g = landed(4, &[80, 87], 1, 80);
    assert_eq!(to(&g, 79), 1, "{:?}", goals(&g));
    sail(&mut g, 0..1, 87);
    g.wait(2);
    assert_eq!(to(&g, 86) + to(&g, 94), 1, "{:?}", goals(&g));
}

/// 내린 적의 둘레에 서 있는 사단은, 그 칸으로 오는 사단이 있다고 떠나지 않는다. 지나던 사단이 그 칸을 맡고, 오던 사단이 대신 다른 칸으로
/// 간다. 적이 그대로면 갈 곳도 그대로다.
#[test]
fn who_stands_in_a_cell_of_the_ring_holds_it() {
    let mut dice = 7;
    let mut roll = |n: usize| {
        dice = (dice * 1_103_515_245 + 12_345) % 2_147_483_648_usize;
        dice / 65_536 % n
    };
    for ours in [7, 8, 9] {
        let mut g = Game::new(long_island(), &vec![73; ours], &[6; 4]);
        assert_eq!(g.operate(Task::Front(p(0))), []);
        for round in 0..80 {
            g.wait(roll(25));
            let shore = (1 + roll(18)) * 7 + 3;
            if g.count(shore) > 0 || [17, 73, 129].contains(&shore) {
                sail(&mut g, 0..4, shore + 1);
                continue;
            }
            give(&mut g, shore, 1);
            sail(&mut g, 0..4, shore);
            g.wait(2);
            let ring = [shore - 7, shore - 1, shore + 7];
            let mut turned = 0;
            for tick in 0..40 {
                let (before, stood) = (goals(&g), places(&g));
                g.wait(1);
                let (now, stand) = (goals(&g), places(&g));
                turned += before.iter().zip(&now).filter(|(a, b)| a != b).count();
                for at in ring.map(p) {
                    // 항구를 맡으러 지나가는 사단은 뺀다. 막 들어선 사단은 다음 틱에 본다.
                    let here = (0..ours).filter(|&i| stand[i] == at && stood[i] == at);
                    let port = |to: ProvinceId| [17, 73, 129].contains(&to.index());
                    let leaves = here.clone().any(|i| now[i] != at && !port(now[i]));
                    let stays = here.clone().any(|i| now[i] == at);
                    let note = format!("{round} {tick} {at:?} {stand:?} {now:?}");
                    assert!(!leaves || stays || !now.contains(&at), "{note}");
                }
            }
            assert!(turned <= 4, "{round} {turned}");
            give(&mut g, shore, 0);
            sail(&mut g, 0..4, 6);
        }
    }
}

/// 내린 적이 섬을 둘로 끊으면, 건너편의 칸을 맡았던 사단도 제 쪽의 둘레를 막는다.
#[test]
fn a_landing_that_cuts_the_island_is_held_on_both_sides() {
    for wait in [0, 5, 20, 100] {
        let mut g = landed(8, &[80], 4, 80);
        g.wait(wait);
        // 열한 번째 줄을 모두 빼앗긴다. 거기 있던 사단은 북쪽으로 비킨다.
        for d in g.state.divisions.iter_mut().take(8) {
            if (77..=79).contains(&d.location.index()) {
                d.location = p(d.location.index() - 7);
            }
        }
        for at in 77..=79 {
            give(&mut g, at, 1);
        }
        for tick in 0..60 {
            g.wait(1);
            for (at, to) in places(&g).iter().zip(goals(&g)) {
                assert_eq!(at.index() < 77, to.index() < 77, "{wait} {tick}");
            }
        }
        assert!((70..=73).any(|at| to(&g, at) > 0));
    }
}

/// 다른 섬에 있는 적은 이 섬의 일이 아니다. 배가 떠나면 저마다 제자리로 돌아간다.
#[test]
fn an_enemy_on_another_island_keeps_nobody_away() {
    // 옆 섬은 두 칸이다. 하나는 우리 것이라 거기 있는 적이 보인다.
    let rows: Vec<String> = (0..20)
        .map(|row| format!("AAAA~~B~{}", if row == 9 { "AA" } else { "~~" }))
        .collect();
    let rows: Vec<&str> = rows.iter().map(String::as_str).collect();
    let ports = [(23, 2, 1), (103, 2, 1), (183, 2, 1), (6, 1, 0)];
    let mut g = Game::new(chart(&rows, &ports), &[103; 8], &[6, 6]);
    assert_eq!(g.operate(Task::Front(p(0))), []);
    g.wait(400);
    let quiet = g.stands();
    sail(&mut g, 0..1, 99);
    give(&mut g, 99, 1);
    sail(&mut g, 1..2, 54);
    g.wait(60);
    assert_ne!(g.stands(), quiet);
    sail(&mut g, 1..2, 6);
    g.wait(300);
    assert_eq!(g.stands(), quiet);
}

/// 우리 해안에서 져서 물러나는 적에게는 더 가지 않는다.
#[test]
fn nobody_is_sent_to_an_enemy_that_leaves() {
    let mut g = Game::new(long_island(), &[73; 8], &[6; 3]);
    assert_eq!(g.operate(Task::Front(p(0))), []);
    g.wait(400);
    let shore = *[80, 87, 66, 59]
        .iter()
        .find(|&&at| g.count(at) > 0)
        .unwrap();
    let before = goals(&g);
    sail(&mut g, 0..3, shore);
    for d in &mut g.state.divisions[8..] {
        d.retreating = true;
        d.path = vec![p(shore + 1)].into();
    }
    g.wait(1);
    assert_eq!(goals(&g), before);
}

/// 대륙의 전선은 먼 해안에 적이 내려도 국경을 비우지 않는다.
#[test]
fn a_landing_far_from_the_border_does_not_empty_it() {
    for foes in [2, 6] {
        let row = format!("B~~{}B", "A".repeat(12));
        let world = chart(&[&row], &[(3, 1, 3), (0, 1, 0)]);
        let mut g = Game::new(world, &[14; 8], &vec![0; foes]);
        assert_eq!(g.operate(Task::Front(p(14))), []);
        g.wait(200);
        let quiet = g.stands();
        sail(&mut g, 0..foes, 2);
        g.wait(3);
        sail(&mut g, 0..foes, 3);
        g.wait(2);
        let mut goals: Vec<_> = goals(&g).iter().map(|p| p.index()).collect();
        goals.sort_unstable();
        assert_eq!(goals, quiet);
    }
}

/// 두 곳에 똑같이 내렸는데 사단이 모자라면 번갈아 보낸다. 번호가 작은 칸 쪽이 다 가져가지 않는다.
#[test]
fn two_landings_share_those_who_are_too_few() {
    let mut g = Game::new(long_island(), &[73; 9], &[6; 8]);
    assert_eq!(g.operate(Task::Front(p(0))), []);
    g.wait(400);
    for d in g.state.divisions.iter_mut().take(9) {
        // 항구를 지키는 셋을 뺀 나머지는 모두 북쪽 끝에 있다.
        if ![17, 73, 129].contains(&d.location.index()) {
            d.location = p(0);
            d.path.clear();
        }
    }
    // 북쪽은 둘레가 더 길다. 칸마다 하나씩이 아니라 적의 무리마다 번갈아 간다.
    for at in [31, 38, 45, 52, 101] {
        give(&mut g, at, 1);
    }
    for (foe, at) in [31, 38, 45, 52].into_iter().enumerate() {
        sail(&mut g, foe..foe + 1, at);
    }
    sail(&mut g, 4..8, 101);
    g.wait(2);
    let around = |cells: &[usize]| cells.iter().map(|&at| to(&g, at)).sum::<usize>();
    let (north, south) = (around(&[24, 30, 37, 44, 51, 59]), around(&[94, 100, 108]));
    assert_eq!((north, south), (3, 3), "{:?}", goals(&g));
}

/// 적의 둘레에 가는 중인 사단은, 적이 그대로면 갈 곳을 바꾸지 않는다. 다만 지나던 칸이 맡을 칸이면 거기 서고, 그 칸으로 오던 사단이 대신
/// 간다.
#[test]
fn those_on_their_way_to_the_ring_do_not_swap() {
    let mut dice = 11;
    let mut roll = |n: usize| {
        dice = (dice * 1_103_515_245 + 12_345) % 2_147_483_648_usize;
        dice / 65_536 % n
    };
    for round in 0..150 {
        // 안쪽의 한 칸을 빼앗겨, 둘레의 여섯 칸이 모두 적의 바로 옆이다.
        let (ours, foes) = (5 + roll(5), 1 + roll(2));
        let mut g = Game::new(long_island(), &vec![73; ours], &vec![6; foes]);
        assert_eq!(g.operate(Task::Front(p(0))), []);
        g.wait(400);
        let lost = [(3 + roll(14)) * 7 + 1 + roll(2)];
        for d in g.state.divisions.iter_mut().skip(3).take(ours - 3) {
            d.location = p(roll(20) * 7 + roll(4));
            d.path.clear();
        }
        for d in g.state.divisions.iter_mut().take(ours) {
            if lost.contains(&d.location.index()) {
                d.location = p(0);
                d.path.clear();
            }
        }
        give(&mut g, lost[0], 1);
        sail(&mut g, 0..foes, lost[0]);
        g.wait(2);
        let mut before = goals(&g);
        for tick in 0..60 {
            g.wait(1);
            let (now, at) = (goals(&g), places(&g));
            let mut turned = (0..ours).filter(|&i| now[i] != before[i]).peekable();
            let stays = turned.peek().is_none() || turned.any(|i| at[i] == now[i]);
            assert!(stays, "{round} {lost:?} {tick} {at:?} {before:?} {now:?}");
            before = now;
        }
    }
}

/// 안쪽 칸에서 싸우는 적에게 가던 사단은 다시 접속해도 걸음을 잃지 않는다.
#[test]
fn a_march_to_a_fight_inland_goes_on_after_a_restart() {
    let mut g = Game::new(long_island(), &[73; 6], &[6; 3]);
    assert_eq!(g.operate(Task::Front(p(0))), []);
    g.wait(400);
    g.state.divisions[0].location = p(79);
    sail(&mut g, 0..3, 79);
    g.wait(5);
    let march = |g: &Game| -> Vec<_> {
        let ours = g.state.divisions.iter().take(6);
        ours.map(|d| (d.path.back().copied(), d.progress)).collect()
    };
    assert!(march(&g).iter().any(|m| m.0 == Some(p(79)) && m.1 > 0));
    let mut back = Game {
        engine: Engine::new(long_island()),
        state: g.state.reloaded(),
        ours: 6,
    };
    for _ in 0..5 {
        g.wait(1);
        back.wait(1);
        assert_eq!(march(&g), march(&back));
    }
}

/// 안쪽 칸의 싸움으로 가던 사단은, 더 가까이 지나는 사단이 있어도 그대로 간다.
#[test]
fn a_march_to_a_fight_inland_is_not_handed_over() {
    let mut g = Game::new(long_island(), &[73; 9], &[6; 3]);
    assert_eq!(g.operate(Task::Front(p(0))), []);
    g.wait(400);
    g.state.divisions[0].location = p(79);
    sail(&mut g, 0..3, 79);
    g.wait(5);
    let before = goals(&g);
    let idle = (0..9).find(|&i| before[i] != p(79) && ![17, 73, 129].contains(&before[i].index()));
    let idle = idle.expect("쓰지 않은 사단이 있다");
    g.state.divisions[idle].location = p(78);
    g.wait(1);
    let now = goals(&g);
    assert!(
        (0..9).all(|i| i == idle || now[i] == before[i]),
        "{before:?} {now:?}"
    );
}

/// 항구를 지키는 사단도 내린 적을 막는 수에 든다. 적이 줄면 남는 사단은 바다의 적에게 간다.
#[test]
fn the_keeper_of_a_port_counts_against_a_landing_beside_it() {
    let mut g = landed(5, &[80], 2, 80);
    assert_eq!([73, 79, 87].map(|at| to(&g, at)), [1, 1, 1]);
    sail(&mut g, 1..2, 32);
    g.wait(2);
    assert_eq!(to(&g, 73) + to(&g, 79) + to(&g, 87), 2, "{:?}", goals(&g));
}

/// 빈 항구 둘에 가장 가까운 사단이 모두 국경의 한 칸에 있어도, 그 칸을 비우지 않는다.
#[test]
fn two_empty_ports_do_not_empty_one_cell_of_the_border() {
    let rows = [
        "BBBBBBB~", "AAAAAAA~", "A~~~~~~~", "AA~~~~~~", "~~~~~~~~", "~~~~~~~B",
    ];
    let world = chart(&rows, &[(24, 2, 2), (25, 2, 1), (47, 1, 0)]);
    let mut g = Game::new(world, &[10; 20], &[47; 2]);
    assert_eq!(g.operate(Task::Front(p(8))), []);
    g.wait(200);
    assert_eq!([24, 25].map(|at| g.count(at)), [1, 1], "{:?}", g.stands());
    // 항구를 지키던 둘과, 첫 칸의 둘을 뺀 나머지가 없어진다.
    let mut left = 2;
    let mut lost = 0;
    let at: Vec<_> = places(&g);
    for (i, at) in at.iter().enumerate() {
        let gone = match at.index() {
            16 | 24 | 25 => true,
            8 => {
                left -= 1;
                left < 0
            }
            _ => false,
        };
        if gone {
            g.state.divisions[i].army = None;
            g.state.divisions[i].location = p(14);
            lost += 1;
        }
    }
    assert!(lost <= 6, "{lost}");
    sail(&mut g, 0..1, 15);
    g.wait(2);
    let stays = places(&g)
        .iter()
        .zip(goals(&g))
        .any(|(at, to)| (*at, to) == (p(8), p(8)));
    assert!(stays, "{:?} {:?}", places(&g), goals(&g));
}

/// 바다의 적 때문에 한 해안에 모였던 사단은 매이지 않는다. 그 적이 떠났거나 아직 떠 있어도, 다른 곳에 내린 적을 막으러 간다.
#[test]
fn those_who_met_a_ship_go_to_a_landing_elsewhere() {
    for leaves in [true, false] {
        let mut g = Game::new(long_island(), &[73; 8], &[6; 4]);
        assert_eq!(g.operate(Task::Front(p(0))), []);
        g.wait(400);
        sail(&mut g, 0..4, 32);
        g.wait(60);
        let north = |g: &Game| to(g, 17) + to(g, 24) + to(g, 31) + to(g, 38);
        assert!(north(&g) >= 5, "{:?}", goals(&g));
        if leaves {
            sail(&mut g, 0..2, 6);
        }
        give(&mut g, 101, 1);
        sail(&mut g, 2..4, 101);
        g.wait(2);
        let around: usize = [94, 100, 108].iter().map(|&at| to(&g, at)).sum();
        assert_eq!(around, 3, "{leaves} {:?}", goals(&g));
    }
}

/// 싸우고 있는 사단은 그 싸움이 끝날 때까지 다른 자리로 가지 않는다. 겹쳐 싸우느라 둘레의 다른 칸이 비면 여유 있는 사단이 가고, 없으면 빈
/// 대로 둔다.
#[test]
fn those_who_fight_are_not_called_away() {
    // 해안에서 싸우든 전선의 자리가 아닌 안쪽에서 싸우든 같다.
    for (spare, fight) in [(false, 80), (true, 80), (false, 79)] {
        let mut ours = vec![17, 73, 129, fight, fight, fight];
        ours.extend(spare.then_some(120));
        let mut g = Game::new(long_island(), &ours, &[87, fight]);
        give(&mut g, 87, 1);
        assert_eq!(g.operate(Task::Front(p(0))), []);
        for tick in 0..5 {
            let to = goals(&g);
            assert_eq!(to[3..6], [p(fight); 3], "{spare} {tick}");
            let fills = to.get(6).is_none_or(|to| [86, 94].map(p).contains(to));
            assert!(fills, "{tick} {to:?}");
            g.wait(1);
        }
        // 싸움이 끝났다. 이제 옆 칸도 막는다. 안쪽의 적은 물러날 데가 없어 이미 없다.
        if fight == 80 {
            sail(&mut g, 1..2, 87);
        }
        for d in &mut g.state.divisions {
            (d.path, d.retreating) = (vec![].into(), false);
        }
        g.wait(2);
        assert!(to(&g, fight) < 3, "{spare} {:?}", goals(&g));
    }
}

/// 져서 물러나는 적과는 싸우는 것이 아니다. 그 적이 아직 칸에 있어도 옆에 내린 적을 막으러 간다.
#[test]
fn an_enemy_that_leaves_holds_nobody() {
    let mut g = Game::new(long_island(), &[17, 73, 129, 80, 80, 80], &[87, 80]);
    give(&mut g, 87, 1);
    let beaten = g.state.divisions.last_mut().unwrap();
    beaten.retreating = true;
    beaten.path = vec![p(81)].into();
    assert_eq!(g.operate(Task::Front(p(0))), []);
    let to = goals(&g);
    assert!(to[3..6].iter().any(|&to| to != p(80)), "{to:?}");
}

/// 해안으로 불려 나서던 사단도, 그사이 서 있던 국경에서 싸움이 나면 남는다.
#[test]
fn a_fight_that_begins_keeps_those_about_to_leave() {
    let world = chart(&["B~AAAB"], &[(2, 1, 3), (0, 1, 0)]);
    let mut g = Game::new(world, &[4, 4, 4], &[5, 0, 0]);
    assert_eq!(g.operate(Task::Front(p(3))), []);
    sail(&mut g, 1..3, 1);
    g.wait(2);
    assert_eq!(places(&g), [p(4); 3]);
    assert!(goals(&g).contains(&p(2)), "{:?}", goals(&g));
    sail(&mut g, 0..1, 4);
    g.wait(2);
    assert_eq!(goals(&g), [p(4); 3]);
}

/// 앞바다의 적을 맞을 때도 같다. 대륙의 국경에서 싸우는 사단은 해안으로 불려 가지 않는다.
#[test]
fn those_who_fight_at_the_border_are_not_called_to_the_coast() {
    let world = chart(&["B~AAAB"], &[(2, 1, 3), (0, 1, 0)]);
    let mut g = Game::new(world, &[4, 4, 4], &[4, 0, 0]);
    assert_eq!(g.operate(Task::Front(p(3))), []);
    sail(&mut g, 1..3, 1);
    for _ in 0..5 {
        g.wait(1);
        assert_eq!(goals(&g), [p(4); 3]);
    }
    for d in &mut g.state.divisions {
        d.path = vec![].into();
    }
    sail(&mut g, 0..1, 5);
    g.wait(2);
    assert!(goals(&g).contains(&p(2)), "{:?}", goals(&g));
}

/// 전선은 빼앗긴 칸을 되찾지 않는다. 다른 군단에 그 칸의 지역 점령을 맡기면 되찾아 지키고, 다시 빼앗기면 다시 친다. 화면이 그렇게
/// 말한다. 전선을 맡은 군단의 다음 차례로 걸면 시작되지 않는다: 전선이 끝나지 않는다.
#[test]
fn another_corps_told_to_occupy_takes_back_what_a_landing_took() {
    for own_queue in [false, true] {
        let mut world = long_island();
        let c = add_army(&mut world, 0, "C");
        let mut g = Game::new(world, &[73; 8], &[80]);
        give(&mut g, 80, 1);
        assert_eq!(g.operate(Task::Front(p(0))), []);
        g.wait(300);
        let theirs = |g: &Game| g.state.provinces[80].controller.unwrap().index() == 1;
        assert!(theirs(&g));
        for id in 1..=4 {
            let assign = Order::Assign {
                divisions: vec![DivisionId(id)],
                to: sim::Membership::Corps(c.since(0)),
            };
            assert_eq!(g.order(0, assign), []);
        }
        let (army, order_id) = if own_queue { (A, 2) } else { (c, 1) };
        let queue = Order::Queue {
            army,
            order_id,
            task: Task::Occupy(vec![p(80)]),
        };
        assert_eq!(g.order(0, queue), []);
        assert_eq!(g.order(0, Order::Start { army }), []);
        g.wait(300);
        assert_eq!(theirs(&g), own_queue);
        if own_queue {
            continue;
        }
        assert!(g.count(80) > 0, "nobody holds it: {:?}", g.stands());
        // 거기 있던 사단이 비킨 사이에 다시 빼앗겼다.
        for d in g.state.divisions.iter_mut().filter(|d| d.location == p(80)) {
            d.location = p(66);
        }
        give(&mut g, 80, 1);
        g.wait(300);
        assert!(!theirs(&g) && g.count(80) > 0, "{:?}", g.stands());
    }
}

/// 앞바다에 보이는 적의 군함은 내릴 수 없다. 떠나는 사단도 내리지 않는다. 둘 다 온 적으로 세지 않는다.
#[test]
fn warships_and_those_who_leave_call_nobody() {
    for (ships, leaves, called) in [(false, false, 3), (true, false, 1), (false, true, 1)] {
        let mut g = Game::new(island(), &[15; 5], &[6, 6]);
        assert_eq!(g.operate(Task::Front(p(0))), []);
        g.wait(200);
        for _ in 0..20 {
            for d in &mut g.state.divisions[5..] {
                d.unit_type.0 = u16::from(ships);
                d.location = p(4);
                (d.progress, d.retreating) = (0, leaves);
                d.path = if leaves { vec![p(5), p(6)] } else { vec![] }.into();
            }
            g.wait(1);
        }
        let to = goals(&g).iter().filter(|&&to| to == p(3)).count();
        assert_eq!(to, called, "{ships} {leaves}");
    }
}

/// 배가 닿는 두 해안에 똑같이 서 있으면, 공장이 큰 쪽이 아니라 항구가 있는 쪽으로 온다고 본다.
#[test]
fn a_ship_between_two_shores_is_taken_to_come_to_the_port() {
    let rows = ["AAAAAAB", "A~~~~~B", "AAAAAAB", "AAAAAAB"];
    // 항구가 둘이라 어느 쪽도 값진 항구가 아니다.
    let world = chart(
        &rows,
        &[(27, 1, 0), (6, 1, 0), (3, 5, 0), (17, 0, 1), (15, 0, 1)],
    );
    let mut g = Game::new(world, &[21; 6], &[6]);
    assert_eq!(g.operate(Task::Front(p(8))), []);
    g.wait(100);
    assert_eq!([3, 17].map(|at| to(&g, at)), [1, 1]);
    put(&mut g, 10);
    g.wait(2);
    assert_eq!([3, 17].map(|at| to(&g, at)), [1, 2]);
}

/// 값진 항구의 문턱: 공장 레벨마다 10, 허브 레벨마다 5를 더해 25부터다.
#[test]
fn a_port_is_worth_a_guard_from_twenty_five() {
    let rows = ["BBBBBB", "AAAAAA", "AAAAAA", "~~~~~~", "~~~~~~", "BBBBBB"];
    for (hub, ports) in [(2, vec![16]), (3, vec![16, 13])] {
        let world = chart(&rows, &[(13, 1, hub), (16, 2, 3), (0, 1, 0)]);
        let mut g = Game::new(world, &[8; 6], &[]);
        assert_eq!(g.operate(Task::Front(p(6))), []);
        assert_eq!(g.coast()[0], ports, "{hub}");
    }
}

/// 내린 적의 둘레에 몫대로 서 있으면, 다른 곳에 또 내려도 거기서 빼 가지 않는다. 칸의 번호가 작은 쪽에 하나 적게 서 있어도 그렇다.
#[test]
fn those_who_stand_around_a_landing_are_not_drawn_to_the_next() {
    let ours = [17, 73, 129, 38, 44, 44, 52, 52];
    let mut g = Game::new(long_island(), &ours, &[45, 45, 45, 45, 6]);
    give(&mut g, 45, 1);
    assert_eq!(g.operate(Task::Front(p(0))), []);
    g.wait(1);
    assert_eq!(goals(&g), ours.map(p));
    give(&mut g, 101, 1);
    sail(&mut g, 4..5, 101);
    g.wait(2);
    assert_eq!(goals(&g), ours.map(p));
}

/// 내린 적의 둘레로 걸어가는 사단도 그렇다. 더 가까운 곳에 또 내려도 맡은 칸으로 마저 간다.
#[test]
fn those_who_walk_to_the_ring_are_not_drawn_to_the_next() {
    let mut g = Game::new(long_island(), &[17, 73, 129, 72, 65], &[45, 6]);
    give(&mut g, 45, 1);
    assert_eq!(g.operate(Task::Front(p(0))), []);
    let walkers = |g: &Game| [goals(g)[3], goals(g)[4]];
    assert_eq!(walkers(&g), [p(52), p(44)]);
    give(&mut g, 80, 1);
    sail(&mut g, 1..2, 80);
    for tick in 0..5 {
        g.wait(1);
        assert_eq!(walkers(&g), [p(52), p(44)], "{tick}");
    }
}

/// 남의 땅덩어리에 내린 쪽의 전선은 국경을 고루 지킨다. 보이는 적 쪽에 몰려 보이지 않는 쪽을 비우지 않는다. 상대가 그 섬 밖에 땅을 더 많이
/// 가졌어도 그렇다.
#[test]
fn those_who_landed_hold_their_whole_border() {
    let row = |island: &str| [island, "~~BBBBB~AAAAA"].concat();
    let rows: Vec<_> = (0..20)
        .map(|r| row(if (8..11).contains(&r) { "AAAA" } else { "BBBB" }))
        .collect();
    let rows: Vec<_> = rows.iter().map(String::as_str).collect();
    let at = |r: usize, c: usize| r * 17 + c;
    let world = chart(&rows, &[(16, 1, 0), (at(9, 3), 0, 1), (10, 1, 0)]);
    let foes = [
        at(11, 0),
        at(11, 1),
        at(11, 2),
        at(11, 3),
        at(12, 0),
        at(12, 1),
    ];
    let mut g = Game::new(world, &[at(9, 1); 8], &foes);
    assert_eq!(g.operate(Task::Front(p(at(9, 0)))), []);
    g.wait(60);
    let border = (0..4).flat_map(|c| [at(8, c), at(10, c)]);
    let border: Vec<_> = border.map(|cell| g.count(cell)).collect();
    // 15%인 하나는 항구에 선다.
    assert_eq!(g.count(at(9, 3)), 1);
    assert_eq!(border.iter().filter(|&&n| n == 0).count(), 1, "{border:?}");
}

/// 제 섬을 지키는 쪽은 절반 넘게 잃었어도, 내린 나라가 제 땅의 큰 몫을 거기 두었어도 섬의 규칙을 따른다: 사단이 적어도 항구가 먼저다.
#[test]
fn an_island_stays_ours_however_much_of_it_is_lost() {
    // (우리에게 남은 줄, 섬 밖의 다섯 줄, 섬 밖의 나머지 줄)
    let scenes = [(6, "BBBBBBB", "BBBBBBB"), (19, "BAAAAAA", "AAAAAAA")];
    for (left, top, rest) in scenes {
        let island = |r: usize| if r < left { "AAAA~~" } else { "BBBB~~" };
        let beyond = |r: usize| if r < 5 { top } else { rest };
        let rows: Vec<_> = (0..20).map(|r| [island(r), beyond(r)].concat()).collect();
        let rows: Vec<_> = rows.iter().map(String::as_str).collect();
        let at = |r: usize, c: usize| r * 13 + c;
        let ports = [at(1, 3), at(4, 3)];
        let built = [(ports[0], 2, 1), (ports[1], 2, 1), (at(0, 6), 1, 0)];
        let foes = [at(left, 0), at(left, 1)];
        let mut g = Game::new(chart(&rows, &built), &[at(2, 1); 2], &foes);
        assert_eq!(g.operate(Task::Front(p(at(2, 0)))), []);
        assert_eq!(g.due(), ports, "{left}");
        g.wait(60);
        assert_eq!(ports.map(|at| g.count(at)), [1, 1], "{left}");
    }
}
