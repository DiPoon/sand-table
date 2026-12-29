//! 짓고 만들고 철거하는 일(economy.md §2): 시설의 건설과 증설, 철거, 사단의 창설.
//!
//! 일([`Work`]) 하나는 생산품을 받는 곳 하나다(철거는 시간만 든다). 제 칸의 재고에서 얼마나 받는지는
//! 경제 단계가 정하고(`economy`), 여기는 일을 맡기고 거두는 명령과, 받은 만큼 나아가고 끝내는
//! 것을 다룬다.
//!
//! **시설의 진행량은 일이 아니라 칸과 변에 남는다.** 그래서 취소하거나 빼앗겨도 사라지지 않고,
//! 다시 짓거나 새 주인이 이어 짓는다. 창설과 철거의 진행량은 일에 딸려 있어 함께 사라진다.

use alloc::collections::BTreeMap;
use alloc::vec::Vec;

use crate::command::{Build, Order, RejectReason as Reject};
use crate::id::{Among, ArmyId, FactionId, ProvinceId, UnitTypeId, WorkId};
use crate::naval::Waters;
use crate::state::{Division, FactionState, ProvinceState, Rail, State};
use crate::world::{BuildRules, EconomyRules, World};

/// 한 진영이 벌여 둘 수 있는 일의 수. 놀이의 규칙이 아니라, 상태와 뷰가 한없이 커지지 않게 하는 울타리다. 사람이 넓게
/// 칠해도 닿지 않을 만큼 넉넉하게 둔다. 일마다 틱에 드는 것은 칸 하나를 보는 것뿐이다.
pub const MAX_WORKS: usize = 400;

/// 짓거나 철거하는 명령 하나에 적는 칸(철도는 변)의 최대 수. 이보다 많이 벌일 수는 없으므로 더 적을 까닭이 없다.
pub const MAX_SITES: usize = MAX_WORKS;

/// 한 진영이 한 틱에 짓고 만들고 철거하는 명령들에 적는 곳의 합. 거부된 명령의 것도 센다. 적힌 곳마다 걸린 일을
/// 훑으므로, 이것이 없으면 한도 안의 명령으로도 틱이 수십 ms 늘어난다.
pub const MAX_SITES_A_TICK: usize = 1000;

/// 명령 하나로 만드는 사단의 최대 수.
pub const MAX_RAISED_AT_ONCE: u8 = 20;

/// 맡겨 둔 일 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Work {
    /// 진영 안의 번호.
    pub id: WorkId,
    /// 무엇을 하는가.
    pub job: Job,
    /// 자동 생산 목록이 시켰으면 그 표지. 손으로 시킨 일이면 없다.
    pub by: Option<ByList>,
    /// 시킨 뒤에 플레이어가 멈추거나, 이어 하게 하거나, 목표를 바꿨는가. 목록은 그런 일을 더 고치지 않는다.
    pub touched: bool,
    /// 누가 멈춰 두었거나 이어 하게 했는가.
    pub hold: Hold,
    /// 마지막 경제 단계에서 받은 생산품(1,000분의 1 단위).
    pub received: i64,
}

impl Work {
    /// 멈춰 있는가. 멈춘 일은 생산품을 받지 않는다.
    pub fn paused(&self) -> bool {
        self.hold.paused()
    }

    /// 목록이 시켰고 플레이어가 손대지 않은 일인가. 목록은 이런 일만 고치고 거둔다.
    pub fn of_list(&self) -> bool {
        self.by.is_some() && !self.touched
    }
}

/// 자동 생산 목록(economy.md §12)이 낸 명령에 붙는 표지.
///
/// 목록은 참모의 것이고 서버는 그 뜻을 모른다. 목록이 시킨 일과 손으로 시킨 일을 나중에도 가릴 수 있게 일에 옮겨 적고,
/// 그 진영의 뷰에 그대로 실어 줄 뿐이다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ByList {
    /// 목록의 어느 줄이 시켰는가. 멈추는 명령이면 멈춘 까닭이다.
    pub mark: u32,
    /// 철도로 무엇을 이으려는가. 참모가 읽는 칸 번호다.
    pub aim: [Option<ProvinceId>; 2],
}

