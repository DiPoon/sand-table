//! 교전 위치(이슈 #39, rules.md §1~§4): 공격하는 사단이 목표 칸에 들어가 싸운다. 이슈의 장면
//! 일곱과 마주 선 사단의 우선권, 무작위 판에서 지켜야 할 것을 본다.

mod common;

use common::table::{Command, Engine, State};
use std::collections::BTreeMap;

use sim::testkit::{
    add_army, add_division, add_island, armor, grid, idle_factories, without_products,
};
use sim::{
    ArmyId, DivisionId, Entry, FactionId, Halt, Membership, ProvinceId, Role, SplitMix64, World,
};
use staff::{Assignment, Order, Task, Wait};

const A: ArmyId = ArmyId(1);

fn p(id: u32) -> ProvinceId {
    ProvinceId(id)
}

fn side(index: usize) -> FactionId {
    FactionId::from_index(index)
}

fn give(faction: usize, order: Order) -> Command {
    Command {
        faction: side(faction),
        order,
    }
}

fn go(faction: usize, division: u32, to: u32) -> Command {
    give(
        faction,
        Order::Move {
            division: DivisionId(division),
            destination: p(to),
        },
    )
}

/// 한 판. 틱마다 상태가 세계에 맞는지(`State::check`) 본다. 적 칸에 있는 사단에는 늘 떠나온
/// 칸이 있고 아군 칸에 있는 사단에는 없다는 것도 거기서 본다.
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
        self.state.check(self.engine.world()).expect("유효한 상태");
    }

    /// 조건이 맞을 때까지 명령 없이 돌린다.
    fn until(&mut self, what: &str, done: impl Fn(&State) -> bool) {
        let limit = self.state.tick + 300;
        while !done(&self.state) {
            assert!(self.state.tick < limit, "{what}: {:?}", self.state);
            self.step(&[]);
        }
    }

    fn d(&self, id: u32) -> &common::table::Division {
        self.state.division(DivisionId(id)).expect("살아 있는 사단")
    }

    fn d_mut(&mut self, id: u32) -> &mut common::table::Division {
        let index = self.state.division_index(DivisionId(id));
        &mut self.state.divisions[index.expect("살아 있는 사단")]
    }

    fn owner(&self, at: u32) -> usize {
        self.state.controller(p(at)).expect("주인이 있다").index()
    }

    fn halt(&self, id: u32) -> Option<Halt> {
        let index = self.state.division_index(DivisionId(id));
        self.state.halts(self.engine.world())[index.expect("살아 있는 사단")]
    }

    fn fighting(&self, at: u32) -> bool {
        self.state.provinces[p(at).index()].in_battle
    }

    /// 군단 A에 작전 하나를 맡기고 실행한다.
    fn operate(&mut self, task: Task) {
        let queue = Order::Queue {
            army: A,
            order_id: 1,
            task,
        };
        self.step(&[give(0, queue), give(0, Order::Start { army: A })]);
    }
}

/// 한 줄로 이은 평지 `n`칸(40km 간격). 앞의 절반이 진영 0의 것이고 양 끝이 보급 허브다. 사단은
/// (진영, 칸) 순서대로 번호 1, 2, …를 받고, 진영 0의 사단은 군단 A에 든다.
fn line(n: usize, troops: &[(usize, usize)]) -> World {
    let mut world = grid(n, 1, 2, 0);
    world.provinces[0].hub = 1;
    world.provinces[n - 1].hub = 1;
    without_products(&mut world);
    idle_factories(&mut world, &[0, n - 1]);
    assert_eq!(add_army(&mut world, 0, "A"), A);
    for &(faction, at) in troops {
        add_division(&mut world, faction, at, (faction == 0).then_some(A));
    }
    world
}

/// 두 줄(0~5, 6~11)의 평지. 왼쪽 세 칸씩이 진영 0의 것이다. 나머지는 [`line`]과 같다.
fn two_rows(troops: &[(usize, usize)]) -> World {
    let mut world = grid(6, 2, 2, 0);
    without_products(&mut world);
    idle_factories(&mut world, &[0, 5]);
    assert_eq!(add_army(&mut world, 0, "A"), A);
    for &(faction, at) in troops {
        add_division(&mut world, faction, at, (faction == 0).then_some(A));
    }
    world
}

/// 장면 1. 보병이 평지 40km를 10틱에 걷고, 닿은 틱부터 그 칸에서 싸운다. 이긴 틱에 주인이 된다.
#[test]
fn scene_1_walk_in_then_fight_then_own_it() {
    let mut g = Game::new(line(6, &[(0, 2), (0, 2), (1, 3)]));
    g.step(&[go(0, 1, 3), go(0, 2, 3)]);
    for walked in 1..10 {
        assert_eq!(g.d(1).progress, 4000 * walked);
        assert!(!g.fighting(3) && g.d(1).location == p(2));
        g.step(&[]);
    }
    let entry = Entry {
        from: p(2),
        tick: 10,
    };
    assert_eq!((g.d(1).location, g.d(1).entry), (p(3), Some(entry)));
    assert!(g.fighting(3) && g.d(3).org < 1000 && g.d(1).org + g.d(2).org < 2000);
    while g.fighting(3) {
        assert_eq!(g.owner(3), 1);
        assert_eq!(g.d(3).location, p(3));
        g.step(&[]);
    }
    assert!(g.d(3).retreating);
    assert_eq!((g.owner(3), g.d(1).location), (0, p(3)));
    assert_eq!((g.d(1).entry, g.d(1).assignment), (None, Assignment::Idle));
}

/// 장면 2. 모두 공격하러 들어간 칸은 비고, 다른 쪽의 적이 걸어 들어와 차지한다.
#[test]
fn scene_2_the_province_left_behind_is_empty() {
    // 0  1  2 | 3  4  5
    // 6  7  8 | 9 10 11
    let mut world = grid(6, 2, 2, 0);
    world.unit_types[0].attack = 6; // 싸움이 길게 이어지게
    add_division(&mut world, 0, 2, None);
    add_division(&mut world, 1, 3, None);
    add_division(&mut world, 1, 9, None);
    let mut g = Game::new(world);
    g.step(&[go(0, 1, 3)]);
    g.until("싸움", |s| s.provinces[3].in_battle);
    // 3의 적은 그 변으로 나오지 못하지만, 9의 적은 8을 거쳐 2로 들어온다.
    g.step(&[go(1, 3, 8)]);
    g.until("8을 얻음", |s| s.controller(p(8)) == Some(side(1)));
    g.step(&[go(1, 3, 2)]);
    g.until("2를 얻음", |s| s.controller(p(2)) == Some(side(1)));
    assert!(g.fighting(3) && g.d(1).location == p(3));
    // 떠나온 칸을 잃었고 다른 아군 칸도 닿지 않으므로, 바닥나면 소멸한다(장면 3의 뒤).
    g.d_mut(1).org = 1;
    g.step(&[]);
    assert!(g.state.division(DivisionId(1)).is_none());
    assert_eq!(g.owner(3), 1);
}

