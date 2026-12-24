//! 전선이 해안을 지키는 법(operations.md §5.2). 어느 칸이 해안이고 무엇이 값진지는 [`Coast`]가 정하고, 여기서는 사단이 이만큼일
//! 때 그 가운데 어디에 설지와, 앞바다에 온 적에게 누구를 부를지를 정한다.

use alloc::vec;
use alloc::vec::Vec;

use sim::ProvinceId;
use view::View;

use crate::desk::Desk;
use crate::map::Map;
use crate::objectives::{Against, Coast, Mission};
use crate::placement::{front_cells, line_up};

/// 국경이 있는 땅에서 항구에 먼저 떼어 두는 사단은 그 땅에 선 전선의 사단의 이만큼(‰, 버림)까지다.
const PORT_SHARE: usize = 150;
/// 국경의 칸마다 이만큼 서면 국경이 찼다고 본다. 그 뒤에 남는 사단이 나머지 해안으로 간다.
const BORDER_FULL: usize = 2;
/// 앞바다에 적의 사단이 보일 때 부르는 사단은 그 해안에서 걸어서 이만큼의 칸 안에 있다.
const CALL: u32 = 5;

/// 이어진 땅 하나에서 전선이 할 일.
pub(crate) struct Stretch {
    /// 여기 선 사단. 호출자가 준 목록에서의 순번이다.
    pub troops: Vec<usize>,
    /// 여기에 맡은 국경이 없는가. 그러면 모든 사단이 해안에 선다.
    pub only_coast: bool,
    /// 꼭 지킬 항구. 비어 있으면 "사단 없는 곳"이다.
    pub due: Vec<ProvinceId>,
    /// 이번에 사단을 세울 해안의 칸. 먼저 채울 것부터다.
    pub posts: Vec<ProvinceId>,
}

/// 전선이 맡은 이어진 땅마다 해안의 어디에 설지 정한다. `at`은 사단마다 선 칸이다.
///
/// 땅은 우리 칸으로만 걸어서 이어진 것이고, 적의 칸에서 싸우는 사단은 번호가 가장 작은 이웃 땅의 것이다.
pub(crate) fn stretches(
    map: &Map,
    ours: impl Fn(ProvinceId) -> bool,
    mission: &Mission,
    at: &[ProvinceId],
) -> Vec<Stretch> {
    let Mission::Front {
        against,
        edges,
        coast,
    } = mission
    else {
        return Vec::new();
    };
    if coast.is_empty() {
        return Vec::new();
    }
    let mut land: Vec<Option<usize>> = vec![None; map.provinces.len()];
    let mut count = 0;
    for start in edges.iter().map(|e| e.0).chain(coast.cells()) {
        if land[start.index()].is_some() || !ours(start) {
            continue;
        }
        land[start.index()] = Some(count);
        let mut queue = vec![start];
        while let Some(here) = queue.pop() {
            for road in map.roads(here) {
                let to = road.to;
                if road.passable() && ours(to) && land[to.index()].is_none() {
                    land[to.index()] = Some(count);
                    queue.push(to);
                }
            }
        }
        count += 1;
    }
    let home = |p: ProvinceId| {
        let mut beside = map.roads(p).iter().filter(|road| road.passable());
        land[p.index()].or_else(|| beside.find_map(|road| land[road.to.index()]))
    };
    let mut border = vec![0; count];
    if !matches!(against, Against::Shore) {
        let mut cells: Vec<_> = edges.iter().map(|e| e.0).collect();
        cells.dedup();
        for piece in cells.into_iter().filter_map(|p| land[p.index()]) {
            border[piece] += 1;
        }
    }
    // 국경의 칸이기도 한 해안에는 국경을 맡은 사단이 이미 선다.
    let bordering = |p: ProvinceId| edges.binary_search_by_key(&p, |e| e.0).is_ok();
    (0..count)
        .map(|piece| {
            let here = |cells: &[ProvinceId]| -> Vec<ProvinceId> {
                let cells = cells.iter().copied();
                cells
                    .filter(|p| land[p.index()] == Some(piece) && !bordering(*p))
                    .collect()
            };
            let troops = (0..at.len()).filter(|&i| home(at[i]) == Some(piece));
            let troops: Vec<_> = troops.collect();
            let mut due = here(&coast.ports);
            let mut left = troops.len();
            if border[piece] > 0 {
                due.truncate(troops.len() * PORT_SHARE / 1000);
                left -= due.len();
                left = due.len() + left.saturating_sub(border[piece] * BORDER_FULL);
            }
            let mut posts = Vec::new();
            for tier in [&coast.ports, &coast.near, &coast.rest] {
                let cells = here(tier);
                let some = left.min(cells.len());
                // 다 채우지 못하는 항구는 값진 것부터, 해안은 줄을 따라 고르게 고른다.
                if some == cells.len() || core::ptr::eq(tier, &raw const coast.ports) {
                    posts.extend(cells.into_iter().take(some));
                } else {
                    let line = line_up(map, &cells);
                    posts.extend((0..some).map(|i| line[i * line.len() / some]));
                }
                left -= some;
            }
            Stretch {
                troops,
                only_coast: border[piece] == 0,
                due,
                posts,
            }
        })
        .collect()
}

/// 전선의 사단이 지금의 수일 때 꼭 지킬 항구. 땅마다 값진 것부터다.
fn due(
    map: &Map,
    ours: impl Fn(ProvinceId) -> bool,
    mission: &Mission,
    at: &[ProvinceId],
) -> Vec<ProvinceId> {
    let stretches = stretches(map, ours, mission, at).into_iter();
    stretches.flat_map(|stretch| stretch.due).collect()
}

