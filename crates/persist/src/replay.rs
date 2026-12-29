//! 로그를 다시 돌려 해시를 대조한다(persistence.md §5, §6).

use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use sim::{Command, Engine, Hash, State, World};

use crate::error::PersistError;
use crate::limit::{LimitFrom, settle_time_limit};
use crate::log::{Header, Record, read_log};
use crate::snapshot::{read_snapshot, snapshot_files};
use crate::{LOG_FILE, SNAPSHOT_DIR};

/// `record`가 `previous` 뒤에 올 수 있는지 본다. 틱은 줄어들지 않고, 한 틱의 `COMMANDS`는
/// 많아야 하나이며 그 틱을 돌리기 전에 쓰므로 그 틱의 `HASH`보다 앞선다.
pub(crate) fn check_order(previous: &Record, record: &Record) -> Result<(), PersistError> {
    let goes_back = record.tick() < previous.tick();
    let second_commands =
        matches!(record, Record::Commands { .. }) && record.tick() == previous.tick();
    if goes_back || second_commands {
        return Err(PersistError::OutOfOrder {
            kind: record.kind(),
            tick: record.tick(),
            previous_kind: previous.kind(),
            previous_tick: previous.tick(),
        });
    }
    Ok(())
}

/// `tick`으로 가는 길의 한 틱. 이미 끝난 판이면 더 갈 수 없다.
pub(crate) fn advance(
    engine: &mut Engine,
    state: &mut State,
    commands: &[Command],
    tick: u64,
) -> Result<(), PersistError> {
    if state.is_over(engine.world()) {
        return Err(PersistError::AfterTheEnd {
            ended: state.tick,
            tick,
        });
    }
    // 엔진은 진영의 번호를 믿고 그 자리를 읽는다. 방은 앉은 자리의 진영만 넣지만, 파일에는 무엇이든 적혀 있을 수 있다.
    let factions = engine.world().factions.len();
    if let Some(stray) = commands.iter().find(|c| c.faction.index() >= factions) {
        return Err(PersistError::UnknownFaction {
            tick,
            faction: stray.faction.get(),
            factions,
        });
    }
    engine.step(state, commands);
    Ok(())
}

/// `state`의 틱보다 뒤의 레코드를 적용하고, `state`의 틱부터의 해시를 모두 대조한다.
/// `state`는 마지막 레코드의 틱에서 멈춘다.
///
/// 복구는 스냅샷의 상태를 넘긴다. 그 틱까지의 레코드는 이미 반영된 것이라 건너뛴다.
pub fn replay(
    engine: &mut Engine,
    state: &mut State,
    records: &[Record],
) -> Result<(), PersistError> {
    for (i, record) in records.iter().enumerate() {
        if i > 0 {
            check_order(&records[i - 1], record)?;
        }
        match record {
            Record::Commands { tick, commands } => {
                if *tick <= state.tick {
                    continue;
                }
                // 명령이 없던 틱은 레코드가 없다. 빈 명령으로 돌려 그 틱 앞까지 온다.
                while state.tick + 1 < *tick {
                    advance(engine, state, &[], *tick)?;
                }
                advance(engine, state, commands, *tick)?;
            }
            Record::Hash { tick, hash } => {
                if *tick < state.tick {
                    continue;
                }
                while state.tick < *tick {
                    advance(engine, state, &[], *tick)?;
                }
                let got = state.hash();
                if got != *hash {
                    return Err(PersistError::Mismatch {
                        tick: *tick,
                        got,
                        want: *hash,
                    });
                }
            }
            // 이미 반영된 틱의 것도 본다: 스냅샷에는 제한 시간이 없다.
            Record::Limit { tick, limit } => {
                let used = engine.world().time_limit;
                let stops = *limit == Some(*tick); // 호스트가 이 틱에서 끝냈다
                if *limit != used && !stops {
                    return Err(PersistError::LimitChanged {
                        tick: *tick,
                        log: limit.unwrap_or(0),
                        used: used.unwrap_or(0),
                    });
                }
                while state.tick < *tick {
                    advance(engine, state, &[], *tick)?;
                }
                // 여기까지는 원래의 제한 시간으로 돌았다. 이제부터 끝난 판이다.
                if stops {
                    stop_now(engine, state);
                }
            }
        }
    }
    Ok(())
}

/// 판의 제한 시간을 `state`의 틱으로 당긴다. 제한 시간이 다 된 것과 똑같이 끝난 판이 되고, 판정도 같다(rules.md §10.3).
///
/// 제한 시간은 상태에 들지 않으므로 상태와 그 해시는 그대로다.
pub fn stop_now(engine: &mut Engine, state: &State) {
    let mut world = engine.world().clone();
    world.time_limit = Some(state.tick);
    *engine = Engine::new(world);
}