/// 장면 3. 조직력이 바닥난 공격 측은 떠나온 칸으로 물러난다. 더 싼 칸이 있어도 그렇고, 떠나온
/// 칸에 적이 있으면 다른 아군 칸으로 간다.
#[test]
fn scene_3_the_loser_falls_back_to_where_it_came_from() {
    for lost in [false, true] {
        // 3 × 3 격자에서 가운데(4)만 적지다.
        let mut world = grid(3, 3, 2, 0);
        world.initial_control.fill(Some(side(0)));
        world.initial_control[4] = Some(side(1));
        add_division(&mut world, 0, 7, None);
        add_division(&mut world, 1, 4, None);
        add_division(&mut world, 1, 4, None);
        let mut g = Game::new(world);
        g.step(&[go(0, 1, 4)]);
        g.until("싸움", |s| s.provinces[4].in_battle);
        if lost {
            g.state.provinces[7].controller = Some(side(1));
        }
        g.d_mut(1).org = 1;
        g.step(&[]);
        let d = g.d(1);
        assert!(d.retreating && d.entry.is_none() && d.role.is_none());
        // 1, 3, 5, 7은 거리가 같다. 떠나온 7이 먼저이고, 없으면 번호가 작은 1이다.
        assert_eq!(d.path, [p(if lost { 1 } else { 7 })]);
        assert_eq!(g.owner(4), 1);
    }
}

/// 장면 4. 싸우던 사단을 뒤로 물리면 걸어 나오고, 떠날 때까지 공격받는다. 작전을 중지하거나
/// 취소해도 떠나온 칸으로 스스로 물러난다.
#[test]
fn scene_4_pulling_out_of_a_fight() {
    for how in ["right click", "pause", "cancel"] {
        let mut g = Game::new(line(6, &[(0, 2), (1, 3)]));
        g.operate(Task::Occupy(vec![p(2), p(3)]));
        g.until("싸움", |s| s.provinces[3].in_battle);
        g.step(&[match how {
            "right click" => go(0, 1, 1),
            "pause" => give(0, Order::Stop { army: A }),
            _ => give(0, Order::Cancel { army: A }),
        }]);
        for walked in 1..10 {
            let org = g.d(1).org;
            assert_eq!(g.d(1).progress, 4000 * walked, "{how}");
            assert_eq!(g.d(1).next_province(), Some(p(2)));
            assert!(g.fighting(3) && g.d(1).role == Some(Role::Front));
            g.step(&[]);
            assert!(g.d(1).org < org || walked == 9, "{how}: {walked}");
        }
        let d = g.d(1);
        assert_eq!((d.location, d.entry, d.role), (p(2), None, None));
        assert!(!d.retreating && !g.fighting(3));
        assert_eq!(g.owner(3), 1);
        if how != "right click" {
            assert_eq!(d.assignment, Assignment::Idle);
            g.step(&[]);
            assert!(g.d(1).path.is_empty(), "{how}");
        }
    }
}

/// `S`(직접 명령 거두기). 군단이 보내 싸우던 사단은 그사이 받은 직접 명령과 쌓아 둔 것을 거두면
/// 그 싸움으로 돌아간다. 같은 틱이든 틱이 지난 뒤든, 몇 번을 누르든 같다. 군단이 치지 않는 칸에서
/// 싸우던 사단은 물러난다.
#[test]
fn recalling_a_division_gives_it_back_to_what_its_corps_had_it_do() {
    let recall = |division| {
        give(
            0,
            Order::Recall {
                division: DivisionId(division),
            },
        )
    };
    let next = |to| {
        give(
            0,
            Order::MoveNext {
                division: DivisionId(1),
                destination: p(to),
            },
        )
    };
    for (when, orders) in [
        ("queued", vec![next(1), next(0)]),
        ("sent away", vec![go(0, 1, 1)]),
        ("sent away, then queued", vec![go(0, 1, 1), next(0)]),
    ] {
        for later in [None, Some(0), Some(3)] {
            let mut world = line(6, &[(0, 2), (1, 3)]);
            world.unit_types[0].attack = 6;
            let mut g = Game::new(world);
            g.operate(Task::Occupy(vec![p(2), p(3)]));
            g.until("싸움", |s| s.provinces[3].in_battle);
            // `None`: given while paused, and taken back before the next tick.
            let Some(later) = later else {
                g.step(&[orders.clone(), vec![recall(1)]].concat());
                let d = g.d(1);
                assert_eq!(
                    (d.assignment, d.post),
                    (Assignment::Occupy, Some(p(3))),
                    "{when}, paused"
                );
                assert!(
                    d.waypoints.is_empty() && d.path.is_empty(),
                    "{when}, paused"
                );
                continue;
            };
            g.step(&orders);
            assert_eq!(g.d(1).assignment, Assignment::Manual, "{when}");
            for _ in 0..later {
                g.step(&[]);
            }
            for _ in 0..2 {
                g.step(&[recall(1)]);
                let d = g.d(1);
                let what = format!("{when}, {later} ticks later");
                assert_eq!(
                    (d.assignment, d.post, d.location),
                    (Assignment::Occupy, Some(p(3)), p(3)),
                    "{what}"
                );
                assert!(
                    d.waypoints.is_empty() && d.path.is_empty() && d.role == Some(Role::Front),
                    "{what}"
                );
                g.step(&[]);
            }
        }
    }
    // 군단의 자리로 걷던 사단은 걸음을 잃지 않는다.
    let mut g = Game::new(line(6, &[(0, 1), (1, 3)]));
    g.operate(Task::Occupy(vec![p(2), p(3)]));
    g.until("걷기", |s| s.divisions[0].progress == 12_000);
    g.step(&[recall(1)]);
    assert_eq!(
        (g.d(1).assignment, g.d(1).progress),
        (Assignment::Occupy, 16_000)
    );
    // 직접 보낸 싸움에서는 물러난다. 직접 받은 명령이 없는 사단에게는 아무 일도 없다.
    let mut g = Game::new(line(6, &[(0, 2), (0, 2), (1, 3)]));
    g.step(&[go(0, 1, 3)]);
    g.until("싸움", |s| s.provinces[3].in_battle);
    g.step(&[recall(1), recall(2)]);
    assert_eq!(
        (g.d(1).assignment, &g.d(1).path),
        (Assignment::Withdraw, &[p(2)].into())
    );
    assert_eq!(
        (g.d(2).assignment, g.d(2).path.len()),
        (Assignment::Idle, 0)
    );
}

