//! 처음 군단. 표가 정한 수만큼, 마주 보는 나라와의 국경을 나눠 선다.

use std::collections::BTreeSet;

use crate::GenerateError;
use crate::earth::files::{GeoError, Geography};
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
pub(crate) fn corps(geo: &Geography, map: &mut Map) -> Result<(), GenerateError> {
    for (f, setup) in geo.setup.countries.iter().enumerate() {
        let mut nth = 0;
        let mut counts = [0; 3]; // 보병, 돌파, 기갑
        for (other, &count) in &setup.corps {
            let facing = (geo.setup.countries.iter()).position(|c| &c.id == other);
            let facing = facing.expect("읽을 때 확인한 나라");
            let front = front(map, f, facing);
            if front.is_empty() {
                let text = format!("{} and {other} share no border", setup.id);
                return Err(GeoError::Setup(text).into());
            }
            let slots = count * LINE.len();
            for k in 0..count {
                nth += 1;
                let army = map.armies.len();
                map.armies.push(Army {
                    key: format!("a{}", army + 1),
                    faction: f,
                    name: format!("제{nth}군단"),
                });
                let place = |slot: usize| front[(2 * slot + 1) * front.len() / (2 * slots)];
                let middle = place(k * LINE.len() + LINE.len() / 2);
                let line = LINE
                    .iter()
                    .enumerate()
                    .map(|(n, &unit)| (unit, place(k * LINE.len() + n)));
                let behind = (Unit::Armor, behind(map, f, facing, middle));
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

/// 나라 `f`의 칸 가운데 `facing`과 맞닿은 것들. 국경을 따라 선 차례다.
fn front(map: &Map, f: usize, facing: usize) -> Vec<usize> {
    let touches = |p: usize| (map.neighbours(p)).any(|(_, n)| map.faction_of(n) == Some(facing));
    let border: Vec<usize> = (map.land_provinces())
        .filter(|&p| map.faction_of(p) == Some(f) && touches(p))
        .collect();
    sim::line_up(&border, |p| {
        map.neighbours(p).map(|(_, n)| n).collect::<Vec<_>>()
    })
}

/// 국경의 칸 `p` 바로 뒤의 칸. 국경에 닿지 않는 이웃이고, 없으면 `p` 자신이다.
fn behind(map: &Map, f: usize, facing: usize, p: usize) -> usize {
    let border: BTreeSet<usize> = front(map, f, facing).into_iter().collect();
    (map.neighbours(p))
        .map(|(_, n)| n)
        .filter(|n| map.faction_of(*n) == Some(f) && !border.contains(n))
        .min()
        .unwrap_or(p)
}
