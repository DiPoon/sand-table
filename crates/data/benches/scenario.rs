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
use sim::{Build, Command, Engine, FactionId, Order, ProvinceId, ProvinceState, State, World};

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

/// 두 진영이 한꺼번에 시키는 일의 모양.
#[derive(Debug, Clone, Copy)]
enum Shape {
    /// 온 나라에 고르게 흩은 생산 시설. 사람이 할 만한 모양이다.
    Spread,
    /// 번호 순으로 처음부터: 서로 붙어 있다. 같은 허브들을 다투어 풀이가 가장 무겁다.
    Factories,
    Hubs,
    /// 철도. 받는 끝이 둘이라 닿는 허브가 더 많다.
    Rails,
}

/// 생성 지도에서 두 진영이 한꺼번에 많은 일을 시킨 뒤의 틱. 재고가 처음 그대로일 때와, 오래 쌓였을
/// 때 시작해 60틱을 재고 평균과 가장 긴 것을 찍는다. 대체 답을 쓰면 실패한다.
fn many_works(_: &mut Criterion) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let world = data::load(&dir, "generated").expect("커밋된 시나리오는 읽힌다");
    let cases = [
        (Shape::Spread, 0),
        (Shape::Spread, 30),
        (Shape::Spread, 100),
        (Shape::Factories, 200),
        (Shape::Hubs, 200),
        (Shape::Rails, 200),
    ];
    for quiet in [0, 300] {
        for (shape, works) in cases {
            let mut engine = Engine::new(world.clone());
            let mut state = engine.initial_state(1);
            for _ in 0..quiet {
                engine.step(&mut state, &[]);
            }
            let commands: Vec<_> = (0..world.factions.len())
                .flat_map(|side| orders(&world, &state, FactionId::from_index(side), shape, works))
                .collect();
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
                "generated, {shape:?} {works:3} each, after {quiet:3} quiet ticks: mean {:?}, longest {longest:?}",
                total / 60
            );
        }
    }
}

/// 진영 하나가 일 `works`개를 시키는 명령들.
fn orders(
    world: &World,
    state: &State,
    faction: FactionId,
    shape: Shape,
    works: usize,
) -> Vec<Command> {
    let ours = |p: ProvinceId| state.controller(p) == Some(faction);
    let provinces = (0..state.provinces.len()).map(ProvinceId::from_index);
    let provinces: Vec<_> = provinces.filter(|&p| ours(p)).collect();
    let build = |facility, provinces, level| Order::Build {
        facility,
        provinces,
        level,
    };
    let below = |level: u8, of: fn(&ProvinceState) -> u8| {
        let open = provinces.iter().copied();
        open.filter(move |p| of(&state.provinces[p.index()]) < level)
            .take(works)
            .collect::<Vec<_>>()
    };
    let orders = match shape {
        _ if works == 0 => Vec::new(),
        Shape::Spread => {
            let apart = (provinces.len() / works).max(1);
            let sites = provinces.iter().copied().step_by(apart).take(works);
            vec![build(Build::Factory, sites.collect(), 10)]
        }
        Shape::Factories => vec![build(Build::Factory, below(10, |p| p.factory), 10)],
        Shape::Hubs => vec![build(Build::Hub, below(5, |p| p.hub), 5)],
        Shape::Rails => {
            let edges = provinces.iter().flat_map(|&a| {
                let next = world.province(a).edges.iter().map(move |e| (a, e.to));
                next.filter(|&(a, b)| a < b && ours(b) && world.passable(b))
            });
            let edges = edges.take(works);
            let route = |(a, b)| Order::BuildRail {
                route: vec![a, b],
                level: 5,
            };
            edges.map(route).collect()
        }
    };
    let command = |order| Command { faction, order };
    orders.into_iter().map(command).collect()
}

criterion_group!(benches, step, many_works);
criterion_main!(benches);
