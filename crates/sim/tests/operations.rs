//! 군단의 배치, 전선 이동, 계획 보너스와 지휘관 효과를 검사한다.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

use sim::testkit::{add_army, add_division, edge, empty_world, grid, province};
use sim::{
    ArmyId, Assignment, Command, Engine, FactionId, Mission, Order, ProvinceId, RejectReason,
    State, Task, Wait, World,
};

fn faction(n: u8) -> FactionId {
    FactionId::new(n).unwrap()
}

/// `width × height` 격자의 프로빈스 번호.
fn at(width: usize, x: usize, y: usize) -> usize {
    y * width + x
}

fn p(index: usize) -> ProvinceId {
    ProvinceId::from_index(index)
}

/// 사단이 없는 격자. 진영 1은 왼쪽 반, 진영 2는 오른쪽 반이다.
fn halves(width: usize, height: usize) -> World {
    grid(width, height, 2, 0)
}

fn command(f: u8, order: Order) -> Command {
    Command {
        faction: faction(f),
        order,
    }
}

fn front(f: u8, army: ArmyId, seed: usize) -> Command {
    command(
        f,
        Order::Queue {
            order_id: 1,
            army,
            task: Task::Front(p(seed)),
        },
    )
}

fn start_order(army: ArmyId) -> Command {
    command(1, Order::Start { army })
}

fn move_to(f: u8, division: u32, to: usize) -> Command {
    command(
        f,
        Order::Move {
            division: sim::DivisionId(division),
            destination: p(to),
        },
    )
}

/// 명령 없이 `ticks`틱을 돌린다.
fn idle(engine: &mut Engine, state: &mut State, ticks: usize) {
    for _ in 0..ticks {
        let result = engine.step(state, &[]);
        assert!(result.rejections.is_empty());
        state.check(engine.world()).unwrap();
    }
}

/// 한 틱을 돌리고, 명령이 모두 적용되었는지 본다.
fn step(engine: &mut Engine, state: &mut State, commands: &[Command]) {
    let result = engine.step(state, commands);
    assert_eq!(result.rejections, [], "tick {}", state.tick);
    state.check(engine.world()).unwrap();
}

fn army(state: &State, id: ArmyId) -> &sim::Army {
    state.army(id).unwrap()
}

fn front_of(state: &State, id: ArmyId) -> Vec<usize> {
    let Mission::Front(edges) = &army(state, id).queue[0] else {
        panic!("전선 임무가 있어야 한다");
    };
    let mut cells: Vec<_> = edges.iter().map(|(p, _)| p.index()).collect();
    cells.dedup();
    cells
}

/// 군의 사단마다 자리(프로빈스 번호). 자리가 없으면 `None`.
fn posts(state: &State, id: ArmyId) -> Vec<Option<usize>> {
    state
        .divisions
        .iter()
        .filter(|d| d.army == Some(id))
        .map(|d| d.post.map(ProvinceId::index))
        .collect()
}

// ---- A1: 군과 전선 ----

/// 정원(§5.3): 사단 일곱을 전선 세 칸에 나누면 2, 2, 3이다. 합은 사단 수이고 칸끼리의 차이는
/// 1 이하다. 사단이 모두 자리에 서면 경로가 없다.
#[test]
fn posts_are_shared_evenly() {
    let mut world = halves(6, 3);
    let a = add_army(&mut world, 0, "A");
    for y in 0..3 {
        add_division(&mut world, 0, at(6, 0, y), Some(a));
        add_division(&mut world, 0, at(6, 1, y), Some(a));
    }
    add_division(&mut world, 0, at(6, 0, 0), Some(a));
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    let line = [at(6, 2, 0), at(6, 2, 1), at(6, 2, 2)];
    step(
        &mut engine,
        &mut state,
        &[front(1, a, line[0]), start_order(a)],
    );
    assert_eq!(front_of(&state, a), line);

    let mut count = [0; 3];
    for post in posts(&state, a) {
        let j = line.iter().position(|&q| Some(q) == post).unwrap();
        count[j] += 1;
    }
    assert_eq!(count, [2, 2, 3]);

    idle(&mut engine, &mut state, 60);
    for d in &state.divisions {
        assert_eq!(Some(d.location), d.post, "{} stands at its post", d.name);
        assert!(d.path.is_empty());
    }
}

