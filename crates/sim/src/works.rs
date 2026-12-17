//! 짓고 만드는 일(economy.md §7, §8): 시설의 건설과 증설, 사단의 창설, 그리고 누가 먼저 받는가.
//!
//! 일([`Work`]) 하나는 생산품을 받는 곳 하나다. 얼마나 받을지는 사단의 회복과 함께 분배 계산이
//! 정하고([`crate::economy`]), 여기는 일을 맡기고 거두는 명령과, 받은 만큼 나아가고 끝내는 것을
//! 다룬다.
//!
//! **시설의 진행량은 일이 아니라 칸과 변에 남는다.** 그래서 취소하거나 빼앗겨도 사라지지 않고,
//! 다시 짓거나 새 주인이 이어 짓는다. 창설의 진행량은 일에 딸려 있어 함께 사라진다.

use alloc::collections::BTreeSet;
use alloc::vec::Vec;

use crate::command::{Build, Order, RejectReason as Reject};
use crate::id::{ArmyId, DivisionId, FactionId, ProvinceId, UnitTypeId, WorkId};
use crate::orders::ordinal;
use crate::state::{Assignment, Division, FactionState, ProvinceState, Rail, Shortage, State};
use crate::world::{BuildRules, EconomyRules, World};

/// 한 진영이 함께 벌여 둘 수 있는 일의 수. 놀이의 규칙이 아니라, 받을 곳의 수에 따라 커지는
/// 분배 계산의 시간을 묶어 두는 한도다.
pub const MAX_WORKS: usize = 200;

/// 명령 하나로 만드는 사단의 최대 수.
pub const MAX_RAISED_AT_ONCE: u8 = 20;

/// 맡겨 둔 일 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Work {
    /// 진영 안의 번호.
    pub id: WorkId,
    /// 무엇을 하는가.
    pub job: Job,
    /// 플레이어가 멈춰 두었는가. 멈춘 일은 생산품을 받지 않는다.
    pub paused: bool,
    /// 마지막 경제 단계에서 받은 생산품(1,000분의 1 단위).
    pub received: i64,
    /// 마지막 경제 단계에서 다 받지 못한 까닭.
    pub shortage: Option<Shortage>,
}

/// 일의 내용. `level`은 목표 레벨이고, 한 레벨씩 짓는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Job {
    /// 생산 시설을 짓거나 넓힌다.
    Factory {
        /// 칸.
        at: ProvinceId,
        /// 목표 레벨.
        level: u8,
    },
    /// 보급 허브를 짓거나 넓힌다.
    Hub {
        /// 칸.
        at: ProvinceId,
        /// 목표 레벨.
        level: u8,
    },
    /// 철도를 놓거나 넓힌다.
    Rail {
        /// 번호가 작은 쪽 칸.
        a: ProvinceId,
        /// 번호가 큰 쪽 칸.
        b: ProvinceId,
        /// 목표 레벨.
        level: u8,
    },
    /// 사단을 만든다.
    Raise {
        /// 허브가 있는 칸.
        at: ProvinceId,
        /// 유닛 타입.
        unit_type: UnitTypeId,
        /// 다 만들면 들어갈 군단. 없으면 독립 사단으로 나온다.
        army: Option<ArmyId>,
        /// 지금까지 받은 생산품(1,000분의 1 단위).
        progress: i64,
    },
}

impl Job {
    /// 일하는 칸. 철도는 양 끝이다.
    pub fn sites(&self) -> (ProvinceId, Option<ProvinceId>) {
        match *self {
            Self::Factory { at, .. } | Self::Hub { at, .. } | Self::Raise { at, .. } => (at, None),
            Self::Rail { a, b, .. } => (a, Some(b)),
        }
    }

    /// 일하는 칸이 모두 조건에 맞는가.
    pub(crate) fn all_sites(&self, fits: impl Fn(ProvinceId) -> bool) -> bool {
        let (a, b) = self.sites();
        fits(a) && b.is_none_or(fits)
    }

