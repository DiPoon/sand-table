//! 육지 칸과 물 칸의 경계를 실제 해안에 맞춘다.
//!
//! 칸은 자리에서 가까운 쪽끼리 나눈 다각형이라 경계가 곧은 선이다. 육지의 자리는 땅에, 물의
//! 자리는 물에 있으므로 둘 사이에는 반드시 해안이 있다. 그래서 그 변의 꼭짓점을 가까운 해안으로
//! 옮기고, 변을 잘게 나눠 해안을 따라 휘게 한다. 이웃 관계는 바뀌지 않는다.
//!
//! 지키는 것은 로더가 보는 것([`data::validate_geometry`])이다: 다각형의 모든 변이 자기 자리에서
//! 시계 방향으로 보이고, 변이 너무 짧지 않다. 그것을 깨는 이동은 줄이거나 하지 않는다.

use std::collections::{BTreeMap, BTreeSet};

use sim::world::MapGeometry;

use crate::geometry::{Point, SUBUNITS};

/// 눈금(1/1,024km) 단위의 자리.
type Spot = [i64; 2];

/// 자리에서 변까지의 거리와 변의 길이가 이보다 짧아지지 않게 한다(눈금). 로더의 한도는 간격의
/// 1/40(1km)이다.
const LEAST: i64 = SUBUNITS * 3 / 2;
/// 꼭짓점을 해안으로 옮기는 가장 먼 거리(간격의 100분의 몇).
const REACH_PERCENT: i64 = 120;
/// 꼭짓점을 옮기는 일을 되풀이하는 수.
const PASSES: usize = 4;
/// 변 하나를 나누는 조각의 길이(눈금)와 가장 많은 조각.
const PIECE: i64 = 6 * SUBUNITS;
const MOST_PIECES: i64 = 8;
/// 자리에서 변으로 가는 길을 이만큼으로 나눠 해안을 찾는다.
const STEPS: i64 = 48;

/// 열여섯 방향. 길이가 1,024다.
const DIRECTIONS: [Spot; 16] = [
    [1024, 0],
    [946, 392],
    [724, 724],
    [392, 946],
    [0, 1024],
    [-392, 946],
    [-724, 724],
    [-946, 392],
    [-1024, 0],
    [-946, -392],
    [-724, -724],
    [-392, -946],
    [0, -1024],
    [392, -946],
    [724, -724],
    [946, -392],
];

/// `geometry`의 해안을 맞춘다. `is_land`는 눈금 단위의 자리가 땅인가를 답한다.
pub(crate) fn shape(
    geometry: &mut MapGeometry,
    sites: &[Point],
    dry: &[bool],
    is_land: impl Fn(Spot) -> bool,
) {
    let sites: Vec<Spot> = sites
        .iter()
        .map(|p| [p.x * SUBUNITS, p.y * SUBUNITS])
        .collect();
    let mut used: BTreeSet<[i32; 2]> = geometry.vertices.iter().copied().collect();
    // 꼭짓점 하나가 움직이면 이웃이 움직일 자리가 난다. 그래서 몇 번 되풀이한다.
    for _ in 0..PASSES {
        move_corners(geometry, &sites, dry, &mut used, &is_land);
    }
    bend_sides(geometry, &sites, dry, &mut used, &is_land);
}

fn spot(geometry: &MapGeometry, v: u32) -> Spot {
    geometry.vertices[index(v)].map(i64::from)
}

fn index(v: u32) -> usize {
    usize::try_from(v).expect("꼭짓점 번호는 usize에 들어간다")
}

fn grid(at: Spot) -> [i32; 2] {
    at.map(|n| i32::try_from(n).expect("지도 안의 좌표는 i32에 들어간다"))
}

/// `a`에서 `b`로 `n / d`만큼 간 자리.
fn part(a: Spot, b: Spot, n: i64, d: i64) -> Spot {
    [0, 1].map(|k| a[k] + (b[k] - a[k]) * n / d)
}

fn length(a: Spot, b: Spot) -> i64 {
    ((b[0] - a[0]).pow(2) + (b[1] - a[1]).pow(2)).isqrt()
}

/// 변 `a → b`가 자리 `site`에서 시계 방향으로, [`LEAST`]보다 멀리 보이고 그보다 짧지 않은가.
fn sound(site: Spot, a: Spot, b: Spot) -> bool {
    let cross = i128::from(a[0] - site[0]) * i128::from(b[1] - site[1])
        - i128::from(a[1] - site[1]) * i128::from(b[0] - site[0]);
    let side = length(a, b);
    side >= LEAST && cross >= i128::from(side) * i128::from(LEAST)
}

