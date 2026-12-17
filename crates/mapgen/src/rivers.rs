//! 강. 높은 곳에서 시작해 셀의 경계를 따라 내리막으로 물까지 흐른다(land-war-plan.md
//! §4의 5번).
//!
//! 셀의 경계가 만나는 점(Voronoi 꼭짓점)은 삼각분할의 삼각형 하나다. 이웃한 삼각형으로
//! 건너가면, 둘이 함께 가진 변의 두 끝 프로빈스 사이의 경계를 따라 걷는 것이다. 그래서
//! 물줄기는 삼각형에서 삼각형으로 가장 낮은 쪽으로 내려간다.

use sim::SplitMix64;

use crate::choose::shuffle;
use crate::delaunay::Triangulation;
use crate::map::{Map, River, Terrain};
use crate::place::Site;

/// 물줄기 하나가 걷는 걸음의 상한.
const MAX_STEPS: usize = 400;
/// 이보다 적은 경계를 지나는 물줄기는 버린다.
const MIN_LENGTH: usize = 4;
/// 이만큼 이상의 물줄기가 지나는 경계는 큰 강이다.
const LARGE_FLOW: u32 = 3;
/// 육지 이만큼마다 물줄기 하나(적어도 셋).
const LAND_PER_RIVER: usize = 45;

/// 물줄기를 내고, 지나간 간선에 강을 붙인다.
pub(crate) fn rivers(
    rng: &mut SplitMix64,
    map: &mut Map,
    sites: &[Site],
    triangulation: &Triangulation,
) {
    let terrain: Vec<Terrain> = map.provinces.iter().map(|p| p.terrain).collect();
    // 삼각형의 높이는 세 꼭짓점의 높이의 합이다(평균의 세 배. 견주기만 하므로 나누지
    // 않는다). 같은 높이는 번호로 가른다: (높이, 번호)가 더 작은 쪽이 더 낮다.
    let height: Vec<(i64, usize)> = triangulation
        .triangles
        .iter()
        .enumerate()
        .map(|(t, v)| (v.iter().map(|&p| sites[p].elevation).sum(), t))
        .collect();
    let touches_water = |t: usize| {
        triangulation.triangles[t]
            .iter()
            .any(|&p| !terrain[p].is_land())
    };

    // 물줄기의 시작: 꼭짓점이 모두 육지인 삼각형 가운데 가장 높은 4분의 1을 섞어서.
    let mut sources: Vec<usize> = (0..height.len()).filter(|&t| !touches_water(t)).collect();
    sources.sort_by_key(|&t| std::cmp::Reverse(height[t]));
    sources.truncate(sources.len() / 4);
    shuffle(rng, &mut sources);

    let land = terrain.iter().filter(|t| t.is_land()).count();
    let mut wanted = (land / LAND_PER_RIVER).max(3);
    if map.symmetric {
        wanted = wanted.div_ceil(2); // 짝을 맞추면 두 배가 된다
    }
    let mut flow = vec![0u32; map.edges.len()];
    for source in sources {
        if wanted == 0 {
            break;
        }
        let Some(path) = flow_down(map, triangulation, &height, source, touches_water) else {
            continue;
        };
        if path.len() < MIN_LENGTH {
            continue;
        }
        wanted -= 1;
        for e in path {
            flow[e] += 1;
        }
    }
    for (edge, &f) in map.edges.iter_mut().zip(&flow) {
        edge.river = match f {
            0 => None,
            f if f >= LARGE_FLOW => Some(River::Large),
            _ => Some(River::Small),
        };
    }
}

/// 삼각형 `source`에서 가장 낮은 이웃으로 내려가며, 지나는 육지 경계(간선)를 모은다. 물에
/// 닿으면 그 간선들을, 더 내려갈 곳이 없는 웅덩이에 갇히면 `None`을 돌려준다.
fn flow_down(
    map: &Map,
    triangulation: &Triangulation,
    height: &[(i64, usize)],
    source: usize,
    touches_water: impl Fn(usize) -> bool,
) -> Option<Vec<usize>> {
    let mut path = Vec::new();
    let mut here = source;
    for _ in 0..MAX_STEPS {
        let (k, lowest) = (0..3)
            .filter_map(|k| triangulation.neighbors[here][k].map(|t| (k, t)))
            .min_by_key(|&(_, t)| height[t])?;
        if height[lowest] >= height[here] {
            return None; // 웅덩이: 내려갈 곳이 없다
        }
        let (a, b) = triangulation.edge(here, k);
        if let Some(e) = map.edge_between(a, b) {
            path.push(e);
        }
        if touches_water(lowest) {
            return Some(path);
        }
        here = lowest;
    }
    None
}
