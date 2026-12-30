//! 보내기(docs/economy.md §4): 정해 준 길로, 가장 좁은 구간만큼, 받은 차례로 옮긴다.
#![allow(clippy::unwrap_used)]

mod common;

use common::{Game, line, p, send, side, world};
use sim::testkit::{add_division, add_rail, plains};
use sim::{
    Command, DivisionId, Order, PRODUCT, Planned, ProvinceId, RejectReason as Reject, SendId,
    Terrain, TerrainId,
};

/// 철도가 없는 구간은 조금만, 철도는 레벨만큼 나른다. 가장 좁은 구간이 전체를 정한다.
#[test]
fn the_narrowest_segment_sets_the_pace() {
    for (rails, most) in [
        ([0, 0, 0], 10),
        ([1, 1, 1], 60),
        ([5, 2, 5], 120),
        ([5, 0, 5], 10),
    ] {
        let mut world = line("00001");
        for (at, level) in rails.into_iter().enumerate() {
            if level > 0 {
                add_rail(&mut world, at, at + 1, level);
            }
        }
        world.provinces[3].hub = 1;
        let mut g = Game::new(world);
        g.set_stock(0, 500);
        g.order(vec![send(&[0, 1, 2, 3], 400)]);
        assert_eq!((g.stock(3), g.stock(0)), (most, 500 - most), "{rails:?}");
        assert_eq!(
            (g.stock(1), g.stock(2)),
            (0, 0),
            "가는 도중에 머물지 않는다"
        );
        assert_eq!(g.moved(), [most]);
    }
}

/// 다 옮기면 끝난다. 마지막 틱에 옮긴 양을 보이고 다음 틱에 빠진다. 시킨 것보다 더 보내지 않는다.
#[test]
fn a_send_ends_when_all_of_it_has_moved() {
    let mut g = Game::new(line("001"));
    g.set_stock(0, 100);
    g.order(vec![send(&[0, 1], 25)]);
    g.step();
    g.step();
    assert_eq!((g.stock(1), g.moved()), (25, vec![5]));
    assert_eq!(g.state.sends[0].list[0].left, 0);
    g.step();
    assert_eq!((g.stock(1), g.moved()), (25, vec![]));
}

/// 한 구간을 여러 보내기가 지나면 먼저 받은 것부터 쓴다. 양방향을 합쳐 센다.
#[test]
fn the_first_to_be_ordered_crosses_first_and_both_directions_share() {
    let mut world = line("0001");
    add_rail(&mut world, 0, 1, 1);
    add_rail(&mut world, 1, 2, 1);
    let mut g = Game::new(world);
    g.set_stock(0, 300);
    g.set_stock(2, 300);
    g.order(vec![
        send(&[0, 1], 40),
        send(&[2, 1, 0], 100),
        send(&[0, 1, 2], 100),
    ]);
    assert_eq!(g.moved(), [40, 20, 0]);
    g.step();
    assert_eq!(
        g.moved(),
        [60, 0],
        "앞의 것이 끝나면 그다음 것이 온전히 쓴다"
    );
}

/// 먼저 걸린 것이 쓰지 못하는 구간은 뒤의 것이 쓴다.
#[test]
fn a_send_that_cannot_move_takes_no_room() {
    let mut g = Game::new(line("0001"));
    g.set_stock(1, 100);
    g.order(vec![send(&[0, 1, 2], 100), send(&[1, 2], 100)]);
    assert_eq!(g.moved(), [0, 10], "0은 비어 있다");
}

/// 받는 칸에 자리가 나는 만큼만 옮긴다.
#[test]
fn a_full_province_takes_only_what_fits() {
    let mut g = Game::new(line("001"));
    g.set_stock(0, 100);
    g.set_stock(1, 496);
    g.order(vec![send(&[0, 1], 50)]);
    assert_eq!((g.moved(), g.stock(1)), (vec![4], 500));
    g.step();
    assert_eq!(g.moved(), [0]);
    g.set_stock(1, 0);
    g.step();
    assert_eq!(g.moved(), [10], "자리가 나면 잇는다");
}

/// 쓰는 것이 먼저고 보내기는 그다음이다. 받은 것으로 병력을 채우는 것은 다음 틱부터다.
#[test]
fn a_province_spends_before_it_sends() {
    let mut world = line("001");
    add_division(&mut world, 0, 0, None);
    add_division(&mut world, 0, 1, None);
    let mut g = Game::new(world);
    g.set_stock(0, 35);
    g.hurt(1, 30);
    g.hurt(2, 100);
    g.order(vec![send(&[0, 1], 100)]);
    assert_eq!((g.d(1).strength, g.moved()), (10_000, vec![5]));
    assert_eq!((g.d(2).strength, g.stock(1)), (9_900, 5));
    g.step();
    assert_eq!((g.d(2).strength, g.stock(1)), (9_905, 0));
}

