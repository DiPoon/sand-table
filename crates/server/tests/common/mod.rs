//! 여러 테스트 파일이 함께 쓰는 것. 파일 하나가 아니라 디렉토리로 두면 cargo가 이것을 테스트 파일로 세지 않는다.

use std::path::{Path, PathBuf};

/// 임시 디렉토리 안의 판 하나의 자리. 버리면 모두 지워진다.
///
/// 서버는 판의 디렉토리 옆에도 파일을 둔다(잠금, 새 판). 임시 디렉토리 자체를 판으로 쓰면 그것들이 남는다.
pub struct MatchDir {
    _home: tempfile::TempDir,
    path: PathBuf,
}

impl MatchDir {
    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// 비어 있는 판의 디렉토리.
pub fn match_dir() -> MatchDir {
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join("m");
    std::fs::create_dir(&path).unwrap();
    MatchDir { _home: home, path }
}
