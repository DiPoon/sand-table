//! 스냅샷(persistence.md §4).
//!
//! 파일 하나에 한 틱의 상태가 있다: 매직 8바이트 뒤에 틀 하나. 틀의 본문은 헤더(규칙 코드의
//! 번호, 방의 이름, 데이터 해시, 틱, 상태 해시)와 상태의 정규 인코딩이다. 파일 이름은
//! 틱을 열두 자리로 적은 것(`000000000720.snap`)이라, 이름의 사전순이 틱의 순서다.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use sim::{Decoder, Encoder, Hash, State, World};

use crate::dir::{create_dir, sync_dir};
use crate::error::PersistError;
use crate::frame;
use crate::log::Header;

/// 스냅샷 파일의 맨 앞 8바이트.
const MAGIC: &[u8; 8] = b"STSNAP1\0";

/// 스냅샷 파일 하나의 내용.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    /// 규칙 코드의 번호.
    pub sim_version: u32,
    /// 방의 이름.
    pub match_id: String,
    /// 세계의 데이터 해시.
    pub data_hash: Hash,
    /// 틱.
    pub tick: u64,
    /// `state`의 상태 해시.
    pub state_hash: Hash,
    /// 상태의 정규 인코딩.
    pub state: Vec<u8>,
}

impl Snapshot {
    fn encode(&self) -> Vec<u8> {
        let Snapshot {
            sim_version,
            match_id,
            data_hash,
            tick,
            state_hash,
            state,
        } = self;
        let mut e = Encoder::new();
        e.u32(*sim_version);
        e.str(match_id);
        e.hash(data_hash);
        e.u64(*tick);
        e.hash(state_hash);
        e.bytes(state);
        e.into_bytes()
    }

    fn decode(payload: &[u8]) -> Option<Snapshot> {
        let mut d = Decoder::new(payload);
        let snapshot = Snapshot {
            sim_version: d.u32().ok()?,
            match_id: d.str().ok()?,
            data_hash: d.hash().ok()?,
            tick: d.u64().ok()?,
            state_hash: d.hash().ok()?,
            state: d.bytes().ok()?.to_vec(),
        };
        d.finish().ok()?;
        Some(snapshot)
    }
}

/// 스냅샷 파일의 이름.
fn file_name(tick: u64) -> String {
    format!("{tick:012}.snap")
}

/// 스냅샷을 쓴다. 쓰다 만 파일이 남지 않게 임시 파일에 쓰고 `fsync`한 뒤 이름을 바꾼다.
/// 바꾼 이름이 디스크에 닿은 다음에 가장 새 `keep`개만 남기고 지운다.
pub fn write_snapshot(dir: &Path, snapshot: &Snapshot, keep: usize) -> Result<(), PersistError> {
    create_dir(dir)?;
    let mut bytes = MAGIC.to_vec();
    frame::append(&mut bytes, &snapshot.encode());

    let path = dir.join(file_name(snapshot.tick));
    let temporary = path.with_extension("snap.tmp");
    let written = write_and_sync(&temporary, &bytes).and_then(|()| fs::rename(&temporary, &path));
    if let Err(e) = written {
        // 남은 임시 파일은 지운다. 지우지 못해도 다음 읽기가 `.snap`만 보므로 해가 없다.
        let _ = fs::remove_file(&temporary);
        return Err(PersistError::io(&path, e));
    }
    sync_dir(dir)?;

    let files = snapshot_files(dir);
    for old in files.iter().take(files.len().saturating_sub(keep)) {
        // 오래된 스냅샷을 지우지 못해도 판은 이어 갈 수 있다. 다음에 다시 지운다.
        let _ = fs::remove_file(old);
    }
    Ok(())
}

