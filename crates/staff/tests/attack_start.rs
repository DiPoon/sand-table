//! 나아갈 조직력(rules.md §2): 어느 명령이든 조직력이 25% 미만인 사단은 적이 있든 비어 있든
//! 적지로 나서지 않고 그 앞에서 기다리며, 25%가 되면 다시 명령하지 않아도 간다. 나선 뒤에는
//! 다시 묻지 않는다.

mod common;

use common::table::{self, Command, Engine, State};
use sim::testkit::{add_army, add_division, grid, sample_commanders, without_products};
use sim::{ArmyId, CommanderId, DivisionId, FactionId, Halt, ProvinceId, Role, World};
use staff::{Assignment, Order, Task, Wait};

const A: ArmyId = ArmyId(1);
/// 공격받는 칸. 아군 사단은 1에서 시작한다.
const TARGET: ProvinceId = ProvinceId(3);

fn side(index: usize) -> FactionId {
    FactionId::from_index(index)
}

fn give(faction: usize, order: Order) -> Command {
    Command {
        faction: side(faction),
        order,
    }
}

fn direct(faction: usize, division: u32, to: ProvinceId) -> Command {
    give(
        faction,
        Order::Move {
            division: DivisionId(division),
            destination: to,
        },
    )
}

fn rally(army: ArmyId, to: ProvinceId) -> Command {
    give(
        0,
        Order::MoveArmy {
            army,
            destination: to,
        },
    )
}

/// 한 줄로 이은 평지 여섯 칸. 왼쪽 셋이 아군이고, 군단 A의 사단 `ours`개는 접경(2)에 있다.
/// 지형과 보급은 같고 전달 지연은 없다.
fn board(ours: usize, enemies: &[usize]) -> World {
    let mut world = grid(6, 1, 2, 0);
    world.provinces[5].hub = 1;
    without_products(&mut world);
    world.rules.operations.order_delay = 0;
    world.commanders = sample_commanders();
    assert_eq!(add_army(&mut world, 0, "A"), A);
    for _ in 0..ours {
        add_division(&mut world, 0, 2, Some(A));
    }
    for &at in enemies {
        add_division(&mut world, 1, at, None);
    }
    world
}

fn step(engine: &mut Engine, state: &mut State, commands: &[Command]) {
    let result = engine.step(state, commands);
    assert_eq!(result.rejections, [], "tick {}", state.tick);
    state.check(engine.world()).expect("유효한 상태");
}

/// 적 사단이 입은 피해가 있는가. 보급이 닿는 적이라 전투 말고는 병력이 줄지 않는다.
fn enemy_strength(state: &State) -> i32 {
    state
        .divisions
        .iter()
        .filter(|d| d.faction == side(1))
        .map(|d| d.strength)
        .sum()
}

/// 사단마다 적지 앞에서 조직력이 차기를 기다리는가.
fn recovering(engine: &Engine, state: &State) -> Vec<bool> {
    state
        .halts(engine.world())
        .into_iter()
        .map(|halt| halt == Some(Halt::Organization))
        .collect()
}

/// 목표 칸에서 전투가 벌어질 때까지 돌린다.
fn until_battle(engine: &mut Engine, state: &mut State) {
    while !state.provinces[TARGET.index()].in_battle {
        assert!(state.tick < 60, "전투가 벌어지지 않는다");
        step(engine, state, &[]);
    }
}

