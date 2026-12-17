//! 견주기: 같은 시나리오, 시드, 계획으로 두 판을 나란히 돌린다.
//!
//! - **서버의 판**: 지금 서버가 하는 대로, 작전 명령을 받은 엔진이 틱 안에서 사단을 움직인다.
//! - **참모의 판**: 엔진은 사단의 이동과 정지(와 편성)만 받는다. 진영마다 참모 하나가 자기 뷰를 보고
//!   그것을 낸다.
//!
//! 참모는 틱이 끝난 전황만 보고 작전의 대상을 고친다. 서버의 작전은 칸의 주인이 바뀔 때마다 틱
//! 안에서 고친다. [`Tracking::EndOfTick`]은 서버의 판도 틱의 끝에 한 번만 고치게 한다(시험에서만
//! 있는 기능이다). 그러면 두 판은 틱마다 같아야 한다. [`Tracking::EachCapture`]는 지금 서버 그대로다.
//!
//! 계획 보너스와 전달 지연은 두 판에서 모두 끈다. 군단의 성향은 서버의 판에서는 군단장에게서
//! 나오므로, 성향마다 전투에는 영향이 없는 군단장을 앉힌다.

// 이 모듈을 쓰는 파일마다 쓰는 함수가 다르다.
#![allow(dead_code)]
#![allow(clippy::unwrap_used)]

pub mod script;
pub mod table;
pub mod worlds;

use sim::{ArmyId, Command, Commander, CommanderId, Engine, FactionId, ProvinceId, State, World};
use staff::{Assignment, DestroyKind, Map, Mission, Order, Staff, Stance, Task, Wait};
use view::View;

/// 성향이 출발 문턱을 옮기는 크기(‰). `data/commanders.yaml`의 군단장과 같다.
const SHIFT: i64 = 100;

/// 견줄 수 있게 고친 세계. 군단마다 성향 셋의 군단장이 한 사람씩 있다.
pub fn comparable(mut world: World) -> World {
    let rules = &mut world.rules.operations;
    rules.planning_max = 0;
    rules.planning_gain = 0;
    rules.order_delay = 0;
    // 군단이 커도 성향의 문턱이 줄지 않게 한다. 참모의 성향은 군단의 크기를 보지 않는다.
    rules.army_size = 1_000_000;
    let officer = |n: usize, mode_shift| Commander {
        key: format!("officer{n:05}"),
        name: format!("Officer {n}"),
        attack_bonus: 0,
        defense_bonus: 0,
        planning_max_bonus: 0,
        planning_gain_bonus: 0,
        mode_shift,
    };
    let seats = (world.armies.len() + 64) * world.factions.len();
    world.commanders = (0..seats)
        .flat_map(|seat| [(0, SHIFT), (1, 0), (2, -SHIFT)].map(|(i, s)| officer(seat * 3 + i, s)))
        .collect();
    for army in &mut world.armies {
        army.commander = None;
    }
    world
}

/// 그 세계의 참모의 지도. 군단장이 옮기던 문턱을 성향의 문턱에 넣는다.
pub fn map_of(world: &World) -> Map {
    let mut map = Map::of(world);
    for (mode, shift) in map.rules.modes.iter_mut().zip([SHIFT, 0, -SHIFT]) {
        mode.min_org = (mode.min_org + shift).clamp(0, 1000);
        mode.min_strength = (mode.min_strength + shift).clamp(0, 1000);
    }
    map
}

fn commander(army: ArmyId, stance: Stance) -> Option<CommanderId> {
    let nth = match stance {
        Stance::Cautious => 0,
        Stance::Balanced => 1,
        Stance::Aggressive => 2,
    };
    Some(CommanderId::from_index(army.index().unwrap() * 3 + nth))
}

