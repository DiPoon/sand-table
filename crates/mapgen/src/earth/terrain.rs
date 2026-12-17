//! 격자에서 읽는 것: 그 자리가 땅인가, 칸마다 어느 픽셀을 덮는가, 칸의 지형.

use crate::earth::files::{Geography, Grid, Scale, round};
use crate::geometry::{Point, SUBUNITS};
use crate::map::Terrain;

/// 육지의 몫이 이 값 이상이면 땅이다(200이 모두 땅).
pub(crate) const HALF: u16 = 100;
/// 바다와 호수의 번호(`region.pgm`).
const LAKE: u16 = 1;

impl Grid {
    pub fn index(&self, column: usize, row: usize) -> usize {
        row * self.width + column
    }

    /// 픽셀 `i`의 (열, 행).
    pub fn cell(&self, i: usize) -> (usize, usize) {
        (i % self.width, i / self.width)
    }

    /// 상하좌우의 픽셀.
    pub fn beside(&self, i: usize) -> impl Iterator<Item = usize> {
        let (column, row) = self.cell(i);
        let (width, height) = (self.width, self.height);
        [
            (column > 0).then(|| i - 1),
            (column + 1 < width).then(|| i + 1),
            (row > 0).then(|| i - width),
            (row + 1 < height).then(|| i + width),
        ]
        .into_iter()
        .flatten()
    }
}

/// 격자의 픽셀과 지도의 자리를 잇는다.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Lens {
    pub scale: Scale,
    /// 픽셀 하나의 실제 km.
    pub pixel: i64,
}

impl Lens {
    pub fn of(geo: &Geography) -> Lens {
        Lens {
            scale: geo.setup.scale,
            pixel: geo.frame.pixel,
        }
    }

    /// 픽셀 `i`의 가운데가 놓이는 지도의 자리(km).
    pub fn point(self, grid: &Grid, i: usize) -> Point {
        let (column, row) = grid.cell(i);
        let middle = |n: usize| {
            let n = i64::try_from(n).expect("격자는 작다");
            // (n + 1/2) × 픽셀 × 지도 ÷ 실제
            round(
                (2 * n + 1) * self.pixel * self.scale.map,
                2 * self.scale.real,
            )
        };
        Point {
            x: middle(column),
            y: middle(row),
        }
    }

    /// 지도의 자리 `p`(km)를 덮는 픽셀. 격자 밖이면 가장 가까운 것.
    pub fn pixel_at(self, grid: &Grid, p: Point) -> usize {
        let along = |n: i64, most: usize| {
            let k = n * self.scale.real / (self.scale.map * self.pixel);
            usize::try_from(k.max(0)).expect("0 이상이다").min(most - 1)
        };
        grid.index(along(p.x, grid.width), along(p.y, grid.height))
    }

    /// 지도의 자리 `at`(1/1,024km)가 땅인가. 픽셀 넷의 육지의 몫을 거리로 나눠 섞어서 본다.
    /// 그래서 해안선이 픽셀의 계단이 아니라 그 사이를 지나는 매끄러운 선이 된다.
    pub fn is_land(self, land: &Grid, at: [i64; 2]) -> bool {
        // 픽셀의 가운데를 기준으로 한 자리(1/1,024 픽셀).
        let [(column, right), (row, down)] = at.map(|n| {
            let n = n * self.scale.real / (self.scale.map * self.pixel) - SUBUNITS / 2;
            (n.div_euclid(SUBUNITS), n.rem_euclid(SUBUNITS))
        });
        let value = |column: i64, row: i64| {
            let within =
                |n: i64, most: usize| usize::try_from(n.max(0)).expect("0 이상이다").min(most - 1);
            let i = land.index(within(column, land.width), within(row, land.height));
            i64::from(land.values[i])
        };
        let top = value(column, row) * (SUBUNITS - right) + value(column + 1, row) * right;
        let bottom =
            value(column, row + 1) * (SUBUNITS - right) + value(column + 1, row + 1) * right;
        top * (SUBUNITS - down) + bottom * down >= i64::from(HALF) * SUBUNITS * SUBUNITS
    }
}

/// 픽셀마다 가장 가까운 자리의 번호(같으면 작은 번호). 자리의 칸이 덮는 픽셀들이다.
pub(crate) fn owners(grid: &Grid, lens: Lens, sites: &[Point]) -> Vec<usize> {
    // 자리를 한 변 40km의 칸에 나눠 담고, 가까운 칸부터 고리 모양으로 넓혀 가며 찾는다.
    const BUCKET: i64 = 40;
    let last = lens.point(grid, grid.width * grid.height - 1);
    let most = |f: fn(&Point) -> i64, end: i64| {
        sites.iter().map(f).chain([end]).max().expect("끝이 있다") / BUCKET + 1
    };
    let (columns, rows) = (most(|p| p.x, last.x), most(|p| p.y, last.y));
    let slot = |column: i64, row: i64| {
        ((0..columns).contains(&column) && (0..rows).contains(&row))
            .then(|| usize::try_from(row * columns + column).expect("0 이상이다"))
    };
    let mut buckets: Vec<Vec<usize>> =
        vec![Vec::new(); usize::try_from(rows * columns).expect("작은 수")];
    for (i, p) in sites.iter().enumerate() {
        buckets[slot(p.x / BUCKET, p.y / BUCKET).expect("자리는 지도 안에 있다")].push(i);
    }
    (0..grid.values.len())
        .map(|i| {
            let p = lens.point(grid, i);
            let (column, row) = (p.x / BUCKET, p.y / BUCKET);
            let mut best: Option<(i64, usize)> = None;
            for ring in 0..columns.max(rows) {
                // 이 고리에 든 자리는 모두 (ring - 1) × BUCKET보다 멀다.
                let nearest = (ring - 1).max(0) * BUCKET;
                if best.is_some_and(|(d, _)| d <= nearest * nearest) {
                    break;
                }
                for y in row - ring..=row + ring {
                    let edge = (y - row).abs() == ring;
                    let step = if edge || ring == 0 { 1 } else { 2 * ring };
                    let mut x = column - ring;
                    while x <= column + ring {
                        for &s in slot(x, y).map_or(&[][..], |k| &buckets[k]) {
                            let found = (p.distance_squared(sites[s]), s);
                            if best.is_none_or(|b| found < b) {
                                best = Some(found);
                            }
                        }
                        x += step;
                    }
                }
            }
            best.expect("자리가 있다").1
        })
        .collect()
}