#[test]
fn a_direct_order_waits_at_the_enemy_and_sets_out_on_its_own_at_the_minimum() {
    for again in [false, true] {
        let mut engine = Engine::new(board(1, &[3]));
        let mut state = engine.initial_state(1);
        let before = enemy_strength(&state);
        state.divisions[0].org = 0;
        let order = direct(0, 1, TARGET);
        step(&mut engine, &mut state, std::slice::from_ref(&order));
        // 조직력은 틱마다 10씩 돌아온다. 되풀이해 명령해도 달라지지 않는다.
        for tick in 1..=25 {
            let d = &state.divisions[0];
            assert_eq!(d.org, 10 * tick);
            assert_eq!(d.progress, 0);
            assert_eq!(d.location, ProvinceId(2));
            assert_eq!(d.path, [TARGET]);
            assert_eq!(recovering(&engine, &state), [tick < 25, false]);
            if tick == 12 {
                state = state.reloaded();
                engine = Engine::new(engine.world().clone());
            }
            let orders = if again {
                vec![order.clone()]
            } else {
                Vec::new()
            };
            step(&mut engine, &mut state, &orders);
        }
        for walked in 1..10 {
            assert_eq!(state.divisions[0].progress, 4000 * walked);
            assert_eq!(recovering(&engine, &state), [false, false]);
            assert_eq!(enemy_strength(&state), before);
            step(&mut engine, &mut state, &[]);
        }
        // 닿은 틱부터 싸운다.
        assert_eq!(state.divisions[0].location, TARGET);
        assert_eq!(state.divisions[0].role, Some(Role::Front));
        assert!(state.provinces[3].in_battle && enemy_strength(&state) < before);
    }
}

/// 비율은 그 사단의 최대 조직력에 대한 것이고 병력은 보지 않는다.
#[test]
fn the_minimum_is_a_share_of_the_units_own_organization() {
    for (org, strength, sets_out) in [(199, 10_000, false), (200, 1, true)] {
        let mut world = board(1, &[3]);
        world.unit_types[0].max_org = 800;
        let mut engine = Engine::new(world);
        let mut state = engine.initial_state(1);
        state.divisions[0].org = org;
        state.divisions[0].strength = strength;
        // 이 틱의 회복으로 199도 200을 넘으므로, 나섰는지는 진행도로 본다.
        step(&mut engine, &mut state, &[direct(0, 1, TARGET)]);
        assert_eq!(state.divisions[0].progress > 0, sets_out);
    }
}

#[test]
fn a_rally_goes_with_the_fit_and_the_rest_follow_one_by_one() {
    for field in [false, true] {
        let mut engine = Engine::new(board(3, &[3]));
        let mut state = engine.initial_state(1);
        let mut army = A;
        if field {
            step(
                &mut engine,
                &mut state,
                &[give(0, Order::CreateField { army: A })],
            );
            army = state.armies[0].parent.expect("야전군");
        }
        state.divisions[1].org = 200;
        state.divisions[2].org = 210;
        step(&mut engine, &mut state, &[rally(army, TARGET)]);
        let mut left = [0; 3];
        for tick in 1..=8 {
            for (d, left) in state.divisions.iter().zip(&mut left) {
                assert_eq!(d.assignment, Assignment::Rally);
                if *left == 0 && d.progress > 0 {
                    *left = tick;
                }
            }
            let wait = state.army(army).expect("집결 조직").wait;
            let waits = recovering(&engine, &state).contains(&true);
            assert_eq!(wait, waits.then_some(Wait::Partial), "tick {tick}");
            step(&mut engine, &mut state, &[]);
        }
        // 틱마다 10씩 회복해, 250이 된 다음 틱에 저마다 나선다.
        assert_eq!(left, [1, 6, 5]);
    }
}

/// 지역 점령과 섬멸에서도, 대상지가 비어 있어도 같다. 군단장의 보정으로 출발 문턱이 0이 되어도
/// 25%는 지킨다.
#[test]
fn operations_obey_the_minimum_even_when_the_commander_would_go_earlier() {
    for (destroy, defended) in [(false, true), (true, true), (false, false), (true, false)] {
        let mut world = board(1, if defended { &[3] } else { &[] });
        world.commanders[0].mode_shift = -1000;
        world.armies[0].commander = CommanderId::new(1);
        let (mut engine, mut state) = operate_with(world, destroy, |state| {
            state.divisions[0].org = 100;
        });
        for _ in 0..15 {
            assert_eq!(state.divisions[0].assignment, Assignment::Occupy);
            assert_eq!(state.divisions[0].progress, 0);
            let waits = state.divisions[0].org < 250;
            assert_eq!(recovering(&engine, &state)[0], waits);
            assert_eq!(state.armies[0].wait, waits.then_some(Wait::Recovering));
            step(&mut engine, &mut state, &[]);
        }
        assert_eq!(state.divisions[0].progress, 4000);
        assert_eq!(state.armies[0].wait, None);
    }
}

