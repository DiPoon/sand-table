//! 첫 판 따라 하기(docs/README.md)가 가르치는 대로만 두면 상대를 이기는가. 검사가 아니라 재는 도구다.
//!
//! `cargo run --release -p opponent --example first_match [시드 수] [시나리오] [제한 시간(틱)] [데이터 디렉토리]`
//! (레포의 루트에서. 기본은 20, `duel`, 시나리오의 것, `data`)
//!
//! 배우는 쪽은 처음에 작전을 한 번 걸고 그 뒤로 아무것도 하지 않는다. 맞은편은 치는 상대([`Policy::Attack`])다. 두 쪽
//! 모두 자기 나라의 뷰만 본다. 시드마다 자리를 바꿔 두 판씩 하고, 승패는 규칙 그대로 `State::outcome`이 정한다.

// 재는 도구다. 실패하면 그 자리에서 멈추는 것이 맞다.
#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use opponent::{Opponent, Policy};
use sim::{ArmyId, Command, Engine, FactionId, PRODUCT, ProvinceId, World};
use staff::{Map, Order, ProductionList, Staff, Task};
use view::View;

/// 배우는 쪽이 군단에 시키는 것.
#[derive(Clone, Copy, PartialEq)]
enum Lesson {
    /// 아무것도 시키지 않는다.
    Nothing,
    /// 군단마다 제 국경 전체의 전선.
    Front,
    /// 앞의 몇 군단만 적의 본토 섬멸.
    Destroy(usize),
    /// 첫 군단은 전선, 나머지는 섬멸.
    GuardAndDestroy,
}

/// 가르치는 것 하나.
struct Course {
    name: &'static str,
    lesson: Lesson,
    /// 자동 생산 목록을 모두 켜는가.
    producing: bool,
    /// 작전을 거는 틱. 0이면 판이 멈춘 채 기다려 준 것이다.
    after: u64,
}

const COURSES: [Course; 8] = [
    course("nothing", Lesson::Nothing, true, 0),
    course("front", Lesson::Front, true, 0),
    course("one corps destroys", Lesson::Destroy(1), true, 0),
    course("two corps destroy", Lesson::Destroy(2), true, 0),
    course("all destroy", Lesson::Destroy(usize::MAX), true, 0),
    course(
        "all destroy, list off",
        Lesson::Destroy(usize::MAX),
        false,
        0,
    ),
    course(
        "all destroy, 120 late",
        Lesson::Destroy(usize::MAX),
        true,
        120,
    ),
    course("one guards, rest destroy", Lesson::GuardAndDestroy, true, 0),
];

const fn course(name: &'static str, lesson: Lesson, producing: bool, after: u64) -> Course {
    Course {
        name,
        lesson,
        producing,
        after,
    }
}

/// 끝난 판. `[0]`이 배우는 쪽이다.
struct Played {
    won: bool,
    drawn: bool,
    seat: usize,
    tick: u64,
    output: [i64; 2],
    land: [usize; 2],
    divisions: [usize; 2],
    refused: usize,
}

fn play(world: &World, course: &Course, seat: usize, seed: u64) -> Played {
    let mut engine = Engine::new(world.clone());
    let mut state = engine.initial_state(seed);
    let (us, them) = (FactionId::from_index(seat), FactionId::from_index(1 - seat));
    let map = Map::of(world);
    let first = View::build(world, &state, us);
    let mut staff = Staff::restart(map.clone(), us, &first, &[], None);
    if course.producing {
        let mut list = ProductionList::standard(&map);
        list.lines.iter_mut().for_each(|(_, on)| *on = true);
        staff.order(&Order::SetProduction(list)).unwrap();
    }
    let mut opponent = Opponent::of(world, them, Policy::Attack);
    let mut refused = 0;
    let outcome = loop {
        if let Some(outcome) = state.outcome(world) {
            break outcome;
        }
        let view = View::build(world, &state, us);
        staff.observe(&view);
        if state.tick == course.after {
            teach(world, &view, &mut staff, us, course.lesson);
        }
        let ours = staff.commands();
        let theirs = opponent.turn(&View::build(world, &state, them));
        let by = |faction| move |order| Command { faction, order };
        let mut commands: Vec<_> = ours.into_iter().map(by(us)).collect();
        commands.extend(theirs.into_iter().map(by(them)));
        for rejected in engine.step(&mut state, &commands).rejections {
            let Command { faction, order } = commands[rejected.index].clone();
            if faction == them {
                opponent.refused(order);
                continue;
            }
            refused += 1;
            if order.plans_works() || order.ships() {
                staff.order(&Order::Dropped(order)).unwrap();
            }
        }
    };
    let each = |f: &dyn Fn(FactionId) -> usize| [f(us), f(them)];
    let owned = |f| (state.provinces.iter()).filter(move |p| p.controller == Some(f));
    Played {
        won: outcome.winner == Some(us),
        drawn: outcome.winner.is_none(),
        seat,
        tick: state.tick,
        output: [us, them].map(|f| outcome.output[f.index()] / PRODUCT),
        land: each(&|f| owned(f).count()),
        divisions: each(&|f| state.divisions.iter().filter(|d| d.faction == f).count()),
        refused,
    }
}

