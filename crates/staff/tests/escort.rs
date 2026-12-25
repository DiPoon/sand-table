//! 호위(operations.md §5.11): 함께 모이고, 함께 건너고, 틀어지면 거둔다.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

use sim::testkit::{add_division, flood, grid, infantry, warship, without_products};
use sim::{Command, DivisionId, Engine, FactionId, ProvinceId, State, UnitTypeId, World};
use staff::{Escort, Map, Order, Plans, Refusal, Staff};
use view::View;

const SHIP: UnitTypeId = UnitTypeId(1);
/// 한 줄로 이어진 지도: 우리 땅 0~2, 바다 3~8, 건너편 9~11. 10과 11은 적의 땅이고 9는 판마다 다르다.
const WIDTH: usize = 12;
const PIER: usize = 2;
const FIRST: usize = 3;
const LAST: usize = 8;
const BEACH: usize = 9;

fn side(id: usize) -> FactionId {
    FactionId::from_index(id)
}

fn p(id: usize) -> ProvinceId {
    ProvinceId::from_index(id)
}

struct Game {
    engine: Engine,
    state: State,
    map: Map,
    staff: Staff,
}

impl Game {
    /// 우리 사단들을 `troops`에, 군함들을 `ships`에 둔다. 번호는 이 차례로 1부터다.
    fn new(troops: &[usize], ships: &[usize]) -> Self {
        let mut world: World = grid(WIDTH, 1, 2, 0);
        without_products(&mut world);
        world.unit_types = vec![infantry(), warship()];
        world.initial_control.fill(Some(side(0)));
        for at in [10, 11] {
            world.initial_control[at] = Some(side(1));
        }
        for at in FIRST..=LAST {
            world.initial_control[at] = None;
            flood(&mut world, at, &[at - 1, at + 1]);
        }
        for &at in troops {
            add_division(&mut world, 0, at, None);
        }
        for &at in ships {
            add_division(&mut world, 0, at, None);
            world.initial_divisions.last_mut().unwrap().unit_type = SHIP;
        }
        add_division(&mut world, 1, 11, None);
        // 공장이 없는 나라는 땅에 사단이 하나도 없으면 진다.
        add_division(&mut world, 0, 0, None);
        add_division(&mut world, 1, 11, None);
        let map = Map::of(&world);
        let mut engine = Engine::new(world);
        let state = engine.initial_state(1);
        let staff = Staff::new(map.clone(), side(0));
        let mut game = Self {
            engine,
            state,
            map,
            staff,
        };
        let view = game.view();
        game.staff.observe(&view);
        game
    }

    fn view(&self) -> View {
        View::build(self.engine.world(), &self.state, side(0))
    }

    fn step(&mut self) {
        let command = |order| Command {
            faction: side(0),
            order,
        };
        let commands: Vec<_> = self.staff.commands().into_iter().map(command).collect();
        let result = self.engine.step(&mut self.state, &commands);
        assert_eq!(result.rejections, []);
        let view = self.view();
        self.staff.observe(&view);
    }

    fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        for _ in 0..400 {
            if done(self) {
                return;
            }
            self.step();
        }
        panic!("{what}: not in 400 ticks");
    }

    fn escort(&mut self, ships: &[u32], troops: &[u32], to: usize) -> Result<(), Refusal> {
        let ids = |ids: &[u32]| ids.iter().copied().map(DivisionId).collect();
        self.staff.order(&Order::Escort {
            ships: ids(ships),
            troops: ids(troops),
            to: p(to),
        })
    }

    fn at(&self, id: u32) -> usize {
        self.own(id).location.index()
    }

    fn own(&self, id: u32) -> &sim::Division {
        let mut all = self.state.divisions.iter();
        all.find(|d| d.id == DivisionId(id)).unwrap()
    }

    fn own_mut(&mut self, id: u32) -> &mut sim::Division {
        let mut all = self.state.divisions.iter_mut();
        all.find(|d| d.id == DivisionId(id)).unwrap()
    }

    fn remove(&mut self, id: u32) {
        self.state.divisions.retain(|d| d.id != DivisionId(id));
    }

    fn only(&self) -> &Escort {
        let [escort] = self.staff.escorts() else {
            panic!("{:?}", self.staff.escorts());
        };
        escort
    }

    fn restart(&mut self) {
        let bytes = self.staff.plans().write(&self.map, side(0));
        let plans = Plans::read(&self.map, side(0), &bytes).unwrap();
        self.staff = Staff::restart(self.map.clone(), side(0), &self.view(), &[], Some(&plans));
    }
}

fn is_at_sea(at: usize) -> bool {
    (FIRST..=LAST).contains(&at)
}