/// 하던 공격은 25% 아래에서도 이어지고, 이기면 그 틱에 칸을 차지한다. 그다음 칸으로 나서는
/// 것은 새 출발이라 비어 있어도 25%가 필요하다.
#[test]
fn a_worn_attack_goes_on_and_wins_the_province_but_not_the_next() {
    for enemies in [&[3][..], &[3, 4]] {
        for (mut engine, mut state) in sent(&board(5, enemies), 1000, ProvinceId(4)) {
            let orders: Vec<_> = (2..=5).map(|id| direct(0, id, ProvinceId(4))).collect();
            step(&mut engine, &mut state, &orders);
            until_battle(&mut engine, &mut state);
            while state.divisions[..5].iter().any(|d| d.entry.is_none()) {
                step(&mut engine, &mut state, &[]);
            }
            // 먼저 닿은 사단이 전선에 서고, 뒤에 온 사단은 예비대에서 시작한다.
            let reserves = |s: &State| {
                let reserve = |d: &&common::table::Division| d.role == Some(Role::Reserve);
                s.divisions[..5].iter().filter(reserve).count()
            };
            assert!(reserves(&state) > 0);
            let worn = |state: &mut State| {
                for d in &mut state.divisions[..5] {
                    d.org = 100;
                }
            };
            worn(&mut state);
            state.divisions[5].strength = 1;
            assert_eq!(state.controller(TARGET), Some(side(1)));
            step(&mut engine, &mut state, &[]);
            assert_eq!(state.divisions.len(), 4 + enemies.len(), "적이 소멸했다");
            assert_eq!(state.controller(TARGET), Some(side(0)));
            assert!(state.divisions[..5].iter().all(|d| d.entry.is_none()));
            for _ in 0..5 {
                worn(&mut state);
                step(&mut engine, &mut state, &[]);
                assert_eq!(recovering(&engine, &state)[..5], [true; 5]);
                assert_eq!(state.controller(ProvinceId(4)), Some(side(1)));
            }
        }
    }
}

/// 접경의 사단들로 목표 칸을 점령하거나 섬멸하는 작전을 실행한다.
fn operate(world: World, destroy: bool) -> (Engine, State) {
    operate_with(world, destroy, |_| {})
}

/// [`operate`]와 같되, 실행하기 전에 처음 상태를 `prepare`로 고친다.
fn operate_with(world: World, destroy: bool, prepare: impl Fn(&mut State)) -> (Engine, State) {
    let task = if destroy {
        table::destroy(&world, &world.initial_control, side(0), TARGET).expect("섬멸 대상")
    } else {
        Task::Occupy(vec![ProvinceId(2), TARGET])
    };
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    prepare(&mut state);
    let queue = Order::Queue {
        army: A,
        order_id: 1,
        task,
    };
    step(
        &mut engine,
        &mut state,
        &[give(0, queue), give(0, Order::Start { army: A })],
    );
    (engine, state)
}

/// 작전으로 하던 공격도 군단장의 문턱과 25% 아래에서 바닥날 때까지 이어진다. 끊기면 떠나온
/// 칸으로 물러나 군단장의 문턱(균형 650)까지 쉬고 다시 나선다.
#[test]
fn an_operations_attack_also_goes_on_until_it_breaks() {
    for destroy in [false, true] {
        let (mut engine, mut state) = operate(board(1, &[3]), destroy);
        until_battle(&mut engine, &mut state);
        state.divisions[0].org = 240;
        let mut ticks = 0;
        while !state.divisions[0].retreating {
            assert_eq!(state.divisions[0].role, Some(Role::Front));
            let before = enemy_strength(&state);
            step(&mut engine, &mut state, &[]);
            assert!(enemy_strength(&state) < before, "destroy={destroy}");
            ticks += 1;
        }
        assert!(ticks >= 4);
        assert_eq!(state.divisions[0].path, [ProvinceId(2)]);
        while state.divisions[0].org < 650 {
            assert!(state.divisions[0].entry.is_none() && state.tick < 200);
            assert!(state.divisions[0].retreating || state.divisions[0].progress == 0);
            step(&mut engine, &mut state, &[]);
        }
        assert_eq!(state.divisions[0].location, ProvinceId(2));
        step(&mut engine, &mut state, &[]);
        assert!(state.divisions[0].progress > 0);
    }
}

