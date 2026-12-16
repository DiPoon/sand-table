//! 분배 계산: 한 진영이 한 틱에 생산품을 어디서 어디로 얼마나 보내는가(docs/economy.md §6).
//!
//! 입력은 허브, 허브 사이의 철도, 우선순위 순으로 늘어놓은 받을 곳이다([`Problem`]). 답은 다음
//! 목적을 **앞의 것부터** 이룬다([`Plan`]). 뒤의 목적을 위해 앞의 것을 손해 보지 않는다.
//!
//! 1. 받을 곳마다 받는 양을 우선순위 순서대로 가장 많게.
//! 2. 주고 남은 생산품 가운데 쌓지 못해 버리는 양을 가장 적게.
//! 3. 철도로 이어진 허브들의 재고 충족률(재고 ÷ 최대 저장량)을 고르게. 가장 낮은 곳부터
//!    될 수 있는 대로 높인다.
//! 4. 나른 양 × 간선 수의 합을 가장 작게.
//!
//! ## 왜 가까운 허브부터 주면 안 되는가
//!
//! 받을 곳 가가 허브 1과 2에 모두 닿고 나는 허브 1에만 닿을 때, 가에게 허브 1의 것을 주면
//! 나가 굶는다. 가에게 줄 양은 그대로 두고 허브 2에서 주도록 바꿔야 한다. 게다가 먼 곳에 주면
//! 허브의 분배 능력이 더 들어서(1을 주는 데 1 ÷ 효율), 흔히 쓰는 최대 유량(max flow)으로는
//! 풀리지 않는다. 그래서 선형계획으로 놓고 단체법으로 푼다(`allocation/tableau.rs`의 설명).
//!
//! ## 읽는 순서
//!
//! 1. [`Problem`]과 [`Plan`]: 무엇을 받고 무엇을 내는가.
//! 2. [`solve`]와 `Solver`: 목적을 하나씩 푸는 차례.
//! 3. `allocation/tableau.rs`: 목적 하나를 푸는 표.
//! 4. `allocation/rounding.rs`: 고정소수점의 답을 정수로 옮긴다. 제약은 여기서 정확히 지킨다.
//!
//! 정확한 답(분수로 푼 것)과 같은지는 `tests/allocation.rs`가 무작위 망으로 본다.
//!
//! ## 어림
//!
//! 받을 곳이 많으면 목적 3과 4에서 "누가 어느 허브에서 받는가"까지 함께 고르는 데 시간이 다 든다.
//! 그래서 고를 것이 `MOST_CHOICES`보다 많으면 그것을 목적 2까지의 답에 고정하고, 3과 4는 철도의
//! 흐름만으로 푼다. 받는 양과 버리는 양(목적 1과 2)은 달라지지 않는다(정수로 옮기는 반올림 말고는).
//!
//! 목적 1은 어림하지 않는다. 대신 짝이 `MOST_OPEN`보다 많아지면 그 뒤의, 기다려도 되는 받을 곳은 이번
//! 틱에 나눠 주지 않는다([`Plan::waiting`]). 앞의 순위가 덜 받는 일은 없다.

use alloc::vec;
use alloc::vec::Vec;

mod rounding;
mod tableau;

use tableau::{ONE, Place, Tableau, UNBOUNDED, Var, div};

/// 목적 1에서 함께 살펴보는, 받을 곳과 허브의 짝의 최대 수. 이만큼 찼으면 기다려도 되는 받을 곳
/// ([`Demand::patient`])은 이번 틱에 나눠 주지 않는다. 허브가 바닥나
/// 이미 정해진 짝은 세지 않는다.
///
/// 짝이 수천이면 걸음마다 1ms가 들고, 반올림이 쌓여 풀이가 깨지기도 한다. 생성 지도의 일 하나에
/// 닿는 허브가 여섯쯤이라 40~55곳이 함께 받는다.
const MOST_OPEN: usize = 300;

/// 목적 3과 4에서 함께 고르는 짝의 최대 수. 넘으면 짝마다 주는 양을 고정한다.
const MOST_CHOICES: usize = 100;

/// 생산품을 쌓고 나눠 주는 허브.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hub {
    /// 이번 틱에 쓸 수 있는 생산품: 있던 재고 + 이번에 집결한 양. 저장량보다 많을 수 있다.
    pub stock: i64,
    /// 최대 저장량.
    pub storage: i64,
    /// 틱당 분배 능력.
    pub throughput: i64,
}

