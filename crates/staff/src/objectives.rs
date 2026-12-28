//! 작전의 대상 지정과 추적.
//!
//! 클릭한 칸은 최초 탐색에만 쓴다. 실행 중이든 중지·예약 중이든 통제권이 바뀔 때마다
//! 직전 담당 구간 전체에서 다시 탐색해야 분리된 모든 구간과 일시적인 포위 해제를 놓치지 않는다.
//!
//! 전선과 섬멸은 누른 칸에서 이어진 땅을 맡는다(operations.md §5). 아군 땅을 누르면 나라를 가리지 않고,
//! 적의 땅을 누르면 그 나라만 맡는다. 주인 없는 땅은 따로 한 나라처럼 다룬다. 나라의 **본토**는 그 나라의 땅을 이웃끼리 이은
//! 덩어리 가운데 공장 레벨의 합이 가장 큰 것이다. 공장의 자리와 레벨은 모두에게 공개다(rules.md §7).

use alloc::collections::BTreeSet;
use alloc::vec;
use alloc::vec::Vec;
use core::cell::OnceCell;
use core::cmp::Reverse;

use sim::{DivisionId, FactionId, ProvinceId};
use view::DivisionView;

use crate::map::Map;

/// 플레이어가 지정한 작전. 지정한 시점의 통제권으로 [임무](Mission)를 정한다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Task {
    /// 클릭한 칸에서 이어진 땅의 국경. 접경 칸이 아니어도 된다. 아군 칸이면 그 영토의 모든 적대 경계이고,
    /// 적 칸이면 그 땅과 우리 땅 사이의 모든 경계다. 아군 칸이면 값진 항구와 해안도 함께 맡고, 바다 칸이면 거기에 닿은 아군 땅의 해안만
    /// 맡는다.
    Front(ProvinceId),
    /// 클릭한 아군 칸에서 이어진 땅의 국경만. 해안은 맡지 않는다. 화면에는 이 도구가 없고, 상대가 바다로 온 적을 보기 전에 쓴다.
    Border(ProvinceId),
    /// 점령하고 계속 유지할 칸들. 서로 떨어져 있어도 된다.
    Occupy(Vec<ProvinceId>),
    /// 클릭한 칸에서 이어진 땅. 아군 칸이면 그 영토 둘레의 소탕이고, 적 칸이면 그 나라의 포위 지역이나
    /// 본토의 섬멸이다.
    Destroy(ProvinceId),
}

/// 전선이 맞서는 상대.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Against {
    /// 아군 칸을 눌렀다. 이어진 아군 땅의 적대 경계를, 어느 나라와의 것이든 모두 맡는다. 해안도 지킨다.
    Everyone,
    /// 아군 땅의 적대 경계만 모두 맡는다([`Task::Border`]).
    Border,
    /// 바다를 눌렀다. 거기에 닿은 아군 땅의 해안만 맡는다.
    Shore,
    /// 적의 땅을 눌렀다. 그 땅과의 경계만 맡는다.
    Land {
        /// 그 땅의 나라. 주인 없는 땅을 눌렀으면 `None`이다.
        nation: Option<FactionId>,
        /// 추적 중인 땅. 갈라지면 모든 조각이고, 우리와 맞닿지 않은 조각도 든다.
        area: Vec<ProvinceId>,
    },
}

/// 전선이 지키는 해안. 배로 다른 나라의 해안에 닿는 바다에 맞닿은 아군 칸이고, 먼저 지킬 것부터 셋으로 가른다.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Coast {
    /// 값진 항구. 값진 것부터다([`WORTHY`]).
    pub ports: Vec<ProvinceId>,
    /// 값진 항구의 이웃 해안, 공장이 있는 해안, 그 밖의 항구. 번호 순이다.
    pub near: Vec<ProvinceId>,
    /// 나머지 해안. 번호 순이다.
    pub rest: Vec<ProvinceId>,
}

/// 항구의 값(공장 레벨마다 10, 허브 레벨마다 5, 그 땅에 하나뿐이면 20)이 이만큼이면 값진 항구다. 하나뿐인 항구를 잃으면 바다 건너의
/// 보급이 끊긴다.
pub const WORTHY: u32 = 25;

impl Coast {
    /// 해안의 모든 칸.
    pub fn cells(&self) -> impl Iterator<Item = ProvinceId> + '_ {
        self.ports
            .iter()
            .chain(&self.near)
            .chain(&self.rest)
            .copied()
    }

    /// 지킬 해안이 없는가.
    pub fn is_empty(&self) -> bool {
        self.cells().next().is_none()
    }

    /// 이 칸을 지키는가.
    pub fn contains(&self, p: ProvinceId) -> bool {
        self.near.binary_search(&p).is_ok()
            || self.rest.binary_search(&p).is_ok()
            || self.ports.contains(&p)
    }
}

