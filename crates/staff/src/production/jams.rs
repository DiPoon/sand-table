//! 막힌 철도 풀기: 생산품이 넘치는 허브에서 모자란 허브로, 한 단계만큼 더 나르는 가장 싼 길을 낸다.
//!
//! 길은 두 가지로 낸다: 한도까지 찬 변을 한 단계 넓히거나, 철도가 없는 변을 새로 놓는다. 둘을 한 지도에서
//! 값으로 견주므로, 돌아가는 철도를 넓히는 것보다 질러가는 새 철도가 싸면 그것을 고른다. 빈 자리가 남은
//! 철도는 값이 들지 않는다.
//!
//! 무엇이 막혔고 푸는 데 얼마가 드는지는 [`Traffic`]만 안다. 이슈 #43의 2단계에서 나르는 방식이 바뀌면 그것을
//! 갈아 끼운다.

use alloc::collections::{BTreeMap, BTreeSet, BinaryHeap};
use alloc::vec;
use alloc::vec::Vec;
use core::cmp::Reverse;

use sim::{Job, ProvinceId, Shortage};
use view::{OwnDetails, View};

use super::books::{Pool, root};
use super::choose::{Judgement, Outcome, Raised, Try};
use super::follow::find_rail;
use super::{FULL_FOR, FullRail, GivenUp, Line, Production, RefusedRelief, Standing, Task};
use crate::map::Map;

type Edge = (ProvinceId, ProvinceId);

/// 허브의 충족률(재고 ÷ 저장량, ‰)이 이만큼은 벌어져야 한쪽이 넘치고 한쪽이 모자란 것으로 본다.
const UNEVEN: i64 = 10;

/// 한 칸에서 이웃으로 더 나르려면.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    /// 그대로도 더 나를 수 있다.
    Free,
    /// 넓히거나 놓고 있다.
    Coming,
    /// 이것을 해야 한다.
    Build(Task),
}

/// 철도의 지금 형편: 어느 쪽으로 더 나를 수 있고, 못 나르면 얼마가 드는가.
struct Traffic<'a> {
    map: &'a Map,
    view: &'a View,
    /// 칸마다, 완공된 철도로 이어진 이웃과 그 레벨.
    rails: Vec<Vec<(ProvinceId, u8)>>,
    /// 하루 내내 한도까지 찬 변. 나르는 쪽으로 적는다.
    full: BTreeSet<Edge>,
    /// 짓고 있거나 시키기로 한 변(번호가 작은 칸이 앞).
    planned: BTreeSet<Edge>,
}

impl<'a> Traffic<'a> {
    /// `long`(틱) 내리 한도까지 찬 변을 막힌 것으로 본다.
    fn new(map: &'a Map, view: &'a View, full: &[FullRail], long: u64) -> Self {
        let long = |f: &&FullRail| view.tick >= f.since + long;
        let heading = |f: &FullRail| {
            let flow = find_rail(view, f.a, f.b).and_then(|r| r.flow);
            match flow.unwrap_or(0) < 0 {
                true => (f.b, f.a),
                false => (f.a, f.b),
            }
        };
        let mut rails = vec![Vec::new(); view.provinces.len()];
        for rail in view.rails.iter().filter(|r| r.level > 0) {
            rails[rail.a.index()].push((rail.b, rail.level));
            rails[rail.b.index()].push((rail.a, rail.level));
        }
        Self {
            map,
            view,
            rails,
            full: full.iter().filter(long).map(heading).collect(),
            planned: BTreeSet::new(),
        }
    }

    fn open(&self, p: ProvinceId) -> bool {
        let province = &self.view.provinces[p.index()];
        province.own.is_some() && !province.in_battle && self.map.passable(p)
    }

