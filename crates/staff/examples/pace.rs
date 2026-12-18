//! 사람이 기다리는 시간을 잰다: 후방에서 전선까지 가는 시간, 새 사단이 나와 싸울 수 있게 되는 시간, 크게 싸우는
//! 동안의 창설(docs/economy.md §9). 검사가 아니라 재는 도구다.
//!
//! `cargo run --release -p staff --example pace -- [시나리오] [나라] [틱 수]` (레포의 루트에서)
//!
//! 후방은 그 나라에서 생산 시설이 가장 큰 허브의 칸이고, 전선은 거기서 걸어서 가장 가까운 접경이다.

// 재는 도구다. 실패하면 그 자리에서 멈추는 것이 맞다.
#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::path::Path;

use sim::{Command, DivisionId, Engine, FactionId, PRODUCT, ProvinceId, State, UnitTypeId, World};
use staff::{Line, Map, Order, ProductionList, Staff, Task};
use view::View;

/// 화면에서 배속 2로 한 틱이 걸리는 시간(초). 10분 한 판이 1,200틱이다.
const SECONDS: f64 = 0.5;

struct Game {
    world: World,
    engine: Engine,
    state: State,
    staffs: Vec<Staff>,
}

impl Game {
    fn new(world: &World) -> Self {
        let mut engine = Engine::new(world.clone());
        let state = engine.initial_state(1);
        let map = Map::of(world);
        let faction = |i| Staff::new(map.clone(), FactionId::from_index(i));
        Self {
            staffs: (0..world.factions.len()).map(faction).collect(),
            world: world.clone(),
            engine,
            state,
        }
    }

    /// 참모가 판을 본다. 판을 꾸민 뒤에 처음 부른다.
    fn look(&mut self) {
        for (i, staff) in self.staffs.iter_mut().enumerate() {
            let faction = FactionId::from_index(i);
            staff.observe(&View::build(&self.world, &self.state, faction));
        }
    }

    fn step(&mut self, mut input: Vec<Command>) {
        for (i, staff) in self.staffs.iter_mut().enumerate() {
            let faction = FactionId::from_index(i);
            let given = staff.commands().into_iter();
            input.extend(given.map(|order| Command { faction, order }));
        }
        self.engine.step(&mut self.state, &input);
        self.look();
    }

    /// `at`에서 우리 땅으로 걸어, 조건에 맞는 가장 가까운 칸.
    fn nearest(
        &self,
        us: FactionId,
        at: ProvinceId,
        found: impl Fn(ProvinceId) -> bool,
    ) -> Option<ProvinceId> {
        let mut seen = vec![false; self.state.provinces.len()];
        seen[at.index()] = true;
        let mut queue = vec![at];
        let mut next = 0;
        while let Some(&here) = queue.get(next) {
            next += 1;
            if found(here) {
                return Some(here);
            }
            for edge in &self.world.province(here).edges {
                let ours = self.world.passable(edge.to)
                    && self.state.controller(edge.to) == Some(us)
                    && !seen[edge.to.index()];
                if ours {
                    seen[edge.to.index()] = true;
                    queue.push(edge.to);
                }
            }
        }
        None
    }

    fn at_border(&self, us: FactionId, p: ProvinceId) -> bool {
        let edges = &self.world.province(p).edges;
        edges.iter().any(|e| self.foe(us, e.to))
    }

    fn foe(&self, us: FactionId, p: ProvinceId) -> bool {
        self.world.passable(p) && self.state.controller(p).is_some_and(|c| c != us)
    }
}

/// 생산 시설이 가장 큰 허브의 칸.
fn rear(state: &State, us: FactionId) -> ProvinceId {
    let ours = state.provinces.iter().enumerate();
    let hubs = ours.filter(|(_, p)| p.controller == Some(us) && p.hub > 0);
    let best = hubs.max_by_key(|(i, p)| (p.factory, usize::MAX - i));
    ProvinceId::from_index(best.expect("허브가 없다").0)
}

