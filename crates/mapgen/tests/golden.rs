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
        "a12aa276db89a98e471c35198f52baecb7704bb1e4e6850523a508538d15d9af",
        "6ea8e1eb486863a9c623e7c3ca3d8cc50c3d0b7244e57970ee1e3d812c0ea2e8",
    ),
    (
        1,
        200,
        2,
        40,
        "bc692b93229f8937fddf59a9febcab8c5bd7d7c15b9fe17dc24372fae727be7c",
        "7fad5bb2393240647e730e469ea7076c4c22e18e955bd6a0ff054a582caa4f07",
    ),
    (
        2,
        200,
        3,
        8,
        "f26d315df1d397c8862891341eadf25d804500614403a713852fe7a7ec83e458",
        "3f18fcadcad42387a29a5aeaffab7248f990dbfe4b409c3c13dedbe433b9ae6c",
    ),
    (
        3,
        800,
        2,
        33,
        "96034e02ea10305142277c8edeee6c5897d17f488d87e3c453dde63868e340b5",
        "51ce54752b2b69d0c8335d6c1648f7f9128d269b088b16c539b415ce88e5c7b6",
    ),
    (
        4,
        800,
        8,
        40,
        "6bcb3993f2d4e9acf9e35fd6267c0277aeec26a17878ed08c9f5f6ff86b3b03e",
        "060a74800f845c56fb0257305e39e1cefb782148bd3d40e0b04b4228ccb19693",
    ),
    (
        5,
        2000,
        2,
        19,
        "0610f15d4e4b21bcc3bdc72f0c762d6c30d1bb6f71ed66c2fc1c7c1bfe1d1691",
        "e49627ec2647a35f9fa7dd44e3e38f3dd22ecfc7a26ee7d82a6e2629ec8cf9dd",
    ),
    (
        6,
        2000,
        8,
        27,
        "8397c93eacdd049a69fd81af62652d31c35faca3660e64924e5bc61a0b078977",
        "902b013fd77935e5b5d30ae490d2e03c23703dd69d75a19c2637098cc1add96b",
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
