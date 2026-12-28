//! 물을 사이에 둔 땅을 떼어 놓고, 좁은 땅을 잇는다.
//!
//! 자리를 간격대로만 뿌리면 좁은 바다에는 자리가 들어가지 않아 양쪽의 육지 칸이 맞닿고, 좁은 땅에는
//! 자리가 들어가지 않아 양쪽의 물 칸이 맞닿으며 땅을 끊는다. 그런 짝을 찾아 끼울 자리를 정한다.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use sim::world::MapGeometry;

use crate::cells::Cells;
use crate::earth::files::{Geography, Grid};
use crate::earth::place::{Narrow, Strait, bodies};
use crate::earth::terrain::{HALF, Lens};
use crate::geometry::{Point, SUBUNITS};

/// 끼우는 자리가 다른 자리에서 떨어지는 거리(간격의 몇 분의 일).
const WEDGE_GAP: i64 = 4;
/// 이만큼(픽셀)보다 큰 땅덩어리의 좁은 목은 끊어지지 않게 한다. 20,000km²이다.
const BROAD: usize = 200;
/// 바다와 호수의 번호(`region.pgm`).
const SEA: u16 = 0;
const LAKE: u16 = 1;

/// 지금까지 놓은 자리와 그것으로 나눈 칸.
pub(crate) struct Layout<'a> {
    pub geo: &'a Geography,
    pub lens: Lens,
    pub sites: &'a [Point],
    pub dry: &'a [bool],
    pub straits: &'a [Strait],
    pub narrows: &'a [Narrow],
    pub cells: &'a Cells,
    /// 픽셀마다 그것을 덮는 칸.
    pub owner: &'a [usize],
    /// 해협의 한가운데를 지나는 픽셀들. 격자에서는 땅으로 이어져 보여도 물이다.
    pub channel: &'a BTreeSet<usize>,
}

/// 칸을 떼어 놓거나 이으려고 할 일.
pub(crate) struct Wedges {
    /// 끼울 자리와, 그것이 땅의 자리인가.
    pub added: Vec<(Point, bool)>,
    /// 떼어 놓아야 하는데 물을 끼울 틈이 없는 육지 칸의 짝.
    pub crowded: Vec<(usize, usize)>,
}

