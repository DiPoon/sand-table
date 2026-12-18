//! 틱 하나와 해시, 스냅샷 인코딩에 드는 시간(tick.md §8). 옛 Go의 `BenchmarkStep`,
//! `BenchmarkHash`, `BenchmarkSnapshot`과 같은 세계와 같은 준비로 잰다.
//! 샘플 맵의 틱은 로더가 필요해서 `data` 크레이트의 벤치에 있다.
//!
//! 실행: `cargo bench -p sim`

use std::hint::black_box;
use std::time::{Duration, Instant};

use criterion::{Criterion, criterion_group, criterion_main};
use sim::testkit::{Script, grid};
use sim::{
    Build, Command, Encoder, Engine, FactionId, MAX_PATH, Order, PRODUCT, ProvinceId, State, World,
};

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
        let commands = warm_script.commands(engine.world(), &warm_state, 30);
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
    bench_step(c, "step/1k", grid(40, 25, 4, 125));
    bench_step(c, "step/10k", grid(125, 80, 4, 1250));
}

/// 칸 목록의 이동 하나를 검증하는 시간. 길이의 상한([`MAX_PATH`])까지 채운 길이다.
fn march(c: &mut Criterion) {
    let world = grid(40, 25, 4, 125);
    let mut engine = Engine::new(world);
    let state = engine.initial_state(42);
    let here = state.divisions[0].location;
    let next = engine.world().province(here).edges[0].to;
    let command = Command {
        faction: state.divisions[0].faction,
        order: Order::March {
            division: state.divisions[0].id,
            path: [next, here].repeat(MAX_PATH / 2),
            afresh: false,
        },
    };
    assert_eq!(engine.validate(&state, &command), Ok(()));
    c.bench_function("validate/march", |b| {
        b.iter(|| black_box(engine.validate(&state, &command)))
    });
}

/// 큰 전투가 끝난 뒤: 1천 칸, 진영 둘, 진영마다 사단 150개가 모두 병력의 절반을 잃었고, 허브에는
/// 재고가 가득하다. 받을 곳이 가장 많은 경제 단계다. 틱마다 같은 상태로 되돌려, 틱 전체의
/// 평균과 가장 긴 것을 찍는다.
fn mass_recovery(c: &mut Criterion) {
    let mut world = grid(40, 25, 2, 150);
    world.initial_stock = 1000;
    let mut engine = Engine::new(world);
    let mut hurt = engine.initial_state(42);
    for d in &mut hurt.divisions {
        d.strength /= 2;
    }
    let (mut total, mut longest) = (Duration::ZERO, Duration::ZERO);
    for _ in 0..200 {
        let mut state = hurt.clone();
        let start = Instant::now();
        black_box(engine.step(&mut state, &[]));
        let took = start.elapsed();
        total += took;
        longest = longest.max(took);
    }
    println!(
        "mass-recovery/1k: mean {:?}, longest {longest:?}",
        total / 200
    );
    c.bench_function("step/mass-recovery-1k", |b| {
        b.iter_custom(|iterations| {
            let mut total = Duration::ZERO;
            for _ in 0..iterations {
                let mut state = hurt.clone();
                let start = Instant::now();
                black_box(engine.step(&mut state, &[]));
                total += start.elapsed();
            }
            total
        });
    });
}

