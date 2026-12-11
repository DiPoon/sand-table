//! 프로빈스의 자리를 뿌리고, 자리마다 높이와 습도를 정한다(land-war-plan.md §4의 1·2번).

use sim::SplitMix64;

use crate::choose::pick;
use crate::geometry::{Point, round_sqrt};
use crate::noise::{Noise, ONE};

/// 프로빈스 자리 하나와 그 자리의 지세. 지세는 생성하는 동안만 쓰고 파일에는 없다.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Site {
    pub at: Point,
    /// 높이(고정소수점, 대략 `-ONE..2 ONE`). 맵의 가운데가 높고 가장자리가 낮다.
    pub elevation: i64,
    /// 습도(고정소수점, 대략 `-ONE..=ONE`).
    pub moisture: i64,
    /// 맵의 가장자리 띠에 있다. 이 자리는 늘 바다다.
    pub at_edge: bool,
}

/// 맵의 크기와 자리들.
pub(crate) struct Placement {
    pub width: i64,
    pub height: i64,
    pub sites: Vec<Site>,
}

/// 맵의 넓이를 정하는 두 수: 모든 자리 가운데 육지의 몫(0.55)과, 포아송 원판 샘플링이
/// 간격²마다 놓는 자리의 수(0.7). 옛 생성기와 같은 값이라 같은 옵션이면 맵의 크기도 같다.
/// 실제로 놓이는 자리는 간격²마다 0.63쯤이라, 기본 맵에서 육지는 자리의 6할쯤이 된다.
const LAND_SHARE: (i64, i64) = (55, 100);
const POINTS_PER_SPACING_SQUARED: (i64, i64) = (7, 10);
/// 후보를 몇 번까지 뽑아 보고 그 자리를 포기하는가(브리드슨의 k).
const TRIES: u32 = 30;
/// 가장자리 바다의 띠: 간격의 6/5.
const EDGE_BAND: (i64, i64) = (6, 5);

/// 육지 `land`개를 담을 맵을 정하고 자리를 뿌린다.
pub(crate) fn place(rng: &mut SplitMix64, land: u32, spacing: u32) -> Placement {
    let spacing = i64::from(spacing);
    // 자리의 수 = 육지 ÷ 육지의 몫, 넓이 = 자리의 수 ÷ 간격²마다의 자리 수 × 간격².
    // 가로:세로 = 4:3이므로 가로² = 넓이 × 4/3.
    let area = i64::from(land) * LAND_SHARE.1 * spacing * spacing * POINTS_PER_SPACING_SQUARED.1
        / (LAND_SHARE.0 * POINTS_PER_SPACING_SQUARED.0);
    let width = round_sqrt(area * 4 / 3);
    let height = (width * 3 + 2) / 4;

    let points = poisson(rng, width, height, spacing);
    let height_noise = Noise::new(rng.next_u64());
    let wet_noise = Noise::new(rng.next_u64());
    let band = spacing * EDGE_BAND.0 / EDGE_BAND.1;
    let sites = points
        .into_iter()
        .map(|at| {
            // 가운데가 0, 가장자리가 ±ONE인 좌표.
            let nx = (2 * at.x - width) * ONE / width;
            let ny = (2 * at.y - height) * ONE / height;
            // 노이즈의 좌표: 가로로 격자 세 칸(습도는 네 칸)에 걸친다.
            let (hx, hy) = (at.x * 3 * ONE / width, at.y * 3 * ONE / height);
            let (wx, wy) = (at.x * 4 * ONE / width, at.y * 4 * ONE / height);
            // 가운데의 대륙(1 - 0.9 r²)에 노이즈를 0.55만큼 더한다.
            let elevation = ONE - (nx * nx + ny * ny) * 9 / (10 * ONE)
                + height_noise.layered(hx, hy, 5) * 55 / 100;
            Site {
                at,
                elevation,
                moisture: wet_noise.layered(wx, wy, 4),
                at_edge: at.x < band || at.y < band || at.x > width - band || at.y > height - band,
            }
        })
        .collect();
    Placement {
        width,
        height,
        sites,
    }
}

/// `width × height`의 직사각형을 덮는, 서로 `r` 이상 떨어진 정수 좌표의 점들(브리드슨의
/// 포아송 원판 샘플링).
///
/// 이미 놓은 점("활성" 점) 하나를 골라 그 둘레의 고리(거리 `r`~`2r`)에서 후보를 뽑는다.
/// 다른 점과 `r`보다 가깝지 않으면 놓고, [`TRIES`]번 모두 실패하면 그 점은 더 활성이 아니다.
/// 각도와 거리로 후보를 고르는 대신, 정수 오프셋 `(dx, dy)`를 뽑아 `r² ≤ dx² + dy² ≤ 4r²`인
/// 것만 받는다. 제곱끼리 견주니 제곱근도 삼각함수도 필요 없다.
fn poisson(rng: &mut SplitMix64, width: i64, height: i64, r: i64) -> Vec<Point> {
    let mut sampler = Sampler::new(width, height, r);
    sampler.add(Point {
        x: width / 2,
        y: height / 2,
    });
    let mut active = vec![0];
    while !active.is_empty() {
        let k = pick(rng, active.len());
        let center = sampler.points[active[k]];
        let placed = (0..TRIES).find_map(|_| {
            let (dx, dy) = ring_offset(rng, r);
            let candidate = Point {
                x: center.x + dx,
                y: center.y + dy,
            };
            sampler.is_free(candidate).then_some(candidate)
        });
        match placed {
            Some(p) => {
                active.push(sampler.points.len());
                sampler.add(p);
            }
            None => {
                active.swap_remove(k);
            }
        }
    }
    sampler.points
}

