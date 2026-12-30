//! 참모가 이끄는 판 하나. 진영마다 참모 하나가 자기 뷰를 보고, 엔진은 기본 명령만 받는다.
//!
//! 검사가 읽기 쉽게, 엔진의 몸의 상태와 참모들의 계획을 하나의 [`State`]로 겹쳐 보인다. 검사가 사단의
//! 조직력이나 칸의 주인을 바로 고치면 다음 틱 앞에서 엔진의 상태와 참모의 뷰에 함께 반영한다.
//!
//! 야전군의 번호는 참모가 붙이는 것 대신 작은 번호로 보인다([`shown`]).

use std::collections::{BTreeSet, VecDeque};
use std::ops::{Deref, DerefMut};
use std::rc::Rc;

use sim::testkit::{plain_commander, plain_commanders};
use sim::{ArmyId, DivisionId, FactionId, Halt, Membership, ProvinceId, Stance, World};
use staff::{Assignment, Map, Order, Plans, Refusal, Staff};
use view::View;

/// 조직의 번호를 작은 번호로 바꾼다. 군단의 번호는 그대로이고, 참모가 붙인 야전군의 번호는 군단의
/// 자리가 모두 끝난 뒤의 번호로 보인다.
fn shown(world: &World, faction: FactionId, id: ArmyId) -> ArmyId {
    let max = staff::Army::MAX_CORPS;
    let nth = (0..max).find(|&nth| staff::Army::field_id(nth) == id);
    nth.map_or(id, |nth| {
        let slot = (max + nth) * world.factions.len() + faction.index();
        ArmyId::from_index(world.armies.len() + slot)
    })
}

/// 진영 하나가 내린 명령.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    pub faction: FactionId,
    pub order: Order,
}

/// 참모가 받지 않은 명령.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rejection {
    pub index: usize,
    pub reason: Refusal,
}

#[derive(Debug, Default)]
pub struct StepResult {
    pub rejections: Vec<Rejection>,
    pub deaths: Vec<sim::Death>,
}

/// 사단의 몸([`sim::Division`])에 참모의 계획을 겹친 것.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Division {
    body: sim::Division,
    pub path: VecDeque<ProvinceId>,
    pub waypoints: Vec<ProvinceId>,
    pub post: Option<ProvinceId>,
    pub assignment: Assignment,
    pub progress: i64,
}

impl Deref for Division {
    type Target = sim::Division;
    fn deref(&self) -> &sim::Division {
        &self.body
    }
}

impl DerefMut for Division {
    fn deref_mut(&mut self) -> &mut sim::Division {
        &mut self.body
    }
}

impl Division {
    pub fn next_province(&self) -> Option<ProvinceId> {
        self.path.front().copied()
    }
}

/// 조직의 계획. 번호는 [`shown`]의 것이다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Army {
    plan: staff::Army,
    pub faction: FactionId,
}

impl Army {
    pub const MAX_CORPS: usize = staff::Army::MAX_CORPS;
}

impl Deref for Army {
    type Target = staff::Army;
    fn deref(&self) -> &staff::Army {
        &self.plan
    }
}

/// 판의 상태: 엔진의 것과 참모들의 것.
#[derive(Clone)]
pub struct State {
    pub tick: u64,
    pub seed: u64,
    pub provinces: Vec<sim::ProvinceState>,
    pub divisions: Vec<Division>,
    pub armies: Vec<Army>,
    pub factions: Vec<sim::FactionState>,
    /// 마지막으로 보인 사단. 검사가 무엇을 고쳤는지 여기에 견줘 안다.
    shown: Vec<Division>,
    body: sim::State,
    world: Rc<World>,
    map: Map,
    staffs: Vec<Staff>,
    /// 새로 시작하기 전에 낸 명령. 서버가 접수했고, 다음 틱에 참모가 새로 낸 것보다 먼저 적용된다.
    waiting: Vec<sim::Command>,
    /// 참모에게 뷰를 보인 횟수. 검사가 상태를 고치면 같은 틱의 뷰도 새 것이다.
    looks: u64,
}

