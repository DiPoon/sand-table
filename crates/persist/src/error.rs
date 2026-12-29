//! 영속성의 실패.

use std::io;
use std::path::PathBuf;

use sim::Hash;

/// 영속성의 실패. 문구는 영어이고, 운영자가 무엇을 해야 하는지까지 적는다.
#[derive(Debug, thiserror::Error)]
pub enum PersistError {
    /// 파일을 읽거나 쓰지 못했다.
    #[error("{path}: {source}")]
    Io {
        /// 파일.
        path: PathBuf,
        /// 운영체제가 알린 오류.
        source: io::Error,
    },

    /// 디렉토리의 항목(새 파일, 바뀐 이름)을 디스크에 내리지 못했다(persistence.md §3의 "내구성").
    #[error(
        "{dir}: cannot sync this directory to disk, so a power cut could lose the files just made \
         in it: {source}. If its file system cannot sync directories, keep the match records on \
         another disk"
    )]
    SyncDir {
        /// 디렉토리.
        dir: PathBuf,
        /// 운영체제가 알린 오류.
        source: io::Error,
    },

    /// 다른 서버가 이 판을 열어 두었다([`crate::MatchLock`]).
    #[error(
        "{dir}: another server has this match open ({lock} is locked). This one has not touched \
         the match. Go on with that server or stop it first; for a match of its own, start this \
         one with another --match or --state-dir"
    )]
    InUse {
        /// 판의 디렉토리.
        dir: PathBuf,
        /// 잠금 파일.
        lock: PathBuf,
    },

    /// 판을 잠글 수 없다. 잠그지 않고 열면 서버 둘이 같은 로그를 망가뜨릴 수 있다.
    #[error(
        "{path}: cannot lock this file, so a second server could open the same match and ruin its \
         record: {source}. If its file system has no file locks, keep the match records on \
         another disk"
    )]
    Lock {
        /// 잠금 파일.
        path: PathBuf,
        /// 운영체제가 알린 오류.
        source: io::Error,
    },

    /// 판의 제한 시간을 적어 둔 파일을 읽을 수 없다. 짐작해서 돌리면 판이 다른 틱에 끝난다.
    #[error("{0}: not a number of ticks; write the time limit of this match there, 0 for none")]
    TimeLimit(PathBuf),

    /// 따로 적어 둔 제한 시간이 로그의 것과 다르다. 어느 쪽인지 짐작하면 판이 다른 틱에 끝난다.
    #[error(
        "{path}: says {file} ticks, but the log of this match says {log} (0 for none); the log is \
         what the match was played with, so remove the file or put {log} there"
    )]
    OtherTimeLimit {
        /// 따로 적어 둔 파일.
        path: PathBuf,
        /// 파일의 값.
        file: u64,
        /// 로그의 값.
        log: u64,
    },

    /// 로그가 말하는 제한 시간이 돌리고 있는 것과 다르다.
    #[error(
        "the LIMIT record at tick {tick} says {log} ticks, but the match goes by {used} (0 for none)"
    )]
    LimitChanged {
        /// 레코드의 틱.
        tick: u64,
        /// 그 레코드의 값.
        log: u64,
        /// 돌리고 있는 값.
        used: u64,
    },

    /// 명령 로그의 매직이 맞지 않는다.
    #[error("{0}: not a command log")]
    NotALog(PathBuf),

    /// 명령 로그이지만 이 빌드가 모르는 꼴이다.
    #[error("{0}: this log was written by a newer build; open it with that one")]
    NewerLog(PathBuf),

    /// 명령 로그의 헤더가 망가졌다.
    #[error("{0}: corrupt header")]
    CorruptHeader(PathBuf),

    /// 새 로그의 헤더가 너무 길다(`MAX_HEADER_LEN`). 방 이름이나 시나리오 이름이 너무 길다.
    #[error("{0}: the log header is too long; use a shorter match ID or scenario name")]
    HeaderTooLarge(PathBuf),

    /// 새 판을 미리 써 두는 자리에, 지우면 잃을 것이 있거나 무엇인지 모르는 것이 있다
    /// (persistence.md §5).
    #[error(
        "{dir}: match {match_id} writes its next match here, but {reason}; \
         move the directory away to go on"
    )]
    NextTaken {
        /// 그 자리.
        dir: PathBuf,
        /// 방의 이름.
        match_id: String,
        /// 왜 치울 수 없는가.
        reason: String,
    },

    /// 로그 가운데의 레코드가 망가졌고, 그 뒤에 멀쩡한 레코드가 있다(persistence.md §5의 4).
    #[error(
        "{path}: the record at byte {offset} is corrupt, and intact records follow it; \
         refusing to cut them off. Restore the log from a backup or move the match directory away"
    )]
    CorruptRecord {
        /// 로그 파일.
        path: PathBuf,
        /// 망가진 레코드가 시작하는 곳(파일 처음부터의 바이트 수).
        offset: usize,
    },

    /// 레코드의 순서가 틀렸다(persistence.md §3).
    #[error(
        "log records out of order: {kind} at tick {tick} after {previous_kind} at tick {previous_tick}"
    )]
    OutOfOrder {
        /// 레코드의 종류.
        kind: &'static str,
        /// 레코드의 틱.
        tick: u64,
        /// 앞 레코드의 종류.
        previous_kind: &'static str,
        /// 앞 레코드의 틱.
        previous_tick: u64,
    },

    /// 명령이 이 판에 없는 진영의 것이다. 로그가 망가졌거나 다른 도구가 쓴 것이다.
    #[error(
        "a command at tick {tick} is of faction {faction}, but the match has {factions} factions"
    )]
    UnknownFaction {
        /// 레코드의 틱.
        tick: u64,
        /// 명령의 진영 번호.
        faction: u8,
        /// 판의 진영 수.
        factions: usize,
    },

    /// 처음부터 다시 돌리는데, 이미 지난 틱의 레코드가 나왔다.
    #[error("{kind} record for tick {tick} comes after tick {replayed} was replayed")]
    AlreadyReplayed {
        /// 레코드의 종류.
        kind: &'static str,
        /// 레코드의 틱.
        tick: u64,
        /// 이미 돌린 틱.
        replayed: u64,
    },

    /// 끝난 판의 뒤에 레코드가 더 있다. 끝난 판은 나아가지 않으므로 그 틱에 닿지 못한다.
    #[error("the match ended at tick {ended}, but the log goes on to tick {tick}")]
    AfterTheEnd {
        /// 판이 끝난 틱.
        ended: u64,
        /// 레코드의 틱.
        tick: u64,
    },

    /// 다시 돌린 상태의 해시가 기록된 해시와 다르다.
    #[error(
        "state hash mismatch at tick {tick}: got {}, log has {}",
        short(got),
        short(want)
    )]
    Mismatch {
        /// 틱.
        tick: u64,
        /// 다시 돌린 상태의 해시.
        got: Hash,
        /// 기록된 해시.
        want: Hash,
    },

    /// 스냅샷의 상태 해시가 같은 틱의 다시 돌린 상태와 다르다.
    #[error(
        "{path}: state hash mismatch at tick {tick}: got {}, snapshot has {}",
        short(got),
        short(want)
    )]
    SnapshotMismatch {
        /// 스냅샷 파일.
        path: PathBuf,
        /// 틱.
        tick: u64,
        /// 다시 돌린 상태의 해시.
        got: Hash,
        /// 스냅샷의 해시.
        want: Hash,
    },

    /// 스냅샷 파일이 망가졌다(매직, CRC, 인코딩, 상태의 틱이나 해시).
    #[error("{0}: corrupt snapshot")]
    CorruptSnapshot(PathBuf),

    /// 스냅샷이 명령 로그보다 앞선 틱의 것이다.
    #[error("{0}: snapshot is newer than the command log")]
    SnapshotAfterLog(PathBuf),

    /// 로그를 쓴 규칙 코드의 번호가 다르다.
    #[error("log was written by rule version {log}, this build is version {build}")]
    SimVersion {
        /// 로그의 번호.
        log: u32,
        /// 이 빌드의 번호.
        build: u32,
    },

    /// 로그를 쓴 데이터가 다르다.
    #[error("log was written with different data (data hash mismatch)")]
    DataHash,
}

/// 해시의 앞 8바이트(16글자). 오류 문구를 짧게 한다.
fn short(hash: &Hash) -> String {
    hash.to_string()[..16].to_string()
}

impl PersistError {
    /// 파일 입출력의 오류에 경로를 붙인다. `.map_err(|e| PersistError::io(&path, e))`처럼 쓴다.
    pub(crate) fn io(path: &std::path::Path, source: io::Error) -> PersistError {
        PersistError::Io {
            path: path.to_path_buf(),
            source,
        }
    }
}