/// 허브나 갈림길 사이의 철도. 양 끝은 허브의 번호이거나, 허브 수 + 갈림길의 번호다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    /// 한쪽 끝.
    pub a: usize,
    /// 다른 쪽 끝.
    pub b: usize,
    /// 틱당 수송 능력. 양방향이 나눠 쓴다.
    pub capacity: i64,
    /// 지나는 간선의 수.
    pub length: i64,
}

/// 받을 곳에 닿는 허브 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    /// 허브의 번호.
    pub hub: usize,
    /// 분배 효율(‰, 1~1000). 1을 주는 데 분배 능력이 1000 ÷ 효율만큼 든다.
    pub efficiency: i64,
}

/// 생산품을 받을 곳.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Demand {
    /// 받으려는 양. `unit`의 배수다.
    pub amount: i64,
    /// 받는 양의 단위. 이것의 배수로만 받는다(1 이상).
    pub unit: i64,
    /// 닿는 허브들. 어디서 받든 결과가 같으면 앞의 것에서 받는다.
    pub sources: Vec<Source>,
    /// 문제가 너무 크면 이번 틱에는 기다려도 되는가([`Plan::waiting`]).
    pub patient: bool,
}

/// 한 진영의 한 틱의 문제.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Problem {
    /// 가동 중인 허브.
    pub hubs: Vec<Hub>,
    /// 허브가 없는 갈림길의 수.
    pub junctions: usize,
    /// 쓸 수 있는 철도.
    pub lines: Vec<Line>,
    /// 받을 곳. 우선순위 순.
    pub demands: Vec<Demand>,
}

impl Problem {
    /// 철도로 이어진 허브의 무리. 이어진 곳이 없는 허브는 혼자 한 무리다.
    pub fn connected_hubs(&self) -> Vec<Vec<usize>> {
        // 마디마다 같은 무리의, 번호가 더 작은 마디를 가리킨다(서로소 집합, union-find).
        let mut parent: Vec<usize> = (0..self.hubs.len() + self.junctions).collect();
        fn root(parent: &mut [usize], mut node: usize) -> usize {
            while parent[node] != node {
                parent[node] = parent[parent[node]];
                node = parent[node];
            }
            node
        }
        for line in &self.lines {
            let (a, b) = (root(&mut parent, line.a), root(&mut parent, line.b));
            parent[a.max(b)] = a.min(b);
        }
        let mut groups = vec![Vec::new(); parent.len()];
        for hub in 0..self.hubs.len() {
            groups[root(&mut parent, hub)].push(hub);
        }
        groups.retain(|group| !group.is_empty());
        groups
    }
}

/// [`Problem`]의 답.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// 받을 곳마다, 그 [`Demand::sources`]마다 준 양.
    pub supplies: Vec<Vec<i64>>,
    /// 철도마다 `a`에서 `b`로 나른 양. 거꾸로면 음수다.
    pub flows: Vec<i64>,
    /// 허브마다 주고 나르고 남은 재고.
    pub stocks: Vec<i64>,
    /// 허브마다 쌓지 못해 사라진 양.
    pub wasted: Vec<i64>,
    /// 받을 곳마다, 이번 틱에는 차례가 오지 않아 나눠 주지 않았는가. 하나가 기다리면 그 뒤의, 기다려도
    /// 되는 받을 곳은 모두 기다린다.
    pub waiting: Vec<bool>,
    /// 단체법으로 푼 답인가. 거짓이면 계산이 한도를 넘어 [`solve`]의 대체 답을 쓴 것이다.
    pub exact: bool,
}

/// 문제를 푼다. 계산이 걸음 수나 수의 크기의 한도를 넘으면(`allocation/tableau.rs`의 설명)
/// 풀던 것을 버리고 [`fallback`]을 쓴다.
pub fn solve(problem: &Problem) -> Plan {
    let Some(ideal) = Solver::new(problem).run(MOST_CHOICES) else {
        return fallback(problem);
    };
    let plan = rounding::realize(problem, Some(ideal));
    debug_assert_eq!(plan.violation(problem), None);
    plan
}

/// 목적을 다 이루지는 못해도 제약은 모두 지키는 대체 답: 우선순위 순서대로, 닿는 허브의 앞의
/// 것부터, 모자라면 철도로 끌어와 준다. 비축을 고르게 나르지는 않는다.
pub fn fallback(problem: &Problem) -> Plan {
    let plan = rounding::realize(problem, None);
    debug_assert_eq!(plan.violation(problem), None);
    plan
}

