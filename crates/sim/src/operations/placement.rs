//! 현재 전황으로 군단 하나의 자리를 정한다. 전선을 지키는 사단과 점령하는 사단을
//! 따로 배분하되, 두 종류의 후보까지 가는 비용은 같은 탐색으로 계산한다.

use alloc::collections::BinaryHeap;
use alloc::vec;
use alloc::vec::Vec;
use core::cmp::Reverse;

use super::{Effects, available, candidates, lost_fixed, stop};
use crate::front;
use crate::id::{FactionId, ProvinceId};
use crate::path::Pathfinder;
use crate::state::{Army, Assignment, Division, Front, Task, Wait};
use crate::world::World;

/// (이동 비용, 사단 번호, 줄에서의 순번, 사단의 군 내 순번).
type Pair = (i64, u32, usize, usize);
type Post = (Assignment, ProvinceId);

#[derive(Default)]
pub(super) struct Pairs {
    action: Vec<Pair>,
    hold: Vec<Pair>,
}

pub(super) struct Deployment<'a> {
    pub world: &'a World,
    pub control: &'a [Option<FactionId>],
    pub members: &'a [usize],
    pub effects: Effects,
    pub pathfinder: &'a mut Pathfinder,
    pub pairs: &'a mut Pairs,
}

/// 성향은 지휘관 고유의 값이다. 군단 크기 보정으로 문턱의 이동 폭이 줄어도 성향은 같다.
fn temperament(world: &World, army: &Army) -> usize {
    match army
        .commander
        .map_or(0, |id| world.commander(id).mode_shift)
        .signum()
    {
        1 => 0,  // 신중
        -1 => 2, // 공격적
        _ => 1,  // 균형
    }
}

/// 조직력과 병력이 모두 문턱을 넘으면 새 공격을 시작할 수 있다.
pub(super) fn ready(world: &World, army: &Army, effects: Effects, division: &Division) -> bool {
    let mode = world.rules.operations.modes[temperament(world, army)];
    let threshold = |base: i64| (base + effects.mode_shift).clamp(0, 1000);
    let unit = world.unit_type(division.unit_type);
    let org = i64::from(division.org) * 1000 / i64::from(unit.max_org);
    let strength = i64::from(division.strength) * 1000 / i64::from(unit.max_strength);
    org >= threshold(mode.min_org) && strength >= threshold(mode.min_strength)
}