/// 사단이 전선보다 적으면 같은 간격으로 하나씩 선다.
#[test]
fn few_divisions_spread_out() {
    let mut world = halves(6, 5);
    let a = add_army(&mut world, 0, "A");
    add_division(&mut world, 0, at(6, 0, 0), Some(a));
    add_division(&mut world, 0, at(6, 0, 4), Some(a));
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    let line: Vec<usize> = (0..5).map(|y| at(6, 2, y)).collect();
    step(
        &mut engine,
        &mut state,
        &[front(1, a, line[0]), start_order(a)],
    );
    // 정원: (j+1)·2/5 − j·2/5 = 0, 0, 1, 0, 1.
    let mut got: Vec<usize> = posts(&state, a).into_iter().flatten().collect();
    got.sort_unstable();
    assert_eq!(got, [line[2], line[4]]);
}

/// 같은 입력이면 같은 배치다. 두 엔진이 틱마다 같은 상태를 낸다.
#[test]
fn same_input_same_posts() {
    let build = || {
        let mut world = halves(8, 6);
        let a = add_army(&mut world, 0, "A");
        for i in 0..11 {
            add_division(&mut world, 0, at(8, i % 3, i % 6), Some(a));
        }
        (world, a)
    };
    let line: Vec<usize> = (0..6).map(|y| at(8, 3, y)).collect();
    let mut hashes = Vec::new();
    for _ in 0..2 {
        let (world, a) = build();
        let mut engine = Engine::new(world);
        let mut state = engine.initial_state(5);
        step(
            &mut engine,
            &mut state,
            &[front(1, a, line[0]), start_order(a)],
        );
        let mut run = Vec::new();
        for _ in 0..80 {
            engine.step(&mut state, &[]);
            run.push(state.hash());
        }
        hashes.push(run);
    }
    assert_eq!(hashes[0], hashes[1]);
}

/// 지역 점령 중 방어 위치로 가는 경로는 자기가 통제하는 프로빈스만 지난다. 가로지르면 가까운 길이 적의
/// 땅을 지나도 돌아간다.
#[test]
fn holding_paths_stay_on_own_ground() {
    let mut world = halves(5, 3);
    // 진영 1이 가운데 열의 아래만 빼고 다 가진다. (2,0)과 (2,1)은 진영 2의 것이다.
    for y in 0..3 {
        for x in 0..5 {
            let owner = if x == 2 && y < 2 { 1 } else { 0 };
            world.initial_control[at(5, x, y)] = Some(FactionId::from_index(owner));
        }
    }
    let a = add_army(&mut world, 0, "A");
    add_division(&mut world, 0, at(5, 0, 0), Some(a));
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    // (3,0)은 (2,0)과 맞닿은 접촉 프로빈스다. 곧장 가면 (1,0), (2,0), (3,0)이다.
    step(
        &mut engine,
        &mut state,
        &[
            command(
                1,
                Order::Queue {
                    order_id: 1,
                    army: a,
                    task: Task::Occupy(vec![p(at(5, 3, 0))]),
                },
            ),
            start_order(a),
        ],
    );
    let path: Vec<usize> = state.divisions[0].path.iter().map(|p| p.index()).collect();
    assert_eq!(
        path,
        [
            at(5, 1, 0),
            at(5, 1, 1),
            at(5, 1, 2),
            at(5, 2, 2),
            at(5, 3, 2),
            at(5, 3, 1),
            at(5, 3, 0)
        ]
    );
    for &q in &path {
        assert_eq!(state.controller(p(q)), Some(faction(1)));
    }
}

