//! 처음 군단. 표가 정한 수만큼, 마주 보는 나라와의 국경을 나눠 선다.

use crate::GenerateError;
use crate::earth::files::{GeoError, Geography};
use crate::graph::components;
use crate::map::{Army, Division, Map, Unit};

/// 군단 하나의 국경 자리. 왼쪽부터 선다.
const LINE: [Unit; 7] = [
    Unit::Infantry,
    Unit::Infantry,
    Unit::Infantry,
    Unit::Breakthrough,
    Unit::Infantry,
    Unit::Infantry,
    Unit::Infantry,
];

/// 나라마다 군단을 놓는다. 군단은 보병 여섯과 돌파 하나가 국경에 서고, 기갑 하나가 그 뒤에 선다.
pub(crate) fn corps(
    geo: &Geography,
    city_cells: &[usize],
    map: &mut Map,
) -> Result<(), GenerateError> {
    let near: Vec<Vec<usize>> = (0..map.provinces.len())
        .map(|p| map.neighbours(p).map(|(_, n)| n).collect())
        .collect();
    for (f, setup) in geo.setup.countries.iter().enumerate() {
        let mut nth = 0;
        let mut counts = [0; 3]; // 보병, 돌파, 기갑
        let pieces = components(&near, |p| map.faction_of(p) == Some(f));
        for border in &setup.corps {
            let (other, count) = (&border.facing, border.count);
            let facing = (geo.setup.countries.iter()).position(|c| &c.id == other);
            let facing = facing.expect("읽을 때 확인한 나라");
            let city = border.near.as_ref().unwrap_or(&setup.capital);
            let city = (geo.cities.iter()).position(|c| &c.key == city);
            let city = city_cells[city.expect("읽을 때 확인한 도시")];
            let piece = (pieces.iter().find(|piece| piece.contains(&city)))
                .expect("시설이 있는 도시는 제 나라의 땅에 있다");
            let front = front(map, piece, facing);
            if front.is_empty() {
                let text = format!("{} and {other} share no border", setup.id);
                return Err(GeoError::Setup(text).into());
            }
            let slots = count * LINE.len();
            let line_cells = deepen(map, f, front.clone(), slots);
            for k in 0..count {
                nth += 1;
                let army = map.armies.len();
                map.armies.push(Army {
                    key: format!("a{}", army + 1),
                    faction: f,
                    name: format!("제{nth}군단"),
                });
                let place =
                    |slot: usize| line_cells[(2 * slot + 1) * line_cells.len() / (2 * slots)];
                let middle = front[(2 * k + 1) * front.len() / (2 * count)];
                let line = LINE
                    .iter()
                    .enumerate()
                    .map(|(n, &unit)| (unit, place(k * LINE.len() + n)));
                let behind = (Unit::Armor, behind(map, f, &front, middle));
                for (unit, at) in line.chain([behind]).collect::<Vec<_>>() {
                    let (number, kind) = match unit {
                        Unit::Infantry => (&mut counts[0], "보병사단"),
                        Unit::Breakthrough => (&mut counts[1], "돌파사단"),
                        Unit::Armor => (&mut counts[2], "기갑사단"),
                    };
                    *number += 1;
                    map.divisions.push(Division {
                        faction: f,
                        unit,
                        name: format!("제{number}{kind}"),
                        at,
                        army,
                    });
                }
            }
        }
    }
    Ok(())
}

/// 땅덩어리 `piece`의 칸 가운데 나라 `facing`과 맞닿은 것들. 국경을 따라 선 차례다.
fn front(map: &Map, piece: &[usize], facing: usize) -> Vec<usize> {
    let touches = |p: usize| (map.neighbours(p)).any(|(_, n)| map.faction_of(n) == Some(facing));
    let mut border: Vec<usize> = piece.iter().copied().filter(|&p| touches(p)).collect();
    border.sort_unstable();
    sim::line_up(&border, |p| {
        map.neighbours(p).map(|(_, n)| n).collect::<Vec<_>>()
    })
}

/// 해협처럼 국경이 짧아 한 칸에 셋보다 많이 서게 되면, 그 뒤의 칸들을 한 줄씩 더한다.
fn deepen(map: &Map, f: usize, mut cells: Vec<usize>, slots: usize) -> Vec<usize> {
    while cells.len() * 3 < slots {
        let mut more: Vec<usize> = (cells.iter())
            .flat_map(|&p| map.neighbours(p).map(|(_, n)| n))
            .filter(|n| map.faction_of(*n) == Some(f) && !cells.contains(n))
            .collect();
        more.sort_unstable();
        more.dedup();
        if more.is_empty() {
            break; // 나라가 그만큼 작다
        }
        cells.extend(more);
    }
    cells
}

/// 국경 `front`의 칸 `p` 바로 뒤의 칸. 국경에 들지 않는 이웃이고, 없으면 `p` 자신이다.
fn behind(map: &Map, f: usize, front: &[usize], p: usize) -> usize {
    (map.neighbours(p))
        .map(|(_, n)| n)
        .filter(|n| map.faction_of(*n) == Some(f) && !front.contains(n))
        .min()
        .unwrap_or(p)
}
