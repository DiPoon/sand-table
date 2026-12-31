//! 조직의 가용 병력을 실제로 닿는 자리에 보낸다(operations.md §4). 야전군의 전선과 지역 점령은
//! 먼저 군단별 담당지를 나눈다. 섬멸은 모든 가용 군단이 함께 적 병력에 집중한다.

use alloc::borrow::Cow;
use alloc::collections::{BTreeMap, BinaryHeap};
use alloc::vec;
use alloc::vec::Vec;
use core::cmp::Reverse;

use sim::{ArmyId, FactionId, ProvinceId, Stance};

use crate::army::{Army, Wait, find};
use crate::coast::{self, Landing, Owners, Seat, Stand, Stretch};
use crate::costs::{Entry, HomeCosts, entries};
use crate::desk;
use crate::division::{Assignment, Division};
use crate::lineup;
use crate::map::Map;
use crate::objectives::{Coast, Enemy, Mission};
use crate::path::Pathfinder;

/// (이동 비용, 사단 번호, 줄에서의 순번, 사단의 군 내 순번).
type Pair = (i64, u32, usize, usize);
pub(crate) type Post = (Assignment, ProvinceId);

#[derive(Clone, Default)]
pub(crate) struct Pairs {
    action: Vec<Pair>,
    hold: Vec<Pair>,
}

/// 배치 한 번에 보는 것.
pub(crate) struct Deployment<'a> {
    pub map: &'a Map,
    pub faction: FactionId,
    pub control: &'a [Option<FactionId>],
    pub enemies: &'a [Enemy],
    pub armies: &'a [Army],
    /// 바다로 온 적의 사단.
    pub landings: &'a [Landing],
    pub pathfinder: &'a mut Pathfinder,
    pub pairs: &'a mut Pairs,
    pub costs: &'a mut HomeCosts,
}

/// 조직력과 병력이 모두 군단의 문턱을 넘으면 새 공격을 시작할 수 있다.
fn ready(map: &Map, corps: &Army, division: &Division) -> bool {
    let mode = map.rules.modes[match corps.stance {
        Stance::Cautious => 0,
        Stance::Balanced => 1,
        Stance::Aggressive => 2,
    }];
    let unit = map.unit_type(division.unit_type);
    let strength = i64::from(division.strength) * 1000 / i64::from(unit.max_strength);
    desk::org_permille(map, division) >= mode.min_org && strength >= mode.min_strength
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

/// 자리를 함께 나눠 받는 사단들(칸 번호)과 그들이 맡은 칸. 군단 하나다.
pub(crate) type Party<'a> = (&'a [usize], Vec<ProvinceId>);
pub(crate) type Sectors = Vec<(ProvinceId, ArmyId)>;

/// 해안도 지키는 전선의 자리([`Deployment::deal`]). 사단은 모두 칸 번호로 적는다.
#[derive(Default)]
pub(crate) struct Guard {
    /// 갈 칸이 이미 정해진 사단: 온 적을 막으러 가는 사단과, 그동안 제자리를 지키는 사단.
    posts: Vec<(usize, ProvinceId)>,
    /// 이 전선이 사단을 세우는 칸.
    cells: Vec<ProvinceId>,
    /// 함께 자리를 받는 사단들과 그 자리.
    parties: Vec<(Vec<usize>, Vec<Seat>)>,
    /// 야전군의 담당 구간.
    pub sectors: Sectors,
}

/// 전선이 맡은 국경의 아군 칸. 번호 순이다. 해안은 들지 않는다([`crate::coast`]).
pub(crate) fn front_cells(mission: Option<&Mission>) -> Option<Vec<ProvinceId>> {
    let Some(Mission::Front { edges, .. }) = mission else {
        return None;
    };
    let mut cells: Vec<_> = edges.iter().map(|&(p, _)| p).collect();
    cells.dedup();
    Some(cells)
}

/// 두 조직이 저마다 맡은 전선에 같은 칸이 있는가. 실행 중인지는 따지지 않는다.
pub(crate) fn share_border(one: &Army, other: &Army) -> bool {
    let cells = |army: &Army| {
        let mission = army.queue.first();
        let mut cells = front_cells(mission).unwrap_or_default();
        cells.extend(coast::guarded(mission).into_iter().flat_map(Coast::cells));
        cells.sort_unstable();
        cells
    };
    let theirs = cells(other);
    cells(one).iter().any(|p| theirs.binary_search(p).is_ok())
}

