//! 보급(rules.md §5), 틱의 단계 2.4.
//!
//! 진영마다 "통제하는 보급 허브에서 각 프로빈스까지의 가장 싼 비용"을 구하고, 그 거리를
//! 보급 수준(‰)으로 바꾼다. 보급은 그 진영이 통제하는 프로빈스에서만 다음 프로빈스로
//! 뻗는다. 그래서 적 통제 프로빈스가 길을 끊으면 닿지 않는다.
//!
//! 보급 수준은 프로빈스의 통제자만으로 정해지는 순수한 값이다. 통제자가 바뀌지 않은
//! 틱에는 지난 결과를 그대로 쓴다. 다시 계산해도 같은 값이 나오므로 결과에는 영향이 없다.

use alloc::collections::BinaryHeap;
use alloc::vec;
use alloc::vec::Vec;
use core::cmp::Reverse;

use crate::id::{FactionId, ProvinceId};
use crate::occupancy::Occupancy;
use crate::state::{ProvinceState, State};
use crate::world::World;

/// 진영별 보급 수준의 표와, 그것을 다시 계산할 때 쓰는 버퍼.
pub(crate) struct SupplyMap {
    provinces: usize,
    /// 표를 계산할 때의 통제자. `None`이면 아직 계산한 적이 없다.
    computed_for: Option<Vec<Option<FactionId>>>,
    /// `[진영의 칸 번호 × 프로빈스 수 + 프로빈스]`의 보급 수준(‰).
    levels: Vec<i32>,
    /// 허브에서의 가장 싼 비용. 닿지 않았으면 `None`.
    cost: Vec<Option<i64>>,
    /// 넓힐 차례를 기다리는 `(비용, 프로빈스)`. 작은 것부터 꺼낸다.
    queue: BinaryHeap<Reverse<(i64, ProvinceId)>>,
}

impl SupplyMap {
    /// 빈 표를 만든다.
    pub(crate) fn new(provinces: usize, factions: usize) -> Self {
        Self {
            provinces,
            computed_for: None,
            levels: vec![0; provinces * factions],
            cost: vec![None; provinces],
            queue: BinaryHeap::new(),
        }
    }

    /// 진영 `faction`이 프로빈스 `province`에서 받는 보급 수준(‰).
    /// 먼저 [`SupplyMap::refresh`]로 표를 지금 상태에 맞춰야 한다.
    ///
    /// 표는 진영마다 한 줄씩 이어 붙인 한 `Vec`이다. 범위 밖의 프로빈스가 다음 진영의 줄을
    /// 조용히 읽지 않도록 먼저 확인한다. 엔진 안에서는 확인된 번호로만 부른다.
    pub(crate) fn level(&self, faction: FactionId, province: ProvinceId) -> i32 {
        assert!(
            province.index() < self.provinces,
            "province {province:?} is outside the supply table"
        );
        self.levels[faction.index() * self.provinces + province.index()]
    }

    /// 통제자가 지난번 계산과 다르면 표를 다시 계산한다.
    pub(crate) fn refresh(&mut self, world: &World, provinces: &[ProvinceState]) {
        // `zip`은 짧은 쪽에 맞춰 끝나므로 길이를 먼저 맞춰 본다.
        let unchanged = self.computed_for.as_ref().is_some_and(|old| {
            old.len() == provinces.len()
                && old
                    .iter()
                    .zip(provinces)
                    .all(|(old, now)| *old == now.controller)
        });
        if unchanged {
            return;
        }
        // 지난번 벡터를 꺼내 다시 채운다. 처음 한 번만 할당한다.
        let mut controllers = self.computed_for.take().unwrap_or_default();
        controllers.clear();
        controllers.extend(provinces.iter().map(|p| p.controller));

        for index in 0..world.factions.len() {
            self.compute_faction(world, &controllers, FactionId::from_index(index));
        }
        self.computed_for = Some(controllers);
    }

    /// 진영 하나의 보급 수준을 계산한다.
    fn compute_faction(
        &mut self,
        world: &World,
        controllers: &[Option<FactionId>],
        faction: FactionId,
    ) {
        // 데이터의 거리는 평지 기준 km라서, 간선 비용(km × ‰)과 단위를 맞춘다.
        let full = world.rules.supply_full_range * 1000;
        let max = world.rules.supply_max_range * 1000;
        let ours = |p: ProvinceId| controllers[p.index()] == Some(faction);

        self.cost.fill(None);
        self.queue.clear();
        for (index, province) in world.provinces.iter().enumerate() {
            let id = ProvinceId::from_index(index);
            if province.hub && ours(id) {
                self.cost[index] = Some(0);
                self.queue.push(Reverse((0, id)));
            }
        }
        while let Some(Reverse((cost, here))) = self.queue.pop() {
            if self.cost[here.index()] != Some(cost) || cost >= max {
                continue;
            }
            // 적의 프로빈스까지는 닿지만, 거기서 더 뻗지는 않는다.
            if !ours(here) {
                continue;
            }
            for edge in &world.province(here).edges {
                let Some(step) = world.cost_into(edge) else {
                    continue;
                };
                let next = cost + step;
                if self.cost[edge.to.index()].is_none_or(|known| next < known) {
                    self.cost[edge.to.index()] = Some(next);
                    self.queue.push(Reverse((next, edge.to)));
                }
            }
        }

        let start = faction.index() * self.provinces;
        let levels = &mut self.levels[start..start + self.provinces];
        for (level, cost) in levels.iter_mut().zip(&self.cost) {
            *level = match *cost {
                Some(d) if d < max => {
                    if d <= full {
                        1000
                    } else {
                        let level = 1000 * (max - d) / (max - full);
                        i32::try_from(level).expect("보급 수준은 0과 1000 사이다")
                    }
                }
                // 닿지 않았거나 max_range 이상.
                _ => 0,
            };
        }
    }
}

/// 단계 2.4: 사단마다 보급 수준을 고치고, 보급이 0이면 병력을 잃게 한다.
pub(crate) fn run(
    world: &World,
    state: &mut State,
    supply: &mut SupplyMap,
    occupancy: &mut Occupancy,
) {
    supply.refresh(world, &state.provinces);
    let attrition = world.rules.attrition;
    for division in state.divisions.iter_mut().filter(|d| d.is_alive()) {
        division.supply = supply.level(division.faction, division.location);
        if division.supply == 0 {
            if i64::from(division.strength) <= attrition {
                occupancy.kill(division);
            } else {
                let loss = i32::try_from(attrition).expect("병력보다 작으므로 i32에 들어간다");
                division.strength -= loss;
            }
        }
    }
}
