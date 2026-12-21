//! 막힌 철도 풀기: 구간이 좁아 다 보내지 못하는 곳으로, 한 단계만큼 더 나르는 가장 싼 길을 낸다.
//!
//! 보급은 구간마다 하루 치까지만 건다([`crate::supply`]). 재고는 남는데 어느 길로도 더 걸지 못하는 곳이 하루
//! 내내 이어지면 막힌 것이다. 길은 두 가지로 낸다: 찬 구간을 한 단계 넓히거나(철도가 없으면 놓는다), 비어
//! 있는 구간으로 돌아간다. 둘을 한 지도에서 값으로 견주므로, 돌아가는 철도를 모두 넓히는 것보다 질러가는 새
//! 철도가 싸면 그것을 고른다. 자리가 남은 구간은 값이 들지 않는다.
//!
//! 거꾸로, 공장의 칸이나 넘치는 허브에서 **내보내지 못하는** 것도 같은 방법으로 푼다. 그때는 자리가 남는 허브까지의
//! 길이다.

use alloc::collections::{BTreeSet, BinaryHeap};
use alloc::vec;
use alloc::vec::Vec;
use core::cmp::Reverse;

use sim::{Job, ProvinceId};
use view::View;

use super::books::root;
use super::choose::{Judgement, Outcome, Raised, Try};
use super::supply::has_room;
use super::{AutoWork, FULL_FOR, GivenUp, Line, Production, RefusedRelief, Standing, Task};
use crate::map::Map;
use crate::supply::{Net, Pool};

type Edge = (ProvinceId, ProvinceId);

/// 한 칸에서 이웃으로 더 나르려면.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    /// 그대로도 철도 한 단계의 절반은 더 나를 수 있거나, 넓히고 있다.
    Free,
    /// 이것을 해야 한다.
    Build(Task),
}

/// 막힌 것을 푸는 길 하나.
struct Relief {
    cost: i64,
    tasks: Vec<Task>,
    /// 더 받거나 더 내보내게 되는 칸.
    end: ProvinceId,
}

/// 떠난 칸들에서 칸마다, 한 단계를 더 나르는 데 드는 가장 적은 생산품과 앞 칸.
struct Costs {
    cost: Vec<i64>,
    from: Vec<Option<ProvinceId>>,
}

impl Production {
    /// 막힌 철도 풀기. 하루 내내 막힌 곳이 있을 때만 본다.
    pub(super) fn rails(&mut self, j: &mut Judgement<'_>, net: &Net<'_>, standing: &mut Standing) {
        self.forget_reliefs(j.view);
        let long = |since: u64| j.view.tick >= since.saturating_add(FULL_FOR);
        let narrow = self.supply.narrow.iter().filter(|n| long(n.since));
        let jams: Vec<(ProvinceId, bool)> = narrow.map(|n| (n.at, n.line.is_none())).collect();
        let mut outcome = Outcome::default();
        let mut reliefs: Vec<Relief> = Vec::new();
        let (mut walled, mut unpaid) = (Vec::new(), Vec::new());
        for pool in 0..j.books.pools() {
            let ends = jams.iter().copied();
            let ends: Vec<_> = ends
                .filter(|&(p, _)| j.books.pool(p) == Some(pool))
                .collect();
            if ends.is_empty() {
                continue;
            }
            let apart = self.kept_apart(j, pool);
            // 받지 못하는 곳은 재고가 남는 칸에서, 내보내지 못하는 곳은 자리가 남는 허브에서 길을 낸다. 구간은 양쪽으로
            // 같이 쓰므로 거꾸로 재도 같다.
            // 보낼 것이 남는 칸이나 받을 자리가 남는 허브가 하나도 없으면 길의 탓이 아니다.
            let mut somewhere = [false; 2];
            let kinds = [false, true].map(|out| ends.iter().any(|e| e.1 == out).then_some(out));
            let costs = kinds.map(|kind| {
                let mut from = match kind? {
                    true => with_room(j.map, j.view, net, pool),
                    false => net.with_spares(pool),
                };
                // 잇지 않기로 한 허브에서 길을 내면 이어져 버린다.
                from.retain(|p| !apart[p.index()]);
                somewhere[usize::from(kind?)] = !from.is_empty();
                Some(self.costs(j, net, from, &apart))
            });
            for (end, out) in ends {
                let Some(costs) = &costs[usize::from(out)] else {
                    continue;
                };
                standing.goal += 1;
                // 이미 풀고 있는 길이 끝나기를 기다린다.
                if self.relieving.iter().any(|r| r.1 == end) {
                    standing.done += 1;
                    continue;
                }
                if self.unrelieved.iter().any(|r| r.at == end) {
                    walled.push(end); // 취소한 길 말고는 없다
                    outcome.give_up(true);
                    continue;
                }
                let cost = costs.cost[end.index()];
                if cost == i64::MAX {
                    if somewhere[usize::from(out)] {
                        walled.push(end);
                    }
                    outcome.add(Some(Try::Barren));
                    continue;
                }
                let (tasks, start) = self.tasks(j, net, costs, end);
                // 플레이어가 저쪽 끝으로 더 나르는 길을 취소했다. 이쪽 끝에서 같은 길을 내지 않는다.
                if self.unrelieved.iter().any(|r| r.at == start) {
                    walled.push(end);
                    outcome.give_up(true);
                    continue;
                }
                if !tasks.is_empty() {
                    reliefs.push(Relief { cost, tasks, end });
                }
            }
        }
        reliefs.sort_by_key(|r| r.cost); // 값이 같으면 번호 순으로 남는다
        for relief in reliefs {
            let edges: Vec<Edge> = relief.tasks.iter().filter_map(edge).collect();
            let (tried, laid) = j.lay(Line::Rails, relief.tasks);
            let started = matches!(tried, Some(Try::Started));
            let laid = if laid.is_empty() && started {
                edges
            } else {
                laid
            };
            standing.done += i64::from(started);
            if matches!(tried, Some(Try::Short(_) | Try::Barren)) {
                unpaid.push(relief.end);
            }
            self.relieving
                .extend(laid.into_iter().map(|e| (e, relief.end)));
            if !outcome.add(tried.map(Raised::from)) {
                break;
            }
        }
        for list in [&mut walled, &mut unpaid] {
            list.sort_unstable();
            list.dedup();
        }
        (self.supply.walled, self.supply.unpaid) = (walled, unpaid);
        outcome.tell(j, standing);
    }