/// 길의 칸을 하나라도 잃으면 멈추고, 떠나지 않은 양은 떠나는 칸에 남는다. 되찾으면 잇는다.
#[test]
fn a_lost_province_stops_everything_beyond_it() {
    let mut g = Game::new(line("00001"));
    g.set_stock(0, 100);
    g.order(vec![send(&[0, 1, 2, 3], 100)]);
    for lost in 0..4 {
        let (from, to) = (g.stock(0), g.stock(3));
        g.state.provinces[lost].controller = Some(side(1));
        g.step();
        assert_eq!(g.moved(), [0], "{lost}");
        assert_eq!((g.stock(0), g.stock(3)), (from, to));
        g.state.provinces[lost].controller = Some(side(0));
        g.step();
        assert_eq!(g.moved(), [10], "{lost}");
    }
}

/// 싸움이 난 칸에는 들어가지만, 지나지도 거기서 떠나지도 못한다. 끝나면 잇는다.
#[test]
fn a_send_enters_a_battle_but_neither_leaves_nor_crosses_it() {
    for at in 0..3 {
        let edges = [(0, 1), (1, 2), (0, 3), (1, 4), (2, 5)];
        let mut world = world("000111", &edges);
        add_division(&mut world, 1, at + 3, None);
        add_division(&mut world, 0, at, None);
        let mut g = Game::new(world);
        g.set_stock(0, 100);
        g.order(vec![send(&[0, 1, 2], 100)]);
        assert_eq!(g.moved(), [10]);
        g.break_in(1, at);
        g.step();
        assert!(g.state.provinces[at].in_battle);
        let enters = at == 2;
        assert_eq!(g.moved(), [if enters { 10 } else { 0 }], "싸우는 칸 {at}");
        g.state.divisions.remove(0);
        g.step();
        assert_eq!(g.moved(), [10]);
    }
}

/// 거두면 멈춘다. 이미 옮긴 것은 돌아오지 않는다. 그사이에 끝난 번호가 섞여 있어도 나머지를 거둔다.
#[test]
fn a_cancelled_send_leaves_what_has_moved() {
    let mut g = Game::new(line("001"));
    g.set_stock(0, 100);
    g.order(vec![send(&[0, 1], 100), send(&[0, 1], 100)]);
    let ids: Vec<_> = g.state.sends[0].list.iter().map(|s| s.id).collect();
    assert_eq!(ids, [SendId(1), SendId(2)]);
    g.order(vec![Order::CancelSends {
        sends: vec![SendId(1), SendId(77)],
    }]);
    assert_eq!((g.stock(0), g.stock(1)), (80, 20), "이제 둘째가 지나간다");
    assert_eq!(g.state.sends[0].list.len(), 1);
    g.order(vec![send(&[0, 1], 1)]);
    let last = g.state.sends[0].list.last().unwrap().id;
    assert_eq!(last, SendId(3), "번호는 다시 쓰지 않는다");
}

/// 구간은 두 칸을 함께 가진 나라만 쓴다. 나라마다 제 보내기만 거둔다.
#[test]
fn factions_do_not_touch_each_others_sends() {
    let mut g = Game::new(line("0011"));
    g.set_stock(0, 100);
    g.set_stock(3, 100);
    let command = |faction: usize, order| Command {
        faction: side(faction),
        order,
    };
    let given = [command(0, send(&[0, 1], 50)), command(1, send(&[3, 2], 50))];
    assert_eq!(g.give(&given), []);
    assert_eq!((g.stock(1), g.stock(2)), (10, 10));
    let cancel = Order::CancelSends {
        sends: vec![SendId(1)],
    };
    assert_eq!(g.give(&[command(0, cancel)]), []);
    assert!(g.state.sends[0].list.is_empty());
    assert_eq!(g.state.sends[1].list.len(), 1);
}

// ---- 명령의 검사

