//! 바닷길 지키기(operations.md §5.9): 나설 때와 돌아올 때, 가지 않을 때, 지쳐 쉴 때.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

mod common;

use sim::testkit::{add_division, flood, grid, infantry, warship, without_products};
use sim::{
    Command, DivisionId, Engine, FactionId, Loss, PRODUCT, ProvinceId, Send, SendId, State,
    UnitTypeId, World,
};
use staff::{Change, Map, Order, Plans, Refusal, Staff, WATCH_REACH, Waits, Watch};
use view::View;

const SHIP: UnitTypeId = UnitTypeId(1);
const TROOP: UnitTypeId = UnitTypeId(0);
/// 가로로 이어진 바다의 칸 수. 0번이 우리 항구이고 끝이 적의 항구다.
const WIDTH: usize = 40;
/// 적의 첫 사단 번호가 되게, 땅에 세워 두는 사단까지 센 우리 사단의 수는 판마다 다르다. 적은 이 번호부터 둔다.
const FOE: u32 = 100;

fn side(id: usize) -> FactionId {
    FactionId::from_index(id)
}

fn p(id: usize) -> ProvinceId {
    ProvinceId::from_index(id)
}

fn world(ships: &[usize]) -> World {
    let mut world = grid(WIDTH, 1, 2, 0);
    without_products(&mut world);
    world.unit_types = vec![infantry(), warship()];
    world.rules.vision_range = 2;
    let ends = [0, WIDTH - 1];
    for (at, province) in world.provinces.iter_mut().enumerate() {
        province.hub = u8::from(ends.contains(&at));
        province.factory = u8::from(ends.contains(&at));
    }
    world.initial_control.fill(None);
    for (at, faction) in ends.into_iter().zip([side(0), side(1)]) {
        world.initial_control[at] = Some(faction);
    }
    for at in 1..WIDTH - 1 {
        flood(&mut world, at, &[at - 1, at + 1]);
    }
    for &at in ships {
        add_division(&mut world, 0, at, None);
        world.initial_divisions.last_mut().unwrap().unit_type = SHIP;
    }
    // 땅에 선 사단이 있어야 판이 끝나지 않는다.
    add_division(&mut world, 0, 0, None);
    add_division(&mut world, 1, WIDTH - 1, None);
    world
}

struct Game {
    engine: Engine,
    state: State,
    map: Map,
    staff: Staff,
    /// 이 바다에서 보급을 잃은 것으로 보인다. 다음 뷰에만 싣는다.
    sunk: Vec<usize>,
    /// 이 길로 보급을 보내고 있는 것으로 보인다.
    sends: Vec<Vec<ProvinceId>>,
    /// 지금까지 서버에 낸 이동과 정지.
    marches: usize,
}

impl Game {
    fn new(ships: &[usize]) -> Self {
        Self::on(world(ships))
    }

    fn on(world: World) -> Self {
        let map = Map::of(&world);
        let mut engine = Engine::new(world);
        let mut state = engine.initial_state(1);
        state.provinces[0].stock = 400 * PRODUCT;
        let mut game = Self {
            engine,
            state,
            staff: Staff::new(map.clone(), side(0)),
            map,
            sunk: Vec::new(),
            sends: Vec::new(),
            marches: 0,
        };
        let view = game.view();
        game.staff.observe(&view);
        game
    }

    fn view(&mut self) -> View {
        let mut view = View::build(self.engine.world(), &self.state, side(0));
        let amount = 60 * PRODUCT;
        let sunk = self.sunk.drain(..).map(|at| Loss { at: p(at), amount });
        view.faction.sunk = sunk.collect();
        view.sends = (1..)
            .zip(&self.sends)
            .map(|(id, path)| Send {
                id: SendId(id),
                path: path.clone(),
                left: 100 * PRODUCT,
                moved: 0,
                lost: 0,
            })
            .collect();
        view
    }

    fn step(&mut self) {
        common::check_kept(&mut self.staff, &self.map, side(0));
        let orders = self.staff.commands();
        self.marches += orders.len();
        let command = |order| Command {
            faction: side(0),
            order,
        };
        let commands: Vec<_> = orders.into_iter().map(command).collect();
        let result = self.engine.step(&mut self.state, &commands);
        assert_eq!(result.rejections, []);
        let view = self.view();
        self.staff.observe(&view);
        common::check_kept(&mut self.staff, &self.map, side(0));
    }

    /// 규칙을 돌리지 않고 다음 틱의 뷰만 보인다.
    fn look(&mut self) {
        self.state.tick += 1;
        let view = self.view();
        self.staff.observe(&view);
        common::check_kept(&mut self.staff, &self.map, side(0));
    }

    fn wait(&mut self, ticks: usize) {
        for _ in 0..ticks {
            self.step();
        }
    }

    /// 그렇게 될 때까지 걸린 틱.
    fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) -> usize {
        for tick in 0..400 {
            if done(self) {
                return tick;
            }
            self.step();
        }
        panic!("{what}: not in 400 ticks");
    }

    fn watching(ships: &[usize]) -> Self {
        let mut g = Self::new(ships);
        let numbers: Vec<_> = g.staff.fleets().iter().map(|f| f.number).collect();
        for fleet in numbers {
            assert_eq!(g.order(Order::WatchFleet { fleet, on: true }), Ok(()));
        }
        g
    }

    fn order(&mut self, order: Order) -> Result<(), Refusal> {
        let answer = self.staff.order(&order);
        common::check_kept(&mut self.staff, &self.map, side(0));
        answer
    }

    fn at(&self, id: u32) -> usize {
        let division = self.state.divisions.iter().find(|d| d.id.0 == id);
        division.unwrap().location.index()
    }

    fn watch(&self, fleet: u32) -> Option<&Watch> {
        let fleet = self.staff.fleets().iter().find(|f| f.number == fleet);
        fleet.unwrap().watch.as_ref()
    }

    /// 나서 있는 바다.
    fn out(&self, fleet: u32) -> Option<usize> {
        Some(self.watch(fleet)?.out?.at.index())
    }

    fn outmatched(&self, fleet: u32) -> Vec<usize> {
        let watch = self.watch(fleet).unwrap();
        watch.outmatched.iter().map(|o| o.at.index()).collect()
    }

    /// 적의 사단이나 군함을 이 바다에 둔다.
    fn foe(&mut self, id: u32, unit_type: UnitTypeId, at: usize) {
        let own = self.state.divisions.iter().find(|d| d.unit_type == SHIP);
        let mut foe = own.unwrap().clone();
        let unit = &self.engine.world().unit_types[usize::from(unit_type.0)];
        (foe.strength, foe.org) = (unit.max_strength, unit.max_org);
        (foe.id, foe.faction, foe.unit_type) = (DivisionId(id), side(1), unit_type);
        (foe.location, foe.progress, foe.retreating) = (p(at), 0, false);
        foe.path.clear();
        let place = self.state.divisions.partition_point(|d| d.id.0 < id);
        self.state.divisions.insert(place, foe);
    }

    fn remove(&mut self, id: u32) {
        self.state.divisions.retain(|d| d.id.0 != id);
    }

    fn own(&mut self, id: u32) -> &mut sim::Division {
        let mut own = self.state.divisions.iter_mut();
        own.find(|d| d.id.0 == id).unwrap()
    }

    fn restart(&mut self) {
        let plans = self.staff.plans();
        let read = Plans::read(&self.map, side(0), &plans.write(&self.map, side(0))).unwrap();
        assert_eq!(read, plans);
        let view = self.view();
        self.staff = Staff::restart(self.map.clone(), side(0), &view, &[], Some(&read));
    }
}

/// 보급을 잃은 바다로 가서, 적이 없으면 여섯 틱을 보고 돌아온다. 열두 칸보다 먼 바다로는 가지 않는다.
#[test]
fn a_fleet_goes_where_supplies_were_lost_and_comes_back() {
    let reach = usize::try_from(WATCH_REACH).unwrap();
    let mut g = Game::watching(&[2, 2]);
    g.sunk = vec![2 + reach + 1];
    g.wait(3);
    assert_eq!((g.out(1), g.marches), (None, 0));

    g.sunk = vec![2 + reach];
    g.step();
    assert_eq!(g.out(1), Some(2 + reach));
    g.until("both are there", |g| {
        g.at(1) == 2 + reach && g.at(2) == 2 + reach
    });
    let stayed = g.until("turns home", |g| g.out(1).is_none());
    assert!((5..=8).contains(&stayed), "{stayed}");
    g.until("home", |g| g.at(1) == 2 && g.at(2) == 2);
    // 가는 데 한 번, 오는 데 한 번이다.
    assert_eq!(g.marches, 4);
    g.wait(50);
    assert_eq!(g.marches, 4);
}

/// 지키라고 하지 않은 함대는 아무 데도 가지 않는다.
#[test]
fn a_fleet_that_does_not_watch_stays() {
    let mut g = Game::new(&[2]);
    g.sunk = vec![5];
    g.foe(FOE, TROOP, 1);
    g.wait(10);
    assert_eq!(g.marches, 0);
}

/// 내 땅에서 바다 두 칸 안에 보이는 적의 사단에게 나서고, 움직이면 따라간다. 더 먼 것에는 나서지 않는다.
#[test]
fn a_fleet_meets_divisions_that_come_to_land() {
    let mut g = Game::watching(&[5]);
    g.foe(FOE, TROOP, 3);
    g.wait(3);
    assert_eq!(g.out(1), None);
    g.own(FOE).location = p(2);
    g.step();
    assert_eq!(g.out(1), Some(2));
    // 내 땅에서 멀어지면 더 따라가지 않는다.
    g.own(FOE).location = p(3);
    g.step();
    assert_eq!(g.out(1), Some(2));
    g.own(FOE).location = p(1);
    g.step();
    assert_eq!(g.out(1), Some(1));
    g.until("it is sunk", |g| {
        g.state.divisions.iter().all(|d| d.id.0 != FOE)
    });
    g.until("home", |g| g.at(1) == 5);
}

