//! `State::check`: 파일에서 읽은 상태가 세계에 맞지 않으면 엔진에 넘기기 전에 거부한다.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

use sim::testkit::{Script, grid};
use sim::{
    DivisionId, Engine, FactionId, Front, FrontKind, InvalidState, ProvinceId, State, Task,
    UnitTypeId, Wait,
};

/// 격자에서 몇 틱을 돌려, 경로를 가진 사단이 있는 상태를 만든다.
fn running_state() -> (Engine, State) {
    let world = grid(12, 8, 3, 20);
    let mut script = Script::new(&world, 7);
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(42);
    for _ in 0..30 {
        let commands = script.commands(&state, 100);
        engine.step(&mut state, &commands);
    }
    (engine, state)
}

#[test]
fn a_state_the_engine_made_passes() {
    let (engine, state) = running_state();
    assert!(state.divisions.iter().any(|d| !d.path.is_empty()));
    assert_eq!(state.check(engine.world()), Ok(()));
}

#[test]
fn values_outside_the_world_are_refused() {
    let (engine, state) = running_state();
    let world = engine.world();
    let moving = state
        .divisions
        .iter()
        .position(|d| d.path.len() >= 2)
        .expect("30틱이면 경로가 둘 이상 남은 사단이 있다");
    // (기대하는 오류, 상태를 망가뜨리는 함수). 함수는 경로가 둘 이상인 사단의 칸 번호를 받는다.
    type Spoil = fn(&mut State, usize);
    let cases: Vec<(&str, Spoil)> = vec![
        ("province count", |s, _| {
            s.provinces.pop();
        }),
        ("province controller", |s, _| {
            s.provinces[0].controller = FactionId::new(9);
        }),
        ("division numbers", |s, _| s.divisions.swap(0, 1)),
        ("division numbers", |s, _| s.next_division_id = 1),
        ("division numbers", |s, _| s.divisions[0].id = DivisionId(0)),
        ("division faction", |s, _| {
            s.divisions[0].faction = FactionId::new(4).unwrap();
        }),
        ("division unit type", |s, _| {
            s.divisions[0].unit_type = UnitTypeId(1);
        }),
        ("division location", |s, _| {
            s.divisions[0].location = ProvinceId(96);
        }),
        ("division strength", |s, _| s.divisions[0].strength = 0),
        // 보병의 최대 병력은 10,000이다.
        ("division strength", |s, _| s.divisions[0].strength = 10_001),
        ("faction count", |s, _| {
            s.factions.pop();
        }),
        ("faction reserve", |s, _| s.factions[0].reserve = -1),
        ("division path", |s, i| {
            s.divisions[i].path[1] = ProvinceId(1000)
        }),
        // 이웃이 아닌 곳으로 건너뛰는 경로.
        ("division path", |s, i| {
            s.divisions[i].path.remove(0);
            s.divisions[i].path.remove(0);
            let far = ProvinceId((s.divisions[i].location.0 + 48) % 96);
            s.divisions[i].path.push_front(far);
        }),
    ];
    for (what, spoil) in cases {
        let mut bad = state.clone();
        spoil(&mut bad, moving);
        assert_eq!(bad.check(world), Err(InvalidState(what)), "{what}");
    }
}

