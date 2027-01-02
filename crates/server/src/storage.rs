//! 방의 영속성: 명령 로그를 쓰고, 해시를 남기고, 스냅샷을 넘기고, 시작할 때 복구한다
//! (persistence.md). 파일 형식은 `persist` 크레이트가 다룬다. 여기는 "언제 무엇을 쓰는가"다.
//!
//! 이 파일의 함수는 디스크를 기다린다(쓰기, `fsync`). 방의 루프는 이것들을
//! `tokio::task::block_in_place` 안에서 부른다. 이유는 `room_loop` 모듈의 주석에 있다.

use std::fs::File;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::thread::JoinHandle;
use std::time::Duration;

use persist::{
    CommandLog, Header, LOG_FILE, LimitFrom, MatchLock, NewLog, PersistError, Record, SNAPSHOT_DIR,
    Snapshot, create_dir, load_latest_snapshot, new_log, replace_file, replay,
    set_aside_snapshots_after, settle_time_limit, snapshot_files, sync_dir, sync_parent,
    write_snapshot, write_time_limit,
};
use serde::{Deserialize, Serialize};
use sim::{Command, Engine, Hash, State};

/// 남겨 두는 스냅샷의 수(persistence.md §4).
const KEEP_SNAPSHOTS: usize = 3;

/// 판의 이름을 적어 두는 파일.
const KEY_FILE: &str = "match.key";

/// 상대가 맡은 진영의 키를 한 줄에 하나씩 적어 두는 파일.
const OPPONENTS_FILE: &str = "opponents";

/// 대전으로 시작한 판에만 있는 파일. 대전을 누르기 전의 방([`BeforeVersus`])을 JSON으로 적는다.
const VERSUS_FILE: &str = "versus";

/// 대전을 누르기 전의 방. 대전을 하던 사람들이 모두 나가면 이대로 돌아간다.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BeforeVersus {
    /// 지도(시나리오의 이름).
    pub scenario: String,
    /// 제한 시간(틱). 0은 없음이다. 이 칸이 없으면 그 지도의 것이다.
    #[serde(default)]
    time_limit: Option<u64>,
    /// 빈 나라를 상대가 맡는가.
    pub fill: bool,
}

impl BeforeVersus {
    /// 지도 `scenario`에서 제한 시간이 `limit`이던 방.
    pub fn new(scenario: &str, limit: Option<u64>, fill: bool) -> Self {
        Self {
            scenario: scenario.into(),
            time_limit: Some(limit.unwrap_or(0)),
            fill,
        }
    }

    /// 제한 시간. 적혀 있지 않으면 그 지도의 것(`of_map`)이다.
    pub fn limit(&self, of_map: Option<u64>) -> Option<u64> {
        match self.time_limit {
            Some(ticks) => Some(ticks).filter(|&ticks| ticks > 0),
            None => of_map,
        }
    }
}

/// 방을 열지 못한 이유.
#[derive(Debug, thiserror::Error)]
pub enum OpenError {
    /// 설정이 틀렸다.
    #[error("{0}")]
    Config(&'static str),
    /// 로그나 스냅샷을 읽고 쓰지 못했다.
    #[error(transparent)]
    Persist(#[from] PersistError),
    /// 로그가 다른 데이터, 시나리오, 규칙 코드로 쓰였다.
    #[error(
        "match {match_id}: the log in {} was written with different data, scenario or rule \
         version; move the directory away to start a new match",
        dir.display()
    )]
    OtherMatch {
        /// 방의 이름.
        match_id: String,
        /// 방의 디렉토리.
        dir: PathBuf,
    },
    /// 로그를 다시 돌리다가 해시가 어긋났다.
    #[error("match {match_id}: recovery failed: {source}")]
    Recovery {
        /// 방의 이름.
        match_id: String,
        /// 무엇이 어긋났는가. 상자(`Box`)에 담아 힙에 둔다: `PersistError`가 커서 그대로
        /// 담으면 이 오류를 돌려주는 모든 `Result`가 커진다(clippy의 `result_large_err`.
        /// 윈도우에서는 경로 타입이 더 커서 상한을 넘었다).
        source: Box<PersistError>,
    },
}

