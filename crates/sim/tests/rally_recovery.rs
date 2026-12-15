//! PR #36. 집결 중에 공격이 끊긴 사단은 군단장의 출발 문턱까지 회복한 뒤 다시 나선다.
//! 모든 명령에 공통인 최소 조직력은 attack_start.rs가 본다.
use sim::testkit::{add_army, add_division, grid, sample_commanders};
use sim::{
    ArmyId, Assignment, Command, CommanderId, DivisionId, Engine, FactionId, Order, ProvinceId,
    State, Wait,
};

const GOAL: ProvinceId = ProvinceId(2);

fn our(order: Order) -> Command {
    Command {
        faction: FactionId::from_index(0),
        order,
    }
}

fn step(engine: &mut Engine, state: &mut State, commands: &[Command]) {
    let result = engine.step(state, commands);
    assert!(result.rejections.is_empty(), "{:?}", result.rejections);
    state.check(engine.world()).expect("집결 상태 유효");
}

fn defenders(state: &State) -> i32 {
    state
        .divisions
        .iter()
        .filter(|d| d.faction == FactionId::from_index(1))
        .map(|d| d.strength)
        .sum()
}

#[derive(Debug, Clone, Copy)]
enum Control {
    Corps,
    Field,
    ManualWithField,
}

// 6틱에 보병 1개 사단으로 적 2개 사단을 공격한다. 16틱에 조직력이 바닥나 공격이 끝난다.
fn broken(control: Control, supplied: bool) -> (Engine, State, ArmyId) {
    let mut world = grid(4, 1, 2, 0);
    world.provinces[0].hub = supplied;
    world.commanders = sample_commanders();
    let corps = add_army(&mut world, 0, "A");
    add_division(&mut world, 0, 1, Some(corps));
    add_division(&mut world, 1, 2, None);
    add_division(&mut world, 1, 2, None);
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    step(
        &mut engine,
        &mut state,
        &[our(Order::CreateField { army: corps })],
    );
    let army = match control {
        Control::Corps => corps,
        _ => state.armies[0].parent.expect("야전군 생성"),
    };
    while state.tick < 5 {
        step(&mut engine, &mut state, &[]);
    }
    let mut commands = vec![our(Order::MoveArmy {
        army,
        destination: GOAL,
    })];
    if matches!(control, Control::ManualWithField) {
        commands.push(our(Order::Move {
            division: DivisionId(1),
            destination: GOAL,
        }));
    }
    step(&mut engine, &mut state, &commands);
    while state.tick < 16 {
        assert!(state.provinces[2].in_battle);
        step(&mut engine, &mut state, &[]);
    }
    let d = &state.divisions[0];
    assert!(!state.provinces[2].in_battle && d.path.is_empty());
    assert_eq!(d.org, if supplied { 10 } else { 0 });
    assert_eq!(d.assignment, Assignment::Recovering);
    assert_eq!(d.post, Some(GOAL));
    let owner = state.army(army).expect("집결 지휘 조직");
    assert_eq!(owner.destination, Some(GOAL));
    assert_eq!(owner.wait, Some(Wait::Recovering));
    (engine, state, army)
}

#[test]
fn rally_waits_until_ready_even_after_a_direct_attack_or_snapshot() {
    for control in [Control::Corps, Control::Field, Control::ManualWithField] {
        for supplied in [true, false] {
            let (mut engine, mut state, army) = broken(control, supplied);
            let before = defenders(&state);
            for tick in 17..=80 {
                step(&mut engine, &mut state, &[]);
                // 같은 틱에 공격과 중단이 일어날 수 있으므로 전투 표시와 별도로 실제 피해를 검사한다.
                assert_eq!(
                    defenders(&state),
                    before,
                    "{control:?}, supplied={supplied}, tick={tick}"
                );
                let d = &state.divisions[0];
                assert_eq!(d.org, if supplied { 10 * (tick - 15) } else { 0 });
                assert_eq!(
                    state.army(army).expect("집결 지휘 조직").wait,
                    Some(Wait::Recovering)
                );
                // 적 앞까지 가서 기다린다. 공격하지 않는다는 것이 화면에 나갈 값에도 보인다.
                assert_eq!(d.path, [GOAL]);
                assert_eq!(d.attack_role, None);
                assert!(state.recovering()[0] && !state.provinces[2].in_battle);
                if tick == 30 {
                    let snapshot = State::decode(&state.to_bytes()).expect("회복 중인 상태 복원");
                    assert_eq!(snapshot, state);
                    state = snapshot;
                }
            }
            step(&mut engine, &mut state, &[]);
            assert_eq!(defenders(&state) < before, supplied);
        }
    }
}