#[test]
fn they_gather_and_cross_together_with_the_fleet_beside_them() {
    // 먼 데서 오는 사단과 군함을 모두 기다린다.
    for ships in [&[LAST][..], &[FIRST, LAST][..]] {
        let mut g = Game::new(&[0, PIER], ships);
        let fleet: Vec<u32> = (3..).take(ships.len()).collect();
        g.escort(&fleet, &[1, 2], BEACH).unwrap();
        g.until("one is on the water", |g| {
            [1, 2].iter().any(|&id| is_at_sea(g.at(id)))
        });
        assert_eq!([g.at(1), g.at(2)], [FIRST; 2]);
        g.until("all are ashore", |g| {
            for id in [1, 2] {
                let covered = fleet.iter().all(|&ship| g.at(ship) == g.at(id));
                assert!(!is_at_sea(g.at(id)) || covered, "{} at {}", id, g.at(id));
            }
            [1, 2].iter().all(|&id| g.at(id) == BEACH)
        });
        assert_eq!(g.staff.escorts(), []);
        for _ in 0..30 {
            g.step();
        }
        assert!(fleet.iter().all(|&ship| g.at(ship) == LAST));
        assert_eq!([g.at(1), g.at(2)], [BEACH; 2]);
    }
}

#[test]
fn those_who_wait_are_not_led_away_by_their_corps() {
    let mut g = Game::new(&[PIER, PIER, 0], &[LAST]);
    let to = sim::Membership::New;
    let divisions = vec![DivisionId(1), DivisionId(2), DivisionId(3)];
    g.staff.order(&Order::Assign { divisions, to }).unwrap();
    g.step();
    g.step();
    let army = g.own(1).army.unwrap();
    let destination = p(1);
    g.escort(&[4], &[1, 2], BEACH).unwrap();
    g.staff
        .order(&Order::MoveArmy { army, destination })
        .unwrap();
    g.step();
    g.restart();
    g.until("they sail", |g| {
        assert!(is_at_sea(g.at(1)) || g.at(1) == PIER);
        is_at_sea(g.at(1)) && is_at_sea(g.at(2))
    });
}

/// 기다리는 동안 지키기가 군함을 불러내지 않는다.
#[test]
fn a_watching_fleet_waits_for_those_it_goes_with() {
    let mut g = Game::new(&[0], &[FIRST]);
    let watch = Order::WatchFleet { fleet: 1, on: true };
    g.staff.order(&watch).unwrap();
    // 지키는 둘레에 적의 사단이 배로 지나간다.
    let foe = g.state.divisions.iter().find(|d| d.faction == side(1));
    let foe = foe.unwrap().id.0;
    g.own_mut(foe).location = p(4);
    g.step();
    assert!(!g.own(2).path.is_empty() || !g.staff.commands().is_empty());
    let mut g = Game::new(&[0], &[FIRST]);
    g.staff.order(&watch).unwrap();
    g.escort(&[2], &[1], BEACH).unwrap();
    g.own_mut(foe).location = p(4);
    while g.at(1) != PIER {
        g.step();
        assert!(g.at(2) == FIRST && g.own(2).path.is_empty());
    }
}

/// 첫 사단이 빠지면 호위의 차례가 달라진다. 다음 뷰를 보기 전에 끊겨도 맡긴 계획이 읽힌다.
#[test]
fn escorts_outlast_a_restart_right_after_one_leaves() {
    let mut g = Game::new(&[0, 0, 0], &[LAST, LAST]);
    g.escort(&[4], &[1, 3], BEACH).unwrap();
    g.escort(&[5], &[2], BEACH).unwrap();
    let destination = p(1);
    let away = Order::Move {
        division: DivisionId(1),
        destination,
    };
    g.staff.order(&away).unwrap();
    g.restart();
    let troops: Vec<_> = g.staff.escorts().iter().map(|e| e.troops[0].0).collect();
    assert_eq!(troops, [2, 3]);
}

#[test]
fn a_watching_fleet_goes_on_from_where_they_landed() {
    let mut g = Game::new(&[PIER], &[FIRST]);
    let watch = Order::WatchFleet { fleet: 1, on: true };
    g.staff.order(&watch).unwrap();
    g.escort(&[2], &[1], BEACH).unwrap();
    g.until("it has landed", |g| g.at(1) == BEACH);
    for _ in 0..30 {
        g.step();
    }
    let home = g.staff.fleets()[0].watch.as_ref().unwrap().home;
    assert_eq!((home, g.at(2)), (p(LAST), LAST));
}

#[test]
fn without_a_fleet_that_can_fight_nobody_sets_out() {
    let lose: [fn(&mut Game); 3] = [
        |g| g.remove(3),
        |g| g.own_mut(3).org = 0,
        |g| {
            let away = Order::RecallFleet { fleet: 1 };
            g.staff.order(&away).unwrap();
        },
    ];
    for lose in lose {
        let mut g = Game::new(&[0, PIER], &[LAST]);
        g.escort(&[3], &[1, 2], BEACH).unwrap();
        g.step();
        lose(&mut g);
        for _ in 0..60 {
            g.step();
        }
        assert_eq!(g.staff.escorts(), []);
        assert!(!is_at_sea(g.at(1)) && g.own(1).path.is_empty());
        assert_eq!(g.at(2), PIER);
    }
}