/// 점령하면 전선이 나아가고, 빼앗기면 물러나며, 접경에서 벗어난 칸은 빠진다.
#[test]
fn front_follows_the_contact_line() {
    let w = 6;
    let mut world = halves(w, 3);
    let a = add_army(&mut world, 0, "A");
    // 1: 군 A. 2: 군 A의 다른 사단(전선을 밀 사단). 3: 진영 2의 군 밖 사단.
    add_division(&mut world, 0, at(w, 1, 1), Some(a));
    add_division(&mut world, 0, at(w, 2, 0), Some(a));
    add_division(&mut world, 1, at(w, 4, 2), None);
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    let line = [at(w, 2, 0), at(w, 2, 1), at(w, 2, 2)];
    step(
        &mut engine,
        &mut state,
        &[front(1, a, line[0]), start_order(a)],
    );
    idle(&mut engine, &mut state, 30);

    // 사단 2가 (3,0)을 점령한다: (3,0)이 전선에 들고, 이제 접촉이 아닌 (2,0)이 빠진다.
    step(&mut engine, &mut state, &[move_to(1, 2, at(w, 3, 0))]);
    while state.controller(p(at(w, 3, 0))) != Some(faction(1)) {
        assert!(state.tick < 150);
        idle(&mut engine, &mut state, 1);
    }
    assert_eq!(front_of(&state, a), [at(w, 3, 0), at(w, 2, 1), at(w, 2, 2)]);

    // 진영 2의 사단이 (2,2)를 빼앗는다: (2,2)와 맞닿은 진영 1의 프로빈스 가운데 전선에 없던
    // (1,2)가 든다. (2,1)은 이미 전선에 있다. (1,1)은 (2,2)와 맞닿지 않으므로 들지 않는다.
    // 사단 둘을 모두 후방으로 빼서 전투의 승패와 무관하게 확인한다.
    step(
        &mut engine,
        &mut state,
        &[
            move_to(1, 1, 0),
            move_to(1, 2, 0),
            move_to(2, 3, at(w, 2, 2)),
        ],
    );
    while state.controller(p(at(w, 2, 2))) != Some(faction(2)) {
        assert!(state.tick < 150);
        idle(&mut engine, &mut state, 1);
    }
    let now = front_of(&state, a);
    assert!(now.contains(&at(w, 1, 2)), "{now:?}");
    assert!(!now.contains(&at(w, 2, 2)), "{now:?}");
    assert!(!now.contains(&at(w, 1, 1)), "{now:?}");
}

/// 같은 구간에 겹친 두 전선은 함께 물러난다.
#[test]
fn overlapping_fronts_fall_back_together() {
    let w = 6;
    let mut world = halves(w, 3);
    let a = add_army(&mut world, 0, "A");
    let b = add_army(&mut world, 0, "B");
    add_division(&mut world, 0, at(w, 0, 0), Some(a));
    add_division(&mut world, 0, at(w, 0, 2), Some(b));
    add_division(&mut world, 1, at(w, 3, 1), None);
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    let line = [at(w, 2, 0), at(w, 2, 1), at(w, 2, 2)];
    step(
        &mut engine,
        &mut state,
        &[
            front(1, a, line[0]),
            start_order(a),
            front(1, b, line[0]),
            start_order(b),
        ],
    );
    // (2,1)을 빼앗긴다. 사단이 아직 닿지 않았으므로 비어 있다.
    step(&mut engine, &mut state, &[move_to(2, 3, at(w, 2, 1))]);
    while state.controller(p(at(w, 2, 1))) != Some(faction(2)) {
        assert!(state.tick < 150);
        idle(&mut engine, &mut state, 1);
    }
    let want = [at(w, 2, 0), at(w, 1, 1), at(w, 2, 2)];
    assert_eq!(front_of(&state, a), want);
    assert_eq!(front_of(&state, b), want);
}

/// 작전을 주지 않은 군은 판에 영향을 주지 않는다. 격자의 모든 사단을 진영마다 군 하나에 넣어도
/// 1,500틱의 궤적이 군이 없을 때와 같다. 사단에 직접 내린 이동으로 점령해도 전선이 없던 군에
/// 전선이 생기지 않는다.
#[test]
fn idle_armies_change_nothing() {
    let without = grid(12, 8, 3, 20);
    let mut with = without.clone();
    for f in 0..3 {
        add_army(&mut with, f, "Army");
    }
    for d in &mut with.initial_divisions {
        d.army = Some(ArmyId(u32::from(d.faction.get())));
    }
    let mut script = sim::testkit::Script::new(&without, 7);
    let mut engines = [without, with].map(Engine::new);
    let mut states = engines.each_mut().map(|e| e.initial_state(42));
    for _ in 0..1500 {
        let commands = script.commands(&states[0], 30);
        for (engine, state) in engines.iter_mut().zip(&mut states) {
            engine.step(state, &commands);
        }
        let seen = states.each_ref().map(|state| {
            let division = |d: &sim::Division| {
                (
                    d.id,
                    d.location,
                    d.org,
                    d.strength,
                    d.retreating,
                    d.path.clone(),
                )
            };
            state.divisions.iter().map(division).collect::<Vec<_>>()
        });
        assert_eq!(seen[0], seen[1], "tick {}", states[0].tick);
    }
    assert!(states[0].divisions.len() < 60, "싸우지 않은 판이다");
}