/// 복구한 결과를 운영자에게 알릴 것들. 방이 로그로 남긴다.
#[derive(Debug, Default)]
pub struct RecoveryNotes {
    /// 망가진 끝에서 잘라 낸 바이트 수.
    pub torn_bytes: u64,
    /// 로그보다 새 스냅샷이라 옆으로 옮긴 파일.
    pub set_aside: Vec<PathBuf>,
    /// 고르지 않은 스냅샷과 그 이유.
    pub skipped: Vec<String>,
    /// 어디서부터 다시 돌렸는가: 스냅샷의 틱. 처음 상태에서면 `None`.
    pub from_snapshot: Option<u64>,
    /// 다시 돌린 레코드의 수.
    pub records: usize,
    /// 판의 제한 시간을 어디에서 알았는가.
    pub limit_from: LimitFrom,
    /// 그 제한 시간. 호스트가 끝낸 판이면 다시 돌린 엔진의 것은 끝낸 틱이라 이것과 다르다.
    pub limit: Option<u64>,
}

/// 방 하나의 명령 로그와 스냅샷.
#[derive(Debug)]
pub struct Storage {
    /// 방의 디렉토리.
    dir: PathBuf,
    log: CommandLog,
    header: Header,
    hash_interval: u64,
    snapshot_interval: u64,
    /// 이 판의 실제 제한 시간을 로그에 적었는가.
    limit_recorded: bool,
    /// 마지막으로 `HASH` 레코드를 쓴 틱.
    last_hash: u64,
    /// 마지막으로 스냅샷을 넘긴 틱.
    last_snapshot: u64,
    /// 스냅샷을 디스크에 쓰는 스레드와 그 스레드로 가는 채널.
    snapshots: SyncSender<Snapshot>,
    writer: JoinHandle<()>,
    /// 이 판을 여는 서버가 하나뿐이게 하는 잠금.
    lock: MatchLock,
}

