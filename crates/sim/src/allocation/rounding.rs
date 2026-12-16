//! 고정소수점으로 푼 답을 정수로 옮긴다.
//!
//! 풀이의 값에는 작은 반올림이 섞여 있다. 여기서는 그 값을 **목표**로만 쓰고, 재고·저장량·
//! 분배 능력·수송 능력은 정수로 다시 세며 지킨다. 그래서 풀이가 조금 어긋나도 생산품이
//! 생기거나 사라지지 않는다. 풀이가 없을 때의 대체 답([`super::solve`])도 여기서 만든다.

use alloc::vec;
use alloc::vec::Vec;

use super::tableau::VALUE_ONE;
use super::{Demand, Ideal, Plan, Problem, Source};

/// 분배 능력을 세는 잣대. 1을 주는 데 `1 ÷ 효율`이 드는데, 나누어떨어지지 않는다고 줄 때마다
/// 올려 세면 160을 딱 채우는 답도 160.000001이 되어 한 단위를 덜 주게 된다. 그래서 능력 1을
/// 효율들의 최소공배수만큼으로 쪼개 센다. 그러면 어느 효율이든 정수로 떨어진다.
struct Meter {
    /// 능력 1을 나눈 수.
    parts: i128,
}

impl Meter {
    /// 최소공배수가 이보다 크면(효율이 여럿이고 서로소에 가까우면) 여기서 멈추고 내려 센다.
    /// 올려 세면 딱 맞는 답에서 다시 한 단위를 덜 준다. 1을 줄 때마다 능력의 10^21분의 1이 안
    /// 되게 덜 세므로, 가장 많은 양(10^11)을 나눠 줘도 능력을 10^-10 넘게 넘기지 않는다.
    const FINEST: i128 = 1_000_000_000_000_000_000_000;

    fn of(problem: &Problem) -> Self {
        let mut parts: i128 = 1;
        for source in problem.demands.iter().flat_map(|d| &d.sources) {
            let efficiency = i128::from(source.efficiency);
            if parts % efficiency != 0 {
                parts *= efficiency / greatest_common_divisor(parts, efficiency);
            }
            if parts > Self::FINEST {
                return Self {
                    parts: Self::FINEST,
                };
            }
        }
        Self { parts }
    }

    /// 분배 능력 `amount`.
    fn throughput(&self, amount: i64) -> i128 {
        i128::from(amount) * self.parts
    }

    /// 이 효율로 1을 줄 때 드는 능력.
    fn weight(&self, source: &Source) -> i128 {
        let efficiency = i128::from(source.efficiency);
        1000 * self.parts / efficiency
    }
}

fn greatest_common_divisor(mut a: i128, mut b: i128) -> i128 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

/// 지금까지 정한 것. 언제나 제약을 지킨다.
struct Network<'a> {
    problem: &'a Problem,
    /// 마디마다 닿은 철도.
    links: Vec<Vec<usize>>,
    flows: Vec<i64>,
    /// 허브마다 남은 생산품.
    stocks: Vec<i64>,
    meter: Meter,
    /// 허브마다 남은 분배 능력([`Meter`]로 센 것).
    throughput: Vec<i128>,
    /// 허브마다, 철도로 더 끌어올 것이 없는가([`Network::serve`]).
    dry: Vec<bool>,
}