impl Plan {
    /// 이 답이 어기는 제약. 없으면 `None`이다.
    pub fn violation(&self, problem: &Problem) -> Option<&'static str> {
        let hubs = problem.hubs.len();
        // 마디마다 들어온 것 − 나간 것. 모두 0이어야 생산품이 생기거나 사라지지 않은 것이다.
        let mut balance = vec![0; hubs + problem.junctions];
        for (i, hub) in problem.hubs.iter().enumerate() {
            let (stock, wasted) = (self.stocks[i], self.wasted[i]);
            balance[i] = hub.stock - stock - wasted;
            if !(0..=hub.storage).contains(&stock) || wasted < 0 {
                return Some("storage");
            }
            if wasted > 0 && stock < hub.storage {
                return Some("waste below the storage limit");
            }
        }
        for (line, &flow) in problem.lines.iter().zip(&self.flows) {
            if flow.abs() > line.capacity {
                return Some("line capacity");
            }
            balance[line.a] -= flow;
            balance[line.b] += flow;
        }
        // 허브마다 쓴 분배 능력(1,000,000분의 1 단위).
        let mut used = vec![0_i128; hubs];
        for (demand, given) in problem.demands.iter().zip(&self.supplies) {
            let total: i64 = given.iter().sum();
            if total > demand.amount || total % demand.unit != 0 {
                return Some("demand");
            }
            for (source, &amount) in demand.sources.iter().zip(given) {
                if amount < 0 {
                    return Some("negative supply");
                }
                balance[source.hub] -= amount;
                let load = i128::from(amount) * 1_000_000_000;
                used[source.hub] += load / i128::from(source.efficiency);
            }
        }
        let over = |(hub, &used): (&Hub, &i128)| used > i128::from(hub.throughput) * 1_000_000;
        if problem.hubs.iter().zip(&used).any(over) {
            return Some("throughput");
        }
        balance.iter().any(|&b| b != 0).then_some("conservation")
    }
}

/// 정수로 옮기기 전의 답. 값은 [`tableau::VALUE_ONE`]을 1로 하는 고정소수점이다.
struct Ideal {
    supplies: Vec<Vec<i64>>,
    waiting: Vec<bool>,
    flows: Vec<i64>,
}

/// 철도 하나의 흐름을 나타내는 변수.
struct Flow {
    /// `a`에서 `b`로 흐르는 양. `flipped`면 `b`에서 `a`로 흐르는 양이다.
    forward: Var,
    flipped: bool,
    /// 거꾸로 흐르는 양. 목적 4에서 흐름의 크기를 재려고 나눈다.
    back: Option<Var>,
}

/// 문제의 변수들과 표.
struct Solver<'a> {
    problem: &'a Problem,
    table: Tableau,
    /// 허브마다 남는 생산품.
    left: Vec<Var>,
    /// 허브마다 남는 분배 능력.
    spare: Vec<Var>,
    flows: Vec<Flow>,
    /// 받을 곳마다, 허브마다 주는 양. 줄 수 없으면 `None`.
    supplies: Vec<Vec<Option<Var>>>,
    /// 받을 곳마다, 이번에는 건너뛰었는가.
    waiting: Vec<bool>,
    /// 받을 곳을 놓기 전의 열의 수(철도들).
    bare: usize,
    /// 짝이 다 찼는가. 그 뒤로는 기다려도 되는 받을 곳을 건너뛴다.
    full: bool,
}

impl<'a> Solver<'a> {
    /// 아무것도 주지도 나르지도 않는 처음 답에서 시작한다. 이 답은 제약을 모두 지킨다.
    fn new(problem: &'a Problem) -> Self {
        let (hubs, lines) = (problem.hubs.len(), problem.lines.len());
        let sources: usize = problem.demands.iter().map(|d| d.sources.len()).sum();
        let mut table = Tableau::with_capacity(
            3 * hubs + problem.junctions + problem.demands.len() + 4,
            2 * (hubs + lines) + sources + 4,
        );
        let left: Vec<Var> = problem
            .hubs
            .iter()
            .map(|hub| {
                let stock = table.whole(hub.stock.into());
                table.add_row(stock, 0, UNBOUNDED)
            })
            .collect();
        let spare = problem
            .hubs
            .iter()
            .map(|hub| {
                let throughput = table.whole(hub.throughput.into());
                table.add_row(throughput, 0, UNBOUNDED)
            })
            .collect();
        // 갈림길에는 쌓을 수 없다. 들어온 만큼 나간다.
        let mut nodes = left.clone();
        nodes.extend((0..problem.junctions).map(|_| table.add_row(0, 0, 0)));
        let flows = problem
            .lines
            .iter()
            .map(|line| {
                let capacity = table.whole(line.capacity.into());
                let ends = [(nodes[line.a], ONE), (nodes[line.b], -ONE)];
                Flow {
                    forward: table.add_column(0, -capacity, capacity, &ends),
                    flipped: false,
                    back: None,
                }
            })
            .collect();
        Self {
            problem,
            bare: table.live_columns(),
            table,
            left,
            spare,
            flows,
            supplies: Vec::with_capacity(problem.demands.len()),
            waiting: Vec::with_capacity(problem.demands.len()),
            full: false,
        }
    }

