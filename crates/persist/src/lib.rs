//! # persist: 명령 로그와 스냅샷
//!
//! 같은 데이터 + 같은 시드 + 같은 명령 = 같은 상태다. 그래서 **명령 로그가 원본**이고,
//! 스냅샷은 복구를 빠르게 하는 캐시이며, 해시는 둘이 어긋났는지 보는 수단이다.
//! 파일의 형식과 복구의 규칙은 persistence.md에 있다.
//!
//! ```text
//! <state-dir>/<match-id>.lock 이 판을 연 서버가 잠가 두는 빈 파일
//! <state-dir>/<match-id>/
//! ├── commands.log            명령 + 해시. 끝에만 덧붙인다
//! └── snapshots/
//!     └── 000000000720.snap   파일 이름 = 틱
//! ```
//!
//! 이 크레이트의 함수는 모두 동기(synchronous)다. 파일을 다 쓰거나 읽은 뒤에 돌아온다.
//! 비동기 서버가 이것을 어떻게 부르는지는 `server` 크레이트의 `storage`와 `room_loop` 모듈에 있다.
//!
//! ## 읽는 순서
//!
//! 1. `frame`: 레코드 하나를 감싸는 틀 `[길이][본문][CRC32C]`.
//! 2. [`log`]: 명령 로그. 헤더, 레코드, 쓰기, 읽기, 끝이 잘린 로그를 알아보는 법.
//! 3. [`snapshot`]: 스냅샷 파일. 쓰기(임시 파일 → 이름 바꾸기), 읽기, 고르기.
//! 4. [`mod@replay`]: 로그를 다시 돌려 해시를 대조한다. 복구와 `sandtable-replay`가 쓴다.
//! 5. [`tape`]: 메모리에 둔 기록. 끝난 판의 다시 보기가 쓴다.
//! 6. `dir`: 새로 만든 파일과 바꾼 이름이 디스크에 남게 디렉토리를 내린다.
//! 7. `limit`: 판의 제한 시간. 로그의 것과, 대기실에서 고른 것을 적어 두는 파일.
//! 8. `lock`: 같은 판을 서버 둘이 열지 못하게 하는 잠금.
//! 9. [`PersistError`]: 실패의 종류.

mod dir;
mod error;
mod frame;
mod limit;
mod lock;
pub mod log;
pub mod replay;
pub mod snapshot;
pub mod tape;

pub use dir::{create_dir, replace_file, sync_dir, sync_parent};
pub use error::PersistError;
pub use limit::{LimitFrom, settle_time_limit, write_time_limit};
pub use lock::MatchLock;
pub use log::{
    CommandLog, Header, LogContents, MAX_HEADER_LEN, NewLog, OpenedLog, Record, new_log,
    read_header, read_log,
};
pub use replay::{Report, replay, stop_now, verify_dir};
pub use snapshot::{
    Snapshot, load_latest_snapshot, read_snapshot, set_aside_snapshots_after, snapshot_files,
    write_snapshot,
};
pub use tape::Tape;

/// 명령 로그의 파일 이름.
pub const LOG_FILE: &str = "commands.log";

/// 스냅샷을 두는 디렉토리의 이름.
pub const SNAPSHOT_DIR: &str = "snapshots";
