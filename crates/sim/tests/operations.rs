//! 작전 계층의 규칙(operations-plan.md §5)을 하나씩 확인한다. 단계마다의 확인은 같은 문서 §7의
//! A1~A3이다.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

use sim::testkit::{add_army, add_division, edge, empty_world, grid, province};
use sim::{
    ArmyId, Command, Engine, Execution, FactionId, Mode, Order, ProvinceId, RejectReason, Stage,
    State, World,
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

fn front(f: u8, army: ArmyId, provinces: &[usize]) -> Command {
    command(
        f,
        Order::SetFrontLine {
            army,
            provinces: provinces.iter().copied().map(p).collect(),
        },
    )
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
    }
}

/// 한 틱을 돌리고, 명령이 모두 적용되었는지 본다.
fn step(engine: &mut Engine, state: &mut State, commands: &[Command]) {
    let result = engine.step(state, commands);
    assert_eq!(result.rejections, [], "tick {}", state.tick);
}

fn army(state: &State, id: ArmyId) -> &sim::Army {
    state.army(id).unwrap()
}

fn front_of(state: &State, id: ArmyId) -> Vec<usize> {
    army(state, id).front.iter().map(|p| p.index()).collect()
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
    step(&mut engine, &mut state, &[front(1, a, &line)]);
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
    step(&mut engine, &mut state, &[front(1, a, &line)]);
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
        step(&mut engine, &mut state, &[front(1, a, &line)]);
        let mut run = Vec::new();
        for _ in 0..80 {
            engine.step(&mut state, &[]);
            run.push(state.hash());
        }
        hashes.push(run);
    }
    assert_eq!(hashes[0], hashes[1]);
}

/// 전선 지키기의 경로는 자기가 통제하는 프로빈스만 지난다(§5.4). 가로지르면 가까운 길이 적의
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
    step(&mut engine, &mut state, &[front(1, a, &[at(5, 3, 0)])]);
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

/// 전선에는 자기가 통제하는 접촉 프로빈스만 남는다. 명령이 다른 것을 싣고 와도 거부하지
/// 않고 걸러 낸다(§5.2). 줄의 순서도 상관없다.
#[test]
fn front_keeps_only_contact_provinces() {
    let mut world = halves(6, 2);
    let a = add_army(&mut world, 0, "A");
    add_division(&mut world, 0, 0, Some(a));
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    let given = [at(6, 2, 1), at(6, 1, 0), at(6, 3, 0), at(6, 2, 0)];
    step(&mut engine, &mut state, &[front(1, a, &given)]);
    assert_eq!(front_of(&state, a), [at(6, 2, 0), at(6, 2, 1)]);
}

/// 점령하면 전선이 나아가고, 빼앗기면 물러나며, 옆으로는 번지지 않는다(§5.2).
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
    step(&mut engine, &mut state, &[front(1, a, &line)]);
    idle(&mut engine, &mut state, 30);

    // 사단 2가 (3,0)을 점령한다: (3,0)이 전선에 들고, 이제 접촉이 아닌 (2,0)이 빠진다.
    step(&mut engine, &mut state, &[move_to(1, 2, at(w, 3, 0))]);
    while state.controller(p(at(w, 3, 0))) != Some(faction(1)) {
        idle(&mut engine, &mut state, 1);
    }
    assert_eq!(front_of(&state, a), [at(w, 3, 0), at(w, 2, 1), at(w, 2, 2)]);

    // 진영 2의 사단이 (2,2)를 빼앗는다: (2,2)와 맞닿은 진영 1의 프로빈스 가운데 전선에 없던
    // (1,2)가 든다. (2,1)은 이미 전선에 있다. (1,1)은 (2,2)와 맞닿지 않으므로 들지 않는다.
    step(&mut engine, &mut state, &[move_to(2, 3, at(w, 2, 2))]);
    while state.controller(p(at(w, 2, 2))) != Some(faction(2)) {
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
        &[front(1, a, &line), front(1, b, &line)],
    );
    // (2,1)을 빼앗긴다. 사단이 아직 닿지 않았으므로 비어 있다.
    step(&mut engine, &mut state, &[move_to(2, 3, at(w, 2, 1))]);
    while state.controller(p(at(w, 2, 1))) != Some(faction(2)) {
        idle(&mut engine, &mut state, 1);
    }
    let want = [at(w, 2, 0), at(w, 1, 1), at(w, 2, 2)];
    assert_eq!(front_of(&state, a), want);
    assert_eq!(front_of(&state, b), want);
}