    /// 이쪽으로 더 나르려면 할 일. 할 수 있는 것이 없으면 `None`이다. 찬 변이라도 거꾸로는 빈 자리가 있다.
    fn step(&self, from: ProvinceId, to: ProvinceId) -> Option<Step> {
        if !self.open(from) || !self.open(to) {
            return None;
        }
        let rail = self.rails[from.index()].iter().find(|r| r.0 == to);
        let level = rail.map_or(0, |r| r.1);
        if level > 0 && !self.full.contains(&(from, to)) {
            return Some(Step::Free);
        }
        let (a, b) = (from.min(to), from.max(to));
        if self.planned.contains(&(a, b)) {
            return Some(Step::Coming);
        }
        let highest = usize::from(level) >= self.map.economy.rail_cost.len();
        (!highest).then_some(Step::Build(Task::Rail {
            a,
            b,
            level: level + 1,
        }))
    }

    /// 여기에 더 가져다 놓으면 `hubs` 가운데 하나로 저절로 가는 칸.
    fn leads_to(&self, hubs: &[ProvinceId]) -> Vec<bool> {
        let mut found = vec![false; self.view.provinces.len()];
        for hub in hubs {
            found[hub.index()] = true;
        }
        let mut queue = hubs.to_vec();
        while let Some(p) = queue.pop() {
            for road in self.map.roads(p) {
                let free = matches!(self.step(road.to, p), Some(Step::Free | Step::Coming));
                if free && !found[road.to.index()] {
                    found[road.to.index()] = true;
                    queue.push(road.to);
                }
            }
        }
        found
    }

    /// `found`의 칸까지 막힌 변으로만 이어지는 변.
    fn jammed_into(&self, mut found: Vec<bool>) -> Vec<Edge> {
        let mut queue: Vec<Edge> = self.full.iter().copied().collect();
        let mut into = Vec::new();
        while let Some(at) = queue.iter().position(|e| found[e.1.index()]) {
            let (from, to) = queue.swap_remove(at);
            found[from.index()] = true;
            into.push((from.min(to), from.max(to)));
        }
        into
    }

    /// `p`에 온 것이 흘러가는 쪽으로 가장 가까운 허브.
    fn downstream(&self, p: ProvinceId) -> Option<ProvinceId> {
        let mut seen = BTreeSet::from([p]);
        let mut queue = vec![p];
        let mut next = 0;
        while let Some(&at) = queue.get(next) {
            next += 1;
            let province = &self.view.provinces[at.index()];
            if province.hub > 0 && province.own.is_some() {
                return Some(at);
            }
            for &(to, _) in &self.rails[at.index()] {
                let rail = find_rail(self.view, at.min(to), at.max(to));
                let flow = rail.and_then(|r| r.flow).unwrap_or(0);
                let away = if at < to { flow > 0 } else { flow < 0 };
                if away && seen.insert(to) {
                    queue.push(to);
                }
            }
        }
        None
    }
}

/// 넘치는 허브들에서 칸마다, 한 단계를 더 가져오는 데 드는 가장 적은 생산품.
struct Costs {
    cost: Vec<i64>,
    from: Vec<Option<ProvinceId>>,
}

impl Costs {
    fn unknown(size: usize) -> Self {
        Self {
            cost: vec![i64::MAX; size],
            from: vec![None; size],
        }
    }

    /// `starts`까지는 값이 들지 않는다고 보고 넓혀 간다(다익스트라). 이미 아는 것보다 싸질 때만 고친다.
    /// 가까운 순으로 보므로 `ends`에 모두 닿으면 그만둔다: 나머지는 그보다 비싸다.
    fn spread(
        &mut self,
        traffic: &Traffic<'_>,
        starts: &[ProvinceId],
        ends: &[ProvinceId],
        price: impl Fn(Step, ProvinceId) -> Option<i64>,
    ) {
        let mut left = ends.len();
        let mut queue = BinaryHeap::new();
        for &p in starts {
            self.cost[p.index()] = 0;
            self.from[p.index()] = None;
            queue.push(Reverse((0, p)));
        }
        while let Some(Reverse((so_far, p))) = queue.pop() {
            if so_far > self.cost[p.index()] {
                continue;
            }
            // 값이 들지 않는 데까지는 모두 본다.
            if left == 0 && so_far > 0 {
                break;
            }
            left -= usize::from(ends.contains(&p));
            for road in traffic.map.roads(p) {
                let step = traffic.step(p, road.to);
                let Some(more) = step.and_then(|step| price(step, road.to)) else {
                    continue;
                };
                let total = so_far + more;
                if total < self.cost[road.to.index()] {
                    self.cost[road.to.index()] = total;
                    self.from[road.to.index()] = Some(p);
                    queue.push(Reverse((total, road.to)));
                }
            }
        }
    }

