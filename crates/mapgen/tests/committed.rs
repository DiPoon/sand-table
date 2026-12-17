//! 커밋된 생성 맵(기본 맵 `generated`, 대전 맵 `duel`, 실제 땅의 `europe`)의 두 파일이 지금의
//! 생성기와 지금의 규칙으로 그 파일의 첫 줄이 만드는 것과 같고, 처음부터 보급이 닿는가.
//!
//! 생성기나 규칙을 고치고 맵을 다시 만들지 않으면 여기서 걸린다. 그대로 두면 그 맵으로 시작한
//! 판은 다시 만든 파일로는 복구되지 않는다(데이터 해시가 다르다).

#![allow(clippy::unwrap_used)]

mod common;

use std::fs;
use std::path::Path;

use clap::Parser;
use mapgen::cli::Args;
use mapgen::{DEFAULT_DATA, GENERATED_MARK};
use sim::economy::Reach;
use sim::{Engine, FactionId, ProvinceId};

const COMMITTED: [&str; 3] = ["generated", "duel", "europe"];

#[test]
fn committed_files_are_current() {
    for name in COMMITTED {
        is_current(name);
    }
}

fn is_current(name: &str) {
    let data = common::data_dir();
    let map_file = fs::read_to_string(data.join(format!("maps/{name}.yaml"))).unwrap();
    let scenario_file = fs::read_to_string(data.join(format!("scenarios/{name}.yaml"))).unwrap();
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
        "data/maps/{name}.yaml was made with --data: make the committed files from the repository root without --data"
    );
    let rules = mapgen::Rules::read(&data).unwrap();
    let map = Args {
        data: data.clone(),
        ..args
    }
    .make(&rules)
    .unwrap();
    let dir = Path::new(DEFAULT_DATA);
    assert!(
        map.map_yaml(dir) == map_file && map.scenario_yaml(dir) == scenario_file,
        "data/maps/{name}.yaml and data/scenarios/{name}.yaml are stale: from the repository root, run bin/sandtable-mapgen {command}"
    );
}

/// 지금의 규칙으로 커밋된 맵의 모든 육지에 처음부터 그 통제자의 허브가 닿는다. 홉마다의 효율을
/// 줄이면 여기서 걸린다.
#[test]
fn the_committed_maps_are_supplied_from_the_start() {
    for name in COMMITTED {
        is_supplied(name);
    }
}

fn is_supplied(name: &str) {
    let world = data::load(&common::data_dir(), name).unwrap();
    let state = Engine::new(world.clone()).initial_state(1);
    for faction in (0..world.factions.len()).map(FactionId::from_index) {
        let reach = Reach::now(&world, &state, faction);
        for p in (0..world.provinces.len()).map(ProvinceId::from_index) {
            assert!(
                world.initial_control[p.index()] != Some(faction) || reach.delivery(&world, p) > 0,
                "no hub reaches {} at the start",
                world.province(p).key
            );
        }
    }
}
