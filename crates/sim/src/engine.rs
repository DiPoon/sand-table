//! 엔진: 검증(`validate`)과 한 틱 진행(`step`). tick.md §1의 두 진입점이다.

use alloc::collections::VecDeque;
use alloc::vec::Vec;

use crate::combat::{self, CombatScratch};
use crate::command::{Command, Death, Order, RejectReason, Rejection, StepResult};
use crate::id::{ArmyId, DivisionId, FactionId, ProvinceId};
use crate::lifecycle;
use crate::movement;
use crate::occupancy::Occupancy;
use crate::occupation;
use crate::operations::{self, OperationsScratch};
use crate::orders;
use crate::path::Pathfinder;
use crate::recovery;
use crate::reinforce;
use crate::state::{Army, Assignment, Division, FactionState, ProvinceState, State};
use crate::supply::{self, SupplyMap};
use crate::world::World;

/// 세계 하나에서 판을 진행하는 엔진.
///
/// 엔진은 [`World`]를 가지고(소유하고), 틱마다 다시 쓰는 임시 버퍼와 순수한 파생 값의
/// 캐시를 든다. 버퍼와 캐시는 결과에 영향이 없다: 같은 세계의 엔진 둘은 같은 상태에서
/// 늘 같은 상태를 낸다. 상태([`State`])는 엔진 밖에 있고, `step`이 `&mut`로 빌려 고친다.
pub struct Engine {
    world: World,
    pathfinder: Pathfinder,
    occupancy: Occupancy,
    supply: SupplyMap,
    combat: CombatScratch,
    operations: OperationsScratch,
}

/// 검증을 통과한 명령에서 적용할 것.
enum Accepted {
    /// 이동 명령: 어느 사단(칸 번호)이 어떤 경로를 받는가. 경로가 비어 있으면 멈추라는 명령이다.
    Move {
        division: usize,
        path: VecDeque<ProvinceId>,
    },
    /// 군에 내린 명령. 명령 그대로 [`orders::apply`]가 적용한다.
    Operation(Vec<Army>),
}

impl Engine {
    /// 세계를 받아 엔진을 만든다.
    pub fn new(world: World) -> Self {
        let provinces = world.provinces.len();
        let factions = world.factions.len();
        Self {
            pathfinder: Pathfinder::new(provinces),
            occupancy: Occupancy::new(provinces, factions),
            supply: SupplyMap::new(provinces, factions),
            combat: CombatScratch::new(provinces),
            operations: OperationsScratch::new(),
            world,
        }
    }

    /// 엔진의 세계.
    pub fn world(&self) -> &World {
        &self.world
    }

