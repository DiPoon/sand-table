//! 엔진: 검증(`validate`)과 한 틱 진행(`step`). tick.md §1의 두 진입점이다.

use alloc::collections::VecDeque;
use alloc::vec;
use alloc::vec::Vec;

use crate::combat::{self, CombatScratch};
use crate::command::{Command, Death, MAX_PATH, Order, RejectReason, Rejection, StepResult};
use crate::economy;
use crate::id::{ArmyId, DivisionId, FactionId, ProvinceId};
use crate::lifecycle;
use crate::movement;
use crate::occupancy::Occupancy;
use crate::occupation;
use crate::operations::{self, OperationsScratch};
use crate::orders;
use crate::path::Pathfinder;
use crate::recovery;
use crate::state::{Army, Assignment, Division, FactionState, ProvinceState, Rail, State};
use crate::verdict::{self, Defeat};
use crate::works;
use crate::world::{EconomyRules, World};

/// 세계 하나에서 판을 진행하는 엔진.
///
/// 엔진은 [`World`]를 가지고(소유하고), 틱마다 다시 쓰는 임시 버퍼를 든다. 버퍼는 결과에
/// 영향이 없다: 같은 세계의 엔진 둘은 같은 상태에서
/// 늘 같은 상태를 낸다. 상태([`State`])는 엔진 밖에 있고, `step`이 `&mut`로 빌려 고친다.
pub struct Engine {
    world: World,
    pathfinder: Pathfinder,
    occupancy: Occupancy,
    combat: CombatScratch,
    operations: OperationsScratch,
    /// 작전의 대상을 칸의 주인이 바뀔 때마다 고치는가. 끄는 것은 견주는 검사뿐이다.
    tracks_each_capture: bool,
}

/// 검증을 통과한 명령에서 적용할 것.
enum Accepted {
    /// 이동 명령: 어느 사단(칸 번호)이 어떤 경로를 받는가. 경로가 비어 있으면 멈추라는 명령이다.
    Move {
        division: usize,
        path: VecDeque<ProvinceId>,
    },
    /// 들를 곳을 하나 더 쌓는다.
    Append {
        division: usize,
        destination: ProvinceId,
    },
    /// 짓고 만드는 명령을 적용한 뒤의 진영.
    Works(FactionState),
    /// 군에 내린 명령. 명령 그대로 [`orders::apply`]가 적용한다.
    Operation(Vec<Army>),
    /// 항복.
    Surrender,
}

impl Engine {
    /// 세계를 받아 엔진을 만든다.
    pub fn new(world: World) -> Self {
        let provinces = world.provinces.len();
        let factions = world.factions.len();
        Self {
            pathfinder: Pathfinder::new(provinces),
            occupancy: Occupancy::new(provinces, factions),
            combat: CombatScratch::new(provinces),
            operations: OperationsScratch::new(),
            tracks_each_capture: true,
            world,
        }
    }

    /// 작전의 대상과 완료를 틱의 끝에 한 번만 고치게 한다. 틱이 끝난 전황만 보는 참모와 견주는 검사만
    /// 쓴다(operations.md).
    #[cfg(feature = "testkit")]
    pub fn track_at_end_of_tick(&mut self) {
        self.tracks_each_capture = false;
    }

    /// 엔진의 세계.
    pub fn world(&self) -> &World {
        &self.world
    }

