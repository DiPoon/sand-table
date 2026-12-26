//! 바다의 수치를 각본으로 잰다(docs/rules.md §11). 검사가 아니라 재는 도구다.
//!
//! `cargo run --release -p data --example sea [데이터 디렉토리]` (레포의 루트에서. 기본은 `data`)
//!
//! 규칙과 유닛은 데이터의 것이고, 지도는 40km 간격의 칸 여섯이다: 땅 0, 해안 1, 바다 2와 3, 해안 4, 땅 5. 진영 0이
//! 왼쪽, 진영 1이 오른쪽이다. 장면마다 시드 40개를 돌려 평균한다.

// 재는 도구다. 실패하면 그 자리에서 멈추는 것이 맞다.
#![allow(clippy::unwrap_used)]

use std::path::Path;

use sim::testkit::{add_division, flood, grid, idle_factories};
use sim::{Command, Division, DivisionId, Engine, FactionId, Order, ProvinceId, State};
use sim::{PRODUCT, UnitTypeId, World};

const SEEDS: u64 = 40;

/// (진영, 칸, 수)
type Group = (usize, usize, usize);

struct Scene {
    engine: Engine,
    state: State,
}

impl Scene {
    fn new(data: &World, troops: &[Group], ships: &[Group], seed: u64) -> Self {
        Self::over(data, troops, ships, seed, false)
    }

    /// `strait`면 칸 2도 왼쪽의 땅이라 바다가 칸 3 하나다.
    fn over(data: &World, troops: &[Group], ships: &[Group], seed: u64, strait: bool) -> Self {
        let mut world = grid(6, 1, 2, 0);
        world.rules = data.rules.clone();
        world.unit_types.clone_from(&data.unit_types);
        if strait {
            world.initial_control[2] = Some(FactionId::from_index(0));
        } else {
            flood(&mut world, 2, &[1, 3]);
        }
        flood(&mut world, 3, &[2, 4]);
        idle_factories(&mut world, &[0, 5]);
        for (at, cell) in world.provinces.iter_mut().enumerate() {
            cell.hub = u8::from(at == 1 || at == 4);
        }
        for (groups, naval) in [(troops, false), (ships, true)] {
            let key = if naval { "warship" } else { "infantry" };
            let unit = world.unit_types.iter().position(|u| u.key == key);
            for &(side, at, count) in groups {
                for _ in 0..count {
                    add_division(&mut world, side, at, None);
                    let unit = UnitTypeId(u16::try_from(unit.unwrap()).unwrap());
                    world.initial_divisions.last_mut().unwrap().unit_type = unit;
                }
            }
        }
        let mut engine = Engine::new(world);
        let state = engine.initial_state(seed);
        Self { engine, state }
    }

    fn step(&mut self, orders: Vec<(usize, Order)>) {
        let commands: Vec<_> = (orders.into_iter())
            .map(|(side, order)| Command {
                faction: FactionId::from_index(side),
                order,
            })
            .collect();
        let result = self.engine.step(&mut self.state, &commands);
        assert!(result.rejections.is_empty(), "{:?}", result.rejections);
    }

    fn naval(&self, d: &Division) -> bool {
        self.engine.world().unit_type(d.unit_type).naval
    }

    fn of(&self, side: usize, naval: bool) -> Vec<&Division> {
        let all = self.state.divisions.iter();
        all.filter(|d| d.faction.index() == side && self.naval(d) == naval)
            .collect()
    }

    /// 병력의 합. 온전한 부대 하나가 100이다.
    fn strength(&self, side: usize, naval: bool) -> i64 {
        let share = |d: &&Division| {
            let full = self.engine.world().unit_type(d.unit_type).max_strength;
            i64::from(d.strength) * 100 / i64::from(full)
        };
        self.of(side, naval).iter().map(share).sum()
    }

    fn march(&mut self, side: usize, naval: bool, path: &[usize]) {
        let ids: Vec<_> = self.of(side, naval).iter().map(|d| d.id).collect();
        let orders = ids.iter().map(|&id| (side, march(id, path)));
        self.step(orders.collect());
    }
}

fn march(division: DivisionId, path: &[usize]) -> Order {
    Order::March {
        afresh: false,
        division,
        path: path.iter().map(|&p| ProvinceId::from_index(p)).collect(),
    }
}

