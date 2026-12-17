//! 작전의 대상 지정과 추적.
//!
//! 클릭한 칸은 최초 탐색에만 쓴다. 실행 중이든 중지·예약 중이든 통제권이 바뀔 때마다
//! 직전 담당 구간 전체에서 다시 탐색해야 분리된 모든 구간과 일시적인 포위 해제를 놓치지 않는다.

use alloc::vec;
use alloc::vec::Vec;

use sim::{FactionId, ProvinceId};

use crate::map::Map;

/// 섬멸을 지정할 때 플레이어가 본 임무의 유형.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DestroyKind {
    /// 아군 영토에 접한 포위 지역 소탕.
    Sweep,
    /// 적군 포위 지역 섬멸.
    Pocket,
    /// 적군 본토 섬멸.
    Mainland,
}

/// 플레이어가 지정한 작전. 지정한 시점의 통제권으로 [임무](Mission)를 정한다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Task {
    /// 적과 접경한 아군 칸 한 곳에서 전선을 선택한다.
    Front(ProvinceId),
    /// 점령하고 계속 유지할 칸들. 서로 떨어져 있어도 된다.
    Occupy(Vec<ProvinceId>),
    /// 클릭 당시의 유형과 영역이 실제 등록 시점에도 일치해야 한다.
    Destroy {
        /// 클릭한 프로빈스.
        point: ProvinceId,
        /// 미리 본 섬멸 유형.
        kind: DestroyKind,
        /// 미리 본 담당 영토와 목표 집합의 해시.
        area_hash: u64,
    },
}

impl Task {
    /// 현재 전황에서 섬멸 명령을 만든다. 등록할 때 같은 계산으로 의도를 검증한다.
    pub fn destroy(
        map: &Map,
        control: &[Option<FactionId>],
        faction: FactionId,
        point: ProvinceId,
    ) -> Option<Self> {
        let ground = Ground::checked(map, control, faction)?;
        let (task, _) = ground.destroy(point)?;
        Some(task)
    }
}

// 웹 미리보기와 같은 FNV-1a 64. 두 집합 각각 길이와 오름차순 번호를 u32 LE로 쓴다.
fn area_hash(territory: &[ProvinceId], targets: &[ProvinceId]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for cells in [territory, targets] {
        let count = u32::try_from(cells.len()).expect("프로빈스 개수는 u32에 들어간다");
        for word in core::iter::once(count).chain(cells.iter().map(|p| p.0)) {
            for byte in word.to_le_bytes() {
                hash = (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
            }
        }
    }
    hash
}

/// 실제 전황을 따라 갱신한 임무. 모든 집합은 번호 순이고 중복이 없다.
/// 적지 섬멸은 점령한 칸에 후퇴 중인 적이 남아 있으면 그 칸도 완료 판정에 포함한다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mission {
    /// 담당하는 모든 적대 경계선. 각 쌍은 (아군 칸, 적군 칸)이다.
    Front(Vec<(ProvinceId, ProvinceId)>),
    /// 지정한 영역. 통제권이 바뀌어도 유지한다.
    Occupy(Vec<ProvinceId>),
    /// 아군 영토 주변의 포위 지역을 계속 소탕한다.
    Sweep {
        /// 추적 중인 아군 영토. 분리된 구간을 모두 포함한다.
        territory: Vec<ProvinceId>,
        /// 그 영토에 접한 포위 지역들.
        targets: Vec<ProvinceId>,
    },
    /// 지정 당시 포위된 적 영토 중 아직 남아 있는 구간과 그에 연결된 적 영토.
    Pocket(Vec<ProvinceId>),
    /// 지정 당시 본토였던 적 영토를 수도의 점령 여부와 관계없이 추적한다.
    Mainland(Vec<ProvinceId>),
    /// 추적하던 포위 지역이 적 수도와 연결되어 실패했다. 다시 포위해도 되살리지 않는다.
    Breached,
}