/// 적이 더 세면 가지 않고 그렇다고 적는다. 사흘 동안 한 번만 적고, 약해진 것이 보이면 간다.
#[test]
fn a_fleet_does_not_go_to_a_stronger_enemy() {
    let mut g = Game::watching(&[4, 4, 4]);
    for id in 0..4 {
        g.foe(FOE + id, SHIP, 6);
    }
    for _ in 0..30 {
        g.sunk = vec![6];
        g.step();
        assert_eq!((g.out(1), g.outmatched(1)), (None, vec![6]));
    }
    assert_eq!(g.marches, 0);
    g.remove(FOE);
    g.sunk = vec![6];
    g.step();
    assert_eq!((g.out(1), g.outmatched(1)), (Some(6), vec![]));
}

/// 가는 길에 적이 더 센 것이 보이면 돌아서고, 다시 보이지 않게 되어도 사흘 동안은 또 가지 않는다.
#[test]
fn a_fleet_turns_back_and_does_not_go_again_and_again() {
    let mut g = Game::watching(&[2]);
    for id in 0..3 {
        g.foe(FOE + id, SHIP, 12);
    }
    g.sunk = vec![12];
    g.step();
    assert_eq!(g.out(1), Some(12), "nothing is in sight yet");
    g.until("turns back", |g| g.out(1).is_none());
    assert_eq!(g.outmatched(1), [12]);
    g.until("home", |g| g.at(1) == 2);
    assert_eq!(g.marches, 2);
    for _ in 0..10 {
        g.sunk = vec![12];
        g.step();
    }
    assert_eq!((g.out(1), g.marches), (None, 2));
    // 배를 더 넣으면 다시 견준다.
    let mut ship = g.own(1).clone();
    (ship.id, ship.location) = (DivisionId(50), p(2));
    g.state.divisions.push(ship);
    g.sunk = vec![12];
    g.step();
    assert_eq!((g.out(1), g.outmatched(1)), (Some(12), vec![]));
}

/// 바다 하나에는 가장 가까운 함대 하나가 나선다. 나선 함대는 더 가까운 일이 생겨도 갈아타지 않고, 그 일은 다른 함대가 맡는다.
#[test]
fn one_fleet_goes_to_one_sea() {
    let mut g = Game::watching(&[4, 16]);
    g.sunk = vec![9];
    g.step();
    assert_eq!((g.out(1), g.out(2)), (Some(9), None));
    g.step();
    assert_eq!(g.out(2), None);
    g.sunk = vec![7];
    g.step();
    assert_eq!((g.out(1), g.out(2)), (Some(9), Some(7)));
}

/// 내 땅으로 오는 사단이 잃은 보급보다 먼저다. 더 멀어도 그렇다.
#[test]
fn a_landing_comes_before_lost_supplies() {
    let mut g = Game::watching(&[5]);
    g.foe(FOE, TROOP, 1);
    g.sunk = vec![8];
    g.step();
    assert_eq!(g.out(1), Some(1));
}

/// 보내고 있는 보급의 길에 적 군함이 보이면 잃기 전에 나선다. 길에 없는 군함은 두고 본다.
#[test]
fn a_fleet_clears_the_way_of_what_is_sent() {
    let mut g = Game::watching(&[2]);
    g.foe(FOE, SHIP, 4);
    g.wait(3);
    assert_eq!(g.out(1), None);
    let path: Vec<_> = (0..7).map(p).collect();
    g.sends = vec![path];
    g.step();
    assert_eq!(g.out(1), Some(4));
}

/// 지치면 함께 돌아가 쉬고, 항구의 앞바다라 되찾으면 저절로 다시 나선다. 항구가 없는 바다에서는 되찾지 못해 서 있는다.
#[test]
fn a_worn_fleet_goes_home_to_rest() {
    for (home, recovers) in [(1, true), (4, false)] {
        let mut g = Game::watching(&[home, home]);
        g.sunk = vec![9];
        g.step();
        g.until("on the way", |g| g.at(1) > home + 1);
        g.own(1).org = 100;
        g.own(2).org = 300;
        g.step();
        let watch = g.watch(1).unwrap();
        assert_eq!((watch.out, watch.resting.len()), (None, 2));
        g.until("home", |g| g.at(1) == home && g.at(2) == home);
        g.sunk = vec![9];
        g.step();
        assert_eq!(g.out(1), None, "still tired");
        for _ in 0..300 {
            g.sunk = vec![9];
            g.step();
            if g.out(1).is_some() {
                break;
            }
        }
        assert_eq!(g.out(1).is_some(), recovers);
        // 되찾은 배가 먼저 나선다. 덜 되찾은 배는 남는다.
        let ready = |g: &mut Game, id| g.own(id).org * 1000 / 600 >= 750;
        let rested = [1, 2].map(|id| (DivisionId(id), ready(&mut g, id)));
        let resting = &g.watch(1).unwrap().resting;
        assert!(rested.iter().all(|(id, ok)| *ok != resting.contains(id)));
    }
}

/// 별일 없이 돌아온 배도 덜 찼으면 쉰다. 다만 쉬어서 되찾는 바다일 때다. 아니면 쉬어도 차지 않으므로 다시 나선다.
#[test]
fn a_fleet_back_from_a_quiet_sea_rests_only_where_it_recovers() {
    for (home, rests) in [(1, true), (4, false)] {
        let mut g = Game::watching(&[home]);
        g.sunk = vec![9];
        g.until("there", |g| g.at(1) == 9);
        g.own(1).org = 300; // 불러들일 만큼 지치지는 않았고, 다 차지도 않았다
        g.until("turns home", |g| g.out(1).is_none());
        let resting = &g.watch(1).unwrap().resting;
        assert_eq!(resting.contains(&DivisionId(1)), rests, "{home}");
    }
}

/// 한 바다를 두고는 한 함대만 더 센 적이 있다고 알린다. 손실이 이어져도 이웃 함대가 같은 말을 되풀이하지 않는다.
#[test]
fn one_fleet_tells_of_a_stronger_enemy() {
    let mut g = Game::watching(&[8, 5]);
    for id in 0..3 {
        g.foe(FOE + id, SHIP, 10);
    }
    for _ in 0..5 {
        g.sunk = vec![10];
        g.step();
    }
    assert_eq!((g.outmatched(1), g.outmatched(2)), (vec![10], vec![]));
    assert_eq!((g.out(1), g.out(2)), (None, None));
}

/// 함대가 갈라져 있으면, 함께 싸울 배끼리만 더해 적과 견준다. 딴 데서 저마다 오면 하나씩 들어가 하나씩 진다. 제자리에 남은 배와 함께 이길
/// 만하면 도우러 간다.
#[test]
fn ships_that_come_apart_are_not_weighed_together() {
    // (두 배의 자리와 조직력, 적의 자리와 수와 조직력, 첫 배가 기다리는가, 알리는가). 제자리는 20이고 조직력은 600이 최대다.
    for (places, ours, foe_at, foes, org, waits, told) in [
        ([15, 15], 600, 19, 2, 400, false, false),
        ([15, 25], 600, 19, 2, 400, true, true),
        ([15, 20], 600, 19, 2, 400, false, false),
        ([15, 20], 600, 19, 3, 600, true, false),
        ([15, 25], 600, 19, 1, 600, false, false),
        // 한 배의 길만 막혔으면 다른 배는 돌아간다. 알릴 것은 아무도 돌아가지 못할 때다.
        ([15, 25], 600, 17, 2, 400, true, false),
        // 모두 지쳤을 때도 알린다. 하나라도 제자리에 있으면 알리지 않는다.
        ([15, 25], 100, 19, 2, 400, true, true),
        ([15, 20], 100, 19, 2, 400, true, false),
    ] {
        let mut world = world(&[20, 20]);
        world.rules.vision_range = 6;
        let mut g = Game::on(world);
        let on = true;
        g.order(Order::WatchFleet { fleet: 1, on }).unwrap();
        (g.own(1).location, g.own(2).location) = (p(places[0]), p(places[1]));
        (g.own(1).org, g.own(2).org) = (ours, ours);
        for id in 0..foes {
            g.foe(FOE + id, SHIP, foe_at);
            g.own(FOE + id).org = org;
        }
        g.step();
        let what = format!("{places:?} {ours} {foe_at} {foes}");
        assert_eq!(!g.outmatched(1).is_empty(), told, "{what}");
        g.step();
        let bound = g.own(1).path.back().copied();
        assert_eq!(bound, (!waits).then_some(p(20)), "{what}");
        for id in 0..foes {
            g.remove(FOE + id);
        }
        g.until("both are home", |g| g.at(1) == 20 && g.at(2) == 20);
    }
}

/// 쉬어야 하는 배는 제자리를 지키는 배가 있어도 적이 선 바다를 지나지 않는다. 밖에서 기다리다가, 길이 열리면 돌아간다.
#[test]
fn a_worn_ship_does_not_go_home_past_an_enemy() {
    // (조직력, 적의 자리와 수, 기다리는가). 최대 조직력은 600이다.
    for (org, foe_at, foes, waits) in [
        (0, 7, 1, true),
        (0, 4, 1, true),
        (0, 20, 1, false),
        (100, 7, 1, true),
        // 싸울 만하면 이길 적은 지나간다. 이기지 못할 적이면 기다린다.
        (400, 7, 1, false),
        (400, 7, 3, true),
    ] {
        let mut g = Game::watching(&[4, 4]);
        g.own(1).org = 100; // 지쳐서 쉬는 배로 만든다
        g.look();
        assert_eq!(g.watch(1).unwrap().resting, [DivisionId(1)]);
        (g.own(1).location, g.own(1).org) = (p(9), org);
        // 돌아가는 길에 적이 나타난다.
        g.step();
        g.step();
        assert_eq!(g.own(1).path.back(), Some(&p(4)));
        assert_eq!(g.at(1), 9);
        for id in 0..foes {
            g.foe(FOE + id, SHIP, foe_at);
            g.own(FOE + id).org = 300;
        }
        g.look();
        g.step();
        let bound = g.own(1).path.back().copied();
        let what = format!("{org} {foe_at} {foes}");
        assert_eq!(bound, (!waits).then_some(p(4)), "{what}");
        for id in 0..foes {
            g.remove(FOE + id);
        }
        g.until("it is home", |g| g.at(1) == 4);
    }
}

