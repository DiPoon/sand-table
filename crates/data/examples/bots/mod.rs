//! 사람 없이 판을 두는 두 예제(`balance`, `duel`)가 함께 쓰는 것: 군단과 생산품을 정해 둔 방침대로
//! 움직인다. 군단은 사람의 화면처럼 참모를 거쳐 지휘한다.

use std::collections::BTreeSet;

use sim::economy::Reach;
use sim::{
    Build, Command, EconomyRules, FactionId, Job, Order, ProvinceId, State, UnitTypeId, World,
};
use staff::{Map, Staff, Task, Wait};
use view::View;

/// 군단이 무엇을 하는가.
#[derive(Clone, Copy, PartialEq)]
pub enum Plan {
    /// 모든 군단이 적 본토를 섬멸한다.
    Attack,
    /// 첫 군단만 공격하고 나머지는 전선을 지킨다.
    OneAttacks,
    /// 모두 전선을 지킨다.
    Hold,
}

/// 생산품을 회복 말고 어디에 쓰는가.
#[derive(Clone, Copy, PartialEq)]
pub enum Policy {
    /// 회복에만.
    Nothing,
    /// 생산 시설만 짓는다.
    Build,
    /// 사단만 만든다.
    Raise,
}

/// 진영 하나의 군을 이끄는 참모.
pub struct Corps {
    faction: FactionId,
    staff: Staff,
}

impl Corps {
    pub fn new(world: &World, faction: FactionId) -> Self {
        let staff = Staff::new(Map::of(world), faction);
        Self { faction, staff }
    }

    /// 다음 틱에 사단들이 할 일. 작전을 다 마친 군단에는 방침대로 새로 준다. 틱마다 한 번 부른다.
    /// `anew`면 하던 작전을 거두고 새로 준다.
    pub fn orders(&mut self, world: &World, state: &State, plan: Plan, anew: bool) -> Vec<Command> {
        let faction = self.faction;
        let control = |p: ProvinceId| state.controller(p);
        self.staff.observe(&View::build(world, state, faction));
        let armies: Vec<_> = self.staff.armies().cloned().collect();
        for (nth, army) in armies.into_iter().enumerate() {
            let mut idle = army.queue.is_empty();
            if anew {
                let cancel = staff::Order::Cancel { army: army.id };
                self.staff.order(&cancel).expect("자기 군단이다");
                idle = true;
            } else if army.running {
                continue;
            }
            let border = (0..state.provinces.len())
                .map(ProvinceId::from_index)
                .find(|&p| {
                    control(p) == Some(faction)
                        && world.province(p).edges.iter().any(|e| {
                            world.passable(e.to) && control(e.to).is_some_and(|c| c != faction)
                        })
                });
            let Some(border) = border else { continue };
            let attacks = plan == Plan::Attack || (plan == Plan::OneAttacks && nth == 0);
            let task = if attacks {
                let mut beyond = world.province(border).edges.iter().map(|e| e.to);
                let enemy = beyond.find(|&p| world.passable(p) && control(p) != Some(faction));
                let Some(enemy) = enemy else { continue };
                Task::Destroy(enemy)
            } else {
                Task::Front(border)
            };
            if idle && (anew || army.wait != Some(Wait::Paused)) {
                let queue = staff::Order::Queue {
                    army: army.id,
                    order_id: army.last_order_id + 1,
                    task,
                };
                self.staff.order(&queue).expect("접경한 칸이다");
            }
            // 예약한 것도 없이 실패로 멈춰 있으면 풀기만 한다.
            let _ = self.staff.order(&staff::Order::Start { army: army.id });
        }
        let given = self.staff.commands().into_iter();
        given.map(|order| Command { faction, order }).collect()
    }
}

