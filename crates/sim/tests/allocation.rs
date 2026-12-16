//! 분배 계산이 정확한 답과 같은가.
#![allow(clippy::unwrap_used)]

#[path = "common/exact.rs"]
mod exact;

use exact::{Ratio, lexicographic_maximum};
use sim::allocation::{Demand, Hub, Line, Plan, Problem, Source, fallback, solve};
use sim::testkit::allocation::{
    Size, coprime_problem, degenerate_problem, odd_problem, random_problem,
};

/// 정확한 답의 목적 값: 받을 곳마다의 양, 전체 비축, 낮은 쪽 k개 충족률의 합(k마다), 수송.
fn exact_objectives(problem: &Problem) -> Option<Vec<Ratio>> {
    let hubs = problem.hubs.len();
    let lines = problem.lines.len();
    // 변수: x…, s(hubs), f+ f-(lines), k마다 r_k와 d_ik
    let mut offsets = Vec::new();
    let mut n = 0;
    for d in &problem.demands {
        offsets.push(n);
        n += d.sources.len();
    }
    let s = n;
    let f = s + hubs;
    let r = f + 2 * lines;
    let total = r + hubs * (hubs + 1);
    let zero = || vec![Ratio::int(0); total];
    let mut rows: Vec<(Vec<Ratio>, Ratio)> = Vec::new();
    let mut goods = vec![zero(); hubs + problem.junctions];
    let mut capacity = vec![zero(); hubs];
    let mut objectives = Vec::new();
    for (demand, &o) in problem.demands.iter().zip(&offsets) {
        let mut row = zero();
        for (k, source) in demand.sources.iter().enumerate() {
            row[o + k] = Ratio::int(1);
            goods[source.hub][o + k] = Ratio::int(1);
            capacity[source.hub][o + k] = Ratio::new(1000, source.efficiency.into())?;
        }
        objectives.push(row.clone());
        rows.push((row, Ratio::int(demand.amount.into())));
    }
    for (l, line) in problem.lines.iter().enumerate() {
        for (v, sign) in [(f + 2 * l, 1), (f + 2 * l + 1, -1)] {
            goods[line.a][v] = Ratio::int(sign);
            goods[line.b][v] = Ratio::int(-sign);
        }
        let mut row = zero();
        row[f + 2 * l] = Ratio::int(1);
        row[f + 2 * l + 1] = Ratio::int(1);
        rows.push((row, Ratio::int(line.capacity.into())));
    }
    let mut kept = zero();
    for (i, d) in problem.hubs.iter().enumerate() {
        goods[i][s + i] = Ratio::int(1);
        kept[s + i] = Ratio::int(1);
        let mut row = zero();
        row[s + i] = Ratio::int(1);
        rows.push((row, Ratio::int(d.storage.into())));
    }
    objectives.push(kept);
    for (i, row) in goods.into_iter().enumerate() {
        if i < hubs {
            rows.push((row, Ratio::int(problem.hubs[i].stock.into())));
        } else {
            let negative: Option<Vec<Ratio>> = row.iter().map(|&x| Ratio::int(0).sub(x)).collect();
            rows.push((row, Ratio::int(0)));
            rows.push((negative?, Ratio::int(0)));
        }
    }
    for (row, d) in capacity.into_iter().zip(&problem.hubs) {
        rows.push((row, Ratio::int(d.throughput.into())));
    }
    for k in 0..hubs {
        let base = r + k * (hubs + 1);
        let mut objective = zero();
        objective[base] = Ratio::int(i128::try_from(k).unwrap() + 1);
        for (i, d) in problem.hubs.iter().enumerate() {
            let mut row = zero();
            row[base] = Ratio::int(1);
            row[base + 1 + i] = Ratio::int(-1);
            row[s + i] = Ratio::new(-1, d.storage.into())?;
            rows.push((row, Ratio::int(0)));
            objective[base + 1 + i] = Ratio::int(-1);
        }
        objectives.push(objective);
    }
    let mut transport = zero();
    for (l, line) in problem.lines.iter().enumerate() {
        transport[f + 2 * l] = Ratio::int((-line.length).into());
        transport[f + 2 * l + 1] = Ratio::int((-line.length).into());
    }
    objectives.push(transport);
    lexicographic_maximum(rows, objectives)
}

