//! 호위(operations.md §5.11): 함께 모이고, 함께 건너고, 틀어지면 거둔다.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

mod common;

use sim::testkit::{add_division, edge, flood, grid, infantry, warship, without_products};
use sim::{Command, DivisionId, Engine, FactionId, ProvinceId, State, UnitTypeId, World};
use staff::{Assignment, Broken, Escort, Landed, Map, Order, Plans, Refusal, Staff, Unguarded};
use view::View;

const SHIP: UnitTypeId = UnitTypeId(1);
const SLOW: UnitTypeId = UnitTypeId(2);
const FAST: UnitTypeId = UnitTypeId(3);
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
        world.initial_control.fill(Some(side(0)));
        for at in [10, 11] {
            world.initial_control[at] = Some(side(1));
        }
        for at in FIRST..=LAST {
            flood(&mut world, at, &[at - 1, at + 1]);
        }
        let troops: Vec<_> = troops.iter().map(|&at| (at, UnitTypeId(0))).collect();
        Self::on(world, &troops, ships)
    }

    /// 병종까지 정해 둔다. 마지막 칸은 적의 땅이다.
    fn on(mut world: World, troops: &[(usize, UnitTypeId)], ships: &[usize]) -> Self {
        without_products(&mut world);
        let of_speed = |speed| {
            let mut unit = infantry();
            unit.speed = speed;
            unit
        };
        world.unit_types = vec![infantry(), warship(), of_speed(1), of_speed(8)];
        let last = world.provinces.len() - 1;
        for &(at, unit) in troops {
            add_division(&mut world, 0, at, None);
            world.initial_divisions.last_mut().unwrap().unit_type = unit;
        }
        for &at in ships {
            add_division(&mut world, 0, at, None);
            world.initial_divisions.last_mut().unwrap().unit_type = SHIP;
        }
        add_division(&mut world, 1, last, None);
        // 공장이 없는 나라는 땅에 사단이 하나도 없으면 진다.
        add_division(&mut world, 0, 0, None);
        add_division(&mut world, 1, last, None);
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
        common::check_kept(&mut self.staff, &self.map, side(0));
        let command = |order| Command {
            faction: side(0),
            order,
        };
        let commands: Vec<_> = self.staff.commands().into_iter().map(command).collect();
        let result = self.engine.step(&mut self.state, &commands);
        assert_eq!(result.rejections, []);
        let view = self.view();
        self.staff.observe(&view);
        common::check_kept(&mut self.staff, &self.map, side(0));
    }

    fn until(&mut self, what: &str, mut done: impl FnMut(&mut Self) -> bool) {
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

    fn at_or_gone(&self, id: u32) -> Option<usize> {
        let d = self.state.division(DivisionId(id))?;
        Some(d.location.index())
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

    /// 적의 사단 하나를 `at`에 두고 그 칸도 적의 것으로 한다.
    fn foe_at(&mut self, at: usize) {
        let foe = self.state.divisions.iter().find(|d| d.faction == side(1));
        let foe = foe.unwrap().id.0;
        self.own_mut(foe).location = p(at);
        self.state.provinces[at].controller = Some(side(1));
    }

    fn move_to(&mut self, division: u32, to: usize) {
        let order = Order::Move {
            division: DivisionId(division),
            destination: p(to),
        };
        self.staff.order(&order).unwrap();
    }

    fn recall(&mut self, division: u32) {
        let order = Order::Recall {
            division: DivisionId(division),
        };
        self.staff.order(&order).unwrap();
    }

    fn broken(&self) -> Vec<(Vec<u32>, Unguarded)> {
        let all = self.staff.broken_escorts().iter();
        all.map(|Broken { troops, why }| (troops.iter().map(|id| id.0).collect(), *why))
            .collect()
    }

    /// 깨질 때까지 간다.
    fn breaks(&mut self) -> Vec<(Vec<u32>, Unguarded)> {
        self.until("it breaks", |g| !g.staff.broken_escorts().is_empty());
        let broken = self.broken();
        self.step();
        assert_eq!(self.broken(), []); // 한 번만 알린다
        broken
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

/// 모두 내리면 한 번 알리고, 지키던 함대는 지키던 자리로 돌아간다. 지키지 않던 함대는 그 앞바다에 선다.
#[test]
fn a_watching_fleet_goes_home_once_they_landed() {
    for (watching, stands) in [(true, FIRST), (false, LAST)] {
        let mut g = Game::new(&[PIER, PIER], &[FIRST]);
        if watching {
            let watch = Order::WatchFleet { fleet: 1, on: true };
            g.staff.order(&watch).unwrap();
        }
        g.escort(&[3], &[1, 2], BEACH).unwrap();
        let mut told = Vec::new();
        for _ in 0..120 {
            g.step();
            told.extend(g.staff.landed_escorts().to_vec());
        }
        assert_eq!((g.at(1), g.at(2), g.at(3)), (BEACH, BEACH, stands));
        let landed = Landed {
            ships: vec![DivisionId(3)],
            at: p(BEACH),
        };
        assert_eq!(told, [landed]);
        let home = g.staff.fleets()[0].watch.as_ref().map(|w| w.home);
        assert_eq!(home, watching.then_some(p(FIRST)));
    }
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
    g.foe_at(BEACH);
    g.own_mut(1).org = 1;
    for _ in 0..60 {
        g.step();
    }
    assert_eq!((g.at(1), g.at(2)), (LAST, LAST));
    assert_eq!(g.only().troops, [DivisionId(1)]);
}

/// 적의 해안에서 싸우다 진 사단은 바다로 밀려난다. 군함은 거기 남아 있다.
#[test]
fn who_is_beaten_ashore_is_waited_for_in_the_water() {
    let mut g = Game::new(&[PIER], &[FIRST]);
    g.foe_at(BEACH);
    g.escort(&[2], &[1], BEACH).unwrap();
    g.until("ashore", |g| g.at(1) == BEACH);
    g.own_mut(1).org = 1;
    g.until("driven off", |g| g.at(1) == LAST);
    for _ in 0..12 {
        g.step();
        assert_eq!((g.at(1), g.at(2)), (LAST, LAST));
        assert_eq!(g.only().troops, [DivisionId(1)]);
    }
}

/// 떠나는 틱에 부두에서 무너진 사단은 배를 타지 못했다고 알린다. 다른 사단은 간다.
#[test]
fn who_is_routed_at_the_dock_is_told_of() {
    for sailing in [false, true] {
        let mut g = Game::new(&[PIER, PIER], &[FIRST]);
        g.escort(&[3], &[1, 2], BEACH).unwrap();
        if sailing {
            g.until("they set out", |g| g.only().sailing);
            g.step();
        }
        assert_eq!(g.at(1), PIER);
        let routed = g.own_mut(1);
        (routed.retreating, routed.progress) = (true, 0);
        routed.path.clear();
        if !sailing {
            g.step(); // 바로 안다. 그 사단을 기다리지 않는다
            assert_eq!(g.broken(), [(vec![1], Unguarded::LeftBehind)]);
        } else {
            assert_eq!(g.breaks(), [(vec![1], Unguarded::LeftBehind)]);
        }
        assert_eq!(g.only().troops, [DivisionId(2)]);
        g.until("the other one lands", |g| g.at(2) == BEACH);
        assert!(!is_at_sea(g.at(1)) && g.at(1) != BEACH);
    }
}

/// 아무도 내리지 못하고 끝난 호위는 모두 내렸다고 하지 않는다.
#[test]
fn nobody_is_said_to_have_landed_who_did_not() {
    for lost in [false, true] {
        let mut g = Game::new(&[PIER], &[FIRST]);
        g.escort(&[2], &[1], BEACH).unwrap();
        g.until("it sets out", |g| g.only().sailing);
        g.step();
        if lost {
            g.remove(1);
        } else {
            let routed = g.own_mut(1);
            (routed.retreating, routed.progress) = (true, 0);
            routed.path.clear();
        }
        g.until("it is over", |g| g.staff.escorts().is_empty());
        assert_eq!(g.staff.landed_escorts(), []);
    }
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

/// 우리 땅 둘을 끊은 적의 칸에서 싸우는 사단은 어느 쪽으로도 걸어갈 수 있다. 목적지로 걸어가고, 배를 타는 해안으로 불려 가지 않는다.
#[test]
fn who_fights_between_two_lands_walks_on() {
    let mut world: World = grid(WIDTH + 1, 1, 2, 0);
    world.initial_control.fill(Some(side(0)));
    for at in [11, 12] {
        world.initial_control[at] = Some(side(1));
    }
    for at in FIRST..=LAST {
        flood(&mut world, at, &[at - 1, at + 1]);
    }
    // 적의 칸 11은 건너편의 10에도, 이쪽의 0에도 닿는다.
    world.provinces[0].edges.push(edge(11));
    world.provinces[11].edges.insert(0, edge(0));
    let infantry = UnitTypeId(0);
    let mut g = Game::on(world, &[(PIER, infantry), (11, infantry)], &[LAST]);
    g.escort(&[3], &[1, 2], BEACH).unwrap();
    assert_eq!(g.only().troops, [DivisionId(1)]);
    let walks = g.staff.divisions().iter().find(|d| d.id == DivisionId(2));
    assert_eq!(walks.unwrap().path, [p(10), p(BEACH)]);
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

/// 빠른 병종은 옆 항구로 걸어가 짧은 바다를 건너는 것이 빠르다. 그래도 모인 데서 함께 떠난다.
#[test]
fn different_troops_go_one_way() {
    // 0과 1이 우리 항구다. 0에서는 바다 2~6을, 1에서는 7을 지나 8에 내린다. 빠른 병종은 앞바다까지 나갔어도 되돌아가 옆 항구에서 타는
    // 것이 빠르다.
    let world = || {
        let mut world = grid(10, 1, 2, 0);
        world.initial_control.fill(Some(side(0)));
        world.initial_control[9] = Some(side(1));
        for (at, beside) in [
            (2, [0, 3]),
            (3, [2, 4]),
            (4, [3, 5]),
            (5, [4, 6]),
            (6, [5, 8]),
            (7, [1, 8]),
        ] {
            flood(&mut world, at, &beside);
        }
        world
    };
    for troops in [[FAST, SLOW, SLOW], [SLOW, SLOW, FAST]] {
        let mut g = Game::on(world(), &troops.map(|unit| (0, unit)), &[4]);
        g.escort(&[4], &[1, 2, 3], 8).unwrap();
        assert_eq!(g.only().gather, p(0));
        g.until("all are ashore", |g| {
            assert_eq!(g.broken(), []);
            let at = [1, 2, 3].map(|id| g.at(id));
            assert!(at == [at[0]; 3], "{at:?}");
            assert!(!(2..=7).contains(&at[0]) || g.at(4) == at[0], "{at:?}");
            at[0] == 8
        });
    }
}

/// 모이는 동안 땅으로 길이 났어도 바다로 나갔다 되돌아와 걷지 않는다. 정한 대로 바다로 간다.
#[test]
fn nobody_sails_out_only_to_come_back_and_walk() {
    // 0에서 2로 가는 땅의 길을 적의 칸 1이 막고 있다. 바다로는 3~6을 지난다.
    let mut world = grid(8, 1, 2, 0);
    world.initial_control.fill(Some(side(0)));
    for at in [1, 7] {
        world.initial_control[at] = Some(side(1));
    }
    for (at, beside) in [(3, [0, 4]), (4, [3, 5]), (5, [4, 6]), (6, [5, 2])] {
        flood(&mut world, at, &beside);
    }
    let mut g = Game::on(world, &[(0, FAST)], &[5]);
    g.escort(&[2], &[1], 2).unwrap();
    g.step();
    g.state.provinces[1].controller = Some(side(0));
    g.until("it sails", |g| g.at(1) == 3);
    g.until("it lands", |g| {
        assert_ne!(g.at(1), 0);
        g.at(1) == 2
    });
    g.move_to(1, 0);
    g.until("it is back", |g| g.at(1) == 0);
    g.escort(&[2], &[1], 2).unwrap();
    assert_eq!(g.staff.escorts(), []); // 이제 걸어간다
    g.until("it is there", |g| g.at(1) == 2);
}

/// 군함이 얼마나 빠르든, 빠르기가 서로 달라도 모두 곁을 비우지 않는다.
#[test]
fn no_fleet_is_too_fast_or_too_slow_to_stay_beside_them() {
    for speed in 8..=24 {
        let mut g = Game::new(&[PIER, PIER], &[FIRST, FIRST]);
        let mut world = g.engine.world().clone();
        let mut other = warship();
        other.speed = speed;
        world.unit_types.push(other);
        g.own_mut(4).unit_type = UnitTypeId(4);
        g.map = Map::of(&world);
        g.engine = Engine::new(world);
        g.staff = Staff::new(g.map.clone(), side(0));
        let view = g.view();
        g.staff.observe(&view);
        g.escort(&[3, 4], &[1, 2], BEACH).unwrap();
        g.until("it is ashore", |g| {
            let beside = [g.at(3), g.at(4)] == [g.at(1); 2];
            assert!(!is_at_sea(g.at(1)) || beside, "speed {speed}");
            g.at(1) == BEACH
        });
    }
}

/// 여러 칸에 나뉘면 군함은 가장 앞선 사단과 있다가, 그 사단이 내리면 뒤의 사단에게 간다.
#[test]
fn the_fleet_is_with_the_one_that_is_farthest() {
    let mut g = Game::new(&[PIER, PIER], &[FIRST]);
    g.escort(&[3], &[1, 2], BEACH).unwrap();
    g.until("half of the way", |g| g.at(1) == 6);
    let behind = g.own_mut(1);
    behind.location = p(4);
    behind.path.push_front(p(6));
    behind.path.push_front(p(5));
    g.until("the first lands", |g| {
        assert!(!is_at_sea(g.at(2)) || g.at(2) == g.at(3));
        g.at(2) == BEACH
    });
    assert_eq!(g.only().troops, [DivisionId(1)]);
    g.until("the fleet is back", |g| g.at(3) == g.at(1));
    g.until("the other lands", |g| g.at(1) == BEACH);
}

/// 적의 해안에서 싸우는 동안 군함은 떠나온 바다에 있다. 군함이 지쳐도 사단은 그 바다로 돌아 나오지 않는다.
#[test]
fn a_fight_ashore_goes_on_without_the_fleet() {
    let mut g = Game::new(&[PIER, PIER], &[FIRST]);
    g.escort(&[3], &[1, 2], 10).unwrap();
    g.until("the last water", |g| g.at(1) == LAST);
    g.foe_at(BEACH);
    g.until("they fight", |g| g.own(1).entry.is_some());
    for _ in 0..5 {
        g.step();
        assert_eq!(g.at(3), LAST);
        assert_eq!(g.staff.escorts().len(), 1);
    }
    g.own_mut(3).org = 0;
    assert_eq!(g.breaks(), [(vec![1, 2], Unguarded::Worn)]);
    // 그 칸까지만 간다.
    for _ in 0..60 {
        g.step();
        assert_eq!([g.at(1), g.at(2)], [BEACH; 2]);
        assert!(g.own(1).path.is_empty());
    }
    assert_eq!(g.state.provinces[BEACH].controller, Some(side(0)));
}

/// 내린 사단에게는 군함이 더 필요 없다. 뒤의 사단이 군함을 잃어도 가던 데까지 간다.
#[test]
fn who_has_landed_walks_on() {
    let mut g = Game::new(&[PIER, PIER], &[FIRST]);
    g.state.provinces[10].controller = Some(side(0));
    g.escort(&[3], &[1, 2], 10).unwrap();
    g.until("the last water", |g| g.at(1) == LAST);
    let behind = g.own_mut(2);
    behind.location = p(7);
    behind.path.push_front(p(LAST));
    g.until("the first is ashore", |g| g.at(1) == BEACH);
    g.remove(3);
    assert_eq!(g.breaks(), [(vec![2], Unguarded::Worn)]);
    g.until("the first is there", |g| g.at(1) == 10);
    g.until("the other lands", |g| g.at(2) == BEACH);
}

#[test]
fn it_says_why_they_are_not_guarded() {
    let away: [fn(&mut Game); 3] = [
        |g| g.move_to(3, 7),
        |g| {
            let recall = Order::RecallFleet { fleet: 1 };
            g.staff.order(&recall).unwrap();
        },
        |g| {
            let watch = Order::WatchFleet { fleet: 1, on: true };
            g.staff.order(&watch).unwrap();
        },
    ];
    for away in away {
        let mut g = Game::new(&[0, PIER], &[LAST]);
        g.escort(&[3], &[1, 2], BEACH).unwrap();
        g.step();
        away(&mut g);
        assert_eq!(g.breaks(), [(vec![1, 2], Unguarded::SentAway)]);
    }
    // 가라앉거나, 지거나, 지친다.
    let lose: [fn(&mut Game); 3] = [
        |g| g.remove(3),
        |g| {
            let ship = g.own_mut(3);
            (ship.org, ship.retreating) = (200, true);
        },
        |g| g.own_mut(3).org = 100,
    ];
    for lose in lose {
        let mut g = Game::new(&[0, PIER], &[LAST]);
        g.escort(&[3], &[1, 2], BEACH).unwrap();
        g.step();
        lose(&mut g);
        assert_eq!(g.breaks(), [(vec![1, 2], Unguarded::Worn)]);
    }
    // 모이다가, 또는 모인 데서 무너진 사단은 두고 간다.
    for at in [0, PIER] {
        let mut g = Game::new(&[0, PIER], &[LAST]);
        g.escort(&[3], &[1, 2], BEACH).unwrap();
        g.step();
        let routed = g.own_mut(1);
        (routed.location, routed.retreating) = (p(at), true);
        routed.path.clear();
        assert_eq!(g.breaks(), [(vec![1], Unguarded::LeftBehind)]);
        g.until("the other one lands", |g| g.at(2) == BEACH);
    }
}

/// 명령마다 바로 끊겨도 맡긴 계획이 읽힌다: 군함과 사단은 호위 하나에만, 쫓기나 호위 하나에만 든다.
#[test]
fn every_change_of_an_escort_can_be_kept() {
    let chase = |g: &mut Game| {
        let prey = g.state.divisions.iter().find(|d| d.faction == side(1));
        let prey = vec![prey.unwrap().id];
        let ships = vec![DivisionId(4)];
        let at = p(5);
        g.staff.order(&Order::Chase { ships, prey, at }).unwrap();
    };
    let start = || {
        let mut g = Game::new(&[0, 0, 0], &[LAST, LAST]);
        g.escort(&[4], &[1, 2], BEACH).unwrap();
        g
    };
    let mut g = start();
    chase(&mut g);
    assert_eq!((g.staff.chases().len(), g.only().ships.len()), (1, 0));
    g.restart();
    let mut g = start();
    chase(&mut g);
    g.escort(&[4], &[3], BEACH).unwrap();
    assert_eq!(g.staff.chases(), []);
    g.restart();
    // 군함을, 그다음에는 사단을 다른 호위로 옮긴다.
    let mut g = start();
    g.escort(&[4], &[3], BEACH).unwrap();
    g.restart();
    assert_eq!(g.staff.escorts().len(), 2);
    g.escort(&[5], &[2, 3], BEACH).unwrap();
    g.restart();
    let troops: Vec<_> = g.staff.escorts().iter().map(|e| e.troops.len()).collect();
    assert_eq!(troops, [1, 2]);
    // 걸어갈 수 있는 데로 다시 보낸 사단은 빠진다.
    let mut g = start();
    g.escort(&[5], &[1], 1).unwrap();
    assert_eq!(g.only().troops, [DivisionId(2)]);
    // 사단 하나, 군함 하나의 `X`.
    let mut g = start();
    for id in [2, 4] {
        let division = DivisionId(id);
        g.staff.order(&Order::Recall { division }).unwrap();
    }
    assert_eq!((g.only().troops.len(), g.only().ships.len()), (1, 0));
    // 앞 번호의 사단을 잃는다.
    let mut g = Game::new(&[0, 0, 0], &[LAST, LAST]);
    g.escort(&[4], &[1, 3], BEACH).unwrap();
    g.escort(&[5], &[2], BEACH).unwrap();
    g.step();
    g.remove(1);
    g.step();
    g.restart();
    assert_eq!(g.staff.escorts().len(), 2);
}

/// 막 닿은 사단은, 그 틱에 다른 군단이 없어져 자리를 다시 나눠도 군단이 데려가지 않는다.
#[test]
fn who_just_came_is_not_led_away_when_a_corps_is_dissolved() {
    for wait in 0..40 {
        let mut g = Game::new(&[1, 0, 0, 0], &[LAST]);
        for (divisions, to) in [
            ([1, 2], sim::Membership::New),
            ([3, 4], sim::Membership::New),
        ] {
            let divisions = divisions.map(DivisionId).to_vec();
            g.staff.order(&Order::Assign { divisions, to }).unwrap();
            g.step();
            g.step();
        }
        let [army, other] = [1, 3].map(|id| g.own(id).army.unwrap());
        let destination = p(1);
        g.staff
            .order(&Order::MoveArmy { army, destination })
            .unwrap();
        g.escort(&[5], &[1, 2], BEACH).unwrap();
        for _ in 0..wait {
            g.step();
        }
        let corps = g.state.armies.iter().find(|a| a.id == other).unwrap();
        let dissolved = other.since(corps.founded);
        g.staff
            .order(&Order::DissolveCorps { army: dissolved })
            .unwrap();
        let mut came = false;
        g.until("it sets out", |g| {
            came |= g.at(1) == PIER;
            assert!(!came || g.at(1) >= PIER, "after {wait}");
            is_at_sea(g.at(1))
        });
    }
}

/// 져서 물러난 군함은 그 바다가 한 틱 거리여도 호위에서 빠진다. 남은 군함이 잇고, 진 배는 다시 불려 가지 않는다.
#[test]
fn a_beaten_warship_is_not_called_back_to_the_convoy() {
    let mut world: World = grid(WIDTH, 1, 2, 0);
    world.initial_control.fill(Some(side(0)));
    for at in [10, 11] {
        world.initial_control[at] = Some(side(1));
    }
    for at in FIRST..=LAST {
        flood(&mut world, at, &[at - 1, at + 1]);
    }
    // 5와 6 사이만 가깝다. 그다음 칸까지는 멀어, 6에서 오래 싸운다.
    for (from, to, distance) in [(5, 6, 1), (6, 5, 1), (6, 7, 400), (7, 6, 400)] {
        let mut lanes = world.provinces[from].lanes.iter_mut();
        lanes.find(|lane| lane.to == p(to)).unwrap().distance = distance;
    }
    let mut g = Game::on(world, &[(PIER, UnitTypeId(0))], &[FIRST, FIRST, FIRST]);
    // 셋 가운데 하나는 지쳐 있어 닿자마자 진다. 건너는 길에 적 군함 하나가 있다.
    let full = g.own(2).org;
    g.own_mut(2).org = full / 20;
    let mut foe = g.own(2).clone();
    (foe.id, foe.faction, foe.org, foe.location) = (DivisionId(99), side(1), full, p(6));
    g.state.divisions.push(foe);
    let view = g.view();
    g.staff.observe(&view);
    g.escort(&[2, 3, 4], &[1], BEACH).unwrap();
    g.until("one is beaten", |g| g.own(2).retreating);
    for _ in 0..40 {
        for escort in g.staff.escorts() {
            assert_eq!(escort.ships, [DivisionId(3), DivisionId(4)]);
        }
        assert!(g.own(2).retreating || g.own(2).path.is_empty());
        g.step();
    }
}

/// 끊긴 사이에 군함이 모두 졌으면, 다른 명령을 내린 것이 아니라 지쳐서 끝난 것이다.
#[test]
fn an_escort_beaten_while_away_ends_as_beaten() {
    let mut g = Game::new(&[PIER], &[FIRST]);
    g.escort(&[2], &[1], BEACH).unwrap();
    g.until("afloat", |g| is_at_sea(g.at(1)) && g.at(1) > FIRST);
    g.own_mut(2).path.clear();
    (g.own_mut(2).location, g.own_mut(2).org) = (p(FIRST), 0);
    g.restart();
    assert_eq!(g.breaks(), [(vec![1], Unguarded::Worn)]);
}

/// 사단이 아직 배를 타는 동안 진 군함도, 접속이 끊긴 사이에 진 군함도 다시 불려 가지 않는다.
#[test]
fn a_warship_beaten_during_boarding_or_while_away_stays_out() {
    for away in [false, true] {
        let mut world: World = grid(WIDTH, 1, 2, 0);
        world.initial_control.fill(Some(side(0)));
        for at in FIRST..=LAST {
            flood(&mut world, at, &[at - 1, at + 1]);
        }
        for lane in &mut world.provinces[FIRST].lanes {
            lane.distance = if lane.to == p(FIRST + 1) { 1 } else { 400 };
        }
        let mut g = Game::on(world, &[(PIER, UnitTypeId(0))], &[FIRST, FIRST, FIRST]);
        g.escort(&[2, 3, 4], &[1], BEACH).unwrap();
        g.until("boarding", |g| !g.own(1).path.is_empty());
        assert!(g.only().sailing && !is_at_sea(g.at(1)));
        if away {
            // 사단은 다음 바다까지 갔고, 진 군함은 뒤의 바다에 있다.
            g.own_mut(2).org = 0;
            for id in [1, 3, 4] {
                g.own_mut(id).location = p(FIRST + 1);
            }
            let past = g.own_mut(1).path.iter().position(|&at| at == p(FIRST + 1));
            g.own_mut(1).path.drain(..=past.unwrap());
            g.restart();
        } else {
            let full = g.own(2).org;
            let mut foe = g.own(2).clone();
            (foe.id, foe.faction) = (DivisionId(99), side(1));
            g.state.divisions.push(foe);
            g.own_mut(2).org = full / 20;
            g.until("one is beaten", |g| g.own(2).retreating);
            assert!(!is_at_sea(g.at(1)));
            g.remove(99);
        }
        assert_eq!(g.only().ships, [DivisionId(3), DivisionId(4)]);
        g.until("afloat", |g| is_at_sea(g.at(1)));
        let refuge = g.at(2);
        g.until("across", |g| g.at(1) == BEACH);
        assert_eq!(g.at(2), refuge);
    }
}

/// 고른 차례가 뒤죽박죽이고 같은 것이 두 번 들어 있어도, 맡겨 둔 계획은 다시 읽힌다.
#[test]
fn whatever_the_order_they_were_picked_in_it_is_kept() {
    let mut g = Game::new(&[PIER, PIER], &[FIRST, FIRST]);
    g.escort(&[4, 3, 4], &[2, 1, 2], BEACH).unwrap();
    g.step();
    assert_eq!(g.only().ships, [DivisionId(3), DivisionId(4)]);
    assert_eq!(g.only().troops, [DivisionId(1), DivisionId(2)]);
}

/// 앞 번호의 사단을 나중에 호위시켜도 그렇다. 명령과 뷰마다 `check_kept`가 되읽는다.
#[test]
fn escorts_are_kept_in_order_whichever_was_told_first() {
    let mut g = Game::new(&[PIER, PIER, PIER], &[FIRST, FIRST, FIRST]);
    g.escort(&[4], &[3], BEACH).unwrap();
    g.escort(&[6], &[1], BEACH).unwrap();
    g.escort(&[5], &[2], BEACH).unwrap();
    let troops = |g: &Game| -> Vec<_> {
        let all = g.staff.escorts().iter();
        all.map(|e| (e.troops[0].0, e.ships[0].0)).collect()
    };
    assert_eq!(troops(&g), [(1, 6), (2, 5), (3, 4)]);
    for _ in 0..3 {
        g.step();
        assert_eq!(troops(&g), [(1, 6), (2, 5), (3, 4)]);
    }
}

/// 1과 2가 군함 5와 건너는 중에 뒤따라온 3까지 함께 다시 우클릭했다. 바다에서 다시 모이는 중이다. 4는 부두에 남아 있다.
fn gathering_at_sea() -> Game {
    let mut g = Game::new(&[PIER, PIER, PIER, PIER], &[FIRST]);
    g.escort(&[5], &[1, 2], BEACH).unwrap();
    g.until("under way", |g| g.at(1) == FIRST && g.only().sailing);
    g.step();
    g.step();
    g.move_to(3, BEACH);
    g.until("the third follows", |g| g.at(1) == 6);
    g.escort(&[5], &[1, 2, 3], BEACH).unwrap();
    g.step();
    assert_eq!((g.only().gather, g.only().sailing), (p(6), false));
    assert!(is_at_sea(g.at(3)) && g.at(3) != 6);
    g
}

/// 바다에서 모이는 동안 받은 길은 바다에서 끝난다. 그때 군함을 잃어도 바다 한가운데에 서지 않고 저마다 가장 가까운 우리 해안에 내린다.
#[test]
fn who_gathers_at_sea_lands_when_the_escort_ends() {
    type End = (fn(&mut Game), Unguarded);
    let ends: [End; 4] = [
        (
            |g| g.escort(&[5], &[4], BEACH).unwrap(),
            Unguarded::SentAway,
        ),
        (|g| g.move_to(5, FIRST), Unguarded::SentAway),
        (|g| g.recall(5), Unguarded::SentAway),
        (|g| g.own_mut(5).org = 1, Unguarded::Worn),
    ];
    for (end, why) in ends {
        for restarts in [false, true] {
            let mut g = gathering_at_sea();
            end(&mut g);
            if restarts {
                g.restart();
            }
            assert_eq!(g.breaks(), [(vec![1, 2, 3], why)]);
            if restarts {
                g.restart();
            }
            g.wait(120);
            assert_eq!([g.at(1), g.at(2), g.at(3)], [BEACH, BEACH, PIER]);
        }
    }
}

/// 그사이 적의 땅이 된 해안에는 군함 없이 싸워서 내리지 않고, 우리 해안으로 돌아온다. 돌아오는 도중에 거기마저 빼앗기면 바다에 선다.
#[test]
fn who_gathers_at_sea_does_not_fight_alone_for_a_shore_that_was_lost() {
    let mut g = gathering_at_sea();
    g.state.provinces[BEACH].controller = Some(side(1));
    g.step();
    g.recall(5);
    g.until("they come back", |g| g.at(1) == 4);
    g.remove(4); // 부두에 서 있으면 그 칸을 바로 되찾는다
    g.state.provinces[PIER].controller = Some(side(1));
    g.wait(120);
    assert!([1, 2, 3].iter().all(|&id| is_at_sea(g.at(id))));
    assert_eq!(g.state.provinces[BEACH].controller, Some(side(1)));
}

/// 사단 하나의 `X`도 같다. 나머지는 그대로 모여 함께 건넌다.
#[test]
fn who_is_called_off_while_they_gather_at_sea_lands_alone() {
    for id in [1, 3] {
        let mut g = gathering_at_sea();
        g.recall(id);
        let told = g.staff.divisions().iter().any(|d| d.landing());
        assert!(told, "the page tells of it by this");
        let near = if id == 3 { PIER } else { BEACH };
        g.until("it lands", |g| g.at(id) == near);
        let others: Vec<_> = [1, 2, 3].into_iter().filter(|&other| other != id).collect();
        assert_eq!(g.staff.broken_escorts(), []);
        g.until("the others land", |g| {
            others.iter().all(|&id| g.at(id) == BEACH)
        });
    }
}

/// 군단을 바다에 모으고, 그 가운데 `left`를 뺀 나머지를 건너보낸다. 3은 아직 가는 중이고 4는 나중에 그 군단에 든다.
fn crossing_corps(left: &[u32], go: fn(&mut Game, &[u32])) -> Game {
    let mut g = Game::new(&[PIER, PIER, 0, 0], &[5]);
    let divisions = [1, 2, 3].map(DivisionId).to_vec();
    let to = sim::Membership::New;
    g.staff.order(&Order::Assign { divisions, to }).unwrap();
    g.step();
    g.step();
    let army = g.own(1).army.unwrap();
    let gather = Order::MoveArmy {
        army,
        destination: p(5),
    };
    g.staff.order(&gather).unwrap();
    g.until("two are there", |g| g.at(1) == 5 && g.at(2) == 5);
    assert!(!is_at_sea(g.at(3)));
    let troops: Vec<_> = [1, 2, 3]
        .into_iter()
        .filter(|id| !left.contains(id))
        .collect();
    go(&mut g, &troops);
    g.step();
    g.own_mut(4).army = Some(army);
    for _ in 0..200 {
        g.step();
    }
    g
}

fn convoy(g: &mut Game, troops: &[u32]) {
    g.escort(&[5], troops, BEACH).unwrap();
}

/// 바다에 모이던 군단이 모두 떠났으면 그 집결은 끝났다. 내린 사단도, 그 뒤에 나온 사단도 빈 바다로 불려 가지 않는다.
#[test]
fn a_corps_that_has_left_the_sea_is_not_called_back_to_it() {
    let each = |g: &mut Game, troops: &[u32]| troops.iter().for_each(|&id| g.move_to(id, BEACH));
    let next = |g: &mut Game, troops: &[u32]| {
        for &id in troops {
            let (division, destination) = (DivisionId(id), p(BEACH));
            let order = Order::MoveNext {
                division,
                destination,
            };
            g.staff.order(&order).unwrap();
        }
    };
    for go in [convoy, each, next] {
        let mut g = crossing_corps(&[], go);
        assert_eq!([1, 2, 3, 4].map(|id| g.at(id)), [BEACH, BEACH, BEACH, 0]);
        // 모인 것이 아니므로 모였다고 알리지 않는다.
        assert!(g.staff.armies().all(|a| !a.gathered));
    }
}

/// 나머지가 떠난 다음에 남은 하나가 없어지거나 군단에서 빠져도 같다.
#[test]
fn a_corps_whose_last_one_is_gone_is_not_called_back_to_the_sea() {
    fn assign(g: &mut Game, to: sim::Membership) {
        let divisions = vec![DivisionId(3)];
        g.staff.order(&Order::Assign { divisions, to }).unwrap();
    }
    let lost = |g: &mut Game, _: &[u32]| {
        convoy(g, &[1, 2]);
        g.step();
        g.state.divisions.retain(|d| d.id != DivisionId(3));
    };
    let freed = |g: &mut Game, _: &[u32]| {
        convoy(g, &[1, 2]);
        g.step();
        assign(g, sim::Membership::Independent);
    };
    let founds = |g: &mut Game, _: &[u32]| {
        convoy(g, &[1, 2]);
        g.step();
        assign(g, sim::Membership::New);
    };
    let ways: [fn(&mut Game, &[u32]); 3] = [lost, freed, founds];
    for go in ways {
        let g = crossing_corps(&[3], go);
        assert_eq!([1, 2, 4].map(|id| g.at(id)), [BEACH, BEACH, 0]);
    }
}

/// 저마다 직접 명령으로 가고 있는 사단들에게 새로 건 집결은 그대로다. 마치는 대로 거기로 간다.
#[test]
fn a_corps_that_is_called_to_sea_while_all_are_under_way_goes_there() {
    let mut g = Game::new(&[0, 0], &[]);
    let divisions = [1, 2].map(DivisionId).to_vec();
    let to = sim::Membership::New;
    g.staff.order(&Order::Assign { divisions, to }).unwrap();
    g.step();
    g.step();
    let army = g.own(1).army.unwrap();
    for id in [1, 2] {
        g.move_to(id, PIER);
    }
    g.step();
    let destination = p(5);
    let gather = Order::MoveArmy { army, destination };
    g.staff.order(&gather).unwrap();
    g.until("they are there", |g| g.at(1) == 5 && g.at(2) == 5);
}

/// 하나라도 남았으면 군단은 거기에 계속 모인다.
#[test]
fn a_corps_that_left_in_part_still_gathers() {
    let g = crossing_corps(&[3], convoy);
    assert_eq!([3, 4].map(|id| g.at(id)), [5, 5]);
}

/// 떠난 사단 없이 비기만 한 군단은 거기에 계속 모인다. 새로 든 사단이 간다.
#[test]
fn a_corps_that_lost_all_still_gathers() {
    let g = crossing_corps(&[], |g, _| g.state.divisions.retain(|d| d.id.0 > 3));
    assert_eq!(g.at(4), 5);
}

/// 땅에 모이는 집결은 끝나지 않는다. 직접 명령을 마친 사단은 거기로 돌아온다.
#[test]
fn a_corps_that_gathers_on_land_is_still_called_there() {
    let mut g = Game::new(&[0, 0], &[]);
    let divisions = [1, 2].map(DivisionId).to_vec();
    let to = sim::Membership::New;
    g.staff.order(&Order::Assign { divisions, to }).unwrap();
    g.step();
    g.step();
    let army = g.own(1).army.unwrap();
    let destination = p(1);
    let gather = Order::MoveArmy { army, destination };
    g.staff.order(&gather).unwrap();
    for id in [1, 2] {
        g.move_to(id, PIER);
    }
    g.until("they go where they were sent", |g| g.at(1) == PIER);
    g.until("they are back", |g| g.at(1) == 1 && g.at(2) == 1);
}

/// 1과 2는 부두에, 3은 땅 안쪽에 있는 군단을 바다 칸 5에 모으는 중이다. 3은 제자리걸음을 시킨다. 군함은 4다.
fn corps_at_sea() -> (Game, sim::ArmyId) {
    let mut g = Game::new(&[PIER, PIER, 0], &[5]);
    let divisions = [1, 2, 3].map(DivisionId).to_vec();
    let to = sim::Membership::New;
    g.staff.order(&Order::Assign { divisions, to }).unwrap();
    g.step();
    g.step();
    let army = g.own(1).army.unwrap();
    g.gather(army, 5);
    g.held(3, "two are there", |g| g.at(1) == 5 && g.at(2) == 5);
    (g, army)
}

impl Game {
    fn gather(&mut self, army: sim::ArmyId, to: usize) {
        let destination = p(to);
        let order = Order::MoveArmy { army, destination };
        self.staff.order(&order).unwrap();
    }

    /// `id`를 제자리걸음을 시키고 `done`까지 간다.
    fn held(&mut self, id: u32, what: &str, done: fn(&Self) -> bool) {
        for _ in 0..200 {
            if done(self) {
                return;
            }
            self.own_mut(id).progress = 0;
            self.step();
        }
        panic!("{what}: not in 200 ticks");
    }

    /// 지금 낸 명령이 이만큼의 틱 뒤에 닿는다. 그사이 걸어가 버렸으면 서버가 거부할 수 있다.
    fn late(&mut self, ticks: usize) {
        let mut underway = Vec::new();
        for tick in 0..=ticks {
            underway.extend(self.staff.commands());
            let due = if tick == ticks { &underway[..] } else { &[] };
            let orders = due.iter().cloned().map(|order| Command {
                faction: side(0),
                order,
            });
            self.engine
                .step(&mut self.state, &orders.collect::<Vec<_>>());
            let view = self.view();
            self.staff.observe(&view);
        }
    }

    fn wait(&mut self, ticks: usize) {
        for _ in 0..ticks {
            self.step();
        }
    }

    /// 군단의 새 사단이 `at`에 나온다. 다음 뷰부터 보인다.
    fn raise(&mut self, army: sim::ArmyId, at: usize) -> u32 {
        let mut new = self.own(3).clone();
        let last = self.state.divisions.iter().map(|d| d.id.0).max().unwrap();
        (new.id, new.location, new.army) = (DivisionId(last + 1), p(at), Some(army));
        (new.path, new.progress) = (Default::default(), 0);
        new.org = 1000;
        self.state.divisions.push(new);
        last + 1
    }

    /// 군단이 모이는 곳과, 다 모였다는 표시.
    fn rally(&mut self, army: sim::ArmyId) -> (Option<usize>, bool) {
        let army = self.staff.armies().find(|a| a.id == army).unwrap();
        (army.destination.map(|p| p.index()), army.gathered)
    }
}

/// 일부만 건너보내면 나머지는 계속 모이고, 건너간 사단은 내린 데에 선다. 나머지가 다 모이면 모였다고 알리고, 그때도 부르지 않는다.
#[test]
fn a_corps_that_left_in_part_gathers_without_those_who_left() {
    for restarts in [false, true] {
        let (mut g, army) = corps_at_sea();
        g.escort(&[4], &[1, 2], BEACH).unwrap();
        g.held(3, "they land", |g| g.at(1) == BEACH && g.at(2) == BEACH);
        for _ in 0..30 {
            if restarts {
                g.restart();
            }
            g.own_mut(3).progress = 0;
            g.step();
            assert_eq!([1, 2].map(|id| g.at(id)), [BEACH; 2]);
            assert_eq!(g.rally(army), (Some(5), false));
        }
        g.until("the third is there", |g| g.at(3) == 5);
        g.step();
        assert_eq!(g.rally(army), (None, true));
        g.wait(30);
        assert_eq!([1, 2].map(|id| g.at(id)), [BEACH; 2]);
    }
}

/// 건너간 사단이 이미 내려 명령을 마친 뒤에 남은 사단이 없어지거나 빠져도, 부를 사단이 없는 집결은 끝난다. 끊긴 사이에 없어져도 같다.
#[test]
fn a_rally_at_sea_ends_once_nobody_it_calls_is_left() {
    let lost = |g: &mut Game| g.remove(3);
    let lost_while_away = |g: &mut Game| {
        let bytes = g.staff.plans().write(&g.map, side(0));
        g.step(); // 끊긴 뒤에 흐른 틱
        g.remove(3);
        let plans = Plans::read(&g.map, side(0), &bytes).unwrap();
        g.staff = Staff::restart(g.map.clone(), side(0), &g.view(), &[], Some(&plans));
    };
    let taken_out = |g: &mut Game| {
        let (divisions, to) = (vec![DivisionId(3)], sim::Membership::Independent);
        g.staff.order(&Order::Assign { divisions, to }).unwrap();
    };
    let ends: [fn(&mut Game); 3] = [lost, lost_while_away, taken_out];
    for end in ends {
        let (mut g, army) = corps_at_sea();
        g.escort(&[4], &[1, 2], BEACH).unwrap();
        g.held(3, "they land", |g| g.at(1) == BEACH && g.at(2) == BEACH);
        g.own_mut(3).progress = 0;
        g.step();
        g.own_mut(3).progress = 0;
        end(&mut g);
        g.step();
        g.step();
        assert_eq!(g.rally(army), (None, false)); // 모인 것이 아니다
        g.wait(30);
        assert_eq!([1, 2].map(|id| g.at(id)), [BEACH; 2]);
    }
}

/// 바다에 모이는 동안 새로 나온 사단은 나온 곳에서 기다린다. 끊긴 사이에 나왔어도 같다. 그 사단을 기다리느라 집결이 끝나지 않는 일도 없다.
#[test]
fn a_new_division_waits_while_its_corps_gathers_at_sea() {
    for away in [false, true] {
        let (mut g, army) = corps_at_sea();
        let new = if away {
            let bytes = g.staff.plans().write(&g.map, side(0));
            let new = g.raise(army, 0);
            let plans = Plans::read(&g.map, side(0), &bytes).unwrap();
            g.staff = Staff::restart(g.map.clone(), side(0), &g.view(), &[], Some(&plans));
            new
        } else {
            g.raise(army, 0)
        };
        for _ in 0..30 {
            g.own_mut(3).progress = 0;
            g.step();
            assert_eq!((g.at(new), g.rally(army)), (0, (Some(5), false)));
        }
        g.until("the third is there", |g| g.at(3) == 5);
        g.step();
        assert_eq!(g.rally(army), (None, true));
        g.wait(30);
        assert_eq!(g.at(new), 0);
    }
}

/// 다시 부르는 길 셋: 군단을 다시 모으면 모두, 군단에 넣으면 그 사단이, 직접 명령을 `X`로 거두면 그 사단이 바다로 간다.
#[test]
fn who_is_not_called_to_sea_can_be_called_again() {
    let rally_anew = |g: &mut Game, army, _| g.gather(army, 5);
    let put_in = |g: &mut Game, army: sim::ArmyId, id| {
        let founded = g.staff.armies().find(|a| a.id == army).unwrap();
        let to = sim::Membership::Corps(founded.named());
        let divisions = vec![DivisionId(id)];
        g.staff.order(&Order::Assign { divisions, to }).unwrap();
    };
    let call_off = |g: &mut Game, _, id| g.recall(id);
    type Call = fn(&mut Game, sim::ArmyId, u32);
    let calls: [(Call, bool); 4] = [
        (rally_anew, false),
        (put_in, false),
        (rally_anew, true),
        (call_off, true),
    ];
    for (call, sent) in calls {
        let (mut g, army) = corps_at_sea();
        let id = if sent {
            g.move_to(1, 0); // 가는 길에 다시 부른다
            1
        } else {
            g.raise(army, 0)
        };
        g.held(3, "one is away", |g| {
            g.at(1) != 5 || g.state.divisions.len() > 7
        });
        g.step();
        assert_ne!(g.at(id), 5);
        call(&mut g, army, id);
        for _ in 0..200 {
            g.own_mut(3).progress = 0;
            g.step();
        }
        assert_eq!(g.at(id), 5);
    }
}

/// 다 모인 군단이 바다에서 기다리는 동안에도, 그 뒤에 나온 사단은 부르지 않은 것으로 알린다. 모두 떠나거나 내리면 그친다.
#[test]
fn who_comes_while_the_corps_lies_at_sea_is_told_of() {
    let lies = |g: &mut Game, army: sim::ArmyId| {
        let told = proto::staff::plan_message(&mut g.staff); // 화면이 받는 것도 같다
        let told = told.armies.iter().find(|a| a.id == army.0).unwrap().lies_at;
        let army = g.staff.armies().find(|a| a.id == army).unwrap();
        assert_eq!(told, army.lies_at.map(|p| p.0));
        army.lies_at.map(|p| p.index())
    };
    let (mut g, army) = corps_at_sea();
    assert_eq!((lies(&mut g, army), g.staff.uncalled()), (None, vec![]));
    for _ in 0..40 {
        g.step();
    }
    assert_eq!((g.at(3), lies(&mut g, army)), (5, Some(5)));
    let new = g.raise(army, 0);
    g.step();
    assert_eq!(g.staff.uncalled(), [DivisionId(new)]);
    // 다시 접속해도 그대로다.
    g.restart();
    assert_eq!(
        (lies(&mut g, army), g.staff.uncalled()),
        (Some(5), vec![DivisionId(new)])
    );
    // 하나만 내려도 나머지는 기다린다. 남은 사단이 없으면 그친다.
    g.move_to(1, BEACH);
    assert_eq!(lies(&mut g, army), Some(5));
    g.move_to(2, BEACH);
    g.move_to(3, BEACH);
    assert_eq!((lies(&mut g, army), g.staff.uncalled()), (None, vec![]));
}

/// 다 모인 다음 하던 작전을 잇는 군단은 바다에서 명령을 기다리는 것이 아니다. 새 사단도 그 작전을 따른다.
#[test]
fn a_corps_that_goes_on_with_its_operation_does_not_lie_at_sea() {
    let (mut g, army) = corps_at_sea();
    let task = staff::Task::Occupy(vec![p(0), p(PIER)]);
    let order_id = 1;
    let queue = Order::Queue {
        army,
        order_id,
        task,
    };
    g.staff.order(&queue).unwrap();
    g.staff.order(&Order::Start { army }).unwrap();
    g.gather(army, 5);
    for _ in 0..60 {
        g.step();
    }
    let on = g.staff.armies().any(|a| a.gathered && a.running);
    assert!(on, "하던 작전을 잇지 않는다");
    g.raise(army, 0);
    for _ in 0..5 {
        assert!(g.staff.armies().all(|a| a.lies_at.is_none()));
        assert!(g.staff.uncalled().is_empty());
        g.step();
    }
}

/// 땅에 모인 군단은 사단 하나가 바다에 서 있어도 바다에 모인 것이 아니다. 뭍으로 다시 모으면 바다에서 기다리던 것도 잊는다.
#[test]
fn a_corps_that_gathered_on_land_lies_nowhere() {
    let (mut g, army) = corps_at_sea();
    let quiet = |g: &mut Game| {
        assert!(g.staff.uncalled().is_empty());
        assert!(g.staff.armies().all(|a| a.lies_at.is_none()));
    };
    for _ in 0..40 {
        g.step();
    }
    assert!(g.staff.armies().any(|a| a.lies_at.is_some()));
    g.gather(army, PIER);
    for _ in 0..60 {
        quiet(&mut g);
        g.step();
    }
    assert!(g.staff.armies().any(|a| a.gathered));
    g.move_to(1, 5);
    for _ in 0..40 {
        g.step();
        quiet(&mut g);
    }
    assert_eq!((g.at(1), g.at(2)), (5, PIER));
}

/// 직접 명령이 없는 사단의 `X`는 아무 일도 하지 않는다. 기다리는 사단도 그대로 기다린다.
#[test]
fn nothing_is_called_back_that_has_no_order_of_its_own() {
    let (mut g, army) = corps_at_sea();
    let new = g.raise(army, 0);
    g.step();
    g.recall(new);
    for _ in 0..30 {
        g.own_mut(3).progress = 0;
        g.step();
    }
    assert_eq!(g.at(new), 0);
}

/// 바다를 거쳐 해안까지 이은 집결은 끝까지 그 사단들의 일이다. 해안으로 가는 동안 나온 사단이 혼자 뒤따라 건너지 않는다.
#[test]
fn a_new_division_does_not_follow_a_rally_that_went_by_sea() {
    let (mut g, army) = corps_at_sea();
    let destination = p(BEACH);
    let order = Order::MoveArmyNext { army, destination };
    g.staff.order(&order).unwrap();
    g.until("they go on", |g| g.at(1) == 6);
    assert_eq!(g.rally(army), (Some(BEACH), false));
    let new = g.raise(army, 0);
    g.restart(); // 뷰에서 처음 보는 것과 같다
    g.until("they are over", |g| {
        [1, 2, 3].iter().all(|&id| g.at(id) == BEACH)
    });
    g.wait(30);
    assert_eq!(g.at(new), 0);
    // 땅에서 시작했어도 바다에 닿은 다음부터는 같다.
    let mut g = Game::new(&[1, 1, 0], &[5]);
    let divisions = [1, 2].map(DivisionId).to_vec();
    let to = sim::Membership::New;
    g.staff.order(&Order::Assign { divisions, to }).unwrap();
    g.step();
    g.step();
    let army = g.own(1).army.unwrap();
    g.gather(army, PIER);
    let destination = p(5);
    let order = Order::MoveArmyNext { army, destination };
    g.staff.order(&order).unwrap();
    let early = g.raise(army, 0); // 땅에 모이는 동안 나온 사단은 부른다
    g.until("they put to sea", |g| g.at(1) == 3);
    assert_eq!(g.at(early), 3);
    let late = g.raise(army, 0);
    g.until("they are there", |g| g.at(1) == 5 && g.at(early) == 5);
    g.wait(30);
    assert_eq!(g.at(late), 0);
}

/// 저마다 직접 명령으로 가던 사단들에게 새로 건 집결은, 가는 길에 하나를 잃어도 남은 사단을 부른다.
#[test]
fn a_rally_called_while_all_are_under_way_outlasts_a_loss() {
    let (mut g, army) = corps_at_sea();
    for id in [1, 2, 3] {
        g.move_to(id, PIER);
    }
    g.gather(army, 4);
    g.step();
    g.remove(2);
    g.until("the others are there", |g| g.at(1) == 4 && g.at(3) == 4);
}

/// 바다에 있는 사단을 갈 수 없는 데로 보내면 거부하고, 하던 건너기는 그대로 잇는다.
#[test]
fn a_way_that_is_not_there_does_not_end_the_crossing() {
    let mut world = grid(WIDTH, 1, 2, 0);
    world.initial_control.fill(Some(side(0)));
    world.initial_control[11] = Some(side(1));
    for at in FIRST..=LAST {
        flood(&mut world, at, &[at - 1, at + 1]);
    }
    // 마지막 칸은 어디에서도 갈 수 없다.
    world.provinces[10].edges.retain(|e| e.to != p(11));
    world.provinces[11].edges.clear();
    let unit = UnitTypeId(0);
    let mut g = Game::on(world, &[(PIER, unit), (PIER, unit)], &[FIRST]);
    g.escort(&[3], &[1, 2], BEACH).unwrap();
    g.until("they are on the water", |g| is_at_sea(g.at(1)));
    let before = g.staff.escorts().to_vec();
    assert_eq!(g.escort(&[3], &[1, 2], 11), Err(Refusal::NoPath));
    assert_eq!(g.staff.escorts(), before);
    g.until("they landed", |g| g.at(1) == BEACH && g.at(2) == BEACH);
}

/// 몇이 이미 바다에 있으면 뭍에 남은 사단도 모이는 바다로 먼저 와서 함께 건넌다. 뭍에 더 많으면 그 해안의 앞바다에서 모인다.
#[test]
fn those_on_land_come_to_the_sea_where_the_others_are() {
    // (사단이 선 곳, 모이는 바다)
    let ways: [(&[usize], usize); 4] = [
        (&[6, 6, PIER], 6),
        (&[6, 6, 0], 6),
        (&[6, PIER, PIER], FIRST),
        (&[6, PIER, 0], FIRST), // 먼 데서 걸어올 사단도 같은 부두에서 탄다
    ];
    for (troops, gather) in ways {
        let mut g = Game::new(troops, &[4]);
        g.escort(&[4], &[1, 2, 3], BEACH).unwrap();
        let escort = g.only();
        assert_eq!((escort.gather, escort.waters), (p(gather), p(gather)));
        assert_eq!(escort.troops.len(), 3);
        g.until("they set out", |g| g.only().sailing);
        let all = |g: &Game| [1, 2, 3, 4].map(|id| g.at(id));
        assert_eq!(all(&g), [gather; 4], "{troops:?}");
        g.until("all are ashore", |g| {
            for id in [1, 2, 3] {
                let covered = !is_at_sea(g.at(id)) || g.at(4) == g.at(id);
                assert!(covered, "{troops:?}: {id} at {}", g.at(id));
            }
            [1, 2, 3].iter().all(|&id| g.at(id) == BEACH)
        });
    }
}

/// 군함이 멀면 뭍의 사단은 배를 탈 해안에서 기다린다. 군함보다 먼저 바다에 나가 서 있지 않는다. 도중에 다시 접속해도 같다.
#[test]
fn those_on_land_wait_there_until_the_warships_are_near() {
    // (사단이 선 곳, 군함이 선 곳, 모이는 바다)
    let ways: [(&[usize], &[usize], usize); 4] = [
        (&[4, PIER, 0], &[LAST], FIRST),
        (&[4, PIER, PIER], &[FIRST, LAST], FIRST),
        (&[5, 5, PIER], &[LAST], 5),
        (&[5, 5, 0], &[LAST], 5),
    ];
    for (troops, ships, gather) in ways {
        for restarts in [false, true] {
            let mut g = Game::new(troops, ships);
            let ids: Vec<u32> = (4..).take(ships.len()).collect();
            g.escort(&ids, &[1, 2, 3], BEACH).unwrap();
            assert_eq!(g.only().gather, p(gather));
            let from_land = [2, 3].into_iter().filter(|&id| !is_at_sea(g.at(id)));
            let from_land: Vec<_> = from_land.collect();
            let (mut waited, mut last) = (0, None);
            let (mut met, mut stood) = (false, Vec::new());
            let walks = troops.contains(&0);
            for tick in 0..400 {
                if g.only().sailing {
                    last = Some(tick);
                    break;
                }
                if restarts && tick % 7 == 3 {
                    g.restart();
                }
                for &id in &from_land {
                    let there = ids.iter().all(|&ship| g.at(ship) == gather);
                    assert!(g.at(id) != gather || there, "{troops:?}: {id} at {tick}");
                    waited += u32::from(g.at(id) == PIER && g.own(id).path.is_empty());
                }
                // 부두에서 기다리던 사단은 마지막 군함과 같은 틱에 닿는다. 더 늦게 걸어올 사단이 있으면 그 사단을 기다린다.
                if !met && ids.iter().all(|&ship| g.at(ship) == gather) {
                    met = true;
                    let late = stood.iter().filter(|&&id| g.at(id) != gather).count();
                    assert!(
                        restarts || walks || late == 0,
                        "{troops:?}: {late} at {tick}"
                    );
                }
                let stands = |id: &u32| g.at(*id) == PIER && g.own(*id).path.is_empty();
                if tick > 1 && !met {
                    stood.extend(from_land.iter().copied().filter(stands));
                }
                g.step();
            }
            assert!(last.is_some() && waited > 0, "{troops:?} {waited}");
            assert_eq!(g.only().troops.len(), 3);
            g.until("all are ashore", |g| {
                [1, 2, 3].iter().all(|&id| g.at(id) == BEACH)
            });
        }
    }
}

/// 거기서 기다리는 사단을 군단이 제자리로 데려가지 않는다. 모이는 곳이 바다여도 그렇다.
#[test]
fn those_who_wait_on_the_shore_are_not_led_away_by_their_corps() {
    for restarts in [false, true] {
        let mut g = Game::new(&[4, PIER, PIER], &[LAST]);
        let divisions = [1, 2, 3].map(DivisionId).to_vec();
        let to = sim::Membership::New;
        g.staff.order(&Order::Assign { divisions, to }).unwrap();
        g.step();
        g.step();
        let army = g.own(2).army.unwrap();
        let destination = p(1);
        g.staff
            .order(&Order::MoveArmy { army, destination })
            .unwrap();
        g.escort(&[4], &[1, 2, 3], BEACH).unwrap();
        let mut waited = 0;
        g.until("they set out", |g| {
            let came = g.at(2) == PIER;
            waited += u32::from(came);
            assert!(waited == 0 || g.at(2) >= PIER, "at {}", g.at(2));
            g.only().sailing
        });
        assert!(waited > 5);
        if restarts {
            g.restart();
        }
        assert_eq!(g.only().troops.len(), 3);
    }
}

/// 배를 탈 해안에서 기다리던 중에 `X`를 누르거나 군함을 돌리면 그 자리에 선다.
#[test]
fn who_waits_on_the_shore_stays_there_when_the_escort_ends() {
    let ends: [fn(&mut Game); 2] = [|g| g.move_to(4, LAST), |g| g.recall(2)];
    for end in ends {
        for restarts in [false, true] {
            let mut g = Game::new(&[4, 1, 1], &[LAST]);
            g.escort(&[4], &[1, 2, 3], BEACH).unwrap();
            g.until("it waits", |g| g.at(2) == PIER && g.own(2).path.is_empty());
            if restarts {
                g.restart();
            }
            end(&mut g);
            g.wait(60);
            assert_eq!((g.at(2), g.own(2).path.len()), (PIER, 0));
        }
    }
}

/// 바다가 넓은 판. 우리 땅 0~2, 바다 3~20, 건너편 21~23. `far`면 건너편 21도 우리 땅이고, 나머지는 적의 땅이다.
fn wide(troops: &[usize], ship: usize, far: bool) -> Game {
    let mut world = grid(24, 1, 2, 0);
    world.initial_control.fill(Some(side(0)));
    world.initial_control[21..].fill(Some(side(1)));
    if far {
        world.initial_control[21] = Some(side(0));
    }
    for at in FIRST..=20 {
        flood(&mut world, at, &[at - 1, at + 1]);
    }
    let troops: Vec<_> = troops.iter().map(|&at| (at, UnitTypeId(0))).collect();
    Game::on(world, &troops, &[ship])
}

/// 군함이 멀면 이미 바다에 있던 사단도 가까운 우리 해안에 내려 기다리다가, 군함이 닿을 때에 맞춰 다시 탄다. 가까우면 바다에서 기다린다.
#[test]
fn those_at_sea_wait_ashore_when_the_warships_are_far() {
    for (ship, lands) in [(20, true), (6, false)] {
        for restarts in [false, true] {
            let mut g = wide(&[4, PIER, PIER, PIER], ship, false);
            g.escort(&[5], &[1, 2, 3, 4], 21).unwrap();
            let (mut rested, mut alone) = (0, 0);
            g.until("they set out", |g| {
                rested += u32::from(g.at(1) == PIER);
                alone += u32::from(is_at_sea_of(g, 1) && g.at(5) != g.at(1));
                g.only().sailing
            });
            assert_eq!(rested > 0, lands, "{ship}: {rested}");
            assert!(!lands || alone < rested, "{alone} {rested}");
            assert_eq!([1, 2, 3, 4, 5].map(|id| g.at(id)), [FIRST; 5]);
            g.step(); // 떠나라는 이동이 서버에 닿는다
            if restarts {
                g.restart();
            }
            g.wait(400); // 바다가 넓다
            g.until("all are ashore", |g| {
                [1, 2, 3, 4].iter().all(|&id| g.at(id) == 21)
            });
        }
    }
}

/// 기다릴 해안은 보급이 닿는 곳이 먼저고, 거리가 같으면 적과 맞닿지 않은 곳이다. 두 해안(부두와 21)은 4에서 똑같이 두 칸이다.
#[test]
fn who_waits_ashore_does_so_where_supply_gets_to_and_no_enemy_is() {
    for (hubs, shore) in [
        (&[PIER][..], PIER),
        (&[21], 21),
        (&[PIER, 21], 21),
        (&[], 21),
    ] {
        let mut world = grid(24, 1, 2, 0);
        world.initial_control.fill(Some(side(0)));
        world.initial_control[1] = Some(side(1)); // 부두에 맞닿은 적의 땅
        world.initial_control[23] = Some(side(1));
        for at in FIRST..=20 {
            let beside: &[usize] = if at == 5 { &[21] } else { &[] };
            flood(&mut world, at, &[&[at - 1, at + 1], beside].concat());
        }
        let unit = UnitTypeId(0);
        let mut g = Game::on(world, &[(4, unit), (4, unit)], &[20]);
        for (at, province) in g.state.provinces.iter_mut().enumerate() {
            (province.hub, province.factory) = (u8::from(hubs.contains(&at)), 0);
        }
        g.step();
        g.escort(&[3], &[1, 2], 1).unwrap();
        g.until("they land", |g| !is_at_sea_of(g, 1));
        assert_eq!([1, 2].map(|id| g.at(id)), [shore; 2], "{hubs:?}");
    }
}

/// 다시 접속해도 내리러 가던 사단은 그대로 내리고, 기다리던 사단은 그대로 기다린다.
#[test]
fn a_restart_does_not_call_back_who_waits_ashore() {
    for restart in [1, 5, 10, 20, 40] {
        let mut g = wide(&[4, PIER, PIER, PIER], 20, false);
        g.escort(&[5], &[1, 2, 3, 4], 21).unwrap();
        g.wait(restart);
        g.restart();
        let mut rested = 0;
        g.until("they set out", |g| {
            rested += u32::from(g.at(1) == PIER);
            g.only().sailing
        });
        assert!(rested > 0);
        assert_eq!(g.only().troops.len(), 4);
    }
}

/// 내릴 해안에서 목적지까지 걸어갈 수 있으면 군함을 기다리지 않고 그대로 간다. 다 와서 되돌아 나오지 않는다.
#[test]
fn who_lands_beside_the_goal_goes_on_without_the_warships() {
    let mut g = wide(&[4, 4, 21], 20, true);
    g.escort(&[4], &[1, 2, 3], 1).unwrap();
    assert_eq!(g.only().troops, [DivisionId(3)]);
    g.until("they are there", |g| g.at(1) == 1 && g.at(2) == 1);
    g.wait(60);
    assert_eq!([1, 2].map(|id| g.at(id)), [1; 2]);
}

/// 군함이 곁에 있어도 뭍의 사단이 멀리서 걸어오면, 바다의 사단은 내려서 기다리다가 그 사단이 닿을 때에 맞춰 다시 탄다. 배를 탈 해안에 먼저
/// 와 있던 사단도 그때까지 뭍에 있는다. 가까이서 오면 바다에서 기다린다.
#[test]
fn those_at_sea_wait_ashore_for_who_walks_from_afar() {
    // 뭍 0~9, 바다 10~14, 적의 땅 15. 9가 배를 탈 해안이다.
    for (from, lands) in [(0, true), (8, false)] {
        for restarts in [false, true] {
            let mut world = grid(16, 1, 2, 0);
            world.initial_control.fill(Some(side(0)));
            world.initial_control[15] = Some(side(1));
            for at in 10..15 {
                flood(&mut world, at, &[at - 1, at + 1]);
            }
            let troops = [10, 10, 9, from].map(|at| (at, UnitTypeId(0)));
            let mut g = Game::on(world, &troops, &[10]);
            g.escort(&[5], &[1, 2, 3, 4], 15).unwrap();
            assert_eq!(g.only().gather, p(10));
            let (mut ashore, mut bare, mut tick) = (0, 0, 0);
            g.until("they set out", |g| {
                tick += 1;
                ashore += u32::from(g.at(1) == 9);
                bare += u32::from(tick > 1 && g.at(3) == 10 && g.at(4) != 10);
                g.only().sailing
            });
            assert_eq!(ashore > 0, lands, "{from}: {ashore}");
            assert_eq!([1, 2, 3, 4, 5].map(|id| g.at(id)), [10; 5]);
            // 먼저 나온 사단이 바다에 서 있는 것은 몇 틱뿐이다.
            assert!(bare < 5, "{from}: {bare}");
            if restarts {
                g.step();
                g.restart();
            }
            g.until("all are ashore", |g| (1..=4).all(|id| g.at(id) == 15));
        }
    }
}

/// 걸어오던 사단이 모이는 바다까지 갈 수 없게 되면, 나머지는 그 사단을 영영 기다리지 않고 떠난다. 무너져 물러나거나, 배를 탈 해안을 적이
/// 차지해 거기서 싸우는 것이다.
#[test]
fn nobody_waits_for_who_cannot_come_any_more() {
    // 섬 0~3에서 넷째가 걸어온다. 배를 탈 해안은 3이다. 바다 4~8, 부두 9, 바다 10~12, 적의 땅 13. 8은 10과도 닿는다.
    let take_shore = |g: &mut Game| {
        for d in g
            .state
            .divisions
            .iter_mut()
            .filter(|d| d.faction == side(1))
        {
            d.location = p(3);
        }
        g.state.provinces[3].controller = Some(side(1));
    };
    let ends: [&dyn Fn(&mut Game); 2] = [
        &|g| {
            let d = g.own_mut(4);
            (d.retreating, d.org, d.progress) = (true, 0, 0);
            d.path = [p(0)].into();
        },
        // 지쳐서 그 앞에 멈춰 선다. 섬에는 보급이 없어 조직력이 돌아오지 않는다.
        &|g| {
            take_shore(g);
            g.own_mut(4).org = 100;
        },
    ];
    for end in ends {
        for restarts in [false, true] {
            let mut world = grid(14, 1, 2, 0);
            world.initial_control.fill(Some(side(0)));
            world.initial_control[13] = Some(side(1));
            for at in (4..=8).chain(10..=12) {
                let beside: &[usize] = if at == 8 {
                    &[7, 9, 10]
                } else {
                    &[at - 1, at + 1]
                };
                flood(&mut world, at, beside);
            }
            let troops = [10, 9, 9, 0].map(|at| (at, UnitTypeId(0)));
            let mut g = Game::on(world, &troops, &[10]);
            g.escort(&[5], &[1, 2, 3, 4], 13).unwrap();
            assert_eq!((g.only().gather, g.only().troops.len()), (p(10), 4));
            g.until("it is on its way", |g| g.at(4) == 1);
            assert_eq!([g.at(2), g.at(3)], [9; 2]);
            end(&mut g);
            g.step();
            if restarts {
                g.restart();
            }
            g.until("the others set out", |g| {
                g.staff.escorts().iter().any(|e| e.sailing)
            });
            assert_eq!(g.only().troops, [1, 2, 3].map(DivisionId));
        }
    }
}

impl Game {
    /// 적의 사단을 모두 `at`에 두고 그 칸도 적의 것으로 한다.
    fn foes_at(&mut self, at: usize) {
        let foes = self.state.divisions.iter_mut();
        for d in foes.filter(|d| d.faction == side(1)) {
            d.location = p(at);
        }
        self.state.provinces[at].controller = Some(side(1));
    }

    /// 적의 사단을 모두 지치게 한다. 곧 진다.
    fn tire_foes(&mut self) {
        let foes = self.state.divisions.iter_mut();
        for d in foes.filter(|d| d.faction == side(1)) {
            d.org = 100;
        }
    }

    /// 싸우는 칸에서 참모가 이 사단을 불러내지 않는다: 져서 물러나는 것 말고는 나올 길을 주지 않는다.
    fn fights_on(&mut self, id: u32) {
        let mut all = self.staff.divisions().iter();
        let d = all.find(|d| d.id == DivisionId(id)).unwrap();
        if d.entered_from.is_some() && !d.retreating {
            assert_eq!((d.assignment, d.path.len()), (Assignment::Manual, 0));
        }
        let d = self.own(id);
        assert!(d.entry.is_none() || d.retreating || d.path.is_empty());
    }

    /// 칸 `at`에 들어가 싸우는 중으로 한다.
    fn fights_at(&mut self, id: u32, from: usize, at: usize) {
        let tick = self.state.tick;
        let d = self.own_mut(id);
        (d.location, d.progress) = (p(at), 0);
        d.path.clear();
        d.entry = Some(sim::Entry {
            from: p(from),
            tick,
        });
    }
}

/// 섬 0~3에서 넷째가 2에서 걸어오고, 나머지는 바다 10에서 모인다. 군함은 12에서 온다. 배를 탈 해안은 3이다. `two`면 0에서도 탈 수 있다. 13은 적의 땅이다.
fn island(two: bool) -> Game {
    let mut world = grid(14, 1, 2, 0);
    world.initial_control.fill(Some(side(0)));
    world.initial_control[13] = Some(side(1));
    for at in 4..=12 {
        let beside: &[usize] = if two && at == 4 {
            &[0, 3, 5]
        } else {
            &[at - 1, at + 1]
        };
        flood(&mut world, at, beside);
    }
    let troops = [10, 10, 10, 2].map(|at| (at, UnitTypeId(0)));
    let mut g = Game::on(world, &troops, &[12]);
    g.escort(&[5], &[1, 2, 3, 4], 13).unwrap();
    assert_eq!((g.only().gather, g.only().troops.len()), (p(10), 4));
    g.wait(2);
    assert_eq!((g.at(4), &g.own(4).path), (2, &[p(3)].into()));
    g
}

/// 뭍에서 모이다가 그 해안을 빼앗기면 치러 들어가지 않는다. 호위를 거두고 까닭을 알린다. 직접 우클릭한 사단은 들어가 싸운다.
#[test]
fn nobody_storms_the_shore_where_they_were_to_gather() {
    for restarts in [false, true] {
        let mut g = Game::new(&[0, 0], &[LAST]);
        g.escort(&[3], &[1, 2], BEACH).unwrap();
        g.until("they are near", |g| g.at(1) == 1);
        g.foes_at(PIER);
        if restarts {
            g.restart();
        }
        assert_eq!(g.breaks(), [(vec![1, 2], Unguarded::ShoreLost)]);
        assert_eq!(g.staff.escorts(), []);
        for _ in 0..60 {
            g.step();
            assert!([1, 2].iter().all(|&id| g.at(id) < PIER));
        }
        g.move_to(1, PIER);
        g.until("it fights", |g| g.at(1) == PIER);
    }
}

/// 함께 갈 사단이 모두 멈추면 군함도 선다. 지키던 함대는 제자리로 돌아간다. 함대의 `X`와 같다.
#[test]
fn the_fleet_does_not_go_on_to_where_nobody_gathers() {
    for watching in [false, true] {
        for by_hand in [false, true] {
            let mut g = Game::new(&[0, 0], &[LAST]);
            if watching {
                let watch = Order::WatchFleet { fleet: 1, on: true };
                g.staff.order(&watch).unwrap();
            }
            g.escort(&[3], &[1, 2], BEACH).unwrap();
            g.until("the fleet is under way", |g| g.at(3) == 7);
            if by_hand {
                let recall = Order::RecallFleet { fleet: 1 };
                g.staff.order(&recall).unwrap();
            } else {
                g.foes_at(PIER);
            }
            g.breaks();
            g.wait(60);
            let stands = if watching { LAST } else { 7 };
            assert_eq!((g.at(3), g.own(3).path.len()), (stands, 0));
            assert!([1, 2].iter().all(|&id| g.at(id) < PIER));
        }
    }
}

/// 돌아가라는 명령이 늦게 닿아도 빼앗긴 해안으로 들어가지 않고, 한 번만 알린다.
#[test]
fn who_goes_round_does_so_though_the_order_is_late() {
    let mut g = island(true);
    g.foes_at(3);
    g.step();
    let mut told = g.broken().len();
    g.late(3);
    g.until("it is at the other shore", |g| {
        told += g.broken().len();
        assert_ne!(g.at(4), 3);
        g.at(4) == 0
    });
    assert_eq!(told, 1);
}

/// 바다에서 모이면 걸어오던 사단만 멈추고, 나머지는 그 사단을 기다리지 않고 건넌다.
#[test]
fn who_has_no_other_shore_stops_and_the_others_cross() {
    let mut g = island(false);
    g.foes_at(3);
    assert_eq!(g.breaks(), [(vec![4], Unguarded::ShoreLost)]);
    assert_eq!(g.only().troops, [1, 2, 3].map(DivisionId));
    g.until("the others set out", |g| g.only().sailing);
    for _ in 0..60 {
        g.step();
        assert_eq!((g.at(4), g.own(4).path.len()), (2, 0));
    }
}

/// 다른 우리 해안에서도 탈 수 있으면 그리로 돌아가 함께 건넌다.
#[test]
fn who_has_another_shore_boards_there() {
    let mut g = island(true);
    g.foes_at(3);
    let (mut boarded, mut told) = (None, Vec::new());
    g.until("they set out together", |g| {
        told.extend(g.broken());
        assert_ne!(g.at(4), 3);
        if g.at(4) < 3 {
            boarded = Some(g.at(4));
        }
        g.staff.escorts().iter().any(|e| e.sailing)
    });
    assert_eq!(boarded, Some(0));
    assert_eq!(told, [(vec![4], Unguarded::ShoreLost)]); // 돌아간다고 한 번 알린다
    assert_eq!(g.only().troops.len(), 4);
}

/// 다른 해안으로 돌아간 사단도 군함이 멀면 거기서 기다린다. 먼저 바다에 나가면 군함 없이 떠 있게 된다.
#[test]
fn who_goes_round_waits_ashore_for_a_far_fleet() {
    let mut world = grid(31, 1, 2, 0);
    world.initial_control.fill(Some(side(0)));
    world.initial_control[30] = Some(side(1));
    for at in 4..=29 {
        let beside: &[usize] = if at == 4 {
            &[0, 3, 5]
        } else {
            &[at - 1, at + 1]
        };
        flood(&mut world, at, beside);
    }
    let troops = [6, 6, 6, 2].map(|at| (at, UnitTypeId(0)));
    let mut g = Game::on(world, &troops, &[29]);
    g.escort(&[5], &[1, 2, 3, 4], 30).unwrap();
    g.wait(2);
    g.foes_at(3);
    assert_eq!(g.breaks(), [(vec![4], Unguarded::ShoreLost)]);
    let mut waited = 0;
    g.until("it is aboard", |g| {
        waited += u32::from(g.at(4) == 0 && g.own(4).path.is_empty());
        g.at(4) == 4
    });
    assert!(waited > 5, "{waited}");
}

/// 군단이 해체된 것을 본 바로 그 틱에 해안을 빼앗겨도, 돌아가라는 명령을 그 틱에 낸다.
#[test]
fn who_loses_the_shore_as_a_corps_is_dissolved_is_turned_at_once() {
    let mut g = island(true);
    let (divisions, to) = (vec![DivisionId(1)], sim::Membership::New);
    g.staff.order(&Order::Assign { divisions, to }).unwrap();
    g.wait(2);
    g.escort(&[5], &[1, 2, 3, 4], 13).unwrap();
    let army = g.own(1).army.unwrap();
    // 다른 브라우저가 해체해서, 참모는 뷰에서야 안다.
    let corps = g.state.armies.iter().find(|a| a.id == army).unwrap();
    let dissolve = Command {
        faction: side(0),
        order: sim::Order::DissolveCorps {
            army: army.since(corps.founded),
        },
    };
    g.foes_at(3);
    g.engine.step(&mut g.state, &[dissolve]);
    let view = g.view();
    g.staff.observe(&view);
    assert!(g.view().armies.iter().all(|a| a.id != army));
    assert_eq!(g.broken(), [(vec![4], Unguarded::ShoreLost)]);
    let turn = sim::Order::March {
        division: DivisionId(4),
        path: vec![p(1), p(0)],
        afresh: false,
    };
    assert!(g.staff.commands().contains(&turn));
}

/// 이미 들어가 싸우는 사단을 이기기도 전에 배에 태우지 않는다. 다른 해안이 있어도 같다.
#[test]
fn who_fights_for_the_shore_is_not_taken_aboard() {
    for (two, restarts) in [(false, false), (false, true), (true, false)] {
        let mut g = island(two);
        g.foes_at(3);
        g.fights_at(4, 2, 3);
        g.own_mut(4).org = 600; // 둘을 이기지 못한다
        if restarts {
            g.restart();
        }
        assert_eq!(g.breaks(), [(vec![4], Unguarded::ShoreLost)]);
        let mut beaten = false;
        g.until("the others set out", |g| {
            beaten |= g.at(4) == 2;
            g.fights_on(4);
            assert!(g.at(4) <= 3);
            g.only().sailing
        });
        g.until("it is beaten", |g| {
            g.fights_on(4);
            beaten || g.at(4) == 2
        });
        assert_eq!(g.own(4).org / 100, 0); // 걸어 나온 것이 아니라 싸우다 무너졌다
        assert_eq!(g.only().troops, [1, 2, 3].map(DivisionId));
    }
}

/// 뭍에서 모이던 해안에 이미 들어가 싸우고 있어도 거기 모인 것으로 치지 않는다.
#[test]
fn who_fights_where_they_were_to_gather_is_not_gathered() {
    let mut g = Game::new(&[0, 0], &[FIRST]);
    g.escort(&[3], &[1, 2], BEACH).unwrap();
    g.until("they are near", |g| g.at(1) == 1);
    g.foes_at(PIER);
    g.fights_at(1, 1, PIER);
    assert_eq!(g.breaks(), [(vec![1, 2], Unguarded::ShoreLost)]);
    assert_eq!(g.staff.escorts(), []);
    g.until("it is beaten", |g| {
        g.fights_on(1);
        g.at(1) == 1
    });
    assert_eq!(g.own(1).org / 100, 0); // 걸어 나온 것이 아니라 싸우다 무너졌다
    assert_eq!(g.at(2), 1);
}

/// 해안을 빼앗긴 것을 보기 전에 들어가 싸우고 있었으면 그 싸움을 끝까지 한다. 이기면 해안을 되찾는다. 어디서 모이든, 군함까지 함께
/// 잃어 호위를 거두든, 군단에 들었든, 도중에 다시 접속하든 같다.
#[test]
fn who_is_in_the_fight_already_wins_the_shore_back() {
    for (fleet_leaves, corps, restarts) in [
        (false, false, 0),
        (false, true, 0),
        (false, false, 1),
        (false, false, 2),
        (true, false, 0),
        (true, true, 0),
    ] {
        let mut g = Game::new(&[0, 0], &[FIRST]);
        if corps {
            let divisions = [1, 2].map(DivisionId).to_vec();
            let to = sim::Membership::New;
            g.staff.order(&Order::Assign { divisions, to }).unwrap();
            g.step();
            g.step();
        }
        g.escort(&[3], &[1, 2], BEACH).unwrap();
        g.until("they are near", |g| g.at(1) == 1);
        g.foes_at(PIER);
        g.tire_foes();
        g.fights_at(1, 1, PIER);
        if restarts == 1 {
            g.restart();
        }
        if fleet_leaves {
            g.move_to(3, 7);
        }
        let why = match fleet_leaves {
            true => Unguarded::SentAway,
            false => Unguarded::ShoreLost,
        };
        assert_eq!(g.breaks(), [(vec![1, 2], why)]);
        if restarts == 2 {
            g.restart();
        }
        g.until("the shore is ours again", |g| {
            g.fights_on(1);
            assert_eq!(g.at(1), PIER);
            g.state.provinces[PIER].controller == Some(side(0))
        });
    }
}

/// 바다에 닿지 않는 도중의 칸에 들어갔고 그 너머의 우리 해안으로 가던 길이 남았으면, 그 길을 잇고 호위에도 남아 함께 건넌다.
#[test]
fn who_fights_on_the_way_to_the_shore_keeps_the_way_it_has() {
    for restarts in [false, true] {
        let mut g = Game::new(&[0, PIER], &[LAST]);
        g.escort(&[3], &[1, 2], BEACH).unwrap();
        g.until("it walks on", |g| g.at(1) == 1);
        g.foes_at(1);
        let tick = g.state.tick;
        g.own_mut(1).entry = Some(sim::Entry { from: p(0), tick });
        if restarts {
            g.restart();
        }
        g.until("both are over", |g| {
            assert_eq!(g.broken(), []);
            [1, 2].iter().all(|&id| g.at(id) == BEACH)
        });
    }
}

/// 도중의 칸도 그다음 칸도 빼앗겼으면, 이긴 다음에 그다음 칸을 치러 가지 않는다.
#[test]
fn who_wins_on_the_way_does_not_storm_the_next_province() {
    let mut g = Game::new(&[0, 0], &[LAST]);
    g.escort(&[3], &[1, 2], BEACH).unwrap();
    g.step();
    g.foes_at(1);
    g.tire_foes();
    g.state.provinces[PIER].controller = Some(side(1));
    g.fights_at(1, 0, 1);
    g.own_mut(1).path = [p(PIER)].into();
    assert_eq!(g.breaks(), [(vec![1, 2], Unguarded::ShoreLost)]);
    g.until("it has won", |g| {
        g.state.provinces[1].controller == Some(side(0))
    });
    g.wait(60);
    assert_eq!((g.at(1), g.at(2)), (1, 0));
}

/// 호위에서 빠져 빼앗긴 해안에서 싸움만 잇던 사단이, 늦게 닿은 앞의 명령으로 앞바다에 나왔다. 도로 치러 들어가지 않고 거기 선다. 플레이어가 그
/// 칸을 치라고 했으면 돌아가 친다.
#[test]
fn who_was_let_go_and_comes_out_to_sea_is_not_sent_back_in() {
    for by_hand in [false, true] {
        let mut g = island(false);
        g.foes_at(3);
        g.fights_at(4, 2, 3);
        assert_eq!(g.breaks(), [(vec![4], Unguarded::ShoreLost)]);
        if by_hand {
            g.move_to(4, 3);
        }
        g.own_mut(4).location = p(4);
        g.own_mut(4).entry = None;
        let went_in = (0..40).any(|_| {
            g.step();
            g.at(4) == 3
        });
        assert_eq!(went_in, by_hand);
        assert!(by_hand || g.at(4) == 4);
    }
}

/// 호위에서 빠져 싸움만 잇는 사단은 내리러 가는 것이 아니다. 플레이어가 그다음에 갈 곳을 이어 주면, 이긴 뒤에 그리로 간다.
#[test]
fn who_fights_on_without_the_fleet_takes_what_is_queued() {
    let mut g = Game::new(&[1, 1], &[LAST]);
    g.escort(&[3], &[1, 2], BEACH).unwrap();
    g.step();
    g.foes_at(PIER);
    g.tire_foes();
    g.fights_at(1, 1, PIER);
    assert_eq!(g.breaks(), [(vec![1, 2], Unguarded::ShoreLost)]);
    assert!(!g.staff.divisions()[0].landing());
    let queued = Order::MoveNext {
        division: DivisionId(1),
        destination: p(0),
    };
    g.staff.order(&queued).unwrap();
    let plan = &g.staff.divisions()[0];
    assert_eq!((plan.path.len(), &plan.waypoints), (0, &vec![p(0)]));
    g.until("it has won", |g| {
        g.state.provinces[PIER].controller == Some(side(0))
    });
    // 적이 다 져서 판은 여기서 끝난다. 나선 길까지만 본다.
    assert_eq!(g.staff.divisions()[0].path, [p(1), p(0)]);
}

/// 그 사단의 군단을 다른 데 모으라고 해도, 싸움을 두고 나오지 않는다.
#[test]
fn who_fights_on_without_the_fleet_is_not_called_away_by_a_rally() {
    let mut g = Game::new(&[1, 1], &[LAST]);
    let divisions = vec![DivisionId(1)];
    let to = sim::Membership::New;
    g.staff.order(&Order::Assign { divisions, to }).unwrap();
    g.wait(2);
    let army = g.own(1).army.unwrap();
    g.escort(&[3], &[1, 2], BEACH).unwrap();
    g.step();
    g.foes_at(PIER);
    g.fights_at(1, 1, PIER);
    assert_eq!(g.breaks(), [(vec![1, 2], Unguarded::ShoreLost)]);
    let destination = p(0);
    g.staff
        .order(&Order::MoveArmy { army, destination })
        .unwrap();
    g.fights_on(1);
    g.step();
    g.fights_on(1);
}

/// 늦은 뷰를 읽는 참모가 한 판에서 낸 것.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Told {
    /// 적의 것임을 알면서 그 칸으로 가라고 한 수.
    into_the_enemy: u32,
    /// 적의 칸에서 싸우는 것을 알면서 새 길을 준 수.
    out_of_a_fight: u32,
    /// 싸우는 칸에서 바로 갈 수 없는 데로 시작하는 길을, 그런 줄 알면서 준 수. 서버가 받지 않는다.
    nowhere: u32,
    /// 적의 칸에 들어간 수.
    entered: u32,
    /// 끝까지 떠나지 못하고 모이고 있는 호위의 수. 오래 돌리는 판에서만 센다.
    still_waits: u32,
    /// 끝에 호위 없이 바다에 남은 사단의 수. 오래 돌리는 판에서만 센다.
    adrift: u32,
}

/// 플레이어가 싸움에서 불러낸 사단이 나오기 전에 군함을 잃으면, 바로 앞바다로 나와 선다. 군함 없이 모일 바다까지 가지 않는다.
#[test]
fn who_was_told_to_cross_from_a_fight_comes_out_no_further_without_the_fleet() {
    let mut g = island(false);
    g.foes_at(3);
    g.fights_at(4, 2, 3);
    assert_eq!(g.breaks(), [(vec![4], Unguarded::ShoreLost)]);
    g.escort(&[5], &[1, 2, 3, 4], 13).unwrap();
    g.step();
    assert_eq!((g.at(4), g.only().gather), (3, p(10)));
    g.remove(5);
    assert_eq!(g.breaks(), [(vec![1, 2, 3, 4], Unguarded::Worn)]);
    g.until("it is out", |g| g.at(4) != 3);
    g.wait(60);
    assert_eq!((g.at(4), g.own(4).path.len()), (4, 0));
}

/// 해안을 빼앗기고 이만큼 뒤에 일어나는 일.
#[derive(Debug, Default, Clone, Copy)]
struct Then {
    /// 다시 접속한다.
    restart: Option<usize>,
    /// 군함을 잃는다.
    sunk: Option<usize>,
    /// 플레이어가 함께 건너라고 다시 누른다. 싸우던 사단은 불러낸다.
    again: Option<usize>,
    /// 빼앗긴 칸에서 싸우는 사단에 낸 명령을 사단마다 이만큼 서버가 버린다. 답은 온다.
    refused: u32,
    /// 접속이 여덟 틱 끊긴다. 참모는 그대로이고, 그사이에 온 것과 낸 것을 잃는다.
    gap: Option<usize>,
}

/// 섬 0~3의 모양.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shores {
    /// 3에서만 배를 탄다. 0에서 오는 사단은 1과 2를 지난다.
    One,
    /// 0에서도 탄다.
    Two,
    /// 0에서도 타고, 0과 2, 1과 3도 이어져 있어 여러 길로 돌아갈 수 있다.
    Ring,
    /// 0에서도 타는데 0은 2에만 이어지고, 1에서 3으로 바로 간다. 1에서 3으로 가던 사단이 0으로 돌아가는 길은 3에서도 갈 수 있는 2로 시작한다:
    /// 돌아가라는 명령이 3에 들어간 다음에 닿아도 통한다.
    Fork,
}

/// 섬에서 `take` 틱 뒤에 칸 `at`을 빼앗고, 뷰와 답을 `lag`틱 늦게 읽는다.
fn lost_while_late(shores: Shores, at: usize, take: usize, lag: usize, then: Then) -> Told {
    let mut world = grid(14, 1, 2, 0);
    world.initial_control.fill(Some(side(0)));
    world.initial_control[13] = Some(side(1));
    if matches!(shores, Shores::Ring | Shores::Fork) {
        for (a, b) in [(0, 2), (1, 3)] {
            world.provinces[a].edges.push(edge(b));
            world.provinces[b].edges.push(edge(a));
            for of in [a, b] {
                world.provinces[of].edges.sort_by_key(|e| e.to);
            }
        }
    }
    if shores == Shores::Fork {
        world.provinces[0].edges.retain(|e| e.to != p(1));
        world.provinces[1].edges.retain(|e| e.to != p(0));
        // 칸 하나를 걷는 동안 빼앗긴 것을 보고 낸 명령이 닿을 만큼 멀다.
        for (a, b) in [(1, 3), (3, 1)] {
            let mut edges = world.provinces[a].edges.iter_mut();
            edges.find(|e| e.to == p(b)).unwrap().distance = 60;
        }
    }
    for sea in 4..=12 {
        let beside: &[usize] = if sea == 4 && shores != Shores::One {
            &[0, 3, 5]
        } else {
            &[sea - 1, sea + 1]
        };
        flood(&mut world, sea, beside);
    }
    let starts = match shores {
        Shores::One => [10, 0, 1, 3],
        Shores::Two | Shores::Ring | Shores::Fork => [10, 2, 1, 3],
    };
    let troops = starts.map(|at| (at, UnitTypeId(0)));
    let mut g = Game::on(world, &troops, &[12]);
    g.escort(&[5], &[1, 2, 3, 4], 13).unwrap();
    g.staff.expect_answers();
    let mut read = g.view();
    let mut unread = std::collections::VecDeque::new();
    let mut given = 0;
    let mut told = Told::default();
    let mut last = std::collections::BTreeMap::new();
    let mut refused = [then.refused; 6];
    // 군함을 잃지도, 다시 접속하지도, 다시 누르지도 않으면 모두 건너기까지 본다.
    let events = [then.restart, then.sunk, then.again, then.gap];
    let whole = events.iter().all(Option::is_none);
    let ticks = if whole { 300 } else { 90 };
    for tick in 0..take + ticks {
        if tick == take {
            g.foes_at(at);
        }
        let ours = |view: &View, p: ProvinceId| {
            (4..=12).contains(&p.index()) || view.provinces[p.index()].controller == Some(side(0))
        };
        let now = |after: Option<usize>| after.is_some_and(|after| tick == take + after);
        if now(then.sunk) && g.at_or_gone(5).is_some() {
            g.remove(5);
        }
        if now(then.again) {
            let _ = g.escort(&[5], &[1, 2, 3, 4], 13);
        }
        if then
            .gap
            .is_some_and(|gap| (take + gap..take + gap + 8).contains(&tick))
        {
            unread.clear();
            last.clear(); // 닿았는지 모르는 것을 다시 내면 새로 내는 것이다
            g.engine.step(&mut g.state, &[]);
            if now(then.gap.map(|gap| gap + 7)) {
                read = g.view();
                g.staff.observe(&read);
            }
            continue;
        }
        let orders = g.staff.commands();
        for order in &orders {
            let sim::Order::March { division, path, .. } = order else {
                last.remove(&order.division());
                continue;
            };
            // 서버가 버린 길을 그대로 다시 내는 것은 새 길이 아니다.
            let repeats = last.insert(Some(*division), path.clone()).as_ref() == Some(path);
            // 13은 플레이어가 치러 보낸 곳이다.
            told.into_the_enemy += u32::from(!ours(&read, path[0]) && path[0] != p(13));
            let seen = read.division(*division).unwrap();
            // 플레이어가 불러낸 사단은 새 길을 받아 나온다.
            let called = then.again.is_some_and(|after| tick >= take + after);
            // 호위에서 빠져 멈추라고 한 사단이 늦게 듣고 들어갔을 때 다시 접속하면, `X`를 누른 것으로 읽어 온 데로 물러나게 한다. 호위의 일이 아니다.
            let own = seen.own.as_ref().unwrap();
            let has_it = own.path == *path; // 서버에 이미 있는 길
            let escorted = g.staff.escorts().iter();
            let escorted = escorted.flat_map(|e| &e.troops).any(|id| id == division);
            let steps_back = then.restart.is_some_and(|after| tick > take + after)
                && !escorted
                && own.entered_from == Some(path[0]);
            let knows = !ours(&read, seen.province);
            let step = g.engine.world().step(seen.province, path[0]);
            told.nowhere += u32::from(knows && step.is_none());
            told.out_of_a_fight +=
                u32::from(knows && !called && !steps_back && !repeats && !has_it);
        }
        // 이 판에서 참모가 내는 것은 이동과 정지뿐이다.
        let first = given + 1;
        given += u32::try_from(orders.len()).unwrap();
        let mut arrives = |order: &sim::Order| {
            let id = order.division().unwrap().0;
            let fights = g.at_or_gone(id) == Some(at) && tick >= take && g.own(id).entry.is_some();
            let left = &mut refused[usize::try_from(id).unwrap()];
            let lost = fights && *left > 0;
            *left -= u32::from(lost);
            !lost
        };
        let commands: Vec<_> = orders
            .into_iter()
            .filter(|order| arrives(order))
            .map(|order| Command {
                faction: side(0),
                order,
            })
            .collect();
        let before: Vec<_> = (1..=4).map(|id| g.at_or_gone(id)).collect();
        g.engine.step(&mut g.state, &commands);
        for (id, before) in (1..=4).zip(before) {
            let now = g.at_or_gone(id);
            let fights = now != before && now == Some(at) && tick >= take;
            told.entered += u32::from(fights && g.own(id).entry.is_some());
        }
        if now(then.restart) {
            unread.clear();
            g.restart();
            g.staff.expect_answers();
            (read, given) = (g.view(), 0);
            continue;
        }
        unread.push_back((first..=given, g.view()));
        while unread.len() > lag {
            let answered;
            (answered, read) = unread.pop_front().unwrap();
            for number in answered {
                g.staff.hear(number);
            }
            g.staff.observe(&read);
        }
    }
    // 적의 사단이 모두 져서 판이 끝났으면 틱이 가지 않는다.
    let goes_on = g.state.tick >= u64::try_from(take + ticks).unwrap();
    if whole && goes_on {
        let escorts = g.staff.escorts();
        let waits = escorts.iter().filter(|e| !e.sailing).count();
        told.still_waits = u32::try_from(waits).unwrap();
        let adrift = (1..=4).filter(|&id| {
            let sea = g.at_or_gone(id).is_some_and(|at| (4..=12).contains(&at));
            sea && !escorts.iter().any(|e| e.troops.contains(&DivisionId(id)))
        });
        told.adrift = u32::try_from(adrift.count()).unwrap();
    }
    told
}

/// `places`의 섬과 칸마다, 빼앗는 때(`takes`)와 늦음(`lags`)과 그 뒤의 일을 섞어 훑는다. 뷰가 아무리 늦어도, 언제 다시 접속해도, 빼앗긴 것을 아는
/// 칸으로 들여보내지 않고 싸우는 것을 아는 사단에게 새 길을 주지 않는다. 이미 그 칸을 나온 사단을 도로 들여보내지도 않고, 떠나지 못하는 호위와
/// 바다에 남는 사단도 없다.
fn sweep(places: &[(Shores, usize)], takes: &[usize], lags: &[usize]) {
    let then = |restart, sunk, again| Then {
        restart,
        sunk,
        again,
        ..Then::default()
    };
    let gap = |gap| Then {
        gap: Some(gap),
        ..Then::default()
    };
    let refused = |refused| Then {
        refused,
        ..Then::default()
    };
    let thens = [
        then(None, None, None),
        then(Some(1), None, None),
        then(Some(4), None, None),
        then(Some(9), None, None),
        then(None, Some(3), None),
        then(None, Some(9), None),
        then(None, None, Some(6)),
        then(None, Some(9), Some(6)),
        then(Some(8), None, Some(6)),
        then(Some(14), Some(12), Some(6)),
        refused(2),
        gap(2),
        gap(7),
        gap(12),
    ];
    let mut entered = 0;
    let mut wrong = Vec::new();
    for &(shores, at) in places {
        for &take in takes {
            for &lag in lags {
                for then in thens {
                    let told = lost_while_late(shores, at, take, lag, then);
                    entered += told.entered;
                    let fine = Told {
                        entered: told.entered,
                        ..Told::default()
                    };
                    if told != fine {
                        wrong.push((shores, at, take, lag, then, told));
                    }
                }
            }
        }
    }
    let sum = |of: fn(&Told) -> u32| wrong.iter().map(|w| of(&w.5)).sum::<u32>();
    let (into, out) = (sum(|t| t.into_the_enemy), sum(|t| t.out_of_a_fight));
    let few = &wrong[..wrong.len().min(6)];
    assert!(
        wrong.is_empty(),
        "into {into}, out {out} in {} of the games, {entered} entered: {few:#?}",
        wrong.len()
    );
    assert!(entered > 0);
}

/// 전에 틀렸던 모양만 짧게 훑는다. 싸우는 사단의 길을 거두면 `One`에서, 돌아가라고 이미 낸 길을 거두면 `Fork`에서 도로 들여보낸다.
#[test]
fn nobody_is_sent_into_a_lost_province_however_late_the_views() {
    let places = [
        (Shores::One, 1),
        (Shores::One, 2),
        (Shores::Two, 0),
        (Shores::Fork, 3),
    ];
    sweep(&places, &[0], &[0, 11, 14]);
}

/// 같은 것을 모든 모양과 칸에서, 늦음을 한 틱씩 훑는다. 15분쯤 걸린다. 호위가 길을 주고 거두는 규칙을 고쳤을 때 돌린다:
/// `cargo test -p staff --test escort -- --ignored`.
#[test]
#[ignore = "takes a quarter of an hour"]
fn nobody_is_sent_into_a_lost_province_at_any_lag() {
    let shores = [Shores::One, Shores::Two, Shores::Ring, Shores::Fork];
    let places = shores.map(|shores| [0, 1, 2, 3].map(|at| (shores, at)));
    let takes: Vec<_> = (0..24).step_by(3).collect();
    let lags: Vec<_> = (0..=30).collect();
    sweep(&places.concat(), &takes, &lags);
}

/// 직접 우클릭한 사단은 적의 칸을 지나 그 너머의 우리 땅으로 간다. 이기지 않고도 나올 수 있다(rules.md §1). 호위에 들어 있던 사단도 같다.
#[test]
fn who_is_sent_by_hand_goes_through_the_fight() {
    for was_with_them in [false, true] {
        let mut g = Game::new(&[0, PIER], &[LAST]);
        let troops: &[u32] = if was_with_them { &[1, 2] } else { &[2] };
        g.escort(&[3], troops, BEACH).unwrap();
        g.step();
        g.foe_at(1);
        g.move_to(1, PIER);
        let mut fought = false;
        g.until("it is through", |g| {
            assert_eq!(g.broken(), []);
            fought |= g.at(1) == 1 && g.own(1).entry.is_some();
            g.at(1) == PIER
        });
        assert!(fought);
        assert_eq!(g.state.provinces[1].controller, Some(side(1)));
    }
}

/// 도중의 칸에서 싸우는 사단에게 플레이어가 함께 건너라고 하면 불려 나와 모인다.
#[test]
fn who_is_told_to_cross_from_a_fight_on_the_way_comes_out() {
    let mut g = Game::new(&[0, PIER, PIER], &[LAST]);
    g.step();
    g.foe_at(1);
    g.fights_at(1, 0, 1);
    g.step();
    g.escort(&[4], &[1, 2, 3], BEACH).unwrap();
    assert_eq!((g.only().gather, g.only().troops.len()), (p(PIER), 3));
    g.until("all are over", |g| {
        assert_eq!(g.broken(), []);
        [1, 2, 3].iter().all(|&id| g.at(id) == BEACH)
    });
}

/// 플레이어가 적의 해안에서 싸우는 사단을 군함과 함께 건너게 하면, 거기서 기다리지 않고 앞바다로 나와 모인다.
#[test]
fn who_is_told_to_cross_from_a_fight_gathers_at_sea() {
    let mut g = Game::new(&[1], &[LAST]);
    g.step();
    g.foe_at(PIER);
    g.fights_at(1, 1, PIER);
    g.step();
    g.escort(&[2], &[1], BEACH).unwrap();
    assert_eq!((g.only().gather, g.only().waters), (p(FIRST), p(FIRST)));
    g.until("it is over", |g| {
        assert_eq!(g.broken(), []);
        g.at(1) == BEACH
    });
}

/// 만. 뭍 0~7이 이어져 있고 바다는 8~29다. 8은 0에, 10은 7에 닿아서, 8에서 7로는 배로 가는 것이 가장 빠르다. 군함은 `ship`에 있고 30은 적의 땅이다.
fn bay_with(troops: &[usize], ship: usize) -> Game {
    let mut world = grid(31, 1, 2, 0);
    world.initial_control.fill(Some(side(0)));
    world.initial_control[30] = Some(side(1));
    for sea in 8..30 {
        let beside: &[usize] = match sea {
            8 => &[0, 9],
            10 => &[7, 9, 11],
            29 => &[28, 30],
            _ => &[sea - 1, sea + 1],
        };
        flood(&mut world, sea, beside);
    }
    let troops: Vec<_> = troops.iter().map(|&at| (at, UnitTypeId(0))).collect();
    Game::on(world, &troops, &[ship])
}

fn bay(troops: &[usize]) -> Game {
    bay_with(troops, 29)
}

/// 바다의 사단이 무엇을 하는가는 군함이 닿는 때로 정한다. 해안까지 갔다 오는 시간의 두 배보다 늦게 오면 내리고, 걸어서 닿는 때가 함께
/// 건너 닿는 때보다 늦지 않으면 내린 데서 걸어간다. 시간은 실제로 보내 보고 잰다.
#[test]
fn those_at_sea_land_and_walk_on_only_when_it_is_worth_it() {
    let takes = |ship: usize, id: u32, stops: &[usize]| {
        let mut g = bay_with(&[8, 8], ship);
        let mut ticks = 0;
        for &to in stops {
            g.move_to(id, to);
            g.until("it is there", |g| {
                ticks += 1;
                g.at(id) == to
            });
        }
        ticks - 1
    };
    let trip = takes(29, 1, &[0, 8]);
    let walk = takes(29, 1, &[0, 7]);
    let cross = takes(29, 1, &[7]);
    let (mut stay, mut near, mut wait, mut on) = (0, 0, 0, 0);
    for ship in 11..=29 {
        let due = takes(ship, 3, &[8]);
        let mut g = bay_with(&[8, 8], ship);
        g.escort(&[3], &[1, 2], 7).unwrap();
        g.step();
        let onward = g.staff.escorts().is_empty();
        let lands = g.own(1).path.back() == Some(&p(if onward { 7 } else { 0 }));
        // 몇 틱은 재는 데서 어긋난다.
        if i32::abs(due - 2 * trip) > 3 {
            assert_eq!(lands, due > 2 * trip, "{ship}: {due} {trip}");
        }
        if lands && i32::abs(walk - due - cross) > 3 {
            assert_eq!(onward, walk < due + cross, "{ship}: {walk} {due} {cross}");
        }
        stay += u32::from(!lands);
        near += u32::from(!lands && due > trip + 3);
        wait += u32::from(lands && !onward);
        on += u32::from(onward);
    }
    assert!(
        [stay, near, wait, on].iter().all(|&n| n > 0),
        "{stay} {near} {wait} {on}"
    );
}

/// 가까운 해안에 내려 걸어가기로 한 사단은 정말 거기 내려 걷는다. 목적지까지 배로 가는 것이 더 빨라도 그렇다.
#[test]
fn who_goes_on_by_land_does_not_sail_past_the_shore() {
    let by_land: Vec<_> = (0..8).map(p).collect();
    let mut g = bay(&[8, 8]);
    g.move_to(1, 7);
    g.step();
    let fastest: Vec<_> = g.own(1).path.iter().copied().collect();
    assert_eq!(fastest, [9, 10, 7].map(p));

    let mut g = bay(&[8, 8]);
    g.escort(&[3], &[1, 2], 7).unwrap();
    assert_eq!(g.staff.escorts(), []);
    g.step();
    for id in [1, 2] {
        let way: Vec<_> = g.own(id).path.iter().copied().collect();
        assert_eq!(way, by_land);
    }
    g.until("they are there", |g| {
        assert!(g.at(1) <= 8, "at sea again: {}", g.at(1));
        g.at(1) == 7
    });
}

/// 모이는 도중에 그러기로 다시 정해도 같다.
#[test]
fn who_goes_on_by_land_later_does_not_sail_past_the_shore_either() {
    let mut g = bay(&[8, 8]);
    g.own_mut(5).location = p(3); // 0을 지키던 사단
    let hold = |g: &mut Game, of| {
        for at in [0, 7] {
            g.state.provinces[at].controller = Some(side(of));
        }
        g.step();
    };
    hold(&mut g, 1);
    g.escort(&[3], &[1, 2], 5).unwrap();
    g.wait(5);
    assert_eq!(g.only().troops.len(), 2);
    hold(&mut g, 0);
    assert_eq!(g.staff.escorts(), []);
    g.until("they are there", |g| {
        assert!(g.at(1) <= 8, "at sea again: {}", g.at(1));
        g.at(1) == 5
    });
}

/// 그 명령이 늦게 닿아 그사이 옛 길로 한 칸을 더 갔어도, 다시 찾은 길은 그 해안에 내린다.
#[test]
fn who_goes_on_by_land_lands_there_though_the_order_is_late() {
    let mut turned = 0;
    for before in 1..60 {
        let mut g = bay(&[8, 8]);
        g.move_to(1, 10);
        g.wait(before);
        if g.at(1) != 8 {
            break;
        }
        g.escort(&[3], &[1, 2], 7).unwrap();
        g.late(8);
        let strayed = g.at(1) != 8;
        g.until("it lands", |g| g.at(1) < 8);
        assert_eq!(g.at(1), 0, "{before}");
        turned += u32::from(strayed);
    }
    assert!(turned > 0, "{turned}");
}

/// 길을 다시 찾을 때 그 해안에서 목적지까지의 뭍길을 이미 잃었으면, 거기 내려 적의 땅을 치지 않는다.
#[test]
fn who_strays_does_not_land_where_the_land_way_is_lost() {
    // 뭍길의 한가운데를 잃거나, 내리려던 해안을 잃는다.
    for lost in [4, 0] {
        let mut turned = 0;
        for before in 1..60 {
            let mut g = bay(&[8, 8]);
            g.own_mut(5).location = p(3); // 0을 지키던 사단
            g.move_to(1, 10);
            g.wait(before);
            if g.at(1) != 8 {
                break;
            }
            g.escort(&[3], &[1, 2], 7).unwrap();
            g.state.provinces[lost].controller = Some(side(1));
            g.late(8);
            if g.at(1) != 8 {
                turned += 1;
                g.until("it is there", |g| g.at(1) < 8);
                assert_eq!(g.at(1), 7, "{lost} {before}");
            }
        }
        assert!(turned > 0);
    }
}

/// 내리려던 해안을 가는 도중에 빼앗기면 거기를 치지 않고, 다른 우리 해안이나 모이는 바다로 간다.
#[test]
fn who_goes_ashore_to_wait_does_not_fight_for_the_shore() {
    let mut g = wide(&[4, 4, 4], 20, false);
    g.escort(&[4], &[1, 2, 3], 21).unwrap();
    g.until("they are near the shore", |g| g.at(1) == FIRST);
    g.state.provinces[PIER].controller = Some(side(1));
    g.until("they set out", |g| {
        assert!(is_at_sea_of(g, 1), "at {}", g.at(1));
        g.only().sailing
    });
}

/// 넓은 판에서 바다에 있는가.
fn is_at_sea_of(g: &Game, id: u32) -> bool {
    (FIRST..=20).contains(&g.at(id))
}

/// 모이는 동안 어느 틱에 군함을 잃어도, 아무도 군함 없이 건너편을 치러 가지 않는다.
#[test]
fn nobody_attacks_alone_when_the_warship_is_lost_while_they_gather() {
    for (from, ship) in [(4, LAST), (4, FIRST), (6, 6)] {
        for lost in 0..400 {
            let mut g = Game::new(&[from, PIER, PIER, 0], &[ship]);
            g.state.provinces[BEACH].controller = Some(side(1));
            g.step();
            g.escort(&[5], &[1, 2, 3, 4], BEACH).unwrap();
            for _ in 0..lost {
                g.step();
            }
            if g.only().sailing {
                assert!(lost > 5);
                break;
            }
            g.own_mut(5).org = 1; // 지쳐서 지키지 못한다
            g.wait(120);
            let at = [1, 2, 3, 4].map(|id| g.at(id));
            assert!(at.iter().all(|&at| at <= PIER), "{ship} {lost}: {at:?}");
        }
    }
}

/// 건너편에 내려 목적지까지 걸어갈 수 있는 사단은 바다로 도로 부르지 않는다. 목적지가 또 바다 건너면 나온다.
#[test]
fn who_has_landed_comes_back_to_the_sea_only_for_another_shore() {
    let mut g = Game::new(&[6, PIER, BEACH], &[6]);
    g.state.provinces[10].controller = Some(side(0));
    g.step();
    g.escort(&[4], &[1, 2, 3], 10).unwrap();
    assert_eq!(g.only().troops, [DivisionId(1), DivisionId(2)]);
    g.until("it walks there", |g| g.at(3) == 10);

    let mut g = Game::new(&[6, 6, BEACH], &[6]);
    g.escort(&[4], &[1, 2, 3], PIER).unwrap();
    assert_eq!(g.only().troops.len(), 3);
    g.until("they set out", |g| g.only().sailing);
    assert_eq!([1, 2, 3].map(|id| g.at(id)), [6; 3]);
}

/// 뭍에서 모이는 바다로 오던 중에 호위가 끝나면, 아직 뭍이면 그 자리에 서고 바다면 가장 가까운 우리 해안에 내린다. `X`도 같다.
#[test]
fn who_comes_from_land_stops_there_when_the_escort_ends() {
    let ends: [fn(&mut Game); 2] = [
        |g| g.move_to(4, 5),
        |g| {
            for id in [1, 2, 3] {
                g.recall(id);
            }
        },
    ];
    // 셋째가 아직 걸어오는 때와, 배를 타고 모이는 바다로 가는 때.
    // 9도 우리 땅이고, 6에서는 부두보다 가깝다.
    let ways = [([6, PIER, 0], 1, PIER), ([6, 6, 0], 4, BEACH)];
    for (end, (troops, at, shore)) in ends.into_iter().flat_map(|end| ways.map(|way| (end, way))) {
        for restarts in [false, true] {
            let mut g = Game::new(&troops, &[6]);
            g.escort(&[4], &[1, 2, 3], BEACH).unwrap();
            g.until("it is under way", |g| g.at(3) == at);
            assert!(!g.only().sailing);
            if restarts {
                g.restart();
            }
            end(&mut g);
            g.wait(120);
            assert_eq!([g.at(1), g.at(2)], [shore; 2]);
            for _ in 0..30 {
                g.step();
            }
            assert!(g.at(3) <= PIER && g.own(3).path.is_empty(), "{}", g.at(3));
            assert_eq!(g.staff.escorts(), []);
        }
    }
}

/// 세로 3줄의 섬. 가로 14: 0~3열이 우리 섬, 4~8열이 바다, 9~12열이 건너편의 우리 땅, 13열이 적. 칸 번호는 `행 × 14 + 열`이다.
/// 사단 1~4가 `troops`에, 군함 5가 22에 있고 23으로 함께 건넌다. `take`틱 뒤에 칸 `at`을 빼앗고 적의 사단 하나를 거기 둔다.
/// 뷰와 답은 `lag`틱 늦다. 돌려주는 것은 (빼앗긴 칸에 두 번째로 들어간 사단의 수, 끝에 호위 밖에서 바다에 선 사단의 수,
/// 셋째 사단이 끝에 선 칸)이다.
fn wide_island(troops: [usize; 4], at: usize, take: usize, lag: usize) -> (u32, usize, usize) {
    const W: usize = 14;
    let sea = |at: usize| (4..=8).contains(&(at % W));
    let mut world = grid(W, 3, 2, 0);
    for (at, owner) in world.initial_control.iter_mut().enumerate() {
        *owner = Some(side(usize::from(at % W == 13)));
    }
    for at in (0..3 * W).filter(|&at| sea(at)) {
        let beside = |&n: &usize| (n / W).abs_diff(at / W) + (n % W).abs_diff(at % W) == 1;
        let beside: Vec<usize> = (0..3 * W).filter(beside).collect();
        flood(&mut world, at, &beside);
        world.initial_control[at] = None;
    }
    world.provinces[0].factory = 1;
    world.provinces[3 * W - 1].factory = 1;
    let mut g = Game::on(world, &troops.map(|at| (at, UnitTypeId(0))), &[22]);
    g.staff.expect_answers();
    g.escort(&[5], &[1, 2, 3, 4], 23).unwrap();
    let mut unread = std::collections::VecDeque::new();
    let (mut given, mut again) = (0, 0);
    let mut stormed = [false; 5];
    for tick in 0..take + 260 {
        if tick == take {
            g.foe_at(at);
        }
        let orders = g.staff.commands();
        let first = given + 1;
        given += u32::try_from(orders.len()).unwrap();
        let faction = side(0);
        let commands: Vec<_> = orders
            .into_iter()
            .map(|order| Command { faction, order })
            .collect();
        let before: Vec<_> = (0..=4).map(|id| g.at_or_gone(id)).collect();
        g.engine.step(&mut g.state, &commands);
        let lost = g.state.provinces[at].controller == Some(side(1));
        for (id, i) in (1..=4u32).zip(1..) {
            if tick >= take && lost && g.at_or_gone(id) == Some(at) && before[i] != Some(at) {
                again += u32::from(stormed[i]);
                stormed[i] = true;
            }
        }
        unread.push_back((first..=given, g.view()));
        while unread.len() > lag {
            let (answered, read) = unread.pop_front().unwrap();
            for number in answered {
                g.staff.hear(number);
            }
            g.staff.observe(&read);
        }
    }
    let escorted = |id| {
        let mut all = g.staff.escorts().iter();
        all.any(|e| e.troops.contains(&DivisionId(id)))
    };
    let alone = |&id: &u32| g.at_or_gone(id).is_some_and(sea) && !escorted(id);
    let adrift = (1..=4).filter(alone).count();
    (again, adrift, g.at(3))
}

/// 한 칸 물러났다가 옆으로 가는 길이면, 물러난 것을 본 참모가 남은 길을 한 번 더 낸다. 사단을 빼내는 것은 그 앞에 낸 길이다.
#[test]
fn nobody_storms_a_lost_shore_again_after_going_round_it() {
    let mut wrong = Vec::new();
    for lag in [0, 5, 11, 12, 14, 16, 20, 30] {
        for take in (1..30).step_by(3) {
            let (again, _, third) = wide_island([20, 20, 1, 14], 3, take, lag);
            // 함께 건너거나, 처음 나온 칸에 선다. 앞에 낸 길을 마저 걷지 않는다.
            if again > 0 || ![2, 23].contains(&third) {
                wrong.push((lag, take, again, third));
            }
        }
    }
    assert!(wrong.is_empty(), "(lag, take, again, third): {wrong:?}");
}

/// 돌아가라는 명령과 옛 길이 엇갈려도 바다에 혼자 남지 않는다.
#[test]
fn nobody_is_left_at_sea_after_going_round() {
    let mut wrong = Vec::new();
    for lag in [0, 5, 11, 14, 20, 30] {
        for take in [1, 4, 7] {
            let (_, adrift, _) = wide_island([20, 0, 15, 29], 1, take, lag);
            if adrift > 0 {
                wrong.push((lag, take, adrift));
            }
        }
    }
    assert!(wrong.is_empty(), "(lag, take, adrift): {wrong:?}");
}
