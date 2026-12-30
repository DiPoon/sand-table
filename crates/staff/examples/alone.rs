//! 아무도 싸우지 않는 판에서 한 나라의 자동 생산이 사단을 어떻게 만드는지 센다(docs/economy.md §12). 검사가 아니라 재는
//! 도구다.
//!
//! `cargo run --release -p staff --example alone [틱 수] [시드] [나라들] [시나리오] [raze] [데이터 디렉토리] [재고 목표(‰)]`
//! (레포의 루트에서. 기본은 2400, 1, `britain,germany,italy,france`, `europe`, 철거하지 않음, `data`, 목록의 처음 목표)
//!
//! 나라마다 판 하나다. 목록은 화면이 새 판에 주는 것(모두 켬, 처음 차례)이고, 받는 군단은 정하지 않고, 다른 나라는 가만히
//! 있다. `raze`면 목록이 첫 사단을 만들기 시작할 때 플레이어가 그 칸의 허브를 철거한다.
//!
//! 줄마다 나온 사단, 재고나 차례를 기다리느라 멈춰 있는 창설과 거기 묶인 생산품(판 내내의 평균), 끝에 멈춰 있는 것과 돌고 있는 것, 멈춘
//! 횟수, 멈춘 적이 있는 창설 하나가 멈춘 횟수의 평균과 가장 많은 것, 이은 것을 다시 멈추기까지 가장 짧았던 틱, 멈춘 것을 두고
//! 새로 시작한 창설(떨어진 땅의 것도 센다), 끝의 공장 레벨의 합과 버린 생산품을 적는다.

// 재는 도구다. 실패하면 그 자리에서 멈추는 것이 맞다.
#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::path::Path;

use sim::{
    Build, Command, Engine, FactionId, Hold, Job, Order as Basic, PRODUCT, State, Work, WorkId,
    World,
};
use staff::{Line, Map, Order, ProductionList, Staff};
use view::View;

/// 한 나라의 판에서 센 것.
#[derive(Default)]
struct Tally {
    raised: usize,
    /// 창설마다 재고를 기다리느라 멈춘 횟수.
    pauses: BTreeMap<WorkId, usize>,
    /// 틱마다 멈춰 있는 창설의 수와 거기 묶인 생산품을 더한 것.
    held: i64,
    tied: i64,
    /// 이은 것을 다시 멈추기까지 가장 짧았던 틱.
    shortest: Option<u64>,
    /// 멈춰 둔 창설이 있는데 새로 시작한 창설.
    past: usize,
    wasted: i64,
}

/// 재고를, 차례를 기다리느라 멈추고 잇는 명령의 표지([`sim::ByList::mark`]).
const WAITS: [u32; 2] = [1, 2];

fn raises(work: &&Work) -> bool {
    matches!(work.job, Job::Raise { .. })
}

/// 목록이 재고나 차례를 기다리느라 멈춰 둔 창설.
fn held(state: &State, us: FactionId) -> impl Iterator<Item = &Work> {
    let works = state.factions[us.index()].works.iter().filter(raises);
    works.filter(|w| WAITS.map(Hold::ByList).contains(&w.hold))
}

/// 멈춰 둔 창설 가운데 이번에도 잇지 않는 것이 있는가.
fn left_waiting(state: &State, us: FactionId, orders: &[Basic]) -> bool {
    let resumed = |id: &WorkId| {
        orders.iter().any(|order| {
            matches!(order, Basic::PauseWorks { works, paused: false, .. } if works.contains(id))
        })
    };
    held(state, us).any(|w| !resumed(&w.id))
}

