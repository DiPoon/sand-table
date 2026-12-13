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
        "03f1b0b76fc8380d730cfd219ec738ca8f2fd7ee700b341929021b0c4eec8750",
        "fdfbba380a45a57219669e6f2348c2dec7fb83675955843447559d60506166eb",
    ),
    (
        1,
        200,
        2,
        40,
        "b73d48dda43335dd4af27fe2dac28b2c1cf18467b98681f1c02ab4582e8fff0a",
        "f2ed6392957e697d729a0a1b3a3ab7ddc61a562450b4dcc53fadd8084678682b",
    ),
    (
        2,
        200,
        3,
        8,
        "f63a48d10df6077e67e8b29e135b1b8bd5bb7e1ef6acc7503596a10c055eface",
        "14c7cb7593bde8c21f3dd212b829fd184025479d7f5f694844788d30589ff431",
    ),
    (
        3,
        800,
        2,
        33,
        "b0c6b70db6fd8f5d9764586ce54bc306474af698391bcbad0a23e375d867e688",
        "6ecfde850b54e9baa28210b2431ab9f5d55b89d67e319b462d632c95c954b34d",
    ),
    (
        4,
        800,
        8,
        40,
        "7ba6a416821b6ae08b841c1d1a689cccdf6a14e95601f7d146c566677835d1a5",
        "e85f3c2fda54a5d6f028ff3ef443d2dec52af11fb63c1560c6f717c0b4331f6b",
    ),
    (
        5,
        2000,
        2,
        19,
        "e85dca5cd421b2bf0b83a994ac48cc50c212e75e3e67db71d36e3efe16991f46",
        "fa3fcc1437147993244545f6f1611f79810ea7fd6544d1a537586723828b8810",
    ),
    (
        6,
        2000,
        8,
        27,
        "b8b46550c3f1a1b0b019925fb91268f26ee436fc4bd13fa4c1d25f75bcde3f7a",
        "cd451a1fb2b12406debe9b329f301c1f6f13fc519955f3e332ed4cc538026cf6",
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
