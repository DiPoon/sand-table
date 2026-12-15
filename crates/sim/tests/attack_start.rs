//! 나아갈 조직력(rules.md §2): 어느 명령이든 조직력이 25% 미만인 사단은 적을 새로 공격하지도
//! 빈 적지에 새로 들어가지도 않고 그 앞에서 기다리며, 25%가 되면 다시 명령하지 않아도 간다.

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
            assert_eq!(d.progress, 0);
            assert_eq!((d.location, d.attack_role), (ProvinceId(2), None));
            assert_eq!(d.path, [TARGET]);
            assert_eq!(state.recovering(engine.world()), [true, false]);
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
        assert_eq!(state.recovering(engine.world()), [false, false]);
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
        assert_eq!(state.recovering(engine.world())[0], !attacks);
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
                assert_eq!(state.recovering(engine.world())[i], d.attack_role.is_none());
                if *at == 0 && d.attack_role.is_some() {
                    *at = tick;
                }
            }
            let wait = state.army(army).expect("집결 조직").wait;
            let waits = state.recovering(engine.world()).contains(&true);
            assert_eq!(wait, waits.then_some(Wait::Partial), "tick {tick}");
            step(&mut engine, &mut state, &[]);
        }
        // 200과 150에서 틱마다 10씩 회복해, 250이 된 다음 틱에 저마다 합류한다.
        assert_eq!(joined, [1, 6, 11]);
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
            assert_eq!(state.divisions[0].progress, 0);
            // 빈 칸 앞에서는 25%가 된 틱에 기다림이 끝난다. 적 앞에서는 싸움에 들어야 끝난다.
            let waits = defended || state.divisions[0].org < 250;
            assert_eq!(state.recovering(engine.world())[0], waits);
            assert_eq!(state.armies[0].wait, waits.then_some(Wait::Recovering));
            assert_eq!(enemy_strength(&state), before);
            step(&mut engine, &mut state, &[]);
        }
        assert_eq!(enemy_strength(&state) < before, defended);
        assert_eq!(state.divisions[0].progress, 4000);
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
            assert!(state.recovering(engine.world())[0]);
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
    assert!(state.recovering(engine.world())[0]);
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
    assert!(state.recovering(engine.world())[0]);
    assert_eq!(enemy_strength(&state), before);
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
            assert_eq!(state.recovering(engine.world()), [tick < 25]);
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
    world.provinces[0].hub = false; // 보급이 없어 조직력이 돌아오지 않는다.
    world.rules.attrition = 0;
    for (mut engine, mut state) in sent(&world, 0, ProvinceId(0)) {
        while state.divisions[0].location != ProvinceId(0) {
            assert!(state.tick < 30 && !state.recovering(engine.world())[0]);
            step(&mut engine, &mut state, &[]);
        }
        assert_eq!(state.divisions[0].org, 0);
    }
}

/// 이긴 사단은 25% 아래여도 방금 비운 칸에는 들어간다. 다음 칸은 비어 있어도 25%가 필요하다.
/// 예비대로 싸운 사단도 같고, 걷는 도중에 저장한 판을 이어도 같다.
#[test]
fn a_winner_enters_the_emptied_province_but_not_the_next() {
    let mut world = board(5, &[3]);
    world.rules.extra_direction_width = 0;
    for (mut engine, mut state) in sent(&world, 1000, ProvinceId(4)) {
        for id in 2..=5 {
            step(&mut engine, &mut state, &[direct(0, id, ProvinceId(4))]);
        }
        let last = &state.divisions[4];
        assert_eq!(last.attack_role, Some(Role::Reserve));
        for d in &mut state.divisions[..5] {
            d.org = 100;
        }
        state.divisions[5].strength = 1;
        step(&mut engine, &mut state, &[]);
        assert_eq!(state.divisions.len(), 5, "적이 소멸했다");
        state = State::decode(&state.to_bytes()).expect("이긴 칸으로 걷는 상태의 복원");
        engine = Engine::new(engine.world().clone());
        while state.divisions.iter().any(|d| d.location != TARGET) {
            assert!(state.tick < 30);
            for d in &mut state.divisions {
                d.org = 100; // 걷는 동안 25%를 넘지 않게
            }
            let held = state.recovering(engine.world());
            for (d, held) in state.divisions.iter().zip(held) {
                assert!(d.location == TARGET || !held, "{d:?}");
            }
            step(&mut engine, &mut state, &[]);
        }
        assert_eq!(state.controller(TARGET), Some(side(0)));
        for _ in 0..5 {
            for d in &mut state.divisions {
                d.org = 100;
            }
            step(&mut engine, &mut state, &[]);
            assert_eq!(state.recovering(engine.world()), [true; 5]);
            assert_eq!(state.controller(ProvinceId(4)), Some(side(1)));
        }
    }
}

