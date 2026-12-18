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
        "82d641596d598ca5455dc5434aea517eee2796c35c5f1f69768770f5936cb8d4",
        "c9d987cdac8c254176fe2e70563296ef225ea3f2860b09cc3be9566761347399",
    ),
    (
        1,
        200,
        2,
        40,
        "aa06f3577024b0a7932505272b6f4dada095f1d9061a9a662f095338f58680aa",
        "528b86b6f8723e8e2d6d8d849180c4797d27fa3674f2e0d1d691de3ae454bca0",
    ),
    (
        2,
        200,
        3,
        8,
        "178a3950f5fbd5b030ad088cf29ca56ccc1f19b41e25bfeb267b37c5ad713ef7",
        "c99110a169e526f4535046c8c9558365b6b6cce33cb70152cd0a617035b6c96a",
    ),
    (
        3,
        800,
        2,
        33,
        "365924b4adecc98b4a9408fc5b4a0a0d0d4ad2df75fbf71256008d92831e9f4a",
        "2a854557b79bcf04ca480d2e0942422351f6c1379c8d14591a360dcd395b7070",
    ),
    (
        4,
        800,
        8,
        40,
        "99a62a43ec7cd370f5d77dd8a1fef5b179332f00cbf14c55f3cd2783ec034ef4",
        "b7aadf08514625a95a63cca240339a5514e467d61ec2dd45bd06d8aac966a034",
    ),
    (
        5,
        2000,
        2,
        19,
        "33fe2cb94f622e0ac1504808219836865fb1f359972fd03a80fb1b9001d55b83",
        "3af46815899ff15319a76b7b5806cb0183baaba005f1281f2a500d2ef3c1e84d",
    ),
    (
        6,
        2000,
        8,
        27,
        "5fbc5ac8e2823c84a0d6a7716759fbe86ff7f7ee6f3af810875e2bb69914f398",
        "e6ae080e000756c6a9596ac94d872756f292e1643b0505aa5ec805f8d40339de",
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
