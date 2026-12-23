//! 칸의 자리. 땅의 자리는 땅에, 물의 자리는 물에 놓는다. 그러면 이웃한 두 자리 사이를 해안이
//! 반드시 지나므로, 나중에 그 경계를 해안에 맞출 수 있다(`coast.rs`).

use std::collections::BTreeSet;

use sim::SplitMix64;

use crate::GenerateError;
use crate::cells::{self, Cells};
use crate::choose::shuffle;
use crate::delaunay::triangulate;
use crate::earth::files::{GeoError, Geography, Grid};
use crate::earth::gaps::{Layout, Wedges};
use crate::earth::terrain::{HALF, Lens, owners};
use crate::geometry::Point;
use crate::place::Sampler;

/// 자리와, 그 자리로 나눈 칸.
pub(crate) struct Places {
    pub width: i64,
    pub height: i64,
    pub sites: Vec<Point>,
    /// 자리마다 육지인가.
    pub dry: Vec<bool>,
    /// 해협마다의 칸. 표에 적힌 차례다.
    pub straits: Vec<Strait>,
    /// 픽셀마다 그것을 덮는 칸.
    pub owner: Vec<usize>,
    pub cells: Cells,
}

/// 해협 하나의 세 칸.
pub(crate) struct Strait {
    /// 양쪽의 육지 칸.
    pub ends: [usize; 2],
    /// 그 사이의 바다 칸. 다른 자리가 정해질 때까지는 없다.
    pub water: Option<usize>,
}

/// 땅의 자리는 육지의 몫이 이만큼인 픽셀에, 물의 자리는 이만큼 아래인 픽셀에 놓는다(200에서).
const FIRM: u16 = 150;
const WET: u16 = 50;
/// 이만큼(픽셀)보다 작은 섬에는 자리를 따로 마련하지 않는다. 3,000km²이다.
const ISLAND: usize = 30;
/// 이만큼(픽셀)보다 큰 호수에는 자리를 먼저 하나 놓는다. 2,000km²이다.
const LAKE: usize = 20;
/// 땅에서 이만큼(픽셀)보다 멀면 먼바다다. 120km이다.
const OFFSHORE: usize = 12;
/// 해협의 물길을 한쪽으로 내는 가장 먼 걸음. 64가 두 자리 사이의 거리다.
const CHANNEL: i64 = 96;
/// 물을 사이에 둔 두 육지 칸을 떼어 놓는 일을 되풀이하는 한도.
const ROUNDS: usize = 80;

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
        channel: BTreeSet::new(),
    };
    scatter.straits()?;
    scatter.cities();
    scatter.bodies();
    let fixed = scatter.dry.len();
    scatter.fill(rng);
    let Scatter {
        sampler,
        mut dry,
        straits,
        narrows,
        channel,
        ..
    } = scatter;
    let mut sites = sampler.points;
    let mut straits: Vec<Strait> = (straits.iter())
        .map(|&(a, b)| Strait {
            ends: [a, b],
            water: None,
        })
        .collect();

    // 물을 사이에 둔 땅을 떼어 놓고 좁은 땅을 이을 때까지, 자리를 끼우고 다시 나눈다(`gaps.rs`).
    let spacing = u32::try_from(spacing).expect("읽을 때 양수인지 보았다");
    // 끼웠다가 뺀 땅의 자리. 물 건너와 너무 가까운 곳이라 다시 끼우지 않는다.
    let mut given_up: Vec<Point> = Vec::new();
    for _ in 0..ROUNDS {
        let triangulation = triangulate(&sites)?;
        let cells = cells::build(&sites, &triangulation, corner.x, corner.y, spacing, false)?;
        let owner = owners(&geo.land, lens, &sites);
        let layout = Layout {
            geo,
            lens,
            sites: &sites,
            dry: &dry,
            straits: &straits,
            narrows: &narrows,
            cells: &cells,
            owner: &owner,
            channel: &channel,
        };
        let Wedges { mut added, crowded } = layout.wedges();
        added.retain(|&(p, land)| !land || !given_up.contains(&p));
        // 물을 끼울 틈이 없으면 나중에 놓은 자리를 뺀다. 해협과 도시와 섬의 자리는 남긴다.
        let crowded: BTreeSet<usize> = crowded.into_iter().map(|(a, b)| a.max(b)).collect();
        if let Some(&s) = crowded.iter().find(|&&s| s < fixed) {
            return Err(GenerateError::Geometry(format!(
                "no room for water next to {:?}; try another --seed",
                sites[s]
            )));
        }
        for &s in crowded.iter().rev() {
            given_up.push(sites.remove(s));
            dry.remove(s);
            for water in straits
                .iter_mut()
                .filter_map(|strait| strait.water.as_mut())
            {
                *water -= usize::from(s < *water);
            }
        }
        if added.is_empty() && crowded.is_empty() {
            // 다른 자리가 모두 정해진 다음에 해협마다 두 자리의 한가운데에 물의 자리를 놓고, 다시 살핀다. 두 자리에서 똑같이
            // 먼 점은 언제나 가운데 자리가 더 가까우므로, 두 육지 칸은 맞닿을 수 없고 둘 다 이 바다 칸에 닿는다. 먼저 놓으면
            // 해협에서 먼 칸까지 달라진다: 끼우고 빼는 차례가 바뀌기 때문이다.
            if straits.iter().any(|strait| strait.water.is_none()) {
                for (strait, narrow) in straits.iter_mut().zip(&narrows) {
                    strait.water = Some(sites.len());
                    sites.push(narrow.middle);
                    dry.push(false);
                }
                continue;
            }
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
        "land across water still touches; try another --seed".into(),
    ))
}