/// 고리(거리 `r`~`2r`) 안의 정수 오프셋 하나. 한 변이 `4r`인 정사각형에서 뽑아 고리 밖은
/// 버린다. 고리는 정사각형의 3π/16, 6할쯤이라 몇 번이면 닿는다.
fn ring_offset(rng: &mut SplitMix64, r: i64) -> (i64, i64) {
    let side = u64::try_from(4 * r + 1).expect("간격은 양수다");
    let mut coordinate = || i64::try_from(rng.below(side)).expect("작은 수") - 2 * r;
    loop {
        let (dx, dy) = (coordinate(), coordinate());
        let d2 = dx * dx + dy * dy;
        if r * r <= d2 && d2 <= 4 * r * r {
            return (dx, dy);
        }
    }
}

/// 놓은 점들과, 가까운 점을 빨리 찾는 칸.
///
/// 칸의 한 변은 `0.7r`이다. 그러면 칸 하나에 점이 하나뿐이다: 칸 안의 두 정수 점은 많아야
/// `(0.7r - 1)·√2 < r` 떨어져 있다. 그리고 둘레의 두 칸(`1.4r ≥ r`, `r ≥ 5`)만 보면 거리 `r`
/// 안의 점을 모두 본다.
struct Sampler {
    width: i64,
    height: i64,
    r: i64,
    cell: i64,
    columns: usize,
    rows: usize,
    /// 칸마다 그 칸에 놓인 점의 번호.
    grid: Vec<Option<usize>>,
    points: Vec<Point>,
}

impl Sampler {
    fn new(width: i64, height: i64, r: i64) -> Self {
        let cell = r * 7 / 10;
        let count =
            |length: i64| usize::try_from((length + cell - 1) / cell).expect("크기는 양수다");
        let (columns, rows) = (count(width), count(height));
        Sampler {
            width,
            height,
            r,
            cell,
            columns,
            rows,
            grid: vec![None; columns * rows],
            points: Vec::new(),
        }
    }

    /// 점 `p`가 든 칸의 (열, 행). `p`는 직사각형 안에 있어야 한다.
    fn slot(&self, p: Point) -> (usize, usize) {
        let column = usize::try_from(p.x / self.cell).expect("맵 안의 좌표는 양수다");
        let row = usize::try_from(p.y / self.cell).expect("맵 안의 좌표는 양수다");
        (column, row)
    }

    /// `p`가 직사각형 안에 있고, 놓인 점 모두와 `r` 이상 떨어져 있는가.
    fn is_free(&self, p: Point) -> bool {
        if p.x < 0 || p.y < 0 || p.x >= self.width || p.y >= self.height {
            return false;
        }
        let (column, row) = self.slot(p);
        let rows = row.saturating_sub(2)..=(row + 2).min(self.rows - 1);
        let columns = column.saturating_sub(2)..=(column + 2).min(self.columns - 1);
        !rows.into_iter().any(|y| {
            columns.clone().any(|x| {
                self.grid[y * self.columns + x]
                    .is_some_and(|j| self.points[j].distance_squared(p) < self.r * self.r)
            })
        })
    }

    fn add(&mut self, p: Point) {
        let (column, row) = self.slot(p);
        let slot = &mut self.grid[row * self.columns + column];
        debug_assert!(slot.is_none(), "칸 하나에 점 하나");
        *slot = Some(self.points.len());
        self.points.push(p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn points_keep_their_distance_and_fill_the_rectangle() {
        let mut rng = SplitMix64::new(3);
        let (width, height, r) = (300, 200, 12);
        let points = poisson(&mut rng, width, height, r);
        for (i, a) in points.iter().enumerate() {
            assert!((0..width).contains(&a.x) && (0..height).contains(&a.y));
            for b in &points[i + 1..] {
                assert!(a.distance_squared(*b) >= r * r, "{a:?} {b:?}");
            }
        }
        // 빈자리가 없다: 직사각형의 어느 정수 점에서도 2r 안에 점이 있다.
        for x in (0..width).step_by(5) {
            for y in (0..height).step_by(5) {
                let here = Point { x, y };
                assert!(
                    points.iter().any(|p| p.distance_squared(here) <= 4 * r * r),
                    "a hole at {here:?}"
                );
            }
        }
    }
}