impl Mission {
    /// 목표를 모두 확보한 뒤에도 계속 수행하는 임무인가.
    pub fn persistent(&self) -> bool {
        matches!(self, Self::Occupy(_) | Self::Sweep { .. })
    }

    /// 더 추적할 대상이 없는가. 담당 아군 영토를 모두 잃은 소탕은 호출자가 취소한다.
    /// 포위 해제는 정상 완료가 아니므로 [실패](Self::Breached)로 따로 처리한다.
    pub fn finished(&self) -> bool {
        match self {
            Self::Front(edges) => edges.is_empty(),
            Self::Sweep { territory, .. } => territory.is_empty(),
            Self::Pocket(area) | Self::Mainland(area) => area.is_empty(),
            Self::Occupy(_) | Self::Breached => false,
        }
    }

    /// 점령·유지 또는 섬멸할 칸들. 전선은 담당 경계선으로 방어 위치를 구한다.
    pub fn targets(&self) -> &[ProvinceId] {
        match self {
            Self::Occupy(area) | Self::Pocket(area) | Self::Mainland(area) => area,
            Self::Sweep { targets, .. } => targets,
            Self::Front(_) | Self::Breached => &[],
        }
    }
}

/// 현재 전황에서 임무를 지정한다. 위치가 유효하지 않거나 섬멸 유형·영역이 바뀌면 `None`이다.
pub fn designate(
    map: &Map,
    control: &[Option<FactionId>],
    faction: FactionId,
    task: &Task,
) -> Option<Mission> {
    let ground = Ground::checked(map, control, faction)?;
    match task {
        Task::Front(p) if ground.valid(*p) => {
            let edges = ground.front([*p]);
            (!edges.is_empty()).then_some(Mission::Front(edges))
        }
        // 지도의 칸 수보다 길면 같은 칸을 되풀이해 적은 것이다.
        Task::Occupy(area)
            if (1..=control.len()).contains(&area.len())
                && area.iter().all(|&p| ground.valid(p)) =>
        {
            let mut area = area.clone();
            area.sort_unstable();
            area.dedup();
            Some(Mission::Occupy(area))
        }
        Task::Destroy { point, .. } => {
            let (current, mission) = ground.destroy(*point)?;
            (current == *task).then_some(mission)
        }
        _ => None,
    }
}

/// 통제권 변경 직전과 직후의 전황으로 임무를 갱신한다. 끝났거나 실패한 임무는 그대로 둔다.
///
/// 여러 번의 점령이 같은 틱에 일어나도 각각 순서대로 반영해야 한다. 포위가 풀렸다가
/// 같은 틱에 다시 닫힌 경우에도 포위 지역 섬멸은 실패하기 때문이다.
pub fn update(
    map: &Map,
    before: &[Option<FactionId>],
    after: &[Option<FactionId>],
    faction: FactionId,
    mission: &mut Mission,
    enemies: &[Enemy],
) {
    if mission.finished() {
        return;
    }
    let ground = Ground {
        map,
        control: after,
        faction,
    };
    let pocket = matches!(mission, Mission::Pocket(_));
    match mission {
        Mission::Front(edges) => *edges = ground.follow_front(before, edges),
        Mission::Occupy(_) | Mission::Breached => {}
        Mission::Sweep { territory, .. } => *mission = ground.sweep(territory),
        Mission::Pocket(old) | Mission::Mainland(old) => {
            // 이미 점령한 칸의 후퇴 병력은 완료 조건으로만 본다. 인접한 별개 적지로
            // 추적을 넓히거나 우리 수도를 포위 해제로 잘못 판정해서는 안 된다.
            let mut remaining = ground.flood(
                old.iter()
                    .copied()
                    .filter(|p| before[p.index()] != Some(faction)),
                |p| !ground.ours(p),
            );
            if pocket && ground.has_capital(&remaining) {
                *mission = Mission::Breached;
                return;
            }
            let land = remaining.len();
            for d in enemies {
                if d.retreating && ground.ours(d.location) && old.binary_search(&d.location).is_ok()
                {
                    remaining.push(d.location);
                }
            }
            if remaining.len() != land {
                remaining.sort_unstable();
                remaining.dedup();
            }
            *old = remaining;
        }
    }
}

