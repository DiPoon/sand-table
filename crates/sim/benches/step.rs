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
    ArmyId, Command, Encoder, Engine, Execution, FactionId, Mode, Order, ProvinceId, Stage, State,
    World,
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
/// 맡고(마지막 진영은 왼쪽 이웃과), 그 다섯 줄의 첫 줄에서 네 칸 너머까지 나갔다가 그 열을 따라
/// 내려와 마지막 줄로 돌아오는 U자의 공세선을 긋고(끝이 둘 다 전선이다, attack-lines-plan.md §5.3),
/// 틱 1에 공세를 실행한다(틱 1의 명령에는 지연이 없다). 군마다 차지할 땅은 국경 너머의 5 × 4칸이다.
fn operations_world() -> (World, Vec<Command>) {
    let mut world = grid(40, 25, 3, 100);
    let mut commands = Vec::new();
    // (진영, 전선의 열, 공세선의 열)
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
            commands.push(order(Order::SetFrontLine {
                army,
                provinces: column(front_x),
            }));
            commands.push(order(Order::SetOffensiveLines {
                army,
                lines: vec![Stage::line(u_line(front_x, target_x, k * 5))],
            }));
            commands.push(order(Order::SetExecution {
                army,
                executing: Execution::Offensive,
                mode: Mode::Aggressive,
            }));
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

/// 40 × 25 격자에서 열 `from`의 줄 `top`에서 열 `to`까지 나가, 그 열을 따라 다섯 줄 내려와, 줄
/// `top + 4`를 따라 열 `from`으로 돌아오는 줄.
fn u_line(from: usize, to: usize, top: usize) -> Vec<ProvinceId> {
    let at = |x: usize, y: usize| ProvinceId::from_index(y * 40 + x);
    let across: Vec<usize> = if from < to {
        (from..=to).collect()
    } else {
        (to..=from).rev().collect()
    };
    let mut line: Vec<ProvinceId> = across.iter().map(|&x| at(x, top)).collect();
    line.extend((top + 1..top + 5).map(|y| at(to, y)));
    line.extend(across.iter().rev().skip(1).map(|&x| at(x, top + 4)));
    line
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
        engine.step(&mut run, input);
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

    // 공세선 명령 하나의 검증(예상 모습은 그 진영의 군이 걸어 둔 단계를 모두 계산한다): 같은 진영의
    // 다섯 군이 모두 단계를 가진 판에서, 첫 군의 단계를 다른 줄로 바꾸는 명령.
    let check = Command {
        faction: FactionId::from_index(0),
        order: Order::SetOffensiveLines {
            army: ArmyId(1),
            lines: vec![Stage::line(u_line(13, 18, 0))],
        },
    };
    let mut settled = engine.initial_state(42);
    engine.step(&mut settled, &commands);
    assert_eq!(
        engine.validate(&settled, &check),
        Ok(()),
        "the bench's line is taken"
    );
    c.bench_function("validate/offensive-lines-1k", |b| {
        b.iter(|| black_box(engine.validate(&settled, &check)))
    });
    // 같은 명령을, 다른 군의 단계가 걸려 있기만 하고 실행 중이 아닌 판에서: 예상 모습이 다른 네
    // 군의 땅을 저마다 계산한다(실행 중인 단계는 정해 둔 땅을 쓴다).
    let mut held = engine.initial_state(42);
    let set_only: Vec<Command> = commands
        .iter()
        .filter(|c| !matches!(c.order, Order::SetExecution { .. }))
        .cloned()
        .collect();
    engine.step(&mut held, &set_only);
    assert_eq!(engine.validate(&held, &check), Ok(()));
    c.bench_function("validate/offensive-lines-1k-set-not-running", |b| {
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

/// [`operations`]의 판에서 모든 군이 공세선 대신 적의 본토를 지목한 것: 군마다 땅이 남의 칸 전부(프로빈스
/// 600개 남짓)라, 예상 모습과 검증, 그리고 치는 동안 자리를 다시 나누는 값이 가장 크다.
fn mainland(c: &mut Criterion) {
    let (world, mut commands) = operations_world();
    for command in &mut commands {
        if let Order::SetOffensiveLines { lines, .. } = &mut command.order {
            // 지목하는 칸은 오른쪽 이웃 진영의 땅 안(마지막 진영은 왼쪽 이웃의 땅 안)이다.
            let column = [20, 33, 20][command.faction.index()];
            *lines = vec![Stage::mainland(ProvinceId::from_index(12 * 40 + column))];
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
        engine.step(&mut run, input);
        let took = begin.elapsed();
        total += took;
        if took > longest.0 {
            longest = (took, run.tick);
        }
        if tick == 49 {
            warm = run.clone();
        }
    }
    let attacking = run.armies.iter().filter(|a| a.attacking()).count();
    println!(
        "operations-mainland/1k: 720 ticks, mean {:?}, longest {:?} at tick {}, {attacking} of 15 armies still attacking",
        total / 720,
        longest.0,
        longest.1
    );

    let check = commands
        .iter()
        .find(|c| matches!(c.order, Order::SetOffensiveLines { .. }))
        .expect("위에서 바꾼 명령이 있다")
        .clone();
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
