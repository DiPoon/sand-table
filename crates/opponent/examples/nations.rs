//! 모든 나라를 상대가 맡은 판을 서버 없이 돌려, 나라마다 땅과 공장과 사단이 어떻게 달라지는지 찍는다.
//!
//! `cargo run --release -p opponent --example nations <시나리오> [틱 수] [시드] [몇 틱마다] [방식] [데이터 디렉토리]`
//! (레포의 루트에서)
//!
//! 방식은 `attack`과 `defend`(모든 나라를 그 방침으로), `log`(공세를 벌이고 거둘 때마다 찍기), `land`(바닷길을 지운
//! 세계: 아무도 배를 타지 못한다), `trails`와 `land-trails`(틱마다의 자취와, 사단이 처음 바다로 나선 틱을 찍기)다.
//! 줄마다 나라의 땅/공장 레벨의 합/사단과, 그사이 한 틱에 쓴 시간을 적는다: 상대 모두의 합, 그 가운데 가장 긴 틱, 상대 하나의
//! 가장 긴 것, 엔진의 `step`.
//!
//! `log`는 상륙이 단계를 넘어갈 때도 찍는다. 끝에는 나라마다 상륙한 횟수와 바다에서 잃은 사단과 군함을 적는다.
//!
//! 끝에는 판이 끝난 틱과 이긴 나라, 주인이 바뀐 해안의 허브, 그리고 **자취**를 찍는다. 자취는 틱마다의 땅과 사단을
//! 값 하나로 이어 줄인 것이다. 상태의 해시와 달리 인코딩에 필드가 늘어도 그대로라서, 고치기 전과 뒤에 판이 틱마다
//! 같았는지를 이것으로 견준다.

// 재는 도구다. 실패하면 그 자리에서 멈추는 것이 맞다.
#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::time::{Duration, Instant};

use std::fmt::Write as _;

use opponent::{Goal, Opponent, Phase, Policy, Written, settle};
use sha2::{Digest, Sha256};
use sim::{Command, Engine, FactionId, ProvinceId, State, World};
use view::View;

/// 나라마다 (땅, 공장 레벨의 합, 사단).
fn tally(world: &World, state: &State) -> Vec<(usize, u32, usize)> {
    let mut all = vec![(0, 0, 0); world.factions.len()];
    for p in &state.provinces {
        if let Some(owner) = p.controller {
            all[owner.index()].0 += 1;
            all[owner.index()].1 += u32::from(p.factory);
        }
    }
    for d in &state.divisions {
        all[d.faction.index()].2 += 1;
    }
    all
}

/// 땅과 사단을 앞의 자취에 이어 줄인다. 상태의 인코딩과 관계없이, 여기 적는 것만 본다.
fn trail(before: &str, state: &State) -> String {
    let mut text = before.to_string();
    for p in &state.provinces {
        let owner = p.controller.map_or(0, FactionId::get);
        let works = (p.factory, p.hub, p.factory_work, p.hub_work);
        write!(text, "{owner} {works:?} {};", p.stock).unwrap();
    }
    for r in &state.rails {
        write!(text, "{} {} {} {};", r.a.0, r.b.0, r.level, r.work).unwrap();
    }
    for d in &state.divisions {
        let (id, unit, at) = (d.id.0, d.unit_type.0, d.location.0);
        let (strength, org, retreating) = (d.strength, d.org, d.retreating);
        let entered = d.entry.map(|e| (e.from.0, e.tick));
        let path: Vec<_> = d.path.iter().map(|p| p.0).collect();
        write!(
            text,
            "{id} {unit} {at} {strength} {org} {retreating} {:?} {entered:?} {path:?} {};",
            d.role, d.progress
        )
        .unwrap();
    }
    let bytes = Sha256::digest(text.as_bytes());
    bytes[..8].iter().map(|b| format!("{b:02x}")).collect()
}

/// 해안에 허브가 있는 칸과 그 주인.
fn coast_hubs(world: &World, state: &State) -> Vec<(ProvinceId, Option<FactionId>)> {
    let all = (0..world.provinces.len()).map(ProvinceId::from_index);
    all.filter(|&p| world.province(p).coast && world.province(p).hub > 0)
        .map(|p| (p, state.controller(p)))
        .collect()
}