impl PartialEq for State {
    fn eq(&self, other: &Self) -> bool {
        self.body == other.body && self.written() == other.written()
    }
}

impl std::fmt::Debug for State {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("State")
            .field("tick", &self.tick)
            .field("divisions", &self.divisions)
            .field("armies", &self.armies)
            .finish_non_exhaustive()
    }
}

impl State {
    /// 이 참모를 거치지 않고 낸 명령. 다른 브라우저에서 낸 것이 그렇다. 다음 틱에 적용된다.
    #[allow(dead_code)] // 이것을 쓰지 않는 검사 파일도 있다
    pub fn give_elsewhere(&mut self, faction: FactionId, order: sim::Order) {
        self.waiting.push(sim::Command { faction, order });
    }

    /// 접속이 끊긴 사이처럼, 참모에게 보이지 않고 이 성향의 군단장을 앉힌다. 수치는 주지 않는 사람이다.
    #[allow(dead_code)]
    pub fn seat_unseen(&mut self, army: ArmyId, stance: Stance) {
        let index = army.index().unwrap();
        self.body.armies[index].commander = Some(plain_commander(stance, index));
    }

    /// 이 성향의 군단장을 앉히고 바로 참모에게 보인다.
    #[allow(dead_code)]
    pub fn seat(&mut self, army: ArmyId, stance: Stance) {
        self.seat_unseen(army, stance);
        self.looks += 1;
        let world = Rc::clone(&self.world);
        self.look(&world);
        self.show(&world);
    }

    pub fn division(&self, id: DivisionId) -> Option<&Division> {
        self.divisions.iter().find(|d| d.id == id)
    }

    pub fn army(&self, id: ArmyId) -> Option<&Army> {
        self.armies.get(id.index()?)
    }

    /// 화면이 보는, 군단이 기다리는 까닭. [`Army::wait`]은 다음 틱에 할 일을 정하기 전의 것이다.
    pub fn told(&self, corps: ArmyId) -> Option<staff::Wait> {
        let mut staff = self.staffs[self.army(corps)?.faction.index()].clone();
        staff.armies().find(|a| a.id == corps)?.wait
    }

    /// 진영의 전선이 지금의 사단으로 꼭 지킬 항구.
    #[allow(dead_code)] // 이것을 쓰지 않는 검사 파일도 있다
    pub fn due_ports(&self, faction: FactionId) -> Vec<ProvinceId> {
        let due = self.staffs[faction.index()].clone().due_ports();
        due.into_iter().flat_map(|(_, ports)| ports).collect()
    }

    pub fn controller(&self, p: ProvinceId) -> Option<FactionId> {
        self.provinces[p.index()].controller
    }

    /// 사단마다 나서지 못하는 까닭. 참모가 문턱까지 쉬게 하는 사단도 조직력을 기다리는 것이다.
    pub fn halts(&self, world: &World) -> Vec<Option<Halt>> {
        let resting = |d: &Division| {
            d.assignment == Assignment::Recovering
                && d.progress == 0
                && d.next_province()
                    .is_some_and(|p| self.controller(p) != Some(d.faction))
        };
        let halts = self.edited().halts(world);
        self.divisions
            .iter()
            .zip(halts)
            .map(|(d, halt)| match resting(d) {
                true => Some(Halt::Organization),
                false => halt,
            })
            .collect()
    }

    /// 엔진의 상태가 온전한가.
    pub fn check(&self, world: &World) -> Result<(), sim::InvalidState> {
        self.body.check(world)
    }

    /// 두 판이 같은지 보는 값.
    pub fn hash(&self) -> sim::Hash {
        let mut bytes = self.body.to_bytes();
        bytes.extend(self.written().into_bytes());
        sim::Hash::of(&bytes)
    }

    /// 참모마다 맡겨 둘 것과, 거기에는 없는 자리와 구간과 길, 기다리는 까닭까지.
    pub fn written(&self) -> String {
        let staffs = self.staffs.iter().map(|staff| {
            let mut staff = staff.clone();
            let plans = staff.plans();
            let armies = staff.armies().map(|a| (a.wait, a.sectors.clone()));
            let armies: Vec<_> = armies.collect();
            format!("{plans:?} {armies:?} {:?}", staff.divisions())
        });
        staffs.collect()
    }

