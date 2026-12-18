//! 작전의 대상 지정과 추적.
//!
//! 클릭한 칸은 최초 탐색에만 쓴다. 실행 중이든 중지·예약 중이든 통제권이 바뀔 때마다
//! 직전 담당 구간 전체에서 다시 탐색해야 분리된 모든 구간과 일시적인 포위 해제를 놓치지 않는다.
//!
//! 전선과 섬멸은 누른 나라만 맡는다(operations.md §5). 주인 없는 땅은 따로 한 나라처럼 다룬다: 그 땅을
//! 누르거나 그 땅만 맞댄 칸을 누를 때만 맡는다. 나라의 **본토**는 그 나라의 땅을 이웃끼리 이은
//! 덩어리 가운데 공장 레벨의 합이 가장 큰 것이다. 공장의 자리와 레벨은 모두에게 공개다(rules.md §7).

use alloc::vec;
use alloc::vec::Vec;
use core::cell::OnceCell;

use sim::{FactionId, ProvinceId};

use crate::map::Map;

/// 플레이어가 지정한 작전. 지정한 시점의 통제권으로 [임무](Mission)를 정한다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Task {
    /// 적과 접경한 아군 칸 한 곳에서 전선을 선택한다. 그 칸이 맞댄 나라와의 국경만 맡는다.
    Front(ProvinceId),
    /// 점령하고 계속 유지할 칸들. 서로 떨어져 있어도 된다.
    Occupy(Vec<ProvinceId>),
    /// 클릭한 칸에서 이어진 땅. 아군 칸이면 그 영토 둘레의 소탕이고, 적 칸이면 그 나라의 포위 지역이나
    /// 본토의 섬멸이다.
    Destroy(ProvinceId),
}

/// 실제 전황을 따라 갱신한 임무. 모든 집합은 번호 순이고 중복이 없다.
/// 적지 섬멸은 점령한 칸에 후퇴 중인 적이 남아 있으면 그 칸도 완료 판정에 포함한다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mission {
    /// 맡은 나라와의 경계선.
    Front {
        /// 맡은 나라. 번호 순이다. 비어 있으면 주인 없는 땅만 맞댄 칸을 누른 것이고, 주인 없는 땅과의
        /// 경계를 맡는다.
        nations: Vec<FactionId>,
        /// 담당하는 경계선. 각 쌍은 (아군 칸, 맡은 나라의 칸)이다.
        edges: Vec<(ProvinceId, ProvinceId)>,
    },
    /// 지정한 영역. 통제권이 바뀌어도 유지한다.
    Occupy(Vec<ProvinceId>),
    /// 아군 영토 주변의 포위 지역을 계속 소탕한다. 어느 나라의 땅이든 친다.
    Sweep {
        /// 추적 중인 아군 영토. 분리된 구간을 모두 포함한다.
        territory: Vec<ProvinceId>,
        /// 그 영토에 접한 포위 지역들.
        targets: Vec<ProvinceId>,
    },
    /// 지정 당시 그 나라의 본토와 이어지지 않았던 땅 가운데 아직 남은 구간과 그에 이어진 그 나라의 땅.
    Pocket {
        /// 친 나라. 주인 없는 땅을 눌렀으면 `None`이고, 그때는 이어진 주인 없는 땅만 친다.
        nation: Option<FactionId>,
        /// 남은 대상.
        area: Vec<ProvinceId>,
    },
    /// 지정 당시 본토였던 그 나라의 땅을, 본토가 바뀌어도 끝까지 추적한다.
    Mainland {
        /// 친 나라.
        nation: FactionId,
        /// 남은 대상.
        area: Vec<ProvinceId>,
    },
    /// 추적하던 포위 지역이 그 나라의 바깥 땅과 이어져 실패했다. 다시 포위해도 되살리지 않는다.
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
            Self::Front { edges, .. } => edges.is_empty(),
            Self::Sweep { territory, .. } => territory.is_empty(),
            Self::Pocket { area, .. } | Self::Mainland { area, .. } => area.is_empty(),
            Self::Occupy(_) | Self::Breached => false,
        }
    }

    /// 점령·유지 또는 섬멸할 칸들. 전선은 담당 경계선으로 방어 위치를 구한다.
    pub fn targets(&self) -> &[ProvinceId] {
        match self {
            Self::Occupy(area) | Self::Pocket { area, .. } | Self::Mainland { area, .. } => area,
            Self::Sweep { targets, .. } => targets,
            Self::Front { .. } | Self::Breached => &[],
        }
    }

    /// 맡은 나라. 지역 점령과 소탕은 나라를 가리지 않으므로 비어 있다.
    pub fn nations(&self) -> &[FactionId] {
        match self {
            Self::Front { nations, .. } => nations,
            Self::Pocket { nation, .. } => nation.as_slice(),
            Self::Mainland { nation, .. } => core::slice::from_ref(nation),
            Self::Occupy(_) | Self::Sweep { .. } | Self::Breached => &[],
        }
    }
}

