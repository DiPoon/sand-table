//! 군단 여럿에 같은 국경을 따로 맡겼을 때 전선이 얼마나 차고 사단이 얼마나 옮기는지 센다(docs/operations.md §10).
//! 검사가 아니라 재는 도구다.
//!
//! `cargo run --release -p staff --example fronts -- [시드 수] [틱 수] [field] [list]`
//! (레포의 루트에서. 기본은 시드 하나, 1,000틱)
//!
//! 유럽에서 독일의 군단 여섯 가운데 둘은 폴란드 본토 섬멸, 넷은 저마다 전체 국경의 전선을 맡고, 줄마다 다른 나라가 독일
//! 본토를 친다. `field`를 주면 넷을 야전군 하나로 묶어 맡기고, `list`를 주면 독일이 자동 생산의 줄도 모두 켠다.

// 재는 도구다. 실패하면 그 자리에서 멈추는 것이 맞다.
#![allow(clippy::unwrap_used)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use sim::{ArmyId, Command, DivisionId, Engine, FactionId, ProvinceId, State, World};
use staff::{Assignment, Map, Mission, Order, ProductionList, Staff, Task};
use view::View;

/// 독일을 치는 나라들.
const ATTACKERS: [&[&str]; 5] = [
    &["danube"],
    &["france"],
    &["poland", "danube"],
    &["soviet"],
    &["poland"],
];

/// 한 판에서 센 것.
#[derive(Default)]
struct Count {
    /// 전선의 사단에 낸 이동 명령.
    marches: u64,
    /// 전선의 사단이 맡은 칸을 바꾼 횟수.
    moved: u64,
    /// 틱마다 더한 것: 전선의 칸, 사단이 맡은 칸, 전선을 맡은 사단으로 채울 수 있는 가장 많은 칸.
    cells: usize,
    held: usize,
    most: usize,
    ticks: usize,
    /// 끝에 남은 독일의 사단과 땅, 그리고 만든 사단.
    left: (usize, usize),
    raised: u32,
}

/// 다른 나라의 땅 가운데 본토의 칸 하나: 생산 시설이 가장 큰 곳.
fn heart(state: &State, of: FactionId) -> ProvinceId {
    let all = state.provinces.iter().enumerate();
    let own = all.filter(|(_, p)| p.controller == Some(of));
    let best = own.max_by_key(|(i, p)| (p.factory, usize::MAX - i));
    ProvinceId::from_index(best.unwrap().0)
}

fn give(staff: &mut Staff, army: ArmyId, task: Task) {
    let known = staff.armies().find(|a| a.id == army).unwrap();
    let order_id = known.last_order_id + 1;
    let queue = Order::Queue {
        army,
        order_id,
        task,
    };
    staff.order(&queue).unwrap();
    staff.order(&Order::Start { army }).unwrap();
}

/// 이 진영의 군단들. 번호 순이다.
fn corps(staff: &mut Staff) -> Vec<ArmyId> {
    staff.armies().filter(|a| !a.field).map(|a| a.id).collect()
}

