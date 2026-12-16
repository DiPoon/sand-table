//! 옵션 몇 벌로 만든 두 파일(맵과 시나리오)의 SHA-256. CI가 x64 리눅스, arm64 리눅스, 윈도우에서
//! 같은 값을 본다. 생성기는 정수만 쓰므로 CPU와 운영체제에 따라 달라질 것이 없다. 옛 Go
//! 생성기는 부동소수점이라 arm64에서 실제로 달라진 적이 있다(곱셈과 덧셈을 한 번에 반올림한다).
//!
//! 생성기나 생성기가 읽는 데이터(rules.yaml, units.yaml)를 일부러 바꾸면, 이 테스트가 찍는
//! 줄을 붙여 넣는다.

#![allow(clippy::unwrap_used)]

mod common;

use std::path::Path;

use mapgen::{DEFAULT_DATA, Options};
use sha2::{Digest, Sha256};

/// (시드, 육지, 진영, 간격, 맵의 해시, 시나리오의 해시)
const GOLDEN: [(u64, u32, u32, u32, &str, &str); 7] = [
    (
        11,
        800,
        3,
        14,
        "a882423a6a026e900d3cbc784e5bed20fa844108a0821c0b661379845616459e",
        "3967f7d1107bce675c3ce65a9c0d0364e1b55e72e32f69271cba77b979312ebe",
    ),
    (
        1,
        200,
        2,
        40,
        "36cb29bd30a7103d981ed356789fd09c931af60ac87422bec6f512be21e3e58b",
        "7bef640830840a78d946307c77333ef40a046d62d74242911c31ff56ff103474",
    ),
    (
        2,
        200,
        3,
        8,
        "d9c6fbc1125709cda6bb2e0497be715d16beb709bc1f9c623a33929e7594cbd4",
        "523c0ad8d00a954a2f6a3e7d945a060fdd4132ba025ea4b97761042cf0e8689f",
    ),
    (
        3,
        800,
        2,
        33,
        "3b306283c9d74871596e720609d594f22e4f40f8a5b45f03337e30a7e76a62b8",
        "aba30163fc423f70ddb1af39eeaec45e9b241def73234c514dcfe6a1376fe551",
    ),
    (
        4,
        800,
        8,
        40,
        "008a6a1cd0c952d9646de4ae2e03312abd1e2f9b65368e0c9b4e744fb92559f6",
        "739fbe098bb07389f1954c4a5ff5d69320ff4a99a4e3a5152c802732cb7bd164",
    ),
    (
        5,
        2000,
        2,
        19,
        "1a7424a1076c9d41f93a83aedccbd24ca6bf27c5b5b1d5ffb8f22fdd274016b9",
        "8f67347943e4bddbc6e6ecfc2e93db15809da6f0e61c5a9ef8d66baccdd14a4b",
    ),
    (
        6,
        2000,
        8,
        27,
        "bbd785d011e3cec39ad9a113aa37a3119a33be28490d4ab36baef2e8ff9baac1",
        "e3d9a5bcf6d09fa13b09edc886fda705f86618895d203395021ad110aa39377f",
    ),
];

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn the_same_files_everywhere() {
    let mut stale = Vec::new();
    for (seed, land, factions, spacing, map_sum, scenario_sum) in GOLDEN {
        let map = common::make(&Options {
            seed,
            name: "generated".to_string(),
            land,
            factions,
            spacing: Some(spacing),
        });
        // 파일은 들어갈 디렉토리를 적지만, 기본 디렉토리면 적지 않는다.
        let dir = Path::new(DEFAULT_DATA);
        let got_map = hex(&Sha256::digest(map.map_yaml(dir)));
        let got_scenario = hex(&Sha256::digest(map.scenario_yaml(dir)));
        if got_map != map_sum || got_scenario != scenario_sum {
            stale.push(format!(
                "    ({seed}, {land}, {factions}, {spacing}, \"{got_map}\", \"{got_scenario}\"),"
            ));
        }
    }
    assert!(
        stale.is_empty(),
        "other files than before:\n{}",
        stale.join("\n")
    );
}
