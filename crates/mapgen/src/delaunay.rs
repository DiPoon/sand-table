//! 들로네(Delaunay) 삼각분할: 점들을 잇는 삼각형들 가운데, 어느 삼각형의 외접원 안에도
//! 다른 점이 없는 것.
//!
//! 각 점의 Voronoi 셀(그 점이 가장 가까운 영역)은 이 삼각분할과 짝이다. 두 셀이 경계를
//! 맞대면 두 점은 삼각분할의 변으로 이어져 있고, 그 경계의 양 끝은 변의 양쪽 삼각형의
//! 외심이다. 클라이언트도 같은 점에서 같은 셀을 그린다(`client/src/geometry.ts`).
//!
//! ## 방법: 보이어-왓슨(Bowyer–Watson)
//!
//! 점을 하나씩 넣는다. 새 점을 외접원 안에 품은 삼각형들을 모두 지우면 새 점을 둘러싼
//! 구멍이 생기고, 구멍의 가장자리 변마다 새 점과 이어 삼각형을 만든다. 판정은 모두
//! [`geometry`](crate::geometry)의 정수 계산이라 정확하다.
//!
//! 점들의 볼록 껍질(convex hull) 바깥은 "고스트" 꼭짓점 하나로 막는다. 껍질의 변마다 그
//! 변과 고스트로 된 삼각형(고스트 삼각형)이 바깥에 붙어 있다고 치면, 껍질 밖에 들어오는
//! 점도 안쪽의 점과 똑같이 다룰 수 있다. 고스트 삼각형의 "외접원 안"은 그 변의 바깥쪽
//! 반평면(과 변의 열린 선분)이다. 이 모듈 밖으로 내보내는 [`Triangulation`]에는 고스트가
//! 없다: 껍질의 변 건너편은 `None`이다.

use crate::geometry::{Point, in_circumcircle, orientation};

/// 삼각분할. 삼각형 `t`의 꼭짓점은 `triangles[t]`이고 반시계 방향이다
/// ([`orientation`]이 양수).
#[derive(Debug, Clone)]
pub struct Triangulation {
    /// 삼각형마다 세 꼭짓점의 점 번호.
    pub triangles: Vec<[usize; 3]>,
    /// 삼각형 `t`의 변 `k`(꼭짓점 `k`에서 `k + 1`로, 3이면 0으로 돌아간다) 건너편의
    /// 삼각형. 볼록 껍질의 변이면 `None`이다.
    pub neighbors: Vec<[Option<usize>; 3]>,
}

impl Triangulation {
    /// 삼각형 `t`의 변 `k`의 두 끝(점 번호).
    pub fn edge(&self, t: usize, k: usize) -> (usize, usize) {
        let v = self.triangles[t];
        (v[k], v[(k + 1) % 3])
    }
}

/// 삼각분할을 만들 수 없는 입력.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TriangulationError {
    /// 점이 셋보다 적다.
    #[error("a triangulation needs at least 3 points")]
    TooFewPoints,
    /// 모든 점이 한 직선 위에 있다.
    #[error("all points lie on one line")]
    Collinear,
    /// 같은 자리에 점이 둘 있다.
    #[error("points {0} and {1} are at the same place")]
    Duplicate(usize, usize),
}

/// 볼록 껍질 바깥의 가상의 꼭짓점. 점 번호 자리에 들어가지만 어떤 점도 아니다.
///
/// 이 모듈 안에서만 쓴다. 고스트 삼각형은 늘 고스트를 마지막 꼭짓점(`v[2]`)에 둔다.
/// 그러면 앞의 두 꼭짓점이 껍질의 변이고, 그 변의 왼쪽이 바깥이다.
const GHOST: usize = usize::MAX;

/// 만드는 동안의 삼각형.
#[derive(Debug, Clone, Copy)]
struct Tri {
    /// 꼭짓점. 반시계 방향. 고스트 삼각형이면 `v[2]`가 [`GHOST`]다.
    v: [usize; 3],
    /// 변 `k`(`v[k]` → `v[k + 1]`) 건너편의 삼각형. 고스트 덕분에 모든 변에 이웃이 있다.
    n: [usize; 3],
}

