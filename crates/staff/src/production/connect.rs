//! 허브 잇기: 철도망에서 떨어진 우리 허브를 새 철도(레벨 1)로 잇는다.
//!
//! 철도로 이어진 허브들을 한 무리로 보고, 우리 땅으로 닿는 무리들을 새 변의 값이 가장 적게 들도록 모두
//! 잇는다(최소 신장 나무). 그래서 떨어진 허브는 가장 싸게 닿는 무리에 붙고, 조각이 여럿이면 싼 것부터
//! 잇는다. 이미 짓고 있는 변은 이은 것으로 친다.
//!
//! 플레이어가 이 줄의 길을 취소하면 그 길이 이으려던 두 허브를 이어진 것으로 친다([`RefusedLink`]): 그
//! 옆으로 돌아가는 길을 또 놓지 않는다. 취소한 변 자체는 철도가 아니므로 다른 길도 지나지 않는다.

use alloc::collections::{BTreeMap, BinaryHeap};
use alloc::vec;
use alloc::vec::Vec;
use core::cmp::Reverse;

use sim::{Job, ProvinceId};
use view::View;

use super::books::{Pool, root};
use super::choose::{Judgement, Outcome, Raised, Try, count, job};
use super::follow::find_rail;
use super::{GivenUp, Line, Production, RefusedLink, Standing, Task};

/// 두 무리를 잇는 길 하나.
struct Link {
    /// 새로 놓을 변. 한 무리에서 다른 무리로 가는 차례다.
    edges: Vec<(ProvinceId, ProvinceId)>,
    /// 두 무리의 이름: 저마다 번호가 가장 작은 허브.
    hubs: (ProvinceId, ProvinceId),
}

impl Production {
    pub(super) fn connect(&mut self, j: &mut Judgement<'_>, standing: &mut Standing) {
        self.forget_links(j.view);
        let net = self.network(j.view, true);
        let mut agreed = self.agreed(j.view, net.clone());
        let mut built = self.network(j.view, false);
        let refused = groups(j.view, &mut net.clone()) > groups(j.view, &mut agreed.clone());
        built = self.agreed(j.view, built);
        let (apart, left) = (groups(j.view, &mut built), groups(j.view, &mut agreed));
        let links = self.links(j, &net, &mut agreed);
        standing.done = count(apart.saturating_sub(left));
        standing.goal = standing.done + count(links.len());
        standing.apart = count(outside(j.view, &mut agreed));
        let mut outcome = Outcome::refused(refused);
        for link in links {
            let hubs = link.hubs;
            let (tried, laid) = j.lay(Line::Connect, j.richer_first(link));
            let laid = laid.into_iter().map(|edge| (edge, hubs));
            self.joining.extend(laid);
            if !outcome.add(tried.map(Raised::from)) {
                break;
            }
        }
        outcome.tell(j, standing);
    }

    /// 다 놓았거나 없어진 변은 무엇을 이으려던 것인지 기억할 까닭이 없다.
    fn forget_links(&mut self, view: &View) {
        let asked = &self.asked;
        self.joining.retain(|&((a, b), _)| {
            let rail = |job: &Job| matches!(*job, Job::Rail { a: x, b: y, .. } if (x, y) == (a, b));
            let same = |t: &Task| matches!(*t, Task::Rail { a: x, b: y, .. } if (x, y) == (a, b));
            let mut works = view.faction.works.iter();
            works.any(|w| rail(&w.job)) || asked.iter().any(|q| same(&q.task))
        });
    }

    /// 칸마다 철도로 이어진 무리의 대표. `coming`이면 짓고 있는 변도 센다. 교전으로 잠깐 끊긴 철도는 이어진
    /// 것이다: 싸움이 끝나면 다시 나른다.
    pub(super) fn network(&self, view: &View, coming: bool) -> Vec<usize> {
        let mut parent: Vec<usize> = (0..view.provinces.len()).collect();
        for rail in view.rails.iter().filter(|r| r.level > 0) {
            join(view, &mut parent, rail.a, rail.b);
        }
        if coming {
            for work in &view.faction.works {
                if let Job::Rail { a, b, .. } = work.job {
                    join(view, &mut parent, a, b);
                }
            }
            for asked in &self.asked {
                if let Task::Rail { a, b, .. } = asked.task {
                    join(view, &mut parent, a, b);
                }
            }
        }
        parent
    }

    /// 플레이어가 취소한 길의 양쪽을 이어진 것으로 친다. 그 사이에는 어디로도 다시 놓지 않는다.
    fn agreed(&self, view: &View, mut parent: Vec<usize>) -> Vec<usize> {
        let ours = |side: &[ProvinceId]| {
            let mut hubs = side.iter().copied();
            hubs.find(|p| view.provinces[p.index()].own.is_some())
        };
        for link in &self.refused {
            if let (Some(a), Some(b)) = (ours(&link.sides.0), ours(&link.sides.1)) {
                join(view, &mut parent, a, b);
            }
        }
        parent
    }