/// 답을 정수로 옮긴다. 풀지 않은 받을 곳에는 남은 것을 순위대로 준다. `ideal`이 없으면 모두 그렇게
/// 준 대체 답이다.
pub(super) fn realize(problem: &Problem, ideal: Option<Ideal>) -> Plan {
    let exact = ideal.is_some();
    let Ideal { supplies, flows } = ideal.unwrap_or_else(|| Ideal {
        supplies: Vec::new(),
        flows: vec![0; problem.lines.len()],
    });
    let solved = supplies.len();
    let mut network = Network::new(problem, &flows);

    // 풀이의 정수 부분을 먼저 모두에게 준다. 그다음에 버린 나머지를 순서대로 메운다.
    let mut given: Vec<Vec<i64>> = Vec::with_capacity(problem.demands.len());
    for (demand, ideal) in problem.demands.iter().zip(&supplies) {
        let mut rest = demand.amount;
        let give = |(source, &x): (&Source, &i64)| {
            let amount = network.give(source, (x / VALUE_ONE).min(rest));
            rest -= amount;
            amount
        };
        given.push(demand.sources.iter().zip(ideal).map(give).collect());
    }
    for (index, (demand, ideal)) in problem.demands.iter().zip(&supplies).enumerate() {
        // 가까운 정수로, 그다음 단위의 배수로 내린다.
        let target = (ideal.iter().sum::<i64>() + VALUE_ONE / 2) / VALUE_ONE;
        let target = target.min(demand.amount);
        let target = target - target % demand.unit;
        // 뒤의 사람이 아니라 이 사람부터 다 채운다. 몇 단위가 모자라 앞의 순위가 덜 받으면 안 된다.
        let (first, later) = given.split_at_mut(index + 1);
        let given = &mut first[index];
        let later_demands = &problem.demands[index + 1..];
        let mut short = target - given.iter().sum::<i64>();
        short -= network.top_up(&demand.sources, given, short);
        for (other, taken) in later_demands.iter().zip(later).rev() {
            if short <= 0 {
                break;
            }
            if taken.iter().all(|&amount| amount == 0) {
                continue;
            }
            network.take_back(&demand.sources, &other.sources, taken, short);
            short -= network.top_up(&demand.sources, given, short);
        }
        // 목표보다 많거나 단위에 못 미치는 자투리는 돌려놓는다.
        let total = given.iter().sum::<i64>();
        let scrap = total - (total - total % demand.unit).min(target);
        network.return_goods(&demand.sources, given, scrap);
    }
    // 단위로 내리고 남은 자투리도 모이면 한 단위가 된다. 모자란 곳에 다시 순위대로 준다.
    for (demand, given) in problem.demands.iter().zip(&mut given) {
        let short = demand.amount - given.iter().sum::<i64>();
        if short >= demand.unit {
            let more = network.serve(demand, short);
            given.iter_mut().zip(more).for_each(|(g, m)| *g += m);
        }
    }
    for demand in &problem.demands[solved..] {
        given.push(network.serve(demand, demand.amount));
    }

    let mut stocks = network.stocks;
    let mut wasted = vec![0; stocks.len()];
    for ((stock, wasted), hub) in stocks.iter_mut().zip(&mut wasted).zip(&problem.hubs) {
        *wasted = (*stock - hub.storage).max(0);
        *stock -= *wasted;
    }
    Plan {
        supplies: given,
        flows: network.flows,
        stocks,
        wasted,
        solved,
        exact,
    }
}

impl<'a> Network<'a> {
    /// 풀이의 흐름을 정수로 옮긴 망. 0 쪽으로 버리므로 수송 능력을 넘지 않는다.
    fn new(problem: &'a Problem, flows: &[i64]) -> Self {
        let hubs = problem.hubs.len();
        let mut links = vec![Vec::new(); hubs + problem.junctions];
        let flows: Vec<i64> = flows.iter().map(|f| f / VALUE_ONE).collect();
        // 마디마다 들어온 것 − 나간 것. 허브에서는 남은 생산품이 된다.
        let mut balance: Vec<i64> = problem.hubs.iter().map(|hub| hub.stock).collect();
        balance.resize(hubs + problem.junctions, 0);
        for (index, (line, &flow)) in problem.lines.iter().zip(&flows).enumerate() {
            links[line.a].push(index);
            links[line.b].push(index);
            balance[line.a] -= flow;
            balance[line.b] += flow;
        }
        let meter = Meter::of(problem);
        let mut network = Self {
            problem,
            links,
            flows,
            dry: vec![false; hubs],
            stocks: balance,
            throughput: problem
                .hubs
                .iter()
                .map(|h| meter.throughput(h.throughput))
                .collect(),
            meter,
        };
        network.settle();
        network
    }

