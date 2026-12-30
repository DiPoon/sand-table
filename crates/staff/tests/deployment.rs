//! 실제 틱을 진행하며 야전군의 분담, 직접 명령 우선권과 임무별 사단 배치를 확인한다.

mod common;

use common::table::{Command, Engine, State};
use sim::testkit::{add_army, add_division, edge, flood, grid};
use sim::{ArmyId, DivisionId, FactionId, ProvinceId, Stance, World};
use staff::{Assignment, Mission, Order, Task, Wait};

const A: ArmyId = ArmyId(1);
const B: ArmyId = ArmyId(2);
const FIELD: ArmyId = ArmyId(21);

fn p(id: u32) -> ProvinceId {
    ProvinceId(id)
}

fn ours() -> FactionId {
    FactionId::from_index(0)
}

fn board(width: usize, height: usize, a: &[usize], b: &[usize]) -> World {
    let mut world = grid(width, height, 2, 0);
    // 적은 사단이 없어도 남은 시설로 버틴다(rules.md §10).
    world.provinces[width * height - 1].factory = 1;
    for (name, positions) in [("A", a), ("B", b)] {
        let id = add_army(&mut world, 0, name);
        for &position in positions {
            add_division(&mut world, 0, position, Some(id));
        }
    }
    world
}

fn step(engine: &mut Engine, state: &mut State, orders: &[Order]) {
    let commands: Vec<_> = orders
        .iter()
        .cloned()
        .map(|order| Command {
            faction: ours(),
            order,
        })
        .collect();
    let result = engine.step(state, &commands);
    assert_eq!(result.rejections, [], "tick {}", state.tick);
    state
        .check(engine.world())
        .expect("배치 뒤에도 유효한 상태");
}

fn run(engine: &mut Engine, state: &mut State, ticks: usize) {
    for _ in 0..ticks {
        step(engine, state, &[]);
    }
}

fn field() -> [Order; 2] {
    [
        Order::CreateField { army: A },
        Order::AttachCorps {
            army: B,
            field: Some(FIELD),
        },
    ]
}

fn deploy(world: World, task: Task) -> (Engine, State) {
    launch(Engine::new(world), task)
}

fn launch(mut engine: Engine, task: Task) -> (Engine, State) {
    let mut state = engine.initial_state(53);
    let mut orders = field().to_vec();
    orders.extend([
        Order::Queue {
            order_id: 1,
            army: FIELD,
            task,
        },
        Order::Start { army: FIELD },
    ]);
    step(&mut engine, &mut state, &orders);
    (engine, state)
}

#[test]
fn field_front_keeps_pins_while_independent_corps_are_unavailable() {
    let world = board(6, 4, &[0], &[18]);
    let (mut engine, mut state) = deploy(world, Task::Front(p(2)));
    assert_eq!(
        state.armies[20].sectors,
        [(p(2), A), (p(8), A), (p(14), B), (p(20), B)]
    );
    let pin = Order::AssignSector {
        army: FIELD,
        province: p(8),
        corps: Some(B),
    };
    step(&mut engine, &mut state, &[pin]);
    let adjusted = [(p(2), A), (p(8), B), (p(14), B), (p(20), B)];
    assert_eq!(state.armies[20].sectors, adjusted);
    assert_eq!(state.divisions[0].post, Some(p(2)));

    // 독립 명령을 내린 시점부터 실행 전과 중지 중에도 이 군단은 상위에서 쓸 수 없다.
    for order in [
        Order::Queue {
            order_id: 1,
            army: B,
            task: Task::Occupy(vec![p(18)]),
        },
        Order::Stop { army: B },
    ] {
        step(&mut engine, &mut state, &[order]);
        assert_eq!(state.divisions[1].assignment, Assignment::Idle);
        assert_eq!(state.armies[20].pins, [(p(8), B)]);
        assert_eq!(
            state.armies[20].sectors,
            [(p(2), A), (p(8), A), (p(14), A), (p(20), A)]
        );
    }
    step(&mut engine, &mut state, &[Order::Cancel { army: B }]);
    assert_eq!(state.armies[20].sectors, adjusted);
    assert_eq!(state.divisions[1].assignment, Assignment::Hold);
    assert_eq!(state.divisions[1].army, Some(B));
    assert!(state.armies[1].queue.is_empty());
}