    /// 플레이어가 허브 잇기의 변을 취소했다. 그 길이 이으려던 양쪽의 허브를 모두 적어 둔다: 그중 하나를
    /// 잃어도 나머지가 남는다.
    pub(super) fn refuse(&mut self, view: &View, edge: (ProvinceId, ProvinceId)) {
        let link = self.joining.iter().find(|(e, _)| *e == edge);
        let Some(&(_, (a, b))) = link else { return };
        let known = self.refused.iter_mut().find(|r| {
            let (x, y) = &r.sides;
            x.contains(&a) && y.contains(&b)
        });
        if let Some(refused) = known {
            refused.edges.push(edge);
            return;
        }
        let mut net = self.network(view, false);
        let mut side = |name: ProvinceId| {
            let group = root(&mut net, name.index());
            let all = (0..view.provinces.len()).map(ProvinceId::from_index);
            let hub = |p: &ProvinceId| *p == name || view.provinces[p.index()].hub > 0;
            all.filter(|p| hub(p) && root(&mut net, p.index()) == group)
                .collect()
        };
        let sides = (side(a), side(b));
        self.refused.push(RefusedLink {
            sides,
            edges: vec![edge],
        });
    }
}

/// 두 칸이 모두 우리 땅이면 한 무리로 합친다.
fn join(view: &View, parent: &mut [usize], a: ProvinceId, b: ProvinceId) {
    let ours = |p: ProvinceId| view.provinces[p.index()].own.is_some();
    if ours(a) && ours(b) {
        let (a, b) = (root(parent, a.index()), root(parent, b.index()));
        parent[a.max(b)] = a.min(b);
    }
}

/// 가동 중인 우리 허브의 칸. 교전 중인 허브는 싸움이 끝난 다음에 잇는다.
fn hubs(view: &View) -> impl Iterator<Item = ProvinceId> {
    let working = |p: &view::ProvinceView| p.own.is_some() && p.hub > 0 && !p.in_battle;
    let all = view.provinces.iter().enumerate();
    all.filter(move |(_, p)| working(p))
        .map(|(index, _)| ProvinceId::from_index(index))
}

/// 허브가 가장 많은 무리의 밖에 있는 허브의 수.
fn outside(view: &View, parent: &mut [usize]) -> usize {
    let mut sizes: BTreeMap<usize, usize> = BTreeMap::new();
    for hub in hubs(view) {
        *sizes.entry(root(parent, hub.index())).or_default() += 1;
    }
    sizes.values().sum::<usize>() - sizes.values().max().copied().unwrap_or(0)
}

/// 허브가 든 무리의 수.
fn groups(view: &View, parent: &mut [usize]) -> usize {
    let mut roots: Vec<usize> = hubs(view).map(|p| root(parent, p.index())).collect();
    roots.sort_unstable();
    roots.dedup();
    roots.len()
}

impl Production {
    /// 이을 길들. 싼 것부터다. `net`은 지금의 철도망이고, `agreed`는 거기에 취소한 길을 이은 것으로 친
    /// 것이다. 고른 길로 이어 가며 `agreed`를 고친다.
    fn links(&self, j: &Judgement<'_>, net: &[usize], agreed: &mut [usize]) -> Vec<Link> {
        let view = j.view;
        let size = view.provinces.len();
        let mut net = net.to_vec();
        let groups: Vec<usize> = (0..size).map(|p| root(&mut net, p)).collect();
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
        // 이웃으로 철도를 잇는 값. 이미 이어져 있으면 0이고, 자재가 닿지 않거나 플레이어가 취소한 변이면 없다.
        let price = |a: ProvinceId, b: ProvinceId| -> Option<i64> {
            if groups[a.index()] == groups[b.index()] {
                return Some(0);
            }
            let (a, b) = (a.min(b), a.max(b));
            let refused = self.gave_up(GivenUp::Rail(Line::Connect, a, b))
                || self.refused.iter().any(|r| r.edges.contains(&(a, b)));
            (!refused && (reached(a) || reached(b))).then(|| {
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
            let (x, y) = (root(agreed, x), root(agreed, y));
            if x == y {
                continue;
            }
            let name = |agreed: &mut [usize], group: usize| {
                hubs(view).find(|p| root(agreed, p.index()) == group)
            };
            let (Some(first), Some(second)) = (name(agreed, x), name(agreed, y)) else {
                continue;
            };
            agreed[x.max(y)] = x.min(y);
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
                hubs: (first, second),
            });
        }
        links
    }
}