/// 접경에 도착한 틱에 바로 시작한 공격도 같다. 몇 틱을 싸우든, 그 틱에 이기든 들어간다.
#[test]
fn a_winner_that_attacked_on_arrival_also_enters() {
    for enemy_org in [1, 100] {
        let mut world = board(1, &[3]);
        world.initial_divisions[0].location = ProvinceId(1);
        for (mut engine, mut state) in sent(&world, 1000, TARGET) {
            while state.divisions[0].progress < 36_000 {
                step(&mut engine, &mut state, &[]);
            }
            state.divisions[0].org = 260;
            state.divisions[1].org = enemy_org;
            while state.divisions[0].location != TARGET {
                step(&mut engine, &mut state, &[]);
                assert!(state.tick < 30 && !state.recovering(engine.world())[0]);
                if state.divisions[0].location == ProvinceId(2) {
                    state.divisions[0].org = state.divisions[0].org.min(200);
                }
            }
            assert_eq!(state.controller(TARGET), Some(side(0)));
        }
    }
}

/// 작전으로 이긴 사단도 방금 비운 대상지에 들어간다.
#[test]
fn an_operations_winner_enters_too() {
    for destroy in [false, true] {
        let (mut engine, mut state) = operate(board(1, &[3]), destroy);
        state.divisions[0].org = 100;
        state.divisions[1].strength = 1;
        step(&mut engine, &mut state, &[]);
        assert_eq!(state.divisions.len(), 1);
        while state.controller(TARGET) != Some(side(0)) {
            assert!(state.tick < 20 && !state.recovering(engine.world())[0]);
            state.divisions[0].org = 100;
            step(&mut engine, &mut state, &[]);
        }
    }
}

/// 아군 칸으로 걷던 진행도로 적지에 들어가지 않는다. 그 칸을 빼앗은 적이 같은 틱의 보급
/// 단계에서 소멸해 전투가 없었어도 같다.
#[test]
fn a_walk_to_friendly_land_does_not_carry_over_when_the_enemy_takes_it() {
    let mut world = board(1, &[3]);
    world.provinces[0].hub = false; // 뒤로 돌아온 적은 보급이 없어 소모된다.
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    let one = ProvinceId(1);
    state.divisions[1].location = ProvinceId(0);
    state.provinces[0].controller = Some(side(1));
    state.divisions[0].org = 10;
    let orders = [direct(0, 1, one), direct(1, 2, one)];
    step(&mut engine, &mut state, &orders);
    assert!(state.divisions[0].progress > 0);
    state.divisions[0].org = 10;
    state.divisions[1].progress = 36_000;
    state.divisions[1].strength = 1;
    step(&mut engine, &mut state, &[]);
    assert_eq!(state.divisions.len(), 1);
    assert_eq!(state.controller(one), Some(side(1)));
    assert!(state.recovering(engine.world())[0]);
    assert_eq!(state.divisions[0].progress, 0);
}

/// 이긴 칸으로 걷는 사이에 다른 적이 들어오면 새 공격이다. 그 적이 싸우지 않고 떠나도
/// 예외가 되살아나지 않는다.
#[test]
fn another_enemy_ends_the_winners_exception() {
    let mut world = board(1, &[3, 4]);
    let mut fast = world.unit_types[0].clone();
    fast.speed = 40;
    world.unit_types.push(fast);
    world.initial_divisions[2].unit_type = sim::UnitTypeId(1);
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    step(&mut engine, &mut state, &[direct(0, 1, TARGET)]);
    state.divisions[0].org = 100;
    state.divisions[1].strength = 1;
    step(&mut engine, &mut state, &[]);
    assert_eq!(state.divisions.len(), 2);
    assert!(state.divisions[0].progress > 0 && !state.recovering(engine.world())[0]);
    step(&mut engine, &mut state, &[direct(1, 3, TARGET)]);
    assert_eq!(state.divisions[1].location, TARGET);
    assert!(state.recovering(engine.world())[0] && !state.provinces[3].in_battle);
    step(&mut engine, &mut state, &[direct(1, 3, ProvinceId(4))]);
    assert_eq!(state.divisions[1].location, ProvinceId(4));
    for _ in 0..5 {
        assert!(state.recovering(engine.world())[0]);
        assert_eq!(state.divisions[0].progress, 0);
        step(&mut engine, &mut state, &[]);
    }
}

/// 25% 이상일 때 나선 걸음은 도중에 조직력이 떨어져도 이어진다.
#[test]
fn a_march_already_begun_goes_on_below_the_minimum() {
    let mut engine = Engine::new(board(1, &[]));
    let mut state = engine.initial_state(1);
    step(&mut engine, &mut state, &[direct(0, 1, TARGET)]);
    for _ in 0..9 {
        state.divisions[0].org = 0;
        assert!(!state.recovering(engine.world())[0]);
        step(&mut engine, &mut state, &[]);
    }
    assert_eq!(state.divisions[0].location, TARGET);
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
    assert!(state.recovering(engine.world())[0] && state.provinces[2].in_battle);
    assert_eq!(state.divisions[0].defense_role, Some(Role::Front));
    assert!(enemy_strength(&state) < before);
    while !state.divisions[0].retreating {
        assert!(state.tick < 20);
        step(&mut engine, &mut state, &[]);
    }
    assert_eq!(state.divisions[0].next_province(), Some(ProvinceId(1)));
}
