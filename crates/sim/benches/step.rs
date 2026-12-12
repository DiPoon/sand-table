//! 틱 하나와 해시, 스냅샷 인코딩에 드는 시간(tick.md §8). 옛 Go의 `BenchmarkStep`,
//! `BenchmarkHash`, `BenchmarkSnapshot`과 같은 세계와 같은 준비로 잰다.
//! 샘플 맵의 틱은 로더가 필요해서 `data` 크레이트의 벤치에 있다.
//!
//! 실행: `cargo bench -p sim`

use std::hint::black_box;
use std::time::{Duration, Instant};

use criterion::{Criterion, criterion_group, criterion_main};
use sim::testkit::{Script, add_army, grid};
use sim::{
    ArmyId, Command, Encoder, Engine, FactionId, FrontKind, Order, ProvinceId, State, Task, World,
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

/// 작전 계층의 벤치(docs/operations-plan.md §7): 프로빈스 1,000개(40 × 25 격자)에 사단 300개를
/// 군 15개(진영 셋 × 다섯)로 묶고, 모든 군이 공세 중인 판.
///
/// 진영은 세로 띠 셋이다(x 0~13, 14~26, 27~39). 군마다 오른쪽 이웃 진영과의 국경 다섯 칸을 전선으로
/// 맡고 마지막 진영만 왼쪽을 향한다. 틱 1에 각 군단이 국경 너머 5 × 4칸의 점령을 시작한다.
fn operations_world() -> (World, Vec<Command>) {
    let mut world = grid(40, 25, 3, 100);
    let mut commands = Vec::new();
    // (진영, 전선의 열, 목표의 마지막 열)
    let fronts = [(0, 13, 17), (1, 26, 30), (2, 27, 23)];
    for (f, front_x, target_x) in fronts {
        for k in 0..5 {
            let army = add_army(&mut world, f, "Army");
            let rows = (k * 5)..(k * 5 + 5);
            let column = |x: usize| -> Vec<ProvinceId> {
                rows.clone()
                    .map(|y| ProvinceId::from_index(y * 40 + x))
                    .collect()
            };
            let faction = FactionId::from_index(f);
            let order = |order| Command { faction, order };
            commands.push(order(Order::Queue {
                army,
                task: Task::Front {
                    kind: FrontKind::Tracking,
                    provinces: column(front_x),
                },
            }));
            let columns = front_x.min(target_x)..=front_x.max(target_x);
            let cells = columns.filter(|&x| x != front_x).flat_map(column).collect();
            commands.push(order(Order::Queue {
                army,
                task: Task::Occupy(cells),
            }));
            commands.push(order(Order::Start { army }));
        }
    }
    // 진영마다 사단 100개를 번호 순으로 20개씩 다섯 군에.
    let mut seen = [0usize; 3];
    for d in &mut world.initial_divisions {
        let f = d.faction.index();
        let army = u32::try_from(f * 5 + seen[f] / 20 + 1).expect("작다");
        d.army = Some(ArmyId(army));
        seen[f] += 1;
    }
    (world, commands)
}

/// 작전 계층의 틱. 공세를 실행한 판을 50틱 돌린 뒤 51~250틱을 잰다(200번마다 되돌린다).
/// 가장 긴 틱은 criterion이 재지 않으므로, 처음 720틱(선을 처음 긋는 틱 1 포함)을 한 번 돌려
/// 평균과 가장 긴 틱을 찍는다.
fn operations(c: &mut Criterion) {
    let (world, commands) = operations_world();
    let mut engine = Engine::new(world);
    let mut warm = engine.initial_state(42);
    let mut longest = (Duration::ZERO, 0);
    let mut total = Duration::ZERO;
    let mut run = warm.clone();
    for tick in 0..720 {
        let input = if tick == 0 { commands.as_slice() } else { &[] };
        let start = Instant::now();
        assert!(engine.step(&mut run, input).rejections.is_empty());
        let took = start.elapsed();
        total += took;
        if took > longest.0 {
            longest = (took, run.tick);
        }
        if tick == 49 {
            warm = run.clone();
        }
    }
    println!(
        "operations/1k: 720 ticks, mean {:?}, longest {:?} at tick {}",
        total / 720,
        longest.0,
        longest.1
    );

    // 현재 점령 목표 너머의 다음 한 열을 예약한다. 첫 군단의 예상 전황만 계산한다.
    let check = Command {
        faction: FactionId::from_index(0),
        order: Order::Queue {
            army: ArmyId(1),
            task: Task::Occupy(
                (0..5)
                    .map(|y| ProvinceId::from_index(40 * y + 18))
                    .collect(),
            ),
        },
    };
    let mut settled = engine.initial_state(42);
    engine.step(&mut settled, &commands);
    assert_eq!(
        engine.validate(&settled, &check),
        Ok(()),
        "후속 점령을 등록할 수 있다"
    );
    c.bench_function("validate/occupy-1k", |b| {
        b.iter(|| black_box(engine.validate(&settled, &check)))
    });
    // 실행 버튼을 누르기 전에도 후속 예약이 가능하다.
    let mut held = engine.initial_state(42);
    let set_only: Vec<Command> = commands
        .iter()
        .filter(|c| !matches!(c.order, Order::Start { .. }))
        .cloned()
        .collect();
    engine.step(&mut held, &set_only);
    assert_eq!(engine.validate(&held, &check), Ok(()));
    c.bench_function("validate/occupy-1k-set-not-running", |b| {
        b.iter(|| black_box(engine.validate(&held, &check)))
    });

    let mut state = warm.clone();
    let mut ticks = 0;
    c.bench_function("step/operations-1k", |b| {
        b.iter_custom(|iterations| {
            let mut total = Duration::ZERO;
            for _ in 0..iterations {
                if ticks == 200 {
                    (state, ticks) = (warm.clone(), 0);
                }
                let start = Instant::now();
                black_box(engine.step(&mut state, &[]));
                total += start.elapsed();
                ticks += 1;
            }
            total
        });
    });
}

/// 모든 군단이 인접한 적지 전체를 채우기로 지정한 큰 목표 집합을 측정한다.
fn mainland(c: &mut Criterion) {
    let (world, mut commands) = operations_world();
    for command in &mut commands {
        if let Order::Queue {
            task: Task::Occupy(cells),
            ..
        } = &mut command.order
        {
            let column = [20, 33, 20][command.faction.index()];
            *cells = sim::area::fill(
                &world,
                &world.initial_control,
                command.faction,
                ProvinceId::from_index(12 * 40 + column),
            );
        }
    }
    let mut engine = Engine::new(world);
    let start = engine.initial_state(42);
    let mut warm = start.clone();
    let mut run = start.clone();
    let (mut total, mut longest) = (Duration::ZERO, (Duration::ZERO, 0));
    for tick in 0..720 {
        let input = if tick == 0 { commands.as_slice() } else { &[] };
        let begin = Instant::now();
        assert!(engine.step(&mut run, input).rejections.is_empty());
        let took = begin.elapsed();
        total += took;
        if took > longest.0 {
            longest = (took, run.tick);
        }
        if tick == 49 {
            warm = run.clone();
        }
    }
    let attacking = run.armies.iter().filter(|a| a.running).count();
    println!(
        "operations-mainland/1k: 720 ticks, mean {:?}, longest {:?} at tick {}, {attacking} of 15 armies still attacking",
        total / 720,
        longest.0,
        longest.1
    );

    let check = commands
        .iter()
        .find(|c| {
            matches!(
                c.order,
                Order::Queue {
                    task: Task::Occupy(_),
                    ..
                }
            )
        })
        .expect("위에서 바꾼 명령이 있다")
        .clone();
    let mut start = start;
    assert!(
        engine
            .step(&mut start, &commands[..1])
            .rejections
            .is_empty()
    );
    assert_eq!(engine.validate(&start, &check), Ok(()));
    c.bench_function("validate/mainland-1k", |b| {
        b.iter(|| black_box(engine.validate(&start, &check)))
    });

    let mut state = warm.clone();
    let mut ticks = 0;
    c.bench_function("step/operations-mainland-1k", |b| {
        b.iter_custom(|iterations| {
            let mut total = Duration::ZERO;
            for _ in 0..iterations {
                if ticks == 200 {
                    (state, ticks) = (warm.clone(), 0);
                }
                let start = Instant::now();
                black_box(engine.step(&mut state, &[]));
                total += start.elapsed();
                ticks += 1;
            }
            total
        });
    });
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

criterion_group!(benches, step, operations, mainland, hash_and_snapshot);
criterion_main!(benches);
