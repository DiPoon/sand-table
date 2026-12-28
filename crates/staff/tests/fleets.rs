//! 함대(operations.md §5.8): 군함을 묶고, 묶음에 명령하고, 다시 접속해도 그대로 두는 것.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

mod common;

use sim::testkit::{add_division, flood, grid, infantry, warship, without_products};
use sim::{Command, DivisionId, Engine, FactionId, ProvinceId, State, UnitTypeId, World};
use staff::{Change, Fleet, Map, Order, Plans, Refusal, Staff};
use view::View;

const SHIP: UnitTypeId = UnitTypeId(1);
/// 가로로 이어진 바다의 칸 수. 양 끝은 두 나라의 땅이다.
const WIDTH: usize = 14;

fn us() -> FactionId {
    FactionId::from_index(0)
}

fn p(id: usize) -> ProvinceId {
    ProvinceId::from_index(id)
}

fn ids(ships: &[u32]) -> Vec<DivisionId> {
    ships.iter().map(|&id| DivisionId(id)).collect()
}

/// 바다에 우리 군함을 차례대로 둔다. 번호는 1부터고, 그 뒤의 번호 하나는 땅에 선 우리 사단이다.
fn world(ships: &[usize]) -> World {
    let mut world = grid(WIDTH, 1, 2, 0);
    without_products(&mut world);
    world.unit_types = vec![infantry(), warship()];
    for (at, province) in world.provinces.iter_mut().enumerate() {
        province.hub = 0;
        province.factory = u8::from(at == 0 || at == WIDTH - 1);
    }
    world.initial_control.fill(None);
    world.initial_control[0] = Some(us());
    world.initial_control[WIDTH - 1] = Some(FactionId::from_index(1));
    for at in 1..WIDTH - 1 {
        flood(&mut world, at, &[at - 1, at + 1]);
    }
    for &at in ships {
        add_division(&mut world, 0, at, None);
        world.initial_divisions.last_mut().unwrap().unit_type = SHIP;
    }
    add_division(&mut world, 0, 0, None);
    world
}

struct Game {
    engine: Engine,
    state: State,
    map: Map,
    staff: Staff,
}

impl Game {
    fn new(ships: &[usize]) -> Self {
        let world = world(ships);
        let map = Map::of(&world);
        let mut engine = Engine::new(world);
        let state = engine.initial_state(1);
        let staff = Staff::new(map.clone(), us());
        let mut game = Self {
            engine,
            state,
            map,
            staff,
        };
        game.staff.observe(&game.view());
        game
    }

    fn view(&self) -> View {
        View::build(self.engine.world(), &self.state, us())
    }

    fn step(&mut self) {
        common::check_kept(&mut self.staff, &self.map, us());
        let orders = self.staff.commands().into_iter();
        let commands: Vec<_> = orders
            .map(|order| Command {
                faction: us(),
                order,
            })
            .collect();
        let result = self.engine.step(&mut self.state, &commands);
        assert_eq!(result.rejections, []);
        self.staff.observe(&self.view());
        common::check_kept(&mut self.staff, &self.map, us());
    }

    fn wait(&mut self, ticks: usize) {
        for _ in 0..ticks {
            self.step();
        }
    }

    fn order(&mut self, order: Order) -> Result<(), Refusal> {
        let answer = self.staff.order(&order);
        common::check_kept(&mut self.staff, &self.map, us());
        answer
    }

    /// 함대마다의 번호와 든 군함.
    fn fleets(&self) -> Vec<(u32, Vec<u32>)> {
        let fleets = self.staff.fleets().iter();
        let fleets = fleets.map(|Fleet { number, ships, .. }| {
            let ships = ships.iter().map(|ship| ship.0);
            (*number, ships.collect())
        });
        fleets.collect()
    }

    /// 사단마다 있는 칸.
    fn at(&self, id: u32) -> usize {
        let division = self.state.divisions.iter().find(|d| d.id.0 == id);
        division.unwrap().location.index()
    }

    /// 새로 만든 군함이 이 칸에 나왔다. 다음에 볼 때 보인다.
    fn launch(&mut self, id: u32, at: usize) {
        let mut ship = self.state.divisions[0].clone();
        ship.id = DivisionId(id);
        ship.location = p(at);
        ship.path.clear();
        ship.progress = 0;
        self.state.divisions.push(ship);
    }