impl Storage {
    /// `dir`에 로그가 없으면 새로 만들고 처음 상태를, 있으면 복구한 상태를 돌려준다.
    ///
    /// `header`는 이 서버가 쓸 헤더다. 있는 로그는 시드만 다를 수 있다: 있는 판의 시드는
    /// 서버의 옵션이 아니라 로그의 것을 쓴다(persistence.md §5의 1). 두 간격은 `Room::open`이
    /// 이미 검사했다(0이 아니고, 스냅샷 간격이 해시 간격의 배수다).
    ///
    /// `known`은 이 서버가 여는 지도마다의 헤더다. 지도를 바꾸다가 꺼졌으면 미리 써 둔 로그가 `header`와 다른 지도의 것일 수
    /// 있다.
    pub fn open(
        dir: &Path,
        header: Header,
        known: &[Header],
        engine: &mut Engine,
        hash_interval: u64,
        snapshot_interval: u64,
    ) -> Result<(Storage, State, RecoveryNotes), OpenError> {
        // 무엇이든 읽거나 치우기 전에 잠근다. 다른 서버가 쓰고 있는 로그를 읽으면, 읽은 다음에 그 서버가
        // 덧붙인 것을 망가진 끝으로 알고 자르게 된다.
        let lock = MatchLock::take(dir)?;
        // 새 판을 열다가 꺼졌으면([`Storage::restart`]) 미리 써 둔 로그가 남아 있다. 끝난 판을
        // 이미 옮겼으면 그것이 이 방의 판이고, 아직이거나 쓰다 만 것이면 버린다.
        let next = next_dir(dir);
        match look_at_next(&next, known)? {
            Some(NewLog::Whole) if !exists(dir)? => rename(&next, dir)?,
            Some(_) => remove_next(&next)?,
            None => {}
        }
        create_dir(dir)?;
        // 지난번에 이름을 만들거나 바꾸고 나서 그것을 내리기 전에 멈췄을 수 있다. 다시 열 때 한 번
        // 내려 두면 그때의 이름도 남는다.
        sync_parent(dir)?;
        sync_dir(dir)?;
        let log_path = dir.join(LOG_FILE);
        let snapshot_dir = dir.join(SNAPSHOT_DIR);
        let mut notes = RecoveryNotes::default();

        // 이 판의 제한 시간은 다시 돌리기 전에 넣는다. 헤더의 데이터 해시는 시나리오의 세계로 이미 세었다.
        // 로그만 없어진 자리에서도 넣는다: 새로 시작하는 판이 다음에 열 때와 같은 틱에 끝나게.
        let set_limit = |records: &[Record], engine: &mut Engine| {
            let mut world = engine.world().clone();
            let from = settle_time_limit(dir, records, &mut world);
            if world != *engine.world() {
                *engine = Engine::new(world);
            }
            Ok::<_, PersistError>(from)
        };

        // 첫 로그의 헤더를 쓰다가 꺼졌으면 빈 로그가 남는다. 잃을 것이 없으니 치우고 새로 만든다. 스냅샷이 있으면
        // 돌던 판의 로그가 비워진 것이다. 그때는 아래에서 거부한다.
        if exists(&log_path)?
            && snapshot_files(&snapshot_dir).is_empty()
            && new_log(&log_path, &header)? == Some(NewLog::Torn)
        {
            std::fs::remove_file(&log_path).map_err(io(&log_path))?;
        }

        // 정말 없을 때만 새로 만들고, 볼 수 없으면 그 오류로 멈춘다(옛 Go 서버와 같다).
        let (log, header, state, last_hash, last_snapshot, limit_recorded) = if exists(&log_path)? {
            // 구버전 명령을 손상된 마지막 레코드로 판단해 자르지 않도록, 쓰기 전에 대조한다.
            let existing = persist::read_header(&log_path)?;
            let expected = Header {
                seed: existing.seed,
                ..header
            };
            if existing != expected {
                return Err(OpenError::OtherMatch {
                    match_id: expected.match_id,
                    dir: dir.to_path_buf(),
                });
            }
            let mut opened = CommandLog::open(&log_path)?;
            notes.torn_bytes = opened.torn_bytes;
            let header = opened.header;
            let mut records = opened.records;
            // 시작하자마자 꺼져 한 틱도 남지 않은 판이다. 대기실로 열려 제한 시간을 다시 고를 수 있으므로, 앞에
            // 적은 것을 지운다.
            if !records.is_empty() && records.iter().all(|r| r.tick() == 0) {
                opened.log.clear(&header)?;
                records.clear();
            }
            notes.limit_from = set_limit(&records, engine)?;
            notes.limit = engine.world().time_limit;
            let last_tick = records.last().map_or(0, Record::tick);
            notes.set_aside = set_aside_snapshots_after(&snapshot_dir, last_tick)?;
            let (snapshot, skipped) =
                load_latest_snapshot(&snapshot_dir, &header, last_tick, engine.world());
            notes.skipped = skipped;
            notes.from_snapshot = snapshot.as_ref().map(|s| s.tick);
            notes.records = records.len();
            let mut state = match snapshot {
                Some(state) => state,
                None => engine.initial_state(header.seed),
            };
            replay(engine, &mut state, &records).map_err(|source| OpenError::Recovery {
                match_id: header.match_id.clone(),
                source: Box::new(source),
            })?;
            let last_hash = records
                .iter()
                .filter_map(|r| match r {
                    Record::Hash { tick, .. } => Some(*tick),
                    Record::Commands { .. } | Record::Limit { .. } => None,
                })
                .next_back()
                .unwrap_or(0);
            let last_snapshot = notes.from_snapshot.unwrap_or(0);
            let recorded = notes.limit_from == LimitFrom::Log;
            (
                opened.log,
                header,
                state,
                last_hash,
                last_snapshot,
                recorded,
            )
        } else {
            notes.limit_from = set_limit(&[], engine)?;
            // 로그만 지운 자리에는 지난 판의 스냅샷이 남아 있다. 그대로 두면 새 판이 그 틱을 지난 뒤에 골라진다.
            notes.set_aside = set_aside_snapshots_after(&snapshot_dir, 0)?;
            notes.limit = engine.world().time_limit;
            let log = CommandLog::create(&log_path, &header)?;
            let state = engine.initial_state(header.seed);
            (log, header, state, 0, 0, false)
        };

        let storage = Storage {
            last_hash,
            last_snapshot,
            limit_recorded,
            ..Storage::start(dir, lock, log, header, hash_interval, snapshot_interval)
        };
        Ok((storage, state, notes))
    }