/// 물과 육지가 함께 만나는 꼭짓점을 가장 가까운 해안으로 옮긴다.
fn move_corners(
    geometry: &mut MapGeometry,
    sites: &[Spot],
    dry: &[bool],
    used: &mut BTreeSet<[i32; 2]>,
    is_land: &impl Fn(Spot) -> bool,
) {
    let mut cells = vec![Vec::new(); geometry.vertices.len()];
    for (cell, polygon) in geometry.polygons.iter().enumerate() {
        for &v in polygon {
            cells[index(v)].push(cell);
        }
    }
    let most = [0, 1].map(|k| geometry.vertices.iter().map(|v| v[k]).max().unwrap_or(0));
    let reach = i64::from(geometry.spacing) * SUBUNITS * REACH_PERCENT / 100;
    for v in 0..geometry.vertices.len() {
        let old = geometry.vertices[v];
        let on_rim = (0..2).any(|k| old[k] == 0 || old[k] == most[k]);
        let coastal = cells[v].iter().any(|&c| dry[c]) && cells[v].iter().any(|&c| !dry[c]);
        if on_rim || !coastal {
            continue;
        }
        let from = old.map(i64::from);
        let Some(to) = nearest_coast(from, reach, is_land) else {
            continue;
        };
        // 다 옮길 수 없으면 덜 옮긴다.
        for n in (1..=8).rev() {
            let new = grid(part(from, to, n, 8));
            if used.contains(&new) {
                continue;
            }
            geometry.vertices[v] = new;
            if cells[v]
                .iter()
                .all(|&c| sound_around(geometry, sites[c], c, v))
            {
                used.remove(&old);
                used.insert(new);
                break;
            }
            geometry.vertices[v] = old;
        }
    }
}

/// 다각형 `cell`에서 꼭짓점 `v`에 닿는 두 변이 괜찮은가.
fn sound_around(geometry: &MapGeometry, site: Spot, cell: usize, v: usize) -> bool {
    let polygon = &geometry.polygons[cell];
    let k = polygon
        .iter()
        .position(|&u| index(u) == v)
        .expect("이 칸의 꼭짓점이다");
    let n = polygon.len();
    let [before, here, after] = [k + n - 1, k, k + 1].map(|k| spot(geometry, polygon[k % n]));
    sound(site, before, here) && sound(site, here, after)
}

/// `from`에서 열여섯 방향으로 나아가 처음 만나는 해안 가운데 가장 가까운 것.
fn nearest_coast(from: Spot, reach: i64, is_land: &impl Fn(Spot) -> bool) -> Option<Spot> {
    let here = is_land(from);
    let along = |direction: Spot, far: i64| [0, 1].map(|k| from[k] + direction[k] * far / SUBUNITS);
    for far in (1..=reach / SUBUNITS).map(|km| km * SUBUNITS) {
        for direction in DIRECTIONS {
            if is_land(along(direction, far)) != here {
                let (mut near, mut over) = (far - SUBUNITS, far);
                while over - near > 16 {
                    let middle = i64::midpoint(near, over);
                    if is_land(along(direction, middle)) == here {
                        near = middle;
                    } else {
                        over = middle;
                    }
                }
                return Some(along(direction, over));
            }
        }
    }
    None
}

/// 육지와 물 사이의 변을 조각으로 나누고, 조각의 끝을 해안으로 옮긴다.
fn bend_sides(
    geometry: &mut MapGeometry,
    sites: &[Spot],
    dry: &[bool],
    used: &mut BTreeSet<[i32; 2]>,
    is_land: &impl Fn(Spot) -> bool,
) {
    // 변마다 그 변을 시계 방향으로 도는 칸. 육지 칸이 도는 방향으로 센다.
    let mut walked = BTreeMap::new();
    for (cell, polygon) in geometry.polygons.iter().enumerate() {
        for (&a, &b) in polygon.iter().zip(polygon.iter().cycle().skip(1)) {
            walked.insert((a, b), cell);
        }
    }
    let mut bent: BTreeMap<(u32, u32), Vec<u32>> = BTreeMap::new();
    for (&(a, b), &land) in &walked {
        let Some(&water) = walked.get(&(b, a)) else {
            continue; // 지도의 끝
        };
        if !dry[land] || dry[water] {
            continue;
        }
        let ends = [a, b].map(|v| spot(geometry, v));
        let curve = follow(ends, sites[land], sites[water], is_land);
        let mut ids = Vec::new();
        for at in curve.into_iter().map(grid) {
            if used.insert(at) {
                ids.push(u32::try_from(geometry.vertices.len()).expect("꼭짓점 수는 u32 이하"));
                geometry.vertices.push(at);
            }
        }
        bent.insert((b, a), ids.iter().rev().copied().collect());
        bent.insert((a, b), ids);
    }
    for polygon in &mut geometry.polygons {
        let mut whole = Vec::with_capacity(polygon.len());
        for (&a, &b) in polygon.iter().zip(polygon.iter().cycle().skip(1)) {
            whole.push(a);
            whole.extend(bent.get(&(a, b)).into_iter().flatten());
        }
        *polygon = whole;
    }
}