    /// 이 칸들에서 값으로 넓혀 간다(다익스트라).
    fn costs(
        &self,
        j: &Judgement<'_>,
        net: &Net<'_>,
        from: Vec<ProvinceId>,
        apart: &[bool],
    ) -> Costs {
        let size = j.view.provinces.len();
        let mut costs = Costs {
            cost: vec![i64::MAX; size],
            from: vec![None; size],
        };
        let mut queue = BinaryHeap::new();
        for p in from {
            costs.cost[p.index()] = 0;
            queue.push(Reverse((0, p)));
        }
        while let Some(Reverse((so_far, here))) = queue.pop() {
            if so_far > costs.cost[here.index()] {
                continue;
            }
            for road in j.map.roads(here) {
                let to = road.to;
                if !net.open[to.index()] {
                    continue;
                }
                let more = match self.step(j, net, here, to) {
                    Some(Step::Free) => 1, // 같은 값이면 짧은 길
                    Some(Step::Build(_)) if apart[to.index()] => continue,
                    Some(Step::Build(task)) => j.cost(task).max(1) * 1000,
                    None => continue,
                };
                let total = so_far.saturating_add(more);
                if total < costs.cost[to.index()] {
                    costs.cost[to.index()] = total;
                    costs.from[to.index()] = Some(here);
                    queue.push(Reverse((total, to)));
                }
            }
        }
        costs
    }

    /// 이쪽으로 더 나르려면 할 일. 더 넓힐 수 없거나 플레이어가 취소한 변이면 없다.
    fn step(
        &self,
        j: &Judgement<'_>,
        net: &Net<'_>,
        from: ProvinceId,
        to: ProvinceId,
    ) -> Option<Step> {
        let (a, b) = (from.min(to), from.max(to));
        if net.is_loose(from, to) || j.sites.contains(&(a, Some(b))) {
            return Some(Step::Free);
        }
        let level = net.rail(from, to) + 1;
        let given_up = self.gave_up(GivenUp::Rail(Line::Rails, a, b))
            || self.unrelieved.iter().any(|r| r.edges.contains(&(a, b)));
        let highest = usize::from(level) > j.map.economy.rail_cost.len();
        (!given_up && !highest).then_some(Step::Build(Task::Rail { a, b, level }))
    }

    /// `end`까지의 길에서 새로 할 일과, 그 길이 떠나는 칸. 떠나는 쪽부터다.
    fn tasks(
        &self,
        j: &Judgement<'_>,
        net: &Net<'_>,
        costs: &Costs,
        end: ProvinceId,
    ) -> (Vec<Task>, ProvinceId) {
        let mut tasks = Vec::new();
        let mut here = end;
        while let Some(before) = costs.from[here.index()] {
            if let Some(Step::Build(task)) = self.step(j, net, before, here) {
                tasks.push(task);
            }
            here = before;
        }
        tasks.reverse();
        (tasks, here)
    }