    /// 빈 로그에서 시작한다. 스냅샷을 쓰는 스레드를 띄운다.
    fn start(
        dir: &Path,
        lock: MatchLock,
        log: CommandLog,
        header: Header,
        hash_interval: u64,
        snapshot_interval: u64,
    ) -> Storage {
        let snapshot_dir = dir.join(SNAPSHOT_DIR);
        // 스냅샷은 별도 스레드가 쓴다. 방은 메모리에 인코딩하는 데까지만 한다. 채널의 자리는
        // 둘이다. 디스크가 그보다 느리면 방이 기다린다(스냅샷이 쌓여 메모리가 늘지 않게).
        let (snapshots, queue) = sync_channel::<Snapshot>(2);
        let writer = std::thread::spawn(move || {
            for snapshot in queue {
                if let Err(e) = write_snapshot(&snapshot_dir, &snapshot, KEEP_SNAPSHOTS) {
                    tracing::error!(tick = snapshot.tick, error = %e, "snapshot failed");
                }
            }
        });
        Storage {
            dir: dir.to_path_buf(),
            log,
            header,
            hash_interval,
            snapshot_interval,
            limit_recorded: false,
            last_hash: 0,
            last_snapshot: 0,
            snapshots,
            writer,
            lock,
        }
    }

    /// 방의 디렉토리.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// 명령 로그의 파일. 다시 보기가 읽는다.
    pub(crate) fn log_path(&self) -> PathBuf {
        self.dir.join(LOG_FILE)
    }

    /// 하던 판의 디렉토리를 옆으로 옮기고 `header`의 새 판을 시작한다(persistence.md §5). 시드만 다르거나, 지도까지
    /// 다르다. `state`는 그 판의 지금 상태다. 끝나지 않은 판이어도 된다. 한 틱도 흐르지 않은 대기실이면 남기지 않고 지운다.
    ///
    /// 새 로그를 옆에 다 써 둔 다음에 그 판을 옮긴다. 그래서 어느 순간에 꺼져도, 다시 켜면
    /// 그 판이거나 온전한 새 판이다([`Storage::open`]).
    pub fn restart(self, state: &State, header: Header) -> Result<Storage, PersistError> {
        let dir = self.dir.clone();
        let (hash_interval, snapshot_interval) = (self.hash_interval, self.snapshot_interval);
        // 파일을 모두 닫는다. 윈도우는 열린 파일이 있으면 옮기지 못한다. 잠금은 놓지 않고 새 판이 이어받는다.
        let lock = self.close(state)?;
        let next = next_dir(&dir);
        if look_at_next(&next, std::slice::from_ref(&header))?.is_some() {
            remove_next(&next)?;
        }
        create_dir(&next)?;
        drop(CommandLog::create(&next.join(LOG_FILE), &header)?);
        let kept = set_aside(&dir)?;
        rename(&next, &dir)?;
        if state.tick > 0 {
            tracing::info!(dir = %kept.display(), "the last match was kept");
        } else if let Err(e) = std::fs::remove_dir_all(&kept) {
            // 아무 일도 없던 대기실이 남을 뿐이다.
            tracing::warn!(dir = %kept.display(), error = %e, "an empty lobby was left behind");
        }
        let log = CommandLog::open(&dir.join(LOG_FILE))?.log;
        Ok(Storage::start(
            &dir,
            lock,
            log,
            header,
            hash_interval,
            snapshot_interval,
        ))
    }

