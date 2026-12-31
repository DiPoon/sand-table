//! 참모가 바다를 쓰는 법(operations.md §5.7): 우클릭의 길, 군단의 집결, 바다로 물러난 사단.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

mod common;

use common::table::{Command, Engine, State};
use sim::testkit::{add_army, add_division, flood, grid, infantry, warship, without_products};
use sim::{
    ArmyId, DivisionId, FactionId, Membership, ProvinceId, SplitMix64, Stance, UnitTypeId, World,
};
use staff::{Assignment, Order, ProductionList, Refusal, Task, Wait};

const A: ArmyId = ArmyId(1);
const SLOW: UnitTypeId = UnitTypeId(0);
const SHIP: UnitTypeId = UnitTypeId(1);

fn p(id: usize) -> ProvinceId {
    ProvinceId::from_index(id)
}

fn side(index: usize) -> FactionId {
    FactionId::from_index(index)
}

/// 줄마다 한 글자가 한 칸이다: `A`는 진영 0의 땅, `B`는 진영 1의 땅, `~`는 바다. 위아래와 옆으로 이어지고, 칸 사이는
/// 40km다. 번호는 왼쪽 위에서부터 줄을 따라 붙는다. 땅마다 시설이 있어 저절로 지는 나라가 없다.
fn chart(rows: &[&str]) -> World {
    let width = rows[0].len();
    let mut world = grid(width, rows.len(), 2, 0);
    without_products(&mut world);
    world.unit_types = vec![infantry(), warship()];
    let cells: Vec<char> = rows.iter().flat_map(|row| row.chars()).collect();
    for (at, cell) in cells.iter().enumerate() {
        world.provinces[at].hub = 0;
        world.provinces[at].factory = 0;
        world.initial_control[at] = match cell {
            'A' => Some(side(0)),
            'B' => Some(side(1)),
            _ => None,
        };
    }
    for at in (0..cells.len()).filter(|&at| cells[at] == '~') {
        let (row, column) = (at / width, at % width);
        let beside = |n: usize| (n / width).abs_diff(row) + (n % width).abs_diff(column) == 1;
        let near: Vec<usize> = (0..cells.len()).filter(|&n| beside(n)).collect();
        flood(&mut world, at, &near);
    }
    for nation in ['A', 'B'] {
        // 안쪽의 칸이다. 해안을 잃었다고 지지 않는다.
        let mut mine = (0..cells.len()).filter(|&at| cells[at] == nation);
        let home = if nation == 'A' {
            mine.next()
        } else {
            mine.next_back()
        };
        if let Some(home) = home {
            world.provinces[home].factory = 1;
        }
    }
    assert_eq!(add_army(&mut world, 0, "A"), A);
    world
}

struct Game {
    engine: Engine,
    state: State,
}

impl Game {
    /// 진영 0의 군단 A에 든 사단들과, 진영 1의 사단들. 차례대로 번호 1, 2, …를 받는다.
    fn new(rows: &[&str], ours: &[usize], theirs: &[usize]) -> Self {
        let mut world = chart(rows);
        for &at in ours {
            add_division(&mut world, 0, at, Some(A));
        }
        for &at in theirs {
            add_division(&mut world, 1, at, None);
        }
        Self::of(world)
    }

    fn of(world: World) -> Self {
        let mut engine = Engine::new(world);
        let state = engine.initial_state(1);
        Self { engine, state }
    }

    fn order(&mut self, orders: &[Order]) -> Vec<Refusal> {
        let commands: Vec<_> = orders
            .iter()
            .map(|order| Command {
                faction: side(0),
                order: order.clone(),
            })
            .collect();
        let result = self.engine.step(&mut self.state, &commands);
        result.rejections.into_iter().map(|r| r.reason).collect()
    }

    fn step(&mut self) {
        self.order(&[]);
    }

    fn wait(&mut self, ticks: usize) {
        for _ in 0..ticks {
            self.step();
        }
    }

    fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        for _ in 0..3000 {
            if done(self) {
                return;
            }
            self.step();
        }
        panic!("never: {what}");
    }

    fn d(&self, id: u32) -> &common::table::Division {
        self.state.division(DivisionId(id)).unwrap()
    }

    fn path(&self, id: u32) -> Vec<usize> {
        self.d(id).path.iter().map(|p| p.index()).collect()
    }

    fn set_org(&mut self, id: u32, org: i32) {
        let index = self.state.division_index(DivisionId(id)).unwrap();
        self.state.divisions[index].org = org;
    }

    /// 우클릭으로 `to`를 찍었을 때의 길.
    fn way(rows: &[&str], from: usize, to: usize) -> Vec<usize> {
        let mut g = Self::new(rows, &[from], &[]);
        assert_eq!(g.order(&[go(1, to)]), []);
        g.path(1)
    }
}

fn go(division: u32, to: usize) -> Order {
    Order::Move {
        division: DivisionId(division),
        destination: p(to),
    }
}

fn then(division: u32, to: usize) -> Order {
    Order::MoveNext {
        division: DivisionId(division),
        destination: p(to),
    }
}

fn gather(to: usize) -> Order {
    Order::MoveArmy {
        army: A,
        destination: p(to),
    }
}

/// 바다 건너 땅을 찍으면 가까운 해안까지 걸어가 타고, 건너가서 내려 걷는다.
#[test]
fn a_right_click_across_the_sea_boards_and_lands() {
    let mut g = Game::new(&["AA~~BB"], &[0], &[]);
    g.order(&[go(1, 5)]);
    assert_eq!(g.path(1), [1, 2, 3, 4, 5]);
    g.until("it gets there", |g| g.d(1).location == p(5));
    assert_eq!(g.state.controller(p(5)), Some(side(0)));
}

/// 내 땅으로만 걸어갈 수 있으면 멀어도 걷는다. 바다가 지름길이어도 타지 않는다.
#[test]
fn it_walks_wherever_its_own_ground_leads() {
    let rows = ["A~A", "A~A", "AAA"];
    assert_eq!(Game::way(&rows, 0, 2), [3, 6, 7, 8, 5, 2]);
}

/// 내 땅으로 가는데 내 땅만으로는 길이 없으면, 적지를 뚫기 전에 배로 간다.
#[test]
fn it_sails_to_its_own_ground_before_it_fights_through() {
    assert_eq!(Game::way(&["A~A", "ABA"], 0, 2), [1, 2]);
    // 뱃길이 없으면 전처럼 적지를 지난다.
    assert_eq!(Game::way(&["ABA"], 0, 2), [1, 2]);
    // 목적지가 내 해안에서 안쪽이면 내 해안에 내려 걷는다. 가까운 적의 해안에는 내리지 않는다.
    let rows = ["A~BA", "B~BA", "A~AA"];
    assert_eq!(Game::way(&rows, 0, 3), [1, 5, 9, 10, 11, 7, 3]);
}

/// 땅으로 이어진 적지에는 걸어서 간다. 배로 가려면 바다를 먼저 찍고 이어서 찍는다.
#[test]
fn it_walks_to_hostile_ground_unless_told_to_sail() {
    let rows = ["A~B", "ABB"];
    assert_eq!(Game::way(&rows, 0, 2), [3, 4, 5, 2]);
    let mut g = Game::new(&rows, &[0], &[]);
    assert_eq!(g.order(&[go(1, 1), then(1, 2)]), []);
    assert_eq!(g.path(1), [1]);
    g.until("it is on its way ashore", |g| g.d(1).location == p(1));
    g.step();
    assert_eq!(g.path(1), [2]);
    g.until("it lands", |g| g.d(1).location == p(2));
}

/// 한 번 내리면 다시 타지 않고, 적의 해안에서는 타지 못한다.
#[test]
fn it_crosses_one_sea_and_boards_only_at_home() {
    let mut g = Game::new(&["A~B~B"], &[0], &[]);
    let refused = g.order(&[go(1, 4)]);
    assert_eq!((refused, g.path(1)), (vec![Refusal::NoPath], vec![]));
    // 내 해안까지 가는 땅길을 적이 막고 있으면 탈 곳이 없다.
    let mut g = Game::new(&["AB~B"], &[0], &[]);
    let refused = g.order(&[go(1, 3)]);
    assert_eq!((refused, g.path(1)), (vec![Refusal::NoPath], vec![]));
}

