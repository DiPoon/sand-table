//! 허브 잇기: 철도망에서 떨어진 우리 허브를 새 철도(레벨 1)로 잇는다.
//!
//! 철도로 이어진 허브들을 한 무리로 보고, 우리 땅으로 닿는 무리들을 새 변의 값이 가장 적게 들도록 모두
//! 잇는다(최소 신장 나무). 그래서 떨어진 허브는 가장 싸게 닿는 무리에 붙고, 조각이 여럿이면 싼 것부터
//! 잇는다. 이미 짓고 있는 변은 이은 것으로, 플레이어가 취소한 변도 이은 것으로 친다: 그 옆으로 돌아가는
//! 길을 또 놓지 않는다.

use alloc::collections::{BTreeMap, BinaryHeap};
use alloc::vec;
use alloc::vec::Vec;
use core::cmp::Reverse;

use sim::{Job, ProvinceId};
use view::View;

use super::books::{Pool, root};
use super::choose::{Judgement, Outcome, Raised, Try, count};
use super::follow::find_rail;
use super::{GivenUp, Line, Production, Standing, Task};

/// 두 무리를 잇는 길 하나.
struct Link {
    /// 새로 놓을 변. 첫 무리에서 둘째 무리로 가는 차례다.
    edges: Vec<(ProvinceId, ProvinceId)>,
    /// 길이 시작하고 끝나는 칸. 저마다 제 무리의 철도나 허브에 있다.
    ends: (ProvinceId, ProvinceId),
}

impl Production {
    pub(super) fn connect(&self, j: &mut Judgement<'_>, standing: &mut Standing) {
        let mut built = self.network(j.view, false);
        let mut coming = self.network(j.view, true);
        let links = links(j, &mut coming.clone());
        let (apart, left) = (groups(j.view, &mut built), groups(j.view, &mut coming));
        standing.done = count(apart.saturating_sub(left));
        standing.goal = standing.done + count(links.len());
        let mut outcome = Outcome::default();
        if !links.is_empty() {
            let mut supply = Supply::of(j);
            for link in links {
                if !outcome.add(j.lay(link, &mut supply).map(Raised::from)) {
                    break;
                }
            }
        }
        outcome.tell(j, standing);
    }

    /// 칸마다 철도로 이어진 무리의 대표. `coming`이면 짓고 있는 변도 센다. 교전으로 잠깐 끊긴 철도는 이어진
    /// 것이다: 싸움이 끝나면 다시 나른다.
    fn network(&self, view: &View, coming: bool) -> Vec<usize> {
        let mut parent: Vec<usize> = (0..view.provinces.len()).collect();
        let ours = |p: ProvinceId| view.provinces[p.index()].own.is_some();
        let mut join = |a: ProvinceId, b: ProvinceId| {
            if ours(a) && ours(b) {
                let (a, b) = (root(&mut parent, a.index()), root(&mut parent, b.index()));
                parent[a.max(b)] = a.min(b);
            }
        };
        for rail in view.rails.iter().filter(|r| r.level > 0) {
            join(rail.a, rail.b);
        }
        for &what in &self.given_up {
            if let GivenUp::Rail(Line::Connect, a, b) = what {
                join(a, b);
            }
        }
        if coming {
            for work in &view.faction.works {
                if let Job::Rail { a, b, .. } = work.job {
                    join(a, b);
                }
            }
            for asked in &self.asked {
                if let Task::Rail { a, b, .. } = asked.task {
                    join(a, b);
                }
            }
        }
        parent
    }
}

/// 가동 중인 우리 허브의 칸. 교전 중인 허브는 싸움이 끝난 다음에 잇는다.
fn hubs(view: &View) -> impl Iterator<Item = ProvinceId> {
    let working = |p: &view::ProvinceView| p.own.is_some() && p.hub > 0 && !p.in_battle;
    let all = view.provinces.iter().enumerate();
    all.filter(move |(_, p)| working(p))
        .map(|(index, _)| ProvinceId::from_index(index))
}

/// 허브가 든 무리의 수.
fn groups(view: &View, parent: &mut [usize]) -> usize {
    let mut roots: Vec<usize> = hubs(view).map(|p| root(parent, p.index())).collect();
    roots.sort_unstable();
    roots.dedup();
    roots.len()
}