/// 쓴 시간.
#[derive(Default)]
struct Spent {
    ticks: u32,
    opponents: Duration,
    longest: Duration,
    alone: Duration,
    step: Duration,
    slowest: Duration,
}

/// 한 나라가 바다에서 한 것과 잃은 것.
#[derive(Clone, Default)]
struct Sea {
    planned: u32,
    crossed: u32,
    ashore: u32,
    returned: u32,
    won: u32,
    troops: u32,
    ships: u32,
}

/// 바다를 건너기 시작한 상륙의 끝을 세는 표. `[빈 해안, 지킨 해안]`이고, 지킨 것은 건너기 시작할 때 해안이나 항구에 적
/// 사단이 있던 것이다.
#[derive(Default)]
struct Landed {
    crossed: [u32; 2],
    won: [u32; 2],
    /// 항구를 딴 지 열흘, 마흔 날 뒤에도 가지고 있는 것과 그때까지 판이 이어진 것.
    held: [[(u32, u32); 2]; 2],
}

impl Spent {
    fn add(&mut self, opponents: Duration, step: Duration) {
        self.ticks += 1;
        self.opponents += opponents;
        self.longest = self.longest.max(opponents);
        self.step += step;
        self.slowest = self.slowest.max(step);
    }

    fn merge(&mut self, other: &Self) {
        self.ticks += other.ticks;
        self.opponents += other.opponents;
        self.longest = self.longest.max(other.longest);
        self.alone = self.alone.max(other.alone);
        self.step += other.step;
        self.slowest = self.slowest.max(other.slowest);
    }
}