#[test]
fn broken_army_plans_are_refused() {
    let mut world = grid(4, 2, 2, 1);
    sim::testkit::add_army(&mut world, 0, "A");
    let mut good = Engine::new(world.clone()).initial_state(1);
    good.armies[0].front = Some(Front::new(
        FrontKind::Tracking,
        &[ProvinceId(1), ProvinceId(5)],
    ));
    assert_eq!(good.check(&world), Ok(()));
    let broken: &[fn(&mut sim::Army)] = &[
        |a| a.front.as_mut().unwrap().original.clear(),
        |a| a.front.as_mut().unwrap().original.reverse(),
        |a| a.front.as_mut().unwrap().current = vec![ProvinceId(2), ProvinceId(1)],
        |a| a.front.as_mut().unwrap().current = vec![ProvinceId(1), ProvinceId(1)],
        |a| a.front.as_mut().unwrap().current = vec![ProvinceId(8)],
        |a| {
            let front = a.front.as_mut().unwrap();
            front.kind = FrontKind::Fixed;
            front.current.pop();
        },
        |a| a.queue = vec![Task::Occupy(vec![])],
        |a| a.queue = vec![Task::Occupy(vec![ProvinceId(1), ProvinceId(1)])],
        |a| a.queue = vec![Task::Occupy(vec![ProvinceId(3), ProvinceId(2)])],
        |a| a.queue = vec![Task::Occupy(vec![ProvinceId(99)])],
        |a| a.queue = vec![Task::Rally(ProvinceId(99))],
        |a| a.queue = vec![Task::Rally(ProvinceId(0)); 5],
        |a| a.running = true,
        |a| a.wait = Some(Wait::Start),
        |a| a.wait = Some(Wait::FrontLost),
        |a| a.wait = Some(Wait::CutOff),
    ];
    for (k, breaking) in broken.iter().enumerate() {
        let mut state = good.clone();
        breaking(&mut state.armies[0]);
        assert!(state.check(&world).is_err(), "case {k}");
    }
    for provinces in [vec![], vec![0, 1, 0], vec![1, 4], vec![8]] {
        good.armies[0].queue = vec![Task::Front {
            kind: FrontKind::Fixed,
            provinces: provinces.into_iter().map(ProvinceId).collect(),
        }];
        assert_eq!(good.check(&world), Err(InvalidState("army task")));
    }
}

/// 집결지를 잃고 담당 전선이 사라져도 뒤의 작업까지 모두 그대로 남겨야 한다.
#[test]
fn blocked_tasks_and_a_lost_front_can_be_loaded() {
    let mut world = grid(4, 2, 2, 1);
    sim::testkit::add_army(&mut world, 0, "A");
    let mut state = Engine::new(world.clone()).initial_state(1);
    let p = ProvinceId;
    let army = &mut state.armies[0];
    army.front = Some(Front {
        kind: FrontKind::Tracking,
        original: vec![p(2), p(6)],
        current: vec![],
    });
    army.running = true;
    army.wait = Some(Wait::NoPath);
    army.queue = vec![
        Task::Rally(p(2)),
        Task::Front {
            kind: FrontKind::Fixed,
            provinces: vec![p(6), p(2), p(3)],
        },
        Task::Occupy(vec![p(0), p(7)]),
        Task::Rally(p(0)),
    ];
    let restored = State::decode(&state.to_bytes()).unwrap();
    assert_eq!(restored.check(&world), Ok(()));
    assert_eq!(restored, state);
    world.rules.operations.max_queued = 2;
    assert_eq!(restored.check(&world), Err(InvalidState("army queue")));
}

/// 연필의 길이 한도는 점령 대상이나 추적 전선이 뻗은 범위를 제한하지 않는다.
#[test]
fn only_drawn_lines_have_the_pencil_limit() {
    let mut world = grid(sim::MAX_LINE + 1, 1, 2, 1);
    sim::testkit::add_army(&mut world, 0, "A");
    let mut state = Engine::new(world.clone()).initial_state(1);
    let cells: Vec<_> = (0..=sim::MAX_LINE).map(ProvinceId::from_index).collect();
    state.armies[0].front = Some(Front {
        kind: FrontKind::Tracking,
        original: vec![ProvinceId(0)],
        current: cells.clone(),
    });
    state.armies[0].queue = vec![Task::Occupy(cells.clone())];
    assert_eq!(state.check(&world), Ok(()));
    state.armies[0].queue = vec![Task::Front {
        kind: FrontKind::Tracking,
        provinces: cells,
    }];
    assert_eq!(state.check(&world), Err(InvalidState("army task")));
}
