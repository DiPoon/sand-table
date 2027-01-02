//! 전선이 해안을 지키는 법(operations.md §5.2). 어느 칸이 해안이고 무엇이 값진지는 [`Coast`]가 정하고, 여기서는 사단이 이만큼일
//! 때 그 가운데 어디에 설지와, 적이 왔을 때 누가 어디로 갈지([`Stretch::plan`])를 정한다.

use alloc::collections::BTreeMap;
use alloc::rc::Rc;
use alloc::vec;
use alloc::vec::Vec;

use sim::{FactionId, ProvinceId};
use view::View;

use crate::desk::Desk;
use crate::division::{Assignment, Division};
use crate::map::Map;
use crate::objectives::{Coast, Enemy, Mission};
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
/// 사단(호출자가 준 목록에서의 순번)과 갈 칸.
pub(crate) type Call = (usize, ProvinceId);

/// 보낼 칸의 차례: (그 무리에 보낸 수, 그 칸에 보낸 수, 꼭 지킬 항구인가, 적의 옆이 아닌가). 작은 것이 먼저다.
type Turn = (usize, usize, bool, bool);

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

    /// 이 칸이 있는 땅덩어리가 다른 나라의 것인가. 아니면 거기 있는 적은 바다를 건너온 것이다.
    ///
    /// 제 땅의 절반 이상을 거기 둔 나라가 있거나, 거기에 우리보다 칸도 많고 제 땅에서 거기의 몫도 큰 나라가 있으면 그 나라의
    /// 것이다. 뒤의 것은 우리가 내린 쪽일 때다. 칸의 수만 보면 섬을 절반 잃은 쪽이 제 섬을 남의 것으로 안다.
    fn is_foreign(self, map: &Map, p: ProvinceId) -> bool {
        // 나라마다 (여기 있는 칸, 모든 칸).
        let mut land = vec![(0, 0); map.factions];
        for (owner, mass) in self.control.iter().zip(&map.landmass) {
            if let Some(owner) = owner {
                let land = &mut land[owner.index()];
                land.0 += usize::from(*mass == map.landmass[p.index()]);
                land.1 += 1;
            }
        }
        let (ours, our_all) = core::mem::take(&mut land[self.us.index()]);
        land.iter().any(|&(here, all)| {
            let home = here > 0 && here * 2 >= all;
            home || here > ours && here * our_all > ours * all
        })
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
    island: bool,
    /// 바다의 적에게 부르는 사단은 그 해안에서 걸어서 이만큼의 칸 안에 있다.
    reach: u32,
    /// 이 땅의 지키는 해안. 국경이기도 한 칸도 든다. 번호 순이다.
    guarded: Vec<ProvinceId>,
    /// 칸마다 어느 땅의 것인가. 모든 땅이 한 표를 함께 본다.
    lands: Rc<[Option<usize>]>,
    /// 그 표에서 이 땅의 번호.
    piece: usize,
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
    let land: Rc<[Option<usize>]> = land.into();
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
        let mut guarded = here(&coast.cells().collect::<Vec<_>>());
        guarded.sort_unstable();
        let mut border = here(&border);
        let mut coast = [&coast.ports, &coast.near, &coast.rest].map(|cells| shore(cells));
        let foreign = border.first().is_some_and(|&p| owners.is_foreign(map, p));
        let mut due;
        if foreign {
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
            island: !foreign,
            reach: if foreign { CALL } else { CALL_FAR },
            guarded,
            lands: Rc::clone(&land),
            piece,
            coast,
        }
    };
    (0..count).map(stretch).collect()
}