fn plan_objectives(problem: &Problem, plan: &Plan) -> Vec<Ratio> {
    let mut values: Vec<Ratio> = plan
        .supplies
        .iter()
        .map(|s| Ratio::int(s.iter().sum::<i64>().into()))
        .collect();
    values.push(Ratio::int(plan.stocks.iter().sum::<i64>().into()));
    let mut ratios: Vec<Ratio> = plan
        .stocks
        .iter()
        .zip(&problem.hubs)
        .map(|(&s, d)| Ratio::new(s.into(), d.storage.into()).unwrap())
        .collect();
    ratios.sort();
    let mut sum = Ratio::int(0);
    for ratio in ratios {
        sum = sum.add(ratio).unwrap();
        values.push(sum);
    }
    let transport: i64 = plan
        .flows
        .iter()
        .zip(&problem.lines)
        .map(|(f, l)| f.abs() * l.length)
        .sum();
    values.push(Ratio::int((-transport).into()));
    values
}

/// 정수로 옮기며 생길 수 있는 어긋남: 받는 양, 비축, 충족률의 합(백만분율), 수송. 양은 생산품의
/// 1,000분의 1 단위다. 충족률은 재고가 가장 작은 허브에서 열 단위만큼 어긋난 크기다.
fn allowed(problem: &Problem) -> [i128; 4] {
    let smallest = problem.hubs.iter().map(|h| h.storage).min().unwrap_or(1);
    [10, 10, 10_000_000 / i128::from(smallest), 100]
}

/// 문제를 풀어 정확한 답과 견준다.
fn compare(name: &str, problem: &Problem) {
    let plan = solve(problem);
    assert_eq!(plan.violation(problem), None, "{name}");
    assert!(plan.exact, "{name}");
    let exact = exact_objectives(problem).expect("작은 문제는 분수가 넘치지 않는다");
    let ours = plan_objectives(problem, &plan);
    let demands = problem.demands.len();
    let kept = demands;
    let transport = exact.len() - 1;
    // 목적 3과 4의 뜻은 무리마다라서, 허브가 모두 이어진 망에서만 견준다.
    let connected = is_connected(problem);
    for (i, (a, b)) in exact.iter().zip(&ours).enumerate() {
        let (stage, unit) = match i {
            i if i < demands => (0, 1),
            i if i == kept => (1, 1),
            i if i < transport => (2, 1_000_000),
            _ => (3, 1),
        };
        if stage >= 2 && !connected {
            break;
        }
        let gap = a.sub(*b).unwrap().scaled(unit).abs();
        assert!(
            gap <= allowed(problem)[stage],
            "{name}: objective {i} (stage {stage}) is off by {gap}\n{problem:#?}\n{plan:#?}"
        );
    }
}

fn is_connected(problem: &Problem) -> bool {
    let nodes = problem.hubs.len() + problem.junctions;
    let mut reached = vec![false; nodes];
    reached[0] = true;
    for _ in 0..nodes {
        for line in &problem.lines {
            let either = reached[line.a] || reached[line.b];
            (reached[line.a], reached[line.b]) = (either, either);
        }
    }
    reached.iter().all(|&r| r)
}

/// 시드마다 다른 작은 크기.
fn small(seed: u64) -> Size {
    let pick = |n: u64, shift: u32| usize::try_from((seed >> shift) % n).unwrap();
    Size {
        hubs: 2 + pick(4, 0),
        junctions: pick(2, 2),
        extra_lines: pick(3, 3),
        demands: 1 + pick(7, 1),
        scale: 1000,
        plenty: [400, 800, 1200][pick(3, 0)],
    }
}

#[test]
fn random_networks_match_the_exact_answer() {
    for seed in 0..1500 {
        compare(&format!("seed {seed}"), &random_problem(seed, small(seed)));
    }
}

/// 버리는 곳도 고른다: 이미 넘치는 다른 허브로 실어 가서 버리지 않는다.
#[test]
fn goods_are_not_carried_away_to_be_wasted() {
    compare("seed 30287", &random_problem(30287, small(30287)));
}

#[test]
fn degenerate_networks_match_the_exact_answer() {
    for seed in 0..1500 {
        let problem = degenerate_problem(seed, small(seed));
        compare(&format!("degenerate seed {seed}"), &problem);
    }
}

