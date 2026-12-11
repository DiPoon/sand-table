//! 작전 계층의 규칙(operations-plan.md §5)을 하나씩 확인한다. 단계마다의 확인은 같은 문서 §7의
//! A1~A3이다.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

use sim::testkit::{add_army, add_division, edge, empty_world, grid, province};
use sim::{
    ArmyId, Command, Engine, Execution, FactionId, Mode, Order, ProvinceId, RejectReason, State,
    World,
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
    let twice = Order::SetOffensiveLines {
        army: a,
        lines: vec![line(&[2, 3, 2])],
    };
    assert_eq!(check(&mut engine, 1, twice), Err(RejectReason::InvalidLine));
    // 다른 줄끼리는 겹쳐도 된다.
    let stages = Order::SetOffensiveLines {
        army: a,
        lines: vec![line(&[2]), line(&[2, 3])],
    };
    assert_eq!(check(&mut engine, 1, stages), Ok(()));
    let empty_stage = Order::SetOffensiveLines {
        army: a,
        lines: vec![line(&[2]), vec![]],
    };
    assert_eq!(
        check(&mut engine, 1, empty_stage),
        Err(RejectReason::Malformed)
    );
    let too_many = Order::SetOffensiveLines {
        army: a,
        lines: vec![line(&[2]); 9],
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