impl Stretch {
    /// 적이 와 있으면, 누가 어디로 갈지. 먼저, 맡은 칸에서 싸우고 있는 사단은 그 싸움이 끝날 때까지 거기 남는다. 나머지의 차례는
    /// 이렇다(operations.md §5.2).
    ///
    /// 1. 꼭 지킬 항구마다 하나. 거기 선 사단이 먼저이고, 바꿔 줄 사단이 닿기 전에는 떠나지 않는다.
    /// 2. 내린 적마다 하나, 무리마다 하나를 더.
    /// 3. 바다에 보이는 적마다 하나, 해안마다 하나를 더.
    ///
    /// 앞의 일에 쓰인 사단은 뒤의 일에 쓰지 않는다. 일마다 이미 거기를 맡은 사단이 먼저이고 모자란 만큼만 가까운 사단이 가므로, 적이
    /// 그대로면 아무도 갈 곳을 바꾸지 않는다. 여기에 없는 사단은 하던 대로 둔다. 이 땅에 온 적이 없으면 `None`이다.
    pub(crate) fn plan(
        &self,
        map: &Map,
        owners: Owners<'_>,
        landings: &[Landing],
        stands: &[Stand],
    ) -> Option<Vec<Call>> {
        let footholds = self.footholds(map, owners, landings);
        let shores = landings
            .iter()
            .filter(|l| l.afloat > 0 && self.guards(l.at));
        let shores = shores.map(|l| Foothold::at(l.at, l.afloat + l.ashore));
        let shores: Vec<_> = shores.collect();
        if footholds.is_empty() && shores.is_empty() {
            return None;
        }
        let mut plan = Plan {
            map,
            owners,
            stands,
            free: self.troops.clone(),
            calls: Vec::new(),
        };
        for &i in &self.troops {
            let Stand { at, fights, .. } = stands[i];
            let landed = |l: &Landing| l.lone && l.ashore > 0 && l.at == at;
            if fights && (self.has(at) || landings.iter().any(landed)) {
                plan.send(i, at);
            }
        }
        self.man_ports(&mut plan);
        // 섬에 내린 적에게는 아무리 멀어도 간다. 대륙에서는 먼 국경을 비우지 않는다.
        let reach = if self.island { u32::MAX } else { self.reach };
        self.meet(&mut plan, &footholds, reach);
        self.meet(&mut plan, &shores, self.reach);
        plan.calls.sort_by_key(|call| call.1);
        Some(plan.calls)
    }