/// 이보다 나무가 많으면 숲이다(100분의 몇). 들판이 40쯤, 타이가가 90쯤이다.
const WOODED: i64 = 64;
/// 산과 언덕의 문턱: 한 픽셀(10km) 안의 높낮이(m). 알프스가 1,000쯤, 카르파티아가 500쯤, 독일의
/// 중부가 200쯤이다.
const MOUNTAIN_RELIEF: i64 = 440;
const HILL_RELIEF: i64 = 230;

/// 칸마다 지형. 칸이 덮는 땅 픽셀의 평균으로 정한다. `dry`는 그 칸이 육지인가이고, 물의 칸은
/// 덮은 픽셀에 호수가 더 많으면 호수다. 도시는 뒤에서 정한다.
pub(crate) fn terrain(
    geo: &Geography,
    owner: &[usize],
    dry: &[bool],
    sites: &[Point],
) -> Vec<Terrain> {
    #[derive(Default, Clone, Copy)]
    struct Sum {
        land: i64,
        relief: i64,
        trees: i64,
        sea: i64,
        lake: i64,
    }
    let mut sums = vec![Sum::default(); sites.len()];
    for (i, &s) in owner.iter().enumerate() {
        let sum = &mut sums[s];
        if geo.land.values[i] >= HALF {
            sum.land += 1;
            sum.relief += 10 * i64::from(geo.relief.values[i]);
            sum.trees += i64::from(geo.trees.values[i]);
        } else if geo.region.values[i] == LAKE {
            sum.lake += 1;
        } else {
            sum.sea += 1;
        }
    }
    let lens = Lens::of(geo);
    let marshes: Vec<(Point, i64)> = geo
        .setup
        .marshes
        .iter()
        .map(|m| {
            let at = geo
                .frame
                .graticule
                .place(m.at)
                .expect("읽을 때 확인한 자리");
            (lens.scale.to_map(at), m.radius * lens.scale.map)
        })
        .collect();
    sums.iter()
        .zip(dry)
        .zip(sites)
        .map(|((sum, &dry), site)| {
            if !dry {
                return if sum.lake > sum.sea {
                    Terrain::Lake
                } else {
                    Terrain::Sea
                };
            }
            let land = sum.land.max(1);
            let (relief, trees) = (sum.relief / land, sum.trees / land);
            // 거리 ≤ 반지름(실제 km) × 지도 ÷ 실제. 양쪽에 `실제`를 곱해 견준다.
            let marshy = marshes.iter().any(|&(at, radius)| {
                site.distance_squared(at) * lens.scale.real.pow(2) <= radius * radius
            });
            if relief >= MOUNTAIN_RELIEF {
                Terrain::Mountain
            } else if relief >= HILL_RELIEF {
                Terrain::Hills
            } else if marshy {
                Terrain::Marsh
            } else if trees >= WOODED {
                Terrain::Forest
            } else {
                Terrain::Plains
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const LENS: Lens = Lens {
        scale: Scale { map: 40, real: 60 },
        pixel: 10,
    };

    /// 왼쪽 세 열이 땅인 격자의 해안은 셋째와 넷째 열의 가운데를 지난다.
    #[test]
    fn the_coast_runs_between_pixels() {
        let land = Grid {
            width: 6,
            height: 2,
            values: [200, 200, 200, 0, 0, 0].repeat(2),
        };
        // 30km(실제)가 경계이고 지도로는 20km다.
        assert!(LENS.is_land(&land, [20 * SUBUNITS - 20, 5 * SUBUNITS]));
        assert!(!LENS.is_land(&land, [20 * SUBUNITS + 20, 5 * SUBUNITS]));
    }

    /// 고리로 찾은 것이 모두 견줘 찾은 것과 같다.
    #[test]
    fn owners_are_the_nearest_sites() {
        let grid = Grid {
            width: 60,
            height: 50,
            values: vec![0; 3000],
        };
        let mut random = sim::SplitMix64::new(4);
        let mut below = |n| i64::try_from(random.below(n)).unwrap();
        let sites: Vec<Point> = (0..12)
            .map(|_| Point {
                x: below(400),
                y: below(330),
            })
            .collect();
        for (i, &found) in owners(&grid, LENS, &sites).iter().enumerate() {
            let p = LENS.point(&grid, i);
            let want = (0..sites.len()).min_by_key(|&s| (p.distance_squared(sites[s]), s));
            assert_eq!(Some(found), want, "{p:?}");
        }
    }
}