    /// 버림 때문에 어긋난 몇 단위를 없앤다. 갈림길에는 남지도 모자라지도 않아야 하고, 허브는
    /// 모자라지 않아야 한다. 남으면 들어오는 흐름을, 모자라면 나가는 흐름을 줄인다. 어긋남은
    /// 이웃으로 옮겨 가다가 허브의 재고에 흡수된다.
    ///
    /// 흐름은 줄기만 하므로 수송 능력을 넘지 않고, 줄 때마다 흐름의 합이 작아지므로 끝난다.
    fn settle(&mut self) {
        let hubs = self.problem.hubs.len();
        let balance = &mut self.stocks;
        let settled = |node: usize, left: i64| left == 0 || (node < hubs && left > 0);
        let mut pending: Vec<usize> = (0..balance.len()).collect();
        while let Some(node) = pending.pop() {
            for &l in &self.links[node] {
                if settled(node, balance[node]) {
                    break;
                }
                let line = &self.problem.lines[l];
                // 이 마디로 들어오는 흐름(나가면 음수).
                let (other, sign) = if line.b == node {
                    (line.a, 1)
                } else {
                    (line.b, -1)
                };
                let inflow = sign * self.flows[l];
                let cut = if balance[node] > 0 {
                    balance[node].min(inflow.max(0))
                } else {
                    balance[node].max(inflow.min(0))
                };
                if cut != 0 {
                    self.flows[l] -= sign * cut;
                    balance[node] -= cut;
                    balance[other] += cut;
                    pending.push(other);
                }
            }
            debug_assert!(settled(node, balance[node]), "흐름을 줄이면 늘 맞는다");
        }
        balance.truncate(hubs);
    }

    /// 허브의 남은 분배 능력으로 줄 수 있는 가장 많은 양.
    fn deliverable(&self, source: &Source) -> i64 {
        let most = self.throughput[source.hub] / self.meter.weight(source);
        i64::try_from(most).expect("효율은 1 이하라 분배 능력을 넘지 않는다")
    }

    /// 허브에서 많아야 `amount`를 준다. 남은 재고와 분배 능력 안에서 준 양을 돌려준다.
    fn give(&mut self, source: &Source, amount: i64) -> i64 {
        let amount = amount
            .min(self.stocks[source.hub])
            .min(self.deliverable(source))
            .max(0);
        self.stocks[source.hub] -= amount;
        self.throughput[source.hub] -= i128::from(amount) * self.meter.weight(source);
        amount
    }

    /// 닿는 허브들에서 많아야 `short`를 더 준다. 허브에 없으면 철도로 끌어온다. 더 준 양을
    /// 돌려준다.
    fn top_up(&mut self, sources: &[Source], given: &mut [i64], short: i64) -> i64 {
        let mut added = 0;
        for (given, source) in given.iter_mut().zip(sources) {
            let wanted = (short - added).min(self.deliverable(source));
            self.pull(source.hub, wanted - self.stocks[source.hub]);
            let amount = self.give(source, wanted);
            *given += amount;
            added += amount;
        }
        added
    }

    /// 받을 곳 하나에 남은 것에서 많아야 `short`를 줄 수 있는 만큼 준다. 닿는 허브에 있는 것부터 주고,
    /// 모자라면 철도로 끌어온다. 순위대로 부른다.
    fn serve(&mut self, demand: &Demand, mut short: i64) -> Vec<i64> {
        let sources = &demand.sources;
        let mut given: Vec<i64> = sources
            .iter()
            .map(|source| {
                let amount = self.give(source, short);
                short -= amount;
                amount
            })
            .collect();
        for (given, source) in given.iter_mut().zip(sources) {
            let wanted = short.min(self.deliverable(source));
            if wanted <= 0 || self.dry[source.hub] {
                continue;
            }
            self.pull(source.hub, wanted);
            let amount = self.give(source, wanted);
            // 끌어올 것이 없었으면 다음에도 거의 없다. 그 뒤로 허브에 느는 것은 돌려놓은 자투리뿐이다.
            self.dry[source.hub] = amount < wanted;
            *given += amount;
            short -= amount;
        }
        let total = given.iter().sum::<i64>();
        self.return_goods(sources, &mut given, total % demand.unit);
        given
    }