/// 칸마다의 시설. 모두에게 공개다(rules.md §7).
#[derive(Debug, Clone, Copy)]
pub struct Sites<'a> {
    /// 공장의 레벨.
    pub factories: &'a [u8],
    /// 보급 허브의 레벨.
    pub hubs: &'a [u8],
}

/// 실제 전황을 따라 갱신한 임무. 모든 집합은 번호 순이고 중복이 없다.
/// 적지 섬멸은 점령한 칸에 후퇴 중인 적이 남아 있으면 그 칸도 완료 판정에 포함한다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mission {
    /// 이어진 땅의 국경.
    Front {
        /// 맞서는 상대.
        against: Against,
        /// 담당하는 경계선. 각 쌍은 (아군 칸, 적 칸)이다. 여러 구간으로 끊겨 있어도 된다.
        edges: Vec<(ProvinceId, ProvinceId)>,
        /// 함께 지키는 해안. 적의 땅을 눌렀으면 비어 있다.
        coast: Coast,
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
    /// 전황을 따라 달라지는 땅을 비운다. 무엇을 맡겼는지만 견줄 때 쓴다. 지역 점령의 땅은 플레이어가 고른 것이라 남는다.
    pub(crate) fn forget_ground(&mut self) {
        match self {
            Self::Front {
                against,
                edges,
                coast,
            } => {
                edges.clear();
                *coast = Coast::default();
                if let Against::Land { area, .. } = against {
                    area.clear();
                }
            }
            Self::Sweep { territory, targets } => {
                territory.clear();
                targets.clear();
            }
            Self::Pocket { area, .. } | Self::Mainland { area, .. } => area.clear(),
            Self::Occupy(_) | Self::Breached => {}
        }
    }

    /// 목표를 모두 확보한 뒤에도 계속 수행하는 임무인가.
    pub fn persistent(&self) -> bool {
        matches!(self, Self::Occupy(_) | Self::Sweep { .. })
    }

    /// 더 추적할 대상이 없는가. 담당 아군 영토를 모두 잃은 소탕은 호출자가 취소한다.
    /// 포위 해제는 정상 완료가 아니므로 [실패](Self::Breached)로 따로 처리한다.
    pub fn finished(&self) -> bool {
        match self {
            Self::Front { edges, coast, .. } => edges.is_empty() && coast.is_empty(),
            Self::Sweep { territory, .. } => territory.is_empty(),
            Self::Pocket { area, .. } | Self::Mainland { area, .. } => area.is_empty(),
            Self::Occupy(_) | Self::Breached => false,
        }
    }

    /// 이 작전의 사단이 지키고 설 칸인가: 전선의 국경과 해안, 점령할 영역.
    pub(crate) fn holds(&self, p: ProvinceId) -> bool {
        match self {
            Self::Front { edges, coast, .. } => {
                edges.binary_search_by_key(&p, |e| e.0).is_ok() || coast.contains(p)
            }
            Self::Occupy(area) => area.binary_search(&p).is_ok(),
            _ => false,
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

    /// 맡은 나라. 지역 점령, 소탕, 아군 땅의 전선은 나라를 가리지 않으므로 비어 있다.
    pub fn nations(&self) -> &[FactionId] {
        match self {
            Self::Front {
                against: Against::Land { nation, .. },
                ..
            }
            | Self::Pocket { nation, .. } => nation.as_slice(),
            Self::Mainland { nation, .. } => core::slice::from_ref(nation),
            Self::Front { .. } | Self::Occupy(_) | Self::Sweep { .. } | Self::Breached => &[],
        }
    }
}

/// `us`에게 적대인 땅인가. 전선, 섬멸, 소탕의 대상을 가리는 곳은 여기 하나다. 지금은 우리 것이 아닌 땅이
/// 모두 적대이고, 주인 없는 땅도 그렇다. 적대가 아닌 남의 땅이 생기면 `Ground::follow_front`이 맡던 땅을
/// 되찾는 근거도 다시 본다. 상대의 방침(`opponent` 크레이트)도 여기서 묻는다.
pub fn hostile(us: FactionId, owner: Option<FactionId>) -> bool {
    owner != Some(us)
}

/// 현재 전황에서 임무를 지정한다. 위치가 유효하지 않으면 `None`이다.
pub fn designate(
    map: &Map,
    control: &[Option<FactionId>],
    sites: Sites<'_>,
    faction: FactionId,
    task: &Task,
) -> Option<Mission> {
    let ground = Ground::checked(map, control, sites, faction)?;
    match task {
        Task::Front(p) => {
            let front = if ground.valid(*p) {
                ground.front(*p)
            } else if p.index() < control.len() && map.is_sea(*p) {
                ground.shore(*p)
            } else {
                return None;
            };
            (!front.finished()).then_some(front)
        }
        Task::Border(p) if ground.valid(*p) && ground.ours(*p) => {
            let front = ground.home(*p, Against::Border);
            (!front.finished()).then_some(front)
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
    sites: Sites<'_>,
    faction: FactionId,
    mission: &mut Mission,
    enemies: &[Enemy],
) {
    if mission.finished() {
        return;
    }
    let ground = Ground::new(map, after, sites, faction);
    let breached = match mission {
        Mission::Front {
            against,
            edges,
            coast,
        } => {
            (*edges, *coast) = ground.follow_front(before, against, edges, coast);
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

/// 보지 못한 사이에 달라졌을 수 있는 임무를, 앞의 통제권 없이 맡던 땅과 지금의 전황만으로 고친다. 다시 접속했을 때 쓴다. 그사이에
/// 바뀐 것이 없으면 그대로다.
///
/// [`update`]와 다른 것은 하나다. 포위한 땅이 그 나라의 바깥 땅과 다시 이어졌는지를, 새로 이어진 땅에 본토가 있는지로 안다. 어느
/// 칸이 전부터 그 나라의 것이었는지 모르기 때문이다. 본토에 닿지 않았으면 넓어진 땅을 계속 친다. 맡던 땅이 어느새 본토가 되어 있으면
/// 되찾긴 칸 하나도 본토이므로, 새로 이어진 땅이 맡던 땅에 못 미치면 풀린 것이 아니다: 바깥에 본토가 따로 있었다면 그만큼은 된다.
pub(crate) fn resume(
    map: &Map,
    control: &[Option<FactionId>],
    sites: Sites<'_>,
    faction: FactionId,
    mission: &mut Mission,
    enemies: &[Enemy],
) {
    if mission.finished() {
        return;
    }
    let ground = Ground::new(map, control, sites, faction);
    match mission {
        Mission::Front {
            against,
            edges,
            coast,
        } => (*edges, *coast) = ground.find_front(against, edges, coast),
        Mission::Occupy(_) | Mission::Breached => {}
        Mission::Sweep { territory, .. } => *mission = ground.sweep(territory),
        Mission::Pocket { nation, area } => {
            let old = area.clone();
            ground.track(control, area, *nation, false, enemies);
            let new = |p: &ProvinceId| old.binary_search(p).is_err();
            // 본토를 가리는 것과 같은 차례로 견준다.
            let size = |cells: &mut dyn Iterator<Item = &ProvinceId>| {
                cells.fold((0_u32, 0_usize), |(levels, count), p| {
                    (levels + u32::from(sites.factories[p.index()]), count + 1)
                })
            };
            let outside = size(&mut area.iter().filter(|p| new(p)));
            let inside = size(&mut area.iter().filter(|p| !new(p)));
            let mainland = area.iter().any(|p| new(p) && ground.is_mainland(*p));
            if nation.is_some() && mainland && outside > inside {
                *mission = Mission::Breached;
            }
        }
        Mission::Mainland { nation, area } => {
            ground.track(control, area, Some(*nation), false, enemies);
        }
    }
}

/// 시설이 달라졌다. 전선이 맡은 해안에서 무엇이 값진지를 다시 가린다. 통제권은 그대로이므로 맡은 땅과 국경도 그대로다. 달라졌으면
/// 참이다.
pub(crate) fn appraise(
    map: &Map,
    control: &[Option<FactionId>],
    sites: Sites<'_>,
    faction: FactionId,
    mission: &mut Mission,
) -> bool {
    let Mission::Front {
        against: Against::Everyone | Against::Shore,
        edges,
        coast,
    } = mission
    else {
        return false;
    };
    let ground = Ground::new(map, control, sites, faction);
    let held = edges.iter().map(|e| e.0).chain(coast.cells());
    let now = ground.coast_of(&ground.flood(held, |p| ground.ours(p)));
    let changed = now != *coast;
    *coast = now;
    changed
}

/// 시야 안의 적 사단 하나.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Enemy {
    /// 번호. 쫓기는 이것으로 적을 가린다.
    pub id: DivisionId,
    /// 있는 칸.
    pub location: ProvinceId,
    /// 후퇴하고 있는가.
    pub retreating: bool,
}

impl Enemy {
    pub(crate) fn seen(division: &DivisionView) -> Self {
        Self {
            id: division.id,
            location: division.province,
            retreating: division.retreating,
        }
    }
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
    sites: Sites<'a>,
    faction: FactionId,
    /// 나라마다의 본토. 쓸 때 한 번 구한다.
    mainland: OnceCell<Vec<bool>>,
    /// 배로 다른 나라의 해안에 닿는 바다 칸. 쓸 때 한 번 구한다.
    open_sea: OnceCell<Vec<bool>>,
}

impl<'a> Ground<'a> {
    fn new(
        map: &'a Map,
        control: &'a [Option<FactionId>],
        sites: Sites<'a>,
        faction: FactionId,
    ) -> Self {
        Self {
            map,
            control,
            sites,
            faction,
            mainland: OnceCell::new(),
            open_sea: OnceCell::new(),
        }
    }

    fn checked(
        map: &'a Map,
        control: &'a [Option<FactionId>],
        sites: Sites<'a>,
        faction: FactionId,
    ) -> Option<Self> {
        if control.len() != map.provinces.len()
            || sites.factories.len() != control.len()
            || sites.hubs.len() != control.len()
            || faction.index() >= map.factions
            || control.iter().flatten().any(|f| f.index() >= map.factions)
        {
            return None;
        }
        Some(Self::new(map, control, sites, faction))
    }

    fn valid(&self, p: ProvinceId) -> bool {
        p.index() < self.control.len() && self.map.passable(p)
    }

    fn ours(&self, p: ProvinceId) -> bool {
        self.control[p.index()] == Some(self.faction)
    }

    /// 우리에게 적대인 땅인가.
    fn hostile(&self, p: ProvinceId) -> bool {
        hostile(self.faction, self.control[p.index()])
    }

    /// 그 나라의 땅인가. `None`이면 주인 없는 땅인가.
    fn held(&self, p: ProvinceId, nation: Option<FactionId>) -> bool {
        self.control[p.index()] == nation
    }

    fn neighbors(&self, p: ProvinceId) -> impl Iterator<Item = ProvinceId> + '_ {
        let open = self.map.roads(p).iter().filter(|road| road.passable());
        open.map(|road| road.to)
    }

    fn is_mainland(&self, p: ProvinceId) -> bool {
        let mainland = self
            .mainland
            .get_or_init(|| mainlands(self.map, self.control, self.sites.factories));
        mainland[p.index()]
    }

    /// 누른 칸에서 이어진 땅의 전선. 맞댄 경계가 없으면 비어 있다.
    fn front(&self, point: ProvinceId) -> Mission {
        if self.ours(point) {
            return self.home(point, Against::Everyone);
        }
        let owner = self.control[point.index()];
        let area = self.flood([point], |p| self.held(p, owner));
        let edges = match self.hostile(point) {
            true => self.edges_around(&area),
            false => Vec::new(),
        };
        let nation = owner;
        Mission::Front {
            against: Against::Land { nation, area },
            edges,
            coast: Coast::default(),
        }
    }

    /// 아군 칸에서 이어진 땅의 전선. `against`에 따라 국경과 해안 가운데 맡는 것이 다르다.
    fn home(&self, point: ProvinceId, against: Against) -> Mission {
        let land = self.flood([point], |p| self.ours(p));
        let (edges, coast) = self.hold(&against, &land);
        Mission::Front {
            against,
            edges,
            coast,
        }
    }

    /// 바다 칸에 닿은 아군 땅의 해안 전선. 닿은 땅이 없으면 비어 있다.
    fn shore(&self, sea: ProvinceId) -> Mission {
        let beside = self.map.lanes(sea).iter().map(|lane| lane.to);
        let land = self.flood(beside, |p| self.ours(p));
        let against = Against::Shore;
        let (edges, coast) = self.hold(&against, &land);
        Mission::Front {
            against,
            edges,
            coast,
        }
    }

    /// 아군 땅 `land`에서 이 전선이 맡는 국경과 해안.
    fn hold(
        &self,
        against: &Against,
        land: &[ProvinceId],
    ) -> (Vec<(ProvinceId, ProvinceId)>, Coast) {
        let edges = match against {
            Against::Shore => Vec::new(),
            _ => self.edges_of(land),
        };
        let coast = match against {
            Against::Border => Coast::default(),
            _ => self.coast_of(land),
        };
        (edges, coast)
    }

    /// 배로 다른 나라의 해안에 닿는 바다인가. 주인 없는 해안은 세지 않는다. 호수처럼 막힌 바다로는 올 적이 없다.
    fn is_open(&self, sea: ProvinceId) -> bool {
        let open = self.open_sea.get_or_init(|| {
            let foreign = |p: ProvinceId| self.control[p.index()].is_some() && !self.ours(p);
            let cells = (0..self.control.len()).map(ProvinceId::from_index);
            let mut queue: Vec<_> = cells.filter(|&p| foreign(p)).collect();
            let mut open = vec![false; self.control.len()];
            while let Some(p) = queue.pop() {
                for lane in self.map.lanes(p) {
                    let to = lane.to;
                    if self.map.is_sea(to) && !core::mem::replace(&mut open[to.index()], true) {
                        queue.push(to);
                    }
                }
            }
            open
        });
        open[sea.index()]
    }

    /// 아군 땅 `land`의 해안. 같은 값의 항구는 번호 순이다.
    fn coast_of(&self, land: &[ProvinceId]) -> Coast {
        let on_sea = |p: &&ProvinceId| {
            let lanes = self.map.lanes(**p).iter();
            lanes
                .map(|lane| lane.to)
                .any(|q| self.map.is_sea(q) && self.is_open(q))
        };
        let shore: Vec<_> = land.iter().filter(on_sea).copied().collect();
        let hub = |p: ProvinceId| self.sites.hubs[p.index()];
        let factory = |p: ProvinceId| self.sites.factories[p.index()];
        let harbors = shore.iter().copied();
        let harbors: Vec<_> = harbors
            .filter(|&p| hub(p) > 0 && self.map.is_harbor(p))
            .collect();
        // 이어진 땅마다 항구가 몇인가.
        let mut alone = vec![false; harbors.len()];
        let mut known = vec![false; harbors.len()];
        for i in 0..harbors.len() {
            if known[i] {
                continue;
            }
            let here = self.flood([harbors[i]], |p| self.ours(p));
            let fellows = (0..harbors.len()).filter(|&j| here.binary_search(&harbors[j]).is_ok());
            let fellows: Vec<_> = fellows.collect();
            alone[i] = fellows.len() == 1;
            fellows.into_iter().for_each(|j| known[j] = true);
        }
        let worth = |i: usize| {
            let p = harbors[i];
            let only = if alone[i] { 20 } else { 0 };
            u32::from(factory(p)) * 10 + u32::from(hub(p)) * 5 + only
        };
        let ports = (0..harbors.len()).map(|i| (Reverse(worth(i)), harbors[i]));
        let mut ports: Vec<_> = ports.filter(|(Reverse(n), _)| *n >= WORTHY).collect();
        ports.sort_unstable();
        let ports: Vec<_> = ports.into_iter().map(|(_, p)| p).collect();
        let first = |p: &ProvinceId| {
            hub(*p) > 0 && self.map.is_harbor(*p)
                || factory(*p) > 0
                || self.neighbors(*p).any(|q| ports.contains(&q))
        };
        let others = shore.into_iter().filter(|p| !ports.contains(p));
        let (near, rest) = others.partition(first);
        Coast { ports, near, rest }
    }

    /// 아군 땅 `land`의 모든 적대 경계. 땅과 칸마다의 이웃이 모두 번호 순이므로 쌍도 순서대로 나온다.
    fn edges_of(&self, land: &[ProvinceId]) -> Vec<(ProvinceId, ProvinceId)> {
        let beyond = |&p: &ProvinceId| {
            let hostile = self.neighbors(p).filter(|&q| self.hostile(q));
            hostile.map(move |q| (p, q))
        };
        land.iter().flat_map(beyond).collect()
    }

    /// 적의 땅 `land`와 우리 땅 사이의 모든 경계.
    fn edges_around(&self, land: &[ProvinceId]) -> Vec<(ProvinceId, ProvinceId)> {
        let before = |&q: &ProvinceId| {
            let ours = self.neighbors(q).filter(|&p| self.ours(p));
            ours.map(move |p| (p, q))
        };
        let mut edges: Vec<_> = land.iter().flat_map(before).collect();
        edges.sort_unstable();
        edges
    }

    /// 전선을 따라간다. 맡던 땅에 경계에서 주인이 바뀐 칸을 더하고, 거기서 이어진 땅을 모두 맡는다. 그
    /// 칸은 같은 틱에 잇던 칸을 잃어 떨어졌어도 든다.
    fn follow_front(
        &self,
        before: &[Option<FactionId>],
        against: &mut Against,
        edges: &[(ProvinceId, ProvinceId)],
        coast: &Coast,
    ) -> (Vec<(ProvinceId, ProvinceId)>, Coast) {
        let was_ours = |p: ProvinceId| before[p.index()] == Some(self.faction);
        match against {
            // 맡던 땅은 따로 적어 두지 않고 지난 경계와 해안에서 되찾는다: 맡던 조각마다 적대 경계나 해안이 있었다.
            Against::Everyone | Against::Border | Against::Shore => {
                let held = edges.iter().map(|&(p, _)| p).chain(coast.cells());
                let mut land = self.flood(held, was_ours);
                let gained = |p: ProvinceId| self.ours(p) && !was_ours(p);
                land.extend(self.flood(edges.iter().map(|&(_, q)| q), gained));
                self.hold(against, &self.flood(land, |p| self.ours(p)))
            }
            Against::Land { nation, area } => {
                let held = |p: ProvinceId| self.held(p, *nation);
                let lost = |p: ProvinceId| held(p) && was_ours(p);
                area.extend(self.flood(edges.iter().map(|&(p, _)| p), lost));
                *area = self.flood(area.iter().copied(), held);
                (self.edges_around(area), Coast::default())
            }
        }
    }

    /// 맡던 경계와 해안만 알고 전선을 다시 찾는다([`resume`]).
    fn find_front(
        &self,
        against: &mut Against,
        edges: &[(ProvinceId, ProvinceId)],
        coast: &Coast,
    ) -> (Vec<(ProvinceId, ProvinceId)>, Coast) {
        match against {
            // 맡던 우리 땅은 경계의 바깥쪽 칸에 막힌 안쪽이다. 그 안에서 지금 우리 것인 칸과, 경계 바로 밖에서 얻은 칸에서 이어진
            // 땅을 모두 맡는다. 해안은 아직 우리 것인 칸에서 이어진 땅이다.
            Against::Everyone | Against::Border | Against::Shore => {
                let beyond: BTreeSet<_> = edges.iter().map(|&(_, q)| q).collect();
                let inside = |p: ProvinceId| !beyond.contains(&p);
                let mut land = self.flood(edges.iter().map(|&(p, _)| p), inside);
                land.extend(&beyond);
                land.extend(coast.cells());
                self.hold(against, &self.flood(land, |p| self.ours(p)))
            }
            // 잃은 우리 칸도 이제 그 나라의 것이면 맡던 땅이다.
            Against::Land { nation, area } => {
                area.extend(edges.iter().map(|&(p, _)| p));
                *area = self.flood(area.iter().copied(), |p| self.held(p, *nation));
                (self.edges_around(area), Coast::default())
            }
        }
    }

    // 유형과 목표는 항상 실제 통제권에서 구한다. 등록 이후에는 update가 추적을 맡는다.
    fn destroy(&self, point: ProvinceId) -> Mission {
        if self.ours(point) {
            return self.sweep(&[point]);
        }
        let nation = self.control[point.index()];
        let area = self.flood([point], |p| self.hostile(p) && self.held(p, nation));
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
            |p| self.hostile(p) && self.held(p, nation),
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
            if seen[q.index()] || !self.hostile(q) {
                continue;
            }
            // 이어진 적지 하나는 내 땅과 바다에 둘러싸여 있다. 그 안에 어느 나라의 본토가 있으면
            // 치지 않는다. 맞닿은 적지마다 한 번만 탐색하고, 본토도 방문 표시는 남겨 중복 탐색을 막는다.
            let start = targets.len();
            self.fill([q], |p| self.hostile(p), &mut seen, &mut targets);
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

    /// 칸마다의 공장과 허브의 레벨.
    struct Built(Vec<u8>, Vec<u8>);

    impl Built {
        fn of(world: &World) -> Self {
            let provinces = world.provinces.iter();
            Self(
                provinces.clone().map(|p| p.factory).collect(),
                provinces.map(|p| p.hub).collect(),
            )
        }

        fn sites(&self) -> Sites<'_> {
            Sites {
                factories: &self.0,
                hubs: &self.1,
            }
        }
    }

    fn start(world: &World, task: Task) -> Option<Mission> {
        designate(
            &Map::of(world),
            &world.initial_control,
            Built::of(world).sites(),
            FactionId::from_index(0),
            &task,
        )
    }

    fn destroy(point: u32) -> Task {
        Task::Destroy(ProvinceId(point))
    }

    fn capture(world: &mut World, mission: &mut Mission, p: usize, owner: usize) {
        capture_all(world, mission, &[(p, owner)]);
    }

    /// 한 틱에 여러 칸의 주인이 바뀐다.
    fn capture_all(world: &mut World, mission: &mut Mission, cells: &[(usize, usize)]) {
        let before = world.initial_control.clone();
        for &(p, owner) in cells {
            world.initial_control[p] = Some(FactionId::from_index(owner));
        }
        update(
            &Map::of(world),
            &before,
            &world.initial_control,
            Built::of(world).sites(),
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

    fn front(point: u32) -> Task {
        Task::Front(ProvinceId(point))
    }

    fn pairs(edges: &[(u32, u32)]) -> Vec<(ProvinceId, ProvinceId)> {
        let pair = |&(p, q): &(u32, u32)| (ProvinceId(p), ProvinceId(q));
        edges.iter().map(pair).collect()
    }

    fn home(edges: &[(u32, u32)]) -> Mission {
        Mission::Front {
            against: Against::Everyone,
            edges: pairs(edges),
            coast: Coast::default(),
        }
    }

    fn facing(nation: Option<usize>, land: &[u32], edges: &[(u32, u32)]) -> Mission {
        Mission::Front {
            against: Against::Land {
                nation: nation.map(FactionId::from_index),
                area: area(land),
            },
            edges: pairs(edges),
            coast: Coast::default(),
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
            front(3),
            front(u32::MAX),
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
        // 맞댄 국경이 없는 땅에는 전선을 세울 수 없다. 내 땅도 적의 땅도 그렇다.
        let apart = board(&["aa#b"]);
        assert_eq!(start(&apart, front(0)), None);
        assert_eq!(start(&apart, front(3)), None);
        let task = destroy(1);
        let map = Map::of(&world);
        let us = FactionId::from_index(0);
        let invalid = [Some(FactionId::from_index(3)); 4];
        let (control, built) = (&world.initial_control, Built::of(&world));
        assert_eq!(designate(&map, &invalid, built.sites(), us, &task), None);
        assert_eq!(designate(&map, &[], built.sites(), us, &task), None);
        assert_eq!(
            designate(
                &map,
                control,
                Sites {
                    factories: &[],
                    hubs: &[]
                },
                us,
                &task
            ),
            None
        );
        let them = FactionId::from_index(3);
        assert_eq!(designate(&map, control, built.sites(), them, &task), None);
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
    fn a_front_of_own_land_takes_every_hostile_border_and_one_of_enemy_land_only_that_land() {
        // 4는 b와 c를 함께 맞대고, 3은 b만, 8은 c만 맞댄다. 6과 7은 후방이다.
        let world = board(&["bbb", "aac", "aaa"]);
        let whole = home(&[(3, 0), (4, 1), (4, 5), (8, 5)]);
        for point in [3, 4, 6, 7, 8] {
            assert_eq!(start(&world, front(point)), Some(whole.clone()));
        }
        assert!(whole.nations().is_empty() && whole.targets().is_empty());
        assert!(!whole.persistent());
        // 2는 우리와 맞닿지 않은 b의 칸이다.
        for point in [0, 1, 2] {
            let b = start(&world, front(point)).unwrap();
            assert_eq!(b, facing(Some(1), &[0, 1, 2], &[(3, 0), (4, 1)]));
            assert_eq!(b.nations(), nations(&[1]));
        }
        let c = start(&world, front(5)).unwrap();
        assert_eq!(c, facing(Some(2), &[5], &[(4, 5), (8, 5)]));
    }

    #[test]
    fn a_front_spans_the_gaps_that_lakes_leave_in_the_border() {
        // 5, 7, 9는 호수를 사이에 두고 서로 이웃하지 않는다.
        let world = board(&["bbbbb", "a#a#a", "aaaaa"]);
        let edges = [(5, 0), (7, 2), (9, 4)];
        assert_eq!(start(&world, front(12)), Some(home(&edges)));
        let b = facing(Some(1), &[0, 1, 2, 3, 4], &edges);
        assert_eq!(start(&world, front(1)), Some(b));
    }

    #[test]
    fn only_land_connected_to_the_clicked_cell_counts() {
        let world = board(&["ababc"]);
        assert_eq!(start(&world, front(0)), Some(home(&[(0, 1)])));
        assert_eq!(start(&world, front(2)), Some(home(&[(2, 1), (2, 3)])));
        // 적의 땅을 누르면 우리 땅은 갈라져 있어도 모두이고, 이어지지 않은 그 나라의 땅은 들지 않는다.
        let b = facing(Some(1), &[1], &[(0, 1), (2, 1)]);
        assert_eq!(start(&world, front(1)), Some(b));
    }

    #[test]
    fn a_front_holds_both_sides_of_a_strip_and_unclaimed_land_is_its_own_nation() {
        let world = board(&["b-b#", "aaaa", "bb#c", "aaaa"]);
        let whole = home(&[(4, 0), (4, 8), (5, 1), (5, 9), (6, 2), (7, 11)]);
        assert_eq!(start(&world, front(5)), Some(whole));
        let edges = [(4, 8), (5, 9), (12, 8), (13, 9)];
        let b = facing(Some(1), &[8, 9], &edges);
        assert_eq!(start(&world, front(9)), Some(b));
        // 주인 없는 땅을 누르면 그 땅과의 경계만 맡는다.
        let unclaimed = start(&world, front(1)).unwrap();
        assert_eq!(unclaimed, facing(None, &[1], &[(5, 1)]));
        assert!(unclaimed.nations().is_empty());
    }

    #[test]
    fn a_front_against_a_nation_follows_it_and_ends_without_moving_to_another() {
        let mut world = board(&["bbcc", "aaaa"]);
        let mut mission = start(&world, front(0)).unwrap();
        assert_eq!(mission, facing(Some(1), &[0, 1], &[(4, 0), (5, 1)]));
        // 그 나라와의 국경이 늘면 따라간다.
        capture(&mut world, &mut mission, 2, 1);
        let wider = facing(Some(1), &[0, 1, 2], &[(4, 0), (5, 1), (6, 2)]);
        assert_eq!(mission, wider);
        capture(&mut world, &mut mission, 2, 2);
        capture(&mut world, &mut mission, 0, 0);
        assert_eq!(mission, facing(Some(1), &[1], &[(0, 1), (5, 1)]));
        // 그 나라가 사라지면 끝난다. c와의 국경으로 옮겨 가지 않고, 되살아나지도 않는다.
        capture(&mut world, &mut mission, 1, 0);
        assert!(mission.finished());
        capture(&mut world, &mut mission, 1, 1);
        assert!(mission.finished());
    }

    #[test]
    fn a_front_of_own_land_takes_up_new_nations_and_ends_only_without_a_border() {
        let mut world = board(&["bb", "aa", "#c"]);
        let mut mission = start(&world, front(2)).unwrap();
        let whole = home(&[(2, 0), (3, 1), (3, 5)]);
        assert_eq!(mission, whole);
        // b의 땅을 c가 빼앗아도 그 국경은 그대로 맡는다.
        capture_all(&mut world, &mut mission, &[(0, 2), (1, 2)]);
        assert_eq!(mission, whole);
        capture_all(&mut world, &mut mission, &[(0, 0), (1, 0)]);
        assert_eq!(mission, home(&[(3, 5)]));
        capture(&mut world, &mut mission, 5, 0);
        assert!(mission.finished());
        capture(&mut world, &mut mission, 5, 1);
        assert!(mission.finished());
    }

    #[test]
    fn a_front_of_own_land_keeps_every_piece_and_absorbs_land_it_meets() {
        let mut world = board(&["bbabb", "aaaaa"]);
        let mut mission = start(&world, front(7)).unwrap();
        let whole = home(&[(2, 1), (2, 3), (5, 0), (6, 1), (8, 3), (9, 4)]);
        assert_eq!(mission, whole);
        // 5가 떨어져 나가도 두 조각을 모두 맡는다.
        capture(&mut world, &mut mission, 6, 1);
        let mut split = home(&[(2, 1), (2, 3), (5, 0), (5, 6), (7, 6), (8, 3), (9, 4)]);
        assert_eq!(mission, split);
        capture(&mut world, &mut mission, 6, 0);
        assert_eq!(mission, whole);
        // 접경 칸을 한 틱에 모두 잃어도 뒤의 땅에서 이어 맡는다.
        let mut world = board(&["bbb", "aaa", "aaa"]);
        split = start(&world, front(7)).unwrap();
        capture_all(&mut world, &mut split, &[(3, 1), (4, 1), (5, 1)]);
        assert_eq!(split, home(&[(6, 3), (7, 4), (8, 5)]));
        // 떨어져 있던 내 땅과 이어지면 그 땅의 국경까지 맡는다.
        let mut world = board(&["caabac"]);
        let mut mission = start(&world, front(1)).unwrap();
        assert_eq!(mission, home(&[(1, 0), (2, 3)]));
        capture(&mut world, &mut mission, 3, 0);
        assert_eq!(mission, home(&[(1, 0), (4, 5)]));
    }

    /// 한 틱에 서로 한 칸씩 엇갈려 차지했다. 얻은 칸은 우리 땅과, 잃은 칸은 적의 땅과 끊긴다.
    #[test]
    fn a_front_keeps_the_cells_that_change_hands_and_are_cut_off_in_the_same_tick() {
        let edges = [(0, 1), (2, 1), (2, 3)];
        for (point, expected) in [(0, home(&edges)), (3, facing(Some(1), &[1, 3], &edges))] {
            let mut world = board(&["aabb"]);
            let mut mission = start(&world, front(point)).unwrap();
            capture_all(&mut world, &mut mission, &[(1, 1), (2, 0)]);
            assert_eq!(mission, expected);
        }
    }

    #[test]
    fn a_front_against_a_nation_keeps_the_piece_that_is_out_of_reach_for_now() {
        let mut world = board(&["abbbb", "bb###"]);
        let mut mission = start(&world, front(1)).unwrap();
        let near = [(0, 1), (0, 5)];
        assert_eq!(mission, facing(Some(1), &[1, 2, 3, 4, 5, 6], &near));
        capture(&mut world, &mut mission, 2, 2);
        assert_eq!(mission, facing(Some(1), &[1, 3, 4, 5, 6], &near));
        capture(&mut world, &mut mission, 2, 0);
        let edges = [(0, 1), (0, 5), (2, 1), (2, 3)];
        assert_eq!(mission, facing(Some(1), &[1, 3, 4, 5, 6], &edges));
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
