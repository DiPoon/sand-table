//! 커밋된 시나리오로 돌리는 테스트: 골든 해시와 Go 엔진과의 틱별 대조(docs/rust-plan.md §6).

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::PathBuf;

use sim::testkit::Script;
use sim::testkit::reference::{parse, replay};
use sim::{Engine, State, World};

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn scenario(name: &str) -> World {
    data::load(&repo().join("data"), name).unwrap()
}

fn run(world: World, seed: u64, script_seed: u64, ticks: usize) -> State {
    let mut script = Script::new(&world, script_seed);
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(seed);
    for _ in 0..ticks {
        let commands = script.commands(&state, 30);
        engine.step(&mut state, &commands);
    }
    state
}

/// 샘플 시나리오, 시드 42, 스크립트 시드 7, 1,500틱의 마지막 상태 해시. 어느 CPU에서나
/// 같아야 한다. 규칙을 일부러 바꿀 때만(`SIM_VERSION`을 올리며) 고친다.
#[test]
fn golden_hash() {
    let state = run(scenario("sample"), 42, 7, 1500);
    assert_eq!(
        state.hash().to_string(),
        "670d1d8a914d5f2c5ebd52184ff3bb484178e1a16ae6a2bce3950627e5a7603b"
    );
}

/// 스크립트로 돌린 판이 실제로 규칙을 건드려야 위의 테스트가 뜻이 있다.
#[test]
fn scripted_run_has_action() {
    let world = scenario("sample");
    let initial_divisions = world.initial_divisions.len();
    let initial_control = world.initial_control.clone();
    let state = run(world, 42, 7, 1500);
    assert!(
        state.divisions.len() < initial_divisions,
        "no division was destroyed"
    );
    let changed = state
        .provinces
        .iter()
        .zip(&initial_control)
        .filter(|(now, before)| now.controller != **before)
        .count();
    assert!(changed > 0, "no province changed hands");
}

#[test]
fn seed_changes_the_result() {
    let a = run(scenario("sample"), 1, 7, 1500);
    let b = run(scenario("sample"), 2, 7, 1500);
    assert_ne!(a.hash(), b.hash());
}

/// Go 엔진으로 뽑은 샘플 시나리오와 생성 맵의 판 여섯을 틱마다 대조한다. 데이터 해시도
/// 대조하므로, 로더가 모든 필드를 Go 로더와 똑같이 읽었는지도 함께 확인된다.
#[test]
fn every_tick_matches_go_on_the_committed_scenarios() {
    let mut checked = 0;
    let dir = repo().join("testdata/reference");
    // 판의 파일만 본다. `views/`는 뷰의 기준 자료다(view 크레이트의 테스트가 본다).
    let mut entries: Vec<PathBuf> = fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_file())
        .collect();
    entries.sort();
    for path in entries {
        let text = fs::read_to_string(&path).unwrap();
        let run = parse(&text).unwrap();
        if run.world.starts_with("grid-") {
            continue; // sim 크레이트의 테스트가 본다
        }
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(run.ticks.len(), 1500, "{name}");
        if let Err(m) = replay(scenario(&run.world), &run) {
            panic!("{name}: first mismatch at tick {}: {}", m.tick, m.what);
        }
        checked += 1;
    }
    assert_eq!(checked, 6);
}

/// 로더가 커밋된 두 시나리오의 모든 필드를 채운다. 늘 비어 있거나 0인 필드가 있으면
/// 로더가 그 필드를 읽지 않는 것이다(Go의 `TestLoadCoversEveryField`가 보던 것).
#[test]
fn committed_scenarios_fill_every_field() {
    let sample = scenario("sample");
    let generated = scenario("generated");
    for world in [&sample, &generated] {
        assert!(!world.scenario.is_empty());
        assert!(world.rules.vision_range > 0 && world.rules.attrition > 0);
        assert!(
            world
                .terrains
                .iter()
                .any(|t| t.defense_bonus > 0 && !t.name.is_empty())
        );
        assert!(world.terrains.iter().any(|t| !t.passable));
        assert!(
            world
                .unit_types
                .iter()
                .all(|u| u.reinforce_chance > 0 && u.org_recovery > 0)
        );
        assert!(
            world
                .provinces
                .iter()
                .any(|p| !p.name.is_empty() && p.terrain.0 > 0)
        );
        assert!(world.provinces.iter().any(|p| p.hub && p.x > 0 && p.y > 0));
        assert!(
            world
                .provinces
                .iter()
                .flat_map(|p| &p.edges)
                .all(|e| e.distance > 0)
        );
        assert!(!world.initial_divisions.is_empty());
    }
    // 주, 강, 철도, 승점, 수도는 생성 맵에만 있다.
    let g = &generated;
    assert!(
        g.regions
            .iter()
            .all(|r| !r.provinces.is_empty() && !r.name.is_empty())
    );
    assert!(
        g.regions
            .iter()
            .any(|r| r.manpower > 0 && r.factories > 0 && r.infrastructure > 0)
    );
    assert!(
        g.provinces
            .iter()
            .any(|p| p.region.is_some() && p.victory_points > 0)
    );
    assert!(
        g.provinces
            .iter()
            .flat_map(|p| &p.edges)
            .any(|e| e.river.is_some())
    );
    assert!(
        g.provinces
            .iter()
            .flat_map(|p| &p.edges)
            .any(|e| e.rail.is_some())
    );
    assert!(g.factions.iter().all(|f| f.capital.is_some()));
}
