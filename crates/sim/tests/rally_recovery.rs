//! PR #36. 집결 중에 공격이 끊긴 사단은 군단장의 출발 문턱까지 회복한 뒤 다시 나선다.
//! 모든 명령에 공통인 최소 조직력은 attack_start.rs가 본다.
use sim::testkit::{add_army, add_division, grid, sample_commanders};
use sim::{
    ArmyId, Assignment, Command, CommanderId, DivisionId, Engine, FactionId, Halt, Order,
    ProvinceId, State, Wait,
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

/// 사단 1이 적지 앞에서 조직력이 차기를 기다리는가.
fn recovering(engine: &Engine, state: &State) -> bool {
    state.halts(engine.world())[0] == Some(Halt::Organization)
}

#[derive(Debug, Clone, Copy)]
enum Control {
    Corps,
    Field,
    ManualWithField,
}

/// 보병 하나로 적 둘을 치다가 조직력이 바닥나, 떠나온 칸(1)으로 물러나 막 닿은 판.
fn broken(control: Control, supplied: bool) -> (Engine, State, ArmyId) {
    let (mut engine, mut state, army) = breaking(control, supplied);
    while state.divisions[0].retreating {
        let d = &state.divisions[0];
        assert_eq!((d.assignment, d.post), (Assignment::Recovering, Some(GOAL)));
        step(&mut engine, &mut state, &[]);
    }
    let d = &state.divisions[0];
    assert_eq!(d.location, ProvinceId(1));
    assert_eq!(d.org, if supplied { 10 } else { 0 });
    assert_eq!((d.assignment, d.post), (Assignment::Recovering, Some(GOAL)));
    (engine, state, army)
}

/// 위와 같되, 조직력이 막 바닥난 틱에 멈춘다. 사단은 아직 적 칸에 있다.
fn breaking(control: Control, supplied: bool) -> (Engine, State, ArmyId) {
    let mut world = grid(4, 1, 2, 0);
    world.provinces[0].hub = u8::from(supplied);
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
    while !state.divisions[0].retreating {
        assert!(state.tick < 40);
        step(&mut engine, &mut state, &[]);
    }
    let d = &state.divisions[0];
    assert_eq!((d.location, d.org), (GOAL, 0));
    assert_eq!(d.path, [ProvinceId(1)]);
    let owner = state.army(army).expect("집결 지휘 조직");
    assert_eq!(owner.destination, Some(GOAL));
    (engine, state, army)
}

#[test]
fn rally_waits_until_ready_even_after_a_direct_attack_or_snapshot() {
    for control in [Control::Corps, Control::Field, Control::ManualWithField] {
        for supplied in [true, false] {
            let (mut engine, mut state, army) = broken(control, supplied);
            let before = defenders(&state);
            // 조직력 10에서 시작해 틱마다 10씩, 군단장의 문턱(650)까지.
            for tick in 2..=65 {
                step(&mut engine, &mut state, &[]);
                assert_eq!(
                    defenders(&state),
                    before,
                    "{control:?}, supplied={supplied}, tick={tick}"
                );
                let d = &state.divisions[0];
                assert_eq!(d.org, if supplied { 10 * tick } else { 0 });
                assert_eq!(
                    state.army(army).expect("집결 지휘 조직").wait,
                    Some(Wait::Recovering)
                );
                // 나서지 않는다는 것이 화면에 나갈 값에도 보인다.
                assert_eq!((d.progress, d.role), (0, None));
                assert_eq!(d.path, [GOAL]);
                assert!(recovering(&engine, &state));
                if tick == 30 {
                    let snapshot = State::decode(&state.to_bytes()).expect("회복 중인 상태 복원");
                    assert_eq!(snapshot, state);
                    state = snapshot;
                }
            }
            step(&mut engine, &mut state, &[]);
            assert_eq!(state.divisions[0].progress > 0, supplied);
        }
    }
}

#[test]
fn field_checks_both_thresholds_of_the_divisions_own_commander() {
    let (mut engine, mut state, _) = broken(Control::Field, true);
    let bold = Order::SetCommander {
        army: ArmyId(1),
        commander: Some(CommanderId::from_index(0)),
    };
    // 공격적 군단장의 보정을 적용하면 조직력 300, 병력 1,500이 필요하다.
    state.divisions[0].org = 300;
    state.divisions[0].strength = 1499;
    step(&mut engine, &mut state, &[our(bold)]);
    assert_eq!(state.divisions[0].progress, 0);
    state.divisions[0].org = 299;
    state.divisions[0].strength = 1500;
    step(&mut engine, &mut state, &[]);
    assert_eq!(state.divisions[0].progress, 0);
    step(&mut engine, &mut state, &[]);
    assert!(state.divisions[0].progress > 0);
}

#[test]
fn cancelling_clears_recovery_and_a_new_order_lowers_the_wait_to_the_common_minimum() {
    for control in [Control::Corps, Control::Field, Control::ManualWithField] {
        let (mut engine, mut state, army) = broken(control, true);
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
            // 되풀이해 명령해도 최소 조직력(250)이 되기 전에는 나서지 않는다.
            let mut commanded = state.clone();
            while commanded.divisions[0].org < 250 {
                assert_eq!(commanded.divisions[0].progress, 0, "{control:?}, {order:?}");
                step(&mut engine, &mut commanded, &[our(order.clone())]);
            }
            // 다시 명령하지 않아도 다음 틱에 나선다.
            step(&mut engine, &mut commanded, &[]);
            assert!(commanded.divisions[0].progress > 0);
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
        assert_eq!(state.divisions[0].location, ProvinceId(1));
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
    // 앞선 사단은 10틱에 닿아 싸우다 끊기고, 뒤의 사단은 20틱에 닿는다.
    while state.tick < 12 {
        step(&mut engine, &mut state, &[]);
    }
    state.divisions[0].org = 1;
    for tick in 13..=19 {
        step(&mut engine, &mut state, &[]);
        assert!(state.divisions[0].retreating);
        assert_eq!(state.divisions[0].assignment, Assignment::Recovering);
        assert_eq!(state.divisions[1].progress, (tick - 10) * 4000);
    }
    while state.tick < 24 {
        step(&mut engine, &mut state, &[]);
    }
    assert_eq!(state.armies[0].wait, Some(Wait::Partial));
    assert!(recovering(&engine, &state));
    assert_eq!(state.divisions[1].location, GOAL);
    assert!(state.divisions[1].role.is_some());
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
fn an_undefended_route_opens_at_the_same_threshold() {
    // 수비가 떠나 빈 적지가 되어도 공격이 끊긴 사단은 군단장의 문턱(650)까지 쉰다. 다시
    // 명령하면 공통의 최소 조직력(250)부터 들어간다.
    for (again, minimum) in [(false, 650), (true, 250)] {
        let (mut engine, mut state, army) = broken(Control::Field, true);
        let mut orders = vec![enemy_move(2, 3), enemy_move(3, 3)];
        // 물러난 칸에서 쉬는 사이에 수비가 떠난다.
        if again {
            orders.push(our(Order::MoveArmy {
                army,
                destination: GOAL,
            }));
        }
        step(&mut engine, &mut state, &orders);
        while state.divisions[0].progress == 0 {
            assert!(state.divisions[0].org <= minimum && state.divisions[0].path == [GOAL]);
            step(&mut engine, &mut state, &[]);
        }
        assert_eq!(state.divisions[0].org, minimum + 10);
        while state.divisions[0].location != GOAL {
            step(&mut engine, &mut state, &[]);
        }
        assert_eq!(state.controller(GOAL), Some(FactionId::from_index(0)));
        assert_eq!(state.divisions[0].assignment, Assignment::Idle);
        assert_eq!(state.divisions[0].post, None);
        assert_eq!(state.army(army).expect("집결 지휘 조직").destination, None);
    }
}

#[test]
fn without_supply_the_wait_before_empty_land_never_ends() {
    let (mut engine, mut state, army) = broken(Control::Field, false);
    let leave = [enemy_move(2, 3), enemy_move(3, 3)];
    step(&mut engine, &mut state, &leave);
    while state.tick < 80 {
        step(&mut engine, &mut state, &[]);
        assert!(recovering(&engine, &state));
        let owner = state.army(army).expect("집결 지휘 조직");
        assert_eq!(owner.wait, Some(Wait::Recovering));
    }
    assert_eq!(state.controller(GOAL), Some(FactionId::from_index(1)));
}

/// 반격을 받아 물러나도 군단장의 문턱까지 쉬는 것은 같다. 물러나는 동안 새로 내린 집결은
/// 공통의 최소 조직력으로 낮추고, 취소는 회복 대기를 지운다. 후퇴 자체는 바꾸지 않는다.
#[test]
fn a_counterattack_does_not_skip_the_commanders_threshold() {
    for control in [Control::Corps, Control::Field, Control::ManualWithField] {
        let (mut engine, mut state, army) = broken(control, true);
        step(&mut engine, &mut state, &[enemy_move(2, 1)]);
        while !state.divisions[0].retreating {
            assert!(state.tick < 80);
            step(&mut engine, &mut state, &[]);
        }
        assert_eq!(state.divisions[0].path, [ProvinceId(0)]);
        assert_eq!(state.divisions[0].assignment, Assignment::Recovering);
        let snapshot = State::decode(&state.to_bytes()).expect("회복할 후퇴 사단의 복원");
        assert_eq!(snapshot, state);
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
            let orders: Vec<_> = order.into_iter().map(our).collect();
            step(&mut engine, &mut state, &orders);
            assert!(state.divisions[0].retreating);
            let mut started = None;
            while state.tick < 160 && started.is_none() {
                let org = state.divisions[0].org;
                step(&mut engine, &mut state, &[]);
                // 빼앗긴 앞 칸(1)으로 다시 나선 틱.
                let d = &state.divisions[0];
                if !d.retreating && d.progress > 0 {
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
    ];
    // 집결하는 사단이 걷는 동안 따로 공격한 사단이 끊긴다.
    step(&mut engine, &mut state, &orders);
    let d = &mut state.divisions[0];
    (d.location, d.org, d.progress) = (GOAL, 1, 0);
    d.path.clear();
    d.entry = Some(sim::Entry {
        from: ProvinceId(1),
        tick: 1,
    });
    step(&mut engine, &mut state, &[]);
    assert!(state.divisions[0].retreating);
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
        while state.divisions[0].entry.is_none() {
            step(&mut engine, &mut state, &[]);
        }
        state.divisions[0].org = 1;
        step(&mut engine, &mut state, &[]);
        assert!(state.divisions[0].retreating);
        assert_eq!(state.divisions[0].post, rally.then_some(home));
        for _ in 0..20 {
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
        // 적이 막 들어온 순간과 같은 상태다.
        s.divisions[1].location = ProvinceId(2);
        s.divisions[1].entry = Some(sim::Entry {
            from: ProvinceId(3),
            tick: s.tick,
        });
        step(&mut engine, s, &[]);
        assert!(s.divisions[0].retreating);
    }
    assert_eq!(state.armies[0], recovering.armies[0]);
}
