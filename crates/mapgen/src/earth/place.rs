//! 칸의 자리. 땅의 자리는 땅에, 물의 자리는 물에 놓는다. 그러면 이웃한 두 자리 사이를 해안이
//! 반드시 지나므로, 나중에 그 경계를 해안에 맞출 수 있다(`coast.rs`).

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use sim::SplitMix64;
use sim::world::MapGeometry;

use crate::GenerateError;
use crate::cells::{self, Cells};
use crate::choose::shuffle;
use crate::delaunay::triangulate;
use crate::earth::files::{GeoError, Geography, Grid};
use crate::earth::terrain::{HALF, Lens, owners};
use crate::geometry::{Point, SUBUNITS};
use crate::place::Sampler;

/// 자리와, 그 자리로 나눈 칸.
pub(crate) struct Places {
    pub width: i64,
    pub height: i64,
    pub sites: Vec<Point>,
    /// 자리마다 육지인가.
    pub dry: Vec<bool>,
    /// 해협을 사이에 두고 맞닿는 칸의 짝.
    pub straits: Vec<(usize, usize)>,
    /// 픽셀마다 그것을 덮는 칸.
    pub owner: Vec<usize>,
    pub cells: Cells,
}

/// 땅의 자리는 육지의 몫이 이만큼인 픽셀에, 물의 자리는 이만큼 아래인 픽셀에 놓는다(200에서).
const FIRM: u16 = 150;
const WET: u16 = 50;
/// 이만큼(픽셀)보다 작은 섬에는 자리를 따로 마련하지 않는다. 3,000km²이다.
const ISLAND: usize = 30;
/// 이만큼(픽셀)보다 큰 호수에는 자리를 먼저 하나 놓는다. 2,000km²이다.
const LAKE: usize = 20;
/// 이만큼(픽셀)보다 큰 땅덩어리의 좁은 목은 끊어지지 않게 한다. 20,000km²이다.
const BROAD: usize = 200;
/// 바다의 번호(`region.pgm`).
const SEA: u16 = 0;
/// 물을 사이에 둔 두 육지 칸을 떼어 놓는 일을 되풀이하는 한도.
const ROUNDS: usize = 40;
/// 떼어 놓으려고 끼우는 자리가 다른 자리에서 떨어지는 거리(간격의 몇 분의 일).
const WEDGE_GAP: i64 = 4;

/// 자리를 놓고 칸을 나눈다.
pub(crate) fn place(rng: &mut SplitMix64, geo: &Geography) -> Result<Places, GenerateError> {
    let lens = Lens::of(geo);
    let spacing = geo.setup.scale.map;
    let corner = lens.scale.to_map(Point {
        x: geo.frame.width,
        y: geo.frame.height,
    });
    let mut scatter = Scatter {
        geo,
        lens,
        sampler: Sampler::new(corner.x, corner.y, spacing),
        dry: Vec::new(),
        straits: Vec::new(),
        narrows: Vec::new(),
    };
    scatter.straits()?;
    scatter.cities();
    scatter.bodies();
    scatter.fill(rng);
    let Scatter {
        sampler,
        mut dry,
        straits,
        narrows,
        ..
    } = scatter;
    let mut sites = sampler.points;

    // 물을 사이에 둔 육지 칸들이 맞닿지 않게 그 물에, 땅을 사이에 둔 물 칸들이 맞닿아 좁은 땅을
    // 끊지 않게 그 땅에 자리를 끼우고 다시 나눈다.
    let spacing = u32::try_from(spacing).expect("읽을 때 양수인지 보았다");
    let scattered = sites.len();
    // 끼웠다가 뺀 땅의 자리. 다른 섬과 너무 가까운 곳이라 다시 끼우지 않는다.
    let mut given_up: Vec<Point> = Vec::new();
    for _ in 0..ROUNDS {
        let triangulation = triangulate(&sites)?;
        let cells = cells::build(&sites, &triangulation, corner.x, corner.y, spacing, false)?;
        let owner = owners(&geo.land, lens, &sites);
        let Wedges { mut added, crowded } =
            wedges(geo, lens, &sites, &dry, &straits, &narrows, &cells, &owner);
        added.retain(|&(p, land)| !land || !given_up.contains(&p));
        if let Some(&s) = crowded.iter().next_back() {
            if s < scattered {
                return Err(GenerateError::Geometry(format!(
                    "no room for water next to {:?}",
                    sites[s]
                )));
            }
            given_up.push(sites.remove(s));
            dry.remove(s);
            continue;
        }
        if added.is_empty() {
            return Ok(Places {
                width: corner.x,
                height: corner.y,
                sites,
                dry,
                straits,
                owner,
                cells,
            });
        }
        for (p, land) in added {
            sites.push(p);
            dry.push(land);
        }
    }
    Err(GenerateError::Geometry(
        "land across water still touches".into(),
    ))
}