/// 일을 누가 멈춰 두었거나 이어 하게 했는가.
///
/// 목록이 멈춘 것은 목록이 잇는다. 플레이어가 멈추거나 잇게 한 것은 목록이 바꾸지 않는다.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Hold {
    /// 아무도. 하던 대로 한다.
    #[default]
    None,
    /// 플레이어가 멈췄다.
    ByHand,
    /// 목록이 멈췄다. 까닭은 목록이 안다([`ByList::mark`]).
    ByList(u32),
    /// 플레이어가 이어 하게 했다. 목록이 다시 멈추지 않는다.
    LetGo,
}

impl Hold {
    /// 멈춰 있는가.
    pub fn paused(self) -> bool {
        matches!(self, Self::ByHand | Self::ByList(_))
    }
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
    /// 시설을 한 레벨씩 내려 없앤다. 생산품이 들지 않고 시간이 든다.
    Demolish {
        /// 무엇을.
        what: Structure,
        /// 지금 레벨에 들인 틱.
        ticks: i64,
    },
}

/// 칸이나 변에 놓인 시설 하나.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Structure {
    /// 칸의 생산 시설.
    Factory(ProvinceId),
    /// 칸의 보급 허브.
    Hub(ProvinceId),
    /// 두 칸 사이의 철도. 번호가 작은 쪽이 앞이다.
    Rail(ProvinceId, ProvinceId),
}

impl Structure {
    /// 놓인 칸. 철도는 양 끝이다.
    pub fn sites(self) -> (ProvinceId, Option<ProvinceId>) {
        match self {
            Self::Factory(at) | Self::Hub(at) => (at, None),
            Self::Rail(a, b) => (a, Some(b)),
        }
    }
}

impl Job {
    /// 일하는 칸. 철도는 양 끝이다.
    pub fn sites(&self) -> (ProvinceId, Option<ProvinceId>) {
        match *self {
            Self::Factory { at, .. } | Self::Hub { at, .. } | Self::Raise { at, .. } => (at, None),
            Self::Rail { a, b, .. } => (a, Some(b)),
            Self::Demolish { what, .. } => what.sites(),
        }
    }

    /// 일하는 칸이 모두 조건에 맞는가.
    pub(crate) fn all_sites(&self, fits: impl Fn(ProvinceId) -> bool) -> bool {
        let (a, b) = self.sites();
        fits(a) && b.is_none_or(fits)
    }

    /// 짓거나 철거하는 시설. 창설이면 없다.
    pub fn structure(&self) -> Option<Structure> {
        match *self {
            Self::Factory { at, .. } => Some(Structure::Factory(at)),
            Self::Hub { at, .. } => Some(Structure::Hub(at)),
            Self::Rail { a, b, .. } => Some(Structure::Rail(a, b)),
            Self::Demolish { what, .. } => Some(what),
            Self::Raise { .. } => None,
        }
    }

    fn goal(&mut self) -> Option<&mut u8> {
        match self {
            Self::Factory { level, .. } | Self::Hub { level, .. } | Self::Rail { level, .. } => {
                Some(level)
            }
            Self::Raise { .. } | Self::Demolish { .. } => None,
        }
    }
}

/// 시설 하나: 지금 레벨과, 다음 레벨까지 쌓인 진행량.
fn facility(provinces: &[ProvinceState], rails: &[Rail], what: Structure) -> (u8, i64) {
    match what {
        Structure::Factory(at) => {
            let p = &provinces[at.index()];
            (p.factory, p.factory_work)
        }
        Structure::Hub(at) => {
            let p = &provinces[at.index()];
            (p.hub, p.hub_work)
        }
        Structure::Rail(a, b) => rails
            .binary_search_by_key(&(a, b), |r| (r.a, r.b))
            .map_or((0, 0), |i| (rails[i].level, rails[i].work)),
    }
}

/// 이번 틱에 받을 수 있는 생산품: 남은 양과 틱당 최대 진행량 가운데 작은 것. 철거는 받지 않는다.
pub(crate) fn need(world: &World, provinces: &[ProvinceState], rails: &[Rail], job: &Job) -> i64 {
    let rules = &world.rules.economy;
    let (what, build) = match *job {
        Job::Raise {
            unit_type,
            progress,
            ..
        } => {
            let unit = world.unit_type(unit_type);
            return (unit.raise_cost - progress).min(unit.raise_pace);
        }
        Job::Demolish { .. } => return 0,
        Job::Factory { at, .. } => (Structure::Factory(at), &rules.factory_build),
        Job::Hub { at, .. } => (Structure::Hub(at), &rules.hub_build),
        Job::Rail { a, b, .. } => (Structure::Rail(a, b), &rules.rail_build),
    };
    let (level, work) = facility(provinces, rails, what);
    (build.cost[usize::from(level)] - work).min(build.pace)
}

