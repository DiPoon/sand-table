//! 새 공격의 최소 조직력(rules.md §2): 어느 명령이든 25% 미만이면 적 앞에서 기다리고,
//! 25%가 되면 다시 명령하지 않아도 공격한다. 막는 것은 공격의 시작뿐이다.

use sim::testkit::{add_army, add_division, grid, sample_commanders};
use sim::{
    ArmyId, Assignment, Command, CommanderId, DivisionId, Engine, FactionId, Order, ProvinceId,
    Role, State, Task, Wait, World,
};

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
    world.provinces[5].hub = true;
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

#[test]
fn a_direct_order_waits_at_the_enemy_and_attacks_on_its_own_at_the_minimum() {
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
            assert_eq!(d.progress, i64::from(4000 * tick).min(40_000));
            assert_eq!((d.location, d.attack_role), (ProvinceId(2), None));
            assert_eq!(d.path, [TARGET]);
            assert_eq!(state.recovering(), [true, false]);
            assert!(!state.provinces[3].in_battle);
            assert_eq!(enemy_strength(&state), before);
            if tick == 12 {
                state = State::decode(&state.to_bytes()).expect("기다리는 상태의 복원");
                engine = Engine::new(engine.world().clone());
            }
            let orders = if again {
                vec![order.clone()]
            } else {
                Vec::new()
            };
            step(&mut engine, &mut state, &orders);
        }
        assert_eq!(state.divisions[0].attack_role, Some(Role::Front));
        assert_eq!(state.recovering(), [false, false]);
        assert!(state.provinces[3].in_battle && enemy_strength(&state) < before);
    }
}

/// 비율은 그 사단의 최대 조직력에 대한 것이고 병력은 보지 않는다.
#[test]
fn the_minimum_is_a_share_of_the_units_own_organization() {
    for (org, strength, attacks) in [(199, 10_000, false), (200, 1, true)] {
        let mut world = board(1, &[3]);
        world.unit_types[0].max_org = 800;
        let mut engine = Engine::new(world);
        let mut state = engine.initial_state(1);
        state.divisions[0].org = org;
        state.divisions[0].strength = strength;
        step(&mut engine, &mut state, &[direct(0, 1, TARGET)]);
        assert_eq!(
            state.provinces[3].in_battle || state.divisions.len() == 1,
            attacks
        );
        assert_eq!(state.recovering()[0], !attacks);
    }
}

#[test]
fn a_rally_attacks_with_the_fit_and_the_rest_join_one_by_one() {
    for field in [false, true] {
        let mut world = board(3, &[3]);
        world.unit_types[0].attack = 6; // 지켜보는 동안 공격이 끊기지 않게
        let mut engine = Engine::new(world);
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
        state.divisions[2].org = 150;
        step(&mut engine, &mut state, &[rally(army, TARGET)]);
        let mut joined = [0; 3];
        for tick in 1..=11 {
            for (i, at) in joined.iter_mut().enumerate() {
                let d = &state.divisions[i];
                assert_eq!(d.assignment, Assignment::Rally);
                assert_eq!(state.recovering()[i], d.attack_role.is_none());
                if *at == 0 && d.attack_role.is_some() {
                    *at = tick;
                }
            }
            let wait = state.army(army).expect("집결 조직").wait;
            let waits = state.recovering().contains(&true);
            assert_eq!(wait, waits.then_some(Wait::Partial), "tick {tick}");
            step(&mut engine, &mut state, &[]);
        }
        // 200과 150에서 틱마다 10씩 회복해, 250이 된 다음 틱에 저마다 합류한다.
        assert_eq!(joined, [1, 6, 11]);
    }
}

