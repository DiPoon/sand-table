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
        "a0f00e5d696c2afe49e6eb688b8d4a3c54ef02774069fc441638264069c4ae48",
        "edee6193a55489725c2dbb7f643ab06b2dc883549fabb94a36b2b2aa7a5e47e8",
    ),
    (
        1,
        200,
        2,
        40,
        "0efbf3cd06eb8119031b558597723cc7ff4c64986687997a5c5f6530adfa4dc6",
        "3a700c05832e07448aaa4191bb2aec635170ff6e4fb218cfe36c78c473506fdd",
    ),
    (
        2,
        200,
        3,
        8,
        "dd534f1241472227bd3d507edb0657d131543d75a61574ef7ff681fef03d05c9",
        "5fbbe86bdb1d661824b2815768d7d2cc6b74627ad40f52a84d54569c9bbb038c",
    ),
    (
        3,
        800,
        2,
        33,
        "103ff6944ad39927872c3ec97ca7e2e4b91bc3fa20bc97f1bb44af91d337cb4c",
        "ba73679ba25c103fcf80e6576800785b750d0759d996a70d13b02d19b7bc3406",
    ),
    (
        4,
        800,
        8,
        40,
        "68b3b8e3ee44ccd2cb801a008b6e683982693f704a53f871a8a189757f808d29",
        "7ca20d3e2b7dabe45873e6d1b682ef2ca70c61b4c3d9c88b186efebba5baff3c",
    ),
    (
        5,
        2000,
        2,
        19,
        "b504b04e0da6f53b05ce86f62b91d97ec99dfdf0527d08808aa80ff8f351560c",
        "0bb736503847c270b8bca56a61e10ded21c77655b79350b5eb038dc9dbafd045",
    ),
    (
        6,
        2000,
        8,
        27,
        "d8fe3a265db579ef130ebc7229b83d8597712fd645f521992c65765403bf6951",
        "6fbe550b034096accf56968a0263ddac3f1a28f02d2170ffcd2df87d822e0a3e",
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
            symmetric: false,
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
