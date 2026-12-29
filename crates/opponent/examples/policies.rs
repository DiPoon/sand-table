//! 나라들의 방침을 정하는 법을 견준다: 모든 나라를 상대가 맡은 판을 시드를 바꿔 가며 돌려, 잠만 자는 나라와
//! 독주하는 나라를 센다(docs/opponents.md §5). 검사가 아니라 재는 도구다.
//!
//! `cargo run --release -p opponent --example policies <방식> [첫 시드] [끝 시드] [틱 수] [가만히 있는 나라] [시나리오] [데이터 디렉토리]`
//! (레포의 루트에서. 기본은 1, 20, 4800, 없음, `europe`, `data`)
//!
//! 방식은 `written`(시나리오에 적힌 대로), `free`(모두 자유), `drawn`(모두 자유이되, 처음부터 치지 않는
//! 나라는 깨어나지 않고 끝까지 지킴), `attack`(모두 치는 나라), `defend`다. 가만히 있는 나라는 열쇠로 적는다. 아무
//! 명령도 내지 않으므로, 앉아서 보기만 하는 사람을 대신한다. 없으면 `-`다.
//!
//! 판마다 한 줄에 나라마다 `이름[*]:처음 치러 나선 틱/처음 남의 칸을 얻은 틱/진 틱/끝의 생산 몫(‰)/칸/공장 레벨의
//! 합/사단/멈춘 창설/거기 묶인 생산품/멈춘 횟수/한 창설이 가장 많이 멈춘 횟수/이은 것을 다시 멈추기까지 가장 짧은 틱/앉아 있던 군단장을 바꾼 횟수`를 적는다.
//! `*`는 처음부터 치는 나라이고, 없던 일은 `-`다. 남의 칸은 시작할 때 다른 나라의 것이던 칸이다. 멈춘 것은 자동 생산이
//! 재고를 기다리느라 멈춘 사단 창설만 센다.

// 재는 도구다. 실패하면 그 자리에서 멈추는 것이 맞다.
#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::path::Path;

use opponent::{Goal, Opponent, Policy, Written, settle};
use sim::{Command, Engine, FactionId, Hold, Job, Order, PRODUCT, State, WorkId, World};
use view::View;

/// 나라 하나에게 있었던 일. 틱이다.
#[derive(Clone, Default)]
struct Seen {
    /// 다른 나라를 치러 처음 나섰다.
    launched: Option<u64>,
    /// 시작할 때 다른 나라의 것이던 칸을 처음 얻었다.
    took: Option<u64>,
    lost: Option<u64>,
    /// 끝의 생산이 전체의 얼마인가(‰).
    share: i64,
    land: usize,
    factories: u32,
    divisions: usize,
    /// 끝에 멈춰 있는 창설과 거기 들어간 생산품.
    held: usize,
    tied: i64,
    /// 창설마다 멈춘 횟수.
    pauses: BTreeMap<WorkId, u32>,
    /// 창설마다 마지막으로 이은 틱.
    resumed: BTreeMap<WorkId, u64>,
    /// 이은 것을 다시 멈추기까지 가장 짧았던 틱.
    shortest: Option<u64>,
    /// 군단장이 앉아 있는 군단에 다른 사람을 앉힌 횟수.
    reseated: u32,
}

/// 재고를 기다리느라 멈추고 잇는 명령의 표지([`sim::ByList::mark`]).
const FOR_STOCK: u32 = 1;

impl Seen {
    /// 이 나라가 낸 명령에서 창설을 멈추고 이은 것을 센다.
    fn note(&mut self, state: &State, faction: usize, orders: &[Order]) {
        let raises = |id: &WorkId| {
            let mut works = state.factions[faction].works.iter();
            works.any(|w| w.id == *id && matches!(w.job, Job::Raise { .. }))
        };
        for order in orders {
            if let Order::SetCommander { army, .. } = order {
                let led = state.armies[army.id.index().unwrap()].commander.is_some();
                self.reseated += u32::from(led);
            }
            let Order::PauseWorks {
                works,
                paused,
                by: Some(by),
            } = order
            else {
                continue;
            };
            for &id in works.iter().filter(|id| by.mark == FOR_STOCK && raises(id)) {
                if !paused {
                    self.resumed.insert(id, state.tick);
                    continue;
                }
                *self.pauses.entry(id).or_default() += 1;
                if let Some(since) = self.resumed.get(&id) {
                    let ran = state.tick - since;
                    self.shortest = Some(self.shortest.map_or(ran, |s| s.min(ran)));
                }
            }
        }
    }

    /// 판이 끝났을 때 가진 것.
    fn count(&mut self, state: &State, faction: usize) {
        let us = FactionId::from_index(faction);
        for p in state.provinces.iter().filter(|p| p.controller == Some(us)) {
            self.land += 1;
            self.factories += u32::from(p.factory);
        }
        self.divisions = state.divisions.iter().filter(|d| d.faction == us).count();
        for work in &state.factions[faction].works {
            if let (Job::Raise { progress, .. }, Hold::ByList(FOR_STOCK)) = (&work.job, work.hold) {
                self.held += 1;
                self.tied += progress;
            }
        }
    }
}

struct Played {
    end: u64,
    seen: Vec<Seen>,
    /// 한 나라의 생산이 처음으로 전체의 절반을 넘은 틱과 그 나라.
    half: Option<(u64, usize)>,
}

