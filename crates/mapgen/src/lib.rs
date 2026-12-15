//! # mapgen: 가상의 맵과 시나리오를 만든다
//!
//! 시드와 옵션을 받아 바다와 육지, 지형, 강, 주, 진영, 승점, 공업, 보급 허브와 철도, 처음
//! 사단을 정하고, 서버가 읽는 YAML 파일 둘(`data/maps/<이름>.yaml`, `data/scenarios/<이름>.yaml`)로
//! 쓴다. 하는 일과 지키는 성질은 docs/land-war-plan.md §4와 §12의 M1 기록이다.
//!
//! **정수만 쓴다.** 좌표, 거리, 넓이, 노이즈를 모두 정수와 고정소수점으로 계산하고, 난수는
//! 코어의 SplitMix64([`sim::SplitMix64`])다. 그래서 같은 옵션이면 어느 기계에서나 바이트까지
//! 같은 파일이 나온다(테스트 `tests/golden.rs`가 세 플랫폼에서 본다). 판의 결정론은 이
//! 파일(데이터 해시)이 지키므로, 생성기는 판이 돌 때 쓰이지 않는다.
//!
//! ## 읽는 순서
//!
//! 1. [`generate`]: 단계를 차례로 부른다(이 파일). 여기서 아래로 내려간다.
//! 2. `options.rs`: [`Options`]와 [`Rules`], 옵션의 검사.
//! 3. `map.rs`: 만든 결과 [`Map`]의 모양.
//! 4. 도구: `geometry.rs`(정수 기하) → `delaunay.rs`(삼각분할) → `noise.rs`(고정소수점
//!    노이즈) → `graph.rs`(최단 거리) → `choose.rs`(무작위 고르기).
//! 5. 단계: `place.rs`(자리와 지세) → `cells.rs`(공유 경계와 인접) → `land.rs`(바다와 육지, 지형, 간선) → `rivers.rs` →
//!    `states.rs` → `factions.rs` → `economy.rs` → `supply.rs` → `names.rs` → `divisions.rs`.
//! 6. 파일: `yaml.rs`(글) → `write.rs`(안전하게 쓰기). 명령줄은 `cli.rs`와
//!    `src/bin/sandtable-mapgen.rs`.

use std::path::Path;

use sim::SplitMix64;

mod cells;
mod choose;
pub mod cli;
pub mod delaunay;
mod divisions;
mod economy;
mod factions;
pub mod geometry;
mod graph;
mod land;
mod map;
mod names;
mod noise;
mod options;
mod place;
mod rivers;
mod states;
mod supply;
pub mod write;
mod yaml;

pub use divisions::{ARMIES_EACH, ARMOR_EACH, BORDER_EACH, BREAKTHROUGH_EACH, RESERVE_SHARE};
pub use map::{Division, Edge, Faction, Map, Province, River, State, Terrain, Unit};
pub use options::{
    DEFAULT_SPACING, MAX_FACTIONS, MAX_LAND, MIN_FACTIONS, MIN_LAND, MIN_SPACING, Options, Rules,
};
pub use write::{WriteError, write};
pub use yaml::{DEFAULT_DATA, GENERATED_MARK, quote_word};

