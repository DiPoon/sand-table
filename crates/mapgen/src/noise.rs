//! 고정소수점 그래디언트 노이즈: 높이와 습도를 만드는 부드러운 무작위 지형.
//!
//! 정수 격자의 꼭짓점마다 기울기 방향 하나를 해시로 정하고, 그 사이를 부드럽게 보간한다
//! (펄린 노이즈와 같은 방법). 수는 모두 고정소수점이다: 정수 [`ONE`]이 1.0을 뜻한다.
//! 보간의 곱셈은 `i64`(부드러운 곡선 `fade`만 `i128`)로 하고 나눗셈은 0 쪽으로 버린다.
//! 그래서 어느 기계에서나 같은 값이 나온다.

use sim::SplitMix64;

/// 고정소수점의 1.0. 좌표와 값 모두 이것의 몇 배로 적는다.
pub const ONE: i64 = 1 << 16;

/// 시드마다 다른 노이즈 한 겹.
#[derive(Debug, Clone, Copy)]
pub struct Noise {
    seed: u64,
}

impl Noise {
    /// 시드에서 노이즈를 만든다. 다른 시드는 서로 무관한 지형을 낸다.
    pub fn new(seed: u64) -> Self {
        Noise { seed }
    }

    /// 격자 꼭짓점 `(x, y)`의 기울기 방향(여덟 가지 가운데 하나).
    fn gradient(self, x: i64, y: i64) -> u64 {
        // 좌표 두 개를 64비트 하나로 묶어 시드에 섞는다. 좌표는 수천을 넘지 않는다.
        // `cast_unsigned`는 비트를 그대로 두고 부호 없는 수로 읽는다(-1은 u64::MAX).
        let key = (x.cast_unsigned() << 32) ^ y.cast_unsigned();
        SplitMix64::new(self.seed ^ key).next_u64() % 8
    }

    /// 점 `(x, y)`의 노이즈. 좌표는 고정소수점(격자 한 칸이 [`ONE`])이고, 값은 대략
    /// `-ONE..=ONE`이다.
    pub fn at(self, x: i64, y: i64) -> i64 {
        // 점이 든 격자 칸의 왼쪽 위 꼭짓점과, 칸 안에서의 자리(0 ≤ fx, fy < ONE).
        let (cx, fx) = (x.div_euclid(ONE), x.rem_euclid(ONE));
        let (cy, fy) = (y.div_euclid(ONE), y.rem_euclid(ONE));
        // 네 꼭짓점의 기울기와, 꼭짓점에서 점까지의 벡터의 내적.
        let corner = |dx: i64, dy: i64| {
            dot(
                self.gradient(cx + dx, cy + dy),
                fx - dx * ONE,
                fy - dy * ONE,
            )
        };
        let (u, v) = (fade(fx), fade(fy));
        let top = lerp(corner(0, 0), corner(1, 0), u);
        let bottom = lerp(corner(0, 1), corner(1, 1), u);
        lerp(top, bottom, v)
    }

    /// 여러 겹(옥타브)을 더한 노이즈. 한 겹마다 주파수는 두 배, 세기는 절반이다.
    /// 큰 굴곡 위에 작은 굴곡이 얹혀 자연스러운 모양이 된다. 값은 대략 `-ONE..=ONE`이다.
    pub fn layered(self, x: i64, y: i64, octaves: u32) -> i64 {
        let mut sum = 0;
        let mut total = 0;
        for octave in 0..octaves {
            let weight = 1 << (octaves - 1 - octave); // 16, 8, 4, 2, 1처럼
            let scale = 1 << octave;
            sum += weight * self.at(x * scale, y * scale);
            total += weight;
        }
        sum / total
    }
}

/// 기울기 방향 `g`와 벡터 `(x, y)`의 내적. 방향은 대각선 넷과 축 넷이다.
fn dot(g: u64, x: i64, y: i64) -> i64 {
    match g {
        0 => x + y,
        1 => x - y,
        2 => -x + y,
        3 => -x - y,
        4 => x,
        5 => -x,
        6 => y,
        _ => -y,
    }
}

/// 0에서 [`ONE`]으로 가는 부드러운 곡선 `6t⁵ - 15t⁴ + 10t³`. 양 끝에서 기울기와 휘어짐이
/// 0이라 격자 칸의 경계가 드러나지 않는다.
///
/// 고정소수점에서 곱할 때마다 나누면 버림이 쌓여 곡선이 군데군데 거꾸로 꺾인다. 그래서
/// `t³(6t² − 15t + 10)`을 `i128`로 다 곱한 뒤 한 번만 나눈다. 괄호 안은 0..=1에서 늘
/// 양수라 결과는 정확한 값의 버림이고, 곡선이 늘어나기만 하듯 결과도 줄지 않는다.
fn fade(t: i64) -> i64 {
    let (t, one) = (i128::from(t), i128::from(ONE));
    let value = t * t * t * (6 * t * t - 15 * t * one + 10 * one * one) / (one * one * one * one);
    i64::try_from(value).expect("0..=ONE 안의 값이다")
}

/// `a`에서 `b`로 `t`(0..=[`ONE`])만큼 간 값.
fn lerp(a: i64, b: i64, t: i64) -> i64 {
    a + (b - a) * t / ONE
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fade_ends() {
        assert_eq!(fade(0), 0);
        assert_eq!(fade(ONE), ONE);
        assert_eq!(fade(ONE / 2), ONE / 2);
        let mut last = 0;
        for t in (0..=ONE).step_by(64) {
            let f = fade(t);
            assert!(f >= last, "fade rises");
            last = f;
        }
    }

    #[test]
    fn zero_at_lattice_points_and_continuous() {
        let n = Noise::new(3);
        for x in -3..3 {
            for y in -3..3 {
                assert_eq!(n.at(x * ONE, y * ONE), 0);
            }
        }
        // 이웃한 두 점의 값은 거의 같다(격자 한 칸의 1/256 떨어진 점).
        let mut biggest_step = 0;
        let mut range = (0, 0);
        for i in 0..2_000 {
            let (x, y) = (i * 97, i * 61);
            let (a, b) = (n.at(x, y), n.at(x + ONE / 256, y));
            biggest_step = biggest_step.max((a - b).abs());
            range = (range.0.min(a), range.1.max(a));
        }
        assert!(biggest_step < ONE / 50, "{biggest_step}");
        assert!(range.0 < -ONE / 4 && range.1 > ONE / 4, "{range:?}");
    }

    #[test]
    fn seeds_differ() {
        let (a, b) = (Noise::new(1), Noise::new(2));
        let same = (0..100)
            .filter(|&i| a.at(i * 7_000, i * 3_000) == b.at(i * 7_000, i * 3_000))
            .count();
        assert!(same < 20, "{same}");
    }
}