/// 조직력이 없는 적도 적이다. 물러나기 전에 한 번은 치므로, 똑같이 지친 배는 거기서 또 진다.
#[test]
fn a_worn_ship_does_not_pass_a_broken_enemy() {
    for foe_at in [7, 5] {
        let mut g = Game::watching(&[4]);
        g.own(1).org = 0;
        g.look();
        g.own(1).location = p(9);
        g.foe(FOE, SHIP, foe_at);
        g.own(FOE).org = 0;
        for _ in 0..60 {
            g.step();
            assert!(!g.own(1).retreating && g.at(1) > foe_at, "{foe_at}");
        }
        g.remove(FOE);
        g.until("it is home", |g| g.at(1) == 4);
    }
}

/// 곁에 성한 배가 있어 이길 적이면 성한 배는 지나가고, 싸우지 못할 배만 남는다.
#[test]
fn a_worn_ship_stays_behind_while_a_fit_one_goes_through() {
    let mut g = Game::watching(&[4, 4]);
    g.own(1).org = 100;
    g.look();
    g.own(1).location = p(9);
    g.own(2).location = p(9);
    g.foe(FOE, SHIP, 7);
    g.own(FOE).org = 200;
    g.look();
    g.step();
    assert_eq!(g.own(1).path.back(), None);
    assert_eq!(g.own(2).path.back(), Some(&p(4)));
    g.until("it is home", |g| g.at(2) == 4);
    g.remove(FOE);
    g.until("both are home", |g| g.at(1) == 4 && g.at(2) == 4);
}

/// 적이 제자리와 옆 바다를 오가면, 옆으로 비킬 때마다 돌아가 번번이 지지 않는다. 가까운 다른 항구 앞바다에서 쉬고, 거기로 갈 수
/// 없으면 비켜서 기다린다. 적이 떠나면 돌아간다.
#[test]
fn a_beaten_ship_does_not_go_home_while_the_enemy_sways_beside_it() {
    // 우리 항구는 왼쪽 끝이다. 적이 왼쪽 옆 바다를 오가면 항구로 갈 길이 막힌다.
    for (ships, beside) in [(1, 7), (1, 5), (2, 7), (2, 5)] {
        for every in [6, 12, 30] {
            let mut world = world(&[6, 6][..ships]);
            world.rules.vision_range = 1;
            let mut g = Game::on(world);
            let on = true;
            g.order(Order::WatchFleet { fleet: 1, on }).unwrap();
            for id in 0..2 {
                g.foe(FOE + id, SHIP, beside);
            }
            let ours: Vec<_> = (1..=u32::try_from(ships).unwrap()).collect();
            let mut losses = 0;
            for tick in 0..240 {
                if tick % every == 0 {
                    for id in 0..2 {
                        let at = [6, beside][tick / every % 2];
                        let foe = g.own(FOE + id);
                        (foe.org, foe.strength, foe.location) = (600, 10_000, p(at));
                    }
                }
                let before: Vec<_> = ours.iter().map(|&id| g.own(id).retreating).collect();
                g.step();
                let now = ours.iter().map(|&id| g.own(id).retreating);
                losses += now.zip(before).filter(|&(now, was)| now && !was).count();
            }
            assert!(
                losses <= 3 * ships + 1,
                "{ships} {beside} {every}: {losses}"
            );
            g.remove(FOE);
            g.remove(FOE + 1);
            g.until("all are home", |g| ours.iter().all(|&id| g.at(id) == 6));
        }
    }
}

/// 돌아갈 바다에 적이 보이면 가까운 다른 내 항구의 앞바다로 가서 쉬고, 다 나으면 돌아간다. 먼 항구로는 스스로 가지 않는다:
/// 플레이어가 보내면 거기서 쉰다. 군함은 실제 판처럼 옆 칸만 본다.
#[test]
fn a_worn_ship_kept_outside_rests_at_another_port() {
    for (home, near) in [(9, true), (24, false)] {
        let mut world = world(&[home, home]);
        world.rules.vision_range = 1;
        let mut g = Game::on(world);
        let on = true;
        g.order(Order::WatchFleet { fleet: 1, on }).unwrap();
        g.own(1).org = 100;
        g.look();
        g.own(1).location = p(home - 4);
        g.foe(FOE, SHIP, home - 3);
        g.look();
        if !near {
            g.wait(60);
            assert!((home - 9..home - 3).contains(&g.at(1)), "{}", g.at(1));
            let (division, destination) = (DivisionId(1), p(1));
            g.order(Order::Move {
                division,
                destination,
            })
            .unwrap();
        }
        g.until("it is there", |g| g.at(1) == 1);
        let before = g.own(1).org;
        g.wait(20);
        assert_eq!(g.at(1), 1);
        assert!(g.own(1).org > before);
        g.remove(FOE);
        g.until("it is home", |g| g.at(1) == home);
        assert!(g.own(1).org >= 450);
    }
}

/// 다른 항구에서 쉬고 돌아온 배가 나중에 또 지치면 새로 정한다. 제자리로 갈 수 있으면 전에 쉬던 항구로 가지 않는다.
#[test]
fn a_ship_that_tires_again_forgets_where_it_rested() {
    let mut world = world(&[9, 9]);
    world.rules.vision_range = 1;
    let mut g = Game::on(world);
    let on = true;
    g.order(Order::WatchFleet { fleet: 1, on }).unwrap();
    g.own(1).org = 100;
    g.look();
    g.own(1).location = p(5);
    g.foe(FOE, SHIP, 6);
    g.look();
    g.until("it is there", |g| g.at(1) == 1);
    g.remove(FOE);
    g.until("it is home", |g| g.at(1) == 9);
    g.own(1).org = 100;
    g.own(1).location = p(12);
    g.look();
    g.step();
    assert_eq!(g.own(1).path.back(), Some(&p(9)));
}

/// 지친 배는 제자리의 옆 바다에 적이 보여도 돌아가지 않는다. 돌아가면 곧 또 진다. 성한 함대도 모두 밖에 있으면, 이기지 못할 적이 그
/// 둘레를 떠날 때까지 기다린다. 이길 적이면 돌아간다.
#[test]
fn a_fleet_does_not_go_home_beside_an_enemy() {
    // (조직력, 적의 수, 기다리는가). 적은 제자리에 있다가 옆으로 비키거나, 처음부터 옆에 있다.
    for (org, foes, waits) in [(100, 1, true), (500, 2, true), (500, 1, false)] {
        for first in [20, 19] {
            let mut world = world(&[20]);
            world.rules.vision_range = 4;
            let mut g = Game::on(world);
            let on = true;
            g.order(Order::WatchFleet { fleet: 1, on }).unwrap();
            (g.own(1).org, g.own(1).location) = (org, p(23));
            for id in 0..foes {
                g.foe(FOE + id, SHIP, first);
                g.own(FOE + id).org = 300;
            }
            g.look();
            g.look();
            for id in 0..foes {
                g.own(FOE + id).location = p(19);
            }
            g.look();
            g.step();
            g.step();
            let bound = g.own(1).path.back().copied();
            let what = format!("{org} {foes} {first}");
            assert_eq!(bound, (!waits).then_some(p(20)), "{what}");
            for id in 0..foes {
                g.remove(FOE + id);
            }
            g.until("it is home", |g| g.at(1) == 20);
        }
    }
}

/// 옆 칸만 보는 함대의 판. 함대에는 지키기가 걸려 있다.
fn short_sighted(mut world: World) -> Game {
    world.rules.vision_range = 1;
    let mut g = Game::on(world);
    let on = true;
    g.order(Order::WatchFleet { fleet: 1, on }).unwrap();
    g
}

/// 배가 이만큼의 틱 동안 지나간 칸. 그동안 한 번도 지지 않는다.
fn places(g: &mut Game, ship: u32, ticks: usize) -> Vec<usize> {
    let mut places = vec![g.at(ship)];
    for _ in 0..ticks {
        g.step();
        assert!(!g.own(ship).retreating, "{places:?}");
        if places.last() != Some(&g.at(ship)) {
            places.push(g.at(ship));
        }
    }
    places
}

/// 쉴 항구가 없으면, 적이 옆 바다에 있는 배는 비켜 선다. 비켜서 적이 보이지 않게 되어도 하루 동안은 다시 다가가 서성이지 않는다.
#[test]
fn a_worn_ship_with_no_port_near_steps_aside_and_stays() {
    // 배들의 (조직력, 자리)와 적의 자리. 둘째 줄은 함대를 합치면 적보다 세지만 같이 가지 못하는 때, 셋째 줄은 성한 배가 제자리에
    // 남아 있는 때다.
    for (ships, foe, trail) in [
        (&[(100, 24)][..], 23, &[24, 25][..]),
        (&[(140, 23), (400, 23)], 20, &[23, 22, 21, 22]),
        (&[(100, 14), (600, 20)], 16, &[14, 15, 14]),
    ] {
        let mut g = short_sighted(world(&[20, 20][..ships.len()]));
        g.own(1).org = 100;
        if ships[ships.len() - 1].0 < 450 {
            g.own(ships.len().try_into().unwrap()).org = 100;
        }
        g.look();
        for (id, &(org, at)) in (1..).zip(ships) {
            (g.own(id).org, g.own(id).location) = (org, p(at));
            g.own(id).path.clear();
        }
        g.foe(FOE, SHIP, foe);
        g.own(FOE).org = 500;
        g.look();
        let went = places(&mut g, 1, 20);
        assert!(
            went.starts_with(trail) && went.len() <= trail.len() + 1,
            "{went:?}"
        );
        assert!(!places(&mut g, 1, 100).contains(&foe));
    }
}

/// 다른 항구로 쉬러 가다가 그 앞에 적이 보이면 그리로 들어가지 않고, 그 앞에서 서성이지도 않는다. 다른 배가 그동안 나서도 그렇다.
#[test]
fn a_worn_ship_on_its_way_to_another_port_minds_what_comes() {
    for out in [false, true] {
        let mut g = short_sighted(world(&[9, 9]));
        (g.own(1).org, g.own(1).location) = (100, p(7));
        g.foe(FOE, SHIP, 8);
        g.own(FOE).org = 10;
        g.look();
        if out {
            g.sunk = vec![14];
        } else {
            g.remove(2);
        }
        g.until("it is on its way", |g| g.at(1) == 5);
        if out {
            assert_eq!(g.out(1), Some(14));
        }
        g.foe(FOE + 1, SHIP, 2);
        let went = places(&mut g, 1, 20);
        assert!(went.len() <= 4 && !went.contains(&2), "{went:?}");
        assert!(!places(&mut g, 1, 100).contains(&2)); // 하루가 지나 다시 살피러 가도 그렇다
    }
}