    /// 꼭 지킬 항구마다 하나를 세운다. 거기 선 사단, 그리로 가던 사단, 가까운 사단의 차례다. 모자라면 값진 항구부터다.
    fn man_ports(&self, plan: &mut Plan<'_>) {
        let seats: Vec<Seat> = self.due.iter().map(|&port| (port, 1)).collect();
        plan.keep(&seats);
        let empty = self.due.iter().filter(|&&port| plan.count(&[port]) == 0);
        let mut empty: Vec<_> = empty.copied().collect();
        // 다른 나라와 맞댄 국경은 비우지 않는다. 섬에서는 내린 적과의 경계보다 항구가 먼저다.
        let stays = |plan: &Plan<'_>, i: usize| {
            let post = plan.stands[i].holds.filter(|p| self.border.contains(p));
            !self.island && post.is_some_and(|p| plan.holders(p) + plan.count(&[p]) == 1)
        };
        let free = plan.free.iter().copied();
        let some: Vec<_> = free.filter(|&i| !stays(plan, i)).collect();
        empty.truncate(some.len());
        let mut pairs = Vec::new();
        for (rank, &port) in empty.iter().enumerate() {
            let hops = plan.hops(port, u32::MAX);
            let near = some.iter().copied();
            let near = near.filter_map(|i| Some((hops[plan.stands[i].at.index()]?, i, rank)));
            pairs.extend(near);
        }
        pairs.sort_unstable();
        for (_, i, rank) in pairs {
            let open = plan.count(&[empty[rank]]) == 0;
            if open && plan.free.contains(&i) && !stays(plan, i) {
                plan.send(i, empty[rank]);
            }
        }
    }

    /// 무리마다 적보다 하나 많을 때까지 채운다. 이미 맡은 사단을 남기고([`Stretch::shares`]), 모자란 만큼 `reach` 안의 가까운 사단을
    /// 보낸다.
    ///
    /// 무리가 여럿이면 적게 간 곳부터 하나씩 번갈아 보내고, 한 무리 안에서는 적게 선 칸부터다. 모자랄 때 번호가 작은 무리가 다 가져가지
    /// 않는다.
    fn meet(&self, plan: &mut Plan<'_>, footholds: &[Foothold], reach: u32) {
        for foothold in footholds {
            let shares = self.shares(plan, foothold);
            plan.keep(&shares);
        }
        let short = |plan: &Plan<'_>, f: &Foothold| plan.count(&f.cells) <= f.foes;
        let mut open: Vec<_> = footholds.iter().filter(|f| short(plan, f)).collect();
        if open.is_empty() || plan.free.is_empty() {
            return;
        }
        let hops = |f: &&Foothold| -> Vec<_> {
            let cells = f.cells.iter();
            cells.map(|&cell| plan.hops(cell, reach)).collect()
        };
        let hops: Vec<Vec<_>> = open.iter().map(hops).collect();
        let mut open: Vec<_> = open.drain(..).zip(hops).collect();
        loop {
            open.retain(|(f, _)| short(plan, f));
            let mut best: Option<(Turn, u32, usize, usize, usize)> = None;
            for (group, (f, hops)) in open.iter().enumerate() {
                let sent = plan.count(&f.cells);
                for (rank, (&cell, hops)) in f.cells.iter().zip(hops).enumerate() {
                    let port = self.due.contains(&cell);
                    let turn = (sent, plan.count(&[cell]), port, !f.faces[rank]);
                    if best.is_some_and(|(least, ..)| least < turn) {
                        continue;
                    }
                    for &i in &plan.free {
                        if let Some(far) = hops[plan.stands[i].at.index()] {
                            let pair = (turn, far, i, group, rank);
                            best = Some(best.map_or(pair, |best| pair.min(best)));
                        }
                    }
                }
            }
            let Some((_, _, i, group, rank)) = best else {
                return;
            };
            plan.send(i, open[group].0.cells[rank]);
        }
    }

    /// 적보다 하나 많은 사단을(모자라면 있는 만큼) 막으러 설 칸에 나눈 몫. 먼저 칸마다 하나씩이고, 적의 바로 옆이 먼저다. 꼭 지킬 항구는
    /// 지키는 사단이 첫 바퀴의 몫이고, 다음 바퀴부터는 다른 칸의 다음이다: 옆이 뚫리면 적이 항구를 돌아 섬으로 퍼진다.
    ///
    /// 한 바퀴를 다 돌지 못하면 이미 서 있거나 맡은 사단이 있는 칸이 먼저다. 그러지 않으면 적이 그대로인데도 사단이 갈 곳을 바꾼다.
    fn shares(&self, plan: &Plan<'_>, foothold: &Foothold) -> Vec<Seat> {
        let Foothold { foes, cells, faces } = foothold;
        let holders = |&p: &ProvinceId| {
            let here = |i: &&usize| plan.stands[**i].at == p || plan.stands[**i].holds == Some(p);
            plan.free.iter().filter(here).count() + plan.count(&[p])
        };
        let holders: Vec<_> = cells.iter().map(holders).collect();
        let mut left = (plan.free.len() + plan.count(cells)).min(foes + 1);
        let mut seats: Vec<Seat> = cells.iter().map(|&p| (p, 0)).collect();
        let mut turn: Vec<_> = (0..cells.len()).collect();
        for round in 0.. {
            if left == 0 || cells.is_empty() {
                break;
            }
            turn.sort_by_key(|&rank| {
                let port = self.due.contains(&cells[rank]);
                (
                    port != (round == 0),
                    !faces[rank],
                    holders[rank] <= round,
                    rank,
                )
            });
            for &rank in turn.iter().take(left) {
                seats[rank].1 += 1;
            }
            left = left.saturating_sub(turn.len());
        }
        seats
    }

    /// 이 땅에 내린 적의 무리들. 이어진 남의 칸에 함께 있으면 한 무리다.
    ///
    /// 다른 나라와 나눠 가진 땅덩어리에서는 걸어온 적과 가릴 수 없으므로, 바다로 와서 우리 해안에서 싸우고 있는 적만 센다.
    fn footholds(&self, map: &Map, owners: Owners<'_>, landings: &[Landing]) -> Vec<Foothold> {
        let mut footholds = Vec::new();
        let mut lone = Vec::new();
        for landing in landings.iter().filter(|l| l.ashore > 0) {
            if landing.lone {
                lone.push(landing);
            } else if self.guards(landing.at) {
                footholds.push(Foothold::at(landing.at, landing.ashore));
            }
        }
        if lone.is_empty() {
            return footholds;
        }
        let mut foes = vec![false; map.provinces.len()];
        for landing in &lone {
            foes[landing.at.index()] = true;
        }
        let foe = |p: ProvinceId| foes[p.index()];
        let mut seen = vec![false; map.provinces.len()];
        while let Some(&first) = lone.first() {
            let theirs = |p: ProvinceId| !owners.ours(p) || foe(p);
            let mut group = vec![first.at];
            seen[first.at.index()] = true;
            let mut next = 0;
            while let Some(&here) = group.get(next) {
                next += 1;
                let beside = map.roads(here).iter().filter(|road| road.passable());
                for to in beside.map(|road| road.to).filter(|&to| theirs(to)) {
                    if !core::mem::replace(&mut seen[to.index()], true) {
                        group.push(to);
                    }
                }
            }
            let (here, others): (Vec<&Landing>, _) = lone.iter().partition(|l| seen[l.at.index()]);
            // 아직 아무 칸도 빼앗지 못했으면 싸우고 있는 칸으로만 간다. 빼앗았으면 그 땅의 둘레에 나눠
            // 선다: 적과 맞닿은 칸에만 서면 옆으로 걸어 나온다.
            let fights = here.iter().map(|l| l.at).filter(|&p| owners.ours(p));
            let mut cells: Vec<_> = fights.collect();
            let lost = group.iter().filter(|&&p| !owners.ours(p));
            let roads = lost.flat_map(|&p| map.roads(p));
            let roads = roads.filter(|road| road.passable() && owners.ours(road.to));
            cells.extend(roads.map(|road| road.to));
            // 빼앗긴 땅이 섬을 둘로 끊었으면 건너편의 칸에는 갈 수 없다.
            cells.retain(|p| self.lands[p.index()] == Some(self.piece));
            cells.sort_unstable();
            cells.dedup();
            let faces = |p: ProvinceId| map.roads(p).iter().any(|road| foe(road.to)) || foe(p);
            lone = others;
            if cells.is_empty() {
                continue; // 다른 섬에 있거나, 다른 땅에서 막을 적이다
            }
            footholds.push(Foothold {
                faces: cells.iter().map(|&p| faces(p)).collect(),
                foes: here.iter().map(|l| l.ashore).sum(),
                cells,
            });
        }
        footholds
    }

    /// 이 땅의 지키는 해안인가.
    fn guards(&self, p: ProvinceId) -> bool {
        self.guarded.binary_search(&p).is_ok()
    }

    /// 이 전선이 사단을 세울 수 있는 칸인가.
    pub(crate) fn has(&self, p: ProvinceId) -> bool {
        let mut cells = self.border.iter().chain(self.coast.iter().flatten());
        cells.any(|&cell| cell == p)
    }

    /// `n`사단이 설 칸과 칸마다의 수. 줄을 따라 이웃한 칸끼리 이어지고, 더하면 `n`이다(칸이 하나도 없으면 비어 있다). 국경의 칸은 설
    /// 사단이 없어도 0으로 든다. `covered`는 [`Stretch::plan`]이 이미 사단을 보낸 칸이라 뺀다.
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