/// 이 칸에 허브를 짓는 일이 이번 틱에 더 받을 수 있는 양. 짓고 있지 않거나 멈춰 두었으면 없다.
pub(crate) fn hub_share(
    world: &World,
    province: &ProvinceState,
    books: &FactionState,
    at: ProvinceId,
) -> Option<i64> {
    let here = |w: &&Work| matches!(w.job, Job::Hub { at: site, .. } if site == at);
    let work = books.works.iter().find(here).filter(|w| !w.paused())?;
    let rules = &world.rules.economy.hub_build;
    let left = rules.cost[usize::from(province.hub)] - province.hub_work;
    Some(left.min(rules.pace - work.received).max(0))
}

/// 배에서 내린 `amount`를 이 해안에 허브를 짓는 일에 바로 넣는다. 다 지어지면 이번 틱에 항구가 된다.
pub(crate) fn land(
    world: &World,
    state: &mut State,
    faction: FactionId,
    at: ProvinceId,
    amount: i64,
) {
    let rules = &world.rules.economy.hub_build;
    let books = &mut state.factions[faction.index()];
    books.built += amount;
    let province = &mut state.provinces[at.index()];
    books.works.retain_mut(|work| {
        let Job::Hub { at: site, level } = work.job else {
            return true;
        };
        if site != at {
            return true;
        }
        work.received += amount;
        province.hub_work += amount;
        if province.hub_work >= rules.cost[usize::from(province.hub)] {
            province.hub += 1;
            province.hub_work = 0;
        }
        province.hub < level
    });
}

/// 한 진영의 일들이 받은 만큼 나아간다. 다음 레벨에 닿은 시설은 그 레벨이 되고, 목표에 닿은 일은 끝난다.
/// 다 만든 사단은 틱이 끝날 때 나온다([`muster`]). 철거가 생산 시설을 줄였으면 참이다.
pub(crate) fn progress(
    world: &World,
    state: &mut State,
    faction: FactionId,
    embattled: &[bool],
) -> bool {
    let rules = &world.rules.economy;
    let State {
        provinces,
        rails,
        factions,
        ..
    } = state;
    let works = &mut factions[faction.index()].works;
    let (mut razed_factory, mut razed_hub) = (false, false);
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
        let open = work.job.all_sites(|p| !embattled[p.index()]);
        match &mut work.job {
            Job::Factory { at, level } => {
                let p = &mut provinces[at.index()];
                let work = &mut p.factory_work;
                advance(&mut p.factory, work, &rules.factory_build, *level)
            }
            Job::Hub { at, level } => {
                let p = &mut provinces[at.index()];
                advance(&mut p.hub, &mut p.hub_work, &rules.hub_build, *level)
            }
            Job::Rail { a, b, level } => {
                if amount == 0 {
                    return true; // 손대지 않은 변에는 철도의 기록도 없다
                }
                let (a, b) = (*a, *b);
                let at = rails.binary_search_by_key(&(a, b), |r| (r.a, r.b));
                let at = at.unwrap_or_else(|at| {
                    let (level, work) = (0, 0);
                    rails.insert(at, Rail { a, b, level, work });
                    at
                });
                let rail = &mut rails[at];
                advance(&mut rail.level, &mut rail.work, &rules.rail_build, *level)
            }
            Job::Raise { progress, .. } => {
                *progress += amount;
                true
            }
            Job::Demolish { what, ticks } => {
                if work.hold.paused() || !open {
                    return true;
                }
                *ticks += 1;
                if *ticks < rules.demolish_ticks {
                    return true;
                }
                *ticks = 0;
                let left = lower(rules, provinces, rails, *what);
                razed_factory |= matches!(what, Structure::Factory(_));
                razed_hub |= matches!(what, Structure::Hub(_)) && left == 0;
                left > 0
            }
        }
    });
    if razed_hub {
        // 허브가 없어진 칸에서는 더 만들지 못한다. 이 틱에 다 받은 것은 나온다.
        works.retain(|w| match w.job {
            Job::Raise {
                at,
                unit_type,
                progress,
                ..
            } => provinces[at.index()].hub > 0 || progress >= world.unit_type(unit_type).raise_cost,
            _ => true,
        });
    }
    razed_factory
}