impl Deployment<'_> {
    pub(super) fn assign(mut self, army: &mut Army, divisions: &mut [Division]) {
        let troops: Vec<_> = self
            .members
            .iter()
            .copied()
            .filter(|&i| available(&divisions[i]))
            .collect();
        let ours = |p: ProvinceId| self.control[p.index()] == Some(army.faction);
        let hold: Vec<_> = army
            .front
            .iter()
            .flat_map(|front| &front.current)
            .copied()
            .filter(|&p| ours(p))
            .collect();
        let hold = front::line_up_provinces(self.world, &hold);
        // 배치 단계까지 남은 예약 전선은 아직 그 땅을 되찾지 못했다.
        let waiting = match army.queue.first() {
            Some(Task::Front { .. }) => Some(Wait::FrontLost),
            Some(Task::Occupy(_)) if !army.running => Some(Wait::Start),
            Some(Task::Rally(p)) if !ours(*p) => Some(Wait::NoPath),
            _ => None,
        };
        if troops.is_empty() {
            army.wait = waiting.or(Some(Wait::Recovering));
            return;
        }

        let (assignment, line, cut) = self.action(army, divisions, &troops);
        let reachable = self.costs(army, divisions, &troops, assignment, &line, &hold);
        let limit = if assignment == Assignment::Rally || hold.is_empty() {
            troops.len()
        } else {
            self.attack_limit(army, divisions, &troops, hold.len())
        };
        let mut posts = vec![None; troops.len()];
        let count = distribute(
            self.world,
            &mut self.pairs.action,
            &line,
            assignment,
            &mut posts,
            limit,
        );
        // 한 사단이라도 집결 중이면 군단 전체의 전선 유지를 멈춘다.
        let guards = if assignment == Assignment::Rally && count != 0 {
            0
        } else {
            distribute(
                self.world,
                &mut self.pairs.hold,
                &hold,
                Assignment::Hold,
                &mut posts,
                troops.len(),
            )
        };
        army.wait = waiting.or(match assignment {
            Assignment::Idle if cut => Some(Wait::CutOff),
            Assignment::Idle if army.front.is_none() => None,
            Assignment::Idle if guards == 0 => Some(Wait::NoPath),
            Assignment::Idle if guards < troops.len() => Some(Wait::Partial),
            Assignment::Idle => None,
            _ if !reachable => Some(Wait::NoPath),
            _ if count == 0 => Some(Wait::Recovering),
            Assignment::Rally if count < self.members.len() => Some(Wait::Partial),
            _ if cut => Some(Wait::Partial),
            _ => None,
        });
        for (&i, post) in troops.iter().zip(posts) {
            self.send(&mut divisions[i], post);
        }
    }

    /// 집결 중에는 유지 임무를 멈춘다. 다른 경우에는 잃은 고정 전선 수복이 점령보다 앞선다.
    fn action(
        &self,
        army: &Army,
        divisions: &[Division],
        troops: &[usize],
    ) -> (Assignment, Vec<ProvinceId>, bool) {
        let ours = |p: ProvinceId| self.control[p.index()] == Some(army.faction);
        if let Some(Task::Rally(p)) = army.queue.first()
            && ours(*p)
        {
            return (Assignment::Rally, vec![*p], false);
        }
        if let Some(front) = lost_fixed(army, ours) {
            // 병력이나 조직력이 부족한 사단의 짧은 경로가 다른 구간의 수복까지
            // 가로막지 않게 한다. 출발 가능한 길이 없으면 회복 대기와 단절을 구별한다.
            let origins = troops.iter().map(|&i| &divisions[i]);
            let prepared = origins.clone().filter(|d| {
                ready(self.world, army, self.effects, d)
                    || (d.assignment == Assignment::Recover && !d.path.is_empty())
            });
            let step = recovery_step(self.world, front, prepared.map(|d| d.location), ours)
                .or_else(|| recovery_step(self.world, front, origins.map(|d| d.location), ours));
            let paused = army.running && matches!(army.queue.first(), Some(Task::Occupy(_)));
            return (Assignment::Recover, step.into_iter().collect(), paused);
        }
        let (line, cut) = candidates(self.world, self.control, army);
        if line.is_empty() {
            (Assignment::Idle, line, cut)
        } else {
            (
                Assignment::Occupy,
                front::line_up_provinces(self.world, &line),
                cut,
            )
        }
    }

    /// 신중하면 전선 한 칸당 한 사단을 먼저 남겨 둔다. 여유가 아예 없으면 우선 배치를
    /// 끝낸 다음 한 사단만 보낸다. 균형이면 절반(올림), 공격적이면 전부까지 보낸다.
    fn attack_limit(
        &self,
        army: &Army,
        divisions: &[Division],
        troops: &[usize],
        guards: usize,
    ) -> usize {
        let n = troops.len();
        match temperament(self.world, army) {
            0 if n <= guards => {
                let underway = troops.iter().any(|&i| {
                    matches!(
                        divisions[i].assignment,
                        Assignment::Occupy | Assignment::Recover
                    )
                });
                let assembled = troops.iter().all(|&i| {
                    let d = &divisions[i];
                    d.assignment != Assignment::Hold || d.path.is_empty()
                });
                let guarding = troops
                    .iter()
                    .any(|&i| divisions[i].assignment == Assignment::Hold);
                usize::from(underway || (assembled && (guarding || self.pairs.hold.is_empty())))
            }
            0 => n - guards,
            1 => n.div_ceil(2),
            _ => n,
        }
    }

    /// 사단이 서 있는 칸에서 아군 땅만 따라 비용을 계산한다. 공격은 마지막 한 걸음의
    /// 비용만 더한다. 경로가 있는 사단이 아직 준비되지 않은 경우와 길이 없는 경우를 구분한다.
    fn costs(
        &mut self,
        army: &Army,
        divisions: &[Division],
        troops: &[usize],
        assignment: Assignment,
        line: &[ProvinceId],
        hold: &[ProvinceId],
    ) -> bool {
        self.pairs.hold.clear();
        self.pairs.action.clear();
        if line.is_empty() && hold.is_empty() {
            return false;
        }
        let mut reachable = false;
        let mut origin = None;
        for (slot, &i) in troops.iter().enumerate() {
            let d = &divisions[i];
            if origin != Some(d.location) {
                self.pathfinder.costs_from(self.world, d.location, |q| {
                    self.control[q.index()] == Some(army.faction)
                });
                origin = Some(d.location);
            }
            for (rank, &p) in hold.iter().enumerate() {
                if let Some(cost) = self.pathfinder.cost(p) {
                    self.pairs.hold.push((cost, d.id.0, rank, slot));
                }
            }
            let ready = assignment == Assignment::Rally || ready(self.world, army, self.effects, d);
            for (rank, &p) in line.iter().enumerate() {
                let cost = if assignment == Assignment::Rally {
                    self.pathfinder.cost(p)
                } else {
                    self.world
                        .province(p)
                        .edges
                        .iter()
                        .filter_map(|edge| {
                            Some(
                                self.pathfinder.cost(edge.to)?
                                    + self.world.edge_cost(edge.to, p)?,
                            )
                        })
                        .min()
                };
                if let Some(cost) = cost {
                    reachable = true;
                    // 진행 중인 공격은 전투가 중단될 때까지 출발 문턱을 다시 적용하지 않는다.
                    if ready
                        || (d.assignment == assignment && d.post == Some(p) && !d.path.is_empty())
                    {
                        self.pairs.action.push((cost, d.id.0, rank, slot));
                    }
                }
            }
        }
        reachable
    }

    /// 같은 구간을 계속 갈 때에는 진행도와 전투 자리를 유지한다.
    fn send(&mut self, division: &mut Division, post: Option<Post>) {
        let Some((assignment, to)) = post else {
            stop(division);
            return;
        };
        let ours = |p: ProvinceId| self.control[p.index()] == Some(division.faction);
        let allowed = |p| {
            ours(p) || (p == to && matches!(assignment, Assignment::Occupy | Assignment::Recover))
        };
        if division.assignment == assignment
            && division.post == Some(to)
            && (division.location == to
                || (division.path.back() == Some(&to)
                    && division.path.iter().copied().all(allowed)))
        {
            return;
        }
        let path = if division.location == to {
            Default::default()
        } else {
            self.pathfinder
                .find_within(self.world, division.location, to, allowed)
                .expect("같은 통제권과 이동 조건으로 비용을 계산한 자리다")
        };
        division.assignment = assignment;
        division.post = Some(to);
        crate::engine::apply_move(division, path);
    }
}

