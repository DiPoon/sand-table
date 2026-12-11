//! 정수 좌표의 기하: 점, 거리, 방향 판정, 외접원 판정, 외심.
//!
//! 모든 판정은 정수로 정확히 계산한다. 좌표는 km 단위의 정수이고 맵의 크기가 수십만 km를
//! 넘지 않으므로(2^20 아래), 방향 판정은 `i64`, 외접원 판정은 `i128`에 넉넉히 들어간다.
//! 반올림이 없으니 같은 입력은 어느 기계에서나 같은 답을 낸다. 부동소수점이었다면 곱셈과
//! 덧셈을 한 번에 반올림하는 CPU(arm64)와 두 번 반올림하는 CPU가 경계에서 다른 답을 낼 수
//! 있었다(옛 Go 생성기가 실제로 그랬다).

/// 맵 위의 점. 좌표는 km이고 왼쪽 위가 (0, 0), 아래로 갈수록 `y`가 크다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Point {
    /// 가로 좌표(km).
    pub x: i64,
    /// 세로 좌표(km).
    pub y: i64,
}

impl Point {
    /// 두 점 사이 거리의 제곱. 거리끼리 견줄 때는 제곱근 없이 이것을 견준다.
    pub fn distance_squared(self, other: Point) -> i64 {
        let dx = self.x - other.x;
        let dy = self.y - other.y;
        dx * dx + dy * dy
    }

    /// 두 점 사이의 거리를 가장 가까운 정수 km로(0.5는 생기지 않는다, [`round_sqrt`]).
    pub fn distance(self, other: Point) -> i64 {
        round_sqrt(self.distance_squared(other))
    }
}

/// `value`의 제곱근을 가장 가까운 정수로 반올림한다. `value`는 0 이상이어야 한다.
///
/// 정수의 제곱근은 정확히 `n + 0.5`가 될 수 없다(`(n + 0.5)² = n² + n + 0.25`는 정수가
/// 아니다). 그래서 반올림이 어느 쪽으로 갈지 애매한 경우가 없다.
pub fn round_sqrt(value: i64) -> i64 {
    let root = value.isqrt();
    // root² ≤ value < (root + 1)². value가 root² + root보다 크면 root + 0.5를 넘는다.
    if value - root * root > root {
        root + 1
    } else {
        root
    }
}

/// 세 점의 방향. 양수면 `a → b → c`가 반시계 방향(수학의 좌표축 기준. 화면은 `y`가
/// 아래로 자라서 시계 방향으로 보인다), 음수면 그 반대, 0이면 한 직선 위에 있다.
///
/// 값은 세 점이 만드는 삼각형 넓이의 두 배다.
pub fn orientation(a: Point, b: Point, c: Point) -> i64 {
    (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)
}

/// 점 `p`가 반시계 방향의 삼각형 `a, b, c`의 외접원 안(경계는 빼고)에 있는가.
///
/// 표준적인 3×3 행렬식이다. 각 점을 `p`만큼 옮긴 뒤 `(x, y, x² + y²)`를 행으로 놓는다.
/// 4제곱까지 커지므로 `i128`로 계산한다.
pub fn in_circumcircle(a: Point, b: Point, c: Point, p: Point) -> bool {
    let row = |q: Point| {
        let dx = i128::from(q.x - p.x);
        let dy = i128::from(q.y - p.y);
        (dx, dy, dx * dx + dy * dy)
    };
    let (ax, ay, a2) = row(a);
    let (bx, by, b2) = row(b);
    let (cx, cy, c2) = row(c);
    let det = ax * (by * c2 - b2 * cy) - ay * (bx * c2 - b2 * cx) + a2 * (bx * cy - by * cx);
    det > 0
}

/// 외심(Voronoi 꼭짓점)을 고정소수점으로 잴 때의 눈금: 1km를 1,024로 나눈다.
pub const SUBUNITS: i64 = 1024;

/// 외심의 좌표. km의 [`SUBUNITS`]분의 1 단위다. 납작한 삼각형의 외심은 맵에서 아주 멀리
/// 있을 수 있어서 넓은 정수(`i128`)에 담는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Center {
    /// 가로 좌표(km / [`SUBUNITS`]).
    pub x: i128,
    /// 세로 좌표(km / [`SUBUNITS`]).
    pub y: i128,
}