    /// 손대지 않았을 때의 순위(economy.md §7).
    pub fn class(&self) -> Claimant {
        match self {
            Self::Raise { .. } => Claimant::Raising,
            Self::Hub { .. } => Claimant::Hubs,
            Self::Rail { .. } => Claimant::Rails,
            Self::Factory { .. } => Claimant::Factories,
        }
    }

    /// 같은 시설을 짓는 일인가. 창설은 여럿을 함께 할 수 있으므로 늘 거짓이다.
    fn same_facility(&self, other: &Job) -> bool {
        !matches!(self, Self::Raise { .. })
            && self.class() == other.class()
            && self.sites() == other.sites()
    }

    fn goal(&mut self) -> Option<&mut u8> {
        match self {
            Self::Factory { level, .. } | Self::Hub { level, .. } | Self::Rail { level, .. } => {
                Some(level)
            }
            Self::Raise { .. } => None,
        }
    }
}

/// 생산품을 받는 차례에서 한 자리를 차지하는 것. 앞의 여섯은 부류이고, 뒤의 셋은 플레이어가 따로
/// 자리를 준 것이다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Claimant {
    /// 교전 중인 사단의 회복.
    Fighting,
    /// 나머지 사단의 회복.
    Resting,
    /// 사단의 창설.
    Raising,
    /// 보급 허브의 건설.
    Hubs,
    /// 철도의 건설.
    Rails,
    /// 생산 시설의 건설.
    Factories,
    /// 군단 하나의 사단들.
    Army(ArmyId),
    /// 사단 하나.
    Division(DivisionId),
    /// 일 하나.
    Work(WorkId),
}

impl Claimant {
    /// 손대지 않았을 때의 차례.
    pub const AUTOMATIC: [Self; 6] = [
        Self::Fighting,
        Self::Resting,
        Self::Raising,
        Self::Hubs,
        Self::Rails,
        Self::Factories,
    ];

    /// 여럿을 함께 가리키는 부류인가. 부류의 자리는 없앨 수 없다.
    pub fn is_class(self) -> bool {
        Self::AUTOMATIC.contains(&self)
    }

    /// 자리를 줄 수 있는, 지금 있는 것인가.
    fn exists(self, state: &State, works: &[Work], faction: FactionId) -> bool {
        match self {
            Self::Army(id) => state
                .army(id)
                .is_some_and(|a| a.faction == faction && !a.field && !a.dissolved),
            Self::Division(id) => state
                .division(id)
                .is_some_and(|d| d.faction == faction && d.is_alive()),
            Self::Work(id) => works.iter().any(|w| w.id == id),
            _ => true,
        }
    }
}

/// 생산품을 받는 순위. 작은 것이 먼저다: (차례의 자리, 쉬는가, 군에 들지 않았는가, 군, 번호).
/// 사단과 일은 같은 자리에 함께 들지 않으므로 같은 순위는 없다.
pub(crate) type Rank = (usize, bool, bool, Option<ArmyId>, u32);

/// 한 진영의 차례. 비어 있으면 자동이다.
pub(crate) struct Precedence<'a>(&'a [Claimant]);

impl<'a> Precedence<'a> {
    pub(crate) fn of(faction: &'a FactionState) -> Self {
        Self(if faction.order.is_empty() {
            &Claimant::AUTOMATIC
        } else {
            &faction.order
        })
    }

    fn place(&self, who: Claimant) -> Option<usize> {
        self.0.iter().position(|&c| c == who)
    }

    /// 사단의 순위. 사단의 자리, 군단의 자리, 부류의 자리 순으로 찾는다.
    pub(crate) fn of_division(&self, d: &Division, resting: bool) -> Rank {
        let class = if resting {
            Claimant::Resting
        } else {
            Claimant::Fighting
        };
        let place = self
            .place(Claimant::Division(d.id))
            .or_else(|| self.place(Claimant::Army(d.army?)))
            .or_else(|| self.place(class))
            .expect("부류의 자리는 늘 있다");
        (place, resting, d.army.is_none(), d.army, d.id.0)
    }