    /// 로그에 제한 시간(`LIMIT`)이 있으면 머리도 그런 로그의 것으로 바꾼다. 방을 다 연 다음에 부른다: 거부하는 기록에는
    /// 아무것도 쓰지 않는다.
    ///
    /// 머리를 바꾸지 않고 `LIMIT`을 적던 빌드가 있었다. 그런 로그는 더 앞의 빌드가 열면 잘린다. 끝난 판은 다시 틱을
    /// 돌지 않으므로, 열 때가 아니면 바꿀 때가 없다.
    pub fn mark_log(&mut self) -> Result<(), PersistError> {
        match self.limit_recorded {
            true => self.log.mark(),
            false => Ok(()),
        }
    }

    /// 판을 가리키는 이름. 판의 디렉토리에 한 번 적어 두므로, 서버를 껐다 켜도 같은 판이면 같다.
    /// 아직 없으면 `fresh`로 정하고, 그 내용과 이름이 디스크에 닿은 뒤에 돌아온다.
    pub fn match_key(&self, fresh: String) -> Result<String, PersistError> {
        let path = self.dir.join(KEY_FILE);
        if exists(&path)? {
            return std::fs::read_to_string(&path).map_err(io(&path));
        }
        File::create(&path)
            .and_then(|mut file| {
                file.write_all(fresh.as_bytes())?;
                file.sync_all()
            })
            .map_err(io(&path))?;
        sync_dir(&self.dir)?;
        Ok(fresh)
    }

    /// 대기실에서 고른 제한 시간을 적어 둔다. 첫 틱을 돌리기 전에 부른다. 그다음부터는 로그의 것이 기준이다
    /// ([`Storage::before_step`]).
    pub fn save_time_limit(&self, limit: Option<u64>) -> Result<(), PersistError> {
        write_time_limit(&self.dir, limit)
    }

    /// 상대가 맡은 진영의 키를 적어 둔다. 첫 틱을 돌리기 전과, 상대가 맡던 나라를 비워 둘 때 부른다: 서버를 껐다 켰을 때 사람의 나라와
    /// 가리는 데 쓴다. 판의 상태와 리플레이에는 쓰지 않는다.
    pub fn save_opponents(&self, keys: &[&str]) -> Result<(), PersistError> {
        let path = self.dir.join(OPPONENTS_FILE);
        let lines: String = keys.iter().map(|key| format!("{key}\n")).collect();
        replace_file(&path, lines.as_bytes())
    }

    /// 적어 둔 진영의 키. 상대가 생기기 전의 판이라 파일이 없거나, 읽을 수 없으면 비어 있다.
    pub fn opponents(&self) -> Vec<String> {
        let lines = self.read_setting(OPPONENTS_FILE, |bytes| {
            String::from_utf8(bytes).map_err(|e| e.to_string())
        });
        let lines = lines.unwrap_or_default();
        lines.lines().map(str::to_owned).collect()
    }

    /// 판의 설정을 적어 둔 파일을 `parse`로 읽는다. 없거나 읽을 수 없으면 `None`이고, 읽을 수 없으면 경고를 남긴다.
    ///
    /// 판은 로그와 스냅샷으로 온전하다. 곁의 파일 하나가 깨졌다고 하던 판을 열지 못하면 안 된다.
    fn read_setting<T>(
        &self,
        name: &str,
        parse: impl FnOnce(Vec<u8>) -> Result<T, String>,
    ) -> Option<T> {
        let path = self.dir.join(name);
        let read = match std::fs::read(&path) {
            Err(e) if e.kind() == ErrorKind::NotFound => return None,
            Err(e) => Err(e.to_string()),
            Ok(bytes) => parse(bytes),
        };
        read.inspect_err(|error| {
            tracing::warn!(path = %path.display(), error, "a file of the match was not read, so it goes on without it");
        })
        .ok()
    }