    /// `starts`에서 값을 들이지 않고 더 가져올 수 있는 칸을 `passed`에 더한다.
    fn mark(traffic: &Traffic<'_>, starts: &[ProvinceId], passed: &mut [bool]) {
        let mut costs = Self::unknown(passed.len());
        costs.spread(traffic, starts, &[], |step, _| {
            (step == Step::Free || step == Step::Coming).then_some(0)
        });
        for (passed, cost) in passed.iter_mut().zip(costs.cost) {
            *passed |= cost == 0;
        }
    }

    /// 값이 드는 데부터 `end`까지의 칸.
    fn way(&self, end: ProvinceId) -> Vec<ProvinceId> {
        let mut way = vec![end];
        let mut p = end;
        while self.cost[p.index()] > 0
            && let Some(before) = self.from[p.index()]
        {
            way.push(before);
            p = before;
        }
        way.reverse();
        way
    }
}

/// 막힌 것을 푸는 길 하나.
struct Relief {
    cost: i64,
    tasks: Vec<Task>,
    /// 더 받게 되는 허브.
    end: Option<ProvinceId>,
}

impl Production {
    /// 막힌 철도 풀기. 하루 내내 한도까지 찬 변이 있을 때만 본다.
    pub(super) fn rails(&mut self, j: &mut Judgement<'_>, standing: &mut Standing) {
        self.forget_reliefs(j.view);
        let mut traffic = Traffic::new(j.map, j.view, &self.full, FULL_FOR);
        let mut outcome = Outcome::default();
        if traffic.full.is_empty() {
            outcome.tell(j, standing);
            return;
        }
        let pools: Vec<Uneven> = (0..j.books.pools())
            .filter_map(|pool| uneven(j, pool))
            .collect();
        // 모자란 허브까지 이미 다른 길로 닿는 변은 막힌 것이 아니다.
        let passed = passed(&traffic, &pools);
        let all = traffic.full.iter().copied();
        let jams: Vec<Edge> = all.filter(|e| !passed[e.1.index()]).collect();
        traffic.planned = coming(j);

        let mut reliefs: Vec<Relief> = Vec::new();
        for pool in &pools {
            let apart = self.kept_apart(j, pool.of);
            let toll = |step: Step, to: ProvinceId| match step {
                Step::Free | Step::Coming => Some(0),
                Step::Build(_) if apart[to.index()] => None,
                Step::Build(task) => self.price(j, task),
            };
            // 플레이어가 취소한 길이 더 나르려던 허브로는 길을 내지 않는다.
            let refused = |p: &ProvinceId| self.unrelieved.iter().any(|r| r.hubs.contains(p));
            let ends: Vec<ProvinceId> = pool.poor.iter().copied().filter(|p| !refused(p)).collect();
            let mut costs = Costs::unknown(j.view.provinces.len());
            costs.spread(&traffic, &pool.rich, &ends, toll);
            // 가장 싸게 닿는 허브부터. 고른 길을 낸 것으로 치면 그 너머의 허브에는 값이 들지 않는다.
            while reliefs.len() < self.list.works {
                let all = ends.iter().map(|&p| (costs.cost[p.index()], p));
                let next = all.filter(|&(cost, _)| cost > 0 && cost < i64::MAX).min();
                let Some((cost, end)) = next else { break };
                let way = costs.way(end);
                let steps = way.windows(2).map(|pair| traffic.step(pair[0], pair[1]));
                let tasks: Vec<Task> = steps
                    .filter_map(|step| match step? {
                        Step::Build(task) => Some(task),
                        Step::Free | Step::Coming => None,
                    })
                    .collect();
                traffic.planned.extend(tasks.iter().filter_map(edge));
                costs.spread(&traffic, &way, &ends, toll);
                reliefs.push(Relief {
                    cost,
                    tasks,
                    end: Some(end),
                });
            }
        }
        // 그래도 남은 막힌 변은 그 자리에서 넓힌다.
        let served = self::passed(&traffic, &pools);
        let mut left = Vec::new();
        for &(from, to) in jams.iter().filter(|e| !served[e.1.index()]) {
            let key = (from.min(to), from.max(to));
            match traffic.step(from, to) {
                Some(Step::Build(_)) if self.refused_jam(key) => outcome.give_up(true),
                Some(Step::Build(task @ Task::Rail { a, b, level })) => match self.price(j, task) {
                    Some(_) => left.push((a, b, level)),
                    None => {
                        outcome.add(Some(Try::Barren));
                    }
                },
                _ => {} // 이미 넓히고 있거나 더 넓힐 수 없다
            }
        }
        for chain in chains(left) {
            let task = |(a, b, level)| Task::Rail { a, b, level };
            let tasks: Vec<Task> = chain.into_iter().map(task).collect();
            let heads = traffic.full.iter().copied();
            let mut heads = heads.filter(|e| {
                let key = (e.0.min(e.1), e.0.max(e.1));
                tasks.iter().any(|t| edge(t) == Some(key))
            });
            reliefs.push(Relief {
                cost: tasks.iter().map(|&t| j.cost(t)).sum(),
                end: heads.find_map(|(_, to)| traffic.downstream(to)),
                tasks,
            });
        }
        reliefs.sort_by_key(|r| r.cost); // 값이 같으면 찾은 차례로 남는다
        for relief in reliefs {
            let (tried, laid) = j.lay(Line::Rails, relief.tasks);
            if let Some(end) = relief.end {
                self.relieving.extend(laid.into_iter().map(|e| (e, end)));
            }
            if !outcome.add(tried.map(Raised::from)) {
                break;
            }
        }
        // 정말로 시킨 것만 푸는 중으로 센다. 더 넓힐 수 없는 변은 세지 않는다.
        traffic.planned = coming(j);
        let served = self::passed(&traffic, &pools);
        for (from, to) in jams {
            match traffic.step(from, to) {
                _ if served[to.index()] => standing.done += 1,
                Some(Step::Coming) => standing.done += 1,
                Some(_) => {}
                None => continue,
            }
            standing.goal += 1;
        }
        outcome.tell(j, standing);
    }