    /// 뒤의 순위가 `sources`와 같은 허브에서 받은 것을 `short`를 메울 만큼 돌려받는다. 먼 곳에
    /// 주는 데는 분배 능력이 더 들므로, 넉넉히 같은 양의 능력이 풀리도록 받는다.
    fn take_back(&mut self, sources: &[Source], other: &[Source], taken: &mut [i64], short: i64) {
        for (taken, from) in taken.iter_mut().zip(other) {
            let Some(to) = sources.iter().find(|s| s.hub == from.hub) else {
                continue;
            };
            let worth = short * from.efficiency / to.efficiency + 1;
            self.release(from, taken, worth.max(short));
        }
    }

    /// 준 것 가운데 많아야 `amount`를 물린다. 생산품과 분배 능력이 허브로 돌아온다. 물린 양을
    /// 돌려준다.
    fn release(&mut self, source: &Source, given: &mut i64, amount: i64) -> i64 {
        let amount = amount.min(*given);
        self.throughput[source.hub] += i128::from(amount) * self.meter.weight(source);
        self.stocks[source.hub] += amount;
        *given -= amount;
        amount
    }

    /// 준 것 가운데 `scrap`만큼을 허브에 돌려놓는다.
    fn return_goods(&mut self, sources: &[Source], given: &mut [i64], mut scrap: i64) {
        for (given, source) in given.iter_mut().zip(sources) {
            scrap -= self.release(source, given, scrap);
        }
    }

    /// 다른 허브의 남은 생산품을 남은 수송 능력으로 `to`에 많아야 `wanted`만큼 끌어온다.
    /// 가까운(구간 수가 적은) 허브부터 끌어온다(너비 우선 탐색).
    fn pull(&mut self, to: usize, mut wanted: i64) {
        while wanted > 0 {
            let Some(via) = self.route_from_stock(to) else {
                return;
            };
            // 생산품이 있는 허브에서 `to`까지의 길을 따라간다.
            let from = via.from;
            let mut amount = wanted.min(self.stocks[from]);
            for &(l, sign) in &via.path {
                amount = amount.min(self.problem.lines[l].capacity - sign * self.flows[l]);
            }
            for &(l, sign) in &via.path {
                self.flows[l] += sign * amount;
            }
            self.stocks[from] -= amount;
            self.stocks[to] += amount;
            wanted -= amount;
        }
    }

    /// 생산품이 남은 가장 가까운 허브에서 `to`까지, 수송 능력이 남은 길.
    fn route_from_stock(&self, to: usize) -> Option<Route> {
        let hubs = self.problem.hubs.len();
        // 마디마다 `to`로 가는 다음 구간과, 그 구간을 `a`에서 `b`로 지나면 +1.
        let mut toward: Vec<Option<(usize, i64)>> = vec![None; self.links.len()];
        let mut reached = vec![false; self.links.len()];
        reached[to] = true;
        let mut queue = vec![to];
        let mut next = 0;
        while let Some(&here) = queue.get(next) {
            next += 1;
            if here != to && here < hubs && self.stocks[here] > 0 {
                let mut path = Vec::new();
                let mut node = here;
                while let Some((l, sign)) = toward[node] {
                    path.push((l, sign));
                    let line = &self.problem.lines[l];
                    node = if sign > 0 { line.b } else { line.a };
                }
                return Some(Route { from: here, path });
            }
            for &l in &self.links[here] {
                let line = &self.problem.lines[l];
                let (other, sign) = if line.b == here {
                    (line.a, 1)
                } else {
                    (line.b, -1)
                };
                if !reached[other] && sign * self.flows[l] < line.capacity {
                    reached[other] = true;
                    toward[other] = Some((l, sign));
                    queue.push(other);
                }
            }
        }
        None
    }
}

/// [`Network::route_from_stock`]의 답.
struct Route {
    from: usize,
    /// (구간, `a`에서 `b`로 지나면 +1, 거꾸로면 −1). 떠나는 쪽부터.
    path: Vec<(usize, i64)>,
}
