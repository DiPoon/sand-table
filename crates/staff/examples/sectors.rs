//! 야전군의 구간을 다시 나눌 때 군단끼리 자리를 맞바꾸는지, 그 때문에 사단이 얼마나 걷는지 센다(docs/operations.md §5.1, §10).
//! 검사가 아니라 재는 도구다.
//!
//! `cargo run --release -p staff --example sectors -- <데이터 폴더> <시나리오> <나라> [시드 수] [틱 수]`
//!
//! 나라의 군단 셋을 야전군 하나로 묶어 전선을 맡기고, 40틱마다 사단 몇을 골라 가까운 칸으로 직접 보낸다. 다른 나라들은 그 나라의
//! 본토를 친다. 적의 땅을 누른 전선과 아군 땅을 누른 전선(해안도 지킨다)을 따로 센다.

// 재는 도구다. 실패하면 그 자리에서 멈추는 것이 맞다.
#![allow(clippy::unwrap_used)]

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;

use sim::{ArmyId, Command, DivisionId, Engine, FactionId, ProvinceId, SplitMix64, State, World};
use staff::{Assignment, Map, Mission, Order, Staff, Task};
use view::View;

/// 이만큼의 칸을 넘게 옮기면 멀리 걷는 것으로 센다.
const FAR: usize = 5;

/// 한 판에서 센 것.
#[derive(Default)]
struct Count {
    /// 구간이 달라진 횟수와, 그 가운데 두 군단이 서로의 칸을 맞바꾼 것.
    redrawn: usize,
    swapped: usize,
    /// 구간이 달라진 틱에 맡은 칸이 [`FAR`]보다 멀리 옮겨진 사단. 뒤의 것은 군단이 맞바꾼 틱의 것만이다.
    far: usize,
    far_swapped: usize,
    /// 맡은 칸을 옮긴 모든 거리.
    hops: usize,
    /// 틱마다 더한 것: 전선의 국경 칸과, 아군 사단이 서 있지 않은 칸.
    cells: usize,
    empty: usize,
}

fn heart(state: &State, of: FactionId) -> Option<ProvinceId> {
    let all = state.provinces.iter().enumerate();
    let own = all.filter(|(_, p)| p.controller == Some(of));
    let best = own.max_by_key(|(i, p)| (p.factory, usize::MAX - i));
    best.map(|(i, _)| ProvinceId::from_index(i))
}

fn give(staff: &mut Staff, army: ArmyId, task: Task) {
    let order_id = staff.armies().find(|a| a.id == army).unwrap().last_order_id + 1;
    let queue = Order::Queue {
        army,
        order_id,
        task,
    };
    if staff.order(&queue).is_ok() {
        let _ = staff.order(&Order::Start { army });
    }
}

/// 걸어서 몇 칸인가.
fn hops(world: &World, from: ProvinceId) -> Vec<Option<usize>> {
    let mut far = vec![None; world.provinces.len()];
    far[from.index()] = Some(0);
    let mut queue = VecDeque::from([from]);
    while let Some(here) = queue.pop_front() {
        for edge in &world.province(here).edges {
            if world.passable(edge.to) && far[edge.to.index()].is_none() {
                far[edge.to.index()] = far[here.index()].map(|n| n + 1);
                queue.push_back(edge.to);
            }
        }
    }
    far
}

