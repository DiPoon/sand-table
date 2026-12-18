//! 새로 만든 파일과 바꾼 이름이 디스크에 남게 디렉토리를 내리는가(persistence.md §3의 "내구성").
//!
//! 전원이 나가는 것은 흉내 내지 못한다. 대신 읽을 권한이 없는 디렉토리를 쓴다: 그 안에 파일을 만들고
//! 이름을 바꿀 수는 있지만, 내리려면 열어야 하므로 거기서만 실패한다. 그래서 오류가 나면 내리려 했다는
//! 것이고, 그 실패를 넘기지 않았다는 것이다. 윈도우에는 그런 권한이 없고, 디렉토리를 내리지도 않는다.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]
#![cfg(unix)]

mod common;

use std::fs::{self, File, Permissions};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use common::{header, record, world};
use persist::{
    CommandLog, LOG_FILE, PersistError, SNAPSHOT_DIR, create_dir, read_header, read_snapshot,
    snapshot_files, write_snapshot,
};

/// `dir`을 읽지 못하게 해 둔 채로 `act`를 부른다.
fn unreadable<T>(dir: &Path, act: impl FnOnce() -> T) -> T {
    fs::set_permissions(dir, Permissions::from_mode(0o300)).unwrap();
    assert!(
        File::open(dir).is_err(),
        "root reads everything; run the tests as another user"
    );
    let result = act();
    fs::set_permissions(dir, Permissions::from_mode(0o700)).unwrap();
    result
}

/// `dir`을 내리다 실패했는가. 무엇을 하다 그랬고 무엇을 하면 되는지도 적혀 있다.
fn failed_at<T: std::fmt::Debug>(result: Result<T, PersistError>, at: &Path) {
    assert!(
        matches!(&result, Err(PersistError::SyncDir { dir, .. }) if dir == at),
        "{result:?}"
    );
    let said = result.unwrap_err().to_string();
    assert!(said.starts_with(&format!("{}: cannot sync this directory", at.display())));
    assert!(said.ends_with("keep the match records on another disk"));
}

#[test]
fn a_new_log_syncs_its_directory() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(LOG_FILE);
    let header = header(&world());
    failed_at(
        unreadable(dir.path(), || CommandLog::create(&path, &header)),
        dir.path(),
    );
    // 파일은 다 쓰였다. 실패한 것은 그 이름을 내리는 일뿐이다.
    assert_eq!(read_header(&path).unwrap(), header);
}

#[test]
fn a_snapshot_syncs_its_directory() {
    let recorded = tempfile::tempdir().unwrap();
    record(recorded.path(), 8, &[4, 8]);
    let files = snapshot_files(&recorded.path().join(SNAPSHOT_DIR));
    let [old, new] = [0, 1].map(|i| read_snapshot(&files[i]).unwrap().0);

    let dir = tempfile::tempdir().unwrap();
    write_snapshot(dir.path(), &old, 1).unwrap();
    failed_at(
        unreadable(dir.path(), || write_snapshot(dir.path(), &new, 1)),
        dir.path(),
    );
    // 스냅샷은 다 쓰였다. 실패한 것은 그 이름을 내리는 일뿐이다.
    let files = snapshot_files(dir.path());
    assert_eq!(read_snapshot(files.last().unwrap()).unwrap().0, new);
}

#[test]
fn a_new_directory_syncs_the_one_it_is_in() {
    let home = tempfile::tempdir().unwrap();
    let inner = home.path().join("state/match");
    failed_at(unreadable(home.path(), || create_dir(&inner)), home.path());
    assert!(!inner.exists());
    create_dir(&inner).unwrap();
    assert!(inner.is_dir());
    // 이미 있으면 할 일이 없다.
    unreadable(home.path(), || create_dir(&inner)).unwrap();
}