/// 내린 적의 한 무리나, 한 해안으로 올 바다의 적.
struct Foothold {
    foes: usize,
    /// 막으러 설 우리 칸. 번호 순이다.
    cells: Vec<ProvinceId>,
    /// 칸마다, 그 적이 바로 옆이나 거기에 있는가.
    faces: Vec<bool>,
}

impl Foothold {
    /// 이 칸 하나에서 막을 적.
    fn at(cell: ProvinceId, foes: usize) -> Self {
        Self {
            foes,
            cells: vec![cell],
            faces: vec![true],
        }
    }
}

/// 짜고 있는 [`Stretch::plan`].
struct Plan<'a> {
    map: &'a Map,
    owners: Owners<'a>,
    stands: &'a [Stand],
    /// 아직 쓰지 않은 사단. `stands`에서의 순번이다.
    free: Vec<usize>,
    calls: Vec<Call>,
}

impl Plan<'_> {
    fn send(&mut self, i: usize, to: ProvinceId) {
        self.free.retain(|&free| free != i);
        self.calls.push((i, to));
    }

    /// 이 칸을 맡고 있고 아직 쓰지 않은 사단의 수.
    fn holders(&self, p: ProvinceId) -> usize {
        let holds = |i: &&usize| self.stands[**i].holds == Some(p);
        self.free.iter().filter(holds).count()
    }

    /// 이 칸들에 보내기로 한 사단의 수.
    fn count(&self, cells: &[ProvinceId]) -> usize {
        self.calls.iter().filter(|c| cells.contains(&c.1)).count()
    }

    /// 칸마다 그 수가 될 때까지, 거기 서 있는 사단과 그리로 가던 사단을 쓴다. 모든 칸에서 서 있는 사단이 먼저다: 오는 사단이 닿기 전에
    /// 떠나지 않는다. 남는 사단은 다른 데 쓴다.
    fn keep(&mut self, seats: &[Seat]) {
        for standing in [true, false] {
            for &(cell, need) in seats {
                let holds = |i: &usize| self.stands[*i].holds == Some(cell);
                let fit = |i: &usize| match standing {
                    true => self.stands[*i].at == cell,
                    false => holds(i),
                };
                let mut here: Vec<_> = self.free.iter().copied().filter(fit).collect();
                here.sort_by_key(|i| !holds(i));
                let lack = need.saturating_sub(self.count(&[cell]));
                for i in here.into_iter().take(lack) {
                    self.send(i, cell);
                }
            }
        }
    }

    /// 칸마다, 우리 땅만 따라 `from`까지 걸을 칸의 수. `reach`보다 멀거나 닿지 않으면 `None`이다.
    fn hops(&self, from: ProvinceId, reach: u32) -> Vec<Option<u32>> {
        let mut hops: Vec<Option<u32>> = vec![None; self.map.provinces.len()];
        hops[from.index()] = Some(0);
        let mut ring = vec![from];
        for hop in 1..=reach {
            let mut next = Vec::new();
            for road in ring.iter().flat_map(|&p| self.map.roads(p)) {
                let to = road.to;
                if road.passable() && self.owners.ours(to) && hops[to.index()].is_none() {
                    hops[to.index()] = Some(hop);
                    next.push(to);
                }
            }
            if next.is_empty() {
                break;
            }
            ring = next;
        }
        hops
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

/// 바다로 온 적의 사단.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Landing {
    /// 바다에 떠 있으면 올 해안, 내렸으면 있는 칸.
    pub at: ProvinceId,
    /// 앞바다에 떠 있는 수.
    pub afloat: usize,
    /// 내린 수.
    pub ashore: usize,
    /// 다른 나라의 본토가 없는 땅덩어리에 있다. 거기 있는 적은 모두 바다로 왔다.
    pub lone: bool,
}

