//! # mapgen: 가상의 맵과 시나리오를 만든다
//!
//! 시드와 옵션을 받아 바다와 육지, 지형, 강, 주, 진영, 공업, 보급 허브와 철도, 처음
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
//!    두 진영의 조건이 똑같은 지도(`symmetric`)는 `symmetry.rs`가 절반을 짝에 옮겨 만든다.
//! 6. 파일: `yaml.rs`(글) → `write.rs`(안전하게 쓰기). 명령줄은 `cli.rs`와
//!    `src/bin/sandtable-mapgen.rs`.

use std::path::Path;

use options::NAME_RULE;
use sim::SplitMix64;

mod cells;
mod choose;
pub mod cli;
pub mod delaunay;
mod divisions;
pub mod earth;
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
mod symmetry;
pub mod write;
mod yaml;

pub use divisions::{ARMIES_EACH, ARMOR_EACH, BORDER_EACH, BREAKTHROUGH_EACH, SHIPS_EACH};
pub use map::{Division, Edge, Faction, Map, Province, River, State, Terrain, Unit};
pub use options::{
    DEFAULT_SPACING, Levels, MAX_FACTIONS, MAX_LAND, MAX_SPACING, MIN_FACTIONS, MIN_LAND,
    MIN_SPACING, Options, Rules,
};
pub use write::{WriteError, write};
pub use yaml::{DEFAULT_DATA, GENERATED_MARK, quote_word};

