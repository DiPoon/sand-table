//! 처음 군단. 표가 정한 수만큼, 마주 보는 나라와의 국경을 나눠 선다.

use std::collections::BTreeSet;

use crate::GenerateError;
use crate::choose::first_max_by_key;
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
    city_cells: &[Option<usize>],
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
            let city = border.near.as_ref().unwrap_or(&setup.center);
            let city = (geo.cities.iter()).position(|c| &c.key == city);
            let cell = city_cells[city.expect("읽을 때 확인한 도시")];
            let piece = pieces
                .iter()
                .find(|piece| cell.is_some_and(|cell| piece.contains(&cell)));
            let Some(piece) = piece else {
                let city = border.near.as_ref().unwrap_or(&setup.center);
                let text = format!("{city} is not on the land of {}", setup.id);
                return Err(GeoError::Setup(text).into());
            };
            let across = match border.overseas {
                true => map.seas_beside(|p| map.faction_of(p) == Some(facing)),
                false => BTreeSet::new(),
            };
            let faces = |p: usize| match border.overseas {
                true => map.seas_of[p].iter().any(|sea| across.contains(sea)),
                false => near[p].iter().any(|&n| map.faction_of(n) == Some(facing)),
            };
            let fronts = fronts(&near, map, piece, faces);
            if fronts.is_empty() {
                let what = if border.overseas {
                    "narrow sea"
                } else {
                    "border"
                };
                let text = format!("{} and {other} share no {what}", setup.id);
                return Err(GeoError::Setup(text).into());
            }
            // 국경의 조각과, 그 조각에 서는 군단 가운데 몇 번째인가.
            let shares = share(&fronts, count);
            let posts = (fronts.iter().zip(&shares))
                .flat_map(|(front, &share)| (0..share).map(move |k| (front, share, k)));
            for (front, count, k) in posts {
                let slots = count * LINE.len();
                let line_cells = deepen(map, f, front.clone(), slots);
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
                let behind = (Unit::Armor, behind(map, f, front, middle));
                for (unit, at) in line.chain([behind]).collect::<Vec<_>>() {
                    let (number, kind) = match unit {
                        Unit::Infantry => (&mut counts[0], "보병사단"),
                        Unit::Breakthrough => (&mut counts[1], "돌파사단"),
                        Unit::Armor => (&mut counts[2], "기갑사단"),
                        Unit::Warship => unreachable!("군단에는 군함이 없다"),
                    };
                    *number += 1;
                    map.divisions.push(Division {
                        faction: f,
                        unit,
                        name: format!("제{number}{kind}"),
                        at,
                        army: Some(army),
                    });
                }
            }
        }
    }
    Ok(())
}

/// 땅덩어리 `piece`의 칸 가운데 `faces`인 것(상대와 맞닿은 칸)들. 이어진 조각마다 국경을 따라 선 차례다.
/// 한 칸 건너에서 이어지는 조각은 하나로 친다.
fn fronts(
    near: &[Vec<usize>],
    map: &Map,
    piece: &[usize],
    faces: impl Fn(usize) -> bool,
) -> Vec<Vec<usize>> {
    let mut border: Vec<usize> = piece.iter().copied().filter(|&p| faces(p)).collect();
    border.sort_unstable();
    let home = map.faction_of(piece[0]);
    let inside = |p: usize| border.binary_search(&p).is_ok();
    // 국경의 칸마다, 곧바로나 제 나라의 칸 하나를 건너 이어지는 국경의 칸들.
    let mut linked = vec![Vec::new(); near.len()];
    for &p in &border {
        for &n in near[p].iter().filter(|&&n| map.faction_of(n) == home) {
            linked[p].extend(std::iter::once(n).chain(near[n].iter().copied()));
        }
    }
    components(&linked, inside)
        .iter()
        .map(|cells| {
            // 바로 맞닿은 조각마다 줄을 세우고, 조각끼리는 가까운 끝을 맞대어 잇는다.
            let lines = components(near, |p| cells.contains(&p))
                .into_iter()
                .map(|mut line| {
                    line.sort_unstable();
                    sim::line_up(&line, |p| near[p].iter().copied())
                })
                .collect();
            chain(map, lines)
        })
        .collect()
}

/// 줄들을 한 줄로 잇는다. 어느 줄에서 시작하든 그 끝에 가장 가까운 줄을(필요하면 뒤집어) 잇고,
/// 그렇게 이은 것 가운데 건너뛴 거리가 가장 짧은 것을 고른다.
fn chain(map: &Map, lines: Vec<Vec<usize>>) -> Vec<usize> {
    let apart = |a: usize, b: usize| map.provinces[a].at.distance(map.provinces[b].at);
    let ends = |line: &[usize]| (line[0], line[line.len() - 1]);
    let from = |start: usize, flip: bool| {
        let mut rest = lines.clone();
        let mut whole = rest.remove(start);
        if flip {
            whole.reverse();
        }
        let mut gaps = 0;
        while !rest.is_empty() {
            let last = whole[whole.len() - 1];
            let (gap, k, flip) = (rest.iter().enumerate())
                .flat_map(|(k, line)| {
                    let (first, end) = ends(line);
                    [(apart(last, first), k, false), (apart(last, end), k, true)]
                })
                .min()
                .expect("남은 줄이 있다");
            let mut next = rest.remove(k);
            if flip {
                next.reverse();
            }
            whole.append(&mut next);
            gaps += gap;
        }
        (gaps, whole)
    };
    (0..lines.len())
        .flat_map(|start| [from(start, false), from(start, true)])
        .min()
        .expect("줄이 하나는 있다")
        .1
}

/// 군단 `count`개를 조각에 나눈다: 하나씩, 군단마다의 길이가 가장 길게 남는 조각에(같으면 앞의 것).
/// 그래서 군단 하나가 멀리 떨어진 두 조각에 나뉘어 서지 않는다.
fn share(fronts: &[Vec<usize>], count: usize) -> Vec<usize> {
    let mut shares = vec![0; fronts.len()];
    for _ in 0..count {
        // 길이 ÷ (군단 + 1)끼리 견준다. 분수가 정확하도록 큰 수를 곱해 둔다.
        let left = |k: usize| fronts[k].len() * 1_000 / (shares[k] + 1);
        let longest = first_max_by_key(0..fronts.len(), left).expect("조각이 있다");
        shares[longest] += 1;
    }
    shares
}

/// 국경이 짧아 한 칸에 셋보다 많이 서게 되면, 그 뒤의 칸들을 한 줄씩 더한다.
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