/// 항구 0의 앞바다 1에서 바다가 둘로 갈라진다: 2 쪽과, 다른 항구(12)의 앞바다 11로 이어지는 10.
fn forked(ships: &[usize], other: bool) -> World {
    let mut world = world(ships);
    flood(&mut world, 1, &[0, 2, 10]);
    flood(&mut world, 10, &[1, 9, 11]);
    if other {
        let land = world.provinces[0].terrain;
        world.provinces[12].terrain = land;
        world.provinces[12].hub = 1;
        world.initial_control[12] = Some(side(0));
    }
    world
}

/// 다른 항구로 쉬러 갔거나 가는 배도, 플레이어가 제자리로 부르면 돌아온다.
#[test]
fn a_ship_sent_to_rest_elsewhere_comes_when_called() {
    for there in [false, true] {
        let mut g = short_sighted(world(&[9]));
        (g.own(1).org, g.own(1).location) = (100, p(7));
        g.foe(FOE, SHIP, 8);
        g.look();
        g.until("it is on its way", |g| g.at(1) == if there { 1 } else { 5 });
        g.remove(FOE);
        g.wait(if there { 25 } else { 1 }); // 본 적을 잊을 만큼. 가는 중이면 길이 비어 보인다
        let (division, destination) = (DivisionId(1), p(9));
        g.own(1).org = 100;
        g.order(Order::Move {
            division,
            destination,
        })
        .unwrap();
        g.wait(3);
        if there {
            assert_eq!(g.own(1).path.back(), Some(&p(9)));
        }
        g.until("it is home", |g| g.at(1) == 9);
    }
}

/// 항구에서 쉬는 배를 적이 선 제자리로 부르면, 가지 않고 그 항구에 남는다. 또 다른 항구로 떠나지 않는다.
#[test]
fn a_resting_ship_called_to_a_held_home_stays_where_it_rests() {
    let mut g = short_sighted(forked(&[5], true));
    (g.own(1).org, g.own(1).location) = (100, p(4));
    g.foe(FOE, SHIP, 5);
    g.look();
    g.until("it is off the port", |g| g.at(1) == 1);
    assert!(g.own(1).path.is_empty());
    let (division, destination) = (DivisionId(1), p(5));
    g.order(Order::Move {
        division,
        destination,
    })
    .unwrap();
    assert_eq!(places(&mut g, 1, 10), [1]);
}

/// 쉬는 배가 있는 동안 보이는 적은 틱마다 다시 적지만, 그것만으로 계획을 곧바로 맡기지는 않는다.
#[test]
fn an_enemy_in_sight_is_no_new_decision() {
    let mut g = short_sighted(world(&[1]));
    g.own(1).org = 0;
    g.foe(FOE, SHIP, 2);
    g.wait(3);
    let kept = g.staff.plans();
    g.wait(1);
    assert_eq!(g.staff.plans().since(&kept), Change::Ground);
}

/// 다른 항구로 쉬러 가던 배는, 제자리의 적이 보이지 않는 데로 비켰다고 도중에 돌아서지 않는다. 쉬고 나서 돌아간다.
#[test]
fn a_worn_ship_on_its_way_to_another_port_does_not_turn_back() {
    let mut g = short_sighted(world(&[6]));
    (g.own(1).org, g.own(1).location) = (100, p(5));
    g.foe(FOE, SHIP, 6);
    g.look();
    g.step();
    assert_eq!(g.own(1).path.back(), Some(&p(1)));
    g.own(FOE).location = p(8);
    assert_eq!(places(&mut g, 1, 24), [5, 4, 3, 2, 1]);
}

/// 함대를 통째로 옮기다가 한 척이 져서 다른 항구로 쉬러 가도, 닿은 배들은 그것을 기다리지 않고 지킨다.
#[test]
fn a_fleet_that_is_there_does_not_wait_for_one_that_rests_elsewhere() {
    let mut g = short_sighted(world(&[24, 24]));
    let (fleet, destination) = (1, p(18));
    g.order(Order::MoveFleet { fleet, destination }).unwrap();
    g.step();
    g.step();
    // 2호가 아직 가는 동안 1호가 져서 길을 잃고 멀리 밀려나 있다.
    (g.own(1).org, g.own(1).location) = (0, p(12));
    g.own(1).path.clear();
    g.foe(FOE, SHIP, 13);
    g.look();
    g.until("the other is there", |g| g.at(2) == 18);
    assert!(g.own(1).path.back() == Some(&p(1)) && g.at(1) > 1);
    g.step();
    g.sunk = vec![24];
    g.step();
    assert_eq!(g.out(1), Some(24));
}

/// 항구 앞바다에서 쉬는 배는, 옆 바다에 적이 와도 더 안전한 항구가 없으면 남아서 쉰다. 있으면 그리로 옮기되, 곁의 성한 배들이 그 적보다
/// 세면 역시 남는다.
#[test]
fn a_ship_that_rests_off_a_port_leaves_only_for_a_better_one() {
    // 항구 0의 앞바다 1에서 바다가 둘로 갈라진다: 적이 있는 2와, 다른 항구(12)의 앞바다 11로 이어지는 10.
    for (ships, other, stays) in [(1, false, true), (1, true, false), (4, true, true)] {
        let world = forked(&[1, 1, 1, 1][..ships], other);
        let mut g = short_sighted(world);
        g.own(1).org = 0;
        g.foe(FOE, SHIP, 2);
        g.look();
        let went = places(&mut g, 1, 40);
        let trail: &[usize] = if stays { &[1] } else { &[1, 10, 11] };
        assert_eq!(went, trail, "{ships} {other}");
        assert!(g.own(1).org > 0);
    }
}

/// 옆 칸만 보는 배는 밀려나면 적을 보지 못하지만, 그렇다고 적이 눌러앉은 제자리로 도로 들어가지 않는다. 혼자일 때도, 다른 배가
/// 제자리에 남아 있을 때도 그렇다.
#[test]
fn a_beaten_ship_does_not_forget_the_enemy_at_home() {
    for ships in [&[4][..], &[4, 4]] {
        let mut world = world(ships);
        world.rules.vision_range = 1;
        let mut g = Game::on(world);
        let on = true;
        g.order(Order::WatchFleet { fleet: 1, on }).unwrap();
        g.own(1).org = 0;
        g.own(1).location = p(8); // 세 칸 넘게 밀려나 적이 보이지 않는다
        for id in 0..2 {
            g.foe(FOE + id, SHIP, 4);
        }
        // 앞의 싸움이 끝나도 적은 거기 눌러앉아 있다.
        for _ in 0..200 {
            for id in 0..2 {
                g.own(FOE + id).org = 600;
            }
            g.step();
            assert!(!g.own(1).retreating, "{ships:?} {}", g.at(1));
            assert!(g.at(1) > 4);
        }
    }
}

/// 제자리가 비어 보여도, 그 너머의 바다가 보이지 않으면 적은 거기로 비켰을 수 있다. 하루 동안은 돌아가지 않는다. 너머까지 보이면 바로 돌아간다.
#[test]
fn an_empty_sea_is_not_safe_until_the_seas_beside_it_are_seen() {
    for hidden in [true, false] {
        let mut world = world(&[10, 30]);
        world.rules.vision_range = 1;
        let mut g = Game::on(world);
        let on = true;
        g.order(Order::WatchFleet { fleet: 1, on }).unwrap();
        g.own(1).org = 0;
        g.own(1).location = p(11);
        g.foe(FOE, SHIP, 10);
        g.look();
        g.look();
        g.own(FOE).location = p(9); // 11에서는 9가 보이지 않는다
        if !hidden {
            g.remove(FOE);
            g.own(2).location = p(9);
        }
        g.look();
        g.step();
        let goes = (0..20).any(|_| {
            g.step();
            g.at(1) == 10
        });
        assert_eq!(goes, !hidden);
        assert!(!g.own(1).retreating);
        g.state.divisions.retain(|d| d.id.0 != FOE);
        g.until("it is home", |g| g.at(1) == 10);
    }
}

/// 돌아가는 길에 내 항구 앞바다를 지나도 거기 머물지 않는다. 거기 선 배에게 적이 와 있으면 쉴 수 없으므로 돌아간다.
#[test]
fn a_worn_ship_rests_only_where_it_stands_in_peace() {
    for foe in [false, true] {
        let mut g = Game::watching(&[6]);
        g.own(1).location = p(1);
        g.own(1).org = 100;
        if foe {
            g.foe(FOE, SHIP, 1);
            g.look();
        } else {
            // 항구가 없을 때 길을 떠났고, 그 바다를 벗어나기 전에 항구가 선다.
            g.state.provinces[0].hub = 0;
            g.step();
            g.step();
            assert_eq!((g.at(1), g.own(1).path.back()), (1, Some(&p(6))));
            g.state.provinces[0].hub = 1;
            g.look();
        }
        g.step();
        assert_eq!(g.own(1).path.back(), Some(&p(6)), "{foe}");
    }
}

/// 나서 있는 성한 배는 함께 돌아가지 않으므로, 지친 배의 힘에 보태어 세지 않는다.
#[test]
fn a_ship_that_goes_home_alone_does_not_count_on_the_one_that_stays_out() {
    let mut g = Game::watching(&[3, 3]);
    g.sunk = vec![9];
    g.until("there", |g| g.at(1) == 9 && g.at(2) == 9);
    // 하나는 쉬어야 하지만 싸울 만은 하고, 하나는 성하다. 셋째 칸 앞에 하나보다 세고 둘보다 약한 적이 선다.
    g.own(1).org = 100;
    g.look();
    assert_eq!(g.watch(1).unwrap().resting, [DivisionId(1)]);
    g.own(1).org = 300;
    g.foe(FOE, SHIP, 7);
    g.own(FOE).org = 400;
    g.look();
    g.sunk = vec![9];
    g.look();
    assert_eq!(g.out(1), Some(9));
    g.step();
    assert_eq!(g.own(1).path.back(), None);
}