/// 사단 하나짜리 군단이 직접 공격으로, 또 지역 점령으로 적 칸에서 싸운다. 멈춘 채 그 사단에 다음 목적지를
/// 쌓고 `S`로 거둔 다음, 두 틱 뒤에 군단의 공격을 거두면 `S`를 누르지 않은 때와 똑같이 물러난다. 그사이
/// 군단에 가용 사단이 없어지지 않는다.
#[test]
fn a_recall_leaves_the_fight_to_the_corps_as_if_nothing_was_ordered() {
    let recall = give(
        0,
        Order::Recall {
            division: DivisionId(1),
        },
    );
    let queued = give(
        0,
        Order::MoveNext {
            division: DivisionId(1),
            destination: p(4),
        },
    );
    for how in ["attack", "occupy"] {
        let run = |touched: bool| {
            let mut world = line(6, &[(0, 2), (1, 3)]);
            world.unit_types[0].attack = 6;
            let mut g = Game::new(world);
            if how == "attack" {
                g.step(&[give(
                    0,
                    Order::MoveArmy {
                        army: A,
                        destination: p(3),
                    },
                )]);
            } else {
                g.operate(Task::Occupy(vec![p(3)]));
            }
            g.until("싸움", |s| s.provinces[3].in_battle);
            if touched {
                g.step(&[queued.clone(), recall.clone()]);
            } else {
                g.step(&[]);
            }
            assert_ne!(g.d(1).assignment, Assignment::Manual, "{how}");
            let wait = g.state.army(A).expect("군단").wait;
            assert_ne!(wait, Some(Wait::NoDivisions), "{how}");
            g.step(&[]);
            g.step(&[give(
                0,
                if how == "attack" {
                    Order::Cancel { army: A }
                } else {
                    Order::Stop { army: A }
                },
            )]);
            g.until("물러남", |s| {
                s.divisions[0].location == p(2) || s.divisions[0].retreating
            });
            let d = g.d(1);
            (d.location, d.retreating, d.assignment, g.state.tick)
        };
        assert_eq!(run(true), run(false), "{how}");
        assert_eq!(run(true).0, p(2), "{how}");
    }
}

/// 중지한 작전을 물러나는 도중에 다시 실행하면, 아직 떠나지 않은 사단은 그 칸에서 계속 싸운다.
#[test]
fn resuming_before_it_has_left_keeps_the_division_in_the_fight() {
    let mut world = line(6, &[(0, 2), (1, 3)]);
    world.unit_types[0].attack = 6;
    let mut g = Game::new(world);
    g.operate(Task::Occupy(vec![p(2), p(3)]));
    g.until("싸움", |s| s.provinces[3].in_battle);
    g.step(&[give(0, Order::Stop { army: A })]);
    assert_eq!(g.d(1).assignment, Assignment::Withdraw);
    assert!(g.d(1).progress > 0);
    g.state = g.state.reloaded();
    g.step(&[give(0, Order::Start { army: A })]);
    let d = g.d(1);
    assert_eq!((d.assignment, d.post), (Assignment::Occupy, Some(p(3))));
    assert!(d.path.is_empty() && d.progress == 0 && d.role == Some(Role::Front));
}

/// 이미 걸어 나오던 사단은 그 명령이 취소돼도 걸어온 만큼을 잃지 않는다.
#[test]
fn cancelling_the_order_it_leaves_by_keeps_the_way_already_walked() {
    let mut world = line(6, &[(0, 2), (1, 3)]);
    world.unit_types[0].attack = 6;
    let mut g = Game::new(world);
    g.operate(Task::Occupy(vec![p(2), p(3)]));
    g.until("싸움", |s| s.provinces[3].in_battle);
    let back = Order::MoveArmy {
        army: A,
        destination: p(0),
    };
    g.step(&[give(0, back)]);
    while g.d(1).progress < 32_000 {
        g.step(&[]);
    }
    g.step(&[give(0, Order::Cancel { army: A })]);
    assert_eq!(g.d(1).assignment, Assignment::Withdraw);
    assert_eq!((g.d(1).progress, g.d(1).path.len()), (36_000, 1));
    g.step(&[]);
    assert_eq!(g.d(1).location, p(2));
    g.step(&[]);
    assert!(g.d(1).path.is_empty());
}

/// 스스로 물러날 때 떠나온 칸을 이미 빼앗겼으면 다른 아군 칸으로 간다. 갈 곳이 없으면 그
/// 자리에서 싸우다가, 길이 생기면 나온다.
#[test]
fn a_withdrawal_finds_another_way_out() {
    let mut world = grid(3, 3, 2, 0);
    world.initial_control.fill(Some(side(1)));
    for mine in [1, 3] {
        world.initial_control[mine] = Some(side(0));
    }
    world.unit_types[0].attack = 1;
    add_army(&mut world, 0, "A");
    add_division(&mut world, 0, 1, Some(A));
    add_division(&mut world, 1, 4, None);
    add_island(&mut world, 0);
    let mut g = Game::new(world);
    g.operate(Task::Occupy(vec![p(4)]));
    g.until("싸움", |s| s.provinces[4].in_battle);
    g.state.provinces[1].controller = Some(side(1));
    let mut cut_off = g.state.clone();
    g.step(&[give(0, Order::Stop { army: A })]);
    assert_eq!(g.d(1).path, [p(3)]);

    cut_off.provinces[3].controller = Some(side(1));
    g.state = cut_off;
    g.step(&[give(0, Order::Stop { army: A })]);
    for _ in 0..5 {
        assert!(g.d(1).path.is_empty() && g.fighting(4));
        g.step(&[]);
    }
    g.state.provinces[5].controller = Some(side(0));
    g.step(&[]);
    assert_eq!(g.d(1).path, [p(5)]);
}

/// 떠나온 칸을 빼앗긴 사단은, 비용이 같아도 적이 들어와 싸우고 있는 아군 칸으로는 물러나지 않는다.
#[test]
fn a_withdrawal_avoids_a_province_under_attack() {
    let mut world = grid(3, 3, 2, 0);
    world.initial_control.fill(Some(side(1)));
    for mine in [1, 3, 5] {
        world.initial_control[mine] = Some(side(0));
    }
    world.unit_types[0].attack = 1;
    add_army(&mut world, 0, "A");
    add_division(&mut world, 0, 1, Some(A));
    add_division(&mut world, 0, 3, None);
    add_division(&mut world, 1, 4, None);
    add_division(&mut world, 1, 6, None);
    let mut g = Game::new(world);
    g.operate(Task::Occupy(vec![p(4)]));
    g.step(&[go(1, 4, 3)]);
    g.until("두 싸움", |s| {
        s.provinces[3].in_battle && s.provinces[4].in_battle
    });
    g.state.provinces[1].controller = Some(side(1));
    g.step(&[give(0, Order::Stop { army: A })]);
    assert_eq!(g.d(1).path, [p(5)]);
}

