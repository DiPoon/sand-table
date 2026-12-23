//! 키에서 파생하는 난수(tick.md §6).
//!
//! 상태를 가진 난수 생성기 하나를 틱마다 이어 쓰지 않는다. 난수가 필요한 곳마다
//! `(시드, 틱, 용도, 개체 번호)`에서 새 생성기를 만든다. 그래서 개체를 처리하는 순서나
//! 다른 시스템이 난수를 몇 번 뽑는지가 바뀌어도 값이 흔들리지 않고, 스냅샷에 생성기의
//! 상태를 넣을 필요도 없다.
//!
//! 생성기는 SplitMix64다. 곱셈과 덧셈은 64비트에서 감기는(wrap) 것이 알고리즘의 일부라
//! `wrapping_mul`, `wrapping_add`를 쓴다. 보통의 `*`, `+`는 넘침 검사에 걸려 멈춘다.

/// 난수를 쓰는 곳. 용도가 다르면 같은 개체라도 다른 난수열을 받는다.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Purpose {
    /// 전투에서 대상과 굴림을 고른다.
    Combat,
    /// 예비대가 전선에 합류하는가. 사단은 한 전투에만 들므로 공격과 방어를 나누지 않는다.
    Reinforce,
    /// 같은 틱에 같은 빠르기로 마주 나서거나 함께 도착한 적대 사단 가운데 누가 먼저인가.
    Precedence,
    /// 군함이 지나가는 보급을 얼마나 가라앉히는가.
    Raid,
    /// 한 바다에서 함께 무너진 적대 군함 가운데 누가 먼저 물러날 곳을 고르는가.
    BreakOff,
}

impl Purpose {
    /// 키에 들어가는 번호.
    fn key(self) -> u64 {
        match self {
            Self::Combat => 1,
            Self::Reinforce => 2,
            Self::Precedence => 3,
            Self::Raid => 4,
            Self::BreakOff => 5,
        }
    }
}

/// SplitMix64의 증가분(황금비에서 나온 홀수).
const GAMMA: u64 = 0x9E37_79B9_7F4A_7C15;

/// SplitMix64의 섞는 함수.
fn mix64(z: u64) -> u64 {
    let z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    let z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// 키에서 만든 난수 생성기.
pub(crate) struct Rng(SplitMix64);

impl Rng {
    /// `(시드, 틱, 용도, 개체 번호)`에서 생성기를 만든다.
    pub(crate) fn new(seed: u64, tick: u64, purpose: Purpose, entity: u32) -> Self {
        let h = mix64(seed.wrapping_add(GAMMA));
        let h = mix64(h ^ tick);
        let h = mix64(h ^ ((purpose.key() << 32) | u64::from(entity)));
        Self(SplitMix64::new(h))
    }

    /// `0 ≤ 값 < n`에서 고르게 하나를 뽑는다. `n`은 0보다 커야 한다.
    pub(crate) fn below(&mut self, n: i64) -> i64 {
        let n = u64::try_from(n).expect("뽑는 범위는 양수다");
        i64::try_from(self.0.below(n)).expect("n보다 작은 값은 i64에 들어간다")
    }
}

/// 시드 하나에서 이어지는 SplitMix64 난수열.
///
/// 엔진은 이것을 키마다 새로 만들어 쓰고(`Rng`), 시뮬레이션 밖의 도구(맵 생성기)는
/// 시드 하나로 만든 것을 처음부터 끝까지 이어 쓴다. 같은 시드면 어느 기계에서나 같은
/// 수가 같은 순서로 나온다.
#[derive(Debug, Clone)]
pub struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    /// 시드에서 난수열을 시작한다.
    pub fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    /// 다음 64비트 값.
    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(GAMMA);
        mix64(self.state)
    }

    /// `0 ≤ 값 < n`에서 고르게 하나를 뽑는다. `n`은 0보다 커야 한다.
    ///
    /// 나머지 연산(`x % n`)은 작은 값 쪽으로 치우친다. 그래서 64비트 값에 `n`을 곱한
    /// 128비트 곱의 위쪽 64비트를 쓰고, 치우침을 만드는 아래쪽 값은 다시 뽑는다
    /// (Lemire의 방법). 옛 Go 엔진과 같은 값을 내려면 이 절차가 그대로여야 한다.
    pub fn below(&mut self, n: u64) -> u64 {
        assert!(n > 0, "뽑는 범위는 양수다");
        let (mut high, mut low) = wide_mul(self.next_u64(), n);
        if low < n {
            // 2^64를 n으로 나눈 나머지. 아래쪽 값이 이보다 작으면 치우친 구간이다.
            let threshold = n.wrapping_neg() % n;
            while low < threshold {
                (high, low) = wide_mul(self.next_u64(), n);
            }
        }
        high
    }
}

/// 두 64비트 수의 128비트 곱을 (위쪽 64비트, 아래쪽 64비트)로 나눠 돌려준다.
fn wide_mul(a: u64, b: u64) -> (u64, u64) {
    let product = u128::from(a) * u128::from(b);
    let high = u64::try_from(product >> 64).expect("128비트의 위쪽 절반은 u64에 들어간다");
    let low = u64::try_from(product & u128::from(u64::MAX)).expect("아래쪽 절반도 들어간다");
    (high, low)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_key_same_numbers() {
        let mut a = Rng::new(42, 7, Purpose::Combat, 3);
        let mut b = Rng::new(42, 7, Purpose::Combat, 3);
        for _ in 0..100 {
            assert_eq!(a.below(1000), b.below(1000));
        }
    }

    #[test]
    fn stays_below_the_bound() {
        let mut r = Rng::new(1, 2, Purpose::Reinforce, 9);
        for n in 1..500 {
            let v = r.below(n);
            assert!((0..n).contains(&v));
        }
    }

    #[test]
    fn wide_mul_splits_the_product() {
        assert_eq!(wide_mul(u64::MAX, 2), (1, u64::MAX - 1));
        assert_eq!(wide_mul(3, 5), (0, 15));
    }
}
