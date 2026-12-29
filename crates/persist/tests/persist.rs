//! persistence.md의 경우들: 처음부터의 리플레이, 스냅샷에서의 복구, 끝이 잘린 로그,
//! 가운데가 망가진 로그, 순서가 어긋난 레코드, 로그보다 앞선 스냅샷.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

mod common;

use std::fs;
use std::path::Path;

use common::{HASH_EVERY, header, record, world};
use persist::{
    CommandLog, Header, LOG_FILE, MAX_HEADER_LEN, NewLog, PersistError, Record, SNAPSHOT_DIR,
    Snapshot, Tape, load_latest_snapshot, new_log, read_header, read_log, read_snapshot, replay,
    set_aside_snapshots_after, snapshot_files, verify_dir, write_snapshot,
};
use sim::{ByList, Command, DivisionId, Engine, FactionId, Hash, Order, SIM_VERSION, WorkId};

/// `HASH` 레코드 하나의 틀: 길이 4, 종류 1, 틱 8, 해시 32, CRC 4.
const HASH_FRAME: usize = 4 + 1 + 8 + 32 + 4;

/// 레코드가 없는 새 로그와 그것을 쓰다 만 것만 알아본다. 지워도 되는지를 이것으로 정한다.
#[test]
fn a_new_log_is_told_from_anything_worth_keeping() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(LOG_FILE);
    let ours = header(&world());
    let reseeded = Header {
        seed: 0x0102_0304_0506_0708,
        ..ours.clone()
    };
    drop(CommandLog::create(&path, &reseeded).unwrap());
    let whole = fs::read(&path).unwrap();
    let look = |bytes: &[u8]| {
        fs::write(&path, bytes).unwrap();
        new_log(&path, &ours).unwrap()
    };
    assert_eq!(look(&whole), Some(NewLog::Whole));
    for len in 0..whole.len() {
        assert_eq!(look(&whole[..len]), Some(NewLog::Torn), "{len} bytes");
        let mut blank = whole.clone();
        blank[len..].fill(0);
        assert_eq!(look(&blank), Some(NewLog::Torn), "zeros from byte {len}");
        let mut other = whole.clone();
        other[len] ^= 0xff;
        assert_eq!(look(&other), None, "byte {len}");
    }
    assert_eq!(look(&[&whole[..], &[0]].concat()), None);
    let others = [
        Header {
            match_id: "n".into(),
            ..ours.clone()
        },
        Header {
            scenario: "x".into(),
            ..ours.clone()
        },
        Header {
            sim_version: SIM_VERSION + 1,
            ..ours.clone()
        },
        Header {
            data_hash: Hash([0; 32]),
            ..ours.clone()
        },
    ];
    for other in others {
        fs::remove_file(&path).unwrap();
        drop(CommandLog::create(&path, &other).unwrap());
        assert_eq!(new_log(&path, &ours).unwrap(), None, "{other:?}");
    }
}

/// 틱 `tick`이 끝난 뒤의 해시. `hashes[0]`이 틱 1이다.
fn hash_at(hashes: &[Hash], tick: u64) -> Hash {
    hashes[usize::try_from(tick - 1).unwrap()]
}

#[test]
fn replay_from_the_start_matches_the_live_run() {
    let dir = tempfile::tempdir().unwrap();
    let live = record(dir.path(), 500, &[]);
    let log = read_log(&dir.path().join(LOG_FILE)).unwrap();
    let mut engine = Engine::new(world());
    let mut state = engine.initial_state(log.header.seed);
    replay(&mut engine, &mut state, &log.records).unwrap();
    assert_eq!(state.tick, log.records.last().unwrap().tick());
    assert_eq!(state.hash(), hash_at(&live, state.tick));

    let report = verify_dir(world(), dir.path()).unwrap();
    assert_eq!(report.last_tick, state.tick);
    assert_eq!(report.hashes, usize::try_from(500 / HASH_EVERY).unwrap());
}

