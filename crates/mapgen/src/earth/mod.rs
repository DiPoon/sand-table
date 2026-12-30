//! 실제 땅의 지도를 만든다.
//!
//! 가상의 지도([`crate::generate`])와 달리 지형을 지어내지 않고, 공개된 지리 자료에서 뽑아
//! 레포에 둔 것(`data/geo/<이름>/`)을 읽는다. 나라의 묶음, 해협, 시설, 군단, 함대처럼 사람이 정한
//! 것은 그 폴더의 `setup.yaml`에 있다. 자료의 출처는 `data/geo/README.md`에 있다.
//!
//! 여기서도 정수만 쓴다. 투영에 드는 삼각함수는 자료를 뽑을 때 끝났다. 그래서 같은 자료와
//! 시드면 어느 기계에서나 바이트까지 같은 지도가 나온다.
//!
//! ## 읽는 순서
//!
//! `files.rs`(자료. 다른 지도의 한 부분이면 `cut.rs`가 자른다) → [`generate`](이 파일) → `place.rs`(자리와 칸)와
//! `gaps.rs`(좁은 바다와 좁은 땅) → `terrain.rs`(지형) →
//! `coast.rs`(해안의 모양) → `rivers.rs` → `settle.rs`(나라, 이름, 시설) → `supply.rs`(허브와
//! 철도) → `corps.rs`(처음 사단) → `fleet.rs`(처음 군함).

use std::collections::BTreeSet;

use sim::SplitMix64;

use crate::map::{Map, Terrain};
use crate::{GenerateError, Options, Rules, land};

mod coast;
mod corps;
mod cut;
mod files;
mod fleet;
mod gaps;
mod place;
mod rivers;
mod settle;
mod supply;
mod terrain;

pub use files::{GeoError, Geography};

/// 지리 자료에서 맵을 만든다. 같은 자료, 시드, 규칙이면 늘 같은 맵이다. `name`은 파일 이름이다.
pub fn generate(
    geo: &Geography,
    name: &str,
    seed: u64,
    rules: &Rules,
) -> Result<Map, GenerateError> {
    rules.check()?;
    if !crate::options::valid_name(name) {
        return Err(GenerateError::BadName(name.to_string()));
    }
    let mut rng = SplitMix64::new(seed);
    let mut places = place::place(&mut rng, geo)?;
    let mut terrain = terrain::terrain(geo, &places.owner, &places.dry, &places.sites);
    // 바다와 맞닿은 호수는 바다의 한 구석이다(둑으로 막은 만 따위).
    for (cell, near) in places.cells.near.iter().enumerate() {
        if terrain[cell] == Terrain::Lake && near.iter().any(|&n| terrain[n] == Terrain::Sea) {
            terrain[cell] = Terrain::Sea;
        }
    }
    let mut edges = land::edges(&places.sites, &places.cells.near, &terrain);

    let lens = terrain::Lens::of(geo);
    coast::shape(
        &mut places.cells.geometry,
        &places.sites,
        &places.dry,
        |at| lens.is_land(&geo.land, at),
    );
    check_neighbours(&places)?;
    rivers::rivers(geo, &places.cells.geometry, &places.dry, &mut edges);
    check_straits(geo, &places, &terrain)?;

    let options = Options {
        seed,
        name: name.to_string(),
        land: u32::try_from(places.dry.iter().filter(|&&d| d).count()).expect("작은 수"),
        factions: u32::try_from(geo.setup.countries.len()).expect("작은 수"),
        spacing: None,
        symmetric: false,
    };
    let size = [places.width, places.height];
    let mut map = Map::new(&options, &places.sites, size, &terrain, places.cells, edges);
    map.geo = Some(geo.name.clone());
    let city_cells = settle::settle(geo, &places.owner, &places.straits, &mut map)?;
    let fleets = fleet::fleets(geo, &city_cells, &map)?;
    supply::supply(&mut map, &places.straits, &fleets);
    corps::corps(geo, &city_cells, &mut map)?;
    fleet::launch(&mut map, &fleets);
    Ok(map)
}

/// 해협마다 두 육지 칸이 떨어져 있고, 가운데의 바다 칸이 둘에 함께 닿으며 물길의 양쪽 바다를 잇는가.
fn check_straits(
    geo: &Geography,
    places: &place::Places,
    terrain: &[Terrain],
) -> Result<(), GenerateError> {
    for (strait, cells) in geo.setup.straits.iter().zip(&places.straits) {
        let place::Strait {
            ends: [a, b],
            water,
        } = *cells;
        let water = water.expect("자리를 다 놓았다");
        let near = &places.cells.near;
        let wrong = |what: &str| {
            let text = format!("{}: {what}; try another --seed", strait.name);
            Err(GenerateError::Geometry(text))
        };
        if near[a].contains(&b) {
            return wrong("the two sides touch");
        }
        if terrain[water] != Terrain::Sea || !near[water].contains(&a) || !near[water].contains(&b)
        {
            return wrong("no sea between the two sides");
        }
        // 두 자리를 잇는 선의 어느 쪽에 있는가.
        let [p, q] = [a, b].map(|s| places.sites[s]);
        let side = |s: usize| {
            let at = places.sites[s];
            ((q.x - p.x) * (at.y - p.y) - (q.y - p.y) * (at.x - p.x)).signum()
        };
        let seas = near[water].iter().filter(|&&n| terrain[n] == Terrain::Sea);
        let sides: BTreeSet<i64> = seas.map(|&n| side(n)).collect();
        if !sides.contains(&1) || !sides.contains(&-1) {
            return wrong("it does not join the seas at its two ends");
        }
    }
    Ok(())
}

/// 해안을 맞춘 뒤에도 이웃이 그대로인가. 로더가 보는 것과 같은 검사다.
fn check_neighbours(places: &place::Places) -> Result<(), GenerateError> {
    let sites: Vec<[i32; 2]> = (places.sites.iter())
        .map(|p| [p.x, p.y].map(|n| i32::try_from(n).expect("지도는 작다")))
        .collect();
    let near =
        data::validate_geometry(&places.cells.geometry, &sites).map_err(GenerateError::Geometry)?;
    if near != places.cells.near {
        return Err(GenerateError::Geometry(
            "the coast changed the neighbours".into(),
        ));
    }
    Ok(())
}
