//! 작은 선형계획을 분수로 정확히 푼다. 넘치면 `None`.

use std::cmp::Ordering;

/// 약분된 분수. 분모는 양수다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ratio(i128, i128);

fn gcd(mut a: i128, mut b: i128) -> i128 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a.abs()
}

impl Ratio {
    pub fn int(n: i128) -> Self {
        Self(n, 1)
    }
    pub fn new(n: i128, d: i128) -> Option<Self> {
        if d == 0 || n == i128::MIN || d == i128::MIN {
            return None;
        }
        let g = gcd(n, d).max(1) * d.signum();
        Some(Self(n / g, d / g))
    }
    pub fn add(self, o: Self) -> Option<Self> {
        if self.0 == 0 {
            return Some(o);
        }
        if o.0 == 0 {
            return Some(self);
        }
        let g = gcd(self.1, o.1);
        let n = self
            .0
            .checked_mul(o.1 / g)?
            .checked_add(o.0.checked_mul(self.1 / g)?)?;
        Self::new(n, (self.1 / g).checked_mul(o.1)?)
    }
    pub fn sub(self, o: Self) -> Option<Self> {
        self.add(Self(-o.0, o.1))
    }
    pub fn mul(self, o: Self) -> Option<Self> {
        let (g, h) = (gcd(self.0, o.1).max(1), gcd(o.0, self.1).max(1));
        Some(Self(
            (self.0 / g).checked_mul(o.0 / h)?,
            (self.1 / h).checked_mul(o.1 / g)?,
        ))
    }
    pub fn div(self, o: Self) -> Option<Self> {
        self.mul(Self(o.1 * o.0.signum(), o.0.abs()))
    }
    pub fn is_zero(self) -> bool {
        self.0 == 0
    }
    /// `× unit`을 0 쪽으로 버린 정수.
    pub fn scaled(self, unit: i128) -> i128 {
        self.0 * unit / self.1
    }
}

impl Ord for Ratio {
    fn cmp(&self, o: &Self) -> Ordering {
        // 넘칠 만큼 큰 분수는 앞에서 걸러진다.
        (self.0 * o.1).cmp(&(o.0 * self.1))
    }
}
impl PartialOrd for Ratio {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}

/// `행 · x ≤ 상수`(상수 ≥ 0), `x ≥ 0`에서 목적들을 앞의 것부터 가장 크게 하는 값들.
///
/// 교과서의 단체법을 목적 벡터 하나로 한 번 돌린다: 줄인 비용(reduced cost)의 벡터가 사전식으로
/// 양수인 열이 들어온다. 블랜드의 규칙이라 늘 끝난다.
pub fn lexicographic_maximum(
    rows: Vec<(Vec<Ratio>, Ratio)>,
    objectives: Vec<Vec<Ratio>>,
) -> Option<Vec<Ratio>> {
    let m = rows.len();
    let n = objectives[0].len();
    let width = n + m;
    let mut basis: Vec<usize> = (n..width).collect();
    let mut table: Vec<Vec<Ratio>> = rows
        .into_iter()
        .enumerate()
        .map(|(i, (mut row, b))| {
            row.extend((0..m).map(|j| Ratio::int(i128::from(i == j))));
            row.push(b);
            row
        })
        .collect();
    let mut costs: Vec<Vec<Ratio>> = objectives
        .into_iter()
        .map(|mut c| {
            c.resize(width + 1, Ratio::int(0));
            c
        })
        .collect();
    loop {
        let entering = (0..width).find(|&j| {
            costs
                .iter()
                .map(|c| c[j])
                .find(|c| !c.is_zero())
                .is_some_and(|c| c > Ratio::int(0))
        });
        let Some(j) = entering else { break };
        let mut leaving: Option<(Ratio, usize, usize)> = None;
        for i in 0..m {
            if table[i][j] > Ratio::int(0) {
                let ratio = table[i][width].div(table[i][j])?;
                let better =
                    leaving.is_none_or(|(r, v, _)| ratio < r || (ratio == r && basis[i] < v));
                if better {
                    leaving = Some((ratio, basis[i], i));
                }
            }
        }
        let (_, _, i) = leaving.expect("범위가 있다");
        let pivot = table[i][j];
        for x in &mut table[i] {
            *x = x.div(pivot)?;
        }
        let row = table[i].clone();
        let others = table
            .iter_mut()
            .enumerate()
            .filter(|&(k, _)| k != i)
            .map(|(_, r)| r)
            .chain(&mut costs);
        for other in others {
            let factor = other[j];
            if factor.is_zero() {
                continue;
            }
            for (x, &y) in other.iter_mut().zip(&row) {
                if !y.is_zero() {
                    *x = x.sub(factor.mul(y)?)?;
                }
            }
        }
        basis[i] = j;
    }
    // 목적 행의 오른쪽에는 −값이 남는다.
    costs.iter().map(|c| Ratio::int(0).sub(c[width])).collect()
}