/// 빈 세계에서도 군이 없으면 작전 단계가 아무것도 하지 않는다.
#[test]
fn a_world_without_armies_steps() {
    let mut world = empty_world("w");
    world.provinces = vec![province("a".to_string()), province("b".to_string())];
    world.provinces[0].edges.push(edge(1));
    world.provinces[1].edges.push(edge(0));
    world.factions = grid(2, 1, 2, 0).factions;
    world.initial_control = vec![Some(faction(1)), Some(faction(2))];
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    idle(&mut engine, &mut state, 3);
    assert!(state.armies.is_empty());
}

// ---- A3: 계획 보너스와 지휘관 ----

use sim::CommanderId;
use sim::testkit::sample_commanders;

const BOLD: u16 = 1;
const PLANNER: u16 = 2;
const STEADY: u16 = 3;

fn seat(f: u8, army: ArmyId, commander: Option<u16>) -> Command {
    command(
        f,
        Order::SetCommander {
            army,
            commander: commander.and_then(CommanderId::new),
        },
    )
}

/// 진영 1의 군 A(사단 `size`개, 모두 프로빈스 0)와 진영 2의 군 B(사단 하나, 프로빈스 1).
/// 프로빈스 1에 막 들어간 사단 1이 공격하는 첫 틱에 서로 깎은 조직력을 돌려준다:
/// (B의 사단이 잃은 것, 사단 1이 잃은 것).
fn first_blow(
    size: usize,
    a_commander: Option<u16>,
    b_commander: Option<u16>,
    planning: (i32, i32),
) -> (i32, i32) {
    let mut world = halves(2, 1);
    world.commanders = sample_commanders();
    // 피해가 50 안팎이면 1% 차이를 잴 수 없다. 공격력과 최대 조직력을 100배로 키운다.
    world.unit_types[0].attack *= 100;
    world.unit_types[0].max_org = 100_000;
    let a = add_army(&mut world, 0, "A");
    let b = add_army(&mut world, 1, "B");
    for _ in 0..size {
        add_division(&mut world, 0, 0, Some(a));
    }
    add_division(&mut world, 1, 1, Some(b));
    let defender = sim::DivisionId(u32::try_from(size + 1).unwrap());
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(7);
    state.divisions[0].planning = planning.0;
    state.divisions[size].planning = planning.1;
    state.divisions[0].location = p(1);
    state.divisions[0].entry = Some(sim::Entry {
        from: p(0),
        tick: 0,
    });
    step(
        &mut engine,
        &mut state,
        &[seat(1, a, a_commander), seat(2, b, b_commander)],
    );
    let lost = |id| 100_000 - state.division(id).unwrap().org;
    (lost(defender), lost(sim::DivisionId(1)))
}

/// 두 피해의 비(‰).
fn ratio(with: i32, without: i32) -> i32 {
    with * 1000 / without
}

/// 공격 전선의 사단은 계획 보너스(‰)만큼 세게 친다. 방어하며 되받아칠 때는 쓰지 않는다.
#[test]
fn planning_strengthens_attacks_only() {
    let (base, back) = first_blow(1, None, None, (0, 0));
    let (planned, _) = first_blow(1, None, None, (250 * 24, 0));
    assert!(
        (1245..=1255).contains(&ratio(planned, base)),
        "{planned} / {base}"
    );
    // 방어하는 사단의 계획 보너스는 되받아치는 피해를 바꾸지 않는다.
    let (_, back_planned) = first_blow(1, None, None, (0, 250 * 24));
    assert_eq!(back_planned, back);
}

