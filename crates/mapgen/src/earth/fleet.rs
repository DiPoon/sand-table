//! 처음 군함. 표가 항구마다 정한 수만큼 그 앞바다에 있다.

use crate::GenerateError;
use crate::earth::files::{GeoError, Geography};
use crate::map::{Division, Map, Unit};

/// 표에 적힌 함대 하나.
pub(crate) struct Fleet {
    /// 나라.
    pub faction: usize,
    /// 항구인 칸. 허브가 놓인다(`supply.rs`).
    pub port: usize,
    /// 그 앞바다.
    sea: usize,
    ships: u32,
}

/// 표의 함대들을 나라의 차례로, 나라 안에서는 도시의 이름 순으로 읽는다. 제 나라의 바닷가 도시가 아니면 거부한다.
pub(crate) fn fleets(
    geo: &Geography,
    city_cells: &[Option<usize>],
    map: &Map,
) -> Result<Vec<Fleet>, GenerateError> {
    let mut fleets = Vec::new();
    for (faction, setup) in geo.setup.countries.iter().enumerate() {
        for (name, &ships) in &setup.fleet {
            let wrong = |what: &str| GeoError::Setup(format!("{}: {name} {what}", setup.id));
            let city = geo.cities.iter().position(|c| &c.key == name);
            let port = city_cells[city.expect("읽을 때 확인한 도시")]
                .filter(|&p| map.faction_of(p) == Some(faction))
                .ok_or_else(|| wrong("is not on its land"))?;
            let sea = map.roadstead(port);
            fleets.push(Fleet {
                faction,
                port,
                sea: sea.ok_or_else(|| wrong("does not touch the sea"))?,
                ships,
            });
        }
    }
    Ok(fleets)
}

/// 군함을 놓는다. 이름의 번호는 나라마다 1부터 센다.
pub(crate) fn launch(map: &mut Map, fleets: &[Fleet]) {
    let mut numbers = vec![0; map.factions.len()];
    for fleet in fleets {
        for _ in 0..fleet.ships {
            let number = &mut numbers[fleet.faction];
            *number += 1;
            map.divisions.push(Division {
                faction: fleet.faction,
                unit: Unit::Warship,
                name: format!("군함 {number}호"),
                at: fleet.sea,
                army: None,
            });
        }
    }
}