#[test]
fn recovery_from_a_snapshot_matches_the_live_run() {
    let dir = tempfile::tempdir().unwrap();
    let live = record(dir.path(), 500, &[120, 240, 360, 480]);
    let snapshots = snapshot_files(&dir.path().join(SNAPSHOT_DIR));
    assert_eq!(snapshots.len(), 3, "keeps the newest three");

    // 가장 새 스냅샷을 망가뜨린다. 복구는 그 앞의 것으로 돌아가야 한다.
    let mut bytes = fs::read(&snapshots[2]).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle] ^= 0xff;
    fs::write(&snapshots[2], bytes).unwrap();

    let log = read_log(&dir.path().join(LOG_FILE)).unwrap();
    let last = log.records.last().unwrap().tick();
    let world = world();
    let (state, skipped) =
        load_latest_snapshot(&dir.path().join(SNAPSHOT_DIR), &log.header, last, &world);
    let mut state = state.unwrap();
    assert_eq!((state.tick, skipped.len()), (360, 1));

    let mut engine = Engine::new(world);
    replay(&mut engine, &mut state, &log.records).unwrap();
    assert_eq!(state.hash(), hash_at(&live, state.tick));

    // 처음부터 다시 돌리는 검증은 망가진 스냅샷을 알린다.
    assert!(matches!(
        verify_dir(engine.world().clone(), dir.path()),
        Err(PersistError::CorruptSnapshot(_))
    ));
}

#[test]
fn a_snapshot_that_does_not_fit_the_world_is_skipped() {
    let dir = tempfile::tempdir().unwrap();
    record(dir.path(), 130, &[120]);
    let log = read_log(&dir.path().join(LOG_FILE)).unwrap();
    // 칸이 하나 적은 세계: 해시는 같다고 치고(헤더를 그대로 쓴다) 상태의 검사만 본다.
    let mut smaller = world();
    smaller.provinces.pop();
    smaller.initial_control.pop();
    let (state, skipped) =
        load_latest_snapshot(&dir.path().join(SNAPSHOT_DIR), &log.header, 200, &smaller);
    assert!(state.is_none());
    assert!(skipped[0].contains("does not fit the world"), "{skipped:?}");
}

#[test]
fn a_torn_tail_is_cut_off_and_the_log_continues() {
    let dir = tempfile::tempdir().unwrap();
    record(dir.path(), 200, &[]);
    let path = dir.path().join(LOG_FILE);
    let full = read_log(&path).unwrap();

    // 마지막 레코드를 쓰다가 죽었다.
    let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
    file.set_len(full.valid_len - 5).unwrap();
    drop(file);
    let mut opened = CommandLog::open(&path).unwrap();
    assert_eq!(opened.records.len(), full.records.len() - 1);
    assert!(opened.torn_bytes > 0);

    // 자른 뒤에 덧붙이면 다시 깨끗한 로그다.
    opened.log.append_hash(9999, Hash([1; 32])).unwrap();
    opened.log.sync().unwrap();
    let again = read_log(&path).unwrap();
    assert_eq!(again.records.len(), opened.records.len() + 1);
    assert_eq!(again.records.last().unwrap().tick(), 9999);
}

#[test]
fn replay_notices_a_divergence() {
    let dir = tempfile::tempdir().unwrap();
    record(dir.path(), 300, &[]);
    let log = read_log(&dir.path().join(LOG_FILE)).unwrap();
    // 다른 시드가 결정론이 깨진 경우를 대신한다.
    let mut engine = Engine::new(world());
    let mut state = engine.initial_state(log.header.seed + 1);
    let result = replay(&mut engine, &mut state, &log.records);
    assert!(
        matches!(result, Err(PersistError::Mismatch { .. })),
        "{result:?}"
    );
}

#[test]
fn corruption_before_the_end_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    record(dir.path(), 200, &[]);
    let path = dir.path().join(LOG_FILE);
    let clean = fs::read(&path).unwrap();
    // 앞쪽 절반의 어디든 한 바이트: 길이, 본문, 체크섬.
    let mut at = clean.len() / 8;
    while at < clean.len() / 2 {
        let mut bytes = clean.clone();
        bytes[at] ^= 0x40;
        fs::write(&path, &bytes).unwrap();
        assert!(
            CommandLog::open(&path).is_err(),
            "byte {at}: the log was opened"
        );
        assert_eq!(
            fs::metadata(&path).unwrap().len(),
            u64::try_from(clean.len()).unwrap(),
            "byte {at}: the log was cut"
        );
        assert!(verify_dir(world(), dir.path()).is_err(), "byte {at}");
        at += clean.len() / 97;
    }
}