    /// 네 목적을 차례로 푼다. 계산이 한도를 넘으면 `None`이다. `choices`는 [`MOST_CHOICES`]이고,
    /// 어림하지 않은 답과 견주는 검사만 다른 값을 준다.
    fn run(mut self, choices: usize) -> Option<Ideal> {
        for demand in &self.problem.demands {
            self.supply(demand);
        }
        self.keep();
        let given = || self.supplies.iter().flatten().copied().flatten();
        if self.table.count_columns(given()) > choices {
            self.table.freeze_columns(given());
        }
        for group in self.problem.connected_hubs() {
            if group.len() > 1 {
                self.level(&group);
            }
        }
        self.shorten();
        if self.table.is_broken() {
            return None;
        }

        let value = |var: Var| self.table.variable(var).value;
        Some(Ideal {
            supplies: self
                .supplies
                .iter()
                .map(|given| given.iter().map(|x| x.map_or(0, value)).collect())
                .collect(),
            waiting: self.waiting,
            flows: self
                .flows
                .iter()
                .map(|flow| {
                    let net = value(flow.forward) - flow.back.map_or(0, value);
                    if flow.flipped { -net } else { net }
                })
                .collect(),
        })
    }

    /// 목적 1: 받을 곳 하나에 될 수 있는 대로 많이 준다(못 받는 양을 가장 작게).
    fn supply(&mut self, demand: &Demand) {
        let table = &mut self.table;
        let mut given = vec![None; demand.sources.len()];
        self.full |= table.live_columns() > self.bare + MOST_OPEN;
        let wait = demand.patient && self.full;
        self.waiting.push(wait);
        if demand.amount > 0 && !wait && !table.is_broken() {
            let amount = table.whole(demand.amount.into());
            let missing = table.add_row(amount, 0, amount);
            for (slot, source) in given.iter_mut().zip(&demand.sources) {
                let (left, spare) = (self.left[source.hub], self.spare[source.hub]);
                // 얼었으면, 여기서 더 꺼내는 만큼 앞의 누군가가 덜 받는다.
                let taken = |var| table.variable(var).place == Place::Frozen;
                if taken(left) || taken(spare) {
                    continue;
                }
                let load = div(1000, source.efficiency);
                let parts = [(left, ONE), (spare, load), (missing, ONE)];
                *slot = Some(table.add_column(0, 0, UNBOUNDED, &parts));
            }
            table.improve(missing, false);
            for &x in given.iter().flatten() {
                table.release_if_fixed(x);
            }
            table.release_if_fixed(missing);
        }
        self.supplies.push(given);
    }

    /// 목적 2: 쌓지 못하고 버리는 양의 합을 가장 작게.
    fn keep(&mut self) {
        let table = &mut self.table;
        let excess = |table: &Tableau, left: Var, hub: &Hub| {
            i128::from(table.variable(left).value)
                - i128::from(hub.storage) * i128::from(tableau::VALUE_ONE)
        };
        let hubs = || self.left.iter().copied().zip(&self.problem.hubs);
        let overflows = hubs().any(|(left, hub)| excess(table, left, hub) > 0);
        // `남는 양 = 쌓는 양 + 버리는 양`으로 나눈다. 한 곳이라도 넘치면 모든 허브에서 나눈다: 지금
        // 넘친 곳이 아니라 다른 곳에서 버리는 편이 덜 나르는 것일 수 있다.
        let mut wasted = Vec::new();
        let mut total: i128 = 0;
        for (left, hub) in hubs() {
            let storage = table.whole(hub.storage.into());
            let excess = table.variable(left).value - storage;
            table.variable_mut(left).high = storage;
            if excess > 0 && matches!(table.variable(left).place, Place::Row(_)) {
                table.variable_mut(left).value = storage;
                wasted.push((table.split(left, excess, 0, UNBOUNDED), ONE));
                total += i128::from(excess);
            } else if overflows && table.variable(left).place != Place::Frozen {
                wasted.push((table.add_column(0, 0, UNBOUNDED, &[(left, ONE)]), ONE));
            }
        }
        if overflows {
            let total = table.limited(total);
            let sum = table.add_sum(&wasted, total, 0, UNBOUNDED);
            table.improve(sum, false);
            table.release_if_fixed(sum);
        }
    }