/// [`mass_recovery`]의 판에서 진영마다 일을 한도(200)까지 벌인 것. 받을 곳의 수가
/// 가장 클 때다.
fn mass_works(c: &mut Criterion) {
    const WORKS: usize = 200;
    let mut world = grid(40, 25, 2, 150);
    world.initial_stock = 1000;
    let mut engine = Engine::new(world);
    let mut busy = engine.initial_state(42);
    let commands: Vec<_> = (0..2)
        .map(|side| {
            let faction = FactionId::from_index(side);
            let ours = (0..busy.provinces.len()).map(ProvinceId::from_index);
            let ours = ours.filter(|p| busy.provinces[p.index()].controller == Some(faction));
            let order = Order::Build {
                facility: Build::Factory,
                provinces: ours.take(WORKS).collect(),
                level: 5,
            };
            Command { faction, order }
        })
        .collect();
    engine.step(&mut busy, &commands);
    for f in &busy.factions {
        assert_eq!(f.works.len(), WORKS);
    }
    for d in &mut busy.divisions {
        d.strength /= 2;
    }
    let (mut total, mut longest) = (Duration::ZERO, Duration::ZERO);
    for _ in 0..200 {
        let mut state = busy.clone();
        let start = Instant::now();
        black_box(engine.step(&mut state, &[]));
        let took = start.elapsed();
        total += took;
        longest = longest.max(took);
    }
    println!("mass-works/1k: mean {:?}, longest {longest:?}", total / 200);
    c.bench_function("step/mass-works-1k", |b| {
        b.iter_batched(
            || busy.clone(),
            |mut state| {
                engine.step(&mut state, &[]);
                state
            },
            criterion::BatchSize::SmallInput,
        );
    });
}

/// 한 나라가 한 틱의 한도(방이 받아 두는 256개) 안에서 낼 수 있는 가장 나쁜 명령 묶음들. 보내기와 일이 한도까지
/// 걸린 판에서, 접수([`Engine::plan`])와 틱을 저마다 잰다. 둘 다 1ms 안이어야 한다: 막을 것은 명령의 수이고, 명령
/// 하나의 비용은 적힌 길이에만 비례한다.
fn floods(c: &mut Criterion) {
    const MOST: u32 = 256;
    let mut world = grid(40, 25, 2, 150);
    world.initial_stock = 1000;
    world.provinces[0].hub = 1;
    let (most, works) = (world.rules.economy.max_sends, 200_u32);
    let us = FactionId::from_index(0);
    let ours = |p: usize| ProvinceId::from_index(p / 20 * 40 + p % 20);
    // 왼쪽 절반을 뱀처럼 훑는, 한도까지 긴 길.
    let long = |nth: usize| -> Vec<ProvinceId> {
        let snake = (0..500).map(|p| match p / 20 % 2 {
            0 => ours(p),
            _ => ours(p / 20 * 20 + 19 - p % 20),
        });
        snake.skip(nth % 300).take(128).collect()
    };
    let send = |nth: u32| Order::Send {
        path: long(usize::try_from(nth).expect("작은 수")),
        amount: PRODUCT,
    };
    let mut engine = Engine::new(world);
    let mut busy = engine.initial_state(42);
    let command = |order| Command { faction: us, order };
    let begin = |engine: &mut Engine, state: &mut State, orders: Vec<Order>| {
        let commands: Vec<_> = orders.into_iter().map(command).collect();
        assert_eq!(engine.step(state, &commands).rejections, []);
    };
    let build = Order::Build {
        facility: Build::Factory,
        provinces: (0..200).map(ours).collect(),
        level: 5,
    };
    begin(&mut engine, &mut busy, vec![build]);
    begin(&mut engine, &mut busy, (0..500).map(send).collect());
    assert_eq!(busy.sends[0].list.len(), most);
    assert_eq!(busy.factions[0].works.len(), 200);

    // 진짜 번호 하나에, 없는 번호를 한도까지.
    let among = |real: u32, all: u32| -> Vec<u32> {
        let unknown = 1_000_000..1_000_000 + all - 1;
        [real].into_iter().chain(unknown).collect()
    };
    let sends = |ids: Vec<u32>| ids.into_iter().map(sim::SendId).collect::<Vec<_>>();
    let jobs = |ids: Vec<u32>| ids.into_iter().map(sim::WorkId).collect::<Vec<_>>();
    let cancel = |n: u32| Order::CancelSends {
        sends: sends(among(n, 500)),
    };
    let pause = |n: u32| Order::PauseWorks {
        works: jobs(among(n % works + 1, 200)),
        paused: n.is_multiple_of(2),
    };
    let floods: Vec<(&str, Vec<Order>)> = vec![
        (
            "cancel-and-send",
            (0..MOST)
                .map(|n| {
                    if n.is_multiple_of(2) {
                        cancel(n / 2 + 1)
                    } else {
                        send(n)
                    }
                })
                .collect(),
        ),
        (
            "cancel-unknown",
            (0..MOST)
                .map(|_| Order::CancelSends {
                    sends: sends((1_000_000..1_000_500).collect()),
                })
                .collect(),
        ),
        (
            "cancel-the-same",
            (0..MOST)
                .map(|_| Order::CancelSends {
                    sends: sends(vec![499; 500]),
                })
                .collect(),
        ),
        ("pause-works", (0..MOST).map(pause).collect()),
        (
            "cancel-works",
            (0..MOST)
                .map(|n| Order::CancelWorks {
                    works: jobs(among(n + 1, 200)),
                })
                .collect(),
        ),
    ];
    for (name, orders) in floods {
        let commands: Vec<_> = orders.into_iter().map(command).collect();
        c.bench_function(&format!("flood/{name}/accept"), |b| {
            b.iter(|| {
                let mut planned = sim::Planned::default();
                for command in &commands {
                    let _ = black_box(engine.plan(&busy, command, &mut planned));
                }
            });
        });
        c.bench_function(&format!("flood/{name}/tick"), |b| {
            b.iter_batched(
                || busy.clone(),
                |mut state| {
                    engine.step(&mut state, &commands);
                    state
                },
                criterion::BatchSize::SmallInput,
            );
        });
    }
}

