//! 칸 목록으로 내리는 이동과 정지(rules.md §1, protocol.md §4). 서버는 길을 찾지 않는다.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

use sim::testkit::{add_division, grid, plains};
use sim::{
    Command, Division, DivisionId, Engine, FactionId, Halt, MAX_PATH, Order, ProvinceId,
    RejectReason, State, TerrainId, World,
};

/// 격자의 너비. 왼쪽 세 열이 진영 1, 오른쪽 세 열이 진영 2의 땅이다.
const W: u32 = 6;

fn side(index: usize) -> FactionId {
    FactionId::from_index(index)
}

fn at(x: u32, y: u32) -> ProvinceId {
    ProvinceId(y * W + x)
}

/// 사단 1이 (0,0)에, 사단 2가 (2,1)에 있고, 진영 2의 사단 3이 (3,1)을 지킨다.
fn board() -> World {
    let mut world = grid(6, 3, 2, 0);
    add_division(&mut world, 0, at(0, 0).index(), None);
    add_division(&mut world, 0, at(2, 1).index(), None);
    add_division(&mut world, 1, at(3, 1).index(), None);
    world
}

struct Game {
    engine: Engine,
    state: State,
}

impl Game {
    fn new(world: World) -> Self {
        let mut engine = Engine::new(world);
        let state = engine.initial_state(1);
        Self { engine, state }
    }

    /// 명령마다 거부한 까닭.
    fn give(&mut self, orders: &[(usize, Order)]) -> Vec<Option<RejectReason>> {
        let commands: Vec<_> = orders
            .iter()
            .map(|(faction, order)| Command {
                faction: side(*faction),
                order: order.clone(),
            })
            .collect();
        let mut out = vec![None; commands.len()];
        for rejection in self.engine.step(&mut self.state, &commands).rejections {
            out[rejection.index] = Some(rejection.reason);
        }
        self.state.check(self.engine.world()).unwrap();
        out
    }

    fn obey(&mut self, orders: &[Order]) {
        let orders: Vec<_> = orders.iter().map(|o| (0, o.clone())).collect();
        assert!(self.give(&orders).iter().all(Option::is_none));
    }

    fn run(&mut self, ticks: usize) {
        for _ in 0..ticks {
            self.obey(&[]);
        }
    }

    fn division(&self, id: u32) -> &Division {
        self.state.division(DivisionId(id)).unwrap()
    }
}

fn march(division: u32, path: &[ProvinceId]) -> Order {
    Order::March {
        division: DivisionId(division),
        path: path.to_vec(),
        afresh: false,
    }
}

fn halt(division: u32) -> Order {
    Order::Halt {
        division: DivisionId(division),
    }
}

/// 돌아가는 길을 주면 돌아간다. 한 칸에 10틱이다.
#[test]
fn a_division_walks_the_path_it_was_given() {
    let mut game = Game::new(board());
    let path = [at(0, 1), at(1, 1), at(1, 0), at(0, 0), at(1, 0)];
    game.obey(&[march(1, &path)]);
    let mut seen = vec![game.division(1).location];
    for _ in 0..49 {
        game.run(1);
        let here = game.division(1).location;
        if seen.last() != Some(&here) {
            seen.push(here);
        }
    }
    assert_eq!(seen[1..], path);
    assert!(game.division(1).path.is_empty());
}

#[test]
fn only_neighbours_and_the_length_are_checked() {
    let mut world = board();
    // (0,2)는 바다다.
    let mut sea = plains();
    sea.passable = false;
    world.terrains.push(sea);
    world.provinces[at(0, 2).index()].terrain = TerrainId(1);
    let mut game = Game::new(world);
    let mut back_and_forth = [at(1, 0), at(0, 0)].repeat(MAX_PATH / 2);
    let longest = march(1, &back_and_forth);
    back_and_forth.push(at(1, 0));
    let cases = [
        (march(1, &[]), Some(RejectReason::Malformed)),
        (march(1, &back_and_forth), Some(RejectReason::Malformed)),
        (longest, None),
        (
            march(1, &[at(1, 0), ProvinceId(999)]),
            Some(RejectReason::UnknownProvince),
        ),
        // 한 칸을 건너뛴다. 첫 칸도, 뒤의 칸도, 제자리도 이웃이 아니다.
        (march(1, &[at(2, 0)]), Some(RejectReason::InvalidRoute)),
        (
            march(1, &[at(1, 0), at(2, 1)]),
            Some(RejectReason::InvalidRoute),
        ),
        (march(1, &[at(0, 0)]), Some(RejectReason::InvalidRoute)),
        // 들어갈 수 없는 땅.
        (
            march(1, &[at(0, 1), at(0, 2)]),
            Some(RejectReason::InvalidRoute),
        ),
        // 적지를 지나는 길도, 적이 지키는 칸도 받는다.
        (march(2, &[at(3, 1), at(4, 1), at(4, 0)]), None),
    ];
    for (order, want) in cases {
        assert_eq!(game.give(&[(0, order.clone())]), [want], "{order:?}");
    }
}