#[test]
fn a_damaged_end_is_cut_off() {
    let dir = tempfile::tempdir().unwrap();
    // 마지막 해시(틱 192) 뒤의 레코드는 디스크에 닿았다는 보장이 없다.
    record(dir.path(), 200, &[]);
    let path = dir.path().join(LOG_FILE);
    let clean = fs::read(&path).unwrap();
    let full = read_log(&path).unwrap().records.len();

    let mut last_damaged = clean.clone();
    let near_end = last_damaged.len() - 6;
    last_damaged[near_end] ^= 1;
    let mut zeros = clean.clone();
    zeros.extend(std::iter::repeat_n(0, 4096));
    for (name, bytes, records) in [
        ("last record damaged", last_damaged, full - 1),
        ("zeros the file system never filled", zeros, full),
    ] {
        fs::write(&path, bytes).unwrap();
        let opened = CommandLog::open(&path).unwrap();
        assert_eq!(opened.records.len(), records, "{name}");
        assert!(opened.torn_bytes > 0, "{name}");
    }
}

/// 마지막 `HASH`를 `fsync`하다가 죽으면, 그 `HASH`만 디스크에 닿고 앞의 레코드는 닿지
/// 않을 수 있다. 망가진 것이 아니라 잘린 끝이다.
#[test]
fn damage_before_an_unsynced_last_hash_is_cut_off() {
    let dir = tempfile::tempdir().unwrap();
    record(dir.path(), 192, &[]); // HASH 192로 끝난다
    let path = dir.path().join(LOG_FILE);
    let records = read_log(&path).unwrap().records;
    let n = records.len();
    assert!(matches!(records[n - 1], Record::Hash { .. }));
    assert!(matches!(records[n - 2], Record::Commands { .. }));

    let mut bytes = fs::read(&path).unwrap();
    let inside_commands = bytes.len() - HASH_FRAME - 6;
    bytes[inside_commands] ^= 1;
    fs::write(&path, bytes).unwrap();
    let opened = CommandLog::open(&path).unwrap();
    assert_eq!(opened.records.len(), n - 2);
    assert!(opened.torn_bytes > 0);
}

#[test]
fn records_out_of_order_are_refused() {
    let world = world();
    let header = header(&world);
    let commands = |tick| Record::Commands {
        tick,
        commands: Vec::new(),
    };
    let cases = [
        ("in order", vec![commands(40), commands(50)], true),
        ("tick goes back", vec![commands(50), commands(40)], false),
        (
            "two command records for one tick",
            vec![commands(50), commands(50)],
            false,
        ),
        (
            "commands after the hash of their tick",
            vec![
                Record::Hash {
                    tick: 24,
                    hash: Hash([0; 32]),
                },
                commands(24),
            ],
            false,
        ),
    ];
    for (name, records, ok) in cases {
        let dir = tempfile::tempdir().unwrap();
        let mut log = CommandLog::create(&dir.path().join(LOG_FILE), &header).unwrap();
        // `HASH` 레코드에는 참 해시를 적는다. 틀릴 수 있는 것은 순서뿐이다.
        let mut engine = Engine::new(world.clone());
        let mut state = engine.initial_state(header.seed);
        for record in &records {
            match record {
                Record::Commands { .. } => log.append(record).unwrap(),
                Record::Hash { tick, .. } => {
                    while state.tick < *tick {
                        engine.step(&mut state, &[]);
                    }
                    log.append_hash(*tick, state.hash()).unwrap();
                }
                Record::Limit { .. } => unreachable!("이 검사는 쓰지 않는다"),
            }
        }
        log.sync().unwrap();
        let read = read_log(&dir.path().join(LOG_FILE)).unwrap();
        let verified = verify_dir(world.clone(), dir.path());
        let mut engine = Engine::new(world.clone());
        let mut state = engine.initial_state(header.seed);
        let replayed = replay(&mut engine, &mut state, &read.records);
        if ok {
            assert!(
                verified.is_ok() && replayed.is_ok(),
                "{name}: {verified:?} {replayed:?}"
            );
        } else {
            assert!(
                verified.is_err() && replayed.is_err(),
                "{name}: {verified:?} {replayed:?}"
            );
        }
    }
}

#[test]
fn snapshots_newer_than_the_log_are_set_aside() {
    let dir = tempfile::tempdir().unwrap();
    for tick in [4, 8] {
        let snapshot = Snapshot {
            sim_version: SIM_VERSION,
            match_id: "m".into(),
            data_hash: Hash([0; 32]),
            tick,
            state_hash: Hash([0; 32]),
            state: vec![1],
        };
        write_snapshot(dir.path(), &snapshot, 3).unwrap();
    }
    let moved = set_aside_snapshots_after(dir.path(), 5).unwrap();
    let names = |paths: &[std::path::PathBuf]| -> Vec<String> {
        paths
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect()
    };
    assert_eq!(names(&moved), ["000000000008.snap.orphaned"]);
    assert_eq!(names(&snapshot_files(dir.path())), ["000000000004.snap"]);
}

