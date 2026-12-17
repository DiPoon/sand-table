//! 참모가 이끄는 판 하나. 진영마다 참모 하나가 자기 뷰를 보고, 엔진은 기본 명령만 받는다.
//!
//! 검사가 읽기 쉽게, 엔진의 몸의 상태와 참모들의 계획을 하나의 [`State`]로 겹쳐 보인다. 검사가 사단의
//! 조직력이나 칸의 주인을 바로 고치면 다음 틱 앞에서 엔진의 상태와 참모의 뷰에 함께 반영한다.
//!
//! 야전군의 번호는 참모가 붙이는 것 대신 군단 바로 뒤의 작은 번호로 보인다([`super::engine_army`]).

use std::collections::VecDeque;
use std::ops::{Deref, DerefMut};
use std::rc::Rc;

use sim::{ArmyId, CommanderId, DivisionId, FactionId, Halt, Membership, ProvinceId, World};
use staff::{Assignment, Map, Order, Refusal, Staff, Stance};
use view::View;

use super::engine_army;

/// 지금 통제권에서 `point`를 눌러 지정하는 섬멸.
pub fn destroy(
    world: &World,
    control: &[Option<FactionId>],
    faction: FactionId,
    point: ProvinceId,
) -> Option<staff::Task> {
    staff::Task::destroy(&Map::of(world), control, faction, point)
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

/// 조직의 계획. 번호는 모두 엔진의 것으로 바꿔 보인다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Army {
    plan: staff::Army,
    pub faction: FactionId,
    pub commander: Option<CommanderId>,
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
    /// 참모에게 뷰를 보인 횟수. 검사가 상태를 고치면 같은 틱의 뷰도 새 것이다.
    looks: u64,
}

impl PartialEq for State {
    fn eq(&self, other: &Self) -> bool {
        let plans = |s: &Self| s.staffs.iter().map(Staff::save).collect::<Vec<_>>();
        self.body == other.body && plans(self) == plans(other)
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
    pub fn division(&self, id: DivisionId) -> Option<&Division> {
        self.divisions.iter().find(|d| d.id == id)
    }

    pub fn army(&self, id: ArmyId) -> Option<&Army> {
        self.armies.get(id.index()?)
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
        for staff in &self.staffs {
            bytes.extend(staff.save());
        }
        sim::Hash::of(&bytes)
    }

    /// 서버도 브라우저도 껐다 켠다: 엔진의 상태와 참모의 기억을 바이트로 쓰고 되읽는다.
    pub fn reloaded(&self) -> Self {
        let mut state = self.clone();
        state.body = sim::State::decode(&self.body.to_bytes()).unwrap();
        for (index, staff) in state.staffs.iter_mut().enumerate() {
            let saved = staff.save();
            let faction = FactionId::from_index(index);
            *staff = Staff::load(self.map.clone(), faction, &saved).unwrap();
            assert_eq!(staff.save(), saved);
        }
        state.look(&self.world);
        state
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
            let id = |id: ArmyId| engine_army(world, faction, id);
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
                    commander: None,
                });
            }
            let commander = self.body.army(id).and_then(|a| a.commander);
            self.armies.push(Army {
                plan,
                faction,
                commander,
            });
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
    pub fn new(world: World) -> Self {
        let mut map = Map::of(&world);
        // 전에는 군단장이 성향과 문턱을 함께 정했다. 그 문턱을 성향의 문턱에 넣는다.
        for (mode, sign) in map.rules.modes.iter_mut().zip([1, 0, -1]) {
            let shift =
                |c: &sim::Commander| (c.mode_shift.signum() == sign).then_some(c.mode_shift);
            let shift = world.commanders.iter().find_map(shift).unwrap_or(0);
            mode.min_org = (mode.min_org + shift).clamp(0, 1000);
            mode.min_strength = (mode.min_strength + shift).clamp(0, 1000);
        }
        Self {
            engine: sim::Engine::new(world.clone()),
            world,
            map,
        }
    }

    pub fn world(&self) -> &World {
        &self.world
    }

    pub fn map(&self) -> &Map {
        &self.map
    }

    pub fn find_path(&mut self, from: ProvinceId, to: ProvinceId) -> Option<VecDeque<ProvinceId>> {
        self.engine.find_path(from, to)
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
            looks: 0,
        };
        state.look(&self.world);
        for (index, army) in self.world.armies.iter().enumerate() {
            let shift = army.commander.map(|c| self.world.commander(c).mode_shift);
            let stance = match shift.unwrap_or(0).signum() {
                1 => Stance::Cautious,
                -1 => Stance::Aggressive,
                _ => continue,
            };
            let army_id = ArmyId::from_index(index);
            let order = Order::SetStance {
                army: army_id,
                stance,
            };
            state.staffs[army.faction.index()].order(&order).unwrap();
        }
        state.show(&self.world);
        state
    }

    /// 검사가 바로 고친 것이 있으면 참모도 새로 본다.
    fn settle(&self, state: &mut State) {
        let body = state.edited();
        if body != state.body {
            state.body = body;
            let known = |d: &Division| state.divisions.iter().any(|now| now.id == d.id);
            state.shown.retain(known);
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
            let orders = staff.commands();
            given.extend(
                orders
                    .into_iter()
                    .map(|order| sim::Command { faction, order }),
            );
        }
        for command in &given {
            let basic = matches!(
                command.order,
                sim::Order::March { .. } | sim::Order::Halt { .. } | sim::Order::Assign { .. }
            );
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

/// 명령에 적힌 엔진의 야전군 번호를 참모의 번호로 바꾼다.
fn with_staff_ids(world: &World, faction: FactionId, mut order: Order) -> Order {
    let id = |army: &mut ArmyId| {
        let field = (0..staff::Army::MAX_CORPS)
            .map(staff::Army::field_id)
            .find(|&field| engine_army(world, faction, field) == *army);
        *army = field.unwrap_or(*army);
    };
    match &mut order {
        Order::Assign {
            to: Membership::Corps(army),
            ..
        } => id(army),
        Order::Move { .. } | Order::MoveNext { .. } | Order::Assign { .. } => {}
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
        | Order::SetStance { army, .. } => id(army),
    }
    order
}
