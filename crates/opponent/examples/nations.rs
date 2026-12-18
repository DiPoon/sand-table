//! 모든 나라를 상대가 맡은 판을 서버 없이 돌려, 나라마다 땅과 공장과 사단이 어떻게 달라지는지 찍는다.
//!
//! `cargo run --release -p opponent --example nations <시나리오> [틱 수] [시드] [몇 틱마다] [attack|defend|틱마다의 일 log]`
//! (레포의 루트에서)

// 재는 도구다. 실패하면 그 자리에서 멈추는 것이 맞다.
#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::time::{Duration, Instant};

use opponent::{Goal, Opponent, Policy};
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

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |n: usize, default: &str| args.get(n).cloned().unwrap_or(default.into());
    let (world, written) = data::load_with_policies(Path::new("data"), &arg(0, "europe")).unwrap();
    let ticks: u64 = arg(1, "2400").parse().unwrap();
    let seed: u64 = arg(2, "1").parse().unwrap();
    let every: u64 = arg(3, "240").parse().unwrap();
    let mode = arg(4, "");
    let log = mode == "log";
    let policies = policies(&written, &mode);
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
        println!();
    };
    row(&state);
    let mut goals = vec![None; opponents.len()];
    let [mut thought, mut longest, mut stepped, mut slowest] = [Duration::ZERO; 4];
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
            together += start.elapsed();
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
        thought += together;
        longest = longest.max(together);
        let start = Instant::now();
        let result = engine.step(&mut state, &commands);
        let step = start.elapsed();
        stepped += step;
        slowest = slowest.max(step);
        for r in &result.rejections {
            let Command { faction, order } = &commands[r.index];
            counts[faction.index()][2] += 1;
            opponents[faction.index()].refused(order.clone());
        }
        if state.tick.is_multiple_of(every) {
            row(&state);
        }
    }
    let ran = u32::try_from(state.tick).unwrap();
    for (f, [nation, home, refused]) in world.factions.iter().zip(&counts) {
        println!(
            "{}: {nation} offensives, {home} to take land back, {refused} refused",
            f.key
        );
    }
    println!(
        "all opponents: {:?} a tick, longest {longest:?}; the step: {:?}, longest {slowest:?}; hash {}",
        thought / ran,
        stepped / ran,
        state.hash()
    );
}

/// 시나리오에 적힌 방침. `attack`과 `defend`는 모두 그렇게 바꾼다.
fn policies(written: &[data::Policy], mode: &str) -> Vec<Policy> {
    let of = |policy: &data::Policy| match (mode, policy) {
        ("attack", _) => Policy::Attack,
        ("defend", _) => Policy::Defend,
        (_, data::Policy::Attack) => Policy::Attack,
        (_, data::Policy::Defend) => Policy::Defend,
    };
    written.iter().map(of).collect()
}