/// 도달 가능한 후보에 정원을 고루 나눈 뒤 (비용, 사단 번호, 후보 순번) 순으로 짝짓는다.
/// 아군 땅이 여럿으로 나뉘어 정원을 다 채울 수 없으면 남은 사단은 가장 가까운 곳에 보낸다.
fn distribute(
    world: &World,
    pairs: &mut [Pair],
    line: &[ProvinceId],
    assignment: Assignment,
    posts: &mut [Option<Post>],
    limit: usize,
) -> usize {
    if limit == 0 || pairs.is_empty() {
        return 0;
    }
    let mut reachable = vec![false; line.len()];
    let mut free = vec![false; posts.len()];
    for &(_, _, rank, slot) in pairs.iter() {
        if posts[slot].is_none() {
            reachable[rank] = true;
            free[slot] = true;
        }
    }
    let total = free.into_iter().filter(|&x| x).count().min(limit);
    if total == 0 {
        return 0;
    }
    let ranks: Vec<_> = (0..line.len()).filter(|&rank| reachable[rank]).collect();
    let mut quota = quotas(world, line, &ranks, total, assignment);
    pairs.sort_unstable();
    let mut count = 0;
    for strict in [true, false] {
        for &(_, _, rank, slot) in pairs.iter() {
            if posts[slot].is_none() && (!strict || quota[rank] != 0) {
                posts[slot] = Some((assignment, line[rank]));
                quota[rank] = quota[rank].saturating_sub(1);
                count += 1;
                if count == total {
                    return count;
                }
            }
        }
    }
    count
}

