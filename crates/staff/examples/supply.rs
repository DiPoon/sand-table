//! 참모끼리 두는 판에서 물류와 시간을 잰다(docs/economy.md §9, §11). 검사가 아니라 재는 도구다.
//!
//! `cargo run --release -p staff --example supply -- <시나리오> <작전> [틱 수] [목록] [나라] [데이터] [시드]`
//! (레포의 루트에서)
//!
//! 작전은 `front`, `mainland`, `none`이고 군단마다 가장 가까운 접경에 건다. 마친 군단에는 하루마다 다시
//! 건다. 목록은 `on`이나 `off`(자동 생산 목록을 처음 차례로 모두 켜는가), 나라는 진영의 키나 `all`이다.
//! 나머지 나라는 명령하지 않는다. 시나리오가 `grid`면 데이터 대신 1만 칸의 격자다(나라 넷, 사단 천, 허브 천사백). 데이터 디렉토리에 `<시나리오>.stock`(칸의 키와 재고)이 있으면 처음
//! 재고로 쓴다.

// 재는 도구다. 실패하면 그 자리에서 멈추는 것이 맞다.
#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::time::{Duration, Instant};

use sim::{Command, Engine, FactionId, PRODUCT, ProvinceId, State, World};
use staff::{Line, Map, Order, ProductionList, Staff, Task};
use view::View;

/// 쉬는 군단마다 작전 하나. 군단은 사단이 있는 곳에서 가까운 접경을 맡는다.
fn launch(map: &Map, state: &State, staff: &mut Staff, faction: FactionId, kind: &str) {
    let ours = |p: ProvinceId| state.controller(p) == Some(faction);
    let roads = |p: ProvinceId| map.provinces[p.index()].roads.iter().map(|r| r.to);
    let open = |p: ProvinceId| map.provinces[p.index()].passable;
    let idle: Vec<_> = staff
        .armies()
        .filter(|a| !a.active())
        .map(|a| (a.id, a.queue.is_empty(), a.last_order_id))
        .collect();
    for (id, empty, last) in idle {
        let Some(first) = state.divisions.iter().find(|d| d.army == Some(id)) else {
            continue;
        };
        let mut seen = vec![false; state.provinces.len()];
        seen[first.location.index()] = true;
        let mut queue = vec![first.location];
        let mut next = 0;
        let mut border = None;
        while let Some(&here) = queue.get(next) {
            next += 1;
            if ours(here)
                && let Some(hostile) = roads(here).find(|&q| open(q) && !ours(q))
            {
                border = Some((here, hostile));
                break;
            }
            for q in roads(here) {
                if open(q) && ours(q) && !seen[q.index()] {
                    seen[q.index()] = true;
                    queue.push(q);
                }
            }
        }
        let Some((here, hostile)) = border else {
            continue;
        };
        if empty {
            let task = match kind {
                "front" => Task::Front(here),
                "mainland" => Task::Destroy(hostile),
                other => panic!("no such operation: {other}"),
            };
            let order_id = last + 1;
            let queue = Order::Queue {
                army: id,
                order_id,
                task,
            };
            staff.order(&queue).unwrap();
        }
        // 실패로 멈춰 있으면 풀기만 한다.
        let _ = staff.order(&Order::Start { army: id });
    }
}

#[derive(Default)]
struct Times(Vec<Duration>);

impl Times {
    fn print(&mut self, what: &str) {
        self.0.sort_unstable();
        let n = self.0.len();
        let mean = self.0.iter().sum::<Duration>() / u32::try_from(n).unwrap();
        let at = |permille: usize| self.0[(n - 1) * permille / 1000];
        println!(
            "  {what}: mean {mean:.2?}, median {:.2?}, 99% {:.2?}, longest {:.2?}",
            at(500),
            at(990),
            at(1000)
        );
    }
}

/// 한 진영이 판 내내 한 것.
#[derive(Default)]
struct Tally {
    potential: i64,
    made: i64,
    repaired: i64,
    built: i64,
    mustered: i64,
    wasted: i64,
    /// 전선에 선 사단의 병력과 조직력(‰)의 합과 수.
    strength: i64,
    org: i64,
    standing: i64,
    /// 서버에 낸 명령. 이동과 정지는 뺀다.
    orders: usize,
    most_orders: usize,
}

