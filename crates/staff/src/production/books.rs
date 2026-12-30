//! 재고의 장부. 보내기는 이어진 땅 안에서만 가므로 이어진 땅마다 따로 센다.
//!
//! 바다 건너 땅의 재고로는 본토에서 아무것도 만들지 못한다. 나라 전체를 더해 세면 닿지 않는 재고를
//! 믿고 일을 벌이게 된다.

use alloc::vec;
use alloc::vec::Vec;

use sim::{Job, ProvinceId};
use view::View;

use super::follow::find_rail;
use crate::map::Map;
use crate::supply::{Pool, joined};

pub(super) struct Books {
    /// 열린 칸마다 이어진 땅의 번호. 싸우는 칸이나 남의 칸이면 없다.
    pools: Vec<Option<Pool>>,
    /// 이어진 땅마다, 허브에 쌓인 재고. 공장과 전선의 칸에 있는 것은 세지 않는다: 곧 떠나거나 쓰일 것이다.
    pub stock: Vec<i64>,
    /// 이어진 땅마다의 허브의 최대 저장량.
    pub storage: Vec<i64>,
    /// 이어진 땅마다의 허브의 수.
    pub hubs: Vec<i64>,
    /// 이어진 땅마다 틱당 만드는 양.
    pub income: Vec<i64>,
}

impl Books {
    pub(super) fn of(map: &Map, view: &View) -> Self {
        let open = |(index, p): (usize, &view::ProvinceView)| {
            p.own.is_some() && !p.in_battle && map.passable(ProvinceId::from_index(index))
        };
        let open: Vec<bool> = view.provinces.iter().enumerate().map(open).collect();
        let pools = joined(map, &open);
        let count = pools.iter().flatten().max().map_or(0, |&last| last + 1);
        let mut books = Self {
            pools,
            stock: vec![0; count],
            storage: vec![0; count],
            hubs: vec![0; count],
            income: vec![0; count],
        };
        for (index, province) in view.provinces.iter().enumerate() {
            let (Some(pool), Some(own)) = (books.pools[index], province.own) else {
                continue;
            };
            books.income[pool] += Map::at_level(&map.economy.factory_output, province.factory);
            if province.hub > 0 {
                books.hubs[pool] += 1;
                books.stock[pool] += own.stock;
                books.storage[pool] += Map::at_level(&map.economy.hub_storage, province.hub);
            }
        }
        books
    }

    pub(super) fn pools(&self) -> usize {
        self.stock.len()
    }

    pub(super) fn pool(&self, p: ProvinceId) -> Option<Pool> {
        self.pools[p.index()]
    }

    /// 일이 생산품을 받는 땅. 철도는 어느 끝으로 받아도 된다.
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
        Job::Demolish { .. } => return 0,
    };
    let levels = usize::from(goal.saturating_sub(from));
    let cost: i64 = table.iter().skip(usize::from(from)).take(levels).sum();
    (cost - spent).max(0)
}
