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
use sim::{
    Build, Claimant, Command, Engine, FactionId, Order, ProvinceId, State, UnitTypeId, World,
};

// 사람 없이 두는 방침은 예제와 함께 쓴다.
#[path = "../examples/bots/mod.rs"]
#[allow(dead_code)]
mod bots;
use bots::{Plan, Policy};

fn bench_scenario(c: &mut Criterion, scenario: &str) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let world = data::load(&dir, scenario).expect("커밋된 시나리오는 읽힌다");
    let mut warm_script = Script::new(&world, 7);
    let mut engine = Engine::new(world);
    let mut warm_state = engine.initial_state(42);
    for _ in 0..200 {
        let commands = warm_script.commands(engine.world(), &warm_state, 30);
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
                let commands = script.commands(engine.world(), &state, 5);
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

/// 대칭 지도의 한 판(1,200틱)을 처음부터 끝까지: 양쪽이 모두 공격하며 남는 것으로 짓고 만든다.
/// 평균과 가장 긴 틱을 찍는다.
fn whole_match(_: &mut Criterion) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let world = data::load(&dir, "duel").expect("커밋된 시나리오는 읽힌다");
    let mut engine = Engine::new(world.clone());
    let (mut total, mut longest, mut ticks) = (Duration::ZERO, Duration::ZERO, 0);
    for seed in 1..=4 {
        let mut state = engine.initial_state(seed);
        let factions = [0, 1].map(FactionId::from_index);
        let mut corps = factions.map(|f| bots::Corps::new(&world, f));
        while !state.is_over(&world) {
            let mut commands = Vec::new();
            for (faction, corps) in factions.into_iter().zip(&mut corps) {
                let policy = if state.tick < 600 {
                    Policy::Build
                } else {
                    Policy::Raise
                };
                commands.extend(corps.orders(&world, &state, Plan::Attack, false));
                commands.extend(bots::spend(&world, &state, faction, policy));
            }
            let start = Instant::now();
            engine.step(&mut state, &commands);
            let took = start.elapsed();
            total += took;
            longest = longest.max(took);
            ticks += 1;
        }
    }
    println!(
        "duel, whole matches: mean {:?}, longest tick {longest:?}",
        total / ticks
    );
}

/// 두 진영이 한꺼번에 시키는 일의 모양.
#[derive(Debug, Clone, Copy)]
enum Shape {
    Factories,
    Hubs,
    Rails,
    Divisions,
}

/// 생성 지도에서 두 진영이 한꺼번에 많은 일을 시킨 뒤의 60틱. 일의 종류, 모인 자리와 흩은 자리, 자동의
/// 차례와 일을 사단보다 앞세운 차례, 다친 사단, 처음 재고와 300틱 쌓인 재고를 모두 섞어 64판을 돌리고,
/// 평균이 가장 무거운 판과 가장 긴 틱을 찍는다. 플레이어가 허브를 늘린 판도 잰다: 닿는 허브가 많을수록
/// 분배 계산이 무겁다. 대체 답을 쓰면 실패한다.
fn many_works(_: &mut Criterion) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let world = data::load(&dir, "generated").expect("커밋된 시나리오는 읽힌다");
    for (works, new_hubs) in [
        (0, 0),
        (30, 0),
        (100, 0),
        (200, 0),
        (0, 40),
        (200, 40),
        (200, 120),
    ] {
        let (mut sum, mut games) = (Duration::ZERO, 0);
        let mut heaviest = (Duration::ZERO, String::new());
        let mut longest = heaviest.clone();
        for quiet in [0, 300] {
            let start = grown(&world, new_hubs, quiet);
            for shape in [
                Shape::Factories,
                Shape::Hubs,
                Shape::Rails,
                Shape::Divisions,
            ] {
                for variant in 0..8 {
                    let (spread, first, hurt) = (variant & 1 > 0, variant & 2 > 0, variant & 4 > 0);
                    let mut state = start.clone();
                    if hurt {
                        state.divisions.iter_mut().for_each(|d| d.strength /= 2);
                    }
                    let commands: Vec<_> = (0..world.factions.len())
                        .map(FactionId::from_index)
                        .flat_map(|f| orders(&world, &state, f, shape, works, spread, first))
                        .collect();
                    let (mean, most) = play(&world, &mut state, &commands);
                    let name = format!(
                        "{shape:?}, spread {spread}, first {first}, hurt {hurt}, quiet {quiet}"
                    );
                    sum += mean;
                    games += 1;
                    if mean > heaviest.0 {
                        heaviest = (mean, name.clone());
                    }
                    if most > longest.0 {
                        longest = (most, name);
                    }
                }
            }
        }
        println!(
            "generated, {works:3} works each, {new_hubs:2} more hubs: mean {:?}\n  heaviest game {:?} ({})\n  longest tick {:?} ({})",
            sum / games,
            heaviest.0,
            heaviest.1,
            longest.0,
            longest.1
        );
    }
}

