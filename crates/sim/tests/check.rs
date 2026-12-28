//! `State::check`: 파일에서 읽은 상태가 세계에 맞지 않으면 엔진에 넘기기 전에 거부한다.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

use sim::testkit::{Script, add_army, add_division, flood, grid, warship};
use sim::{
    ArmyId, Command, CommanderId, Defeat, DefeatCause, DivisionId, Engine, FactionId, InvalidState,
    Job, Loss, Membership, Order, ProvinceId, Send, SendId, State, Structure, UnitTypeId, Work,
};

/// 격자에서 몇 틱을 돌려, 경로를 가진 사단이 있는 상태를 만든다.
fn running_state() -> (Engine, State) {
    let world = grid(12, 8, 3, 20);
    let mut script = Script::new(&world, 7);
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(42);
    for _ in 0..30 {
        let commands = script.commands(engine.world(), &state, 100);
        engine.step(&mut state, &commands);
    }
    (engine, state)
}

/// 진 진영의 기록.
fn fell(heir: Option<u8>, left: u32) -> Defeat {
    Defeat {
        cause: DefeatCause::Surrendered,
        heir: heir.and_then(FactionId::new),
        left,
    }
}

/// 첫 진영의 땅을 주인 없는 땅으로 만든다.
fn give_up_land(state: &mut State) {
    for p in &mut state.provinces {
        p.controller = p.controller.filter(|f| f.get() != 1);
    }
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
        ("faction ledger", |s, _| s.factions[0].made = -1),
        // 사단이 남아 있다.
        ("send numbers", |s, _| {
            // 진 진영에는 걸린 것이 없다.
            s.factions[0].defeat = Some(fell(None, 0));
            s.divisions
                .retain(|d| d.faction != FactionId::from_index(0));
            give_up_land(s);
            ship(s, 1, &[0, 1], 1);
        }),
        ("defeated faction", |s, _| {
            s.factions[0].defeat = Some(fell(None, 0));
            give_up_land(s);
        }),
        ("defeated faction", |s, _| {
            s.divisions.retain(|d| d.faction.get() != 1);
            s.factions[0].last_work = 1;
            add_work(s, 1, factory(0, 9));
            s.factions[0].defeat = Some(fell(None, 0));
            give_up_land(s);
        }),
        // 땅이 남아 있다.
        ("defeated faction", |s, _| {
            s.divisions.retain(|d| d.faction.get() != 1);
            s.factions[0].defeat = Some(fell(None, 0));
        }),
        // 땅을 받은 진영: 없는 진영, 자기 자신, 받은 땅이 없는 진영.
        ("defeat", |s, _| {
            s.factions[0].defeat = Some(fell(Some(4), 1));
        }),
        ("defeat", |s, _| {
            s.factions[0].defeat = Some(fell(Some(1), 1));
        }),
        ("defeat", |s, _| {
            s.factions[0].defeat = Some(fell(Some(2), 0));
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
        ("work", |s, _| {
            plan(s, raze(Structure::Factory(ProvinceId(1)), 0))
        }), // 시설이 없다
        ("work", |s, _| {
            plan(s, raze(Structure::Factory(ProvinceId(0)), 24))
        }),
        ("work", |s, _| {
            plan(s, raze(Structure::Hub(ProvinceId(1)), 0))
        }),
        ("work", |s, _| {
            let rail = Structure::Rail(ProvinceId(0), ProvinceId(2));
            plan(s, raze(rail, 0));
        }),
        // 보통 칸에는 500, 레벨 1의 허브에는 3,000까지 쌓는다.
        ("stock", |s, _| s.provinces[1].stock = 500_001),
        ("stock", |s, _| s.provinces[0].stock = 3_000_001),
        ("stock", |s, _| s.provinces[0].stock = -1),
        ("faction count", |s, _| s.sends.clear()),
        ("send numbers", |s, _| ship(s, 0, &[0, 1], 1)),
        ("send numbers", |s, _| {
            ship(s, 1, &[0, 1], 1);
            s.sends[0].last = 0;
        }),
        ("send numbers", |s, _| {
            for id in 1..=1001 {
                ship(s, id, &[0, 1], 1);
            }
        }),
        ("send", |s, _| {
            ship(s, 1, &[0, 1], 1);
            s.sends[0].list[0].moved = -1;
        }),
        ("send", |s, _| {
            ship(s, 1, &[0, 1], 1);
            s.sends[0].list[0].moved = 20_000_001;
        }),
        ("work", |s, _| {
            // 한 시설을 둘이 철거한다.
            s.factions[0].last_work = 2;
            add_work(s, 1, raze(Structure::Factory(ProvinceId(0)), 23));
            add_work(s, 2, raze(Structure::Factory(ProvinceId(0)), 23));
        }),
        ("send", |s, _| ship(s, 1, &[0], 1)),
        ("send", |s, _| ship(s, 1, &[0, 2], 1)),
        ("send", |s, _| ship(s, 1, &[0, 1, 0], 1)),
        ("send", |s, _| ship(s, 1, &[0, 960], 1)),
        ("send", |s, _| ship(s, 1, &[0, 1], -1)),
        ("send", |s, _| ship(s, 1, &[0, 1], 20_000_001)),
        ("rail order", |s, _| s.rails.swap(0, 1)),
        ("rail order", |s, _| s.rails[1] = s.rails[0].clone()),
        ("rail", |s, _| s.rails[0].level = 0),
        ("rail", |s, _| s.rails[0].level = 6),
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
        by: None,
        touched: false,
        hold: sim::Hold::None,
        received: 0,
    });
}