impl Judgement<'_> {
    /// 이을 변을 재고가 넉넉한 쪽부터 늘어놓는다.
    fn richer_first(&self, link: Link) -> Vec<Task> {
        let task = |(a, b): (ProvinceId, ProvinceId)| Task::Rail {
            a: a.min(b),
            b: a.max(b),
            level: 1,
        };
        let mut tasks: Vec<Task> = link.edges.into_iter().map(task).collect();
        let stock = |p: ProvinceId| self.books.pool(p).map(|pool| self.books.stock[pool]);
        if stock(link.hubs.1) > stock(link.hubs.0) {
            tasks.reverse();
        }
        tasks
    }

    /// 길 하나를 놓거나 넓힌다. `tasks`의 앞에서부터 한 번에 벌일 수 있는 만큼씩 이어 간다. 나머지는 그것이
    /// 끝난 다음에 다시 따진다. 새로 시킨 변도 함께 돌려준다.
    ///
    /// 변마다 값을 대는 무리가 다를 수 있다. 길의 모든 변에 댈 수 있는 무리가 있어야 시작한다: 없으면 짓다 만
    /// 채 자리만 차지한다.
    ///
    /// 생산품이 모이지 않는 허브만 닿는 변이 있으면 그것부터 놓는다. 서버는 다른 변에도 그 허브의 재고를 쓸 수
    /// 있으므로, 함께 놓으면 그 변이 끝나기 전에 바닥난다.
    pub(super) fn lay(
        &mut self,
        line: Line,
        mut tasks: Vec<Task>,
    ) -> (Option<Try>, Vec<(ProvinceId, ProvinceId)>) {
        let nothing = |tried| (Some(tried), Vec::new());
        // 앞의 길과 함께 쓰는 변은 이미 시켰다.
        tasks.retain(|&t| !self.sites.contains(&site(t)));
        let whole: i64 = tasks.iter().map(|&t| self.cost(t)).sum();
        let mut paid: Vec<(Task, Pool)> = Vec::new();
        for task in tasks {
            let Some(pool) = self.giver(line, &job(task), whole) else {
                return nothing(Try::Barren);
            };
            paid.push((task, pool));
        }
        let first = self.safe_first(&paid);
        if first.is_empty() && !paid.is_empty() {
            return nothing(Try::Short(false)); // 먼저 놓은 변이 끝나기를 기다린다
        }
        let count = first.len();
        let now = self.line_room.min(self.room).min(count);
        // 무리마다 (길 전체의 값, 지금 시킬 변의 값).
        let mut shares: BTreeMap<Pool, (i64, i64)> = BTreeMap::new();
        for &(task, pool) in &paid {
            shares.entry(pool).or_default().0 += self.cost(task);
        }
        for &(task, pool) in &first[..now] {
            shares.entry(pool).or_default().1 += self.cost(task);
        }
        // 들어오는 것도 없고 재고도 모자라면 기다려도 모이지 않는다. 아래의 줄을 세우지 않는다.
        let hopeless = |(&pool, &(all, _)): (&Pool, &(i64, i64))| {
            self.books.income[pool] == 0 && self.left[pool] < all
        };
        if shares.iter().any(hopeless) {
            return nothing(Try::Barren);
        }
        if now == 0 && !paid.is_empty() {
            return (None, Vec::new());
        }
        // 변마다 함께 지으므로, 한 변에 걸리는 동안 들어올 것을 센다.
        let longest = first.iter().map(|&(task, _)| self.cost(task)).max();
        let ticks = longest.unwrap_or(0) / self.map.economy.rail_pace;
        let short = shares
            .iter()
            .find(|&(&pool, &(_, cost))| cost > 0 && !self.affords(pool, cost, ticks));
        if let Some((&pool, _)) = short {
            let turn = self.in_turn(pool);
            self.save_up(pool);
            return nothing(Try::Short(turn));
        }
        let mut laid = Vec::new();
        for &(task, pool) in &first[..now] {
            self.reserve(line, pool, self.cost(task));
            self.begin(line, task, pool);
            if let (a, Some(b)) = site(task) {
                laid.push((a, b));
            }
        }
        (Some(Try::Started), laid)
    }

    /// 길의 변 가운데 지금 놓아도 되는 것. 생산품이 모이지 않는 무리가 대기로 한 다른 변의 몫을 빼 쓸 수 있는
    /// 변은 뺀다.
    fn safe_first(&self, paid: &[(Task, Pool)]) -> Vec<(Task, Pool)> {
        let barren = |pool: Pool| self.books.income[pool] == 0;
        let mut kept = self.reserved.clone();
        for &(task, pool) in paid.iter().filter(|p| barren(p.1)) {
            kept[pool] += self.cost(task);
        }
        let mut taken = vec![0; kept.len()];
        let mut first = Vec::new();
        for &(task, pool) in paid {
            let cost = self.cost(task);
            let others: Vec<Pool> = self
                .reaching(&job(task))
                .into_iter()
                .filter(|&p| p != pool && kept[p] > 0)
                .collect();
            let spare = |&p: &Pool| self.books.stock[p] >= kept[p] + taken[p] + cost;
            if others.iter().all(spare) {
                for p in others {
                    taken[p] += cost;
                }
                first.push((task, pool));
            }
        }
        first
    }
}

/// 일하는 칸이나 변.
fn site(task: Task) -> (ProvinceId, Option<ProvinceId>) {
    job(task).sites()
}