/// 바다 칸을 찍으면 거기로 가서 선다. 적의 해안에서 멈추지 않는다.
#[test]
fn a_right_click_on_the_sea_stops_there() {
    let mut g = Game::new(&["AA~~B"], &[0], &[]);
    g.order(&[go(1, 3)]);
    assert_eq!(g.path(1), [1, 2, 3]);
    g.until("it is at sea", |g| g.d(1).location == p(3));
    g.wait(30);
    assert_eq!((g.d(1).location, g.path(1).len()), (p(3), 0));
    // 거기서 내 땅으로도, 적의 땅으로도 간다.
    g.order(&[go(1, 0)]);
    assert_eq!(g.path(1), [2, 1, 0]);
    g.order(&[go(1, 4)]);
    assert_eq!(g.path(1), [4]);
}

/// 걷는 시간과 뱃길의 시간을 함께 본다. 보병은 걸음이 배의 절반이라 일찍 타고, 배보다 빠른 부대라면 해안을 따라 걷는다.
#[test]
fn it_takes_the_quickest_mix_of_roads_and_lanes() {
    // 위는 해안을 따라 걷는 길, 아래는 일찍 타는 길. 건너편은 오른쪽 끝뿐이다.
    let rows = ["AAAAA~B", "~~~~~~~"];
    let way = |speed| {
        let mut world = chart(&rows);
        world.unit_types[0].speed = speed;
        add_division(&mut world, 0, 0, Some(A));
        let mut g = Game::of(world);
        g.order(&[go(1, 6)]);
        g.path(1)
    };
    assert_eq!(way(4), [7, 8, 9, 10, 11, 12, 5, 6]);
    assert_eq!(way(20), [1, 2, 3, 4, 5, 6]);
}

/// 한꺼번에 떠나는 군단에서도 길은 선 칸과 유닛 타입마다 제 것이다. 함께 선 사단들의 길을 한 번만 찾으므로
/// (`Deployment::rally`), 느린 사단이 빠른 사단의 길을 받지 않는지 본다. 하나씩 보낸 길과 같다.
#[test]
fn a_corps_that_leaves_at_once_has_the_way_of_each() {
    let rows = ["AAAAA~B", "~~~~~~~"];
    let quick = UnitTypeId(2);
    let mut world = chart(&rows);
    world.unit_types[0].speed = 4;
    world.unit_types.push(infantry());
    world.unit_types[2].speed = 20;
    for (at, unit) in [
        (0, SLOW),
        (0, quick),
        (0, SLOW),
        (0, quick),
        (2, SLOW),
        (2, quick),
    ] {
        add_division(&mut world, 0, at, Some(A));
        world.initial_divisions.last_mut().unwrap().unit_type = unit;
    }
    let mut together = Game::of(world.clone());
    assert_eq!(together.order(&[gather(6)]), []);
    let by_sea = [7, 8, 9, 10, 11, 12, 5, 6];
    let by_road = [1, 2, 3, 4, 5, 6];
    assert_eq!([1, 3].map(|id| together.path(id)), [by_sea; 2]);
    assert_eq!([2, 4].map(|id| together.path(id)), [by_road; 2]);
    for id in 1..=6 {
        let mut alone = Game::of(world.clone());
        assert_eq!(alone.order(&[go(id, 6)]), []);
        assert_eq!(together.path(id), alone.path(id), "division {id}");
    }
}

/// 군함은 바다로만 다닌다. 땅을 찍으면 받지 않고, 군단에도 들지 않는다.
#[test]
fn a_warship_keeps_to_the_sea() {
    let mut world = chart(&["A~~", "AA~", "BB~"]);
    add_division(&mut world, 0, 1, None);
    world.initial_divisions[0].unit_type = SHIP;
    let mut g = Game::of(world);
    assert_eq!(g.order(&[go(1, 7)]), [Refusal::NoPath]);
    assert_eq!(g.order(&[go(1, 8), then(1, 1)]), []);
    assert_eq!(g.path(1), [2, 5, 8]);
    assert_eq!(g.order(&[then(1, 0)]), [Refusal::NoPath]);
    let join = Order::Assign {
        divisions: vec![DivisionId(1)],
        to: Membership::New,
    };
    assert_eq!(g.order(&[join]), [Refusal::NotYourDivision]);
    g.until("it is back", |g| {
        g.d(1).location == p(1) && g.path(1).is_empty()
    });
}

/// 군단의 집결도 사단의 우클릭과 같은 길로 건넌다. 바다 칸에도 모인다.
#[test]
fn a_corps_gathers_across_the_sea() {
    let mut g = Game::new(&["AA~~BBB"], &[0, 1], &[]);
    assert_eq!(g.order(&[gather(5)]), []);
    assert_eq!(g.path(1), [1, 2, 3, 4, 5]);
    assert_eq!(g.path(2), [2, 3, 4, 5]);
    g.until("the corps is across", |g| {
        g.d(1).location == p(5) && g.d(2).location == p(5)
    });
    let mut g = Game::new(&["AA~~BB"], &[0], &[]);
    assert_eq!(g.order(&[gather(3)]), []);
    g.until("the corps is at sea", |g| g.d(1).location == p(3));
}

/// 상륙하다 져서 떠나온 바다로 물러난 사단은 스스로 다시 나서지 않고, 명령을 기다린다.
#[test]
fn a_division_driven_back_to_sea_waits_for_orders() {
    for corps in [false, true] {
        let mut g = Game::new(&["A~BB"], &[0], &[2, 2, 2]);
        g.order(&[if corps { gather(2) } else { go(1, 2) }]);
        g.until("the landing", |g| {
            g.d(1).entry.is_some_and(|e| e.from == p(1))
        });
        g.set_org(1, 1);
        g.until("it is thrown back", |g| {
            g.d(1).location == p(1) && !g.d(1).retreating && g.d(1).entry.is_none()
        });
        g.step();
        g.set_org(1, 1000); // 바다에서는 되찾지 못하지만, 조직력 때문에 멈춘 것이 아님을 본다
        let waits = |g: &mut Game| {
            for _ in 0..60 {
                g.step();
                assert_eq!(g.d(1).location, p(1), "corps: {corps}");
                assert_eq!(g.d(1).entry, None, "corps: {corps}");
            }
        };
        if corps {
            // 군단의 문턱 아래면 "회복을 기다린다".
            g.set_org(1, 300);
            waits(&mut g);
            assert_eq!(g.d(1).assignment, Assignment::Recovering);
            // 바다에서는 회복하지 못하므로, 화면에는 데려오라고 알린다.
            assert_eq!(g.state.told(A), Some(Wait::Apart));
            // 껐다 켜도 같다.
            g.state = g.state.reloaded();
            waits(&mut g);
            assert_eq!(g.d(1).assignment, Assignment::Recovering);
            // 거둬도 그 자리에 선다. 가던 해안에 내리러 가는 것은 지지 않고 건너던 사단이다.
            assert_eq!(g.order(&[Order::Cancel { army: A }]), []);
            waits(&mut g);
        } else {
            waits(&mut g);
            assert_eq!(g.d(1).assignment, Assignment::Idle);
        }
        // 불러들이면 온다.
        assert_eq!(g.order(&[go(1, 0)]), []);
        g.until("it comes home", |g| g.d(1).location == p(0));
    }
}

/// 상륙하다 져 물러나는 군단을 거두면, 언제 눌러도 떠나온 바다에 선다. 다시 내리러 가지 않는다.
#[test]
fn a_landing_that_failed_is_not_tried_again_when_called_off() {
    for later in 0..40 {
        let mut g = Game::new(&["A~BB"], &[0], &[2, 2, 2]);
        g.order(&[gather(2)]);
        g.until("the landing", |g| g.d(1).entry.is_some());
        g.set_org(1, 1);
        g.until("it is thrown back", |g| g.d(1).retreating);
        g.wait(later);
        assert_eq!(g.order(&[Order::Cancel { army: A }]), []);
        g.set_org(1, 1000);
        for _ in 0..60 {
            g.step();
            assert!(g.d(1).entry.is_none() && g.path(1) != [2], "{later}");
        }
        assert_eq!(g.d(1).location, p(1), "{later}");
    }
}