    /// 서버도 브라우저도 껐다 켠다: 엔진의 상태를 바이트로 쓰고 되읽고, 참모는 맡겨 둔 계획과 뷰에서 새로 시작한다.
    pub fn reloaded(&self) -> Self {
        let mut state = self.clone();
        state.body = sim::State::decode(&self.body.to_bytes()).unwrap();
        for index in 0..state.staffs.len() {
            state.restart(FactionId::from_index(index));
        }
        state.show(&self.world);
        state
    }

    /// 이 진영의 참모를 맡겨 둔 계획과 지금의 뷰에서 새로 시작한다.
    fn restart(&mut self, faction: FactionId) {
        let staff = &mut self.staffs[faction.index()];
        let given = staff.commands();
        let saved = staff.plans().write(&self.map, faction);
        let plans = Plans::read(&self.map, faction, &saved).unwrap();
        let mut view = View::build(&self.world, &self.body, faction);
        view.tick = self.looks;
        *staff = Staff::restart(self.map.clone(), faction, &view, &given, Some(&plans));
        let given = given.into_iter();
        let given = given.map(|order| sim::Command { faction, order });
        self.waiting.extend(given);
    }

    pub fn division_index(&self, id: DivisionId) -> Option<usize> {
        self.divisions.iter().position(|d| d.id == id)
    }

    /// 검사가 바로 고친 것을 옮긴 엔진의 상태.
    fn edited(&self) -> sim::State {
        let mut body = self.body.clone();
        body.seed = self.seed;
        body.provinces.clone_from(&self.provinces);
        body.factions.clone_from(&self.factions);
        // 검사가 사단을 없앴으면 엔진에서도 없앤다.
        body.divisions.retain(|d| self.division(d.id).is_some());
        for to in &mut body.divisions {
            let now = self.division(to.id).unwrap();
            let shown = self.shown.iter().find(|d| d.id == to.id).unwrap();
            let walking = (to.path.clone(), to.progress);
            *to = now.body.clone();
            (to.path, to.progress) = walking;
            if now.path != shown.path {
                to.path = now.path.clone();
            }
            if now.progress != shown.progress {
                to.progress = now.progress;
            }
        }
        body
    }

    /// 참모마다 자기 뷰를 본다.
    fn look(&mut self, world: &World) {
        for (index, staff) in self.staffs.iter_mut().enumerate() {
            let mut view = View::build(world, &self.body, FactionId::from_index(index));
            view.tick = self.looks;
            staff.observe(&view);
        }
    }

    /// 엔진의 상태와 참모의 계획에서 보이는 모양을 새로 만든다.
    fn show(&mut self, world: &World) {
        self.tick = self.body.tick;
        self.provinces.clone_from(&self.body.provinces);
        self.factions.clone_from(&self.body.factions);
        let plans: Vec<_> = self.staffs.iter().map(|s| s.observed()).collect();
        self.divisions = self
            .body
            .divisions
            .iter()
            .map(|body| {
                let (_, divisions) = plans[body.faction.index()];
                let plan = divisions.iter().find(|d| d.id == body.id).unwrap();
                // 후퇴의 길은 서버의 것이다.
                let path = if body.retreating {
                    &body.path
                } else {
                    &plan.path
                };
                Division {
                    path: path.clone(),
                    waypoints: plan.waypoints.clone(),
                    post: plan.post,
                    assignment: plan.assignment,
                    progress: if body.retreating {
                        body.progress
                    } else {
                        plan.progress
                    },
                    body: body.clone(),
                }
            })
            .collect();
        self.shown.clone_from(&self.divisions);
        let mut armies = std::collections::BTreeMap::new();
        for (index, (plans, _)) in plans.iter().enumerate() {
            let faction = FactionId::from_index(index);
            let id = |id: ArmyId| shown(world, faction, id);
            for plan in *plans {
                let mut plan = plan.clone();
                plan.id = id(plan.id);
                plan.parent = plan.parent.map(id);
                armies.insert(plan.id, (plan, faction));
            }
        }
        self.armies.clear();
        for (id, (plan, faction)) in armies {
            // 아직 쓰지 않은 번호는 해체된 빈자리로 보인다. 번호로 찾는 검사가 그대로 돈다.
            while self.armies.len() + 1 < id.index().unwrap() + 1 {
                let mut vacant = plan.clone();
                vacant.id = ArmyId::from_index(self.armies.len());
                vacant.dissolved = true;
                self.armies.push(Army {
                    plan: vacant,
                    faction,
                });
            }
            self.armies.push(Army { plan, faction });
        }
    }
}