/// 해협의 두 칸 사이의 원. 다른 자리가 들어오지 않으면 두 칸은 이 원의 가운데에서 맞닿는다.
struct Narrow {
    middle: Point,
    /// 반지름의 제곱.
    radius2: i64,
}

impl Narrow {
    fn holds(&self, p: Point) -> bool {
        self.middle.distance_squared(p) < self.radius2
    }
}

/// 자리를 뿌리는 동안의 상태.
struct Scatter<'a> {
    geo: &'a Geography,
    lens: Lens,
    sampler: Sampler,
    dry: Vec<bool>,
    straits: Vec<(usize, usize)>,
    narrows: Vec<Narrow>,
}

impl Scatter<'_> {
    /// `p`에 놓을 수 있으면 놓는다.
    fn try_add(&mut self, p: Point, dry: bool) -> bool {
        let free = self.sampler.is_free(p) && !self.narrows.iter().any(|n| n.holds(p));
        if free {
            self.sampler.add(p);
            self.dry.push(dry);
        }
        free
    }

    /// 해협의 양쪽에 하나씩. 한 자리를 두 해협이 나눠 쓸 수 있다(핀섬의 양쪽).
    fn straits(&mut self) -> Result<(), GenerateError> {
        for strait in &self.geo.setup.straits {
            let mut ends = [0; 2];
            for (end, &at) in ends.iter_mut().zip(&strait.between) {
                let real = self.geo.frame.graticule.place(at);
                let p = self.lens.scale.to_map(real.expect("읽을 때 확인한 자리"));
                *end = match self.sampler.points.iter().position(|&q| q == p) {
                    Some(known) => known,
                    None if self.sampler.is_free(p) => {
                        self.sampler.add(p);
                        self.dry.push(true);
                        self.sampler.points.len() - 1
                    }
                    None => {
                        let text = format!("{} is too close to another strait", strait.name);
                        return Err(GeoError::Setup(text).into());
                    }
                };
            }
            let [a, b] = ends;
            let (p, q) = (self.sampler.points[a], self.sampler.points[b]);
            self.straits.push((a.min(b), a.max(b)));
            self.narrows.push(Narrow {
                middle: Point {
                    x: i64::midpoint(p.x, q.x),
                    y: i64::midpoint(p.y, q.y),
                },
                // 지름보다 조금(1.15배) 크게. 그래야 맞닿는 변이 짧지 않다.
                radius2: p.distance_squared(q) * 33 / 100,
            });
        }
        // 해협의 자리가 다른 해협의 원에 들면 그 해협의 두 칸이 떨어질 수 있다.
        for (strait, (narrow, &(a, b))) in
            (self.geo.setup.straits.iter()).zip(self.narrows.iter().zip(&self.straits))
        {
            let points = self.sampler.points.iter().enumerate();
            if points
                .filter(|&(i, _)| i != a && i != b)
                .any(|(_, &p)| narrow.holds(p))
            {
                let text = format!("another strait stands between the ends of {}", strait.name);
                return Err(GeoError::Setup(text).into());
            }
        }
        Ok(())
    }

    /// 표에 있는 도시는 저마다 제 칸의 가운데에 선다. 서로 가까우면 먼저 적힌 나라의 것이 먼저다.
    fn cities(&mut self) {
        let geo = self.geo;
        for country in &geo.setup.countries {
            let others = country.factories.keys().filter(|&c| c != &country.capital);
            for name in std::iter::once(&country.capital).chain(others) {
                let city = geo.city(name).expect("읽을 때 확인한 도시");
                self.try_add(self.lens.scale.to_map(city.at), true);
            }
        }
    }

    /// 큰 호수와 섬마다 가운데쯤에 하나. 무작위로 뿌리기만 하면 작은 것이 빠진다.
    fn bodies(&mut self) {
        let geo = self.geo;
        let lakes = bodies(geo, LAKE, |i| geo.region.values[i] == 1);
        let islands = bodies(geo, ISLAND, |i| geo.land.values[i] >= HALF);
        for (body, dry) in
            (lakes.iter().map(|b| (b, false))).chain(islands.iter().map(|b| (b, true)))
        {
            // 자리가 이미 있으면 그만이다. 대륙도 여기서 걸러진다.
            let mut inside = vec![false; geo.land.values.len()];
            for &i in body {
                inside[i] = true;
            }
            let taken = |&p: &Point| inside[self.lens.pixel_at(&geo.land, p)];
            if self.sampler.points.iter().any(taken) {
                continue;
            }
            let count = i64::try_from(body.len()).expect("작은 수");
            let points: Vec<Point> = (body.iter())
                .map(|&i| self.lens.point(&geo.land, i))
                .collect();
            let middle = Point {
                x: points.iter().map(|p| p.x).sum::<i64>() / count,
                y: points.iter().map(|p| p.y).sum::<i64>() / count,
            };
            let mut order: Vec<usize> = (0..body.len()).collect();
            order.sort_by_key(|&k| (points[k].distance_squared(middle), body[k]));
            for k in order {
                let land = geo.land.values[body[k]];
                let firm = if dry { land >= FIRM } else { land <= WET };
                if firm && self.try_add(points[k], dry) {
                    break;
                }
            }
        }
    }

    /// 남은 땅을, 그다음 남은 물을 빈틈없이 채운다. 픽셀을 섞어 하나씩 보며, 다른 자리에서
    /// 간격보다 먼 것에 놓는다.
    fn fill(&mut self, rng: &mut SplitMix64) {
        let land = &self.geo.land;
        let mut pixels: Vec<usize> = (0..land.values.len()).collect();
        shuffle(rng, &mut pixels);
        for dry in [true, false] {
            for &i in &pixels {
                let value = land.values[i];
                if if dry { value >= FIRM } else { value <= WET } {
                    self.try_add(self.lens.point(land, i), dry);
                }
            }
        }
    }
}