#[test]
fn odd_tables_and_storages_match_the_exact_answer() {
    for seed in 0..1500 {
        let problem = odd_problem(seed, small(seed), 1);
        compare(&format!("odd seed {seed}"), &problem);
    }
}

/// 단위의 배수로만 받을 때도, 높은 순위가 반올림 때문에 한 단위를 덜 받고 그것이 낮은 순위로
/// 가는 일은 없다. 정확한 답을 단위로 내린 만큼보다 적게 받았다면, 뒤의 순위도 같은
/// 허브에서 한 단위를 받지 않았다(몫이 여러 허브에 소수로 나뉜 때다. 앞 순위의 몫은 다시
/// 나누지 않는다).
#[test]
fn no_unit_slips_to_a_lower_rank() {
    const UNIT: i64 = 1000;
    let (mut short, mut total) = (0, 0);
    for seed in 0..6000 {
        let mut problem = if seed % 2 == 0 {
            random_problem(seed, small(seed))
        } else {
            odd_problem(seed, small(seed), UNIT)
        };
        for demand in &mut problem.demands {
            demand.unit = UNIT;
        }
        let plan = solve(&problem);
        assert_eq!(plan.violation(&problem), None, "seed {seed}");
        assert!(plan.exact, "seed {seed}");
        let exact = exact_objectives(&problem).expect("작은 문제는 분수가 넘치지 않는다");
        for (i, (exact, given)) in exact.iter().zip(&plan.supplies).enumerate() {
            let floor = exact.scaled(1) / i128::from(UNIT) * i128::from(UNIT);
            let given = i128::from(given.iter().sum::<i64>());
            total += 1;
            if given >= floor {
                continue;
            }
            short += 1;
            assert_eq!(given, floor - i128::from(UNIT), "seed {seed}: demand {i}");
            let hubs: Vec<usize> = problem.demands[i].sources.iter().map(|s| s.hub).collect();
            let later = problem.demands.iter().zip(&plan.supplies).skip(i + 1);
            let slipped: i64 = later
                .flat_map(|(demand, given)| demand.sources.iter().zip(given))
                .filter(|(source, _)| hubs.contains(&source.hub))
                .map(|(_, &amount)| amount)
                .sum();
            assert!(
                slipped < UNIT,
                "seed {seed}: demand {i} got {given}, not {floor}\n{problem:#?}\n{plan:#?}"
            );
        }
    }
    assert!(
        short * 100 < total,
        "{short} of {total} demands got a unit less"
    );
}

/// 큰 망은 정확한 답을 구하기 어려워, 끝까지 풀리는지와 제약만 본다.
#[test]
fn large_networks_are_solved_within_the_limits() {
    for seed in 0..60 {
        let size = Size {
            hubs: 47,
            junctions: 25,
            extra_lines: 12,
            demands: 180,
            scale: 1000,
            plenty: [150, 400, 1000, 3000][usize::try_from(seed % 4).unwrap()],
        };
        for problem in [random_problem(seed, size), degenerate_problem(seed, size)] {
            let plan = solve(&problem);
            assert_eq!(plan.violation(&problem), None, "seed {seed}");
            assert!(plan.exact, "seed {seed}");
            assert_eq!(fallback(&problem).violation(&problem), None, "seed {seed}");
        }
    }
}

/// 대체 답은 목적을 다 이루지는 못해도 제약은 모두 지킨다.
#[test]
fn the_fallback_keeps_every_limit() {
    for seed in 0..1500 {
        let problem = random_problem(seed, small(seed));
        let plan = fallback(&problem);
        assert!(!plan.exact);
        assert_eq!(plan.violation(&problem), None, "seed {seed}");
    }
}