    /// 시나리오의 처음 상태를 만든다. 사단과 군은 시나리오에 적힌 순서로 번호 1, 2, …를
    /// 받는다. 군단에는 처음에 명령이 없다. 사단은 최대 병력으로 시작하고, 허브마다 최대 저장량에
    /// 시나리오의 비율을 곱한 만큼 생산품이 쌓여 있다.
    pub fn initial_state(&mut self, seed: u64) -> State {
        let world = &self.world;
        let provinces = world
            .initial_control
            .iter()
            .zip(&world.provinces)
            .map(|(&controller, province)| {
                let storage =
                    EconomyRules::at_level(&world.rules.economy.hub_storage, province.hub);
                ProvinceState {
                    controller,
                    in_battle: false,
                    factory: province.factory,
                    hub: province.hub,
                    factory_work: 0,
                    hub_work: 0,
                    stock: storage * world.initial_stock / 1000,
                    load: 0,
                }
            })
            .collect();
        // 간선은 양쪽 프로빈스에 하나씩 있다. 번호가 작은 쪽에서 한 번만 센다.
        let rails = world
            .provinces
            .iter()
            .enumerate()
            .flat_map(|(index, province)| {
                let a = ProvinceId::from_index(index);
                let forward = province.edges.iter().filter(move |edge| a < edge.to);
                forward.filter_map(move |edge| {
                    Some(Rail {
                        a,
                        b: edge.to,
                        level: edge.rail?,
                        work: 0,
                        flow: 0,
                    })
                })
            })
            .collect();
        let divisions = world
            .initial_divisions
            .iter()
            .zip(1..)
            .map(|(init, id)| {
                let unit = world.unit_type(init.unit_type);
                Division {
                    id: DivisionId(id),
                    faction: init.faction,
                    unit_type: init.unit_type,
                    name: init.name.clone(),
                    location: init.location,
                    strength: unit.max_strength,
                    org: unit.max_org,
                    supply: 0,
                    shortage: None,
                    received: 0,
                    retreating: false,
                    role: None,
                    entry: None,
                    path: VecDeque::new(),
                    waypoints: Vec::new(),
                    progress: 0,
                    army: init.army,
                    post: None,
                    assignment: Assignment::Idle,
                    planning: 0,
                }
            })
            .collect::<Vec<_>>();
        let armies = world
            .armies
            .iter()
            .enumerate()
            .map(|(index, init)| {
                let mut army = Army::new(
                    ArmyId::from_index(index),
                    init.faction,
                    init.name.clone(),
                    false,
                );
                army.commander = init.commander;
                army
            })
            .collect();
        let faction = FactionState {
            raised: vec![0; world.unit_types.len()],
            ..FactionState::default()
        };
        let factions = vec![faction; world.factions.len()];
        let mut state = State {
            tick: 0,
            seed,
            provinces,
            rails,
            divisions,
            armies,
            factions,
        };

        economy::mark_supply(world, &mut state);
        state
    }

    /// 명령을 지금 상태에 대고 검증한다. 상태는 바꾸지 않는다(protocol.md §4).
    ///
    /// 경로 찾기의 임시 버퍼를 쓰므로 엔진은 `&mut`로 빌린다.
    pub fn validate(&mut self, state: &State, command: &Command) -> Result<(), RejectReason> {
        self.check(state, command).map(|_| ())
    }