/// 이어진 픽셀 `least`개 이상의 덩어리들.
fn bodies(geo: &Geography, least: usize, inside: impl Fn(usize) -> bool) -> Vec<Vec<usize>> {
    let grid = &geo.land;
    let mut seen = vec![false; grid.values.len()];
    let mut out = Vec::new();
    for start in 0..seen.len() {
        if seen[start] || !inside(start) {
            continue;
        }
        seen[start] = true;
        let mut body = vec![start];
        let mut k = 0;
        while k < body.len() {
            for n in grid.beside(body[k]) {
                if !seen[n] && inside(n) {
                    seen[n] = true;
                    body.push(n);
                }
            }
            k += 1;
        }
        if body.len() >= least {
            out.push(body);
        }
    }
    out
}

/// 칸을 떼어 놓거나 이으려고 할 일.
struct Wedges {
    /// 끼울 자리와, 그것이 땅의 자리인가.
    added: Vec<(Point, bool)>,
    /// 물을 끼울 틈이 없는 짝마다 나중에 놓은 자리.
    crowded: BTreeSet<usize>,
}

/// 물을 사이에 두고 맞닿은 육지 칸의 짝마다 그 물에, 땅을 사이에 두고 맞닿은 물 칸의 짝마다 그
/// 땅에 끼울 자리.
///
/// 두 자리에서 맞닿은 변의 가운데로 곧게 가는 길이 모두 같은 땅(물)이거나, 두 칸이 덮는 픽셀 안에서
/// 땅(물)으로 이어져 있으면 맞닿아도 된다. 격자에서 이어져 보이는 좁은 물(10km 안쪽)은 땅으로
/// 친다.
#[allow(clippy::too_many_arguments)]
fn wedges(
    geo: &Geography,
    lens: Lens,
    sites: &[Point],
    dry: &[bool],
    straits: &[(usize, usize)],
    narrows: &[Narrow],
    cells: &Cells,
    owner: &[usize],
) -> Wedges {
    let grid = &geo.land;
    let mut pixels_of = vec![Vec::new(); sites.len()];
    for (i, &s) in owner.iter().enumerate() {
        pixels_of[s].push(i);
    }
    let doors = doors(&cells.geometry);
    // 물을 끊고 이어 둘 만한 땅. 작은 섬들의 땅은 잇지 않는다.
    let mut broad = vec![false; grid.values.len()];
    for i in bodies(geo, BROAD, |i| grid.values[i] >= HALF)
        .into_iter()
        .flatten()
    {
        broad[i] = true;
    }
    let gap2 = (geo.setup.scale.map / WEDGE_GAP).pow(2);
    let mut added: Vec<(Point, bool)> = Vec::new();
    let mut crowded = BTreeSet::new();
    for (a, near) in cells.near.iter().enumerate() {
        for &b in near.iter().filter(|&&b| b > a) {
            if dry[a] != dry[b] || straits.contains(&(a, b)) {
                continue;
            }
            let land = dry[a];
            let like = |i: usize| (grid.values[i] >= HALF) == land;
            let through = doors[&(a, b)];
            if [a, b]
                .iter()
                .all(|&s| even_path(lens, grid, land, sites[s], through))
            {
                continue;
            }
            let ends = [a, b].map(|s| lens.pixel_at(grid, sites[s]));
            let ours = |i: usize| owner[i] == a || owner[i] == b;
            if joined(grid, ends, |i| ours(i) && like(i)) {
                continue;
            }
            let wedge = (pixels_of[a].iter().chain(&pixels_of[b]))
                .filter(|&&i| {
                    if land {
                        geo.region.values[i] == SEA
                    } else {
                        broad[i]
                    }
                })
                .map(|&i| (lens.point(grid, i), i))
                .filter(|&(p, _)| !narrows.iter().any(|n| n.holds(p)))
                .filter(|&(p, _)| {
                    let mut others = near.iter().chain(&cells.near[b]).chain([&a, &b]);
                    others.all(|&s| p.distance_squared(sites[s]) >= gap2)
                })
                .min_by_key(|&(p, i)| {
                    (
                        p.distance_squared(sites[a]) + p.distance_squared(sites[b]),
                        i,
                    )
                });
            let Some((p, _)) = wedge else {
                // 좁은 호수와, 한 땅덩어리 안의 좁은 만은 큰 강처럼 건넌다. 너무 좁은 땅은 끊어진
                // 채로 둔다. 서로 다른 땅덩어리는 반드시 떨어져야 한다.
                if !land || joined(grid, ends, |i| grid.values[i] >= HALF) {
                    continue;
                }
                crowded.insert(b);
                continue;
            };
            if added.iter().all(|(q, _)| q.distance_squared(p) >= 4 * gap2) {
                added.push((p, !land));
            }
        }
    }
    Wedges { added, crowded }
}