#[test]
fn verify_dir_checks_every_snapshot_against_the_replay() {
    let dir = tempfile::tempdir().unwrap();
    record(dir.path(), 300, &[100, 200]);
    let report = verify_dir(world(), dir.path()).unwrap();
    assert_eq!(report.snapshots, 2);

    // 해시가 틀린 스냅샷(파일로는 온전하다)은 그 틱에서 어긋났다고 알린다.
    let path = &snapshot_files(&dir.path().join(SNAPSHOT_DIR))[0];
    let (mut snapshot, _) = read_snapshot(path).unwrap();
    let mut engine = Engine::new(world());
    let mut other = engine.initial_state(1);
    for _ in 0..100 {
        engine.step(&mut other, &[]);
    }
    snapshot.state = other.to_bytes();
    snapshot.state_hash = other.hash();
    fs::remove_file(path).unwrap();
    write_snapshot(&dir.path().join(SNAPSHOT_DIR), &snapshot, 3).unwrap();
    let result = verify_dir(world(), dir.path());
    assert!(
        matches!(
            result,
            Err(PersistError::SnapshotMismatch { tick: 100, .. })
        ),
        "{result:?}"
    );
}

/// 헤더만 읽기: 레코드가 망가져도 헤더는 읽히고, 망가진 앞부분은 `read_log`와 같은 오류다.
#[test]
fn the_header_reads_alone() {
    let dir = tempfile::tempdir().unwrap();
    record(dir.path(), 100, &[]);
    let path = dir.path().join(LOG_FILE);
    let mut bytes = fs::read(&path).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle] ^= 0x40;
    fs::write(&path, &bytes).unwrap();
    assert!(read_log(&path).is_err());
    assert_eq!(read_header(&path).unwrap(), header(&world()));

    let cases: [(&str, &[u8]); 3] = [
        ("plain text", b"this is not a command log at all"),
        ("cut after the magic", b"STLOG1\n\0\x01"),
        ("empty", b""),
    ];
    for (name, bytes) in cases {
        fs::write(&path, bytes).unwrap();
        let from_header = read_header(&path).unwrap_err().to_string();
        let from_log = read_log(&path).unwrap_err().to_string();
        assert_eq!(from_header, from_log, "{name}");
    }
    let missing = dir.path().join("missing.log");
    assert!(matches!(
        read_header(&missing),
        Err(PersistError::Io { .. })
    ));
}

/// 헤더 뒤가 길고 망가져 있어도 헤더는 읽힌다.
///
/// "앞부분만 읽는다"는 결과로는 드러나지 않는다(전체를 읽어도 같은 헤더가 나온다). 그것은
/// `read_header`의 `take`와, 만들 때 긴 헤더를 거부하는 아래 테스트가 지킨다.
#[test]
fn the_header_reads_despite_a_long_damaged_tail() {
    let dir = tempfile::tempdir().unwrap();
    record(dir.path(), 10, &[]);
    let path = dir.path().join(LOG_FILE);
    let mut bytes = fs::read(&path).unwrap();
    bytes.extend(std::iter::repeat_n(0xa5, 2 * MAX_HEADER_LEN));
    fs::write(&path, &bytes).unwrap();
    assert_eq!(read_header(&path).unwrap(), header(&world()));
}

/// 헤더 본문의 길이가 `len`인 로그 파일을 손으로 만든다. 시나리오 이름의 길이로 맞추고,
/// 틀의 체크섬은 맞게 적는다. `CommandLog::create`를 거치지 않으므로 상한을 넘을 수 있다.
fn handmade_log(path: &Path, len: usize) {
    // 시나리오 이름을 뺀 본문: 규칙 번호 4, 방 이름(길이 4 + "m"), 시나리오 길이 4, 시드 8, 해시 32.
    let fixed = 4 + 4 + 1 + 4 + 8 + 32;
    let mut e = sim::Encoder::new();
    e.u32(SIM_VERSION);
    e.str("m");
    e.str(&"s".repeat(len - fixed));
    e.u64(42);
    e.hash(&Hash([0; 32]));
    let payload = e.into_bytes();
    assert_eq!(payload.len(), len);
    let mut bytes = b"STLOG1\n\0".to_vec();
    bytes.extend_from_slice(&u32::try_from(len).unwrap().to_le_bytes());
    bytes.extend_from_slice(&payload);
    bytes.extend_from_slice(&crc32c::crc32c(&payload).to_le_bytes());
    fs::write(path, bytes).unwrap();
}

