//! 강. 실제 강의 중심선을 가장 가까운 칸의 경계로 옮긴다.
//!
//! 강은 칸의 변에 붙으므로, 중심선의 구간마다 시작과 끝에 가까운 꼭짓점을 잡고 육지 사이의 변을
//! 따라 잇는다. 변의 비용이 중심선에서 멀수록 빠르게 커져서, 길은 강의 바로 옆을 따라간다.

use std::collections::{BTreeMap, BTreeSet};

use sim::world::MapGeometry;

use crate::earth::files::{Geography, Scale};
use crate::earth::terrain::{HALF, Lens};
use crate::geometry::{Point, SUBUNITS};
use crate::graph::Graph;
use crate::map::{Edge, River};

/// 이 등급까지는 큰 강이다(라인, 도나우, 비스와, 드네프르, 볼가가 든다).
const LARGE_RANK: i64 = 5;
/// 이 등급까지의 강을 그린다.
const SMALL_RANK: i64 = 8;
/// 작은 강은, 이름이 같은 구간을 모두 합친 길이가 이보다 짧으면 그리지 않는다(실제 km).
const SHORTEST: i64 = 190;
/// 중심선에서 간격의 이만큼(100분의 몇)보다 먼 변에는 강을 붙이지 않는다. 큰 호수를 건너는
/// 중심선이 호숫가를 돌지 않게 한다.
const STRAY_PERCENT: i64 = 110;
/// 강의 끝에서 이만큼(픽셀) 안에 물이 있으면 그 물로 나간다.
const MOUTH: usize = 3;

/// 간선마다 강을 붙인다.
pub(crate) fn rivers(geo: &Geography, geometry: &MapGeometry, dry: &[bool], edges: &mut [Edge]) {
    let sides = sides(geometry, edges);
    let mouths = mouths(geometry, dry, &sides);
    let spots: Vec<Point> = (geometry.vertices.iter())
        .map(|v| Point {
            x: i64::from(v[0]),
            y: i64::from(v[1]),
        })
        .collect();
    let mut length_of: BTreeMap<&str, i64> = BTreeMap::new();
    for stream in &geo.rivers {
        *length_of.entry(&stream.1).or_default() += length(&points(&stream.2));
    }
    let spacing = i64::from(geometry.spacing) * SUBUNITS;
    let stray = spacing * STRAY_PERCENT / 100;
    for stream in &geo.rivers {
        let (rank, name) = (stream.0, stream.1.as_str());
        let size = if rank <= LARGE_RANK {
            River::Large
        } else if rank <= SMALL_RANK && !name.is_empty() && length_of[name] >= SHORTEST {
            River::Small
        } else {
            continue;
        };
        let course = points(&stream.2);
        // 바다나 호수에 닿는 끝은 물가의 꼭짓점까지 간다.
        let at_water = [course[0], course[course.len() - 1]].map(|p| near_water(geo, p));
        let line = fine(geo.setup.scale, &course);
        for side in route(&sides, &spots, &line, spacing, &mouths, at_water) {
            let side = &sides[side];
            if away(&line, middle(&spots, side)) <= stray {
                let river = &mut edges[side.edge].river;
                *river = (*river).max(Some(size));
            }
        }
    }
}

/// 두 육지 칸 사이의 변 하나.
struct Side {
    a: usize,
    b: usize,
    /// 그 두 칸을 잇는 간선.
    edge: usize,
}

fn sides(geometry: &MapGeometry, edges: &[Edge]) -> Vec<Side> {
    let edge_of: BTreeMap<(usize, usize), usize> = (edges.iter().enumerate())
        .map(|(e, edge)| ((edge.a, edge.b), e))
        .collect();
    let mut cell_of = BTreeMap::new();
    let mut out = Vec::new();
    for (cell, polygon) in geometry.polygons.iter().enumerate() {
        for (&a, &b) in polygon.iter().zip(polygon.iter().cycle().skip(1)) {
            cell_of.insert((a, b), cell);
            if let Some(&other) = cell_of.get(&(b, a))
                && let Some(&edge) = edge_of.get(&(other.min(cell), other.max(cell)))
            {
                let [a, b] = [a, b].map(|v| usize::try_from(v).expect("꼭짓점 번호"));
                out.push(Side { a, b, edge });
            }
        }
    }
    out
}

/// 강이 물로 나갈 수 있는 꼭짓점: 육지 사이의 변과 물의 칸에 함께 든다.
fn mouths(geometry: &MapGeometry, dry: &[bool], sides: &[Side]) -> Vec<usize> {
    let wet: BTreeSet<usize> = (geometry.polygons.iter().zip(dry))
        .filter(|&(_, &dry)| !dry)
        .flat_map(|(polygon, _)| polygon)
        .map(|&v| usize::try_from(v).expect("꼭짓점 번호"))
        .collect();
    let ends: BTreeSet<usize> = sides.iter().flat_map(|side| [side.a, side.b]).collect();
    ends.intersection(&wet).copied().collect()
}

