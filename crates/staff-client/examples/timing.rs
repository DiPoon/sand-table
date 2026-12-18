//! 참모 하나가 한 틱에 쓰는 시간을 잰다. 모든 진영을 참모가 이끌고, 군단마다 같은 종류의 작전을 건다.
//!
//! `cargo run --release -p staff-client --example timing <시나리오> <작전> [틱 수] [데이터 디렉토리] [테이프] [list]`
//! (레포의 루트에서)
//!
//! 시나리오는 데이터 디렉토리의 이름이나 `grid`(1천 칸에 진영 셋, 사단 300)이고, 작전은 `front`,
//! `occupy`, `mainland`다. 테이프를 적으면 첫 진영이 받은 메시지를 파일에 남긴다.
//! `node crates/staff-client/examples/timing.mjs client/src/staff.wasm <테이프>`가 그것으로 wasm의
//! 시간을 잰다. 끝에 `list`를 적으면 자동 생산 목록을 모두 켠다. 보급은 늘 돈다.

// 재는 도구다. 실패하면 그 자리에서 멈추는 것이 맞다.
#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::time::{Duration, Instant};

use prost::Message;
use proto::convert::{delta_message, order_from_message, snapshot_message, static_data};
use proto::{pb, staff as wire};
use sim::testkit::{add_army, grid};
use sim::{ArmyId, Command, Engine, FactionId, ProvinceId, State, World};
use staff::{Map, Order, ProductionList, Task};
use staff_client::Session;
use view::{Delta, View};

/// 1천 칸 격자에 진영 셋, 진영마다 사단 100을 군단 다섯에.
fn thousand() -> World {
    let mut world = grid(40, 25, 3, 100);
    for f in 0..3 {
        for _ in 0..5 {
            add_army(&mut world, f, "Army");
        }
    }
    let mut seen = [0; 3];
    for d in &mut world.initial_divisions {
        let f = d.faction.index();
        d.army = Some(ArmyId::from_index(f * 5 + seen[f] / 20));
        seen[f] += 1;
    }
    world
}

/// 쉬는 군단마다 작전 하나. 군단은 사단이 있는 곳에서 가까운 접경을 맡는다.
fn orders(map: &Map, state: &State, faction: FactionId, kind: &str) -> Vec<Order> {
    let control: Vec<_> = state.provinces.iter().map(|p| p.controller).collect();
    let ours = |p: ProvinceId| control[p.index()] == Some(faction);
    let roads = |p: ProvinceId| map.provinces[p.index()].roads.iter().map(|r| r.to);
    let open = |p: ProvinceId| map.provinces[p.index()].passable;
    let mut out = Vec::new();
    for army in state.armies.iter().filter(|a| a.faction == faction) {
        let Some(first) = state.divisions.iter().find(|d| d.army == Some(army.id)) else {
            continue;
        };
        // 가까운 순으로 퍼지며 첫 접경을 찾고, 거기서 적지 쪽으로 스무 칸을 모은다.
        let mut seen = vec![false; control.len()];
        let mut queue = vec![first.location];
        seen[first.location.index()] = true;
        let mut next = 0;
        let mut border = None;
        while let Some(&here) = queue.get(next) {
            next += 1;
            if ours(here) && roads(here).any(|q| open(q) && !ours(q)) {
                border = Some(here);
                break;
            }
            for q in roads(here) {
                if open(q) && ours(q) && !seen[q.index()] {
                    seen[q.index()] = true;
                    queue.push(q);
                }
            }
        }
        let Some(border) = border else { continue };
        let hostile = roads(border).find(|&q| open(q) && !ours(q)).unwrap();
        let task = match kind {
            "front" => Some(Task::Front(border)),
            "occupy" => {
                let mut area = vec![hostile];
                let mut next = 0;
                while area.len() < 20 && next < area.len() {
                    let more: Vec<_> = roads(area[next]).filter(|&q| open(q)).collect();
                    for q in more {
                        if !area.contains(&q) {
                            area.push(q);
                        }
                    }
                    next += 1;
                }
                Some(Task::Occupy(area))
            }
            "mainland" => Some(Task::Destroy(hostile)),
            other => panic!("no such operation: {other}"),
        };
        if let Some(task) = task {
            out.push(Order::Queue {
                army: army.id,
                order_id: 1,
                task,
            });
            out.push(Order::Start { army: army.id });
        }
    }
    out
}