/// 전선의 사단이 지금의 수일 때 꼭 지킬 칸: 국경의 모든 칸과, 제 몫([`Stretch::due`])에 드는 항구. 번호 순이다.
/// 전선이 아니면 `None`이다.
pub(crate) fn wanted(
    map: &Map,
    ours: impl Fn(ProvinceId) -> bool,
    mission: Option<&Mission>,
    at: &[ProvinceId],
) -> Option<Vec<ProvinceId>> {
    let mut cells = front_cells(mission)?;
    cells.extend(due(map, ours, mission?, at));
    cells.sort_unstable();
    cells.dedup();
    Some(cells)
}

/// 우리 해안에 온 적의 사단: 해안 칸과 그 수. 칸 번호 순이다.
pub(crate) type Landings = Vec<(ProvinceId, usize)>;

impl Desk {
    /// 이 조직의 전선이 꼭 지킬 칸([`wanted`]). 맨 앞의 작전이 전선이 아니면 `None`이다.
    pub(crate) fn wanted(&self, map: &Map, index: usize) -> Option<Vec<ProvinceId>> {
        let at = self.stand(index);
        wanted(map, |p| self.ours(p), self.armies[index].queue.first(), &at)
    }

    /// 그 가운데 항구.
    pub(crate) fn due_ports(&self, map: &Map, index: usize) -> Vec<ProvinceId> {
        let mission = self.armies[index].queue.first();
        let guards = guarded(mission).is_some_and(|coast| !coast.ports.is_empty());
        match mission.filter(|_| guards) {
            Some(mission) => due(map, |p| self.ours(p), mission, &self.stand(index)),
            None => Vec::new(),
        }
    }

    /// 조직의 사단마다 선 칸.
    fn stand(&self, index: usize) -> Vec<ProvinceId> {
        let troops = self.troops(index);
        troops.map(|i| self.divisions[i].location).collect()
    }

    /// 앞바다에 뜬 적의 사단과, 내려서 우리 해안에서 싸우고 있는 적의 사단을 센다. 바다 한 칸이 여러 해안에 닿으면 값진 쪽 하나로 온다고
    /// 본다: 항구, 공장이 큰 곳, 번호의 차례다.
    pub(crate) fn see_landings(&mut self, map: &Map, view: &View) {
        let site = |p: ProvinceId| &view.provinces[p.index()];
        let ours = |p: &ProvinceId| site(*p).controller == Some(self.faction);
        let mut shores = Vec::new();
        for d in &view.divisions {
            if d.own.is_some() || d.retreating || map.unit_type(d.unit_type).naval {
                continue;
            }
            let lands = map.lanes(d.province).iter().map(|lane| lane.to);
            if map.is_sea(d.province) {
                let worth = |p: &ProvinceId| (site(*p).hub > 0, site(*p).factory);
                let best = lands.filter(ours);
                shores.extend(best.max_by_key(|p| (worth(p), core::cmp::Reverse(*p))));
            } else if ours(&d.province) && lands.count() > 0 {
                shores.push(d.province);
            }
        }
        shores.sort_unstable();
        let landings: Landings = shores
            .chunk_by(|a, b| a == b)
            .map(|same| (same[0], same.len()))
            .collect();
        if landings == self.landings {
            return;
        }
        // 달라진 해안을 맡은 전선만 자리를 다시 나눈다.
        let changed: Vec<_> = {
            let gone = self.landings.iter().filter(|l| !landings.contains(l));
            let new = landings.iter().filter(|l| !self.landings.contains(l));
            gone.chain(new).map(|l| l.0).collect()
        };
        for army in &mut self.armies {
            if let Some(coast) = guarded(army.queue.first())
                && changed.iter().any(|&p| coast.contains(p))
            {
                army.redeploy = true;
            }
        }
        self.landings = landings;
    }
}

/// 이 작전이 지키는 해안.
pub(crate) fn guarded(mission: Option<&Mission>) -> Option<&Coast> {
    match mission {
        Some(Mission::Front { coast, .. }) => Some(coast),
        _ => None,
    }
}

/// 온 적마다 하나, 해안마다 하나를 더 부른다. 가까운 사단부터이고, 부른 사단은 다른 해안으로 다시 부르지 않는다. 사단(`at`에서의 순번)과 갈
/// 해안의 짝을 돌려준다.
pub(crate) fn call(
    map: &Map,
    ours: impl Fn(ProvinceId) -> bool,
    coast: &Coast,
    landings: &[(ProvinceId, usize)],
    at: &[ProvinceId],
) -> Vec<(usize, ProvinceId)> {
    let mut called: Vec<(usize, ProvinceId)> = Vec::new();
    for &(shore, foes) in landings.iter().filter(|l| coast.contains(l.0)) {
        let mut hops: Vec<Option<u32>> = vec![None; map.provinces.len()];
        hops[shore.index()] = Some(0);
        let mut ring = vec![shore];
        for hop in 1..=CALL {
            let mut next = Vec::new();
            for road in ring.iter().flat_map(|&p| map.roads(p)) {
                if road.passable() && ours(road.to) && hops[road.to.index()].is_none() {
                    hops[road.to.index()] = Some(hop);
                    next.push(road.to);
                }
            }
            ring = next;
        }
        let near = at.iter().enumerate();
        let near = near.filter_map(|(i, p)| Some((hops[p.index()]?, i)));
        let mut near: Vec<_> = near
            .filter(|(_, i)| called.iter().all(|(known, _)| known != i))
            .collect();
        near.sort_unstable();
        called.extend(near.into_iter().take(foes + 1).map(|(_, i)| (i, shore)));
    }
    called
}