/// 상한의 경계: 본문이 꼭 상한이면 둘 다 읽고, 1바이트 넘으면 둘 다 망가진 헤더로 본다.
/// 앞부분만 읽는 쪽(`read_header`)과 전체를 읽는 쪽(`read_log`)이 경계에서 어긋나지 않는다.
#[test]
fn both_readers_agree_at_the_header_limit() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(LOG_FILE);

    handmade_log(&path, MAX_HEADER_LEN);
    // 헤더 뒤에 꼬리를 붙여도 헤더는 읽힌다(꼬리는 앞부분 밖이다).
    let mut bytes = fs::read(&path).unwrap();
    bytes.extend(std::iter::repeat_n(0xa5, 1000));
    fs::write(&path, bytes).unwrap();
    assert!(read_header(&path).is_ok());
    // 전체를 읽는 쪽도 헤더를 받아들이고, 레코드가 아닌 꼬리는 끝이 잘린 것으로 본다.
    let log = read_log(&path).unwrap();
    assert!(log.records.is_empty());
    let file_len = fs::metadata(&path).unwrap().len();
    assert_eq!(log.valid_len, file_len - 1000);

    handmade_log(&path, MAX_HEADER_LEN + 1);
    assert!(matches!(
        read_header(&path),
        Err(PersistError::CorruptHeader(_))
    ));
    assert!(matches!(
        read_log(&path),
        Err(PersistError::CorruptHeader(_))
    ));
}

/// 너무 긴 헤더(방 이름)는 로그를 만들 때 거부한다. 읽을 때는 위의 테스트가 본다.
#[test]
fn a_header_longer_than_the_limit_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(LOG_FILE);
    let mut too_long = header(&world());
    too_long.match_id = "m".repeat(MAX_HEADER_LEN + 1);
    assert!(matches!(
        CommandLog::create(&path, &too_long),
        Err(PersistError::HeaderTooLarge(_))
    ));
    assert!(!path.exists());
}

/// 한 틱에 짧은 명령 하나만 있어도 읽힌다. 종류 한 바이트뿐인 항복이 가장 짧고, 빈 목록이 그다음이다.
#[test]
fn the_shortest_commands_read_back_alone() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(LOG_FILE);
    let orders = [
        Order::CancelSends { sends: vec![] },
        Order::CancelWorks {
            works: vec![],
            by: None,
        },
        Order::Surrender,
    ];
    let written: Vec<_> = (1..)
        .zip(orders)
        .map(|(tick, order)| Record::Commands {
            tick,
            commands: vec![Command {
                faction: FactionId::new(1).unwrap(),
                order,
            }],
        })
        .collect();
    let mut log = CommandLog::create(&path, &header(&world())).unwrap();
    for record in &written {
        log.append(record).unwrap();
    }
    drop(log);
    assert_eq!(read_log(&path).unwrap().records, written);
}

/// 읽을 때 거부할 만큼 큰 레코드는 쓰지 않는다.
#[test]
fn a_record_too_large_to_read_is_not_written() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(LOG_FILE);
    let mut log = CommandLog::create(&path, &header(&world())).unwrap();
    let before = fs::read(&path).unwrap();
    let order = Order::CancelWorks {
        works: vec![WorkId(1); (64 << 20) / 4],
        by: None,
    };
    let command = Command {
        faction: FactionId::new(1).unwrap(),
        order,
    };
    assert!(matches!(
        log.append_commands(1, &[command]),
        Err(PersistError::Io { .. })
    ));
    assert_eq!(fs::read(&path).unwrap(), before);
}