/// 군이 있어도 선을 긋지 않으면 판이 그대로다: 격자의 모든 사단을 진영마다 군 하나에 넣어도
/// 1,500틱의 궤적이 군이 없을 때(docs/m2-plan.md §11의 값)와 같다. 사단에 직접 내린 이동으로
/// 점령해도 전선이 없던 군에 전선이 생기지 않는다(front.rs의 따라가기 1번).
#[test]
fn idle_armies_change_nothing() {
    let mut world = grid(12, 8, 3, 20);
    for f in 0..3 {
        add_army(&mut world, f, "Army");
    }
    for d in &mut world.initial_divisions {
        d.army = Some(ArmyId(u32::from(d.faction.get())));
    }
    let mut script = sim::testkit::Script::new(&world, 7);
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(42);
    let mut trajectory = sim::Encoder::new();
    for _ in 0..1500 {
        let commands = script.commands(&state, 30);
        engine.step(&mut state, &commands);
        for d in &state.divisions {
            trajectory.u32(d.id.0);
            trajectory.u32(d.location.0);
            trajectory.i32(d.org);
            trajectory.i32(d.strength);
            trajectory.bool(d.retreating);
        }
    }
    assert_eq!(
        sim::Hash::of(&trajectory.into_bytes()).to_string(),
        "47547d88c3a8116fc5142dd401208ba34e54ce21485b88da75525bfeb2164f9e"
    );
}