/// 사단이 있는 군단마다 작전을 하나 걸고 실행한다.
fn teach(world: &World, view: &View, staff: &mut Staff, us: FactionId, lesson: Lesson) {
    let manned = |id: ArmyId| {
        let own = view.divisions.iter().filter_map(|d| d.own.as_ref());
        own.into_iter().any(|own| own.army == Some(id))
    };
    let armies = staff.observed().0.iter();
    let corps: Vec<_> = armies
        .filter(|a| !a.field && !a.dissolved && manned(a.id))
        .map(|a| (a.id, a.last_order_id + 1))
        .collect();
    let (ours, enemy) = border(world, view, us);
    for (nth, (army, order_id)) in corps.into_iter().enumerate() {
        let task = match lesson {
            Lesson::Nothing => return,
            Lesson::Front => Task::Front(ours),
            Lesson::GuardAndDestroy if nth == 0 => Task::Front(ours),
            Lesson::Destroy(most) if nth >= most => return,
            Lesson::Destroy(_) | Lesson::GuardAndDestroy => Task::Destroy(enemy),
        };
        let queue = Order::Queue {
            army,
            order_id,
            task,
        };
        staff.order(&queue).unwrap();
        staff.order(&Order::Start { army }).unwrap();
    }
}

/// 맞닿은 우리 칸과 적의 칸. 섬멸은 그 칸에서 이어진 땅 전체를 맡으므로 어디를 찍어도 같다.
fn border(world: &World, view: &View, us: FactionId) -> (ProvinceId, ProvinceId) {
    let owner = |p: ProvinceId| view.provinces[p.index()].controller;
    let ours = (0..world.provinces.len()).map(ProvinceId::from_index);
    let mut pairs = ours.filter(|&p| owner(p) == Some(us)).flat_map(|p| {
        let edges = world.province(p).edges.iter().map(move |e| (p, e.to));
        edges.filter(|&(_, q)| world.passable(q) && owner(q).is_some_and(|f| f != us))
    });
    pairs.next().unwrap()
}

/// 시드마다 자리를 바꿔 두 판씩, 여러 스레드에서 돌린다.
fn matches(world: &World, course: &Course, seeds: usize) -> Vec<Played> {
    let next = AtomicUsize::new(0);
    let played = Mutex::new(Vec::new());
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get().min(4));
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                loop {
                    let k = next.fetch_add(1, Ordering::Relaxed);
                    if k >= 2 * seeds {
                        return;
                    }
                    let one = play(world, course, k % 2, u64::try_from(k / 2 + 1).unwrap());
                    played.lock().unwrap().push(one);
                }
            });
        }
    });
    played.into_inner().unwrap()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |n: usize, default: &str| args.get(n).cloned().unwrap_or(default.into());
    let seeds: usize = arg(0, "20").parse().unwrap();
    let mut world = data::load(Path::new(&arg(3, "data")), &arg(1, "duel")).unwrap();
    if let Some(ticks) = args.get(2) {
        world.time_limit = Some(ticks.parse().unwrap());
    }
    assert_eq!(world.factions.len(), 2, "안내는 나라가 둘인 판의 것이다");
    println!(
        "{} seeds, both seats, limit {:?}; output/land/divisions at the end are ours : theirs",
        seeds, world.time_limit
    );
    for course in &COURSES {
        let all = matches(&world, course, seeds);
        let wins = |seat: usize| all.iter().filter(|p| p.won && p.seat == seat).count();
        let n = all.len();
        let mean = |f: &dyn Fn(&Played) -> usize| all.iter().map(f).sum::<usize>() / n;
        let output = |side: usize| {
            all.iter().map(|p| p.output[side]).sum::<i64>() / i64::try_from(n).unwrap()
        };
        println!(
            "{:26} won {:2} of {n} (seats {} {}, drawn {}); output {}:{}, land {}:{}, divisions {}:{}, over at {}, refused {}",
            course.name,
            wins(0) + wins(1),
            wins(0),
            wins(1),
            all.iter().filter(|p| p.drawn).count(),
            output(0),
            output(1),
            mean(&|p| p.land[0]),
            mean(&|p| p.land[1]),
            mean(&|p| p.divisions[0]),
            mean(&|p| p.divisions[1]),
            all.iter().map(|p| p.tick).sum::<u64>() / u64::try_from(n).unwrap(),
            all.iter().map(|p| p.refused).sum::<usize>(),
        );
    }
}