/// 격자 이동 스크립트에는 없는 군단의 편성, 군단장, 건설을 실제 COMMANDS 레코드로 남긴다. 판의
/// 앞과 가운데와 뒤의 스냅샷에서 이어도 같은 바이트로 복원되어야 한다.
#[test]
fn corps_and_works_resume_from_snapshots_and_replay_tick_for_tick() {
    use sim::testkit::{add_army, add_division, add_island, grid, order_to, sample_commanders};
    use sim::{Build, CommanderId, DivisionId, Membership, ProvinceId, UnitTypeId};

    let dir = tempfile::tempdir().unwrap();
    let mut map = grid(10, 3, 2, 0);
    map.initial_stock = 1000;
    map.commanders = sample_commanders();
    map.unit_types[0].raise_cost = 1_000_000;
    let army = add_army(&mut map, 0, "A");
    for at in [4, 14, 24, 14, 14] {
        add_division(&mut map, 0, at, Some(army));
    }
    add_division(&mut map, 1, 15, None);
    add_island(&mut map, 1); // 본토를 모두 차지해도 판이 이어지게 한다
    let header = header(&map);
    let mut log = CommandLog::create(&dir.path().join(LOG_FILE), &header).unwrap();
    let mut engine = Engine::new(map.clone());
    let mut live = engine.initial_state(header.seed);
    let p = ProvinceId::from_index;
    let mut checkpoints = Vec::new();
    // 자동 생산 목록이 낸 것이라는 표지도 로그와 스냅샷에 남는다.
    let list = Some(ByList {
        mark: 9,
        aim: [Some(p(4)), None],
    });
    for tick in 1..=180 {
        let go = |id, to| order_to(&map, &live, DivisionId(id), p(to)).unwrap();
        let assign = |id, to| Order::Assign {
            divisions: vec![DivisionId(id)],
            to,
        };
        let orders = match tick {
            1 => vec![
                Order::SetCommander {
                    army: army.since(0),
                    commander: CommanderId::new(1),
                },
                assign(1, Membership::New),
                Order::Raise {
                    at: p(0),
                    unit_type: UnitTypeId(0),
                    army: Some(army.since(0)),
                    count: 1,
                    by: list,
                },
                go(2, 15),
                go(3, 25),
            ],
            7 => vec![assign(1, Membership::Independent), go(4, 15), go(5, 15)],
            18 => vec![Order::Halt {
                division: DivisionId(3),
            }],
            21 => vec![Order::Build {
                facility: Build::Factory,
                provinces: vec![p(1), p(2)],
                level: 3,
                by: list,
            }],
            // 해체한 자리에 같은 틱에 새 군단이 선다.
            40 => vec![
                Order::DissolveCorps {
                    army: army.since(0),
                },
                assign(2, Membership::New),
            ],
            170 => vec![Order::SetCommander {
                army: army.since(40),
                commander: None,
            }],
            _ => Vec::new(),
        };
        let commands: Vec<_> = orders
            .into_iter()
            .map(|order| Command {
                faction: FactionId::new(1).unwrap(),
                order,
            })
            .collect();
        if !commands.is_empty() {
            log.append_commands(tick, &commands).unwrap();
        }
        assert_eq!(engine.step(&mut live, &commands).rejections, []);
        live.check(&map).unwrap();
        log.append_hash(tick, live.hash()).unwrap();
        match tick {
            3 => assert!(!live.factions[0].works.is_empty() && live.armies.len() == 2),
            12 => assert!(live.divisions.iter().any(|d| d.role.is_some())),
            41 => assert_eq!(live.armies.iter().map(|a| a.founded).max(), Some(40)),
            160 => {
                assert_eq!(live.provinces[15].controller, FactionId::new(1));
                assert!(live.divisions.iter().any(|d| d.id.0 > 6), "다 만들었다");
            }
            _ => {}
        }
        if matches!(tick, 3 | 12 | 160) {
            checkpoints.push(live.hash().to_string());
            let snapshot = Snapshot {
                sim_version: SIM_VERSION,
                match_id: header.match_id.clone(),
                data_hash: header.data_hash,
                tick,
                state_hash: live.hash(),
                state: live.to_bytes(),
            };
            write_snapshot(&dir.path().join(SNAPSHOT_DIR), &snapshot, 3).unwrap();
        }
    }
    log.sync().unwrap();
    let report = verify_dir(map.clone(), dir.path()).unwrap();
    assert_eq!(report.hashes, 180);
    let log = read_log(&dir.path().join(LOG_FILE)).unwrap();
    for snapshot in snapshot_files(&dir.path().join(SNAPSHOT_DIR)) {
        let (_, mut state) = read_snapshot(&snapshot).unwrap();
        replay(&mut Engine::new(map.clone()), &mut state, &log.records).unwrap();
        assert_eq!(state.to_bytes(), live.to_bytes());
    }
    // 별도의 CI 환경에서도 같은 상태가 되는지 확인한다.
    assert_eq!(
        checkpoints,
        [
            "95d0cb0e9fe44819e3c19fef4fe01994163afa7695d032e4ab442960d9cddb60",
            "1383504cb6c117d0156d97cfda2862944cb7591493a06f12386f014cb74cce76",
            "09034a0c57af1e2e65a15f21461198b1890e016431bec0973dbd0e955709bb89",
        ]
    );
}