    /// 이 변을 짓는 값. 생산품이 닿지 않거나 플레이어가 취소한 변이면 없다.
    fn price(&self, j: &Judgement<'_>, task: Task) -> Option<i64> {
        let (a, b) = edge(&task)?;
        let reached = |p: ProvinceId| {
            let own = j.view.provinces[p.index()].own;
            own.is_some_and(|o| o.delivery > 0)
        };
        let given_up = self.gave_up(GivenUp::Rail(Line::Rails, a, b))
            || self.unrelieved.iter().any(|r| r.edges.contains(&(a, b)));
        (!given_up && (reached(a) || reached(b))).then(|| j.cost(task).max(1))
    }

    /// 플레이어가 취소했거나, 취소한 길이 풀려던 변인가.
    fn refused_jam(&self, key: Edge) -> bool {
        self.gave_up(GivenUp::Rail(Line::Rails, key.0, key.1))
            || self
                .unrelieved
                .iter()
                .any(|r| r.edges.contains(&key) || r.jams.contains(&key))
    }

    /// 플레이어가 허브 잇기에서 잇지 않기로 한 허브와, 거기에 철도로 이어진 칸. 지름길이 닿으면 이어져 버린다.
    fn kept_apart(&self, j: &Judgement<'_>, pool: Pool) -> Vec<bool> {
        let size = j.view.provinces.len();
        let sides = self.refused.iter().flat_map(|r| [&r.sides.0, &r.sides.1]);
        let mut hubs = sides.flatten().copied().collect::<Vec<ProvinceId>>();
        hubs.retain(|&p| {
            let other = j.books.pool(p).is_some_and(|of| of != pool);
            other && j.view.provinces[p.index()].hub > 0
        });
        if hubs.is_empty() {
            return vec![false; size];
        }
        let mut net = self.network(j.view, false);
        let apart: BTreeSet<usize> = hubs.iter().map(|p| root(&mut net, p.index())).collect();
        (0..size)
            .map(|p| apart.contains(&root(&mut net, p)))
            .collect()
    }