    /// 목적 3: 무리 안의 재고 충족률을 낮은 곳부터 높인다.
    ///
    /// 모든 허브의 충족률이 수위(`level`) 이상이라는 조건을 걸고 수위를 될 수 있는 대로 올린다.
    /// 더 오르지 못하게 막는 허브는 그 높이에 얼고, 나머지끼리 다시 올린다. 남은 허브가 없을
    /// 때까지 되풀이한다.
    fn level(&mut self, group: &[usize]) {
        let table = &mut self.table;
        if table.is_broken() {
            return;
        }
        let storage = |hub: usize| self.problem.hubs[hub].storage;
        let largest = group.iter().map(|&h| storage(h)).max().unwrap_or(0);
        // (남는 양, 저장량 ÷ 가장 큰 저장량). 이미 정해진 허브는 뺀다.
        let free: Vec<(Var, i64)> = group
            .iter()
            .filter(|&&h| storage(h) > 0 && table.is_free(self.left[h]))
            .map(|&h| (self.left[h], div(storage(h), largest)))
            .collect();
        // 수위는 가장 큰 허브의 재고로 잰다: 허브의 재고 = 비율 × 수위 + 수위 위로 남는 양.
        let Some(level) = free
            .iter()
            .map(|&(left, share)| div(table.variable(left).value, share))
            .min()
        else {
            return;
        };
        let mut above: Vec<(Var, i64)> = free
            .iter()
            .map(|&(left, share)| {
                let below = i128::from(level) * i128::from(share) / i128::from(ONE);
                let below = i64::try_from(below).expect("비율은 1 이하라 수위를 넘지 않는다");
                let value = (table.variable(left).value - below).max(0);
                (table.add_sum(&[(left, ONE)], value, 0, UNBOUNDED), share)
            })
            .collect();
        while !table.is_broken() {
            above.retain(|&(var, _)| table.is_free(var));
            if above.is_empty() {
                return;
            }
            let rise = table.add_column(0, 0, UNBOUNDED, &above);
            table.improve(rise, true);
            table.release_if_fixed(rise);
        }
    }