fn play(
    world: &World,
    us: FactionId,
    ticks: u64,
    seed: u64,
    raze: bool,
    goal: Option<i64>,
) -> (Tally, State) {
    let map = Map::of(world);
    let mut engine = Engine::new(world.clone());
    let mut state = engine.initial_state(seed);
    let mut staff = Staff::new(map.clone(), us);
    let mut list = ProductionList::standard(&map);
    list.lines = Line::STANDARD.map(|line| (line, true)).to_vec();
    list.stock = goal.unwrap_or(list.stock);
    staff.order(&Order::SetProduction(list)).unwrap();
    let mut tally = Tally::default();
    let mut resumed: BTreeMap<WorkId, u64> = BTreeMap::new();
    let mut razed = false;
    let before = divisions(&state, us);
    while state.tick < ticks {
        staff.observe(&View::build(world, &state, us));
        let mut orders = staff.commands();
        let works = &state.factions[us.index()].works;
        let raising = |id: &WorkId| works.iter().filter(raises).any(|w| w.id == *id);
        for order in &orders {
            match order {
                Basic::Raise { count, .. } if left_waiting(&state, us, &orders) => {
                    tally.past += usize::from(*count);
                }
                Basic::PauseWorks {
                    works,
                    paused,
                    by: Some(by),
                } if WAITS.contains(&by.mark) => {
                    for id in works.iter().filter(|id| raising(id)) {
                        if !paused {
                            resumed.insert(*id, state.tick);
                            continue;
                        }
                        *tally.pauses.entry(*id).or_default() += 1;
                        if let Some(since) = resumed.get(id) {
                            let ran = state.tick - since;
                            tally.shortest = Some(tally.shortest.map_or(ran, |s| s.min(ran)));
                        }
                    }
                }
                _ => {}
            }
        }
        if raze
            && !razed
            && let Some(first) = works.iter().find(raises)
        {
            razed = true;
            orders.push(Basic::Demolish {
                facility: Build::Hub,
                provinces: vec![first.job.sites().0],
            });
        }
        let commands: Vec<_> = orders
            .into_iter()
            .map(|order| Command { faction: us, order })
            .collect();
        engine.step(&mut state, &commands);
        for work in held(&state, us) {
            tally.held += 1;
            tally.tied += progress(work);
        }
        tally.wasted += View::build(world, &state, us).faction.wasted;
    }
    tally.raised = divisions(&state, us) - before;
    (tally, state)
}

/// 창설에 지금까지 들어간 생산품.
fn progress(work: &Work) -> i64 {
    match work.job {
        Job::Raise { progress, .. } => progress,
        _ => 0,
    }
}

fn divisions(state: &State, us: FactionId) -> usize {
    state.divisions.iter().filter(|d| d.faction == us).count()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |n: usize, default: &str| args.get(n).cloned().unwrap_or(default.into());
    let ticks: u64 = arg(0, "2400").parse().unwrap();
    let seed: u64 = arg(1, "1").parse().unwrap();
    let raze = arg(4, "-") == "raze";
    let mut world = data::load(Path::new(&arg(5, "data")), &arg(3, "europe")).unwrap();
    world.time_limit = None;
    let goal = args.get(6).map(|goal| goal.parse().unwrap());
    println!(
        "nation raised held tied held-at-end running pauses mean-for-one most-for-one shortest started-past factories wasted"
    );
    for key in arg(2, "britain,germany,italy,france").split(',') {
        let index = world.factions.iter().position(|f| f.key == key).unwrap();
        let us = FactionId::from_index(index);
        let (tally, state) = play(&world, us, ticks, seed, raze, goal);
        let count = held(&state, us).count();
        let works = state.factions[index].works.iter().filter(raises);
        let own = state.provinces.iter().filter(|p| p.controller == Some(us));
        // 소수 첫째 자리까지 적는다.
        let tenths = |sum: i64, of: i64| format!("{}.{}", sum / of, sum * 10 / of % 10);
        let ticks = i64::try_from(ticks).unwrap();
        let pauses: usize = tally.pauses.values().sum();
        let paused = tally.pauses.len().max(1);
        println!(
            "{key} {} {} {} {count} {} {pauses} {} {} {} {} {} {}",
            tally.raised,
            tenths(tally.held, ticks),
            tally.tied / ticks / PRODUCT,
            works.count() - count,
            tenths(
                i64::try_from(pauses).unwrap(),
                i64::try_from(paused).unwrap()
            ),
            tally.pauses.values().max().unwrap_or(&0),
            tally.shortest.map_or("-".to_string(), |s| s.to_string()),
            tally.past,
            own.map(|p| u32::from(p.factory)).sum::<u32>(),
            tally.wasted / PRODUCT,
        );
    }
}