/// 맵을 만들 수 없는 까닭.
#[derive(Debug, thiserror::Error)]
pub enum GenerateError {
    /// 규칙 파일을 서버가 거부한다.
    #[error(transparent)]
    Rules(#[from] data::LoadError),
    /// 보급 거리가 없다.
    #[error("rules need supply.max_range")]
    NoSupplyRange,
    /// 생성기가 쓰는 육지 지형이 규칙에 없다.
    #[error("rules need a passable terrain {0:?} with a move_cost")]
    MissingLandTerrain(&'static str),
    /// 생성기가 쓰는 물의 지형이 규칙에 없거나 지나갈 수 있다.
    #[error("rules need an impassable terrain {0:?} for water")]
    MissingWaterTerrain(&'static str),
    /// 처음 사단의 유닛 타입이 없다.
    #[error("units.yaml needs a unit type {0:?} for the first divisions")]
    MissingUnitType(&'static str),
    /// 보급 거리가 너무 짧아 어떤 간격도 받을 수 없다.
    #[error(
        "supply.max_range in rules.yaml ({max_range} km) is too short to make a map: supply must reach across several provinces, which allows them at most {top} km apart, and they must be at least {MIN_SPACING} km apart"
    )]
    SupplyRangeTooShort {
        /// 규칙의 보급 거리.
        max_range: i64,
        /// 그 거리가 허락하는 가장 넓은 간격.
        top: u32,
    },
    /// 육지 수, 진영 수, 간격이 범위 밖이다.
    #[error(
        "need {MIN_LAND} to {MAX_LAND} land provinces, {MIN_FACTIONS} to {MAX_FACTIONS} factions and a spacing of {MIN_SPACING} to {top} km (the upper bound comes from supply.max_range in rules.yaml)"
    )]
    OutOfRange {
        /// 규칙이 허락하는 가장 넓은 간격.
        top: u32,
    },
    /// 파일 이름으로 쓸 수 없는 이름.
    #[error("name {0:?}: use lower case letters, digits, - and _")]
    BadName(String),
    /// 로더가 받는 것보다 긴 간선이 생겼다.
    #[error("an edge of {0} km is longer than the loader takes ({MAX_EDGE_KM})")]
    EdgeTooLong(i64),
    /// 진영마다 수도를 둘 주가 모자란다.
    #[error("not enough states for the factions")]
    NotEnoughStates,
    /// 자리들을 삼각분할할 수 없다.
    #[error("triangulation: {0}")]
    Triangulation(#[from] delaunay::TriangulationError),
    /// 공유 경계를 만들거나 검사하는 데 실패했다.
    #[error("map geometry: {0}")]
    Geometry(String),
}

/// 로더가 받는 가장 긴 간선(km).
const MAX_EDGE_KM: i64 = 100_000;

/// 맵을 만든다. 같은 옵션과 같은 규칙이면 늘 같은 맵이다.
pub fn generate(options: &Options, rules: &Rules) -> Result<Map, GenerateError> {
    let spacing = options::resolve_spacing(options, rules)?;
    let mut rng = SplitMix64::new(options.seed);

    // 번호는 docs/land-war-plan.md §4의 것이다.
    // 1·2. 자리를 뿌리고 높이와 습도를 정한다. 3. 삼각분할에서 경계를 맞댄 셀을 찾는다.
    let placement = place::place(&mut rng, options.land, spacing);
    let points: Vec<geometry::Point> = placement.sites.iter().map(|s| s.at).collect();
    let triangulation = delaunay::triangulate(&points)?;
    let cells = cells::build(
        &points,
        &triangulation,
        placement.width,
        placement.height,
        spacing,
    )?;
    // 1. 바다·육지·호수를 나누고, 4. 육지의 지형을 정하고, 3. 육지 사이에 간선을 낸다.
    let waters = land::classify(&placement.sites, &cells.near, options.land);
    let mut terrain = waters.terrain;
    land::terrain(&placement.sites, &mut terrain);
    let edges = land::edges(&points, &cells.near, &terrain);
    if let Some(long) = edges.iter().find(|e| e.distance > MAX_EDGE_KM) {
        return Err(GenerateError::EdgeTooLong(long.distance));
    }

    let mut map = Map::new(options, &placement, &terrain, cells, edges);
    // 5. 강, 6. 주, 7. 진영, 8. 승점·공업·보급 허브·철도, 9. 이름, 10. 처음 배치.
    rivers::rivers(&mut rng, &mut map, &placement.sites, &triangulation);
    states::states(&mut rng, &mut map, options.factions);
    factions::factions(&mut map, options.factions)?;
    economy::economy(&mut rng, &mut map);
    supply::supply(&mut map, rules);
    names::names(&mut rng, &mut map, &waters.lakes);
    divisions::divisions(&mut map, rules);
    Ok(map)
}

impl Map {
    /// 자리와 지형과 간선으로 맵의 뼈대를 만든다. 주, 진영, 이름은 뒤의 단계가 채운다.
    fn new(
        options: &Options,
        placement: &place::Placement,
        terrain: &[Terrain],
        cells: cells::Cells,
        edges: Vec<Edge>,
    ) -> Map {
        let mut edges_of = vec![Vec::new(); placement.sites.len()];
        for (e, edge) in edges.iter().enumerate() {
            edges_of[edge.a].push(e);
            edges_of[edge.b].push(e);
        }
        let terrain_at = |n: usize| terrain[n];
        let provinces = placement
            .sites
            .iter()
            .zip(terrain)
            .zip(&cells.near)
            .map(|((site, &terrain), near)| Province {
                key: String::new(),
                name: String::new(),
                terrain,
                at: site.at,
                state: None,
                victory_points: 0,
                hub: false,
                // 바다와 경계를 맞댄 육지가 해안이다. 맵에는 육지끼리의 간선만 쓰므로 간선이
                // 아니라 셀의 이웃에서 본다(attack-lines-plan.md §8).
                coast: terrain.is_land() && near.iter().any(|&n| terrain_at(n) == Terrain::Sea),
            })
            .collect();
        Map {
            name: options.name.clone(),
            seed: options.seed,
            land: options.land,
            geometry: cells.geometry,
            width: placement.width,
            height: placement.height,
            provinces,
            edges,
            states: Vec::new(),
            factions: Vec::new(),
            armies: Vec::new(),
            divisions: Vec::new(),
            edges_of,
        }
    }

    /// 두 파일을 데이터 디렉토리 `dir`에 쓴다. [`write()`]와 같다.
    pub fn write(&self, dir: &Path) -> Result<(), WriteError> {
        write::write(self, dir)
    }
}
