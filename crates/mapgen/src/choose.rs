//! 고르기: 무작위로 하나 뽑기, 섞기, 같은 값이면 먼저 나온 것을 고르는 최댓값.

use sim::SplitMix64;

/// `0..n`에서 하나를 고르게 뽑는다. `n`은 0보다 커야 한다.
pub(crate) fn pick(rng: &mut SplitMix64, n: usize) -> usize {
    let n = u64::try_from(n).expect("usize는 u64에 들어간다");
    usize::try_from(rng.below(n)).expect("n보다 작은 값은 usize에 들어간다")
}

/// 피셔-예이츠 섞기: 뒤에서부터 칸마다 앞쪽(자기 포함)의 한 칸과 바꾼다.
pub(crate) fn shuffle(rng: &mut SplitMix64, items: &mut [usize]) {
    for i in (1..items.len()).rev() {
        items.swap(i, pick(rng, i + 1));
    }
}

/// `items` 가운데 `key`가 가장 큰 것. 같으면 먼저 나온 것이다. 비어 있으면 `None`.
///
/// 표준의 `max_by_key`는 같으면 나중 것을 고른다. 이 생성기는 "같으면 번호가 작은 것"으로
/// 순서를 정해 두므로 직접 견준다.
pub(crate) fn first_max_by_key<K: Ord>(
    items: impl Iterator<Item = usize>,
    key: impl Fn(usize) -> K,
) -> Option<usize> {
    let mut best: Option<(usize, K)> = None;
    for item in items {
        let k = key(item);
        if best.as_ref().is_none_or(|(_, b)| k > *b) {
            best = Some((item, k));
        }
    }
    best.map(|(item, _)| item)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_of_equals() {
        assert_eq!(first_max_by_key([3, 1, 2].into_iter(), |_| 0), Some(3));
        assert_eq!(first_max_by_key([3, 1, 2].into_iter(), |x| x % 2), Some(3));
        assert_eq!(first_max_by_key([2, 1, 3].into_iter(), |x| x % 2), Some(1));
        assert_eq!(first_max_by_key([].into_iter(), |x| x), None);
    }

    #[test]
    fn shuffles_keep_the_items() {
        let mut rng = SplitMix64::new(5);
        let mut items: Vec<usize> = (0..20).collect();
        shuffle(&mut rng, &mut items);
        assert_ne!(items, (0..20).collect::<Vec<_>>());
        items.sort_unstable();
        assert_eq!(items, (0..20).collect::<Vec<_>>());
    }
}
