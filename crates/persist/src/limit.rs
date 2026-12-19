//! 판의 제한 시간. 판의 규칙 가운데 시나리오가 아니라 사람이 정하는 것은 이것 하나다.
//!
//! 헤더의 데이터 해시는 시나리오의 세계로 센다. 실제 값은 첫 틱을 돌리기 전에 로그에 적고(`LIMIT` 레코드),
//! 로그를 다시 돌리기 전에 세계에 넣는다(persistence.md §1, §5). 그 전까지, 곧 대기실에서 고른 값은 판의
//! 디렉토리의 파일에 적어 둔다.

use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use sim::World;

use crate::dir::sync_dir;
use crate::error::PersistError;
use crate::log::Record;

/// 고른 제한 시간을 적어 두는 파일. 틱의 수를 십진수로 적고, 0은 제한이 없다는 뜻이다.
const LIMIT_FILE: &str = "time-limit";

fn io(path: &Path) -> impl FnOnce(std::io::Error) -> PersistError {
    let path: PathBuf = path.to_path_buf();
    move |source| PersistError::Io { path, source }
}

/// 대기실에서 고른 제한 시간을 파일에 적는다. 첫 틱을 돌리기 전에 부른다. 디스크에 닿은 뒤에 돌아온다.
///
/// 다 쓴 다음에 이름을 바꾼다. 어느 순간에 꺼져도 앞의 값이거나 새 값이지, 쓰다 만 것이 아니다.
pub fn write_time_limit(dir: &Path, limit: Option<u64>) -> Result<(), PersistError> {
    let path = dir.join(LIMIT_FILE);
    let temporary = dir.join(format!("{LIMIT_FILE}.tmp"));
    let text = format!("{}\n", limit.unwrap_or(0));
    let mut file = File::create(&temporary).map_err(io(&temporary))?;
    file.write_all(text.as_bytes())
        .and_then(|()| file.sync_all())
        .map_err(io(&temporary))?;
    drop(file); // 윈도우는 열린 파일의 이름을 바꾸지 못한다.
    fs::rename(&temporary, &path).map_err(io(&path))?;
    sync_dir(dir)
}

/// 파일에 적어 둔 제한 시간. 파일이 없으면 바깥의 `None`이고, 제한이 없다고 적었으면 안의 `None`이다.
fn read_time_limit(dir: &Path) -> Result<Option<Option<u64>>, PersistError> {
    let path = dir.join(LIMIT_FILE);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io(&path)(e)),
    };
    let ticks: u64 = text
        .trim()
        .parse()
        .map_err(|_| PersistError::TimeLimit(path))?;
    Ok(Some((ticks != 0).then_some(ticks)))
}

/// 판의 제한 시간을 어디에서 알았는가([`settle_time_limit`]).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum LimitFrom {
    /// 로그의 `LIMIT` 레코드. 판을 돌린 값이다.
    Log,
    /// 로그에 없어 파일의 것을 썼다.
    File,
    /// 로그에도 파일에도 없어 시나리오의 것을 썼다.
    #[default]
    Scenario,
}

/// 이 판의 제한 시간을 정해 `world`에 넣고, 어디에서 알았는지 돌려준다.
///
/// 로그에 적힌 것이 기준이다. 파일은 첫 틱 전까지만 쓰는 것이라, 로그와 다르면 누가 고쳤거나 다른 판의 것이다.
/// 짐작하지 않고 오류를 돌려준다. `LIMIT`이 없는 로그는 시작하지 않은 판이거나 그 레코드가 생기기 전의 판이다.
/// 로그 안의 `LIMIT`끼리 다른 것은 [`crate::replay()`]가 본다.
pub fn settle_time_limit(
    dir: &Path,
    records: &[Record],
    world: &mut World,
) -> Result<LimitFrom, PersistError> {
    let recorded = records.iter().find_map(|r| match r {
        Record::Limit { limit, .. } => Some(*limit),
        _ => None,
    });
    let (limit, from) = match (recorded, read_time_limit(dir)?) {
        (Some(log), Some(file)) if file != log => {
            return Err(PersistError::OtherTimeLimit {
                path: dir.join(LIMIT_FILE),
                file: file.unwrap_or(0),
                log: log.unwrap_or(0),
            });
        }
        (Some(log), _) => (log, LimitFrom::Log),
        (None, Some(file)) => (file, LimitFrom::File),
        (None, None) => return Ok(LimitFrom::Scenario),
    };
    world.time_limit = limit;
    Ok(from)
}