impl Deployment<'_> {
    fn ours(&self, p: ProvinceId) -> bool {
        self.control[p.index()] == Some(self.faction)
    }

    /// 사단이 속한 군단. 가용 사단에는 늘 있다.
    fn corps_of(&self, d: &Division) -> &Army {
        let index = d.corps.and_then(|id| find(self.armies, id));
        &self.armies[index.expect("가용 사단에는 군단이 있다")]
    }

    pub(crate) fn assign(
        &mut self,
        army: &Army,
        troops: &[usize],
        divisions: &mut [Division],
    ) -> (Option<Wait>, Sectors) {
        if let Some(to) = army.destination {
            return (self.rally(to, troops, divisions), Vec::new());
        }
        let mission = army.queue.first().expect("실행 중인 작전은 목표가 있다");
        if coast::guarded(Some(mission)).is_some_and(|coast| !coast.is_empty()) {
            return self.guard(army, mission, troops, divisions);
        }
        let ours = |p: ProvinceId| self.ours(p);
        let area: Cow<'_, [ProvinceId]> = match mission {
            Mission::Front { .. } => Cow::Owned(front_cells(Some(mission)).unwrap_or_default()),
            // 점령지에 남은 후퇴 병력은 임무 완료만 늦춘다. 경비대를 보내지 않는다.
            Mission::Pocket { area: cells, .. } | Mission::Mainland { area: cells, .. }
                if cells.iter().copied().any(ours) =>
            {
                Cow::Owned(cells.iter().copied().filter(|&p| !ours(p)).collect())
            }
            _ => Cow::Borrowed(mission.targets()),
        };
        if area.is_empty() {
            for &i in troops {
                divisions[i].stop();
            }
            return (Some(Wait::NoTargets), Vec::new());
        }

        let mut selected = vec![false; self.map.provinces.len()];
        for &p in area.iter() {
            selected[p.index()] = true;
        }
        let cut = self.cut_off(troops, &area, divisions, |p| ours(p) || selected[p.index()]);

        let mut counts = ResultCounts::default();
        let mut sectors = Vec::new();
        if matches!(mission, Mission::Front { .. } | Mission::Occupy(_)) {
            let parties;
            (parties, sectors) = self.parties(army, troops, &area, divisions);
            for (troops, cells) in parties {
                self.place(troops, &cells, mission, divisions, None, &mut counts);
            }
        } else {
            // 실제 공격 후보는 아군과 맞닿은 적지뿐이다. 한 칸 앞도 보이지 않는
            // 규칙에서는 그곳의 사단 유무로 우선순위를 바꾸지 않는다.
            let mut defended = vec![false; self.map.provinces.len()];
            if self.map.rules.vision_range > 0 {
                for enemy in self.enemies.iter().filter(|enemy| !enemy.retreating) {
                    let p = enemy.location;
                    if selected[p.index()] && self.map.roads(p).iter().any(|e| ours(e.to)) {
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

    /// 해안도 지키는 전선에서 누가 어디에 설지 정한다. 땅마다 그 땅의 국경과 해안에 앉힌다([`coast::Stretch::seats`]). 야전군이면 그 자리의
    /// 줄을 군단마다 제 사단의 수만큼 끊어 나눈다.
    ///
    /// 적이 와 있는 땅에서는 [`coast::Stretch::plan`]이 정한 사단만 가고, 나머지는 하던 대로 둔다([`Deployment::stay`]).
    pub(crate) fn deal(
        &mut self,
        army: &Army,
        mission: &Mission,
        troops: &[usize],
        divisions: &[Division],
    ) -> Guard {
        let stand = |&i: &usize| Stand::among(&divisions[i], self.enemies);
        let stands: Vec<_> = troops.iter().map(stand).collect();
        let owners = Owners {
            control: self.control,
            us: self.faction,
        };
        let at: Vec<_> = troops.iter().map(|&i| divisions[i].location).collect();
        let stretches = coast::stretches(self.map, owners, mission, &at);
        let mut guard = Guard::default();
        let mut all: Vec<_> = troops.iter().filter_map(|&i| divisions[i].corps).collect();
        all.dedup();
        for stretch in stretches {
            let plan = stretch.plan(self.map, owners, self.landings, &stands);
            let alarmed = plan.is_some();
            // 다른 땅에 있던 구간은 이 땅의 줄과 견주지 않는다. 잃은 칸은 어느 땅의 것이었는지 모르므로 함께 본다.
            let near =
                |p: ProvinceId| stretch.has(p) || owners.control[p.index()] != Some(owners.us);
            let sent = plan.unwrap_or_default();
            let free = |i: &usize| sent.iter().all(|c| c.0 != *i);
            let here = stretch.troops.iter().copied().filter(free);
            let held: Vec<_> = here.clone().map(|i| stands[i].holds).collect();
            let here: Vec<_> = here.map(|i| troops[i]).collect();
            let shores: Vec<_> = sent.iter().map(|c| c.1).collect();
            let mut seats = stretch.seats(self.map, here.len(), &shores);
            if alarmed {
                let mut posts: Vec<_> = sent.iter().map(|&(i, p)| (troops[i], p)).collect();
                let here: Vec<_> = here.iter().copied().zip(held).collect();
                posts.extend(self.stay(&stretch, &here, &seats, &shores, divisions));
                let mut cells: Vec<_> = posts.iter().map(|post| post.1).collect();
                cells.extend(seats.iter().map(|s| s.0));
                cells.sort_unstable();
                cells.dedup();
                if army.field {
                    let line = self.in_order(line_up(self.map, &cells), army, near);
                    let sectors = line.into_iter().enumerate();
                    guard.sectors.extend(sectors.map(|(rank, p)| {
                        // 구간은 거기에 가장 많이 세우는 군단의 것이다. 아무도 서지 않으면 지정한 군단, 그다음은 줄의 차례다.
                        let there = posts.iter().filter(|post| post.1 == p);
                        let there: Vec<_> = there.map(|post| divisions[post.0].corps).collect();
                        let count = |c: ArmyId| there.iter().filter(|of| **of == Some(c)).count();
                        let most = all.iter().map(|&c| (count(c), Reverse(c))).max();
                        let most = most.filter(|m| m.0 > 0).map(|m| m.1.0);
                        let pinned = army.pins.iter().find(|pin| pin.0 == p).map(|pin| pin.1);
                        let pinned = pinned.filter(|c| all.contains(c));
                        let turn = all[rank * all.len() / cells.len()];
                        (p, most.or(pinned).unwrap_or(turn))
                    }));
                }
                guard.cells.extend(cells);
                guard.cells.extend(stretch.due.iter().copied());
                guard.posts.extend(posts);
                continue;
            }
            guard.cells.extend(seats.iter().map(|s| s.0));
            guard.cells.extend(stretch.due.iter().copied());
            if !army.field {
                guard.parties.push((here, seats));
                continue;
            }
            let line = seats.iter().map(|s| s.0).collect();
            let line = self.in_order(line, army, near);
            seats.sort_by_key(|s| line.iter().position(|&p| p == s.0));
            let groups = here.chunk_by(|&a, &b| divisions[a].corps == divisions[b].corps);
            let mut groups: Vec<_> = groups
                .map(|group| {
                    let corps = divisions[group[0]]
                        .corps
                        .expect("가용 사단에는 군단이 있다");
                    (corps, group.to_vec(), Vec::new())
                })
                .collect();
            let mut need: Vec<_> = groups.iter().map(|g| g.1.len()).collect();
            // 지정한 칸의 자리는 그 군단이 먼저 받는다.
            for (p, left) in &mut seats {
                let wants = |c: ArmyId| army.pins.binary_search(&(*p, c)).is_ok();
                if let Some(g) = groups.iter().position(|g| wants(g.0)) {
                    let some = need[g].min(*left);
                    (need[g], *left) = (need[g] - some, *left - some);
                    groups[g].2.push((*p, some));
                }
            }
            let mut next = 0;
            for (rank, &(p, mut left)) in seats.iter().enumerate() {
                while left > 0 && next < groups.len() {
                    let some = need[next].min(left);
                    if some > 0 {
                        (need[next], left) = (need[next] - some, left - some);
                        groups[next].2.push((p, some));
                    }
                    next += usize::from(need[next] == 0);
                }
                // 구간은 거기에 가장 많이 세우는 군단의 것이다. 아무도 서지 않으면 지정한 군단, 그다음은 줄의 차례다.
                let stands = |g: &(ArmyId, _, Vec<Seat>)| -> usize {
                    g.2.iter().filter(|s| s.0 == p).map(|s| s.1).sum()
                };
                let most = groups.iter().map(|g| (stands(g), Reverse(g.0))).max();
                let most = most.filter(|m| m.0 > 0).map(|m| m.1.0);
                let pinned = army.pins.iter().find(|pin| pin.0 == p).map(|pin| pin.1);
                let turn = match groups.get(next.min(groups.len().saturating_sub(1))) {
                    Some(group) => group.0,
                    None => all[rank * all.len() / seats.len()],
                };
                let pinned = pinned.filter(|c| all.contains(c));
                guard.sectors.push((p, most.or(pinned).unwrap_or(turn)));
            }
            guard.parties.extend(groups.into_iter().map(|g| (g.1, g.2)));
        }
        guard
    }

    /// 적이 와 있는 동안, [`coast::Stretch::plan`]이 쓰지 않은 사단(`troops`: 사단과 지키던 칸)이 설 칸. 지키거나 가고 있는 칸을 그대로
    /// 지킨다. 비는 국경 칸만, 겹쳐 섰거나 덜 급한 해안에 선 사단 가운데 가까운 것이 메운다.
    ///
    /// 배는 몇 틱마다 움직인다. 그때마다 온 땅의 자리를 새로 나누면 먼 데서 오던 사단이 걸음을 잃고 끝내 닿지 못한다.
    fn stay(
        &mut self,
        stretch: &Stretch,
        troops: &[(usize, Option<ProvinceId>)],
        seats: &[Seat],
        shores: &[ProvinceId],
        divisions: &[Division],
    ) -> Vec<(usize, ProvinceId)> {
        let must = |p: ProvinceId| stretch.border.contains(&p) || stretch.due.contains(&p);
        let holds = |post: Option<ProvinceId>| post.filter(|&p| stretch.has(p));
        let mut posts: Vec<_> = troops.iter().map(|&(i, post)| (i, holds(post))).collect();
        // 칸마다 거기 설 사단의 수. 짝마다 사단을 모두 세면 수백과 수백과 수백을 곱한 만큼이 든다.
        let mut count = vec![0; self.map.provinces.len()];
        for p in posts.iter().filter_map(|post| post.1) {
            count[p.index()] += 1;
        }
        // 자리가 없는 사단은 모자란 칸으로, 메울 칸이 남으면 여유 있는 사단이 간다.
        let empty = |s: &&Seat| must(s.0) && s.1 > 0 && !shores.contains(&s.0);
        let holes = seats.iter().filter(empty).map(|s| (s.0, 1));
        let holes: Vec<Seat> = holes.collect();
        for (seats, spare) in [(&holes[..], true), (seats, false)] {
            let mut pairs: Vec<Pair> = Vec::new();
            for (slot, &(i, post)) in posts.iter().enumerate() {
                if post.is_some() && !spare {
                    continue;
                }
                let costs = self.costs.from(divisions[i].location);
                let to = seats.iter().enumerate();
                let to = to
                    .filter_map(|(rank, s)| Some((costs.to(s.0)?, divisions[i].id.0, rank, slot)));
                pairs.extend(to);
            }
            pairs.sort_unstable();
            let mut done = vec![false; posts.len()];
            for (_, _, rank, slot) in pairs {
                let (to, want) = seats[rank];
                let from = posts[slot].1;
                let leaves = |p: ProvinceId| !must(p) || count[p.index()] > 1;
                if !done[slot] && count[to.index()] < want && from.is_none_or(leaves) {
                    if let Some(from) = from {
                        count[from.index()] -= 1;
                    }
                    count[to.index()] += 1;
                    posts[slot].1 = Some(to);
                    done[slot] = true;
                }
            }
        }
        let posts = posts.into_iter();
        posts.filter_map(|(i, post)| Some((i, post?))).collect()
    }

    /// 해안도 지키는 전선. 저마다 [`Deployment::deal`]이 정한 자리로 보낸다.
    fn guard(
        &mut self,
        army: &Army,
        mission: &Mission,
        troops: &[usize],
        divisions: &mut [Division],
    ) -> (Option<Wait>, Sectors) {
        let guard = self.deal(army, mission, troops, divisions);
        let mut posts: Vec<_> = guard.posts;
        for (party, seats) in &guard.parties {
            posts.extend(self.man(party, seats, divisions));
        }
        for &i in troops {
            let post = posts.iter().find(|post| post.0 == i);
            self.send(
                &mut divisions[i],
                post.map(|post| (Assignment::Hold, post.1)),
            );
        }
        let cut = self.cut_off(troops, &guard.cells, divisions, |p| self.ours(p));
        let wait = if posts.is_empty() {
            Some(Wait::NoPath)
        } else {
            cut.then_some(Wait::Partial)
        };
        (wait, guard.sectors)
    }

    /// 자리마다 가까운 사단을 앉힌다: (비용, 사단 번호, 자리의 순번)의 차례다.
    fn man(
        &mut self,
        troops: &[usize],
        seats: &[Seat],
        divisions: &[Division],
    ) -> Vec<(usize, ProvinceId)> {
        let mut pairs: Vec<Pair> = Vec::new();
        for &i in troops {
            let costs = self.costs.from(divisions[i].location);
            let to = seats.iter().enumerate();
            let to = to.filter_map(|(rank, s)| Some((costs.to(s.0)?, divisions[i].id.0, rank, i)));
            pairs.extend(to);
        }
        let mut left: Vec<_> = seats.iter().map(|s| s.1).collect();
        let seated = seat_nearest(&mut pairs, &mut left, troops.len());
        let seated = seated.into_iter();
        seated.map(|(i, rank)| (i, seats[rank].0)).collect()
    }

    /// 자리를 따로 나눠 줄 사단들과 저마다 맡은 칸, 그리고 야전군의 담당 구간. 군단이면 하나이고,
    /// 야전군이면 소속 군단마다 하나다.
    pub(crate) fn parties<'a>(
        &self,
        army: &Army,
        troops: &'a [usize],
        area: &[ProvinceId],
        divisions: &[Division],
    ) -> (Vec<Party<'a>>, Sectors) {
        if !army.field {
            return (vec![(troops, area.to_vec())], Vec::new());
        }
        let groups: Vec<_> = troops
            .chunk_by(|&a, &b| divisions[a].corps == divisions[b].corps)
            .collect();
        let sectors = self.divide(army, &groups, area, divisions);
        let parties = groups.into_iter().map(|group| {
            let corps = divisions[group[0]].corps;
            let mine = sectors.iter().filter(|s| Some(s.1) == corps);
            let mut mine: Vec<_> = mine.map(|s| s.0).collect();
            mine.sort_unstable();
            (group, mine)
        });
        (parties.collect(), sectors)
    }

    /// 아군 경로와 명령 안의 목표만(`allowed`) 따라갔을 때에도 끊겨 있는 구간이 있는가. 현재 한 걸음
    /// 뒤에 있는 목표는 앞 칸을 확보하면 닿을 수 있으므로 단절이 아니다.
    fn cut_off(
        &self,
        troops: &[usize],
        area: &[ProvinceId],
        divisions: &[Division],
        allowed: impl Fn(ProvinceId) -> bool,
    ) -> bool {
        let reachable = self.reachable(troops, divisions, allowed);
        area.iter().any(|p| !reachable[p.index()])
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
        let (control, faction) = (self.control, Some(self.faction));
        // 길은 선 칸과 유닛 타입으로 정해진다. 큰 군단은 칸마다 수십 개씩 서 있으므로 한 번씩만 찾는다.
        let mut ways = BTreeMap::new();
        let mut ordered = 0;
        for &i in troops {
            let d = &divisions[i];
            // 공격하다가 조직력이 바닥났던 사단만 소속 군단의 출발 문턱을 다시 검사한다. 회복
            // 중에도 적지 앞까지는 걷는다(`Desk::route`).
            let recovering = d.assignment == Assignment::Recovering
                && d.post == Some(to)
                && d.location != to
                && !ready(self.map, self.corps_of(d), d);
            let d = &mut divisions[i];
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
            } else {
                let way = ways.entry((d.location, d.unit_type)).or_insert_with(|| {
                    let unit = self.map.unit_type(d.unit_type);
                    let ours = |p: ProvinceId| control[p.index()] == faction;
                    self.pathfinder
                        .find_direct(self.map, unit, ours, d.location, to)
                });
                let Some(path) = way else {
                    d.stop();
                    continue;
                };
                path.clone()
            };
            d.assignment = assignment;
            d.post = Some(to);
            d.walk(path);
            ordered += 1;
        }
        // 걷거나 싸우는 사단 없이, 적지 앞에서 회복을 기다리기만 하는가. 화면이 까닭으로 보인다.
        let held = |&&i: &&usize| self.held_back(&divisions[i]);
        let resting = troops.iter().filter(held).count();
        let busy =
            |&&i: &&usize| !divisions[i].path.is_empty() || divisions[i].entered_from.is_some();
        let underway = troops.iter().filter(busy).count() > resting;
        if ordered == 0 {
            Some(Wait::NoPath)
        } else if resting > 0 && !underway {
            Some(Wait::Recovering)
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
        let mut seen = vec![false; self.map.provinces.len()];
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
            for road in self.map.roads(queue[next]) {
                let q = road.to;
                if !seen[q.index()] && road.passable() && allowed(q) {
                    seen[q.index()] = true;
                    queue.push(q);
                }
            }
            next += 1;
        }
        seen
    }

    /// 목표인 적 칸으로 이미 걷고 있거나 거기서 싸우는 사단의 목표. 이런 사단은 그 칸이
    /// 임무의 대상으로 남아 있는 한 다른 곳으로 돌리지 않는다(operations.md §5.5).
    fn committed(&self, d: &Division) -> Option<ProvinceId> {
        let target = d.post?;
        let walking = d.next_province() == Some(target) && d.progress > 0;
        (d.assignment == Assignment::Occupy
            && !self.ours(target)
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
            && !self.held_back(d)
            && d.path.iter().rev().skip(1).all(|&p| self.ours(p)))
        .then_some(target)
    }

    /// 인접 순서로 줄을 세우고 가용 사단 수에 비례해 군단별 구간을 나눈다. 경계 수정은
    /// 요청한 군단이 그 칸에 닿을 수 있을 때 우선한다. 임시 재분담으로 요청을 지우지 않는다.
    ///
    /// 몫은 [`Deployment::shares`]다.
    fn divide(
        &self,
        army: &Army,
        groups: &[&[usize]],
        area: &[ProvinceId],
        divisions: &[Division],
    ) -> Sectors {
        let line = self.in_order(line_up(self.map, area), army, |_| true);
        let ours = |p: ProvinceId| self.ours(p);
        let attacking = line.iter().any(|&p| !ours(p));
        let mut best = vec![None; line.len()];
        let adjacent =
            |p: ProvinceId, paths: &[bool]| self.map.roads(p).iter().any(|e| paths[e.to.index()]);
        let accessible = |p: ProvinceId, reached: &[bool]| {
            reached[p.index()] || (!ours(p) && adjacent(p, reached))
        };
        let reached: Vec<_> = groups
            .iter()
            .map(|group| self.reachable(group, divisions, ours))
            .collect();
        let shares = self.shares(&line, groups, divisions);
        for (index, (group, reached)) in groups.iter().zip(&reached).enumerate() {
            let corps = self.corps_of(&divisions[group[0]]);
            // 군단이 갈 수 있는 곳과 그 군단의 출발 가능한 사단이 갈 수 있는 곳은
            // 다르다. 떨어진 아군 영토의 사단으로는 이쪽에서 공세를 시작할 수 없다.
            let mut prepared = Vec::new();
            let mut underway = Vec::new();
            if attacking {
                for &i in *group {
                    let d = &divisions[i];
                    if ready(self.map, corps, d) {
                        prepared.push(i);
                    } else if let Some(target) = self.continuing_attack(d) {
                        underway.push(target);
                    }
                }
                underway.sort_unstable();
            }
            let ready_paths = (attacking && prepared.len() != group.len())
                .then(|| self.reachable(&prepared, divisions, ours));
            let ready_paths = ready_paths.as_deref().unwrap_or(reached);
            for (rank, &p) in line.iter().enumerate() {
                let can_attack =
                    ours(p) || adjacent(p, ready_paths) || underway.binary_search(&p).is_ok();
                let pinned = army.pins.binary_search(&(p, corps.id)).is_ok();
                let score = (
                    !accessible(p, reached),
                    !can_attack,
                    !pinned,
                    shares[rank] != index,
                    corps.id,
                );
                if best[rank].is_none_or(|old| score < old) {
                    best[rank] = Some(score);
                }
            }
        }
        let best = best
            .into_iter()
            .map(|score| score.expect("하나 이상의 가용 군단이 있다").4);
        line.into_iter().zip(best).collect()
    }

    /// 줄 `line`을 지난 구간([`Army::line`])의 차례에 맞춘 것. 지난 구간의 칸은 `near`인 것만 본다.
    fn in_order(
        &self,
        line: Vec<ProvinceId>,
        army: &Army,
        near: impl Fn(ProvinceId) -> bool,
    ) -> Vec<ProvinceId> {
        let before = army.line.iter().copied().filter(|s| near(s.0));
        lineup::in_order(self.map, line, &before.collect::<Vec<_>>(), &army.pins)
    }

    /// 우리 칸으로만 이어진 땅으로 가른 [`lands`].
    fn lands(&self, troops: &[usize], divisions: &[Division]) -> Option<Vec<usize>> {
        lands(self.map, |p| self.ours(p), troops, divisions)
    }

    /// 줄의 칸마다 어느 군단(`groups`의 순번)의 몫인가. 닿는 군단이 같은 칸끼리 모아, 줄의 차례대로 그 군단들의 사단 수에
    /// 비례해 나눈다. 떨어진 땅이나 적지 안에 갇힌 아군 땅의 둘레까지 함께 세면, 몫이 모두 닿지 않는 칸인 군단이 통째로 논다.
    /// 아무도 닿지 못하는 칸은 모두가 나눈다.
    ///
    /// 조직의 사단이 떨어진 땅에 나뉘어 서 있으면([`Deployment::lands`]) 땅마다 따로, 그 땅에 있는 사단의 수로 나눈다: 다른 땅의
    /// 사단까지 세면, 적은 쪽의 사단이 한둘 늘 때마다 구간이 뒤집힌다. 그러면 칸보다 사단이 많지 않은 땅에서는 어느 군단도 제
    /// 사단보다 적은 칸을 맡지 않는다.
    ///
    /// 앞 칸을 얻으면 닿는 깊은 칸은 닿는 것으로 친다: 그러지 않으면 한 칸 나아갈 때마다 몫이 바뀌어 군단이 서로의 몫으로
    /// 오간다.
    fn shares(
        &self,
        line: &[ProvinceId],
        groups: &[&[usize]],
        divisions: &[Division],
    ) -> Vec<usize> {
        let mut open: Vec<bool> = self
            .control
            .iter()
            .map(|&c| c == Some(self.faction))
            .collect();
        line.iter().for_each(|p| open[p.index()] = true);
        // 칸마다 그것이 든 땅. 맡은 칸이 있는 땅만 센다.
        let mut land: Vec<Option<usize>> = vec![None; open.len()];
        // 땅마다 맡은 칸의 줄에서의 순번.
        let mut cells: Vec<Vec<usize>> = Vec::new();
        for (rank, &start) in line.iter().enumerate() {
            if let Some(known) = land[start.index()] {
                cells[known].push(rank);
                continue;
            }
            let new = cells.len();
            cells.push(vec![rank]);
            land[start.index()] = Some(new);
            let mut queue = vec![start];
            while let Some(here) = queue.pop() {
                for road in self.map.roads(here) {
                    let to = road.to.index();
                    if road.passable() && open[to] && land[to].is_none() {
                        land[to] = Some(new);
                        queue.push(road.to);
                    }
                }
            }
        }
        let mut troops = vec![vec![0; groups.len()]; cells.len()];
        for (g, group) in groups.iter().enumerate() {
            for &i in *group {
                let at = divisions[i].location;
                if let Some(here) = land[at.index()] {
                    troops[here][g] += 1;
                    continue;
                }
                // 적의 칸에서 싸우는 중이면 그 이웃의 땅 모두에 닿는다.
                let beside = self.map.roads(at).iter().filter(|road| road.passable());
                let mut beside: Vec<_> = beside.filter_map(|r| land[r.to.index()]).collect();
                beside.sort_unstable();
                beside.dedup();
                beside.into_iter().for_each(|there| troops[there][g] += 1);
            }
        }
        let mut shares = vec![0; line.len()];
        let mut divide = |ranks: &[usize], troops: &[usize]| {
            let total: usize = troops.iter().sum();
            let mut first = 0;
            for (g, n) in troops.iter().enumerate() {
                let start = first * ranks.len() / total;
                first += n;
                for &rank in &ranks[start..first * ranks.len() / total] {
                    shares[rank] = g;
                }
            }
        };
        let apart = self.lands(&groups.concat(), divisions).is_some();
        // 함께 나눌 칸들: (아무도 닿지 못하는가, 군단마다의 몫, 칸의 순번).
        let mut parts: Vec<(bool, Vec<usize>, Vec<usize>)> = Vec::new();
        for (ranks, mut troops) in cells.into_iter().zip(troops) {
            let nobody = troops.iter().all(|&n| n == 0);
            if nobody || !apart {
                for (n, group) in troops.iter_mut().zip(groups) {
                    *n = if nobody || *n > 0 { group.len() } else { 0 };
                }
            }
            let same = parts.iter_mut().find(|p| p.0 == nobody && p.1 == troops);
            match same.filter(|_| nobody || !apart) {
                Some(part) => part.2.extend(ranks),
                None => parts.push((nobody, troops, ranks)),
            }
        }
        for (_, troops, mut ranks) in parts {
            ranks.sort_unstable();
            divide(&ranks, &troops);
        }
        shares
    }

    /// 아군 방어 후보와 지금 진입할 수 있는 적지 후보를 나눈다. 접경지를 지킬 수 있는
    /// 사단은 후방 안쪽까지 분산시키지 않는다.
    fn positions(&self, area: &[ProvinceId], defended: Option<&[bool]>) -> Positions {
        let mut posts = Positions::default();
        let mut rear = Vec::new();
        let mut undefended = Vec::new();
        let ours = |p: ProvinceId| self.ours(p);
        for &p in area {
            let mut neighbors = self.map.roads(p).iter();
            if ours(p) {
                if neighbors.any(|e| self.map.passable(e.to) && !ours(e.to)) {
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
        posts.hold = line_up(self.map, &posts.hold);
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
        let positions = self.positions(area, defended);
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
            self.attack_limit(divisions, troops, positions.border)
        };
        let seating = Seating {
            map: self.map,
            lands: self.lands(troops, divisions),
        };
        let attackers = committed
            + seating.distribute(
                &mut self.pairs.action,
                &positions.attack,
                Assignment::Occupy,
                &mut posts,
                limit.saturating_sub(committed),
                &taken,
            );
        let guards = seating.distribute(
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
    fn attack_limit(&self, divisions: &[Division], troops: &[usize], guards: usize) -> usize {
        let n = troops.len();
        match self.corps_of(&divisions[troops[0]]).stance {
            Stance::Cautious if n <= guards => {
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
            Stance::Cautious => n - guards,
            Stance::Balanced => n.div_ceil(2),
            Stance::Aggressive => n,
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
        // 적지의 자리마다 들어가는 곳을 한 번만 찾아 둔다.
        let ways: Vec<Vec<Entry>> = positions
            .attack
            .iter()
            .map(|&p| entries(self.map, p).collect())
            .collect();
        let mut reachable = false;
        for (slot, &i) in troops.iter().enumerate() {
            if posts[slot].is_some() {
                continue;
            }
            let d = &divisions[i];
            let ready = ready(self.map, self.corps_of(d), d);
            let underway = self.continuing_attack(d);
            let costs = self.costs.from(d.location);
            let held = self.pairs.hold.len();
            for (rank, &p) in positions.hold.iter().enumerate() {
                if rank == positions.border && self.pairs.hold.len() > held {
                    break;
                }
                if let Some(cost) = costs.to(p) {
                    self.pairs.hold.push((cost, d.id.0, rank, slot));
                }
            }
            let attacks = self.pairs.action.len();
            for (rank, (&p, ways)) in positions.attack.iter().zip(&ways).enumerate() {
                if rank == positions.defended && self.pairs.action.len() > attacks {
                    break;
                }
                let cost = if d.entered_from.is_some() {
                    // 물러나던 사단이 다시 맡을 수 있는 공격은 지금 싸우는 칸뿐이다.
                    (p == d.location).then_some(0)
                } else {
                    costs.through(ways)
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

    fn held_back(&self, d: &Division) -> bool {
        desk::held_back(self.map, self.control, self.faction, d)
    }

    /// 같은 구간을 계속 갈 때에는 진행도를 유지한다.
    fn send(&mut self, division: &mut Division, post: Option<Post>) {
        let Some((assignment, to)) = post else {
            division.stop();
            return;
        };
        let (control, faction) = (self.control, Some(self.faction));
        let ours = |p: ProvinceId| control[p.index()] == faction;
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
            let costs = self.costs.from(division.location);
            costs
                .path(self.map, to)
                .expect("같은 통제권과 이동 조건으로 비용을 계산한 자리다")
        };
        division.assignment = assignment;
        division.post = Some(to);
        division.walk(path);
    }
}

/// 떨어진 땅에 나뉘어 선 사단들이면 사단마다 선 땅의 번호. 모두 한 땅에 서 있으면 `None`이다.
///
/// 땅은 `open`인 칸으로만 걸어서 이어진 것이다. 우리 칸으로 가를 때 적의 칸에서 싸우는 사단은 선 땅이 없으므로 나뉘었는지를 따질 때 세지
/// 않고, 번호는 이웃한 우리 땅의 것을 준다. 그런 땅도 없으면 저 혼자다.
pub(crate) fn lands(
    map: &Map,
    open: impl Fn(ProvinceId) -> bool,
    troops: &[usize],
    divisions: &[Division],
) -> Option<Vec<usize>> {
    let mut land: Vec<Option<usize>> = vec![None; map.provinces.len()];
    let standing = troops.iter().map(|&i| divisions[i].location);
    let mut count = 0;
    for start in standing.filter(|&p| open(p)) {
        if land[start.index()].is_some() {
            continue;
        }
        land[start.index()] = Some(count);
        let mut queue = vec![start];
        while let Some(here) = queue.pop() {
            for road in map.roads(here) {
                let to = road.to;
                if road.passable() && open(to) && land[to.index()].is_none() {
                    land[to.index()] = Some(count);
                    queue.push(to);
                }
            }
        }
        count += 1;
    }
    let home = |(slot, &i): (usize, &usize)| {
        let at = divisions[i].location;
        let mut beside = map.roads(at).iter().filter(|road| road.passable());
        let beside = || beside.find_map(|road| land[road.to.index()]);
        land[at.index()].or_else(beside).unwrap_or(count + slot)
    };
    (count > 1).then(|| troops.iter().enumerate().map(home).collect())
}

/// 칸의 집합을 이웃을 따라 줄 세운다([`sim::line_up`]).
pub(crate) fn line_up(map: &Map, members: &[ProvinceId]) -> Vec<ProvinceId> {
    let indices: Vec<usize> = members.iter().map(|p| p.index()).collect();
    sim::line_up(&indices, |p| {
        let roads = map.roads(ProvinceId::from_index(p));
        roads.iter().map(|road| road.to.index())
    })
    .into_iter()
    .map(ProvinceId::from_index)
    .collect()
}

/// 사단들에게 자리를 나눠 주는 데 쓰는 것.
struct Seating<'a> {
    map: &'a Map,
    /// 떨어진 땅에 나뉘어 선 사단들이면 사단마다의 땅([`Deployment::lands`]).
    lands: Option<Vec<usize>>,
}

impl Seating<'_> {
    /// 도달 가능한 후보에 정원을 고루 나눈 뒤 (비용, 사단 번호, 후보 순번) 순으로 짝짓는다. 사단이 떨어진 땅에 나뉘어 있으면
    /// ([`Seating::lands`]) 정원을 땅마다 따로 나눈다: 함께 나누면 사단이 많은 땅 때문에 칸마다의
    /// 정원이 커져, 적은 땅의 사단이 가까운 칸에 모두 앉고 먼 칸이 빈다.
    /// 아군 땅이 여럿으로 나뉘어 정원을 다 채울 수 없으면 남은 사단은 가장 가까운 곳에 보낸다.
    /// `taken`은 후보마다 이미 가 있는 사단의 수다. 그만큼을 정원에서 뺀다.
    fn distribute(
        &self,
        pairs: &mut Vec<Pair>,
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
        let all = free.into_iter().filter(|&x| x).count();
        let total = all.min(limit);
        if total == 0 {
            return 0;
        }
        let ranks: Vec<_> = (0..line.len()).filter(|&rank| reachable[rank]).collect();
        let present = |ranks: &[usize]| -> usize { ranks.iter().map(|&rank| taken[rank]).sum() };
        // 다 보내지 않을 때는 나누지 않는다. 가까운 사단부터 나가므로 땅마다 몇이 나갈지 모른다.
        let mut quota = match self.lands.as_deref().filter(|_| total == all) {
            None => quotas(self.map, line, &ranks, total + present(&ranks), assignment),
            Some(lands) => {
                let mut quota = vec![0; line.len()];
                for (ranks, troops) in pieces(lands, pairs, posts, &ranks) {
                    let here = quotas(self.map, line, &ranks, troops + present(&ranks), assignment);
                    ranks.iter().for_each(|&rank| quota[rank] = here[rank]);
                }
                quota
            }
        };
        for (quota, taken) in quota.iter_mut().zip(taken) {
            *quota = quota.saturating_sub(*taken);
        }
        pairs.retain(|pair| posts[pair.3].is_none());
        let mut count = 0;
        // 정원을 지켜 앉히고, 남은 사단은 정원이 없는 것처럼 앉힌다.
        for strict in [true, false] {
            if !strict {
                pairs.retain(|pair| posts[pair.3].is_none());
                quota.fill(usize::MAX);
            }
            for (slot, rank) in seat_nearest(pairs, &mut quota, total - count) {
                posts[slot] = Some((assignment, line[rank]));
                count += 1;
            }
        }
        count
    }
}

/// 가까운 짝부터 앉힌다: (비용, 사단 번호, 자리의 순번)의 차례로 보며, 아직 앉지 않은 사단과 자리가 남은(`left`) 칸의 짝이면
/// 앉힌다. 앉힌 차례대로 (사단의 순번, 자리의 순번)을 `limit`까지 돌려준다. `pairs`에서 한 사단의 짝은 붙어 있어야 하고, 그
/// 안의 차례는 바뀐다.
///
/// 짝을 모두 정렬해 훑는 것과 답이 같다. 짝은 수만이고 앉는 것은 사단마다 한 번이라, 사단마다 갈 수 있는 가장 가까운 짝 하나만
/// 줄에 세운다. 자리는 줄기만 하므로, 줄의 맨 앞의 짝에 자리가 있으면 그것이 남은 것 가운데 가장 가깝다. 자리가 찼으면 그
/// 사단의 다음 짝으로 바꿔 다시 세운다.
fn seat_nearest(pairs: &mut [Pair], left: &mut [usize], limit: usize) -> Vec<(usize, usize)> {
    // 사단마다 아직 보지 않은 짝. 다시 세울 때 비로소 정렬한다: 대부분은 첫 자리에 앉는다.
    let mut rows: Vec<(bool, &mut [Pair])> = pairs
        .chunk_by_mut(|a, b| a.3 == b.3)
        .map(|row| (false, row))
        .collect();
    let first = |(at, row): (usize, &(bool, &mut [Pair]))| {
        let open = row.1.iter().filter(|pair| left[pair.2] > 0);
        open.min().map(|&pair| Reverse((pair, at)))
    };
    // `BinaryHeap`은 가장 큰 것을 먼저 꺼내므로 뒤집어 가장 가까운 것을 먼저 꺼낸다.
    let mut queue: BinaryHeap<_> = rows.iter().enumerate().filter_map(first).collect();
    let mut seated = Vec::new();
    while seated.len() < limit
        && let Some(Reverse(((_, _, rank, slot), at))) = queue.pop()
    {
        if left[rank] > 0 {
            left[rank] -= 1;
            seated.push((slot, rank));
            continue;
        }
        let (sorted, row) = &mut rows[at];
        if !*sorted {
            row.sort_unstable();
            *sorted = true;
        }
        // 찬 자리는 다시 나지 않으므로 지나간 짝은 버린다.
        let next = row.iter().position(|pair| left[pair.2] > 0);
        let next = next.unwrap_or(row.len());
        *row = &mut core::mem::take(row)[next..];
        queue.extend(row.first().map(|&pair| Reverse((pair, at))));
    }
    seated
}

/// 갈 수 있는 후보(`ranks`)를 닿는 사단이 선 땅끼리 나눈 것과, 자리가 없는 그 사단의 수. 두 땅에서 모두 닿는 적의 칸이 있으면
/// 그 둘은 한 묶음이다. 짝마다 묶지 않는다: 하던 공격을 잇는 사단은 제 목표하고만 짝이 되어, 같은 땅에서도 떨어져 나간다.
fn pieces(
    lands: &[usize],
    pairs: &[Pair],
    posts: &[Option<Post>],
    ranks: &[usize],
) -> Vec<(Vec<usize>, usize)> {
    let mut piece: Vec<usize> = (0..ranks.last().map_or(0, |last| last + 1)).collect();
    // 땅마다 처음 본 후보. 같은 땅에서 닿는 다른 후보는 그것과 한 묶음이다.
    let mut first: BTreeMap<usize, usize> = BTreeMap::new();
    let mut free = vec![false; posts.len()];
    for &(_, _, rank, slot) in pairs.iter().filter(|pair| posts[pair.3].is_none()) {
        free[slot] = true;
        let &mut known = first.entry(lands[slot]).or_insert(rank);
        let (a, b) = (piece[known], piece[rank]);
        if a != b {
            for of in &mut piece {
                if *of == a.max(b) {
                    *of = a.min(b);
                }
            }
        }
    }
    let roots = ranks.iter().copied().filter(|&rank| piece[rank] == rank);
    roots
        .map(|root| {
            let of = ranks.iter().copied().filter(|&rank| piece[rank] == root);
            let here = |land: &usize| piece[first[land]] == root;
            let troops = lands
                .iter()
                .zip(&free)
                .filter(|(land, free)| **free && here(land));
            (of.collect(), troops.count())
        })
        .collect()
}

/// 지킬 사단 `n`을 줄의 칸마다 나눈 수.
pub(crate) fn spread(map: &Map, line: &[ProvinceId], n: usize) -> Vec<usize> {
    let ranks: Vec<_> = (0..line.len()).collect();
    quotas(map, line, &ranks, n, Assignment::Hold)
}

/// 전선이 갈라졌을 때 긴 구간에만 사단이 몰리지 않게 구간마다 한 자리를 먼저 배정한다.
/// 나머지는 각 구간의 빈 칸 수에 비례해 나누고, 구간 안에서는 기존대로 균등하게 놓는다.
fn quotas(
    map: &Map,
    line: &[ProvinceId],
    ranks: &[usize],
    total: usize,
    assignment: Assignment,
) -> Vec<usize> {
    let mut boundaries = vec![0];
    if assignment == Assignment::Hold && total < ranks.len() {
        // line_up의 깊이 우선 순서에서는 앞서 나온 이웃이 없는 칸이 구간의 시작이다.
        let mut seen = vec![false; map.provinces.len()];
        for (j, &rank) in ranks.iter().enumerate() {
            let p = line[rank];
            if j != 0 && !map.roads(p).iter().any(|e| seen[e.to.index()]) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use sim::SplitMix64;

    /// 짝을 모두 정렬해 차례대로 훑는다. [`seat_nearest`]가 지켜야 하는 답이다.
    fn sorted(pairs: &[Pair], left: &mut [usize], limit: usize) -> Vec<(usize, usize)> {
        let mut pairs = pairs.to_vec();
        pairs.sort_unstable();
        let mut seated: Vec<(usize, usize)> = Vec::new();
        for (_, _, rank, slot) in pairs {
            if seated.len() < limit && left[rank] > 0 && seated.iter().all(|s| s.0 != slot) {
                left[rank] -= 1;
                seated.push((slot, rank));
            }
        }
        seated
    }

    #[test]
    fn seating_one_pair_at_a_time_is_the_same_as_sorting_them_all() {
        for seed in 0..300 {
            let mut dice = SplitMix64::new(seed);
            let mut roll = |n: usize| usize::try_from(dice.below(n.try_into().unwrap())).unwrap();
            let (troops, seats) = (1 + roll(20), 1 + roll(12));
            let mut pairs: Vec<Pair> = Vec::new();
            for slot in 0..troops {
                // 비용이 같은 짝이 많고, 닿지 못하는 자리도 있다. 사단 번호의 차례는 순번의 차례와 다르다.
                let id = u32::try_from((slot * 7) % 23).unwrap();
                for rank in 0..seats {
                    if roll(5) > 0 {
                        pairs.push((i64::try_from(roll(6)).unwrap(), id, rank, slot));
                    }
                }
            }
            let mut left: Vec<_> = (0..seats).map(|_| roll(4)).collect();
            let limit = roll(troops + 2);
            let mut expected_left = left.clone();
            let expected = sorted(&pairs, &mut expected_left, limit);
            let seated = seat_nearest(&mut pairs, &mut left, limit);
            assert_eq!(seated, expected, "시드 {seed}");
            assert_eq!(left, expected_left, "시드 {seed}");
        }
    }
}