/// 장면 5. 이웃한 두 칸의 적대 사단이 서로를 향해 나서면 한쪽만 들어가고, 싸움은 상대의 칸에서
/// 벌어진다. 진 쪽은 경로를 둔 채 기다리다가 공격자가 물러나면 나선다.
#[test]
fn scene_5_head_on_only_one_side_goes() {
    let mut first = [0; 2];
    for seed in 1..=40 {
        let mut g = Game::new(line(6, &[(0, 2), (1, 3)]));
        g.state.seed = seed;
        g.step(&[go(0, 1, 3), go(1, 2, 2)]);
        let winner = usize::from(g.d(2).progress > 0);
        first[winner] += 1;
        let (goes, waits) = if winner == 0 { (1, 2) } else { (2, 1) };
        let target = if winner == 0 { 3 } else { 2 };
        assert_eq!(g.d(waits).progress, 0);
        assert_eq!(g.halt(waits), Some(Halt::Opposed));
        assert_eq!(g.halt(goes), None);
        g.until("싸움", |s| s.provinces[target].in_battle);
        // 건너와 싸우는 동안에도 기다리던 쪽은 그 변으로 나가지 못한다.
        for _ in 0..5 {
            assert_eq!(
                (g.d(waits).progress, g.halt(waits)),
                (0, Some(Halt::Opposed))
            );
            g.step(&[]);
        }
        g.d_mut(goes).org = 1;
        g.step(&[]);
        assert!(g.d(goes).retreating && g.halt(waits).is_none());
        g.step(&[]);
        assert!(g.d(waits).progress > 0);
    }
    // 같은 틱, 같은 빠르기면 난수다. 사단 번호가 작은 쪽이 늘 이기지 않는다.
    assert!(first.iter().all(|&n| n >= 10), "{first:?}");
}

/// 우선권의 순서: 먼저 나선 쪽, 같은 틱이면 빠른 쪽. 사단 번호와 무관하다.
#[test]
fn the_earlier_then_the_faster_goes_first() {
    for flip in [false, true] {
        for seed in 1..=10 {
            let troops = if flip {
                [(1, 3), (0, 2)]
            } else {
                [(0, 2), (1, 3)]
            };
            let mut world = line(6, &troops);
            let mut tank = armor();
            tank.key = "tank".into();
            world.unit_types.push(tank);
            let (slow, fast) = if flip { (2, 1) } else { (1, 2) };
            let tanks = world.initial_divisions.iter_mut();
            for d in tanks.filter(|d| d.faction == side(1)) {
                d.unit_type = sim::UnitTypeId(1);
            }
            let orders = [go(0, slow, 3), go(1, fast, 2)];

            let mut g = Game::new(world);
            g.state.seed = seed;
            let mut together = g.state.clone();
            g.step(&orders[..1]);
            g.step(&orders[1..]);
            assert!(g.d(slow).progress > 0 && g.d(fast).progress == 0);

            std::mem::swap(&mut g.state, &mut together);
            g.step(&orders);
            assert!(g.d(fast).progress > 0 && g.d(slow).progress == 0);
        }
    }
}

/// 같은 진영끼리는 마주 지나가고, 후퇴하는 사단은 길을 막지도 막히지도 않는다.
#[test]
fn friends_and_retreats_pass_freely() {
    let mut g = Game::new(line(6, &[(0, 0), (0, 1)]));
    g.step(&[go(0, 1, 1), go(0, 2, 0)]);
    assert!(g.d(1).progress > 0 && g.d(2).progress > 0);

    let mut g = Game::new(line(6, &[(0, 2), (1, 3), (1, 4)]));
    g.step(&[go(0, 1, 3)]);
    g.until("싸움", |s| s.provinces[3].in_battle);
    g.d_mut(1).org = 1;
    g.step(&[go(1, 3, 2)]);
    assert!(g.d(1).retreating && g.d(1).location == p(3));
    // 물러나는 사단이 걷는 변(3→2)으로 적이 함께 걷고, 먼저 닿아도 된다.
    g.step(&[go(1, 2, 2)]);
    assert!(g.d(1).progress > 0 && g.d(2).progress > 0);
}

/// 장면 6. 25% 아래로 떨어진 채 이긴 사단도 칸을 차지하고, 다음 칸으로는 25%부터 나선다.
/// 자세한 것은 attack_start.rs에 있다.
#[test]
fn scene_6_a_worn_winner_takes_it_and_rests_before_the_next() {
    let mut g = Game::new(line(6, &[(0, 2), (1, 3)]));
    g.step(&[go(0, 1, 4)]);
    g.until("싸움", |s| s.provinces[3].in_battle);
    g.d_mut(1).org = 100;
    g.d_mut(2).strength = 1;
    g.step(&[]);
    assert_eq!((g.owner(3), g.d(1).entry), (0, None));
    while g.d(1).org < 250 {
        assert_eq!(g.halt(1), Some(Halt::Organization));
        assert_eq!(g.d(1).progress, 0);
        g.step(&[]);
    }
    g.step(&[]);
    assert!(g.d(1).progress > 0);
}

/// 적 칸에서 싸우는 동안에는 더 깊이 가지 못하고, 이기면 남은 경로를 이어 간다.
#[test]
fn no_going_deeper_before_the_fight_is_won() {
    let mut g = Game::new(line(6, &[(0, 2), (1, 3)]));
    g.step(&[go(0, 1, 4)]);
    g.until("싸움", |s| s.provinces[3].in_battle);
    for _ in 0..5 {
        assert_eq!((g.d(1).progress, g.d(1).path.front()), (0, Some(&p(4))));
        assert_eq!(g.d(1).assignment, Assignment::Manual);
        g.step(&[]);
    }
    g.d_mut(2).strength = 1;
    g.step(&[]);
    g.step(&[]);
    assert!(g.owner(3) == 0 && g.d(1).progress > 0);
}

