//! 결정론과 인코딩 테스트(tick.md §8). 격자 세계로 돈다. 샘플 시나리오가 필요한 것
//! (골든 해시)은 로더가 있는 `data` 크레이트의 테스트에 있다.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::PathBuf;

use sim::testkit::reference::{parse, replay};
use sim::testkit::{Script, grid, mixed_grid};
use sim::{
    Assignment, Build, Claimant, Command, DecodeError, Decoder, DivisionId, Encoder, Engine,
    FactionId, Hash, Job, Membership, Mission, Order, ProvinceId, State, Task, Wait, Work, WorkId,
    World,
};

/// 시드와 스크립트로 `ticks`틱을 돌리고, 틱마다의 상태 해시와 마지막 상태를 돌려준다.
fn run(world: World, seed: u64, script_seed: u64, ticks: usize) -> (State, Vec<Hash>) {
    let mut script = Script::new(&world, script_seed);
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(seed);
    let mut hashes = Vec::with_capacity(ticks);
    for _ in 0..ticks {
        let commands = script.commands(&state, 30);
        engine.step(&mut state, &commands);
        hashes.push(state.hash());
    }
    (state, hashes)
}

fn reference_dir() -> PathBuf {
    // CARGO_MANIFEST_DIR은 이 크레이트의 디렉토리(crates/sim)다.
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/reference")
}

#[test]
fn same_input_same_hashes() {
    let (_, a) = run(grid(12, 8, 3, 20), 42, 7, 1500);
    let (_, b) = run(grid(12, 8, 3, 20), 42, 7, 1500);
    assert_eq!(a, b);
}

#[test]
fn seed_changes_the_result() {
    let (_, a) = run(grid(12, 8, 3, 20), 1, 7, 1500);
    let (_, b) = run(grid(12, 8, 3, 20), 2, 7, 1500);
    assert_ne!(
        a.last(),
        b.last(),
        "different seeds gave the same hash: randomness unused"
    );
}

/// 기준 자료(처음에 옛 Go 엔진으로 뽑았다)의 격자 판 여섯(보병뿐인 격자 셋, 폭이 섞인 격자
/// 셋)을 틱마다 대조한다. 어긋나면 처음 어긋난 틱과 무엇(해시, 거부, 소멸)이 달랐는지 알린다.
#[test]
fn every_tick_matches_the_reference_on_the_grids() {
    let mut checked = 0;
    for entry in fs::read_dir(reference_dir()).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        // 폭이 같은 보병뿐인 격자와, 폭이 다른 유닛이 섞인 격자.
        let world = if name.starts_with("grid-12x8-3-20-") {
            grid(12, 8, 3, 20)
        } else if name.starts_with("grid-mixed-12x8-3-20-") {
            mixed_grid()
        } else {
            continue;
        };
        let run = parse(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(run.ticks.len(), 1500, "{name}");
        if let Err(m) = replay(world, &run) {
            panic!("{name}: first mismatch at tick {}: {}", m.tick, m.what);
        }
        checked += 1;
    }
    assert_eq!(checked, 6);
}

/// 중간에 인코딩하고 디코딩한 상태로 새 엔진에서 이어 가도 해시가 같다.
#[test]
fn snapshot_round_trip_continues_the_same_game() {
    let (_, want) = run(grid(12, 8, 3, 20), 42, 7, 600);
    let world = grid(12, 8, 3, 20);
    let mut script = Script::new(&world, 7);
    let mut engine = Engine::new(world.clone());
    let mut state = engine.initial_state(42);
    for (i, expected) in want.iter().enumerate() {
        if i % 97 == 0 {
            let bytes = state.to_bytes();
            let decoded = State::decode(&bytes).unwrap();
            assert_eq!(decoded, state);
            assert_eq!(decoded.to_bytes(), bytes, "re-encoding changed the bytes");
            state = decoded;
            engine = Engine::new(world.clone());
        }
        let commands = script.commands(&state, 30);
        engine.step(&mut state, &commands);
        assert_eq!(state.hash(), *expected, "tick {}", i + 1);
    }
}

