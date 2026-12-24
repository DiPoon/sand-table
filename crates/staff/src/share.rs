//! 같은 칸을 맡은 전선들이 서로 비켜 서게 한다(operations.md §4).
//!
//! 전선은 이어진 땅의 국경 전체라, 여러 조직에 저마다 맡기면 같은 칸을 맡는다. 조직마다 따로 자리를
//! 정하면 사단이 같은 칸에 몰리고 다른 칸이 빈다. 그래서 겹친 전선들은 남의 사단이 맡은 칸을 채워진
//! 것으로 보고 자리를 정한다. 겹치지 않은 전선은 여기에 오지 않는다.
//!
//! 자리를 정하는 방식은 둘이다.
//!
//! - **함께**: 판이 달라져 겹친 조직이 모두 다시 정할 때. 한 군단인 것처럼 처음부터 고르게 나눈다.
//! - **혼자**: 한 조직의 사단만 늘거나 줄었을 때. 남의 자리도, 이미 선 제 사단도 그대로 두고, 자리가
//!   없는 사단만 가장 빈 칸에 보낸다. 남의 사단이 죽거나 오가는 것 때문에 자리를 옮기지 않는다.

use alloc::vec;
use alloc::vec::Vec;

use sim::{DivisionId, ProvinceId};

use crate::army::{Army, Wait};
use crate::division::{Assignment, Division};
use crate::map::Map;
use crate::objectives::Mission;
use crate::placement::{Deployment, Sectors, line_up, quotas};

/// 전선의 아군 칸. 번호 순이다.
pub(crate) fn front_cells(mission: Option<&Mission>) -> Option<Vec<ProvinceId>> {
    let Some(Mission::Front { edges, .. }) = mission else {
        return None;
    };
    let mut cells: Vec<_> = edges.iter().map(|&(p, _)| p).collect();
    cells.dedup();
    Some(cells)
}

/// 조직이 지금 지키고 있는 전선의 칸. 실행 중이 아니거나 전선이 아니면 `None`이다.
///
/// 해체하라고 했고 답을 기다리는 군단의 전선도 돌려준다. 해체가 끝난 조직에는 작전이 남아 있지 않다.
pub(crate) fn held_front(army: &Army) -> Option<Vec<ProvinceId>> {
    let holding = army.running && army.destination.is_none();
    front_cells(army.queue.first().filter(|_| holding))
}

/// 전선끼리 칸이 겹쳐 이어진 조직들의 묶음. 혼자인 전선은 빠진다. `fronts`는 (조직의 칸 번호, 전선의
/// 칸)이고 조직의 번호 순이다. 묶음 안도 그 순서다.
pub(crate) fn overlaps(provinces: usize, fronts: &[(usize, Vec<ProvinceId>)]) -> Vec<Vec<usize>> {
    // 칸마다 처음 맡은 전선. 같은 칸을 맡은 전선을 만나면 두 묶음을 합친다.
    let mut holder = vec![None; provinces];
    let mut group: Vec<usize> = (0..fronts.len()).collect();
    for (nth, (_, cells)) in fronts.iter().enumerate() {
        for p in cells {
            let &mut other = holder[p.index()].get_or_insert(nth);
            let (a, b) = (group[nth], group[other]);
            if a != b {
                for g in &mut group {
                    if *g == a.max(b) {
                        *g = a.min(b);
                    }
                }
            }
        }
    }
    (0..fronts.len())
        .map(|g| {
            let members = fronts.iter().zip(&group).filter(|(_, of)| **of == g);
            members.map(|(front, _)| front.0).collect::<Vec<_>>()
        })
        .filter(|members| members.len() > 1)
        .collect()
}

/// 맡은 칸 모두를 이웃을 따라 세운 줄.
struct Line {
    cells: Vec<ProvinceId>,
    /// (칸, 순번). 칸의 번호 순이다.
    ranks: Vec<(ProvinceId, usize)>,
}

impl Line {
    /// `cells`는 차례가 없고 겹쳐도 된다.
    fn new(map: &Map, mut cells: Vec<ProvinceId>) -> Self {
        cells.sort_unstable();
        cells.dedup();
        let cells = line_up(map, &cells);
        let mut ranks: Vec<_> = cells.iter().copied().zip(0..).collect();
        ranks.sort_unstable();
        Self { cells, ranks }
    }