    /// 위의 줄의 일이나 쉬는 사단이 철도에 막혀 있으면, 그 허브로 더 나르는 일을 그 줄보다 먼저 받게 한다.
    /// 끝이 다른 허브라도 거기서 막힌 허브로 저절로 흘러가면 같은 것이다. 그
    /// 철도로 오는 것을 위의 줄이 다 가져가면 철도는 넓어지지 않고, 그러면 위의 줄도 풀리지 않는다.
    ///
    /// 다른 곳으로 가는 철도의 일은 앞세우지 않는다. 한 번 앞세운 것은 끝날 때까지 둔다: 받기 시작했다고
    /// 되돌리면 차례가 오간다.
    pub(super) fn put_ahead(&mut self, map: &Map, view: &View) {
        if !self.own.iter().any(|o| o.line == Line::Rails) {
            return;
        }
        let zone = |p: ProvinceId| view.provinces[p.index()].own.and_then(|own| own.zone);
        let mut held_up: BTreeMap<Line, Vec<ProvinceId>> = BTreeMap::new();
        for work in &view.faction.works {
            if !work.paused && work.shortage == Some(Shortage::Rail) {
                let hub = zone(work.job.sites().0);
                let line = self.line_of(work.id);
                held_up.entry(line).or_default().extend(hub);
            }
        }
        for division in &view.divisions {
            let blocked = |own: &OwnDetails| own.shortage == Some(Shortage::Rail);
            let resting = !view.provinces[division.province.index()].in_battle;
            if resting && division.own.as_ref().is_some_and(blocked) {
                let hub = zone(division.province);
                held_up.entry(Line::Resting).or_default().extend(hub);
            }
        }
        // 지금 찬 변은 하루가 안 됐어도 빈 자리가 없다. 비었다고 보면 이어진 허브가 모두 한곳이 된다.
        let traffic = Traffic::new(map, view, &self.full, 0);
        // 위의 줄부터. 한 일이 여럿을 풀면 가장 위의 줄 앞에 선다.
        let lines = self.list.lines.iter().map(|l| l.0);
        for line in lines.take_while(|&l| l != Line::Rails) {
            let Some(hubs) = held_up.get(&line) else {
                continue;
            };
            let leads = traffic.leads_to(hubs);
            for own in self.own.iter_mut().filter(|o| o.ahead.is_none()) {
                let end = self.relieving.iter().find(|r| Some(r.0) == edge(&own.task));
                if own.line == Line::Rails && end.is_some_and(|r| leads[r.1.index()]) {
                    own.ahead = Some(line);
                }
            }
        }
    }

    /// 플레이어가 막힌 철도를 푸는 길의 변을 취소했다. 돌아가는 길을 또 내지 않도록, 그 길이 더 나르려던
    /// 허브와 그리로 가던 막힌 변을 적는다. 똑같이 모자라고 거기로 저절로 가는 허브도 함께 적는다.
    pub(super) fn refuse_relief(&mut self, map: &Map, view: &View, edge: Edge) -> bool {
        let found = self.relieving.iter().find(|(e, _)| *e == edge);
        let Some(&(_, end)) = found else { return false };
        let known = self.unrelieved.iter_mut().find(|r| r.hubs.contains(&end));
        if let Some(known) = known {
            known.edges.push(edge);
            return true;
        }
        let traffic = Traffic::new(map, view, &self.full, FULL_FOR);
        let around = traffic.leads_to(&[end]);
        let jams = traffic.jammed_into(around.clone());
        let all = (0..view.provinces.len()).map(ProvinceId::from_index);
        let as_short = fill(map, view, end) + UNEVEN;
        let hub = |p: &ProvinceId| {
            let alike = around[p.index()] && view.provinces[p.index()].hub > 0;
            *p == end || (!jams.is_empty() && alike && fill(map, view, *p) < as_short)
        };
        self.unrelieved.push(RefusedRelief {
            hubs: all.filter(hub).collect(),
            edges: vec![edge],
            jams,
        });
        true
    }