/// 같은 틱에 바닥나면 함께 물러나고, 칸이 비어도 주인은 그대로다. 사단 번호의 순서와 무관하다.
#[test]
fn both_sides_can_break_in_the_same_tick() {
    for troops in [[(0, 2), (1, 3)], [(1, 3), (0, 2)]] {
        let ours = if troops[0].0 == 0 { 1 } else { 2 };
        let mut g = Game::new(line(6, &troops));
        g.step(&[go(0, ours, 3)]);
        g.until("싸움", |s| s.provinces[3].in_battle);
        g.d_mut(1).org = 1;
        g.d_mut(2).org = 1;
        g.step(&[]);
        assert!(g.d(1).retreating && g.d(2).retreating);
        assert_eq!(g.d(ours).path, [p(2)]);
        assert_eq!(g.d(3 - ours).path, [p(4)]);
        assert!(!g.fighting(3) && g.owner(3) == 1);
        g.until("물러남", |s| s.divisions.iter().all(|d| !d.retreating));
        assert_eq!(g.owner(3), 1);
    }
}

/// 세 진영이 한 칸에서 만나면 공격자끼리는 싸우지 않는다. 방어 측이 사라지면 먼저 도착한 쪽이
/// 차지하고, 남은 쪽이 그 칸의 공격자가 된다.
#[test]
fn the_first_to_arrive_takes_it_and_the_other_attacks_on() {
    for early in [0, 2] {
        // 진영 0 | 진영 1 | 진영 2가 한 칸씩 가진 세 칸에서 가운데를 양쪽이 친다.
        let mut world = grid(3, 1, 3, 0);
        for hub in &mut world.provinces {
            hub.hub = 1;
        }
        add_division(&mut world, 0, 0, None);
        add_division(&mut world, 1, 1, None);
        add_division(&mut world, 2, 2, None);
        let mut g = Game::new(world);
        let (first, second) = if early == 0 { (1, 3) } else { (3, 1) };
        let late = 2 - early;
        g.step(&[go(early, first, 1)]);
        g.step(&[go(late, second, 1)]);
        g.until("둘 다 도착", |s| {
            s.divisions.iter().all(|d| d.location == p(1))
        });
        g.d_mut(1).org = 1000;
        g.d_mut(3).org = 1000;
        g.d_mut(2).strength = 1;
        g.step(&[]);
        assert_eq!(g.state.divisions.len(), 2);
        // 방어하던 사단 하나가 둘 가운데 하나만 되받아쳤다.
        let hurt = g.state.divisions.iter().filter(|d| d.org < 990).count();
        assert!(hurt <= 1);
        assert_eq!(g.owner(1), early);
        assert!(g.d(first).entry.is_none() && g.d(second).entry.is_some());
        g.step(&[]);
        assert!(g.fighting(1) && g.d(first).org < 1000 && g.d(second).org < 1000);
    }
}

/// 방어 측이 걸어 나가 비어도 칸은 공격 측의 것이 된다. 같은 틱에 증원이 닿으면 아니다.
#[test]
fn defenders_walking_out_give_the_province_away_unless_relieved() {
    for relieved in [false, true] {
        let mut world = line(6, &[(0, 2), (1, 3), (1, 4)]);
        world.unit_types[0].attack = 6;
        let mut g = Game::new(world);
        g.step(&[go(0, 1, 3)]);
        g.until("싸움", |s| s.provinces[3].in_battle);
        let mut orders = vec![go(1, 2, 4)];
        if relieved {
            orders.push(go(1, 3, 3));
        }
        g.step(&orders);
        g.until("떠남", |s| s.divisions[1].location == p(4));
        assert_eq!(g.owner(3), usize::from(relieved));
        assert_eq!(g.fighting(3), relieved);
    }
}

/// 조직력이 0인 사단은 싸우지 않는 동안에는 다시 후퇴하지 않고, 전선에서 공격받으면 그 라운드가
/// 끝날 때 후퇴한다.
#[test]
fn an_exhausted_division_retreats_only_from_a_fight() {
    let mut world = line(6, &[(0, 2), (1, 3)]);
    world.provinces[0].hub = 0; // 보급이 없어 조직력이 돌아오지 않는다.
    let mut g = Game::new(world);
    g.d_mut(1).org = 0;
    for _ in 0..5 {
        g.step(&[]);
        assert!(!g.d(1).retreating && g.d(1).org == 0);
    }
    g.step(&[go(1, 2, 2)]);
    g.until("후퇴", |s| s.divisions[0].retreating);
    assert_eq!(g.d(2).location, p(2));
    assert!(g.d(2).org < 1000, "되받아치지 않았다");
    assert_eq!(g.owner(2), 1);
}

/// 공격 사단의 보급은 싸우는 칸에서 센다(economy.md §3). 떠나온 칸까지의 길이 끊기면 보급도
/// 끊긴다.
#[test]
fn supply_is_counted_where_the_fight_is() {
    let mut world = grid(6, 1, 2, 0);
    for province in &mut world.provinces {
        province.hub = 0;
    }
    world.provinces[0].hub = 1;
    add_division(&mut world, 0, 2, None);
    add_division(&mut world, 1, 3, None);
    let mut g = Game::new(world);
    assert_eq!(g.d(1).supply, 1000); // 2홉
    g.step(&[go(0, 1, 3)]);
    g.until("싸움", |s| s.provinces[3].in_battle);
    assert_eq!(g.d(1).supply, 750); // 3홉
    g.state.provinces[2].controller = Some(side(1));
    g.step(&[]);
    assert_eq!(g.d(1).supply, 0);
}

/// 장면 7. 전선·지역 점령·섬멸·야전군이 새 규칙에서 움직이고 예약이 이어진다.
#[test]
fn scene_7_operations_run_through() {
    for field in [false, true] {
        let mut world = line(8, &[(0, 1), (0, 2), (0, 3), (1, 4), (1, 6)]);
        add_island(&mut world, 1);
        let mut g = Game::new(world);
        let mut army = A;
        if field {
            g.step(&[give(0, Order::CreateField { army: A })]);
            army = g.state.armies[0].parent.expect("야전군");
        }
        let queue = |order_id, task| {
            give(
                0,
                Order::Queue {
                    army,
                    order_id,
                    task,
                },
            )
        };
        g.step(&[
            queue(1, Task::Destroy(p(5))),
            queue(2, Task::Occupy(vec![p(3), p(7)])),
            give(0, Order::Start { army }),
        ]);
        let mut fought = 0;
        while g.state.armies[army.index().expect("번호")].queue.len() == 2 {
            assert!(g.state.tick < 1500, "섬멸이 끝나지 않는다");
            fought += usize::from(g.state.provinces.iter().any(|p| p.in_battle));
            g.step(&[]);
        }
        assert!(fought > 10);
        assert!((0..8).all(|at| g.owner(at) == 0));
        assert!(g.state.armies[army.index().expect("번호")].running);
        g.until("점령지의 수비", |s| {
            s.divisions.iter().any(|d| d.assignment == Assignment::Hold)
        });
    }
}