impl std::fmt::Display for Spent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mean = |whole: Duration| whole / self.ticks.max(1);
        write!(
            f,
            "opponents {:.1?} (longest {:.0?}, one alone {:.0?}), step {:.1?} (longest {:.0?})",
            mean(self.opponents),
            self.longest,
            self.alone,
            mean(self.step),
            self.slowest
        )
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |n: usize, default: &str| args.get(n).cloned().unwrap_or(default.into());
    let (mut world, written) =
        data::load_with_policies(Path::new(&arg(5, "data")), &arg(0, "europe")).unwrap();
    let ticks: u64 = arg(1, "2400").parse().unwrap();
    let seed: u64 = arg(2, "1").parse().unwrap();
    let every: u64 = arg(3, "240").parse().unwrap();
    let mode = arg(4, "");
    let log = mode == "log";
    let trails = mode.ends_with("trails");
    if mode.starts_with("land") {
        for province in &mut world.provinces {
            province.lanes.clear();
        }
    }
    let policies = policies(&written, &mode, seed);
    let mut engine = Engine::new(world.clone());
    let mut state = engine.initial_state(seed);
    let mut opponents: Vec<_> = (0..world.factions.len())
        .map(FactionId::from_index)
        .map(|f| Opponent::of(&world, f, policies[f.index()]))
        .collect();
    print!("tick ");
    for (f, p) in world.factions.iter().zip(&policies) {
        let mark = if *p == Policy::Attack { "*" } else { "" };
        print!("| {}{mark} ", f.key);
    }
    println!();
    let row = |state: &State| {
        print!("{:5}", state.tick);
        for ((land, factories, divisions), f) in tally(&world, state).iter().zip(&state.factions) {
            match f.defeat {
                Some(_) => print!("| -- "),
                None => print!("| {land}/{factories}/{divisions} "),
            }
        }
    };
    row(&state);
    println!();
    let mut goals = vec![None; opponents.len()];
    let (mut whole, mut lately) = (Spent::default(), Spent::default());
    let mut landings = vec![None; opponents.len()];
    let mut sea = vec![Sea::default(); opponents.len()];
    let mut counts = vec![[0u32; 3]; opponents.len()];
    let mut landed = Landed::default();
    let mut guarded = vec![0; opponents.len()];
    let mut ports = Vec::new(); // (볼 틱, 지킨 해안인가, 며칠째의 것, 항구, 나라)
    let first_hubs = coast_hubs(&world, &state);
    let mut hubs = first_hubs.clone();
    let mut hubs_taken = 0;
    let mut trail_so_far = String::new();
    let mut at_sea = std::collections::BTreeSet::new(); // 바다로 나선 적이 있는 사단
    while state.tick < ticks && !state.is_over(&world) {
        let mut commands = Vec::new();
        let mut together = Duration::ZERO;
        for (index, opponent) in opponents.iter_mut().enumerate() {
            if state.factions[index].defeat.is_some() {
                continue;
            }
            let faction = FactionId::from_index(index);
            let view = View::build(&world, &state, faction);
            let start = Instant::now();
            let orders = opponent.turn(&view);
            let alone = start.elapsed();
            together += alone;
            lately.alone = lately.alone.max(alone);
            commands.extend(orders.into_iter().map(|order| Command { faction, order }));
            let goal = opponent.general().offensive().map(|o| (o.goal, o.since));
            if goal != goals[index] {
                if let Some((g, _)) = goal {
                    counts[index][usize::from(g == Goal::Home)] += 1;
                }
                if log {
                    let name = |f: FactionId| world.factions[f.index()].key.as_str();
                    let what = match opponent.general().offensive() {
                        None => "stops".to_string(),
                        Some(o) => {
                            let goal = match o.goal {
                                Goal::Home => "home",
                                Goal::Relief => "relief",
                                Goal::Pocket => "pocket",
                                Goal::Nation(n) => name(n),
                            };
                            let sent = o.corps.len();
                            let largest = o.area.iter().max_by_key(|p| world.province(**p).factory);
                            let city = &world.province(*largest.unwrap()).name;
                            format!(
                                "-> {goal} with {sent} corps, {} cells near {city}",
                                o.area.len()
                            )
                        }
                    };
                    println!("{:5}   {} {what}", state.tick, name(faction));
                }
                goals[index] = goal;
            }
        }
        for (index, opponent) in opponents.iter().enumerate() {
            let now = opponent.general().landing().cloned();
            let phase = |l: &Option<opponent::Landing>| l.as_ref().map(|l| (l.port, l.phase));
            if phase(&now) == phase(&landings[index]) {
                continue;
            }
            let at = |p: ProvinceId| world.province(p).name.as_str();
            let what = match (&now, &landings[index]) {
                (Some(l), before) => {
                    match l.phase {
                        Phase::Gathering => sea[index].planned += 1,
                        Phase::Crossing => {
                            sea[index].crossed += 1;
                            let foe = state.divisions.iter().any(|d| {
                                d.faction.index() != index
                                    && (d.location == l.shore || d.location == l.port)
                            });
                            guarded[index] = usize::from(foe);
                            landed.crossed[guarded[index]] += 1;
                        }
                        Phase::Ashore => sea[index].ashore += 1,
                        Phase::Returning => sea[index].returned += 1,
                    }
                    let foes = state.divisions.iter().filter(|d| d.location == l.shore);
                    let same = before.is_some();
                    format!(
                        "{:?} from {} to {} at {} ({} there{})",
                        l.phase,
                        at(l.from),
                        at(l.port),
                        at(l.shore),
                        foes.count(),
                        if same { "" } else { ", new" }
                    )
                }
                (None, Some(l)) => {
                    let won = state.controller(l.port) == Some(FactionId::from_index(index));
                    sea[index].won += u32::from(won);
                    if won && l.phase != Phase::Gathering {
                        let kind = guarded[index];
                        landed.won[kind] += 1;
                        for (which, days) in [10, 40].into_iter().enumerate() {
                            ports.push((state.tick + days * 24, kind, which, l.port, index));
                        }
                    }
                    let what = if won { "won" } else { "called off" };
                    format!("{what} {}, was {:?}", at(l.port), l.phase)
                }
                (None, None) => continue,
            };
            if log {
                let key = &world.factions[index].key;
                println!("{:5}   {key} landing: {what}", state.tick);
            }
            landings[index] = now;
        }
        ports.retain(|&(tick, kind, which, port, index)| {
            if tick == state.tick {
                let ours = state.controller(port) == Some(FactionId::from_index(index));
                landed.held[kind][which].0 += u32::from(ours);
                landed.held[kind][which].1 += 1;
            }
            tick > state.tick
        });
        let afloat: Vec<_> = state
            .divisions
            .iter()
            .filter(|d| world.is_sea(d.location))
            .map(|d| (d.id, d.faction, world.unit_type(d.unit_type).naval))
            .collect();
        let start = Instant::now();
        let result = engine.step(&mut state, &commands);
        for (id, faction, naval) in afloat {
            if state.divisions.binary_search_by_key(&id, |d| d.id).is_err() {
                let lost = &mut sea[faction.index()];
                *(if naval {
                    &mut lost.ships
                } else {
                    &mut lost.troops
                }) += 1;
            }
        }
        lately.add(together, start.elapsed());
        trail_so_far = trail(&trail_so_far, &state);
        if trails {
            let next = |d: &sim::Division| d.path.front().copied().unwrap_or(d.location);
            for d in state.divisions.iter().filter(|d| world.is_sea(next(d))) {
                if at_sea.insert(d.id) {
                    let from = &world.province(d.location).name;
                    let way = if d.retreating { "falls back" } else { "sails" };
                    let nation = &world.factions[d.faction.index()].key;
                    println!("sea {} {nation} {} {way} from {from}", state.tick, d.name);
                }
            }
            println!("at {} {trail_so_far}", state.tick);
        }
        let now = coast_hubs(&world, &state);
        hubs_taken += now.iter().zip(&hubs).filter(|(a, b)| a != b).count();
        hubs = now;
        for r in &result.rejections {
            let Command { faction, order } = &commands[r.index];
            counts[faction.index()][2] += 1;
            opponents[faction.index()].refused(order.clone());
        }
        if state.tick.is_multiple_of(every) {
            row(&state);
            println!("| {lately}");
            whole.merge(&std::mem::take(&mut lately));
        }
    }
    whole.merge(&lately);
    for (f, [nation, home, refused]) in world.factions.iter().zip(&counts) {
        println!(
            "{}: {nation} offensives, {home} to take land back, {refused} refused",
            f.key
        );
    }
    for (index, (f, s)) in world.factions.iter().zip(&sea).enumerate() {
        let own = state
            .divisions
            .iter()
            .filter(|d| d.faction.index() == index);
        let ships = own.filter(|d| world.unit_type(d.unit_type).naval).count();
        println!(
            "sea of {}: {} landings planned, {} crossed, {} ashore, {} won, {} turned back; lost {} divisions and {} ships at sea, {ships} ships now",
            f.key, s.planned, s.crossed, s.ashore, s.won, s.returned, s.troops, s.ships
        );
    }
    for (kind, name) in ["empty", "held"].into_iter().enumerate() {
        println!(
            "landings on {name} shores: {} crossed, {} won a port, still theirs after ten days {:?} and forty {:?}",
            landed.crossed[kind], landed.won[kind], landed.held[kind][0], landed.held[kind][1]
        );
    }
    println!("{whole}; hash {}", state.hash());
    let name =
        |f: Option<FactionId>| f.map_or("nobody", |f| world.factions[f.index()].key.as_str());
    let left = state.factions.iter().filter(|f| f.defeat.is_none()).count();
    match state.outcome(&world) {
        Some(outcome) => print!("over at {}: {} won", state.tick, name(outcome.winner)),
        None => print!("not over at {}", state.tick),
    }
    println!(", {left} nations left");
    let changed = hubs.iter().zip(&first_hubs).filter(|(a, b)| a != b);
    println!(
        "coast hubs: {} of {} in other hands, taken {hubs_taken} times; trail {trail_so_far}",
        changed.count(),
        hubs.len()
    );
}

/// 시나리오에 적힌 방침을 판의 시드로 정한 것. `attack`과 `defend`는 모두 그렇게 바꾼다.
fn policies(written: &[data::Policy], mode: &str, seed: u64) -> Vec<Policy> {
    let of = |policy: &data::Policy| match (mode, policy) {
        ("attack", _) => Written::Fixed(Policy::Attack),
        ("defend", _) => Written::Fixed(Policy::Defend),
        (_, data::Policy::Attack) => Written::Fixed(Policy::Attack),
        (_, data::Policy::Defend) => Written::Fixed(Policy::Defend),
        (_, data::Policy::Free) => Written::Free,
    };
    let written: Vec<_> = written.iter().map(of).collect();
    settle(&written, seed)
}
