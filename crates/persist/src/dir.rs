//! 디렉토리를 디스크에 내린다(persistence.md §3의 "내구성").
//!
//! 파일의 `fsync`는 파일의 내용만 내린다. 파일의 이름은 그것이 든 디렉토리의 내용이라, 파일을 새로
//! 만들거나 이름을 바꾼 뒤에는 디렉토리도 내려야 전원이 나가도 그 이름이 남는다.

use std::fs::{self, File};
use std::io::ErrorKind;
use std::path::Path;

use crate::error::PersistError;

/// 디렉토리의 항목(새 파일, 바뀐 이름)이 디스크에 닿을 때까지 기다린다(`fsync`).
///
/// 윈도우에서는 아무것도 하지 않는다. 거기서 디렉토리는 읽기 전용으로만 열리고, 그런 핸들은 내릴
/// 수 없다.
pub fn sync_dir(dir: &Path) -> Result<(), PersistError> {
    if cfg!(windows) {
        return Ok(());
    }
    File::open(dir)
        .and_then(|dir| dir.sync_all())
        .map_err(|source| PersistError::SyncDir {
            dir: dir.to_path_buf(),
            source,
        })
}

/// `path`가 든 디렉토리를 내린다([`sync_dir`]).
pub fn sync_parent(path: &Path) -> Result<(), PersistError> {
    match path.parent() {
        // 이름만 있는 상대 경로(`commands.log`)의 부모는 빈 경로다. 지금 디렉토리라는 뜻이다.
        Some(parent) if parent.as_os_str().is_empty() => sync_dir(Path::new(".")),
        Some(parent) => sync_dir(parent),
        // 뿌리(`/`)는 든 곳이 없다.
        None => Ok(()),
    }
}

/// 디렉토리를 없는 윗단계부터 만들고, 만든 것마다 그 이름이 디스크에 닿게 한다. 이미 있으면 아무것도
/// 하지 않는다.
pub fn create_dir(path: &Path) -> Result<(), PersistError> {
    if path.as_os_str().is_empty() || path.is_dir() {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        create_dir(parent)?;
    }
    match fs::create_dir(path) {
        // 그 사이에 다른 프로그램이 만들었다.
        Err(e) if e.kind() == ErrorKind::AlreadyExists && path.is_dir() => Ok(()),
        Err(e) => Err(PersistError::io(path, e)),
        Ok(()) => sync_parent(path),
    }
}
