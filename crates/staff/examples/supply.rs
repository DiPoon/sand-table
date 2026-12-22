//! 참모끼리 두는 판에서 물류와 시간을 잰다(docs/economy.md §9, §11). 검사가 아니라 재는 도구다.
//!
//! `cargo run --release -p staff --example supply -- <시나리오> <작전> [틱 수] [목록] [나라] [데이터] [시드] [줄마다 일] [찍는 간격]`
//! (레포의 루트에서)
//!
//! 작전은 `front`, `mainland`, `none`이고 군단마다 가장 가까운 접경에 건다. 마친 군단에는 하루마다 다시
//! 건다. 목록은 `on`이나 `off`(자동 생산 목록을 처음 차례로 모두 켜는가)나 `noraise`(사단 창설만
//! 끈다), 나라는 진영의 키나 `all`이다.
//! 나머지 나라는 명령하지 않는다. 시나리오가 `grid`나 `twenty`면 1만 칸의 격자다(나라 넷, 사단 천, 허브 천사백. `twenty`는 나라 스물이고
//! 첫 나라가 2,500칸에 사단 375다). 데이터 디렉토리에 `<시나리오>.stock`(칸의 키와 재고)이 있으면 처음
//! 재고로 쓴다. 찍는 간격을 주면 그만큼의 틱마다, 공장의 칸에서 거두는 보내기가 자리를 쥔 시간과 양, 길과 재고가 있는데
//! 일이 받지 못한 몫까지 찍는다.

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

/// 공장의 칸에서 허브로 거두는 보내기가 자리를 얼마나 쥐는가와, 일이 받지 못한 까닭. 구간마다 새로 센다.
#[derive(Default)]
struct Holding {
    /// 아직 걸려 있는 것: 번호, 건 틱, 건 양.
    live: std::collections::BTreeMap<u32, (u64, i64)>,
    done: u64,
    ticks: u64,
    longest: u64,
    amount: i64,
    /// 틱마다 쥔 수의 합.
    held: usize,
    /// 공장의 것이 아닌 것까지, 가장 많이 걸린 수.
    most: usize,
    /// 이번 구간에 새로 건 보내기의 수와 양, 종류마다: 공장의 칸에서 거두기, 허브 사이, 일하는 칸으로, 사단으로.
    kinds: [(usize, i64); 4],
    /// 틱마다 걸려 있는 수의 합, 종류마다.
    standing: [usize; 4],
    /// 이미 센 보내기의 가장 큰 번호.
    last: u32,
    /// 지난 틱에 다 옮기지 못하고 남아 있던 보내기와, 그러고도 없어진(거둔) 것의 수.
    left: std::collections::BTreeSet<u32>,
    back: usize,
    /// 틱마다 움직이지 않은 보내기의 수의 합.
    idle: usize,
    /// 일이 받지 못한 몫과, 그 가운데 반 넘게 찬 허브에서 그 틱에 남은 구간으로 댈 수 있던 것.
    unfed: i64,
    could: i64,
}

impl Holding {
    fn note(&mut self, world: &World, state: &State, faction: FactionId) {
        let list = &state.sends[faction.index()].list;
        let hub = |p: ProvinceId| state.provinces[p.index()].hub > 0;
        let gathers = list.iter().filter(|s| !hub(s.from()) && hub(s.to()));
        let mut live = std::collections::BTreeMap::new();
        for send in gathers {
            let new = (state.tick, send.left + send.moved);
            live.insert(send.id.0, *self.live.get(&send.id.0).unwrap_or(&new));
        }
        for (id, (since, amount)) in &self.live {
            if !live.contains_key(id) {
                self.done += 1;
                self.ticks += state.tick - since;
                self.longest = self.longest.max(state.tick - since);
                self.amount += amount;
            }
        }
        let works = state.factions[faction.index()].works.iter();
        let sites: std::collections::BTreeSet<_> = works
            .flat_map(|w| {
                let (a, b) = w.job.sites();
                [Some(a), b].into_iter().flatten()
            })
            .collect();
        for send in list {
            let kind = match (hub(send.from()), hub(send.to())) {
                (false, true) => 0,
                _ if sites.contains(&send.to()) => 2,
                (_, true) => 1,
                _ => 3,
            };
            self.standing[kind] += 1;
            if send.id.0 <= self.last {
                continue;
            }
            self.kinds[kind].0 += 1;
            self.kinds[kind].1 += send.left + send.moved;
        }
        let now: std::collections::BTreeSet<u32> = list.iter().map(|s| s.id.0).collect();
        self.back += self.left.difference(&now).count();
        self.left = list.iter().filter(|s| s.left > 0).map(|s| s.id.0).collect();
        self.idle += list.iter().filter(|s| s.moved == 0).count();
        self.last = list.last().map_or(self.last, |s| s.id.0.max(self.last));
        self.held += live.len();
        self.most = self.most.max(list.len());
        self.live = live;
        self.unfed(world, state, faction);
    }

