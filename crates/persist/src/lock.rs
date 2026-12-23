//! 판의 잠금: 같은 판을 서버 둘이 함께 열지 못하게 한다(persistence.md §5).
//!
//! 로그는 끝에만 덧붙이는 파일이고, 서버는 어디까지 썼는지를 스스로 기억한다. 서버 둘이 같은 로그를
//! 열면 하나가 자르거나 덧붙인 것을 다른 하나가 모르고 덮어써, 판을 다시 열 수 없게 된다.

use std::fs::{File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::dir::create_dir;
use crate::error::PersistError;

/// 판 하나의 잠금. 이 값이 있는 동안 다른 서버는 같은 판을 열지 못한다.
///
/// 잠금은 파일이 있느냐가 아니라 운영체제가 열린 파일에 걸어 두는 표시다. 이 값이 버려지면(`Drop`)
/// 파일이 닫히며 풀리고, 프로세스가 갑자기 죽어도 운영체제가 파일을 닫으며 푼다. 그래서 남은 파일은
/// 다음 시작을 막지 않는다.
///
/// 파일을 지우지는 않는다. 지우면, 지우기 전의 파일을 열어 둔 서버와 새로 만든 파일을 연 서버가 저마다
/// 잠글 수 있다.
#[derive(Debug)]
pub struct MatchLock {
    /// 읽거나 쓰지 않는다. 열어 두는 것이 잠금이다.
    _file: File,
}

impl MatchLock {
    /// 판의 디렉토리 `dir`을 잠근다. 다른 서버가 잠가 두었으면 [`PersistError::InUse`]다.
    ///
    /// 잠금 파일은 디렉토리 안이 아니라 옆에 둔다(`<dir>.lock`). 새 판을 열 때 디렉토리를 통째로
    /// 옮기기 때문이다. 로그 자체를 잠그지도 않는다. 윈도우에서는 잠근 파일을 다른 프로그램이 읽지
    /// 못해, 돌고 있는 판을 `sandtable-replay`로 볼 수 없게 된다.
    pub fn take(dir: &Path) -> Result<MatchLock, PersistError> {
        if let Some(parent) = dir.parent() {
            create_dir(parent)?;
        }
        let mut path = dir.as_os_str().to_owned();
        path.push(".lock");
        let path = PathBuf::from(path);
        let file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .map_err(|e| PersistError::io(&path, e))?;
        // 윈도우는 죽은 프로세스의 잠금을 조금 늦게 풀 수 있다. 1초 동안 다시 해 본다.
        let mut tries = 10;
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(MatchLock { _file: file }),
                Err(TryLockError::WouldBlock) if tries > 0 => tries -= 1,
                Err(TryLockError::WouldBlock) => {
                    return Err(PersistError::InUse {
                        dir: dir.to_path_buf(),
                        lock: path,
                    });
                }
                Err(TryLockError::Error(source)) => {
                    return Err(PersistError::Lock { path, source });
                }
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}
