//! 참모는 자기 진영의 뷰에 있는 것만 쓴다.
//!
//! 판의 상태를 받는 함수가 없다는 것은 타입이 지키고, 소스에 그런 이름이 없다는 것은
//! `crates/sim/tests/source_rules.rs`가 본다. 여기서는 낸 명령으로 확인한다.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

mod common;

use common::script::{Mood, Script};
use common::{Pair, Tracking, map_of, worlds};
use sim::{ArmyId, FactionId, ProvinceId};
use staff::{Army, Staff};
use view::{Delta, View};

/// 각본대로 한 판을 두며, 진영마다 참모를 하나 더 둔다. 두 번째 참모는 `alter`가 고친 뷰를 본다. 두
/// 참모가 낸 명령이 늘 같아야 한다. 견준 명령의 수를 돌려준다.
fn shadow(seed: u64, ticks: u64, mut alter: impl FnMut(&View, &Pair, FactionId) -> View) -> usize {
    let world = worlds::random(seed);
    let mut pair = Pair::new(world, seed, Tracking::EndOfTick);
    let map = map_of(&pair.world);
    let factions: Vec<_> = (0..pair.staffs.len()).map(FactionId::from_index).collect();
    let mut scripts: Vec<_> = factions
        .iter()
        .map(|&f| Script::new(f, seed, Mood::Everything))
        .collect();
    let mut shadows: Vec<_> = factions
        .iter()
        .map(|&f| Staff::new(map.clone(), f))
        .collect();
    let mut compared = 0;
    while pair.state.tick < ticks && !pair.is_over() {
        for (shadow, &f) in shadows.iter_mut().zip(&factions) {
            shadow.observe(&alter(&pair.views[f.index()], &pair, f));
        }
        let (orders, works) = common::play(&mut pair, &map, &mut scripts);
        // 견주는 판의 참모는 `step` 안에서 명령을 낸다. 여기서는 사본에게 미리 묻는다.
        let mut staffs = pair.staffs.clone();
        for (faction, order) in &orders {
            let same = staffs[faction.index()].order(order);
            assert_eq!(shadows[faction.index()].order(order), same, "{order:?}");
        }
        for (f, (staff, shadow)) in staffs.iter_mut().zip(&mut shadows).enumerate() {
            let given = shadow.commands();
            assert_eq!(given, staff.commands(), "{f}, tick {}", pair.state.tick);
            let plans = [&mut *shadow, staff].map(|s| s.armies().cloned().collect::<Vec<_>>());
            assert_eq!(plans[0], plans[1], "{f}, tick {}", pair.state.tick);
            assert_eq!(shadow.divisions(), staff.divisions());
            compared += given.len();
        }
        pair.step(&orders, &works).unwrap();
    }
    compared
}

/// 서버가 뷰에 실어 보내는 작전의 상태(목록, 자리, 쌓아 둔 목적지, 담당 구간, 야전군)를 쓰지 않는다.
/// 서버에서 그것을 지워도 참모는 그대로다.
#[test]
fn what_the_server_says_about_operations_is_not_used() {
    let compared: usize = (40..46)
        .map(|seed| {
            shadow(seed, 200, |view, _, _| {
                let mut view = view.clone();
                for army in &mut view.armies {
                    army.queue = vec![sim::Mission::Occupy(vec![ProvinceId(0)])];
                    army.order_ids = vec![77];
                    army.last_order_id = 77;
                    army.running = !army.running;
                    army.wait = Some(sim::Wait::Failed);
                    army.destination = Some(ProvinceId(1));
                    army.waypoints = vec![ProvinceId(2)];
                    army.pins = vec![(ProvinceId(0), army.id)];
                    army.sectors = army.pins.clone();
                    army.sweep_lost = true;
                    army.ready_tick = u64::MAX;
                    army.parent = Some(ArmyId(1));
                    army.commander = None;
                }
                if let Some(first) = view.armies.first().cloned() {
                    let mut field = first;
                    field.id = Army::field_id(3);
                    field.field = true;
                    view.armies.push(field);
                }
                for division in &mut view.divisions {
                    if let Some(own) = &mut division.own {
                        own.post = Some(ProvinceId(0));
                        own.waypoints = vec![ProvinceId(1)];
                        own.planning = 25;
                        own.halt = Some(sim::Halt::Organization);
                    }
                }
                view
            })
        })
        .sum();
    assert!(compared > 100, "{compared}");
}

/// 안개 뒤의 적이 어디에 얼마나 있든, 상대의 재고와 계획이 무엇이든 낸 명령이 같다.
#[test]
fn what_is_behind_the_fog_changes_nothing() {
    let mut moved = 0;
    let compared: usize = (50..56)
        .map(|seed| {
            shadow(seed, 200, |view, pair, faction| {
                let mut state = pair.state.clone();
                let hidden: Vec<_> = (0..view.provinces.len())
                    .filter(|&p| !view.provinces[p].visible)
                    .map(ProvinceId::from_index)
                    .filter(|&p| pair.world.passable(p))
                    .collect();
                for d in state.divisions.iter_mut().filter(|d| d.faction != faction) {
                    d.path.clear();
                    d.progress = 0;
                    d.supply = 1;
                    if !view.provinces[d.location.index()].visible {
                        d.location = hidden[ProvinceId(d.id.0).index() % hidden.len()];
                        d.org = 1;
                        moved += 1;
                    }
                }
                for p in &mut state.provinces {
                    if p.controller != Some(faction) {
                        p.stock = 12_345;
                    }
                }
                View::build(&pair.world, &state, faction)
            })
        })
        .sum();
    assert!(moved > 100 && compared > 100, "{moved} {compared}");
}

/// 스냅샷 하나와 델타로 따라간 뷰를 보아도 같다. 브라우저가 보는 것이 이것이다.
#[test]
fn a_view_made_of_deltas_gives_the_same_orders() {
    for seed in 60..64 {
        let mut followed: Vec<Option<(View, View)>> = vec![None; 3];
        shadow(seed, 200, |view, _, faction| {
            let slot = &mut followed[faction.index()];
            let mut mine = match slot.take() {
                Some((before, mut mine)) => {
                    mine.apply(&Delta::between(&before, view, &[]));
                    mine
                }
                None => view.clone(),
            };
            assert_eq!(&mine, view);
            mine.tick = view.tick;
            *slot = Some((view.clone(), mine.clone()));
            mine
        });
    }
}