/// 이슈 #38의 1. 쉬던 사단이 문턱까지 회복해도, 싸우고 있거나 걸어가고 있는 사단을 밀어내지
/// 않는다. 나선 사단의 조직력은 출발 문턱(균형 650) 아래로 둔다. 문턱 위이면 새로 나설 사단으로
/// 다시 뽑혀, 자리를 지키는 규칙이 없어도 그대로 남기 때문이다.
#[test]
fn a_rested_division_does_not_push_out_the_one_that_fights() {
    for walking in [false, true] {
        let mut g = Game::new(line(6, &[(0, 2), (0, 2), (1, 3)]));
        g.d_mut(1).org = 600;
        g.operate(Task::Occupy(vec![p(2), p(3)]));
        if !walking {
            g.until("싸움", |s| s.provinces[3].in_battle);
        }
        assert_eq!(g.d(2).assignment, Assignment::Occupy);
        g.d_mut(1).org = 1000;
        for _ in 0..8 {
            g.d_mut(2).org = 400;
            g.step(&[]);
            let d = g.d(2);
            assert_eq!((d.assignment, d.post), (Assignment::Occupy, Some(p(3))));
            // 걷던 사단은 계속 걷고, 싸우던 사단은 걸어 나오지 않는다.
            assert_eq!(d.location, p(if walking { 2 } else { 3 }));
            assert_eq!(d.progress > 0, walking);
            assert_eq!(g.d(1).assignment, Assignment::Hold);
        }
        assert_eq!(g.state.armies[0].wait, None);
    }
}

/// 이슈 #38의 2. 섬멸하던 사단이 이기면, 옆에 적이 지키는 다른 대상이 있어도 싸우던 칸이 그 틱에
/// 우리 것이 된다. 옆의 적은 그다음에 친다.
#[test]
fn a_destroying_winner_owns_the_province_before_it_turns_to_the_next_enemy() {
    let mut g = Game::new(two_rows(&[(0, 2), (1, 3), (1, 9)]));
    g.operate(Task::Destroy(p(3)));
    let first = g.d(1).post.expect("칠 칸");
    let (loser, next) = if first == p(3) { (2, 9) } else { (3, 3) };
    g.until("싸움", |s| s.provinces[first.index()].in_battle);
    g.d_mut(loser).strength = 1;
    while g.fighting(first.0) {
        assert_eq!((g.owner(first.0), g.d(1).post), (1, Some(first)));
        g.step(&[]);
    }
    assert_eq!((g.owner(first.0), g.d(1).location), (0, first));
    // 출발 문턱(균형 650)을 넘긴 사단이라 바로 다음 적에게 간다.
    assert!(g.d(1).org >= 650);
    g.until("옆의 적과의 싸움", |s| s.provinces[next].in_battle);
    assert_eq!(g.owner(first.0), 0);
}

/// 이슈 #38의 2. 섬멸하는 사단이 빈 칸으로 걷는 동안 다른 대상 칸에 적이 나타나도, 걷던 칸에 먼저
/// 들어가 차지한다. 옆의 적은 그다음에 친다.
#[test]
fn a_destroying_division_finishes_its_step_into_an_empty_province() {
    let mut g = Game::new(two_rows(&[(0, 2), (1, 11)]));
    g.operate(Task::Destroy(p(3)));
    let first = g.d(1).post.expect("칠 칸");
    let next = if first == p(3) { 9 } else { 3 };
    g.until("걸음", |s| {
        let d = &s.divisions[0];
        d.next_province() == Some(first) && d.progress > 0
    });
    let from = g.d(1).location;
    g.d_mut(2).location = p(next);
    g.step(&[]);
    assert_eq!(g.d(1).location, from, "적이 나타난 뒤에도 걷는다");
    while g.owner(first.0) == 1 {
        assert_eq!(g.d(1).post, Some(first));
        g.step(&[]);
    }
    assert_eq!(g.d(1).location, first);
    g.until("옆의 적과의 싸움", |s| {
        s.provinces[p(next).index()].in_battle
    });
    assert_eq!(g.owner(first.0), 0);
}

/// 싸우는 칸을 점령 대상에서 지우면 그 사단은 물러난다.
#[test]
fn erasing_the_target_pulls_the_division_out() {
    let mut g = Game::new(line(6, &[(0, 2), (1, 3)]));
    g.operate(Task::Occupy(vec![p(2), p(3)]));
    g.until("싸움", |s| s.provinces[3].in_battle);
    g.step(&[give(
        0,
        Order::Replace {
            army: A,
            order_id: 1,
            task: Task::Occupy(vec![p(2)]),
        },
    )]);
    assert_eq!(g.d(1).next_province(), Some(p(2)));
    g.until("물러남", |s| s.divisions[0].location == p(2));
    assert!(!g.fighting(3) && g.owner(3) == 1);
}

/// 적 칸에 닿은 직접 명령은 이길 때까지 끝나지 않는다. 실행 중인 군단이 그 사단을 도로
/// 데려가지 않고, 싸우는 칸을 다시 눌러도 같다. 집결도 이겨야 끝난다.
#[test]
fn direct_orders_and_rallies_end_only_when_the_province_is_won() {
    for rally in [false, true] {
        let mut g = Game::new(line(6, &[(0, 2), (1, 3)]));
        if rally {
            g.step(&[give(
                0,
                Order::MoveArmy {
                    army: A,
                    destination: p(3),
                },
            )]);
        } else {
            g.operate(Task::Front(p(2)));
            g.step(&[go(0, 1, 3)]);
        }
        g.until("싸움", |s| s.provinces[3].in_battle);
        for round in 0..6 {
            let again = [go(0, 1, 3)];
            g.step(if round == 3 && !rally { &again } else { &[] });
            let want = if rally {
                Assignment::Rally
            } else {
                Assignment::Manual
            };
            assert_eq!((g.d(1).assignment, g.d(1).location), (want, p(3)));
            assert_eq!(g.state.armies[0].destination, rally.then_some(p(3)));
            assert_eq!(
                g.state.armies[0].wait,
                (!rally).then_some(Wait::NoDivisions)
            );
        }
        g.d_mut(2).strength = 1;
        g.step(&[]);
        assert_eq!((g.owner(3), g.d(1).assignment), (0, Assignment::Idle));
        g.step(&[]);
        assert_eq!(g.state.armies[0].destination, None);
    }
}