#[test]
fn decode_rejects_broken_input() {
    let (state, _) = run(grid(12, 8, 3, 20), 42, 7, 50);
    let bytes = state.to_bytes();
    for n in [0, 3, bytes.len() / 2, bytes.len() - 1] {
        assert!(
            State::decode(&bytes[..n]).is_err(),
            "truncated to {n} bytes"
        );
    }
    let mut longer = bytes.clone();
    longer.push(0);
    assert_eq!(State::decode(&longer), Err(DecodeError::TrailingBytes));
    assert_eq!(bytes[..4], 10u32.to_le_bytes());
    let mut other_format = bytes.clone();
    other_format[0] = 9;
    assert_eq!(
        State::decode(&other_format),
        Err(DecodeError::UnknownFormat(9))
    );
}

/// 모든 필드가 0이 아닌 값인 상태가 왕복한다. 필드 하나라도 인코딩에서 빠지면 다르다.
/// (필드를 더하고 인코딩에 넣지 않으면 애초에 컴파일되지 않는다: codec.rs의 설명.)
#[test]
fn every_field_survives_a_round_trip() {
    let (mut state, _) = run(grid(12, 8, 3, 20), 42, 7, 300);
    let d = state
        .divisions
        .iter_mut()
        .find(|d| d.path.len() >= 2)
        .expect("a moving division");
    d.retreating = true;
    d.role = Some(sim::Role::Front);
    d.entry = Some(sim::Entry {
        from: ProvinceId(18),
        tick: 0x0102_0304_0506_0708,
    });
    d.waypoints = vec![ProvinceId(21), ProvinceId(0)];
    d.progress = 1234;
    d.army = Some(sim::ArmyId(1));
    d.post = Some(ProvinceId(17));
    d.assignment = Assignment::Occupy;
    d.planning = 4321;
    // 군도 필드마다 0이 아닌 값으로.
    state.armies.push(sim::Army {
        id: sim::ArmyId(1),
        faction: FactionId::new(2).unwrap(),
        name: "Army".to_string(),
        commander: sim::CommanderId::new(3),
        ready_tick: 99,
        redeploy: true,
        field: true,
        dissolved: true,
        parent: Some(sim::ArmyId(9)),
        destination: Some(ProvinceId(0)),
        waypoints: vec![ProvinceId(12), ProvinceId(13)],
        pins: vec![(ProvinceId(8), sim::ArmyId(2))],
        sectors: vec![(ProvinceId(6), sim::ArmyId(1))],
        sweep_lost: true,
        last_order_id: u64::MAX,
        order_ids: vec![2, 3, 5, 7, 11, u64::MAX - 1],
        queue: vec![
            Mission::Front(vec![(ProvinceId(4), ProvinceId(5))]),
            Mission::Pocket(vec![ProvinceId(7), ProvinceId(8)]),
            Mission::Breached,
            Mission::Mainland(vec![ProvinceId(9)]),
            Mission::Sweep {
                territory: vec![ProvinceId(10)],
                targets: vec![ProvinceId(11)],
            },
            Mission::Occupy(vec![ProvinceId(0)]),
        ],
        running: true,
        wait: Some(Wait::Partial),
    });
    // 경제의 값은 모두 0이 아닌, 서로 다른 값을 넣는다.
    state.factions[1] = sim::FactionState {
        potential: 5678,
        gathered: 4567,
        repaired: 3456,
        built: 1357,
        mustered: 2468,
        wasted: 2345,
        raised: vec![3, 5],
        last_work: 9,
        works: [
            Job::Factory {
                at: ProvinceId(1),
                level: 2,
            },
            Job::Hub {
                at: ProvinceId(3),
                level: 4,
            },
            Job::Rail {
                a: ProvinceId(5),
                b: ProvinceId(6),
                level: 7,
            },
            Job::Raise {
                at: ProvinceId(8),
                unit_type: sim::UnitTypeId(1),
                army: Some(sim::ArmyId(2)),
                progress: 11,
            },
        ]
        .into_iter()
        .zip(1..)
        .map(|(job, id)| Work {
            id: WorkId(id),
            job,
            paused: id == 1,
            received: i64::from(id) * 7,
            shortage: Some(sim::Shortage::Stock),
        })
        .collect(),
        order: vec![
            Claimant::Work(WorkId(3)),
            Claimant::Fighting,
            Claimant::Resting,
            Claimant::Army(sim::ArmyId(1)),
            Claimant::Raising,
            Claimant::Hubs,
            Claimant::Division(DivisionId(4)),
            Claimant::Rails,
            Claimant::Factories,
        ],
        lost: 13,
        defeat: Some(sim::Defeat::NoLand),
    };
    state.factions[0].defeat = Some(sim::Defeat::Surrendered);
    state.provinces[1].factory = 7;
    state.provinces[1].hub = 3;
    state.provinces[1].factory_work = 7654;
    state.provinces[1].hub_work = 6543;
    state.provinces[1].stock = 123_456_789_012;
    state.provinces[1].load = 98_765;
    state.rails[0].level = 4;
    state.rails[0].work = 5432;
    state.rails[0].flow = -4321;
    state.divisions[0].shortage = Some(sim::Shortage::Rail);
    state.divisions[0].received = 87_654;
    let bytes = state.to_bytes();
    let decoded = State::decode(&bytes).unwrap();
    assert_eq!(decoded, state);
    assert_eq!(decoded.to_bytes(), bytes);

    let mut reordered = state.clone();
    reordered.armies[0].queue.swap(1, 2);
    assert_ne!(state.hash(), reordered.hash());
    let mut renumbered = state.clone();
    renumbered.armies[0].order_ids[0] = 1;
    assert_ne!(state.hash(), renumbered.hash());
    let mut issued = state.clone();
    issued.armies[0].last_order_id -= 1;
    assert_ne!(state.hash(), issued.hash());

    // 대기 사유 뒤의 목적지(5), 쌓아 둔 목적지 둘(12), 수동·실제 분담(12씩), 소탕 알림(1)과
    // 진영의 수(4)를 건너뛴다. 진영은 비운다.
    let mut bare = state.clone();
    bare.factions.clear();
    let mut invalid = bare.to_bytes();
    let wait = invalid.len() - 4 - 43;
    invalid[wait] = 9;
    assert_eq!(
        State::decode(&invalid),
        Err(DecodeError::Invalid("army wait"))
    );

    // 자리가 없는데 자리 번호가 0이 아닌 바이트는 정규형이 아니다: 받지 않는다.
    let mut quiet = state.clone();
    quiet.armies.clear();
    let i = quiet
        .divisions
        .iter()
        .position(|d| d.army.is_some())
        .unwrap();
    quiet.divisions[i].post = None;
    let mut bytes = quiet.to_bytes();
    // 그 사단의 post 번호 자리: 그 사단까지만 남기고 진영을 비운 상태를 인코딩하면 끝이
    // [… post(4) assignment(1) planning(4)][군의 수(4)][진영의 수(4)]이고, 앞부분은 원래 바이트와 같다.
    let encoded_post = {
        let mut prefix = sim::Encoder::new();
        let mut copy = quiet.clone();
        copy.divisions.truncate(i + 1);
        copy.factions.clear();
        copy.encode(&mut prefix);
        prefix.into_bytes().len() - 4 - 1 - 4 - 4 - 4
    };
    bytes[encoded_post + 4] = 7;
    assert_eq!(
        State::decode(&bytes),
        Err(DecodeError::Invalid("division assignment"))
    );
    bytes[encoded_post + 4] = 0;
    bytes[encoded_post] = 1;
    assert_eq!(
        State::decode(&bytes),
        Err(DecodeError::Invalid("division post"))
    );
}