/// 전선이 갈라졌을 때 긴 구간에만 사단이 몰리지 않게 구간마다 한 자리를 먼저 배정한다.
/// 나머지는 각 구간의 빈 칸 수에 비례해 나누고, 구간 안에서는 기존대로 균등하게 놓는다.
fn quotas(
    world: &World,
    line: &[ProvinceId],
    ranks: &[usize],
    total: usize,
    assignment: Assignment,
) -> Vec<usize> {
    let mut boundaries = vec![0];
    if assignment == Assignment::Hold && total < ranks.len() {
        // line_up_provinces의 깊이 우선 순서에서는 앞서 나온 이웃이 없는 칸이 구간의 시작이다.
        let mut seen = vec![false; world.provinces.len()];
        for (j, &rank) in ranks.iter().enumerate() {
            let p = line[rank];
            if j != 0 && !world.province(p).edges.iter().any(|e| seen[e.to.index()]) {
                boundaries.push(j);
            }
            seen[p.index()] = true;
        }
    }
    let sections = boundaries.len();
    boundaries.push(ranks.len());
    let mut quota = vec![0; line.len()];
    for (j, bounds) in boundaries.windows(2).enumerate() {
        let (start, end) = (bounds[0], bounds[1]);
        let count = if sections == 1 {
            total
        } else if total <= sections {
            // 구간보다 사단이 적으면 같은 간격으로 구간을 고른다.
            (j + 1) * total / sections - j * total / sections
        } else {
            let extra = |n: usize| n * (total - sections) / (ranks.len() - sections);
            1 + extra(end - (j + 1)) - extra(start - j)
        };
        let section = &ranks[start..end];
        for (k, &rank) in section.iter().enumerate() {
            quota[rank] = (k + 1) * count / section.len() - k * count / section.len();
        }
    }
    quota
}

/// 잃은 고정 전선까지 가는 데 필요한 첫 적지 한 칸. 모든 사단에서 동시에 다익스트라
/// 탐색을 시작한다. 통과할 적지 수, 총 이동 비용, 프로빈스 번호 순으로 비교한다.
/// 중간 칸은 유지 목표에 넣지 않으며 점령하면 바뀐 전황으로 다시 계산한다.
pub(super) fn recovery_step(
    world: &World,
    front: &Front,
    origins: impl Iterator<Item = ProvinceId>,
    ours: impl Fn(ProvinceId) -> bool,
) -> Option<ProvinceId> {
    let mut best = vec![None; world.provinces.len()];
    let mut first = vec![None; best.len()];
    let mut queue = BinaryHeap::new();
    for origin in origins {
        if best[origin.index()].is_none() {
            best[origin.index()] = Some((0usize, 0i64));
            queue.push(Reverse((0usize, 0i64, origin)));
        }
    }
    while let Some(Reverse((foreign, distance, here))) = queue.pop() {
        if best[here.index()] != Some((foreign, distance)) {
            continue;
        }
        if !ours(here) && front.original.binary_search(&here).is_ok() {
            return first[here.index()];
        }
        for edge in &world.province(here).edges {
            let Some(cost) = world.cost_into(edge) else {
                continue;
            };
            let to = edge.to;
            let enemy = !ours(to);
            let next = (foreign + usize::from(enemy), distance + cost);
            if best[to.index()].is_none_or(|known| next < known) {
                best[to.index()] = Some(next);
                first[to.index()] = first[here.index()].or(enemy.then_some(to));
                queue.push(Reverse((next.0, next.1, to)));
            }
        }
    }
    None
}