    fn rank(&self, p: ProvinceId) -> Option<usize> {
        let at = self.ranks.binary_search_by_key(&p, |r| r.0).ok()?;
        Some(self.ranks[at].1)
    }
}

/// 자리를 정하는 중인 사단 하나.
struct Guard {
    /// `divisions`의 칸 번호.
    index: usize,
    /// 갈 수 있는 칸. (비용, 줄의 순번)이고 칸의 번호 순이다.
    ways: Vec<(i64, usize)>,
    /// 지금까지 맡던 칸의 순번. 걷는 중이어도 가던 칸이다.
    held: Option<usize>,
    /// 이번에 받은 칸의 순번.
    post: Option<usize>,
}

impl Deployment<'_> {
    /// 전선마다의 (조직, 가용 사단, 맡은 칸)을 받아 함께 자리를 정하고, 조직마다의 대기 사유와 담당
    /// 구간을 돌려준다. `others`는 다른 조직의 사단이 맡은 칸이고, 한 사단에 한 번씩 적는다. `keep`이면
    /// 지금 맡은 자리가 아직 맞는 사단은 그대로 두고, `even`이면 그다음에 겹쳐 선 사단을 빈 칸으로 옮긴다.
    ///
    /// 칸마다의 사단 수가 고르게 되도록 가장 빈 칸부터 채운다. 남의 사단도 센다. 사단이 모자라 비는 칸이
    /// 있으면 줄을 따라 고르게 비운다.
    pub(crate) fn share(
        &mut self,
        fronts: &[(&Army, &[usize], &[ProvinceId])],
        others: &[ProvinceId],
        keep: bool,
        even: bool,
        divisions: &mut [Division],
    ) -> Vec<(Option<Wait>, Sectors)> {
        let area = fronts.iter().flat_map(|front| front.2).chain(others);
        let line = Line::new(self.map, area.copied().collect());
        let mut counts = vec![0_usize; line.cells.len()];
        for rank in others.iter().filter_map(|&p| line.rank(p)) {
            counts[rank] += 1;
        }
        let mut guards = Vec::new();
        let mut sectors = Vec::new();
        for &(army, troops, cells) in fronts {
            let (parties, shares) = self.parties(army, troops, cells, divisions);
            sectors.push(shares);
            for (troops, cells) in parties {
                let ranks: Vec<_> = cells.iter().filter_map(|&p| line.rank(p)).collect();
                for &index in troops {
                    let guard = self.guard(&line, &ranks, index, keep, divisions);
                    if let Some(rank) = guard.post {
                        counts[rank] += 1;
                    }
                    guards.push(guard);
                }
            }
        }
        self.fill(&line, &mut counts, &mut guards, keep, divisions);
        if even {
            relieve(&mut counts, &mut guards, divisions);
        }
        for guard in &guards {
            let post = guard.post.map(|rank| (Assignment::Hold, line.cells[rank]));
            self.send(&mut divisions[guard.index], post);
        }
        let mut guards = guards.iter();
        let mut results = Vec::new();
        for (&(_, troops, cells), sectors) in fronts.iter().zip(sectors) {
            let posted = guards.by_ref().take(troops.len());
            let wait = if posted.filter(|guard| guard.post.is_some()).count() == 0 {
                Some(Wait::NoPath)
            } else if self.cut_off(troops, cells, divisions, |p| self.ours(p)) {
                Some(Wait::Partial)
            } else {
                None
            };
            results.push((wait, sectors));
        }
        results
    }

    /// 사단이 갈 수 있는 칸과, `keep`이면 그대로 지킬 자리.
    fn guard(
        &mut self,
        line: &Line,
        ranks: &[usize],
        index: usize,
        keep: bool,
        divisions: &[Division],
    ) -> Guard {
        let d = &divisions[index];
        let costs = self.costs.from(d.location);
        let way = |&rank: &usize| Some((costs.to(line.cells[rank])?, rank));
        let ways: Vec<_> = ranks.iter().filter_map(way).collect();
        let held = d.post.filter(|_| d.assignment == Assignment::Hold);
        let held = held.and_then(|p| line.rank(p));
        let held = held.filter(|&rank| ways.iter().any(|way| way.1 == rank));
        let post = held.filter(|_| keep);
        Guard {
            index,
            ways,
            held,
            post,
        }
    }

    /// 자리가 없는 사단을 가장 빈 칸부터 채운다.
    fn fill(
        &self,
        line: &Line,
        counts: &mut [usize],
        guards: &mut [Guard],
        keep: bool,
        divisions: &[Division],
    ) {
        loop {
            let mut open = vec![false; line.cells.len()];
            let mut waiting = 0;
            for guard in guards.iter().filter(|g| g.post.is_none()) {
                waiting += usize::from(!guard.ways.is_empty());
                guard.ways.iter().for_each(|&(_, rank)| open[rank] = true);
            }
            let open: Vec<_> = (0..line.cells.len()).filter(|&rank| open[rank]).collect();
            // 모두 자리를 받았거나, 남은 사단은 갈 곳이 없다.
            let Some(level) = open.iter().map(|&rank| counts[rank]).min() else {
                return;
            };
            let empty = open.iter().filter(|&&rank| counts[rank] == level).count();
            let wanted: Vec<bool> = if level == 0 && waiting < empty {
                self.choose(line, &open, counts, guards, keep)
            } else {
                // 빈 칸이 남지 않는다. 칸마다 누가 서 있으면 남는 사단은 가까운 칸에 겹친다: 고르게 흩으면
                // 국경이 한 칸 바뀔 때마다 겹쳐 선 사단이 모두 옮긴다.
                let open = |rank| open.binary_search(&rank).is_ok();
                let emptiest = |rank: usize| counts[rank] == level && open(rank);
                (0..line.cells.len()).map(emptiest).collect()
            };
            // 고른 칸마다 거기에 갈 수 있는 사단이 있으므로 적어도 하나는 자리를 받는다.
            let seats = seat(&wanted, guards, divisions);
            for (guard, seat) in guards.iter_mut().zip(seats) {
                if let Some(rank) = seat {
                    guard.post = Some(rank);
                    counts[rank] += 1;
                }
            }
        }
    }

    /// 사단이 모자라 빈 칸이 남을 때, 어느 칸을 채울지 고른다. 갈 수 있는 칸(`open`)을 이미 채워진 칸과
    /// 자리가 없는 사단의 수만큼 고른 토막으로 나누고, 아무도 없는 토막마다 하나를 고른다.
    ///
    /// 토막 안에 맡던 칸이 있으면 그 칸이다: 국경이 한 칸 늘거나 사단이 하나 줄어 토막이 조금씩 밀려도
    /// 서 있던 사단은 그대로 선다. 없으면 토막의 끝이고, 혼자 정할 때(`keep`)는 자리가 없는 사단에게
    /// 가장 가까운 칸이다: 국경이 그대로면, 돌아온 사단이 제가 비운 자리 가까이에 선다.
    fn choose(
        &self,
        line: &Line,
        open: &[usize],
        counts: &[usize],
        guards: &[Guard],
        keep: bool,
    ) -> Vec<bool> {
        let mut wanted = vec![false; line.cells.len()];
        let mut stood = vec![false; line.cells.len()];
        for rank in guards.iter().filter_map(|guard| guard.held) {
            stood[rank] = true;
        }
        let mut cost = vec![i64::MAX; line.cells.len()];
        let mut seats = open.iter().filter(|&&rank| counts[rank] > 0).count();
        for guard in guards.iter().filter(|g| g.post.is_none()) {
            seats += usize::from(!guard.ways.is_empty());
            for &(way, rank) in &guard.ways {
                cost[rank] = cost[rank].min(way);
            }
        }
        // 몫은 토막의 끝마다 하나씩 있다.
        let quota = quotas(self.map, &line.cells, open, seats, Assignment::Hold);
        let mut piece = Vec::new();
        for &rank in open {
            piece.push(rank);
            if quota[rank] == 0 {
                continue;
            }
            if piece.iter().all(|&rank| counts[rank] == 0) {
                let last = piece.iter().rev().find(|&&rank| stood[rank]);
                let near = piece.iter().min_by_key(|&&rank| (cost[rank], rank));
                let pick = last.or(near.filter(|_| keep)).copied();
                wanted[pick.unwrap_or(rank)] = true;
            }
            piece.clear();
        }
        wanted
    }
}