fn raze(what: Structure, ticks: i64) -> Job {
    Job::Demolish { what, ticks }
}

/// 바다에 관한 것도 맞지 않으면 거부한다. 칸 0은 항구, 1과 2는 바다, 3은 다른 진영의 땅이다. 1번은 군함, 2번은 사단이다.
#[test]
fn what_cannot_be_at_sea_is_refused() {
    let mut world = grid(4, 1, 2, 0);
    world.unit_types.push(warship());
    for (at, side) in [Some(0), None, None, Some(1)].into_iter().enumerate() {
        world.initial_control[at] = side.map(FactionId::from_index);
        world.provinces[at].hub = u8::from(at == 0);
        world.provinces[at].factory = u8::from(side.is_some());
    }
    flood(&mut world, 1, &[0]);
    flood(&mut world, 2, &[1, 3]);
    add_army(&mut world, 0, "A");
    add_division(&mut world, 0, 1, None);
    world.initial_divisions[0].unit_type = UnitTypeId(1);
    add_division(&mut world, 0, 0, None);
    let sound = Engine::new(world.clone()).initial_state(1);
    let loss = |at, amount| Loss {
        at: ProvinceId(at),
        amount,
    };
    type Spoil<'a> = &'a dyn Fn(&mut State);
    let cases: [(&str, Spoil); 22] = [
        ("", &|s| s.divisions[0].path.push_back(ProvinceId(2))),
        ("", &|s| s.divisions[0].raided = true),
        ("", &|s| s.factions[0].sunk = vec![loss(1, 5), loss(2, 5)]),
        ("", &|s| plan(s, raise(0, 1, None, 0))),
        ("", &|s| {
            ship(s, 1, &[0, 1, 2, 3], 5);
            (s.sends[0].list[0].moved, s.sends[0].list[0].lost) = (3, 3);
        }),
        ("warship", &|s| s.divisions[0].army = Some(ArmyId(0))),
        ("warship", &|s| s.divisions[0].location = ProvinceId(0)),
        ("warship", &|s| {
            s.divisions[0].path.push_back(ProvinceId(0));
        }),
        ("raider", &|s| s.divisions[1].raided = true),
        ("sea province", &|s| s.provinces[1].in_battle = true),
        ("sea province", &|s| s.provinces[1].hub_work = 1),
        ("losses at sea", &|s| s.factions[0].sunk = vec![loss(0, 5)]),
        ("losses at sea", &|s| s.factions[0].sunk = vec![loss(9, 5)]),
        ("losses at sea", &|s| s.factions[0].sunk = vec![loss(1, 0)]),
        ("losses at sea", &|s| {
            s.factions[0].sunk = vec![loss(2, 5), loss(1, 5)];
        }),
        ("send", &|s| {
            ship(s, 1, &[0, 1, 2, 3], 5);
            (s.sends[0].list[0].moved, s.sends[0].list[0].lost) = (3, 4);
        }),
        ("send", &|s| ship(s, 1, &[0, 1], 5)),
        ("work", &|s| plan(s, raise(0, 1, Some(0), 0))),
        ("sea province", &|s| {
            s.provinces[1].controller = Some(FactionId::from_index(0));
        }),
        ("sea province", &|s| s.provinces[1].stock = 1),
        ("sea province", &|s| s.provinces[1].hub = 1),
        ("sea province", &|s| s.provinces[1].factory = 1),
    ];
    for (nth, (want, spoil)) in cases.into_iter().enumerate() {
        let mut state = sound.clone();
        spoil(&mut state);
        let error = state.check(&world).err().map_or("", |e| e.0);
        assert_eq!(error, want, "{nth}");
    }
    // 다른 바다로 나갈 수 없는 바다의 허브는 항구가 아니다.
    let mut closed = world.clone();
    closed.provinces[1].lanes.retain(|l| l.to != ProvinceId(2));
    closed.provinces[2].lanes.retain(|l| l.to != ProvinceId(1));
    let mut state = sound;
    plan(&mut state, raise(0, 1, None, 0));
    assert_eq!(state.check(&closed), Err(InvalidState("work")));
}