/// 시드마다 잰 값들의 평균.
fn mean<const N: usize>(run: impl Fn(u64) -> [i64; N]) -> [i64; N] {
    let mut sum = [0; N];
    for seed in 1..=SEEDS {
        for (sum, value) in sum.iter_mut().zip(run(seed)) {
            *sum += value;
        }
    }
    sum.map(|sum| sum / i64::try_from(SEEDS).unwrap())
}

/// 건너기: 사단 여럿이 적 군함이 있는 바다를 지나 적의 빈 해안에 내린다.
fn crossing(data: &World) {
    println!(
        "건너기. 사단 / 적 군함(바다 3) / 호위: 내린 때의 병력%(처음의 사단 모두), 조직력‰, 내린 사단%, 조직력이 모자라 못 내린 사단%, 가라앉은 사단%, 남은 적 군함의 병력%, 남은 호위의 병력%"
    );
    for (troops, foes, escort) in [
        (1, 1, 0),
        (1, 2, 0),
        (3, 1, 0),
        (3, 2, 0),
        (3, 4, 0),
        (6, 1, 0),
        (6, 2, 0),
        (6, 4, 0),
        (6, 8, 0),
        (12, 2, 0),
        (12, 4, 0),
        (12, 8, 0),
        (6, 4, 1),
        (6, 4, 2),
        (6, 4, 4),
        (6, 2, 4),
    ] {
        let all = i64::try_from(troops).unwrap();
        let of = |n: usize| i64::try_from(n).unwrap().max(1);
        let got = mean(|seed| {
            let ships = [(1, 3, foes), (0, 2, escort)];
            let mut s = Scene::new(data, &[(0, 1, troops)], &ships, seed);
            s.march(0, false, &[2, 3, 4]);
            for tick in 0..60 {
                // 내린 뒤에 채운 것을 재지 않게 재고를 비운다.
                for cell in &mut s.state.provinces {
                    cell.stock = 0;
                }
                // 호위는 사단과 함께 바다 3에 들어선다.
                if tick == 6 && escort > 0 {
                    s.march(0, true, &[3]);
                } else {
                    s.step(Vec::new());
                }
                if s.of(0, false).iter().any(|d| d.location.index() == 4) {
                    break;
                }
            }
            let left = s.of(0, false);
            let ashore = left.iter().filter(|d| d.location.index() == 4).count();
            let count = i64::try_from(left.len()).unwrap();
            let ashore = i64::try_from(ashore).unwrap();
            let org = left.iter().map(|d| i64::from(d.org)).sum::<i64>();
            [
                s.strength(0, false) / all,
                org / all,
                ashore * 100 / all,
                (count - ashore) * 100 / all,
                (all - count) * 100 / all,
                s.strength(1, true) / of(foes),
                s.strength(0, true) / of(escort),
            ]
        });
        println!("  {troops:2} / {foes} / {escort}: {got:?}");
    }
}

/// 상륙: 사단 여섯이 지킨 해안에 내린다. 견줄 것은 같은 땅을 걸어서 치는 것이다.
fn landing(data: &World) {
    println!(
        "상륙. 치는 사단 / 지키는 사단 / 항구의 재고 / 바다로 또는 걸어서: 차지한 판%, 차지한 틱, 남은 치는 쪽의 병력 합, 남은 지키는 쪽"
    );
    for (attack, defend) in [(6, 0), (3, 1), (6, 1), (6, 2), (6, 3), (6, 4), (6, 6)] {
        for stock in [0, 2000] {
            for by_sea in [true, false] {
                let got = mean(|seed| {
                    let start = if by_sea { 1 } else { 3 };
                    let troops = [(0, start, attack), (1, 4, defend)];
                    let mut s = Scene::new(data, &troops, &[], seed);
                    if !by_sea {
                        s = walked(data, &troops, seed);
                    }
                    s.state.provinces[4].stock = stock * PRODUCT;
                    let path: &[usize] = if by_sea { &[2, 3, 4] } else { &[4] };
                    s.march(0, false, path);
                    let mut taken = 0;
                    for tick in 1..=400 {
                        s.step(Vec::new());
                        let ours = s.state.controller(ProvinceId::from_index(4));
                        if ours == Some(FactionId::from_index(0)) && taken == 0 {
                            taken = tick;
                        }
                    }
                    [
                        i64::from(taken > 0) * 100,
                        taken,
                        s.strength(0, false),
                        s.strength(1, false),
                    ]
                });
                let how = if by_sea { "바다로" } else { "걸어서" };
                println!("  {attack} / {defend} / {stock} / {how}: {got:?}");
            }
        }
    }
}

