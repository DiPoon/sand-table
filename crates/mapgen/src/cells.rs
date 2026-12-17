//! 각 자리의 보로노이 셀을 맵 크기로 자르고 공유 경계를 확정한다.
//!
//! 직사각형에서 시작해 들로네 이웃마다 그 자리보다 가까운 쪽만 남긴다. 직선끼리의
//! 교점은 분수로 두었다가 마지막에 한 번만 반올림한다. 양쪽 셀이 같은 꼭짓점을 같은
//! 번호로 쓰므로 짧은 변을 늘릴 때도 한 번만 움직이면 된다.

use std::collections::BTreeMap;

use sim::world::MapGeometry;

use crate::GenerateError;
use crate::delaunay::Triangulation;
use crate::geometry::{Point, SUBUNITS, divide_rounded};

pub(crate) struct Cells {
    pub geometry: MapGeometry,
    /// 최종 다각형의 변을 공유하는 셀들. 물을 포함한다.
    pub near: Vec<Vec<usize>>,
}

/// 이 직선의 ax + by ≤ c 쪽을 남긴다. 맵의 외곽에는 이웃이 없다.
#[derive(Clone, Copy)]
struct Line {
    a: i128,
    b: i128,
    c: i128,
    neighbour: Option<usize>,
}

impl Line {
    fn outer(a: i128, b: i128, c: i128) -> Self {
        Self {
            a,
            b,
            c,
            neighbour: None,
        }
    }

    /// |x-p|² ≤ |x-q|²에서 x²을 양쪽에서 지우면 이 수직이등분선이 남는다.
    fn bisector(p: Point, q: Point, neighbour: usize) -> Self {
        let square = |p: Point| i128::from(p.x).pow(2) + i128::from(p.y).pow(2);
        Self {
            a: 2 * i128::from(q.x - p.x),
            b: 2 * i128::from(q.y - p.y),
            c: square(q) - square(p),
            neighbour: Some(neighbour),
        }
    }

    /// 화면에서 시계 방향으로 이 직선에서 다음 직선으로 넘어가는 점.
    fn meet(self, next: Line) -> Result<Corner, GenerateError> {
        let d = self.a * next.b - self.b * next.a;
        if d <= 0 {
            return Err(GenerateError::Geometry(
                "invalid clipping intersection".into(),
            ));
        }
        Ok(Corner {
            incoming: self,
            x: self.c * next.b - self.b * next.c,
            y: self.a * next.c - self.c * next.a,
            d,
        })
    }

    fn contains(self, p: Corner) -> bool {
        self.a * p.x + self.b * p.y <= self.c * p.d
    }

    /// 변의 두 끝이 직선의 다른 쪽에 있으면 교점을 넣는다. 교점에 들어오는 변은
    /// 남긴 쪽에서 나갈 때 원래 변이고, 남긴 쪽으로 들어갈 때 자르는 직선이다.
    fn clip(self, cell: &mut Vec<Corner>, scratch: &mut Vec<Corner>) -> Result<(), GenerateError> {
        let Some(&last) = cell.last() else {
            return Err(GenerateError::Geometry("empty Voronoi cell".into()));
        };
        scratch.clear();
        let mut prev_inside = self.contains(last);
        for &p in cell.iter() {
            let inside = self.contains(p);
            if prev_inside != inside {
                scratch.push(if inside {
                    self.meet(p.incoming)?
                } else {
                    p.incoming.meet(self)?
                });
            }
            if inside {
                scratch.push(p);
            }
            prev_inside = inside;
        }
        std::mem::swap(cell, scratch);
        Ok(())
    }
}

/// 좌표 (x/d, y/d) km. 매번 원래 두 직선을 교차시켜 분모가 연달아 커지지 않는다.
#[derive(Clone, Copy)]
struct Corner {
    incoming: Line,
    x: i128,
    y: i128,
    d: i128,
}

impl Corner {
    /// 1/1024 km 눈금으로 반올림한다. 한가운데 값은 `origin`(눈금 단위)에서 먼 쪽으로 간다.
    fn rounded(self, origin: [i128; 2]) -> Result<[i32; 2], GenerateError> {
        let scale = |n: i128, from: i128| {
            let offset = n * i128::from(SUBUNITS) - from * self.d;
            coordinate(divide_rounded(offset, self.d) + from)
        };
        Ok([scale(self.x, origin[0])?, scale(self.y, origin[1])?])
    }
}