/// 시설을 한 레벨 내리고 남은 레벨을 돌려준다. 거기 쌓인 진행량과, 작아진 허브가 담지 못하는 재고는
/// 사라진다.
fn lower(
    rules: &EconomyRules,
    provinces: &mut [ProvinceState],
    rails: &mut Vec<Rail>,
    what: Structure,
) -> u8 {
    match what {
        Structure::Factory(at) => {
            let p = &mut provinces[at.index()];
            p.factory -= 1;
            p.factory_work = 0;
            p.factory
        }
        Structure::Hub(at) => {
            let p = &mut provinces[at.index()];
            p.hub -= 1;
            p.hub_work = 0;
            p.stock = p.stock.min(rules.storage(p.hub));
            p.hub
        }
        Structure::Rail(a, b) => {
            let at = rails.binary_search_by_key(&(a, b), |r| (r.a, r.b));
            let at = at.expect("철거하는 철도는 놓여 있다");
            rails[at].level -= 1;
            rails[at].work = 0;
            let left = rails[at].level;
            if left == 0 {
                rails.remove(at);
            }
            left
        }
    }
}

/// 주인이 바뀐 칸의 일을 거둔다. 시설의 진행량은 칸과 변에 남고, 창설과 철거의 진행량은 사라진다.
pub(crate) fn release_lost(provinces: &[ProvinceState], factions: &mut [FactionState]) {
    for (index, faction) in factions.iter_mut().enumerate() {
        let owner = Some(FactionId::from_index(index));
        faction.works.retain(|w| {
            w.job
                .all_sites(|p| provinces[p.index()].controller == owner)
        });
    }
}

/// 이 진영의 일이 모두 제 칸에 있는가. 칸의 주인을 바꾸는 쪽이 지키는 약속이다([`release_lost`]).
pub(crate) fn all_at_home(state: &State, faction: FactionId) -> bool {
    let mut works = state.factions[faction.index()].works.iter();
    works.all(|w| w.job.all_sites(|p| state.controller(p) == Some(faction)))
}

/// 다 만든 사단을 내보낸다. 병력은 가득 차 있고 조직력은 0이다. 틱의 맨 끝에 하므로 나온 틱에는
/// 싸우지도 회복하지도 않는다. 군함은 그 항구의 앞바다에 나온다.
pub(crate) fn muster(world: &World, state: &mut State) {
    // 이 틱에 함께 나오는 군함은 서로의 자리에 닿지 않는다.
    let waters = Waters::of(world, &state.divisions);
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
            let ship = world.unit_type(unit_type).naval;
            let sea = ship.then(|| waters.way_out(world, at, faction)).flatten();
            let at = sea.unwrap_or(at);
            let division = recruit(
                world,
                &mut state.factions[index],
                faction,
                at,
                unit_type,
                army,
            );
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
    let name = match unit.naval {
        true => alloc::format!("{} {number}호", unit.name),
        false => alloc::format!("제{number}{}사단", unit.name),
    };
    Division {
        id,
        faction,
        unit_type,
        name,
        location: at,
        strength: unit.max_strength,
        org: 0,
        received: 0,
        retreating: false,
        role: None,
        entry: None,
        path: Default::default(),
        progress: 0,
        army,
        raided: false,
    }
}

/// 이 명령에 적힌, 하나하나 찾아봐야 하는 곳의 수.
pub(crate) fn sites(order: &Order) -> usize {
    match order {
        Order::Build { provinces, .. } | Order::Demolish { provinces, .. } => provinces.len(),
        Order::BuildRail { route, .. } | Order::DemolishRail { route } => route.len(),
        _ => 1,
    }
}