/// 군단의 문턱을 기다리는 사단은 배를 타기 전의 해안에서 쉬고, 되찾은 다음에 건넌다. 바다로 나가면 되찾지 못한다.
#[test]
fn a_recovering_division_rests_before_it_boards() {
    let mut g = Game::new(&["AA~BB"], &[0], &[3, 3, 3]);
    g.order(&[gather(3)]);
    g.until("the landing", |g| g.d(1).entry.is_some());
    g.set_org(1, 1);
    g.until("it is thrown back", |g| {
        g.d(1).location == p(2) && !g.d(1).retreating && g.d(1).entry.is_none()
    });
    g.step();
    assert_eq!(g.d(1).assignment, Assignment::Recovering);
    // 안쪽의 내 땅으로 데려다 놓는다. 해안까지는 걷고, 거기서 쉰다.
    let index = g.state.division_index(DivisionId(1)).unwrap();
    g.state.divisions[index].location = p(0);
    g.state.divisions[index].org = 1;
    g.state.divisions.truncate(1);
    g.until("it is on the shore", |g| g.d(1).location == p(1));
    g.set_org(1, 100);
    g.wait(5);
    assert_eq!((g.d(1).location, g.d(1).progress), (p(1), 0));
    assert_eq!(g.state.army(A).unwrap().wait, Some(Wait::Recovering));
    g.until("it sails again", |g| g.d(1).location == p(2));
    assert!(g.d(1).org > 500, "{}", g.d(1).org);
    // 쉬는 까닭은 적지로 가는 것이다. 집결지가 내 땅이면 조직력이 없어도 건넌다.
    let mut g = Game::new(&["AA~~BB"], &[0], &[4, 4, 4]);
    g.order(&[gather(4)]);
    g.until("the landing", |g| g.d(1).entry.is_some());
    g.set_org(1, 1);
    g.until("it is thrown back", |g| {
        g.d(1).location == p(3) && !g.d(1).retreating && g.d(1).entry.is_none()
    });
    g.step();
    g.state.divisions.truncate(1);
    g.state.divisions[0].location = p(2); // 해안에서 한 칸 더 떨어진 바다
    g.state.provinces[4].controller = Some(side(0));
    g.until("it lands on its own ground", |g| g.d(1).location == p(4));
}

/// 상륙해 싸우던 사단은 명령으로 바다로 뺄 수 있다: 떠나온 바다를 찍거나, 군단의 명령을 거둔다.
#[test]
fn a_landing_can_be_called_off() {
    for corps in [false, true] {
        let mut g = Game::new(&["A~BB"], &[0], &[2]);
        g.order(&[if corps { gather(2) } else { go(1, 2) }]);
        g.until("the landing", |g| g.d(1).entry.is_some());
        let leave = match corps {
            true => Order::Cancel { army: A },
            false => go(1, 1),
        };
        assert_eq!(g.order(&[leave]), []);
        let org = g.d(1).org;
        g.until("it is back at sea", |g| {
            assert!(
                !g.d(1).retreating,
                "무너져서 물러난 것이면 이 검사가 보는 것이 아니다"
            );
            g.d(1).location == p(1)
        });
        assert!(org > 0);
        g.wait(20);
        assert_eq!((g.d(1).location, g.path(1)), (p(1), vec![]));
    }
}

/// 군함은 전선을 지키게 할 종류가 아니고, 자동 생산 목록에서 고를 수 없다.
#[test]
fn the_production_list_never_raises_warships() {
    let mut world = chart(&["AA~B"]);
    world.unit_types.reverse();
    world.unit_types[0].raise_cost = 1; // 값도 싸고 방어도 가장 높다
    world.unit_types[0].defense = 900;
    add_division(&mut world, 0, 0, None);
    world.initial_divisions[0].unit_type = UnitTypeId(1);
    let mut g = Game::of(world);
    assert_eq!(g.engine.map().garrison(), UnitTypeId(1));
    let mut list = ProductionList::standard(g.engine.map());
    assert_eq!(g.order(&[Order::SetProduction(list.clone())]), []);
    list.raise = UnitTypeId(0);
    assert_eq!(
        g.order(&[Order::SetProduction(list)]),
        [Refusal::InvalidProduction]
    );
}

/// 배를 탄 사단의 군단이 바뀌거나 해체되어도 바다 한가운데에 서지 않고, 가던 길로 내린다.
#[test]
fn a_change_of_corps_does_not_strand_a_crossing() {
    for to in [Membership::New, Membership::Independent] {
        let mut g = Game::new(&["AA~~BB"], &[1, 1], &[]);
        g.order(&[gather(5)]);
        g.until("they are at sea", |g| g.d(1).location == p(2));
        let split = Order::Assign {
            divisions: vec![DivisionId(1)],
            to,
        };
        assert_eq!(g.order(&[split]), []);
        g.until("it lands", |g| g.d(1).location == p(4));
    }
}

/// 다 건너기 전에 다시 접속해도 가던 길을 간다.
#[test]
fn a_crossing_goes_on_after_a_restart() {
    for corps in [false, true] {
        let mut g = Game::new(&["AA~~BB"], &[0], &[]);
        g.order(&[if corps { gather(5) } else { go(1, 5) }]);
        g.until("it is at sea", |g| g.d(1).location == p(2));
        let before = (g.path(1), g.d(1).assignment);
        g.state = g.state.reloaded();
        assert_eq!((g.path(1), g.d(1).assignment), before);
        g.until("it gets there", |g| g.d(1).location == p(5));
    }
}

/// 배를 탈 해안을 잃으면 쌓아 둔 바다 건너의 목적지로 가지 못한다. 거기서 멈추고, 그다음 것으로 건너뛰지 않는다.
#[test]
fn a_lost_shore_ends_the_queue() {
    let mut g = Game::new(&["AAA~B"], &[1], &[]);
    assert_eq!(g.order(&[go(1, 0), then(1, 4), then(1, 1)]), []);
    g.state.provinces[2].controller = Some(side(1));
    g.until("it is at the first goal", |g| g.d(1).location == p(0));
    g.wait(20);
    assert_eq!(g.d(1).location, p(0));
    assert!(g.d(1).waypoints.is_empty());
}

/// 작전 하나를 걸고 바로 실행한다.
fn operate(g: &mut Game, army: ArmyId, task: Task) -> Vec<Refusal> {
    let order_id = g.state.army(army).unwrap().last_order_id + 1;
    let queue = Order::Queue {
        army,
        order_id,
        task,
    };
    g.order(&[queue, Order::Start { army }])
}

/// 네 사단의 군단이 건너는 중이다. 앞의 둘(1, 2)은 해안 4를 땄고, 뒤의 둘(3, 4)은 바다 위에 있다.
fn half_ashore() -> Game {
    let mut world = chart(&["AAA~~BBBB"]);
    add_army(&mut world, 1, "enemy");
    add_army(&mut world, 0, "B");
    for at in [2, 2, 1, 1] {
        add_division(&mut world, 0, at, Some(A));
    }
    add_division(&mut world, 0, 0, Some(ArmyId(3))); // 집에 남은 다른 군단
    let mut g = Game::of(world);
    assert_eq!(g.order(&[gather(5)]), []);
    g.until("the first two are ashore", |g| {
        g.state.controller(p(5)) == Some(side(0)) && g.d(1).location == p(5)
    });
    for id in [3, 4] {
        assert!([p(3), p(4)].contains(&g.d(id).location), "{id}");
    }
    g
}

/// 군단의 일부가 아직 바다에 있을 때 작전을 걸면, 그 사단은 내릴 때까지 가던 길을 가고 거기서 배치를 받는다.
#[test]
fn those_still_at_sea_land_before_they_join_the_operation() {
    let tasks = [
        Task::Front(p(5)),
        Task::Front(p(6)),
        Task::Occupy(vec![p(5), p(6), p(7)]),
        Task::Destroy(p(7)),
    ];
    for task in tasks {
        let mut g = half_ashore();
        assert_eq!(operate(&mut g, A, task.clone()), [], "{task:?}");
        for id in [3, 4] {
            assert_eq!(g.path(id).last(), Some(&5), "{task:?}");
        }
        // 다시 접속해도 같다.
        g.state = g.state.reloaded();
        g.until("all are ashore", |g| {
            [3, 4].iter().all(|&id| g.d(id).location.index() >= 5)
        });
        g.step();
        for id in [3, 4] {
            assert_ne!(g.d(id).assignment, Assignment::Manual, "{task:?}");
        }
        assert_ne!(g.state.told(A), Some(Wait::Apart), "{task:?}");
    }
}