/// 끊긴 아군 칸으로 뚫고 가는 사단은 같은 명령을 몇 번 되풀이해도 하던 싸움을 잇고, 아군 땅으로
/// 이어진 칸을 누르면 물러난다. 물러나는 걸음도 되풀이한 명령에 끊기지 않는다. 물러나던 중에
/// 끊긴 아군 칸을 누르면 적지를 지나는 길을 받아 남아 싸운다.
#[test]
fn repeating_an_order_neither_breaks_off_nor_restarts_anything() {
    // 0 1 2 3 4
    // 5 6 7 8 9   아군은 0, 4, 5. 0의 사단을 4로 보낸다. 1에 적이 있다.
    for rally in [false, true] {
        let mut world = grid(5, 2, 2, 0);
        world.initial_control.fill(Some(side(1)));
        for mine in [0, 4, 5] {
            world.initial_control[mine] = Some(side(0));
        }
        world.unit_types[0].attack = 1;
        add_army(&mut world, 0, "A");
        add_division(&mut world, 0, 0, Some(A));
        add_division(&mut world, 1, 1, None);
        let to = |at| {
            if rally {
                give(
                    0,
                    Order::MoveArmy {
                        army: A,
                        destination: p(at),
                    },
                )
            } else {
                go(0, 1, at)
            }
        };
        let mut g = Game::new(world);
        g.step(&[to(4)]);
        g.until("싸움", |s| s.provinces[1].in_battle);
        for _ in 0..3 {
            g.step(&[to(4)]);
            assert_eq!((g.d(1).location, g.d(1).progress), (p(1), 0));
            assert_eq!(g.d(1).path, [2, 3, 4].map(p));
        }
        // 5는 0을 거쳐 아군 땅으로 이어진다.
        for walked in 1..=3 {
            g.step(&[to(5)]);
            assert_eq!(g.d(1).progress, 4000 * walked);
            assert_eq!(g.d(1).path, [0, 5].map(p));
        }
        g.step(&[to(4)]);
        assert_eq!(g.d(1).progress, 0);
        assert_eq!(g.d(1).path, [2, 3, 4].map(p));
        assert!(g.fighting(1));
    }
}

/// 출발한 칸에서는 아군 땅의 길이 없었어도 싸우는 칸에서 이어지면, 다시 누를 때 그 길로
/// 물러난다(아군 땅의 길이 먼저다). 한 번 바뀐 길은 다시 눌러도 그대로다.
#[test]
fn repeating_an_order_takes_a_friendly_way_that_opens_where_it_stands() {
    // 0 1 2 3
    // 4 5 6 7   아군은 0, 3, 5, 6, 7. 0의 사단을 3으로 보낸다. 1에 적이 있다.
    let mut world = grid(4, 2, 2, 0);
    world.initial_control.fill(Some(side(0)));
    for theirs in [1, 2, 4] {
        world.initial_control[theirs] = Some(side(1));
    }
    world.unit_types[0].attack = 1;
    add_division(&mut world, 0, 0, None);
    add_division(&mut world, 1, 1, None);
    let mut g = Game::new(world);
    g.step(&[go(0, 1, 3)]);
    g.until("싸움", |s| s.provinces[1].in_battle);
    assert_eq!(g.d(1).path, [2, 3].map(p));
    for walked in 1..=3 {
        g.step(&[go(0, 1, 3)]);
        assert_eq!(g.d(1).path, [5, 6, 7, 3].map(p));
        assert_eq!(g.d(1).progress, 4000 * walked);
    }
}

/// 사단의 자리와 마지막으로 건넌 변.
#[derive(Clone, Copy)]
struct Track {
    at: ProvinceId,
    crossed: Option<(ProvinceId, ProvinceId)>,
}

/// 무작위 판에서 이슈의 "끝난 조건"을 센다. 앞의 셋이 모두 0이어야 한다.
#[derive(Default)]
struct Tally {
    /// 자리를 맞바꾼 적대 사단.
    swapped: usize,
    /// 방어 측이 남은 칸의 통제자 변경.
    flipped: usize,
    /// 선 칸에 전투나 적이 없는데 전투에 든 사단. 사단은 선 칸에서만 싸우므로, 이것이 0이면
    /// 두 전투에 함께 든 사단도 없다.
    elsewhere: usize,
    crossings: usize,
    captures: usize,
    fights: usize,
    opposed: usize,
    tracks: BTreeMap<DivisionId, Track>,
}

impl Tally {
    /// 한 틱의 앞뒤를 본다. 앞의 둘은 엔진의 규칙을 다시 적지 않고 위치와 통제자만으로 센다.
    fn watch(&mut self, world: &World, before: &State, now: &State) {
        now.check(world).expect("유효한 상태");
        let halts = now.halts(world);
        self.opposed += halts.iter().filter(|h| **h == Some(Halt::Opposed)).count();

        let mut crossed = Vec::new();
        for old in &before.divisions {
            let Some(d) = now.division(old.id) else {
                self.tracks.remove(&old.id);
                continue;
            };
            let track = self.tracks.entry(d.id).or_insert(Track {
                at: old.location,
                crossed: None,
            });
            if d.location != track.at {
                let edge = (track.at, d.location);
                *track = Track {
                    at: d.location,
                    crossed: Some(edge),
                };
                // 조직력이 남은 사단만 본다. 후퇴하던 사단은 닿은 틱에 후퇴가 풀린다.
                if !old.retreating && old.org > 0 {
                    crossed.push((old, edge));
                }
            }
        }
        for &(d, (from, to)) in &crossed {
            self.crossings += 1;
            for other in &before.divisions {
                if other.faction == d.faction || other.retreating {
                    continue;
                }
                let Some(other_now) = now.division(other.id) else {
                    continue;
                };
                // 방금 떠나온 칸에, 같은 변을 반대로 건너온 적이 있으면 맞바꾼 것이다.
                // 예전에 건너와 이미 그 칸의 주인이 된 적은 지나친 상대가 아니다.
                let there = self.tracks[&other.id];
                let passed = there.at == from && there.crossed == Some((to, from));
                let recent = other.location == to || other.entry.is_some();
                self.swapped += usize::from(passed && recent && !other_now.retreating);
            }
        }
        for (at, (old, new)) in before.provinces.iter().zip(&now.provinces).enumerate() {
            if old.controller == new.controller {
                continue;
            }
            self.captures += 1;
            // 통제자가 바뀐 칸에 옛 주인의, 후퇴하지 않는 사단이 남아 있으면 안 된다.
            let defended = now.divisions.iter().any(|d| {
                d.location.index() == at && !d.retreating && Some(d.faction) == old.controller
            });
            self.flipped += usize::from(defended);
        }
        for d in now.divisions.iter().filter(|d| d.role.is_some()) {
            self.fights += 1;
            let enemy = now
                .divisions
                .iter()
                .any(|e| e.location == d.location && e.faction != d.faction && e.role.is_some());
            let here = now.provinces[d.location.index()].in_battle && enemy;
            self.elsewhere += usize::from(!here || d.retreating);
        }
    }