/// 끝난 판 뒤의 레코드는 거부한다. 끝난 판은 나아가지 않으므로, 막지 않으면 그 틱을 기다리며
/// 영원히 돈다.
#[test]
fn records_after_the_end_are_refused() {
    let mut world = world();
    world.time_limit = Some(30);
    let header = header(&world);
    let after = |record: &Record| {
        let dir = tempfile::tempdir().unwrap();
        let mut log = CommandLog::create(&dir.path().join(LOG_FILE), &header).unwrap();
        log.append(record).unwrap();
        log.sync().unwrap();
        let mut engine = Engine::new(world.clone());
        let mut state = engine.initial_state(header.seed);
        let replayed = replay(&mut engine, &mut state, std::slice::from_ref(record));
        [replayed, verify_dir(world.clone(), dir.path()).map(|_| ())]
    };
    let commands = |tick| Record::Commands {
        tick,
        commands: Vec::new(),
    };
    for result in after(&commands(30)) {
        result.unwrap();
    }
    let hash = Record::Hash {
        tick: 48,
        hash: Hash([0; 32]),
    };
    for (record, at) in [(commands(31), 31), (commands(40), 40), (hash, 48)] {
        for result in after(&record) {
            assert!(
                matches!(result, Err(PersistError::AfterTheEnd { ended: 30, tick }) if tick == at),
                "{result:?}"
            );
        }
    }
}

/// 메모리의 기록은 파일에서 읽었든 한 틱씩 모았든 같은 판이고, 도중의 상태에서 이어도 같다.
#[test]
fn a_tape_plays_the_same_match_from_the_log_and_from_memory() {
    let dir = tempfile::tempdir().unwrap();
    let hashes = record(dir.path(), 200, &[]);
    let path = dir.path().join(LOG_FILE);
    let before = std::fs::read(&path).unwrap();
    let from_file = Tape::read(&path).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), before);

    let mut gathered = Tape::default();
    for record in read_log(&path).unwrap().records {
        if let Record::Commands { tick, commands } = record {
            gathered.push_commands(tick, &commands);
        }
    }
    gathered.push_commands(201, &[]);
    assert!(gathered.len() < from_file.len()); // 해시가 없다

    let mut commands_only = Tape::read(&path).unwrap();
    commands_only.keep_commands();
    assert_eq!(commands_only.len(), gathered.len());

    for tape in [&from_file, &gathered, &commands_only] {
        let mut engine = Engine::new(world());
        let mut state = engine.initial_state(42);
        let mut next = 0;
        let mut halfway = None;
        for to in [1, 2, 50, 51, 120, 200] {
            tape.play(&mut next, &mut engine, &mut state, to).unwrap();
            assert_eq!((state.tick, state.hash()), (to, hash_at(&hashes, to)));
            if to == 51 {
                halfway = Some(state.clone());
            }
        }
        assert_eq!(next, tape.len());
        let mut state = halfway.unwrap();
        let mut next = tape.after(&state);
        tape.play(&mut next, &mut engine, &mut state, 177).unwrap();
        assert_eq!(state.hash(), hash_at(&hashes, 177));
    }
}

/// 해시가 맞지 않는 기록은 그 틱에서 멈춘다.
#[test]
fn a_tape_notices_a_divergence() {
    let dir = tempfile::tempdir().unwrap();
    record(dir.path(), 100, &[]);
    let tape = Tape::read(&dir.path().join(LOG_FILE)).unwrap();
    let mut engine = Engine::new(world());
    let mut state = engine.initial_state(43); // 다른 시드
    let played = tape.play(&mut 0, &mut engine, &mut state, 100);
    assert!(matches!(
        played,
        Err(PersistError::Mismatch { tick: 24, .. })
    ));
}