/// 참모가 붙인 야전군 번호를 엔진이 붙이는 번호로 바꾼다. 군단의 번호는 같다.
pub fn engine_army(world: &World, faction: FactionId, id: ArmyId) -> ArmyId {
    let nth = (0..staff::Army::MAX_CORPS).find(|&nth| staff::Army::field_id(nth) == id);
    nth.map_or(id, |nth| {
        ArmyId::from_index(world.armies.len() + 2 * nth * world.factions.len() + faction.index())
    })
}

/// 계획을 고치는 명령을 지금 서버의 작전 명령으로 바꾼다.
pub fn engine_order(world: &World, faction: FactionId, order: &Order) -> sim::Order {
    let id = |army: &ArmyId| engine_army(world, faction, *army);
    let task = |task: &Task| match task {
        Task::Front(p) => sim::Task::Front(*p),
        Task::Occupy(area) => sim::Task::Occupy(area.clone()),
        Task::Destroy {
            point,
            kind,
            area_hash,
        } => sim::Task::Destroy {
            point: *point,
            kind: match kind {
                DestroyKind::Sweep => sim::DestroyKind::Sweep,
                DestroyKind::Pocket => sim::DestroyKind::Pocket,
                DestroyKind::Mainland => sim::DestroyKind::Mainland,
            },
            area_hash: *area_hash,
        },
    };
    match order.clone() {
        Order::Move {
            division,
            destination,
        } => sim::Order::Move {
            division,
            destination,
        },
        Order::MoveNext {
            division,
            destination,
        } => sim::Order::MoveNext {
            division,
            destination,
        },
        Order::Queue {
            army,
            order_id,
            task: t,
        } => sim::Order::Queue {
            army: id(&army),
            order_id,
            task: task(&t),
        },
        Order::Replace {
            army,
            order_id,
            task: t,
        } => sim::Order::Replace {
            army: id(&army),
            order_id,
            task: task(&t),
        },
        Order::Start { army } => sim::Order::Start { army: id(&army) },
        Order::Stop { army } => sim::Order::Stop { army: id(&army) },
        Order::Cancel { army } => sim::Order::CancelOrders { army: id(&army) },
        Order::MoveArmy { army, destination } => sim::Order::MoveArmy {
            army: id(&army),
            destination,
        },
        Order::MoveArmyNext { army, destination } => sim::Order::MoveArmyNext {
            army: id(&army),
            destination,
        },
        Order::CreateField { army } => sim::Order::CreateField { army: id(&army) },
        Order::DisbandField { army } => sim::Order::DisbandField { army: id(&army) },
        Order::AttachCorps { army, field } => sim::Order::AttachCorps {
            army: id(&army),
            field: field.as_ref().map(id),
        },
        Order::AssignSector {
            army,
            province,
            corps,
        } => sim::Order::AssignSector {
            army: id(&army),
            province,
            corps: corps.as_ref().map(id),
        },
        Order::Assign { divisions, to } => sim::Order::Assign { divisions, to },
        Order::SetStance { army, stance } => sim::Order::SetCommander {
            army,
            commander: commander(army, stance),
        },
    }
}

/// 한 판에서 처음 달랐던 곳.
#[derive(Debug, Clone)]
pub struct Difference {
    pub tick: u64,
    pub what: String,
}

/// 서버의 판이 작전의 대상을 언제 고치는가.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tracking {
    /// 칸의 주인이 바뀔 때마다. 지금 서버 그대로다.
    EachCapture,
    /// 틱의 끝에 한 번. 참모와 같다.
    EndOfTick,
}

/// 나란히 도는 두 판.
pub struct Pair {
    pub world: World,
    server: Engine,
    pub server_state: State,
    staffed: Engine,
    pub state: State,
    pub staffs: Vec<Staff>,
    pub views: Vec<View>,
    /// 지난 틱에 참모들이 낸 명령. 진영 번호 순이다.
    pub given: Vec<Command>,
    /// 한 틱에 한 진영이 낸 명령의 최대 수.
    pub most_commands: usize,
    /// 참모가 낸 명령의 수.
    pub commands: usize,
    /// 참모의 명령 가운데 서버가 거부한 수.
    pub rejected: usize,
    /// 지난 틱에 계획이 달랐으면 무엇이.
    pub late: Option<String>,
    /// 몸은 같고 계획만 한 틱 달랐던 횟수.
    pub late_ticks: usize,
}

