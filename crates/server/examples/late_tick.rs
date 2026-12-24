//! 서버가 틱 하나에 하는 일의 시간을 나눠 잰다(docs/late-game.md): 엔진의 틱, 한 나라의 뷰, 직전 뷰와의 델타,
//! 와이어 메시지로 바꾸고 바이트로 쓰기. 델타와 스냅샷의 크기도 찍는다.
//!
//! `cargo run --release -p server --example late_tick <데이터 디렉토리> <시나리오> [나라] [틱] [늦음]`
//!
//! 판은 전송 없이 이 프로세스 안에서 돈다. 모든 나라의 군단이 가장 가까운 적의 본토를 섬멸하게 하고, 명령은 나라마다의
//! 참모가 제 뷰만 보고 만든다. 명령을 만드는 시간은 재지 않는다(진짜 판에서는 브라우저의 일이다). 앞의 십 분의 일은
//! 자리를 잡는 동안이라 버린다.
//!
//! `늦음`은 그 나라의 명령이 서버에 닿기까지 더 걸리는 틱이다(없으면 0). 브라우저가 뷰를 제때 읽지 못하는 판을 흉내 낸다:
//! 그동안 참모가 보는 뷰에는 제가 낸 명령이 아직 없다. 틱마다 나간 명령의 수를 함께 찍는다.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;
use std::time::{Duration, Instant};

use prost::Message;
use proto::convert::{delta_message, snapshot_message};
use sim::{Command, Engine, FactionId, Order as Basic, ProvinceId, State, World};
use staff::{Map, Order, Staff, Task, Wait};
use view::{Delta, View};