/// 짓고 만들고 철거하는 명령을 검증하고, 적용한 뒤의 일을 돌려준다. 상태는 바꾸지 않는다.
///
/// `books`는 먼저 접수한 명령까지 적용한 진영의 장부다. 먼저 접수한 것이 없으면 지금 것이다.
pub(crate) fn check(
    world: &World,
    state: &State,
    faction: FactionId,
    books: &FactionState,
    order: &Order,
) -> Result<FactionState, Reject> {
    let mut next = books.clone();
    match order {
        Order::Build {
            facility,
            provinces,
            level,
            by,
        } => {
            let goal = Goal {
                level: *level,
                by: *by,
            };
            build(world, state, faction, &mut next, *facility, provinces, goal)?;
        }
        Order::BuildRail { route, level, by } => {
            let goal = Goal {
                level: *level,
                by: *by,
            };
            build_rail(world, state, faction, &mut next, route, goal)?;
        }
        Order::Raise {
            at,
            unit_type,
            army,
            count,
            by,
        } => {
            if unit_type.index() >= world.unit_types.len()
                || !(1..=MAX_RAISED_AT_ONCE).contains(count)
            {
                return Err(Reject::Malformed);
            }
            // 군함은 군단에 들지 않는다.
            let ship = world.unit_type(*unit_type).naval;
            if ship && army.is_some() {
                return Err(Reject::Malformed);
            }
            // 교전은 화면과 같은 것([`State::embattled`])을 본다. 접수할 때와 적용할 때가 같다.
            let operating = state.provinces.get(at.index()).is_some_and(|p| {
                p.controller == Some(faction) && p.hub > 0 && !state.is_embattled(*at)
            });
            if !operating {
                return Err(Reject::NoHub);
            }
            if ship && !world.is_harbor(*at) {
                return Err(Reject::NoPort);
            }
            // 군단이 있는지는 부르는 쪽이 본다([`corps::known`]): 같은 틱에 먼저 접수한 해체까지 센다.
            for _ in 0..*count {
                let job = Job::Raise {
                    at: *at,
                    unit_type: *unit_type,
                    army: army.map(|corps| corps.id),
                    progress: 0,
                };
                start(&mut next, job, *by)?;
            }
        }
        Order::PauseWorks { works, paused, by } => {
            let mut named = known(&next, works)?;
            for work in next.works.iter_mut().filter(|w| named.has(&w.id)) {
                hold(work, *paused, *by);
            }
        }
        Order::CancelWorks { works, by } => {
            let mut named = known(&next, works)?;
            // 목록은 제 일만 거둔다.
            let spared = |w: &Work| by.is_some() && !w.of_list();
            next.works.retain(|w| !named.has(&w.id) || spared(w));
        }
        Order::Demolish {
            facility,
            provinces,
        } => demolish(state, faction, &mut next, *facility, provinces)?,
        Order::DemolishRail { route } => {
            demolish_rail(world, state, faction, &mut next, route)?;
        }
        _ => return Err(Reject::Malformed),
    }
    Ok(next)
}

/// 명령에 적힌 일들. 오름차순이 아니거나 지금 있는 일이 하나도 없으면 거부한다.
fn known<'a>(faction: &FactionState, works: &'a [WorkId]) -> Result<Among<'a, WorkId>, Reject> {
    if works.len() > MAX_WORKS {
        return Err(Reject::Malformed);
    }
    let named = Among::new(works)?;
    let mut look = named.clone();
    let any = faction.works.iter().any(|w| look.has(&w.id));
    any.then_some(named).ok_or(Reject::UnknownWork)
}

/// 일 하나를 멈추거나 이어 한다. 목록이 낸 것이면 플레이어가 멈추거나 이은 일은 그대로 둔다.
fn hold(work: &mut Work, paused: bool, by: Option<ByList>) {
    match (by, paused) {
        (None, paused) => {
            work.hold = if paused { Hold::ByHand } else { Hold::LetGo };
            work.touched = true;
        }
        (Some(by), true) if matches!(work.hold, Hold::None | Hold::ByList(_)) => {
            work.hold = Hold::ByList(by.mark);
        }
        (Some(_), false) if matches!(work.hold, Hold::ByList(_)) => work.hold = Hold::None,
        (Some(_), _) => {}
    }
}

