//! 재고의 장부. 철도로 이어진 허브들의 재고는 한 덩어리이므로 무리마다 따로 센다.
//!
//! 바다 건너 땅의 재고로는 본토에서 아무것도 만들지 못한다. 나라 전체를 더해 세면 닿지 않는 재고를
//! 믿고 일을 벌이게 된다.

use alloc::vec;
use alloc::vec::Vec;
use core::cmp::Reverse;

use sim::{Job, ProvinceId};
use view::View;

use super::follow::find_rail;
use crate::map::Map;

/// 허브의 무리 하나의 번호.
pub(super) type Pool = usize;

pub(super) struct Books {
    /// 칸마다, 거기서 짓고 만들 때 값을 대는 무리: 자재가 닿는 무리 가운데 재고가 가장 많은 것. 가장 가까운
    /// 허브가 비어 있어도 서버는 그다음 허브에서 보낸다. 닿는 허브가 없으면 `None`이다.
    payers: Vec<Option<Pool>>,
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
            payers: vec![None; view.provinces.len()],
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
            books.stock[pool] += own.stock;
            books.storage[pool] += Map::at_level(&map.economy.hub_storage, province.hub);
        }
        for province in &view.provinces {
            let Some(own) = province.own else { continue };
            let Some(hub) = own.zone else { continue };
            let at = root(&mut parent, hub.index());
            let Some(pool) = pool_of_root[at] else {
                continue;
            };
            let output = Map::at_level(&map.economy.factory_output, province.factory);
            books.income[pool] += output * i64::from(own.gathering) / 1000;
        }
        // 재고가 많은 무리부터 제 허브들의 둘레에 이름을 적는다.
        let hubs: Vec<(Pool, ProvinceId)> = (0..view.provinces.len())
            .filter_map(|index| {
                let p = ProvinceId::from_index(index);
                let working = open(p) && view.provinces[index].hub > 0;
                let pool = pool_of_root[root(&mut parent, index)].filter(|_| working)?;
                Some((pool, p))
            })
            .collect();
        let range = range(map, view, hubs.iter().map(|&(_, p)| p).collect());
        let mut richest: Vec<Pool> = (0..books.pools()).collect();
        richest.sort_by_key(|&pool| Reverse(books.stock[pool]));
        for pool in richest {
            let own = hubs.iter().filter(|&&(of, _)| of == pool);
            let around = spread(map, view, own.map(|&(_, p)| p).collect(), range);
            for (p, _) in around {
                books.payers[p.index()].get_or_insert(pool);
            }
        }
        books
    }

    pub(super) fn pools(&self) -> usize {
        self.stock.len()
    }

    /// 일의 값을 대는 무리. 철도는 어느 끝으로 받아도 되므로 재고가 많은 쪽이다.
    pub(super) fn payer(&self, job: &Job) -> Option<Pool> {
        let (a, b) = job.sites();
        let ends = [Some(a), b].into_iter().flatten();
        let payers = ends.filter_map(|p| self.payers[p.index()]);
        payers.max_by_key(|&pool| (self.stock[pool], Reverse(pool)))
    }
}

/// `from`에서 교전이 없는 우리 칸으로 `range`걸음 안에 닿는 칸들과 그 걸음 수. 가까운 순이다.
fn spread(map: &Map, view: &View, from: Vec<ProvinceId>, range: usize) -> Vec<(ProvinceId, usize)> {
    let mut seen = vec![false; view.provinces.len()];
    for p in &from {
        seen[p.index()] = true;
    }
    let mut queue: Vec<_> = from.into_iter().map(|p| (p, 0)).collect();
    let mut next = 0;
    while let Some(&(p, steps)) = queue.get(next) {
        next += 1;
        if steps == range {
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

/// 허브가 나눠 주는 가장 먼 걸음 수. 규칙의 표는 접속할 때 오지 않으므로 뷰에서 읽는다: 회복이 닿는 끝이
/// 보이면 거기까지다. 땅이 작아 끝이 보이지 않으면 어디든 닿는 것으로 본다.
fn range(map: &Map, view: &View, hubs: Vec<ProvinceId>) -> usize {
    let mut farthest = 0;
    let mut ends = false;
    for (p, steps) in spread(map, view, hubs, usize::MAX) {
        let Some(own) = view.provinces[p.index()].own else {
            continue;
        };
        if own.delivery > 0 {
            farthest = farthest.max(steps);
        }
        ends |= own.delivery == 0 || own.beyond == 0;
    }
    match ends {
        true => farthest,
        false => usize::MAX,
    }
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
