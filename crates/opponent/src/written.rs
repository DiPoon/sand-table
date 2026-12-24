//! 시나리오에 적힌 방침에서 이 판의 방침을 정한다(docs/opponents.md §1).
//!
//! 정한 것을 저장하지 않고 필요할 때마다 다시 정한다. 판의 시드만 쓰므로, 서버를 껐다 켜도 끝난 판을 다시
//! 돌려도 같은 것이 나온다. 시드는 로그와 상태에 이미 있다.

use alloc::vec::Vec;

use crate::{Policy, tuning};

/// 시나리오가 나라 하나의 방침을 어떻게 적었는가.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Written {
    /// 정해 두었다. 어느 판에서나 이대로다.
    Fixed(Policy),
    /// 자유: 판마다 정한다.
    Free,
}

impl Default for Written {
    /// 적지 않은 나라는 치는 나라다.
    fn default() -> Self {
        Self::Fixed(Policy::default())
    }
}

/// 나라마다의 방침. 순서는 나라의 번호 순이다.
///
/// 정해 둔 나라는 그대로다. 자유인 나라는 판의 시드로 뽑아 일부는 처음부터 치고, 나머지는 저마다 다른 때에
/// 깨어나 친다. 사람이 앉은 나라도 함께 넣어야 한다. 그래야 누가 어디에 앉든 나머지 나라의 방침이 같다.
pub fn settle(written: &[Written], seed: u64) -> Vec<Policy> {
    // 나라마다 시드에서 나온 제비를 하나씩 주고, 제비가 작은 쪽부터 치는 나라로 삼는다. 그래서 번호가 작다고
    // 더 자주 뽑히지 않는다.
    let free = (0..written.len()).filter(|&i| written[i] == Written::Free);
    let mut lots: Vec<(u64, usize)> = free.map(|i| (lot(seed, Draw::Order, i), i)).collect();
    lots.sort_unstable();

    let least = (lots.len() * tuning::STRIKERS_LEAST).div_ceil(1000);
    let most = (lots.len() * tuning::STRIKERS_MOST / 1000).max(least);
    let strikers = least + below(lot(seed, Draw::Strikers, 0), most - least + 1);

    let mut policies: Vec<Policy> = written
        .iter()
        .map(|w| match w {
            Written::Fixed(policy) => *policy,
            Written::Free => Policy::Attack,
        })
        .collect();
    for &(_, index) in &lots[strikers..] {
        let ticks = tuning::WAKE_LAST - tuning::WAKE_FIRST + 1;
        let wakes = tuning::WAKE_FIRST + lot(seed, Draw::Wake, index) % ticks;
        policies[index] = Policy::AttackFrom(wakes);
    }
    policies
}

/// 무엇을 뽑는가. 용도가 다르면 같은 나라라도 다른 수를 받는다.
#[derive(Clone, Copy)]
enum Draw {
    /// 처음부터 치는 나라로 삼는 차례.
    Order,
    /// 처음부터 치는 나라의 수.
    Strikers,
    /// 깨어나는 틱.
    Wake,
}

/// `(시드, 용도, 나라의 번호)`에서 나온 수 하나.
///
/// 전투의 난수(`sim`의 `rng.rs`)처럼 SplitMix64의 섞는 함수를 쓰지만 줄기는 따로다. 여기서 몇 번을 뽑든 전투의
/// 굴림은 그대로다.
fn lot(seed: u64, draw: Draw, index: usize) -> u64 {
    /// 글자 "policies"의 바이트. 전투의 난수와 다른 자리에서 시작하게 한다.
    const START: u64 = 0x706F_6C69_6369_6573;
    let draw: u64 = match draw {
        Draw::Order => 1,
        Draw::Strikers => 2,
        Draw::Wake => 3,
    };
    let index = u64::try_from(index).expect("나라는 200개까지다");
    mix64(mix64(seed ^ START) ^ (draw << 32 | index))
}

/// SplitMix64의 섞는 함수. 곱셈이 64비트에서 감기는(wrap) 것은 알고리즘의 일부다.
fn mix64(z: u64) -> u64 {
    let z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    let z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// `lot`을 `0 ≤ 값 < n`으로 줄인다.
fn below(lot: u64, n: usize) -> usize {
    let n = u64::try_from(n).expect("나라는 200개까지다");
    usize::try_from(lot % n).expect("나라의 수보다 작다")
}