/// 기본 명령만 받는 엔진과, 거기에 명령을 내는 참모들.
pub struct Engine {
    engine: sim::Engine,
    world: World,
    map: Map,
}

impl Engine {
    pub fn new(mut world: World) -> Self {
        if world.commanders.is_empty() {
            world.commanders = plain_commanders();
        }
        let map = Map::of(&world);
        Self {
            engine: sim::Engine::new(world.clone()),
            world,
            map,
        }
    }

    /// 처음부터 이 성향의 군단장이 앉아 있게 한다. 수치는 주지 않는 사람이다. 처음 상태를 만들기 전에 부른다.
    pub fn choose(mut self, army: ArmyId, stance: Stance) -> Self {
        let index = army.index().unwrap();
        self.world.armies[index].commander = Some(plain_commander(stance, index));
        self.engine = sim::Engine::new(self.world.clone());
        self
    }

    pub fn world(&self) -> &World {
        &self.world
    }

    pub fn map(&self) -> &Map {
        &self.map
    }

    pub fn initial_state(&mut self, seed: u64) -> State {
        let body = self.engine.initial_state(seed);
        let factions = (0..self.world.factions.len()).map(FactionId::from_index);
        let staffs = factions.map(|f| Staff::new(self.map.clone(), f)).collect();
        let mut state = State {
            tick: 0,
            seed,
            provinces: Vec::new(),
            divisions: Vec::new(),
            armies: Vec::new(),
            factions: Vec::new(),
            shown: Vec::new(),
            body,
            world: Rc::new(self.world.clone()),
            map: self.map.clone(),
            staffs,
            waiting: Vec::new(),
            looks: 0,
        };
        state.look(&self.world);
        state.show(&self.world);
        state
    }

    /// 검사가 바로 고친 것이 있으면 참모도 새로 본다.
    fn settle(&self, state: &mut State) {
        let body = state.edited();
        if body != state.body {
            // 검사가 뭍의 사단을 바다에 옮겨 놓았으면 그 참모는 처음부터 거기서 본다. 이어서 보면, 멈추라는 명령이 닿기 전에 배를 탄
            // 것으로 알고 뭍으로 돌려보낸다. 서버의 사단은 명령 없이 배를 타지 않는다.
            let sea = |p: ProvinceId| self.world.is_sea(p);
            let pairs = state.body.divisions.iter().filter_map(|before| {
                let now = body.divisions.iter().find(|d| d.id == before.id)?;
                (!sea(before.location) && sea(now.location)).then_some(now.faction)
            });
            let put_to_sea: BTreeSet<_> = pairs.collect();
            state.body = body;
            let known = |d: &Division| state.divisions.iter().any(|now| now.id == d.id);
            state.shown.retain(known);
            for faction in put_to_sea {
                state.restart(faction);
            }
            state.looks += 1;
            state.look(&self.world);
        }
    }

    /// 한 명령을 지금 받을 수 있는가. 아무것도 바뀌지 않는다.
    pub fn validate(&mut self, state: &State, command: &Command) -> Result<(), Refusal> {
        self.validate_pending(state, command, std::iter::empty())
    }