fn coordinate(n: i128) -> Result<i32, GenerateError> {
    i32::try_from(n).map_err(|_| GenerateError::Geometry(format!("coordinate {n} out of range")))
}

pub(crate) fn build(
    points: &[Point],
    tri: &Triangulation,
    width: i64,
    height: i64,
    spacing: u32,
    symmetric: bool,
) -> Result<Cells, GenerateError> {
    let mut neighbours = vec![Vec::new(); points.len()];
    for (t, next) in tri.neighbors.iter().enumerate() {
        for (k, across) in next.iter().enumerate() {
            let (a, b) = tri.edge(t, k);
            neighbours[a].push(b);
            if across.is_none() {
                neighbours[b].push(a); // 껍질은 반대쪽에 삼각형이 없다.
            }
        }
    }
    // 짝을 이루는 꼭짓점이 반올림한 뒤에도 짝이 되도록 맵의 가운데에서 잰다.
    let origin = if symmetric {
        [width, height].map(|n| i128::from(n) * i128::from(SUBUNITS) / 2)
    } else {
        [0, 0]
    };
    let left = Line::outer(-1, 0, 0);
    let top = Line::outer(0, -1, 0);
    let right = Line::outer(1, 0, i128::from(width));
    let bottom = Line::outer(0, 1, i128::from(height));
    let rect = [
        left.meet(top)?,
        top.meet(right)?,
        right.meet(bottom)?,
        bottom.meet(left)?,
    ];
    let mut geometry = MapGeometry {
        spacing,
        vertices: Vec::new(),
        polygons: Vec::with_capacity(points.len()),
    };
    let mut ids = BTreeMap::new();
    let mut borders = Vec::new();
    let mut cell = Vec::new();
    let mut scratch = Vec::new();
    for (i, adjacent) in neighbours.iter().enumerate() {
        cell.clear();
        cell.extend(rect);
        for &j in adjacent {
            Line::bisector(points[i], points[j], j).clip(&mut cell, &mut scratch)?;
        }
        let mut polygon = Vec::with_capacity(cell.len());
        for &corner in &cell {
            let xy = corner.rounded(origin)?;
            let id = *ids.entry(xy).or_insert_with(|| {
                let id = u32::try_from(geometry.vertices.len()).expect("맵의 꼭짓점 수는 u32 이하");
                geometry.vertices.push(xy);
                id
            });
            polygon.push(id);
        }
        // 한 점만 맞닿거나 같은 눈금에 겹친 두 끝은 꼭짓점 하나다. 실제 변은 한 번만
        // 모은다. 반올림 전의 방향을 기억해 두면 한 눈금짜리 변도 원래 방향으로 늘린다.
        for ((&a, &b), corner) in polygon
            .iter()
            .zip(polygon.iter().cycle().skip(1))
            .zip(cell.iter().cycle().skip(1))
        {
            let line = corner.incoming;
            if a != b && line.neighbour.is_some_and(|j| i < j) {
                borders.push(Border {
                    a: usize::try_from(a).expect("꼭짓점 번호는 usize 이하"),
                    b: usize::try_from(b).expect("꼭짓점 번호는 usize 이하"),
                    tangent: [-line.b, line.a],
                });
            }
        }
        polygon.dedup();
        if polygon.first() == polygon.last() {
            polygon.pop();
        }
        geometry.polygons.push(polygon);
    }
    let bounds = [width, height].map(|n| i128::from(n) * i128::from(SUBUNITS));
    extend_short_borders(&mut geometry, &borders, bounds)?;
    let sites = points
        .iter()
        .map(|p| Ok([coordinate(i128::from(p.x))?, coordinate(i128::from(p.y))?]))
        .collect::<Result<Vec<_>, GenerateError>>()?;
    let near = data::validate_geometry(&geometry, &sites).map_err(GenerateError::Geometry)?;
    Ok(Cells { geometry, near })
}

struct Border {
    a: usize,
    b: usize,
    tangent: [i128; 2],
}

impl Border {
    fn short(&self, geometry: &MapGeometry) -> bool {
        let [x, y] = geometry.vertices[self.a].map(i128::from);
        let [u, v] = geometry.vertices[self.b].map(i128::from);
        MapGeometry::BORDER_SHARE.pow(2) * ((x - u).pow(2) + (y - v).pow(2))
            < (i128::from(geometry.spacing) * i128::from(SUBUNITS)).pow(2)
    }
}

