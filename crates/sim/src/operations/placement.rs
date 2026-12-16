//! 군단의 가용 병력을 실제로 닿는 자리에 보낸다. 야전군의 전선과 지역 점령은 먼저
//! 군단별 담당지를 나눈다. 섬멸은 모든 가용 군단이 함께 적 병력에 집중한다.

use alloc::borrow::Cow;
use alloc::vec;
use alloc::vec::Vec;

use super::{Effects, stop};
use crate::front::line_up_provinces;
use crate::path::Pathfinder;
use crate::{Army, ArmyId, Assignment, Division, Mission, ProvinceId, ProvinceState, Wait, World};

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
    pub provinces: &'a [ProvinceState],
    pub armies: &'a [Army],
    pub effects: &'a [Effects],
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
fn ready(world: &World, army: &Army, effects: Effects, division: &Division) -> bool {
    let mode = world.rules.operations.modes[temperament(world, army)];
    let threshold = |base: i64| (base + effects.mode_shift).clamp(0, 1000);
    let unit = world.unit_type(division.unit_type);
    let org = crate::combat::org_permille(world, division);
    let strength = i64::from(division.strength) * 1000 / i64::from(unit.max_strength);
    org >= threshold(mode.min_org) && strength >= threshold(mode.min_strength)
}

/// 방어와 공세의 후보. 앞부분의 접경지·적 사단이 있는 칸을 우선한다.
#[derive(Default)]
struct Positions {
    hold: Vec<ProvinceId>,
    border: usize,
    attack: Vec<ProvinceId>,
    defended: usize,
}

#[derive(Default)]
struct ResultCounts {
    posted: usize,
    attacking: usize,
    can_reach_enemy: bool,
}

type Sectors = Vec<(ProvinceId, ArmyId)>;