/// 맞닿은 두 칸마다 함께 가진 변의 가운데(눈금). `(작은 번호, 큰 번호)`로 찾는다.
fn doors(geometry: &MapGeometry) -> BTreeMap<(usize, usize), [i64; 2]> {
    let mut cell_of = BTreeMap::new();
    let mut out = BTreeMap::new();
    for (cell, polygon) in geometry.polygons.iter().enumerate() {
        for (&a, &b) in polygon.iter().zip(polygon.iter().cycle().skip(1)) {
            cell_of.insert((a, b), cell);
            if let Some(&other) = cell_of.get(&(b, a)) {
                let [a, b] =
                    [a, b].map(|v| geometry.vertices[usize::try_from(v).expect("꼭짓점 번호")]);
                let middle = [0, 1].map(|k| i64::midpoint(a[k].into(), b[k].into()));
                out.insert((other, cell), middle);
            }
        }
    }
    out
}

/// 자리 `from`에서 눈금의 자리 `to`까지 곧은 길이 모두 땅(`dry`가 거짓이면 물)인가.
fn even_path(lens: Lens, land: &Grid, dry: bool, from: Point, to: [i64; 2]) -> bool {
    const STEPS: i64 = 32;
    let from = [from.x * SUBUNITS, from.y * SUBUNITS];
    (1..=STEPS).all(|n| {
        let at = [0, 1].map(|k| from[k] + (to[k] - from[k]) * n / STEPS);
        lens.is_land(land, at) == dry
    })
}

/// 두 픽셀이 `inside`인 픽셀만 밟아 이어지는가. 두 끝은 늘 밟을 수 있다.
fn joined(grid: &Grid, [from, to]: [usize; 2], inside: impl Fn(usize) -> bool) -> bool {
    let mut seen = BTreeSet::from([from]);
    let mut queue = VecDeque::from([from]);
    while let Some(i) = queue.pop_front() {
        if i == to {
            return true;
        }
        for n in grid.beside(i) {
            if (n == to || inside(n)) && seen.insert(n) {
                queue.push_back(n);
            }
        }
    }
    false
}