/// 변의 두 끝 사이에 놓을 점들. 육지 칸에서 시계 방향의 차례다.
///
/// 변을 고르게 나눈 점마다 `육지의 자리 → 그 점 → 물의 자리`로 꺾인 길을 걸으며 땅이 물로 바뀌는
/// 곳을 찾는다. 이 길들은 서로 만나지 않으므로 찾은 점들은 대개 엉키지 않는다. 그래도 자리에서
/// 보아 차례가 뒤집히는 점이 있으면, 괜찮아질 때까지 원래의 점 쪽으로 되돌린다.
fn follow(
    [a, b]: [Spot; 2],
    land: Spot,
    water: Spot,
    is_land: &impl Fn(Spot) -> bool,
) -> Vec<Spot> {
    let pieces = (length(a, b) / PIECE).min(MOST_PIECES);
    let straight: Vec<Spot> = (1..pieces).map(|n| part(a, b, n, pieces)).collect();
    let mut curve: Vec<Spot> = straight
        .iter()
        .map(|&middle| crossing(land, middle, water, is_land).unwrap_or(middle))
        .collect();
    let pieces_sound = |curve: &[Spot]| -> Vec<bool> {
        let line: Vec<Spot> = [a].iter().chain(curve).chain([&b]).copied().collect();
        (line.windows(2))
            .map(|w| sound(land, w[0], w[1]) && sound(water, w[1], w[0]))
            .collect()
    };
    for round in 1..=12 {
        let good = pieces_sound(&curve);
        if good.iter().all(|&g| g) {
            return curve;
        }
        for (k, at) in curve.iter_mut().enumerate() {
            if !(good[k] && good[k + 1]) {
                *at = if round > 8 {
                    straight[k]
                } else {
                    part(*at, straight[k], 1, 3)
                };
            }
        }
    }
    if pieces_sound(&curve).iter().all(|&g| g) {
        curve
    } else {
        Vec::new() // 곧은 변 그대로
    }
}

/// `land → middle → water`의 길에서 땅이 물로 바뀌는 곳 가운데 `middle`에 가장 가까운 것.
fn crossing(
    land: Spot,
    middle: Spot,
    water: Spot,
    is_land: &impl Fn(Spot) -> bool,
) -> Option<Spot> {
    // 걸음 n은 -STEPS(육지의 자리)에서 0(가운데)을 지나 STEPS(물의 자리)까지다.
    let at = |n: i64| {
        let end = if n < 0 { land } else { water };
        part(middle, end, n.abs(), STEPS)
    };
    (-STEPS..STEPS)
        .filter(|&n| is_land(at(n)) && !is_land(at(n + 1)))
        .min_by_key(|&n| (n.abs().max((n + 1).abs()), n))
        .map(|n| part(at(n), at(n + 1), 1, 2))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{cells, delaunay::triangulate};

    /// 물결치는 해안을 사이에 둔 자리들. 맞춘 다음에도 로더의 검사를 지나고 이웃이 그대로이며,
    /// 해안에 닿은 꼭짓점이 실제로 물결을 따라간다.
    #[test]
    fn the_border_follows_a_wavy_coast() {
        // 해안: y = 200 + |((x + 40) mod 80) - 40| - 20. 톱니 하나가 80km다.
        let wave = |x: i64| {
            200 * SUBUNITS + ((x + 40 * SUBUNITS).rem_euclid(80 * SUBUNITS) - 40 * SUBUNITS).abs()
                - 20 * SUBUNITS
        };
        let is_land = |[x, y]: Spot| y < wave(x);
        let mut sites = Vec::new();
        for row in 0..8 {
            for column in 0..8 {
                sites.push(Point {
                    x: 25 + 50 * column + (row * 7 + column * 3) % 5,
                    y: 25 + 50 * row + (row * 3 + column * 11) % 7,
                });
            }
        }
        let dry: Vec<bool> = (sites.iter())
            .map(|p| is_land([p.x * SUBUNITS, p.y * SUBUNITS]))
            .collect();
        let triangulation = triangulate(&sites).unwrap();
        let cells = cells::build(&sites, &triangulation, 410, 410, 40, false).unwrap();
        let mut geometry = cells.geometry;
        shape(&mut geometry, &sites, &dry, is_land);
        let km: Vec<[i32; 2]> = (sites.iter())
            .map(|p| [p.x, p.y].map(|n| i32::try_from(n).unwrap()))
            .collect();
        assert_eq!(data::validate_geometry(&geometry, &km).unwrap(), cells.near);

        let mut coast = BTreeSet::new();
        for (cell, polygon) in geometry.polygons.iter().enumerate() {
            coast.extend(polygon.iter().map(|&v| (v, dry[cell])));
        }
        let coast: Vec<Spot> = (coast.iter())
            .filter(|&&(v, dry)| dry && coast.contains(&(v, false)))
            .map(|&(v, _)| spot(&geometry, v))
            .filter(|[x, _]| (1..410 * SUBUNITS).contains(x))
            .collect();
        let close = coast
            .iter()
            .filter(|[x, y]| (y - wave(*x)).abs() < 3 * SUBUNITS)
            .count();
        assert!(
            coast.len() > 40 && close * 10 >= coast.len() * 8,
            "{close} of {}",
            coast.len()
        );
    }
}
