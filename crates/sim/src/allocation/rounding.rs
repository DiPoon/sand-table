//! 고정소수점으로 푼 답을 정수로 옮긴다.
//!
//! 풀이의 값에는 작은 반올림이 섞여 있다. 여기서는 그 값을 **목표**로만 쓰고, 재고·저장량·
//! 분배 능력·수송 능력은 정수로 다시 세며 지킨다. 그래서 풀이가 조금 어긋나도 생산품이
//! 생기거나 사라지지 않는다. 풀이가 없을 때의 대체 답([`super::solve`])도 여기서 만든다.

use alloc::vec;
use alloc::vec::Vec;

use super::tableau::VALUE_ONE;
use super::{Ideal, Plan, Problem, Source};

/// 분배 능력을 세는 단위: 1의 1,000분의 1.
const FINE: i64 = 1000;

/// `amount`를 줄 때 드는 분배 능력([`FINE`] 단위, 올림).
fn load(amount: i64, source: &Source) -> i64 {
    let scaled = i128::from(amount) * i128::from(1000 * FINE);
    let efficiency = i128::from(source.efficiency);
    let load = scaled / efficiency + i128::from(scaled % efficiency != 0);
    i64::try_from(load).expect("남은 분배 능력보다 크지 않다")
}

/// 지금까지 정한 것. 언제나 제약을 지킨다.
struct Network<'a> {
    problem: &'a Problem,
    /// 마디마다 닿은 철도.
    links: Vec<Vec<usize>>,
    flows: Vec<i64>,
    /// 허브마다 남은 생산품.
    stocks: Vec<i64>,
    /// 허브마다 남은 분배 능력([`FINE`] 단위).
    throughput: Vec<i64>,
}

/// 답을 정수로 옮긴다. `ideal`이 없으면 대체 답을 만든다.
pub(super) fn realize(problem: &Problem, ideal: Option<Ideal>) -> Plan {
    let exact = ideal.is_some();
    let Ideal { supplies, flows } = ideal.unwrap_or_else(|| Ideal {
        supplies: problem
            .demands
            .iter()
            .map(|d| vec![0; d.sources.len()])
            .collect(),
        flows: vec![0; problem.lines.len()],
    });
    let mut network = Network::new(problem, &flows);

    // 풀이의 정수 부분을 먼저 모두에게 준다. 그다음에 버린 나머지를 순서대로 메운다.
    let mut given: Vec<Vec<i64>> = Vec::with_capacity(supplies.len());
    for (demand, ideal) in problem.demands.iter().zip(&supplies) {
        let mut rest = demand.amount;
        let give = |(source, &x): (&Source, &i64)| {
            let amount = network.give(source, (x / VALUE_ONE).min(rest));
            rest -= amount;
            amount
        };
        given.push(demand.sources.iter().zip(ideal).map(give).collect());
    }
    for ((demand, ideal), given) in problem.demands.iter().zip(&supplies).zip(&mut given) {
        let target = if exact {
            // 가까운 정수로. 풀이가 다 준 것은 여기서도 다 준다.
            (ideal.iter().sum::<i64>() + VALUE_ONE / 2) / VALUE_ONE
        } else {
            demand.amount
        };
        let mut short = target.min(demand.amount) - given.iter().sum::<i64>();
        for (given, source) in given.iter_mut().zip(&demand.sources) {
            let wanted = short.min(network.deliverable(source));
            network.pull(source.hub, wanted - network.stocks[source.hub]);
            let amount = network.give(source, wanted);
            *given += amount;
            short -= amount;
        }
        // 단위에 못 미치는 자투리는 돌려놓는다.
        let mut scrap = given.iter().sum::<i64>() % demand.unit;
        for (given, source) in given.iter_mut().zip(&demand.sources) {
            let back = scrap.min(*given);
            *given -= back;
            scrap -= back;
            network.stocks[source.hub] += back;
        }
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
        let mut network = Self {
            problem,
            links,
            flows,
            stocks: balance,
            throughput: problem.hubs.iter().map(|h| h.throughput * FINE).collect(),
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
        let most = i128::from(self.throughput[source.hub]) * i128::from(source.efficiency)
            / i128::from(1000 * FINE);
        i64::try_from(most).expect("효율은 1 이하라 분배 능력을 넘지 않는다")
    }

    /// 허브에서 많아야 `amount`를 준다. 남은 재고와 분배 능력 안에서 준 양을 돌려준다.
    fn give(&mut self, source: &Source, amount: i64) -> i64 {
        let amount = amount
            .min(self.stocks[source.hub])
            .min(self.deliverable(source))
            .max(0);
        self.stocks[source.hub] -= amount;
        self.throughput[source.hub] -= load(amount, source);
        amount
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