/// 호스트가 틱 `T`에서 끝낸 판은 `LIMIT{T, T}`가 하나 더 있다. 원래의 제한 시간이 있든 없든 처음부터 돌려도, 도중의
/// 상태에서 이어도, 메모리의 기록으로도 그 틱에서 끝나고 판정은 제한 시간이 다 된 것과 같다.
#[test]
fn a_match_the_host_stopped_ends_there_again() {
    for limit in [None, Some(500)] {
        let dir = tempfile::tempdir().unwrap();
        let mut world = world();
        world.time_limit = limit;
        let header = header(&world);
        let path = dir.path().join(LOG_FILE);
        let mut log = CommandLog::create(&path, &header).unwrap();
        log.append_limit(0, limit).unwrap();
        let mut engine = Engine::new(world.clone());
        let mut state = engine.initial_state(header.seed);
        let mut halfway = None;
        while state.tick < 60 {
            engine.step(&mut state, &[]);
            if state.tick == 24 {
                log.append_hash(24, state.hash()).unwrap();
            }
            if state.tick == 40 {
                halfway = Some(state.clone());
            }
        }
        log.append_limit(60, Some(60)).unwrap();
        log.append_hash(60, state.hash()).unwrap();
        log.sync().unwrap();

        let mut timed = world.clone();
        timed.time_limit = Some(60);
        let outcome = state.outcome(&timed);
        assert!(outcome.is_some());
        let records = read_log(&path).unwrap().records;
        for start in [
            engine.initial_state(header.seed),
            halfway.unwrap(),
            state.clone(),
        ] {
            let mut engine = Engine::new(world.clone());
            let mut again = start;
            replay(&mut engine, &mut again, &records).unwrap();
            assert_eq!((again.tick, again.hash()), (60, state.hash()));
            assert_eq!(again.outcome(engine.world()), outcome);
        }
        let report = verify_dir(world.clone(), dir.path()).unwrap();
        assert_eq!((report.last_tick, report.stopped), (60, true));
        let tape = Tape::read(&path).unwrap();
        let mut engine = Engine::new(world.clone());
        let mut again = engine.initial_state(header.seed);
        tape.play(&mut 0, &mut engine, &mut again, 60).unwrap();
        assert_eq!(again.outcome(engine.world()), outcome);

        // 끝낸 틱 뒤에는 아무것도 올 수 없다.
        let later = Record::Commands {
            tick: 61,
            commands: Vec::new(),
        };
        log.append(&later).unwrap();
        log.sync().unwrap();
        assert!(matches!(
            verify_dir(world, dir.path()),
            Err(PersistError::AfterTheEnd {
                ended: 60,
                tick: 61
            })
        ));
    }
}

/// 그 밖에는 도중에 제한 시간이 달라지는 기록을 받지 않는다. 원래의 제한 시간 뒤에서 끝낼 수도 없다.
#[test]
fn a_time_limit_only_changes_to_the_tick_it_is_written_in() {
    let mut world = world();
    world.time_limit = Some(50);
    let play = |tick, limit| {
        let mut engine = Engine::new(world.clone());
        let mut state = engine.initial_state(1);
        replay(&mut engine, &mut state, &[Record::Limit { tick, limit }])
    };
    play(0, Some(50)).unwrap();
    play(50, Some(50)).unwrap();
    for (tick, limit) in [(20, None), (20, Some(19)), (20, Some(21))] {
        let played = play(tick, limit);
        assert!(matches!(
            played,
            Err(PersistError::LimitChanged { tick: 20, .. })
        ));
    }
    let played = play(51, Some(51));
    assert!(matches!(
        played,
        Err(PersistError::AfterTheEnd { ended: 50, .. })
    ));
}

/// 세계에 없는 진영의 명령이 적힌 기록은 망가진 것이다. 멈추지 않고 오류를 돌려준다.
#[test]
fn a_command_of_a_faction_that_is_not_there_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let world = world();
    let mut log = CommandLog::create(&dir.path().join(LOG_FILE), &header(&world)).unwrap();
    let command = |faction| Command {
        faction: FactionId::new(faction).unwrap(),
        order: Order::Halt {
            division: DivisionId(1),
        },
    };
    log.append_commands(1, &[command(3)]).unwrap();
    log.append_commands(2, &[command(1), command(4)]).unwrap();
    log.sync().unwrap();
    let error = verify_dir(world, dir.path()).unwrap_err().to_string();
    assert_eq!(
        error,
        "a command at tick 2 is of faction 4, but the match has 3 factions"
    );
}
