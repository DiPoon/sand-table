//! `sandtable-mapgen`의 명령줄. 실행 파일과 테스트가 함께 쓰도록 라이브러리에 둔다.

use std::path::PathBuf;

use clap::Parser;

use crate::earth::{self, Geography};
use crate::{DEFAULT_DATA, GenerateError, Map, Options, Rules, generate};

/// 명령줄 옵션. 이름과 기본값은 옛 Go 생성기와 같고, 줄표가 둘이다(`--seed`). 데이터
/// 디렉토리만 다르다: 레포의 루트에서 돌린다고 보고 `data`다(Go는 `server/`에서 `../data`).
///
/// 필드의 문서 주석은 `--help`에 그대로 나오므로 영어로 쓴다(서버와 같다. 로그와 오류의
/// 문구는 영어다, docs/rust-plan.md §4.2).
#[derive(Debug, Clone, Parser)]
#[command(
    name = "sandtable-mapgen",
    about = "Generates a fictional map and scenario into the data directory",
    long_about = None
)]
pub struct Args {
    /// Seed: the same seed gives the same map
    #[arg(long, default_value_t = 1)]
    pub seed: u64,
    /// File name of the map and the scenario
    #[arg(long, default_value = "generated", value_parser = non_empty)]
    pub name: String,
    /// Number of land provinces, about
    #[arg(long, default_value_t = 800, value_parser = clap::value_parser!(u32).range(1..))]
    pub land: u32,
    /// Number of factions
    #[arg(long, default_value_t = 2, value_parser = clap::value_parser!(u32).range(1..))]
    pub factions: u32,
    /// Whole km between neighbouring province centres (default 40)
    #[arg(long, value_name = "KM", value_parser = clap::value_parser!(u32).range(1..))]
    pub spacing: Option<u32>,
    /// The same map and start for both of two factions, turned half around (for matches)
    #[arg(long)]
    pub symmetric: bool,
    /// Make a map of real land from the geographic data in geo/NAME/ of the data directory. Its
    /// setup.yaml decides the countries and the spacing
    #[arg(long, value_name = "NAME", value_parser = non_empty,
          conflicts_with_all = ["land", "factions", "spacing", "symmetric"])]
    pub geo: Option<String>,
    /// Data directory
    // 줄표로 시작하는 디렉토리(`--data -maps.v2`)도 받는다. 파일의 첫 줄이 이렇게 적을 수 있다.
    #[arg(long, default_value = DEFAULT_DATA, allow_hyphen_values = true)]
    pub data: PathBuf,
}

/// 빈 글은 받지 않는다. [`Options`]의 다른 값은 0이면 범위 검사가 거부한다.
fn non_empty(text: &str) -> Result<String, String> {
    if text.is_empty() {
        Err("must not be empty".to_string())
    } else {
        Ok(text.to_string())
    }
}

impl Args {
    /// 맵의 옵션.
    pub fn options(&self) -> Options {
        Options {
            seed: self.seed,
            name: self.name.clone(),
            land: self.land,
            factions: self.factions,
            spacing: self.spacing,
            symmetric: self.symmetric,
        }
    }

    /// 규칙을(`--geo`이면 지리 자료도) 데이터 디렉토리에서 읽어 맵을 만든다. 쓰지는 않는다.
    pub fn make(&self, rules: &Rules) -> Result<Map, GenerateError> {
        match &self.geo {
            Some(name) => {
                let geo = Geography::read(&self.data, name)?;
                earth::generate(&geo, &self.name, self.seed, rules)
            }
            None => generate(&self.options(), rules),
        }
    }
}

/// 만든 맵의 요약 한 줄: 이름, 프로빈스, 간선, 주, 진영, 강, 철도, 허브, 사단, 크기.
pub fn summary(map: &Map) -> String {
    let land = map.land_provinces().count();
    let rivers = map.edges.iter().filter(|e| e.river.is_some()).count();
    let rails = map.edges.iter().filter(|e| e.rail.is_some()).count();
    let hubs = map.provinces.iter().filter(|p| p.hub > 0).count();
    format!(
        "{}: {} provinces ({land} land), {} edges, {} states, {} factions, {rivers} river borders, {rails} railway edges, {hubs} hubs, {} divisions; {}×{} km",
        map.name,
        map.provinces.len(),
        map.edges.len(),
        map.states.len(),
        map.factions.len(),
        map.divisions.len(),
        map.width,
        map.height
    )
}

/// 진영의 육지를 맞추지 못했으면, 얼마나 고르지 않은지와 무엇을 바꾸면 되는지. 맵은 그래도
/// 쓰고 판도 돈다.
pub fn uneven_warning(map: &Map) -> Option<String> {
    // 실제 나라의 크기는 저마다 다르다.
    if map.geo.is_some() || map.balanced() {
        return None;
    }
    let shares: Vec<String> = map
        .shares_percent()
        .iter()
        .map(|&s| format!("{}.{:02}", s / 100, s % 100))
        .collect();
    Some(format!(
        "warning: the factions' land is uneven, {} times a fair share each: its states are too coarse for that many factions. Give it about 50 land provinces a faction (--land), or fewer --factions.",
        shares.join(", ")
    ))
}

/// 중심 도시 말고는 허브가 없는 진영이 있으면 알린다. 중심 도시를 잃으면 그 진영 전체의 보급이
/// 끊긴다. 육지가 적으면 진영 전체가 중심 도시에서 닿는 거리 안에 들 수 있다.
pub fn lone_hub_warning(map: &Map) -> Option<String> {
    let mut hubs = vec![0; map.factions.len()];
    for (p, province) in map.provinces.iter().enumerate() {
        if let Some(f) = map.faction_of(p).filter(|_| province.hub > 0) {
            hubs[f] += 1;
        }
    }
    let lone = hubs.iter().filter(|&&n| n <= 1).count();
    (lone > 0).then(|| {
        format!(
            "warning: {lone} of the {} factions have no supply hub but the one in their central city, as all of it is within its reach: losing that city would cut off their supply. More --land gives them more.",
            map.factions.len()
        )
    })
}
