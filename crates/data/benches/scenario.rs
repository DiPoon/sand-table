//! 데이터 파일로 읽은 세계에서 틱 하나에 드는 시간. Go의 `BenchmarkStep/sample`,
//! 그리고 생성 맵의 틱(Go의 `BenchmarkTickOnGeneratedMap`에서 뷰를 뺀 부분)과 같은
//! 준비로 잰다. 격자 세계와 해시, 스냅샷은 `sim` 크레이트의 벤치에 있다.
//!
//! 실행: `cargo bench -p data`

use std::hint::black_box;
use std::path::Path;
use std::time::{Duration, Instant};

use criterion::{Criterion, criterion_group, criterion_main};
use sim::Engine;
use sim::testkit::Script;

fn bench_scenario(c: &mut Criterion, scenario: &str) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let world = data::load(&dir, scenario).expect("커밋된 시나리오는 읽힌다");
    let mut script = Script::new(&world, 7);
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(42);
    for _ in 0..200 {
        let commands = script.commands(&state, 30);
        engine.step(&mut state, &commands);
    }
    c.bench_function(&format!("step/{scenario}"), |b| {
        b.iter_custom(|iterations| {
            let mut total = Duration::ZERO;
            for _ in 0..iterations {
                let commands = script.commands(&state, 5);
                let start = Instant::now();
                black_box(engine.step(&mut state, &commands));
                total += start.elapsed();
            }
            total
        });
    });
}

fn step(c: &mut Criterion) {
    bench_scenario(c, "sample");
    bench_scenario(c, "generated");
}

criterion_group!(benches, step);
criterion_main!(benches);