fn play(world: &World, attackers: &[&str], seed: u64, ticks: u64, how: &[String]) -> Count {
    let faction = |key: &str| {
        let at = world.factions.iter().position(|f| f.key == key);
        FactionId::from_index(at.unwrap())
    };
    let us = faction("germany");
    let mut engine = Engine::new(world.clone());
    let mut state = engine.initial_state(seed);
    let map = Map::of(world);
    let mut staffs: Vec<_> = (0..world.factions.len())
        .map(FactionId::from_index)
        .map(|f| (f, Staff::new(map.clone(), f)))
        .collect();
    for (f, staff) in &mut staffs {
        staff.observe(&View::build(world, &state, *f));
    }

    let germany = &mut staffs[us.index()].1;
    let all = corps(germany);
    let (on_poland, on_front) = all.split_at(2);
    for &army in on_poland {
        give(
            germany,
            army,
            Task::Destroy(heart(&state, faction("poland"))),
        );
    }
    if how.iter().any(|h| h == "field") {
        germany
            .order(&Order::CreateField { army: on_front[0] })
            .unwrap();
        let field = germany.armies().find(|a| a.field).unwrap().id;
        for &army in &on_front[1..] {
            let field = Some(field);
            germany.order(&Order::AttachCorps { army, field }).unwrap();
        }
        give(germany, field, Task::Front(heart(&state, us)));
    } else {
        for &army in on_front {
            give(germany, army, Task::Front(heart(&state, us)));
        }
    }
    if how.iter().any(|h| h == "list") {
        let mut list = ProductionList::standard(&map);
        list.lines.iter_mut().for_each(|(_, on)| *on = true);
        germany.order(&Order::SetProduction(list)).unwrap();
    }
    for key in attackers {
        let staff = &mut staffs[faction(key).index()].1;
        for army in corps(staff) {
            give(staff, army, Task::Destroy(heart(&state, us)));
        }
    }

    let mut count = Count::default();
    let mut posts: BTreeMap<DivisionId, ProvinceId> = BTreeMap::new();
    while state.tick < ticks {
        let mut input = Vec::new();
        for (faction, staff) in &mut staffs {
            let given = staff.commands();
            if *faction == us {
                let ours: BTreeSet<_> = staff
                    .divisions()
                    .iter()
                    .filter(|d| d.corps.is_some_and(|c| on_front.contains(&c)))
                    .map(|d| d.id)
                    .collect();
                let marches = given.iter().filter(
                    |o| matches!(o, sim::Order::March { division, .. } if ours.contains(division)),
                );
                count.marches += u64::try_from(marches.count()).unwrap();
                look(staff, &ours, &mut posts, &mut count);
            }
            let faction = *faction;
            input.extend(given.into_iter().map(|order| Command { faction, order }));
        }
        engine.step(&mut state, &input);
        for (f, staff) in &mut staffs {
            staff.observe(&View::build(world, &state, *f));
        }
    }
    let own = state.divisions.iter().filter(|d| d.faction == us).count();
    let land = state.provinces.iter();
    let land = land.filter(|p| p.controller == Some(us)).count();
    count.left = (own, land);
    count.raised = state.factions[us.index()].raised.iter().sum();
    count
}

/// 이번 틱에 정한 자리를 센다.
fn look(
    staff: &mut Staff,
    ours: &BTreeSet<DivisionId>,
    posts: &mut BTreeMap<DivisionId, ProvinceId>,
    count: &mut Count,
) {
    let mut cells = BTreeSet::new();
    for army in staff.armies().filter(|a| a.running) {
        if let Some(Mission::Front { edges, .. }) = army.queue.first() {
            cells.extend(edges.iter().map(|e| e.0));
        }
    }
    let mut held = BTreeSet::new();
    let mut guards = 0;
    for d in staff.divisions().iter().filter(|d| ours.contains(&d.id)) {
        let Some(post) = d.post.filter(|_| d.assignment == Assignment::Hold) else {
            continue;
        };
        guards += 1;
        held.insert(post);
        if posts.insert(d.id, post).is_some_and(|old| old != post) {
            count.moved += 1;
        }
    }
    count.ticks += 1;
    count.cells += cells.len();
    count.held += held.len();
    count.most += guards.min(cells.len());
}

/// 틱마다의 평균. 소수점 아래 한 자리다.
fn mean(sum: usize, n: usize) -> String {
    let tenths = (sum * 10 + n / 2) / n;
    format!("{}.{}", tenths / 10, tenths % 10)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let number = |n: usize, default: u64| args.get(n).map_or(default, |a| a.parse().unwrap());
    let (seeds, ticks) = (number(0, 1), number(1, 1000));
    let how = args.get(2..).unwrap_or_default();
    let mut world = data::load(Path::new("data"), "europe").unwrap();
    world.time_limit = None;
    println!("attackers | seed | marches | moved | held / most / cells | divisions, land, raised");
    for attackers in ATTACKERS {
        for seed in 1..=seeds {
            let c = play(&world, attackers, seed, ticks, how);
            println!(
                "{} | {seed} | {} | {} | {} / {} / {} | {}, {}, {}",
                attackers.join("+"),
                c.marches,
                c.moved,
                mean(c.held, c.ticks),
                mean(c.most, c.ticks),
                mean(c.cells, c.ticks),
                c.left.0,
                c.left.1,
                c.raised
            );
        }
    }
}