    /// 시나리오의 처음 상태를 만든다. 사단과 군은 시나리오에 적힌 순서로 번호 1, 2, …를
    /// 받는다. 군단에는 처음에 명령이 없다. 사단은 최대 병력으로 시작하고,
    /// 진영의 예비 병력은 시나리오에 적힌 값이다(사단을 채운 몫을 빼지 않는다).
    pub fn initial_state(&mut self, seed: u64) -> State {
        let world = &self.world;
        let provinces = world
            .initial_control
            .iter()
            .map(|&controller| ProvinceState {
                controller,
                in_battle: false,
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
                    retreating: false,
                    role: None,
                    entry: None,
                    path: VecDeque::new(),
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
        let factions = world
            .factions
            .iter()
            .map(|f| FactionState { reserve: f.reserve })
            .collect();
        let next_division_id =
            u32::try_from(divisions.len() + 1).expect("사단 수는 u32에 들어간다");
        let mut state = State {
            tick: 0,
            seed,
            next_division_id,
            provinces,
            divisions,
            armies,
            factions,
        };

        self.supply.refresh(world, &state.provinces);
        for division in &mut state.divisions {
            division.supply = self.supply.level(division.faction, division.location);
        }
        state
    }

    /// 명령을 지금 상태에 대고 검증한다. 상태는 바꾸지 않는다(protocol.md §4).
    ///
    /// 경로 찾기의 임시 버퍼를 쓰므로 엔진은 `&mut`로 빌린다.
    pub fn validate(&mut self, state: &State, command: &Command) -> Result<(), RejectReason> {
        self.check(state, command).map(|_| ())
    }

    /// 다음 틱의 기존 접수분을 반영해 명령을 검사한다. 사단 이동은 현 위치를 기준으로 한다.
    pub fn validate_pending<'a>(
        &mut self,
        state: &State,
        command: &Command,
        pending: impl Iterator<Item = &'a Command>,
    ) -> Result<(), RejectReason> {
        if command.order.army().is_none() {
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

    /// 검증하고, 통과하면 적용할 내용을 돌려준다. 검사 순서가 거부 사유를 정한다.
    fn check(&mut self, state: &State, command: &Command) -> Result<Accepted, RejectReason> {
        match &command.order {
            &Order::Move {
                division,
                destination,
            } => self.check_move(state, command.faction, division, destination),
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

    fn check_move(
        &mut self,
        state: &State,
        faction: FactionId,
        division: DivisionId,
        destination: ProvinceId,
    ) -> Result<Accepted, RejectReason> {
        // "없음"과 "남의 것"을 구분하지 않는다. 구분하면 보이지 않는 적의 생존이 샌다.
        let index = state
            .division_index(division)
            .filter(|&i| {
                let d = &state.divisions[i];
                d.faction == faction && d.is_alive()
            })
            .ok_or(RejectReason::NotYourDivision)?;
        let d = &state.divisions[index];
        if d.retreating {
            return Err(RejectReason::DivisionRetreating);
        }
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

    /// 상태를 한 틱 진행한다(tick.md §2의 2.1~2.7).
    ///
    /// 명령은 받은 순서대로 다시 검증한 뒤 적용한다. 접수할 때 통과한 명령도 그 사이에
    /// 상태가 바뀌어 여기서 거부될 수 있다. 이때의 검증이 권위다(tick.md §4).
    pub fn step(&mut self, state: &mut State, commands: &[Command]) -> StepResult {
        let mut result = StepResult::default();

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
                    // 적 칸에서 싸우는 사단에게 멈추라는 명령은 그 칸을 계속 치라는 명령이다.
                    d.assignment = if path.is_empty() && d.entry.is_none() {
                        Assignment::Idle
                    } else {
                        Assignment::Manual
                    };
                    apply_move(d, path);
                }
                Ok(Accepted::Operation(armies)) => orders::apply(state, armies, &command.order),
            }
        }

        // 2.2a 작전: 자리를 다시 나누고 경로를 준다.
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
        occupation::run(&self.world, state, &self.occupancy);
        lifecycle::settle(state);

        // 2.4 보급, 2.5 전투. 방어 측이 사라진 칸은 그 틱에 이긴 쪽의 것이 된다.
        supply::run(&self.world, state, &mut self.supply, &mut self.occupancy);
        combat::run(
            &self.world,
            state,
            &mut self.combat,
            &mut self.occupancy,
            &self.operations,
        );
        if occupation::run(&self.world, state, &self.occupancy) {
            lifecycle::settle(state);
        }

        // 2.6 회복
        recovery::run(&self.world, state);

        // 2.6a 계획 보너스
        operations::planning(&self.world, state, &self.operations);

        // 2.7 일일 처리: 날이 바뀌는 틱에만 증원한다. 살아 있는 사단만 받으므로 이 틱에 소멸한
        // 사단은 되살아나지 않는다.
        if reinforce::is_new_day(state.tick) {
            reinforce::run(&self.world, state);
        }

        operations::mark_losses(&self.world, state);
        remove_dead(state, &mut result.deaths);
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

    /// 지금 상태에서 진영 `faction`이 프로빈스 `province`에서 받는 보급 수준(‰).
    ///
    /// `faction`이나 `province`가 이 세계에 없는 번호이거나, `state`의 프로빈스 수가 이
    /// 세계와 다르면 `None`이다. 보급 표는 `[진영 × 프로빈스 수 + 프로빈스]`로 찾으므로,
    /// 범위를 먼저 보지 않으면 범위 밖의 프로빈스가 멈추지 않고 다른 진영의 값을 읽는다.
    pub fn supply_level(
        &mut self,
        state: &State,
        faction: FactionId,
        province: ProvinceId,
    ) -> Option<i32> {
        let provinces = self.world.provinces.len();
        let in_range = faction.index() < self.world.factions.len()
            && province.index() < provinces
            && state.provinces.len() == provinces;
        if !in_range {
            return None;
        }
        self.supply.refresh(&self.world, &state.provinces);
        Some(self.supply.level(faction, province))
    }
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

/// 틱 동안 소멸한 사단을 목록에서 빼고, 번호 순으로 `deaths`에 적는다.
fn remove_dead(state: &mut State, deaths: &mut Vec<Death>) {
    deaths.extend(
        state
            .divisions
            .iter()
            .filter(|d| !d.is_alive())
            .map(|d| Death {
                division: d.id,
                location: d.location,
            }),
    );
    state.divisions.retain(Division::is_alive);
}