/// 플레이어가 보낸 길이면 지친 배도 적을 지나 간다.
#[test]
fn a_worn_ship_goes_where_the_player_sends_it() {
    let mut g = Game::watching(&[9]);
    g.own(1).org = 100;
    g.foe(FOE, SHIP, 7);
    g.look();
    let destination = p(4);
    let fleet = 1;
    g.order(Order::MoveFleet { fleet, destination }).unwrap();
    g.step();
    g.look();
    g.step();
    assert_eq!(g.own(1).path.back(), Some(&p(4)));
}

/// 조직력 없이 나온 새 군함은 제자리에서 쉬고, 나가 있는 함대를 불러들이지 않는다.
#[test]
fn a_new_ship_rests_and_joins_the_watch() {
    let mut g = Game::watching(&[1]);
    g.sunk = vec![9];
    g.wait(4);
    assert!(g.at(1) > 1);
    let mut ship = g.own(1).clone();
    (ship.id, ship.location, ship.org) = (DivisionId(50), p(1), 0);
    ship.path.clear();
    g.state.divisions.push(ship);
    g.own(1).org = 300;
    g.step();
    let fleet = &g.staff.fleets()[0];
    assert_eq!(fleet.ships, [DivisionId(1), DivisionId(50)]);
    assert_eq!(g.out(1), Some(9));
    assert_eq!(g.watch(1).unwrap().resting, [DivisionId(50)]);
    g.wait(5);
    assert_eq!(g.at(50), 1);
}

/// 함대를 우클릭하면 제자리가 옮겨지고, `X`는 지키기도 그만둔다. 군함 하나를 따로 보내면 다녀와서 다시 함께 있는다.
#[test]
fn orders_to_a_watching_fleet() {
    let mut g = Game::watching(&[4, 4]);
    g.sunk = vec![9];
    g.wait(3);
    assert_eq!(g.out(1), Some(9));
    let destination = p(6);
    g.order(Order::MoveFleet {
        fleet: 1,
        destination,
    })
    .unwrap();
    assert_eq!(g.watch(1).unwrap().home, p(6));
    assert_eq!(g.out(1), None);

    let mut g = Game::watching(&[4, 4]);
    g.order(Order::Move {
        division: DivisionId(1),
        destination: p(8),
    })
    .unwrap();
    g.until("it goes there", |g| g.at(1) == 8);
    assert_eq!(g.at(2), 4);
    g.until("and comes back", |g| g.at(1) == 4);

    // 함대가 전에 나섰던 바다로 보내도 도중에 돌려세우지 않는다.
    g.sunk = vec![8];
    g.until("it is over", |g| g.at(1) == 8);
    g.until("it is home", |g| g.at(1) == 4 && g.at(2) == 4);
    g.order(Order::Move {
        division: DivisionId(1),
        destination: p(8),
    })
    .unwrap();
    g.until("it goes there again", |g| g.at(1) == 8);
    g.until("and comes back again", |g| g.at(1) == 4);

    g.sunk = vec![9];
    g.wait(3);
    g.order(Order::RecallFleet { fleet: 1 }).unwrap();
    assert_eq!(g.watch(1), None);
    let stopped = (g.at(1), g.at(2));
    g.wait(60);
    assert_eq!((g.at(1), g.at(2)), stopped);

    let on = true;
    g.order(Order::WatchFleet { fleet: 1, on }).unwrap();
    assert_eq!(g.watch(1).unwrap().home.index(), stopped.0);
    let division = DivisionId(2);
    g.order(Order::Recall { division }).unwrap();
    assert_eq!(g.watch(1), None);
    assert_eq!(
        g.order(Order::WatchFleet { fleet: 7, on }),
        Err(Refusal::NotYourDivision)
    );
}

/// 제자리에 더 센 적이 와 있으면 하나씩 돌아가 맞지 않는다.
#[test]
fn ships_do_not_go_home_one_by_one_to_a_stronger_enemy() {
    let mut g = Game::watching(&[4]);
    g.sunk = vec![9];
    g.until("there", |g| g.at(1) == 9);
    for id in 0..3 {
        g.foe(FOE + id, SHIP, 4);
    }
    g.wait(80);
    assert!(g.at(1) > 4, "{}", g.at(1));
    assert_eq!(g.outmatched(1), [4]);
    for id in 0..3 {
        g.remove(FOE + id);
    }
    g.until("home at last", |g| g.at(1) == 4);
}

/// 다시 접속해도 하던 일을 그대로 잇는다.
#[test]
fn a_watch_outlasts_a_restart() {
    let mut g = Game::watching(&[2, 2]);
    g.sunk = vec![10];
    g.wait(5);
    let (watch, marches) = (g.watch(1).cloned(), g.marches);
    g.restart();
    assert_eq!(g.watch(1).cloned(), watch);
    g.until("there", |g| g.at(1) == 10);
    assert_eq!(g.marches, marches);
    g.restart();
    g.until("home", |g| g.at(1) == 2 && g.at(2) == 2);
    assert_eq!(g.marches, 4);
}

/// 적의 군함과 사단이 마구 다니고 보급을 여기저기서 잃어도, 함대는 제자리에서 열두 칸 안에만 있고 틱마다 다시 명령받지 않는다. 조용해지면
/// 제자리로 돌아가 선다.
#[test]
fn a_fleet_is_not_drawn_away_and_does_not_wander() {
    let mut out = 0;
    for seed in 1..=40 {
        let mut rng = sim::SplitMix64::new(seed);
        let mut roll =
            |n: usize| usize::try_from(rng.next_u64() % u64::try_from(n).unwrap()).unwrap();
        let (one, other) = (1 + roll(8), 12 + roll(10));
        let mut g = Game::watching(&[one, one, other]);
        let homes: Vec<_> = g.staff.fleets().iter().map(|f| f.ships.clone()).collect();
        let home = |id: u32| if id == 3 { other } else { one };
        let mut turns = 0;
        for id in 0..4 {
            g.foe(FOE + id, if id < 2 { SHIP } else { TROOP }, 1 + roll(37));
        }
        for _ in 0..300 {
            let id = FOE + u32::try_from(roll(4)).unwrap();
            let alive = g.state.divisions.iter().any(|d| d.id.0 == id);
            if alive && roll(4) == 0 && !g.own(id).retreating {
                let at = g.at(id);
                let to = if roll(2) == 0 { at - 1 } else { at + 1 };
                g.own(id).location = p(to.clamp(1, WIDTH - 2));
            }
            if roll(8) == 0 {
                g.sunk = vec![1 + roll(37)];
            }
            let before = [g.out(1), if homes.len() > 1 { g.out(2) } else { None }];
            g.step();
            if g.staff.fleets().len() < homes.len() {
                break; // 함대 하나를 다 잃었다
            }
            let after = [g.out(1), if homes.len() > 1 { g.out(2) } else { None }];
            turns += usize::from(before != after);
            out += usize::from(after.iter().any(Option::is_some));
            for d in g.state.divisions.iter().filter(|d| d.id.0 <= 3) {
                if d.unit_type == SHIP && !d.retreating {
                    let far = d.location.index().abs_diff(home(d.id.0));
                    assert!(far <= 13, "seed {seed}: {} is {far} away", d.id.0);
                }
            }
        }
        // 갈 곳이 바뀔 때만 명령한다. 싸움에서 물러난 배를 다시 부르는 몫을 더 둔다.
        assert!(g.marches <= 3 * turns + 40, "{} {turns}", g.marches);
        for id in 0..4 {
            g.remove(FOE + id);
        }
        g.wait(200);
        for d in g.state.divisions.iter().filter(|d| d.id.0 <= 3) {
            let still = d.location.index() == home(d.id.0) && d.path.is_empty();
            assert!(d.unit_type != SHIP || still, "seed {seed}: {}", d.id.0);
        }
    }
    assert!(out > 1000, "{out}");
}

/// 가는 길에 더 센 적이 버티고 있으면 그 너머로도 가지 않는다. 처음부터 보이면 나서지 않고, 가다가 보이면 돌아선다.
#[test]
fn a_fleet_does_not_pass_a_stronger_enemy() {
    for (foe, starts) in [(4, false), (8, true)] {
        let mut g = Game::watching(&[2]);
        for id in 0..3 {
            g.foe(FOE + id, SHIP, foe);
        }
        g.sunk = vec![12];
        g.step();
        assert_eq!(g.out(1).is_some(), starts);
        g.until("it is given up", |g| g.out(1).is_none());
        let outmatched = &g.watch(1).unwrap().outmatched;
        let outmatched = outmatched.iter().map(|o| (o.at, o.by));
        assert_eq!(outmatched.collect::<Vec<_>>(), [(p(12), p(foe))]);
        assert!(g.at(1) < foe);
        g.until("home", |g| g.at(1) == 2);
        let marches = g.marches;
        for _ in 0..40 {
            g.sunk = vec![12];
            g.step();
        }
        assert_eq!((g.at(1), g.marches), (2, marches));
    }
}

/// 한 함대가 더 센 적을 보고 돌아선 바다로, 그보다 약한 다른 함대가 차례로 가지 않는다. 더 센 함대는 간다.
#[test]
fn what_one_fleet_saw_the_others_know() {
    for (others, goes) in [(1, false), (4, true)] {
        let mut ships = vec![2];
        ships.resize(1 + others, 20);
        let mut g = Game::watching(&ships);
        for id in 0..3 {
            g.foe(FOE + id, SHIP, 10);
        }
        // 10은 함대 1에게 더 가깝다.
        g.sunk = vec![10];
        g.step();
        assert_eq!((g.out(1), g.out(2)), (Some(10), None));
        g.until("it turns back", |g| g.out(1).is_none());
        g.until("home", |g| g.at(1) == 2);
        g.sunk = vec![10];
        g.step();
        assert_eq!(g.out(2).is_some(), goes);
        assert_eq!(g.out(1), None);
    }
}

