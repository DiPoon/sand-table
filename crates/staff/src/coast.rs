//! 전선이 해안을 지키는 법(operations.md §5.2). 어느 칸이 해안이고 무엇이 값진지는 [`Coast`]가 정하고, 여기서는 사단이 이만큼일
//! 때 그 가운데 어디에 설지와, 앞바다에 온 적에게 누구를 부를지를 정한다.

use alloc::collections::BTreeMap;
use alloc::vec;
use alloc::vec::Vec;

use sim::{FactionId, ProvinceId};
use view::View;

use crate::desk::Desk;
use crate::division::{Assignment, Division};
use crate::map::Map;
use crate::objectives::{Coast, Mission};
use crate::placement::{front_cells, line_up, spread};

/// 국경이 있는 땅에서 항구에 먼저 떼어 두는 사단은 그 땅에 선 전선의 사단의 이만큼(‰, 버림)까지다.
const PORT_SHARE: usize = 150;
/// 국경의 칸마다 이만큼 서면 국경이 찼다고 본다. 그 뒤에 남는 사단이 나머지 해안으로 간다.
const BORDER_FULL: usize = 2;
/// 국경을 지키는 땅에서 앞바다에 적의 사단이 보일 때 부르는 사단은 그 해안에서 걸어서 이만큼의 칸 안에 있다.
const CALL: u32 = 5;
/// 섬이나 국경이 없는 땅에서는 이만큼의 칸 안에 있는 사단까지 부른다. 나흘쯤 걷는 거리이고, 큰 섬의 한쪽 끝의 항구에서 다른
/// 끝의 해안까지다.
const CALL_FAR: u32 = 10;

/// 칸과 거기에 설 사단의 수.
pub(crate) type Seat = (ProvinceId, usize);
/// 부른 사단(호출자가 준 목록에서의 순번)과 갈 해안.
pub(crate) type Call = (usize, ProvinceId);

/// 칸마다의 주인과, 그 가운데 우리.
#[derive(Clone, Copy)]
pub(crate) struct Owners<'a> {
    pub control: &'a [Option<FactionId>],
    pub us: FactionId,
}

impl Owners<'_> {
    pub(crate) fn ours(self, p: ProvinceId) -> bool {
        self.control[p.index()] == Some(self.us)
    }

    /// 이 칸이 있는 땅덩어리에 제 땅의 절반 이상을 둔 다른 나라가 있는가. 없으면 그 땅덩어리의 적은 바다를 건너온 것이다.
    fn shares_home(self, map: &Map, p: ProvinceId) -> bool {
        // 나라마다 (여기 있는 칸, 모든 칸).
        let mut land = vec![(0, 0); map.factions];
        for (owner, mass) in self.control.iter().zip(&map.landmass) {
            if let Some(owner) = owner {
                let land = &mut land[owner.index()];
                land.0 += usize::from(*mass == map.landmass[p.index()]);
                land.1 += 1;
            }
        }
        land[self.us.index()] = (0, 0);
        land.iter().any(|&(here, all)| here > 0 && here * 2 >= all)
    }
}

/// 전선이 맡은 이어진 땅 하나.
pub(crate) struct Stretch {
    /// 여기 선 사단. 호출자가 준 목록에서의 순번이다.
    pub troops: Vec<usize>,
    /// 맡은 국경의 칸. 섬에서는 내린 적과 맞닿은 칸이다. 번호 순이다. 비어 있으면 모든 사단이 해안에 선다.
    pub border: Vec<ProvinceId>,
    /// 꼭 지킬 항구. 비어 있으면 "사단 없는 곳"이다.
    pub due: Vec<ProvinceId>,
    /// 경계보다 항구가 먼저인가. 다른 나라의 본토와 이어지지 않은 땅이다.
    pub island: bool,
    /// 이 땅의 해안에 온 적에게 부르는 사단은 걸어서 이만큼의 칸 안에 있다.
    reach: u32,
    /// 지킬 해안: 값진 항구, 먼저 채울 해안, 나머지. 국경이기도 한 칸은 국경을 맡은 사단이 이미 서므로 뺀다. 섬의 항구는
    /// 거꾸로 여기에 두고 국경에서 뺀다.
    coast: [Vec<ProvinceId>; 3],
}