/// 작전으로 이긴 지친 사단도 그 칸을 차지한다.
#[test]
fn a_worn_operations_winner_takes_the_province_too() {
    for destroy in [false, true] {
        let (mut engine, mut state) = operate(board(1, &[3]), destroy);
        until_battle(&mut engine, &mut state);
        state.divisions[0].org = 100;
        state.divisions[1].strength = 1;
        step(&mut engine, &mut state, &[]);
        assert_eq!(state.divisions.len(), 1);
        assert_eq!(state.controller(TARGET), Some(side(0)));
    }
}

/// 작전에 나선 사단이 적지 앞에서 조직력이 모자라면, 준비된 다른 사단이 그 공격을 맡는다.
/// 기다리던 사단은 군단장의 문턱까지 쉰다.
#[test]
fn a_fit_division_takes_over_from_one_that_cannot_start() {
    let (mut engine, mut state) = operate(board(2, &[3]), false);
    let walking = |s: &State| [0, 1].map(|i| s.divisions[i].progress > 0);
    assert_eq!(walking(&state), [true, false]);
    // 접경에 막 닿았는데 조직력이 모자란 순간과 같은 상태다.
    state.divisions[0].org = 100;
    state.divisions[0].progress = 0;
    assert!(recovering(&engine, &state)[0]);
    step(&mut engine, &mut state, &[]);
    assert_eq!(walking(&state), [false, true]);
    assert_eq!(state.divisions[0].assignment, Assignment::Hold);
}

/// 같은 적을 계속 치라는 명령은 하던 공격을 끊지 않는다. 야전군의 집결을 군단의 집결로 바꿔도,
/// 공격 중인 사단만 따로 골라 명령해도 같다.
#[test]
fn repeating_an_order_never_interrupts_the_attack() {
    let mut engine = Engine::new(board(1, &[3]));
    let mut state = engine.initial_state(1);
    step(
        &mut engine,
        &mut state,
        &[give(0, Order::CreateField { army: A })],
    );
    let field = state.armies[0].parent.expect("야전군");
    step(&mut engine, &mut state, &[rally(field, TARGET)]);
    until_battle(&mut engine, &mut state);
    state.divisions[0].org = 240;
    for order in [rally(field, TARGET), rally(A, TARGET), direct(0, 1, TARGET)] {
        let before = enemy_strength(&state);
        step(&mut engine, &mut state, &[order]);
        let d = &state.divisions[0];
        assert!(d.org < 240 && d.path.is_empty());
        assert_eq!((d.location, d.role), (TARGET, Some(Role::Front)));
        assert!(enemy_strength(&state) < before);
    }
    // 물러나다가 다시 명령해도 아직 떠나지 않았으니 조직력을 다시 묻지 않는다.
    step(&mut engine, &mut state, &[direct(0, 1, ProvinceId(2))]);
    assert!(state.divisions[0].progress > 0 && state.provinces[3].in_battle);
    let before = enemy_strength(&state);
    step(&mut engine, &mut state, &[direct(0, 1, TARGET)]);
    assert_eq!(state.divisions[0].progress, 0);
    assert!(state.provinces[3].in_battle && enemy_strength(&state) < before);
}

/// 사단, 군단, 야전군의 우클릭으로 `to`에 보낸다.
fn sent(world: &World, org: i32, to: ProvinceId) -> Vec<(Engine, State)> {
    ["division", "corps", "field"]
        .iter()
        .map(|who| {
            let mut engine = Engine::new(world.clone());
            let mut state = engine.initial_state(1);
            let create = give(0, Order::CreateField { army: A });
            step(&mut engine, &mut state, &[create]);
            let field = state.armies[0].parent.expect("야전군");
            state.divisions[0].org = org;
            let order = match *who {
                "division" => direct(0, 1, to),
                "corps" => rally(A, to),
                _ => rally(field, to),
            };
            step(&mut engine, &mut state, &[order]);
            (engine, state)
        })
        .collect()
}