/// 군의 명령을 검증한다(§5.12). 통제자는 보지 않는다.
#[test]
fn operation_orders_are_checked() {
    let mut world = halves(4, 2);
    // 호수 하나.
    world.terrains.push(sim::Terrain {
        key: "lake".to_string(),
        name: "Lake".to_string(),
        move_cost: 0,
        defense_bonus: 0,
        combat_width: 0,
        passable: false,
    });
    world.provinces[at(4, 0, 1)].terrain = sim::TerrainId(1);
    let a = add_army(&mut world, 0, "A");
    let b = add_army(&mut world, 1, "B");
    let mut engine = Engine::new(world);
    let state = engine.initial_state(1);
    let check =
        |engine: &mut Engine, f: u8, order: Order| engine.validate(&state, &command(f, order));
    let line = |ids: &[usize]| ids.iter().copied().map(p).collect::<Vec<_>>();

    // 남의 군과 없는 군은 같은 사유다.
    let set = |army| Order::SetFrontLine {
        army,
        provinces: line(&[1]),
    };
    assert_eq!(
        check(&mut engine, 1, set(b)),
        Err(RejectReason::NotYourArmy)
    );
    assert_eq!(
        check(&mut engine, 1, set(ArmyId(9))),
        Err(RejectReason::NotYourArmy)
    );
    assert_eq!(
        check(&mut engine, 1, set(ArmyId(0))),
        Err(RejectReason::NotYourArmy)
    );
    // 적의 땅도 받는다(적용할 때 걸러진다).
    assert_eq!(check(&mut engine, 1, set(a)), Ok(()));
    let unknown = Order::SetFallbackLine {
        army: a,
        provinces: vec![p(99)],
    };
    assert_eq!(
        check(&mut engine, 1, unknown),
        Err(RejectReason::UnknownProvince)
    );
    let lake = Order::SetFallbackLine {
        army: a,
        provinces: line(&[0, at(4, 0, 1)]),
    };
    assert_eq!(check(&mut engine, 1, lake), Err(RejectReason::InvalidLine));
    // 전선과 물러날 선에는 같은 칸이 두 번 들 수 없다. 공세선은 같은 칸을 되짚어 와도 된다
    // (attack-lines-plan.md §5.3).
    let twice = Order::SetFallbackLine {
        army: a,
        provinces: line(&[0, 1, 0]),
    };
    assert_eq!(check(&mut engine, 1, twice), Err(RejectReason::InvalidLine));
    let back = Order::SetOffensiveLines {
        army: a,
        lines: vec![Stage::line(line(&[2, 3, 2]))],
    };
    assert_eq!(check(&mut engine, 1, back), Ok(()));
    // 공세선의 이웃한 두 칸은 지도에서도 이웃해야 한다.
    let gap = Order::SetOffensiveLines {
        army: a,
        lines: vec![Stage::line(line(&[1, 3]))],
    };
    assert_eq!(check(&mut engine, 1, gap), Err(RejectReason::InvalidLine));
    // 다른 줄끼리는 겹쳐도 된다.
    let stages = Order::SetOffensiveLines {
        army: a,
        lines: vec![Stage::line(line(&[2])), Stage::line(line(&[2, 3]))],
    };
    assert_eq!(check(&mut engine, 1, stages), Ok(()));
    let empty_stage = Order::SetOffensiveLines {
        army: a,
        lines: vec![Stage::line(line(&[2])), Stage::line(vec![])],
    };
    assert_eq!(
        check(&mut engine, 1, empty_stage),
        Err(RejectReason::Malformed)
    );
    let too_many = Order::SetOffensiveLines {
        army: a,
        lines: vec![Stage::line(line(&[2])); 9],
    };
    assert_eq!(
        check(&mut engine, 1, too_many),
        Err(RejectReason::Malformed)
    );
    let long = Order::SetFrontLine {
        army: a,
        provinces: vec![p(1); 257],
    };
    assert_eq!(check(&mut engine, 1, long), Err(RejectReason::Malformed));
    let commander = Order::SetCommander {
        army: a,
        commander: sim::CommanderId::new(1),
    };
    assert_eq!(
        check(&mut engine, 1, commander),
        Err(RejectReason::UnknownCommander)
    );
    let execution = Order::SetExecution {
        army: a,
        executing: Execution::Offensive,
        mode: Mode::Careful,
    };
    assert_eq!(check(&mut engine, 1, execution), Ok(()));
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

// ---- A2: 공세와 물러나기 ----

fn offensive(f: u8, army: ArmyId, lines: &[&[usize]]) -> Command {
    command(
        f,
        Order::SetOffensiveLines {
            army,
            lines: lines
                .iter()
                .map(|line| Stage::line(line.iter().copied().map(p).collect()))
                .collect(),
        },
    )
}

fn execute(f: u8, army: ArmyId, executing: Execution, mode: Mode) -> Command {
    command(
        f,
        Order::SetExecution {
            army,
            executing,
            mode,
        },
    )
}

fn column(width: usize, height: usize, x: usize) -> Vec<usize> {
    (0..height).map(|y| at(width, x, y)).collect()
}

/// 8×3 격자에 진영 1의 군 하나(사단 `n`개, 왼쪽 끝)를 두고, 전선을 x = 3에 긋는다.
fn attacker(n: usize) -> (Engine, State, ArmyId) {
    let mut world = halves(8, 3);
    let a = add_army(&mut world, 0, "A");
    for i in 0..n {
        add_division(&mut world, 0, at(8, 0, i % 3), Some(a));
    }
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(3);
    step(&mut engine, &mut state, &[front(1, a, &column(8, 3, 3))]);
    (engine, state, a)
}

/// 공세를 실행하면 전선과 첫 공세선 사이의 땅을 모두 차지한다(attack-lines-plan.md §5.4). 다
/// 차지하면 그 단계가 목록에서 빠지고, 걸어 둔 다음 단계로 저절로 이어서 간다(제안 11의 대안,
/// 이슈 #29의 총괄 댓글). 마지막 단계를 마치면 전선 지키기로 돌아가고, 전선은 점령을 따라
/// 마지막 선의 자리에 와 있다.
#[test]
fn an_offensive_takes_its_ground_and_goes_on() {
    let (mut engine, mut state, a) = attacker(6);
    idle(&mut engine, &mut state, 40);
    let first = column(8, 3, 5);
    let second = column(8, 3, 6);
    step(
        &mut engine,
        &mut state,
        &[
            offensive(1, a, &[&first, &second]),
            execute(1, a, Execution::Offensive, Mode::Balanced),
        ],
    );
    let mut ticks = 0;
    while army(&state, a).stages.len() == 2 {
        idle(&mut engine, &mut state, 1);
        ticks += 1;
        assert!(ticks < 300, "the first stage never ends");
    }
    // 첫 단계의 구역: 전선(열 3)과 첫 선(열 5) 사이의 띠.
    for x in 4..=5 {
        for &q in &column(8, 3, x) {
            assert_eq!(state.controller(p(q)), Some(faction(1)), "{q}");
        }
    }
    assert_eq!(
        army(&state, a).executing,
        Execution::Offensive,
        "it goes on"
    );
    while army(&state, a).executing == Execution::Offensive {
        idle(&mut engine, &mut state, 1);
        ticks += 1;
        assert!(ticks < 600, "the second stage never ends");
    }
    let now = army(&state, a);
    assert!(now.stages.is_empty());
    assert_eq!(now.area, None);
    for &q in &second {
        assert_eq!(state.controller(p(q)), Some(faction(1)));
    }
    // 구역 밖(열 7)은 차지하지 않는다.
    for &q in &column(8, 3, 7) {
        assert_eq!(state.controller(p(q)), Some(faction(2)));
    }
    assert_eq!(front_of(&state, a), second, "the front came along");
    // 전선 지키기로 돌아가 새 전선에 선다.
    idle(&mut engine, &mut state, 60);
    for d in &state.divisions {
        assert!(d.post.is_some_and(|q| second.contains(&q.index())));
    }
}

/// 공세선이 없는데 공세를 실행하면 곧바로 끝난다.
#[test]
fn an_offensive_without_lines_ends_at_once() {
    let (mut engine, mut state, a) = attacker(2);
    step(
        &mut engine,
        &mut state,
        &[execute(1, a, Execution::Offensive, Mode::Aggressive)],
    );
    assert_eq!(army(&state, a).executing, Execution::Hold);
    assert_eq!(army(&state, a).mode, Mode::Aggressive);
}

/// 문턱(§5.5): 경로가 없는 사단은 조직력과 병력이 실행 방식의 문턱 이상일 때만 새로 출발한다.
/// 신중의 조직력 문턱은 800, 공격적은 400이다.
#[test]
fn a_tired_division_waits_below_the_threshold() {
    for (mode, sets_out) in [(Mode::Careful, false), (Mode::Aggressive, true)] {
        let (mut engine, mut state, a) = attacker(1);
        idle(&mut engine, &mut state, 80);
        assert!(state.divisions[0].path.is_empty(), "it stands at its post");
        state.divisions[0].org = 600;
        let target = column(8, 3, 5);
        step(
            &mut engine,
            &mut state,
            &[
                offensive(1, a, &[&target]),
                execute(1, a, Execution::Offensive, mode),
            ],
        );
        // 지연(4틱)이 끝나고 한 틱. 회복은 틱마다 10이라 아직 800에 닿지 않는다.
        idle(&mut engine, &mut state, 4);
        let d = &state.divisions[0];
        assert!(d.post.is_some(), "{mode:?}: it has a post");
        assert_eq!(!d.path.is_empty(), sets_out, "{mode:?}");
    }
}

/// 명령 전달 지연(§5.8): 바꾼 명령이 적용된 틱부터 `order_delay`(4)틱 동안 군은 하던 일을
/// 계속한다. 틱 1에 적용된 명령에는 지연이 없다.
#[test]
fn orders_wait_out_the_delay() {
    let (mut engine, mut state, a) = attacker(3);
    // 틱 1의 전선 명령은 곧바로 자리와 경로를 주었다.
    assert_eq!(army(&state, a).ready_tick, 0);
    assert!(state.divisions.iter().all(|d| !d.path.is_empty()));
    idle(&mut engine, &mut state, 40);
    let posts_before = posts(&state, a);

    let target = column(8, 3, 5);
    step(
        &mut engine,
        &mut state,
        &[
            offensive(1, a, &[&target]),
            execute(1, a, Execution::Offensive, Mode::Balanced),
        ],
    );
    let applied = state.tick;
    assert_eq!(army(&state, a).ready_tick, applied + 4);
    for _ in 0..3 {
        idle(&mut engine, &mut state, 1);
        assert_eq!(posts(&state, a), posts_before, "tick {}", state.tick);
        assert!(state.divisions.iter().all(|d| d.path.is_empty()));
    }
    idle(&mut engine, &mut state, 1);
    assert_eq!(state.tick, applied + 4);
    assert!(state.divisions.iter().all(|d| !d.path.is_empty()));
    // 구역(열 4~5)의 앞줄, 곧 우리 땅과 맞닿은 열 4를 친다.
    let first_row = column(8, 3, 4);
    for d in &state.divisions {
        assert!(first_row.contains(&d.post.unwrap().index()));
    }

    // 내용이 같은 명령은 아무것도 바꾸지 않고 지연도 걸지 않는다.
    let ready = army(&state, a).ready_tick;
    step(
        &mut engine,
        &mut state,
        &[
            offensive(1, a, &[&target]),
            execute(1, a, Execution::Offensive, Mode::Balanced),
        ],
    );
    assert_eq!(army(&state, a).ready_tick, ready);
}

/// 공세 중에 맨 앞의 공세선을 바꾸면, 지연이 끝난 뒤 땅을 다시 정하고 새 목표로 간다.
#[test]
fn a_new_offensive_line_turns_the_army() {
    let (mut engine, mut state, a) = attacker(3);
    idle(&mut engine, &mut state, 40);
    // 한 칸짜리 선: 첫 칸과 마지막 칸이 같은 적의 해안 칸이라, 땅은 그 칸과 가장 가까운 우리
    // 땅까지의 꼬리다(§5.4).
    let north = [at(8, 6, 0)];
    let south = [at(8, 6, 2)];
    // 정해 두는 땅에는 꼬리가 닿는 우리 칸 (3, y)도 든다. 사단이 칠 자리는 그 가운데 남의 칸이다.
    let row = |y: usize| -> Vec<ProvinceId> { (3..=6).map(|x| p(at(8, x, y))).collect() };
    step(
        &mut engine,
        &mut state,
        &[
            offensive(1, a, &[&north]),
            execute(1, a, Execution::Offensive, Mode::Balanced),
        ],
    );
    idle(&mut engine, &mut state, 10);
    assert_eq!(army(&state, a).area.as_deref(), Some(&row(0)[..]));
    assert!(
        state
            .divisions
            .iter()
            .all(|d| d.post.is_some_and(|q| row(0).contains(&q)))
    );
    step(&mut engine, &mut state, &[offensive(1, a, &[&south])]);
    assert_eq!(army(&state, a).area, None, "the first stage changed");
    idle(&mut engine, &mut state, 4);
    assert_eq!(army(&state, a).area.as_deref(), Some(&row(2)[..]));
    for d in &state.divisions {
        let post = d.post.unwrap();
        assert!(row(2).contains(&post), "{}", d.name);
        assert_eq!(d.path.back().copied(), Some(post), "{}", d.name);
    }
}

/// 물러나기: 전선을 비우고 물러날 선으로 간다(자기 땅만 지나서). 전선 지키기로 돌아가면 다시
/// 전선에 선다.
#[test]
fn falling_back_and_returning() {
    let (mut engine, mut state, a) = attacker(3);
    idle(&mut engine, &mut state, 40);
    let rear = column(8, 3, 1);
    step(
        &mut engine,
        &mut state,
        &[
            command(
                1,
                Order::SetFallbackLine {
                    army: a,
                    provinces: rear.iter().copied().map(p).collect(),
                },
            ),
            execute(1, a, Execution::Fallback, Mode::Balanced),
        ],
    );
    idle(&mut engine, &mut state, 60);
    for d in &state.divisions {
        assert!(rear.contains(&d.location.index()), "{} fell back", d.name);
    }
    assert_eq!(front_of(&state, a), column(8, 3, 3), "the front stays");
    step(
        &mut engine,
        &mut state,
        &[execute(1, a, Execution::Hold, Mode::Balanced)],
    );
    idle(&mut engine, &mut state, 60);
    for d in &state.divisions {
        assert_eq!(d.location.index(), 3 + 8 * (d.location.index() / 8));
    }
}

/// 검증은 통제자를 보지 않는다(§5.12). 접수할 때 적의 것이던 프로빈스가 든 전선과, 적용하기
/// 직전에 주인이 바뀐 프로빈스가 든 명령도 거부되지 않는다. 걸러지는 것은 적용한 뒤다.
#[test]
fn orders_survive_a_change_of_owner() {
    let (mut engine, mut state, a) = attacker(1);
    let line = [at(8, 3, 0), at(8, 4, 0)];
    let order = front(1, a, &line);
    assert_eq!(engine.validate(&state, &order), Ok(()));
    // 접수한 뒤 적용하기 전에 (4,0)의 주인이 바뀐다.
    state.provinces[at(8, 4, 0)].controller = Some(faction(1));
    step(&mut engine, &mut state, &[order]);
    assert_eq!(front_of(&state, a), [at(8, 4, 0)]);
    let back = command(
        1,
        Order::SetFallbackLine {
            army: a,
            provinces: vec![p(at(8, 6, 1))],
        },
    );
    assert_eq!(engine.validate(&state, &back), Ok(()));
}

/// 실행 방식(§5.5): 같은 공세를 신중과 공격적으로 치면 손실과 속도가 다르다. 공격적은 덜
/// 회복하고도 다시 출발하므로 더 자주 친다(공격을 새로 시작하는 횟수가 많다). 신중은 드물게
/// 세게 친다.
#[test]
fn careful_and_aggressive_differ() {
    let run = |mode: Mode| {
        let mut world = halves(8, 1);
        let a = add_army(&mut world, 0, "A");
        for _ in 0..2 {
            add_division(&mut world, 0, at(8, 2, 0), Some(a));
        }
        for _ in 0..3 {
            add_division(&mut world, 1, at(8, 4, 0), None);
        }
        let mut engine = Engine::new(world);
        let mut state = engine.initial_state(9);
        step(
            &mut engine,
            &mut state,
            &[
                front(1, a, &[at(8, 3, 0)]),
                offensive(1, a, &[&[at(8, 4, 0)]]),
                execute(1, a, Execution::Offensive, mode),
            ],
        );
        let mut attacking = 0;
        let mut before: Vec<bool> = vec![false; 2];
        for _ in 0..400 {
            idle(&mut engine, &mut state, 1);
            let now: Vec<bool> = (1..=2)
                .map(|id| {
                    state
                        .division(sim::DivisionId(id))
                        .is_some_and(|d| d.attack_role.is_some())
                })
                .collect();
            attacking += now.iter().zip(&before).filter(|(n, b)| **n && !**b).count();
            before = now;
        }
        let strength: i32 = state
            .divisions
            .iter()
            .filter(|d| d.army == Some(a))
            .map(|d| d.strength)
            .sum();
        (attacking, strength)
    };
    let (careful_ticks, careful_strength) = run(Mode::Careful);
    let (aggressive_ticks, aggressive_strength) = run(Mode::Aggressive);
    assert!(
        aggressive_ticks > careful_ticks,
        "attacks started: aggressive {aggressive_ticks}, careful {careful_ticks}"
    );
    assert!(
        aggressive_strength < careful_strength,
        "strength left: aggressive {aggressive_strength}, careful {careful_strength}"
    );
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
/// 사단 1이 프로빈스 1을 공격하는 첫 틱에 서로 깎은 조직력을 돌려준다:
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
    step(
        &mut engine,
        &mut state,
        &[
            seat(1, a, a_commander),
            seat(2, b, b_commander),
            move_to(1, 1, 1),
        ],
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

/// 전선과 공세선이 있고 전선 지키기인 군 하나. 사단 둘이 전선의 자리에 설 때까지 돌린다.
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
            front(1, a, &[at(6, 2, 0)]),
            offensive(1, a, &[&[at(6, 4, 0)]]),
        ],
    );
    while state.divisions[0].location != p(at(6, 2, 0)) {
        assert_eq!(state.divisions[0].planning, 0, "no planning on the way");
        idle(&mut engine, &mut state, 1);
    }
    (engine, state, a)
}