    fn passes(&self) {
        let broken = (self.swapped, self.flipped, self.elsewhere);
        assert_eq!(broken, (0, 0, 0));
        // 볼 것이 있는 판이어야 한다.
        let seen = (self.crossings, self.captures, self.fights, self.opposed);
        assert!(
            seen.0 > 5000 && seen.1 > 1000 && seen.2 > 5000 && seen.3 > 100,
            "{seen:?}"
        );
    }
}

/// 군단과 야전군의 작전, 우클릭, 수정, 중지와 취소, 편성, 사단의 직접 이동을 섞은 무작위 명령.
fn random_orders(rng: &mut SplitMix64, world: &World, state: &State) -> Vec<Command> {
    let mut out = Vec::new();
    let mut roll = |n: usize| {
        let n = u64::try_from(n).expect("작은 수");
        usize::try_from(rng.below(n)).expect("작은 수")
    };
    for a in state.armies.iter().filter(|a| !a.dissolved) {
        if roll(40) != 0 {
            continue;
        }
        let (army, faction) = (a.id, a.faction);
        let point = ProvinceId::from_index(roll(world.provinces.len()));
        let order_id = a.last_order_id + 1;
        // 칠한 곳: 고른 칸과 그 둘레.
        let mut area: Vec<_> = world.province(point).edges.iter().map(|e| e.to).collect();
        area.push(point);
        area.sort_unstable();
        let task = match roll(3) {
            0 => Some(Task::Occupy(area)),
            1 => Some(Task::Front(point)),
            _ => Some(Task::Destroy(point)),
        };
        let field = state
            .armies
            .iter()
            .find(|f| f.field && !f.dissolved && f.faction == faction);
        let order = match roll(11) {
            0 => Order::Stop { army },
            1 => Order::Cancel { army },
            2 if roll(3) == 0 => Order::MoveArmy {
                army,
                destination: point,
            },
            2 => Order::MoveArmyNext {
                army,
                destination: point,
            },
            3 if a.field => Order::DisbandField { army },
            3 if field.is_none() => Order::CreateField { army },
            3 | 4 if !a.field => Order::AttachCorps {
                army,
                field: field.map(|f| f.id).filter(|_| roll(4) != 0),
            },
            // 이미 실행 중인 조직에 실행은 아무 일도 아니다. 멈추는 편이 싸우던 사단을 물러나게 한다.
            5 if a.running => Order::Stop { army },
            5 => Order::Start { army },
            6 => match (task, a.order_ids.first()) {
                (Some(task), Some(&order_id)) => Order::Replace {
                    army,
                    order_id,
                    task,
                },
                _ => continue,
            },
            _ => match task {
                Some(task) => Order::Queue {
                    army,
                    order_id,
                    task,
                },
                None => continue,
            },
        };
        // 집결은 하던 작전을 남긴다. 절반은 먼저 모두 거두고 모은다.
        if matches!(order, Order::MoveArmy { .. }) && roll(2) == 0 {
            let order = Order::Cancel { army };
            out.push(Command { faction, order });
        }
        // 중지한 조직은 다음에 실행을 뽑을 때까지 멈춰 있다.
        // 한곳에 모은 조직은 다음 작전을 받으면 다시 나선다.
        let waits = a.wait == Some(Wait::Paused) && !a.gathered;
        let start = matches!(order, Order::Queue { .. }) && !waits;
        out.push(Command { faction, order });
        if start {
            let order = Order::Start { army };
            out.push(Command { faction, order });
        }
    }
    for d in &state.divisions {
        if roll(900) == 0 {
            let corps =
                |a: &&common::table::Army| a.faction == d.faction && !a.field && !a.dissolved;
            let corps: Vec<_> = state.armies.iter().filter(corps).map(|a| a.id).collect();
            let to = match roll(6) {
                0 => Membership::Independent,
                1 if corps.len() < common::table::Army::MAX_CORPS => Membership::New,
                _ => Membership::Corps(corps[roll(corps.len())]),
            };
            let divisions = vec![d.id];
            out.push(Command {
                faction: d.faction,
                order: Order::Assign { divisions, to },
            });
        }
        if roll(300) == 0 {
            out.push(Command {
                faction: d.faction,
                order: Order::Move {
                    division: d.id,
                    destination: ProvinceId::from_index(roll(world.provinces.len())),
                },
            });
            for _ in 0..roll(4) {
                out.push(Command {
                    faction: d.faction,
                    order: Order::MoveNext {
                        division: d.id,
                        destination: ProvinceId::from_index(roll(world.provinces.len())),
                    },
                });
            }
        }
    }
    out
}

#[test]
fn random_operations_never_swap_never_flip_a_defended_province() {
    let mut tally = Tally::default();
    let mut world = grid(12, 8, 3, 20);
    // 판이 빨리 식지 않고 오래 싸우게 생산품을 넉넉히 준다.
    for output in &mut world.rules.economy.factory_output {
        *output *= 10;
    }
    for army in 0..6 {
        let id = add_army(&mut world, army / 2, "A");
        for (i, d) in world.initial_divisions.iter_mut().enumerate() {
            if d.faction.index() == army / 2 && i % 2 == army % 2 {
                d.army = Some(id);
            }
        }
    }
    let mut seen = [0; 3];
    for seed in 1..=8 {
        let mut rng = SplitMix64::new(seed);
        let mut g = Game::new(world.clone());
        g.state.seed = seed;
        tally.tracks.clear();
        for _ in 0..1000 {
            let before = g.state.clone();
            let commands = random_orders(&mut rng, &world, &before);
            g.engine.step(&mut g.state, &commands);
            tally.watch(&world, &before, &g.state);
            let armies = &g.state.armies;
            let paused = |a: &&common::table::Army| a.wait == Some(Wait::Paused);
            seen[0] += armies.iter().filter(paused).count();
            let pulling_out = |d: &&common::table::Division| d.assignment == Assignment::Withdraw;
            seen[1] += g.state.divisions.iter().filter(pulling_out).count();
            let shared = |f: &&common::table::Army| {
                armies.iter().filter(|a| a.parent == Some(f.id)).count() > 1
            };
            seen[2] += armies.iter().filter(|f| f.running).filter(shared).count();
        }
    }
    tally.passes();
    // 멈춘 조직, 스스로 물러나는 사단, 군단 여럿으로 싸우는 야전군이 있는 판이어야 한다.
    assert!(seen.iter().all(|&n| n > 100), "{seen:?}");
}