    /// 일마다, 이번 틱에 더 받을 수 있던 몫. 구간은 같은 틱의 앞선 일이 쓴 만큼 줄인다.
    fn unfed(&mut self, world: &World, state: &State, faction: FactionId) {
        let economy = &world.rules.economy;
        let mut flow = std::collections::BTreeMap::new();
        for send in &state.sends[faction.index()].list {
            for pair in send.path.windows(2) {
                let edge = (pair[0].min(pair[1]), pair[0].max(pair[1]));
                *flow.entry(edge).or_insert(0) += send.moved;
            }
        }
        let embattled = state.embattled();
        let open = |p: ProvinceId| {
            world.passable(p) && state.controller(p) == Some(faction) && !embattled[p.index()]
        };
        for work in &state.factions[faction.index()].works {
            let (at, pace) = match work.job {
                sim::Job::Raise { at, unit_type, .. } => {
                    (at, world.unit_type(unit_type).raise_pace)
                }
                sim::Job::Factory { at, .. } => (at, economy.factory_build.pace),
                sim::Job::Hub { at, .. } => (at, economy.hub_build.pace),
                sim::Job::Rail { a, .. } => (a, economy.rail_build.pace),
                sim::Job::Demolish { .. } => continue,
            };
            let missing = pace - work.received;
            if missing <= 0 || !open(at) {
                continue;
            }
            self.unfed += missing;
            // 남은 구간으로 이어진, 반 넘게 찬 가장 가까운 허브. 길의 가장 좁은 자리만큼만 센다.
            let room = |flow: &std::collections::BTreeMap<_, i64>, a: ProvinceId, b: ProvinceId| {
                let edge = (a.min(b), a.max(b));
                let rail = state.rails.iter().find(|r| (r.a, r.b) == edge);
                economy.capacity(rail.map_or(0, |r| r.level))
                    - flow.get(&edge).copied().unwrap_or(0)
            };
            let mut from = std::collections::BTreeMap::from([(at, (at, missing))]);
            let mut queue = std::collections::VecDeque::from([at]);
            while let Some(here) = queue.pop_front() {
                let p = &state.provinces[here.index()];
                let narrowest = from[&here].1;
                if here != at && p.hub > 0 && 2 * p.stock >= economy.storage(p.hub) {
                    let mut step = here;
                    while step != at {
                        let next = from[&step].0;
                        *flow.entry((step.min(next), step.max(next))).or_insert(0) += narrowest;
                        step = next;
                    }
                    self.could += narrowest;
                    break;
                }
                for edge in &world.province(here).edges {
                    let left = room(&flow, here, edge.to).min(narrowest);
                    if open(edge.to) && left >= 5 * PRODUCT && !from.contains_key(&edge.to) {
                        from.insert(edge.to, (here, left));
                        queue.push_back(edge.to);
                    }
                }
            }
        }
    }