/// 자리에서 가만히 있을 때만 오르고(하루 30‰이라 틱마다 1/24‰ 단위로 30), 상한
/// (250‰ × 24)에서 멈춘다. 선을 고쳐도 깎이지 않는다. 공세에서 움직이면 틱마다 15씩 준다.
#[test]
fn planning_builds_up_while_waiting() {
    let (mut engine, mut state, a) = waiting(None);
    // 도착한 틱에는 아직 경로가 있었다. 그다음 틱부터 오른다.
    let start = state.divisions[0].planning;
    idle(&mut engine, &mut state, 10);
    assert_eq!(state.divisions[0].planning - start, 300);
    idle(&mut engine, &mut state, 300);
    assert_eq!(state.divisions[0].planning, 250 * 24);
    // 공세선을 고쳐도 그대로다.
    step(
        &mut engine,
        &mut state,
        &[offensive(1, a, &[&[at(6, 5, 0)]])],
    );
    assert_eq!(state.divisions[0].planning, 250 * 24);
    // 공세를 실행하면 지연(4틱) 뒤 움직이며 준다.
    step(
        &mut engine,
        &mut state,
        &[execute(1, a, Execution::Offensive, Mode::Balanced)],
    );
    idle(&mut engine, &mut state, 4);
    let moving = state.divisions[0].planning;
    assert!(!state.divisions[0].path.is_empty());
    idle(&mut engine, &mut state, 5);
    assert_eq!(moving - state.divisions[0].planning, 75);
}