/// 각본마다 이번 틱의 명령: (계획을 고치는 것, 참모를 거치지 않는 것).
pub fn play(
    pair: &mut Pair,
    map: &Map,
    scripts: &mut [script::Script],
) -> (Vec<(FactionId, Order)>, Vec<Command>) {
    let (mut orders, mut works) = (Vec::new(), Vec::new());
    for (f, script) in scripts.iter_mut().enumerate() {
        // 진 진영은 명령하지 않는다.
        if pair.state.factions[f].defeat.is_some() {
            continue;
        }
        let faction = FactionId::from_index(f);
        let given = script.orders(&pair.world, map, &pair.views[f], &mut pair.staffs[f]);
        orders.extend(given.into_iter().map(|order| (faction, order)));
        works.extend(script.works(&pair.world, &pair.views[f]));
    }
    (orders, works)
}

impl Pair {
    /// 새로고침: 참모마다 기억을 바이트로 저장했다가 되읽고, 같은 뷰를 다시 본다.
    pub fn reload(&mut self, map: &Map) {
        for (index, staff) in self.staffs.iter_mut().enumerate() {
            let saved = staff.save();
            *staff = Staff::load(map.clone(), FactionId::from_index(index), &saved).unwrap();
            assert_eq!(staff.save(), saved);
            staff.observe(&self.views[index]);
        }
    }

    pub fn new(world: World, seed: u64, tracking: Tracking) -> Self {
        let world = comparable(world);
        let mut server = Engine::new(world.clone());
        if tracking == Tracking::EndOfTick {
            server.track_at_end_of_tick();
        }
        let server_state = server.initial_state(seed);
        let mut staffed = Engine::new(world.clone());
        let state = staffed.initial_state(seed);
        let factions = (0..world.factions.len()).map(FactionId::from_index);
        let views: Vec<_> = factions
            .clone()
            .map(|f| View::build(&world, &state, f))
            .collect();
        let staffs = factions
            .zip(&views)
            .map(|(faction, view)| {
                let mut staff = Staff::new(map_of(&world), faction);
                staff.observe(view);
                staff
            })
            .collect();
        Self {
            world,
            server,
            server_state,
            staffed,
            state,
            staffs,
            views,
            given: Vec::new(),
            most_commands: 0,
            commands: 0,
            rejected: 0,
            late: None,
            late_ticks: 0,
        }
    }

    pub fn is_over(&self) -> bool {
        self.state.is_over(&self.world)
    }