    pub(crate) fn of_work(&self, work: &Work) -> Rank {
        let place = self
            .place(Claimant::Work(work.id))
            .or_else(|| self.place(work.job.class()))
            .expect("부류의 자리는 늘 있다");
        (place, false, false, None, work.id.0)
    }
}

/// 칸이나 변의 시설 하나: 지금 레벨과, 다음 레벨까지 쌓인 진행량.
fn facility(provinces: &[ProvinceState], rails: &[Rail], job: &Job) -> Option<(u8, i64)> {
    match *job {
        Job::Factory { at, .. } => {
            let p = &provinces[at.index()];
            Some((p.factory, p.factory_work))
        }
        Job::Hub { at, .. } => {
            let p = &provinces[at.index()];
            Some((p.hub, p.hub_work))
        }
        Job::Rail { a, b, .. } => Some(
            rails
                .binary_search_by_key(&(a, b), |r| (r.a, r.b))
                .map_or((0, 0), |i| (rails[i].level, rails[i].work)),
        ),
        Job::Raise { .. } => None,
    }
}

fn build_rules<'a>(rules: &'a EconomyRules, job: &Job) -> Option<&'a BuildRules> {
    match job {
        Job::Factory { .. } => Some(&rules.factory_build),
        Job::Hub { .. } => Some(&rules.hub_build),
        Job::Rail { .. } => Some(&rules.rail_build),
        Job::Raise { .. } => None,
    }
}

/// 이번 틱에 받을 수 있는 생산품: 남은 양과 틱당 최대 진행량 가운데 작은 것.
pub(crate) fn need(world: &World, provinces: &[ProvinceState], rails: &[Rail], job: &Job) -> i64 {
    let (left, pace) = if let Job::Raise {
        unit_type,
        progress,
        ..
    } = *job
    {
        let unit = world.unit_type(unit_type);
        (unit.raise_cost - progress, unit.raise_pace)
    } else {
        let rules = build_rules(&world.rules.economy, job).expect("시설이다");
        let (level, work) = facility(provinces, rails, job).expect("시설이다");
        (rules.cost[usize::from(level)] - work, rules.pace)
    };
    left.min(pace)
}

/// 일들이 받은 만큼 나아간다. 다음 레벨에 닿은 시설은 그 레벨이 되고, 목표에 닿은 일은 끝난다.
/// 다 만든 사단은 틱이 끝날 때 나온다([`muster`]).
pub(crate) fn progress(
    world: &World,
    provinces: &mut [ProvinceState],
    rails: &mut Vec<Rail>,
    works: &mut Vec<Work>,
) {
    let rules = &world.rules.economy;
    works.retain_mut(|work| {
        let amount = work.received;
        let advance = |level: &mut u8, done: &mut i64, build: &BuildRules, goal: u8| {
            *done += amount;
            if *done >= build.cost[usize::from(*level)] {
                *level += 1;
                *done = 0;
            }
            *level < goal
        };
        match &mut work.job {
            Job::Factory { at, level } => {
                let p = &mut provinces[at.index()];
                advance(
                    &mut p.factory,
                    &mut p.factory_work,
                    &rules.factory_build,
                    *level,
                )
            }
            Job::Hub { at, level } => {
                let p = &mut provinces[at.index()];
                advance(&mut p.hub, &mut p.hub_work, &rules.hub_build, *level)
            }
            Job::Rail { a, b, level } => {
                if amount == 0 {
                    return true; // 손대지 않은 변에는 철도의 기록도 없다
                }
                let at = rails.binary_search_by_key(&(*a, *b), |r| (r.a, r.b));
                let at = at.unwrap_or_else(|at| {
                    let (a, b) = (*a, *b);
                    let (level, work, flow) = (0, 0, 0);
                    rails.insert(
                        at,
                        Rail {
                            a,
                            b,
                            level,
                            work,
                            flow,
                        },
                    );
                    at
                });
                let rail = &mut rails[at];
                advance(&mut rail.level, &mut rail.work, &rules.rail_build, *level)
            }
            Job::Raise { progress, .. } => {
                *progress += amount;
                true
            }
        }
    });
}

