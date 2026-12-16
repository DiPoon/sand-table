//! 분배 계산의 무작위 문제(테스트와 벤치).

use alloc::vec::Vec;

use crate::SplitMix64;
use crate::allocation::{Demand, Hub, Line, Problem, Source};

/// 문제의 크기.
#[derive(Debug, Clone, Copy)]
pub struct Size {
    /// 허브의 수.
    pub hubs: usize,
    /// 허브가 없는 갈림길의 수.
    pub junctions: usize,
    /// 나무에 더하는 철도의 수. 0이면 우회로가 없다.
    pub extra_lines: usize,
    /// 받을 곳의 수.
    pub demands: usize,
    /// 양의 크기(1이면 작은 수로 만들어 정확한 답과 견주기 좋다).
    pub scale: i64,
    /// 넉넉함(‰). 작을수록 모자란 것이 많다.
    pub plenty: i64,
}

/// [`random_problem`]의 효율표와 받는 단위를 바꾼 문제. 로더가 받는 표는 기본 표만이 아니다.
/// 효율이 3이나 7로 나누어지지 않는 수이면 1 ÷ 효율이 고정소수점으로 떨어지지 않는다.
pub fn odd_problem(seed: u64, size: Size, unit: i64) -> Problem {
    let table: &[i64] = match seed % 3 {
        0 => &[1000, 800, 600, 400, 200],
        1 => &[1000, 900, 700, 300, 100],
        _ => &[970, 730, 410, 130, 10],
    };
    let mut problem = random_problem(seed, size);
    for demand in &mut problem.demands {
        demand.amount -= demand.amount % unit;
        demand.unit = unit;
        for source in &mut demand.sources {
            let step = [1000, 750, 500, 250]
                .iter()
                .position(|&e| e == source.efficiency);
            source.efficiency = table[step.map_or(0, |s| s + 1)];
        }
    }
    // 허브의 저장량은 레벨에 따라 백 배까지 벌어진다(로더의 한도).
    for (index, hub) in problem.hubs.iter_mut().enumerate() {
        let scale = [1, 10, 100][(index + usize::try_from(seed % 3).expect("작다")) % 3];
        hub.storage = 10 * scale * size.scale;
        hub.stock = hub.stock.min(hub.storage * 2);
    }
    problem
}

/// 효율이 모두 1,000에 가까운 소수인 문제. 효율들의 최소공배수가 너무 커서 분배 능력을 정확히
/// 쪼개 셀 수 없다. 값이 작은 앞쪽 하나(750)는 기본 표에도 있는 것이다.
pub fn coprime_problem(seed: u64, size: Size) -> Problem {
    const TABLE: [i64; 10] = [750, 997, 991, 983, 977, 971, 967, 953, 947, 941];
    let mut problem = random_problem(seed, size);
    let sources = problem.demands.iter_mut().flat_map(|d| &mut d.sources);
    for (source, efficiency) in sources.zip(TABLE.iter().cycle()) {
        source.efficiency = *efficiency;
    }
    problem
}

/// 같은 값이 많은(퇴화된) 문제: 재고, 저장량, 분배 능력, 수송 능력, 필요한 양, 효율이 모두
/// 0이거나 같은 값 하나다. 단체법이 나아가지 못하고 맴돌기 쉬운 모양이다.
pub fn degenerate_problem(seed: u64, size: Size) -> Problem {
    let mut problem = random_problem(seed, size);
    let mut rng = SplitMix64::new(seed ^ 0x5EED);
    let unit = 10 * size.scale;
    // `zeros`‰의 확률로 0, 아니면 같은 값.
    let mut same = |zeros: u64| if rng.below(1000) < zeros { 0 } else { unit };
    let (dry, shut) = (seed % 4 * 250, seed / 4 % 4 * 250);
    for hub in &mut problem.hubs {
        hub.stock = same(dry);
        hub.storage = unit;
        hub.throughput = same(shut / 2);
    }
    for line in &mut problem.lines {
        line.capacity = same(shut);
        line.length = 1;
    }
    for demand in &mut problem.demands {
        demand.amount = same(100);
        for source in &mut demand.sources {
            source.efficiency = 1000;
        }
    }
    problem
}

/// 평면에 흩은 허브와 받을 곳. 받을 곳은 가까운 허브 몇에서 거리에 따른 효율로 받는다.
pub fn random_problem(seed: u64, size: Size) -> Problem {
    let mut rng = SplitMix64::new(seed);
    let mut below = |n: i64| {
        let n = u64::try_from(n).expect("양수");
        i64::try_from(rng.below(n)).expect("작다")
    };
    let side = 1000;
    let nodes = size.hubs + size.junctions;
    let points: Vec<(i64, i64)> = (0..nodes).map(|_| (below(side), below(side))).collect();
    let distance = |a: (i64, i64), b: (i64, i64)| (a.0 - b.0).abs().max((a.1 - b.1).abs());

    let hubs = (0..size.hubs)
        .map(|_| {
            let storage = (1 + below(5)) * 20 * size.scale;
            Hub {
                stock: below(storage * 13 / 10 + 1) * size.plenty / 1000,
                storage,
                throughput: (1 + below(5)) * 4 * size.scale * size.plenty / 1000,
            }
        })
        .collect();
    // 마디마다 앞의 마디 가운데 가장 가까운 것에 잇는다(나무).
    let mut lines: Vec<Line> = Vec::new();
    let mut connect = |a: usize, b: usize, capacity: i64| {
        let length = 1 + distance(points[a], points[b]) / 60;
        lines.push(Line {
            a,
            b,
            capacity,
            length,
        });
    };
    for b in 1..nodes {
        // 가끔 잇지 않아 무리가 갈라진다.
        if below(20) == 0 {
            continue;
        }
        let a = (0..b)
            .min_by_key(|&a| (distance(points[a], points[b]), a))
            .expect("앞에 하나는 있다");
        connect(a, b, (1 + below(4)) * 3 * size.scale);
    }
    for _ in 0..size.extra_lines {
        let a = usize::try_from(below(i64::try_from(nodes).expect("작다"))).expect("작다");
        let near = (0..nodes)
            .filter(|&b| b != a)
            .min_by_key(|&b| (distance(points[a], points[b]) + below(200), b));
        if let Some(b) = near {
            connect(a, b, (1 + below(4)) * 3 * size.scale);
        }
    }

    // 허브 하나가 맡는 넓이가 지도를 덮도록 닿는 거리를 정한다.
    let mut reach = 1;
    while reach * reach * i64::try_from(size.hubs).expect("작다") < side * side {
        reach += 1;
    }
    let demands = (0..size.demands)
        .map(|_| {
            let at = (below(side), below(side / 3));
            let mut near: Vec<(i64, usize)> = (0..size.hubs)
                .map(|d| (distance(points[d], at), d))
                .filter(|&(far, _)| far <= reach)
                .collect();
            near.sort_unstable();
            let sources = near
                .iter()
                .map(|&(far, hub)| Source {
                    hub,
                    efficiency: [1000, 1000, 750, 500, 250]
                        [usize::try_from(far * 4 / reach).expect("작다").min(4)],
                })
                .collect();
            Demand {
                amount: (1 + below(9)) * size.scale,
                unit: 1,
                sources,
                patient: false,
            }
        })
        .collect();
    Problem {
        hubs,
        junctions: size.junctions,
        lines,
        demands,
    }
}
