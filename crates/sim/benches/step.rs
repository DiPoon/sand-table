//! 틱 하나와 해시, 스냅샷 인코딩에 드는 시간(tick.md §8). 옛 Go의 `BenchmarkStep`,
//! `BenchmarkHash`, `BenchmarkSnapshot`과 같은 세계와 같은 준비로 잰다.
//! 샘플 맵의 틱은 로더가 필요해서 `data` 크레이트의 벤치에 있다.
//!
//! 실행: `cargo bench -p sim`

use std::hint::black_box;
use std::time::{Duration, Instant};

use criterion::{Criterion, criterion_group, criterion_main};
use sim::testkit::{Script, flood, grid, warship};
use sim::{
    Build, Command, Encoder, Engine, FactionId, InitialDivision, MAX_PATH, Order, PRODUCT,
    ProvinceId, State, UnitTypeId, World,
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
                by: None,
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

/// 칸을 한도까지 적은 짓기를 한도까지. 목표 레벨은 번갈아 둘이다.
fn build_all(facility: Build, least: u8, ours: &impl Fn(usize) -> ProvinceId) -> Vec<Order> {
    let one = |n: u8| Order::Build {
        facility,
        provinces: (0..sim::MAX_WORKS).map(ours).collect(),
        level: least + 1 + n % 2,
        by: None,
    };
    (0..=255).map(one).collect()
}

/// 벌인 일의 목표를 바꾸는 짓기를, `each`곳씩 한 틱에 적을 수 있는 곳까지.
fn build_some(each: usize, ours: &impl Fn(usize) -> ProvinceId) -> Vec<Order> {
    let one = |n: usize| Order::Build {
        facility: Build::Factory,
        provinces: (0..each)
            .map(|k| ours((n * each + k) % sim::MAX_WORKS))
            .collect(),
        level: 4 - u8::from((n * each / sim::MAX_WORKS).is_multiple_of(2)),
        by: None,
    };
    (0..256).map(one).collect()
}

/// 한 나라가 한 틱의 한도(방이 받아 두는 256개, 거부된 것까지 512개) 안에서 낼 수 있는 가장 나쁜 명령 묶음을, 명령의
/// 종류마다 하나씩. 보내기와 일이 한도까지 걸린 판에서 접수([`Engine::plan`])와 틱을 저마다 잰다. 모두 1ms 안이어야
/// 한다: 막을 것은 명령의 수이고, 명령 하나의 비용은 적힌 길이에만 비례한다.
fn floods(c: &mut Criterion) {
    const MOST: u32 = 256;
    let mut world = grid(80, 65, 2, 300);
    world.initial_stock = 1000;
    for p in &mut world.provinces {
        p.hub = 1; // 칸마다 이미 있는 것
    }
    // 유럽처럼 나라 열이 군단을 아홉씩 가진 만큼.
    for n in 0..90 {
        sim::testkit::add_army(&mut world, usize::from(n >= 9), &format!("{n}"));
    }
    world.commanders.push(sim::Commander {
        key: "c".into(),
        name: "C".into(),
        stance: sim::Stance::Balanced,
        attack_bonus: 0,
        defense_bonus: 0,
    });
    let (most, works) = (world.rules.economy.max_sends, sim::MAX_WORKS);
    let all = u32::try_from(most).expect("작은 수");
    let us = FactionId::from_index(0);
    // 왼쪽 절반이 우리 땅이다.
    let ours = |p: usize| ProvinceId::from_index(p / 40 * 80 + p % 40);
    // 왼쪽 절반을 뱀처럼 훑는, 한도까지 긴 길.
    let way = |nth: usize, cells: usize| -> Vec<ProvinceId> {
        let snake = (0..1000).map(|p| match p / 40 % 2 {
            0 => ours(p),
            _ => ours(p / 40 * 40 + 39 - p % 40),
        });
        snake.skip(nth % 600).take(cells).collect()
    };
    let long = |nth: usize| way(nth, 128);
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
        provinces: (0..works).map(ours).collect(),
        level: 5,
        by: None,
    };
    begin(&mut engine, &mut busy, vec![build]);
    begin(&mut engine, &mut busy, (0..all).map(send).collect());
    assert_eq!(busy.sends[0].list.len(), most);
    assert_eq!(busy.factions[0].works.len(), works);
    let works = u32::try_from(works).expect("작은 수");

    // 진짜 번호 하나에, 없는 번호를 한도까지.
    let among = |real: u32, all: u32| -> Vec<u32> {
        let unknown = 1_000_000..1_000_000 + all - 1;
        [real].into_iter().chain(unknown).collect()
    };
    let sends = |ids: Vec<u32>| ids.into_iter().map(sim::SendId).collect::<Vec<_>>();
    let jobs = |ids: Vec<u32>| ids.into_iter().map(sim::WorkId).collect::<Vec<_>>();
    let cancel = |n: u32| Order::CancelSends {
        sends: sends(among(n, all)),
    };
    let pause = |n: u32| Order::PauseWorks {
        works: jobs(among(n % works + 1, works)),
        paused: n.is_multiple_of(2),
        by: None,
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
        // 한도가 찼는데 더 건다.
        ("send-full", (0..2 * MOST).map(send).collect()),
        // 하나를 거둬 자리를 내고, 끝이 이어지지 않은 긴 길을 쏟아붓는다.
        (
            "send-broken",
            (0..2 * MOST)
                .map(|n| match n {
                    0 => cancel(1),
                    _ => {
                        let mut path = long(usize::try_from(n).expect("작은 수"));
                        let last = path.len() - 1;
                        path[last] = ours(1500);
                        Order::Send {
                            path,
                            amount: PRODUCT,
                        }
                    }
                })
                .collect(),
        ),
        (
            "cancel-unknown",
            (0..MOST)
                .map(|_| Order::CancelSends {
                    sends: sends((1_000_000..1_000_000 + all).collect()),
                })
                .collect(),
        ),
        (
            "cancel-the-same",
            (0..MOST)
                .map(|_| Order::CancelSends {
                    sends: sends(vec![499; most]),
                })
                .collect(),
        ),
        ("pause-works", (0..MOST).map(pause).collect()),
        (
            "cancel-works",
            (0..MOST)
                .map(|n| Order::CancelWorks {
                    works: jobs(among(n + 1, works)),
                    by: None,
                })
                .collect(),
        ),
        (
            "assign",
            (0..MOST)
                .map(|n| Order::Assign {
                    divisions: (1..=300).map(sim::DivisionId).collect(),
                    to: sim::Membership::Corps(sim::ArmyId(n % 9 + 1).since(0)),
                })
                .collect(),
        ),
        (
            "commander",
            (0..MOST)
                .map(|n| Order::SetCommander {
                    army: sim::ArmyId(n % 9 + 1).since(0),
                    commander: Some(sim::CommanderId::from_index(0)),
                })
                .collect(),
        ),
        // 이미 허브가 있는 칸들에 지을 곳 하나를 섞는다.
        ("build-hubs", build_all(Build::Hub, 1, &ours)),
        // 한도까지 벌인 일의 목표를 번갈아 바꾼다.
        ("build-goals", build_all(Build::Factory, 0, &ours)),
        (
            "build-refused",
            (0..2 * MOST)
                .map(|_| Order::Build {
                    facility: Build::Hub,
                    provinces: (0..sim::MAX_WORKS).map(ours).collect(),
                    level: 1, // 이미 그 레벨이다
                    by: None,
                })
                .collect(),
        ),
        (
            "build-level-0",
            (0..2 * MOST)
                .map(|_| Order::Build {
                    facility: Build::Factory,
                    provinces: (0..2600).map(ours).collect(),
                    level: 0,
                    by: None,
                })
                .collect(),
        ),
        (
            "build-rail",
            (0..MOST)
                .map(|n| Order::BuildRail {
                    route: way(usize::try_from(n).expect("작은 수"), sim::MAX_WORKS + 1),
                    level: 1 + u8::from(n.is_multiple_of(2)),
                    by: None,
                })
                .collect(),
        ),
        (
            "raise",
            (0..2 * MOST)
                .map(|n| Order::Raise {
                    at: ours(usize::try_from(n).expect("작은 수")),
                    unit_type: sim::UnitTypeId(0),
                    army: None,
                    count: 20, // 벌인 일이 이미 한도다
                    by: None,
                })
                .collect(),
        ),
        (
            "demolish",
            (0..MOST)
                .map(|n| match n.is_multiple_of(2) {
                    true => Order::Demolish {
                        facility: Build::Hub,
                        provinces: (0..sim::MAX_WORKS).map(ours).collect(),
                    },
                    false => Order::DemolishRail {
                        route: way(0, sim::MAX_WORKS + 1),
                    },
                })
                .collect(),
        ),
        // 몇 곳씩만 적은 것을 많이. 벌인 일이 이미 한도라 새 곳은 거부된다.
        (
            "demolish-one",
            (0..2 * MOST)
                .map(|n| Order::Demolish {
                    facility: Build::Hub,
                    provinces: vec![ours(usize::try_from(n).expect("작은 수"))],
                })
                .collect(),
        ),
        (
            "build-rail-one",
            (0..2 * MOST)
                .map(|n| Order::BuildRail {
                    route: way(usize::try_from(n).expect("작은 수"), 2),
                    level: 1,
                    by: None,
                })
                .collect(),
        ),
        ("build-four", build_some(4, &ours)),
        // 표를 만들기 시작하는 수.
        ("build-some", build_some(25, &ours)),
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
        // 틱에는 접수한 것만 온다.
        let mut planned = sim::Planned::default();
        let mut accepted = commands.clone();
        accepted.retain(|c| engine.plan(&busy, c, &mut planned).is_ok());
        accepted.truncate(usize::try_from(MOST).expect("작은 수"));
        c.bench_function(&format!("flood/{name}/tick"), |b| {
            b.iter_batched(
                || busy.clone(),
                |mut state| {
                    engine.step(&mut state, &accepted);
                    state
                },
                criterion::BatchSize::SmallInput,
            );
        });
    }
}