/// 이을 길들. 싼 것부터다. `parent`는 지금의 무리이고, 고른 길로 이어 가며 고친다.
fn links(j: &Judgement<'_>, parent: &mut [usize]) -> Vec<Link> {
    let view = j.view;
    let size = view.provinces.len();
    let groups: Vec<usize> = (0..size).map(|p| root(parent, p)).collect();
    let mut named = vec![false; size];
    for hub in hubs(view) {
        named[groups[hub.index()]] = true;
    }
    // 무리가 하나뿐이면 볼 것이 없다.
    if named.iter().filter(|&&n| n).count() < 2 {
        return Vec::new();
    }
    let open = |p: ProvinceId| {
        let province = &view.provinces[p.index()];
        province.own.is_some() && !province.in_battle && j.map.passable(p)
    };
    let reached = |p: ProvinceId| {
        view.provinces[p.index()]
            .own
            .is_some_and(|o| o.delivery > 0)
    };
    // 이웃으로 철도를 잇는 값. 이미 있으면 0이고, 자재가 닿지 않는 곳이면 없다.
    let price = |a: ProvinceId, b: ProvinceId| -> Option<i64> {
        if groups[a.index()] == groups[b.index()] {
            return Some(0);
        }
        (reached(a) || reached(b)).then(|| {
            let (a, b) = (a.min(b), a.max(b));
            let spent = find_rail(view, a, b).and_then(|r| r.work).unwrap_or(0);
            (j.map.economy.rail_cost.first().copied().unwrap_or(0) - spent).max(1)
        })
    };
    // 허브가 있는 모든 무리에서 함께 넓힌다. 칸마다 가장 싸게 닿는 무리와, 거기서 온 칸이 남는다.
    let mut cost = vec![i64::MAX; size];
    let mut from: Vec<Option<ProvinceId>> = vec![None; size];
    let mut source: Vec<Option<usize>> = vec![None; size];
    let mut queue = BinaryHeap::new();
    for index in 0..size {
        let p = ProvinceId::from_index(index);
        if named[groups[index]] && open(p) {
            cost[index] = 0;
            source[index] = Some(groups[index]);
            queue.push(Reverse((0, p)));
        }
    }
    while let Some(Reverse((so_far, p))) = queue.pop() {
        if so_far > cost[p.index()] {
            continue;
        }
        for road in j.map.roads(p) {
            let to = road.to;
            let Some(more) = price(p, to).filter(|_| open(to)) else {
                continue;
            };
            if so_far + more < cost[to.index()] {
                cost[to.index()] = so_far + more;
                from[to.index()] = Some(p);
                source[to.index()] = source[p.index()];
                queue.push(Reverse((so_far + more, to)));
            }
        }
    }
    // 서로 다른 무리에서 온 칸이 맞닿은 곳마다 길이 하나 있다. 싼 것부터, 아직 떨어진 것끼리 잇는다.
    let mut meetings = Vec::new();
    for a in (0..size).map(ProvinceId::from_index) {
        for road in j.map.roads(a).iter().filter(|r| r.to > a) {
            let b = road.to;
            let (Some(x), Some(y)) = (source[a.index()], source[b.index()]) else {
                continue;
            };
            if x != y
                && let Some(between) = price(a, b)
            {
                meetings.push((cost[a.index()] + between + cost[b.index()], a, b));
            }
        }
    }
    meetings.sort_unstable();
    let back = |mut p: ProvinceId| {
        let mut way = vec![p];
        while let Some(before) = from[p.index()] {
            way.push(before);
            p = before;
        }
        way
    };
    let mut links = Vec::new();
    for (_, a, b) in meetings {
        let (Some(x), Some(y)) = (source[a.index()], source[b.index()]) else {
            continue;
        };
        let (x, y) = (root(parent, x), root(parent, y));
        if x == y {
            continue;
        }
        parent[x.max(y)] = x.min(y);
        let mut way = back(a);
        way.reverse();
        way.extend(back(b));
        let new = |pair: &&[ProvinceId]| groups[pair[0].index()] != groups[pair[1].index()];
        links.push(Link {
            edges: way
                .windows(2)
                .filter(new)
                .map(|pair| (pair[0], pair[1]))
                .collect(),
            ends: (way[0], way[way.len() - 1]),
        });
    }
    links
}

