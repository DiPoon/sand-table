//! 기준 방 디렉토리(`testdata/reference/persist/`: 명령 로그와 스냅샷 둘)로 저장 형식을
//! 지킨다(docs/rust-plan.md §3, §6).
//!
//! 이 파일들은 처음에 옛 Go 서버가 썼다(R2). 러스트가 같은 판을 기록하면 바이트까지 같은 파일이
//! 나오므로, Go를 지운 뒤에도 "저장 형식이 옛 Go 서버와 같다"가 이 파일들로 지켜진다. 형식이
//! 바뀌는 순간 여기서 걸린다. 형식을 일부러 바꾸는 날에는 환경 변수 `SANDTABLE_WRITE_REFERENCE`를
//! 두고 다시 쓴다(`sim::testkit::reference::REGENERATE`).
//!
//! 판: 격자(12×8, 진영 셋, 진영마다 사단 20), 시드 42, 스크립트 시드 7, 명령 비율 30‰, 100틱,
//! 해시는 24틱마다, 스냅샷은 48틱과 96틱. 로그는 틱 100의 명령 레코드로 끝난다.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use persist::{
    CommandLog, LOG_FILE, SNAPSHOT_DIR, read_log, read_snapshot, snapshot_files, verify_dir,
    write_snapshot,
};
use sim::testkit::reference::{REGENERATE, WRITE_VAR};

fn reference_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/reference/persist")
}

/// 기준 방 디렉토리의 판을 `dir`에 기록한다.
fn record_reference(dir: &Path) {
    common::record(dir, 100, &[48, 96]);
}

/// 디렉토리 안의 모든 파일. `dir`에서 본 상대 경로이고 이름 순서다. 하위 디렉토리(`snapshots/`)
/// 안까지 본다. 대조할 때 남는 파일이 있으면 알아채려고 확장자를 가리지 않는다.
fn files_in(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut pending = vec![PathBuf::new()];
    while let Some(relative) = pending.pop() {
        for entry in fs::read_dir(dir.join(&relative)).unwrap() {
            let entry = entry.unwrap();
            let path = relative.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                pending.push(path);
            } else {
                files.push(path);
            }
        }
    }
    files.sort();
    files
}

#[test]
fn persist_reference_is_current() {
    let reference = reference_dir();
    if std::env::var_os(WRITE_VAR).is_some_and(|v| !v.is_empty()) {
        // 쓰는 날에는 대조하지 않으므로 통과한다. 모르고 켜 둔 것이 아닌지 알 수 있게 알린다.
        eprintln!("{WRITE_VAR} is set: wrote {}", reference.display());
        // 옛 스냅샷이 남지 않게 통째로 지우고 다시 쓴다.
        if reference.exists() {
            fs::remove_dir_all(&reference).unwrap();
        }
        fs::create_dir_all(&reference).unwrap();
        record_reference(&reference);
        return;
    }
    let fresh = tempfile::tempdir().unwrap();
    record_reference(fresh.path());
    let files = files_in(fresh.path());
    assert_eq!(
        files,
        files_in(&reference),
        "testdata/reference/persist has other files than a fresh recording. If the format \
         changed on purpose, write the reference again (that also removes stray files): \
         {REGENERATE}"
    );
    for file in &files {
        assert!(
            fs::read(fresh.path().join(file)).unwrap() == fs::read(reference.join(file)).unwrap(),
            "{} is not what the server writes now. If the format changed on purpose, write the \
             reference again: {REGENERATE}",
            file.display()
        );
    }
}

#[test]
fn the_reference_command_log_is_rewritten_byte_for_byte() {
    let reference_log = reference_dir().join(LOG_FILE);
    let log = read_log(&reference_log).unwrap();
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
        fs::read(&path).unwrap() == fs::read(&reference_log).unwrap(),
        "the rewritten log differs from the reference log"
    );
}

#[test]
fn the_reference_snapshots_are_rewritten_byte_for_byte() {
    let reference_snapshots = snapshot_files(&reference_dir().join(SNAPSHOT_DIR));
    assert_eq!(reference_snapshots.len(), 2);
    let dir = tempfile::tempdir().unwrap();
    for reference_file in &reference_snapshots {
        let (snapshot, state) = read_snapshot(reference_file).unwrap();
        // 상태를 다시 인코딩해도 같은 바이트다(정규 인코딩).
        assert_eq!(state.to_bytes(), snapshot.state);
        write_snapshot(dir.path(), &snapshot, 3).unwrap();
        let name = reference_file.file_name().unwrap();
        assert!(
            fs::read(dir.path().join(name)).unwrap() == fs::read(reference_file).unwrap(),
            "{} differs",
            reference_file.display()
        );
    }
}

#[test]
fn the_reference_match_directory_verifies() {
    let report = verify_dir(common::world(), &reference_dir()).unwrap();
    assert_eq!(
        (report.last_tick, report.hashes, report.snapshots),
        (100, 4, 2)
    );
}