    /// 대전으로 시작한 판이면 누르기 전의 방을 적어 둔다. 아니면 `None`이고, 남은 파일을 지운다: 대전이 첫 틱을 적기 전에
    /// 꺼졌으면 같은 디렉토리에서 보통 판이 시작할 수 있다. 첫 틱을 돌리기 전에 부른다.
    pub fn save_versus(&self, before: Option<&BeforeVersus>) -> Result<(), PersistError> {
        let path = self.dir.join(VERSUS_FILE);
        if let Some(before) = before {
            let text = serde_json::to_vec(before).expect("이름과 참거짓뿐이라 늘 적을 수 있다");
            return replace_file(&path, &text);
        }
        if exists(&path)? {
            std::fs::remove_file(&path).map_err(io(&path))?;
            sync_dir(&self.dir)?;
        }
        Ok(())
    }

    /// 대전으로 시작한 판이면 누르기 전의 방. 보통 판이나, 이 파일이 생기기 전의 판이거나, 읽을 수 없으면 `None`이다.
    pub fn versus(&self) -> Option<BeforeVersus> {
        self.read_setting(VERSUS_FILE, |bytes| {
            serde_json::from_slice(&bytes).map_err(|e| e.to_string())
        })
    }

    /// 한 틱의 명령을 그 틱을 돌리기 **전에** 적는다(write-ahead). 명령이 없으면 쓰지 않는다.
    ///
    /// 이 판의 실제 제한 시간(`limit`)이 아직 로그에 없으면 그것부터 적는다. 새 판의 첫 틱과, 그 레코드가 생기기
    /// 전의 판을 이어 돌리는 첫 틱이다.
    pub fn before_step(
        &mut self,
        tick: u64,
        commands: &[Command],
        limit: Option<u64>,
    ) -> Result<(), PersistError> {
        if !self.limit_recorded {
            self.log.append_limit(tick - 1, limit)?;
            self.limit_recorded = true;
        }
        if commands.is_empty() {
            return Ok(());
        }
        self.log.append_commands(tick, commands)
    }

    /// 틱이 끝난 뒤: 해시 주기면 해시를 적고 `fsync`하며, 스냅샷 주기면 스냅샷을 넘긴다.
    pub fn after_step(&mut self, state: &State) -> Result<(), PersistError> {
        if state.tick.is_multiple_of(self.hash_interval) {
            let snapshot = state.tick.is_multiple_of(self.snapshot_interval);
            self.persist_hash(state, snapshot)?;
        }
        Ok(())
    }

    /// 상태 해시를 적고 `fsync`한 뒤, `snapshot`이면 스냅샷을 넘긴다. 스냅샷을 쓰기 전에
    /// 로그는 늘 그 틱까지 디스크에 닿아 있다(persistence.md §4의 순서 불변식).
    fn persist_hash(&mut self, state: &State, snapshot: bool) -> Result<(), PersistError> {
        let encoded = state.to_bytes();
        let hash = Hash::of(&encoded);
        self.log.append_hash(state.tick, hash)?;
        self.log.sync()?;
        self.last_hash = state.tick;
        if snapshot {
            self.queue_snapshot(state.tick, hash, encoded);
        }
        Ok(())
    }

    fn queue_snapshot(&mut self, tick: u64, state_hash: Hash, state: Vec<u8>) {
        let snapshot = Snapshot {
            sim_version: self.header.sim_version,
            match_id: self.header.match_id.clone(),
            data_hash: self.header.data_hash,
            tick,
            state_hash,
            state,
        };
        // 쓰는 스레드가 멈췄다면(패닉) 스냅샷을 잃을 뿐이다. 로그가 원본이므로 판은 이어 간다.
        if self.snapshots.send(snapshot).is_err() {
            tracing::error!(tick, "the snapshot writer has stopped");
        }
        self.last_snapshot = tick;
    }