/// 따르던 야전군의 명령을 거두거나 야전군이 없어져도 바다 한가운데에 서지 않는다.
#[test]
fn a_change_of_the_field_army_does_not_strand_a_crossing() {
    // 바다의 한 칸을 거쳐 가도 같다.
    for (cancel, by_sea) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut world = chart(&["AA~~BB"]);
        add_division(&mut world, 0, 1, Some(A));
        let mut g = Game::of(world);
        assert_eq!(g.order(&[Order::CreateField { army: A }]), []);
        let field = g.state.armies.iter().position(|a| a.field && !a.dissolved);
        let army = ArmyId::from_index(field.unwrap());
        let destination = p(if by_sea { 3 } else { 5 });
        assert_eq!(g.order(&[Order::MoveArmy { army, destination }]), []);
        if by_sea {
            let destination = p(4);
            assert_eq!(g.order(&[Order::MoveArmyNext { army, destination }]), []);
        }
        g.until("it is at sea", |g| g.d(1).location == p(2));
        let order = match cancel {
            true => Order::Cancel { army },
            false => Order::DisbandField { army },
        };
        assert_eq!(g.order(&[order]), []);
        g.until("it lands", |g| g.d(1).location == p(4));
        g.wait(60);
        assert_eq!(
            (g.d(1).location, g.path(1)),
            (p(4), vec![]),
            "{cancel} {by_sea}"
        );
    }
}

/// 군단의 명령을 거두면(`X`) 땅의 사단은 바로 서고, 배를 타려던 사단은 타지 않고, 바다에 뜬 사단은 내린 다음에 선다.
#[test]
fn a_cancelled_corps_stops_ashore() {
    let mut world = chart(&["AAA~~AAAB"]);
    for at in [0, 2, 2] {
        add_division(&mut world, 0, at, Some(A));
    }
    let mut g = Game::of(world);
    let index = |g: &Game, id| g.state.division_index(DivisionId(id)).unwrap();
    // 1은 땅에 있고, 2는 부두를 막 떠나려 하고, 3은 바다에 떠 있다.
    let at = index(&g, 3);
    g.state.divisions[at].location = p(3);
    assert_eq!(g.order(&[gather(6)]), []);
    g.until("2 boards", |g| g.d(2).progress > 0 && g.path(2)[0] == 3);
    assert_eq!((g.d(1).location, g.d(3).location), (p(0), p(3)));
    assert_eq!(g.order(&[Order::Cancel { army: A }]), []);
    assert!(g.path(1).is_empty() && g.path(2).is_empty());
    g.until("3 is ashore", |g| g.d(3).location == p(5));
    g.wait(60);
    let stand = [1, 2, 3].map(|id| (g.d(id).location.index(), g.path(id).len()));
    assert_eq!(stand, [(0, 0), (2, 0), (5, 0)]);
}

/// 명령이 거둬진 바다 위의 사단은 가던 해안에 내린 다음에 선다. 바다의 한 칸을 거쳐 그 해안으로 가던 군단이어도 같고, 그 뒤에 더
/// 갈 곳은 없어진다. 바다까지만 가라고 한 것은 그 자리에 선다.
#[test]
fn whatever_takes_its_orders_back_a_crossing_ends_ashore() {
    const B: ArmyId = ArmyId(3);
    let named = |g: &Game, id| g.state.army(id).unwrap().named();
    type Act<'a> = &'a dyn Fn(&mut Game);
    let acts: [(&str, Act); 4] = [
        ("cancel", &|g| {
            assert_eq!(g.order(&[Order::Cancel { army: A }]), []);
        }),
        ("dissolve", &|g| {
            let army = named(g, A);
            assert_eq!(g.order(&[Order::DissolveCorps { army }]), []);
        }),
        ("into the other corps", &|g| {
            let to = Membership::Corps(named(g, B));
            let divisions = vec![DivisionId(1)];
            assert_eq!(g.order(&[Order::Assign { divisions, to }]), []);
        }),
        ("operate", &|g| {
            assert_eq!(operate(g, A, Task::Occupy(vec![p(5)])), []);
        }),
    ];
    for (what, act) in acts {
        for (next, ends) in [(vec![5, 7], 5), (vec![], 3)] {
            let mut world = chart(&["AAA~~AAAB"]);
            add_army(&mut world, 1, "enemy");
            add_army(&mut world, 0, "B");
            add_division(&mut world, 0, 2, Some(A));
            let mut g = Game::of(world);
            assert_eq!(g.order(&[gather(4)]), []);
            for to in next {
                let destination = p(to);
                let army = A;
                let order = Order::MoveArmyNext { army, destination };
                assert_eq!(g.order(&[order]), []);
            }
            g.until("it is at sea", |g| g.d(1).location == p(3));
            act(&mut g);
            g.wait(120);
            let stands = (g.d(1).location.index(), g.path(1).len());
            assert_eq!(stands, (ends, 0), "{what}");
        }
    }
}

/// 언제 거둬도 바다에 남지 않는다. 바다 칸에 모두 모여 다음 길을 받기 직전의 한 틱도 그렇다.
#[test]
fn no_tick_is_wrong_to_take_the_orders_back() {
    const B: ArmyId = ArmyId(2);
    for what in [
        "cancel",
        "dissolve",
        "another corps",
        "operate",
        "dissolve, assign",
    ] {
        for tick in 0..45 {
            let mut world = chart(&["AAAAA~~~AAAAB"]);
            add_army(&mut world, 0, "B");
            add_division(&mut world, 0, 4, Some(A));
            let mut g = Game::of(world);
            assert_eq!(g.order(&[gather(6)]), []);
            let (army, destination) = (A, p(9));
            assert_eq!(g.order(&[Order::MoveArmyNext { army, destination }]), []);
            g.wait(tick);
            let named = |id| g.state.army(id).unwrap().named();
            let dissolve = Order::DissolveCorps { army: named(A) };
            let assign = Order::Assign {
                divisions: vec![DivisionId(1)],
                to: Membership::Corps(named(B)),
            };
            let refused = match what {
                "cancel" => g.order(&[Order::Cancel { army }]),
                "dissolve" => g.order(&[dissolve]),
                "another corps" => g.order(&[assign]),
                "operate" => operate(&mut g, A, Task::Occupy(vec![p(1)])),
                _ => g.order(&[dissolve, assign]),
            };
            assert_eq!(refused, [], "{what}, {tick}");
            g.wait(120);
            let at = g.d(1).location.index();
            assert!(!(5..8).contains(&at), "{what}, {tick}: {at}");
        }
    }
}