/// 길과 양만 본다. 누구의 칸인지는 거부 사유가 아니다: 열리지 않은 길이면 기다린다.
#[test]
fn the_server_checks_the_way_and_nothing_else() {
    let mut world = line("00110");
    world.terrains.push(Terrain {
        key: "lake".into(),
        name: "Lake".into(),
        passable: false,
        ..plains()
    });
    world.provinces[4].terrain = TerrainId(1);
    world.rules.economy.max_send = 100 * PRODUCT;
    world.rules.economy.max_route = 3;
    let g = Game::new(world);
    let verdict = |order: Order| {
        let command = Command {
            faction: side(0),
            order,
        };
        g.engine.validate(&g.state, &command)
    };
    assert_eq!(verdict(send(&[0, 1], 100)), Ok(()));
    assert_eq!(verdict(send(&[0, 1, 2], 1)), Ok(()), "남의 칸");
    assert_eq!(verdict(send(&[2, 3], 1)), Ok(()), "모두 남의 칸");
    let malformed = [
        send(&[], 1),
        send(&[0], 1),
        send(&[0, 1], 0),
        send(&[0, 1], -1),
        send(&[0, 1], 101),
        send(&[0, 1, 2, 3], 1),
    ];
    for order in malformed {
        assert_eq!(verdict(order), Err(Reject::Malformed));
    }
    assert_eq!(verdict(send(&[0, 2], 1)), Err(Reject::InvalidRoute));
    assert_eq!(verdict(send(&[0, 1, 0], 1)), Err(Reject::InvalidRoute));
    assert_eq!(verdict(send(&[0, 0], 1)), Err(Reject::InvalidRoute));
    assert_eq!(verdict(send(&[3, 4], 1)), Err(Reject::InvalidRoute));
    assert_eq!(verdict(send(&[4, 3], 1)), Err(Reject::InvalidRoute));
    let nowhere = Order::Send {
        path: vec![p(0), ProvinceId(9)],
        amount: 1,
    };
    assert_eq!(verdict(nowhere), Err(Reject::UnknownProvince));
    let cancel = |sends| verdict(Order::CancelSends { sends });
    assert_eq!(cancel(vec![SendId(1)]), Err(Reject::UnknownSend));
    assert_eq!(cancel(vec![SendId(1); 501]), Err(Reject::Malformed));
    // 번호는 오름차순이고 겹치지 않아야 한다. 그래야 걸린 것과 나란히 한 번만 훑는다.
    for wrong in [vec![SendId(2), SendId(1)], vec![SendId(1), SendId(1)]] {
        assert_eq!(cancel(wrong), Err(Reject::Malformed));
    }
}

/// 걸어 둘 수 있는 수에 한도가 있다. 같은 틱에 먼저 접수한 것도 센다.
#[test]
fn there_is_a_limit_to_the_sends_of_a_faction() {
    let mut world = line("001");
    world.rules.economy.max_sends = 3;
    let mut g = Game::new(world);
    g.set_stock(0, 500);
    g.order(vec![send(&[0, 1], 100), send(&[0, 1], 100)]);
    let command = Command {
        faction: side(0),
        order: send(&[0, 1], 1),
    };
    let check = |pending: &[Command]| {
        let pending = pending.iter();
        g.engine.validate_pending(&g.state, &command, pending)
    };
    assert_eq!(check(&[]), Ok(()));
    let one = std::slice::from_ref(&command);
    assert_eq!(check(one), Err(Reject::SendsFull));
    // 틱에 적용할 때도 같다.
    let twice = [command.clone(), command.clone()];
    assert_eq!(g.give(&twice), [Reject::SendsFull]);
    assert_eq!(g.state.sends[0].list.len(), 3);

    // 같은 틱에 먼저 거둔 자리에는 새로 건다. 거둔 것을 또 거두지는 못한다. 접수할 때와 적용할 때가 같다.
    let cancel = Command {
        faction: side(0),
        order: Order::CancelSends {
            sends: vec![SendId(1)],
        },
    };
    let accepts = |g: &Game, command: &Command, pending: &[Command]| {
        let pending = pending.iter();
        g.engine.validate_pending(&g.state, command, pending)
    };
    let pending = std::slice::from_ref(&cancel);
    assert_eq!(accepts(&g, &command, &[]), Err(Reject::SendsFull));
    assert_eq!(accepts(&g, &command, pending), Ok(()));
    assert_eq!(accepts(&g, &cancel, pending), Err(Reject::UnknownSend));
    let all = [cancel.clone(), command.clone(), cancel.clone()];
    assert_eq!(g.give(&all), [Reject::UnknownSend]);
    assert_eq!(g.state.sends[0].list.len(), 3);
}

/// 붙일 번호를 다 쓰면 서버가 멈추지 않고, 새 보내기를 거부한다.
#[test]
fn a_send_is_refused_once_the_numbers_have_run_out() {
    let mut g = Game::new(line("001"));
    g.state.sends[0].last = u32::MAX - 1;
    let command = Command {
        faction: side(0),
        order: send(&[0, 1], 1),
    };
    // 접수할 때 이미 거부한다. 같은 틱에 먼저 접수한 것이 쓸 번호까지 센다.
    let mut planned = Planned::default();
    let accepted = [(); 2].map(|()| g.engine.plan(&g.state, &command, &mut planned));
    assert_eq!(accepted, [Ok(()), Err(Reject::SendsFull)]);
    let twice = [command.clone(), command];
    assert_eq!(g.give(&twice), [Reject::SendsFull]);
    assert_eq!(g.state.sends[0].last, u32::MAX);
}

/// 진 진영의 보내기는 사라진다.
#[test]
fn a_defeated_faction_sends_nothing() {
    let mut world = line("0011");
    add_division(&mut world, 0, 0, None);
    let mut g = Game::new(world);
    g.set_stock(0, 100);
    g.order(vec![send(&[0, 1], 100)]);
    g.order(vec![Order::Surrender]);
    assert!(g.state.sends[0].list.is_empty());
    assert!(g.state.division(DivisionId(1)).is_none());
}