    /// 다음 틱의 기존 접수분을 반영해 명령을 검사한다. 사단 이동은 현 위치를 기준으로 하고,
    /// 쌓는 이동은 먼저 접수한 이동 뒤에 쌓는 것으로 본다.
    pub fn validate_pending<'a>(
        &mut self,
        state: &State,
        command: &Command,
        pending: impl Iterator<Item = &'a Command>,
    ) -> Result<(), RejectReason> {
        still_playing(state, command.faction)?;
        if let &Order::MoveNext {
            division,
            destination,
        } = &command.order
        {
            let pending = pending.filter(|c| c.faction == command.faction);
            return self
                .check_next(state, command.faction, division, destination, pending)
                .map(|_| ());
        }
        if command.order.plans_works() {
            let mut planned = None;
            let pending = pending.filter(|c| c.faction == command.faction && c.order.plans_works());
            for earlier in pending {
                self.plan_works(state, earlier, &mut planned)?;
            }
            return self.plan_works(state, command, &mut planned);
        }
        if !command.order.organizes() {
            return self.validate(state, command);
        }
        orders::check(
            &self.world,
            state,
            command.faction,
            &command.order,
            pending
                .filter(|c| c.faction == command.faction)
                .map(|c| &c.order),
        )
        .map(|_| ())
    }

    /// 짓고 만드는 명령과 받는 차례의 명령([`Order::plans_works`])을, 같은 진영이 이 틱에 먼저
    /// 접수한 것까지 적용한 장부에 대고 검사한다. 그래서 멈춰 둔 채로 차례를 거듭 바꿀 수 있다.
    ///
    /// `planned`는 부르는 쪽이 틱마다 비워 두고 넘기는 그 장부다. 통과하면 이 명령까지 적용해
    /// 둔다. 그래서 접수할 때마다 앞의 것을 처음부터 다시 적용하지 않는다.
    pub fn plan_works(
        &self,
        state: &State,
        command: &Command,
        planned: &mut Option<FactionState>,
    ) -> Result<(), RejectReason> {
        let faction = command.faction;
        still_playing(state, faction)?;
        let books = planned.as_ref().unwrap_or(&state.factions[faction.index()]);
        *planned = Some(works::check(
            &self.world,
            state,
            faction,
            books,
            &command.order,
        )?);
        Ok(())
    }

    /// 검증하고, 통과하면 적용할 내용을 돌려준다. 검사 순서가 거부 사유를 정한다.
    fn check(&mut self, state: &State, command: &Command) -> Result<Accepted, RejectReason> {
        still_playing(state, command.faction)?;
        match &command.order {
            Order::Surrender => Ok(Accepted::Surrender),
            &Order::Move {
                division,
                destination,
            } => self.check_move(state, command.faction, division, destination),
            &Order::MoveNext {
                division,
                destination,
            } => {
                let nothing = core::iter::empty();
                self.check_next(state, command.faction, division, destination, nothing)
            }
            Order::March { division, path } => {
                self.check_march(state, command.faction, *division, path)
            }
            &Order::Halt { division } => Ok(Accepted::Move {
                division: commandable(state, command.faction, division)?,
                path: VecDeque::new(),
            }),
            order if order.plans_works() => {
                let books = &state.factions[command.faction.index()];
                works::check(&self.world, state, command.faction, books, order).map(Accepted::Works)
            }
            order => orders::check(
                &self.world,
                state,
                command.faction,
                order,
                core::iter::empty(),
            )
            .map(Accepted::Operation),
        }
    }

    /// 들를 곳을 쌓는 명령. `pending`은 같은 진영이 먼저 접수한, 아직 적용되지 않은 명령이다.
    fn check_next<'a>(
        &mut self,
        state: &State,
        faction: FactionId,
        division: DivisionId,
        destination: ProvinceId,
        pending: impl Iterator<Item = &'a Command>,
    ) -> Result<Accepted, RejectReason> {
        let index = commandable(state, faction, division)?;
        let d = &state.divisions[index];
        // 직접 받은 명령의 마지막 목적지와 쌓인 수. 직접 받은 명령이 없으면 `None`이다.
        let mut route = (d.assignment == Assignment::Manual).then(|| {
            let last = d.waypoints.last().or(d.path.back());
            (last.copied().unwrap_or(d.location), d.waypoints.len())
        });
        for order in pending.map(|c| &c.order) {
            route = match order {
                &Order::Move {
                    division: id,
                    destination: to,
                } if id == division => (to != d.location || d.entry.is_some()).then_some((to, 0)),
                Order::March { division: id, path } if *id == division => {
                    path.last().map(|&to| (to, 0))
                }
                Order::Halt { division: id } if *id == division => {
                    d.entry.is_some().then_some((d.location, 0))
                }
                &Order::MoveNext {
                    division: id,
                    destination: to,
                } if id == division => Some(match route {
                    Some((last, queued)) => (to, queued + usize::from(last != to)),
                    None => (to, 0),
                }),
                _ => route,
            };
        }
        let Some((last, queued)) = route else {
            return self.check_move(state, faction, division, destination);
        };
        orders::check_waypoint(&self.world, last, destination, queued)?;
        Ok(Accepted::Append {
            division: index,
            destination,
        })
    }

    /// 칸 목록으로 받은 이동. 길을 찾지 않고, 칸마다 바로 앞 칸에서 들어갈 수 있는 이웃인지만 본다.
    fn check_march(
        &self,
        state: &State,
        faction: FactionId,
        division: DivisionId,
        path: &[ProvinceId],
    ) -> Result<Accepted, RejectReason> {
        let index = commandable(state, faction, division)?;
        if path.is_empty() || path.len() > MAX_PATH {
            return Err(RejectReason::Malformed);
        }
        if path.iter().any(|p| p.index() >= self.world.provinces.len()) {
            return Err(RejectReason::UnknownProvince);
        }
        let mut here = state.divisions[index].location;
        for &next in path {
            if self.world.edge_cost(here, next).is_none() {
                return Err(RejectReason::InvalidRoute);
            }
            here = next;
        }
        Ok(Accepted::Move {
            division: index,
            path: path.iter().copied().collect(),
        })
    }

    fn check_move(
        &mut self,
        state: &State,
        faction: FactionId,
        division: DivisionId,
        destination: ProvinceId,
    ) -> Result<Accepted, RejectReason> {
        let index = commandable(state, faction, division)?;
        let d = &state.divisions[index];
        if destination.index() >= self.world.provinces.len() {
            return Err(RejectReason::UnknownProvince);
        }
        if destination == d.location {
            // 목적지가 지금 위치면 멈추라는 명령이다.
            return Ok(Accepted::Move {
                division: index,
                path: VecDeque::new(),
            });
        }
        let path = self
            .pathfinder
            .find_direct(
                &self.world,
                &state.provinces,
                faction,
                d.location,
                destination,
            )
            .ok_or(RejectReason::NoPath)?;
        Ok(Accepted::Move {
            division: index,
            path,
        })
    }

    /// 상태를 한 틱 진행한다(tick.md §2의 2.1~2.6a).
    ///
    /// 명령은 받은 순서대로 다시 검증한 뒤 적용한다. 접수할 때 통과한 명령도 그 사이에
    /// 상태가 바뀌어 여기서 거부될 수 있다. 이때의 검증이 권위다(tick.md §4).
    ///
    /// 끝난 판([`State::is_over`])은 그대로 둔다. 틱도 늘지 않는다.
    pub fn step(&mut self, state: &mut State, commands: &[Command]) -> StepResult {
        let mut result = StepResult::default();
        if state.is_over(&self.world) {
            return result;
        }

        #[cfg(feature = "testkit")]
        let before: Vec<_> = state.provinces.iter().map(|p| p.controller).collect();
        let track = self.tracks_each_capture;

        // 2.1 틱 증가
        state.tick += 1;

        // 2.2 명령 적용
        for (index, command) in commands.iter().enumerate() {
            match self.check(state, command) {
                Err(reason) => result.rejections.push(Rejection { index, reason }),
                Ok(Accepted::Move { division, path }) => {
                    let d = &mut state.divisions[division];
                    if let Some(index) = d.army.and_then(ArmyId::index) {
                        state.armies[index].redeploy = true;
                    }
                    d.post = None;
                    d.waypoints.clear();
                    // 적 칸에서 싸우는 사단에게 멈추라는 명령은 그 칸을 계속 치라는 명령이다.
                    d.assignment = if path.is_empty() && d.entry.is_none() {
                        Assignment::Idle
                    } else {
                        Assignment::Manual
                    };
                    apply_move(d, path);
                }
                Ok(Accepted::Append {
                    division,
                    destination,
                }) => {
                    let d = &mut state.divisions[division];
                    let last = d.waypoints.last().or(d.path.back()).copied();
                    if last.unwrap_or(d.location) != destination {
                        d.waypoints.push(destination);
                    }
                }
                Ok(Accepted::Works(faction)) => state.factions[command.faction.index()] = faction,
                Ok(Accepted::Operation(armies)) => orders::apply(state, armies, command),
                Ok(Accepted::Surrender) => verdict::drop_out(
                    state,
                    command.faction,
                    Defeat::Surrendered,
                    &mut result.deaths,
                ),
            }
        }

        // 2.2a 작전: 쌓아 둔 다음 목적지로 떠나고, 자리를 다시 나누고 경로를 준다.
        movement::start_next(&self.world, state, &mut self.pathfinder);
        lifecycle::advance_orders(state);
        self.occupancy.recount(state);
        operations::deploy(
            &self.world,
            state,
            &mut self.operations,
            &mut self.pathfinder,
        );

        // 2.3 이동과 점령, 2.3a 종료와 경로 검증
        movement::run(&self.world, state, &mut self.occupancy);
        occupation::run(&self.world, state, &self.occupancy, track);
        if track {
            lifecycle::settle(state);
        }

        // 2.4 생산품의 흐름. 여기까지 정해진 교전 관계를 보고, 병력을 채운 다음에 싸운다.
        result.approximated = economy::run(&self.world, state, &self.occupancy);

        // 2.5 전투. 방어 측이 사라진 칸은 그 틱에 이긴 쪽의 것이 된다.
        combat::run(
            &self.world,
            state,
            &mut self.combat,
            &mut self.occupancy,
            &self.operations,
        );
        if occupation::run(&self.world, state, &self.occupancy, track) && track {
            lifecycle::settle(state);
        }

        // 2.6 조직력 회복
        recovery::run(&self.world, state);

        // 2.6a 계획 보너스
        operations::planning(&self.world, state, &self.operations);

        #[cfg(feature = "testkit")]
        if !track {
            lifecycle::track_tick(&self.world, state, &before);
        }

        operations::mark_losses(&self.world, state);
        remove_dead(state, &mut result.deaths);
        // 다 만든 사단은 맨 끝에 나온다. 나온 틱에는 아무 단계도 거치지 않는다.
        works::muster(&self.world, state);
        works::tidy_order(state);

        // 2.7 땅을 모두 잃은 진영. 판이 끝났는지는 여기까지의 상태가 말한다([`State::outcome`]).
        verdict::drop_landless(state, &mut result.deaths);
        result.deaths.sort_unstable_by_key(|death| death.division);
        result
    }

    /// 통제권을 보지 않고 가장 싼 경로를 찾는다(rules.md §1). `from`은 빼고 `to`는 넣는다. 경로가 없거나, `from`과
    /// `to`가 같거나, 둘 가운데 하나가 이 세계에 없는 번호면 `None`이다.
    pub fn find_path(&mut self, from: ProvinceId, to: ProvinceId) -> Option<VecDeque<ProvinceId>> {
        // 와이어에서 온 번호일 수 있다(`ProvinceId`의 설명). 범위 밖이면 경로가 없는 것이다.
        let provinces = self.world.provinces.len();
        if from.index() >= provinces || to.index() >= provinces {
            return None;
        }
        self.pathfinder.find(&self.world, from, to)
    }
}

