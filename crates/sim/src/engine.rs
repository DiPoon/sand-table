//! 엔진: 검증(`validate`)과 한 틱 진행(`step`). tick.md §1의 두 진입점이다.

use alloc::collections::VecDeque;
use alloc::vec;
use alloc::vec::Vec;

use crate::combat::{self, CombatScratch};
use crate::command::{Command, Death, MAX_PATH, Order, RejectReason, Rejection, StepResult};
use crate::corps::{self, Leadership};
use crate::economy;
use crate::id::{ArmyId, DivisionId, FactionId, ProvinceId, SendId};
use crate::movement;
use crate::occupancy::Occupancy;
use crate::occupation;
use crate::recovery;
use crate::sends::{self, Roads, Sends};
use crate::state::{Army, Division, FactionState, ProvinceState, Rail, State};
use crate::verdict::{self, DefeatCause};
use crate::works;
use crate::world::{EconomyRules, World};

/// 세계 하나에서 판을 진행하는 엔진.
///
/// 엔진은 [`World`]를 가지고(소유하고), 틱마다 다시 쓰는 임시 버퍼를 든다. 버퍼는 결과에
/// 영향이 없다: 같은 세계의 엔진 둘은 같은 상태에서
/// 늘 같은 상태를 낸다. 상태([`State`])는 엔진 밖에 있고, `step`이 `&mut`로 빌려 고친다.
pub struct Engine {
    world: World,
    occupancy: Occupancy,
    combat: CombatScratch,
    leadership: Leadership,
    roads: Roads,
}

/// 한 진영이 이 틱에 먼저 접수한 짓기와 보내기와 편성을 적용한 것. 접수하는 쪽이 틱마다 비워 두고
/// [`Engine::plan`]에 넘긴다.
#[derive(Debug, Clone, Default)]
pub struct Planned {
    /// 짓고 만드는 명령까지 적용한 장부. 없으면 지금 것이다.
    books: Option<FactionState>,
    /// 짓고 만들고 철거하는 명령들에 적힌 곳의 합. 거부된 것도 센다([`works::MAX_SITES_A_TICK`]).
    sites: usize,
    /// 소속을 바꾸는 명령들에 적힌 사단의 합. 거부된 것도 센다([`corps::MAX_NAMED_A_TICK`]).
    named: usize,
    /// 편성 명령까지 적용한 군단들. 없으면 지금 것이다.
    armies: Option<Vec<Army>>,
    /// 새 보내기의 길에 적힌 칸의 합. 거부된 것도 센다([`sends::MAX_STEPS_A_TICK`]).
    steps: usize,
    /// 새로 건 보내기의 수.
    sends: usize,
    /// 거두고 남은 보내기의 번호. 거둔 것이 없으면 지금 것이다.
    live: Option<Vec<SendId>>,
}

/// 검증을 통과한 명령에서 적용할 것.
enum Accepted {
    /// 이동 명령: 어느 사단(칸 번호)이 어떤 경로를 받는가. 경로가 비어 있으면 멈추라는 명령이다.
    /// `afresh`면 걸어온 만큼을 버린다.
    Move {
        division: usize,
        path: VecDeque<ProvinceId>,
        afresh: bool,
    },
    /// 짓고 만드는 명령을 적용한 뒤의 진영.
    Works(FactionState),
    /// 편성 명령. [`corps::apply`]가 그 자리에서 적용한다.
    Organization,
    /// 새 보내기에 붙일 번호.
    Send(u32),
    /// 보내기를 거둔다.
    /// 거두고 남은 번호.
    CancelSends(Vec<SendId>),
    /// 항복.
    Surrender,
}

impl Engine {
    /// 세계를 받아 엔진을 만든다.
    pub fn new(world: World) -> Self {
        let provinces = world.provinces.len();
        let factions = world.factions.len();
        Self {
            occupancy: Occupancy::new(provinces, factions),
            combat: CombatScratch::new(provinces),
            leadership: Leadership::default(),
            roads: Roads::new(&world),
            world,
        }
    }

    /// 엔진의 세계.
    pub fn world(&self) -> &World {
        &self.world
    }

