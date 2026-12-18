//! 호스트가 고른 제한 시간. 판의 규칙 가운데 시나리오가 아니라 사람이 정하는 것은 이것 하나다.
//!
//! 헤더의 데이터 해시는 시나리오의 세계로 센다. 고른 값은 판의 디렉토리에 따로 적어 두고, 로그를 다시
//! 돌리기 전에 세계에 넣는다(persistence.md §1, §5).

use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use sim::World;

use crate::dir::sync_dir;
use crate::error::PersistError;

/// 고른 제한 시간을 적어 두는 파일. 틱의 수를 십진수로 적고, 0은 제한이 없다는 뜻이다.
const LIMIT_FILE: &str = "time-limit";

fn io(path: &Path) -> impl FnOnce(std::io::Error) -> PersistError {
    let path: PathBuf = path.to_path_buf();
    move |source| PersistError::Io { path, source }
}

/// 이 판의 제한 시간을 적는다. 첫 틱을 돌리기 전에 부른다. 디스크에 닿은 뒤에 돌아온다.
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

/// 적어 둔 제한 시간을 세계에 넣는다. 적어 둔 것이 없으면 시나리오의 것 그대로다.
pub fn apply_time_limit(dir: &Path, world: &mut World) -> Result<(), PersistError> {
    let path = dir.join(LIMIT_FILE);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(io(&path)(e)),
    };
    let ticks: u64 = text
        .trim()
        .parse()
        .map_err(|_| PersistError::TimeLimit(path))?;
    world.time_limit = (ticks != 0).then_some(ticks);
    Ok(())
}
