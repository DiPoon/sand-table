//! 참가자가 맡겨 둔 계획([`Kept`])을 판의 디렉토리에 적고 되읽는다(persistence.md §7).
//!
//! 파일은 따로 도는 스레드가 쓴다. 방은 새것을 넘기기만 하고 기다리지 않으므로, 디스크가 느려도 틱이 늦어지지 않는다. 진영마다
//! 마지막 것만 남으므로 아무리 자주 맡겨도 쌓이지 않고, 한 번 쓴 다음에는 잠깐 쉬므로 디스크를 쉴 새 없이 쓰지도 않는다.
//!
//! 판의 기록과 달리 디스크에 닿기를(`fsync`) 기다리지 않는다. 마지막 몇 개를 잃어도 판은 그대로이고, 다시 접속한 화면이 번호를
//! 견줘 되돌아간 것을 안다.

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use sim::{FactionId, Hash};

/// 맡겨 둔 계획을 두는 디렉토리.
const PLANS_DIR: &str = "plans";
/// 한 번 쓰고 다음에 쓸 때까지 쉬는 시간.
const REST: Duration = Duration::from_millis(100);

/// 맡아 둔 계획 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kept {
    /// 맡긴 쪽이 붙인 번호.
    pub serial: u32,
    /// 계획. 서버는 읽지 않는다.
    pub plans: Arc<[u8]>,
}

/// 파일을 쓰는 스레드와 그리로 가는 통로. 버리면 남은 것을 다 쓰고 끝난다.
#[derive(Debug)]
pub(crate) struct Shelf {
    shared: Arc<Shared>,
    writer: Option<JoinHandle<()>>,
}

#[derive(Debug, Default)]
struct Shared {
    waiting: Mutex<Waiting>,
    changed: Condvar,
}

/// 아직 쓰지 않은 것.
#[derive(Debug, Default)]
struct Waiting {
    /// 진영마다 마지막 것.
    kept: BTreeMap<FactionId, Kept>,
    closing: bool,
}

impl Shared {
    fn waiting(&self) -> MutexGuard<'_, Waiting> {
        // 잠근 채 멈추는 코드가 없지만, 멈췄더라도 담긴 것은 온전하다.
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Shelf {
    /// 이름이 `match_key`인 판의 디렉토리 `dir`을 연다. 진영마다 적혀 있던 것도 돌려준다. 읽지 못하거나 다른 판의 것이면 없는
    /// 것으로 본다: 계획이 비어도 판은 이어 할 수 있다.
    pub(crate) fn open(dir: &Path, match_key: &str, factions: usize) -> (Self, Vec<Option<Kept>>) {
        let dir = dir.join(PLANS_DIR);
        let kept = (0..factions).map(|index| {
            let path = path_of(&dir, FactionId::from_index(index));
            let bytes = match std::fs::read(&path) {
                Ok(bytes) => bytes,
                Err(e) if e.kind() == ErrorKind::NotFound => return None,
                Err(e) => {
                    tracing::warn!(path = %path.display(), error = %e, "kept plans were not read");
                    return None;
                }
            };
            let kept = decode(&bytes, match_key);
            if kept.is_none() {
                tracing::warn!(path = %path.display(), "kept plans are damaged or of another match");
            }
            kept
        });
        let kept = kept.collect();
        let shared = Arc::new(Shared::default());
        let (match_key, given) = (match_key.to_owned(), Arc::clone(&shared));
        let writer = std::thread::spawn(move || write_all(&dir, &match_key, &given));
        let shelf = Self {
            shared,
            writer: Some(writer),
        };
        (shelf, kept)
    }

    /// 이 진영의 것을 바꾼다. 기다리지 않는다.
    pub(crate) fn put(&self, faction: FactionId, kept: Kept) {
        self.shared.waiting().kept.insert(faction, kept);
        self.shared.changed.notify_one();
    }
}

impl Drop for Shelf {
    fn drop(&mut self) {
        self.shared.waiting().closing = true;
        self.shared.changed.notify_one();
        if self.writer.take().is_some_and(|w| w.join().is_err()) {
            tracing::error!("the writer of kept plans panicked");
        }
    }
}

/// 쓰는 스레드가 하는 일.
fn write_all(dir: &Path, match_key: &str, shared: &Shared) {
    loop {
        let empty = |waiting: &mut Waiting| waiting.kept.is_empty() && !waiting.closing;
        let waiting = shared.changed.wait_while(shared.waiting(), empty);
        let mut waiting = waiting.unwrap_or_else(PoisonError::into_inner);
        let kept = std::mem::take(&mut waiting.kept);
        drop(waiting); // 쓰는 동안에는 잠그지 않는다
        if kept.is_empty() {
            return; // 닫는 중이고 남은 것이 없다
        }
        for (faction, kept) in kept {
            let path = path_of(dir, faction);
            if let Err(e) = write(dir, &path, &encode(&kept, match_key)) {
                tracing::error!(path = %path.display(), error = %e, "kept plans were not written");
            }
        }
        let open = |waiting: &mut Waiting| !waiting.closing;
        drop(
            shared
                .changed
                .wait_timeout_while(shared.waiting(), REST, open),
        );
    }
}

/// 옆에 다 쓴 다음 이름을 바꾼다. 서버가 어느 순간에 꺼져도 앞의 것이나 새것이 온전히 남는다. 디스크에 내려가기를 기다리지는 않으므로
/// 전원이 나가면 둘 다 잃을 수 있다. 그때는 해시가 맞지 않아 없는 것으로 본다.
fn write(dir: &Path, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let draft = path.with_extension("new");
    std::fs::write(&draft, bytes)?;
    std::fs::rename(&draft, path)
}

fn path_of(dir: &Path, faction: FactionId) -> PathBuf {
    dir.join(faction.get().to_string())
}

/// 뒤의 것 모두의 해시, 번호, 판의 이름의 길이, 판의 이름, 계획.
fn encode(kept: &Kept, match_key: &str) -> Vec<u8> {
    let length = u32::try_from(match_key.len()).expect("판의 이름은 서른두 글자다");
    let mut body = Vec::with_capacity(kept.plans.len() + match_key.len() + 8);
    body.extend(kept.serial.to_le_bytes());
    body.extend(length.to_le_bytes());
    body.extend(match_key.as_bytes());
    body.extend(&kept.plans[..]);
    [&Hash::of(&body).0[..], &body].concat()
}

fn decode(bytes: &[u8], match_key: &str) -> Option<Kept> {
    let (hash, body) = bytes.split_first_chunk::<32>()?;
    if Hash::of(body).0 != *hash {
        return None;
    }
    let (serial, rest) = body.split_first_chunk::<4>()?;
    let (length, rest) = rest.split_first_chunk::<4>()?;
    let length = usize::try_from(u32::from_le_bytes(*length)).ok()?;
    let (key, plans) = rest.split_at_checked(length)?;
    (key == match_key.as_bytes()).then(|| Kept {
        serial: u32::from_le_bytes(*serial),
        plans: plans.into(),
    })
}