/// 현재 전황에서 임무를 지정한다. 위치가 유효하지 않으면 `None`이다. `factories`는 칸마다의 공장
/// 레벨이다.
pub fn designate(
    map: &Map,
    control: &[Option<FactionId>],
    factories: &[u8],
    faction: FactionId,
    task: &Task,
) -> Option<Mission> {
    let ground = Ground::checked(map, control, factories, faction)?;
    match task {
        Task::Front(p) if ground.valid(*p) => {
            let nations = ground.bordering(*p);
            let edges = ground.front([*p], &nations);
            (!edges.is_empty()).then_some(Mission::Front { nations, edges })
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
        Task::Destroy(point) if ground.valid(*point) => Some(ground.destroy(*point)),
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
    factories: &[u8],
    faction: FactionId,
    mission: &mut Mission,
    enemies: &[Enemy],
) {
    if mission.finished() {
        return;
    }
    let ground = Ground::new(map, after, factories, faction);
    let breached = match mission {
        Mission::Front { nations, edges } => {
            *edges = ground.follow_front(before, edges, nations);
            false
        }
        Mission::Occupy(_) | Mission::Breached => false,
        Mission::Sweep { territory, .. } => {
            *mission = ground.sweep(territory);
            false
        }
        Mission::Pocket { nation, area } => ground.track(before, area, *nation, true, enemies),
        Mission::Mainland { nation, area } => {
            ground.track(before, area, Some(*nation), false, enemies)
        }
    };
    if breached {
        *mission = Mission::Breached;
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

/// 나라마다 본토인 칸. 그 나라의 땅을 이웃끼리 이은 덩어리 가운데 공장 레벨의 합이 가장 큰 것이고,
/// 합이 같으면 칸이 많은 것이다. 그것도 같으면 모두 본토다: 하나를 번호로 고르면 번호가 작은 덩어리가
/// 늘 본토가 된다. 공장이 없는 나라는 칸이 가장 많은 덩어리가 본토다.
pub(crate) fn mainlands(map: &Map, control: &[Option<FactionId>], factories: &[u8]) -> Vec<bool> {
    const NONE: usize = usize::MAX;
    let mut piece = vec![NONE; control.len()];
    // 덩어리마다 (공장 레벨의 합, 칸 수).
    let mut scores: Vec<(u32, usize)> = Vec::new();
    let mut best = vec![(0, 0); map.factions];
    let mut stack = Vec::new();
    for start in 0..control.len() {
        let Some(owner) = control[start] else {
            continue;
        };
        if piece[start] != NONE || !map.passable(ProvinceId::from_index(start)) {
            continue;
        }
        let id = scores.len();
        let mut score = (0, 0);
        piece[start] = id;
        stack.push(start);
        while let Some(p) = stack.pop() {
            score.0 += u32::from(factories[p]);
            score.1 += 1;
            let roads = map.roads(ProvinceId::from_index(p));
            for road in roads.iter().filter(|road| road.passable()) {
                let q = road.to.index();
                if piece[q] == NONE && control[q] == Some(owner) {
                    piece[q] = id;
                    stack.push(q);
                }
            }
        }
        scores.push(score);
        best[owner.index()] = best[owner.index()].max(score);
    }
    (0..control.len())
        .map(|p| {
            control[p]
                .is_some_and(|owner| piece[p] != NONE && scores[piece[p]] == best[owner.index()])
        })
        .collect()
}

/// 한 진영에서 본 현재 전황. 통행 가능한 칸 중 아군이 아닌 칸은 무주지도 적지로 본다.
struct Ground<'a> {
    map: &'a Map,
    control: &'a [Option<FactionId>],
    factories: &'a [u8],
    faction: FactionId,
    /// 나라마다의 본토. 쓸 때 한 번 구한다.
    mainland: OnceCell<Vec<bool>>,
}

impl<'a> Ground<'a> {
    fn new(
        map: &'a Map,
        control: &'a [Option<FactionId>],
        factories: &'a [u8],
        faction: FactionId,
    ) -> Self {
        Self {
            map,
            control,
            factories,
            faction,
            mainland: OnceCell::new(),
        }
    }

    fn checked(
        map: &'a Map,
        control: &'a [Option<FactionId>],
        factories: &'a [u8],
        faction: FactionId,
    ) -> Option<Self> {
        if control.len() != map.provinces.len()
            || factories.len() != control.len()
            || faction.index() >= map.factions
            || control.iter().flatten().any(|f| f.index() >= map.factions)
        {
            return None;
        }
        Some(Self::new(map, control, factories, faction))
    }

    fn valid(&self, p: ProvinceId) -> bool {
        p.index() < self.control.len() && self.map.passable(p)
    }

    fn ours(&self, p: ProvinceId) -> bool {
        self.control[p.index()] == Some(self.faction)
    }

    /// 맡은 나라의 땅인가. 맡은 나라가 없으면 주인 없는 땅이 맡은 땅이다.
    fn hostile(&self, p: ProvinceId, nations: &[FactionId]) -> bool {
        match self.control[p.index()] {
            None => nations.is_empty(),
            Some(owner) => owner != self.faction && nations.binary_search(&owner).is_ok(),
        }
    }

    fn neighbors(&self, p: ProvinceId) -> impl Iterator<Item = ProvinceId> + '_ {
        let open = self.map.roads(p).iter().filter(|road| road.passable());
        open.map(|road| road.to)
    }

    /// 칸이 맞댄 다른 나라. 번호 순이다.
    fn bordering(&self, p: ProvinceId) -> Vec<FactionId> {
        let mut nations: Vec<_> = self
            .neighbors(p)
            .filter(|&q| !self.ours(q))
            .filter_map(|q| self.control[q.index()])
            .collect();
        nations.sort_unstable();
        nations.dedup();
        nations
    }

    fn is_mainland(&self, p: ProvinceId) -> bool {
        let mainland = self
            .mainland
            .get_or_init(|| mainlands(self.map, self.control, self.factories));
        mainland[p.index()]
    }

    fn front(
        &self,
        seeds: impl IntoIterator<Item = ProvinceId>,
        nations: &[FactionId],
    ) -> Vec<(ProvinceId, ProvinceId)> {
        let hostile = |q: ProvinceId| self.hostile(q, nations);
        // 맡은 나라와 맞댄 아군 칸끼리만 연결한다. 적군 쪽 끝이 같아도 그 너머로 건너가지 않는다.
        let border = self.flood(seeds, |p| self.ours(p) && self.neighbors(p).any(hostile));
        // 접경 칸과 각 칸의 이웃이 모두 번호 순이므로 쌍도 순서대로 나온다.
        border
            .into_iter()
            .flat_map(|p| {
                self.neighbors(p)
                    .filter(move |&q| hostile(q))
                    .map(move |q| (p, q))
            })
            .collect()
    }

    fn follow_front(
        &self,
        before: &[Option<FactionId>],
        edges: &[(ProvinceId, ProvinceId)],
        nations: &[FactionId],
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
        self.front(seeds, nations)
    }

    // 유형과 목표는 항상 실제 통제권에서 구한다. 등록 이후에는 update가 추적을 맡는다.
    fn destroy(&self, point: ProvinceId) -> Mission {
        if self.ours(point) {
            return self.sweep(&[point]);
        }
        let nation = self.control[point.index()];
        let area = self.flood([point], |p| self.hostile(p, nation.as_slice()));
        match nation {
            Some(nation) if area.iter().any(|&p| self.is_mainland(p)) => {
                Mission::Mainland { nation, area }
            }
            _ => Mission::Pocket { nation, area },
        }
    }

    /// 섬멸하던 땅에서 남은 것을 다시 찾는다. 포위 지역이 그 나라의 바깥 땅과 다시 이어졌으면 참이다.
    fn track(
        &self,
        before: &[Option<FactionId>],
        old: &mut Vec<ProvinceId>,
        nation: Option<FactionId>,
        pocket: bool,
        enemies: &[Enemy],
    ) -> bool {
        // 이미 점령한 칸의 후퇴 병력은 완료 조건으로만 본다. 인접한 별개 적지로
        // 추적을 넓히지 않는다.
        let mut remaining = self.flood(
            old.iter()
                .copied()
                .filter(|p| before[p.index()] != Some(self.faction)),
            |p| self.hostile(p, nation.as_slice()),
        );
        // 바깥 땅: 전에도 그 나라의 땅이었는데 추적하던 땅에 없던 칸. 우리에게서 되찾은 칸이나 다른
        // 나라에게서 빼앗은 칸은 아직 바깥이 아니다. 그 너머에 닿아야 이어진 것이다.
        let outside = |p: &ProvinceId| {
            let owner = self.control[p.index()];
            owner.is_some() && owner == before[p.index()] && old.binary_search(p).is_err()
        };
        if pocket && nation.is_some() && remaining.iter().any(outside) {
            return true;
        }
        let land = remaining.len();
        for d in enemies {
            if d.retreating && self.ours(d.location) && old.binary_search(&d.location).is_ok() {
                remaining.push(d.location);
            }
        }
        if remaining.len() != land {
            remaining.sort_unstable();
            remaining.dedup();
        }
        *old = remaining;
        false
    }

    fn sweep(&self, previous: &[ProvinceId]) -> Mission {
        let territory = self.flood(previous.iter().copied(), |p| self.ours(p));
        let mut targets = Vec::new();
        let mut seen = vec![false; self.control.len()];
        for q in territory.iter().flat_map(|&p| self.neighbors(p)) {
            if seen[q.index()] || self.ours(q) {
                continue;
            }
            // 이어진 적지 하나는 내 땅과 바다에 둘러싸여 있다. 그 안에 어느 나라의 본토가 있으면
            // 치지 않는다. 맞닿은 적지마다 한 번만 탐색하고, 본토도 방문 표시는 남겨 중복 탐색을 막는다.
            let start = targets.len();
            self.fill([q], |p| !self.ours(p), &mut seen, &mut targets);
            if targets[start..].iter().any(|&p| self.is_mainland(p)) {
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

    // a는 우리 진영, b와 c는 서로 다른 적 나라다. 대문자는 공장(레벨 1)이 있는 칸, -는 무주지,
    // #은 바다다.
    fn board(rows: &[&str]) -> World {
        let width = rows[0].len();
        let mut world = testkit::grid(width, rows.len(), 3, 0);
        let mut sea = testkit::plains();
        sea.passable = false;
        world.terrains.push(sea);
        for (i, cell) in rows.iter().flat_map(|row| row.bytes()).enumerate() {
            world.provinces[i].factory = u8::from(cell.is_ascii_uppercase());
            world.initial_control[i] = match cell {
                b'-' => None,
                b'#' => {
                    world.provinces[i].terrain = TerrainId(1);
                    None
                }
                _ => Some(FactionId::from_index(usize::from(
                    cell.to_ascii_lowercase() - b'a',
                ))),
            };
        }
        world
    }

    fn factories(world: &World) -> Vec<u8> {
        world.provinces.iter().map(|p| p.factory).collect()
    }

    fn start(world: &World, task: Task) -> Option<Mission> {
        designate(
            &Map::of(world),
            &world.initial_control,
            &factories(world),
            FactionId::from_index(0),
            &task,
        )
    }

    fn destroy(point: u32) -> Task {
        Task::Destroy(ProvinceId(point))
    }

    fn capture(world: &mut World, mission: &mut Mission, p: usize, owner: usize) {
        let before = world.initial_control.clone();
        world.initial_control[p] = Some(FactionId::from_index(owner));
        update(
            &Map::of(world),
            &before,
            &world.initial_control,
            &factories(world),
            FactionId::from_index(0),
            mission,
            &[],
        );
    }

    fn area(ids: &[u32]) -> Vec<ProvinceId> {
        ids.iter().copied().map(ProvinceId).collect()
    }

    fn nations(ids: &[usize]) -> Vec<FactionId> {
        ids.iter().copied().map(FactionId::from_index).collect()
    }

    fn front(of: &[usize], edges: &[(u32, u32)]) -> Mission {
        Mission::Front {
            nations: nations(of),
            edges: edges
                .iter()
                .map(|&(p, q)| (ProvinceId(p), ProvinceId(q)))
                .collect(),
        }
    }

    fn mainland(nation: usize, cells: &[u32]) -> Mission {
        Mission::Mainland {
            nation: FactionId::from_index(nation),
            area: area(cells),
        }
    }

    fn pocket(nation: Option<usize>, cells: &[u32]) -> Mission {
        Mission::Pocket {
            nation: nation.map(FactionId::from_index),
            area: area(cells),
        }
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
            assert_eq!(start(&world, Task::Destroy(point)), None);
        }
        let task = destroy(1);
        let map = Map::of(&world);
        let us = FactionId::from_index(0);
        let invalid = [Some(FactionId::from_index(3)); 4];
        let (control, built) = (&world.initial_control, &factories(&world));
        assert_eq!(designate(&map, &invalid, built, us, &task), None);
        assert_eq!(designate(&map, &[], built, us, &task), None);
        assert_eq!(designate(&map, control, &[], us, &task), None);
        let them = FactionId::from_index(3);
        assert_eq!(designate(&map, control, built, them, &task), None);
    }

    #[test]
    fn occupation_keeps_disconnected_mixed_area_after_capture_and_loss() {
        let mut world = board(&["a-bac"]);
        let mut mission = start(&world, Task::Occupy(area(&[4, 2, 0, 2]))).unwrap();
        assert!(mission.persistent());
        assert!(mission.nations().is_empty());
        assert_eq!(mission.targets(), area(&[0, 2, 4]));
        capture(&mut world, &mut mission, 2, 0);
        capture(&mut world, &mut mission, 4, 0);
        assert!(!mission.finished());
        capture(&mut world, &mut mission, 0, 1);
        assert_eq!(mission, Mission::Occupy(area(&[0, 2, 4])));
    }

    #[test]
    fn front_takes_only_the_nations_the_clicked_cell_touches() {
        // 4는 b와 c를 함께 맞대고, 3은 b만, 8은 c만 맞댄다.
        let world = board(&["bbb", "aac", "aaa"]);
        let both = start(&world, Task::Front(ProvinceId(4))).unwrap();
        assert_eq!(both, front(&[1, 2], &[(3, 0), (4, 1), (4, 5)]));
        assert!(!both.persistent());
        assert!(both.targets().is_empty());
        let one = start(&world, Task::Front(ProvinceId(3))).unwrap();
        assert_eq!(one, front(&[1], &[(3, 0), (4, 1)]));
        let other = start(&world, Task::Front(ProvinceId(8))).unwrap();
        assert_eq!(other, front(&[2], &[(8, 5)]));
    }

    #[test]
    fn front_covers_both_sides_of_a_strip_against_its_nation_only() {
        let world = board(&["b-b#", "aaaa", "bb#c", "aaaa"]);
        let mission = start(&world, Task::Front(ProvinceId(5))).unwrap();
        // 주인 없는 1과 c와 맞댄 7의 경계는 맡지 않는다.
        assert_eq!(mission, front(&[1], &[(4, 0), (4, 8), (5, 9), (6, 2)]));
        // 주인 없는 땅만 맞댄 칸을 누르면 주인 없는 땅과의 경계만 맡는다.
        let world = board(&["-b", "aa"]);
        let mission = start(&world, Task::Front(ProvinceId(2))).unwrap();
        assert_eq!(mission, front(&[], &[(2, 0)]));
    }

    #[test]
    fn front_follows_its_nation_and_ends_without_moving_to_another() {
        let mut world = board(&["bbcc", "aaaa"]);
        let mut mission = start(&world, Task::Front(ProvinceId(4))).unwrap();
        assert_eq!(mission, front(&[1], &[(4, 0), (5, 1)]));
        // 그 나라와의 국경이 늘면 따라간다.
        capture(&mut world, &mut mission, 2, 1);
        assert_eq!(mission, front(&[1], &[(4, 0), (5, 1), (6, 2)]));
        capture(&mut world, &mut mission, 2, 2);
        assert_eq!(mission, front(&[1], &[(4, 0), (5, 1)]));
        capture(&mut world, &mut mission, 0, 0);
        assert_eq!(mission, front(&[1], &[(0, 1), (5, 1)]));
        // 그 나라가 사라지면 끝난다. c와의 국경으로 옮겨 가지 않는다.
        capture(&mut world, &mut mission, 1, 0);
        assert!(mission.finished());
        capture(&mut world, &mut mission, 1, 1);
        assert_eq!(mission, front(&[1], &[]));
    }

    #[test]
    fn front_absorbs_the_whole_merged_border_then_tracks_every_split() {
        let mut world = board(&["bbabb", "aaaaa"]);
        let mut mission = start(&world, Task::Front(ProvinceId(5))).unwrap();
        assert_eq!(mission, front(&[1], &[(5, 0), (6, 1)]));
        capture(&mut world, &mut mission, 2, 1);
        assert_eq!(
            mission,
            front(&[1], &[(5, 0), (6, 1), (7, 2), (8, 3), (9, 4)])
        );
        capture(&mut world, &mut mission, 2, 0);
        assert_eq!(
            mission,
            front(&[1], &[(2, 1), (2, 3), (5, 0), (6, 1), (8, 3), (9, 4)])
        );
    }

    #[test]
    fn front_follows_advances_and_retreats_then_ends_without_finding_another_border() {
        let mut world = board(&["baaaabb"]);
        let mut mission = start(&world, Task::Front(ProvinceId(4))).unwrap();
        capture(&mut world, &mut mission, 4, 1);
        assert_eq!(mission, front(&[1], &[(3, 4)]));
        capture(&mut world, &mut mission, 4, 0);
        capture(&mut world, &mut mission, 5, 0);
        assert_eq!(mission, front(&[1], &[(5, 6)]));
        capture(&mut world, &mut mission, 6, 0);
        assert!(mission.finished());
        capture(&mut world, &mut mission, 6, 1);
        assert_eq!(mission, front(&[1], &[]));
    }

    #[test]
    fn destroy_takes_the_clicked_nation_and_unclaimed_land_alone() {
        let world = board(&["bb-cc", "aaaaa"]);
        assert_eq!(start(&world, destroy(0)), Some(mainland(1, &[0, 1])));
        assert_eq!(start(&world, destroy(4)), Some(mainland(2, &[3, 4])));
        // 주인 없는 땅을 누르면 그 땅만 친다.
        assert_eq!(start(&world, destroy(2)), Some(pocket(None, &[2])));
        assert_eq!(start(&world, destroy(2)).unwrap().nations(), []);
        assert_eq!(start(&world, destroy(0)).unwrap().nations(), nations(&[1]));
    }

    #[test]
    fn the_mainland_is_the_piece_with_the_most_factories() {
        // b의 두 덩어리: 왼쪽은 두 칸에 공장 하나, 오른쪽은 세 칸에 공장이 없다.
        let world = board(&["Bb#bbb", "aaaaaa"]);
        assert_eq!(start(&world, destroy(1)), Some(mainland(1, &[0, 1])));
        assert_eq!(start(&world, destroy(4)), Some(pocket(Some(1), &[3, 4, 5])));
        // 공장이 없으면 칸이 많은 쪽이다.
        let world = board(&["bb#bbb", "aaaaaa"]);
        assert_eq!(start(&world, destroy(1)), Some(pocket(Some(1), &[0, 1])));
        assert_eq!(start(&world, destroy(4)), Some(mainland(1, &[3, 4, 5])));
        // 공장도 칸도 같으면 둘 다 본토다. 번호가 작은 쪽을 고르지 않는다.
        let world = board(&["Bb#bB", "aaaaa"]);
        assert_eq!(start(&world, destroy(0)), Some(mainland(1, &[0, 1])));
        assert_eq!(start(&world, destroy(4)), Some(mainland(1, &[3, 4])));
        // 다른 나라에 빼앗긴 공장은 그 나라의 것이다.
        let world = board(&["Cb#bb", "aaaaa"]);
        assert_eq!(start(&world, destroy(1)), Some(pocket(Some(1), &[1])));
    }

    #[test]
    fn a_pocket_fails_only_when_it_meets_its_own_nation_outside() {
        let mut world = board(&["aaaa", "abaB"]);
        let mut mission = start(&world, destroy(5)).unwrap();
        assert_eq!(mission, pocket(Some(1), &[5]));
        // 다른 나라가 둘 사이를 차지해도 이어진 것이 아니다.
        capture(&mut world, &mut mission, 6, 2);
        assert_eq!(mission, pocket(Some(1), &[5]));
        capture(&mut world, &mut mission, 6, 1);
        assert_eq!(mission, Mission::Breached);
        assert!(!mission.finished());
        assert!(!mission.persistent());
        assert!(mission.targets().is_empty());
    }

    #[test]
    fn a_pocket_that_outlives_the_mainland_stays_a_pocket() {
        let mut world = board(&["aaaa", "abaB"]);
        let mut mission = start(&world, destroy(5)).unwrap();
        // 본토를 빼앗아 그 나라에 남은 것이 이 땅뿐이어도 실패가 아니다.
        capture(&mut world, &mut mission, 7, 0);
        assert_eq!(mission, pocket(Some(1), &[5]));
        // 되찾은 칸과 이어져도 실패가 아니다. 전에 우리 땅이었으니 바깥이 아니다.
        capture(&mut world, &mut mission, 6, 1);
        assert_eq!(mission, pocket(Some(1), &[5, 6]));
        capture(&mut world, &mut mission, 7, 1);
        assert_eq!(mission, pocket(Some(1), &[5, 6, 7]));
    }

    #[test]
    fn a_temporary_breach_in_one_split_pocket_fails_the_entire_mission() {
        let mut world = board(&["abbbab", "aaaaaB"]);
        let mut mission = start(&world, destroy(2)).unwrap();
        assert_eq!(mission, pocket(Some(1), &[1, 2, 3]));
        capture(&mut world, &mut mission, 2, 0);
        assert_eq!(mission, pocket(Some(1), &[1, 3]));
        capture(&mut world, &mut mission, 4, 1);
        assert_eq!(mission, Mission::Breached);
        capture(&mut world, &mut mission, 4, 0);
        assert_eq!(mission, Mission::Breached);
    }

    #[test]
    fn mainland_keeps_its_nation_and_drops_what_another_takes() {
        let mut world = board(&["abbcC"]);
        let mut mission = start(&world, destroy(1)).unwrap();
        assert_eq!(mission, mainland(1, &[1, 2]));
        capture(&mut world, &mut mission, 2, 2);
        assert_eq!(mission, mainland(1, &[1]));
        // 그 나라가 다시 빼앗은 땅은 다시 대상이다.
        capture(&mut world, &mut mission, 2, 1);
        capture(&mut world, &mut mission, 3, 1);
        assert_eq!(mission, mainland(1, &[1, 2, 3]));
        capture(&mut world, &mut mission, 1, 0);
        capture(&mut world, &mut mission, 2, 2);
        capture(&mut world, &mut mission, 3, 2);
        // 다른 나라가 나머지를 모두 가져가면 끝난다.
        assert!(mission.finished());
    }

    #[test]
    fn enemy_missions_finish_only_when_all_territory_is_taken_and_stay_finished() {
        for row in ["abb", "abB"] {
            let mut world = board(&[row]);
            let mut mission = start(&world, destroy(1)).unwrap();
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
    fn sweep_takes_enclosed_land_of_any_nation_and_never_a_mainland() {
        let world = board(&["aaaaa", "abcaa", "aaaaa", "BbaCc"]);
        // 둘러싸인 b와 c의 땅은 함께 친다. 본토가 든 적지는 둘러싸여 있어도 치지 않는다.
        let mission = start(&world, destroy(0)).unwrap();
        assert_eq!(mission.targets(), area(&[6, 7]));
        // 시작할 때 둘러싼 것이 없으면 칠 곳이 없다.
        let world = board(&["ab", "ac"]);
        let mission = start(&world, destroy(0)).unwrap();
        assert_eq!(mission, sweep(&[0, 2], &[]));
    }

    #[test]
    fn sweep_follows_both_survivors_of_a_split_and_absorbs_new_friendly_territory() {
        let mut world = board(&["baaabac", "#######", "BB##CC#"]);
        let mut mission = start(&world, destroy(2)).unwrap();
        assert_eq!(mission, sweep(&[1, 2, 3], &[0, 4]));
        capture(&mut world, &mut mission, 2, 1);
        assert_eq!(mission, sweep(&[1, 3], &[0, 2, 4]));
        capture(&mut world, &mut mission, 4, 0);
        assert_eq!(mission, sweep(&[1, 3, 4, 5], &[0, 2, 6]));
    }

    #[test]
    fn sweep_drops_only_opened_pockets_and_resumes_after_waiting() {
        let mut world = board(&["baaabacC", "########", "BB######"]);
        let mut mission = start(&world, destroy(2)).unwrap();
        capture(&mut world, &mut mission, 5, 1);
        assert_eq!(mission.targets(), area(&[0]));
        capture(&mut world, &mut mission, 5, 0);
        assert_eq!(mission.targets(), area(&[0, 4]));
        capture(&mut world, &mut mission, 0, 0);
        capture(&mut world, &mut mission, 4, 0);
        assert!(mission.targets().is_empty());
        assert!(mission.persistent());
        assert!(!mission.finished());
        assert_eq!(start(&world, destroy(0)), Some(mission.clone()));
        capture(&mut world, &mut mission, 0, 1);
        assert_eq!(mission.targets(), area(&[0]));
    }

    #[test]
    fn sweep_ends_on_total_territory_loss_even_when_other_friendly_land_remains() {
        let mut world = board(&["babac"]);
        let mut mission = start(&world, destroy(1)).unwrap();
        capture(&mut world, &mut mission, 1, 1);
        assert!(mission.finished());
        capture(&mut world, &mut mission, 1, 0);
        assert_eq!(mission, sweep(&[], &[]));
    }
}
