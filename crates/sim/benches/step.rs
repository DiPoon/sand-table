//! 틱 하나와 해시, 스냅샷 인코딩에 드는 시간(tick.md §8). 옛 Go의 `BenchmarkStep`,
//! `BenchmarkHash`, `BenchmarkSnapshot`과 같은 세계와 같은 준비로 잰다.
//! 샘플 맵의 틱은 로더가 필요해서 `data` 크레이트의 벤치에 있다.
//!
//! 실행: `cargo bench -p sim`

use std::hint::black_box;
use std::time::{Duration, Instant};

use criterion::{Criterion, criterion_group, criterion_main};
use sim::testkit::{Script, grid};
use sim::{Encoder, Engine, State, World};

/// 시드 42, 스크립트 7로 200틱을 미리 돌려 이동과 전투가 있는 판을 만든 뒤, 틱마다
/// 사단의 5‰에 새 명령을 주며 `step`만 잰다. 명령을 만드는 시간은 재지 않는다.
///
/// 재는 구간은 늘 201~400틱이다. 200번마다 미리 돌린 상태로 되돌린다(되돌리는 시간은
/// 재지 않는다). 그대로 이어 가면 반복이 많을수록 사단이 줄어 틱이 싸지고, 반복 수가
/// 다른 옛 Go의 벤치와 비교할 수 없다. Go는 `-benchtime 200x`로 같은 구간을 쟀다
/// (docs/rust-guide.md §5).
fn bench_step(c: &mut Criterion, name: &str, world: World) {
    let mut warm_script = Script::new(&world, 7);
    let mut engine = Engine::new(world);
    let mut warm_state = engine.initial_state(42);
    for _ in 0..200 {
        let commands = warm_script.commands(&warm_state, 30);
        engine.step(&mut warm_state, &commands);
    }
    let (mut state, mut script) = (warm_state.clone(), warm_script.clone());
    let mut ticks = 0;
    c.bench_function(name, |b| {
        // `iter_custom`은 잴 반복 횟수를 받고 걸린 시간을 돌려받는다. 명령을 만드는 부분과
        // 되돌리는 부분을 재는 시간에서 빼려고 직접 잰다.
        b.iter_custom(|iterations| {
            let mut total = Duration::ZERO;
            for _ in 0..iterations {
                if ticks == 200 {
                    (state, script, ticks) = (warm_state.clone(), warm_script.clone(), 0);
                }
                let commands = script.commands(&state, 5);
                let start = Instant::now();
                black_box(engine.step(&mut state, &commands));
                total += start.elapsed();
                ticks += 1;
            }
            total
        });
    });
}

fn step(c: &mut Criterion) {
    bench_step(c, "step/1k", grid(40, 25, 4, 125));
    bench_step(c, "step/10k", grid(125, 80, 4, 1250));
}

/// 해시와 스냅샷을 잴 상태: 1만 칸 격자를 100틱 돌린 것.
fn bench_state() -> State {
    let world = grid(125, 80, 4, 1250);
    let mut script = Script::new(&world, 7);
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(42);
    for _ in 0..100 {
        let commands = script.commands(&state, 30);
        engine.step(&mut state, &commands);
    }
    state
}

fn hash_and_snapshot(c: &mut Criterion) {
    let state = bench_state();
    c.bench_function("hash", |b| b.iter(|| black_box(&state).hash()));
    // 스냅샷은 버퍼를 다시 쓰며 인코딩만 한다(옛 Go의 `AppendState(buf[:0], s)`).
    let mut buffer = Vec::new();
    c.bench_function("snapshot", |b| {
        b.iter(|| {
            buffer.clear();
            let mut encoder = Encoder::with_buffer(std::mem::take(&mut buffer));
            black_box(&state).encode(&mut encoder);
            buffer = encoder.into_bytes();
        });
    });
}

criterion_group!(benches, step, hash_and_snapshot);
criterion_main!(benches);
