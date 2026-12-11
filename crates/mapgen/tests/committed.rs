//! 커밋된 기본 맵(`data/maps/generated.yaml`, `data/scenarios/generated.yaml`)이 지금의 생성기와
//! 지금의 규칙으로 그 파일의 첫 줄이 만드는 것과 같고, 처음부터 보급이 닿는가.
//!
//! 생성기나 규칙을 고치고 맵을 다시 만들지 않으면 여기서 걸린다. 그대로 두면 그 맵으로 시작한
//! 판은 다시 만든 파일로는 복구되지 않는다(데이터 해시가 다르다).

#![allow(clippy::unwrap_used)]

mod common;

use std::fs;
use std::path::Path;

use clap::Parser;
use mapgen::cli::Args;
use mapgen::{DEFAULT_DATA, GENERATED_MARK, generate};
use sim::{Engine, ProvinceId};

#[test]
fn committed_files_are_current() {
    let data = common::data_dir();
    let map_file = fs::read_to_string(data.join("maps/generated.yaml")).unwrap();
    let scenario_file = fs::read_to_string(data.join("scenarios/generated.yaml")).unwrap();
    let first = map_file.lines().next().unwrap();
    let command = first
        .strip_prefix(GENERATED_MARK)
        .unwrap_or_else(|| panic!("first line {first:?}"))
        .trim_start();
    // 커밋된 명령에는 따옴표가 필요 없다.
    let words = std::iter::once("sandtable-mapgen").chain(command.split_whitespace());
    let args = Args::try_parse_from(words).unwrap();
    assert_eq!(
        args.data,
        Path::new(DEFAULT_DATA),
        "data/maps/generated.yaml was made with --data: make the committed files from the repository root without --data"
    );
    let rules = mapgen::Rules::read(&data).unwrap();
    let map = generate(&args.options(), &rules).unwrap();
    let dir = Path::new(DEFAULT_DATA);
    assert!(
        map.map_yaml(dir) == map_file && map.scenario_yaml(dir) == scenario_file,
        "data/maps/generated.yaml and data/scenarios/generated.yaml are stale: from the repository root, run bin/sandtable-mapgen {command}"
    );
}

/// 지금의 규칙으로 커밋된 맵의 모든 육지가 처음부터 그 통제자의 보급을 받는다. 허브는 규칙의
/// 보급 거리로 놓으므로, 규칙을 고치고 맵을 다시 만들지 않으면 여기서 걸린다.
#[test]
fn the_committed_map_is_supplied_from_the_start() {
    let world = data::load(&common::data_dir(), "generated").unwrap();
    let mut engine = Engine::new(world.clone());
    let state = engine.initial_state(1);
    let mut lowest = i32::MAX;
    for (p, controller) in world.initial_control.iter().enumerate() {
        let Some(faction) = *controller else { continue };
        let level = engine
            .supply_level(&state, faction, ProvinceId::from_index(p))
            .unwrap();
        assert!(
            level > 0,
            "{} has no supply for its controller at the start; regenerate the map after changing rules.yaml",
            world.provinces[p].key
        );
        lowest = lowest.min(level);
    }
    eprintln!("lowest supply at the start: {lowest}‰");
}