fn write_and_sync(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut file = fs::File::create(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// 스냅샷 파일 하나를 읽고 검증한다: 매직, CRC, 상태의 틱과 해시.
///
/// 상태가 세계에 맞는지는 보지 않는다. 세계를 아는 [`load_latest_snapshot`]이 본다.
pub fn read_snapshot(path: &Path) -> Result<(Snapshot, State), PersistError> {
    let bytes = fs::read(path).map_err(|e| PersistError::io(path, e))?;
    let corrupt = || PersistError::CorruptSnapshot(path.to_path_buf());
    let rest = bytes.strip_prefix(MAGIC.as_slice()).ok_or_else(corrupt)?;
    let (payload, rest) = frame::split(rest).ok_or_else(corrupt)?;
    if !rest.is_empty() {
        return Err(corrupt());
    }
    let snapshot = Snapshot::decode(payload).ok_or_else(corrupt)?;
    let state = State::decode(&snapshot.state).map_err(|_| corrupt())?;
    if state.tick != snapshot.tick || state.hash() != snapshot.state_hash {
        return Err(corrupt());
    }
    Ok((snapshot, state))
}

/// `dir`의 스냅샷 파일. 오래된 것(틱이 작은 것)부터. 디렉토리가 없으면 비어 있다.
pub fn snapshot_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| path.extension().is_some_and(|ext| ext == "snap"))
        .collect();
    files.sort();
    files
}

/// 파일 이름에서 틱을 읽는다. 이 크레이트가 붙인 이름이 아니면 `None`이다.
fn tick_of(path: &Path) -> Option<u64> {
    path.file_stem()?.to_str()?.parse().ok()
}

/// `tick`보다 뒤의 스냅샷을 `<이름>.orphaned`로 옮겨 [`load_latest_snapshot`]이 고르지 않게
/// 하고, 옮긴 경로를 돌려준다.
///
/// 로그보다 새 스냅샷은 로그가 더는 담고 있지 않은 과거의 것이다(로그의 끝을 잘라 냈다).
/// 그대로 두면 판이 그 틱을 다시 지난 뒤에 골라져, 새 과거를 그 스냅샷에서 다시 돌리다가
/// 실패한다.
pub fn set_aside_snapshots_after(dir: &Path, tick: u64) -> Result<Vec<PathBuf>, PersistError> {
    let mut moved = Vec::new();
    for path in snapshot_files(dir) {
        if tick_of(&path).is_none_or(|t| t <= tick) {
            continue;
        }
        let orphaned = path.with_extension("snap.orphaned");
        fs::rename(&path, &orphaned).map_err(|e| PersistError::io(&path, e))?;
        moved.push(orphaned);
    }
    if !moved.is_empty() {
        sync_dir(dir)?;
    }
    Ok(moved)
}

/// `header`의 판에 속하고 `max_tick`보다 뒤가 아닌, 가장 새 온전한 스냅샷의 상태.
///
/// 없으면 `None`이다. 건너뛴 파일과 그 이유를 두 번째 값으로 돌려준다(복구가 경고로 남긴다).
pub fn load_latest_snapshot(
    dir: &Path,
    header: &Header,
    max_tick: u64,
    world: &World,
) -> (Option<State>, Vec<String>) {
    let mut skipped = Vec::new();
    for path in snapshot_files(dir).iter().rev() {
        let shown = path.display();
        match read_snapshot(path) {
            Err(e) => skipped.push(e.to_string()),
            Ok((snapshot, state)) => {
                let same_match = snapshot.sim_version == header.sim_version
                    && snapshot.match_id == header.match_id
                    && snapshot.data_hash == header.data_hash
                    && state.seed == header.seed;
                if !same_match {
                    skipped.push(format!(
                        "{shown}: belongs to another match, data or version"
                    ));
                } else if snapshot.tick > max_tick {
                    skipped.push(format!("{shown}: newer than the command log"));
                } else if let Err(e) = state.check(world) {
                    skipped.push(format!("{shown}: {e}"));
                } else {
                    return (Some(state), skipped);
                }
            }
        }
    }
    (None, skipped)
}