/// 빈 적지 앞에서도 25%까지 기다리고, 그 뒤에 들어가 점령한다.
#[test]
fn empty_enemy_land_also_takes_the_minimum_to_enter() {
    for (mut engine, mut state) in sent(&board(1, &[]), 0, TARGET) {
        for tick in 1..=25 {
            let d = &state.divisions[0];
            assert_eq!((d.org, d.progress), (10 * tick, 0));
            assert_eq!(d.location, ProvinceId(2));
            assert_eq!(state.controller(TARGET), Some(side(1)));
            // 25%가 된 틱에는 기다림이 끝났고, 다음 틱에 걷기 시작한다.
            assert_eq!(recovering(&engine, &state), [tick < 25]);
            step(&mut engine, &mut state, &[]);
        }
        for step_no in 1..10 {
            assert_eq!(state.divisions[0].progress, 4000 * step_no);
            step(&mut engine, &mut state, &[]);
        }
        assert_eq!(state.divisions[0].location, TARGET);
        assert_eq!(state.controller(TARGET), Some(side(0)));
    }
}

/// 아군 땅 안에서는 조직력과 관계없이 움직인다.
#[test]
fn friendly_land_needs_no_organization() {
    let mut world = board(1, &[]);
    world.provinces[0].hub = 0; // 보급이 없어 조직력이 돌아오지 않는다.
    for (mut engine, mut state) in sent(&world, 0, ProvinceId(0)) {
        while state.divisions[0].location != ProvinceId(0) {
            assert!(state.tick < 30 && !recovering(&engine, &state)[0]);
            step(&mut engine, &mut state, &[]);
        }
        assert_eq!(state.divisions[0].org, 0);
    }
}

/// 나선 뒤에는 조직력을 다시 묻지 않는다. 도중에 바닥까지 떨어져도, 빈 적지나 아군 칸이던 다음
/// 칸에 적이 먼저 들어와도 걸음은 이어지고, 닿으면 싸운다.
#[test]
fn a_march_already_begun_goes_on_whatever_happens() {
    // (나선 칸, 적이 들어오는 곳에서 다음 칸이 처음부터 적지인가)
    for (to, taken) in [
        (TARGET, false),
        (TARGET, true),
        (ProvinceId(1), false),
        (ProvinceId(1), true),
    ] {
        let mut engine = Engine::new(board(1, &[4]));
        let mut state = engine.initial_state(1);
        step(&mut engine, &mut state, &[direct(0, 1, to)]);
        if taken {
            // 다른 쪽에서 적이 먼저 들어왔다.
            state.divisions[1].location = to;
            state.provinces[to.index()].controller = Some(side(1));
        }
        for _ in 0..9 {
            state.divisions[0].org = 10;
            assert_eq!(state.divisions[0].location, ProvinceId(2));
            assert!(!recovering(&engine, &state)[0]);
            step(&mut engine, &mut state, &[]);
        }
        assert_eq!(state.divisions[0].location, to);
        // 적이 있으면 싸우고(바닥나 물러난다), 비었으면 그 칸은 아군의 것이다.
        assert_eq!(state.divisions[0].retreating, taken);
        let owner = if taken { 1 } else { 0 };
        assert_eq!(state.controller(to), Some(side(owner)));
    }
}

/// 기다리는 사단도 공격받으면 되받아치고, 바닥나면 후퇴한다.
#[test]
fn a_waiting_division_defends_itself_and_then_retreats() {
    let mut engine = Engine::new(board(1, &[3]));
    let mut state = engine.initial_state(1);
    state.divisions[0].org = 0;
    let orders = [direct(0, 1, TARGET), direct(1, 2, ProvinceId(2))];
    step(&mut engine, &mut state, &orders);
    let before = enemy_strength(&state);
    while !state.provinces[2].in_battle {
        assert!(recovering(&engine, &state)[0] && state.tick < 20);
        step(&mut engine, &mut state, &[]);
    }
    assert_eq!(state.divisions[0].role, Some(Role::Front));
    assert!(enemy_strength(&state) < before);
    while !state.divisions[0].retreating {
        assert!(state.tick < 30);
        step(&mut engine, &mut state, &[]);
    }
    assert_eq!(state.divisions[0].next_province(), Some(ProvinceId(1)));
}