/// 지휘관 셋의 차이가 수치대로 난다(§5.7): `bold`는 공격 +60‰, `steady`는 방어 측으로 받는
/// 피해의 감소 +50‰. 군이 `army_size`(20)를 넘으면 수치에 20 / 사단 수를 곱한다.
#[test]
fn commanders_change_the_blow() {
    let (base, back) = first_blow(1, None, None, (0, 0));
    let (bold, _) = first_blow(1, Some(BOLD), None, (0, 0));
    assert!(
        (1055..=1065).contains(&ratio(bold, base)),
        "{bold} / {base}"
    );
    // 보병의 방어 200‰에 50‰을 더하면 받는 피해가 750 / 800이 된다.
    let (steady, steady_back) = first_blow(1, None, Some(STEADY), (0, 0));
    assert!(
        (932..=943).contains(&ratio(steady, base)),
        "{steady} / {base}"
    );
    assert_eq!(steady_back, back, "steady does not hit harder");
    // planner는 전투를 바꾸지 않는다.
    assert_eq!(
        first_blow(1, Some(PLANNER), Some(PLANNER), (0, 0)),
        (base, back)
    );
    // 사단 40개의 군: 공격 보정이 절반(30‰)이 된다.
    let (large, _) = first_blow(40, None, None, (0, 0));
    let (large_bold, _) = first_blow(40, Some(BOLD), None, (0, 0));
    assert!(
        (1025..=1035).contains(&ratio(large_bold, large)),
        "{large_bold} / {large}"
    );
}

/// 전선 유지 뒤에 지역 점령을 예약하고 사단이 전선의 자리에 설 때까지 돌린다.
fn waiting(commander: Option<u16>) -> (Engine, State, ArmyId) {
    let mut world = halves(6, 1);
    world.commanders = sample_commanders();
    let a = add_army(&mut world, 0, "A");
    add_division(&mut world, 0, at(6, 1, 0), Some(a));
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    step(
        &mut engine,
        &mut state,
        &[
            seat(1, a, commander),
            front(1, a, at(6, 2, 0)),
            start_order(a),
            command(
                1,
                Order::Queue {
                    order_id: 2,
                    army: a,
                    task: Task::Occupy(vec![p(3), p(4)]),
                },
            ),
        ],
    );
    while state.divisions[0].location != p(at(6, 2, 0)) {
        assert_eq!(state.divisions[0].planning, 0, "no planning on the way");
        assert!(state.tick < 150);
        idle(&mut engine, &mut state, 1);
    }
    (engine, state, a)
}

/// 자리에서 가만히 있을 때만 오르고(하루 30‰이라 틱마다 1/24‰ 단위로 30), 상한
/// (250‰ × 24)에서 멈춘다. 예약해도 깎이지 않는다. 공세에서 움직이면 틱마다 15씩 준다.
#[test]
fn planning_builds_up_while_waiting() {
    let (mut engine, mut state, a) = waiting(None);
    assert_eq!(army(&state, a).wait, None);
    let start = state.divisions[0].planning;
    idle(&mut engine, &mut state, 10);
    assert_eq!(state.divisions[0].planning - start, 300);
    idle(&mut engine, &mut state, 300);
    assert_eq!(state.divisions[0].planning, 250 * 24);
    // 예약한 지역을 수정해도 계획 보너스를 유지한다.
    step(
        &mut engine,
        &mut state,
        &[command(
            1,
            Order::Replace {
                army: a,
                order_id: 2,
                task: Task::Occupy(vec![p(3), p(4), p(5)]),
            },
        )],
    );
    assert_eq!(state.divisions[0].planning, 250 * 24);
    // 전선 유지를 취소하고 지역 점령을 직접 실행하면 지연(4틱) 뒤 움직이며 준다.
    step(
        &mut engine,
        &mut state,
        &[
            command(1, Order::CancelOrders { army: a }),
            command(
                1,
                Order::Queue {
                    order_id: 3,
                    army: a,
                    task: Task::Occupy(vec![p(3), p(4)]),
                },
            ),
            start_order(a),
        ],
    );
    idle(&mut engine, &mut state, 4);
    let moving = state.divisions[0].planning;
    assert!(!state.divisions[0].path.is_empty());
    idle(&mut engine, &mut state, 5);
    assert_eq!(moving - state.divisions[0].planning, 75);
}