#[test]
fn command_round_trip() {
    let command = Command {
        faction: FactionId::new(3).unwrap(),
        order: Order::Move {
            division: DivisionId(77),
            destination: ProvinceId(1234),
        },
    };
    let mut encoder = Encoder::new();
    command.encode(&mut encoder);
    let bytes = encoder.into_bytes();
    assert_eq!(bytes, [3, 1, 77, 0, 0, 0, 0xd2, 0x04, 0, 0]);
    let mut decoder = Decoder::new(&bytes);
    assert_eq!(Command::decode(&mut decoder).unwrap(), command);
    decoder.finish().unwrap();

    let mut bad_kind = bytes.clone();
    bad_kind[1] = 26;
    assert!(Command::decode(&mut Decoder::new(&bad_kind)).is_err());

    // 모든 명령을 이어서 읽는다. 목적지 0과 편입 해제를 별도로 확인한다.
    let p = ProvinceId;
    let army = sim::ArmyId(5);
    let orders = [
        Order::Queue {
            order_id: 1,
            army,
            task: Task::Front(p(1)),
        },
        Order::Queue {
            order_id: 2,
            army,
            task: Task::Destroy {
                point: p(0),
                kind: sim::DestroyKind::Sweep,
                area_hash: u64::MAX,
            },
        },
        Order::Queue {
            order_id: 3,
            army,
            task: Task::Occupy(vec![p(2), p(4)]),
        },
        Order::Replace {
            army,
            order_id: 3,
            task: Task::Occupy(vec![]),
        },
        Order::CreateField { army },
        Order::DisbandField { army },
        Order::AttachCorps { army, field: None },
        Order::AttachCorps {
            army,
            field: Some(sim::ArmyId(9)),
        },
        Order::AssignSector {
            army,
            province: p(0),
            corps: Some(sim::ArmyId(3)),
        },
        Order::MoveArmy {
            army,
            destination: p(0),
        },
        Order::Stop { army },
        Order::Start { army },
        Order::SetCommander {
            army,
            commander: sim::CommanderId::new(7),
        },
        Order::SetCommander {
            army,
            commander: None,
        },
        Order::CancelOrders { army },
        Order::Assign {
            divisions: vec![DivisionId(3), DivisionId(1)],
            to: Membership::Corps(army),
        },
        Order::Assign {
            divisions: vec![DivisionId(9)],
            to: Membership::New,
        },
        Order::Assign {
            divisions: vec![],
            to: Membership::Independent,
        },
        Order::MoveNext {
            division: DivisionId(6),
            destination: p(0),
        },
        Order::MoveArmyNext {
            army,
            destination: p(7),
        },
        Order::Build {
            facility: Build::Factory,
            provinces: vec![p(1), p(0)],
            level: 3,
        },
        Order::Build {
            facility: Build::Hub,
            provinces: vec![],
            level: 1,
        },
        Order::BuildRail {
            route: vec![p(2), p(1)],
            level: 4,
        },
        Order::Raise {
            at: p(0),
            unit_type: sim::UnitTypeId(2),
            army: Some(army),
            count: 5,
        },
        Order::PauseWorks {
            works: vec![WorkId(3), WorkId(8)],
            paused: true,
        },
        Order::CancelWorks {
            works: vec![WorkId(1)],
        },
        Order::Prioritize {
            who: Claimant::Army(army),
            before: Some(Claimant::Hubs),
        },
        Order::Prioritize {
            who: Claimant::Factories,
            before: None,
        },
        Order::ResetPriority { who: None },
        Order::ResetPriority {
            who: Some(Claimant::Work(WorkId(2))),
        },
        Order::Surrender,
        Order::March {
            division: DivisionId(8),
            path: vec![p(1), p(0)],
        },
        Order::Halt {
            division: DivisionId(4),
        },
    ];
    let mut encoder = Encoder::new();
    let mut lengths = Vec::new();
    for order in &orders {
        let command = Command {
            faction: FactionId::new(2).unwrap(),
            order: order.clone(),
        };
        let mut alone = Encoder::new();
        command.encode(&mut alone);
        lengths.push(alone.into_bytes().len());
        command.encode(&mut encoder);
    }
    // 기록을 읽는 쪽이 명령의 수를 미덥게 보는 데 쓰는 값이다.
    assert_eq!(lengths.iter().min(), Some(&Command::MIN_BYTES));
    let kinds: std::collections::BTreeSet<_> = orders.iter().map(Order::kind).collect();
    assert_eq!(
        kinds.len(),
        24,
        "사단 이동(위에서 봤다) 말고 모든 종류가 있다"
    );
    let bytes = encoder.into_bytes();
    let mut decoder = Decoder::new(&bytes);
    for order in &orders {
        assert_eq!(&Command::decode(&mut decoder).unwrap().order, order);
    }
    decoder.finish().unwrap();
    // 진영, 명령 종류, 군 번호와 64비트 명령 번호 다음에 작업 종류가 온다.
    assert_eq!(bytes[..15], [2, 2, 5, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 1]);
    let mut bad_task = bytes;
    bad_task[14] = 0;
    assert_eq!(
        Command::decode(&mut Decoder::new(&bad_task)),
        Err(DecodeError::Invalid("task"))
    );
}