    fn restart(&mut self) {
        let plans = self.staff.plans();
        let read = Plans::read(&self.map, us(), &plans.write(&self.map, us())).unwrap();
        assert_eq!(read, plans);
        let view = self.view();
        self.staff = Staff::restart(self.map.clone(), us(), &view, &[], Some(&read));
    }
}

fn send(fleet: u32, to: usize) -> Order {
    let destination = p(to);
    Order::MoveFleet { fleet, destination }
}

fn then(fleet: u32, to: usize) -> Order {
    let destination = p(to);
    Order::MoveFleetNext { fleet, destination }
}

fn assign(ships: &[u32], fleet: Option<u32>) -> Order {
    let ships = ids(ships);
    Order::AssignShips { ships, fleet }
}

/// 판을 시작하면 같은 칸과 이웃한 칸의 군함끼리 묶인다. 한 칸 건너 있으면 다른 함대다.
#[test]
fn a_match_begins_with_the_warships_that_stand_together_in_fleets() {
    let g = Game::new(&[8, 2, 3, 9, 3, 4, 11]);
    let expected = vec![(1, vec![1, 4]), (2, vec![2, 3, 5, 6]), (3, vec![7])];
    assert_eq!(g.fleets(), expected);
}

/// 처음 뷰를 접속으로 받아도 똑같이 묶인다.
#[test]
fn joining_a_match_that_just_began_groups_them_too() {
    let g = Game::new(&[2, 5, 3]);
    let fresh = Staff::restart(g.map.clone(), us(), &g.view(), &[], None);
    assert_eq!(fresh.fleets(), g.staff.fleets());
    assert_eq!(g.fleets(), [(1, vec![1, 3]), (2, vec![2])]);
}

#[test]
fn a_fleet_goes_together_and_stops_together() {
    let mut g = Game::new(&[2, 3, 8]);
    assert_eq!(g.order(send(1, 6)), Ok(()));
    assert_eq!(g.order(then(1, 5)), Ok(()));
    g.wait(200);
    assert_eq!((g.at(1), g.at(2), g.at(3)), (5, 5, 8));

    g.order(send(1, 2)).unwrap();
    g.order(then(1, 7)).unwrap();
    g.step();
    g.order(Order::RecallFleet { fleet: 1 }).unwrap();
    g.wait(200);
    assert_eq!((g.at(1), g.at(2)), (5, 5));

    // 땅으로는 가지 못하고, 없는 함대에는 낼 수 없다.
    assert_eq!(g.order(send(1, 0)), Err(Refusal::NoPath));
    assert_eq!(g.order(send(7, 5)), Err(Refusal::NotYourDivision));
}

/// 함대에 낸 것은 군함을 모두 골라 낸 것과 같은 명령이다.
#[test]
fn an_order_to_a_fleet_is_the_same_as_to_each_of_its_ships() {
    let mut fleet = Game::new(&[2, 3, 3]);
    let mut each = Game::new(&[2, 3, 3]);
    fleet.order(send(1, 9)).unwrap();
    for ship in ids(&[1, 2, 3]) {
        let destination = p(9);
        let order = Order::Move {
            division: ship,
            destination,
        };
        each.order(order).unwrap();
    }
    assert_eq!(fleet.staff.commands(), each.staff.commands());

    // 잇기와 거두기도 같다. 하나는 물러나는 중이다.
    for g in [&mut fleet, &mut each] {
        g.state.divisions[1].retreating = true;
        g.state.divisions[1].path = [p(4)].into();
        g.step();
    }
    let destination = p(5);
    let next = |division| Order::MoveNext {
        division,
        destination,
    };
    fleet.order(then(1, 5)).unwrap();
    let answers = ids(&[1, 2, 3]).into_iter().map(|id| each.order(next(id)));
    let answers: Vec<_> = answers.collect();
    assert_eq!(answers, [Ok(()), Err(Refusal::DivisionRetreating), Ok(())]);
    for tick in 0..200 {
        if tick == 100 {
            fleet.order(send(1, 9)).unwrap();
            fleet.order(then(1, 2)).unwrap();
            for id in ids(&[1, 2, 3]) {
                let destination = p(9);
                let division = id;
                let first = Order::Move {
                    division,
                    destination,
                };
                each.order(first).unwrap();
                let destination = p(2);
                each.order(Order::MoveNext {
                    division,
                    destination,
                })
                .unwrap();
            }
        }
        if tick == 110 {
            fleet.order(Order::RecallFleet { fleet: 1 }).unwrap();
            for division in ids(&[1, 2, 3]) {
                each.order(Order::Recall { division }).unwrap();
            }
        }
        assert_eq!(fleet.staff.commands(), each.staff.commands(), "{tick}");
        assert_eq!(fleet.state, each.state, "{tick}");
        fleet.step();
        each.step();
    }
}