/// 보내기가 한도까지 걸린 판: 1천 칸, 진영 둘, 진영마다 긴 길의 보내기 500개(`max_sends`). 모두
/// 멈추지 않고 옮긴다.
fn mass_sends(c: &mut Criterion) {
    let mut world = grid(40, 25, 2, 150);
    world.initial_stock = 1000;
    world.rules.economy.road_capacity = 1_000_000 * PRODUCT;
    world.rules.economy.rail_capacity.fill(1_000_000 * PRODUCT);
    let most = world.rules.economy.max_sends;
    let mut engine = Engine::new(world);
    let mut busy = engine.initial_state(42);
    let mut commands = Vec::new();
    for side in 0..2 {
        let from = side * 20;
        for n in 0..most {
            // 띠의 왼쪽 위에서 오른쪽으로 갔다가 아래로. 스무 칸에서 마흔 칸이다.
            let row = n % 24 + 1;
            let across = (from..from + 20).map(ProvinceId::from_index);
            let down = (1..=row).map(|y| ProvinceId::from_index(y * 40 + from + 19));
            let order = Order::Send {
                path: across.chain(down).collect(),
                amount: 1000 * PRODUCT,
            };
            let faction = FactionId::from_index(side);
            commands.push(Command { faction, order });
        }
    }
    assert_eq!(engine.step(&mut busy, &commands).rejections, []);
    for (at, province) in busy.provinces.iter_mut().enumerate() {
        // 한 틱에 1씩 더 들어와도 넘치지 않는 자리와, 내보낼 재고.
        province.stock = if at % 20 == 0 { 400 * PRODUCT } else { 0 };
    }
    for send in busy.sends.iter_mut().flat_map(|s| &mut s.list) {
        send.left = PRODUCT / 2;
    }
    c.bench_function("step/mass-sends-1k", |b| {
        b.iter_batched(
            || busy.clone(),
            |mut state| {
                engine.step(&mut state, &[]);
                state
            },
            criterion::BatchSize::SmallInput,
        );
    });
}

/// 해시와 스냅샷을 잴 상태: 1만 칸 격자를 100틱 돌린 것.
fn bench_state() -> State {
    let world = grid(125, 80, 4, 1250);
    let mut script = Script::new(&world, 7);
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(42);
    for _ in 0..100 {
        let commands = script.commands(engine.world(), &state, 30);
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

criterion_group!(
    benches,
    step,
    march,
    mass_recovery,
    mass_works,
    mass_sends,
    floods,
    hash_and_snapshot
);
criterion_main!(benches);
