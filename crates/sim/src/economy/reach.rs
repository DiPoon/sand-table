//! 물류 거리: 허브에서 몇 칸 떨어져 있는가(economy.md §3).
//!
//! 거리는 칸 수(홉)로만 센다. km와 지형은 보지 않는다. 길은 그 진영이 통제하고 싸우지 않는
//! 칸(열린 칸)으로만 이어진다. 싸우는 칸과 적의 칸은 사단에게 나눠 주는 길의 **끝**이 될 수만
//! 있다.

use alloc::vec;
use alloc::vec::Vec;

use crate::id::{FactionId, ProvinceId};
use crate::state::{ProvinceState, State};
use crate::world::{EconomyRules, World};

/// 칸 하나에서 가장 가까운 허브.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Nearest {
    /// 허브가 있는 칸.
    pub hub: ProvinceId,
    /// 거기까지의 칸 수. 허브가 있는 칸은 0이다.
    pub hops: usize,
}

/// 한 진영의 허브들이 닿는 범위. 통제자, 교전, 허브의 위치에서 나오는 파생 값이라 저장하지 않는다.
#[derive(Debug, Clone)]
pub struct Reach {
    /// 칸마다 열려 있는가.
    open: Vec<bool>,
    /// 열린 칸마다 가장 가까운 허브. 닿지 않으면 `None`이다.
    nearest: Vec<Option<Nearest>>,
    /// 가동 중인 허브의 칸. 번호 순.
    hubs: Vec<ProvinceId>,
}

impl Reach {
    /// 지금 상태에서 진영 `faction`의 범위. 화면에 보이는 스테이트와 효율이 이것이다.
    pub fn now(world: &World, state: &State, faction: FactionId) -> Self {
        let embattled: Vec<bool> = state.provinces.iter().map(|p| p.in_battle).collect();
        Self::of(world, &state.provinces, &embattled, faction)
    }

    /// 칸마다의 통제자와 허브, 싸우는 칸에서 범위를 구한다.
    ///
    /// 모든 허브에서 함께 한 칸씩 넓힌다(너비 우선 탐색). 허브를 번호 순으로 넣고 시작하면
    /// 줄의 순서가 (칸 수, 허브의 번호) 순으로 남으므로, 먼저 닿은 허브가 가장 가까운 허브이고
    /// 같은 거리면 번호가 작은 허브다.
    pub(crate) fn of(
        world: &World,
        provinces: &[ProvinceState],
        embattled: &[bool],
        faction: FactionId,
    ) -> Self {
        let open: Vec<bool> = provinces
            .iter()
            .zip(embattled)
            .map(|(p, &embattled)| p.controller == Some(faction) && !embattled)
            .collect();
        let mut nearest = vec![None; provinces.len()];
        let mut hubs = Vec::new();
        for (index, province) in provinces.iter().enumerate() {
            if province.hub > 0 && open[index] {
                let hub = ProvinceId::from_index(index);
                nearest[index] = Some(Nearest { hub, hops: 0 });
                hubs.push(hub);
            }
        }
        let mut queue = hubs.clone();
        let mut next = 0;
        while let Some(&here) = queue.get(next) {
            next += 1;
            let Some(Nearest { hub, hops }) = nearest[here.index()] else {
                continue;
            };
            for edge in &world.province(here).edges {
                let to = edge.to.index();
                if open[to] && nearest[to].is_none() && world.passable(edge.to) {
                    nearest[to] = Some(Nearest {
                        hub,
                        hops: hops + 1,
                    });
                    queue.push(edge.to);
                }
            }
        }
        Self {
            open,
            nearest,
            hubs,
        }
    }

    /// 가동 중인 허브의 칸. 번호 순.
    pub fn hubs(&self) -> &[ProvinceId] {
        &self.hubs
    }

    /// 이 진영의 물류가 지나갈 수 있는 칸인가.
    pub fn is_open(&self, province: ProvinceId) -> bool {
        self.open[province.index()]
    }

    /// 열린 칸에서 가장 가까운 허브.
    pub fn nearest(&self, province: ProvinceId) -> Option<Nearest> {
        self.nearest[province.index()]
    }

    /// 칸의 생산품이 모이는 허브와 집결 효율(‰). 모일 곳이 없거나 효율이 0이면 `None`이고,
    /// 그 칸은 어느 스테이트에도 들지 않는다.
    pub fn state_of(&self, world: &World, province: ProvinceId) -> Option<(ProvinceId, i32)> {
        let nearest = self.nearest(province)?;
        let efficiency = EconomyRules::efficiency(&world.rules.economy.gathering, nearest.hops);
        let efficiency = i32::try_from(efficiency).expect("효율은 1000 이하다");
        (efficiency > 0).then_some((nearest.hub, efficiency))
    }

    /// 칸에 있는 사단이 받는 가장 높은 분배 효율(‰). 닿는 허브가 없으면 0이다. 싸우는 칸과
    /// 적의 칸도 물을 수 있다.
    pub fn delivery(&self, world: &World, province: ProvinceId) -> i32 {
        let hops = if self.is_open(province) {
            self.nearest(province).map(|n| n.hops)
        } else {
            world
                .province(province)
                .edges
                .iter()
                .filter_map(|edge| self.nearest(edge.to))
                .map(|n| n.hops + 1)
                .min()
        };
        let table = &world.rules.economy.delivery;
        let efficiency = hops.map_or(0, |hops| EconomyRules::efficiency(table, hops));
        i32::try_from(efficiency).expect("효율은 1000 이하다")
    }

    /// 열린 칸에서 바깥으로 한 걸음 더 나간 사단이 받을 분배 효율(‰). 0이면 이 칸이 회복이 닿는
    /// 끝이다. 열리지 않은 칸이나 닿는 허브가 없는 칸이면 0이다.
    pub fn beyond(&self, world: &World, province: ProvinceId) -> i32 {
        let table = &world.rules.economy.delivery;
        let nearest = self.nearest(province);
        let efficiency = nearest.map_or(0, |n| EconomyRules::efficiency(table, n.hops + 1));
        i32::try_from(efficiency).expect("효율은 1000 이하다")
    }

    /// 칸에 나눠 줄 수 있는 허브와 그 분배 효율(‰). 가까운 순, 같으면 번호 순이다.
    pub(crate) fn hubs_around(
        &self,
        world: &World,
        province: ProvinceId,
    ) -> Vec<(ProvinceId, i64)> {
        let table = &world.rules.economy.delivery;
        let mut found = Vec::new();
        let mut reached = vec![false; self.open.len()];
        reached[province.index()] = true;
        // 이번 거리의 칸들. 받는 칸에서 거꾸로 한 칸씩 넓힌다.
        let mut ring = vec![province];
        for &efficiency in table {
            if efficiency == 0 {
                break;
            }
            let start = found.len();
            let is_hub = |p: &ProvinceId| self.hubs.binary_search(p).is_ok();
            found.extend(ring.iter().copied().filter(is_hub).map(|p| (p, efficiency)));
            found[start..].sort_unstable();
            let mut wider = Vec::new();
            for here in ring {
                for edge in &world.province(here).edges {
                    let to = edge.to.index();
                    if self.open[to] && !reached[to] && world.passable(edge.to) {
                        reached[to] = true;
                        wider.push(edge.to);
                    }
                }
            }
            ring = wider;
        }
        found
    }
}