/// 놀고 있는 생산품이 없게 일을 벌인다. 사람이 할 만한 만큼만: 벌여 둔 일이 틱당 집결의 두 배를
/// 받을 수 있을 때까지.
pub fn spend(world: &World, state: &State, faction: FactionId, policy: Policy) -> Vec<Command> {
    let book = &state.factions[faction.index()];
    if policy == Policy::Nothing || book.defeat.is_some() {
        return Vec::new();
    }
    let mut busy: i64 = book.works.iter().map(|w| pace(world, &w.job)).sum();
    let mut sites = match policy {
        Policy::Build => factory_sites(world, state, faction),
        _ => hubs(state, faction),
    }
    .into_iter();
    let mut out = Vec::new();
    while busy < 2 * book.gathered {
        let Some(at) = sites.next() else { break };
        let order = if policy == Policy::Build {
            busy += world.rules.economy.factory_build.pace;
            Order::Build {
                facility: Build::Factory,
                provinces: vec![at],
                level: state.provinces[at.index()].factory + 1,
            }
        } else {
            busy += world.unit_types[0].raise_pace;
            // 세 종류를 돌아가며, 군단들에 돌아가며 만든다.
            let nth = book.last_work + u32::try_from(out.len()).unwrap_or(0);
            let corps: Vec<_> = state
                .armies
                .iter()
                .filter(|a| a.faction == faction && !a.vacant)
                .map(|a| a.id)
                .collect();
            let turn = usize::try_from(nth).unwrap_or(0) % corps.len().max(1);
            Order::Raise {
                at,
                unit_type: UnitTypeId(u16::try_from(nth % 3).unwrap_or(0)),
                army: corps.get(turn).copied(),
                count: 1,
            }
        };
        out.push(Command { faction, order });
    }
    out
}

fn own_provinces(state: &State, faction: FactionId) -> impl Iterator<Item = ProvinceId> {
    (0..state.provinces.len())
        .map(ProvinceId::from_index)
        .filter(move |&p| state.controller(p) == Some(faction))
}

/// 재고가 많은 순의 허브.
fn hubs(state: &State, faction: FactionId) -> Vec<ProvinceId> {
    let at = |p: ProvinceId| &state.provinces[p.index()];
    let mut hubs: Vec<_> = own_provinces(state, faction)
        .filter(|&p| at(p).hub > 0 && !at(p).in_battle)
        .collect();
    hubs.sort_by_key(|&p| -at(p).stock);
    hubs
}

/// 칸마다 적의 땅까지의 걸음 수.
fn steps_from_enemy(world: &World, state: &State, faction: FactionId) -> Vec<i64> {
    let mut steps = vec![i64::MAX; state.provinces.len()];
    let hostile = |p: &ProvinceId| state.controller(*p).is_some_and(|f| f != faction);
    let mut queue: Vec<_> = (0..steps.len())
        .map(ProvinceId::from_index)
        .filter(hostile)
        .collect();
    for p in &queue {
        steps[p.index()] = 0;
    }
    let mut next = 0;
    while let Some(&here) = queue.get(next) {
        next += 1;
        for edge in &world.province(here).edges {
            if steps[edge.to.index()] == i64::MAX {
                steps[edge.to.index()] = steps[here.index()] + 1;
                queue.push(edge.to);
            }
        }
    }
    steps
}

/// 생산 시설을 지을 만한 칸: 같은 값으로 집결량을 가장 많이 늘리는 순, 같으면 적에게서 먼 순.
/// 이미 짓는 칸은 뺀다.
fn factory_sites(world: &World, state: &State, faction: FactionId) -> Vec<ProvinceId> {
    let rules = &world.rules.economy;
    let reach = Reach::now(world, state, faction);
    let busy: BTreeSet<_> = state.factions[faction.index()]
        .works
        .iter()
        .filter_map(|w| match w.job {
            Job::Factory { at, .. } => Some(at),
            _ => None,
        })
        .collect();
    let steps = steps_from_enemy(world, state, faction);
    let mut sites: Vec<(i64, i64, ProvinceId)> = own_provinces(state, faction)
        .filter(|p| world.passable(*p) && !busy.contains(p))
        .filter_map(|p| {
            let level = state.provinces[p.index()].factory;
            let cost = *rules.factory_build.cost.get(usize::from(level))?;
            let (_, efficiency) = reach.state_of(world, p)?;
            let output = |level| EconomyRules::at_level(&rules.factory_output, level);
            let gain = (output(level + 1) - output(level)) * i64::from(efficiency) / 1000;
            (gain > 0).then(|| (cost / gain, -steps[p.index()], p))
        })
        .collect();
    sites.sort_unstable();
    sites.into_iter().map(|(_, _, p)| p).collect()
}

fn pace(world: &World, job: &Job) -> i64 {
    let rules = &world.rules.economy;
    match job {
        Job::Factory { .. } => rules.factory_build.pace,
        Job::Hub { .. } => rules.hub_build.pace,
        Job::Rail { .. } => rules.rail_build.pace,
        Job::Raise { unit_type, .. } => world.unit_type(*unit_type).raise_pace,
    }
}
