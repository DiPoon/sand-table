//! 우클릭의 길(rules.md §1): 목적지가 아군 땅이면 아군 땅으로만 가는 길을 먼저 쓴다.

mod common;

use common::table::{self, Command, Engine, State};
use sim::testkit::{add_army, add_division, grid};
use sim::{ArmyId, DivisionId, FactionId, Halt, ProvinceId, World};
use staff::Order;

const A: ArmyId = ArmyId(1);
/// 사단이 물러날 아군 칸.
const HOME: ProvinceId = ProvinceId(2);
/// 적이 지키는 지름길.
const GAP: ProvinceId = ProvinceId(1);
const START: ProvinceId = ProvinceId(0);

fn side(index: usize) -> FactionId {
    FactionId::from_index(index)
}

/// 3 × 3 격자에서 가운데 윗칸(1)만 적지이고 적이 지킨다. 0에서 2로 가는 가장 짧은 길은
/// 0-1-2이고, 아군 땅의 길은 0-3-4-5-2다. 군단 A의 사단 둘이 0에 있다.
///
/// ```text
/// 0 A   1 적  2 HOME
/// 3     4     5
/// 6     7     8
/// ```
fn board() -> World {
    let mut world = grid(3, 3, 2, 0);
    world.initial_control.fill(Some(side(0)));
    world.initial_control[GAP.index()] = Some(side(1));
    world.rules.operations.order_delay = 0;
    assert_eq!(add_army(&mut world, 0, "A"), A);
    add_division(&mut world, 0, START.index(), Some(A));
    add_division(&mut world, 0, START.index(), Some(A));
    add_division(&mut world, 1, GAP.index(), None);
    world
}

fn give(order: Order) -> Command {
    Command {
        faction: side(0),
        order,
    }
}

fn step(engine: &mut Engine, state: &mut State, commands: &[Command]) {
    let result = engine.step(state, commands);
    assert_eq!(result.rejections, [], "tick {}", state.tick);
    state.check(engine.world()).expect("유효한 상태");
}

/// 사단마다 적지 앞에서 조직력이 차기를 기다리는가.
fn recovering(engine: &Engine, state: &State) -> Vec<bool> {
    let halts = state.halts(engine.world());
    halts
        .into_iter()
        .map(|halt| halt == Some(Halt::Organization))
        .collect()
}

/// 사단, 군단, 야전군의 우클릭. 처음 상태에서 `to`로 보낸 뒤의 엔진과 상태를 돌려준다.
fn ordered(to: ProvinceId) -> Vec<(&'static str, Engine, State)> {
    ["division", "corps", "field"]
        .map(|who| {
            let mut engine = Engine::new(board());
            let mut state = engine.initial_state(1);
            step(
                &mut engine,
                &mut state,
                &[give(Order::CreateField { army: A })],
            );
            let field = state.armies[0].parent.expect("야전군");
            let army = |army| Order::MoveArmy {
                army,
                destination: to,
            };
            let orders = match who {
                "division" => [1, 2]
                    .map(|id| Order::Move {
                        division: DivisionId(id),
                        destination: to,
                    })
                    .to_vec(),
                "corps" => vec![army(A)],
                _ => vec![army(field)],
            };
            // 지친 사단을 물린다.
            for d in &mut state.divisions[..2] {
                d.org = 0;
            }
            let orders: Vec<_> = orders.into_iter().map(give).collect();
            step(&mut engine, &mut state, &orders);
            (who, engine, state)
        })
        .into_iter()
        .collect()
}

#[test]
fn a_worn_division_falls_back_over_friendly_land_only() {
    for (who, mut engine, mut state) in ordered(HOME) {
        assert_eq!(
            state.divisions[0].path,
            [3, 4, 5, 2].map(ProvinceId),
            "{who}"
        );
        while state.divisions[0].location != HOME || state.divisions[1].location != HOME {
            assert!(state.tick < 60, "{who}");
            for d in &state.divisions[..2] {
                assert!(d.path.iter().all(|&p| p != GAP), "{who}");
                assert_eq!(d.role, None);
            }
            assert!(!recovering(&engine, &state).contains(&true));
            assert!(!state.provinces[1].in_battle);
            step(&mut engine, &mut state, &[]);
        }
    }
}

/// 적 칸을 누르면 지금까지처럼 통제권과 관계없이 가장 싼 길로 간다.
#[test]
fn a_hostile_destination_keeps_the_cheapest_route() {
    let mut world = board();
    // 2도 적지로 두면 0-1-2가 가장 싸다. 아군 땅으로 5까지 돌아가는 길은 쓰지 않는다.
    world.initial_control[HOME.index()] = Some(side(1));
    let mut engine = Engine::new(world);
    let cheapest = engine.find_path(START, HOME).expect("길이 있다");
    assert_eq!(cheapest, [GAP, HOME]);
    for order in [
        Order::Move {
            division: DivisionId(1),
            destination: HOME,
        },
        Order::MoveArmy {
            army: A,
            destination: HOME,
        },
    ] {
        let mut state = engine.initial_state(1);
        step(&mut engine, &mut state, &[give(order)]);
        assert_eq!(state.divisions[0].path, cheapest);
    }
}