/// 시야 안의 적 사단 하나.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Enemy {
    /// 있는 칸.
    pub location: ProvinceId,
    /// 후퇴하고 있는가.
    pub retreating: bool,
}

/// 한 진영에서 본 현재 전황. 통행 가능한 칸 중 아군이 아닌 칸은 무주지도 적지로 본다.
struct Ground<'a> {
    map: &'a Map,
    control: &'a [Option<FactionId>],
    faction: FactionId,
}

impl<'a> Ground<'a> {
    fn checked(map: &'a Map, control: &'a [Option<FactionId>], faction: FactionId) -> Option<Self> {
        if control.len() != map.provinces.len()
            || faction.index() >= map.capitals.len()
            || control
                .iter()
                .flatten()
                .any(|f| f.index() >= map.capitals.len())
        {
            return None;
        }
        Some(Self {
            map,
            control,
            faction,
        })
    }

    fn valid(&self, p: ProvinceId) -> bool {
        p.index() < self.control.len() && self.map.passable(p)
    }

    fn ours(&self, p: ProvinceId) -> bool {
        self.control[p.index()] == Some(self.faction)
    }

    fn neighbors(&self, p: ProvinceId) -> impl Iterator<Item = ProvinceId> + '_ {
        self.map
            .roads(p)
            .iter()
            .map(|road| road.to)
            .filter(|&q| self.map.passable(q))
    }

    fn front(&self, seeds: impl IntoIterator<Item = ProvinceId>) -> Vec<(ProvinceId, ProvinceId)> {
        // 아군 접경 칸끼리만 연결한다. 적군 쪽 끝이 같아도 그 너머로 건너가지 않는다.
        let border = self.flood(seeds, |p| {
            self.ours(p) && self.neighbors(p).any(|q| !self.ours(q))
        });
        // 접경 칸과 각 칸의 이웃이 모두 번호 순이므로 쌍도 순서대로 나온다.
        border
            .into_iter()
            .flat_map(|p| {
                self.neighbors(p)
                    .filter(|&q| !self.ours(q))
                    .map(move |q| (p, q))
            })
            .collect()
    }

    fn follow_front(
        &self,
        before: &[Option<FactionId>],
        edges: &[(ProvinceId, ProvinceId)],
    ) -> Vec<(ProvinceId, ProvinceId)> {
        // 남아 있는 접경 칸, 전진해서 얻은 칸, 후퇴하며 잃은 칸의 아군 이웃에서부터
        // 연결된 전선을 전부 맡는다. 다른 전선으로 건너가는 길에 내륙이나 적지를 쓰지 않는다.
        let was_ours = |p: ProvinceId| before[p.index()] == Some(self.faction);
        let mut seeds: Vec<_> = edges.iter().map(|&(p, _)| p).collect();
        if edges.iter().any(|&(_, q)| self.ours(q)) {
            let gained = self.flood(edges.iter().map(|&(_, q)| q), |p| {
                !was_ours(p) && self.ours(p)
            });
            seeds.extend(gained);
        }
        if edges.iter().any(|&(p, _)| !self.ours(p)) {
            let lost = self.flood(edges.iter().map(|&(p, _)| p), |p| {
                was_ours(p) && !self.ours(p)
            });
            seeds.extend(lost.into_iter().flat_map(|p| self.neighbors(p)));
        }
        self.front(seeds)
    }

    // 유형과 목표는 항상 실제 통제권에서 구한다. 등록 이후에는 update가 추적을 맡는다.
    fn destroy(&self, point: ProvinceId) -> Option<(Task, Mission)> {
        if !self.valid(point) {
            return None;
        }
        let (kind, mission) = if self.ours(point) {
            (DestroyKind::Sweep, self.sweep(&[point]))
        } else {
            let area = self.flood([point], |p| !self.ours(p));
            if self.has_capital(&area) {
                (DestroyKind::Mainland, Mission::Mainland(area))
            } else {
                (DestroyKind::Pocket, Mission::Pocket(area))
            }
        };
        let territory = match &mission {
            Mission::Sweep { territory, .. } => territory.as_slice(),
            _ => &[],
        };
        let task = Task::Destroy {
            point,
            kind,
            area_hash: area_hash(territory, mission.targets()),
        };
        Some((task, mission))
    }

    // 자기 진영이 직접 통제하는 수도만 유효하다. 다른 적 진영이 점령한 수도도 제외한다.
    fn has_capital(&self, enemy: &[ProvinceId]) -> bool {
        enemy.iter().any(|&p| {
            self.control[p.index()].is_some_and(|owner| self.map.capital(owner) == Some(p))
        })
    }

    fn sweep(&self, previous: &[ProvinceId]) -> Mission {
        let territory = self.flood(previous.iter().copied(), |p| self.ours(p));
        let mut targets = Vec::new();
        let mut seen = vec![false; self.control.len()];
        for q in territory.iter().flat_map(|&p| self.neighbors(p)) {
            if seen[q.index()] || self.ours(q) {
                continue;
            }
            // 맞닿은 적지마다 한 번만 탐색한다. 본토도 방문 표시는 남겨 중복 탐색을 막는다.
            let start = targets.len();
            self.fill([q], |p| !self.ours(p), &mut seen, &mut targets);
            if self.has_capital(&targets[start..]) {
                targets.truncate(start);
            }
        }
        targets.sort_unstable();
        Mission::Sweep { territory, targets }
    }

    /// 시작점 중 조건을 만족하는 모든 칸에서 시작해 같은 조건의 이웃으로 넓힌다.
    fn flood(
        &self,
        seeds: impl IntoIterator<Item = ProvinceId>,
        include: impl Fn(ProvinceId) -> bool,
    ) -> Vec<ProvinceId> {
        let mut area = Vec::new();
        let mut seen = vec![false; self.control.len()];
        self.fill(seeds, include, &mut seen, &mut area);
        area.sort_unstable();
        area
    }

    /// 결과 벡터의 새로 추가된 부분을 탐색 큐로도 쓴다.
    fn fill(
        &self,
        seeds: impl IntoIterator<Item = ProvinceId>,
        include: impl Fn(ProvinceId) -> bool,
        seen: &mut [bool],
        area: &mut Vec<ProvinceId>,
    ) {
        let mut visit = |p: ProvinceId, area: &mut Vec<ProvinceId>| {
            if !seen[p.index()] {
                seen[p.index()] = true;
                if include(p) {
                    area.push(p);
                }
            }
        };
        let mut cursor = area.len();
        for p in seeds {
            visit(p, area);
        }
        while cursor < area.len() {
            for p in self.neighbors(area[cursor]) {
                visit(p, area);
            }
            cursor += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sim::{TerrainId, World, testkit};

    // a는 우리 진영, b와 c는 서로 다른 적 진영이다. 대문자는 수도, -는 무주지, #은 바다다.
    fn board(rows: &[&str]) -> World {
        let width = rows[0].len();
        let mut world = testkit::grid(width, rows.len(), 3, 0);
        let mut sea = testkit::plains();
        sea.passable = false;
        world.terrains.push(sea);
        for (i, cell) in rows.iter().flat_map(|row| row.bytes()).enumerate() {
            world.initial_control[i] = match cell {
                b'-' => None,
                b'#' => {
                    world.provinces[i].terrain = TerrainId(1);
                    None
                }
                _ => {
                    let f = usize::from(cell.to_ascii_lowercase() - b'a');
                    if cell.is_ascii_uppercase() {
                        world.factions[f].capital = Some(ProvinceId::from_index(i));
                    }
                    Some(FactionId::from_index(f))
                }
            };
        }
        world
    }

    fn start(world: &World, task: Task) -> Option<Mission> {
        designate(
            &Map::of(world),
            &world.initial_control,
            FactionId::from_index(0),
            &task,
        )
    }

    fn destroy(world: &World, point: u32) -> Task {
        Task::destroy(
            &Map::of(world),
            &world.initial_control,
            FactionId::from_index(0),
            ProvinceId(point),
        )
        .expect("valid destruction target")
    }

    fn capture(world: &mut World, mission: &mut Mission, p: usize, owner: usize) {
        let before = world.initial_control.clone();
        world.initial_control[p] = Some(FactionId::from_index(owner));
        update(
            &Map::of(world),
            &before,
            &world.initial_control,
            FactionId::from_index(0),
            mission,
            &[],
        );
    }

    fn area(ids: &[u32]) -> Vec<ProvinceId> {
        ids.iter().copied().map(ProvinceId).collect()
    }

    fn front(edges: &[(u32, u32)]) -> Mission {
        Mission::Front(
            edges
                .iter()
                .map(|&(p, q)| (ProvinceId(p), ProvinceId(q)))
                .collect(),
        )
    }

    fn sweep(ours: &[u32], pockets: &[u32]) -> Mission {
        Mission::Sweep {
            territory: area(ours),
            targets: area(pockets),
        }
    }

    #[test]
    fn invalid_clicks_and_areas_are_rejected() {
        let world = board(&["aab#"]);
        for task in [
            Task::Front(ProvinceId(0)), // 후방
            Task::Front(ProvinceId(2)), // 적군
            Task::Front(ProvinceId(3)),
            Task::Front(ProvinceId(u32::MAX)),
            Task::Occupy(vec![]),
            Task::Occupy(area(&[0, 3])),
            Task::Occupy(area(&[0, u32::MAX])),
            Task::Occupy(vec![ProvinceId(1); 99]), // 같은 칸을 되풀이해 적은 것
        ] {
            assert_eq!(start(&world, task), None);
        }
        for point in [ProvinceId(3), ProvinceId(u32::MAX)] {
            assert_eq!(
                Task::destroy(
                    &Map::of(&world),
                    &world.initial_control,
                    FactionId::from_index(0),
                    point
                ),
                None
            );
            let task = Task::Destroy {
                point,
                kind: DestroyKind::Pocket,
                area_hash: 0,
            };
            assert_eq!(start(&world, task), None);
        }
        let task = destroy(&world, 1);
        let invalid = [Some(FactionId::from_index(3)); 4];
        assert_eq!(
            designate(&Map::of(&world), &invalid, FactionId::from_index(0), &task),
            None
        );
        assert_eq!(
            designate(&Map::of(&world), &[], FactionId::from_index(0), &task),
            None
        );
        assert_eq!(
            designate(
                &Map::of(&world),
                &world.initial_control,
                FactionId::from_index(3),
                &task
            ),
            None
        );
    }

    #[test]
    fn occupation_keeps_disconnected_mixed_area_after_capture_and_loss() {
        let mut world = board(&["a-bac"]);
        let mut mission = start(&world, Task::Occupy(area(&[4, 2, 0, 2]))).unwrap();
        assert!(mission.persistent());
        assert_eq!(mission.targets(), area(&[0, 2, 4]));
        capture(&mut world, &mut mission, 2, 0);
        capture(&mut world, &mut mission, 4, 0);
        assert!(!mission.finished());
        capture(&mut world, &mut mission, 0, 1);
        assert_eq!(mission, Mission::Occupy(area(&[0, 2, 4])));
    }

    #[test]
    fn front_covers_both_sides_of_a_strip_without_crossing_a_shared_enemy() {
        let world = board(&["b-c#", "aaaa", "cb#b", "aaaa"]);
        let mission = start(&world, Task::Front(ProvinceId(5))).unwrap();
        assert_eq!(
            mission,
            front(&[(4, 0), (4, 8), (5, 1), (5, 9), (6, 2), (7, 11)])
        );
        assert!(!mission.persistent());
        assert!(mission.targets().is_empty());
    }

    #[test]
    fn front_absorbs_the_whole_merged_border_then_tracks_every_split() {
        let mut world = board(&["bbabb", "aaaaa"]);
        let mut mission = start(&world, Task::Front(ProvinceId(5))).unwrap();
        assert_eq!(mission, front(&[(5, 0), (6, 1)]));
        capture(&mut world, &mut mission, 2, 1);
        assert_eq!(mission, front(&[(5, 0), (6, 1), (7, 2), (8, 3), (9, 4)]));
        capture(&mut world, &mut mission, 2, 0);
        assert_eq!(
            mission,
            front(&[(2, 1), (2, 3), (5, 0), (6, 1), (8, 3), (9, 4)])
        );
    }

    #[test]
    fn front_follows_advances_and_retreats_then_ends_without_finding_another_border() {
        let mut world = board(&["baaaabb"]);
        let mut mission = start(&world, Task::Front(ProvinceId(4))).unwrap();
        capture(&mut world, &mut mission, 4, 1);
        assert_eq!(mission, front(&[(3, 4)]));
        capture(&mut world, &mut mission, 4, 0);
        capture(&mut world, &mut mission, 5, 0);
        assert_eq!(mission, front(&[(5, 6)]));
        capture(&mut world, &mut mission, 6, 0);
        assert!(mission.finished());
        capture(&mut world, &mut mission, 6, 1);
        assert_eq!(mission, front(&[]));
    }

    #[test]
    fn only_a_capital_held_by_its_faction_counts_across_mixed_enemy_territory() {
        let mut world = board(&["ab-cB#C"]);
        let task = destroy(&world, 2);
        assert_eq!(
            start(&world, task.clone()),
            Some(Mission::Mainland(area(&[1, 2, 3, 4])))
        );
        world.initial_control[4] = Some(FactionId::from_index(2));
        // 목표 칸이 똑같아도 유형이 바뀌면 다시 지정해야 한다.
        assert_eq!(start(&world, task), None);
        let mut mission = start(&world, destroy(&world, 2)).unwrap();
        assert_eq!(mission, Mission::Pocket(area(&[1, 2, 3, 4])));
        capture(&mut world, &mut mission, 4, 1);
        assert_eq!(mission, Mission::Breached);
    }

    #[test]
    fn area_hash_covers_all_four_bytes_of_each_province_number() {
        let territory = area(&[0, 256, 65_536]);
        let targets = area(&[65_537, u32::MAX]);
        assert_eq!(area_hash(&territory, &targets), 0x449f_0c61_8233_8d7e);
    }

    #[test]
    fn stale_destroy_clicks_cannot_switch_sides_or_change_targets() {
        for (before, after, point) in [
            ("abaB", "abbB", 1),   // 포위 해제
            ("abaB", "aaaB", 1),   // 적지에서 아군 땅으로
            ("aaaB", "abaB", 1),   // 아군 땅에서 적지로
            ("abaac", "abbac", 1), // 포위 영역 한 칸 증가
            ("abbac", "bbaac", 1), // 같은 크기의 다른 포위 영역
            ("aabB", "abbB", 2),   // 본토 확장
            ("aaB", "abB", 0),     // 소탕의 담당 아군 땅만 변경
            ("abCc", "abbc", 0),   // 소탕할 적지만 변경
        ] {
            let old = board(&[before]);
            let task = destroy(&old, point);
            let mut current = board(&[after]);
            // 수도의 위치는 유지하고 통제권만 바꾼다.
            current.factions.clone_from(&old.factions);
            assert_eq!(start(&current, task), None, "{before} -> {after}");
            assert!(start(&current, destroy(&current, point)).is_some());
        }
    }

    #[test]
    fn unrelated_captures_allow_the_same_destroy_click() {
        let mut world = board(&["abaac"]);
        let task = destroy(&world, 1);
        world.initial_control[4] = Some(FactionId::from_index(0));
        assert_eq!(start(&world, task), Some(Mission::Pocket(area(&[1]))));
    }

    #[test]
    fn a_temporary_breach_in_one_split_pocket_fails_the_entire_mission() {
        let mut world = board(&["abbbacaC"]);
        let mut mission = start(&world, destroy(&world, 2)).unwrap();
        capture(&mut world, &mut mission, 2, 0);
        assert_eq!(mission, Mission::Pocket(area(&[1, 3])));
        capture(&mut world, &mut mission, 4, 2);
        assert_eq!(mission, Mission::Pocket(area(&[1, 3, 4, 5])));
        capture(&mut world, &mut mission, 6, 2);
        capture(&mut world, &mut mission, 6, 0);
        assert_eq!(mission, Mission::Breached);
        assert!(!mission.finished());
        assert!(!mission.persistent());
        assert!(mission.targets().is_empty());
    }

    #[test]
    fn mainland_keeps_all_parts_after_capital_loss_and_expands_to_another_capital() {
        let mut world = board(&["abcBbaC"]);
        let mut mission = start(&world, destroy(&world, 3)).unwrap();
        assert_eq!(mission, Mission::Mainland(area(&[1, 2, 3, 4])));
        capture(&mut world, &mut mission, 3, 0);
        assert_eq!(mission, Mission::Mainland(area(&[1, 2, 4])));
        capture(&mut world, &mut mission, 5, 2);
        assert_eq!(mission, Mission::Mainland(area(&[1, 2, 4, 5, 6])));
    }

    #[test]
    fn enemy_missions_finish_only_when_all_territory_is_taken_and_stay_finished() {
        for row in ["abb", "abB"] {
            let mut world = board(&[row]);
            let mut mission = start(&world, destroy(&world, 1)).unwrap();
            capture(&mut world, &mut mission, 1, 0);
            assert_eq!(mission.targets(), area(&[2]));
            assert!(!mission.finished());
            capture(&mut world, &mut mission, 2, 0);
            assert!(mission.finished());
            capture(&mut world, &mut mission, 2, 1);
            assert!(mission.finished());
        }
    }

    #[test]
    fn sweep_follows_both_survivors_of_a_split_and_absorbs_new_friendly_territory() {
        let mut world = board(&["baaabac"]);
        let mut mission = start(&world, destroy(&world, 2)).unwrap();
        assert_eq!(mission, sweep(&[1, 2, 3], &[0, 4]));
        capture(&mut world, &mut mission, 2, 1);
        assert_eq!(mission, sweep(&[1, 3], &[0, 2, 4]));
        capture(&mut world, &mut mission, 4, 0);
        assert_eq!(mission, sweep(&[1, 3, 4, 5], &[0, 2, 6]));
    }

    #[test]
    fn sweep_drops_only_opened_pockets_and_resumes_after_waiting() {
        let mut world = board(&["baaabacC"]);
        let mut mission = start(&world, destroy(&world, 2)).unwrap();
        capture(&mut world, &mut mission, 5, 1);
        assert_eq!(mission.targets(), area(&[0]));
        capture(&mut world, &mut mission, 5, 0);
        assert_eq!(mission.targets(), area(&[0, 4]));
        capture(&mut world, &mut mission, 0, 0);
        capture(&mut world, &mut mission, 4, 0);
        assert!(mission.targets().is_empty());
        assert!(mission.persistent());
        assert!(!mission.finished());
        assert_eq!(start(&world, destroy(&world, 0)), Some(mission.clone()));
        capture(&mut world, &mut mission, 0, 1);
        assert_eq!(mission.targets(), area(&[0]));
    }

    #[test]
    fn sweep_ends_on_total_territory_loss_even_when_other_friendly_land_remains() {
        let mut world = board(&["babac"]);
        let mut mission = start(&world, destroy(&world, 1)).unwrap();
        capture(&mut world, &mut mission, 1, 1);
        assert!(mission.finished());
        capture(&mut world, &mut mission, 1, 0);
        assert_eq!(mission, sweep(&[], &[]));
    }
}