/// 지역 점령과 섬멸에서도 같다. 군단장의 보정으로 출발 문턱이 0이 되어도 25%는 지킨다.
#[test]
fn operations_obey_the_minimum_even_when_the_commander_would_go_earlier() {
    for destroy in [false, true] {
        let mut world = board(1, &[3]);
        world.commanders[0].mode_shift = -1000;
        world.armies[0].commander = CommanderId::new(1);
        let task = if destroy {
            Task::destroy(&world, &world.initial_control, side(0), TARGET).expect("섬멸 대상")
        } else {
            Task::Occupy(vec![TARGET])
        };
        let mut engine = Engine::new(world);
        let mut state = engine.initial_state(1);
        let before = enemy_strength(&state);
        state.divisions[0].org = 100;
        step(
            &mut engine,
            &mut state,
            &[
                give(
                    0,
                    Order::Queue {
                        army: A,
                        order_id: 1,
                        task,
                    },
                ),
                give(0, Order::Start { army: A }),
            ],
        );
        for _ in 0..15 {
            assert_eq!(state.divisions[0].assignment, Assignment::Occupy);
            assert!(state.recovering()[0]);
            assert_eq!(state.armies[0].wait, Some(Wait::Recovering));
            assert_eq!(enemy_strength(&state), before);
            step(&mut engine, &mut state, &[]);
        }
        assert!(enemy_strength(&state) < before);
        assert_eq!(state.armies[0].wait, None);
    }
}

/// 하던 공격은 25% 아래에서도 이어지고, 한 칸을 얻은 뒤 다음 칸의 적은 새 공격이다.
#[test]
fn an_ongoing_attack_continues_but_the_next_province_is_a_new_one() {
    for order in [direct(0, 1, ProvinceId(4)), rally(A, ProvinceId(4))] {
        let mut engine = Engine::new(board(1, &[3, 4]));
        let mut state = engine.initial_state(1);
        step(&mut engine, &mut state, &[order]);
        state.divisions[0].org = 150;
        state.divisions[1].strength = 60;
        while state.divisions.len() == 3 {
            assert!(state.divisions[0].org > 0 && state.tick < 20);
            assert!(state.divisions[0].attack_role.is_some());
            step(&mut engine, &mut state, &[]);
        }
        // 칸을 얻으면 다음 칸의 적은 25%부터 새로 친다.
        let before = enemy_strength(&state);
        while state.divisions[0].location != TARGET {
            step(&mut engine, &mut state, &[]);
        }
        state.divisions[0].org = 230;
        for _ in 0..2 {
            step(&mut engine, &mut state, &[]);
            assert!(state.recovering()[0]);
            assert_eq!(enemy_strength(&state), before);
        }
        step(&mut engine, &mut state, &[]);
        assert!(enemy_strength(&state) < before);
    }
}