    /// 마지막 틱의 해시와 스냅샷을 남긴다. 이미 있으면 다시 쓰지 않는다. 판이 끝난 틱에 부르면,
    /// 그 뒤에 서버가 꺼져도 끝난 판으로 다시 열린다.
    pub fn seal(&mut self, state: &State) -> Result<(), PersistError> {
        if state.tick > self.last_hash {
            return self.persist_hash(state, true);
        }
        if state.tick > self.last_snapshot {
            // 이 틱의 해시는 이미 적혀 있고 디스크에 닿았다.
            let encoded = state.to_bytes();
            let hash = Hash::of(&encoded);
            self.queue_snapshot(state.tick, hash, encoded);
        }
        Ok(())
    }

    /// 호스트가 이 틱에서 판을 끝냈다고 적는다. 디스크에 닿은 뒤에 돌아온다. `limit`은 그 전까지의 제한 시간이다.
    pub fn stop(&mut self, state: &State, limit: Option<u64>) -> Result<(), PersistError> {
        if !self.limit_recorded {
            // 제한 시간을 적지 않던 때의 기록이다. 원래의 것이 먼저 있어야 어느 것이 끝낸 것인지 안다.
            self.log.append_limit(state.tick, limit)?;
            self.limit_recorded = true;
        }
        self.log.append_limit(state.tick, Some(state.tick))?;
        self.log.sync()?;
        self.seal(state)
    }

    /// 정상 종료: 마지막 틱을 남기고([`Storage::seal`]), 스냅샷이 다 쓰이기를 기다린 뒤 로그를
    /// `fsync`한다. 판의 잠금은 그다음에 풀린다.
    pub fn shutdown(self, state: &State) -> Result<(), PersistError> {
        self.close(state).map(drop)
    }

    /// 로그와 스냅샷을 다 쓰고 닫는다. 아직 쥐고 있는 잠금을 돌려준다.
    fn close(mut self, state: &State) -> Result<MatchLock, PersistError> {
        let result = self.seal(state);
        // 채널을 닫으면 쓰는 스레드가 남은 스냅샷을 다 쓰고 끝난다.
        let Storage {
            mut log,
            snapshots,
            writer,
            lock,
            ..
        } = self;
        drop(snapshots);
        if writer.join().is_err() {
            tracing::error!("the snapshot writer panicked");
        }
        result.and(log.sync())?;
        Ok(lock)
    }
}

/// 방의 디렉토리를 `<디렉토리>.finished/<번호>`로 옮기고 그 자리를 돌려준다. 이름을 한 번 바꾸는
/// 것이라, 도중에 꺼져도 판이 반만 옮겨지는 일은 없다.
fn set_aside(dir: &Path) -> Result<PathBuf, PersistError> {
    let shelf = beside(dir, "finished");
    create_dir(&shelf)?;
    let mut number = 1;
    let kept = loop {
        let kept = shelf.join(format!("{number:04}"));
        if !exists(&kept)? {
            break kept;
        }
        number += 1;
    };
    rename(dir, &kept)?;
    Ok(kept)
}

/// `dir`에 있는 판의 지도(시나리오의 이름). 판이 없거나 그 로그의 머리를 읽을 수 없으면 `None`이다: 까닭은 여는 쪽이 말한다.
///
/// 새 판을 열다가 꺼져 방의 디렉토리가 없으면, 미리 써 둔 새 판의 것이다([`Storage::restart`]).
pub fn saved_scenario(dir: &Path) -> Result<Option<String>, PersistError> {
    let home = match exists(dir)? {
        true => dir.to_path_buf(),
        false => next_dir(dir),
    };
    let header = persist::read_header(&home.join(LOG_FILE));
    Ok(header.ok().map(|header| header.scenario))
}

/// 새 판의 로그를 미리 써 두는 자리. 끝난 판을 옮긴 뒤에 이름만 바꿔 방의 디렉토리로 쓴다.
fn next_dir(dir: &Path) -> PathBuf {
    beside(dir, "next")
}