/// 한 틱에 여러 명령을 이어 내려도, 어느 차례로 내려도 바다에 남지 않는다. 모으던 조직에 새로 시킨 것이나 거둔 것이 앞에 있어도 같다.
/// `reload`면 끝에 다시 접속한다.
#[test]
fn no_run_of_orders_in_one_tick_leaves_anybody_at_sea() {
    type Run<'a> = (&'a str, &'a dyn Fn(&mut Game));
    // 야전군의 번호. 군단은 하나뿐이다.
    let f = |g: &Game| {
        let field = g.state.armies.iter().position(|a| a.field && !a.dissolved);
        ArmyId::from_index(field.unwrap())
    };
    let give = |g: &mut Game, order: Order| {
        let refused = g.order(std::slice::from_ref(&order));
        assert_eq!(refused, [], "{order:?}");
    };
    let gathers = |army, at| Order::MoveArmy {
        army,
        destination: p(at),
    };
    let dissolve = |g: &Game| Order::DissolveCorps {
        army: g.state.army(A).unwrap().named(),
    };
    let alone: [Run; 5] = [
        ("gather, cancel", &|g| {
            give(g, gathers(A, 1));
            give(g, Order::Cancel { army: A });
        }),
        ("cancel, gather, cancel", &|g| {
            give(g, Order::Cancel { army: A });
            give(g, gathers(A, 1));
            give(g, Order::Cancel { army: A });
        }),
        ("gather, dissolve", &|g| {
            give(g, gathers(A, 1));
            give(g, dissolve(g));
        }),
        ("gather, operate", &|g| {
            give(g, gathers(A, 1));
            assert_eq!(operate(g, A, Task::Occupy(vec![p(1)])), []);
        }),
        ("cancel, dissolve", &|g| {
            give(g, Order::Cancel { army: A });
            give(g, dissolve(g));
        }),
    ];
    let under_a_field: [Run; 5] = [
        ("dissolve, cancel the field army", &|g| {
            give(g, dissolve(g));
            give(g, Order::Cancel { army: f(g) });
        }),
        ("cancel the field army, dissolve", &|g| {
            give(g, Order::Cancel { army: f(g) });
            give(g, dissolve(g));
        }),
        ("dissolve, disband the field army", &|g| {
            give(g, dissolve(g));
            give(g, Order::DisbandField { army: f(g) });
        }),
        ("leave the field army, cancel", &|g| {
            give(
                g,
                Order::AttachCorps {
                    army: A,
                    field: None,
                },
            );
            give(g, Order::Cancel { army: f(g) });
        }),
        ("gather, disband the field army", &|g| {
            give(g, gathers(f(g), 1));
            give(g, Order::DisbandField { army: f(g) });
        }),
    ];
    let runs = alone.iter().map(|run| (false, run));
    for (field, (what, run)) in runs.chain(under_a_field.iter().map(|run| (true, run))) {
        for tick in 0..45 {
            for reload in [false, true] {
                if reload && tick % 3 > 0 {
                    continue; // 오래 걸린다
                }
                let case = format!("{what}, tick {tick}, reload {reload}");
                // 하나는 부두에, 하나는 멀리 있다: 앞의 것이 바다 칸에서 기다린다.
                let mut g = Game::new(&["AAAAAA~~AAAB"], &[5, 0], &[]);
                let army = if field {
                    give(&mut g, Order::CreateField { army: A });
                    f(&g)
                } else {
                    A
                };
                give(&mut g, gathers(army, 6));
                let destination = p(9);
                give(&mut g, Order::MoveArmyNext { army, destination });
                g.wait(tick);
                run(&mut g);
                g.wait(1);
                if reload {
                    g.state = g.state.reloaded();
                }
                g.wait(120);
                for id in [1, 2] {
                    let (at, path) = (g.d(id).location.index(), g.path(id));
                    assert!(![6, 7].contains(&at), "{case}: {id} at {at}");
                    assert!(path.is_empty(), "{case}: {id} goes {path:?}");
                }
            }
        }
    }
}

/// 사단의 `X`도 같다. 군단이 있든 없든, 바다 칸을 거쳐 가라고 했든 바로 가라고 했든, 가던 해안에 내린 다음에 선다. 바다까지만 가라고 한
/// 사단은 그 자리에 선다.
#[test]
fn no_tick_is_wrong_to_call_a_division_back() {
    for corps in [false, true] {
        for (by_sea, ends) in [(true, true), (false, true), (true, false)] {
            for tick in 0..45 {
                let mut g = Game::new(&["AAA~~~AAAB"], &[1], &[]);
                if !corps {
                    let army = g.state.army(A).unwrap().named();
                    assert_eq!(g.order(&[Order::DissolveCorps { army }]), []);
                    g.wait(1);
                }
                let first = go(1, if by_sea { 4 } else { 6 });
                assert_eq!(g.order(&[first]), []);
                if ends {
                    assert_eq!(g.order(&[then(1, 6), then(1, 8)]), []);
                }
                g.wait(tick);
                let at = g.d(1).location;
                let division = DivisionId(1);
                assert_eq!(g.order(&[Order::Recall { division }]), []);
                g.wait(120);
                // 내린 뒤에 불렀으면 거기 서거나, 그다음 칸을 밟던 중이었으면 그 칸에 선다.
                let stops = match at.index() {
                    3..6 if ends => p(6),
                    _ => at,
                };
                assert_eq!(g.d(1).location, stops, "{corps} {by_sea} {ends} {tick}");
            }
        }
    }
}

/// 거둬진 명령의 배를 타고 있다는 것은 다시 접속해도 그대로다: 안쪽까지 가라던 명령이 되살아나지 않고, 새 집결에는 바다에서 바로
/// 돌아선다. 직접 보낸 사단은 그렇지 않다.
#[test]
fn whoever_lands_first_still_does_after_joining_again() {
    for (direct, by_sea) in [(false, false), (false, true), (true, false)] {
        let begin = || {
            let mut g = Game::new(&["AAA~~~AAAB"], &[1], &[]);
            let to = if by_sea { 4 } else { 8 };
            assert_eq!(g.order(&[if direct { go(1, to) } else { gather(to) }]), []);
            if by_sea {
                let (army, destination) = (A, p(8));
                assert_eq!(g.order(&[Order::MoveArmyNext { army, destination }]), []);
            }
            g.until("it is at sea", |g| g.d(1).location == p(3));
            if !direct {
                assert_eq!(g.order(&[Order::Cancel { army: A }]), []);
            }
            g.state = g.state.reloaded();
            g
        };
        let mut g = begin();
        g.wait(200);
        let ends = if direct { 8 } else { 6 };
        assert_eq!(g.d(1).location, p(ends), "{direct} {by_sea}");
        let mut g = begin();
        assert_eq!(g.order(&[gather(1)]), []);
        g.wait(1);
        let turns = g.path(1) == [2, 1];
        assert_eq!(turns, !direct, "{direct} {by_sea}: {:?}", g.path(1));
        g.wait(200);
        // 옛 명령이 다음에 가려던 곳은 잊는다.
        assert_eq!(g.d(1).location, p(1));
    }
}

/// 거쳐 갈 바다 칸에 먼저 닿아 나머지를 기다리던 사단도, 명령이 거둬지면 바다에 남지 않고 그다음 해안에 내린다.
#[test]
fn who_waits_at_sea_for_the_others_lands_too() {
    for dissolves in [false, true] {
        // 1번은 부두 옆에서, 2번은 멀리서 떠난다.
        let mut g = Game::new(&["AAAAAA~~AAAB"], &[5, 0], &[]);
        let destination = p(6);
        let army = A;
        assert_eq!(g.order(&[Order::MoveArmy { army, destination }]), []);
        let destination = p(8);
        assert_eq!(g.order(&[Order::MoveArmyNext { army, destination }]), []);
        g.until("the first waits at sea", |g| {
            g.d(1).location == p(6) && g.path(1).is_empty()
        });
        assert_ne!(g.d(2).location, p(6));
        let army = g.state.army(A).unwrap().named();
        let order = if dissolves {
            Order::DissolveCorps { army }
        } else {
            Order::Cancel { army: A }
        };
        assert_eq!(g.order(&[order]), []);
        g.wait(200);
        assert_eq!((g.d(1).location, g.path(1)), (p(8), vec![]), "{dissolves}");
    }
}

/// 바다의 한 칸을 거쳐 해안으로 가던 군단을 해체하면, 아직 땅에서 항구로 걷던 사단도 그 바다 칸에 서지 않고 다음 해안까지 간다. 다른
/// 브라우저에서 해체해 뷰로 알게 돼도 같다. 바다까지만 가라고 한 것이면 거기까지 간다.
#[test]
fn whoever_still_walked_to_the_port_lands_too_when_the_corps_is_dissolved() {
    for elsewhere in [false, true] {
        for (next, ends) in [(Some(9), 8), (None, 6)] {
            // 1번은 바다에 떠 있고, 2번은 아직 걷고 있다.
            let mut g = Game::new(&["AAAAAA~~AAAB"], &[5, 0], &[]);
            assert_eq!(g.order(&[gather(6)]), []);
            if let Some(to) = next {
                let (army, destination) = (A, p(to));
                let order = Order::MoveArmyNext { army, destination };
                assert_eq!(g.order(&[order]), []);
                // 그 뒤에 갈 곳은 없어진다.
                let destination = p(10);
                let order = Order::MoveArmyNext { army, destination };
                assert_eq!(g.order(&[order]), []);
            }
            g.until("the first is at sea", |g| g.d(1).location == p(6));
            assert!(g.d(2).location < p(5), "{:?}", g.d(2).location);
            let army = g.state.army(A).unwrap().named();
            if elsewhere {
                let order = sim::Order::DissolveCorps { army };
                g.state.give_elsewhere(side(0), order);
            } else {
                assert_eq!(g.order(&[Order::DissolveCorps { army }]), []);
            }
            g.wait(300);
            let stand = [1, 2].map(|id| (g.d(id).location.index(), g.path(id).len()));
            assert_eq!(stand, [(ends, 0); 2], "{elsewhere} {next:?}");
        }
    }
}

