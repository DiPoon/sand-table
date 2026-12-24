//! 시나리오에 적힌 방침에서 판의 방침을 정하는 것(docs/opponents.md §1).

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

use std::collections::BTreeSet;
use std::path::Path;

use opponent::Policy::{self, Attack, AttackFrom, Defend};
use opponent::{Written, settle};

const FREE: [Written; 10] = [Written::Free; 10];
const SEEDS: u64 = 2000;

fn strikers(policies: &[Policy]) -> usize {
    policies.iter().filter(|&&p| p == Attack).count()
}

/// 시드 하나의 결과를 박아 둔다. 어느 기계에서나 같아야 하고, 이것이 바뀌면 하던 판을 이어 열었을 때 나라들의
/// 방침이 달라진다.
#[test]
fn a_seed_settles_the_same_everywhere() {
    let wakes = [430, 875, 470, 371, 600].map(AttackFrom);
    let expected = [&wakes[..], &[Attack; 5]].concat();
    assert_eq!(settle(&FREE, 42), expected);
}

/// 나라가 열이면 넷에서 일곱이 처음부터 치고, 나머지는 10일과 50일 사이에 깨어난다. 끝까지 지키기만 하는
/// 나라는 없다.
#[test]
fn some_strike_at_once_and_the_rest_wake() {
    let mut counts = BTreeSet::new();
    let mut wakes = BTreeSet::new();
    for seed in 0..SEEDS {
        let policies = settle(&FREE, seed);
        counts.insert(strikers(&policies));
        wakes.extend(policies.iter().filter_map(|p| match p {
            Attack => None,
            AttackFrom(tick) => Some(*tick),
            Defend => panic!("시드 {seed}: 끝까지 지키기만 하는 나라가 있다"),
        }));
    }
    assert_eq!(counts, BTreeSet::from([4, 5, 6, 7]));
    let (first, last) = (*wakes.first().unwrap(), *wakes.last().unwrap());
    assert!((240..=260).contains(&first), "{first}");
    assert!((1180..=1200).contains(&last), "{last}");
}

/// 번호가 작은 나라가 더 자주 치거나 더 일찍 깨어나지 않는다. 시드가 하나씩 오르는 판(다시 하기)에서 센다.
#[test]
fn no_number_is_favoured() {
    let all: Vec<_> = (0..SEEDS).map(|seed| settle(&FREE, seed)).collect();
    for index in 0..FREE.len() {
        // 넷에서 일곱이 고르게 나오면 평균은 열에 다섯 반이다.
        let struck = all.iter().filter(|p| p[index] == Attack).count();
        assert!((1000..=1200).contains(&struck), "{index}: {struck}");
        let waking = all.iter().filter_map(|p| match p[index] {
            AttackFrom(tick) => Some(tick),
            Attack | Defend => None,
        });
        let waking: Vec<_> = waking.collect();
        let mean = waking.iter().sum::<u64>() / u64::try_from(waking.len()).unwrap();
        assert!((680..=760).contains(&mean), "{index}: {mean}");
    }
    let different: BTreeSet<_> = all.iter().take(20).map(|p| format!("{p:?}")).collect();
    assert_eq!(different.len(), 20, "다시 한 판이 앞 판과 같다");
}

/// 정해 둔 나라는 어느 시드에서나 적힌 대로이고, 자유인 나라만 뽑는다.
#[test]
fn what_is_written_stays() {
    let fixed = [Defend, Attack, Attack, Defend].map(Written::Fixed);
    let mut mixed = vec![Written::Free; 5];
    mixed.extend(fixed);
    for seed in 0..SEEDS {
        assert_eq!(settle(&fixed, seed), [Defend, Attack, Attack, Defend]);
        let policies = settle(&mixed, seed);
        assert_eq!(policies[5..], [Defend, Attack, Attack, Defend]);
        assert!((2..=3).contains(&strikers(&policies[..5])), "{policies:?}");
    }
    assert_eq!(Written::default(), Written::Fixed(Attack));
    assert_eq!(settle(&[Written::Free], 1), [Attack]);
    assert_eq!(settle(&[], 1), []);
}

/// 저장소의 시나리오 가운데 자유로 둔 것은 유럽뿐이다. 나머지는 적지 않아 모두 치는 나라다: 첫 판 따라 하기가
/// 쳐들어오는 상대를 전제로 한다.
#[test]
fn only_europe_is_free() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let mut seen = 0;
    for file in std::fs::read_dir(data.join("scenarios")).unwrap() {
        let path = file.unwrap().path();
        let name = path.file_stem().unwrap().to_str().unwrap();
        let (_, policies) = data::load_with_policies(&data, name).unwrap();
        let want = match name {
            "europe" => data::Policy::Free,
            _ => data::Policy::Attack,
        };
        assert!(policies.iter().all(|&p| p == want), "{name}: {policies:?}");
        seen += 1;
    }
    assert!(seen > 1);
}
