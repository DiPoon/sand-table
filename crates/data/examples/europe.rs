//! 유럽 지도의 틱 시간. 나라마다의 허브와 사단의 수를 찍고, 판 다섯에서 틱의 평균과 가장 긴 틱을
//! 잰다. 엔진만의 시간이다(뷰와 전송, 길과 작전을 정하는 참모의 시간은 들지 않는다).
//!
//! - 조용한 판: 아무도 움직이지 않는다.
//! - 사단마다 공격: 서 있는 사단마다 가장 가까운 적지로 가라는 이동 명령을 내린다.
//! - 한 나라의 섬멸: 독일의 군단만 저마다 가장 가까운 적의 본토를 섬멸하게 한다.
//! - 모두 섬멸: 모든 나라의 군단이 적의 본토를 섬멸하게 한다.
//! - 다친 채로 섬멸: 같은 판에서 모든 사단이 늘 병력의 절반을 잃은 채다. 생산품을 나누는 계산이
//!   가장 무거운 모양이다.
//!
//! 실행: `cargo run --release -p data --example europe [시나리오] [틱]`. 다른 빌드가 돌지 않을 때 잰다.

use std::collections::BTreeSet;
use std::path::Path;
use std::time::{Duration, Instant};

use sim::testkit::order_to;
use sim::{Command, Division, Engine, FactionId, ProvinceId, State, World};
use staff::{Map, Order, Staff, Task, Wait};
use view::View;

fn main() {
    let mut args = std::env::args().skip(1);
    let scenario = args.next().unwrap_or_else(|| "europe".to_string());
    let ticks: u32 = args.next().map_or(1200, |t| t.parse().expect("틱의 수"));
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let world = data::load(&dir, &scenario).expect("커밋된 시나리오는 읽힌다");
    sizes(&world);

    run(&world, "quiet", ticks, |_, _| {}, |_| Vec::new());
    let march = |state: &State| march(&world, state);
    run(&world, "every division attacks", ticks, |_, _| {}, march);
    let sweeping = |key: Option<&str>| {
        let factions =
            (0..world.factions.len()).filter(|&f| key.is_none_or(|k| world.factions[f].key == k));
        let factions = factions.map(FactionId::from_index);
        let mut staffs: Vec<_> = factions
            .map(|f| (f, Staff::new(Map::of(&world), f)))
            .collect();
        let world = &world;
        move |state: &State| {
            let given = staffs
                .iter_mut()
                .flat_map(|(f, staff)| attack(world, state, *f, staff));
            given.collect()
        }
    };
    let (one, all) = (sweeping(Some("germany")), sweeping(None));
    run(&world, "one country sweeps", ticks, |_, _| {}, one);
    run(&world, "every corps sweeps", ticks, |_, _| {}, all);
    let half = |world: &World, state: &mut State| {
        for d in &mut state.divisions {
            let full = world.unit_types[usize::from(d.unit_type.0)].max_strength;
            d.strength = d.strength.min(full / 2);
        }
    };
    let hurt = sweeping(None);
    run(&world, "every corps sweeps, always hurt", ticks, half, hurt);
}

/// 나라마다 땅, 허브, 생산 시설의 레벨, 사단.
fn sizes(world: &World) {
    for (f, faction) in world.factions.iter().enumerate() {
        let id = FactionId::from_index(f);
        let own = (world.provinces.iter().zip(&world.initial_control))
            .filter(|&(_, &held)| held == Some(id))
            .map(|(p, _)| p);
        let (mut land, mut hubs, mut factories) = (0, 0, 0);
        for p in own {
            land += 1;
            hubs += u32::from(p.hub > 0);
            factories += u32::from(p.factory);
        }
        let divisions = world.initial_divisions.iter();
        let divisions = divisions.filter(|d| d.faction == id).count();
        println!(
            "{:12} land {land:4}  hubs {hubs:3}  factories {factories:3}  divisions {divisions:3}",
            faction.key
        );
    }
}

/// `ticks`틱을 돌려 평균과 가장 긴 틱을 찍는다. `before`는 틱마다 상태를 손본다.
fn run(
    world: &World,
    name: &str,
    ticks: u32,
    before: impl Fn(&World, &mut State),
    mut orders: impl FnMut(&State) -> Vec<Command>,
) {
    let mut engine = Engine::new(world.clone());
    let mut state = engine.initial_state(1);
    let mut times = Vec::new();
    let mut battles = 0;
    for _ in 0..ticks {
        before(world, &mut state);
        let commands = orders(&state);
        let start = Instant::now();
        engine.step(&mut state, &commands);
        times.push(start.elapsed());
        battles += state.provinces.iter().filter(|p| p.in_battle).count();
    }
    times.sort_unstable();
    let total: Duration = times.iter().sum();
    let per = usize::try_from(ticks.max(1)).expect("작은 수");
    println!(
        "{name}: mean {:?}, 99% {:?}, longest {:?}; {} battles a tick, {} divisions left",
        total / ticks.max(1),
        times[times.len() * 99 / 100],
        times[times.len() - 1],
        battles / per,
        state.divisions.len()
    );
}

/// 서 있는 사단마다, 가장 가까운 적지로 간다.
fn march(world: &World, state: &State) -> Vec<Command> {
    let control: Vec<_> = state.provinces.iter().map(|p| p.controller).collect();
    let idle = |d: &&Division| d.path.is_empty() && d.entry.is_none() && !d.retreating;
    (state.divisions.iter().filter(idle))
        .filter_map(|d| {
            let target = nearest_enemy(world, &control, d.faction, d.location)?;
            Some(Command {
                faction: d.faction,
                order: order_to(world, state, d.id, target)?,
            })
        })
        .collect()
}

/// 나라의 놀고 있는 군단마다, 첫 사단에서 가장 가까운 적지를 섬멸하게 한다.
fn attack(world: &World, state: &State, faction: FactionId, staff: &mut Staff) -> Vec<Command> {
    let control: Vec<_> = state.provinces.iter().map(|p| p.controller).collect();
    staff.observe(&View::build(world, state, faction));
    let armies: Vec<_> = staff.armies().filter(|a| !a.running).cloned().collect();
    for army in armies {
        let Some(first) = state.divisions.iter().find(|d| d.army == Some(army.id)) else {
            continue;
        };
        let Some(target) = nearest_enemy(world, &control, faction, first.location) else {
            continue;
        };
        if army.queue.is_empty() && army.wait != Some(Wait::Paused) {
            let queue = Order::Queue {
                army: army.id,
                order_id: army.last_order_id + 1,
                task: Task::Destroy(target),
            };
            staff.order(&queue).expect("다른 나라의 칸이다");
        }
        let _ = staff.order(&Order::Start { army: army.id });
    }
    let given = staff.commands().into_iter();
    given.map(|order| Command { faction, order }).collect()
}

/// `from`에서 걸어서 가장 가까운 다른 나라의 칸.
fn nearest_enemy(
    world: &World,
    control: &[Option<FactionId>],
    faction: FactionId,
    from: ProvinceId,
) -> Option<ProvinceId> {
    let mut seen = BTreeSet::from([from]);
    let mut queue = vec![from];
    let mut next = 0;
    while let Some(&here) = queue.get(next) {
        next += 1;
        if control[here.index()].is_some_and(|f| f != faction) {
            return Some(here);
        }
        for edge in &world.province(here).edges {
            if world.passable(edge.to) && seen.insert(edge.to) {
                queue.push(edge.to);
            }
        }
    }
    None
}