/// 테이프의 기록 하나. 형식은 `tests/session.rs`의 것이다.
fn note(tape: &mut Vec<u8>, kind: u8, bytes: &[u8]) {
    tape.push(kind);
    tape.extend(0i32.to_le_bytes());
    tape.extend(u32::try_from(bytes.len()).unwrap().to_le_bytes());
    tape.extend(bytes);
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

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |n: usize, default: &str| args.get(n).cloned().unwrap_or(default.into());
    let (name, kind) = (arg(0, "duel"), arg(1, "mainland"));
    let ticks: u64 = arg(2, "400").parse().unwrap();
    let data = arg(3, "data");
    let mut world = match name.as_str() {
        "grid" => thousand(),
        _ => data::load(Path::new(&data), &name).unwrap(),
    };
    world.time_limit = None;
    let map = Map::of(&world);
    let mut engine = Engine::new(world.clone());
    let mut state = engine.initial_state(1);
    let factions: Vec<_> = (0..world.factions.len())
        .map(FactionId::from_index)
        .collect();
    let mut sessions: Vec<_> = factions.iter().map(|_| Session::new()).collect();
    let mut views: Vec<Option<View>> = vec![None; factions.len()];
    let mut tape = Vec::new();
    let mut count = 0u32;
    let (mut receive, mut commands) = (Times::default(), Times::default());
    let (mut together, mut steps) = (Times::default(), Times::default());
    let message = |msg| pb::ServerMessage { msg: Some(msg) }.encode_to_vec();
    for (session, f) in sessions.iter_mut().zip(&factions) {
        let welcome = message(pb::server_message::Msg::Welcome(pb::Welcome {
            faction_id: u32::from(f.get()),
            r#static: Some(static_data(&world)),
            ..Default::default()
        }));
        session.receive(&welcome).unwrap();
        if f.index() == 0 {
            note(&mut tape, 1, &welcome);
            count += 1;
        }
    }
    while state.tick < ticks && !state.is_over(&world) {
        let mut input = Vec::new();
        let mut whole = Duration::ZERO;
        for (index, session) in sessions.iter_mut().enumerate() {
            let faction = factions[index];
            let view = View::build(&world, &state, faction);
            let bytes = message(match &views[index] {
                None => pb::server_message::Msg::Snapshot(snapshot_message(&view)),
                Some(old) => {
                    pb::server_message::Msg::Delta(delta_message(&Delta::between(old, &view, &[])))
                }
            });
            views[index] = Some(view);
            let start = Instant::now();
            session.receive(&bytes).unwrap();
            let received = start.elapsed();
            let mut given = Vec::new();
            if state.tick == 0 {
                let mut orders = orders(&map, &state, faction, &kind);
                if args.get(5).is_some_and(|a| a == "list") {
                    let mut list = ProductionList::standard(&map);
                    list.lines.iter_mut().for_each(|line| line.1 = true);
                    orders.push(Order::SetProduction(list));
                }
                for order in orders {
                    let order = wire::staff_order_message(&order).encode_to_vec();
                    session.order(&order).unwrap();
                    given.push(order);
                }
            }
            let start = Instant::now();
            let answer = session.commands();
            let decided = start.elapsed();
            receive.0.push(received);
            commands.0.push(decided);
            whole += received + decided;
            if index == 0 {
                note(&mut tape, 1, &bytes);
                for order in &given {
                    note(&mut tape, 2, order);
                }
                note(&mut tape, 3, &answer);
                count += 2 + u32::try_from(given.len()).unwrap();
            }
            for command in pb::StaffCommands::decode(&answer[..]).unwrap().commands {
                let order = order_from_message(&command).unwrap();
                input.push(Command { faction, order });
            }
        }
        together.0.push(whole);
        let start = Instant::now();
        engine.step(&mut state, &input);
        steps.0.push(start.elapsed());
    }
    println!(
        "{name}/{kind}: {} provinces, {} factions, {} divisions left after {} ticks",
        world.provinces.len(),
        factions.len(),
        state.divisions.len(),
        state.tick
    );
    receive.print("receive, one staff");
    commands.print("commands, one staff");
    together.print("all staffs of a tick");
    steps.print("the engine's step");
    if let Some(file) = args.get(4) {
        std::fs::write(file, [&count.to_le_bytes()[..], &tape].concat()).unwrap();
    }
}