impl Deployment<'_> {
    pub(super) fn assign(
        &mut self,
        army: &Army,
        troops: &[usize],
        divisions: &mut [Division],
    ) -> (Option<Wait>, Sectors) {
        if let Some(to) = army.destination {
            return (self.rally(to, troops, divisions), Vec::new());
        }
        let mission = army.queue.first().expect("실행 중인 작전은 목표가 있다");
        let ours = |p: ProvinceId| self.provinces[p.index()].controller == Some(army.faction);
        let area: Cow<'_, [ProvinceId]> = match mission {
            Mission::Front(edges) => {
                let mut cells: Vec<_> = edges.iter().map(|&(p, _)| p).collect();
                cells.dedup();
                Cow::Owned(cells)
            }
            // 점령지에 남은 후퇴 병력은 임무 완료만 늦춘다. 경비대를 보내지 않는다.
            Mission::Pocket(cells) | Mission::Mainland(cells)
                if cells.iter().copied().any(ours) =>
            {
                Cow::Owned(cells.iter().copied().filter(|&p| !ours(p)).collect())
            }
            _ => Cow::Borrowed(mission.targets()),
        };
        if area.is_empty() {
            for &i in troops {
                stop(&mut divisions[i]);
            }
            return (Some(Wait::NoTargets), Vec::new());
        }

        // 아군 경로와 명령 안의 목표만 따라갔을 때에도 끊겨 있는 구간인지 본다.
        // 현재 한 걸음 뒤에 있는 목표는 앞 칸을 확보하면 닿을 수 있으므로 단절이 아니다.
        let mut selected = vec![false; self.provinces.len()];
        for &p in area.iter() {
            selected[p.index()] = true;
        }
        let reachable = self.reachable(troops, divisions, |p| ours(p) || selected[p.index()]);
        let cut = area.iter().any(|p| !reachable[p.index()]);

        let mut counts = ResultCounts::default();
        let mut sectors = Vec::new();
        if matches!(mission, Mission::Front(_) | Mission::Occupy(_)) {
            if army.field {
                let groups: Vec<_> = troops
                    .chunk_by(|&a, &b| divisions[a].army == divisions[b].army)
                    .collect();
                sectors = self.divide(army, &groups, &area, divisions);
                for group in groups {
                    let corps = divisions[group[0]].army;
                    let cells: Vec<_> = sectors
                        .iter()
                        .filter_map(|&(p, id)| (Some(id) == corps).then_some(p))
                        .collect();
                    self.place(group, &cells, mission, divisions, None, &mut counts);
                }
            } else {
                self.place(troops, &area, mission, divisions, None, &mut counts);
            }
        } else {
            // 실제 공격 후보는 아군과 맞닿은 적지뿐이다. 한 칸 앞도 보이지 않는
            // 규칙에서는 그곳의 사단 유무로 우선순위를 바꾸지 않는다.
            let mut defended = vec![false; self.provinces.len()];
            if self.world.rules.vision_range > 0 {
                for enemy in divisions
                    .iter()
                    .filter(|d| d.is_alive() && !d.retreating && d.faction != army.faction)
                {
                    let p = enemy.location;
                    if selected[p.index()]
                        && self.world.province(p).edges.iter().any(|e| ours(e.to))
                    {
                        defended[p.index()] = true;
                    }
                }
            }
            self.place(
                troops,
                &area,
                mission,
                divisions,
                Some(&defended),
                &mut counts,
            );
        }
        let wait = if counts.can_reach_enemy && counts.attacking == 0 {
            Some(Wait::Recovering)
        } else if counts.posted == 0 {
            Some(Wait::NoPath)
        } else if cut {
            Some(Wait::Partial)
        } else {
            None
        };
        (wait, sectors)
    }

    /// 우클릭 집결은 사단 직접 이동과 같은 경로를 쓴다. 도중에 합류한 사단에게도 경로를
    /// 준다. 경로를 받은 사단은 그 길로 가고, 새로 명령받거나 공격이 끊기거나 후퇴해 경로를
    /// 잃으면 그때의 통제권으로 다시 찾는다. 첫 구간이 같으면 진행도를 유지한다.
    fn rally(
        &mut self,
        to: ProvinceId,
        troops: &[usize],
        divisions: &mut [Division],
    ) -> Option<Wait> {
        let mut ordered = 0;
        for &i in troops {
            let d = &mut divisions[i];
            // 조직력 고갈로 공격을 중단했던 사단만 소속 군단장의 출발 문턱을
            // 다시 검사한다. 회복 중에도 적지 앞까지는 이동한다(combat.rs의 `is_fit`).
            let recovering = d.assignment == Assignment::Recovering
                && d.post == Some(to)
                && d.location != to
                && d.army.and_then(ArmyId::index).is_some_and(|index| {
                    !ready(self.world, &self.armies[index], self.effects[index], d)
                });
            let assignment = if recovering {
                Assignment::Recovering
            } else {
                Assignment::Rally
            };
            if matches!(d.assignment, Assignment::Rally | Assignment::Recovering)
                && d.post == Some(to)
                && (d.location == to || d.path.back() == Some(&to))
            {
                d.assignment = assignment;
                ordered += 1;
                continue;
            }
            let path = if d.location == to {
                Default::default()
            } else if let Some(path) =
                self.pathfinder
                    .find_direct(self.world, self.provinces, d.faction, d.location, to)
            {
                path
            } else {
                stop(d);
                continue;
            };
            d.assignment = assignment;
            d.post = Some(to);
            crate::engine::apply_move(d, path);
            ordered += 1;
        }
        if ordered == 0 {
            Some(Wait::NoPath)
        } else if ordered < troops.len() {
            Some(Wait::Partial)
        } else {
            None
        }
    }

    /// 여러 출발점에서 갈 수 있는 칸을 한꺼번에 찾는다.
    fn reachable(
        &self,
        troops: &[usize],
        divisions: &[Division],
        allowed: impl Fn(ProvinceId) -> bool,
    ) -> Vec<bool> {
        let mut seen = vec![false; self.provinces.len()];
        let mut queue = Vec::new();
        for &i in troops {
            let p = divisions[i].location;
            if !seen[p.index()] {
                seen[p.index()] = true;
                queue.push(p);
            }
        }
        let mut next = 0;
        while next < queue.len() {
            for edge in &self.world.province(queue[next]).edges {
                let q = edge.to;
                if !seen[q.index()] && self.world.passable(q) && allowed(q) {
                    seen[q.index()] = true;
                    queue.push(q);
                }
            }
            next += 1;
        }
        seen
    }

    /// 목표인 적 칸으로 이미 걷고 있거나 거기서 싸우는 사단의 목표. 이런 사단은 그 칸이
    /// 임무의 대상으로 남아 있는 한 다른 곳으로 돌리지 않는다(rules.md §9.5).
    fn committed(&self, d: &Division) -> Option<ProvinceId> {
        let target = d.post?;
        let walking = d.next_province() == Some(target) && d.progress > 0;
        (d.assignment == Assignment::Occupy
            && self.provinces[target.index()].controller != Some(d.faction)
            && (walking || d.location == target))
            .then_some(target)
    }

    /// 진행 중인 공격은 출발 문턱 아래로 떨어져도 기존 목표까지 계속할 수 있다.
    /// 이동 중간에 아군 통로가 끊겼거나, 적지 앞에 섰는데 들어갈 조직력이 없어
    /// 기다리고 있다면 새 출발로 본다. 그 자리는 준비된 사단이 맡을 수 있다.
    fn continuing_attack(&self, d: &Division) -> Option<ProvinceId> {
        if let Some(target) = self.committed(d) {
            return Some(target);
        }
        let &target = d.path.back()?;
        (d.assignment == Assignment::Occupy
            && d.post == Some(target)
            && !crate::movement::is_held_back(self.world, self.provinces, d)
            && d.path
                .iter()
                .rev()
                .skip(1)
                .all(|p| self.provinces[p.index()].controller == Some(d.faction)))
        .then_some(target)
    }

    /// 인접 순서로 줄을 세우고 가용 사단 수에 비례해 군단별 구간을 나눈다. 경계 수정은
    /// 요청한 군단이 그 칸에 닿을 수 있을 때 우선한다. 임시 재분담으로 요청을 지우지 않는다.
    fn divide(
        &self,
        army: &Army,
        groups: &[&[usize]],
        area: &[ProvinceId],
        divisions: &[Division],
    ) -> Sectors {
        let line = line_up_provinces(self.world, area);
        let ours = |p: ProvinceId| self.provinces[p.index()].controller == Some(army.faction);
        let attacking = line.iter().any(|&p| !ours(p));
        let mut best = vec![None; line.len()];
        let total: usize = groups.iter().map(|g| g.len()).sum();
        let mut first = 0;
        for group in groups {
            let index = divisions[group[0]]
                .army
                .and_then(ArmyId::index)
                .expect("가용 사단에는 군단이 있다");
            let corps = &self.armies[index];
            let reached = self.reachable(group, divisions, ours);
            // 군단이 갈 수 있는 곳과 그 군단의 출발 가능한 사단이 갈 수 있는 곳은
            // 다르다. 떨어진 아군 영토의 사단으로는 이쪽에서 공세를 시작할 수 없다.
            let mut prepared = Vec::new();
            let mut underway = Vec::new();
            if attacking {
                for &i in *group {
                    let d = &divisions[i];
                    if ready(self.world, corps, self.effects[index], d) {
                        prepared.push(i);
                    } else if let Some(target) = self.continuing_attack(d) {
                        underway.push(target);
                    }
                }
                underway.sort_unstable();
            }
            let ready_paths = (attacking && prepared.len() != group.len())
                .then(|| self.reachable(&prepared, divisions, ours));
            let ready_paths = ready_paths.as_deref().unwrap_or(&reached);
            let start = first * line.len() / total;
            first += group.len();
            let end = first * line.len() / total;
            for (rank, &p) in line.iter().enumerate() {
                let adjacent = |paths: &[bool]| {
                    self.world
                        .province(p)
                        .edges
                        .iter()
                        .any(|e| paths[e.to.index()])
                };
                let accessible = reached[p.index()] || (!ours(p) && adjacent(&reached));
                let can_attack =
                    ours(p) || adjacent(ready_paths) || underway.binary_search(&p).is_ok();
                let pinned = army.pins.binary_search(&(p, corps.id)).is_ok();
                let score = (
                    !accessible,
                    !can_attack,
                    !pinned,
                    !(start..end).contains(&rank),
                    corps.id,
                );
                if best[rank].is_none_or(|old| score < old) {
                    best[rank] = Some(score);
                }
            }
        }
        let mut sectors: Vec<_> = line
            .into_iter()
            .zip(best)
            .map(|(p, score)| (p, score.expect("하나 이상의 가용 군단이 있다").4))
            .collect();
        sectors.sort_unstable();
        sectors
    }

    /// 아군 방어 후보와 지금 진입할 수 있는 적지 후보를 나눈다. 접경지를 지킬 수 있는
    /// 사단은 후방 안쪽까지 분산시키지 않는다.
    fn positions(&self, corps: &Army, area: &[ProvinceId], defended: Option<&[bool]>) -> Positions {
        let mut posts = Positions::default();
        let mut rear = Vec::new();
        let mut undefended = Vec::new();
        let ours = |p: ProvinceId| self.provinces[p.index()].controller == Some(corps.faction);
        for &p in area {
            let mut neighbors = self.world.province(p).edges.iter();
            if ours(p) {
                if neighbors.any(|e| self.world.passable(e.to) && !ours(e.to)) {
                    posts.hold.push(p);
                } else {
                    rear.push(p);
                }
            } else if neighbors.any(|e| ours(e.to)) {
                if defended.is_some_and(|mask| mask[p.index()]) {
                    posts.attack.push(p);
                } else {
                    undefended.push(p);
                }
            }
        }
        posts.hold = line_up_provinces(self.world, &posts.hold);
        posts.border = posts.hold.len();
        posts.hold.extend(rear);
        posts.defended = posts.attack.len();
        posts.attack.extend(undefended);
        posts
    }

    /// 군단 하나(섬멸이면 가용 병력 전부)를 `area`의 자리에 나눠 보낸다. 이미 적 칸으로
    /// 걷고 있거나 거기서 싸우는 사단은 그대로 두고, 공격에 나갈 정원에서 먼저 센다.
    fn place(
        &mut self,
        troops: &[usize],
        area: &[ProvinceId],
        mission: &Mission,
        divisions: &mut [Division],
        defended: Option<&[bool]>,
        counts: &mut ResultCounts,
    ) {
        let corps = &self.armies[divisions[troops[0]]
            .army
            .and_then(ArmyId::index)
            .expect("가용 사단에는 군단이 있다")];
        let positions = self.positions(corps, area, defended);
        let mut posts = vec![None; troops.len()];
        let mut committed = 0;
        let mut taken = vec![0; positions.attack.len()];
        for (post, &i) in posts.iter_mut().zip(troops) {
            let target = self
                .committed(&divisions[i])
                .filter(|p| mission.targets().binary_search(p).is_ok());
            if let Some(target) = target {
                *post = Some((Assignment::Occupy, target));
                committed += 1;
                if let Some(rank) = positions.attack.iter().position(|&p| p == target) {
                    taken[rank] += 1;
                }
            }
        }
        counts.can_reach_enemy |= self.costs(divisions, troops, &posts, &positions);
        let limit = if self.pairs.hold.is_empty() {
            troops.len()
        } else {
            self.attack_limit(corps, divisions, troops, positions.border)
        };
        let attackers = committed
            + distribute(
                self.world,
                &mut self.pairs.action,
                &positions.attack,
                Assignment::Occupy,
                &mut posts,
                limit.saturating_sub(committed),
                &taken,
            );
        let guards = distribute(
            self.world,
            &mut self.pairs.hold,
            &positions.hold,
            Assignment::Hold,
            &mut posts,
            troops.len(),
            &vec![0; positions.hold.len()],
        );
        counts.attacking += attackers;
        counts.posted += attackers + guards;
        for (&i, post) in troops.iter().zip(posts) {
            self.send(&mut divisions[i], post);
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
                let underway = troops
                    .iter()
                    .any(|&i| divisions[i].assignment == Assignment::Occupy);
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
    /// 비용만 더한다. 진행 중인 공격은 후퇴하거나 중단되기 전까지 출발 문턱을 다시 적용하지 않는다.
    /// 자리가 이미 정해진(`posts`) 사단은 건너뛴다.
    fn costs(
        &mut self,
        divisions: &[Division],
        troops: &[usize],
        posts: &[Option<Post>],
        positions: &Positions,
    ) -> bool {
        self.pairs.hold.clear();
        self.pairs.action.clear();
        if positions.attack.is_empty() && positions.hold.is_empty() {
            return false;
        }
        let mut reachable = false;
        let mut origin = None;
        for (slot, &i) in troops.iter().enumerate() {
            if posts[slot].is_some() {
                continue;
            }
            let d = &divisions[i];
            if origin != Some(d.location) {
                self.pathfinder.costs_from(self.world, d.location, |q| {
                    self.provinces[q.index()].controller == Some(d.faction)
                });
                origin = Some(d.location);
            }
            let held = self.pairs.hold.len();
            for (rank, &p) in positions.hold.iter().enumerate() {
                if rank == positions.border && self.pairs.hold.len() > held {
                    break;
                }
                if let Some(cost) = self.pathfinder.cost(p) {
                    self.pairs.hold.push((cost, d.id.0, rank, slot));
                }
            }
            let index = d
                .army
                .and_then(ArmyId::index)
                .expect("가용 사단에는 군단이 있다");
            let ready = ready(self.world, &self.armies[index], self.effects[index], d);
            let underway = self.continuing_attack(d);
            let attacks = self.pairs.action.len();
            for (rank, &p) in positions.attack.iter().enumerate() {
                if rank == positions.defended && self.pairs.action.len() > attacks {
                    break;
                }
                let cost = if d.entry.is_some() {
                    // 물러나던 사단이 다시 맡을 수 있는 공격은 지금 싸우는 칸뿐이다.
                    (p == d.location).then_some(0)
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
                    if ready || underway == Some(p) {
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
        let ours = |p: ProvinceId| self.provinces[p.index()].controller == Some(division.faction);
        let allowed = |p| ours(p) || (p == to && assignment == Assignment::Occupy);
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
/// `taken`은 후보마다 이미 가 있는 사단의 수다. 그만큼을 정원에서 뺀다.
fn distribute(
    world: &World,
    pairs: &mut [Pair],
    line: &[ProvinceId],
    assignment: Assignment,
    posts: &mut [Option<Post>],
    limit: usize,
    taken: &[usize],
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
    let present: usize = ranks.iter().map(|&rank| taken[rank]).sum();
    let mut quota = quotas(world, line, &ranks, total + present, assignment);
    for (quota, taken) in quota.iter_mut().zip(taken) {
        *quota = quota.saturating_sub(*taken);
    }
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