/// 칸 번호 순이다.
pub(crate) type Landings = Vec<Landing>;

/// 이 적이 해안 `coast`를 지키는 전선의 일인가.
fn concerns(map: &Map, coast: &Coast, landing: &Landing) -> bool {
    let mass = |p: ProvinceId| map.landmass[p.index()];
    let inland = landing.lone && landing.ashore > 0;
    coast.contains(landing.at) || inland && coast.cells().any(|p| mass(p) == mass(landing.at))
}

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

    /// 이 작전의 사단이 지키고 설 칸인가. 작전이 맡은 칸과, 해안도 지키는 전선이면 내린 적과 싸우고 있는 안쪽의 칸이다.
    pub(crate) fn holds(&self, mission: &Mission, p: ProvinceId) -> bool {
        let guards = guarded(Some(mission)).is_some_and(|coast| !coast.is_empty());
        let fights = |l: &Landing| l.lone && l.ashore > 0 && l.at == p;
        mission.holds(p) || guards && self.landings.iter().any(fights)
    }

    /// 앞바다에 뜬 적의 사단과 내린 적의 사단을 센다. 바다 한 칸이 여러 해안에 닿으면 값진 쪽 하나로 온다고 본다: 항구, 이미 사단을 많이
    /// 보낸 곳, 공장이 큰 곳, 번호의 차례다. 이미 보낸 곳을 앞에 두어, 배가 한 칸 움직일 때마다 온 섬의 사단이 갈 곳을 바꾸지 않게 한다.
    ///
    /// 다른 나라의 본토가 없는 땅덩어리에서는 거기 있는 적을 모두 센다. 해안 칸을 빼앗고 나서도 내린 적이다. 다른 땅에서는 우리 해안에서
    /// 싸우고 있는 적만 세고, 남의 땅과 맞닿은 칸이면 걸어서 왔을 수 있으므로 그 앞바다에서 먼저 보았을 때만 센다.
    pub(crate) fn landings(&self, map: &Map, view: &View) -> Landings {
        let site = |p: ProvinceId| &view.provinces[p.index()];
        let ours = |p: &ProvinceId| site(*p).controller == Some(self.faction);
        // 땅덩어리마다 한 번만 가린다.
        let mut lone: BTreeMap<usize, bool> = BTreeMap::new();
        let mut foes: Vec<(ProvinceId, bool, bool)> = Vec::new();
        for d in &view.divisions {
            if d.own.is_some() || map.unit_type(d.unit_type).naval {
                continue;
            }
            let lands = map.lanes(d.province).iter().map(|lane| lane.to);
            if map.is_sea(d.province) {
                let holds = |p: ProvinceId| {
                    let all = self.held().chain(self.beside.iter().copied());
                    all.filter(|&at| at == p).count()
                };
                let worth = |p: &ProvinceId| (site(*p).hub > 0, holds(*p), site(*p).factory);
                let best = lands.filter(|p| !d.retreating && ours(p));
                let best = best.max_by_key(|p| (worth(p), core::cmp::Reverse(*p)));
                foes.extend(best.map(|shore| (shore, false, false)));
                continue;
            }
            // 우리 칸에서 물러나는 적은 떠나는 중이다.
            if d.retreating && ours(&d.province) {
                continue;
            }
            let lone = lone.entry(map.landmass[d.province.index()]);
            let lone = *lone.or_insert_with(|| !self.owners().is_foreign(map, d.province));
            let walks = || {
                let seen = self.landings.iter().any(|l| l.at == d.province);
                let mut roads = map.roads(d.province).iter();
                !seen && roads.any(|road| road.passable() && !ours(&road.to))
            };
            if lone || ours(&d.province) && lands.count() > 0 && !walks() {
                foes.push((d.province, true, lone));
            }
        }
        foes.sort_unstable();
        let foes = foes.chunk_by(|a, b| a.0 == b.0);
        let count = |same: &[(ProvinceId, bool, bool)]| {
            let ashore = same.iter().filter(|foe| foe.1).count();
            Landing {
                at: same[0].0,
                afloat: same.len() - ashore,
                ashore,
                lone: same.iter().any(|foe| foe.2),
            }
        };
        foes.map(count).collect()
    }

    /// 사단이 지키러 간 칸. 사단마다 하나다.
    pub(crate) fn held(&self) -> impl Iterator<Item = ProvinceId> {
        self.divisions.iter().filter_map(|d| Stand::of(d).holds)
    }

    /// 새 뷰에서 바다로 온 적을 본다([`Desk::landings`]). 달라졌으면 그 해안을 맡은 전선이 자리를 다시 나눈다.
    pub(crate) fn see_landings(&mut self, map: &Map, view: &View) {
        let landings = self.landings(map, view);
        let gone = self.landings.iter().filter(|l| !landings.contains(l));
        let new = landings.iter().filter(|l| !self.landings.contains(l));
        let changed: Vec<_> = gone.chain(new).copied().collect();
        self.landings = landings;
        for index in 0..self.armies.len() {
            let army = &self.armies[index];
            let Some(coast) = guarded(army.queue.first()) else {
                continue;
            };
            let redeploy = army.redeploy
                || changed.iter().any(|l| concerns(map, coast, l))
                || army.active() && self.is_short(map, index, coast);
            self.armies[index].redeploy = redeploy;
        }
    }

    /// 적이 머무는 동안 가까이 온 사단이 있거나 항구의 사단이 없어져, 갈 곳을 바꿀 사단이 있는가.
    fn is_short(&self, map: &Map, index: usize, coast: &Coast) -> bool {
        if !self.landings.iter().any(|l| concerns(map, coast, l)) {
            return false;
        }
        let ashore = |&i: &usize| !map.is_sea(self.divisions[i].location);
        let troops = self.troops(index).filter(ashore);
        let stands: Vec<_> = troops
            .map(|i| Stand::among(&self.divisions[i], &self.enemies))
            .collect();
        let at: Vec<_> = stands.iter().map(|s| s.at).collect();
        let mission = self.armies[index].queue.first();
        let mission = mission.expect("해안을 지키는 전선이다");
        let stretches = stretches(map, self.owners(), mission, &at).into_iter();
        let mut calls = stretches
            .filter_map(|stretch| stretch.plan(map, self.owners(), &self.landings, &stands))
            .flatten();
        calls.any(|(i, to)| stands[i].holds != Some(to))
    }
}

/// 사단이 어디에 있고 어디를 지키는가.
#[derive(Clone, Copy)]
pub(crate) struct Stand {
    at: ProvinceId,
    pub(crate) holds: Option<ProvinceId>,
    /// 거기서 싸우고 있는가.
    fights: bool,
}

impl Stand {
    /// 물러나지 않는 적이 같은 칸에 있으면 싸우고 있다.
    pub(crate) fn among(d: &Division, enemies: &[Enemy]) -> Self {
        let here = |e: &Enemy| e.location == d.location && !e.retreating;
        Self {
            fights: enemies.iter().any(here),
            ..Self::of(d)
        }
    }

    pub(crate) fn of(d: &Division) -> Self {
        Self {
            at: d.location,
            holds: d.post.filter(|_| d.assignment == Assignment::Hold),
            fights: false,
        }
    }
}

/// 이 작전이 지키는 해안.
pub(crate) fn guarded(mission: Option<&Mission>) -> Option<&Coast> {
    match mission {
        Some(Mission::Front { coast, .. }) => Some(coast),
        _ => None,
    }
}