    /// 앞의 명령들을 먼저 받은 다음에 한 명령을 받을 수 있는가.
    pub fn validate_pending<'a>(
        &mut self,
        state: &State,
        command: &Command,
        pending: impl Iterator<Item = &'a Command>,
    ) -> Result<(), Refusal> {
        let mut state = state.clone();
        self.settle(&mut state);
        for earlier in pending.filter(|c| c.faction == command.faction) {
            let _ = self.give(&mut state, earlier);
        }
        self.give(&mut state, command)
    }

    fn give(&self, state: &mut State, command: &Command) -> Result<(), Refusal> {
        let order = with_staff_ids(&self.world, command.faction, command.order.clone());
        state.staffs[command.faction.index()].order(&order)
    }

    /// 계획을 고치고, 참모들이 낸 기본 명령으로 한 틱을 돌린다.
    pub fn step(&mut self, state: &mut State, commands: &[Command]) -> StepResult {
        self.settle(state);
        let mut rejections = Vec::new();
        for (index, command) in commands.iter().enumerate() {
            if let Err(reason) = self.give(state, command) {
                rejections.push(Rejection { index, reason });
            }
        }
        let mut given = Vec::new();
        for (index, staff) in state.staffs.iter_mut().enumerate() {
            let faction = FactionId::from_index(index);
            let waiting = state.waiting.iter().filter(|c| c.faction == faction);
            let mut orders: Vec<_> = waiting.map(|c| c.order.clone()).collect();
            orders.extend(staff.commands());
            let orders = super::latest(orders).into_iter();
            given.extend(orders.map(|order| sim::Command { faction, order }));
        }
        state.waiting.clear();
        for command in &given {
            let basic = matches!(
                command.order,
                sim::Order::March { .. }
                    | sim::Order::Halt { .. }
                    | sim::Order::Assign { .. }
                    | sim::Order::DissolveCorps { .. }
            ) || command.order.ships();
            assert!(basic, "not a basic order: {command:?}");
        }
        let result = self.engine.step(&mut state.body, &given);
        assert_eq!(result.rejections, [], "{given:?}");
        state.looks += 1;
        state.look(&self.world);
        state.show(&self.world);
        StepResult {
            rejections,
            deaths: result.deaths,
        }
    }
}

/// 명령에 적힌 작은 야전군 번호를 참모의 번호로 바꾼다.
fn with_staff_ids(world: &World, faction: FactionId, mut order: Order) -> Order {
    let id = |army: &mut ArmyId| {
        let field = (0..staff::Army::MAX_CORPS)
            .map(staff::Army::field_id)
            .find(|&field| shown(world, faction, field) == *army);
        *army = field.unwrap_or(*army);
    };
    match &mut order {
        Order::Assign {
            to: Membership::Corps(army),
            ..
        }
        | Order::DissolveCorps { army } => id(&mut army.id),
        Order::Move { .. }
        | Order::MoveNext { .. }
        | Order::Recall { .. }
        | Order::AssignShips { .. }
        | Order::MoveFleet { .. }
        | Order::MoveFleetNext { .. }
        | Order::RecallFleet { .. }
        | Order::WatchFleet { .. }
        | Order::Chase { .. }
        | Order::Escort { .. }
        | Order::Assign { .. }
        | Order::SetProduction(_)
        | Order::TakeWorks { .. }
        | Order::Rally { .. }
        | Order::ForbidWaters { .. }
        | Order::Dropped(_)
        | Order::Cancelled { .. } => {}
        Order::AttachCorps { army, field } => {
            id(army);
            if let Some(field) = field {
                id(field);
            }
        }
        Order::AssignSector { army, corps, .. } => {
            id(army);
            if let Some(corps) = corps {
                id(corps);
            }
        }
        Order::Queue { army, .. }
        | Order::Replace { army, .. }
        | Order::Start { army }
        | Order::Stop { army }
        | Order::Cancel { army }
        | Order::MoveArmy { army, .. }
        | Order::MoveArmyNext { army, .. }
        | Order::CreateField { army }
        | Order::DisbandField { army }
        | Order::Favor { army, .. }
        | Order::Receive { army, .. } => id(army),
    }
    order
}
