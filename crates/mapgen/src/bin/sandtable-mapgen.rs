//! `sandtable-mapgen`: 맵과 시나리오를 데이터 디렉토리에 만든다. 땅을 지어내거나, 실제 땅의
//! 자료(`data/geo/`)에서 만든다.
//!
//! ```sh
//! bin/sandtable-mapgen                 # 레포의 루트에서. 기본 맵(data/maps/generated.yaml)
//! bin/sandtable-mapgen --name big --land 2000 --factions 4 --spacing 30
//! bin/sandtable-mapgen --name europe --geo europe   # 실제 유럽(data/geo/europe/)
//! ```
//!
//! 끝나면 요약 한 줄을 찍고, 진영의 육지가 고르지 않거나 중심 도시 말고는 허브가 없는 진영이
//! 있으면 경고한다. 형식이 틀린 옵션(`--land abc`, 모르는 옵션)은 2, 범위를 벗어난 값
//! (`--land 10`, `--factions 9`, `--name Bad`)이나 만들거나 쓰다가 실패하면 1로 끝난다.

use std::process::ExitCode;

use clap::Parser;
use mapgen::cli::{Args, lone_hub_warning, summary, uneven_warning};
use mapgen::{Map, Rules};

fn main() -> ExitCode {
    // 형식이 틀린 옵션이면 clap이 까닭과 사용법을 찍고 2로 끝낸다.
    let args = Args::parse();
    let map = match run(&args) {
        Ok(map) => map,
        Err(error) => {
            eprintln!("error: {error}");
            return ExitCode::FAILURE;
        }
    };
    println!("{}", summary(&map));
    for warning in [uneven_warning(&map), lone_hub_warning(&map)]
        .into_iter()
        .flatten()
    {
        eprintln!("{warning}");
    }
    ExitCode::SUCCESS
}

/// 규칙을 읽고, 맵을 만들고, 쓴다. 단계마다 오류의 종류가 달라서 `anyhow::Error` 하나로
/// 모아 돌려준다(`?`가 바꿔 준다).
fn run(args: &Args) -> anyhow::Result<Map> {
    let rules = Rules::read(&args.data)?;
    let map = args.make(&rules)?;
    map.write(&args.data)?;
    Ok(map)
}