/// 60틱을 돌린 평균과 가장 긴 틱.
fn play(world: &World, state: &mut State, commands: &[Command]) -> (Duration, Duration) {
    let mut engine = Engine::new(world.clone());
    let (mut total, mut longest) = (Duration::ZERO, Duration::ZERO);
    for tick in 0..60 {
        let orders = if tick == 0 { commands } else { &[] };
        let start = Instant::now();
        let result = engine.step(state, orders);
        let took = start.elapsed();
        assert!(result.approximated.is_empty(), "대체 답을 썼다");
        assert!(result.rejections.is_empty(), "{:?}", result.rejections);
        total += took;
        longest = longest.max(took);
    }
    (total / 60, longest)
}

/// 진영마다 레벨 1의 허브를 `hubs`개 고르게 더 놓고 `quiet`틱을 조용히 보낸 판.
fn grown(world: &World, hubs: usize, quiet: usize) -> State {
    let mut engine = Engine::new(world.clone());
    let mut state = engine.initial_state(1);
    for side in (0..world.factions.len()).map(FactionId::from_index) {
        let mut bare = own(&state, side);
        bare.retain(|p| state.provinces[p.index()].hub == 0);
        for at in pick(&bare, hubs, true) {
            state.provinces[at.index()].hub = 1;
        }
    }
    for _ in 0..quiet {
        engine.step(&mut state, &[]);
    }
    state
}

fn own(state: &State, faction: FactionId) -> Vec<ProvinceId> {
    let provinces = (0..state.provinces.len()).map(ProvinceId::from_index);
    provinces
        .filter(|&p| state.controller(p) == Some(faction))
        .collect()
}

/// `count`개를 앞에서부터(번호가 이어진 칸은 서로 붙어 있다), 또는 고르게 흩어 고른다.
fn pick<T: Clone>(from: &[T], count: usize, spread: bool) -> Vec<T> {
    let count = count.min(from.len());
    let place = |k: usize| if spread { k * from.len() / count } else { k };
    (0..count).map(|k| from[place(k)].clone()).collect()
}

/// 진영 하나가 일 `works`개를 시키는 명령들.
fn orders(
    world: &World,
    state: &State,
    faction: FactionId,
    shape: Shape,
    works: usize,
    spread: bool,
    first: bool,
) -> Vec<Command> {
    let ours = own(state, faction);
    let level = |p: &ProvinceId| {
        let p = &state.provinces[p.index()];
        (p.factory, p.hub)
    };
    let build = |facility, open: Vec<ProvinceId>, level| {
        let provinces = pick(&open, works, spread);
        vec![Order::Build {
            facility,
            provinces,
            level,
        }]
    };
    let mut orders = match shape {
        _ if works == 0 => Vec::new(),
        Shape::Factories => {
            let most = world.rules.economy.factory_build.cost.len();
            let open = ours.iter().copied();
            let open = open.filter(|p| usize::from(level(p).0) < most);
            build(
                Build::Factory,
                open.collect(),
                u8::try_from(most).expect("작은 수"),
            )
        }
        Shape::Hubs => {
            let open = ours.iter().copied().filter(|p| level(p).1 < 5);
            build(Build::Hub, open.collect(), 5)
        }
        Shape::Rails => {
            let edges = ours.iter().flat_map(|&a| {
                let next = world.province(a).edges.iter().map(move |e| (a, e.to));
                next.filter(|&(a, b)| {
                    a < b && state.controller(b) == Some(faction) && world.passable(b)
                })
            });
            let lay = |(a, b)| Order::BuildRail {
                route: vec![a, b],
                level: 5,
            };
            let edges: Vec<_> = edges.collect();
            pick(&edges, works, spread).into_iter().map(lay).collect()
        }
        Shape::Divisions => {
            let hubs: Vec<_> = ours.iter().copied().filter(|p| level(p).1 > 0).collect();
            let raise = |k: usize| Order::Raise {
                at: hubs[if spread { k % hubs.len() } else { k / 20 }],
                unit_type: UnitTypeId(0),
                army: None,
                count: 1,
            };
            (0..works).map(raise).collect()
        }
    };
    if first {
        for who in [
            Claimant::Raising,
            Claimant::Hubs,
            Claimant::Rails,
            Claimant::Factories,
        ] {
            orders.push(Order::Prioritize {
                who,
                before: Some(Claimant::Fighting),
            });
        }
    }
    let command = |order| Command { faction, order };
    orders.into_iter().map(command).collect()
}

criterion_group!(benches, step, whole_match, many_works);
criterion_main!(benches);