#[test]
fn a_manual_division_and_its_corps_return_after_arrival() {
    let world = board(6, 4, &[0], &[18]);
    let (mut engine, mut state) = deploy(world, Task::Front(p(2)));
    let initial = state.armies[20].sectors.clone();
    step(
        &mut engine,
        &mut state,
        &[Order::Move {
            division: DivisionId(1),
            destination: p(6),
        }],
    );
    assert_eq!(state.divisions[0].assignment, Assignment::Manual);
    assert!(state.armies[20].sectors.iter().all(|&(_, id)| id == B));
    run(&mut engine, &mut state, 10);
    assert_eq!(state.divisions[0].assignment, Assignment::Hold);
    assert_eq!(state.armies[20].sectors, initial);
}

#[test]
fn a_field_waits_without_stealing_paused_or_unstarted_corps() {
    let world = board(6, 2, &[0], &[6]);
    let (mut engine, mut state) = deploy(world, Task::Front(p(2)));
    step(
        &mut engine,
        &mut state,
        &[
            Order::Queue {
                order_id: 1,
                army: A,
                task: Task::Occupy(vec![p(2)]),
            },
            Order::Stop { army: A },
            Order::Queue {
                order_id: 1,
                army: B,
                task: Task::Occupy(vec![p(8)]),
            },
        ],
    );
    assert_eq!(state.armies[0].wait, Some(Wait::Paused));
    assert_eq!(state.armies[1].wait, Some(Wait::Start));
    assert_eq!(state.armies[20].wait, Some(Wait::NoDivisions));
    assert!(state.armies[20].sectors.is_empty());
    assert!(state.divisions.iter().all(|d| d.path.is_empty()));
    step(&mut engine, &mut state, &[Order::Cancel { army: A }]);
    assert_eq!(state.armies[20].wait, None);
    assert_eq!(state.armies[20].sectors, [(p(2), A), (p(8), A)]);
}

/// 위의 세 줄은 적, 다음 세 줄은 우리 땅, 맨 아랫줄은 적의 땅(8)에도 닿는 바다인 세계. 국경은 가로 한 줄이고, 대각선으로도 이웃이라 파고든 칸이 그 줄에 이어진다. 군단 셋이 셋씩 있고, 국경의
/// 왼쪽부터 A, B, C의 자리 가까이에 선다. 10번 사단은 군단에 들지 않는다.
fn wide_border() -> World {
    let (width, height) = (9, 7);
    let mut world = grid(width, height, 2, 0);
    for y in 0..height {
        for x in 0..width {
            let at = y * width + x;
            world.initial_control[at] = Some(FactionId::from_index(usize::from(y < 3)));
            for dx in [width - 1, width + 1] {
                let side = if dx < width { x > 0 } else { x + 1 < width };
                if side && y + 1 < height {
                    world.provinces[at].edges.push(edge(at + dx));
                    world.provinces[at + dx].edges.push(edge(at));
                }
            }
        }
    }
    for at in 6 * width..height * width {
        let mut near = vec![at - width];
        near.extend((at + 1 < height * width).then_some(at + 1));
        flood(&mut world, at, &near);
    }
    flood(&mut world, 62, &[8]);
    for province in &mut world.provinces {
        province.edges.sort_by_key(|e| e.to);
        province.hub = 0;
        province.factory = 0;
    }
    world.provinces[0].factory = 1;
    for (corps, name) in ["A", "B", "C"].into_iter().enumerate() {
        let id = add_army(&mut world, 0, name);
        for x in 0..3 {
            add_division(&mut world, 0, 4 * width + corps * 3 + x, Some(id));
        }
    }
    add_division(&mut world, 0, 4 * width + 4, None);
    world
}

/// 국경의 줄(27~35)을 왼쪽부터 맡은 군단들.
fn border(state: &State) -> Vec<ArmyId> {
    let sectors = state.armies[21].sectors.iter();
    let row = sectors.filter(|s| (27..36).contains(&s.0.0));
    row.map(|s| s.1).collect() // 구간은 칸의 번호 순이다
}

/// 군단이 셋이라 야전군의 번호가 하나 밀린다.
const WIDE: ArmyId = ArmyId(22);

/// `world`에서 군단 셋을 야전군으로 묶어 전선을 맡기고, 저마다 국경의 제자리에 설 때까지 기다린다.
fn hold(world: World, front: ProvinceId) -> (Engine, State) {
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(53);
    let mut orders = vec![Order::CreateField { army: A }];
    orders.extend([B, ArmyId(3)].map(|army| Order::AttachCorps {
        army,
        field: Some(WIDE),
    }));
    orders.push(Order::Queue {
        order_id: 1,
        army: WIDE,
        task: Task::Front(front),
    });
    orders.push(Order::Start { army: WIDE });
    step(&mut engine, &mut state, &orders);
    run(&mut engine, &mut state, 40);
    (engine, state)
}