/// 공세선이 없으면 쌓이지 않는다.
#[test]
fn no_planning_without_an_offensive_line() {
    let (mut engine, mut state, a) = waiting(None);
    step(&mut engine, &mut state, &[offensive(1, a, &[])]);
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

/// `bold`의 문턱 보정(−100‰): 신중(조직력 800)의 문턱이 700이 된다. `steady`(+100‰)는 900.
#[test]
fn commanders_move_the_threshold() {
    for (commander, sets_out) in [(None, false), (Some(BOLD), true), (Some(STEADY), false)] {
        let (mut engine, mut state, a) = waiting(commander);
        idle(&mut engine, &mut state, 5);
        state.divisions[0].org = 750;
        step(
            &mut engine,
            &mut state,
            &[execute(1, a, Execution::Offensive, Mode::Careful)],
        );
        idle(&mut engine, &mut state, 4);
        assert_eq!(
            !state.divisions[0].path.is_empty(),
            sets_out,
            "{commander:?}"
        );
    }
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

/// 빼앗기면 빼앗긴 칸의 바로 이웃까지만 넓어진다. 국경을 따라 그 너머로는 번지지 않는다.
#[test]
fn a_lost_province_widens_the_front_to_its_neighbours_only() {
    let w = 6;
    let mut world = halves(w, 5);
    let a = add_army(&mut world, 0, "A");
    add_division(&mut world, 0, at(w, 0, 0), Some(a));
    add_division(&mut world, 1, at(w, 3, 2), None);
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    step(&mut engine, &mut state, &[front(1, a, &[at(w, 2, 2)])]);
    assert_eq!(front_of(&state, a), [at(w, 2, 2)]);
    step(&mut engine, &mut state, &[move_to(2, 2, at(w, 2, 2))]);
    while state.controller(p(at(w, 2, 2))) != Some(faction(2)) {
        idle(&mut engine, &mut state, 1);
    }
    // (2,2)의 이웃 가운데 진영 1의 것: (2,1), (1,2), (2,3). (2,0)과 (2,4)는 들지 않는다.
    assert_eq!(front_of(&state, a), [at(w, 2, 1), at(w, 1, 2), at(w, 2, 3)]);
}

/// 전선 없이 공세선만 주고 공세를 실행한 군도, 공세가 끝나면 전선이 점령한 곳에 와 있고
/// 사단이 그 위에 선다(§5.4). 쉬고 있는 군과 달리 공세 중인 군은 점령한 곳을 전선에 넣는다.
#[test]
fn an_offensive_without_a_front_leaves_one_where_it_ended() {
    let mut world = halves(8, 3);
    let a = add_army(&mut world, 0, "A");
    for y in 0..3 {
        add_division(&mut world, 0, at(8, 3, y), Some(a));
    }
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(3);
    let target = column(8, 3, 4);
    step(
        &mut engine,
        &mut state,
        &[
            offensive(1, a, &[&target]),
            execute(1, a, Execution::Offensive, Mode::Balanced),
        ],
    );
    let mut ticks = 0;
    while army(&state, a).executing == Execution::Offensive {
        idle(&mut engine, &mut state, 1);
        ticks += 1;
        assert!(ticks < 200, "the offensive never ends");
    }
    assert_eq!(front_of(&state, a), target);
    idle(&mut engine, &mut state, 2);
    for d in &state.divisions {
        assert!(
            d.post.is_some_and(|q| target.contains(&q.index())),
            "{}",
            d.name
        );
    }
}