fn start(faction: &mut FactionState, job: Job, by: Option<ByList>) -> Result<(), Reject> {
    if faction.works.len() >= MAX_WORKS {
        return Err(Reject::WorksFull);
    }
    // 번호는 거둬도 다시 쓰지 않는다. 다 썼으면 멈추지 않고 거부한다.
    let number = faction.last_work.checked_add(1);
    faction.last_work = number.ok_or(Reject::WorksFull)?;
    faction.works.push(Work {
        id: WorkId(faction.last_work),
        job,
        by,
        touched: false,
        hold: Hold::None,
        received: 0,
    });
    Ok(())
}

/// 이만큼까지 적은 명령은 표를 만들지 않고 일을 훑는다. 일 400개의 표를 만드는 값이 스무 곳쯤을 훑는 값과 같다.
const FEW_SITES: usize = 24;

/// 시설로 벌여 둔 일을 찾는다. 칸을 많이 적은 명령이 칸마다 일을 모두 훑지 않게 표를 한 번 만들어 둔다. 몇 곳만 적은
/// 명령에는 만들지 않는다: 그런 명령을 쏟아부으면 명령마다 표를 새로 만드는 값이 더 크다.
struct Sites(Option<BTreeMap<Structure, WorkId>>);

impl Sites {
    /// `listed`곳을 적은 명령을 위한 것.
    fn of(faction: &FactionState, listed: usize) -> Self {
        if listed <= FEW_SITES {
            return Self(None);
        }
        let works = faction.works.iter();
        let sites = works.filter_map(|w| Some((w.job.structure()?, w.id)));
        Self(Some(sites.collect()))
    }

    /// 이 시설의 일의 칸 번호. 일은 번호 순이고, 한 시설에 하나뿐이다.
    fn find(&self, faction: &FactionState, what: Structure) -> Option<usize> {
        let works = &faction.works;
        match &self.0 {
            Some(sites) => works.binary_search_by_key(sites.get(&what)?, |w| w.id).ok(),
            None => works.iter().position(|w| w.job.structure() == Some(what)),
        }
    }

    fn start(
        &mut self,
        faction: &mut FactionState,
        what: Structure,
        job: Job,
        by: Option<ByList>,
    ) -> Result<(), Reject> {
        start(faction, job, by)?;
        if let Some(sites) = &mut self.0 {
            sites.insert(what, WorkId(faction.last_work));
        }
        Ok(())
    }

    fn remove(&mut self, faction: &mut FactionState, what: Structure, at: usize) {
        faction.works.remove(at);
        if let Some(sites) = &mut self.0 {
            sites.remove(&what);
        }
    }
}

/// 어느 레벨까지, 누가 짓게 하는가.
#[derive(Clone, Copy)]
struct Goal {
    level: u8,
    by: Option<ByList>,
}