/// 군단에 들지 않은 사단이 두 칸 파고들어 `to`까지 간다.
fn wedge(to: ProvinceId) -> Order {
    Order::Move {
        division: DivisionId(10),
        destination: to,
    }
}

/// 전선이 해안도 맡았는가. 그러면 구간을 다른 데서 나눈다(`Deployment::deal`).
fn guards_a_coast(state: &State) -> bool {
    let mission = state.armies[21].queue.first();
    matches!(mission, Some(Mission::Front { coast, .. }) if !coast.is_empty())
}

/// 전선을 파고들어 번호가 더 작은 끝 칸이 생겨도, 군단들은 맡던 차례대로 선다(이슈 #77). 줄을 그 끝에서부터 세우면 왼쪽을 맡던 A가
/// 가운데로 가며 사단들이 엇갈려 걷는다.
#[test]
fn a_wedge_does_not_shuffle_the_corps() {
    // 적의 땅을 누른 전선은 국경만, 아군 땅을 누른 전선은 해안도 지킨다. 쐐기의 자리는 저마다 기본 줄이 차례를 뒤집는 곳이다.
    for (front, to, coastal) in [(p(4), p(13), false), (p(40), p(15), true)] {
        let (mut engine, mut state) = hold(wide_border(), front);
        assert_eq!(guards_a_coast(&state), coastal, "{front:?}");
        let posts = |state: &State| -> Vec<_> {
            state.divisions[..9]
                .iter()
                .map(|d| d.post.expect("자리"))
                .collect()
        };
        let held = posts(&state);

        step(&mut engine, &mut state, &[wedge(to)]);
        for _ in 0..80 {
            step(&mut engine, &mut state, &[]);
            let now = border(&state);
            assert!(now.is_sorted(), "{front:?}, tick {}: {now:?}", state.tick);
            for (old, new) in held.iter().zip(posts(&state)) {
                let moved = (old.0 % 9).abs_diff(new.0 % 9);
                assert!(
                    moved <= 3,
                    "{front:?}, tick {}: {old:?} {new:?}",
                    state.tick
                );
            }
        }
        assert_eq!(state.controller(to), Some(ours()), "쐐기가 닿았다");
    }
}

/// 적의 배가 앞바다에 와 있는 동안 파고들어도 그렇다. 이때는 구간을 또 다른 데서 정한다. 배에 불려 가 사단이 없는 칸도 맡던 군단의
/// 구간으로 남고, 배가 떠난 뒤에도 차례가 이어진다.
#[test]
fn a_wedge_under_alarm_does_not_shuffle_the_corps() {
    let mut world = wide_border();
    add_division(&mut world, 1, 0, None);
    let (mut engine, mut state) = hold(world, p(40));
    assert!(guards_a_coast(&state));
    // 왼쪽 끝의 앞바다다. A의 사단들이 그 해안(45)으로 불려 간다.
    state.divisions[10].location = p(54);
    step(&mut engine, &mut state, &[wedge(p(15))]);
    for _ in 0..80 {
        step(&mut engine, &mut state, &[]);
        let now = border(&state);
        assert!(now.is_sorted(), "tick {}: {now:?}", state.tick);
    }
    assert_eq!(state.controller(p(15)), Some(ours()), "쐐기가 닿았다");
    let called = state.divisions[..9].iter().filter(|d| d.location == p(45));
    assert_eq!(called.count(), 2);

    state.divisions[10].location = p(0);
    for _ in 0..40 {
        step(&mut engine, &mut state, &[]);
        let now = border(&state);
        assert!(now.is_sorted(), "tick {}: {now:?}", state.tick);
    }
}

/// 손으로 맡긴 칸은 차례를 견줄 때 세지 않는다. 양 끝을 서로 바꿔 맡겨도 나머지 칸은 맡던 군단의 것이다: 세면 줄이 통째로 뒤집힌다.
#[test]
fn pinned_provinces_do_not_turn_the_line_around() {
    const C: ArmyId = ArmyId(3);
    let (mut engine, mut state) = hold(wide_border(), p(4));
    let pins = [(27, C), (28, C), (34, A), (35, A)].map(|(at, corps)| Order::AssignSector {
        army: WIDE,
        province: p(at),
        corps: Some(corps),
    });
    step(&mut engine, &mut state, &pins);
    step(&mut engine, &mut state, &[wedge(p(13))]);
    for _ in 0..80 {
        step(&mut engine, &mut state, &[]);
        let now = border(&state);
        assert_eq!((now[2], now[6]), (A, C), "tick {}: {now:?}", state.tick);
    }
    assert_eq!(state.controller(p(13)), Some(ours()), "쐐기가 닿았다");
}