/// 명령을 거둔 다음 새로 집결시키면, 내리러 가던 사단도 바다에서 바로 돌아선다. 플레이어가 직접 보낸 사단은 집결이 부르지 않는다.
#[test]
fn a_new_gathering_calls_whoever_was_to_land_first() {
    for direct in [false, true] {
        let mut g = Game::new(&["AAA~~~BBB"], &[1], &[]);
        assert_eq!(g.order(&[if direct { go(1, 6) } else { gather(6) }]), []);
        g.until("it is at sea", |g| g.d(1).location == p(4));
        if !direct {
            assert_eq!(g.order(&[Order::Cancel { army: A }]), []);
            assert_eq!(g.path(1), [5, 6]);
        }
        assert_eq!(g.order(&[gather(1)]), []);
        let way = if direct { vec![5, 6] } else { vec![3, 2, 1] };
        assert_eq!(g.path(1), way, "{direct}");
    }
}

/// 내리러 가던 사단에 직접 내린 명령은 새 명령이다. 이어서 찍어도 그렇다: 첫 해안에서 멈추지 않고, 집결이 부르지도 않는다.
#[test]
fn a_direct_order_to_whoever_was_to_land_first_is_a_new_one() {
    for next in [false, true] {
        let mut g = Game::new(&["AAA~~AAAB"], &[1], &[]);
        assert_eq!(g.order(&[gather(5)]), []);
        g.until("it is at sea", |g| g.d(1).location == p(3));
        assert_eq!(g.order(&[Order::Cancel { army: A }]), []);
        let (division, destination) = (DivisionId(1), p(7));
        let order = if next {
            Order::MoveNext {
                division,
                destination,
            }
        } else {
            go(1, 7)
        };
        assert_eq!(g.order(&[order]), []);
        assert_eq!(g.order(&[gather(1)]), []);
        g.until("it is where it was sent", |g| g.d(1).location == p(7));
    }
}

/// 안쪽의 칸으로 가던 길이었어도 처음 닿는 해안에서 선다.
#[test]
fn a_crossing_whose_orders_are_gone_goes_no_further_than_the_shore() {
    for by_sea in [false, true] {
        for dissolves in [false, true] {
            let mut g = Game::new(&["AAA~~AAAB"], &[1], &[]);
            if by_sea {
                let (army, destination) = (A, p(7));
                assert_eq!(g.order(&[gather(4)]), []);
                assert_eq!(g.order(&[Order::MoveArmyNext { army, destination }]), []);
            } else {
                assert_eq!(g.order(&[gather(7)]), []);
            }
            g.until("it is at sea", |g| g.d(1).location == p(3));
            let army = g.state.army(A).unwrap().named();
            let order = if dissolves {
                Order::DissolveCorps { army }
            } else {
                Order::Cancel { army: A }
            };
            assert_eq!(g.order(&[order]), []);
            g.wait(200);
            assert_eq!(
                (g.d(1).location, g.path(1)),
                (p(5), vec![]),
                "{by_sea} {dissolves}"
            );
        }
    }
}

/// 갈 길 없이 바다에 선 사단과 바다 건너에 남은 사단은 작전을 따라가지 못한다. 나머지는 하던 일을 하고, 군단이 그 까닭을
/// 말한다. 데려오면 까닭은 없어진다.
#[test]
fn a_corps_tells_of_those_that_cannot_follow() {
    // 3은 바다 4에 서 있고, 4는 떠나온 땅에 남아 있다.
    for stray in [3, 4] {
        let mut g = half_ashore();
        let index = |g: &Game, id| g.state.division_index(DivisionId(id)).unwrap();
        for id in [3, 4] {
            assert_eq!(g.order(&[go(id, if id == stray { 4 } else { 5 })]), []);
        }
        g.until("they are there", |g| {
            [3, 4]
                .iter()
                .all(|&id| g.path(id).is_empty() && g.d(id).entry.is_none())
        });
        if stray == 4 {
            let at = index(&g, 4);
            g.state.divisions[at].location = p(0);
        }
        let there = g.d(stray).location;
        assert_eq!(operate(&mut g, A, Task::Front(p(5))), []);
        let wait = |g: &Game| g.state.told(A);
        for _ in 0..40 {
            g.step();
            assert_eq!((wait(&g), g.d(stray).location), (Some(Wait::Apart), there));
            assert_eq!(g.d(1).assignment, Assignment::Hold);
        }
        g.state = g.state.reloaded();
        g.step();
        assert_eq!(wait(&g), Some(Wait::Apart));
        assert_eq!(g.order(&[go(stray, 5)]), []);
        assert_eq!(wait(&g), None, "it is on its way");
        g.until("it follows", |g| g.d(stray).assignment == Assignment::Hold);
        assert_eq!(wait(&g), None);
    }
}

/// 배를 타고 있는 동안 플레이어가 할 수 있는 다른 것들: 어느 것도 사단을 바다에 세워 두지 않는다.
#[test]
fn nothing_the_player_does_meanwhile_strands_a_crossing() {
    const B: ArmyId = ArmyId(3);
    let named = |g: &Game, id: ArmyId| g.state.army(id).unwrap().named();
    let field = |g: &Game| {
        let at = g.state.armies.iter().position(|a| a.field && !a.dissolved);
        ArmyId::from_index(at.unwrap())
    };
    let field_front = |g: &mut Game| {
        g.order(&[Order::CreateField { army: B }]);
        let army = field(g);
        let task = Task::Front(p(5));
        assert_eq!(operate(g, army, task), []);
        army
    };
    type Act<'a> = &'a dyn Fn(&mut Game);
    let acts: [(&str, Act); 16] = [
        ("gather again", &|g| drop(g.order(&[gather(5)]))),
        ("gather at home", &|g| drop(g.order(&[gather(0)]))),
        ("gather further", &|g| drop(g.order(&[gather(6)]))),
        ("and then on", &|g| {
            drop(g.order(&[Order::MoveArmyNext {
                army: A,
                destination: p(6),
            }]));
        }),
        ("one of them elsewhere", &|g| {
            drop(g.order(&[go(3, 0), go(4, 6)]))
        }),
        ("one of them on", &|g| {
            drop(g.order(&[then(3, 6), then(4, 6)]))
        }),
        ("recall", &|g| {
            let recall = |id| Order::Recall {
                division: DivisionId(id),
            };
            drop(g.order(&[recall(3), recall(4)]));
        }),
        ("stop the operation", &|g| {
            drop(g.order(&[Order::Stop { army: A }]));
        }),
        ("a commander of another stance", &|g| {
            g.state.seat(A, Stance::Aggressive);
        }),
        ("receive and favour", &|g| {
            let receive = Order::Receive { army: A, on: true };
            drop(g.order(&[receive, Order::Favor { army: A, on: true }]));
        }),
        ("into a field army that fights", &|g| {
            let field = Some(field_front(g));
            assert_eq!(g.order(&[Order::AttachCorps { army: A, field }]), []);
        }),
        ("operate, and into a field army", &|g| {
            let field = Some(field_front(g));
            assert_eq!(operate(g, A, Task::Occupy(vec![p(5), p(6)])), []);
            assert_eq!(g.order(&[Order::AttachCorps { army: A, field }]), []);
            assert_eq!(
                g.order(&[Order::AttachCorps {
                    army: A,
                    field: None
                }]),
                []
            );
        }),
        ("dissolve", &|g| {
            let army = named(g, A);
            assert_eq!(g.order(&[Order::DissolveCorps { army }]), []);
        }),
        ("into the other corps", &|g| {
            let to = Membership::Corps(named(g, B));
            let divisions = vec![DivisionId(3), DivisionId(4)];
            assert_eq!(g.order(&[Order::Assign { divisions, to }]), []);
        }),
        ("another division joins", &|g| {
            let to = Membership::Corps(named(g, A));
            let divisions = vec![DivisionId(5)];
            assert_eq!(g.order(&[Order::Assign { divisions, to }]), []);
        }),
        ("operate twice", &|g| {
            assert_eq!(operate(g, A, Task::Occupy(vec![p(5), p(6)])), []);
            assert_eq!(operate(g, A, Task::Destroy(p(7))), [Refusal::Persistent]);
            let replace = Order::Replace {
                army: A,
                order_id: 1,
                task: Task::Destroy(p(7)),
            };
            assert_eq!(g.order(&[replace]), []);
        }),
    ];
    for (what, act) in acts {
        for reload in [false, true] {
            let mut g = half_ashore();
            act(&mut g);
            if reload {
                g.state = g.state.reloaded();
            }
            g.until(what, |g| {
                [3, 4]
                    .iter()
                    .all(|&id| ![3, 4].contains(&g.d(id).location.index()))
            });
        }
    }
}