/// 시설 하나를 목표 레벨까지 짓게 한다. 이미 짓고 있으면 목표만 바꾸고, 철거하고 있으면 그만둔다(지금이 목표
/// 레벨이면 그것으로 끝이다). 할 것이 없으면 거짓이다.
///
/// 목록이 낸 것이면(`by`) 손으로 시켰거나 손댄 일과 철거는 그대로 둔다. 플레이어가 바란 것이 먼저다.
fn raise_goal(
    state: &State,
    faction: &mut FactionState,
    sites: &mut Sites,
    job: Job,
    goal: Goal,
) -> Result<bool, Reject> {
    let Goal { level: goal, by } = goal;
    let what = job.structure().expect("시설이다");
    let known = sites.find(faction, what);
    if by.is_some() && known.is_some_and(|at| !faction.works[at].of_list()) {
        return Ok(false);
    }
    let level = facility(&state.provinces, &state.rails, what).0;
    if level >= goal {
        let razing = |&at: &usize| matches!(faction.works[at].job, Job::Demolish { .. });
        let razing = known.filter(razing).filter(|_| level == goal);
        if let Some(at) = razing {
            sites.remove(faction, what, at);
        }
        return Ok(razing.is_some());
    }
    let Some(at) = known else {
        sites.start(faction, what, job, by)?;
        return Ok(true);
    };
    let work = &mut faction.works[at];
    match work.job.goal() {
        Some(level) => {
            let changed = *level != goal;
            *level = goal;
            match by {
                Some(_) => work.by = by,
                None => work.touched |= changed,
            }
        }
        None => {
            sites.remove(faction, what, at);
            sites.start(faction, what, job, by)?;
        }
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
    goal: Goal,
) -> Result<(), Reject> {
    let level = goal.level;
    let rules = &world.rules.economy;
    let table = match facility {
        Build::Factory => &rules.factory_build.cost,
        Build::Hub => &rules.hub_build.cost,
    };
    // 같은 칸을 두 번 적어도 두 번째는 바꾸는 것이 없다. 많이 적어 서버에 헛일을 시키지는 못한다.
    if provinces.len() > MAX_SITES || level == 0 {
        return Err(Reject::Malformed);
    }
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
    let mut known = Sites::of(next, provinces.len());
    for &at in sites {
        let job = match facility {
            Build::Factory => Job::Factory { at, level },
            Build::Hub => Job::Hub { at, level },
        };
        any |= raise_goal(state, next, &mut known, job, goal)?;
    }
    any.then_some(()).ok_or(Reject::MaxLevel)
}

fn build_rail(
    world: &World,
    state: &State,
    faction: FactionId,
    next: &mut FactionState,
    route: &[ProvinceId],
    goal: Goal,
) -> Result<(), Reject> {
    let level = goal.level;
    let ours = |p: &ProvinceId| {
        let province = state.provinces.get(p.index());
        province.is_some_and(|s| s.controller == Some(faction))
    };
    if route.len() > MAX_SITES + 1 || level == 0 {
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
    let mut known = Sites::of(next, route.len());
    for pair in route.windows(2) {
        let (a, b) = (pair[0].min(pair[1]), pair[0].max(pair[1]));
        let job = Job::Rail { a, b, level };
        any |= raise_goal(state, next, &mut known, job, goal)?;
    }
    any.then_some(()).ok_or(Reject::MaxLevel)
}

fn demolish(
    state: &State,
    faction: FactionId,
    next: &mut FactionState,
    facility: Build,
    provinces: &[ProvinceId],
) -> Result<(), Reject> {
    if provinces.len() > MAX_SITES {
        return Err(Reject::Malformed);
    }
    let structure = match facility {
        Build::Factory => Structure::Factory,
        Build::Hub => Structure::Hub,
    };
    let mut any = false;
    let mut known = Sites::of(next, provinces.len());
    for &at in provinces {
        let ours = state.provinces.get(at.index());
        if ours.is_some_and(|p| p.controller == Some(faction)) {
            any |= raze(state, next, &mut known, structure(at))?;
        }
    }
    any.then_some(()).ok_or(Reject::InvalidSite)
}

fn demolish_rail(
    world: &World,
    state: &State,
    faction: FactionId,
    next: &mut FactionState,
    route: &[ProvinceId],
) -> Result<(), Reject> {
    if route.len() > MAX_SITES + 1 {
        return Err(Reject::Malformed);
    }
    let ours = |p: &ProvinceId| {
        let province = state.provinces.get(p.index());
        province.is_some_and(|s| s.controller == Some(faction))
    };
    if route.len() < 2 || !route.iter().all(ours) {
        return Err(Reject::InvalidSite);
    }
    if !route
        .windows(2)
        .all(|pair| world.edge(pair[0], pair[1]).is_some())
    {
        return Err(Reject::InvalidRoute);
    }
    let mut any = false;
    let mut known = Sites::of(next, route.len());
    for pair in route.windows(2) {
        let (a, b) = (pair[0].min(pair[1]), pair[0].max(pair[1]));
        any |= raze(state, next, &mut known, Structure::Rail(a, b))?;
    }
    any.then_some(()).ok_or(Reject::InvalidSite)
}

/// 시설 하나를 철거하게 한다. 짓고 있으면 그만둔다. 시설이 없으면 거짓이다.
fn raze(
    state: &State,
    faction: &mut FactionState,
    sites: &mut Sites,
    what: Structure,
) -> Result<bool, Reject> {
    if facility(&state.provinces, &state.rails, what).0 == 0 {
        return Ok(false);
    }
    match sites.find(faction, what) {
        Some(at) if matches!(faction.works[at].job, Job::Demolish { .. }) => return Ok(true),
        Some(at) => sites.remove(faction, what, at),
        None => {}
    }
    sites.start(faction, what, Job::Demolish { what, ticks: 0 }, None)?;
    Ok(true)
}
