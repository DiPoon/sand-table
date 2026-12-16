//! 데이터 파일로 읽은 세계에서 틱 하나에 드는 시간. 옛 Go의 `BenchmarkStep/sample`,
//! 그리고 생성 맵의 틱(옛 Go의 `BenchmarkTickOnGeneratedMap`에서 뷰를 뺀 부분)과 같은
//! 준비로 잰다. 격자 세계와 해시, 스냅샷은 `sim` 크레이트의 벤치에 있다.
//!
//! 실행: `cargo bench -p data`

use std::hint::black_box;
use std::path::Path;
use std::time::{Duration, Instant};

use criterion::{Criterion, criterion_group, criterion_main};
use sim::testkit::Script;
use sim::{Build, Command, Engine, FactionId, Order, ProvinceId};

fn bench_scenario(c: &mut Criterion, scenario: &str) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let world = data::load(&dir, scenario).expect("커밋된 시나리오는 읽힌다");
    let mut warm_script = Script::new(&world, 7);
    let mut engine = Engine::new(world);
    let mut warm_state = engine.initial_state(42);
    for _ in 0..200 {
        let commands = warm_script.commands(&warm_state, 30);
        engine.step(&mut warm_state, &commands);
    }
    // 늘 201~400틱을 잰다. 이유는 sim의 benches/step.rs에 있다.
    let (mut state, mut script) = (warm_state.clone(), warm_script.clone());
    let mut ticks = 0;
    c.bench_function(&format!("step/{scenario}"), |b| {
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
    bench_scenario(c, "sample");
    bench_scenario(c, "generated");
}

/// 생성 지도에서 두 진영이 한꺼번에 많은 일을 시킨 뒤의 틱. 시설의 자리는 온 나라에 고르게 흩는다.
/// 받을 곳마다 닿는 허브가 달라 분배 계산이 가장 무거운 모양이다. 재고가 처음 그대로일 때와, 오래
/// 쌓였을 때 시작해 60틱을 재고 평균과 가장 긴 것을 찍는다.
fn many_works(_: &mut Criterion) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let world = data::load(&dir, "generated").expect("커밋된 시나리오는 읽힌다");
    for quiet in [0, 300] {
        for works in [0, 30, 50, 100, 200] {
            let mut engine = Engine::new(world.clone());
            let mut state = engine.initial_state(1);
            for _ in 0..quiet {
                engine.step(&mut state, &[]);
            }
            let mut commands = Vec::new();
            for side in 0..world.factions.len() {
                let faction = FactionId::from_index(side);
                let ours = (0..state.provinces.len()).map(ProvinceId::from_index);
                let ours: Vec<_> = ours
                    .filter(|&p| state.controller(p) == Some(faction))
                    .collect();
                let apart = (ours.len() / works.max(1)).max(1);
                let provinces: Vec<_> = ours.into_iter().step_by(apart).take(works).collect();
                if !provinces.is_empty() {
                    let order = Order::Build {
                        facility: Build::Factory,
                        provinces,
                        level: 10,
                    };
                    commands.push(Command { faction, order });
                }
            }
            let (mut total, mut longest) = (Duration::ZERO, Duration::ZERO);
            for tick in 0..60 {
                let orders = if tick == 0 { &commands[..] } else { &[] };
                let start = Instant::now();
                let result = engine.step(&mut state, orders);
                let took = start.elapsed();
                assert!(result.approximated.is_empty() && result.rejections.is_empty());
                total += took;
                longest = longest.max(took);
            }
            println!(
                "generated, {works:3} works each, after {quiet:3} quiet ticks: mean {:?}, longest {longest:?}",
                total / 60
            );
        }
    }
}

criterion_group!(benches, step, many_works);
criterion_main!(benches);