impl Tri {
    fn is_ghost(&self) -> bool {
        self.v[2] == GHOST
    }
}

/// 구멍의 가장자리 변 하나: 그 변과 새 점으로 새 삼각형을 만든다.
#[derive(Debug, Clone, Copy)]
struct Rim {
    /// 변의 두 끝. 구멍 안쪽이 왼쪽이 되는 방향이다.
    from: usize,
    to: usize,
    /// 변 건너편의 (지워지지 않는) 삼각형과, 그 삼각형에서 이 변의 자리.
    outside: usize,
    outside_edge: usize,
}

/// 만드는 동안의 상태.
struct Builder<'p> {
    points: &'p [Point],
    tris: Vec<Tri>,
    /// 삼각형마다, 마지막으로 구멍에 넣은 점의 차례. 구멍을 찾을 때 "이미 넣었는가"를
    /// 삼각형마다 새 배열을 만들지 않고 본다.
    visited: Vec<usize>,
    /// 지금 넣는 점의 차례(1부터).
    round: usize,
    /// 마지막으로 만든 삼각형. 다음 점을 찾기 시작하는 곳이다. 이어 넣는 점은 대개 가까이
    /// 있어서 짧게 걸어 닿는다.
    last: usize,
}

/// `points`를 들로네 삼각분할한다. 점은 주어진 순서대로 넣는다.
///
/// 네 점 이상이 한 원 위에 있으면 들로네 삼각분할이 하나로 정해지지 않는다. 그때는 넣는
/// 순서가 고른다. 같은 입력이면 늘 같은 결과다.
pub fn triangulate(points: &[Point]) -> Result<Triangulation, TriangulationError> {
    check_distinct(points)?;
    let (a, b, c) = first_triangle(points)?;
    let mut builder = Builder::new(points, a, b, c);
    for p in 0..points.len() {
        if p != a && p != b && p != c {
            builder.insert(p);
        }
    }
    Ok(builder.finish())
}

/// 같은 자리의 점이 없는지 본다. 같은 자리의 두 점 사이에는 셀의 경계가 없다.
fn check_distinct(points: &[Point]) -> Result<(), TriangulationError> {
    let mut order: Vec<usize> = (0..points.len()).collect();
    order.sort_by_key(|&i| (points[i], i));
    for pair in order.windows(2) {
        if points[pair[0]] == points[pair[1]] {
            return Err(TriangulationError::Duplicate(pair[0], pair[1]));
        }
    }
    Ok(())
}

/// 처음 삼각형의 세 점: 첫 두 점과, 그 둘과 한 직선 위에 있지 않은 첫 점. 반시계 방향.
fn first_triangle(points: &[Point]) -> Result<(usize, usize, usize), TriangulationError> {
    if points.len() < 3 {
        return Err(TriangulationError::TooFewPoints);
    }
    let (a, b) = (0, 1);
    let c = (2..points.len())
        .find(|&c| orientation(points[a], points[b], points[c]) != 0)
        .ok_or(TriangulationError::Collinear)?;
    if orientation(points[a], points[b], points[c]) > 0 {
        Ok((a, b, c))
    } else {
        Ok((b, a, c))
    }
}

impl<'p> Builder<'p> {
    /// 반시계 방향의 삼각형 `a, b, c` 하나와, 그 세 변에 붙은 고스트 삼각형 셋으로 시작한다.
    fn new(points: &'p [Point], a: usize, b: usize, c: usize) -> Self {
        // 0: 진짜 삼각형. 1, 2, 3: 변 a→b, b→c, c→a 바깥의 고스트 삼각형.
        // 고스트 삼각형 (b, a, G)의 변은 b→a(진짜 삼각형과 맞댄다), a→G, G→b다.
        // a→G는 a를 끝으로 하는 다른 고스트의 G→a와 맞댄다.
        let tris = vec![
            Tri {
                v: [a, b, c],
                n: [1, 2, 3],
            },
            Tri {
                v: [b, a, GHOST],
                n: [0, 3, 2],
            },
            Tri {
                v: [c, b, GHOST],
                n: [0, 1, 3],
            },
            Tri {
                v: [a, c, GHOST],
                n: [0, 2, 1],
            },
        ];
        Builder {
            points,
            visited: vec![0; tris.len()],
            tris,
            round: 0,
            last: 0,
        }
    }