/// 제자리의 주인이 나가 있는 동안 거기 온 적의 사단은 이웃 함대가 맡는다. 주인이 있으면 주인이 맡는다.
#[test]
fn a_neighbour_stands_in_for_a_fleet_that_is_out() {
    for away in [true, false] {
        let mut g = Game::watching(&[2, 5]);
        if away {
            g.sunk = vec![2 + 12];
            g.order(Order::WatchFleet {
                fleet: 2,
                on: false,
            })
            .unwrap();
            g.step();
            g.order(Order::WatchFleet { fleet: 2, on: true }).unwrap();
            assert_eq!(g.out(1), Some(14));
            g.wait(12);
        }
        g.foe(FOE, TROOP, 2);
        g.step();
        assert_eq!(g.out(2), away.then_some(2));
        assert_eq!(g.out(1), away.then_some(14));
    }
}

/// 두 함대가 막으러 간 사단들이 한 바다로 모여도 함대까지 모이지는 않는다.
#[test]
fn two_fleets_do_not_follow_into_one_sea() {
    let mut g = Game::watching(&[4, 7]);
    g.foe(FOE, TROOP, 1);
    g.foe(FOE + 1, TROOP, 2);
    g.step();
    let mut out = [g.out(1), g.out(2)];
    out.sort_unstable();
    assert_eq!(out, [Some(1), Some(2)]);
    g.own(FOE + 1).location = p(1);
    g.step();
    let mut out = [g.out(1), g.out(2)];
    out.sort_unstable();
    assert_eq!(out, [Some(1), Some(2)]);
}

/// 플레이어가 더 센 적이 보이는 바다로 보냈으면 간다. 가는 동안 다른 일에 나서지도 않는다.
#[test]
fn an_order_is_carried_out_before_the_watch_goes_on() {
    let mut g = Game::watching(&[3]);
    for id in 0..3 {
        g.foe(FOE + id, SHIP, 5);
    }
    g.wait(2);
    let destination = p(5);
    g.order(Order::MoveFleet {
        fleet: 1,
        destination,
    })
    .unwrap();
    g.sunk = vec![2];
    for _ in 0..200 {
        g.step();
        assert_eq!(g.out(1), None);
        if g.at(1) == 5 {
            return;
        }
    }
    panic!("it never got there");
}

/// 돌아오라는 명령을 서버가 받지 못했어도, 나섰던 바다로 계속 가지 않는다.
#[test]
fn a_lost_order_to_return_is_given_again() {
    let mut g = Game::watching(&[2]);
    g.foe(FOE, TROOP, 1);
    g.own(1).location = p(3);
    g.step();
    assert_eq!(g.out(1), Some(1));
    g.step();
    let path = g.own(1).path.clone();
    assert_eq!(path.back(), Some(&p(1)));
    g.remove(FOE);
    let mut g2 = g;
    g2.own(1).org = 100;
    g2.step();
    assert_eq!(g2.out(1), None);
    // 돌아오라는 명령이 닿지 않았고, 다시 접속했다.
    g2.own(1).path = path;
    g2.restart();
    g2.step();
    g2.step();
    assert_eq!(g2.own(1).path.back().copied().unwrap_or(p(2)), p(2));
}

/// 다른 함대가 본 적이 내 길에 없으면 상관하지 않는다. 내 길에 있으면 그 너머의 어느 바다로도 가지 않는다.
#[test]
fn what_was_seen_counts_only_on_the_way() {
    let mut g = Game::watching(&[2, 20]);
    for id in 0..3 {
        g.foe(FOE + id, SHIP, 7);
    }
    let fleet = 2;
    g.order(Order::WatchFleet { fleet, on: false }).unwrap();
    g.sunk = vec![10];
    g.step();
    assert_eq!(g.out(1), Some(10));
    g.until("it turns back", |g| g.out(1).is_none());
    g.until("home", |g| g.at(1) == 2);
    // 이미 든 배를 다시 넣어도 함대가 세진 것이 아니다.
    let (ships, fleet) = (vec![DivisionId(1)], Some(1));
    g.order(Order::AssignShips { ships, fleet }).unwrap();
    assert_eq!(g.outmatched(1), [10]);
    let fleet = 2;
    g.order(Order::WatchFleet { fleet, on: true }).unwrap();
    g.sunk = vec![10];
    g.step();
    assert_eq!(g.out(2), Some(10));
    g.sunk = vec![9];
    g.wait(3);
    assert_eq!((g.out(1), g.at(1)), (None, 2));
}

/// `Shift`로 이은 길도 다 갈 때까지 끼어들지 않는다. 전에 나섰던 바다로 한 척을 이어 보내도 돌려세우지 않는다.
#[test]
fn queued_orders_are_carried_out_to_the_end() {
    let mut g = Game::watching(&[3]);
    let fleet = 1;
    let destination = p(5);
    g.order(Order::MoveFleet { fleet, destination }).unwrap();
    let destination = p(9);
    g.order(Order::MoveFleetNext { fleet, destination })
        .unwrap();
    for _ in 0..200 {
        g.sunk = vec![4];
        g.step();
        if g.at(1) == 9 {
            break;
        }
        assert_eq!(g.out(1), None);
    }
    assert_eq!(g.at(1), 9);

    let mut g = Game::watching(&[4, 4]);
    g.sunk = vec![8];
    g.until("it is there", |g| g.at(1) == 8);
    g.until("it is home", |g| g.at(1) == 4 && g.at(2) == 4);
    let division = DivisionId(1);
    let destination = p(8);
    g.order(Order::MoveNext {
        division,
        destination,
    })
    .unwrap();
    g.until("it goes there", |g| g.at(1) == 8);
}

// ---- 쫓기 ----

impl Game {
    fn chase(&mut self, ships: &[u32], prey: &[u32], at: usize) -> Result<(), Refusal> {
        let ids = |ids: &[u32]| ids.iter().copied().map(DivisionId).collect();
        let (ships, prey) = (ids(ships), ids(prey));
        self.order(Order::Chase {
            ships,
            prey,
            at: p(at),
        })
    }

    /// 쫓고 있는 바다.
    fn chasing(&self) -> Vec<usize> {
        let chases = self.staff.chases().iter();
        chases.map(|chase| chase.at.index()).collect()
    }

    fn waits(&self) -> Option<Waits> {
        self.staff.chases().first()?.waits
    }

    /// 적의 군함이 바로 거기로 옮겨 간다.
    fn slip(&mut self, id: u32, to: usize) {
        self.own(id).location = p(to);
    }
}

/// 쫓기는 배가 칸을 옮긴 것이 보일 때만 이동을 새로 낸다. 보이지 않게 되면 마지막으로 본 바다까지 가서 선다.
#[test]
fn a_chase_follows_what_is_seen_and_stops_where_it_was_seen_last() {
    let mut g = Game::new(&[5]);
    g.foe(FOE, SHIP, 7);
    assert_eq!(g.chase(&[1], &[FOE], 7), Ok(()));
    g.wait(2);
    assert_eq!((g.chasing(), g.marches), (vec![7], 1));
    g.slip(FOE, 8);
    g.wait(2);
    assert_eq!((g.chasing(), g.marches), (vec![8], 2));
    g.slip(FOE, 30);
    g.until("there", |g| g.at(1) == 8);
    // 하루를 기다리고, 그래도 보이지 않으면 끝난다.
    let since = g.state.tick;
    g.wait(1);
    let since = since..=since + 1;
    assert!(since.contains(&g.waits().unwrap().since));
    g.until("over", |g| g.chasing().is_empty());
    assert!((24..=26).contains(&(g.state.tick - since.start())));
    assert_eq!((g.at(1), g.marches), (8, 2));
}

/// 놓쳤든 물리쳤든 하루 안에 다시 보이면 스스로 이어서 쫓고, 다시 놓치면 하루를 새로 센다.
#[test]
fn a_chase_goes_on_when_the_prey_comes_back_within_a_day() {
    for beaten in [false, true] {
        let mut g = Game::new(&[7]);
        g.foe(FOE, SHIP, 8);
        g.chase(&[1], &[FOE], 8).unwrap();
        for at in [8, 9] {
            // 규칙을 돌리지 않고, 물리쳤거나 놓친 뷰와 거기 닿은 뷰를 보인다.
            g.slip(FOE, if beaten { at + 1 } else { 30 });
            g.own(FOE).retreating = beaten;
            g.look();
            let ship = g.own(1);
            (ship.location, ship.progress) = (p(at), 0);
            ship.path.clear();
            g.look();
            assert_eq!(g.waits().map(|waits| waits.beaten), Some(beaten));
            // 물러나 보이지 않게 된 뒤에도 물리친 것이다.
            g.slip(FOE, 30);
            g.state.tick += 20;
            g.look();
            assert_eq!(g.waits().map(|waits| waits.beaten), Some(beaten));
            g.own(FOE).retreating = false;
            g.slip(FOE, at + 1);
            g.look();
            assert_eq!((g.chasing(), g.waits()), (vec![at + 1], None));
        }
    }
}

/// 기다리는 동안 서버가 되돌아가도 하루보다 오래 기다리지 않는다.
#[test]
fn a_wait_is_no_longer_for_a_match_that_went_back() {
    let mut g = Game::new(&[7]);
    g.wait(20);
    g.foe(FOE, SHIP, 8);
    g.chase(&[1], &[FOE], 7).unwrap();
    g.slip(FOE, 30);
    g.wait(2);
    assert!(g.waits().is_some());
    g.state.tick = 2;
    g.look();
    assert_eq!(g.waits().unwrap().since, 3);
}

/// 적이 보이는 동안은 기다리는 것이 아니다. 한자리에서 하루 넘게 싸워도 쫓기가 끝나지 않는다.
#[test]
fn a_fight_longer_than_a_day_does_not_end_the_chase() {
    let mut g = Game::new(&[7]);
    g.foe(FOE, SHIP, 7);
    g.chase(&[1], &[FOE], 7).unwrap();
    for _ in 0..60 {
        g.look();
        assert_eq!((g.chasing(), g.waits()), (vec![7], None));
    }
}