fn play(world: &World, us: FactionId, own_land: bool, seed: u64, ticks: u64, count: &mut Count) {
    let mut dice = SplitMix64::new(seed);
    let mut roll =
        |n: usize| usize::try_from(dice.next_u64() % u64::try_from(n.max(1)).unwrap()).unwrap();
    let mut engine = Engine::new(world.clone());
    let mut state = engine.initial_state(seed);
    let map = Map::of(world);
    let factions = (0..world.factions.len()).map(FactionId::from_index);
    let mut staffs: Vec<_> = factions.map(|f| (f, Staff::new(map.clone(), f))).collect();
    for (f, staff) in &mut staffs {
        staff.observe(&View::build(world, &state, *f));
    }
    let border = |p: ProvinceId, state: &State| {
        let other = |q: ProvinceId| state.provinces[q.index()].controller != Some(us);
        let edges = &world.province(p).edges;
        edges
            .iter()
            .map(|e| e.to)
            .find(|&q| world.passable(q) && other(q))
    };
    // 가장 많은 나라가 아니라, 우리와 맞닿은 첫 칸의 나라를 상대한다.
    let own = (0..world.provinces.len()).map(ProvinceId::from_index);
    let mut own = own.filter(|p| state.provinces[p.index()].controller == Some(us));
    let there = own.find_map(|p| border(p, &state)).unwrap();
    let us_staff = &mut staffs[us.index()].1;
    let corps: Vec<_> = us_staff
        .armies()
        .filter(|a| !a.field)
        .map(|a| a.id)
        .collect();
    let corps = &corps[..corps.len().min(4)];
    // 군단 셋을 고른다. 번호가 큰 것이 끼도록 시드마다 하나를 뺀다.
    let mut chosen = corps.to_vec();
    if chosen.len() > 3 {
        chosen.remove(roll(4));
    }
    us_staff
        .order(&Order::CreateField { army: chosen[0] })
        .unwrap();
    let field = us_staff.armies().find(|a| a.field).unwrap().id;
    for &army in &chosen[1..] {
        let field = Some(field);
        us_staff.order(&Order::AttachCorps { army, field }).unwrap();
    }
    let front = if own_land {
        heart(&state, us).unwrap()
    } else {
        there
    };
    give(us_staff, field, Task::Front(front));
    for (f, staff) in staffs.iter_mut().filter(|(f, _)| *f != us) {
        let corps: Vec<_> = staff.armies().map(|a| a.id).collect();
        // 절반만 친다. 나머지는 제 땅을 지킨다.
        for (n, army) in corps.into_iter().enumerate() {
            let task = match n % 2 {
                0 => Task::Destroy(heart(&state, us).unwrap()),
                _ => Task::Front(heart(&state, *f).unwrap()),
            };
            give(staff, army, task);
        }
    }

    let mut sectors: BTreeMap<ProvinceId, ArmyId> = BTreeMap::new();
    let mut posts: BTreeMap<DivisionId, ProvinceId> = BTreeMap::new();
    while state.tick < ticks {
        let ours = &mut staffs[us.index()].1;
        if state.tick % 40 == 20 {
            let mut idle: Vec<_> = ours
                .divisions()
                .iter()
                .filter(|d| d.assignment == Assignment::Hold)
                .map(|d| (d.id, d.location))
                .collect();
            for _ in 0..2 + roll(4) {
                if idle.is_empty() {
                    break;
                }
                let (division, at) = idle.swap_remove(roll(idle.len()));
                let far = hops(world, at);
                let near = (0..far.len()).filter(|&p| far[p].is_some_and(|n| (1..=8).contains(&n)));
                let near: Vec<_> = near.collect();
                if !near.is_empty() {
                    let destination = ProvinceId::from_index(near[roll(near.len())]);
                    let _ = ours.order(&Order::Move {
                        division,
                        destination,
                    });
                }
            }
        }
        let mut input = Vec::new();
        for (faction, staff) in &mut staffs {
            let faction = *faction;
            let given = staff.commands().into_iter();
            input.extend(given.map(|order| Command { faction, order }));
        }

        let ours = &mut staffs[us.index()].1;
        let army = ours.armies().find(|a| a.id == field).unwrap().clone();
        let now: BTreeMap<_, _> = army.sectors.iter().copied().collect();
        let mut redrawn = false;
        let mut swapped = false;
        if !now.is_empty() && !sectors.is_empty() && now != sectors {
            redrawn = true;
            let moved = sectors.iter().filter_map(|(p, &old)| {
                now.get(p).filter(|&&new| new != old).map(|&new| (old, new))
            });
            let moved: BTreeSet<_> = moved.collect();
            swapped = moved.iter().any(|&(a, b)| moved.contains(&(b, a)));
        }
        count.redrawn += usize::from(redrawn);
        count.swapped += usize::from(swapped);
        let before = sectors.clone();
        if !now.is_empty() {
            sectors = now;
        }
        let mut held = BTreeMap::new();
        for d in ours.divisions() {
            let Some(post) = d.post.filter(|_| d.assignment == Assignment::Hold) else {
                continue;
            };
            held.insert(d.id, post);
            if let Some(&old) = posts.get(&d.id).filter(|old| **old != post) {
                let far = hops(world, old)[post.index()].unwrap_or(0);
                count.hops += far;
                count.far += usize::from(redrawn && far > FAR);
                count.far_swapped += usize::from(swapped && far > FAR);
            }
        }
        if std::env::var_os("SHOW").is_some() && swapped {
            let line = |s: &BTreeMap<ProvinceId, ArmyId>| -> String {
                let cells: Vec<_> = s.keys().map(|p| p.index()).collect();
                let near = |p: usize| world.provinces[p].edges.iter().map(|e| e.to.index());
                let line = sim::line_up(&cells, near);
                let of = |p: &usize| format!("{p}:{}", s[&ProvinceId::from_index(*p)].0);
                line.iter().map(of).collect::<Vec<_>>().join(" ")
            };
            let moves = held.iter().filter_map(|(id, new)| {
                let old = posts.get(id).filter(|old| *old != new)?;
                let corps = ours.divisions().iter().find(|d| d.id == *id)?.corps?;
                let far = hops(world, *old)[new.index()].unwrap_or(0);
                Some(format!(
                    "{}:{}>{}({far})",
                    corps.0,
                    old.index(),
                    new.index()
                ))
            });
            let moves: Vec<_> = moves.collect();
            println!(
                "own {own_land} seed {seed} t{}\n  was {}\n  now {}\n  moves {}",
                state.tick,
                line(&before),
                line(&sectors),
                moves.join(" ")
            );
        }
        posts = held;
        if let Some(Mission::Front { edges, .. }) = army.queue.first() {
            let cells: BTreeSet<_> = edges.iter().map(|e| e.0).collect();
            let stands = |p: &ProvinceId| {
                let mut all = state.divisions.iter();
                all.any(|d| d.faction == us && !d.retreating && d.location == *p)
            };
            count.cells += cells.len();
            count.empty += cells.iter().filter(|p| !stands(p)).count();
        }

        engine.step(&mut state, &input);
        for (f, staff) in &mut staffs {
            staff.observe(&View::build(world, &state, *f));
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [dir, scenario, nation, rest @ ..] = &args[..] else {
        eprintln!("sectors <data dir> <scenario> <nation> [seeds] [ticks]");
        std::process::exit(2);
    };
    let number = |n: usize, default: u64| rest.get(n).map_or(default, |a| a.parse().unwrap());
    let (seeds, ticks) = (number(0, 10), number(1, 600));
    let mut world = data::load(Path::new(dir), scenario).unwrap();
    world.time_limit = None;
    world.surrender_below = None;
    let us = world
        .factions
        .iter()
        .position(|f| f.key == *nation)
        .unwrap();
    println!("{scenario} {nation}, {seeds} matches, {ticks} ticks");
    println!(
        "front | redrawn | swapped | far walks (when swapped) | hops | empty / cells per match and tick"
    );
    for own_land in [false, true] {
        let mut c = Count::default();
        for seed in 1..=seeds {
            let us = FactionId::from_index(us);
            play(&world, us, own_land, seed, ticks, &mut c);
        }
        let all = usize::try_from(seeds * ticks).unwrap();
        let mean = |n: usize| format!("{}.{:02}", n / all, n * 100 / all % 100);
        println!(
            "{} | {} | {} | {} ({}) | {} | {} / {}",
            if own_land { "own land" } else { "enemy land" },
            c.redrawn,
            c.swapped,
            c.far,
            c.far_swapped,
            c.hops,
            mean(c.empty),
            mean(c.cells),
        );
    }
}