/// 적 군함이 있는 바다를 지나 지킨 해안에 내린다. 호위가 있으면 먼저 가서 바다를 연다.
fn opposed(data: &World) {
    println!(
        "막힌 상륙. 사단 여섯 / 지키는 사단 / 적 군함(바다 3) / 호위: 차지한 판%, 바다에서 사라진 사단, 남은 치는 쪽의 병력 합, 남은 지키는 쪽"
    );
    for defend in [0, 1, 2, 3, 4] {
        for (foes, escort) in [
            (0, 0),
            (1, 0),
            (2, 0),
            (4, 0),
            (8, 0),
            (4, 2),
            (4, 4),
            (4, 6),
        ] {
            let got = mean(|seed| {
                let ships = [(1, 3, foes), (0, 2, escort)];
                let mut s = Scene::new(data, &[(0, 1, 6), (1, 4, defend)], &ships, seed);
                if escort > 0 {
                    s.march(0, true, &[3]);
                    for _ in 0..12 {
                        s.step(Vec::new());
                    }
                }
                s.march(0, false, &[2, 3, 4]);
                let mut taken = false;
                for _ in 0..300 {
                    s.step(Vec::new());
                    taken |= s.state.controller(ProvinceId::from_index(4))
                        == Some(FactionId::from_index(0));
                }
                let gone = 6 - i64::try_from(s.of(0, false).len()).unwrap();
                let left = [0, 1].map(|side| s.strength(side, false));
                [i64::from(taken) * 100, gone, left[0], left[1]]
            });
            println!("  {defend} / {foes} / {escort}: {got:?}");
        }
    }
}

/// 해협 한 칸을 건너 내린다. 배를 타면 다음 칸이 적의 해안이라, 맞은 것이 내리기 직전에 드러난다. 호위는 사단과 함께 나선다.
fn strait(data: &World) {
    println!(
        "해협. 사단 여섯 / 지키는 사단 / 적 군함 / 호위: 차지한 판%, 내려 본 사단, 가라앉은 사단, 바다에 남은 사단, 남은 치는 쪽의 병력 합"
    );
    for defend in [0, 2] {
        for (foes, escort) in [(0, 0), (1, 0), (2, 0), (4, 0), (8, 0), (4, 4), (8, 8)] {
            let got = mean(|seed| {
                let ships = [(1, 3, foes), (0, 3, escort)];
                let troops = [(0, 2, 6), (1, 4, defend)];
                let mut s = Scene::over(data, &troops, &ships, seed, true);
                s.march(0, false, &[3, 4]);
                let mut taken = false;
                let mut landed = std::collections::BTreeSet::new();
                for _ in 0..300 {
                    s.step(Vec::new());
                    let ashore = s.of(0, false);
                    let ashore = ashore.iter().filter(|d| d.location.index() == 4);
                    landed.extend(ashore.map(|d| d.id));
                    taken |= s.state.controller(ProvinceId::from_index(4))
                        == Some(FactionId::from_index(0));
                }
                let left = s.of(0, false);
                let afloat = left.iter().filter(|d| d.location.index() == 3).count();
                [
                    i64::from(taken) * 100,
                    i64::try_from(landed.len()).unwrap(),
                    6 - i64::try_from(left.len()).unwrap(),
                    i64::try_from(afloat).unwrap(),
                    s.strength(0, false),
                ]
            });
            println!("  {defend} / {foes} / {escort}: {got:?}");
        }
    }
}