impl Layout<'_> {
    /// 물을 사이에 두고 맞닿은 육지 칸의 짝마다 그 물에, 땅을 사이에 두고 맞닿은 물 칸의 짝마다 그
    /// 땅에 끼울 자리.
    pub fn wedges(&self) -> Wedges {
        let grid = &self.geo.land;
        let mut pixels_of = vec![Vec::new(); self.sites.len()];
        for (i, &s) in self.owner.iter().enumerate() {
            pixels_of[s].push(i);
        }
        let doors = doors(&self.cells.geometry);
        // 물을 끊고 이어 둘 만한 땅. 작은 섬들의 땅은 잇지 않는다.
        let mut broad = vec![false; grid.values.len()];
        for body in bodies(self.geo, BROAD, |i| grid.values[i] >= HALF) {
            for i in body {
                broad[i] = true;
            }
        }
        let room = (self.geo.setup.scale.map / WEDGE_GAP).pow(2);
        let mut added: Vec<(Point, bool)> = Vec::new();
        let mut crowded = Vec::new();
        for (&(a, b), &door) in &doors {
            // 해협의 바다 칸은 그 물길로 이웃한 바다와 이어진 것이라 떼어 놓지 않는다. 그 칸을 아직 놓지 않았으면 해협의 두
            // 육지 칸이 맞닿아 있는데, 그 칸이 떼어 놓을 것이라 물을 끼우지 않는다.
            let passage = self.straits.iter().any(|strait| match strait.water {
                Some(water) => water == a || water == b,
                None => strait.ends == [a, b] || strait.ends == [b, a],
            });
            if self.dry[a] != self.dry[b] || passage || self.meets(a, b, door) {
                continue;
            }
            let land = self.dry[a];
            let fits = |i: usize| {
                if land {
                    self.geo.region.values[i] == SEA || self.channel.contains(&i)
                } else {
                    broad[i] && !self.channel.contains(&i)
                }
            };
            let pixels = pixels_of[a].iter().chain(&pixels_of[b]).copied();
            match self.wedge(a, b, pixels.filter(|&i| fits(i)), room) {
                // 가까운 두 곳에 한꺼번에 끼우지 않는다. 남은 짝은 다음 차례에 본다.
                Some(p) => {
                    if (added.iter()).all(|(q, _)| q.distance_squared(p) >= 4 * room) {
                        added.push((p, !land));
                    }
                }
                // 너무 좁은 땅은 끊어진 채로 둔다.
                None if land => crowded.push((a, b)),
                None => {}
            }
        }
        Wedges { added, crowded }
    }

    /// 같은 종류의 두 칸이 실제로 이어져 있는가: 두 자리에서 맞닿은 변의 가운데(`door`)로 곧게 가는
    /// 길이 모두 같은 종류(땅이나 물)이거나, 두 칸이 덮는 픽셀 안에서 이어져 있다. 격자에서 이어져
    /// 보이는 좁은 물(10km 안쪽)은 땅으로 치되 해협은 아니다. 육지 사이의 호수는 건널 수 있다: 큰
    /// 호수에는 물의 칸이 따로 있어(`place.rs`의 `LAKE`), 여기까지 오는 것은 물의 칸이 없는 호수다.
    fn meets(&self, a: usize, b: usize, door: [i64; 2]) -> bool {
        let (grid, land) = (&self.geo.land, self.dry[a]);
        let straight = |s: usize| self.even_path(land, self.sites[s], door);
        if straight(a) && straight(b) {
            return true;
        }
        let ends = [a, b].map(|s| self.lens.pixel_at(grid, self.sites[s]));
        joined(grid, ends, |i| {
            let ours = self.owner[i] == a || self.owner[i] == b;
            let like = if land {
                let lake = self.geo.region.values[i] == LAKE;
                (grid.values[i] >= HALF || lake) && !self.channel.contains(&i)
            } else {
                grid.values[i] < HALF || self.channel.contains(&i)
            };
            ours && like
        })
    }

    /// 자리 `from`에서 눈금의 자리 `to`까지 곧은 길이 모두 땅(`dry`가 거짓이면 물)인가.
    fn even_path(&self, dry: bool, from: Point, to: [i64; 2]) -> bool {
        const STEPS: i64 = 32;
        let land = &self.geo.land;
        let from = [from.x * SUBUNITS, from.y * SUBUNITS];
        (1..=STEPS).all(|n| {
            let at = [0, 1].map(|k| from[k] + (to[k] - from[k]) * n / STEPS);
            let pixel = self.lens.pixel_at(
                land,
                Point {
                    x: at[0] / SUBUNITS,
                    y: at[1] / SUBUNITS,
                },
            );
            let land_here = self.lens.is_land(land, at) && !self.channel.contains(&pixel);
            land_here == dry
        })
    }

    /// `pixels` 가운데 두 자리의 사이에 가장 가깝고, 다른 자리들과 해협에서 떨어진 곳. `room`은
    /// 떨어질 거리의 제곱이다.
    fn wedge(
        &self,
        a: usize,
        b: usize,
        pixels: impl Iterator<Item = usize>,
        room: i64,
    ) -> Option<Point> {
        let near = &self.cells.near;
        let clear = |p: Point| {
            let mut others = near[a].iter().chain(&near[b]).chain([&a, &b]);
            others.all(|&s| p.distance_squared(self.sites[s]) >= room)
                && !self.narrows.iter().any(|n| n.holds(p))
        };
        let off = |p: Point| p.distance_squared(self.sites[a]) + p.distance_squared(self.sites[b]);
        pixels
            .map(|i| (self.lens.point(&self.geo.land, i), i))
            .filter(|&(p, _)| clear(p))
            .min_by_key(|&(p, i)| (off(p), i))
            .map(|(p, _)| p)
    }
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
                out.insert((other.min(cell), other.max(cell)), middle);
            }
        }
    }
    out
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
