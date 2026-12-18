//! 재고의 장부. 철도로 이어진 허브들의 재고는 한 덩어리이므로 무리마다 따로 센다.
//!
//! 바다 건너 땅의 재고로는 본토에서 아무것도 만들지 못한다. 나라 전체를 더해 세면 닿지 않는 재고를
//! 믿고 일을 벌이게 된다.

use alloc::vec;
use alloc::vec::Vec;

use sim::{Job, ProvinceId};
use view::View;

use super::follow::find_rail;
use crate::map::Map;

/// 허브의 무리 하나의 번호.
pub(super) type Pool = usize;

pub(super) struct Books {
    /// 칸마다, 거기서 짓고 만들 때 생산품이 오는 무리: 가장 가까운 허브의 것. 닿는 허브가 없으면
    /// `None`이다.
    pools: Vec<Option<Pool>>,
    /// 가동 중인 허브와 그 무리. 번호 순이다.
    hubs: Vec<(ProvinceId, Pool)>,
    /// 무리마다의 재고.
    pub stock: Vec<i64>,
    /// 무리마다의 최대 저장량.
    pub storage: Vec<i64>,
    /// 무리마다 틱당 모이는 양.
    pub income: Vec<i64>,
}

impl Books {
    /// 가동 중인 허브(교전 중이 아닌 우리 허브)를 철도로 이어진 것끼리 묶는다.
    pub(super) fn of(map: &Map, view: &View) -> Self {
        let open = |p: ProvinceId| {
            let province = &view.provinces[p.index()];
            province.own.is_some() && !province.in_battle
        };
        // 서로소 집합: 칸마다 같은 무리의 다른 칸을 가리키고, 끝까지 따라가면 대표가 나온다.
        let mut parent: Vec<usize> = (0..view.provinces.len()).collect();
        for rail in view.rails.iter().filter(|r| r.level > 0) {
            if open(rail.a) && open(rail.b) {
                let (a, b) = (
                    root(&mut parent, rail.a.index()),
                    root(&mut parent, rail.b.index()),
                );
                parent[a.max(b)] = a.min(b);
            }
        }
        let mut books = Self {
            pools: vec![None; view.provinces.len()],
            hubs: Vec::new(),
            stock: Vec::new(),
            storage: Vec::new(),
            income: Vec::new(),
        };
        let mut pool_of_root: Vec<Option<Pool>> = vec![None; view.provinces.len()];
        for (index, province) in view.provinces.iter().enumerate() {
            let Some(own) = province
                .own
                .filter(|_| province.hub > 0 && !province.in_battle)
            else {
                continue;
            };
            let at = root(&mut parent, index);
            let pool = *pool_of_root[at].get_or_insert_with(|| {
                books.stock.push(0);
                books.storage.push(0);
                books.income.push(0);
                books.stock.len() - 1
            });
            books.hubs.push((ProvinceId::from_index(index), pool));
            books.stock[pool] += own.stock;
            books.storage[pool] += Map::at_level(&map.economy.hub_storage, province.hub);
        }
        for (index, province) in view.provinces.iter().enumerate() {
            let Some(own) = province.own else { continue };
            let Some(hub) = own.zone else { continue };
            let at = root(&mut parent, hub.index());
            let Some(pool) = pool_of_root[at] else {
                continue;
            };
            books.pools[index] = Some(pool);
            let output = Map::at_level(&map.economy.factory_output, province.factory);
            books.income[pool] += output * i64::from(own.gathering) / 1000;
        }
        books
    }

    pub(super) fn pools(&self) -> usize {
        self.stock.len()
    }

    pub(super) fn hubs_of(&self, pool: Pool) -> Vec<ProvinceId> {
        let own = self.hubs.iter().filter(|h| h.1 == pool);
        own.map(|h| h.0).collect()
    }

    pub(super) fn pool(&self, p: ProvinceId) -> Option<Pool> {
        self.pools[p.index()]
    }

    /// 일이 생산품을 받는 무리. 철도는 어느 끝으로 받아도 된다.
    pub(super) fn pool_of(&self, job: &Job) -> Option<Pool> {
        let (a, b) = job.sites();
        self.pool(a).or_else(|| self.pool(b?))
    }