/// 내린 군이 버티는가: 사단 여섯이 딴 해안 4를, 재고가 늘 찬 칸 5의 사단들이 조직력을 되찾는 대로 되풀이해 친다. `port`면
/// 해안에 허브가 있고 바다 건너에서 보급이 온다.
fn beachhead(data: &World) {
    println!(
        "내린 뒤. 내린 사단 여섯 / 되찾으러 오는 사단 / 항구를 땄는가: 1,200틱(50일)까지 버틴 판%, 잃은 판에서 잃은 틱, 끝의 병력 합(내린 쪽, 되찾는 쪽)"
    );
    for back in [3, 4, 6, 8] {
        for port in [false, true] {
            let runs: Vec<_> = (1..=SEEDS)
                .map(|seed| {
                    let mut s = Scene::new(data, &[(0, 1, 6), (1, 5, back)], &[], seed);
                    for d in s
                        .state
                        .divisions
                        .iter_mut()
                        .filter(|d| d.faction.index() == 0)
                    {
                        d.location = ProvinceId::from_index(4);
                        d.org = d.org * 7 / 10; // 건너오며 지쳤다
                    }
                    s.state.provinces[4].controller = Some(FactionId::from_index(0));
                    s.state.provinces[4].hub = u8::from(port);
                    s.state.provinces[4].stock = 0;
                    let path = (1..=4).map(ProvinceId::from_index).collect();
                    let send = Order::Send {
                        path,
                        amount: 20_000 * PRODUCT,
                    };
                    let mut lost = None;
                    for tick in 1..=1200 {
                        s.state.provinces[1].stock = 2000 * PRODUCT;
                        s.state.provinces[5].stock = 500 * PRODUCT;
                        let mut orders = Vec::new();
                        if port && tick % 50 == 1 {
                            orders.push((0, send.clone()));
                        }
                        for d in s.of(1, false) {
                            let ready = d.org >= 650 && d.path.is_empty() && !d.retreating;
                            if ready && d.location.index() == 5 {
                                orders.push((1, march(d.id, &[4])));
                            }
                        }
                        s.step(orders);
                        if s.state.controller(ProvinceId::from_index(4))
                            == Some(FactionId::from_index(1))
                        {
                            lost = Some(tick);
                            break;
                        }
                    }
                    (lost, [0, 1].map(|side| s.strength(side, false)))
                })
                .collect();
            let count = |n: usize| i64::try_from(n).unwrap().max(1);
            let fallen: Vec<i64> = runs.iter().filter_map(|r| r.0).collect();
            let held = runs.len() - fallen.len();
            let when = fallen.iter().sum::<i64>() / count(fallen.len());
            let left =
                [0, 1].map(|side| runs.iter().map(|r| r.1[side]).sum::<i64>() / count(runs.len()));
            println!(
                "  {back} / {port}: {}%, {when}, {left:?}",
                held * 100 / runs.len()
            );
        }
    }
}

/// 바다 없이 이어진 같은 지도.
fn walked(data: &World, troops: &[Group], seed: u64) -> Scene {
    let mut world = grid(6, 1, 2, 0);
    world.rules = data.rules.clone();
    world.unit_types.clone_from(&data.unit_types);
    idle_factories(&mut world, &[0, 5]);
    for (at, cell) in world.provinces.iter_mut().enumerate() {
        cell.hub = u8::from(at == 1 || at == 4);
        world.initial_control[at] = Some(FactionId::from_index(usize::from(at > 3)));
    }
    let infantry = world.unit_types.iter().position(|u| u.key == "infantry");
    for &(side, at, count) in troops {
        for _ in 0..count {
            add_division(&mut world, side, at, None);
            let unit = UnitTypeId(u16::try_from(infantry.unwrap()).unwrap());
            world.initial_divisions.last_mut().unwrap().unit_type = unit;
        }
    }
    let mut engine = Engine::new(world);
    let state = engine.initial_state(seed);
    Scene { engine, state }
}

