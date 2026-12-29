//! `sandtable-replay`를 실제로 돌린다: 온전한 판은 OK, 망가진 로그와 어긋난 해시는 FAILED.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::process::{Command, Output};

use persist::{CommandLog, Header, LOG_FILE, Record};
use sim::testkit::Script;
use sim::{Engine, Hash, SIM_VERSION};

fn data_dir() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data")
}

/// 샘플 시나리오로 300틱의 로그를 쓴다. `spoil`이 참이면 틱 120의 `HASH` 레코드에 틀린
/// 해시를 적는다(틀은 온전하다: 체크섬이 맞는다).
fn write_match(dir: &Path, spoil: bool) {
    let world = data::load(&data_dir(), "sample").unwrap();
    let header = Header {
        sim_version: SIM_VERSION,
        match_id: "default".into(),
        scenario: "sample".into(),
        seed: 42,
        data_hash: world.data_hash(),
    };
    let mut log = CommandLog::create(&dir.join(LOG_FILE), &header).unwrap();
    let mut script = Script::new(&world, 7);
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(header.seed);
    for _ in 0..300 {
        let commands = script.commands(engine.world(), &state, 30);
        if !commands.is_empty() {
            log.append_commands(state.tick + 1, &commands).unwrap();
        }
        engine.step(&mut state, &commands);
        if state.tick.is_multiple_of(24) {
            let hash = if spoil && state.tick == 120 {
                Hash([7; 32])
            } else {
                state.hash()
            };
            log.append(&Record::Hash {
                tick: state.tick,
                hash,
            })
            .unwrap();
        }
    }
    log.sync().unwrap();
}

fn replay(dir: &Path) -> (Option<i32>, String) {
    let Output {
        status,
        stdout,
        stderr,
    } = Command::new(env!("CARGO_BIN_EXE_sandtable-replay"))
        .arg("--data")
        .arg(data_dir())
        .arg("--dir")
        .arg(dir)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&stdout).into_owned() + &String::from_utf8_lossy(&stderr);
    (status.code(), text)
}

#[test]
fn an_intact_match_replays() {
    let dir = tempfile::tempdir().unwrap();
    write_match(dir.path(), false);
    let (code, text) = replay(dir.path());
    assert_eq!(code, Some(0), "{text}");
    assert!(
        text.contains("OK: ") && text.contains("12 hashes"),
        "{text}"
    );
    // 제한 시간을 적지 않던 때의 기록이면 대조하지 못했다고 말한다.
    assert!(
        text.contains("does not say the time limit") && text.contains("the scenario"),
        "{text}"
    );
    let mut log = CommandLog::open(&dir.path().join(LOG_FILE)).unwrap().log;
    log.append_limit(300, None).unwrap();
    let (code, text) = replay(dir.path());
    assert_eq!(code, Some(0), "{text}");
    assert!(!text.contains("note: "), "{text}");
}

#[test]
fn a_wrong_hash_is_reported_at_its_tick() {
    let dir = tempfile::tempdir().unwrap();
    write_match(dir.path(), true);
    let (code, text) = replay(dir.path());
    assert_eq!(code, Some(1), "{text}");
    assert!(
        text.contains("FAILED: state hash mismatch at tick 120"),
        "{text}"
    );
}

#[test]
fn a_damaged_record_in_the_middle_is_reported() {
    let dir = tempfile::tempdir().unwrap();
    write_match(dir.path(), false);
    let path = dir.path().join(LOG_FILE);
    let mut bytes = std::fs::read(&path).unwrap();
    let third = bytes.len() / 3;
    bytes[third] ^= 0x40;
    std::fs::write(&path, bytes).unwrap();
    let (code, text) = replay(dir.path());
    assert_eq!(code, Some(1), "{text}");
    assert!(
        text.contains("FAILED: ") && text.contains("is corrupt"),
        "{text}"
    );
}

/// 끝이 망가진 기록은 서버가 열 때 그만큼 잘린다. 맞는 데까지는 OK이지만 그것을 알린다.
#[test]
fn a_damaged_end_is_told() {
    let dir = tempfile::tempdir().unwrap();
    write_match(dir.path(), false);
    let path = dir.path().join(LOG_FILE);
    let whole = std::fs::read(&path).unwrap();
    // 마지막 레코드(틱 288의 해시나 그 뒤의 명령)의 체크섬.
    let mut bytes = whole.clone();
    let last = bytes.len() - 1;
    bytes[last] ^= 0x40;
    std::fs::write(&path, &bytes).unwrap();
    let (code, text) = replay(dir.path());
    assert_eq!(code, Some(0), "{text}");
    let cut = CommandLog::open(&path).unwrap().torn_bytes;
    assert!(cut > 0);
    let note = format!("note: the last {cut} bytes of the log do not read");
    assert!(text.contains("OK: ") && text.contains(&note), "{text}");

    std::fs::write(&path, &whole).unwrap();
    let (_, text) = replay(dir.path());
    assert!(!text.contains("do not read"), "{text}");
}

#[test]
fn a_directory_without_a_log_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let (code, text) = replay(dir.path());
    assert_eq!(code, Some(2), "{text}");
}

/// `--data`를 주지 않으면 레포의 루트에서 띄운다고 보고 `data`를 읽는다(README의 실행 방법).
#[test]
fn from_the_repository_root_the_data_needs_no_option() {
    let dir = tempfile::tempdir().unwrap();
    write_match(dir.path(), false);
    let output = Command::new(env!("CARGO_BIN_EXE_sandtable-replay"))
        .current_dir(data_dir().join(".."))
        .arg("--dir")
        .arg(dir.path())
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout).into_owned()
        + &String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(0), "{text}");
}