    /// 계획을 고치는 명령(`orders`)과 참모를 거치지 않는 명령(`works`)을 두 판에 주고 한 틱을
    /// 돌린다. 다른 곳이 있으면 돌려준다.
    pub fn step(
        &mut self,
        orders: &[(FactionId, Order)],
        works: &[Command],
    ) -> Result<(), Difference> {
        let mut to_server: Vec<Command> = works.to_vec();
        let mut to_staffed = works.to_vec();
        let mut refused = Vec::new();
        for (faction, order) in orders {
            let accepted = self.staffs[faction.index()].order(order).is_ok();
            refused.push(!accepted);
            to_server.push(Command {
                faction: *faction,
                order: engine_order(&self.world, *faction, order),
            });
        }
        for (index, staff) in self.staffs.iter_mut().enumerate() {
            let faction = FactionId::from_index(index);
            let given = staff.commands();
            self.most_commands = self.most_commands.max(given.len());
            self.commands += given.len();
            to_staffed.extend(given.into_iter().map(|order| Command { faction, order }));
        }
        self.given = to_staffed[works.len()..].to_vec();
        let server = self.server.step(&mut self.server_state, &to_server);
        let staffed = self.staffed.step(&mut self.state, &to_staffed);
        self.rejected += staffed
            .rejections
            .iter()
            .filter(|r| r.index >= works.len())
            .count();
        for (index, view) in self.views.iter_mut().enumerate() {
            *view = View::build(&self.world, &self.state, FactionId::from_index(index));
            self.staffs[index].observe(view);
        }
        let tick = self.state.tick;
        let different = |what| Err(Difference { tick, what });
        for (i, refused) in refused.into_iter().enumerate() {
            let rejection = server
                .rejections
                .iter()
                .find(|r| r.index == works.len() + i);
            if refused != rejection.is_some() {
                return different(format!(
                    "{:?}: staff refused {refused}, server {rejection:?}",
                    orders[i]
                ));
            }
        }
        if let Some(what) = different_body(&self.server_state, &self.state) {
            return different(what);
        }
        let mut late = None;
        for (index, staff) in self.staffs.iter().enumerate() {
            // 진 진영의 계획은 엔진이 지운다. 참모에게는 사단이 없어 할 일이 없다.
            if self.state.factions[index].defeat.is_some() {
                continue;
            }
            if let Some(what) = self.different_plan(FactionId::from_index(index), staff) {
                late = late.or(Some(what));
            }
        }
        // 서버의 작전은 틱 안에서도, 다음 틱의 처음에도 계획을 정리한다. 참모는 틱이 끝난 뒤에 한 번
        // 정리하므로 계획이 한 틱 먼저 또는 늦게 같아질 수 있다. 두 틱을 이어 다르면 다른 것이다.
        if let Some(what) = late {
            if let Some(before) = self.late.replace(what.clone()) {
                return different(format!("plan: {what}\n    before: {before}"));
            }
            self.late_ticks += 1;
        } else {
            self.late = None;
        }
        Ok(())
    }

    /// 참모의 계획이 서버의 작전 상태와 같은가.
    fn different_plan(&self, faction: FactionId, staff: &Staff) -> Option<String> {
        let (armies, divisions) = staff.observed();
        let theirs = self.server_state.divisions.iter();
        let theirs = theirs.filter(|d| d.faction == faction).map(|d| d.id);
        if !theirs.eq(divisions.iter().map(|d| d.id)) {
            return Some(format!("{faction:?}: not the same divisions"));
        }
        let living = self.server_state.armies.iter();
        let living = living.filter(|a| a.faction == faction && !a.dissolved);
        if living.count() != armies.iter().filter(|a| !a.dissolved).count() {
            return Some(format!("{faction:?}: not the same number of armies"));
        }
        for d in divisions {
            let Some(s) = self.server_state.division(d.id) else {
                return Some(format!("{faction:?} {:?} is the staff's alone", d.id));
            };
            if d.retreating {
                continue;
            }
            // 진행도도 여기서 견준다. 자리를 잃은 사단을 서버의 작전은 틱 안에서 세우고, 참모는 틱이
            // 끝난 뒤에 알고 다음 틱이 시작하기 전에 세운다. 그사이에 걷는 단계는 없다.
            let want = (
                assignment(s.assignment),
                s.post,
                &s.path,
                &s.waypoints,
                s.progress,
            );
            let have = (d.assignment, d.post, &d.path, &d.waypoints, d.progress);
            if want != have {
                return Some(format!("{faction:?} {:?}: {want:?}, staff {have:?}", d.id));
            }
        }
        for a in armies {
            let id = engine_army(&self.world, faction, a.id);
            let Some(s) = self.server_state.army(id) else {
                return Some(format!("{faction:?} {:?} is the staff's alone", a.id));
            };
            let queue: Vec<_> = s.queue.iter().map(mission).collect();
            if s.dissolved != a.dissolved {
                return Some(format!("{:?} dissolved", a.id));
            }
            if a.dissolved {
                continue;
            }
            let parent = a.parent.map(|p| engine_army(&self.world, faction, p));
            let found = differ("parent", &s.parent, &parent)
                .or_else(|| differ("queue", &queue, &a.queue))
                .or_else(|| differ("running", &s.running, &a.running))
                .or_else(|| differ("wait", &s.wait.map(wait), &a.wait))
                .or_else(|| differ("destination", &s.destination, &a.destination))
                .or_else(|| differ("waypoints", &s.waypoints, &a.waypoints))
                .or_else(|| differ("pins", &s.pins, &a.pins))
                .or_else(|| differ("sectors", &s.sectors, &a.sectors))
                .or_else(|| differ("sweep_lost", &s.sweep_lost, &a.sweep_lost))
                .or_else(|| differ("order_ids", &s.order_ids, &a.order_ids))
                .or_else(|| differ("last_order_id", &s.last_order_id, &a.last_order_id));
            if let Some(what) = found {
                return Some(format!("{faction:?} {:?} {what}", a.id));
            }
        }
        None
    }
}