fn report(what: &str, ticks: u64) {
    let seconds = f64::from(u32::try_from(ticks).unwrap()) * SECONDS;
    println!("  {what}: {ticks} ticks, {seconds:.0} s");
}

/// 유형마다, 후방에서 전선까지.
fn walk(world: &World, us: FactionId) {
    for (index, unit) in world.unit_types.iter().enumerate() {
        let mut game = Game::new(world);
        let from = rear(&game.state, us);
        let Some(to) = game.nearest(us, from, |p| game.at_border(us, p)) else {
            println!("  no border to walk to");
            return;
        };
        let mine = game.state.divisions.iter().position(|d| d.faction == us);
        let mine = mine.expect("사단이 없다");
        game.state.divisions[mine].location = from;
        game.state.divisions[mine].unit_type = UnitTypeId(u16::try_from(index).unwrap());
        let division = game.state.divisions[mine].id;
        game.look();
        let destination = to;
        let order = Order::Move {
            division,
            destination,
        };
        game.staffs[us.index()].order(&order).unwrap();
        let start = game.state.tick;
        let there = |g: &Game, id: DivisionId| g.state.division(id).map(|d| d.location) == Some(to);
        while !there(&game, division) && game.state.tick < start + 2000 {
            game.step(Vec::new());
        }
        report(
            &format!(
                "{} walks from {} to {}",
                unit.key,
                world.province(from).key,
                world.province(to).key
            ),
            game.state.tick - start,
        );
    }
}

/// 재고가 넉넉한 후방에서 만든 보병이 나오고, 조직력이 찬다.
fn fresh(world: &World, us: FactionId) {
    let mut game = Game::new(world);
    let at = rear(&game.state, us);
    let hub = game.state.provinces[at.index()].hub;
    game.state.provinces[at.index()].stock = world.rules.economy.storage(hub);
    game.look();
    let infantry = world.unit_types.iter().position(|u| u.key == "infantry");
    let unit_type = UnitTypeId(u16::try_from(infantry.unwrap()).unwrap());
    let last = game.state.divisions.iter().map(|d| d.id).max();
    let raise = sim::Order::Raise {
        at,
        unit_type,
        army: None,
        count: 1,
    };
    let start = game.state.tick;
    game.step(vec![Command {
        faction: us,
        order: raise,
    }]);
    let new = |g: &Game| {
        let all = g.state.divisions.iter();
        let mine = all.filter(|d| d.faction == us && Some(d.id) > last);
        mine.map(|d| (d.id, d.org)).next()
    };
    while new(&game).is_none() && game.state.tick < start + 5000 {
        game.step(Vec::new());
    }
    report("a new infantry is ready", game.state.tick - start);
    let out = game.state.tick;
    let most = world.unit_type(unit_type).max_org;
    while new(&game).is_some_and(|(_, org)| org < most) && game.state.tick < out + 5000 {
        game.step(Vec::new());
    }
    report("its organization is full", game.state.tick - out);
}