/// 새 판을 미리 써 두는 자리에 무엇이 있는가. 없으면 `None`이다.
///
/// 부르는 쪽이 지우거나 이어받으므로, 그래도 **잃을 것이 없는 것만** 돌려준다: 이 방의 헤더(`known` 가운데 하나이고, 시드는
/// 달라도 된다)만 있는 새 로그와 그것을 쓰다 만 것(빈 자리도). [`Storage::restart`]가 이름을 바꾸기 전에
/// 남기는 것은 이뿐이다. 레코드가 하나라도 있거나 모르는 것이 있으면, 같은 이름의 판이어도 오류다.
fn look_at_next(next: &Path, known: &[Header]) -> Result<Option<NewLog>, PersistError> {
    let taken = |reason: String| {
        Err(PersistError::NextTaken {
            dir: next.to_path_buf(),
            match_id: known
                .first()
                .map(|h| h.match_id.clone())
                .unwrap_or_default(),
            reason,
        })
    };
    // 링크를 따라가지 않는다. 링크는 이 방이 만든 것이 아니다.
    match std::fs::symlink_metadata(next) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io(next)(e)),
        Ok(found) if !found.is_dir() => return taken("it is not a directory".into()),
        Ok(_) => {}
    }
    let mut found = NewLog::Torn;
    for entry in std::fs::read_dir(next).map_err(io(next))? {
        let entry = entry.map_err(io(next))?;
        let path = entry.path();
        if entry.file_name() != LOG_FILE || !entry.file_type().map_err(io(&path))?.is_file() {
            return taken(format!("it holds {:?}", entry.file_name()));
        }
        let mut seen = None;
        for header in known {
            // 쓰다 만 것은 여러 지도의 것으로 보일 수 있다. 다 쓰인 것은 하나뿐이다.
            match new_log(&path, header)? {
                Some(NewLog::Whole) => seen = Some(NewLog::Whole),
                Some(NewLog::Torn) => seen = seen.or(Some(NewLog::Torn)),
                None => {}
            }
        }
        match seen {
            Some(log) => found = log,
            None => return taken("its log is not a new, empty one of this match".into()),
        }
    }
    Ok(Some(found))
}

/// [`look_at_next`]가 잃을 것이 없다고 한 자리를 치운다. 본 것만 지운다: 그 사이에 다른 것이 생겼으면
/// 디렉토리를 지우지 못하고 오류가 난다.
fn remove_next(next: &Path) -> Result<(), PersistError> {
    let log = next.join(LOG_FILE);
    if exists(&log)? {
        std::fs::remove_file(&log).map_err(io(&log))?;
    }
    std::fs::remove_dir(next).map_err(io(next))
}

/// `<디렉토리>.<이름>`.
fn beside(dir: &Path, name: &str) -> PathBuf {
    let mut path = dir.as_os_str().to_owned();
    path.push(".");
    path.push(name);
    PathBuf::from(path)
}

/// 디렉토리를 옮긴다. 윈도우에서는 백신이나 탐색기가 방금 쓴 파일을 잠깐 열고 있으면 옮기지
/// 못하므로, 1초 동안 다시 해 본다. 바뀐 이름이 디스크에 닿은 뒤에 돌아온다.
fn rename(from: &Path, to: &Path) -> Result<(), PersistError> {
    let mut tries = 10;
    loop {
        match std::fs::rename(from, to) {
            Ok(()) => break,
            Err(_) if tries > 0 => tries -= 1,
            Err(e) => return Err(io(from)(e)),
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    // 다른 디렉토리로 옮겼으면 양쪽 모두 바뀌었다. 새 자리를 먼저 내려, 그 사이에 꺼져도 어느 한쪽에는
    // 이름이 남게 한다.
    sync_parent(to)?;
    if from.parent() != to.parent() {
        sync_parent(from)?;
    }
    Ok(())
}

/// 정말 없을 때만 거짓이다. `Path::exists`는 권한 같은 오류도 "없음"으로 본다.
fn exists(path: &Path) -> Result<bool, PersistError> {
    path.try_exists().map_err(io(path))
}

/// 입출력 오류에 어느 파일인지를 붙인다.
fn io(path: &Path) -> impl FnOnce(std::io::Error) -> PersistError {
    let path = path.to_path_buf();
    move |source| PersistError::Io { path, source }
}