/// 가라앉힌 적은 기다리지 않는다. 남은 적이 있으면 그것을 쫓는다.
#[test]
fn nobody_waits_for_prey_that_went_down() {
    let mut g = Game::new(&[7]);
    g.foe(FOE, SHIP, 7);
    g.foe(FOE + 1, SHIP, 7);
    g.chase(&[1], &[FOE, FOE + 1], 7).unwrap();
    g.look();
    g.remove(FOE);
    g.look();
    assert_eq!(g.staff.chases()[0].prey, [DivisionId(FOE + 1)]);
    g.own(FOE + 1).retreating = true;
    g.look();
    assert!(g.waits().unwrap().beaten);
    g.remove(FOE + 1);
    g.look();
    assert!(g.chasing().is_empty());
    // 우클릭한 바로 다음 틱이나 다시 접속한 바로 다음 틱에 가라앉아도 같다.
    for again in [false, true] {
        g.foe(FOE, SHIP, 7);
        g.look();
        g.chase(&[1], &[FOE], 7).unwrap();
        if again {
            let (view, plans) = (g.view(), g.staff.plans());
            g.staff = Staff::restart(g.map.clone(), side(0), &view, &[], Some(&plans));
        }
        g.remove(FOE);
        g.look();
        assert!(g.chasing().is_empty());
    }
    // 다른 바다에서 보이지 않게 된 적은 달아났는지도 모른다.
    g.foe(FOE, SHIP, 8);
    g.chase(&[1], &[FOE], 7).unwrap();
    g.look();
    g.remove(FOE);
    g.look();
    assert_eq!(g.staff.chases().len(), 1);
}

/// 다 간 자리에서 다시 보이면 이어서 쫓는다.
#[test]
fn a_chase_goes_on_while_the_prey_is_in_sight() {
    let mut g = Game::new(&[5]);
    g.foe(FOE, SHIP, 6);
    g.chase(&[1], &[FOE], 6).unwrap();
    for at in [7, 8, 9, 10] {
        g.slip(FOE, at);
        g.until("near", |g| g.at(1) + 1 >= at);
        assert_eq!(g.chasing(), [at]);
    }
}

/// 흩어지면 많이 보이는 쪽을 따라가고, 수가 같으면 가던 쪽이다.
#[test]
fn a_chase_follows_most_of_them() {
    let mut g = Game::new(&[5]);
    for id in 0..3 {
        g.foe(FOE + id, SHIP, 6);
    }
    g.chase(&[1], &[FOE, FOE + 1, FOE + 2], 6).unwrap();
    g.slip(FOE, 4);
    g.wait(2);
    assert_eq!(g.chasing(), [6]);
    g.slip(FOE + 1, 4);
    g.wait(2);
    assert_eq!(g.chasing(), [4]);
    g.slip(FOE + 1, 6);
    g.wait(1);
    assert_eq!(g.chasing(), [6]);
    g.remove(FOE + 1);
    g.wait(1);
    assert_eq!(g.chasing(), [6]);
    // 뭍에 내린 것은 몇이든 세지 않는다.
    g.foe(FOE + 1, TROOP, 0);
    g.foe(FOE + 3, TROOP, 0);
    g.chase(&[1], &[FOE + 1, FOE + 2, FOE + 3], 6).unwrap();
    g.wait(1);
    assert_eq!(g.chasing(), [6]);
}

/// 수가 같으면 쫓던 적이 옮겨 간 쪽을 따라간다. 번호가 작은 바다도, 새로 보인 다른 적도 아니다.
#[test]
fn a_chase_stays_with_those_it_was_after() {
    for (after, to, other) in [(8, 9, 6), (6, 5, 8)] {
        let mut g = Game::new(&[7]);
        g.foe(FOE, SHIP, other);
        g.foe(FOE + 1, SHIP, after);
        g.chase(&[1], &[FOE, FOE + 1], after).unwrap();
        g.look();
        g.slip(FOE + 1, to);
        g.look();
        assert_eq!(g.chasing(), [to]);
    }
}

/// 쫓던 적이 둘로 똑같이 갈리면 어느 쪽 번호도 늘 이기지는 않는다.
#[test]
fn a_chase_of_two_that_part_goes_either_way() {
    let mut ways = Vec::new();
    for wait in 1..=2 {
        let mut g = Game::new(&[7]);
        g.foe(FOE, SHIP, 8);
        g.foe(FOE + 1, SHIP, 8);
        g.chase(&[1], &[FOE, FOE + 1], 8).unwrap();
        for _ in 0..wait {
            g.look();
        }
        g.slip(FOE, 7);
        g.slip(FOE + 1, 9);
        g.look();
        let at = g.chasing();
        g.look();
        assert_eq!(g.chasing(), at); // 정한 다음에는 그쪽이다
        ways.extend(at);
    }
    ways.sort_unstable();
    assert_eq!(ways, [7, 9]);
}

/// 계획이 묵은 채 끊겨도 쫓던 배는 돌아서지 않고, 가지 못했다고 알리지도 않는다.
#[test]
fn a_chase_goes_on_from_plans_that_are_some_ticks_old() {
    let mut g = Game::new(&[5]);
    g.foe(FOE, SHIP, 6);
    g.chase(&[1], &[FOE], 6).unwrap();
    g.wait(1);
    let old = g.staff.plans();
    g.slip(FOE, 7);
    g.wait(2);
    g.slip(FOE, 30);
    let view = g.view();
    g.staff = Staff::restart(g.map.clone(), side(0), &view, &[], Some(&old));
    assert_eq!(g.staff.cut_short(), []);
    let marches = g.marches;
    g.until("there", |g| g.at(1) == 7);
    g.wait(2);
    assert_eq!((g.chasing(), g.marches), (vec![7], marches));
}

/// 쫓으라는 이동이 서버에 닿기 전에 끊겼으면, 배가 가던 옛 목적지가 아니라 적이 있던 바다로 간다.
#[test]
fn a_chase_whose_order_was_lost_starts_again() {
    let mut g = Game::new(&[5]);
    g.foe(FOE, SHIP, 6);
    let (division, destination) = (DivisionId(1), p(10));
    g.order(Order::Move {
        division,
        destination,
    })
    .unwrap();
    g.wait(1);
    g.chase(&[1], &[FOE], 6).unwrap();
    let _ = g.staff.commands(); // 서버는 받지 못했다
    let lost = g.staff.plans();
    g.slip(FOE, 30);
    let before = g.view();
    g.staff = Staff::restart(g.map.clone(), side(0), &before, &[], Some(&lost));
    assert_eq!(g.chasing(), [6]);
    // 서버가 명령을 받은 다음 그 앞으로 되돌아간 것도 같다.
    g.wait(2);
    let heard = g.staff.plans();
    let staff = Staff::restart(g.map.clone(), side(0), &before, &[], Some(&heard));
    assert_eq!(staff.chases()[0].at, p(6));
    g.until("there", |g| g.at(1) == 6);
}

/// 지키던 함대는 쫓는 동안 다른 일에 나서지 않고, 놓치면 제자리로 돌아가 이어서 지킨다.
#[test]
fn a_watch_goes_on_from_its_home_after_a_chase() {
    let mut g = Game::watching(&[5, 5]);
    g.foe(FOE, SHIP, 7);
    g.chase(&[1, 2], &[FOE], 7).unwrap();
    g.sunk = vec![4];
    g.wait(2);
    assert_eq!((g.chasing(), g.out(1)), (vec![7], None));
    // 닿아서 싸우는 동안에도 부르지 않는다.
    g.until("there", |g| g.at(1) == 7 && g.at(2) == 7);
    g.wait(1);
    assert_eq!(g.chasing(), [7]);
    assert!(g.own(1).path.is_empty() && g.own(2).path.is_empty());
    g.slip(FOE, 8);
    g.look();
    g.slip(FOE, 30);
    g.until("there", |g| g.at(1) == 8 && g.at(2) == 8);
    g.wait(10);
    assert_eq!((g.at(1), g.at(2), g.chasing()), (8, 8, vec![8])); // 기다린다
    g.until("over", |g| g.chasing().is_empty());
    assert_eq!((g.at(1), g.at(2)), (8, 8));
    // 끝난 그 뷰에서 바로 돌아가라고 한다.
    let homeward = g.staff.commands();
    assert_eq!(homeward.len(), 2, "{homeward:?}");
    g.look();
    g.until("home", |g| g.at(1) == 5 && g.at(2) == 5);
    assert_eq!(g.watch(1).unwrap().home, p(5));
    g.sunk = vec![9];
    g.wait(1);
    assert_eq!(g.out(1), Some(9));
}

/// 배를 탄 사단도 쫓는다. 뭍에 내렸거나 져서 물러나는 적은 다시 바다에 나오기를 기다린다.
#[test]
fn a_chase_waits_for_prey_that_is_ashore_or_beaten() {
    for (unit, lands) in [(TROOP, true), (TROOP, false), (SHIP, false)] {
        let mut g = Game::new(&[5]);
        g.foe(FOE, unit, 7);
        g.chase(&[1], &[FOE], 7).unwrap();
        g.wait(1);
        assert_eq!(g.chasing(), [7]);
        // 물러나기는 곧 끝나므로 규칙을 돌리지 않고, 군함이 거기 닿은 틱의 뷰만 보인다.
        let ship = g.own(1);
        (ship.location, ship.progress) = (p(7), 0);
        ship.path.clear();
        if lands {
            g.slip(FOE, 0);
        } else {
            g.own(FOE).retreating = true;
        }
        g.look();
        let beaten = !lands;
        assert_eq!(g.waits().map(|waits| waits.beaten), Some(beaten));
    }
}