/// 가는 동안에는 명령할 때의 길을 지킨다. 땅의 주인이 바뀐 뒤 같은 곳을 다시 누르면 사단도
/// 군단도 그때의 아군 땅으로 길을 새로 찾는다.
#[test]
fn repeating_the_order_finds_the_route_again() {
    for (who, mut engine, mut state) in ordered(HOME) {
        // 아래로 도는 길의 가운데(4)를 잃었다. 남은 아군 땅의 길은 맨 아랫줄이다.
        state.provinces[4].controller = Some(side(1));
        let progress = state.divisions[0].progress;
        step(&mut engine, &mut state, &[]);
        assert_eq!(
            state.divisions[0].path,
            [3, 4, 5, 2].map(ProvinceId),
            "{who}"
        );
        let field = state.armies[0].parent.expect("야전군");
        let order = match who {
            "division" => Order::Move {
                division: DivisionId(1),
                destination: HOME,
            },
            _ => Order::MoveArmy {
                army: if who == "corps" { A } else { field },
                destination: HOME,
            },
        };
        step(&mut engine, &mut state, &[give(order)]);
        let d = &state.divisions[0];
        assert_eq!(d.path, [3, 6, 7, 8, 5, 2].map(ProvinceId), "{who}");
        // 첫 구간이 같으므로 걸어온 만큼은 남는다.
        assert_eq!(d.progress, 3 * progress, "{who}");
    }
}

/// 포위돼 아군 땅의 길이 없는 사단은 25%가 될 때까지 있던 칸에서 기다리고, 그 뒤에 적지를 지나
/// 간다. 보급이 끊겨 회복하지 못하면 계속 기다린다.
#[test]
fn an_encircled_division_waits_and_then_breaks_out() {
    for supplied in [true, false] {
        let mut world = board();
        world.provinces[START.index()].hub = u8::from(supplied);
        world.initial_control[3] = Some(side(1));
        let mut engine = Engine::new(world);
        let mut state = engine.initial_state(1);
        for d in &mut state.divisions[..2] {
            d.org = 200;
        }
        let home = Order::MoveArmy {
            army: A,
            destination: HOME,
        };
        step(&mut engine, &mut state, &[give(home)]);
        for _ in 0..4 {
            assert_eq!(recovering(&engine, &state), [true, true, false]);
            assert_eq!(state.divisions[0].path, [GAP, HOME]);
            assert_eq!(state.divisions[0].location, START);
            step(&mut engine, &mut state, &[]);
        }
        // 25%가 된 다음 틱에 나선다.
        step(&mut engine, &mut state, &[]);
        assert_eq!(state.divisions[0].progress > 0, supplied);
        if !supplied {
            for _ in 0..40 {
                assert_eq!(recovering(&engine, &state), [true, true, false]);
                step(&mut engine, &mut state, &[]);
            }
        }
    }
}

/// 섬멸하던 군단을 물려도 같다.
#[test]
fn a_corps_called_off_an_operation_goes_home_over_friendly_land() {
    let world = board();
    let task = table::destroy(&world, &world.initial_control, side(0), GAP).expect("섬멸 대상");
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    let queue = Order::Queue {
        army: A,
        order_id: 1,
        task,
    };
    step(
        &mut engine,
        &mut state,
        &[give(queue), give(Order::Start { army: A })],
    );
    while !state.provinces[1].in_battle {
        assert!(state.tick < 20);
        step(&mut engine, &mut state, &[]);
    }
    for d in &mut state.divisions[..2] {
        d.org = 1000;
    }
    let back = Order::MoveArmy {
        army: A,
        destination: HOME,
    };
    step(&mut engine, &mut state, &[give(back)]);
    // GAP은 HOME과도 이웃한다. 싸우던 사단은 바로 건너편 아군 칸으로 나오고, 떠날 때까지는
    // 공격받는다. 아직 떠나지 않은 사단은 아군 땅으로 돌아간다.
    for d in &state.divisions[..2] {
        let fighting = d.location == GAP;
        assert_eq!(d.role.is_some(), fighting);
        let path: &[u32] = if fighting { &[2] } else { &[3, 4, 5, 2] };
        assert!(d.path.iter().map(|p| p.0).eq(path.iter().copied()));
    }
    assert!(state.divisions.iter().any(|d| d.location == GAP));
    while state.divisions[..2].iter().any(|d| d.location == GAP) {
        assert!(state.provinces[1].in_battle);
        assert!(state.tick < 60);
        step(&mut engine, &mut state, &[]);
    }
    assert!(!state.provinces[1].in_battle);
}