/// 주인이 바뀐 칸의 일을 거둔다. 시설의 진행량은 칸과 변에 남고, 창설의 진행량은 사라진다.
pub(crate) fn release_lost(provinces: &[ProvinceState], factions: &mut [FactionState]) {
    for (index, faction) in factions.iter_mut().enumerate() {
        let owner = Some(FactionId::from_index(index));
        faction.works.retain(|w| {
            w.job
                .all_sites(|p| provinces[p.index()].controller == owner)
        });
    }
}

/// 다 만든 사단을 내보낸다. 병력은 가득 차 있고 조직력은 0이다. 틱의 맨 끝에 하므로 나온 틱에는
/// 싸우지도 회복하지도 않는다.
pub(crate) fn muster(world: &World, state: &mut State) {
    for index in 0..state.factions.len() {
        let faction = FactionId::from_index(index);
        let mut ready = Vec::new();
        state.factions[index].works.retain(|work| {
            let Job::Raise {
                at,
                unit_type,
                army,
                progress,
            } = work.job
            else {
                return true;
            };
            let done = progress >= world.unit_type(unit_type).raise_cost;
            if done {
                ready.push((at, unit_type, army));
            }
            !done
        });
        for (at, unit_type, army) in ready {
            let division = recruit(
                world,
                &mut state.factions[index],
                faction,
                at,
                unit_type,
                army,
            );
            if let Some(index) = army.and_then(ArmyId::index) {
                state.armies[index].redeploy = true;
            }
            let place = state.divisions.partition_point(|d| d.id < division.id);
            state.divisions.insert(place, division);
        }
    }
}

fn recruit(
    world: &World,
    faction_state: &mut FactionState,
    faction: FactionId,
    at: ProvinceId,
    unit_type: UnitTypeId,
    army: Option<ArmyId>,
) -> Division {
    let unit = world.unit_type(unit_type);
    let id = Division::raised_id(world, faction, faction_state.total_raised());
    let raised = &mut faction_state.raised[unit_type.index()];
    *raised += 1;
    let given = world
        .initial_divisions
        .iter()
        .filter(|d| d.faction == faction && d.unit_type == unit_type)
        .count();
    let number = given + usize::try_from(*raised).expect("u32는 usize에 들어간다");
    let supply = EconomyRules::efficiency(&world.rules.economy.delivery, 0);
    Division {
        id,
        faction,
        unit_type,
        name: alloc::format!("{} {}", ordinal(number), unit.name),
        location: at,
        strength: unit.max_strength,
        org: 0,
        supply: i32::try_from(supply).expect("효율은 1000 이하다"),
        shortage: None,
        received: 0,
        retreating: false,
        role: None,
        entry: None,
        path: Default::default(),
        waypoints: Vec::new(),
        progress: 0,
        army,
        post: None,
        assignment: Assignment::Idle,
        planning: 0,
    }
}

/// 사라진 사단과 끝난 일의 자리를 차례에서 뺀다. 자동의 차례와 같아지면 자동으로 돌아간 것이다.
pub(crate) fn tidy_order(state: &mut State) {
    for index in 0..state.factions.len() {
        if state.factions[index].order.is_empty() {
            continue;
        }
        let faction = FactionId::from_index(index);
        let mut order = core::mem::take(&mut state.factions[index].order);
        order.retain(|c| c.exists(state, &state.factions[index].works, faction));
        state.factions[index].order = normal(order);
    }
}

/// 자동의 차례는 빈 목록으로 적는다. 그래야 같은 뜻의 상태가 늘 같은 바이트다.
fn normal(order: Vec<Claimant>) -> Vec<Claimant> {
    if order == Claimant::AUTOMATIC {
        Vec::new()
    } else {
        order
    }
}