/// 우클릭(사단, 군단)으로 공격해도 점령 작전과 같은 빠르기(틱마다 15)로 보너스를 쓴다.
/// 아군 땅 안의 이동과 적지 앞에서 회복을 기다리는 동안에는 줄지 않는다.
#[test]
fn every_attack_order_spends_planning_at_the_same_rate() {
    let (mut engine, mut planned, a) = waiting(None);
    idle(&mut engine, &mut planned, 300);
    let full = 250 * 24;
    assert_eq!(planned.divisions[0].planning, full);
    let rally = |to| {
        command(
            1,
            Order::MoveArmy {
                army: a,
                destination: p(to),
            },
        )
    };
    let occupy = [
        command(1, Order::CancelOrders { army: a }),
        command(
            1,
            Order::Queue {
                order_id: 3,
                army: a,
                task: Task::Occupy(vec![p(3)]),
            },
        ),
        start_order(a),
    ];
    // 적지 3이 비어 있을 때와 적 사단이 지킬 때를 모두 본다.
    for defended in [false, true] {
        let mut world = engine.world().clone();
        world.rules.operations.order_delay = 0;
        let mut engine = Engine::new(world);
        let mut start = planned.clone();
        if defended {
            let mut enemy = start.divisions[0].clone();
            // 진영 2가 판 중에 만든 사단의 번호다.
            enemy.id = sim::DivisionId(3);
            start.factions[1].raised[0] = 1;
            enemy.faction = faction(2);
            enemy.location = p(3);
            (enemy.army, enemy.post) = (None, None);
            (enemy.assignment, enemy.planning) = (Assignment::Idle, 0);
            start.divisions.push(enemy);
        }
        for orders in [&occupy[..], &[rally(3)], &[move_to(1, 1, 3)]] {
            let mut state = start.clone();
            step(&mut engine, &mut state, orders);
            // 적지로 걷는 9틱과, 닿아서 싸우는 동안이 같다.
            for tick in 1..=if defended { 14 } else { 9 } {
                assert_eq!(state.provinces[3].in_battle, tick >= 10);
                let left = state.divisions[0].planning;
                assert_eq!(full - left, 15 * tick, "{orders:?}, defended={defended}");
                idle(&mut engine, &mut state, 1);
            }
        }
        for orders in [[rally(1)], [move_to(1, 1, 1)]] {
            let mut state = start.clone();
            step(&mut engine, &mut state, &orders);
            idle(&mut engine, &mut state, 5);
            assert!(!state.divisions[0].path.is_empty());
            assert_eq!(state.divisions[0].planning, full, "{orders:?}");
        }
        for orders in [[rally(3)], [move_to(1, 1, 3)]] {
            let mut state = start.clone();
            state.divisions[0].org = 0;
            step(&mut engine, &mut state, &orders);
            let halt = state.halts(engine.world())[0];
            assert_eq!(halt, Some(sim::Halt::Organization));
            assert_eq!(state.divisions[0].planning, full, "{orders:?}");
        }
    }
}

/// 점령 계획이 없으면 쌓이지 않는다.
#[test]
fn no_planning_without_an_objective() {
    let (mut engine, mut state, a) = waiting(None);
    step(
        &mut engine,
        &mut state,
        &[
            command(1, Order::CancelOrders { army: a }),
            command(
                1,
                Order::Queue {
                    army: a,
                    order_id: 3,
                    task: Task::Front(p(2)),
                },
            ),
            start_order(a),
        ],
    );
    let before = state.divisions[0].planning;
    idle(&mut engine, &mut state, 20);
    assert_eq!(state.divisions[0].planning, before);
}

/// `bold`는 계획 속도 +200‰(틱마다 36), `planner`는 상한 +100‰(350‰ × 24).
#[test]
fn commanders_change_planning() {
    let (mut engine, mut state, _) = waiting(Some(BOLD));
    let start = state.divisions[0].planning;
    idle(&mut engine, &mut state, 10);
    assert_eq!(state.divisions[0].planning - start, 360);

    let (mut engine, mut state, _) = waiting(Some(PLANNER));
    idle(&mut engine, &mut state, 400);
    assert_eq!(state.divisions[0].planning, 350 * 24);
}