#[test]
fn field_checks_both_thresholds_of_the_divisions_own_commander() {
    let (mut engine, mut state, _) = broken(Control::Field, true);
    let before = defenders(&state);
    let bold = Order::SetCommander {
        army: ArmyId(1),
        commander: Some(CommanderId::from_index(0)),
    };
    // 공격적 군단장의 보정을 적용하면 조직력 300, 병력 1,500이 필요하다.
    state.divisions[0].org = 300;
    state.divisions[0].strength = 1499;
    step(&mut engine, &mut state, &[our(bold)]);
    assert_eq!(defenders(&state), before);
    state.divisions[0].org = 299;
    state.divisions[0].strength = 1500;
    step(&mut engine, &mut state, &[]);
    assert_eq!(defenders(&state), before);
    step(&mut engine, &mut state, &[]);
    assert!(defenders(&state) < before);
}

#[test]
fn cancelling_clears_recovery_and_a_new_order_lowers_the_wait_to_the_common_minimum() {
    for control in [Control::Corps, Control::Field, Control::ManualWithField] {
        let (mut engine, mut state, army) = broken(control, true);
        let before = defenders(&state);
        for order in [
            Order::MoveArmy {
                army,
                destination: GOAL,
            },
            Order::Move {
                division: DivisionId(1),
                destination: GOAL,
            },
        ] {
            // 되풀이해 명령해도 최소 조직력(250)이 되기 전에는 적이 피해를 입지 않는다.
            let mut commanded = state.clone();
            while commanded.divisions[0].org < 250 {
                step(&mut engine, &mut commanded, &[our(order.clone())]);
                assert_eq!(defenders(&commanded), before, "{control:?}, {order:?}");
                assert!(commanded.recovering()[0]);
            }
            // 다시 명령하지 않아도 다음 틱에 공격한다.
            step(&mut engine, &mut commanded, &[]);
            assert!(defenders(&commanded) < before);
        }
        step(
            &mut engine,
            &mut state,
            &[our(Order::CancelOrders { army })],
        );
        assert_eq!(state.divisions[0].assignment, Assignment::Idle);
        assert_eq!(state.divisions[0].post, None);
        assert_eq!(state.army(army).expect("집결 지휘 조직").destination, None);
        for _ in 0..75 {
            step(&mut engine, &mut state, &[]);
        }
        assert_eq!(defenders(&state), before);
    }
}

#[test]
fn other_divisions_continue_their_rally_while_one_recovers() {
    let mut world = grid(4, 1, 2, 0);
    let army = add_army(&mut world, 0, "A");
    add_division(&mut world, 0, 1, Some(army));
    add_division(&mut world, 0, 0, Some(army));
    add_division(&mut world, 1, 2, None);
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    step(
        &mut engine,
        &mut state,
        &[our(Order::MoveArmy {
            army,
            destination: GOAL,
        })],
    );
    state.divisions[0].org = 1;
    step(&mut engine, &mut state, &[]);
    for tick in 2..=9 {
        assert_eq!(state.armies[0].wait, Some(Wait::Partial));
        assert_eq!(state.divisions[0].assignment, Assignment::Recovering);
        assert_eq!(state.divisions[1].progress, tick * 4000);
        step(&mut engine, &mut state, &[]);
    }
    assert_eq!(state.divisions[0].attack_role, None);
    assert!(state.divisions[1].attack_role.is_some());
}

fn enemy_move(id: u32, to: u32) -> Command {
    Command {
        faction: FactionId::from_index(1),
        order: Order::Move {
            division: DivisionId(id),
            destination: ProvinceId(to),
        },
    }
}