/// 데이터 해시는 세계의 어느 값이 바뀌어도 바뀐다.
#[test]
fn data_hash_sees_changes() {
    let world = grid(4, 3, 2, 2);
    let base = world.data_hash();
    let mut changed = world.clone();
    changed.rules.operations.max_queued += 1;
    assert_ne!(changed.data_hash(), base);
    let mut changed = world.clone();
    changed.rules.economy.delivery[2] -= 1;
    assert_ne!(changed.data_hash(), base);
    let mut changed = world.clone();
    changed.initial_stock += 1;
    assert_ne!(changed.data_hash(), base);
    let mut changed = world.clone();
    changed.time_limit = Some(0);
    assert_ne!(changed.data_hash(), base);
    let mut changed = world.clone();
    changed.provinces[5].factory += 1;
    assert_ne!(changed.data_hash(), base);
    let mut changed = world.clone();
    changed.provinces[5].edges[0].rail = Some(5);
    assert_ne!(changed.data_hash(), base);
    let mut changed = world.clone();
    changed.rules.economy.rail_build.cost[4] += 1;
    assert_ne!(changed.data_hash(), base);
    let mut changed = world.clone();
    changed.rules.economy.hub_build.pace += 1;
    assert_ne!(changed.data_hash(), base);
    let mut changed = world.clone();
    changed.unit_types[0].raise_cost += 1;
    assert_ne!(changed.data_hash(), base);
    let mut changed = world;
    changed.factions[0].capital = Some(ProvinceId(0));
    assert_ne!(changed.data_hash(), base);
}

