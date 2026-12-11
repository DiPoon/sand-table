//! 셀의 인접, 바다·육지·호수, 육지의 지형, 육지 사이의 간선(land-war-plan.md §4의 1·3·4번).

use crate::delaunay::Triangulation;
use crate::geometry::{Center, Point, SUBUNITS, circumcenter};
use crate::graph::components;
use crate::map::{Edge, Terrain};
use crate::place::Site;

/// 경계가 간격의 이만큼(1/40) 이상 맞닿아야 이웃이다. 그보다 짧으면 모서리가 닿은 것이다.
/// 기본 간격 40km에서 1km. 클라이언트의 종단 테스트가 이 값의 0.5배와 1.5배로 대조한다.
const BORDER_SHARE: i128 = 40;

/// 셀마다, 경계를 맞댄 셀들(육지든 물이든). 번호 순.
///
/// 두 셀의 경계는 둘을 잇는 삼각분할의 변 양쪽 삼각형의 외심을 잇는 선분이다. 그 길이가
/// 간격의 1/40보다 짧으면 이웃이 아니다. 그러면 클라이언트가 모서리만 닿게 그리는 두 셀은,
/// 클라이언트와 생성기가 (한 원 위의 네 점에서) 서로 다른 삼각분할을 골랐더라도 이웃이
/// 아니다. 볼록 껍질의 변(맵의 가장자리)은 건너뛴다. 가장자리는 늘 바다다.
pub(crate) fn cell_neighbours(
    points: &[Point],
    triangulation: &Triangulation,
    spacing: u32,
) -> Vec<Vec<usize>> {
    let centers: Vec<Center> = triangulation
        .triangles
        .iter()
        .map(|t| {
            circumcenter(points[t[0]], points[t[1]], points[t[2]])
                .expect("삼각분할의 삼각형은 납작하지 않다")
        })
        .collect();
    // 길이 ≥ 간격/40 ⇔ (40 × 길이)² ≥ 간격². 길이는 km의 1/SUBUNITS 단위다.
    let shortest = i128::from(spacing) * i128::from(SUBUNITS);
    let mut near = vec![Vec::new(); points.len()];
    for (t, neighbours) in triangulation.neighbors.iter().enumerate() {
        for (k, &other) in neighbours.iter().enumerate() {
            let Some(o) = other else { continue }; // 볼록 껍질의 변
            if o < t {
                continue; // 변 하나를 양쪽 삼각형에서 한 번씩 보지 않게
            }
            let dx = (centers[t].x - centers[o].x).abs();
            let dy = (centers[t].y - centers[o].y).abs();
            // 한 축만으로 이미 길면 제곱하지 않는다(먼 외심의 제곱은 i128도 넘칠 수 있다).
            let long = BORDER_SHARE * dx.max(dy) >= shortest
                || BORDER_SHARE * BORDER_SHARE * (dx * dx + dy * dy) >= shortest * shortest;
            if !long {
                continue;
            }
            let (a, b) = triangulation.edge(t, k);
            near[a].push(b);
            near[b].push(a);
        }
    }
    for list in &mut near {
        list.sort_unstable();
    }
    near
}

/// 바다와 육지를 나눈 결과.
pub(crate) struct Waters {
    /// 프로빈스마다 지형. 육지는 아직 평지로 두고 [`terrain`]이 정한다.
    pub terrain: Vec<Terrain>,
    /// 호수마다 그 프로빈스들.
    pub lakes: Vec<Vec<usize>>,
}