/// 배를 타고 있는 사단을 부르면(`X`) 군단의 일로 돌아간다: 작전 중이면 내린 다음에 배치를 받고, 우클릭으로 따로 보냈던
/// 사단도, 군단이 아무 일도 하지 않을 때도 바다에 남지 않는다.
#[test]
fn a_division_called_back_at_sea_is_not_left_there() {
    for sent_alone in [false, true] {
        for operating in [false, true] {
            let mut g = half_ashore();
            if sent_alone {
                assert_eq!(g.order(&[go(3, 6), go(4, 6)]), []);
            }
            assert_eq!(operate(&mut g, A, Task::Front(p(5))), []);
            if !operating {
                assert_eq!(g.order(&[Order::Stop { army: A }]), []);
            }
            assert!(!g.path(3).is_empty() && !g.path(4).is_empty());
            let recall = |id| Order::Recall {
                division: DivisionId(id),
            };
            assert_eq!(g.order(&[recall(3), recall(4)]), []);
            g.until("both are ashore", |g| {
                [3, 4].iter().all(|&id| g.d(id).location.index() >= 5)
            });
            let posted = |g: &Game| g.d(3).assignment == Assignment::Hold;
            if operating {
                g.until("it has a post", posted);
            }
        }
    }
}

/// 바다 칸을 거쳐 가라고 한 사단(`Shift`+우클릭)을 바다에서 부르면, 찍어 둔 해안에는 내린다.
#[test]
fn a_division_called_back_on_the_way_by_a_sea_lands_where_it_was_told() {
    let mut g = half_ashore();
    assert_eq!(operate(&mut g, A, Task::Front(p(5))), []);
    let by = |g: &Game| if g.d(3).location == p(3) { 4 } else { 3 };
    let by = by(&g);
    assert_eq!(g.order(&[go(3, by), then(3, 5), then(3, 6)]), []);
    let division = DivisionId(3);
    assert_eq!(g.order(&[Order::Recall { division }]), []);
    assert!([3, 4].contains(&g.d(3).location.index()));
    g.until("it lands", |g| g.d(3).location == p(5));
    g.until("it has a post", |g| g.d(3).assignment == Assignment::Hold);
}

/// 내린 다음에 더 가라고 쌓아 둔 것은 부르면 없어지고, 바다까지만 가라고 한 사단은 부른 자리에 선다.
#[test]
fn a_division_called_back_at_sea_forgets_what_follows() {
    let division = DivisionId(3);
    let mut g = half_ashore();
    assert_eq!(operate(&mut g, A, Task::Front(p(5))), []);
    let recall = Order::Recall { division };
    assert_eq!(g.order(&[go(3, 5), then(3, 6), recall.clone()]), []);
    assert_eq!(g.path(3).last(), Some(&5));
    assert!(g.d(3).waypoints.is_empty());

    let mut g = half_ashore();
    assert_eq!(operate(&mut g, A, Task::Front(p(5))), []);
    let by = if g.d(3).location == p(3) { 4 } else { 3 };
    assert_eq!(g.order(&[go(3, by), recall]), []);
    assert!(g.path(3).is_empty());
}

/// 군단이 모으는 중이면, 다른 데로 가던 사단은 바다에서도 부른 때 바로 모이는 곳으로 돌아선다. 가던 해안에 먼저 내리지 않는다.
#[test]
fn a_gathering_corps_calls_its_division_back_at_once() {
    let mut g = half_ashore();
    assert_eq!(g.order(&[go(3, 2)]), []);
    assert_eq!(g.path(3).last(), Some(&2));
    let division = DivisionId(3);
    assert_eq!(g.order(&[Order::Recall { division }]), []);
    g.until("it turns", |g| g.path(3).last() == Some(&5));
    assert!([3, 4].contains(&g.d(3).location.index()));
    g.until("it is there", |g| g.d(3).location == p(5));
}

/// 아직 땅에 있는 사단은 배를 타려던 참이어도 부르면 타지 않는다.
#[test]
fn a_division_called_back_on_the_quay_does_not_sail() {
    let mut g = half_ashore();
    assert_eq!(g.order(&[go(5, 6)]), []);
    g.until("it boards", |g| {
        g.d(5).location == p(2) && g.d(5).progress > 0 && g.path(5)[0] == 3
    });
    let division = DivisionId(5);
    assert_eq!(g.order(&[Order::Recall { division }]), []);
    for _ in 0..40 {
        g.step();
        assert!(g.d(5).location.index() < 3);
    }
}

/// 해안에 올라 싸우던 사단을 바다로 빼다가 부르면, 직접 명령이 남지 않아 군단의 작전이 그 싸움을 다시 맡긴다.
#[test]
fn a_division_called_back_from_a_beach_returns_to_its_corps() {
    let mut g = Game::new(&["AA~~BB"], &[1, 1], &[4]);
    assert_eq!(g.order(&[gather(4)]), []);
    g.until("they fight ashore", |g| g.d(1).entry.is_some());
    assert_eq!(operate(&mut g, A, Task::Occupy(vec![p(4)])), []);
    assert_eq!(g.order(&[go(1, 3)]), []);
    g.step();
    assert!(g.d(1).entry.is_some() && g.d(1).progress > 0);
    let division = DivisionId(1);
    assert_eq!(g.order(&[Order::Recall { division }]), []);
    assert_ne!(g.d(1).assignment, Assignment::Manual);
}

/// 무슨 명령을 어떤 차례로 섞어 내려도, 바다에서 갈 길을 잃고 서 있는 사단은 없다. 싸움이 없는 땅이라 물러나는 일은 없고,
/// 바다를 찍는 것은 뜻한 것이라 섞지 않는다.
#[test]
fn no_mix_of_orders_leaves_a_division_at_sea() {
    const B: ArmyId = ArmyId(3);
    let mut called_at_sea = 0;
    for seed in 0..40 {
        let mut rng = SplitMix64::new(seed);
        let mut roll = |n: usize| {
            let n = u64::try_from(n).expect("작은 수");
            usize::try_from(rng.below(n)).expect("작은 수")
        };
        let mut g = half_ashore();
        let mut told = Vec::new();
        let mut adrift = [0; 6];
        for _ in 0..400 {
            let mut orders = Vec::new();
            if roll(6) == 0 {
                let id = 1 + u32::try_from(roll(5)).expect("작은 수");
                let division = DivisionId(id);
                let to = [0, 1, 2, 5, 6, 7, 8][roll(7)];
                let army = [A, B][roll(2)];
                let order_id = g.state.army(army).unwrap().last_order_id + 1;
                let task = match roll(3) {
                    0 => Task::Front(p(5)),
                    1 => Task::Occupy(vec![p(6), p(7)]),
                    _ => Task::Destroy(p(8)),
                };
                let at_sea = [3, 4].contains(&g.d(id).location.index());
                orders.push(match roll(11) {
                    0 | 1 => {
                        called_at_sea += usize::from(at_sea);
                        Order::Recall { division }
                    }
                    2 => go(id, to),
                    3 => then(id, to),
                    4 => Order::MoveArmy {
                        army,
                        destination: p(to),
                    },
                    5 => Order::MoveArmyNext {
                        army,
                        destination: p(to),
                    },
                    6 => Order::Queue {
                        army,
                        order_id,
                        task,
                    },
                    7 => Order::Start { army },
                    8 => Order::Stop { army },
                    9 => Order::Cancel { army },
                    _ => Order::Assign {
                        divisions: vec![division],
                        to: Membership::Corps(g.state.army(army).unwrap().named()),
                    },
                });
            }
            g.order(&orders);
            told.extend(orders);
            for id in 1..=5 {
                let d = g.d(id);
                let index = usize::try_from(id).expect("작은 수");
                let still = [3, 4].contains(&d.location.index()) && d.path.is_empty();
                adrift[index] = if still { adrift[index] + 1 } else { 0 };
                assert!(adrift[index] < 5, "seed {seed}, {id}: {told:#?}");
            }
        }
    }
    assert!(called_at_sea > 30, "{called_at_sea}");
}

