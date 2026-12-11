//! 맵 하나를 만드는 시간(파일로 쓰지는 않는다).
//!
//! - `generate/default`: 기본 맵(시드 1, 육지 800, 진영 2, 간격 40km).
//! - `generate/land-20000`: 생성기가 받는 가장 큰 맵(육지 20,000).

use std::path::Path;

use criterion::{Criterion, criterion_group, criterion_main};
use mapgen::{MAX_LAND, Options, Rules, generate};

fn bench_generate(c: &mut Criterion) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let rules = Rules::read(&dir).expect("커밋된 규칙은 읽힌다");
    let default = Options::default();
    c.bench_function("generate/default", |b| {
        b.iter(|| generate(&default, &rules).expect("기본 맵은 만들어진다"));
    });
    let largest = Options {
        land: MAX_LAND,
        ..Options::default()
    };
    let mut group = c.benchmark_group("generate");
    group.sample_size(10);
    group.bench_function("land-20000", |b| {
        b.iter(|| generate(&largest, &rules).expect("가장 큰 맵도 만들어진다"));
    });
    group.finish();
}

criterion_group!(benches, bench_generate);
criterion_main!(benches);