/// 맵을 만들 수 없는 까닭.
#[derive(Debug, thiserror::Error)]
pub enum GenerateError {
    /// 규칙 파일을 서버가 거부한다.
    #[error(transparent)]
    Rules(#[from] data::LoadError),
    /// 생성기가 쓰는 육지 지형이 규칙에 없다.
    #[error("rules need a passable terrain {0:?} with a move_cost")]
    MissingLandTerrain(&'static str),
    /// 생성기가 쓰는 물의 지형이 규칙에 없거나 지나갈 수 있다.
    #[error("rules need an impassable terrain {0:?} for water")]
    MissingWaterTerrain(&'static str),
    /// 처음 사단의 유닛 타입이 없다.
    #[error("units.yaml needs a unit type {0:?} for the first divisions")]
    MissingUnitType(&'static str),
    /// 생성기가 놓는 시설의 레벨이 규칙의 표에 없다.
    #[error("rules need at least {1} levels in economy.{0}")]
    MissingLevel(&'static str, u32),
    /// 육지 수, 진영 수, 간격이 범위 밖이다.
    #[error(
        "need {MIN_LAND} to {MAX_LAND} land provinces, {MIN_FACTIONS} to {MAX_FACTIONS} factions and a spacing of {MIN_SPACING} to {MAX_SPACING} km"
    )]
    OutOfRange,
    /// 파일 이름으로 쓸 수 없는 이름.
    #[error("name {0:?}: {NAME_RULE}")]
    BadName(String),
    /// 로더가 받는 것보다 긴 간선이 생겼다.
    #[error("an edge of {0} km is longer than the loader takes ({MAX_EDGE_KM})")]
    EdgeTooLong(i64),
    /// 진영마다 중심 도시를 둘 주가 모자란다.
    #[error("not enough states for the factions")]
    NotEnoughStates,
    /// 점대칭 지도는 두 진영의 것이다.
    #[error("a symmetric map has two factions")]
    SymmetricFactions,
    /// 이 시드로는 짝이 맞는 지도가 나오지 않는다.
    #[error("this seed gives no symmetric map (its {0} do not pair up); try another --seed")]
    Asymmetric(String),
    /// 자리들을 삼각분할할 수 없다.
    #[error("triangulation: {0}")]
    Triangulation(#[from] delaunay::TriangulationError),
    /// 지리 자료를 읽지 못했다.
    #[error(transparent)]
    Geo(#[from] earth::GeoError),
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
    let placement = place::place(&mut rng, options.land, spacing, options.symmetric);
    let points: Vec<geometry::Point> = placement.sites.iter().map(|s| s.at).collect();
    let triangulation = delaunay::triangulate(&points)?;
    let cells = cells::build(
        &points,
        &triangulation,
        placement.width,
        placement.height,
        spacing,
        options.symmetric,
    )?;
    if options.symmetric {
        symmetry::check_neighbours(&cells.near)?;
    }
    // 1. 바다·육지·호수를 나누고, 4. 육지의 지형을 정하고, 3. 육지 사이에 간선을 낸다.
    let land = if options.symmetric {
        options.land.next_multiple_of(2)
    } else {
        options.land
    };
    let waters = land::classify(&placement.sites, &cells.near, land);
    let mut terrain = waters.terrain;
    land::terrain(&placement.sites, &mut terrain);
    let edges = land::edges(&points, &cells.near, &terrain);
    if let Some(long) = edges.iter().find(|e| e.distance > MAX_EDGE_KM) {
        return Err(GenerateError::EdgeTooLong(long.distance));
    }

    let size = [placement.width, placement.height];
    let mut map = Map::new(options, &points, size, &terrain, cells, edges);
    // 5. 강, 6. 주, 7. 진영, 8. 공업·보급 허브·철도, 9. 이름, 10. 처음 배치.
    rivers::rivers(&mut rng, &mut map, &placement.sites, &triangulation);
    if options.symmetric {
        // 강까지 짝을 맞춘 다음, 첫 진영의 절반만 채워 둘째 진영에 옮긴다.
        symmetry::pair_rivers(&mut map);
        let half = symmetry::split(&map)?;
        states::divide(&mut rng, &mut map, &half, 2);
        factions::alone(&mut map);
        economy::economy(&mut rng, &mut map);
        supply::supply(&mut map, rules);
        divisions::divisions(&mut map);
        divisions::ships(&mut map);
        symmetry::complete(&mut map);
        names::names(&mut rng, &mut map, &waters.lakes);
        return Ok(map);
    }
    states::states(&mut rng, &mut map, options.factions);
    factions::factions(&mut map, options.factions)?;
    economy::economy(&mut rng, &mut map);
    supply::supply(&mut map, rules);
    names::names(&mut rng, &mut map, &waters.lakes);
    divisions::divisions(&mut map);
    divisions::ships(&mut map);
    Ok(map)
}

impl Map {
    /// 자리와 지형과 간선으로 맵의 뼈대를 만든다. 주, 진영, 이름은 뒤의 단계가 채운다.
    fn new(
        options: &Options,
        points: &[geometry::Point],
        [width, height]: [i64; 2],
        terrain: &[Terrain],
        cells: cells::Cells,
        edges: Vec<Edge>,
    ) -> Map {
        let mut edges_of = vec![Vec::new(); points.len()];
        for (e, edge) in edges.iter().enumerate() {
            edges_of[edge.a].push(e);
            edges_of[edge.b].push(e);
        }
        let terrain_at = |n: usize| terrain[n];
        let seas_of = (cells.near.iter().zip(terrain))
            .map(|(near, terrain)| {
                let seas = near.iter().copied().filter(|_| terrain.is_land());
                seas.filter(|&n| terrain_at(n) == Terrain::Sea).collect()
            })
            .collect();
        let open_seas = (0..points.len())
            .map(|n| {
                let beside = cells.near[n].iter();
                terrain_at(n) == Terrain::Sea
                    && beside.copied().any(|m| terrain_at(m) == Terrain::Sea)
            })
            .collect();
        let provinces = points
            .iter()
            .zip(terrain)
            .zip(&cells.near)
            .map(|((&at, &terrain), near)| Province {
                key: String::new(),
                name: String::new(),
                terrain,
                at,
                state: None,
                hub: 0,
                factory: 0,
                // 바다와 경계를 맞댄 육지가 해안이다. 맵에는 육지끼리의 간선만 쓰므로 간선이
                // 아니라 셀의 이웃에서 본다(attack-lines-plan.md §8).
                coast: terrain.is_land() && near.iter().any(|&n| terrain_at(n) == Terrain::Sea),
            })
            .collect();
        Map {
            name: options.name.clone(),
            seed: options.seed,
            land: options.land,
            symmetric: options.symmetric,
            geo: None,
            geometry: cells.geometry,
            width,
            height,
            provinces,
            edges,
            states: Vec::new(),
            factions: Vec::new(),
            armies: Vec::new(),
            divisions: Vec::new(),
            edges_of,
            seas_of,
            open_seas,
        }
    }

    /// 두 파일을 데이터 디렉토리 `dir`에 쓴다. [`write()`]와 같다.
    pub fn write(&self, dir: &Path) -> Result<(), WriteError> {
        write::write(self, dir)
    }
}
