//! `persist`의 통합 테스트들이 함께 쓰는 것: 격자 세계에서 방의 루프처럼 판을 기록한다.

use std::path::Path;

use persist::{CommandLog, Header, LOG_FILE, SNAPSHOT_DIR, Snapshot, write_snapshot};
use sim::testkit::{Script, grid};
use sim::{Engine, Hash, SIM_VERSION, World};

/// 해시 레코드를 쓰는 간격(틱).
pub const HASH_EVERY: u64 = 24;

/// 테스트의 세계: 12×8 격자, 진영 셋, 진영마다 사단 20.
pub fn world() -> World {
    grid(12, 8, 3, 20)
}

/// 테스트의 판의 로그 헤더: 방 `m`, 시드 42.
pub fn header(world: &World) -> Header {
    Header {
        sim_version: SIM_VERSION,
        match_id: "m".into(),
        scenario: world.scenario.clone(),
        seed: 42,
        data_hash: world.data_hash(),
    }
}

/// 방의 루프가 하는 대로 로그를 쓰며 `ticks`틱을 돌리고, 틱마다의 해시를 돌려준다. 명령은
/// 스크립트 시드 7, 명령 비율 30‰다. `snapshot_at`의 틱에서는 스냅샷도 쓴다(최근 3개만 남긴다).
pub fn record(dir: &Path, ticks: u64, snapshot_at: &[u64]) -> Vec<Hash> {
    let world = world();
    let header = header(&world);
    let mut log = CommandLog::create(&dir.join(LOG_FILE), &header).unwrap();
    let mut script = Script::new(&world, 7);
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(header.seed);
    let mut hashes = Vec::new();
    for _ in 0..ticks {
        let commands = script.commands(engine.world(), &state, 30);
        if !commands.is_empty() {
            log.append_commands(state.tick + 1, &commands).unwrap();
        }
        engine.step(&mut state, &commands);
        let hash = state.hash();
        hashes.push(hash);
        if state.tick.is_multiple_of(HASH_EVERY) {
            log.append_hash(state.tick, hash).unwrap();
        }
        if snapshot_at.contains(&state.tick) {
            let snapshot = Snapshot {
                sim_version: SIM_VERSION,
                match_id: header.match_id.clone(),
                data_hash: header.data_hash,
                tick: state.tick,
                state_hash: hash,
                state: state.to_bytes(),
            };
            write_snapshot(&dir.join(SNAPSHOT_DIR), &snapshot, 3).unwrap();
        }
    }
    log.sync().unwrap();
    hashes
}