/// 재는 것의 이름. 시간의 표에서 이 순서다.
const PARTS: [&str; 5] = ["step", "view", "delta", "message", "bytes"];

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [dir, scenario, rest @ ..] = &args[..] else {
        eprintln!("late_tick <data dir> <scenario> [nation] [ticks] [late]");
        std::process::exit(2);
    };
    let nation = rest.first().map_or("iberia", String::as_str);
    let ticks: usize = rest.get(1).map_or(600, |t| t.parse().expect("틱의 수"));
    let late: usize = rest.get(2).map_or(0, |t| t.parse().expect("늦는 틱의 수"));
    let world = data::load(Path::new(dir), scenario).expect("시나리오는 읽힌다");
    let us = world.factions.iter().position(|f| f.key == nation);
    let us = FactionId::from_index(us.expect("시나리오에 있는 나라"));

    let mut staffs: Vec<_> = (0..world.factions.len())
        .map(FactionId::from_index)
        .map(|f| (f, Staff::new(Map::of(&world), f)))
        .collect();
    // 브라우저의 참모처럼, 재는 나라의 참모는 낸 이동마다 서버의 답을 듣는다.
    staffs[us.index()].1.expect_answers();
    let mut given_marches = 0;
    let mut engine = Engine::new(world.clone());
    let mut state = engine.initial_state(1);
    let mut last = View::build(&world, &state, us);
    let mut times: [Vec<Duration>; PARTS.len()] = Default::default();
    let mut sizes = Vec::new();
    // 아직 서버에 닿지 않은 명령. 맨 앞이 이번 틱에 닿는다.
    let mut under_way: VecDeque<Vec<(u32, Command)>> = vec![Vec::new(); late].into();
    let mut counts = BTreeMap::from([("march", 0), ("same march", 0), ("other", 0)]);
    let mut marches = BTreeMap::new();

    for tick in 0..ticks {
        let mut commands = Vec::new();
        // 재는 나라의 이동 가운데 이번 틱에 닿는 것들의 번호.
        let mut arrived = Vec::new();
        for (f, staff) in &mut staffs {
            let given = attack(&world, &state, *f, staff);
            if *f != us {
                commands.extend(given);
                continue;
            }
            for command in &given {
                let kind = match &command.order {
                    // 앞서 이 사단에 낸 것과 똑같은 것인가.
                    Basic::March { division, path, .. } => {
                        let before = marches.insert(*division, path.clone());
                        if before.as_ref() == Some(path) {
                            "same march"
                        } else {
                            "march"
                        }
                    }
                    _ => "other",
                };
                if tick >= ticks / 10 {
                    *counts.entry(kind).or_insert(0) += 1;
                }
            }
            let given = given.into_iter().map(|command| {
                given_marches += u32::from(command.order.division().is_some());
                (given_marches, command)
            });
            under_way.push_back(given.collect());
            for (number, command) in under_way.pop_front().unwrap_or_default() {
                if command.order.division().is_some() {
                    arrived.push(number);
                }
                commands.push(command);
            }
        }

        let start = Instant::now();
        let result = engine.step(&mut state, &commands);
        let stepped = Instant::now();
        let view = View::build(&world, &state, us);
        let viewed = Instant::now();
        let delta = Delta::between(&last, &view, &result.deaths);
        let compared = Instant::now();
        let message = delta_message(&delta);
        let turned = Instant::now();
        let bytes = message.encode_to_vec();
        let written = Instant::now();

        for number in arrived {
            staffs[us.index()].1.hear(number);
        }
        last = view;
        if tick < ticks / 10 {
            continue;
        }
        let marks = [start, stepped, viewed, compared, turned, written];
        for (part, pair) in times.iter_mut().zip(marks.windows(2)) {
            part.push(pair[1] - pair[0]);
        }
        sizes.push(bytes.len());
    }

    let own = state.divisions.iter().filter(|d| d.faction == us).count();
    let land = state.provinces.iter();
    let land = land.filter(|p| p.controller == Some(us)).count();
    println!("{scenario} at tick {ticks}: {nation} has {land} provinces and {own} divisions");
    for (name, part) in PARTS.iter().zip(&mut times) {
        part.sort_unstable();
        let total: Duration = part.iter().sum();
        let count = u32::try_from(part.len()).expect("작은 수");
        println!(
            "  {name:8} mean {:.1?}, 99% {:.1?}, longest {:.1?}",
            total / count,
            at(part, 99),
            at(part, 100),
        );
    }
    println!("  orders in {} ticks, {late} late: {counts:?}", sizes.len());
    sizes.sort_unstable();
    println!(
        "  a delta is {} bytes (99% {}), a snapshot {}",
        sizes.iter().sum::<usize>() / sizes.len(),
        at(&sizes, 99),
        snapshot_message(&last).encoded_len(),
    );
}

/// 줄 세운 값 가운데 `percent`% 자리의 값.
fn at<T: Copy>(sorted: &[T], percent: usize) -> T {
    sorted[(sorted.len() * percent / 100).min(sorted.len() - 1)]
}

/// 나라의 놀고 있는 군단마다, 첫 사단에서 가장 가까운 적지를 섬멸하게 한다.
fn attack(world: &World, state: &State, faction: FactionId, staff: &mut Staff) -> Vec<Command> {
    staff.observe(&View::build(world, state, faction));
    let armies: Vec<_> = staff.armies().filter(|a| !a.running).cloned().collect();
    for army in armies {
        let Some(first) = state.divisions.iter().find(|d| d.army == Some(army.id)) else {
            continue;
        };
        let Some(target) = nearest_enemy(world, state, faction, first.location) else {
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
        // 이미 도는 작전이면 거부되고, 그러면 할 일이 없다.
        let _ = staff.order(&Order::Start { army: army.id });
    }
    let given = staff.commands().into_iter();
    given.map(|order| Command { faction, order }).collect()
}

/// `from`에서 걸어서 가장 가까운 다른 나라의 칸.
fn nearest_enemy(
    world: &World,
    state: &State,
    faction: FactionId,
    from: ProvinceId,
) -> Option<ProvinceId> {
    let mut seen = BTreeSet::from([from]);
    let mut queue = vec![from];
    let mut next = 0;
    while let Some(&here) = queue.get(next) {
        next += 1;
        let owner = state.provinces[here.index()].controller;
        if owner.is_some_and(|f| f != faction) {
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
