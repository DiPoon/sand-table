//! Go 서버가 쓴 방 디렉토리(`testdata/reference/persist/`)를 읽고, 같은 내용을 러스트로
//! 다시 쓰면 바이트까지 같은지 본다. 저장 형식이 Go와 같다는 것을 지킨다(docs/rust-plan.md
//! §3). Go를 지운 뒤에도 형식이 바뀌는 순간 이 테스트가 알린다.
//!
//! 파일을 뽑는 Go 테스트는 `server/internal/persist/reference_test.go`의
//! `TestWritePersistReference`다: 격자(12×8, 진영 셋, 진영마다 사단 20), 시드 42, 스크립트
//! 시드 7, 명령 비율 30‰, 100틱, 해시는 24틱마다, 스냅샷은 48틱과 96틱. 로그는 틱 100의
//! 명령 레코드로 끝난다.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::{Path, PathBuf};

use persist::{
    CommandLog, LOG_FILE, SNAPSHOT_DIR, read_log, read_snapshot, snapshot_files, verify_dir,
    write_snapshot,
};
use sim::testkit::grid;

fn go_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/reference/persist")
}

#[test]
fn the_go_command_log_is_rewritten_byte_for_byte() {
    let go_log = go_dir().join(LOG_FILE);
    let log = read_log(&go_log).unwrap();
    // 마지막 해시는 틱 96이고, 그 뒤에 틱 100의 명령 레코드가 하나 더 있다.
    assert_eq!(log.records.last().unwrap().tick(), 100);

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(LOG_FILE);
    let mut rewritten = CommandLog::create(&path, &log.header).unwrap();
    for record in &log.records {
        rewritten.append(record).unwrap();
    }
    rewritten.sync().unwrap();
    assert!(
        fs::read(&path).unwrap() == fs::read(&go_log).unwrap(),
        "the Rust log differs from the Go log"
    );
}

#[test]
fn the_go_snapshots_are_rewritten_byte_for_byte() {
    let go_snapshots = snapshot_files(&go_dir().join(SNAPSHOT_DIR));
    assert_eq!(go_snapshots.len(), 2);
    let dir = tempfile::tempdir().unwrap();
    for go_file in &go_snapshots {
        let (snapshot, state) = read_snapshot(go_file).unwrap();
        // 상태를 다시 인코딩해도 같은 바이트다(정규 인코딩).
        assert_eq!(state.to_bytes(), snapshot.state);
        write_snapshot(dir.path(), &snapshot, 3).unwrap();
        let name = go_file.file_name().unwrap();
        assert!(
            fs::read(dir.path().join(name)).unwrap() == fs::read(go_file).unwrap(),
            "{} differs",
            go_file.display()
        );
    }
}

#[test]
fn the_go_match_directory_verifies() {
    let report = verify_dir(grid(12, 8, 3, 20), &go_dir()).unwrap();
    assert_eq!(
        (report.last_tick, report.hashes, report.snapshots),
        (100, 4, 2)
    );
}