#[test]
fn field_occupation_splits_territory_and_guards_the_new_border() {
    let world = board(6, 2, &[2, 0], &[8, 6]);
    let targets = vec![p(2), p(3), p(8), p(9)];
    let (mut engine, mut state) = deploy(world, Task::Occupy(targets.clone()));
    assert_eq!(
        state.armies[20].sectors,
        [(p(2), A), (p(3), A), (p(8), B), (p(9), B)]
    );
    for (i, division) in state.divisions.iter().enumerate() {
        let expected = if i % 2 == 0 {
            Assignment::Occupy
        } else {
            Assignment::Hold
        };
        assert_eq!(division.assignment, expected);
        assert!(state.armies[20].sectors.contains(&(
            division.post.expect("배치된 자리"),
            division.army.expect("소속 군단")
        )));
    }
    run(&mut engine, &mut state, 40);
    assert_eq!(state.armies[20].queue, [Mission::Occupy(targets)]);
    assert_ne!(state.controller(p(4)), Some(ours()));
    assert_ne!(state.controller(p(10)), Some(ours()));
    for division in &state.divisions {
        assert_eq!(division.assignment, Assignment::Hold);
        assert_eq!(
            division.location,
            if division.army == Some(A) { p(3) } else { p(9) }
        );
    }
}

#[test]
fn separated_corps_take_the_sectors_they_can_reach() {
    let mut world = board(8, 1, &[6], &[1]);
    world.initial_control[6..].fill(Some(ours()));
    let (_, state) = deploy(world, Task::Occupy(vec![p(1), p(6)]));
    assert_eq!(state.armies[20].sectors, [(p(1), B), (p(6), A)]);
    assert!(state.divisions.iter().all(|d| d.post == Some(d.location)));
}

#[test]
fn an_isolated_ready_division_cannot_claim_another_corps_attack() {
    // 5는 목표 밖의 적지다. 6에 있는 A의 온전한 사단은 4에 갈 수 없다.
    let mut world = board(8, 1, &[3, 6], &[3]);
    world.initial_control[6..].fill(Some(ours()));
    world.provinces[5].factory = 1;
    world.provinces[6].hub = 1;
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    state.divisions[0].strength = 1500;
    let mut orders = field().to_vec();
    orders.extend([
        Order::Queue {
            order_id: 1,
            army: FIELD,
            task: Task::Occupy(vec![p(4), p(7)]),
        },
        Order::Start { army: FIELD },
    ]);
    step(&mut engine, &mut state, &orders);
    assert_eq!(state.armies[20].sectors, [(p(4), B), (p(7), A)]);
    assert_eq!(state.divisions[2].post, Some(p(4)));
    run(&mut engine, &mut state, 119);
    assert_eq!(state.controller(p(4)), Some(ours()));
    assert_ne!(state.controller(p(5)), Some(ours()));
    assert_eq!(state.armies[20].wait, None);
}

#[test]
fn a_depleted_attacker_can_continue_only_its_original_attack() {
    let world = board(8, 2, &[3, 3], &[3]);
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    state.divisions[1].strength = 1500;
    step(
        &mut engine,
        &mut state,
        &[
            Order::CreateField { army: A },
            Order::Queue {
                order_id: 1,
                army: FIELD,
                task: Task::Occupy(vec![p(4)]),
            },
            Order::Start { army: FIELD },
        ],
    );
    assert_eq!(state.divisions[0].post, Some(p(4)));
    let progress = state.divisions[0].progress;
    state.divisions[0].strength = 1500;
    step(
        &mut engine,
        &mut state,
        &[
            Order::AttachCorps {
                army: B,
                field: Some(FIELD),
            },
            Order::Replace {
                army: FIELD,
                order_id: 1,
                task: Task::Occupy(vec![p(4), p(12), p(13)]),
            },
        ],
    );
    assert_eq!(state.divisions[0].post, Some(p(4)));
    assert_eq!(state.divisions[0].progress, 2 * progress);
    assert_eq!(state.divisions[2].post, Some(p(12)));
    assert_eq!(
        state.armies[20].sectors,
        [(p(4), A), (p(12), B), (p(13), B)]
    );
}