/// 한 진영의 지휘관은 한 군에만 앉는다. 다른 군에 앉히면 앞의 군에서 빠진다. 지휘관을 바꾸는
/// 명령에는 지연이 없다.
#[test]
fn a_commander_leads_one_army() {
    let mut world = halves(4, 1);
    world.commanders = sample_commanders();
    let a = add_army(&mut world, 0, "A");
    let b = add_army(&mut world, 0, "B");
    let enemy = add_army(&mut world, 1, "E");
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    step(
        &mut engine,
        &mut state,
        &[seat(1, a, Some(BOLD)), seat(2, enemy, Some(BOLD))],
    );
    idle(&mut engine, &mut state, 3);
    step(&mut engine, &mut state, &[seat(1, b, Some(BOLD))]);
    let leader = |id| army(&state, id).commander.map(CommanderId::get);
    assert_eq!(leader(a), None);
    assert_eq!(leader(b), Some(BOLD));
    assert_eq!(leader(enemy), Some(BOLD), "the other faction keeps its own");
    assert!(army(&state, b).ready_tick <= state.tick);
}

// ---- 리뷰에서 더한 확인 ----

/// 중간 칸을 빼앗기면 뒤로 물러난 구간과 양끝의 기존 구간을 모두 지킨다.
#[test]
fn a_lost_province_leaves_other_segments_intact() {
    let w = 6;
    let mut world = halves(w, 5);
    let a = add_army(&mut world, 0, "A");
    add_division(&mut world, 0, at(w, 0, 0), Some(a));
    add_division(&mut world, 1, at(w, 3, 2), None);
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    step(
        &mut engine,
        &mut state,
        &[front(1, a, at(w, 2, 2)), start_order(a)],
    );
    assert_eq!(front_of(&state, a), [2, 8, 14, 20, 26]);
    step(&mut engine, &mut state, &[move_to(2, 2, at(w, 2, 2))]);
    while state.controller(p(at(w, 2, 2))) != Some(faction(2)) {
        assert!(state.tick < 150);
        idle(&mut engine, &mut state, 1);
    }
    assert_eq!(front_of(&state, a), [2, 8, 13, 20, 26]);
}

/// 후방은 전선으로 등록할 수 없다. 지역 점령으로 맡긴 뒤 접경이 되어도 범위가 바뀌지 않는다.
#[test]
fn rear_occupation_does_not_turn_into_a_front() {
    let mut world = halves(10, 1);
    let a = add_army(&mut world, 0, "A");
    add_division(&mut world, 1, 5, None);
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(3);
    assert_eq!(
        engine.validate(&state, &front(1, a, 3)),
        Err(RejectReason::InvalidLine)
    );
    step(
        &mut engine,
        &mut state,
        &[
            command(
                1,
                Order::Queue {
                    order_id: 1,
                    army: a,
                    task: Task::Occupy(vec![p(3)]),
                },
            ),
            start_order(a),
            move_to(2, 1, 3),
        ],
    );
    idle(&mut engine, &mut state, 9);
    assert_eq!(state.controller(p(4)), Some(faction(2)));
    assert_eq!(army(&state, a).queue, [Mission::Occupy(vec![p(3)])]);
    idle(&mut engine, &mut state, 10);
    assert_eq!(state.controller(p(3)), Some(faction(2)));
    assert_eq!(army(&state, a).queue, [Mission::Occupy(vec![p(3)])]);
    assert_eq!(army(&state, a).wait, Some(Wait::NoDivisions));
}