    /// 목적 4: 나른 양 × 간선 수의 합을 가장 작게.
    fn shorten(&mut self) {
        let table = &mut self.table;
        if table.is_broken() {
            return;
        }
        let mut costs = Vec::new();
        let mut total: i128 = 0;
        for (flow, line) in self.flows.iter_mut().zip(&self.problem.lines) {
            let value = table.variable(flow.forward).value;
            if !table.is_free(flow.forward) {
                continue;
            }
            // 크기를 재려고 `흐름 = 앞으로 − 거꾸로`로 나눈다. 둘 다 0 이상이다.
            if value < 0 {
                table.negate(flow.forward);
                flow.flipped = true;
            }
            table.variable_mut(flow.forward).low = 0;
            let capacity = table.whole(line.capacity.into());
            let back = table.add_column(0, 0, capacity, &[(flow.forward, -ONE)]);
            flow.back = Some(back);
            costs.push((flow.forward, line.length * ONE));
            costs.push((back, line.length * ONE));
            total += i128::from(value.abs()) * i128::from(line.length);
        }
        if !costs.is_empty() {
            let total = table.limited(total);
            let sum = table.add_sum(&costs, total, 0, UNBOUNDED);
            table.improve(sum, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::allocation::{Size, random_problem};

    /// 짝이 너무 많으면 기다려도 되는 받을 곳은 앞의 것부터 받고 나머지가 기다린다. 받은 곳의 양은
    /// 기다린 곳이 처음부터 없을 때와 같고, 기다리면 안 되는 곳은 맨 뒤에 있어도 받는다.
    #[test]
    fn the_patient_wait_in_order_when_there_are_too_many() {
        for seed in 0..20 {
            let size = Size {
                hubs: 40,
                junctions: 20,
                extra_lines: 8,
                demands: 300,
                scale: 1000,
                plenty: 3000,
            };
            let mut problem = random_problem(seed, size);
            let must = |index: usize| index % 10 == 9;
            for (index, demand) in problem.demands.iter_mut().enumerate() {
                demand.patient = !must(index);
                demand.amount = 1000; // 허브가 바닥나지 않아 정해지지 않은 짝이 쌓인다
            }
            let plan = solve(&problem);
            assert!(plan.exact);
            let first = plan.waiting.iter().position(|&w| w).expect("기다린다");
            assert!(first > 20, "앞의 것들은 받는다");
            for (index, &waits) in plan.waiting.iter().enumerate().skip(first) {
                assert_eq!(waits, !must(index));
            }
            let mut fewer = problem.clone();
            let mut waiting = plan.waiting.iter();
            fewer.demands.retain(|_| !waiting.next().unwrap_or(&false));
            let sum = |given: &Vec<i64>| given.iter().sum::<i64>();
            let received = |plan: &Plan| plan.supplies.iter().map(sum).collect::<Vec<_>>();
            let served = plan.waiting.iter().zip(received(&plan));
            let served: Vec<_> = served.filter(|&(&w, _)| !w).map(|(_, r)| r).collect();
            assert_eq!(served, received(&solve(&fewer)));
            assert!(
                plan.supplies
                    .iter()
                    .zip(&plan.waiting)
                    .all(|(s, &w)| !w || sum(s) == 0)
            );
        }
    }

    /// 어림해도 받는 양과 버리는 양은 정수로 옮기는 반올림만큼만 다르고, 재고의 고르기와 나른 거리도
    /// 정확한 답에 가깝다.
    #[test]
    fn settled_choices_cost_only_the_last_goals() {
        for (demands, plenty) in [(40, 400), (40, 1000), (100, 1000), (100, 3000), (180, 3000)] {
            let size = Size {
                hubs: 40,
                junctions: 20,
                extra_lines: 8,
                demands,
                scale: 1000,
                plenty,
            };
            // 두 답의 (허브마다의 충족률(‰)의 차이, 나른 거리)의 합.
            let (mut gaps, mut hauls) = (0, [0, 0]);
            for seed in 0..20 {
                let mut problem = random_problem(seed, size);
                // 게임에서처럼 1,000분의 1,000씩 받는다. 작은 단위(1)로도 본다.
                let unit = if seed % 2 == 0 { 1000 } else { 1 };
                for demand in &mut problem.demands {
                    demand.unit = unit;
                }
                let answer = |choices| {
                    let ideal = Solver::new(&problem).run(choices).expect("한도 안이다");
                    rounding::realize(&problem, Some(ideal))
                };
                let (exact, quick) = (answer(usize::MAX), answer(0));
                assert_eq!(quick.violation(&problem), None);
                for (a, b) in exact.supplies.iter().zip(&quick.supplies) {
                    let gap = a.iter().sum::<i64>() - b.iter().sum::<i64>();
                    assert!(gap.abs() <= unit.max(10), "받는 양이 {gap} 다르다");
                }
                let wasted = |plan: &Plan| plan.wasted.iter().sum::<i64>();
                assert!((wasted(&exact) - wasted(&quick)).abs() <= 3 * unit.max(10));
                // 충족률은 낮은 것부터 늘어놓고 견준다.
                let shares = |plan: &Plan| {
                    let hubs = plan.stocks.iter().zip(&problem.hubs);
                    let mut v: Vec<i64> = hubs.map(|(s, h)| s * 1000 / h.storage).collect();
                    v.sort_unstable();
                    v
                };
                let pairs = shares(&exact).into_iter().zip(shares(&quick));
                gaps += pairs.map(|(a, b)| (a - b).abs()).sum::<i64>();
                for (haul, plan) in hauls.iter_mut().zip([&exact, &quick]) {
                    let lines = plan.flows.iter().zip(&problem.lines);
                    *haul += lines.map(|(f, l)| f.abs() * l.length).sum::<i64>();
                }
            }
            assert!(gaps <= 10 * 20 * 40, "충족률의 차이가 평균 10‰ 안: {gaps}");
            assert!(
                hauls[1] * 10 <= hauls[0] * 11,
                "나른 거리가 10% 안: {hauls:?}"
            );
        }
    }
}