    /// 허브가 적어도 이만큼의 걸음까지는 나눠 준다.
    ///
    /// 규칙의 표는 접속할 때 오지 않으므로 뷰에서 읽는다: 회복이 닿는 가장 먼 칸과, 거기서 한 걸음 더 나가도
    /// 닿는가. 큰 땅에서는 규칙의 한도와 같고, 허브가 촘촘한 작은 땅에서는 그보다 짧을 수 있다. 그래서 참모는
    /// 지금까지 본 가장 큰 값을 기억한다.
    pub(super) fn steps(&self, map: &Map, view: &View) -> usize {
        let hubs = self.hubs.iter().map(|&(p, _)| p).collect();
        let reached = |(p, steps): (ProvinceId, usize)| {
            let own = view.provinces[p.index()].own?;
            match (own.delivery > 0, own.beyond > 0) {
                (_, true) => Some(steps + 1),
                (true, false) => Some(steps),
                (false, false) => None,
            }
        };
        let around = spread(map, view, hubs, usize::MAX);
        around.into_iter().filter_map(reached).max().unwrap_or(0)
    }

    /// 일에 생산품이 닿는 무리 모두. 가장 가까운 허브가 비어 있으면 서버는 그다음 허브에서 보낸다.
    /// `steps`는 [`Self::steps`]다.
    pub(super) fn around(&self, map: &Map, view: &View, steps: usize, job: &Job) -> Vec<Pool> {
        let (a, b) = job.sites();
        let ends = [Some(a), b].into_iter().flatten().collect();
        let mut pools: Vec<Pool> = spread(map, view, ends, steps)
            .into_iter()
            .filter_map(|(p, _)| {
                let at = self.hubs.binary_search_by_key(&p, |&(hub, _)| hub).ok()?;
                Some(self.hubs[at].1)
            })
            .collect();
        pools.sort_unstable();
        pools.dedup();
        pools
    }
}

/// `from`에서 교전이 없는 우리 칸으로 `most`걸음 안에 닿는 칸들과 그 걸음 수. 가까운 순이다.
fn spread(map: &Map, view: &View, from: Vec<ProvinceId>, most: usize) -> Vec<(ProvinceId, usize)> {
    let mut seen = vec![false; view.provinces.len()];
    for p in &from {
        seen[p.index()] = true;
    }
    let mut queue: Vec<_> = from.into_iter().map(|p| (p, 0)).collect();
    let mut next = 0;
    while let Some(&(p, steps)) = queue.get(next) {
        next += 1;
        if steps == most {
            break; // 가까운 순이므로 남은 것도 모두 끝이다
        }
        for road in map.roads(p) {
            let to = &view.provinces[road.to.index()];
            let open = to.own.is_some() && !to.in_battle && road.passable();
            if open && !seen[road.to.index()] {
                seen[road.to.index()] = true;
                queue.push((road.to, steps + 1));
            }
        }
    }
    queue
}

/// `at`이 든 무리의 대표.
pub(super) fn root(parent: &mut [usize], mut at: usize) -> usize {
    while parent[at] != at {
        parent[at] = parent[parent[at]]; // 다음에 더 짧게 따라가도록 줄인다
        at = parent[at];
    }
    at
}

/// 일을 끝내는 데 더 드는 생산품.
pub(super) fn remaining(map: &Map, view: &View, job: &Job) -> i64 {
    let economy = &map.economy;
    let (table, from, goal, spent) = match *job {
        Job::Factory { at, level } => {
            let p = &view.provinces[at.index()];
            let spent = p.own.map_or(0, |own| own.factory_work);
            (&economy.factory_cost, p.factory, level, spent)
        }
        Job::Hub { at, level } => {
            let p = &view.provinces[at.index()];
            let spent = p.own.map_or(0, |own| own.hub_work);
            (&economy.hub_cost, p.hub, level, spent)
        }
        Job::Rail { a, b, level } => {
            let rail = find_rail(view, a, b);
            let spent = rail.and_then(|r| r.work).unwrap_or(0);
            (
                &economy.rail_cost,
                rail.map_or(0, |r| r.level),
                level,
                spent,
            )
        }
        Job::Raise {
            unit_type,
            progress,
            ..
        } => return map.unit_type(unit_type).raise_cost - progress,
    };
    let levels = usize::from(goal.saturating_sub(from));
    let cost: i64 = table.iter().skip(usize::from(from)).take(levels).sum();
    (cost - spent).max(0)
}