    /// 다 놓았거나 없어진 변은 무엇을 풀려던 것인지 기억할 까닭이 없다.
    fn forget_reliefs(&mut self, view: &View) {
        let asked = &self.asked;
        self.relieving.retain(|&(edge, _)| {
            let same = |job: &Job| matches!(*job, Job::Rail { a, b, .. } if (a, b) == edge);
            let mut works = view.faction.works.iter();
            works.any(|w| same(&w.job)) || asked.iter().any(|q| self::edge(&q.task) == Some(edge))
        });
    }
}

/// 재고가 고르지 않은 무리.
struct Uneven {
    of: Pool,
    /// 넘치는 허브.
    rich: Vec<ProvinceId>,
    /// 모자란 허브.
    poor: Vec<ProvinceId>,
}

/// 이 무리를 넘치는 허브와 모자란 허브로 가른다. 충족률이 고르면 없다.
fn uneven(j: &Judgement<'_>, pool: Pool) -> Option<Uneven> {
    let hubs = j.books.hubs_of(pool);
    let fill = |&p: &ProvinceId| fill(j.map, j.view, p);
    let (least, most) = (hubs.iter().map(fill).min()?, hubs.iter().map(fill).max()?);
    if most - least < UNEVEN {
        return None;
    }
    let middle = (least + most + 1) / 2;
    let (rich, poor) = hubs.into_iter().partition(|p| fill(p) >= middle);
    Some(Uneven {
        of: pool,
        rich,
        poor,
    })
}

/// 허브의 충족률(‰).
fn fill(map: &Map, view: &View, hub: ProvinceId) -> i64 {
    let province = &view.provinces[hub.index()];
    let storage = Map::at_level(&map.economy.hub_storage, province.hub);
    province
        .own
        .map_or(0, |own| own.stock * 1000 / storage.max(1))
}

/// 짓고 있거나 방금 시킨 변.
fn coming(j: &Judgement<'_>) -> BTreeSet<Edge> {
    j.sites.iter().filter_map(|&(a, b)| Some((a, b?))).collect()
}

/// 넘치는 허브에서 값을 들이지 않고 더 가져올 수 있는 칸.
fn passed(traffic: &Traffic<'_>, pools: &[Uneven]) -> Vec<bool> {
    let mut passed = vec![false; traffic.view.provinces.len()];
    for pool in pools {
        Costs::mark(traffic, &pool.rich, &mut passed);
    }
    passed
}

fn edge(task: &Task) -> Option<Edge> {
    match *task {
        Task::Rail { a, b, .. } => Some((a, b)),
        _ => None,
    }
}

/// 레벨이 같고 이어진 변을 한 줄로 묶는다.
fn chains(edges: Vec<(ProvinceId, ProvinceId, u8)>) -> Vec<Vec<(ProvinceId, ProvinceId, u8)>> {
    let mut chains: Vec<Vec<(ProvinceId, ProvinceId, u8)>> = Vec::new();
    for edge in edges {
        let touches = |chain: &Vec<(ProvinceId, ProvinceId, u8)>| {
            chain.iter().any(|&(a, b, level)| {
                level == edge.2 && [a, b].iter().any(|&p| p == edge.0 || p == edge.1)
            })
        };
        // 이 변이 여러 줄을 이으면 하나로 합친다.
        let mut joined = Vec::new();
        let mut apart = Vec::new();
        for chain in chains {
            if touches(&chain) {
                joined.extend(chain);
            } else {
                apart.push(chain);
            }
        }
        joined.push(edge);
        apart.push(joined);
        chains = apart;
    }
    chains
}