    /// 시나리오의 처음 상태를 만든다. 사단과 군은 시나리오에 적힌 순서로 번호 1, 2, …를
    /// 받는다. 사단은 최대 병력으로 시작하고, 허브마다 최대 저장량에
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
                    received: 0,
                    retreating: false,
                    role: None,
                    entry: None,
                    path: VecDeque::new(),
                    progress: 0,
                    army: init.army,
                    raided: false,
                }
            })
            .collect::<Vec<_>>();
        let armies = world
            .armies
            .iter()
            .enumerate()
            .map(|(index, init)| Army {
                id: ArmyId::from_index(index),
                faction: init.faction,
                name: init.name.clone(),
                commander: init.commander,
                vacant: false,
                founded: 0,
            })
            .collect();
        let faction = FactionState {
            raised: vec![0; world.unit_types.len()],
            ..FactionState::default()
        };
        let factions = vec![faction; world.factions.len()];
        State {
            tick: 0,
            seed,
            provinces,
            rails,
            divisions,
            armies,
            factions,
            sends: sends::none(world.factions.len()),
        }
    }

    /// 명령을 지금 상태에 대고 검증한다. 상태는 바꾸지 않는다(protocol.md §4).
    pub fn validate(&self, state: &State, command: &Command) -> Result<(), RejectReason> {
        self.check(state, command, state.tick + 1).map(|_| ())
    }

    /// 다음 틱의 기존 접수분을 반영해 명령을 검사한다. 사단 이동은 지금 위치를 기준으로 본다.
    pub fn validate_pending<'a>(
        &self,
        state: &State,
        command: &Command,
        pending: impl Iterator<Item = &'a Command>,
    ) -> Result<(), RejectReason> {
        still_playing(state, command.faction)?;
        if command.order.division().is_some() || matches!(command.order, Order::Surrender) {
            return self.validate(state, command);
        }
        let mut planned = Planned::default();
        for earlier in pending.filter(|c| c.faction == command.faction) {
            let alone = earlier.order.division().is_some() || earlier.order == Order::Surrender;
            if !alone {
                self.plan(state, earlier, &mut planned)?;
            }
        }
        self.plan(state, command, &mut planned)
    }

    /// 짓고 만드는 명령([`Order::plans_works`])과 보내기의 명령([`Order::ships`])과 편성 명령
    /// ([`Order::organizes`])을, 같은 진영이 이 틱에 먼저 접수한 것까지 적용한 것에 대고 검사한다. 나머지는 지금
    /// 상태만 본다([`Engine::validate`]).
    ///
    /// `planned`는 부르는 쪽이 틱마다 비워 두고 넘긴다. 통과하면 이 명령까지 적용해 둔다. 그래서 접수할
    /// 때마다 앞의 것을 처음부터 다시 적용하지 않는다.
    pub fn plan(
        &self,
        state: &State,
        command: &Command,
        planned: &mut Planned,
    ) -> Result<(), RejectReason> {
        let faction = command.faction;
        still_playing(state, faction)?;
        if command.order.ships() {
            let sends = &state.sends[faction.index()];
            let list = &sends.list;
            match &command.order {
                Order::CancelSends { sends: named } => {
                    let all = || list.iter().map(|s| s.id).collect();
                    let live = planned.live.get_or_insert_with(all);
                    sends::cancel(&self.world, live, named)?;
                }
                order => {
                    let Order::Send { path, .. } = order else {
                        return Err(RejectReason::Malformed);
                    };
                    planned.steps += path.len();
                    if planned.steps > sends::MAX_STEPS_A_TICK {
                        return Err(RejectReason::QueueFull);
                    }
                    let live = planned.live.as_ref().map_or(list.len(), Vec::len);
                    self.check_send(order, sends, live, planned.sends)?;
                    planned.sends += 1;
                }
            }
            return Ok(());
        }
        if command.order.organizes() {
            if let Order::Assign { divisions, .. } = &command.order {
                planned.named += divisions.len();
                if planned.named > corps::MAX_NAMED_A_TICK {
                    return Err(RejectReason::QueueFull);
                }
            }
            let armies = planned.armies.as_ref().unwrap_or(&state.armies);
            let now = state.tick + 1;
            corps::check(&self.world, state, armies, faction, &command.order, now)?;
            let armies = planned.armies.get_or_insert_with(|| state.armies.clone());
            corps::enact(&self.world, armies, faction, &command.order, now);
            return Ok(());
        }
        if !command.order.plans_works() {
            return self.validate(state, command);
        }
        // 적힌 곳은 다른 것을 보기 전에 센다. 가리킨 군단이 없어 거부되는 창설도 한도에 든다.
        planned.sites += works::sites(&command.order);
        if planned.sites > works::MAX_SITES_A_TICK {
            return Err(RejectReason::QueueFull);
        }
        if let Order::Raise {
            army: Some(corps), ..
        } = &command.order
        {
            let armies = planned.armies.as_ref().unwrap_or(&state.armies);
            corps::known(armies, *corps, faction, state.tick + 1)?;
        }
        let books = planned.books.as_ref();
        let books = books.unwrap_or(&state.factions[faction.index()]);
        planned.books = Some(works::check(
            &self.world,
            state,
            faction,
            books,
            &command.order,
        )?);
        Ok(())
    }

    /// 새 보내기의 명령이 맞는가. 맞으면 붙일 번호를 돌려준다. `live`는 `sends`에서 거두지 않고 남긴 수이고,
    /// `earlier`는 같은 틱에 먼저 접수했지만 아직 `sends`에 없는 수다.
    fn check_send(
        &self,
        order: &Order,
        sends: &Sends,
        live: usize,
        earlier: usize,
    ) -> Result<u32, RejectReason> {
        let Order::Send { path, amount } = order else {
            return Err(RejectReason::Malformed);
        };
        // 길을 훑는 것보다 먼저 본다. 자리가 없는 줄 알면서 쏟아부어도 하는 일이 없게 한다.
        if live + earlier >= self.world.rules.economy.max_sends {
            return Err(RejectReason::SendsFull);
        }
        // 번호는 거둬도 다시 쓰지 않는다. 다 썼으면 멈추지 않고 거부한다.
        let number = u32::try_from(earlier)
            .ok()
            .and_then(|earlier| sends.last.checked_add(earlier)?.checked_add(1))
            .ok_or(RejectReason::SendsFull)?;
        sends::check(&self.world, path, *amount)?;
        Ok(number)
    }

    /// 검증하고, 통과하면 적용할 내용을 돌려준다. 검사 순서가 거부 사유를 정한다. `now`는 이 명령이 적용될 틱이다.
    fn check(&self, state: &State, command: &Command, now: u64) -> Result<Accepted, RejectReason> {
        still_playing(state, command.faction)?;
        match &command.order {
            Order::Surrender => Ok(Accepted::Surrender),
            Order::March {
                division,
                path,
                afresh,
            } => self.check_march(state, command.faction, *division, path, *afresh),
            &Order::Halt { division } => Ok(Accepted::Move {
                division: commandable(state, command.faction, division)?,
                path: VecDeque::new(),
                afresh: false,
            }),
            order if order.plans_works() => {
                let books = &state.factions[command.faction.index()];
                if let Order::Raise {
                    army: Some(corps), ..
                } = order
                {
                    corps::known(&state.armies, *corps, command.faction, now)?;
                }
                works::check(&self.world, state, command.faction, books, order).map(Accepted::Works)
            }
            order @ Order::Send { .. } => {
                let sends = &state.sends[command.faction.index()];
                self.check_send(order, sends, sends.list.len(), 0)
                    .map(Accepted::Send)
            }
            Order::CancelSends { sends } => {
                let list = &state.sends[command.faction.index()].list;
                let mut live = list.iter().map(|s| s.id).collect();
                sends::cancel(&self.world, &mut live, sends)?;
                Ok(Accepted::CancelSends(live))
            }
            order => {
                let armies = &state.armies;
                corps::check(&self.world, state, armies, command.faction, order, now)
                    .map(|()| Accepted::Organization)
            }
        }
    }

    /// 칸 목록으로 받은 이동. 길을 찾지 않고, 칸마다 바로 앞 칸에서 걸어서나 배로 갈 수 있는 이웃인지만 본다.
    ///
    /// 명령이 오는 동안 사단이 길의 첫 칸에 들어섰으면 그 한 칸을 떼고 받는다. 그 칸이 길의 전부면 더 갈 곳이 없으므로 떼지
    /// 않고, 제자리는 이웃이 아니라 거부된다.
    fn check_march(
        &self,
        state: &State,
        faction: FactionId,
        division: DivisionId,
        path: &[ProvinceId],
        afresh: bool,
    ) -> Result<Accepted, RejectReason> {
        let index = commandable(state, faction, division)?;
        if path.is_empty() || path.len() > MAX_PATH {
            return Err(RejectReason::Malformed);
        }
        if path.iter().any(|p| p.index() >= self.world.provinces.len()) {
            return Err(RejectReason::UnknownProvince);
        }
        let Division {
            location: mut here,
            unit_type,
            ..
        } = state.divisions[index];
        let ship = self.world.unit_type(unit_type).naval;
        let path = match path {
            [first, rest @ ..] if *first == here && !rest.is_empty() => rest,
            _ => path,
        };
        for &next in path {
            // 군함은 바다를 떠나지 않는다.
            if self.world.step(here, next).is_none() || (ship && !self.world.is_sea(next)) {
                return Err(RejectReason::InvalidRoute);
            }
            here = next;
        }
        Ok(Accepted::Move {
            division: index,
            path: path.iter().copied().collect(),
            afresh,
        })
    }

    /// 상태를 한 틱 진행한다(tick.md §2의 2.1~2.7).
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

        // 2.1 틱 증가
        state.tick += 1;

        // 2.2 명령 적용
        let mut fallen = Vec::new(); // 이 틱에 진 진영
        for (index, command) in commands.iter().enumerate() {
            match self.check(state, command, state.tick) {
                Err(reason) => result.rejections.push(Rejection { index, reason }),
                Ok(Accepted::Move {
                    division,
                    path,
                    afresh,
                }) => state.divisions[division].walk(path, afresh),
                Ok(Accepted::Works(faction)) => state.factions[command.faction.index()] = faction,
                Ok(Accepted::Organization) => {
                    corps::apply(&self.world, state, command.faction, &command.order);
                }
                Ok(Accepted::Send(number)) => {
                    if let Order::Send { path, amount } = &command.order {
                        let sends = &mut state.sends[command.faction.index()];
                        sends::add(sends, number, path, *amount);
                    }
                }
                Ok(Accepted::CancelSends(live)) => {
                    let mut live = live.into_iter().peekable();
                    let list = &mut state.sends[command.faction.index()].list;
                    list.retain(|s| live.next_if_eq(&s.id).is_some());
                }
                Ok(Accepted::Surrender) => {
                    let cause = DefeatCause::Surrendered;
                    verdict::drop_out(state, command.faction, cause, &mut result.deaths);
                    fallen.push(command.faction);
                }
            }
        }

        // 아무도 움직이기 전에 한 번 세는 것: 칸마다의 사단과 군단장의 보정.
        self.occupancy.recount(state);
        self.leadership.recount(&self.world, state);

        // 2.3 이동과 점령
        let embarked = movement::run(&self.world, state, &mut self.occupancy);
        let mut taken = occupation::run(&self.world, state, &self.occupancy);

        // 2.4 생산품의 흐름. 여기까지 정해진 교전 관계를 보고, 병력을 채운 다음에 싸운다.
        let razed = economy::run(&self.world, state, &self.occupancy, &mut self.roads);

        // 2.5 전투. 방어 측이 사라진 칸은 그 틱에 이긴 쪽의 것이 된다.
        combat::run(
            &self.world,
            state,
            &mut self.combat,
            &mut self.occupancy,
            &self.leadership,
        );
        taken |= occupation::run(&self.world, state, &self.occupancy);

        // 2.6 조직력 회복
        recovery::run(&self.world, state, &self.occupancy, &self.roads);

        remove_dead(&self.world, state, &mut result.deaths);
        // 다 만든 사단은 맨 끝에 나온다. 나온 틱에는 아무 단계도 거치지 않는다.
        works::muster(&self.world, state);

        // 2.7 지는 진영과 그 남은 땅. 지는 조건은 땅이나 사단을 잃었거나, 생산 시설을 철거했거나, 사단이 바다로
        // 나간 틱에만 새로 찰 수 있다. 판이 끝났는지는 여기까지의 상태가 말한다([`State::outcome`]).
        if taken || razed || embarked || !result.deaths.is_empty() {
            fallen.extend(verdict::drop_beaten(&self.world, state, &mut result.deaths));
        }
        if !fallen.is_empty() {
            // 진 진영의 칸에 들어가 싸우던 사단은 그 칸을 차지한다. 나머지는 물려받을 진영의 것이 된다.
            self.occupancy.recount(state);
            occupation::run(&self.world, state, &self.occupancy);
            verdict::hand_over(&self.world, state, &fallen);
        }
        result.deaths.sort_unstable_by_key(|death| death.division);
        result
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

/// 틱 동안 소멸한 사단을 목록에서 빼서 `deaths`에 적고, 진영마다 잃은 사단을 센다. 군함은 세지 않는다.
fn remove_dead(world: &World, state: &mut State, deaths: &mut Vec<Death>) {
    for d in state.divisions.extract_if(.., |d| !d.is_alive()) {
        let naval = world.unit_type(d.unit_type).naval;
        state.factions[d.faction.index()].lost += u32::from(!naval);
        deaths.push(Death {
            division: d.id,
            location: d.location,
        });
    }
}
