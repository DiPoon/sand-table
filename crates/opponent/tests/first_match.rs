//! 첫 판 따라 하기(docs/first-match-plan.md)의 약속: 가르치는 대로 두고 그 뒤로 아무것도 하지 않아도 이긴다.
//!
//! 참모의 명령이 바로 다음 틱에 닿을 때의 약속이다. 여러 시드를 훑어 재는 것은 예제 `first_match`가 한다.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

use std::path::Path;

use opponent::{Opponent, Policy};
use sim::{ArmyId, Command, Engine, FactionId, Outcome, ProvinceId, World};
use staff::{Map, Order, ProductionList, Staff, Task};
use view::View;

/// 안내가 시키는 대로 한다: 자동 생산은 모두 켜 두고, 군단마다 적의 땅을 섬멸하게 하고 실행한다.
fn teach(world: &World, view: &View, staff: &mut Staff, us: FactionId) {
    let manned = |army: ArmyId| {
        let mut own = view.divisions.iter().filter_map(|d| d.own.as_ref());
        own.any(|own| own.army == Some(army))
    };
    // 섬멸은 찍은 칸에서 이어진 땅 전체를 맡으므로 적의 땅 어디를 찍어도 같다.
    let enemy = (0..world.provinces.len())
        .map(ProvinceId::from_index)
        .find(|&p| {
            view.provinces[p.index()]
                .controller
                .is_some_and(|f| f != us)
        })
        .unwrap();
    let armies = staff.observed().0.iter();
    let corps: Vec<_> = armies
        .filter(|a| !a.field && !a.dissolved && manned(a.id))
        .map(|a| (a.id, a.last_order_id + 1))
        .collect();
    assert_eq!(corps.len(), 3, "안내는 군단이 셋이라고 말한다");
    for (army, order_id) in corps {
        let task = Task::Destroy(enemy);
        let queue = Order::Queue {
            army,
            order_id,
            task,
        };
        staff.order(&queue).unwrap();
        staff.order(&Order::Start { army }).unwrap();
    }
}

/// 처음에 한 번 가르친 대로 두고, 치는 상대와 끝까지 둔 판.
fn play(world: &World, us: FactionId, seed: u64) -> Outcome {
    let them = FactionId::from_index(1 - us.index());
    let mut engine = Engine::new(world.clone());
    let mut state = engine.initial_state(seed);
    let first = View::build(world, &state, us);
    let map = Map::of(world);
    let mut staff = Staff::restart(map.clone(), us, &first, &[], None);
    let mut list = ProductionList::standard(&map);
    list.lines.iter_mut().for_each(|(_, on)| *on = true);
    staff.order(&Order::SetProduction(list)).unwrap();
    let mut opponent = Opponent::of(world, them, Policy::Attack);
    loop {
        if let Some(outcome) = state.outcome(world) {
            return outcome;
        }
        let view = View::build(world, &state, us);
        staff.observe(&view);
        if state.tick == 0 {
            teach(world, &view, &mut staff, us);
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
            } else if order.plans_works() || order.ships() {
                staff.order(&Order::Dropped(order)).unwrap();
            }
        }
    }
}

/// 어느 자리에 앉아도 이긴다. 시드 42는 브라우저 검사(`client/e2e/guide.spec.ts`)가 두는 판의 것이다.
///
/// 덜 하면 지는 판을 골라, 이기게 하는 것이 가르치는 것인지를 본다. 둘째 자리의 시드 10은 아무것도 하지 않거나 두 군단만 섬멸하면
/// 지고, 시드 42는 한 군단만 섬멸하면 진다.
#[test]
fn what_is_taught_wins() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let world = data::load(&data, "duel").unwrap();
    std::thread::scope(|scope| {
        for (seat, seed) in [(0, 42), (1, 42), (1, 10)] {
            let world = &world;
            scope.spawn(move || {
                let us = FactionId::from_index(seat);
                let outcome = play(world, us, seed);
                assert_eq!(
                    outcome.winner,
                    Some(us),
                    "시드 {seed}: {:?}",
                    outcome.output
                );
            });
        }
    });
}
