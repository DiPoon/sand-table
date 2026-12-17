//! 뷰에 드는 시간(tick.md §8). 옛 Go의 `BenchmarkDelta`와 `BenchmarkTickOnGeneratedMap`에
//! 맞춘다.
//!
//! - `delta`: 1만 칸 격자를 100틱 돌린 뒤, 한 진영의 뷰를 만들고 직전 뷰와의 델타를 구한다.
//! - `tick_with_views/generated`: 생성 맵을 50틱 돌린 뒤, 틱 하나와 모든 진영의 뷰.
//!   러스트는 커밋된 `generated` 맵(러스트 생성기의 기본 맵)을 읽는다. 옛 Go의
//!   `BenchmarkTickOnGeneratedMap`은 옛 Go 생성기로 시드 1의 기본 맵을 그 자리에서 만들어
//!   쟀다. R4부터 두 맵은 다르지만 크기(프로빈스 1,300쯤, 사단 60)가 같아 자릿수를 견준다.
//!
//! 실행: `cargo bench -p view`

use std::hint::black_box;
use std::path::Path;

use criterion::{Criterion, criterion_group, criterion_main};
use sim::testkit::{Script, grid};
use sim::{Engine, FactionId};
use view::{Delta, View};

fn delta(c: &mut Criterion) {
    let world = grid(125, 80, 4, 1250);
    let mut script = Script::new(&world, 7);
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(42);
    for _ in 0..100 {
        let commands = script.commands(engine.world(), &state, 30);
        engine.step(&mut state, &commands);
    }
    let faction = FactionId::from_index(0);
    let previous = View::build(engine.world(), &state, faction);
    let result = engine.step(&mut state, &[]);
    c.bench_function("delta", |b| {
        b.iter(|| {
            let current = View::build(engine.world(), &state, faction);
            black_box(Delta::between(&previous, &current, &result.deaths))
        });
    });
}

fn tick_with_views(c: &mut Criterion) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let world = data::load(&dir, "generated").expect("커밋된 시나리오는 읽힌다");
    let factions: Vec<FactionId> = (0..world.factions.len())
        .map(FactionId::from_index)
        .collect();
    let mut script = Script::new(&world, 3);
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    for _ in 0..50 {
        let commands = script.commands(engine.world(), &state, 20);
        engine.step(&mut state, &commands);
    }
    // Go와 같게, 명령을 만드는 시간까지 재고 판을 되돌리지 않는다.
    c.bench_function("tick_with_views/generated", |b| {
        b.iter(|| {
            let commands = script.commands(engine.world(), &state, 20);
            let result = engine.step(&mut state, &commands);
            for &faction in &factions {
                let current = View::build(engine.world(), &state, faction);
                black_box(Delta::between(&current, &current, &result.deaths));
            }
        });
    });
}

criterion_group!(benches, delta, tick_with_views);
criterion_main!(benches);
