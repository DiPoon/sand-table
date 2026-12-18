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
    /// 칸마다, 거기서 짓고 만들 때 생산품이 오는 무리. 닿는 허브가 없으면 `None`이다.
    pools: Vec<Option<Pool>>,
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

    pub(super) fn pool(&self, p: ProvinceId) -> Option<Pool> {
        self.pools[p.index()]
    }

    /// 일이 생산품을 받는 무리. 철도는 어느 끝으로 받아도 된다.
    pub(super) fn pool_of(&self, job: &Job) -> Option<Pool> {
        let (a, b) = job.sites();
        self.pool(a).or_else(|| self.pool(b?))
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