/// `step`은 그 틱에 지운 사단을 모두, 번호 순으로, 소멸한 자리와 함께 알린다(Go의
/// `TestStepReportsDeaths`가 보던 것). 자리는 틱을 시작할 때의 위치이거나, 그 틱에 옮겨 간
/// 이웃 프로빈스다.
#[test]
fn step_reports_every_death() {
    let world = grid(12, 8, 3, 20);
    let mut script = Script::new(&world, 7);
    let mut engine = Engine::new(world.clone());
    let mut state = engine.initial_state(42);
    let mut total = 0;
    for _ in 0..1500 {
        let before: Vec<(DivisionId, ProvinceId)> =
            state.divisions.iter().map(|d| (d.id, d.location)).collect();
        let commands = script.commands(&state, 30);
        let result = engine.step(&mut state, &commands);
        let tick = state.tick;

        let after: Vec<DivisionId> = state.divisions.iter().map(|d| d.id).collect();
        let gone: Vec<DivisionId> = before
            .iter()
            .map(|&(id, _)| id)
            .filter(|id| !after.contains(id))
            .collect();
        let reported: Vec<DivisionId> = result.deaths.iter().map(|d| d.division).collect();
        // `before`가 번호 순이므로 `gone`도 번호 순이다. 같으면 순서까지 맞다.
        assert_eq!(reported, gone, "tick {tick}");

        for death in &result.deaths {
            let (_, from) = before
                .iter()
                .find(|&&(id, _)| id == death.division)
                .unwrap();
            assert!(
                death.location == *from || world.edge(*from, death.location).is_some(),
                "tick {tick}: {:?} died at {:?}, away from {from:?}",
                death.division,
                death.location
            );
        }
        total += result.deaths.len();
    }
    assert!(total > 0, "no division died: the test checks nothing");
}