/// `Shift`로 이은 곳에는 앞의 곳을 거쳐 간다.
#[test]
fn what_is_added_to_a_fleet_comes_after_what_it_does() {
    let mut g = Game::new(&[2, 2]);
    g.order(send(1, 6)).unwrap();
    g.order(then(1, 3)).unwrap();
    let mut farthest = 0;
    for _ in 0..200 {
        g.step();
        farthest = farthest.max(g.at(1)).max(g.at(2));
    }
    assert_eq!((farthest, g.at(1), g.at(2)), (6, 3, 3));
}

/// 물러나는 배는 두고 간다. 모두 물러나고 있으면 받지 않는다.
#[test]
fn ships_that_retreat_are_left_behind() {
    let mut g = Game::new(&[2, 2]);
    g.state.divisions[0].retreating = true;
    g.state.divisions[0].path = [p(3)].into();
    g.step();
    assert!(g.state.divisions[0].retreating);
    assert_eq!(g.order(send(1, 8)), Ok(()));
    let orders = g.staff.commands();
    let marches = |order: &sim::Order| match order {
        sim::Order::March { division, .. } => Some(division.0),
        _ => None,
    };
    assert_eq!(orders.iter().filter_map(marches).collect::<Vec<_>>(), [2]);

    let mut g = Game::new(&[2]);
    g.state.divisions[0].retreating = true;
    g.state.divisions[0].path = [p(3)].into();
    g.step();
    assert_eq!(g.order(send(1, 8)), Err(Refusal::DivisionRetreating));
}

/// 군함은 함대 하나에만 들고, 비면 없어진다. 땅의 사단은 들지 못한다. 옮겨도 가던 길은 그대로다.
#[test]
fn a_ship_is_in_one_fleet_and_an_empty_one_is_gone() {
    let mut g = Game::new(&[2, 2, 6, 9]);
    assert_eq!(g.fleets(), [(1, vec![1, 2]), (2, vec![3]), (3, vec![4])]);
    g.order(send(2, 8)).unwrap();
    assert_eq!(g.order(assign(&[3, 1, 5, 99], Some(7))), Ok(()));
    assert_eq!(g.fleets(), [(1, vec![2]), (3, vec![4]), (7, vec![1, 3])]);
    assert_eq!(g.order(assign(&[2, 4], None)), Ok(()));
    assert_eq!(g.fleets(), [(7, vec![1, 3])]);
    g.wait(100);
    assert_eq!((g.at(1), g.at(3)), (2, 8));

    let before = g.fleets();
    assert_eq!(
        g.order(assign(&[5], Some(1))),
        Err(Refusal::NotYourDivision)
    );
    for number in [0, Fleet::MAX + 1] {
        let refused = g.order(assign(&[1], Some(number)));
        assert_eq!(refused, Err(Refusal::InvalidFormation));
    }
    assert_eq!(g.fleets(), before);
}

/// 새 군함은 나온 칸에 서 있는 함대에 든다. 지나가던 함대나, 함대 없이 선 군함과는 묶이지 않는다.
#[test]
fn a_new_ship_joins_the_fleet_that_stands_where_it_came_out() {
    let mut g = Game::new(&[2, 5, 9]);
    g.order(assign(&[3], None)).unwrap();
    g.order(send(2, 7)).unwrap();
    g.launch(20, 2);
    g.launch(21, 5);
    g.launch(22, 9);
    g.step();
    assert_eq!(g.at(2), 5, "it has not left yet");
    assert_eq!(g.fleets(), [(1, vec![1, 20]), (2, vec![2])]);
    // 뒤에 함대가 와서 서도 함대 없는 군함은 저절로 들지 않는다.
    g.order(send(1, 9)).unwrap();
    g.wait(100);
    assert_eq!(g.fleets(), [(1, vec![1, 20]), (2, vec![2])]);
}