/// 자재가 어디까지 닿는가. 허브는 철도가 아니라 걸음 수로 나눠 주므로, 넉넉한 무리라도 먼 변에는 주지
/// 못한다.
struct Supply {
    /// 허브가 나눠 주는 가장 먼 걸음 수. 규칙의 표는 참모에게 오지 않으므로 뷰에서 읽는다.
    range: usize,
    /// 물어본 무리마다, 칸에서 그 무리의 가장 가까운 허브까지의 걸음 수.
    steps: BTreeMap<Pool, Vec<usize>>,
}

impl Supply {
    fn of(j: &Judgement<'_>) -> Self {
        let steps = steps(j, |_| true);
        let reached = |index: &usize| {
            let own = j.view.provinces[*index].own;
            steps[*index] < usize::MAX && own.is_some_and(|o| o.delivery > 0)
        };
        let range = (0..steps.len()).filter(reached).map(|index| steps[index]);
        Self {
            range: range.max().unwrap_or(0),
            steps: BTreeMap::new(),
        }
    }

    /// 이 무리의 허브가 변의 어느 끝에든 닿는가.
    fn reaches(&mut self, j: &Judgement<'_>, pool: Pool, (a, b): (ProvinceId, ProvinceId)) -> bool {
        let steps = self
            .steps
            .entry(pool)
            .or_insert_with(|| steps(j, |hub| j.books.pool(hub) == Some(pool)));
        steps[a.index()].min(steps[b.index()]) <= self.range
    }
}

/// 칸마다 고른 허브 가운데 가장 가까운 것까지의 걸음 수. 교전이 없는 우리 칸으로만 간다.
fn steps(j: &Judgement<'_>, chosen: impl Fn(ProvinceId) -> bool) -> Vec<usize> {
    let mut steps = vec![usize::MAX; j.view.provinces.len()];
    let mut queue: Vec<ProvinceId> = hubs(j.view).filter(|&p| chosen(p)).collect();
    for hub in &queue {
        steps[hub.index()] = 0;
    }
    let mut next = 0;
    while let Some(&p) = queue.get(next) {
        next += 1;
        for road in j.map.roads(p) {
            let to = &j.view.provinces[road.to.index()];
            let open = to.own.is_some() && !to.in_battle && road.passable();
            if open && steps[road.to.index()] == usize::MAX {
                steps[road.to.index()] = steps[p.index()] + 1;
                queue.push(road.to);
            }
        }
    }
    steps
}

impl Judgement<'_> {
    /// 길 하나를 놓는다. 재고가 넉넉한 쪽에서 시작해, 한 번에 벌일 수 있는 만큼씩 이어 간다. 나머지는 거기까지
    /// 이은 다음에 잇는다. 넉넉한 쪽의 허브가 닿지 않는 변이 있으면 다른 쪽에도 재고나 들어오는 것이 있어야
    /// 시작한다. 없으면 짓다 만 채 자리만 차지한다.
    fn lay(&mut self, link: Link, supply: &mut Supply) -> Option<Try> {
        let Link { mut edges, ends } = link;
        let (near, far) = (self.books.pool(ends.0), self.books.pool(ends.1));
        let stock = |pool: Option<Pool>| pool.map(|p| self.left[p]);
        let (pool, turned) = match stock(far) > stock(near) {
            true => (far, true),
            false => (near, false),
        };
        if turned {
            edges.reverse();
        }
        let Some(pool) = pool else {
            return Some(Try::Short(false));
        };
        let beyond = edges.iter().filter(|&&e| !supply.reaches(self, pool, e));
        let beyond = beyond.count();
        if beyond > 0 {
            let other = if turned { near } else { far };
            let each = self.map.economy.rail_cost.first().copied().unwrap_or(0);
            let able = other
                .is_some_and(|p| self.books.income[p] > 0 || self.left[p] >= each * count(beyond));
            if !able {
                return Some(Try::Short(false));
            }
        }
        let tasks: Vec<Task> = edges
            .into_iter()
            .take(self.line_room.min(self.room).max(1))
            .map(|(a, b)| Task::Rail {
                a: a.min(b),
                b: a.max(b),
                level: 1,
            })
            .collect();
        let cost: i64 = tasks.iter().map(|&t| self.cost(t)).sum();
        let ticks = cost / count(tasks.len()).max(1) / self.map.economy.rail_pace;
        self.start_from(pool, Line::Connect, &tasks, cost, ticks)
    }
}