/// 간격의 1/40보다 짧은 공유 변은 양 끝을 벌린다. 외곽은 고정하고 짧은 변 여럿이
/// 만난 꼭짓점은 되도록 둔다. 다른 변의 꼭짓점도 함께 움직이므로 매번 전부 다시 잰다.
fn extend_short_borders(
    geometry: &mut MapGeometry,
    borders: &[Border],
    bounds: [i128; 2],
) -> Result<(), GenerateError> {
    // 길이와 좌표의 반올림 오차를 덮도록 두 눈금 더 길게 잡는다.
    let target =
        i128::from(geometry.spacing) * i128::from(SUBUNITS) / MapGeometry::BORDER_SHARE + 2;
    let pinned = |p: [i128; 2]| (0..2).any(|k| p[k] == 0 || p[k] == bounds[k]);
    let mut count = vec![0; geometry.vertices.len()];
    for _ in 0..16 {
        count.fill(0);
        let short: Vec<_> = borders.iter().filter(|edge| edge.short(geometry)).collect();
        if short.is_empty() {
            return Ok(());
        }
        for edge in &short {
            count[edge.a] += 1;
            count[edge.b] += 1;
        }
        for edge in short {
            if !edge.short(geometry) {
                continue;
            }
            let Border { a, b, tangent } = *edge;
            let p = geometry.vertices[a].map(i128::from);
            let q = geometry.vertices[b].map(i128::from);
            if pinned(p) && pinned(q) {
                return Err(GenerateError::Geometry(format!(
                    "short border {a}-{b} has two fixed endpoints"
                )));
            }
            let priority = (pinned(p), count[a]).cmp(&(pinned(q), count[b]));
            // 방향 벡터의 길이는 1/65536 눈금으로 구한다.
            const SCALE: i128 = 1 << 16;
            let norm = ((tangent[0].pow(2) + tangent[1].pow(2)) * SCALE.pow(2)).isqrt();
            for k in 0..2 {
                let delta = divide_rounded(tangent[k] * target * SCALE, norm) - (q[k] - p[k]);
                let move_a = match priority {
                    std::cmp::Ordering::Greater => 0,
                    std::cmp::Ordering::Less => delta,
                    std::cmp::Ordering::Equal => delta / 2,
                };
                geometry.vertices[a][k] = coordinate(p[k] - move_a)?;
                geometry.vertices[b][k] = coordinate(q[k] + delta - move_a)?;
            }
        }
    }
    Err(GenerateError::Geometry(
        "cannot extend all short shared borders; try another --seed".into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::delaunay::triangulate;
    use crate::place::place;
    use sim::SplitMix64;

    /// 네 점이 한 원에 놓인 경우 삼각분할에서 대각선을 어느 쪽으로 골라도
    /// 실제 셀에서 대각선의 양 끝은 한 점만 공유한다.
    #[test]
    fn corners_do_not_become_borders() {
        let points = [[10, 10], [30, 10], [30, 30], [10, 30]].map(|[x, y]| Point { x, y });
        let cells = build(&points, &triangulate(&points).unwrap(), 40, 40, 20, false).unwrap();
        assert_eq!(cells.geometry.vertices.len(), 9);
        assert_eq!(cells.near, [vec![1, 3], vec![0, 2], vec![1, 3], vec![0, 2]]);
        assert!(cells.geometry.polygons.iter().all(|p| p.len() == 4));
    }

    /// 가장자리의 고정된 두 꼭짓점을 움직여야 하는 잘못된 입력은 거부한다.
    #[test]
    fn impossible_extension_is_an_error() {
        let mut geometry = MapGeometry {
            spacing: 40,
            vertices: vec![[0, 100], [100, 0]],
            polygons: vec![],
        };
        let border = Border {
            a: 0,
            b: 1,
            tangent: [1, -1],
        };
        assert!(matches!(
            extend_short_borders(&mut geometry, &[border], [200, 200]),
            Err(GenerateError::Geometry(_))
        ));
    }

    #[test]
    fn shared_borders_survive_many_seeds() {
        for seed in 1..=30 {
            let placement = place(&mut SplitMix64::new(seed), 800, 40, false);
            let points: Vec<_> = placement.sites.iter().map(|s| s.at).collect();
            let tri = triangulate(&points).unwrap();
            build(&points, &tri, placement.width, placement.height, 40, false)
                .unwrap_or_else(|err| panic!("seed {seed}: {err}"));
        }
    }
}