/// 실제 km의 자리 `p`에서 [`MOUTH`]픽셀 안에 물이 있는가. 강어귀의 좁은 만은 격자에 나타나지 않아,
/// 자료의 강은 그만큼 안쪽에서 끝난다.
fn near_water(geo: &Geography, p: Point) -> bool {
    let land = &geo.land;
    let at = Lens::of(geo).pixel_at(land, geo.setup.scale.to_map(p));
    let mut around = BTreeSet::from([at]);
    for _ in 0..MOUTH {
        let next: Vec<usize> = around.iter().flat_map(|&i| land.beside(i)).collect();
        around.extend(next);
    }
    around.iter().any(|&i| land.values[i] < HALF)
}

/// `[x, y, x, y, …]`를 점으로.
fn points(flat: &[i64]) -> Vec<Point> {
    flat.as_chunks()
        .0
        .iter()
        .map(|&[x, y]| Point { x, y })
        .collect()
}

fn length(line: &[Point]) -> i64 {
    line.windows(2).map(|w| w[0].distance(w[1])).sum()
}

/// 실제 km의 선을 지도의 눈금(1/1,024km)으로.
fn fine(scale: Scale, line: &[Point]) -> Vec<Point> {
    line.iter()
        .map(|p| {
            let on_map = |n: i64| n * scale.map * SUBUNITS / scale.real;
            Point {
                x: on_map(p.x),
                y: on_map(p.y),
            }
        })
        .collect()
}

fn middle(spots: &[Point], side: &Side) -> Point {
    let (a, b) = (spots[side.a], spots[side.b]);
    Point {
        x: i64::midpoint(a.x, b.x),
        y: i64::midpoint(a.y, b.y),
    }
}

/// 점에서 꺾은선까지의 거리.
fn away(line: &[Point], p: Point) -> i64 {
    let to_segment = |a: Point, b: Point| {
        let along = (b.x - a.x) * (p.x - a.x) + (b.y - a.y) * (p.y - a.y);
        let whole = a.distance_squared(b);
        if along <= 0 || whole == 0 {
            p.distance(a)
        } else if along >= whole {
            p.distance(b)
        } else {
            (crate::geometry::orientation(a, b, p) / whole.isqrt()).abs()
        }
    };
    (line.windows(2))
        .map(|w| to_segment(w[0], w[1]))
        .min()
        .expect("선에는 점이 둘 이상 있다")
}

/// 선의 시작에서 끝까지 가장 알맞은 변들. `at_water`인 끝은 `mouths` 가운데 하나에서 끝난다.
fn route(
    sides: &[Side],
    spots: &[Point],
    line: &[Point],
    spacing: i64,
    mouths: &[usize],
    at_water: [bool; 2],
) -> Vec<usize> {
    let mut graph = Graph::new(spots.len());
    let mut touched: Vec<usize> = Vec::new();
    let mut by_ends = BTreeMap::new();
    for (k, side) in sides.iter().enumerate() {
        // 비용 = 변의 길이 × (16 + 떨어진 km²).
        let off = away(line, middle(spots, side)) / SUBUNITS;
        let cost = spots[side.a].distance(spots[side.b]) * (16 + off * off);
        graph.connect(side.a, side.b, u64::try_from(cost).expect("0 이상이다"));
        touched.extend([side.a, side.b]);
        by_ends.insert((side.a.min(side.b), side.a.max(side.b)), k);
    }
    let closest = |p: Point, at_water: bool| {
        let nearest = |among: &[usize]| {
            let from = |&v: &usize| (spots[v].distance_squared(p), v);
            among.iter().copied().min_by_key(from)
        };
        // 한 칸보다 먼 물가는 다른 물이다(저수지 곁을 지나는 강의 중간 따위).
        (nearest(mouths).filter(|&v| at_water && spots[v].distance(p) <= spacing))
            .or_else(|| nearest(&touched))
            .expect("육지 칸의 변이 있다")
    };
    let start = closest(line[0], at_water[0]);
    let end = closest(line[line.len() - 1], at_water[1]);
    let distance = graph.shortest_from(&[start]).distance;
    let mut out = Vec::new();
    let mut here = end;
    while here != start {
        let Some(d) = distance[here] else {
            return Vec::new(); // 다른 땅덩어리
        };
        let back = (graph.links[here].iter())
            .filter(|link| distance[link.to].is_some_and(|near| near + link.cost == d))
            .min_by_key(|link| link.to);
        let Some(back) = back else {
            return Vec::new();
        };
        out.push(by_ends[&(here.min(back.to), here.max(back.to))]);
        here = back.to;
    }
    out
}