/// 해협의 두 자리 사이의 원. 한가운데의 물의 자리 말고는 다른 자리가 들어오지 않는다. 그래야 두 육지 칸이 모두
/// 그 바다 칸에 닿는다.
pub(crate) struct Narrow {
    middle: Point,
    /// 반지름의 제곱.
    radius2: i64,
}

impl Narrow {
    pub fn holds(&self, p: Point) -> bool {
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
    /// 해협의 한가운데를 지나는 픽셀들.
    channel: BTreeSet<usize>,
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
            self.cut_channel(p, q);
            self.straits.push((a, b));
            self.narrows.push(Narrow {
                middle: Point {
                    x: i64::midpoint(p.x, q.x),
                    y: i64::midpoint(p.y, q.y),
                },
                // 지름보다 조금(1.15배) 크게. 그래야 바다 칸에 닿는 변이 짧지 않다.
                radius2: p.distance_squared(q) * 33 / 100,
            });
        }
        // 해협의 자리가 다른 해협의 원에 들면 그 해협의 바다 칸이 두 칸에 닿지 않을 수 있다.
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

    /// 격자에서 땅으로 이어져 보이는 좁은 해협(보스포루스는 폭이 1km다)에 물길을 낸다: 두 자리의
    /// 한가운데에서 둘을 잇는 선과 직각으로, 양쪽 모두 물에 닿을 때까지.
    fn cut_channel(&mut self, p: Point, q: Point) {
        let land = &self.geo.land;
        let [x, y] = [p.x + q.x, p.y + q.y]; // 가운데의 두 배
        let (dx, dy) = (q.x - p.x, q.y - p.y);
        for side in [1, -1] {
            // 한 걸음은 두 자리 사이의 1/64이라 픽셀을 건너뛰지 않는다.
            for step in 0..CHANNEL {
                let at = Point {
                    x: (32 * x - side * step * dy) / 64,
                    y: (32 * y + side * step * dx) / 64,
                };
                let i = self.lens.pixel_at(land, at);
                if land.values[i] < HALF {
                    break;
                }
                self.channel.insert(i);
            }
        }
    }

    /// 표에 있는 도시는 저마다 제 칸의 가운데에 선다. 서로 가까우면 먼저 적힌 나라의 것이 먼저다.
    fn cities(&mut self) {
        let geo = self.geo;
        for country in &geo.setup.countries {
            let others = country.factories.keys().filter(|&c| c != &country.center);
            for name in std::iter::once(&country.center).chain(others) {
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
    /// 간격보다 먼 것에 놓는다. 먼바다에는 그 두 배로 성기게 놓는다: 아무 일도 일어나지 않는
    /// 칸이라 적을수록 화면이 가볍다.
    fn fill(&mut self, rng: &mut SplitMix64) {
        let land = &self.geo.land;
        let mut pixels: Vec<usize> = (0..land.values.len()).collect();
        shuffle(rng, &mut pixels);
        for &i in &pixels {
            if land.values[i] >= FIRM {
                self.try_add(self.lens.point(land, i), true);
            }
        }
        let offshore = offshore(land);
        for &i in &pixels {
            if land.values[i] <= WET && !offshore[i] {
                self.try_add(self.lens.point(land, i), false);
            }
        }
        let apart = (2 * self.geo.setup.scale.map).pow(2);
        let mut far: Vec<Point> = Vec::new();
        for &i in pixels.iter().filter(|&&i| offshore[i]) {
            let p = self.lens.point(land, i);
            if far.iter().all(|q| q.distance_squared(p) >= apart) && self.try_add(p, false) {
                far.push(p);
            }
        }
    }
}

/// 픽셀마다 먼바다인가: 어느 땅에서도 [`OFFSHORE`]걸음보다 멀다.
fn offshore(land: &Grid) -> Vec<bool> {
    let mut far: Vec<bool> = land.values.iter().map(|&v| v < HALF).collect();
    let mut shore: Vec<usize> = (0..far.len()).filter(|&i| !far[i]).collect();
    for _ in 0..OFFSHORE {
        let mut next = Vec::new();
        for n in shore.iter().flat_map(|&i| land.beside(i)) {
            if far[n] {
                far[n] = false;
                next.push(n);
            }
        }
        shore = next;
    }
    far
}

/// 이어진 픽셀 `least`개 이상의 덩어리들.
pub(crate) fn bodies(
    geo: &Geography,
    least: usize,
    inside: impl Fn(usize) -> bool,
) -> Vec<Vec<usize>> {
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