    fn print(&mut self, ticks: i64) {
        let done = self.done.max(1);
        println!(
            "      held {} (most of all sends {}), {} ticks each, longest {}, {} at once | works short {} a tick, {} of it could come",
            self.held / usize::try_from(ticks).unwrap(),
            self.most,
            self.ticks / done,
            self.longest,
            self.amount / PRODUCT / i64::try_from(done).unwrap(),
            self.unfed / PRODUCT / ticks,
            self.could / PRODUCT / ticks,
        );
        let of = |kind: usize| {
            let (n, amount) = self.kinds[kind];
            let six = 6 * n / usize::try_from(ticks).unwrap();
            let each = amount / PRODUCT / i64::try_from(n.max(1)).unwrap();
            let long = self.standing[kind] / n.max(1);
            format!("{six} of {each} for {long} ticks")
        };
        let [gathered, between, works, troops] = [0, 1, 2, 3].map(of);
        println!(
            "      new every 6 ticks: gathered {gathered}, between hubs {between}, to works {works}, to troops {troops}; called back {}; {} at a time, {} of them standing still",
            6 * self.back / usize::try_from(ticks).unwrap(),
            self.standing.iter().sum::<usize>() / usize::try_from(ticks).unwrap(),
            self.idle / usize::try_from(ticks).unwrap(),
        );
        let left = std::mem::take(&mut self.left);
        let live = std::mem::take(&mut self.live);
        *self = Self {
            live,
            last: self.last,
            left,
            ..Self::default()
        };
    }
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

/// 이슈 #46이 적은 가장 큰 판만 한 격자: 1만 칸, 나라 스물, 사단 1,500. 첫 나라가 2,500칸과 사단 375로 시작하고
/// 나머지가 남은 칸을 나눠 갖는다. 경제의 수치는 데이터의 것이다.
fn twenty(data: &Path) -> World {
    const SIZE: usize = 100;
    const FIRST: usize = 25; // 첫 나라의 세로줄
    let mut world = sim::testkit::grid(SIZE, SIZE, 20, 1);
    world.rules.economy = data::load(data, "duel").unwrap().rules.economy;
    for (nth, p) in world.provinces.iter_mut().filter(|p| p.hub > 0).enumerate() {
        p.factory = if nth % 3 == 0 { 2 } else { 0 };
    }
    let owner = |index: usize| match index % SIZE {
        x if x < FIRST => 0,
        x => 1 + (x - FIRST) * 19 / (SIZE - FIRST),
    };
    for (index, control) in world.initial_control.iter_mut().enumerate() {
        *control = Some(FactionId::from_index(owner(index)));
    }
    world.initial_divisions.clear();
    for faction in 0..20 {
        for n in 0..9 {
            sim::testkit::add_army(&mut world, faction, &format!("{n}"));
        }
        let cells: Vec<_> = (0..SIZE * SIZE).filter(|&i| owner(i) == faction).collect();
        let divisions = if faction == 0 { 375 } else { 59 };
        for d in 0..divisions {
            let army = sim::ArmyId::from_index(faction * 9 + d * 9 / divisions);
            let at = cells[d * cells.len() / divisions];
            sim::testkit::add_division(&mut world, faction, at, Some(army));
        }
    }
    world
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |n: usize, default: &str| args.get(n).cloned().unwrap_or(default.into());
    let (name, kind) = (arg(0, "duel"), arg(1, "mainland"));
    let ticks: u64 = arg(2, "400").parse().unwrap();
    let (list_arg, who, data) = (arg(3, "on"), arg(4, "all"), arg(5, "data"));
    let list_on = list_arg != "off";
    let seed: u64 = arg(6, "1").parse().unwrap();
    // 줄마다 함께 벌이는 일의 수를 바꿔 볼 때. 0이면 처음 값이다.
    let at_once: usize = arg(7, "0").parse().unwrap();
    let mut world: World = match name.as_str() {
        "grid" => large(),
        "twenty" => twenty(Path::new(&data)),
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
        .map(|f| {
            let mut staff = Staff::new(map.clone(), f);
            staff.receive_everywhere();
            (f, staff)
        })
        .collect();
    // 이만큼의 틱마다 그동안의 값을 찍는다. 0이면 끝에만 찍는다.
    let every: u64 = arg(8, "0").parse().unwrap();
    if list_on {
        let mut list = ProductionList::standard(&map);
        let on = |line| line != Line::Raise || list_arg != "noraise";
        list.lines = Line::STANDARD.map(|line| (line, on(line))).to_vec();
        if at_once > 0 {
            list.works = at_once;
        }
        for (_, staff) in &mut players {
            staff.order(&Order::SetProduction(list.clone())).unwrap();
        }
    }
    let first_control: Vec<_> = state.provinces.iter().map(|p| p.controller).collect();
    let mut tallies: Vec<Tally> = players.iter().map(|_| Tally::default()).collect();
    let (mut deciding, mut steps, mut together) =
        (Times::default(), Times::default(), Times::default());
    let mut deaths = vec![0; world.factions.len()];
    let mut periods: Vec<(i64, i64, i64, Holding)> = players
        .iter()
        .map(|_| (0, 0, 0, Holding::default()))
        .collect();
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
        if every > 0 {
            for (((faction, staff), tally), period) in
                players.iter().zip(&tallies).zip(&mut periods)
            {
                let (potential, wasted, used, holding) = period;
                holding.note(&world, &state, *faction);
                if state.tick.is_multiple_of(every) {
                    let n = i64::try_from(every).unwrap();
                    let use_now = tally.repaired + tally.built + tally.mustered;
                    let own = |p: &&sim::ProvinceState| p.controller == Some(*faction);
                    let own = state.provinces.iter().filter(own);
                    let full = own
                        .clone()
                        .filter(|p| p.factory > 0 && p.stock >= world.rules.economy.storage(p.hub));
                    let waits = staff.queued().iter().filter(|at| {
                        let p = &state.provinces[at.index()];
                        p.stock >= world.rules.economy.storage(p.hub)
                    });
                    let waits = waits.count();
                    println!(
                        "    {} {}: wasted {} of {}, used {}, factories {}, raised {}; land {}, {} full of which {} wait for a send",
                        world.factions[faction.index()].key,
                        state.tick,
                        (tally.wasted - *wasted) / PRODUCT / n,
                        (tally.potential - *potential) / PRODUCT / n,
                        (use_now - *used) / PRODUCT / n,
                        own.clone().map(|p| u32::from(p.factory)).sum::<u32>(),
                        state.factions[faction.index()].raised.iter().sum::<u32>(),
                        own.count(),
                        full.count(),
                        waits,
                    );
                    holding.print(n);
                    (*potential, *wasted, *used) = (tally.potential, tally.wasted, use_now);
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
                        .entry((lack.map(|l| l.1), work.paused()))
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