/// 진영 1의 보내기 하나.
fn ship(state: &mut State, id: u32, path: &[u32], left: i64) {
    state.sends[0].last = id;
    state.sends[0].list.push(Send {
        id: SendId(id),
        path: path.iter().map(|&p| ProvinceId(p)).collect(),
        left,
        moved: 0,
        lost: 0,
    });
}

/// 번호는 맞는 일.
fn plan(state: &mut State, job: Job) {
    state.factions[0].last_work = 1;
    add_work(state, 1, job);
}

/// 위에서 거부한 것과 같은 모양의, 맞는 일과 보내기는 통과한다.
#[test]
fn sound_works_pass() {
    let world = grid(12, 8, 3, 20);
    let mut state = Engine::new(world.clone()).initial_state(1);
    let razing = raze(Structure::Rail(ProvinceId(0), ProvinceId(1)), 23);
    for job in [
        factory(0, 10),
        rail(0, 1, 3),
        raise(0, 0, None, 12_999_000),
        razing,
    ] {
        state.factions[0].works.clear();
        plan(&mut state, job);
        assert_eq!(state.check(&world), Ok(()));
    }
    ship(&mut state, 1, &[0, 1, 2], 0); // 다 옮긴 것은 다음 틱까지 남는다
    ship(&mut state, 2, &[95, 94], 20_000_000); // 남의 칸이어도 된다
    assert_eq!(state.check(&world), Ok(()));
}

#[test]
fn broken_corps_are_refused() {
    let mut world = grid(4, 2, 2, 1);
    sim::testkit::add_army(&mut world, 0, "A");
    let mut engine = Engine::new(world.clone());
    let mut good = engine.initial_state(1);
    // 진영 2가 군단을 만들어 진영 1의 첫 자리(번호 2)가 비어 있다.
    let found = Command {
        faction: FactionId::from_index(1),
        order: Order::Assign {
            divisions: vec![DivisionId(2)],
            to: Membership::New,
        },
    };
    assert_eq!(engine.step(&mut good, &[found]).rejections, []);
    assert_eq!(good.armies.len(), 3);
    assert_eq!(good.check(&world), Ok(()));

    type Spoil = fn(&mut State);
    let number = "army number or faction";
    let cases: [(&str, Spoil); 10] = [
        (number, |s| s.armies.swap(0, 1)),
        (number, |s| s.armies[2].faction = FactionId::from_index(0)),
        (number, |s| s.armies[0].vacant = true),
        (number, |s| s.armies[1].vacant = false), // 이름이 없다
        (number, |s| s.armies[1].name = "B".into()),
        (number, |s| s.armies[1].commander = CommanderId::new(1)),
        ("army commander", |s| {
            s.armies[0].commander = CommanderId::new(1); // 세계에 지휘관이 없다
        }),
        ("army count", |s| {
            s.armies.clear();
        }),
        ("division army", |s| {
            s.divisions[0].army = Some(ArmyId(2)); // 빈 자리
        }),
        ("division army", |s| {
            s.divisions[0].army = Some(ArmyId(3)); // 남의 군단
        }),
    ];
    for (want, spoil) in cases {
        let mut state = good.clone();
        spoil(&mut state);
        assert_eq!(state.check(&world), Err(InvalidState(want)));
    }
}

/// 시나리오가 준 군단은 이름이 비어 있어도 된다. 그 판의 상태를 저장했다 되읽어도, 그 군단을 해체해도 그렇다.
#[test]
fn a_corps_the_scenario_gives_without_a_name_passes() {
    let mut world = grid(6, 3, 2, 0);
    let army = sim::testkit::add_army(&mut world, 0, "");
    sim::testkit::add_division(&mut world, 0, 0, Some(army));
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    assert_eq!(state.check(engine.world()), Ok(()));
    let read = State::decode(&state.to_bytes()).unwrap();
    assert_eq!(read.check(engine.world()), Ok(()));
    let dissolve = Command {
        faction: FactionId::from_index(0),
        order: sim::Order::DissolveCorps {
            army: army.since(0),
        },
    };
    engine.step(&mut state, &[dissolve]);
    assert!(state.army(army).unwrap().vacant);
    assert_eq!(state.check(engine.world()), Ok(()));
    // 비어 있는 자리에 이름이 있거나, 판 중에 만든 군단에 이름이 없으면 그르다. 시나리오의 자리에 다시 만든 것도 그렇다.
    let at = army.index().unwrap();
    let mut named = state.clone();
    named.armies[at].name = "A".into();
    assert!(named.check(engine.world()).is_err());
    let again = Command {
        faction: FactionId::from_index(0),
        order: sim::Order::Assign {
            divisions: vec![state.divisions[0].id],
            to: sim::Membership::New,
        },
    };
    engine.step(&mut state, &[again]);
    assert!(!state.armies[at].vacant);
    assert_eq!(state.check(engine.world()), Ok(()));
    state.armies[at].name.clear();
    assert!(state.check(engine.world()).is_err());
}