/// 다른 명령을 받은 배는 더 쫓지 않는다. X는 쫓기만 그만두게 하고, 한 번 더 누르면 지키기도 그만두게 한다.
#[test]
fn another_order_ends_a_chase() {
    let start = || {
        let mut g = Game::watching(&[5, 5]);
        g.foe(FOE, SHIP, 7);
        g.chase(&[1, 2], &[FOE], 7).unwrap();
        g.wait(1);
        g
    };
    let chasers = |g: &Game| -> Vec<u32> {
        let ships = g.staff.chases().iter().flat_map(|chase| &chase.ships);
        ships.map(|ship| ship.0).collect()
    };
    let (division, fleet, destination) = (DivisionId(1), 1, p(4));
    let to_one = [
        Order::Move {
            division,
            destination,
        },
        Order::MoveNext {
            division,
            destination,
        },
        Order::Recall { division },
    ];
    for order in to_one {
        let mut g = start();
        g.order(order.clone()).unwrap();
        assert_eq!(chasers(&g), [2], "{order:?}");
        assert!(g.watch(1).is_some(), "{order:?}");
    }
    let to_all = [
        Order::MoveFleet { fleet, destination },
        Order::MoveFleetNext { fleet, destination },
        Order::RecallFleet { fleet },
    ];
    for order in to_all {
        let mut g = start();
        g.order(order.clone()).unwrap();
        assert!(chasers(&g).is_empty(), "{order:?}");
        assert!(g.watch(1).is_some(), "{order:?}");
    }
    for order in [Order::Recall { division }, Order::RecallFleet { fleet }] {
        let mut g = start();
        g.wait(3);
        assert_ne!(g.at(1), 5);
        g.order(order.clone()).unwrap();
        g.until("home", |g| g.at(1) == 5);
        g.order(order.clone()).unwrap();
        assert!(g.watch(1).is_none(), "{order:?}");
    }
    // 다른 배를 쫓으라는 것도 다른 명령이다.
    let mut g = start();
    g.foe(FOE + 1, SHIP, 3);
    g.chase(&[2], &[FOE + 1], 3).unwrap();
    assert_eq!((chasers(&g), g.chasing()), (vec![1, 2], vec![7, 3]));
    // 지키던 함대에 다시 건 지키기는 아무것도 바꾸지 않는다. 새로 걸면 가던 바다가 제자리가 된다.
    let watch = Order::WatchFleet { fleet, on: true };
    let mut g = start();
    g.order(watch.clone()).unwrap();
    assert_eq!(chasers(&g), [1, 2]);
    let mut g = Game::new(&[5]);
    g.foe(FOE, SHIP, 7);
    g.chase(&[1], &[FOE], 7).unwrap();
    g.order(watch).unwrap();
    assert!(chasers(&g).is_empty());
    assert_eq!(g.watch(1).unwrap().home, p(7));
}

/// 첫 군함이 빠지면 쫓기의 차례가 달라진다. 다음 뷰를 보기 전에 끊겨도 맡긴 계획이 읽힌다.
#[test]
fn chases_outlast_a_restart_right_after_one_ship_leaves() {
    let mut g = Game::new(&[5, 5, 5]);
    g.foe(FOE, SHIP, 7);
    g.foe(FOE + 1, SHIP, 3);
    g.chase(&[1, 3], &[FOE], 7).unwrap();
    g.chase(&[2], &[FOE + 1], 3).unwrap();
    let away = Order::Move {
        division: DivisionId(1),
        destination: p(4),
    };
    g.order(away).unwrap();
    g.restart();
    assert_eq!(g.chasing(), [3, 7]);
}

/// 어떤 차례로 고르고 어떤 배가 먼저 가라앉아도 맡긴 계획이 다시 읽힌다. 명령과 뷰마다 `check_kept`가 본다.
#[test]
fn chases_are_kept_in_order_whatever_happens() {
    let mut g = Game::new(&[5, 5, 5]);
    g.foe(FOE, SHIP, 7);
    g.foe(FOE + 1, SHIP, 7);
    g.foe(FOE + 2, SHIP, 3);
    g.chase(&[3, 2, 3], &[FOE + 1, FOE, FOE], 7).unwrap();
    g.chase(&[1], &[FOE + 2], 3).unwrap();
    g.chase(&[3, 1], &[FOE + 1, FOE], 7).unwrap();
    assert_eq!(g.staff.chases().len(), 2);
    g.remove(1);
    g.look();
    assert_eq!(g.staff.chases().len(), 2);
}

/// 져서 물러나는 배는 빠지고 나머지는 이어서 쫓는다.
#[test]
fn a_ship_that_retreats_gives_up_the_chase() {
    let mut g = Game::new(&[5, 5]);
    g.foe(FOE, SHIP, 9);
    g.chase(&[1, 2], &[FOE], 9).unwrap();
    g.wait(1);
    g.own(1).retreating = true;
    g.wait(1);
    let ships: Vec<_> = g.staff.chases()[0].ships.clone();
    assert_eq!(ships, [DivisionId(2)]);
}

/// 진 배가 물러날 바다가 한 틱 거리여도 그렇다. 다 물러난 다음에 같은 적에게 다시 가지 않는다. 가라앉을 때까지 되풀이하게 된다.
#[test]
fn a_ship_beaten_beside_a_near_sea_does_not_go_back() {
    let mut world = world(&[5]);
    for lane in world.provinces.iter_mut().flat_map(|p| &mut p.lanes) {
        lane.distance = 1;
    }
    let mut g = Game::on(world);
    for id in 0..4 {
        g.foe(FOE + id, SHIP, 7);
    }
    let foes: Vec<_> = (0..4).map(|id| FOE + id).collect();
    g.chase(&[1], &foes, 7).unwrap();
    g.until("beaten", |g| {
        let mut all = g.state.divisions.iter();
        all.any(|d| d.id.0 == 1 && d.retreating)
    });
    assert!(g.chasing().is_empty());
    g.wait(1);
    assert!(!g.own(1).retreating, "한 틱에 물러났다");
    let refuge = g.at(1);
    for _ in 0..60 {
        g.wait(1);
        assert_eq!((g.at(1), g.chasing()), (refuge, vec![]));
    }
}

/// 접속이 끊긴 사이에 지고 다 물러난 배도 쫓기에서 빠져 있다. 지쳤어도 적이 있는 바다에 선 배는 이어서 쫓는다.
#[test]
fn a_ship_beaten_while_away_does_not_go_back() {
    let mut g = Game::new(&[5]);
    g.foe(FOE, SHIP, 7);
    g.chase(&[1], &[FOE], 7).unwrap();
    g.until("there", |g| g.at(1) == 7);
    let max = g.own(1).org;
    g.own(1).org = max / 10;
    g.restart();
    assert_eq!(g.chasing().len(), 1);
    // 끊긴 사이에 적을 따라 옆 바다로 갔다.
    for d in &mut g.state.divisions {
        d.location = p(8);
    }
    g.restart();
    assert_eq!(g.chasing().len(), 1);
    // 지치지 않은 배가 다른 바다에 있으면 진 것이 아니다.
    (g.own(1).location, g.own(1).org) = (p(5), max);
    g.restart();
    assert_eq!(g.chasing().len(), 1);
    g.own(1).org = 0;
    g.restart();
    assert!(g.chasing().is_empty());
    g.wait(5);
    assert_eq!(g.at(1), 5);
}

/// 다시 접속했을 때 지친 배가 모두 진 배는 아니다. 적을 마지막으로 본 바다에 섰거나, 아직 가고 있거나, 가라는 명령이 닿지 않은 배는 이어서
/// 쫓는다.
#[test]
fn a_worn_ship_that_was_not_beaten_goes_on_after_a_restart() {
    // 적이 보이지 않게 된 바다에 서서 기다린다.
    let mut g = Game::new(&[5]);
    g.foe(FOE, SHIP, 7);
    g.chase(&[1], &[FOE], 7).unwrap();
    g.slip(FOE, 30); // 닿기 전에 사라졌다. 닿은 다음이면 가라앉은 것으로 안다
    g.until("there", |g| g.staff.chases()[0].waits.is_some());
    assert_eq!(g.at(1), 7);
    g.own(1).org /= 10;
    g.restart();
    assert_eq!(g.chasing(), [7]);
    // 가고 있다.
    let mut g = Game::new(&[5]);
    g.foe(FOE, SHIP, 9);
    g.chase(&[1], &[FOE], 9).unwrap();
    g.wait(2);
    g.own(1).org /= 10;
    assert!(g.at(1) != 9 && !g.own(1).path.is_empty());
    g.restart();
    assert_eq!(g.chasing(), [9]);
    // 명령이 닿지 않아 선 채로 있다.
    let mut g = Game::new(&[5]);
    g.foe(FOE, SHIP, 9);
    g.own(1).org /= 10;
    g.look();
    g.chase(&[1], &[FOE], 9).unwrap();
    let _ = g.staff.commands(); // 서버는 받지 못했다
    g.restart();
    assert_eq!(g.chasing(), [9]);
}

#[test]
fn a_chase_that_cannot_be_is_refused() {
    let mut g = Game::new(&[5]);
    g.foe(FOE, SHIP, 7);
    assert_eq!(g.chase(&[1], &[], 7), Err(Refusal::InvalidTarget));
    assert_eq!(g.chase(&[1], &[FOE], 0), Err(Refusal::InvalidTarget));
    assert_eq!(g.chase(&[1], &[FOE], 99), Err(Refusal::UnknownProvince));
    assert_eq!(g.chase(&[2], &[FOE], 7), Err(Refusal::NotYourDivision)); // 사단이다
    assert!(g.chasing().is_empty());
}

/// 다시 접속해도 이어서 쫓고, 같은 이동을 다시 내지 않는다.
#[test]
fn a_chase_outlasts_a_restart() {
    let mut g = Game::new(&[5]);
    g.foe(FOE, SHIP, 9);
    g.chase(&[1], &[FOE], 9).unwrap();
    g.wait(2);
    g.restart();
    assert_eq!(g.chasing(), [9]);
    g.wait(1);
    assert_eq!(g.marches, 1);
    // 적이 옮긴 것은 정한 것이 아니다. 놓쳐서 끝난 것은 바로 맡긴다.
    let kept = g.staff.plans();
    g.slip(FOE, 7);
    g.wait(2);
    assert_eq!((g.chasing(), g.marches), (vec![7], 2));
    assert_eq!(g.staff.plans().since(&kept), Change::Ground);
    g.slip(FOE, 8);
    g.look();
    g.slip(FOE, 30);
    g.until("there", |g| g.waits().is_some());
    assert_eq!(g.staff.plans().since(&kept), Change::Decisions);
    let waits = g.waits();
    g.restart();
    g.wait(3);
    assert_eq!(g.waits(), waits);
}