/// 전선이 맡은 이어진 땅들. `at`은 사단마다 선 칸이다. 해안을 지키지 않는 작전이면 비어 있다.
///
/// 땅은 우리 칸으로만 걸어서 이어진 것이고, 적의 칸에서 싸우는 사단은 번호가 가장 작은 이웃 땅의 것이다.
pub(crate) fn stretches(
    map: &Map,
    owners: Owners<'_>,
    mission: &Mission,
    at: &[ProvinceId],
) -> Vec<Stretch> {
    let ours = |p| owners.ours(p);
    let coast = guarded(Some(mission)).filter(|coast| !coast.is_empty());
    let (Some(coast), Some(border)) = (coast, front_cells(Some(mission))) else {
        return Vec::new();
    };
    let mut land: Vec<Option<usize>> = vec![None; map.provinces.len()];
    let mut count = 0;
    for start in border.iter().copied().chain(coast.cells()) {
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
    let homes: Vec<_> = at.iter().map(|&p| home(p)).collect();
    let ports = &coast.ports;
    let stretch = |piece: usize| {
        let here = |cells: &[ProvinceId]| -> Vec<ProvinceId> {
            let cells = cells.iter().copied();
            cells.filter(|p| land[p.index()] == Some(piece)).collect()
        };
        let shore = |cells: &[ProvinceId]| {
            let mut cells = here(cells);
            cells.retain(|p| border.binary_search(p).is_err());
            cells
        };
        let troops: Vec<_> = (0..at.len()).filter(|&i| homes[i] == Some(piece)).collect();
        let mut border = here(&border);
        let mut coast = [&coast.ports, &coast.near, &coast.rest].map(|cells| shore(cells));
        let shared = border.first().is_some_and(|&p| owners.shares_home(map, p));
        let mut due;
        if shared {
            due = coast[0].clone();
            due.truncate(troops.len() * PORT_SHARE / 1000);
        } else {
            // 섬에 내린 적과의 경계는 국경으로 치지 않는다. 거기에 매달리면 적이 옆의 빈 항구로 걸어 들어온다. 그 경계에 걸친
            // 항구도 항구로 센다.
            due = here(ports);
            border.retain(|p| !due.contains(p));
            coast[0].clone_from(&due);
        }
        Stretch {
            troops,
            border,
            due,
            island: !shared,
            reach: if shared { CALL } else { CALL_FAR },
            coast,
        }
    };
    (0..count).map(stretch).collect()
}

impl Stretch {
    /// 이 땅에서 앞바다의 적에게 갈 사단([`call`]). 해안마다 이어진다.
    pub(crate) fn sent(&self, called: &[Call]) -> Vec<Call> {
        let here = called.iter().filter(|c| self.troops.contains(&c.0));
        let mut sent: Vec<_> = here.copied().collect();
        sent.sort_by_key(|c| c.1);
        sent
    }

    /// 이 전선이 사단을 세울 수 있는 칸인가.
    pub(crate) fn has(&self, p: ProvinceId) -> bool {
        let mut cells = self.border.iter().chain(self.coast.iter().flatten());
        cells.any(|&cell| cell == p)
    }

    /// `n`사단이 설 칸과 칸마다의 수. 줄을 따라 이웃한 칸끼리 이어지고, 더하면 `n`이다(칸이 하나도 없으면 비어 있다). 국경의 칸은 설
    /// 사단이 없어도 0으로 든다. `covered`는 앞바다의 적에게 부른 사단이 이미 가는 칸이라 뺀다.
    pub(crate) fn seats(&self, map: &Map, n: usize, covered: &[ProvinceId]) -> Vec<Seat> {
        let open = |p: &ProvinceId| !covered.contains(p);
        let nothing_else = !self
            .border
            .iter()
            .chain(self.coast.iter().flatten())
            .any(open);
        let left = |cells: &[ProvinceId]| -> Vec<ProvinceId> {
            let cells = cells.iter().copied();
            cells.filter(|p| nothing_else || open(p)).collect()
        };
        let border = left(&self.border);
        // 국경이 있으면 먼저 떼어 둔 항구와, 국경이 차고 남은 사단만 해안에 선다.
        let mut spare = n;
        if !border.is_empty() {
            let ports = left(&self.due).len().min(n);
            spare = ports + (n - ports).saturating_sub(border.len() * BORDER_FULL);
        }
        let mut shore = Vec::new();
        for (tier, cells) in self.coast.iter().enumerate() {
            let cells = left(cells);
            let some = spare.min(cells.len());
            // 다 채우지 못하는 항구는 값진 것부터, 해안은 줄을 따라 고르게 고른다.
            if some == cells.len() || tier == 0 {
                shore.extend(cells.into_iter().take(some));
            } else {
                let line = line_up(map, &cells);
                shore.extend((0..some).map(|i| line[i * line.len() / some]));
            }
            spare -= some;
        }
        let mut quota: BTreeMap<ProvinceId, usize> = BTreeMap::new();
        if border.is_empty() {
            // 한 번씩 다 섰으면 먼저 채울 것부터 겹쳐 선다.
            let many = shore.len();
            let stacked = |rank: usize| (n + many - 1 - rank) / many;
            quota.extend(shore.iter().enumerate().map(|(i, &p)| (p, stacked(i))));
        } else {
            quota.extend(shore.iter().map(|&p| (p, 1)));
            let line = line_up(map, &border);
            quota.extend(
                line.iter()
                    .copied()
                    .zip(spread(map, &line, n - shore.len())),
            );
        }
        let cells: Vec<_> = quota.keys().copied().collect();
        let line = line_up(map, &cells).into_iter();
        line.map(|p| (p, quota[&p])).collect()
    }
}

/// 전선의 사단이 지금의 수일 때 꼭 지킬 항구. 땅마다 값진 것부터다.
fn due(map: &Map, owners: Owners<'_>, mission: &Mission, at: &[ProvinceId]) -> Vec<ProvinceId> {
    let stretches = stretches(map, owners, mission, at).into_iter();
    stretches.flat_map(|stretch| stretch.due).collect()
}

/// 전선의 사단이 지금의 수일 때 꼭 지킬 칸: 국경의 모든 칸과, 제 몫([`Stretch::due`])에 드는 항구. 번호 순이다.
/// 전선이 아니면 `None`이다.
pub(crate) fn wanted(
    map: &Map,
    owners: Owners<'_>,
    mission: Option<&Mission>,
    at: &[ProvinceId],
) -> Option<Vec<ProvinceId>> {
    let mut cells = front_cells(mission)?;
    cells.extend(due(map, owners, mission?, at));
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
        wanted(map, self.owners(), self.armies[index].queue.first(), &at)
    }

    /// 그 가운데 항구.
    pub(crate) fn due_ports(&self, map: &Map, index: usize) -> Vec<ProvinceId> {
        let mission = self.armies[index].queue.first();
        let guards = guarded(mission).is_some_and(|coast| !coast.ports.is_empty());
        match mission.filter(|_| guards) {
            Some(mission) => due(map, self.owners(), mission, &self.stand(index)),
            None => Vec::new(),
        }
    }

    fn owners(&self) -> Owners<'_> {
        Owners {
            control: &self.control,
            us: self.faction,
        }
    }

    /// 조직의 사단마다 선 칸.
    fn stand(&self, index: usize) -> Vec<ProvinceId> {
        let troops = self.troops(index);
        troops.map(|i| self.divisions[i].location).collect()
    }

    /// 앞바다에 뜬 적의 사단과, 내려서 우리 해안에서 싸우고 있는 적의 사단을 센다. 바다 한 칸이 여러 해안에 닿으면 값진 쪽 하나로 온다고
    /// 본다: 항구, 공장이 큰 곳, 번호의 차례다. 남의 땅과 맞닿은 해안의 칸에 있는 적은 걸어서 왔을 수 있으므로, 그 앞바다에서 먼저 보았을
    /// 때만 센다.
    ///
    /// 여러 해안 가운데서는 항구가 아니면 이미 사단을 많이 보낸 곳이 먼저다. 배가 한 칸 움직일 때마다 온 섬의 사단이 갈 곳을 바꾸지 않게 한다.
    pub(crate) fn landings(&self, map: &Map, view: &View) -> Landings {
        let site = |p: ProvinceId| &view.provinces[p.index()];
        let ours = |p: &ProvinceId| site(*p).controller == Some(self.faction);
        let mut shores = Vec::new();
        for d in &view.divisions {
            if d.own.is_some() || d.retreating || map.unit_type(d.unit_type).naval {
                continue;
            }
            let lands = map.lanes(d.province).iter().map(|lane| lane.to);
            if map.is_sea(d.province) {
                let holds = |p: ProvinceId| {
                    let there = self.divisions.iter().map(Stand::of);
                    there.filter(|stand| stand.holds == Some(p)).count()
                };
                let worth = |p: &ProvinceId| (site(*p).hub > 0, holds(*p), site(*p).factory);
                let best = lands.filter(ours);
                shores.extend(best.max_by_key(|p| (worth(p), core::cmp::Reverse(*p))));
            } else if ours(&d.province)
                && lands.count() > 0
                && (self.landings.iter().any(|l| l.0 == d.province)
                    || map
                        .roads(d.province)
                        .iter()
                        .all(|road| !road.passable() || ours(&road.to)))
            {
                shores.push(d.province);
            }
        }
        shores.sort_unstable();
        let shores = shores.chunk_by(|a, b| a == b);
        shores.map(|same| (same[0], same.len())).collect()
    }

    /// 새 뷰에서 우리 해안에 온 적을 본다([`Desk::landings`]). 달라졌으면 그 해안을 맡은 전선이 자리를 다시 나눈다.
    pub(crate) fn see_landings(&mut self, map: &Map, view: &View) {
        let landings = self.landings(map, view);
        if landings == self.landings {
            self.call_newcomers(map);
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

    /// 적이 앞바다에 머무는 동안 가까이 온 사단이 있어 부를 사단이 늘었으면 자리를 다시 나누게 한다.
    fn call_newcomers(&mut self, map: &Map) {
        for index in 0..self.armies.len() {
            let army = &self.armies[index];
            let coast = guarded(army.queue.first()).filter(|_| army.active() && !army.redeploy);
            let Some(coast) = coast else { continue };
            if !self.landings.iter().any(|l| coast.contains(l.0)) {
                continue;
            }
            let ashore = |&i: &usize| !map.is_sea(self.divisions[i].location);
            let troops: Vec<_> = self.troops(index).filter(ashore).collect();
            let stands: Vec<_> = troops
                .iter()
                .map(|&i| Stand::of(&self.divisions[i]))
                .collect();
            let at: Vec<_> = stands.iter().map(|s| s.at).collect();
            let mission = army.queue.first().expect("해안을 지키는 전선이다");
            let stretches = stretches(map, self.owners(), mission, &at);
            let called = call(
                map,
                self.owners(),
                coast,
                &stretches,
                &self.landings,
                &stands,
            );
            // 멀리서 오고 있는 사단도 그 해안의 것으로 센다.
            let hold = |p| stands.iter().filter(|s| s.holds == Some(p)).count();
            let come = |p| called.iter().filter(|c| c.1 == p).count();
            self.armies[index].redeploy = called.iter().any(|c| hold(c.1) < come(c.1));
        }
    }
}

/// 사단이 어디에 있고 어디를 지키는가.
#[derive(Clone, Copy)]
pub(crate) struct Stand {
    at: ProvinceId,
    pub(crate) holds: Option<ProvinceId>,
    /// 부른 해안에서 빈 항구로 돌렸다([`Stand::turn_to`]).
    pub(crate) turned: bool,
}

impl Stand {
    pub(crate) fn of(d: &Division) -> Self {
        Self {
            at: d.location,
            holds: d.post.filter(|_| d.assignment == Assignment::Hold),
            turned: false,
        }
    }

    /// 부른 해안 대신 이 빈 항구를 지키게 한다.
    pub(crate) fn turn_to(&mut self, port: ProvinceId) {
        self.holds = Some(port);
        self.turned = true;
    }
}

/// 이 작전이 지키는 해안.
pub(crate) fn guarded(mission: Option<&Mission>) -> Option<&Coast> {
    match mission {
        Some(Mission::Front { coast, .. }) => Some(coast),
        _ => None,
    }
}

/// 꼭 지킬 항구마다, 거기를 지키거나 그리로 가는 사단 하나. 거기 서 있는 사단이 먼저다. 그 항구와 땅이 끊긴 사단은 세지 않는다.
/// `stands`에서의 순번이다.
fn keepers(stretches: &[Stretch], stands: &[Stand]) -> Vec<usize> {
    let mut keepers = Vec::new();
    for stretch in stretches {
        for &port in &stretch.due {
            let troops = stretch.troops.iter().copied();
            let hold = troops.filter(|&i| stands[i].holds == Some(port));
            keepers.extend(hold.min_by_key(|&i| (stands[i].at != port, i)));
        }
    }
    keepers
}

/// 온 적마다 하나, 해안마다 하나를 더 부른다. 꼭 지킬 항구([`Stretch::due`])에 하나뿐인 사단은 다른 해안으로 부르지 않는다. 이미 거기를
/// 지키거나 그리로 가는 사단이 먼저이고, 그다음은 가까운 사단이다. 그래서 적이 그대로면 부른 사단도 그대로다. 부른 사단은 다른 해안으로 다시 부르지 않는다. 사단(`stands`에서의 순번)과 갈 해안의 짝을 돌려준다.
pub(crate) fn call(
    map: &Map,
    owners: Owners<'_>,
    coast: &Coast,
    stretches: &[Stretch],
    landings: &[(ProvinceId, usize)],
    stands: &[Stand],
) -> Vec<Call> {
    let keepers = keepers(stretches, stands);
    let alarms: Vec<_> = landings.iter().filter(|l| coast.contains(l.0)).collect();
    let mut near: Vec<_> = alarms
        .iter()
        .map(|&&(shore, _)| {
            let land = stretches.iter().find(|stretch| stretch.has(shore));
            let reach = land.map_or(0, |stretch| stretch.reach);
            within_call(map, owners, shore, reach, stands)
        })
        .collect();
    let mut called: Vec<Call> = Vec::new();
    for already in [true, false] {
        for (&&(shore, foes), near) in alarms.iter().zip(&mut near) {
            let there = called.iter().filter(|c| c.1 == shore).count();
            near.retain(|&(_, i)| called.iter().all(|c| c.0 != i));
            let fit = near.iter().map(|n| n.1);
            let fit = fit.filter(|&i| match already {
                true => stands[i].holds == Some(shore),
                false => !keepers.contains(&i),
            });
            let fit: Vec<_> = fit.take(foes + 1 - there).map(|i| (i, shore)).collect();
            called.extend(fit);
        }
    }
    called
}

/// 이 해안에서 걸어서 `reach`칸 안에 있는 사단: 걸을 칸의 수와 순번. 가까운 것부터다.
fn within_call(
    map: &Map,
    owners: Owners<'_>,
    shore: ProvinceId,
    reach: u32,
    stands: &[Stand],
) -> Vec<(u32, usize)> {
    let mut hops: Vec<Option<u32>> = vec![None; map.provinces.len()];
    hops[shore.index()] = Some(0);
    let mut ring = vec![shore];
    for hop in 1..=reach {
        let mut next = Vec::new();
        for road in ring.iter().flat_map(|&p| map.roads(p)) {
            if road.passable() && owners.ours(road.to) && hops[road.to.index()].is_none() {
                hops[road.to.index()] = Some(hop);
                next.push(road.to);
            }
        }
        ring = next;
    }
    let stands = stands.iter().enumerate();
    let near = stands.filter_map(|(i, stand)| Some((hops[stand.at.index()]?, i)));
    let mut near: Vec<_> = near.collect();
    near.sort_unstable();
    near
}
