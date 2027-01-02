//! 판의 제한 시간. 판의 규칙 가운데 시나리오가 아니라 사람이 정하는 것은 이것 하나다.
//!
//! 헤더의 데이터 해시는 시나리오의 세계로 센다. 실제 값은 첫 틱을 돌리기 전에 로그에 적고(`LIMIT` 레코드),
//! 로그를 다시 돌리기 전에 세계에 넣는다(persistence.md §1, §5). 그 전까지, 곧 대기실에서 고른 값은 판의
//! 디렉토리의 파일에 적어 둔다.

use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use sim::World;

use crate::dir::replace_file;
use crate::error::PersistError;
use crate::log::Record;

/// 고른 제한 시간을 적어 두는 파일. 틱의 수를 십진수로 적고, 0은 제한이 없다는 뜻이다.
const LIMIT_FILE: &str = "time-limit";

/// 대기실에서 고른 제한 시간을 파일에 적는다. 첫 틱을 돌리기 전에 부른다. 디스크에 닿은 뒤에 돌아온다.
pub fn write_time_limit(dir: &Path, limit: Option<u64>) -> Result<(), PersistError> {
    let text = format!("{}\n", limit.unwrap_or(0));
    replace_file(&dir.join(LIMIT_FILE), text.as_bytes())
}

/// 파일에 적어 둔 제한 시간. 파일이 없거나 읽을 수 없으면 바깥의 `None`이고, 제한이 없다고 적었으면 안의 `None`이다.
fn read_time_limit(dir: &Path) -> Option<Option<u64>> {
    let path = dir.join(LIMIT_FILE);
    let text = match fs::read_to_string(&path) {
        Err(e) if e.kind() == ErrorKind::NotFound => return None,
        read => read.map_err(|e| e.to_string()),
    };
    let ticks = text.and_then(|text| text.trim().parse::<u64>().map_err(|e| e.to_string()));
    match ticks {
        Ok(ticks) => Some((ticks != 0).then_some(ticks)),
        Err(error) => {
            tracing::warn!(path = %path.display(), error, "the time limit of the match was not read");
            None
        }
    }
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
/// 로그에 적힌 것이 기준이다. 파일은 첫 틱 전까지만 쓰는 것이라, 로그와 다르거나 읽을 수 없으면 경고만 남긴다: 곁의 파일
/// 하나가 깨졌다고 하던 판을 열지 못하면 안 된다. `LIMIT`이 없는 로그는 시작하지 않은 판이다: 그 레코드가 생기기
/// 전의 판은 [`sim::SIM_VERSION`]이 낮아 이 빌드로 열리지 않는다.
/// 로그 안의 `LIMIT`끼리 다른 것은 [`crate::replay()`]가 본다.
pub fn settle_time_limit(dir: &Path, records: &[Record], world: &mut World) -> LimitFrom {
    let recorded = records.iter().find_map(|r| match r {
        Record::Limit { limit, .. } => Some(*limit),
        _ => None,
    });
    let file = read_time_limit(dir);
    if let (Some(log), Some(file)) = (recorded, file)
        && file != log
    {
        let (file, log) = (file.unwrap_or(0), log.unwrap_or(0));
        tracing::warn!(dir = %dir.display(), file, log, "the time-limit file is not what the match was played with");
    }
    let (limit, from) = match (recorded, file) {
        (Some(log), _) => (log, LimitFrom::Log),
        (None, Some(file)) => (file, LimitFrom::File),
        (None, None) => return LimitFrom::Scenario,
    };
    world.time_limit = limit;
    from
}