/// 명령을 검증하는 때. 창설할 허브가 교전 중인지를 때마다 다른 것으로 본다.
///
/// 버전 9의 기록 때문이다. 이슈 #51을 고치기 전의 엔진은 두 때 모두 `in_battle`을 봤다. 적용할 때의
/// 판정을 바꾸면 그때 받아들인 명령이 재생에서 거부되어 기록이 다르게 되살아난다. 접수와 적용 사이에는
/// 사단도 통제권도 바뀌지 않으므로, 접수에서 막는 것으로 충분하다.
///
/// 버전이 오를 때(이슈 #43) 둘 다 [`State::embattled`]를 보게 합치고 이 구분을 지운다.
#[derive(Clone, Copy)]
pub(crate) enum When {
    /// 접수할 때. 화면과 같은 교전([`State::embattled`])을 본다.
    Received,
    /// 틱에 적용할 때. 전투 단계의 표시(`in_battle`)를 본다. 기록의 재생은 이것만 거친다.
    Applied,
}

/// 짓고 만드는 명령을 검증하고, 적용한 뒤의 일과 차례를 돌려준다. 상태는 바꾸지 않는다.
///
/// `books`는 먼저 접수한 명령까지 적용한 진영의 장부다. 먼저 접수한 것이 없으면 지금 것이다.
pub(crate) fn check(
    world: &World,
    state: &State,
    faction: FactionId,
    books: &FactionState,
    order: &Order,
    when: When,
) -> Result<FactionState, Reject> {
    let mut next = books.clone();
    match order {
        Order::Build {
            facility,
            provinces,
            level,
        } => build(
            world, state, faction, &mut next, *facility, provinces, *level,
        )?,
        Order::BuildRail { route, level } => {
            build_rail(world, state, faction, &mut next, route, *level)?;
        }
        Order::Raise {
            at,
            unit_type,
            army,
            count,
        } => {
            if unit_type.index() >= world.unit_types.len()
                || !(1..=MAX_RAISED_AT_ONCE).contains(count)
            {
                return Err(Reject::Malformed);
            }
            let operating = state.provinces.get(at.index()).is_some_and(|p| {
                let in_battle = match when {
                    When::Received => state.embattled()[at.index()],
                    When::Applied => p.in_battle,
                };
                p.controller == Some(faction) && p.hub > 0 && !in_battle
            });
            if !operating {
                return Err(Reject::NoHub);
            }
            if let Some(army) = army {
                let army = state
                    .army(*army)
                    .filter(|a| a.faction == faction && !a.dissolved)
                    .ok_or(Reject::NotYourArmy)?;
                if army.field {
                    return Err(Reject::InvalidFormation);
                }
            }
            for _ in 0..*count {
                let job = Job::Raise {
                    at: *at,
                    unit_type: *unit_type,
                    army: *army,
                    progress: 0,
                };
                start(&mut next, job)?;
            }
        }
        Order::PauseWorks { works, paused } => {
            known(&next, works)?;
            for work in next.works.iter_mut().filter(|w| works.contains(&w.id)) {
                work.paused = *paused;
            }
        }
        Order::CancelWorks { works } => {
            known(&next, works)?;
            next.works.retain(|w| !works.contains(&w.id));
        }
        Order::Prioritize { who, before } => {
            let mut order = if next.order.is_empty() {
                Claimant::AUTOMATIC.to_vec()
            } else {
                core::mem::take(&mut next.order)
            };
            if !who.exists(state, &next.works, faction) || before == &Some(*who) {
                return Err(Reject::UnknownWork);
            }
            order.retain(|c| c != who);
            let at = match before {
                None => order.len(),
                Some(other) => order
                    .iter()
                    .position(|c| c == other)
                    .ok_or(Reject::UnknownWork)?,
            };
            order.insert(at, *who);
            next.order = normal(order);
        }
        Order::ResetPriority { who: None } => next.order.clear(),
        Order::ResetPriority { who: Some(who) } => {
            if who.is_class() || !next.order.contains(who) {
                return Err(Reject::UnknownWork);
            }
            next.order.retain(|c| c != who);
            next.order = normal(next.order);
        }
        _ => return Err(Reject::Malformed),
    }
    Ok(next)
}

fn known(faction: &FactionState, works: &[WorkId]) -> Result<(), Reject> {
    if works.len() > MAX_WORKS {
        return Err(Reject::Malformed);
    }
    let any = faction.works.iter().any(|w| works.contains(&w.id));
    any.then_some(()).ok_or(Reject::UnknownWork)
}

