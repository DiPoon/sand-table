//! 모든 나라를 상대가 맡은 판을 서버 없이 돌려, 나라마다 땅과 공장과 사단이 어떻게 달라지는지 찍는다.
//!
//! `cargo run --release -p opponent --example nations <시나리오> [틱 수] [시드] [몇 틱마다] [방식] [데이터 디렉토리]`
//! (레포의 루트에서)
//!
//! 방식은 `attack`과 `defend`(모든 나라를 그 방침으로), `log`(공세를 벌이고 거둘 때마다 찍기)다. 줄마다 나라의
//! 땅/공장 레벨의 합/사단과, 그사이 한 틱에 쓴 시간을 적는다: 상대 모두의 합, 그 가운데 가장 긴 틱, 상대 하나의
//! 가장 긴 것, 엔진의 `step`.

// 재는 도구다. 실패하면 그 자리에서 멈추는 것이 맞다.
#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::time::{Duration, Instant};

use opponent::{Goal, Opponent, Policy, Written, settle};
use sim::{Command, Engine, FactionId, State, World};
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
    let (world, written) =
        data::load_with_policies(Path::new(&arg(5, "data")), &arg(0, "europe")).unwrap();
    let ticks: u64 = arg(1, "2400").parse().unwrap();
    let seed: u64 = arg(2, "1").parse().unwrap();
    let every: u64 = arg(3, "240").parse().unwrap();
    let mode = arg(4, "");
    let log = mode == "log";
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
    let mut counts = vec![[0u32; 3]; opponents.len()];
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
        let start = Instant::now();
        let result = engine.step(&mut state, &commands);
        lately.add(together, start.elapsed());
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
    println!("{whole}; hash {}", state.hash());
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