/// 벤치 `step/10k`만 한 격자. 공장은 허브 셋에 하나이고, 허브는 절반까지 차 있다.
fn large() -> World {
    let mut world = sim::testkit::grid(100, 100, 4, 250);
    for (nth, p) in world.provinces.iter_mut().filter(|p| p.hub > 0).enumerate() {
        p.factory = if nth % 3 == 0 { 2 } else { 0 };
    }
    // 군단은 나라마다 아홉까지다.
    for faction in 0..4 {
        for n in 0..9 {
            sim::testkit::add_army(&mut world, faction, &format!("{n}"));
        }
    }
    for (d, division) in world.initial_divisions.iter_mut().enumerate() {
        let army = division.faction.index() * 9 + d % 250 / 28;
        division.army = Some(sim::ArmyId::from_index(army));
    }
    world
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |n: usize, default: &str| args.get(n).cloned().unwrap_or(default.into());
    let (name, kind) = (arg(0, "duel"), arg(1, "mainland"));
    let ticks: u64 = arg(2, "400").parse().unwrap();
    let (list_on, who, data) = (arg(3, "on") == "on", arg(4, "all"), arg(5, "data"));
    let seed: u64 = arg(6, "1").parse().unwrap();
    let mut world: World = match name.as_str() {
        "grid" => large(),
        name => data::load(Path::new(&data), name).unwrap(),
    };
    world.time_limit = None;
    let map = Map::of(&world);
    let mut engine = Engine::new(world.clone());
    let mut state = engine.initial_state(seed);
    if let Ok(stocks) = std::fs::read_to_string(Path::new(&data).join(format!("{name}.stock"))) {
        for line in stocks.lines() {
            let (key, stock) = line.split_once(' ').unwrap();
            let at = world
                .provinces
                .binary_search_by(|p| p.key.as_str().cmp(key))
                .unwrap();
            state.provinces[at].stock = stock.parse().unwrap();
        }
    }
    let mut players: Vec<(FactionId, Staff)> = (0..world.factions.len())
        .filter(|&i| who == "all" || world.factions[i].key == who)
        .map(FactionId::from_index)
        .map(|f| (f, Staff::new(map.clone(), f)))
        .collect();
    if list_on {
        let mut list = ProductionList::standard(&map);
        list.lines = Line::STANDARD.map(|line| (line, true)).to_vec();
        for (_, staff) in &mut players {
            staff.order(&Order::SetProduction(list.clone())).unwrap();
        }
    }
    let first_control: Vec<_> = state.provinces.iter().map(|p| p.controller).collect();
    let mut tallies: Vec<Tally> = players.iter().map(|_| Tally::default()).collect();
    let (mut deciding, mut steps, mut together) =
        (Times::default(), Times::default(), Times::default());
    let mut deaths = vec![0; world.factions.len()];
    while state.tick < ticks && !state.is_over(&world) {
        let mut input = Vec::new();
        let mut whole = Duration::ZERO;
        for ((faction, staff), tally) in players.iter_mut().zip(&mut tallies) {
            if state.factions[faction.index()].defeat.is_some() {
                continue;
            }
            let view = View::build(&world, &state, *faction);
            let start = Instant::now();
            staff.observe(&view);
            let mut spent = start.elapsed();
            if kind != "none" && state.tick.is_multiple_of(24) {
                launch(&map, &state, staff, *faction, &kind);
            }
            let start = Instant::now();
            let given = staff.commands();
            spent += start.elapsed();
            deciding.0.push(spent);
            whole += spent;
            let others = given.iter().filter(|o| o.division().is_none()).count();
            tally.orders += others;
            tally.most_orders = tally.most_orders.max(others);
            let faction = *faction;
            input.extend(given.into_iter().map(|order| Command { faction, order }));
        }
        together.0.push(whole);
        let owner: Vec<_> = state.divisions.iter().map(|d| (d.id, d.faction)).collect();
        let start = Instant::now();
        let result = engine.step(&mut state, &input);
        steps.0.push(start.elapsed());
        for rejection in &result.rejections {
            let order = &input[rejection.index].order;
            if order.division().is_none() {
                println!(
                    "  {}: refused {:?}: {order:?}",
                    state.tick, rejection.reason
                );
            }
        }
        for death in &result.deaths {
            let at = owner
                .binary_search_by_key(&death.division, |d| d.0)
                .unwrap();
            deaths[owner[at].1.index()] += 1;
        }
        for ((faction, _), tally) in players.iter().zip(&mut tallies) {
            let books = &state.factions[faction.index()];
            tally.potential += books.potential;
            tally.made += books.made;
            tally.repaired += books.repaired;
            tally.built += books.built;
            tally.mustered += books.mustered;
            tally.wasted += books.wasted;
            for d in state.divisions.iter().filter(|d| d.faction == *faction) {
                let enemy = |p: ProvinceId| {
                    world.passable(p) && state.controller(p).is_some_and(|c| c != *faction)
                };
                let edges = &world.province(d.location).edges;
                if enemy(d.location) || edges.iter().any(|e| enemy(e.to)) {
                    let unit = world.unit_type(d.unit_type);
                    tally.strength += i64::from(d.strength) * 1000 / i64::from(unit.max_strength);
                    tally.org += i64::from(d.org) * 1000 / i64::from(unit.max_org);
                    tally.standing += 1;
                }
            }
        }
    }
    let n = i64::try_from(state.tick).unwrap();
    println!(
        "{name} {kind} list={list_on} {who} seed {seed}: {n} ticks, {} divisions left",
        state.divisions.len()
    );
    println!(
        "  nation | potential made repaired built mustered wasted (a tick) | front: strength org (permille) \
         | stock | divisions lost raised | land then now | factories | orders a tick, most"
    );
    for ((faction, _), t) in players.iter().zip(&tallies) {
        let tick = |sum: i64| sum / PRODUCT / n;
        let land = |control: &[Option<FactionId>]| {
            control.iter().filter(|c| **c == Some(*faction)).count()
        };
        let now: Vec<_> = state.provinces.iter().map(|p| p.controller).collect();
        let own = state
            .provinces
            .iter()
            .filter(|p| p.controller == Some(*faction));
        let (stock, factories) = own.fold((0, 0), |(s, f), p| {
            (s + p.stock / PRODUCT, f + u32::from(p.factory))
        });
        let books = &state.factions[faction.index()];
        let orders = 100 * u64::try_from(t.orders).unwrap() / state.tick; // 틱당, 100분의 1
        println!(
            "  {} | {} {} {} {} {} {} | {} {} | {stock} | {} {} {} | {} {} | {factories} | {}.{:02} {}",
            world.factions[faction.index()].key,
            tick(t.potential),
            tick(t.made),
            tick(t.repaired),
            tick(t.built),
            tick(t.mustered),
            tick(t.wasted),
            t.strength / t.standing.max(1),
            t.org / t.standing.max(1),
            state
                .divisions
                .iter()
                .filter(|d| d.faction == *faction)
                .count(),
            deaths[faction.index()],
            books.raised.iter().sum::<u32>(),
            land(&first_control),
            land(&now),
            orders / 100,
            orders % 100,
            t.most_orders,
        );
    }
    if std::env::var_os("SUPPLY_WHY").is_some() {
        for (faction, staff) in &players {
            let books = &state.factions[faction.index()];
            println!("  {}:", world.factions[faction.index()].key);
            for line in Line::STANDARD {
                let own = staff.auto_works().iter().filter(|w| w.line == line);
                let mut seen = std::collections::BTreeMap::new();
                for own in own {
                    let work = books.works.iter().find(|w| w.id == own.id);
                    let lack = staff.lacking_works().iter().find(|l| l.0 == own.id);
                    let Some(work) = work else { continue };
                    let entry = seen
                        .entry((lack.map(|l| l.1), work.paused))
                        .or_insert((0, 0));
                    *entry = (entry.0 + 1, entry.1 + work.received / PRODUCT);
                }
                println!("    {line:?}: {:?} {seen:?}", staff.standing(line));
            }
            let economy = &world.rules.economy;
            for (index, p) in state.provinces.iter().enumerate() {
                let mine = p.controller == Some(*faction);
                if mine && p.factory > 0 && p.stock >= economy.storage(p.hub) {
                    let at = ProvinceId::from_index(index);
                    let sends = state.sends[faction.index()].list.iter();
                    let out: Vec<_> = sends
                        .filter(|s| s.from() == at)
                        .map(|s| (s.path.len(), s.left / PRODUCT, s.moved / PRODUCT))
                        .collect();
                    println!(
                        "    full: {index} factory {} hub {} sends {out:?}",
                        p.factory, p.hub
                    );
                }
            }
            let sends = &state.sends[faction.index()].list;
            let moved: i64 = sends.iter().map(|s| s.moved).sum();
            let idle = sends.iter().filter(|s| s.moved == 0).count();
            println!(
                "    sends {} moving {} idle {idle}",
                sends.len(),
                moved / PRODUCT
            );
            let mut lacks = std::collections::BTreeMap::new();
            for (_, lack) in staff.lacking_divisions() {
                *lacks.entry(*lack).or_insert(0) += 1;
            }
            println!("    divisions without: {lacks:?}");
        }
    }
    deciding.print("one staff");
    together.print("all staffs of a tick");
    steps.print("the engine's step");
}