#[test]
fn disconnected_objectives_resume_only_after_another_force_opens_the_path() {
    let mut world = board(8, 1, &[3], &[]);
    world.unit_types[0].speed = 40;
    add_division(&mut world, 0, 3, None);
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    step(
        &mut engine,
        &mut state,
        &[
            Order::Queue {
                order_id: 1,
                army: A,
                task: Task::Occupy(vec![p(4), p(6)]),
            },
            Order::Start { army: A },
        ],
    );
    run(&mut engine, &mut state, 3);
    assert_eq!(state.armies[0].wait, Some(Wait::Partial));
    assert_eq!(state.controller(p(4)), Some(ours()));
    assert_ne!(state.controller(p(5)), Some(ours()));
    assert_ne!(state.controller(p(6)), Some(ours()));
    assert_eq!(state.divisions[0].assignment, Assignment::Hold);

    step(
        &mut engine,
        &mut state,
        &[Order::Move {
            division: DivisionId(2),
            destination: p(5),
        }],
    );
    run(&mut engine, &mut state, 5);
    assert_eq!(state.controller(p(6)), Some(ours()));
    assert_ne!(state.controller(p(7)), Some(ours()));
    assert_eq!(state.armies[0].wait, None);
}

#[test]
fn visible_defenders_draw_a_coordinated_attack_in_every_destroy_mode() {
    for (seed, mainland) in [(0, false), (3, false), (5, true)] {
        let mut world = board(6, 2, &[0], &[6]);
        if !mainland {
            // 공장이 가장 많은 적의 덩어리를 우리 땅 안에 둔다. 오른쪽의 적지는 포위 지역이 된다.
            world.initial_control[1] = Some(FactionId::from_index(1));
            world.provinces[1].factory = 5;
        }
        add_division(&mut world, 1, 3, None);
        let task = Task::Destroy(p(seed));
        let (_, state) = deploy(world, task);
        assert!(state.armies[20].sectors.is_empty());
        for d in &state.divisions[..2] {
            assert_eq!(d.assignment, Assignment::Occupy);
            assert_eq!(d.post, Some(p(3)));
            assert!(
                d.path
                    .iter()
                    .rev()
                    .skip(1)
                    .all(|&q| state.controller(q) == Some(ours()))
            );
        }
    }
}