/// 가장 높은 `land`개의 자리를 육지로 하고, 가장 큰 육지 덩어리만 남긴다(섬은 닿을 수
/// 없으므로 바다가 된다). 맵의 가장자리와 이어진 물은 바다, 갇힌 물은 호수다.
pub(crate) fn classify(sites: &[Site], near: &[Vec<usize>], land: u32) -> Waters {
    let mut order: Vec<usize> = (0..sites.len()).filter(|&i| !sites[i].at_edge).collect();
    // 높은 순, 같으면 번호 순. 키에 번호를 넣어 같은 값끼리의 순서도 정해 둔다.
    order.sort_by_key(|&i| (std::cmp::Reverse(sites[i].elevation), i));
    let mut is_land = vec![false; sites.len()];
    for &i in order
        .iter()
        .take(usize::try_from(land).expect("u32는 usize에 들어간다"))
    {
        is_land[i] = true;
    }
    // 가장 큰 덩어리, 크기가 같으면 먼저 나온(번호가 작은) 것.
    let pieces = components(near, |i| is_land[i]);
    let biggest = pieces
        .iter()
        .enumerate()
        .max_by_key(|&(k, piece)| (piece.len(), std::cmp::Reverse(k)))
        .map(|(k, _)| k);
    for (k, piece) in pieces.iter().enumerate() {
        if Some(k) != biggest {
            for &i in piece {
                is_land[i] = false;
            }
        }
    }

    let mut terrain = vec![Terrain::Plains; sites.len()];
    let mut lakes = Vec::new();
    for water in components(near, |i| !is_land[i]) {
        let ocean = water.iter().any(|&i| sites[i].at_edge);
        for &i in &water {
            terrain[i] = if ocean { Terrain::Sea } else { Terrain::Lake };
        }
        if !ocean {
            lakes.push(water);
        }
    }
    Waters { terrain, lakes }
}

/// 육지 가운데 지형마다의 몫(100분의 몇).
const MOUNTAIN_PERCENT: usize = 7;
const HILL_PERCENT: usize = 15;
const FOREST_PERCENT: usize = 32;
const MARSH_PERCENT: usize = 5;
/// 습지는 높이로 아래 이만큼(100분의 몇) 안의 낮은 땅에만 생긴다.
const LOWLAND_PERCENT: usize = 40;

/// 가장 높은 육지는 산과 언덕, 낮고 축축한 땅은 습지, 축축한 땅은 숲, 나머지는 평지다.
/// 도시는 주를 만든 뒤에 주도 가운데서 정한다.
pub(crate) fn terrain(sites: &[Site], terrain: &mut [Terrain]) {
    let land: Vec<usize> = (0..sites.len()).filter(|&i| terrain[i].is_land()).collect();
    let n = land.len();
    let mut by_height = land.clone();
    by_height.sort_by_key(|&i| (std::cmp::Reverse(sites[i].elevation), i));
    let mountains = n * MOUNTAIN_PERCENT / 100;
    let hills = n * HILL_PERCENT / 100;
    let mut lowland = vec![false; sites.len()];
    for &i in &by_height[n - n * LOWLAND_PERCENT / 100..] {
        lowland[i] = true;
    }
    let mut rest = Vec::new();
    for (rank, &i) in by_height.iter().enumerate() {
        if rank < mountains {
            terrain[i] = Terrain::Mountain;
        } else if rank < mountains + hills {
            terrain[i] = Terrain::Hills;
        } else {
            rest.push(i);
        }
    }
    rest.sort_by_key(|&i| (std::cmp::Reverse(sites[i].moisture), i));
    let mut marsh = n * MARSH_PERCENT / 100;
    let mut forest = n * FOREST_PERCENT / 100;
    for i in rest {
        terrain[i] = if marsh > 0 && lowland[i] {
            marsh -= 1;
            Terrain::Marsh
        } else if forest > 0 {
            forest -= 1;
            Terrain::Forest
        } else {
            Terrain::Plains
        };
    }
}

/// 경계를 맞댄 육지끼리의 간선. 거리는 두 중심 사이의 km(반올림, 1 이상)다.
pub(crate) fn edges(points: &[Point], near: &[Vec<usize>], terrain: &[Terrain]) -> Vec<Edge> {
    let mut edges = Vec::new();
    for (a, neighbours) in near.iter().enumerate() {
        for &b in neighbours {
            if b > a && terrain[a].is_land() && terrain[b].is_land() {
                edges.push(Edge {
                    a,
                    b,
                    distance: points[a].distance(points[b]).max(1),
                    river: None,
                    rail: None,
                });
            }
        }
    }
    edges
}