/// 경유지에 막 닿은 함대는 서 있는 것이 아니다. 물러나는 함대도 그렇고, 다시 접속해서 봐도 같다.
#[test]
fn a_new_ship_does_not_join_a_fleet_that_is_leaving() {
    let mut g = Game::new(&[2]);
    g.order(send(1, 5)).unwrap();
    g.order(then(1, 9)).unwrap();
    let mut ticks = 0;
    let mut before = g.state.clone();
    while g.at(1) != 5 {
        before = g.state.clone();
        g.step();
        ticks += 1;
    }
    let mut g = Game::new(&[2]);
    g.order(send(1, 5)).unwrap();
    g.order(then(1, 9)).unwrap();
    g.wait(ticks - 1);
    assert_eq!(g.state, before);
    g.launch(20, 5);
    g.step();
    assert_eq!(g.at(1), 5);
    assert_eq!(g.fleets(), [(1, vec![1])]);

    let mut g = Game::new(&[2]);
    g.state.divisions[0].retreating = true;
    g.state.divisions[0].path = [p(3), p(4)].into();
    g.step();
    g.launch(20, 2);
    let mut back = Game::new(&[2]);
    (back.state, back.staff) = (g.state.clone(), g.staff.clone());
    back.restart();
    g.step();
    assert_eq!((g.at(1), g.fleets()), (2, vec![(1, vec![1])]));
    assert_eq!(back.fleets(), g.fleets());
}

/// 서버가 죽어 판이 되돌아가면, 다시 나온 군함은 같은 번호를 받는다. 그래도 새 군함이다.
#[test]
fn a_ship_that_comes_out_again_after_a_rewind_is_new() {
    let mut g = Game::new(&[2, 2]);
    let old = g.state.clone();
    g.launch(20, 2);
    g.step();
    assert_eq!(g.fleets(), [(1, vec![1, 2, 20])]);
    g.state = old;
    g.restart();
    assert_eq!(g.fleets(), [(1, vec![1, 2])]);
    g.launch(20, 2);
    g.step();
    assert_eq!(g.fleets(), [(1, vec![1, 2, 20])]);
}

#[test]
fn a_ship_that_is_lost_leaves_its_fleet() {
    let mut g = Game::new(&[2, 2, 6]);
    g.state.divisions.retain(|d| d.id.0 != 1 && d.id.0 != 3);
    g.step();
    assert_eq!(g.fleets(), [(1, vec![2])]);
}

/// 다시 접속해도 함대가 그대로다. 함대에서 뺀 군함은 빠진 채로 있고, 끊긴 사이에 나온 것만 새로 든다.
#[test]
fn fleets_outlast_a_restart() {
    let mut g = Game::new(&[2, 2, 2, 6]);
    g.order(assign(&[2], None)).unwrap();
    g.order(assign(&[4], Some(9))).unwrap();
    g.restart();
    assert_eq!(g.fleets(), [(1, vec![1, 3]), (9, vec![4])]);
    g.launch(30, 2);
    g.state.divisions.retain(|d| d.id.0 != 4);
    g.restart();
    assert_eq!(g.fleets(), [(1, vec![1, 3, 30])]);
}

/// 함대를 고치면 서버에 다시 맡긴다.
#[test]
fn a_change_of_the_fleets_is_kept_at_once() {
    let mut g = Game::new(&[2, 2]);
    let kept = g.staff.plans();
    g.order(assign(&[2], Some(4))).unwrap();
    assert_eq!(g.staff.plans().since(&kept), Change::Decisions);
    g.order(assign(&[2], Some(1))).unwrap();
    assert_eq!(g.staff.plans().since(&kept), Change::Nothing);
}

/// 군함이 아홉 무리보다 많이 흩어져 있으면 나머지는 함대 없이 시작한다.
#[test]
fn no_more_fleets_than_there_are_keys() {
    let mut world = grid(24, 1, 2, 0);
    without_products(&mut world);
    world.unit_types = vec![infantry(), warship()];
    for at in 1..23 {
        flood(&mut world, at, &[at - 1, at + 1]);
    }
    for at in (1..23).step_by(2) {
        add_division(&mut world, 0, at, None);
        world.initial_divisions.last_mut().unwrap().unit_type = SHIP;
    }
    let mut staff = Staff::new(Map::of(&world), us());
    let mut engine = Engine::new(world);
    let state = engine.initial_state(1);
    staff.observe(&View::build(engine.world(), &state, us()));
    let numbers = staff.fleets().iter().map(|fleet| fleet.number);
    assert_eq!(numbers.collect::<Vec<_>>(), (1..=9).collect::<Vec<_>>());
}