    /// 점 `p`가 삼각형 `t`의 외접원 안에 있는가. 고스트 삼각형이면 바깥쪽 반평면 안이거나
    /// 껍질의 변 위(양 끝은 빼고)에 있는가.
    fn in_circle(&self, t: usize, p: usize) -> bool {
        let tri = &self.tris[t];
        let at = |i: usize| self.points[i];
        let point = at(p);
        if tri.is_ghost() {
            let (u, w) = (at(tri.v[0]), at(tri.v[1]));
            let side = orientation(u, w, point);
            if side != 0 {
                return side > 0;
            }
            // 변과 한 직선 위: 양 끝 사이에 있을 때만 안이다.
            let along = (point.x - u.x) * (w.x - u.x) + (point.y - u.y) * (w.y - u.y);
            let back = (point.x - w.x) * (u.x - w.x) + (point.y - w.y) * (u.y - w.y);
            return along > 0 && back > 0;
        }
        in_circumcircle(at(tri.v[0]), at(tri.v[1]), at(tri.v[2]), point)
    }

    /// 외접원 안에 `p`를 품은 삼각형 하나를 찾는다.
    ///
    /// 마지막으로 만든 삼각형에서 시작해 `p` 쪽으로 걷는다: `p`가 어느 변의 바깥에 있으면
    /// 그 변을 건넌다. 들로네 삼각분할에서는 이 걸음이 돌지 않고 끝난다. 끝난 곳의
    /// 삼각형은 `p`를 (변 위까지 포함해) 품거나, 껍질 밖의 고스트 삼각형이다. 어느 쪽이든
    /// `p`가 외접원 안에 있다. 만약을 위해 걸음 수를 삼각형 수로 묶고, 넘으면 모두 훑는다.
    fn locate(&self, p: usize) -> usize {
        let point = self.points[p];
        let mut t = self.last;
        if self.tris[t].is_ghost() {
            t = self.tris[t].n[0]; // 껍질 안쪽의 진짜 삼각형
        }
        'walk: for _ in 0..self.tris.len() {
            let tri = self.tris[t];
            if tri.is_ghost() {
                return t;
            }
            for k in 0..3 {
                let (u, w) = (self.points[tri.v[k]], self.points[tri.v[(k + 1) % 3]]);
                if orientation(u, w, point) < 0 {
                    t = tri.n[k];
                    continue 'walk;
                }
            }
            return t;
        }
        (0..self.tris.len())
            .find(|&t| self.in_circle(t, p))
            .expect("새 점은 어느 삼각형의 외접원 안에 있다")
    }

    /// 점 `p`를 넣는다.
    fn insert(&mut self, p: usize) {
        self.round += 1;
        let cavity = self.cavity(p);
        let rims = self.rims(&cavity);

        // 새 삼각형의 자리: 지운 삼각형의 자리를 먼저 다시 쓴다. 가장자리 변은 늘
        // 지운 삼각형보다 둘 많다(오일러의 공식).
        let mut slots = cavity;
        while slots.len() < rims.len() {
            slots.push(self.tris.len());
            self.tris.push(Tri {
                v: [GHOST; 3],
                n: [0; 3],
            });
            self.visited.push(0);
        }

        // 새 삼각형 (from, to, p). 변 0은 가장자리 변, 변 1은 to → p, 변 2는 p → from이다.
        // to → p 건너편은 to에서 시작하는 가장자리 변의 삼각형이고(그 삼각형의 p → to),
        // p → from 건너편은 from에서 끝나는 가장자리 변의 삼각형이다.
        for (i, rim) in rims.iter().enumerate() {
            let starts_at = |v: usize| rims.iter().position(|r| r.from == v);
            let ends_at = |v: usize| rims.iter().position(|r| r.to == v);
            let next = starts_at(rim.to).expect("구멍의 가장자리는 닫힌 고리다");
            let prev = ends_at(rim.from).expect("구멍의 가장자리는 닫힌 고리다");
            let mut tri = Tri {
                v: [rim.from, rim.to, p],
                n: [rim.outside, slots[next], slots[prev]],
            };
            // 고스트를 마지막 꼭짓점으로 돌린다. 꼭짓점과 이웃을 함께 돌리므로 변의
            // 번호와 이웃의 짝은 그대로다.
            if tri.v[0] == GHOST {
                tri.v.rotate_left(1);
                tri.n.rotate_left(1);
            } else if tri.v[1] == GHOST {
                tri.v.rotate_left(2);
                tri.n.rotate_left(2);
            }
            self.tris[slots[i]] = tri;
            self.tris[rim.outside].n[rim.outside_edge] = slots[i];
        }
        self.last = slots[0];
    }

    /// 외접원 안에 `p`를 품은 삼각형들(지울 구멍). 이 삼각형들은 변으로 이어져 있으므로,
    /// 하나에서 시작해 이웃으로 번져 나가며 모은다.
    fn cavity(&mut self, p: usize) -> Vec<usize> {
        let start = self.locate(p);
        self.visited[start] = self.round;
        let mut cavity = vec![start];
        let mut i = 0;
        while i < cavity.len() {
            for k in 0..3 {
                let next = self.tris[cavity[i]].n[k];
                if self.visited[next] != self.round && self.in_circle(next, p) {
                    self.visited[next] = self.round;
                    cavity.push(next);
                }
            }
            i += 1;
        }
        cavity
    }

    /// 구멍의 가장자리 변들: 구멍 안의 삼각형의 변 가운데 건너편이 구멍 밖인 것.
    fn rims(&self, cavity: &[usize]) -> Vec<Rim> {
        let mut rims = Vec::new();
        for &t in cavity {
            let tri = self.tris[t];
            for k in 0..3 {
                let outside = tri.n[k];
                if self.visited[outside] == self.round {
                    continue; // 건너편도 구멍 안이다
                }
                let outside_edge = (0..3)
                    .find(|&j| self.tris[outside].n[j] == t)
                    .expect("이웃은 서로를 가리킨다");
                rims.push(Rim {
                    from: tri.v[k],
                    to: tri.v[(k + 1) % 3],
                    outside,
                    outside_edge,
                });
            }
        }
        rims
    }

    /// 고스트 삼각형을 빼고 번호를 다시 매겨 내보낸다.
    fn finish(self) -> Triangulation {
        let mut renumber = vec![None; self.tris.len()];
        let mut triangles = Vec::new();
        for (t, tri) in self.tris.iter().enumerate() {
            if !tri.is_ghost() {
                renumber[t] = Some(triangles.len());
                triangles.push(tri.v);
            }
        }
        let neighbors = self
            .tris
            .iter()
            .filter(|tri| !tri.is_ghost())
            .map(|tri| tri.n.map(|n| renumber[n]))
            .collect();
        Triangulation {
            triangles,
            neighbors,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sim::SplitMix64;

    fn pt(x: i64, y: i64) -> Point {
        Point { x, y }
    }

    /// 볼록 껍질의 넓이의 두 배(모노톤 체인).
    fn hull_area2(points: &[Point]) -> i64 {
        let mut pts = points.to_vec();
        pts.sort();
        pts.dedup();
        let backwards: Vec<Point> = pts.iter().rev().copied().collect();
        let mut hull: Vec<Point> = Vec::new();
        // 아래 사슬과 위 사슬. 왼쪽으로 꺾이지 않는 점을 걷어 낸다.
        for chain in [&pts, &backwards] {
            let start = hull.len();
            for &p in chain {
                while hull.len() >= start + 2
                    && orientation(hull[hull.len() - 2], hull[hull.len() - 1], p) <= 0
                {
                    hull.pop();
                }
                hull.push(p);
            }
            hull.pop();
        }
        let n = hull.len();
        (0..n)
            .map(|i| {
                let (a, b) = (hull[i], hull[(i + 1) % n]);
                a.x * b.y - b.x * a.y
            })
            .sum()
    }

    /// 삼각분할이 옳은지 모두 본다: 반시계 방향, 이웃이 서로를 가리킨다, 모든 점을 쓴다,
    /// 넓이의 합이 볼록 껍질의 넓이다(빈틈도 겹침도 없다), 그리고 어느 삼각형의 외접원
    /// 안에도 다른 점이 없다.
    fn check(points: &[Point], tri: &Triangulation) {
        let mut used = vec![false; points.len()];
        let mut area2 = 0;
        for (t, v) in tri.triangles.iter().enumerate() {
            let [a, b, c] = v.map(|i| points[i]);
            let o = orientation(a, b, c);
            assert!(o > 0, "triangle {t} is not counter-clockwise");
            area2 += o;
            for &i in v {
                used[i] = true;
            }
            for k in 0..3 {
                if let Some(n) = tri.neighbors[t][k] {
                    let back = tri.neighbors[n].iter().position(|&m| m == Some(t));
                    let back = back.expect("neighbours point at each other");
                    assert_eq!(tri.edge(n, back), (v[(k + 1) % 3], v[k]));
                }
            }
            for (i, &p) in points.iter().enumerate() {
                if !v.contains(&i) {
                    assert!(
                        !in_circumcircle(a, b, c, p),
                        "point {i} inside triangle {t}"
                    );
                }
            }
        }
        assert!(used.iter().all(|&u| u), "every point is a vertex");
        assert_eq!(
            area2,
            hull_area2(points),
            "the triangles cover the hull once"
        );
    }

    /// 작은 무작위 입력에서 모두 확인한다. 좁은 격자에 뿌리므로 한 직선 위의 점, 한 원
    /// 위의 네 점, 껍질의 변 위의 점이 자주 생긴다.
    #[test]
    fn random_inputs_are_delaunay() {
        let mut rng = SplitMix64::new(7);
        let mut checked = 0;
        for round in 0..3_000 {
            let side = 2 + rng.below(12);
            let n = 3 + rng.below(30);
            let mut points: Vec<Point> = Vec::new();
            for _ in 0..n {
                let p = pt(
                    i64::try_from(rng.below(side)).unwrap(),
                    i64::try_from(rng.below(side)).unwrap(),
                );
                if !points.contains(&p) {
                    points.push(p);
                }
            }
            match triangulate(&points) {
                Ok(tri) => {
                    check(&points, &tri);
                    checked += 1;
                }
                Err(TriangulationError::Collinear | TriangulationError::TooFewPoints) => {}
                Err(e) => panic!("round {round}: {e}"),
            }
        }
        assert!(checked > 2_500, "{checked}");
    }

    /// 격자처럼 많은 점이 한 원 위에 있는 입력.
    #[test]
    fn a_square_grid() {
        let points: Vec<Point> = (0..64).map(|i| pt(i % 8, i / 8)).collect();
        let tri = triangulate(&points).unwrap();
        check(&points, &tri);
        assert_eq!(tri.triangles.len(), 2 * 7 * 7);
    }

    #[test]
    fn bad_inputs() {
        assert_eq!(
            triangulate(&[pt(0, 0), pt(1, 1)]).unwrap_err(),
            TriangulationError::TooFewPoints
        );
        assert_eq!(
            triangulate(&[pt(0, 0), pt(1, 1), pt(2, 2), pt(5, 5)]).unwrap_err(),
            TriangulationError::Collinear
        );
        assert_eq!(
            triangulate(&[pt(0, 0), pt(1, 0), pt(0, 1), pt(1, 0)]).unwrap_err(),
            TriangulationError::Duplicate(1, 3)
        );
    }
}
