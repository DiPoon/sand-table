//! `State::check`: 파일에서 읽은 상태가 세계에 맞지 않으면 엔진에 넘기기 전에 거부한다.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

use sim::testkit::{Script, grid};
use sim::{
    Claimant, DivisionId, Engine, FactionId, InvalidState, Job, Mission, ProvinceId, State,
    UnitTypeId, Wait, Work,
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
        // 처음 사단은 60개다. 그 뒤의 번호는 그 진영이 만든 만큼만 있다.
        ("division numbers", |s, _| {
            s.divisions.last_mut().unwrap().id = DivisionId(61);
        }),
        ("division numbers", |s, _| {
            s.factions[0].raised[0] = 1; // 진영 1의 첫 자리는 61이고, 마지막 사단은 진영 3의 것이다
            s.divisions.last_mut().unwrap().id = DivisionId(61);
        }),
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
        ("division ledger", |s, _| s.divisions[0].received = -1),
        // 보병의 최대 병력은 10,000이다.
        ("division strength", |s, _| s.divisions[0].strength = 10_001),
        ("faction count", |s, _| {
            s.factions.pop();
        }),
        ("faction ledger", |s, _| s.factions[0].gathered = -1),
        // 사단이 남아 있다.
        ("defeated faction", |s, _| {
            s.factions[0].defeat = Some(sim::Defeat::Surrendered);
        }),
        ("defeated faction", |s, _| {
            s.divisions.retain(|d| d.faction.get() != 1);
            s.factions[0].order = vec![Claimant::Fighting];
            s.factions[0].defeat = Some(sim::Defeat::NoLand);
        }),
        // 표에 없는 레벨: 생산 시설은 10까지, 허브와 철도는 5까지다.
        ("facility level", |s, _| s.provinces[0].factory = 11),
        ("facility level", |s, _| s.provinces[0].hub = 6),
        // 레벨 1의 허브를 2로 넓히는 데 3,000이 든다. 다 쌓였으면 이미 레벨 2다.
        ("construction progress", |s, _| {
            s.provinces[0].hub_work = 3_000_000
        }),
        ("construction progress", |s, _| {
            s.provinces[0].factory_work = -1
        }),
        ("construction progress", |s, _| {
            s.provinces[0].factory = 10;
            s.provinces[0].factory_work = 1;
        }),
        ("faction ledger", |s, _| s.factions[0].raised.clear()),
        ("work numbers", |s, _| add_work(s, 0, factory(0, 9))),
        ("work numbers", |s, _| {
            s.factions[0].last_work = 1;
            add_work(s, 2, factory(0, 9));
        }),
        ("work", |s, _| plan(s, factory(0, 1))), // 이미 레벨 1이다
        ("work", |s, _| plan(s, factory(0, 11))),
        ("work", |s, _| plan(s, factory(11, 9))), // 남의 칸
        ("work", |s, _| plan(s, factory(96, 9))),
        ("work", |s, _| plan(s, rail(1, 0, 3))),
        ("work", |s, _| plan(s, rail(0, 2, 3))),
        ("work", |s, _| plan(s, raise(1, 0, None, 0))), // 허브가 없다
        ("work", |s, _| plan(s, raise(0, 1, None, 0))),
        ("work", |s, _| plan(s, raise(0, 0, Some(1), 0))),
        ("work", |s, _| plan(s, raise(0, 0, None, 13_000_000))),
        ("order of claimants", |s, _| {
            s.factions[0].order = vec![Claimant::Fighting]
        }),
        ("order of claimants", |s, _| {
            s.factions[0].order = Claimant::AUTOMATIC.to_vec();
        }),
        ("order of claimants", |s, _| {
            s.factions[0].order = Claimant::AUTOMATIC.to_vec();
            s.factions[0].order.push(Claimant::Hubs);
        }),
        // 허브가 없는 칸에는 쌓을 수 없다. 레벨 1의 허브에는 3,000까지 쌓는다.
        ("hub stock or load", |s, _| s.provinces[1].stock = 1),
        ("hub stock or load", |s, _| s.provinces[0].stock = 3_000_001),
        ("hub stock or load", |s, _| s.provinces[0].load = -1),
        ("rail order", |s, _| s.rails.swap(0, 1)),
        ("rail order", |s, _| s.rails[1] = s.rails[0].clone()),
        ("rail", |s, _| s.rails[0].level = 0),
        ("rail", |s, _| s.rails[0].level = 6),
        ("rail", |s, _| s.rails[0].flow = 1_000_000),
        ("rail", |s, _| {
            s.rails.last_mut().unwrap().b = ProvinceId(96)
        }),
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

fn factory(at: u32, level: u8) -> Job {
    let at = ProvinceId(at);
    Job::Factory { at, level }
}

fn rail(a: u32, b: u32, level: u8) -> Job {
    let (a, b) = (ProvinceId(a), ProvinceId(b));
    Job::Rail { a, b, level }
}

fn raise(at: u32, unit_type: u16, army: Option<u32>, progress: i64) -> Job {
    Job::Raise {
        at: ProvinceId(at),
        unit_type: UnitTypeId(unit_type),
        army: army.map(sim::ArmyId),
        progress,
    }
}

fn add_work(state: &mut State, id: u32, job: Job) {
    state.factions[0].works.push(Work {
        id: sim::WorkId(id),
        job,
        paused: false,
        received: 0,
        shortage: None,
    });
}

/// 번호는 맞는 일.
fn plan(state: &mut State, job: Job) {
    state.factions[0].last_work = 1;
    add_work(state, 1, job);
}

/// 위에서 거부한 것과 같은 모양의, 맞는 일과 차례는 통과한다.
#[test]
fn sound_works_pass() {
    let world = grid(12, 8, 3, 20);
    let mut state = Engine::new(world.clone()).initial_state(1);
    for job in [factory(0, 10), rail(0, 1, 3), raise(0, 0, None, 12_999_000)] {
        state.factions[0].works.clear();
        plan(&mut state, job);
        assert_eq!(state.check(&world), Ok(()));
    }
    state.factions[0].order = Claimant::AUTOMATIC.to_vec();
    state.factions[0]
        .order
        .insert(0, Claimant::Work(sim::WorkId(1)));
    state.factions[0].order.swap(1, 6);
    assert_eq!(state.check(&world), Ok(()));
}

#[test]
fn broken_army_plans_are_refused() {
    let mut world = grid(4, 2, 2, 1);
    sim::testkit::add_army(&mut world, 0, "A");
    let mut good = Engine::new(world.clone()).initial_state(1);
    let p = ProvinceId;
    let front = Mission::Front(vec![(p(1), p(2)), (p(5), p(6))]);
    good.armies[0].queue = vec![
        front.clone(),
        Mission::Breached,
        Mission::Occupy(vec![p(0), p(3)]),
    ];
    good.armies[0].last_order_id = 5;
    good.armies[0].order_ids = vec![1, 3, 4];
    good.armies[0].wait = Some(Wait::Paused);
    assert_eq!(good.check(&world), Ok(()));
    for bad in [
        vec![],
        vec![0, 1, 2],
        vec![1, 2, 2],
        vec![1, 3, 2],
        vec![1, 4, 6],
    ] {
        let mut state = good.clone();
        state.armies[0].order_ids = bad;
        assert_eq!(state.check(&world), Err(InvalidState("army order IDs")));
    }
    for broken in [
        vec![Mission::Front(vec![(p(1), p(7))])],
        vec![Mission::Front(vec![(p(2), p(1))])],
        vec![Mission::Pocket(vec![p(9)])],
        vec![Mission::Mainland(vec![p(2), p(2)])],
        vec![Mission::Occupy(vec![])],
        vec![Mission::Occupy(vec![p(3)]), front.clone()],
        vec![
            Mission::Sweep {
                territory: vec![p(1)],
                targets: vec![],
            },
            front.clone(),
        ],
        vec![front; 5],
    ] {
        let mut state = good.clone();
        state.armies[0].order_ids = (1..=u64::try_from(broken.len()).unwrap()).collect();
        state.armies[0].queue = broken;
        assert!(state.check(&world).is_err());
    }
    let mut state = good.clone();
    state.armies[0].parent = Some(sim::ArmyId(1));
    assert!(state.check(&world).is_err());
    state = good.clone();
    state.armies[0].sectors.push((p(0), sim::ArmyId(1)));
    assert!(state.check(&world).is_err());
    good.armies[0].running = true;
    assert!(good.check(&world).is_err());
}