/// 바다의 한 칸을 거쳐 가라고도 하고, 한 틱에 셋까지 이어서도 내리고, 군단과 야전군을 만들고 없애고, 사이에 다시 접속도 한다. 바다까지만
/// 가라고 한 적이 없으면 끝에는 모두 땅에 서 있다. `SEA_GAMES`로 판의 수를, `SEA_SEED`로 첫 시드를 정한다.
#[test]
fn no_run_of_orders_ends_at_sea() {
    let number = |name: &str, usual: u64| {
        let given = std::env::var(name).ok();
        given.map_or(usual, |n| n.parse().expect("수"))
    };
    let first = number("SEA_SEED", 1);
    let mut taken_back = 0;
    for seed in first..first + number("SEA_GAMES", 300) {
        let mut rng = SplitMix64::new(seed);
        let mut roll = |n: usize| {
            let n = u64::try_from(n).expect("작은 수");
            usize::try_from(rng.below(n)).expect("작은 수")
        };
        // 땅 셋이 바다 하나를 함께 마주한다: 배는 한 번만 타므로, 바다 둘을 건너야 하는 곳은 갈 수 없다.
        let mut world = chart(&["AAAA~~~AAAA", "AAA~~A~~AAB", "~~~~~~~~~~~"]);
        add_army(&mut world, 0, "B");
        for (at, corps) in [(0, Some(A)), (3, Some(A)), (2, Some(ArmyId(2))), (3, None)] {
            add_division(&mut world, 0, at, corps);
        }
        let mut g = Game::of(world);
        let mut told = Vec::new();
        for _ in 0..60 {
            let mut orders = Vec::new();
            for _ in 0..[0, 0, 0, 0, 1, 1, 2, 3][roll(8)] {
                let own = |a: &&common::table::Army| a.faction == side(0) && !a.dissolved;
                let armies: Vec<_> = g.state.armies.iter().filter(own).collect();
                if armies.is_empty() {
                    continue;
                }
                let army = armies[roll(armies.len())];
                let corps: Vec<_> = armies.iter().filter(|a| !a.field).collect();
                let id = 1 + u32::try_from(roll(4)).expect("작은 수");
                let division = DivisionId(id);
                let at_sea = g.engine.world().is_sea(g.d(id).location);
                let to = [0, 1, 3, 12, 7, 9, 19, 16][roll(8)];
                let by = [4, 5, 15, 17, 26][roll(5)];
                let (order_id, army) = (army.last_order_id + 1, army.id);
                match roll(16) {
                    0 | 1 => {
                        taken_back += usize::from(at_sea);
                        orders.push(Order::Cancel { army });
                    }
                    2 => {
                        taken_back += usize::from(at_sea);
                        orders.push(Order::Recall { division });
                    }
                    3 => orders.push(go(id, to)),
                    4 => orders.extend([go(id, by), then(id, to)]),
                    5 | 6 => {
                        let destination = p(to);
                        orders.push(Order::MoveArmy { army, destination });
                    }
                    7..=9 => {
                        let destination = p(by);
                        orders.push(Order::MoveArmy { army, destination });
                        let destination = p(to);
                        orders.push(Order::MoveArmyNext { army, destination });
                    }
                    10 => {
                        let task = Task::Occupy(vec![p(to)]);
                        orders.push(Order::Queue {
                            army,
                            order_id,
                            task,
                        });
                        orders.push(Order::Start { army });
                    }
                    11 if !corps.is_empty() => {
                        let army = corps[roll(corps.len())].named();
                        orders.push(Order::DissolveCorps { army });
                    }
                    12 => {
                        let to = match corps.get(roll(corps.len() + 1)) {
                            Some(corps) => Membership::Corps(corps.named()),
                            None => Membership::New,
                        };
                        let divisions = vec![division];
                        orders.push(Order::Assign { divisions, to });
                    }
                    13 => orders.push(Order::CreateField { army }),
                    14 => orders.push(Order::DisbandField { army }),
                    _ => {
                        let field = armies.iter().find(|a| a.field).map(|a| a.id);
                        let field = field.filter(|_| roll(2) == 0);
                        orders.push(Order::AttachCorps { army, field });
                    }
                }
            }
            g.order(&orders);
            if !orders.is_empty() {
                told.push((g.state.tick, orders));
            }
            if roll(20) == 0 {
                g.state = g.state.reloaded();
                told.push((g.state.tick, Vec::new()));
            }
        }
        g.wait(250);
        for d in g.state.divisions.iter().filter(|d| d.faction == side(0)) {
            let sea = g.engine.world().is_sea(d.location);
            let told: Vec<_> = told.iter().map(|told| format!("{told:?}")).collect();
            let told = told.join("\n");
            assert!(!sea && d.path.is_empty(), "seed {seed}, {d:?}:\n{told}");
        }
    }
    assert!(first != 1 || taken_back > 100, "{taken_back}");
}

/// 배를 타는 데는 조직력이 들지 않는다. 내 땅으로 건너는 군단은 지쳐 있어도 해안에서 회복을 기다린다고 하지 않는다.
#[test]
fn a_tired_corps_boards_without_a_wait() {
    let mut g = Game::new(&["AA~~AB"], &[1], &[]);
    g.set_org(1, 1);
    assert_eq!(g.order(&[gather(4)]), []);
    for _ in 0..200 {
        assert_eq!(g.state.told(A), None);
        g.step();
        if g.d(1).location == p(4) {
            return;
        }
    }
    panic!("it never crossed");
}

/// 바다에 선 사단은 야전군의 구간을 나눌 때 세지 않는다. 다시 접속해 구간을 새로 그려도 같다.
#[test]
fn the_sectors_of_a_field_army_do_not_count_those_at_sea() {
    const B: ArmyId = ArmyId(2);
    let mut world = chart(&["~~~~~~~~", "AAAAAAAA", "BBBBBBBB"]);
    assert_eq!(add_army(&mut world, 0, "B"), B);
    for army in [A, B] {
        for at in [9, 10, 13, 14] {
            add_division(&mut world, 0, at, Some(army));
        }
    }
    let mut g = Game::of(world);
    for d in &mut g.state.divisions {
        if (2..=4).contains(&d.id.0) {
            d.location = p(2);
        }
    }
    assert_eq!(g.order(&[Order::CreateField { army: A }]), []);
    let at = g.state.armies.iter().position(|a| a.field && !a.dissolved);
    let at = at.unwrap();
    let (army, field) = (B, Some(ArmyId::from_index(at)));
    assert_eq!(g.order(&[Order::AttachCorps { army, field }]), []);
    let task = Task::Front(p(17));
    assert_eq!(operate(&mut g, field.unwrap(), task), []);
    g.wait(5);
    let sectors = g.state.armies[at].sectors.clone();
    let cells = |id| sectors.iter().filter(|s| s.1 == id).count();
    assert!(cells(A) > 0 && cells(A) * 2 < cells(B), "{sectors:?}");
    g.state = g.state.reloaded();
    assert_eq!(g.state.armies[at].sectors, sectors);
}