/// 나라마다 생산이 전체의 얼마인가(‰).
fn shares(world: &World, state: &State) -> Vec<i64> {
    let output = state.output(world);
    let whole = output.iter().sum::<i64>().max(1);
    output.iter().map(|o| o * 1000 / whole).collect()
}

fn play(world: &World, policies: &[Policy], idle: Option<usize>, seed: u64, ticks: u64) -> Played {
    let mut engine = Engine::new(world.clone());
    let mut state = engine.initial_state(seed);
    let seat = |(index, &policy): (usize, &Policy)| {
        Opponent::of(world, FactionId::from_index(index), policy)
    };
    let mut opponents: Vec<_> = policies.iter().enumerate().map(seat).collect();
    let mut seen = vec![Seen::default(); policies.len()];
    let mut half = None;
    while state.tick < ticks && !state.is_over(world) {
        let mut commands = Vec::new();
        for (index, opponent) in opponents.iter_mut().enumerate() {
            if state.factions[index].defeat.is_some() || idle == Some(index) {
                continue;
            }
            let faction = FactionId::from_index(index);
            let orders = opponent.turn(&View::build(world, &state, faction));
            seen[index].note(&state, index, &orders);
            commands.extend(orders.into_iter().map(|order| Command { faction, order }));
            let goal = opponent.general().offensive().map(|o| o.goal);
            if matches!(goal, Some(Goal::Nation(_))) {
                seen[index].launched.get_or_insert(state.tick);
            }
        }
        for r in &engine.step(&mut state, &commands).rejections {
            let Command { faction, order } = &commands[r.index];
            opponents[faction.index()].refused(order.clone());
        }
        for (now, first) in state.provinces.iter().zip(&world.initial_control) {
            if let (Some(now), Some(first)) = (now.controller, first)
                && now != *first
            {
                seen[now.index()].took.get_or_insert(state.tick);
            }
        }
        for (seen, f) in seen.iter_mut().zip(&state.factions) {
            if f.defeat.is_some() {
                seen.lost.get_or_insert(state.tick);
            }
        }
        if half.is_none() {
            let leader = shares(world, &state).iter().position(|&s| s > 500);
            half = leader.map(|index| (state.tick, index));
        }
    }
    for (index, (seen, share)) in seen.iter_mut().zip(shares(world, &state)).enumerate() {
        seen.share = share;
        seen.count(&state, index);
    }
    Played {
        end: state.tick,
        seen,
        half,
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |n: usize, default: &str| args.get(n).cloned().unwrap_or(default.into());
    let mode = arg(0, "written");
    let (first, last): (u64, u64) = (arg(1, "1").parse().unwrap(), arg(2, "20").parse().unwrap());
    let ticks: u64 = arg(3, "4800").parse().unwrap();
    let (world, written) =
        data::load_with_policies(Path::new(&arg(6, "data")), &arg(5, "europe")).unwrap();
    let key = |index: usize| world.factions[index].key.as_str();
    let idle = (0..world.factions.len()).find(|&index| key(index) == arg(4, "-"));
    let written: Vec<_> = written.iter().map(|&w| rule(w, &mode)).collect();
    let or_dash = |tick: Option<u64>| tick.map_or("-".to_string(), |t| t.to_string());

    let (mut asleep, mut lost, mut halves) = (0, 0, 0);
    for seed in first..=last {
        let mut policies = settle(&written, seed);
        if mode == "drawn" {
            let asleep = policies.iter_mut().filter(|p| **p != Policy::Attack);
            asleep.for_each(|p| *p = Policy::Defend);
        }
        let played = play(&world, &policies, idle, seed, ticks);
        print!("{mode} seed {seed} end {}", played.end);
        match played.half {
            None => print!(" half -"),
            Some((tick, index)) => print!(" half {}@{tick}", key(index)),
        }
        for (index, seen) in played.seen.iter().enumerate() {
            let mark = if policies[index] == Policy::Attack {
                "*"
            } else {
                ""
            };
            print!(
                " {}{mark}:{}/{}/{}/{}/{}/{}/{}/{}/{}/{}/{}/{}/{}",
                key(index),
                or_dash(seen.launched),
                or_dash(seen.took),
                or_dash(seen.lost),
                seen.share,
                seen.land,
                seen.factories,
                seen.divisions,
                seen.held,
                seen.tied / PRODUCT,
                seen.pauses.values().sum::<u32>(),
                seen.pauses.values().max().unwrap_or(&0),
                or_dash(seen.shortest),
                seen.reseated
            );
            asleep += u32::from(seen.took.is_none() && idle != Some(index));
            lost += u32::from(seen.lost.is_some());
        }
        println!();
        halves += u32::from(played.half.is_some());
    }
    println!(
        "{mode}: {} matches, {asleep} nations never took land of others, {lost} nations fell, one made over half in {halves}",
        last + 1 - first
    );
}

/// 시나리오에 적힌 것을 재는 방식대로 바꾼다.
fn rule(written: data::Policy, mode: &str) -> Written {
    match (mode, written) {
        ("free" | "drawn", _) => Written::Free,
        ("attack", _) => Written::Fixed(Policy::Attack),
        ("defend", _) => Written::Fixed(Policy::Defend),
        (_, data::Policy::Attack) => Written::Fixed(Policy::Attack),
        (_, data::Policy::Defend) => Written::Fixed(Policy::Defend),
        (_, data::Policy::Free) => Written::Free,
    }
}