#[test]
fn who_loses_the_fleet_on_the_water_lands_and_stops() {
    let mut g = Game::new(&[PIER], &[FIRST]);
    // 해안 너머의 적지까지 가라고 했어도 내린 데서 멈춘다.
    g.escort(&[2], &[1], 10).unwrap();
    g.until("half of the way", |g| g.at(1) == 5);
    g.remove(2);
    g.until("it lands", |g| g.at(1) == BEACH);
    for _ in 0..30 {
        g.step();
    }
    assert_eq!((g.at(1), g.staff.escorts()), (BEACH, &[][..]));
}

#[test]
fn a_division_driven_back_to_the_sea_is_not_left_alone() {
    let mut g = Game::new(&[PIER], &[FIRST]);
    g.escort(&[2], &[1], BEACH).unwrap();
    g.until("the last water", |g| g.at(1) == LAST);
    // 그 해안을 적이 차지했고, 내리다 진다.
    let foe = g.state.divisions.iter().find(|d| d.faction == side(1));
    let foe = foe.unwrap().id.0;
    g.own_mut(foe).location = p(BEACH);
    g.state.provinces[BEACH].controller = Some(side(1));
    g.own_mut(1).org = 1;
    for _ in 0..60 {
        g.step();
    }
    assert_eq!((g.at(1), g.at(2)), (LAST, LAST));
    assert_eq!(g.only().troops, [DivisionId(1)]);
}

#[test]
fn another_order_takes_one_out() {
    let mut g = Game::new(&[PIER, PIER], &[LAST, LAST]);
    g.escort(&[3, 4], &[1, 2], BEACH).unwrap();
    let go = |division, to| Order::Move {
        division: DivisionId(division),
        destination: p(to),
    };
    g.staff.order(&go(1, 0)).unwrap();
    g.staff.order(&go(3, 7)).unwrap();
    assert_eq!(g.only().troops, [DivisionId(2)]);
    assert_eq!(g.only().ships, [DivisionId(4)]);
    g.until("the other one lands", |g| g.at(2) == BEACH);
    assert_eq!([g.at(1), g.at(3), g.at(4)], [0, 7, LAST]);
}

/// 모였다가 다른 데로 밀려나 멈춘 사단은 기다리지 않는다.
#[test]
fn who_is_driven_from_the_shore_is_not_waited_for() {
    let mut g = Game::new(&[PIER, PIER], &[LAST]);
    g.escort(&[3], &[1, 2], BEACH).unwrap();
    g.step();
    g.own_mut(1).location = p(0);
    g.step();
    assert_eq!(g.only().troops, [DivisionId(2)]);
    g.until("the other one lands", |g| g.at(2) == BEACH);
    assert_eq!(g.at(1), 0);
}

#[test]
fn who_can_walk_does_and_the_fleet_stays() {
    let mut g = Game::new(&[0], &[LAST]);
    g.escort(&[2], &[1], PIER).unwrap();
    assert_eq!(g.staff.escorts(), []);
    g.until("it walks", |g| g.at(1) == PIER);
    assert_eq!(g.at(2), LAST);
}

#[test]
fn what_cannot_be_is_refused() {
    let mut g = Game::new(&[PIER], &[LAST]);
    assert_eq!(g.escort(&[], &[1], BEACH), Err(Refusal::NoPath));
    assert_eq!(g.escort(&[1], &[1], BEACH), Err(Refusal::NoPath));
    assert_eq!(g.escort(&[2], &[], BEACH), Err(Refusal::NotYourDivision));
    assert_eq!(g.escort(&[2], &[1], FIRST), Err(Refusal::InvalidTarget));
    assert_eq!(g.escort(&[2], &[1], 99), Err(Refusal::UnknownProvince));
    assert_eq!(g.staff.escorts(), []);
    g.step();
    assert!(g.own(1).path.is_empty() && g.own(2).path.is_empty());
}

#[test]
fn an_escort_outlasts_a_restart() {
    // 기다리는 동안과 건너는 동안에 끊긴다.
    for at in [PIER, 5] {
        let mut g = Game::new(&[PIER, 0], &[LAST]);
        g.escort(&[3], &[1, 2], BEACH).unwrap();
        g.step();
        g.until("there", |g| g.at(1) == at);
        g.step();
        let before = g.only().clone();
        g.restart();
        assert_eq!(g.only(), &before);
        g.until("all are ashore", |g| {
            assert!(!is_at_sea(g.at(1)) || g.at(1) == g.at(3));
            [1, 2].iter().all(|&id| g.at(id) == BEACH)
        });
    }
}
