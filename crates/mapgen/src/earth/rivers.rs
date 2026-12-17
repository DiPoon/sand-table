//! 강. 실제 강의 중심선을 가장 가까운 칸의 경계로 옮긴다.
//!
//! 강은 칸의 변에 붙으므로, 중심선의 구간마다 시작과 끝에 가까운 꼭짓점을 잡고 육지 사이의 변을
//! 따라 잇는다. 변의 비용이 중심선에서 멀수록 빠르게 커져서, 길은 강의 바로 옆을 따라간다.

use std::collections::BTreeMap;

use sim::world::MapGeometry;

use crate::earth::files::{Geography, Scale};
use crate::geometry::{Point, SUBUNITS};
use crate::graph::Graph;
use crate::map::{Edge, River};

/// 이 등급까지는 큰 강이다(라인, 도나우, 비스와, 드네프르, 볼가가 든다).
const LARGE_RANK: i64 = 5;
/// 이 등급까지의 강을 그린다.
const SMALL_RANK: i64 = 8;
/// 이름이 같은 구간을 모두 합친 길이가 이보다 짧은 강은 그리지 않는다(실제 km).
const SHORTEST: i64 = 250;
/// 중심선에서 간격의 이만큼(100분의 몇)보다 먼 변에는 강을 붙이지 않는다. 큰 호수를 건너는
/// 중심선이 호숫가를 돌지 않게 한다.
const STRAY_PERCENT: i64 = 60;

/// 간선마다 강을 붙인다.
pub(crate) fn rivers(geo: &Geography, geometry: &MapGeometry, edges: &mut [Edge]) {
    let sides = sides(geometry, edges);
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
    let stray = i64::from(geometry.spacing) * SUBUNITS * STRAY_PERCENT / 100;
    for stream in &geo.rivers {
        let (rank, name) = (stream.0, stream.1.as_str());
        if rank > SMALL_RANK || (name.is_empty() && rank > LARGE_RANK) || length_of[name] < SHORTEST
        {
            continue;
        }
        let size = if rank <= LARGE_RANK {
            River::Large
        } else {
            River::Small
        };
        let line = fine(geo.setup.scale, &points(&stream.2));
        for side in route(&sides, &spots, &line) {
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

/// `[x, y, x, y, …]`를 점으로.
fn points(flat: &[i64]) -> Vec<Point> {
    flat.chunks_exact(2)
        .map(|p| Point { x: p[0], y: p[1] })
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

/// 선의 시작에서 끝까지 가장 알맞은 변들.
fn route(sides: &[Side], spots: &[Point], line: &[Point]) -> Vec<usize> {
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
    let closest = |p: Point| {
        (touched.iter().copied())
            .min_by_key(|&v| (spots[v].distance_squared(p), v))
            .expect("육지 칸의 변이 있다")
    };
    let (start, end) = (closest(line[0]), closest(line[line.len() - 1]));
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