/// 창설의 줄만 켠 나라들이 만드는 사단 하나마다 걸린 시간. `war`면 모두가 본토 섬멸을 맡긴다.
fn raising(world: &World, us: FactionId, war: bool, ticks: u64) {
    let mut game = Game::new(world);
    let mut list = ProductionList::standard(&Map::of(world));
    for (line, on) in &mut list.lines {
        *on |= *line == Line::Raise;
    }
    for staff in &mut game.staffs {
        staff.order(&Order::SetProduction(list.clone())).unwrap();
    }
    game.look();
    let mut begun: BTreeMap<sim::WorkId, u64> = BTreeMap::new();
    let mut took = Vec::new();
    let mut lacks: BTreeMap<String, u64> = BTreeMap::new();
    let mut most = 0;
    while game.state.tick < ticks {
        if war && game.state.tick.is_multiple_of(24) {
            attack(&mut game);
        }
        let raised = |g: &Game| g.state.factions[us.index()].raised.iter().sum::<u32>();
        let before = raised(&game);
        game.step(Vec::new());
        let tick = game.state.tick;
        let works = &game.state.factions[us.index()].works;
        let raises = works
            .iter()
            .filter(|w| matches!(w.job, sim::Job::Raise { .. }));
        let now: Vec<_> = raises.map(|w| (w.id, w.received)).collect();
        most = most.max(now.len());
        for (id, _) in &now {
            begun.entry(*id).or_insert(tick);
        }
        // 이번 틱에 나온 수만큼, 없어진 일 가운데 먼저 시작한 것을 마친 것으로 센다. 나머지는 거둔 것이다.
        let gone: Vec<_> = begun
            .keys()
            .copied()
            .filter(|id| !now.iter().any(|n| n.0 == *id))
            .collect();
        let done = usize::try_from(raised(&game) - before).unwrap();
        for (nth, id) in gone.into_iter().enumerate() {
            let since = begun.remove(&id).unwrap();
            if nth < done {
                took.push(tick - since);
            }
        }
        for (id, received) in now {
            let why = game.staffs[us.index()]
                .lacking_works()
                .iter()
                .find(|l| l.0 == id);
            let why = match why {
                _ if received >= 50 * PRODUCT => "taking half or more of its pace".into(),
                Some((_, lack)) => format!("{lack:?}"),
                None => "waiting".into(),
            };
            *lacks.entry(why).or_default() += 1;
        }
    }
    let n = took.len();
    let state = if war { "at war" } else { "at peace" };
    print!("  {state}, {ticks} ticks: {n} divisions raised");
    if n > 0 {
        took.sort_unstable();
        let mean = took.iter().sum::<u64>() / u64::try_from(n).unwrap();
        let seconds = |t: u64| f64::from(u32::try_from(t).unwrap()) * SECONDS;
        print!(
            ", each in {mean} ticks ({:.0} s) on average, the middle one {} and the longest {}",
            seconds(mean),
            took[n / 2],
            took[n - 1]
        );
    }
    let left: Vec<_> = begun.values().map(|since| ticks - since).collect();
    println!(
        "; {} under way at the end for {left:?}; at most {most} at once",
        left.len()
    );
    let all = lacks.values().sum::<u64>().max(1);
    let shares: Vec<_> = lacks
        .iter()
        .map(|(why, n)| format!("{why} {}%", 100 * n / all))
        .collect();
    println!("    of the time of the works: {}", shares.join(", "));
}

/// 쉬는 군단마다 가장 가까운 접경 너머의 본토 섬멸.
fn attack(game: &mut Game) {
    for i in 0..game.staffs.len() {
        let us = FactionId::from_index(i);
        let idle: Vec<_> = game.staffs[i]
            .armies()
            .filter(|a| !a.active())
            .map(|a| (a.id, a.queue.is_empty(), a.last_order_id))
            .collect();
        for (army, empty, last) in idle {
            let first = game.state.divisions.iter().find(|d| d.army == Some(army));
            let Some(from) = first.map(|d| d.location) else {
                continue;
            };
            let Some(border) = game.nearest(us, from, |p| game.at_border(us, p)) else {
                continue;
            };
            let edges = &game.world.province(border).edges;
            let target = edges.iter().map(|e| e.to).find(|&p| game.foe(us, p));
            if empty {
                let queue = Order::Queue {
                    army,
                    order_id: last + 1,
                    task: Task::Destroy(target.unwrap()),
                };
                game.staffs[i].order(&queue).unwrap();
            }
            let _ = game.staffs[i].order(&Order::Start { army });
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |n: usize, default: &str| args.get(n).cloned().unwrap_or(default.into());
    let name = arg(0, "generated");
    let mut world: World = data::load(Path::new("data"), &name).unwrap();
    world.time_limit = None;
    let key = arg(1, &world.factions[0].key);
    let us = world.factions.iter().position(|f| f.key == key).unwrap();
    let us = FactionId::from_index(us);
    println!("{name}, {key} ({SECONDS} s a tick at speed 2)");
    walk(&world, us);
    fresh(&world, us);
    let ticks = arg(2, "1200").parse().unwrap();
    raising(&world, us, false, ticks);
    raising(&world, us, true, ticks);
}