fn start(faction: &mut FactionState, job: Job) -> Result<(), Reject> {
    if faction.works.len() >= MAX_WORKS {
        return Err(Reject::WorksFull);
    }
    faction.last_work += 1;
    faction.works.push(Work {
        id: WorkId(faction.last_work),
        job,
        paused: false,
        received: 0,
        shortage: None,
    });
    Ok(())
}

/// 시설 하나를 목표 레벨까지 짓게 한다. 이미 짓고 있으면 목표만 바꾼다. 할 것이 없으면 거짓이다.
fn raise_goal(
    state: &State,
    faction: &mut FactionState,
    job: Job,
    goal: u8,
) -> Result<bool, Reject> {
    let (level, _) = facility(&state.provinces, &state.rails, &job).expect("시설이다");
    if level >= goal {
        return Ok(false);
    }
    match faction.works.iter_mut().find(|w| w.job.same_facility(&job)) {
        Some(work) => *work.job.goal().expect("시설이다") = goal,
        None => start(faction, job)?,
    }
    Ok(true)
}

fn build(
    world: &World,
    state: &State,
    faction: FactionId,
    next: &mut FactionState,
    facility: Build,
    provinces: &[ProvinceId],
    level: u8,
) -> Result<(), Reject> {
    let rules = &world.rules.economy;
    let table = match facility {
        Build::Factory => &rules.factory_build.cost,
        Build::Hub => &rules.hub_build.cost,
    };
    // 같은 칸을 한없이 되풀이해 적어 서버에 헛일을 시키지 못한다.
    if provinces.len() > world.provinces.len() {
        return Err(Reject::Malformed);
    }
    let mut seen = BTreeSet::new();
    // 그 사이에 빼앗긴 칸은 건너뛴다. 남는 칸이 없으면 거부한다.
    let ours = |p: &&ProvinceId| {
        let province = state.provinces.get(p.index());
        province.is_some_and(|s| s.controller == Some(faction)) && world.passable(**p)
    };
    let mut sites = provinces.iter().filter(ours).peekable();
    if sites.peek().is_none() {
        return Err(Reject::InvalidSite);
    }
    if usize::from(level) > table.len() {
        return Err(Reject::MaxLevel);
    }
    let mut any = false;
    for &at in sites.filter(|&&p| seen.insert(p)) {
        let job = match facility {
            Build::Factory => Job::Factory { at, level },
            Build::Hub => Job::Hub { at, level },
        };
        any |= raise_goal(state, next, job, level)?;
    }
    any.then_some(()).ok_or(Reject::MaxLevel)
}

fn build_rail(
    world: &World,
    state: &State,
    faction: FactionId,
    next: &mut FactionState,
    route: &[ProvinceId],
    level: u8,
) -> Result<(), Reject> {
    let ours = |p: &ProvinceId| {
        let province = state.provinces.get(p.index());
        province.is_some_and(|s| s.controller == Some(faction))
    };
    if route.len() > world.provinces.len() {
        return Err(Reject::Malformed);
    }
    if route.len() < 2 || !route.iter().all(ours) {
        return Err(Reject::InvalidSite);
    }
    let joined = |pair: &[ProvinceId]| {
        world.edge_cost(pair[0], pair[1]).is_some() && world.passable(pair[0])
    };
    if !route.windows(2).all(joined) {
        return Err(Reject::InvalidRoute);
    }
    if usize::from(level) > world.rules.economy.rail_build.cost.len() {
        return Err(Reject::MaxLevel);
    }
    let mut any = false;
    let mut seen = BTreeSet::new();
    for pair in route.windows(2) {
        let (a, b) = (pair[0].min(pair[1]), pair[0].max(pair[1]));
        if !seen.insert((a, b)) {
            continue;
        }
        any |= raise_goal(state, next, Job::Rail { a, b, level }, level)?;
    }
    any.then_some(()).ok_or(Reject::MaxLevel)
}