#[test]
fn hidden_units_do_not_change_automatic_paths() {
    let paths = |position: usize| {
        let mut world = board(6, 2, &[0], &[6]);
        world.rules.vision_range = 0;
        add_division(&mut world, 1, position, None);
        let task = Task::Destroy(p(3));
        let (_, state) = deploy(world, task);
        state.divisions[..2]
            .iter()
            .map(|d| d.path.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(paths(3), paths(9));
}

#[test]
fn sweeping_territory_next_to_mainland_waits_without_attacking() {
    // 적의 땅은 한 덩어리라 본토다.
    let world = board(6, 2, &[2], &[8]);
    let task = Task::Destroy(p(2));
    let (mut engine, mut state) = deploy(world, task);
    run(&mut engine, &mut state, 20);
    assert!(state.armies[20].running);
    assert_eq!(state.armies[20].wait, Some(Wait::NoTargets));
    assert!(
        state
            .divisions
            .iter()
            .all(|d| d.assignment == Assignment::Idle)
    );
    assert_ne!(state.controller(p(3)), Some(ours()));
}

#[test]
fn the_stance_of_each_corps_controls_readiness_during_a_joint_attack() {
    let world = board(6, 2, &[0], &[6]);
    let mut engine = Engine::new(world)
        .choose(A, Stance::Aggressive)
        .choose(B, Stance::Cautious);
    let mut state = engine.initial_state(1);
    for d in &mut state.divisions {
        d.org = 500;
    }
    let mut orders = field().to_vec();
    orders.extend([
        Order::Queue {
            order_id: 1,
            army: FIELD,
            task: Task::Destroy(p(3)),
        },
        Order::Start { army: FIELD },
    ]);
    step(&mut engine, &mut state, &orders);
    assert_eq!(state.divisions[0].assignment, Assignment::Occupy);
    assert_eq!(state.divisions[1].assignment, Assignment::Idle);
    state.divisions[1].org = 900;
    step(&mut engine, &mut state, &[]);
    assert_eq!(state.divisions[1].assignment, Assignment::Occupy);
}

#[test]
fn rally_crosses_enemy_territory_and_includes_a_returning_corps() {
    let mut world = board(8, 1, &[0], &[0]);
    world.unit_types[0].speed = 40;
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    let mut orders = field().to_vec();
    orders.extend([
        Order::MoveArmy {
            army: B,
            destination: p(1),
        },
        Order::MoveArmy {
            army: FIELD,
            destination: p(5),
        },
    ]);
    step(&mut engine, &mut state, &orders);
    assert_eq!(state.armies[1].destination, None);
    assert_eq!(state.armies[20].destination, Some(p(5)));
    step(&mut engine, &mut state, &[]);
    assert!(
        state
            .divisions
            .iter()
            .all(|d| d.assignment == Assignment::Rally && d.post == Some(p(5)))
    );
    run(&mut engine, &mut state, 3);
    assert!(
        state
            .divisions
            .iter()
            .all(|d| d.assignment == Assignment::Idle && d.location == p(5))
    );
    assert_eq!(state.armies[20].destination, None);
    assert_eq!(state.controller(p(4)), Some(ours()));
}

#[test]
fn a_direct_move_over_a_mission_keeps_progress_on_the_same_edge() {
    let world = board(8, 1, &[0], &[]);
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    step(
        &mut engine,
        &mut state,
        &[
            Order::Queue {
                order_id: 1,
                army: A,
                task: Task::Front(p(3)),
            },
            Order::Queue {
                order_id: 2,
                army: A,
                task: Task::Occupy(vec![p(4)]),
            },
            Order::Start { army: A },
        ],
    );
    let progress = state.divisions[0].progress;
    assert!(progress > 0);
    step(
        &mut engine,
        &mut state,
        &[Order::MoveArmy {
            army: A,
            destination: p(6),
        }],
    );
    assert_eq!(state.divisions[0].progress, progress * 2);
    assert_eq!(state.divisions[0].assignment, Assignment::Rally);
    assert_eq!(state.divisions[0].path.back(), Some(&p(6)));
    // 작전과 예약은 멈춰 둘 뿐 남는다.
    assert_eq!(state.armies[0].order_ids, [1, 2]);
    assert!(!state.armies[0].running);
}

/// 신중한 군단은 최초 배치부터 마치고 출발한다. 공격적이면 모든 사단을 보낼 수 있다.
#[test]
fn occupation_balances_defense_and_attack_according_to_the_stance() {
    for (stance, attackers) in [
        (Stance::Cautious, 0),
        (Stance::Balanced, 1),
        (Stance::Aggressive, 2),
    ] {
        let engine = Engine::new(board(6, 2, &[0, 6], &[])).choose(A, stance);
        let area = Task::Occupy(vec![p(2), p(3), p(8), p(9)]);
        let (mut engine, mut state) = launch(engine, area);
        let count = state
            .divisions
            .iter()
            .filter(|d| d.assignment == Assignment::Occupy)
            .count();
        assert_eq!(count, attackers);
        run(&mut engine, &mut state, 90);
        for target in [3, 9] {
            assert_eq!(state.controller(p(target)), Some(ours()));
            assert_ne!(state.controller(p(target + 1)), Some(ours()));
        }
    }
}

/// 군단장을 바꿔 앉히면 그 사람의 성향으로 자리를 다시 나눈다. 접속이 끊긴 사이에 바뀌었어도 돌아온 참모가 그렇게 한다.
#[test]
fn another_commander_divides_the_corps_anew() {
    let out = |state: &State| {
        let sent = state.divisions.iter();
        sent.filter(|d| d.assignment == Assignment::Occupy).count()
    };
    for away in [false, true] {
        let engine = Engine::new(board(6, 2, &[0, 6], &[])).choose(A, Stance::Cautious);
        let area = Task::Occupy(vec![p(2), p(3), p(8), p(9)]);
        let (mut engine, mut state) = launch(engine, area);
        assert_eq!(out(&state), 0);
        if away {
            state.seat_unseen(A, Stance::Aggressive);
            state = state.reloaded();
        } else {
            state.seat(A, Stance::Aggressive);
        }
        run(&mut engine, &mut state, 2);
        assert_eq!(out(&state), 2, "away: {away}");
    }
}

/// 군단장이 신중한 사람으로 바뀌어도, 벌어진 공격은 새 문턱에 못 미친다고 물리지 않는다.
#[test]
fn another_commander_calls_no_attack_off() {
    let world = board(6, 2, &[1, 7], &[]);
    let engine = Engine::new(world).choose(A, Stance::Aggressive);
    let (mut engine, mut state) = launch(engine, Task::Destroy(p(5)));
    run(&mut engine, &mut state, 1);
    let attacks = |state: &State| {
        let sent = state.divisions.iter();
        sent.filter(|d| d.assignment == Assignment::Occupy).count()
    };
    assert_eq!(attacks(&state), 2);
    // 신중한 사람의 문턱(90%)에 못 미친다.
    for d in &mut state.divisions {
        d.org = 500;
    }
    state.seat(A, Stance::Cautious);
    run(&mut engine, &mut state, 1);
    assert_eq!(attacks(&state), 2);
}

#[test]
fn editing_an_active_area_reuses_the_shared_route_but_stops_at_its_new_end() {
    let world = board(10, 1, &[0], &[]);
    let (mut engine, mut state) = deploy(world, Task::Occupy(vec![p(5)]));
    let progress = state.divisions[0].progress;
    assert_eq!(state.divisions[0].assignment, Assignment::Occupy);
    step(
        &mut engine,
        &mut state,
        &[Order::Replace {
            army: FIELD,
            order_id: 1,
            task: Task::Occupy(vec![p(2)]),
        }],
    );
    assert_eq!(state.divisions[0].progress, progress * 2);
    assert_eq!(state.divisions[0].assignment, Assignment::Hold);
    run(&mut engine, &mut state, 40);
    assert_eq!(state.divisions[0].location, p(2));
    assert_ne!(state.controller(p(5)), Some(ours()));
}

/// 군단을 차출하고 복귀시키는 동안 매 틱 새 엔진으로 스냅샷을 재개한다.
/// 저장하지 않는 배치·경로 탐색 버퍼가 다음 틱의 결과에 영향을 주지 않아야 한다.
#[test]
fn field_orders_survive_a_cold_restart_on_every_tick() {
    let world = board(10, 3, &[4, 14], &[10, 24]);
    let mut live = Engine::new(world.clone());
    let mut state = live.initial_state(53);
    let mut snapshot = state.reloaded();
    for tick in 1..=120 {
        let orders = match tick {
            1 => vec![Order::CreateField { army: A }],
            2 => vec![
                Order::AttachCorps {
                    army: B,
                    field: Some(FIELD),
                },
                Order::Queue {
                    order_id: 1,
                    army: FIELD,
                    task: Task::Front(p(4)),
                },
                Order::AssignSector {
                    army: FIELD,
                    province: p(14),
                    corps: Some(B),
                },
                Order::Queue {
                    order_id: 2,
                    army: FIELD,
                    task: Task::Destroy(p(5)),
                },
                Order::Start { army: FIELD },
            ],
            4 => vec![
                Order::Queue {
                    order_id: 1,
                    army: A,
                    task: Task::Occupy(vec![p(4), p(5), p(15)]),
                },
                Order::Start { army: A },
            ],
            8 => vec![Order::Move {
                division: DivisionId(3),
                destination: p(0),
            }],
            16 => vec![Order::Stop { army: FIELD }],
            21 => vec![Order::Start { army: FIELD }],
            36 => vec![Order::Cancel { army: A }],
            44 => vec![Order::MoveArmy {
                army: FIELD,
                destination: p(6),
            }],
            91 => vec![Order::DisbandField { army: FIELD }],
            92 => vec![Order::CreateField { army: B }],
            _ => vec![],
        };
        let mut resumed = snapshot;
        let mut fresh = Engine::new(world.clone());
        step(&mut live, &mut state, &orders);
        step(&mut fresh, &mut resumed, &orders);
        // 새로 시작한 참모는 보내기를 한 틱 늦게 거므로 재고는 다를 수 있다.
        assert_eq!(state.divisions, resumed.divisions, "tick {tick}");
        assert_eq!(state.written(), resumed.written(), "tick {tick}");
        snapshot = resumed.reloaded();
        if tick == 2 {
            assert_eq!(resumed.armies[20].pins, [(p(14), B)]);
            assert_eq!(resumed.armies[20].queue.len(), 2);
        }
    }
    assert_eq!(state.controller(p(6)), Some(ours()));
    assert_eq!(state.armies[1].parent, Some(FIELD));
    assert!(state.armies[20].queue.is_empty());
}

/// 왼쪽 여덟 열이 우리 땅이고 국경은 여덟 칸이다. 적지 안의 4×4도 우리 땅이고 둘레는 열두 칸이다. 두 땅
/// 사이는 걸어서 갈 수 없다. `troops`의 줄마다 군단 하나다.
fn with_locked_land(troops: &[&[usize]]) -> (World, Vec<ArmyId>) {
    let (width, height) = (16, 8);
    let mut world = grid(width, height, 2, 0);
    world.provinces[width * height - 1].factory = 1;
    for row in 2..6 {
        for column in 10..14 {
            world.initial_control[row * width + column] = Some(ours());
        }
    }
    world.unit_types[0].speed = 40;
    let mut corps = Vec::new();
    for positions in troops {
        let id = add_army(&mut world, 0, "C");
        for &at in *positions {
            add_division(&mut world, 0, at, Some(id));
        }
        corps.push(id);
    }
    (world, corps)
}

/// 군단을 모두 묶은 야전군에 전선을 맡기고, 다 선 다음 군단마다 사단이 선 칸.
fn stand(world: World, corps: &[ArmyId]) -> (State, Vec<Vec<u32>>) {
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(53);
    step(
        &mut engine,
        &mut state,
        &[Order::CreateField { army: corps[0] }],
    );
    let field = state.armies[0].parent.expect("야전군");
    let mut orders: Vec<_> = corps[1..]
        .iter()
        .map(|&army| Order::AttachCorps {
            army,
            field: Some(field),
        })
        .collect();
    orders.push(Order::Queue {
        army: field,
        order_id: 1,
        task: Task::Front(p(8)),
    });
    orders.push(Order::Start { army: field });
    step(&mut engine, &mut state, &orders);
    run(&mut engine, &mut state, 20);
    let at = |id: &ArmyId| {
        let own = state.divisions.iter().filter(|d| d.army == Some(*id));
        let mut at: Vec<_> = own.map(|d| d.location.0).collect();
        at.sort_unstable();
        at
    };
    let stand = corps.iter().map(at).collect();
    (state, stand)
}

/// 적지 안에 갇힌 아군 땅의 둘레도 전선이 맡지만, 걸어서 닿을 수 없다. 그 칸 때문에 군단이 놀지 않는다.
#[test]
fn land_locked_in_the_enemys_does_not_leave_a_corps_idle() {
    let border: Vec<u32> = (0..8).map(|row| row * 16 + 7).collect();
    let (world, corps) = with_locked_land(&[&[0, 16, 32, 48], &[64, 80, 96, 112]]);
    let (state, at) = stand(world, &corps);
    assert_eq!(at, [&border[..4], &border[4..]]);
    // 닿지 않는 칸도 누구의 몫인지는 적혀 있다.
    let field = state.armies[0].parent.expect("야전군");
    let sectors = &state.army(field).expect("야전군").sectors;
    assert_eq!(sectors.len(), 20);

    // 갇힌 땅에 가운데 군단이 있다. 그 땅은 그 군단의 것이고, 본선은 나머지 둘이 반씩 맡는다.
    let (world, corps) =
        with_locked_land(&[&[0, 16, 32, 48], &[43, 44, 59, 60], &[64, 80, 96, 112]]);
    let (_, at) = stand(world, &corps);
    assert_eq!(at[0], border[..4]);
    assert_eq!(at[2], border[4..]);
    let mut locked = at[1].clone();
    locked.dedup();
    assert_eq!(locked.len(), 4);
    assert!(locked.iter().all(|at| (10..14).contains(&(at % 16))));
}

/// 깊이 칠한 땅으로 나아가는 동안 군단의 몫은 바뀌지 않는다. 아직 닿지 않는 칸을 따로 세면, 한 칸 얻을 때마다
/// 몫이 바뀌어 군단이 서로의 몫으로 오간다.
#[test]
fn the_shares_of_an_occupation_stay_while_it_goes_on() {
    let (width, height) = (16, 8);
    let troops: &[&[usize]] = &[&[0, 16, 32], &[48, 64, 80], &[96, 112]];
    let mut world = grid(width, height, 2, 0);
    world.provinces[width * height - 1].factory = 1;
    world.unit_types[0].speed = 40;
    let mut corps = Vec::new();
    for positions in troops {
        let id = add_army(&mut world, 0, "C");
        for &at in *positions {
            add_division(&mut world, 0, at, Some(id));
        }
        corps.push(id);
    }
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(53);
    let create = Order::CreateField { army: corps[0] };
    step(&mut engine, &mut state, &[create]);
    let field = state.armies[0].parent.expect("야전군");
    let area: Vec<_> = (0..width * height)
        .filter(|at| (7..14).contains(&(at % width)))
        .map(ProvinceId::from_index)
        .collect();
    let mut orders: Vec<_> = corps[1..]
        .iter()
        .map(|&army| Order::AttachCorps {
            army,
            field: Some(field),
        })
        .collect();
    orders.push(Order::Queue {
        army: field,
        order_id: 1,
        task: Task::Occupy(area.clone()),
    });
    orders.push(Order::Start { army: field });
    step(&mut engine, &mut state, &orders);
    let sectors = |state: &State| state.army(field).expect("야전군").sectors.clone();
    let first = sectors(&state);
    assert_eq!(first.len(), area.len());
    let left = |state: &State| area.iter().any(|&at| state.controller(at) != Some(ours()));
    for _ in 0..200 {
        if !left(&state) {
            return;
        }
        assert_eq!(sectors(&state), first);
        step(&mut engine, &mut state, &[]);
    }
    panic!("칠한 땅을 다 얻지 못했다");
}