#[test]
fn an_undefended_route_opens_even_at_zero_supply_and_reissuing_preserves_progress() {
    let (mut engine, mut state, army) = broken(Control::Field, false);
    step(
        &mut engine,
        &mut state,
        &[enemy_move(2, 3), enemy_move(3, 3)],
    );
    // 기다리는 동안에도 진행도가 쌓인다.
    while state.tick < 20 {
        step(&mut engine, &mut state, &[]);
    }
    let progress = state.divisions[0].progress;
    assert_eq!(progress, 4 * 4000);
    assert_eq!(state.divisions[0].org, 0);
    assert_eq!(
        state.army(army).expect("집결 지휘 조직").wait,
        Some(Wait::Recovering)
    );
    let mut reissued = State::decode(&state.to_bytes()).expect("회복 중인 상태 복원");
    step(
        &mut engine,
        &mut reissued,
        &[our(Order::MoveArmy {
            army,
            destination: GOAL,
        })],
    );
    assert_eq!(reissued.divisions[0].progress, progress + 4000);
    assert_eq!(reissued.divisions[0].assignment, Assignment::Rally);

    // 수비가 떠나면 조직력이 0이어도 빈 적지로 들어간다.
    while state.divisions[0].location != GOAL {
        assert!(state.tick < 40);
        assert_eq!(state.divisions[0].org, 0);
        step(&mut engine, &mut state, &[]);
    }
    assert_eq!(state.controller(GOAL), Some(FactionId::from_index(0)));
    assert_eq!(state.divisions[0].assignment, Assignment::Idle);
    assert_eq!(state.divisions[0].post, None);
    assert_eq!(state.army(army).expect("집결 지휘 조직").destination, None);
}

#[test]
fn reaching_empty_ground_does_not_authorize_attacking_the_next_province() {
    let mut world = grid(4, 1, 2, 0);
    // 2번 칸을 잃은 뒤 보급 단절로 인한 손실을 전투 피해로 세지 않는다.
    world.provinces[3].hub = true;
    let army = add_army(&mut world, 0, "A");
    add_division(&mut world, 0, 1, Some(army));
    add_division(&mut world, 1, 2, None);
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    step(
        &mut engine,
        &mut state,
        &[our(Order::MoveArmy {
            army,
            destination: ProvinceId(3),
        })],
    );
    state.divisions[0].org = 1;
    step(&mut engine, &mut state, &[]);
    let before = defenders(&state);
    step(&mut engine, &mut state, &[enemy_move(2, 3)]);
    while state.tick < 25 {
        step(&mut engine, &mut state, &[]);
    }
    let d = &state.divisions[0];
    assert_eq!(d.location, GOAL);
    assert_eq!(d.assignment, Assignment::Recovering);
    assert_eq!(d.path, [ProvinceId(3)]);
    assert!(d.attack_role.is_none() && state.recovering()[0]);
    assert_eq!(state.armies[0].wait, Some(Wait::Recovering));
    assert_eq!(defenders(&state), before);
}

#[test]
fn a_waiting_division_still_defends_and_retreats_when_defeated() {
    let (mut engine, mut state, _) = broken(Control::Corps, true);
    step(&mut engine, &mut state, &[enemy_move(2, 1)]);
    let d = &state.divisions[0];
    assert!(d.retreating);
    assert_eq!(d.next_province(), Some(ProvinceId(0)));
}

/// 반격을 받아 물러나도 군단장의 문턱까지 쉬는 것은 같다. 물러나는 동안 새로 내린 집결은
/// 공통의 최소 조직력으로 낮추고, 취소는 회복 대기를 지운다. 후퇴 자체는 바꾸지 않는다.
#[test]
fn retreating_from_a_counterattack_does_not_skip_the_commanders_threshold() {
    for control in [Control::Corps, Control::Field, Control::ManualWithField] {
        let (mut engine, mut state, army) = broken(control, true);
        step(&mut engine, &mut state, &[enemy_move(2, 1)]);
        assert!(state.divisions[0].retreating);
        assert_eq!(state.divisions[0].assignment, Assignment::Recovering);
        let snapshot = State::decode(&state.to_bytes()).expect("회복할 후퇴 사단의 복원");
        assert_eq!(snapshot, state);
        // 적은 제자리로 돌아가고, 사단은 뒤 칸으로 물러났다가 다시 온다.
        let home = enemy_move(2, 2);
        for (order, minimum) in [
            (None, Some(650)),
            (
                Some(Order::MoveArmy {
                    army,
                    destination: GOAL,
                }),
                Some(250),
            ),
            (Some(Order::CancelOrders { army }), None),
        ] {
            let mut state = state.clone();
            let orders: Vec<_> = order.into_iter().map(our).chain([home.clone()]).collect();
            step(&mut engine, &mut state, &orders);
            assert!(state.divisions[0].retreating);
            let mut started = None;
            while state.tick < 120 && started.is_none() {
                let org = state.divisions[0].org;
                step(&mut engine, &mut state, &[]);
                if state.divisions[0].attack_role.is_some() {
                    started = Some(org);
                }
            }
            assert_eq!(started, minimum, "{control:?}");
        }
    }
}