/// 접수 뒤 소유권이 바뀌었으면 실제 적용 직전의 검사가 거부한다. 다른 군이나 없는
/// 군에 명령을 내리거나 지휘관이 없을 때에도 같은 검사 순서를 적용한다.
#[test]
fn authoritative_validation_precedes_registration() {
    let mut world = halves(6, 1);
    let a = add_army(&mut world, 0, "A");
    let b = add_army(&mut world, 1, "B");
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(4);
    let command = front(1, a, 2);
    assert_eq!(engine.validate(&state, &command), Ok(()));
    state.provinces[2].controller = Some(faction(2));
    let result = engine.step(
        &mut state,
        &[
            command,
            front(1, b, 3),
            front(1, ArmyId(0), 2),
            seat(1, a, Some(BOLD)),
        ],
    );
    assert_eq!(
        result
            .rejections
            .iter()
            .map(|r| r.reason)
            .collect::<Vec<_>>(),
        [
            RejectReason::InvalidLine,
            RejectReason::NotYourArmy,
            RejectReason::NotYourArmy,
            RejectReason::UnknownCommander
        ]
    );
    assert!(army(&state, a).queue.is_empty());
}

/// 직접 명령이 먼저 끝난 뒤에 전선으로 복귀한다. 직접 명령으로 지나가는 동안 다른
/// 사단에 의해 통제권이 바뀌어도 경로가 덮어써지지 않는다.
#[test]
fn manual_route_has_priority_until_arrival() {
    let mut world = halves(8, 2);
    let a = add_army(&mut world, 0, "A");
    add_division(&mut world, 0, 0, Some(a));
    add_division(&mut world, 0, 11, None);
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(4);
    step(
        &mut engine,
        &mut state,
        &[
            front(1, a, 3),
            start_order(a),
            move_to(1, 1, 3),
            move_to(1, 2, 12),
        ],
    );
    idle(&mut engine, &mut state, 14);
    assert_eq!(state.divisions[0].assignment, Assignment::Manual);
    assert_eq!(state.divisions[0].path.back(), Some(&p(3)));
    idle(&mut engine, &mut state, 15);
    assert_eq!(state.divisions[0].assignment, Assignment::Idle);
    assert_eq!(state.divisions[0].location, p(3));
    idle(&mut engine, &mut state, 20);
    assert_eq!(state.divisions[0].assignment, Assignment::Hold);
    assert_eq!(state.divisions[0].location, p(12));
}

/// 작전 취소는 군단의 등록 목록과 자동 이동을 지운다. 사단 직접 명령과 후퇴는 계속한다.
#[test]
fn cancelling_a_corps_preserves_direct_moves_and_retreats() {
    let mut world = halves(8, 1);
    world.commanders = sample_commanders();
    let a = add_army(&mut world, 0, "A");
    for _ in 0..3 {
        add_division(&mut world, 0, 0, Some(a));
    }
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(4);
    step(
        &mut engine,
        &mut state,
        &[
            seat(1, a, Some(BOLD)),
            front(1, a, 3),
            command(
                1,
                Order::Queue {
                    order_id: 2,
                    army: a,
                    task: Task::Occupy(vec![p(4)]),
                },
            ),
            command(1, Order::Start { army: a }),
            move_to(1, 2, 2),
        ],
    );
    assert_eq!(state.divisions[0].assignment, Assignment::Hold);
    assert_eq!(state.divisions[1].assignment, Assignment::Manual);
    state.divisions[2].retreating = true;
    state.divisions[2].path = vec![p(1)].into();
    let owners = |s: &State| s.provinces.iter().map(|p| p.controller).collect::<Vec<_>>();
    let before = owners(&state);
    step(
        &mut engine,
        &mut state,
        &[command(1, Order::CancelOrders { army: a })],
    );
    let now = army(&state, a);
    assert_eq!(now.commander, CommanderId::new(BOLD));
    assert!(now.queue.is_empty() && !now.running && now.wait.is_none());
    assert_eq!(owners(&state), before);
    let d = &state.divisions[0];
    assert_eq!(d.location, p(0));
    assert_eq!(d.assignment, Assignment::Idle);
    assert!(d.post.is_none() && d.path.is_empty() && d.progress == 0);
    assert_eq!(state.divisions[1].assignment, Assignment::Manual);
    assert_eq!(state.divisions[1].path.back(), Some(&p(2)));
    assert!(state.divisions[2].retreating);
    assert_eq!(state.divisions[2].next_province(), Some(p(1)));
    idle(&mut engine, &mut state, 30);
    assert_eq!(state.divisions[1].location, p(2));
    assert_eq!(state.divisions[2].location, p(1));
    assert!(
        state
            .divisions
            .iter()
            .all(|d| d.assignment == Assignment::Idle)
    );
}