/// 보내기가 한도까지 걸린 판: 1천 칸, 진영 둘, 진영마다 긴 길의 보내기 1,000개(`max_sends`). 모두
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

/// 긴 보내기가 한도까지 쌓인 판(이슈 #94): 1만 칸, 나라 스물, 사단 1,500에, 나라마다 보내기를 한도(1,000개)까지
/// 겹치는 길로 걸었다. 앞의 것이 구간을 다 써서, 뒤의 것은 거의 모두 하나도 옮기지 못한다. 실제 판에서 나온 것이
/// 아니라 허용된 부하의 위쪽 끝이다.
///
/// 나라마다 다섯 칸 너비의 세로 띠를 가진다. 땅의 길은 띠를 뱀처럼 훑고, 바다의 길은 띠의 오른쪽 두 줄을 바다로 바꿔
/// 항구에서 항구로 그 두 줄을 훑는다. `sea-raided`에는 바다마다 다른 나라의 군함 셋이 있다.
fn long_sends(c: &mut Criterion) {
    const SIZE: usize = 100;
    const NATIONS: usize = 20;
    const BAND: usize = SIZE / NATIONS;
    const PORTS: usize = 2; // 띠에서 항구가 서는 줄. 그 오른쪽이 바다다
    let at = |nation: usize, row: usize, column: usize| row * SIZE + nation * BAND + column;
    // 너비가 `width`인 띠를 뱀처럼 훑을 때 `step`번째의 줄과 칸.
    let snake = |step: usize, width: usize| {
        let (row, along) = (step / width, step % width);
        let back = row % 2 == 1;
        (row, if back { width - 1 - along } else { along })
    };
    let land = grid(SIZE, SIZE, NATIONS, 75);
    let mut sea = land.clone();
    sea.initial_divisions
        .retain(|d| d.location.index() % BAND <= PORTS);
    for (nation, row) in (0..NATIONS).flat_map(|n| (0..SIZE).map(move |row| (n, row))) {
        sea.provinces[at(nation, row, PORTS)].hub = 1;
        for column in PORTS + 1..BAND {
            let here = at(nation, row, column);
            let above = (row > 0).then(|| here - SIZE);
            let neighbours: Vec<_> = above.into_iter().chain([here - 1]).collect();
            (sea.provinces[here].hub, sea.provinces[here].factory) = (0, 0);
            flood(&mut sea, here, &neighbours);
        }
    }
    let mut raided = sea.clone();
    raided.unit_types.push(warship());
    for (nation, nth) in (0..NATIONS).flat_map(|n| (0..3).map(move |nth| (n, nth))) {
        raided.initial_divisions.push(InitialDivision {
            faction: FactionId::from_index((nation + 1) % NATIONS),
            unit_type: UnitTypeId(1),
            name: format!("S{nation}-{nth}"),
            location: ProvinceId::from_index(at(nation, SIZE / 4 * (nth + 1), PORTS + 1)),
            army: None,
        });
    }
    let by_land = |nation: usize, nth: usize, cells: usize| -> Vec<ProvinceId> {
        let start = nth * 7 % (BAND * SIZE - cells + 1);
        let cell = |step| {
            let (row, column) = snake(step, BAND);
            ProvinceId::from_index(at(nation, row, column))
        };
        (start..start + cells).map(cell).collect()
    };
    // 양 끝이 항구다. 바다의 줄이 짝수여야 항구 옆에서 끝난다.
    let by_sea = |nation: usize, nth: usize, cells: usize| -> Vec<ProvinceId> {
        let rows = (cells - 2) / 2;
        let top = nth * 7 % (SIZE - rows + 1);
        let port = |row| ProvinceId::from_index(at(nation, row, PORTS));
        let water = (0..2 * rows).map(|step| {
            let (row, column) = snake(step, 2);
            ProvinceId::from_index(at(nation, top + row, PORTS + 1 + column))
        });
        let ends = (port(top), port(top + rows - 1));
        [ends.0].into_iter().chain(water).chain([ends.1]).collect()
    };
    type Way<'a> = &'a dyn Fn(usize, usize, usize) -> Vec<ProvinceId>;
    let cases: [(&str, &World, Way<'_>, &[usize]); 3] = [
        ("land", &land, &by_land, &[24, 64, 128]),
        ("sea", &sea, &by_sea, &[26, 66, 126]),
        ("sea-raided", &raided, &by_sea, &[126]),
    ];
    for (name, world, way, lengths) in cases {
        let most = world.rules.economy.max_sends;
        for &cells in lengths {
            let mut engine = Engine::new(world.clone());
            let mut busy = engine.initial_state(42);
            let send = |nation: usize, nth: usize| Command {
                faction: FactionId::from_index(nation),
                order: Order::Send {
                    path: way(nation, nth, cells),
                    amount: 10_000 * PRODUCT,
                },
            };
            let commands: Vec<_> = (0..NATIONS)
                .flat_map(|nation| (0..most).map(move |nth| (nation, nth)))
                .map(|(nation, nth)| send(nation, nth))
                .collect();
            assert_eq!(engine.step(&mut busy, &commands).rejections, []);
            for province in busy.provinces.iter_mut().filter(|p| p.controller.is_some()) {
                province.stock = 250 * PRODUCT; // 보낼 것도 받을 자리도 늘 있다
            }
            let mut after = busy.clone();
            engine.step(&mut after, &[]);
            let sends = || after.sends.iter().flat_map(|s| &s.list);
            let moving = sends().filter(|s| s.moved > 0).count();
            let lost = sends().filter(|s| s.lost > 0).count();
            println!(
                "long-sends/{name}-{cells}: {moving} of {} move, {lost} lose some",
                sends().count()
            );
            assert!(moving > 0 && moving < NATIONS * most / 10);
            assert_eq!(lost > 0, name == "sea-raided");
            c.bench_function(&format!("step/long-sends/{name}-{cells}"), |b| {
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
    }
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
    long_sends,
    floods,
    hash_and_snapshot
);
criterion_main!(benches);