fn differ<T: PartialEq + std::fmt::Debug>(name: &str, server: &T, staff: &T) -> Option<String> {
    (server != staff).then(|| format!("{name}: {server:?}, staff {staff:?}"))
}

/// 작전과 관계없는 몸의 상태가 다른 첫 자리.
pub fn different_body(server: &State, staffed: &State) -> Option<String> {
    for (i, (a, b)) in server.provinces.iter().zip(&staffed.provinces).enumerate() {
        if a != b {
            return Some(format!(
                "{:?}: {a:?}, staff {b:?}",
                ProvinceId::from_index(i)
            ));
        }
    }
    let ids = |s: &State| s.divisions.iter().map(|d| d.id).collect::<Vec<_>>();
    if ids(server) != ids(staffed) {
        return Some("living divisions".into());
    }
    for (a, b) in server.divisions.iter().zip(&staffed.divisions) {
        // 길, 자리, 임무는 계획이고, 세운 사단의 진행도도 계획과 함께 견준다. 나머지는 모두 몸이다.
        let mut b_with_plan = b.clone();
        b_with_plan.path.clone_from(&a.path);
        b_with_plan.waypoints.clone_from(&a.waypoints);
        b_with_plan.post = a.post;
        b_with_plan.assignment = a.assignment;
        b_with_plan.progress = a.progress;
        if *a != b_with_plan {
            return Some(format!("{a:?}, staff {b:?}"));
        }
    }
    if server.rails != staffed.rails || server.factions != staffed.factions {
        return Some("rails or books".into());
    }
    None
}

fn assignment(a: sim::Assignment) -> Assignment {
    match a {
        sim::Assignment::Idle => Assignment::Idle,
        sim::Assignment::Manual => Assignment::Manual,
        sim::Assignment::Hold => Assignment::Hold,
        sim::Assignment::Rally => Assignment::Rally,
        sim::Assignment::Occupy => Assignment::Occupy,
        sim::Assignment::Recovering => Assignment::Recovering,
        sim::Assignment::Withdraw => Assignment::Withdraw,
    }
}

fn wait(w: sim::Wait) -> Wait {
    match w {
        sim::Wait::Start => Wait::Start,
        sim::Wait::Paused => Wait::Paused,
        sim::Wait::Failed => Wait::Failed,
        sim::Wait::NoPath => Wait::NoPath,
        sim::Wait::NoDivisions => Wait::NoDivisions,
        sim::Wait::Partial => Wait::Partial,
        sim::Wait::Recovering => Wait::Recovering,
        sim::Wait::NoTargets => Wait::NoTargets,
    }
}

fn mission(m: &sim::Mission) -> Mission {
    match m.clone() {
        sim::Mission::Front(edges) => Mission::Front(edges),
        sim::Mission::Occupy(area) => Mission::Occupy(area),
        sim::Mission::Sweep { territory, targets } => Mission::Sweep { territory, targets },
        sim::Mission::Pocket(area) => Mission::Pocket(area),
        sim::Mission::Mainland(area) => Mission::Mainland(area),
        sim::Mission::Breached => Mission::Breached,
    }
}