/// 군함끼리: 바다 3을 두고 싸운다. `again`인 쪽은 무너져 물러날 때마다 곧바로 다시 들어간다.
fn duel(data: &World) {
    println!(
        "군함끼리. 진영 0 / 진영 1 / 진영 0이 곧바로 다시 들어가는가: 200틱 뒤의 병력 합(0, 1), 진영 0이 무너진 횟수, 진영 0의 군함이 바다 3에 선 틱%, 진영 1의 것이 선 틱%"
    );
    for (ours, theirs) in [(1, 1), (2, 2), (4, 4), (4, 2), (8, 4), (4, 1), (2, 4)] {
        for again in [false, true] {
            let got = mean(|seed| {
                let ships = [(0, 3, ours), (1, 3, theirs)];
                let mut s = Scene::new(data, &[], &ships, seed);
                let (mut broke, mut stood) = (0, [0, 0]);
                for _ in 0..200 {
                    let fled: Vec<_> = s.of(0, true).iter().map(|d| d.retreating).collect();
                    let back = s.of(0, true).into_iter();
                    let back = back
                        .filter(|d| again && !d.retreating && d.path.is_empty())
                        .filter(|d| d.location.index() == 2);
                    let back = back.map(|d| (0, march(d.id, &[3]))).collect();
                    s.step(back);
                    let now = s.of(0, true);
                    let fleeing = now.iter().filter(|d| d.retreating).count();
                    let before = fled.iter().filter(|&&f| f).count();
                    broke += i64::try_from(fleeing.saturating_sub(before)).unwrap();
                    for side in [0, 1] {
                        let mut here = s.of(side, true).into_iter();
                        let holds = here.any(|d| !d.retreating && d.location.index() == 3);
                        stood[side] += i64::from(holds);
                    }
                }
                let left = [0, 1].map(|side| s.strength(side, true));
                [left[0], left[1], broke, stood[0] / 2, stood[1] / 2]
            });
            println!("  {ours} / {theirs} / {again}: {got:?}");
        }
    }
}

/// 몰기와 나누기: 진영 0의 군함 여덟이 한 칸씩 차례로 치고, 진영 1의 여덟은 바다 2와 3에 넷씩 나뉘어 있다.
fn massing(data: &World) {
    println!(
        "몰기. 여덟이 넷을 치고, 이어 옆 칸의 넷을 친다: 200틱 뒤의 병력 합(모은 쪽, 나눈 쪽)"
    );
    let got = mean(|seed| {
        let ships = [(0, 3, 8), (1, 3, 4), (1, 2, 4)];
        let mut s = Scene::new(data, &[], &ships, seed);
        for _ in 0..200 {
            let mut orders = Vec::new();
            let foes = |s: &Scene, at| {
                let mut here = s.of(1, true).into_iter();
                here.any(|d| d.location.index() == at && !d.retreating)
            };
            for d in s.of(0, true) {
                let at = d.location.index();
                if !d.retreating && d.path.is_empty() && !foes(&s, at) && foes(&s, 5 - at) {
                    orders.push((0, march(d.id, &[5 - at])));
                }
            }
            s.step(orders);
        }
        [s.strength(0, true), s.strength(1, true)]
    });
    println!("  {got:?}");
}

/// 보급: 한 바닷길을 가득 채워 보낼 때 가라앉는 몫.
fn supplies(data: &World) {
    println!("보급. 적 군함 / 호위: 100틱에 보낸 것 가운데 닿은 몫%, 하루(24틱)에 가라앉은 양");
    for (foes, escort) in [
        (1, 0),
        (2, 0),
        (3, 0),
        (4, 0),
        (6, 0),
        (4, 1),
        (4, 2),
        (4, 4),
    ] {
        let got = mean(|seed| {
            let ships = [(1, 3, foes), (0, 3, escort)];
            let mut s = Scene::new(data, &[], &ships, seed);
            s.state.provinces[4].controller = Some(FactionId::from_index(0));
            let (mut sent, mut lost) = (0, 0);
            let path: Vec<_> = (1..=4).map(ProvinceId::from_index).collect();
            let send = Order::Send {
                path,
                amount: 20_000 * PRODUCT,
            };
            let send = |tick| {
                if tick % 50 == 0 {
                    vec![(0, send.clone())]
                } else {
                    Vec::new()
                }
            };
            for tick in 0..100 {
                s.state.provinces[1].stock = 2000 * PRODUCT;
                s.state.provinces[4].stock = 0;
                s.step(send(tick));
                let list = &s.state.sends[0].list;
                sent += list.iter().map(|s| s.moved).sum::<i64>();
                lost += list.iter().map(|s| s.lost).sum::<i64>();
            }
            [(sent - lost) * 100 / sent, lost * 24 / 100 / PRODUCT]
        });
        println!("  {foes} / {escort}: {got:?}");
    }
}

fn main() {
    let dir = std::env::args().nth(1).unwrap_or_else(|| "data".into());
    let data = data::load(Path::new(&dir), "generated").unwrap();
    crossing(&data);
    landing(&data);
    opposed(&data);
    strait(&data);
    beachhead(&data);
    duel(&data);
    massing(&data);
    supplies(&data);
}
