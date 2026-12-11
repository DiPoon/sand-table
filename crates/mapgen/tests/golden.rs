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
        "e2fb47d45b470fa69d241d3cf99a07829cd61d8759b15f344f26157782bb8b8b",
        "a7f6102878dd13165a7e7fae69bd07cb72b12e63cf47fba3da6d5c056495f50c",
    ),
    (
        1,
        200,
        2,
        40,
        "04f89b48b2e8026640b94dddfd092797c4a1894b7f1c660496c01451b0498c74",
        "f2ed6392957e697d729a0a1b3a3ab7ddc61a562450b4dcc53fadd8084678682b",
    ),
    (
        2,
        200,
        3,
        8,
        "66864bfe59326a5fb8f4aaaa9108d02005a26822ec840325c8299c33bdcfb088",
        "14c7cb7593bde8c21f3dd212b829fd184025479d7f5f694844788d30589ff431",
    ),
    (
        3,
        800,
        2,
        33,
        "fe09461d40494745a362eb90f078bbe4e7cc58bcf8357c43482c50d9239a3d85",
        "6ecfde850b54e9baa28210b2431ab9f5d55b89d67e319b462d632c95c954b34d",
    ),
    (
        4,
        800,
        8,
        40,
        "1005faa5465e7de8d331fe2e35734f9600db5209a7aeb91c99221468be8ef640",
        "cb6ed88b5f113ebad723223bc2505eec15f4626bf7c43cdea37512aa5af81041",
    ),
    (
        5,
        2000,
        2,
        19,
        "7360a1681dfbd61be703f2e643726afc42ba4aa544ef2573a1f365d1cf49f128",
        "400e5a17240b7d9a88d14e4c88745aafbd506bfa192e6768bf2dd7734dc16088",
    ),
    (
        6,
        2000,
        8,
        27,
        "8f723a9d461b5b88f9dcdbec226b2b9401555d204aa497b65fde315f14fa63ed",
        "4bab77705d9e35375754173949e97d27291a1acb009ba205da2334c6cdba83a6",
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