/// 물러나는 동안 나머지가 모두 도착해 집결이 끝나면 회복 대기도 지운다.
#[test]
fn a_rally_that_ends_during_the_retreat_leaves_nothing_to_wait_for() {
    let mut world = grid(4, 1, 2, 0);
    let army = add_army(&mut world, 0, "A");
    add_division(&mut world, 0, 1, Some(army));
    add_division(&mut world, 0, 1, Some(army));
    add_division(&mut world, 1, 2, None);
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    let orders = [
        our(Order::MoveArmy {
            army,
            destination: ProvinceId(0),
        }),
        our(Order::Move {
            division: DivisionId(1),
            destination: GOAL,
        }),
        enemy_move(3, 1),
    ];
    step(&mut engine, &mut state, &orders);
    state.divisions[0].org = 1;
    while !state.divisions[0].retreating {
        assert!(state.tick < 9);
        step(&mut engine, &mut state, &[]);
    }
    assert_eq!(state.divisions[0].assignment, Assignment::Recovering);
    while state.armies[0].destination.is_some() {
        step(&mut engine, &mut state, &[]);
    }
    let d = &state.divisions[0];
    assert!(d.retreating && !d.path.is_empty());
    assert_eq!((d.assignment, d.post), (Assignment::Idle, None));
}

#[test]
fn failed_manual_attack_only_rejoins_an_active_rally_and_can_return_home() {
    let mut world = grid(4, 1, 2, 0);
    let army = add_army(&mut world, 0, "A");
    add_division(&mut world, 0, 1, Some(army));
    add_division(&mut world, 1, 2, None);
    let mut engine = Engine::new(world);
    let home = ProvinceId(0);
    for rally in [false, true] {
        let mut state = engine.initial_state(1);
        let mut orders = Vec::new();
        if rally {
            orders.push(our(Order::MoveArmy {
                army,
                destination: home,
            }));
        }
        orders.push(our(Order::Move {
            division: DivisionId(1),
            destination: GOAL,
        }));
        step(&mut engine, &mut state, &orders);
        state.divisions[0].org = 1;
        step(&mut engine, &mut state, &[]);
        assert_eq!(state.divisions[0].post, rally.then_some(home));
        for _ in 0..10 {
            step(&mut engine, &mut state, &[]);
        }
        let d = &state.divisions[0];
        assert_eq!(d.location, if rally { home } else { ProvinceId(1) });
        assert_eq!(d.assignment, Assignment::Idle);
        assert_eq!(d.post, None);
        assert_eq!(state.armies[0].destination, None);
    }
}

#[test]
fn a_distant_enemy_recovering_cannot_change_our_army_status() {
    let mut world = grid(6, 2, 2, 0);
    let a = add_army(&mut world, 0, "A");
    let b = add_army(&mut world, 1, "B");
    add_division(&mut world, 0, 2, Some(a));
    add_division(&mut world, 1, 3, None);
    add_division(&mut world, 1, 11, Some(b));
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    step(
        &mut engine,
        &mut state,
        &[
            our(Order::Queue {
                army: a,
                order_id: 1,
                task: sim::Task::Front(GOAL),
            }),
            our(Order::Start { army: a }),
            Command {
                faction: FactionId::from_index(1),
                order: Order::MoveArmy {
                    army: b,
                    destination: ProvinceId(9),
                },
            },
        ],
    );
    state.divisions[0].org = 1;
    state.divisions[2].org = 10;
    let mut recovering = state.clone();
    recovering.divisions[2].assignment = Assignment::Recovering;
    for s in [&mut state, &mut recovering] {
        s.check(engine.world()).unwrap();
        step(&mut engine, s, &[enemy_move(2, 2)]);
        assert!(s.divisions[0].retreating);
    }
    assert_eq!(state.armies[0], recovering.armies[0]);
}