    /// 플레이어가 허브 잇기에서 잇지 않기로 한 허브와, 거기에 철도로 이어진 칸. 지름길이 닿으면 이어져 버린다.
    fn kept_apart(&self, j: &Judgement<'_>, pool: Pool) -> Vec<bool> {
        let size = j.view.provinces.len();
        let sides = self.refused.iter().flat_map(|r| [&r.sides.0, &r.sides.1]);
        let mut hubs = sides.flatten().copied().collect::<Vec<ProvinceId>>();
        hubs.retain(|&p| j.books.pool(p) == Some(pool) && j.view.provinces[p.index()].hub > 0);
        if hubs.is_empty() {
            return vec![false; size];
        }
        let mut net = self.network(j.view, false);
        // 가장 큰 무리는 떨어진 쪽이 아니다.
        let mut groups: Vec<(usize, usize)> = Vec::new();
        for index in (0..size).filter(|&p| j.view.provinces[p].hub > 0) {
            let group = root(&mut net, index);
            match groups.iter_mut().find(|g| g.1 == group) {
                Some(known) => known.0 += 1,
                None => groups.push((1, group)),
            }
        }
        let main = groups.iter().max().map(|g| g.1);
        let mut apart: BTreeSet<usize> = hubs.iter().map(|p| root(&mut net, p.index())).collect();
        apart.retain(|&group| Some(group) != main);
        (0..size)
            .map(|p| apart.contains(&root(&mut net, p)))
            .collect()
    }

    /// 위의 줄이 좁은 구간에 막혀 있으면, 그것을 푸는 일에 그 줄보다 먼저 보낸다. 위의 줄이 그 구간으로 오는 것을
    /// 다 가져가면 구간은 넓어지지 않고, 그러면 위의 줄도 풀리지 않는다. 한 번 앞세운 것은 끝날 때까지 둔다.
    pub(super) fn put_ahead(&mut self) {
        let lines: Vec<Line> = self.list.lines.iter().map(|l| l.0).collect();
        let place = |line| lines.iter().position(|&l| l == line);
        for own in self.own.iter_mut().filter(|o| o.ahead.is_none()) {
            let end = self.relieving.iter().find(|r| Some(r.0) == edge(&own.task));
            let narrow = end.and_then(|r| self.supply.narrow.iter().find(|n| n.at == r.1));
            if let Some(line) = narrow.and_then(|n| n.line)
                && own.line == Line::Rails
                && line != Line::Fighting
                && place(line) < place(own.line)
            {
                own.ahead = Some(line);
            }
        }
    }

    /// 이 일에 먼저 보내는 위의 줄. 그사이에 플레이어가 그 줄을 철도의 줄 아래로 옮겼으면 없다.
    pub(super) fn ahead_of(&self, own: &AutoWork) -> Option<Line> {
        let place = |line| self.list.lines.iter().position(|l| l.0 == line);
        let held_up = own.ahead.filter(|_| own.withdrawn.is_none())?;
        (place(held_up) < place(own.line)).then_some(held_up)
    }

    /// 플레이어가 좁은 구간을 푸는 길의 변을 취소했다. 돌아가는 길을 또 내지 않도록, 그 길이 더 나르려던 칸을
    /// 적는다.
    pub(super) fn refuse_relief(&mut self, edge: Edge) -> bool {
        let found = self.relieving.iter().find(|(e, _)| *e == edge);
        let Some(&(_, at)) = found else { return false };
        match self.unrelieved.iter_mut().find(|r| r.at == at) {
            Some(known) => known.edges.push(edge),
            None => {
                let edges = vec![edge];
                self.unrelieved.push(RefusedRelief { at, edges });
            }
        }
        true
    }

    /// 다 놓았거나 없어진 변은 무엇을 풀려던 것인지 기억할 까닭이 없다.
    pub(super) fn forget_reliefs(&mut self, view: &View) {
        let asked = &self.asked;
        self.relieving.retain(|&(edge, _)| {
            let same = |job: &Job| matches!(*job, Job::Rail { a, b, .. } if (a, b) == edge);
            let mut works = view.faction.works.iter();
            works.any(|w| same(&w.job)) || asked.iter().any(|q| self::edge(&q.task) == Some(edge))
        });
    }
}

/// 이어진 땅에서 넘치는 것을 받을 자리가 있는 허브들. 번호 순이다.
fn with_room(map: &Map, view: &View, net: &Net<'_>, pool: Pool) -> Vec<ProvinceId> {
    let all = (0..view.provinces.len()).map(ProvinceId::from_index);
    let open = all.filter(|&at| net.pools[at.index()] == Some(pool));
    open.filter(|&at| has_room(map, view, net, at)).collect()
}

fn edge(task: &Task) -> Option<Edge> {
    match *task {
        Task::Rail { a, b, .. } => Some((a, b)),
        _ => None,
    }
}