/// 삼각형 `a, b, c`의 외심. 가장 가까운 눈금으로 반올림한다. 세 점이 한 직선 위에 있으면
/// 외심이 없으므로 `None`이다.
///
/// 외심은 분자와 분모가 정수인 분수(유리수)다. 분수 그대로는 두 외심 사이의 거리를
/// 계산할 때 수가 너무 커지므로, 1km의 1,024분의 1 눈금으로 반올림해 둔다. 쓰는 곳은
/// "두 셀의 경계가 얼마나 긴가"를 간격의 1/40(5km 간격에서 125m)과 견주는 것뿐이라
/// 이 눈금이면 넉넉하다.
pub fn circumcenter(a: Point, b: Point, c: Point) -> Option<Center> {
    let wide = i128::from;
    let d = 2 * wide(orientation(a, b, c));
    if d == 0 {
        return None;
    }
    // 계산을 a를 원점으로 옮겨서 한다. 수가 작아지고, 마지막에 a를 더한다.
    let (bx, by) = (wide(b.x - a.x), wide(b.y - a.y));
    let (cx, cy) = (wide(c.x - a.x), wide(c.y - a.y));
    let b2 = bx * bx + by * by;
    let c2 = cx * cx + cy * cy;
    let unit = wide(SUBUNITS);
    Some(Center {
        x: wide(a.x) * unit + divide_rounded((cy * b2 - by * c2) * unit, d),
        y: wide(a.y) * unit + divide_rounded((bx * c2 - cx * b2) * unit, d),
    })
}

/// `n / d`를 가장 가까운 정수로(한가운데는 0에서 먼 쪽으로). `d`는 0이 아니어야 한다.
fn divide_rounded(n: i128, d: i128) -> i128 {
    let (n, d) = if d < 0 { (-n, -d) } else { (n, d) };
    if n >= 0 {
        (2 * n + d) / (2 * d)
    } else {
        -((-2 * n + d) / (2 * d))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pt(x: i64, y: i64) -> Point {
        Point { x, y }
    }

    #[test]
    fn rounded_square_roots() {
        for value in 0..10_000 {
            let root = round_sqrt(value);
            // root가 가장 가까운 정수다: (root - 0.5)² ≤ value < (root + 0.5)².
            let below = (2 * root - 1).pow(2); // (root - 0.5)²의 4배
            let above = (2 * root + 1).pow(2); // (root + 0.5)²의 4배
            assert!(below <= 4 * value || root == 0, "{value}: {root}");
            assert!(4 * value < above, "{value}: {root}");
        }
        assert_eq!(round_sqrt(2), 1);
        assert_eq!(round_sqrt(3), 2);
        assert_eq!(round_sqrt(1_600), 40);
    }

    #[test]
    fn orientation_signs() {
        assert!(orientation(pt(0, 0), pt(1, 0), pt(0, 1)) > 0);
        assert!(orientation(pt(0, 0), pt(0, 1), pt(1, 0)) < 0);
        assert_eq!(orientation(pt(0, 0), pt(1, 1), pt(3, 3)), 0);
    }

    #[test]
    fn circumcircle_inside_on_and_outside() {
        // (0,0), (4,0), (0,4)의 외접원: 중심 (2,2), 반지름² 8.
        let (a, b, c) = (pt(0, 0), pt(4, 0), pt(0, 4));
        assert!(in_circumcircle(a, b, c, pt(2, 2)));
        assert!(in_circumcircle(a, b, c, pt(3, 3)));
        assert!(
            !in_circumcircle(a, b, c, pt(4, 4)),
            "on the circle is not inside"
        );
        assert!(!in_circumcircle(a, b, c, pt(5, 5)));
    }

    #[test]
    fn circumcenters() {
        let unit = i128::from(SUBUNITS);
        let c = circumcenter(pt(0, 0), pt(4, 0), pt(0, 4)).unwrap();
        assert_eq!(
            c,
            Center {
                x: 2 * unit,
                y: 2 * unit
            }
        );
        // (0,0), (3,0), (0,1): 중심 (1.5, 0.5).
        let c = circumcenter(pt(0, 0), pt(3, 0), pt(0, 1)).unwrap();
        assert_eq!(
            c,
            Center {
                x: 3 * unit / 2,
                y: unit / 2
            }
        );
        assert_eq!(circumcenter(pt(0, 0), pt(1, 1), pt(2, 2)), None);
    }

    #[test]
    fn rounding_division() {
        assert_eq!(divide_rounded(7, 2), 4);
        assert_eq!(divide_rounded(-7, 2), -4);
        assert_eq!(divide_rounded(5, 3), 2);
        assert_eq!(divide_rounded(-5, 3), -2);
        assert_eq!(divide_rounded(5, -3), -2);
    }
}