/// [`verify_dir`]의 결과.
#[derive(Debug)]
pub struct Report {
    /// 로그의 헤더.
    pub header: Header,
    /// 다시 돌린 레코드의 수.
    pub records: usize,
    /// 다시 돌린 마지막 틱.
    pub last_tick: u64,
    /// 대조한 `HASH` 레코드의 수.
    pub hashes: usize,
    /// 대조한 스냅샷의 수.
    pub snapshots: usize,
    /// 마지막 틱의 상태 해시.
    pub final_hash: Hash,
    /// 제한 시간을 어디에서 알았는가. 로그에 없었으면 맞는 값인지 대조하지 못했다.
    pub limit_from: LimitFrom,
    /// 제한 시간이 되기 전에 호스트가 끝낸 판인가.
    pub stopped: bool,
    /// 로그의 끝에서 읽히지 않는 바이트 수. 그 앞까지만 대조했다. 서버로 열면 잘린다.
    pub torn_bytes: u64,
}

/// 방 디렉토리의 명령 로그를 틱 0부터 다시 돌려, 모든 `HASH` 레코드와 모든 스냅샷을
/// 대조한다(`sandtable-replay`, persistence.md §6).
///
/// 틱 0부터 돌리므로 건너뛸 레코드가 없어야 한다. 이미 지난 틱의 레코드는 오류다.
pub fn verify_dir(mut world: World, dir: &Path) -> Result<Report, PersistError> {
    let log = read_log(&dir.join(LOG_FILE))?;
    if log.header.data_hash != world.data_hash() {
        return Err(PersistError::DataHash);
    }
    let limit_from = settle_time_limit(dir, &log.records, &mut world)?;
    let limit = world.time_limit;

    // 오래된 것부터 차례로 대조하며 앞에서 뺀다.
    let mut snapshots = Pending::new();
    for path in snapshot_files(&dir.join(SNAPSHOT_DIR)) {
        let (snapshot, _) = read_snapshot(&path)?;
        snapshots.push_back((snapshot.tick, snapshot.state_hash, path));
    }

    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(log.header.seed);
    let mut report = Report {
        header: log.header,
        records: log.records.len(),
        last_tick: 0,
        hashes: 0,
        snapshots: 0,
        final_hash: state.hash(),
        limit_from,
        stopped: false,
        torn_bytes: log.torn_bytes,
    };
    for (i, record) in log.records.iter().enumerate() {
        if i > 0 {
            check_order(&log.records[i - 1], record)?;
        }
        let tick = record.tick();
        let passed = match record {
            Record::Commands { .. } => tick <= state.tick,
            Record::Hash { .. } | Record::Limit { .. } => tick < state.tick,
        };
        if passed {
            return Err(PersistError::AlreadyReplayed {
                kind: record.kind(),
                tick,
                replayed: state.tick,
            });
        }
        // 레코드 사이에 있는 스냅샷의 틱에서도 멈춰 대조한다.
        while let Some(&(snapshot_tick, _, _)) = snapshots.front() {
            if snapshot_tick >= tick || state.tick >= snapshot_tick {
                break;
            }
            advance(&mut engine, &mut state, &[], tick)?;
            report.snapshots += check_snapshots(&state, &mut snapshots)?;
        }
        replay(&mut engine, &mut state, std::slice::from_ref(record))?;
        if matches!(record, Record::Hash { .. }) {
            report.hashes += 1;
        }
        report.snapshots += check_snapshots(&state, &mut snapshots)?;
    }
    if let Some((_, _, path)) = snapshots.front() {
        return Err(PersistError::SnapshotAfterLog(path.clone()));
    }
    report.last_tick = state.tick;
    report.final_hash = state.hash();
    report.stopped = engine.world().time_limit != limit;
    Ok(report)
}

/// 대조할 스냅샷: (틱, 상태 해시, 경로). 오래된 것부터.
type Pending = VecDeque<(u64, Hash, PathBuf)>;

/// 지금 틱의 스냅샷이 있으면 대조하고 목록에서 뺀다. 대조한 수를 돌려준다.
fn check_snapshots(state: &State, pending: &mut Pending) -> Result<usize, PersistError> {
    let mut checked = 0;
    while let Some((tick, want, path)) = pending.front() {
        if *tick != state.tick {
            break;
        }
        let got = state.hash();
        if got != *want {
            return Err(PersistError::SnapshotMismatch {
                path: path.clone(),
                tick: *tick,
                got,
                want: *want,
            });
        }
        checked += 1;
        pending.pop_front();
    }
    Ok(checked)
}