/// 진 진영은 명령하지 못한다.
fn still_playing(state: &State, faction: FactionId) -> Result<(), RejectReason> {
    match state.factions[faction.index()].defeat {
        None => Ok(()),
        Some(_) => Err(RejectReason::MatchOver),
    }
}

/// 명령을 받을 수 있는 자기 사단의 칸 번호.
fn commandable(
    state: &State,
    faction: FactionId,
    division: DivisionId,
) -> Result<usize, RejectReason> {
    // "없음"과 "남의 것"을 구분하지 않는다. 구분하면 보이지 않는 적의 생존이 샌다.
    let index = state
        .division_index(division)
        .filter(|&i| {
            let d = &state.divisions[i];
            d.faction == faction && d.is_alive()
        })
        .ok_or(RejectReason::NotYourDivision)?;
    if state.divisions[index].retreating {
        return Err(RejectReason::DivisionRetreating);
    }
    Ok(index)
}

/// 새 경로를 준다. 새 경로의 첫 구간이 지금과 같으면 진행도를 그대로 두고, 다르면(멈춤
/// 포함) 진행도를 0으로 되돌린다(rules.md §1). 싸우는 사단은 떠날 때까지 그 칸에 있으므로
/// 전투의 자리는 그대로다.
pub(crate) fn apply_move(division: &mut Division, path: VecDeque<ProvinceId>) {
    if path.is_empty() || division.next_province() != path.front().copied() {
        division.progress = 0;
    }
    division.path = path;
}

/// 틱 동안 소멸한 사단을 목록에서 빼서 `deaths`에 적고, 진영마다 잃은 수를 센다.
fn remove_dead(state: &mut State, deaths: &mut Vec<Death>) {
    for d in state.divisions.extract_if(.., |d| !d.is_alive()) {
        state.factions[d.faction.index()].lost += 1;
        deaths.push(Death {
            division: d.id,
            location: d.location,
        });
    }
}