/// 명령이 오는 동안 사단이 길의 첫 칸에 들어섰으면, 그 한 칸을 떼고 나머지를 걷는다.
#[test]
fn the_cell_it_has_already_come_to_is_dropped() {
    let mut game = Game::new(board());
    // 사단은 (0,0)에 있다.
    let late = [at(0, 0), at(1, 0), at(1, 1)];
    assert_eq!(game.give(&[(0, march(1, &late))]), [None]);
    assert_eq!(game.division(1).path, &late[1..]);
    // 떼는 것은 그 한 칸뿐이다. 나머지는 여느 길처럼 본다.
    for path in [
        &[at(0, 0), at(2, 0)][..],
        &[at(0, 0), at(0, 0), at(1, 0)],
        &[at(2, 0), at(1, 0), at(0, 0), at(0, 1)], // 선 칸이 가운데이고, 첫 칸은 이웃이 아니다
        &[at(1, 1), at(1, 0)], // 첫 칸을 거치지 않았다. 떼면 이웃인 다음 칸으로 바로 가게 된다
        &[at(0, 0)],
    ] {
        let refused = game.give(&[(0, march(1, path))]);
        assert_eq!(refused, [Some(RejectReason::InvalidRoute)], "{path:?}");
        assert_eq!(game.division(1).path, &late[1..], "{path:?}");
    }
}

/// 선 칸이 길의 더 뒤에 있으면 아무것도 떼지 않는다. 첫 칸이 이웃이면 받은 길대로 걸어, 선 칸을 다시 지난다.
#[test]
fn a_way_that_comes_back_to_the_cell_is_walked_as_given() {
    let mut game = Game::new(board());
    let path = [at(1, 0), at(0, 0), at(0, 1)];
    assert_eq!(game.give(&[(0, march(1, &path))]), [None]);
    assert_eq!(game.division(1).path, path);
}

/// 떼고 받은 길로도 걷던 걸음을 잇는다. 늦게 닿은 같은 명령이 걸음을 되돌리지 않는다.
#[test]
fn a_late_march_goes_on_with_the_step_under_way() {
    let mut game = Game::new(board());
    game.obey(&[march(1, &[at(1, 0)])]);
    game.run(3);
    let walked = game.division(1).progress;
    assert!(walked > 0);
    game.obey(&[march(1, &[at(0, 0), at(1, 0), at(2, 0)])]);
    assert!(game.division(1).progress > walked);
}

/// 없는 사단과 남의 사단을 가르지 않는다. 길이 잘못됐어도 그것을 먼저 말하지 않는다.
#[test]
fn another_factions_division_is_refused_like_a_missing_one() {
    let mut game = Game::new(board());
    let no = Some(RejectReason::NotYourDivision);
    let orders = [
        (1, march(1, &[at(1, 0)])),
        (1, march(99, &[at(1, 0)])),
        (1, march(1, &[ProvinceId(999)])),
        (1, halt(1)),
        (1, halt(99)),
    ];
    assert_eq!(game.give(&orders), [no; 5]);
    assert!(game.division(1).path.is_empty());

    game.state.divisions[1].retreating = true;
    game.state.divisions[1].path.push_back(at(1, 1));
    let retreating = Some(RejectReason::DivisionRetreating);
    let orders = [(0, march(2, &[at(1, 1)])), (0, halt(2))];
    assert_eq!(game.give(&orders), [retreating; 2]);
}

/// 새 길의 첫 걸음이 지금과 같으면 진행도가 이어진다. 처음부터 걸으라고 하거나 세우면 사라진다.
#[test]
fn a_new_path_keeps_the_step_it_shares() {
    let mut game = Game::new(board());
    game.obey(&[march(1, &[at(1, 0), at(2, 0)])]);
    game.run(4);
    let walked = game.division(1).progress;
    assert!(walked > 0);
    game.obey(&[march(1, &[at(1, 0), at(1, 1)])]);
    assert!(game.division(1).progress > walked);
    assert_eq!(game.division(1).path, [at(1, 0), at(1, 1)]);

    // 처음부터 걸으라고 하면 같은 길이어도, 첫 칸만 같아도 진행도가 이어지지 않는다.
    let tick = game.division(1).progress - walked;
    for path in [&[at(1, 0), at(1, 1)][..], &[at(1, 0)]] {
        game.run(2);
        assert_eq!(game.division(1).path[0], at(1, 0));
        game.obey(&[Order::March {
            division: DivisionId(1),
            path: path.to_vec(),
            afresh: true,
        }]);
        assert_eq!(game.division(1).progress, tick);
    }
    game.obey(&[halt(1)]);
    assert_eq!(game.division(1).progress, 0);
    assert!(game.division(1).path.is_empty());
}

/// 적지 앞에서는 25%가 되기를 기다리고, 들어간 뒤에는 이길 때까지 더 가지 않는다.
#[test]
fn it_waits_before_enemy_land_and_fights_in_it() {
    let mut game = Game::new(board());
    game.state.divisions[1].org = 220;
    game.obey(&[march(2, &[at(3, 1), at(4, 1)])]);
    assert_eq!(
        game.state.halts(game.engine.world())[1],
        Some(Halt::Organization)
    );
    game.run(3);
    assert!(game.division(2).progress > 0);
    while game.division(2).entry.is_none() {
        game.run(1);
    }
    game.run(3);
    assert_eq!(game.division(2).location, at(3, 1));
    assert_eq!(game.division(2).progress, 0);

    // 싸우는 칸에서 물러나다가 세우면 다시 싸운다. 물러나는 걸음만 거둔다.
    game.obey(&[march(2, &[at(2, 1)])]);
    assert!(game.division(2).progress > 0);
    game.obey(&[halt(2)]);
    assert!(game.division(2).entry.is_some());
    assert!(game.division(2).path.is_empty());
    game.run(2);
    assert_eq!(game.division(2).location, at(3, 1));
}