/// 자리가 없는 사단을 `wanted` 칸에 하나씩 앉히고, 사단마다 앉은 칸의 순번을 돌려준다.
///
/// 맡던 칸에 남는 사단이 먼저이고, 나머지는 (비용, 사단 번호, 줄의 순번) 순으로 짝짓는다. 빈 칸이 남으면
/// 먼저 앉은 사단이 다른 칸으로 비켜 주어 더 앉힐 수 있는지 본다: 맡은 칸이 적은 군단의 칸을 다른 군단의
/// 사단이 먼저 차지했을 때다.
fn seat(wanted: &[bool], guards: &[Guard], divisions: &[Division]) -> Vec<Option<usize>> {
    let free = |slot: &usize| guards[*slot].post.is_none();
    let ways = |slot: usize| guards[slot].ways.iter().filter(|way| wanted[way.1]);
    let id = |slot: usize| divisions[guards[slot].index].id;
    let mut seats = vec![None; guards.len()];
    let mut holder = vec![None; wanted.len()];
    let mut left = wanted.iter().filter(|&&w| w).count();
    let mut sit = |mut pairs: Vec<(i64, DivisionId, usize, usize)>,
                   seats: &mut [Option<usize>],
                   holder: &mut [Option<usize>]| {
        pairs.sort_unstable();
        for (_, _, rank, slot) in pairs {
            if seats[slot].is_none() && holder[rank].is_none() {
                (seats[slot], holder[rank]) = (Some(rank), Some(slot));
                left -= 1;
            }
        }
    };
    let staying = (0..guards.len()).filter(free).filter_map(|slot| {
        let &(cost, rank) = ways(slot).find(|way| guards[slot].held == Some(way.1))?;
        Some((cost, id(slot), rank, slot))
    });
    sit(staying.collect(), &mut seats, &mut holder);
    let moving = (0..guards.len())
        .filter(free)
        .filter(|&slot| seats[slot].is_none())
        .flat_map(|slot| ways(slot).map(move |&(cost, rank)| (cost, id(slot), rank, slot)))
        .filter(|&(_, _, rank, _)| holder[rank].is_none());
    sit(moving.collect(), &mut seats, &mut holder);
    // 비켜 주기를 거슬러 찾는다. 헛되이 본 칸은 다른 사단에게도 헛되므로 다시 보지 않는다.
    let mut reached = vec![None; wanted.len()];
    for start in 0..guards.len() {
        if left == 0 {
            break;
        }
        if !free(&start) || seats[start].is_some() {
            continue;
        }
        let mut queue = vec![start];
        let mut next = 0;
        while let Some(&slot) = queue.get(next) {
            next += 1;
            let Some(open) = ways(slot).map(|way| way.1).find(|&rank| {
                let new = reached[rank].is_none();
                if new {
                    reached[rank] = Some(slot);
                    queue.extend(holder[rank]);
                }
                new && holder[rank].is_none()
            }) else {
                continue;
            };
            // 빈 칸에서 되짚으며 한 칸씩 물려 앉힌다.
            let mut rank = open;
            loop {
                let slot = reached[rank].expect("지나온 칸이다");
                holder[rank] = Some(slot);
                match seats[slot].replace(rank) {
                    Some(previous) => rank = previous,
                    None => break,
                }
            }
            left -= 1;
            reached.fill(None);
            break;
        }
    }
    seats
}

/// 이미 선 사단이 겹친 칸에서 빈 칸으로 옮긴다. 두 칸의 사단 수가 둘 이상 차이 날 때만 옮기므로, 옮길
/// 때마다 고르게 되고 되풀이해 오가지 않는다. 가장 싸게 옮길 수 있는 것부터다.
fn relieve(counts: &mut [usize], guards: &mut [Guard], divisions: &[Division]) {
    loop {
        let moves = guards.iter().enumerate().filter_map(|(slot, guard)| {
            let crowd = counts[guard.post?];
            let emptier = guard.ways.iter().filter(|way| counts[way.1] + 1 < crowd);
            let &(cost, rank) = emptier.min()?;
            Some((cost, divisions[guard.index].id, rank, slot))
        });
        let Some((_, _, rank, slot)) = moves.min() else {
            return;
        };
        if let Some(old) = guards[slot].post.replace(rank) {
            counts[old] -= 1;
        }
        counts[rank] += 1;
    }
}