/// 모자라게 받은 곳이 닿는 허브에서, 그보다 뒤의 순위가 더 받아 가지 않는다. 풀지 않고 준 곳
/// (`plan.solved`부터)을 본다. 모자란 곳의 수를 돌려준다.
fn assert_served_in_order(problem: &Problem, plan: &Plan, name: &str) -> usize {
    let mut short = 0;
    for (index, demand) in problem.demands.iter().enumerate().skip(plan.solved) {
        let received = plan.supplies[index].iter().sum::<i64>();
        if received == demand.amount {
            continue;
        }
        short += 1;
        // 닿는 허브에 한 단위가 남아 있는데 못 받은 것이 아니다.
        for source in &demand.sources {
            let used = |(d, given): (&Demand, &Vec<i64>)| {
                let pairs = d.sources.iter().zip(given);
                let here = pairs.filter(|(s, _)| s.hub == source.hub);
                here.map(|(s, x)| (x * 1000 + s.efficiency - 1) / s.efficiency)
                    .sum::<i64>()
            };
            let used: i64 = problem.demands.iter().zip(&plan.supplies).map(used).sum();
            let rest = problem.hubs[source.hub].throughput - used;
            let goods = plan.stocks[source.hub] + plan.wasted[source.hub];
            assert!(
                goods < demand.unit || rest * source.efficiency / 1000 < demand.unit,
                "{name}: {index}이 모자란데 허브 {}에 {goods}, 능력 {rest}가 남았다",
                source.hub
            );
        }
        for (later, other) in problem.demands.iter().enumerate().skip(index + 1) {
            for (source, &amount) in other.sources.iter().zip(&plan.supplies[later]) {
                let Some(own) = demand.sources.iter().find(|s| s.hub == source.hub) else {
                    continue;
                };
                // 생산품이든 분배 능력이든 한 단위를 못 채우는 자투리는 뺀다.
                assert!(
                    amount < demand.unit
                        || amount * own.efficiency < demand.unit * source.efficiency,
                    "{name}: {index}이 모자란데 {later}가 허브 {}에서 {amount}",
                    source.hub
                );
            }
        }
    }
    short
}

/// 풀지 않고 준 곳도 순위를 지킨다: 대체 답은 모두가, 큰 문제는 푼 뒤의 나머지가 그렇다.
#[test]
fn what_is_not_solved_is_served_in_order() {
    let mut short = 0;
    for seed in 0..1500 {
        let problem = random_problem(seed, small(seed));
        short += assert_served_in_order(&problem, &fallback(&problem), &format!("작은 {seed}"));
    }
    assert!(short > 1000, "모자란 곳이 {short}뿐이다");
    let (mut short, mut large) = (0, 0);
    for seed in 0..30 {
        let size = Size {
            hubs: 40,
            junctions: 20,
            extra_lines: 8,
            demands: 400,
            scale: 1000,
            plenty: 3000,
        };
        let mut problem = random_problem(seed, size);
        for (index, demand) in problem.demands.iter_mut().enumerate() {
            (demand.unit, demand.loose) = (1000, true);
            // 앞의 것은 조금씩 받아서, 허브가 바닥나지 않은 채로 짝이 쌓인다.
            demand.amount = if index < 200 { 1000 } else { demand.amount };
        }
        let plan = solve(&problem);
        assert!(plan.exact && plan.violation(&problem).is_none());
        large += usize::from(plan.solved < 200);
        short += assert_served_in_order(&problem, &plan, &format!("큰 {seed}"));
    }
    assert!(
        short > 100 && large > 15,
        "모자란 곳 {short}, 큰 문제 {large}"
    );
}

/// 효율표가 이상해 분배 능력을 어림으로 셀 때도 능력을 넘겨 주지 않는다.
#[test]
fn odd_efficiencies_do_not_exceed_the_throughput() {
    for seed in 0..1500 {
        let size = Size {
            demands: 12,
            ..small(seed)
        };
        let problem = coprime_problem(seed, size);
        for plan in [solve(&problem), fallback(&problem)] {
            assert_eq!(plan.violation(&problem), None, "seed {seed}");
        }
    }
}

/// 풀이가 다룰 수 없는 크기의 수를 만나면 멈추지 않고 대체 답을 낸다.
#[test]
fn numbers_out_of_range_lead_to_the_fallback() {
    let hub = |stock| Hub {
        stock,
        storage: 1 << 50,
        throughput: 1 << 40,
    };
    let problem = Problem {
        hubs: vec![hub(1 << 49), hub(0)],
        junctions: 0,
        lines: vec![Line {
            a: 0,
            b: 1,
            capacity: 1 << 49,
            length: 1 << 20,
        }],
        demands: vec![Demand {
            amount: 1000,
            unit: 1000,
            sources: vec![Source {
                hub: 1,
                efficiency: 500,
            }],
            loose: false,
        }],
    };
    let plan = solve(&problem);
    assert!(!plan.exact);
    assert_eq!(plan.violation(&problem), None);
    assert_eq!(plan.supplies, [[1000]], "대체 답도 철도로 끌어와 준다");
}