/// 접경의 사단들로 목표 칸을 점령하거나 섬멸하는 작전을 실행한다.
fn operate(world: World, destroy: bool) -> (Engine, State) {
    let task = if destroy {
        Task::destroy(&world, &world.initial_control, side(0), TARGET).expect("섬멸 대상")
    } else {
        Task::Occupy(vec![ProvinceId(2), TARGET])
    };
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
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

/// 작전으로 하던 공격도 군단장의 문턱과 25% 아래에서 바닥날 때까지 이어진다.
#[test]
fn an_operations_attack_also_goes_on_until_it_breaks() {
    for destroy in [false, true] {
        let (mut engine, mut state) = operate(board(1, &[3]), destroy);
        state.divisions[0].org = 240;
        let mut ticks = 0;
        while state.divisions[0].org > 0 {
            assert!(state.divisions[0].attack_role.is_some() && state.provinces[3].in_battle);
            let before = enemy_strength(&state);
            step(&mut engine, &mut state, &[]);
            assert!(enemy_strength(&state) < before, "destroy={destroy}");
            ticks += 1;
            if state.divisions[0].path.is_empty() {
                break;
            }
        }
        assert!(ticks >= 4);
        // 끊긴 뒤에는 군단장의 문턱(균형 650)까지 쉰다.
        let before = enemy_strength(&state);
        while state.divisions[0].org < 650 {
            step(&mut engine, &mut state, &[]);
            assert!(enemy_strength(&state) >= before);
        }
        step(&mut engine, &mut state, &[]);
        assert!(state.divisions[0].attack_role.is_some());
    }
}

/// 작전에 나선 사단이 적 앞에서 조직력이 모자라면, 준비된 다른 사단이 그 공격을 맡는다.
/// 기다리던 사단은 군단장의 문턱까지 쉰다.
#[test]
fn a_fit_division_takes_over_from_one_that_cannot_start() {
    let (mut engine, mut state) = operate(board(2, &[3]), false);
    let roles = |s: &State| [0, 1].map(|i| s.divisions[i].attack_role.is_some());
    assert_eq!(roles(&state), [true, false]);
    // 수비가 물러나 전투가 끝난 칸에 다른 적이 들어온 순간과 같은 상태다.
    state.divisions[0].org = 100;
    state.divisions[0].attack_role = None;
    state.divisions[2].defense_role = None;
    state.provinces[3].in_battle = false;
    assert!(state.recovering()[0]);
    step(&mut engine, &mut state, &[]);
    assert_eq!(roles(&state), [false, true]);
    assert_eq!(state.divisions[0].assignment, Assignment::Hold);
}

/// 같은 적을 계속 치라는 명령은 새 공격이 아니다. 야전군의 집결을 군단의 집결로 바꿔도,
/// 군단의 공격 중인 사단만 따로 골라 명령해도 하던 공격을 끊지 않는다.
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
    state.divisions[0].org = 240;
    for order in [rally(field, TARGET), rally(A, TARGET), direct(0, 1, TARGET)] {
        let before = enemy_strength(&state);
        step(&mut engine, &mut state, &[order]);
        assert!(state.divisions[0].org < 240);
        assert_eq!(state.divisions[0].attack_role, Some(Role::Front));
        assert!(enemy_strength(&state) < before);
    }
    // 멈췄다가 다시 명령하면 새 공격이다.
    step(&mut engine, &mut state, &[direct(0, 1, ProvinceId(2))]);
    let before = enemy_strength(&state);
    step(&mut engine, &mut state, &[direct(0, 1, TARGET)]);
    assert!(state.recovering()[0]);
    assert_eq!(enemy_strength(&state), before);
}

/// 25% 미만이어도 아군 땅과 빈 적지로는 움직인다.
#[test]
fn empty_enemy_land_is_still_taken() {
    let mut world = board(1, &[]);
    world.provinces[0].hub = false; // 보급이 없어 조직력이 돌아오지 않는다.
    world.rules.attrition = 0;
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    state.divisions[0].org = 0;
    step(&mut engine, &mut state, &[direct(0, 1, TARGET)]);
    for _ in 0..9 {
        assert!(!state.recovering()[0]);
        step(&mut engine, &mut state, &[]);
    }
    assert_eq!(state.divisions[0].location, TARGET);
    assert_eq!(state.controller(TARGET), Some(side(0)));
}

/// 기다리는 사단도 공격받으면 되받아치고, 바닥나면 후퇴한다.
#[test]
fn a_waiting_division_defends_itself_and_then_retreats() {
    let mut engine = Engine::new(board(1, &[3]));
    let mut state = engine.initial_state(1);
    state.divisions[0].org = 100;
    step(&mut engine, &mut state, &[direct(0, 1, TARGET)]);
    let before = enemy_strength(&state);
    step(&mut engine, &mut state, &[direct(1, 2, ProvinceId(2))]);
    assert!(state.recovering()[0] && state.provinces[2].in_battle);
    assert_eq!(state.divisions[0].defense_role, Some(Role::Front));
    assert!(enemy_strength(&state) < before);
    while !state.divisions[0].retreating {
        assert!(state.tick < 20);
        step(&mut engine, &mut state, &[]);
    }
    assert_eq!(state.divisions[0].next_province(), Some(ProvinceId(1)));
}
