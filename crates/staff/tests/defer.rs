//! 가까운 걸음이 같은 이동을 미루는 참모([`Staff::defer_far_turns`]). 모두 내는 참모와 판이 같아야 하고, 틱을 건너뛰거나 다시 접속해도
//! 미룬 자리를 잃지 않아야 한다.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

mod common;

use common::script::{Mood, Script};
use common::{Game, check_kept, play, worlds};
use sim::testkit::{add_army, add_division, flood, grid, infantry, warship};
use sim::{ArmyId, Command, DivisionId, Engine, FactionId, Order as Basic, ProvinceId, State};
use sim::{UnitTypeId, World};
use staff::{Division, Map, Order, Staff, Task};
use view::View;

const MOODS: [Mood; 5] = [
    Mood::Everything,
    Mood::Field,
    Mood::Sectors,
    Mood::Mainland,
    Mood::Sweep,
];

fn game(seed: usize, defers: bool) -> (Game, Vec<Script>) {
    let mood = MOODS[seed % MOODS.len()];
    let seed = u64::try_from(seed).unwrap();
    let mut game = Game::new(worlds::random(seed), seed);
    if defers {
        game.staffs.iter_mut().for_each(Staff::defer_far_turns);
    }
    let factions = (0..game.staffs.len()).map(FactionId::from_index);
    let scripts = factions.map(|f| Script::new(f, seed, mood)).collect();
    (game, scripts)
}

/// 사단마다의 칸, 진행도, 병력, 조직력, 물러나는가. 길은 뺀다: 서버에 남은 끝은 다른 것이 맞다.
fn bodies(state: &State) -> Vec<impl PartialEq + std::fmt::Debug + use<>> {
    let bodies = state.divisions.iter();
    let bodies = bodies.map(|d| {
        let place = (d.id, d.location, d.progress);
        (place, d.strength, d.org, d.retreating)
    });
    bodies.collect()
}

fn marches(orders: &[Command]) -> usize {
    let marches = orders.iter().filter(|c| c.order.division().is_some());
    marches.count()
}

/// 제때 닿는 판에서는, 미루어도 틱마다 모든 사단이 모두 낼 때와 똑같이 움직이고 싸운다. 참모의 계획도 같다.
#[test]
fn deferring_changes_nothing_on_the_ground() {
    let (mut all, mut fewer) = (0, 0);
    for seed in 0..48 {
        let (mut plain, mut scripts) = game(seed, false);
        let (mut deferring, mut same_scripts) = game(seed, true);
        while plain.state.tick < 200 && !plain.is_over() {
            let (orders, works) = play(&mut plain, &mut scripts);
            let (again, _) = play(&mut deferring, &mut same_scripts);
            let what = format!("seed {seed}, tick {}", plain.state.tick);
            assert_eq!(format!("{again:?}"), format!("{orders:?}"), "{what}");
            all += marches(&plain.step(&orders, &works));
            fewer += marches(&deferring.step(&orders, &works));
            assert_eq!(bodies(&deferring.state), bodies(&plain.state), "{what}");
            for (one, other) in deferring.staffs.iter_mut().zip(&mut plain.staffs) {
                assert_eq!(one.divisions(), other.divisions(), "{what}");
            }
        }
    }
    println!("{all} marches, {fewer} when far turns are deferred");
    assert!(fewer + 100 < all, "{fewer} of {all}: nothing was deferred");
}

/// 돌아온 참모에게 보일 사단의 일: 맡은 일과 자리, 길의 끝, 쌓아 둔 곳.
fn job(d: &Division) -> impl PartialEq + std::fmt::Debug + use<> {
    let end = d.path.back().copied().filter(|_| !d.retreating);
    (d.id, d.corps, end, d.waypoints.clone())
}

/// 미룬 이동이 있을 때 다시 접속해도 사단들의 자리가 그대로이고, 새 이동이 나가지 않고, 직접 보낸 사단이 끊겼다고 나오지 않는다.
#[test]
fn a_restart_keeps_the_places_of_deferred_marches() {
    let mut deferred = 0;
    for seed in 0..36 {
        let (mut game, mut scripts) = game(seed, true);
        let map = Map::of(&game.world);
        while game.state.tick < 200 && !game.is_over() {
            let (orders, works) = play(&mut game, &mut scripts);
            for index in 0..game.staffs.len() {
                let faction = FactionId::from_index(index);
                let mut staff = game.staffs[index].clone();
                for (_, order) in orders.iter().filter(|(f, _)| *f == faction) {
                    let _ = staff.order(order);
                }
                let own = works.iter().filter(|c| c.faction == faction);
                let mut pending: Vec<_> = own.map(|c| c.order.clone()).collect();
                pending.extend(staff.commands());
                check_kept(&mut staff, &map, faction);
                let (view, plans) = (&game.views[index], staff.plans());
                let mut again = Staff::restart(map.clone(), faction, view, &pending, Some(&plans));
                again.defer_far_turns();
                let what = format!("seed {seed}, tick {}, {faction:?}", game.state.tick);
                let given = again.commands().into_iter();
                let given: Vec<_> = given.filter(|o| o.division().is_some()).collect();
                assert_eq!(given, Vec::<Basic>::new(), "{what}");
                assert!(again.cut_short().is_empty(), "{what}");
                let now: Vec<_> = again.divisions().iter().map(job).collect();
                let then: Vec<_> = staff.divisions().iter().map(job).collect();
                assert_eq!(now, then, "{what}");
                // 되만든 계획을 다시 맡겨도 미룬 것이 그대로 있다.
                deferred += only_marches(staff.send_deferred()).len();
            }
            game.step(&orders, &works);
        }
    }
    println!("{deferred} deferred marches at the restarts");
    assert!(deferred > 100, "{deferred}: nothing was deferred");
}

/// 가로 40, 세로 7의 땅. 왼쪽 끝에 군단 하나가 있고 오른쪽 네 줄만 적의 것이다.
struct Field {
    engine: Engine,
    state: State,
    staff: Staff,
}

impl Field {
    fn new(defers: bool) -> Self {
        let mut world = grid(40, 7, 2, 0);
        for (at, owner) in world.initial_control.iter_mut().enumerate() {
            *owner = Some(FactionId::from_index(usize::from(at % 40 >= 36)));
        }
        world.provinces[0].factory = 1; // 시설이 없는 진영은 진다
        world.provinces[39].factory = 1;
        let corps = add_army(&mut world, 0, "A");
        for row in 0..7 {
            add_division(&mut world, 0, row * 40, Some(corps));
        }
        Self::of(world, defers)
    }

    /// 왼쪽 끝과 오른쪽 끝만 땅인 바닷길에 군함 한 척이 `at`에 있다.
    fn at_sea(at: usize) -> Self {
        let mut world = grid(40, 1, 2, 0);
        world.unit_types = vec![infantry(), warship()];
        for sea in 1..39 {
            flood(&mut world, sea, &[sea - 1, sea + 1]);
        }
        world.initial_control[39] = Some(FactionId::from_index(1));
        world.provinces[0].factory = 1;
        world.provinces[39].factory = 1;
        add_division(&mut world, 0, at, None);
        world.initial_divisions[0].unit_type = UnitTypeId(1);
        Self::of(world, true)
    }

    fn of(world: World, defers: bool) -> Self {
        let mut engine = Engine::new(world);
        let state = engine.initial_state(1);
        let mut staff = Staff::new(Map::of(engine.world()), us());
        if defers {
            staff.defer_far_turns();
        }
        staff.observe(&View::build(engine.world(), &state, us()));
        Self {
            engine,
            state,
            staff,
        }
    }

    fn view(&self) -> View {
        View::build(self.engine.world(), &self.state, us())
    }

    fn step(&mut self, orders: Vec<Basic>) {
        let commands = orders.into_iter().map(|order| Command {
            faction: us(),
            order,
        });
        let commands: Vec<_> = commands.collect();
        let result = self.engine.step(&mut self.state, &commands);
        assert!(result.rejections.is_empty(), "{:?}", result.rejections);
    }

    fn run(&mut self, ticks: usize) {
        for _ in 0..ticks {
            let orders = self.staff.commands();
            self.step(orders);
            let view = self.view();
            self.staff.observe(&view);
        }
    }

    fn send(&mut self, division: u32, to: u32) {
        let order = Order::Move {
            division: DivisionId(division),
            destination: ProvinceId(to),
        };
        self.staff.order(&order).unwrap();
    }

    /// 군단은 오른쪽의 국경을 맡고 마지막 사단은 직접 보냈다. 걷는 도중에 국경이 세 칸 나아가 자리가 모두 멀어지고, 직접 보낸 곳도
    /// 바뀐다. 다음에 낼 것은 아직 내지 않았다.
    fn turned(defers: bool) -> Self {
        let mut field = Self::new(defers);
        let army = ArmyId(1);
        let queue = Order::Queue {
            army,
            order_id: 1,
            task: Task::Front(ProvinceId(39)),
        };
        field.staff.order(&queue).unwrap();
        field.staff.order(&Order::Start { army }).unwrap();
        field.send(7, 260);
        // 한 칸을 막 넘은 때다. 걸음의 도중에 자리를 잃으면 처음부터 걷게 하느라 미루지 않는다.
        loop {
            let orders = field.staff.commands();
            field.step(orders);
            if field.state.divisions.iter().all(|d| d.progress == 0) {
                break;
            }
            let view = field.view();
            field.staff.observe(&view);
        }
        for row in 0..7 {
            for x in 36..39 {
                field.state.provinces[row * 40 + x].controller = Some(us());
            }
        }
        let view = field.view();
        field.staff.observe(&view);
        field.send(7, 264);
        field
    }

    /// 이번에 낼 이동과 정지. 보내기는 뺀다.
    fn marches(&mut self) -> Vec<Basic> {
        only_marches(self.staff.commands())
    }

    /// 사단마다 서버에 있는 길의 끝.
    fn ends(&self) -> Vec<Option<ProvinceId>> {
        let divisions = self.state.divisions.iter();
        divisions.map(|d| d.path.back().copied()).collect()
    }

    /// 사단마다 참모가 바라는 끝.
    fn wishes(&mut self) -> Vec<Option<ProvinceId>> {
        let divisions = self.staff.divisions().iter();
        divisions.map(|d| d.path.back().copied()).collect()
    }
}

fn us() -> FactionId {
    FactionId::from_index(0)
}

fn only_marches(mut orders: Vec<Basic>) -> Vec<Basic> {
    orders.retain(|order| order.division().is_some());
    orders
}

/// 멀리서 갈라지는 이동은 갈라지는 칸이 세 걸음 안에 들 때 낸다. 바다에서는 여섯 걸음이다.
#[test]
fn a_far_turn_is_given_when_it_comes_near() {
    for (mut field, near) in [(Field::new(true), 3), (Field::at_sea(1), 6)] {
        field.send(1, 20);
        field.run(1);
        field.send(1, 24); // 같은 길로 더 간다
        let mut given = Vec::new();
        for _ in 0..400 {
            let orders = field.marches();
            given.extend(orders.iter().map(|_| field.state.divisions[0].path.len()));
            field.step(orders);
            let view = field.view();
            field.staff.observe(&view);
        }
        assert_eq!(given, [near - 1], "steps left when it was given");
        assert_eq!(field.state.divisions[0].location, ProvinceId(24));
    }
}

/// 항구에 있어도 곧 바다로 나설 배는 바다에 있는 것처럼 여섯 걸음을 본다. 나서면 땅에서보다 빨리 간다.
#[test]
fn a_ship_about_to_sail_looks_as_far_as_at_sea() {
    for (to, given) in [(5, 1), (8, 0)] {
        let mut field = Field::at_sea(0);
        field.send(1, 20);
        field.run(1);
        assert_eq!(field.state.divisions[0].location, ProvinceId(0));
        field.send(1, to); // 같은 길로 덜 간다
        assert_eq!(field.marches().len(), given, "to {to}");
    }
}

/// 틱을 건너뛰어도 미룬 사단의 자리를 거두지 않는다. 직접 보낸 사단도 새로 보낸 곳으로 간다.
#[test]
fn a_skipped_tick_does_not_take_a_deferred_place_away() {
    for skipped in [2, 5, 9] {
        let play = |defers: bool| {
            let mut field = Field::turned(defers);
            let orders = field.marches();
            let given = orders.len();
            field.step(orders);
            for _ in 1..skipped {
                field.step(Vec::new());
            }
            let view = field.view();
            field.staff.observe(&view);
            let wishes = field.wishes();
            let later = field.marches().len();
            (given, wishes, later)
        };
        let (all, there, none) = play(false);
        let (few, here, later) = play(true);
        assert_eq!((all, few), (7, 0), "skipped {skipped}");
        assert_eq!(here, there, "skipped {skipped}");
        assert_eq!((none, later), (0, 0), "skipped {skipped}");
    }
}

/// 건너뛴 사이에 갈라지는 칸을 지났으면, 직접 보낸 사단은 거기서 새 곳으로 돌아선다. 옛 곳까지 가지 않는다.
#[test]
fn a_turn_that_was_passed_unseen_is_made_from_there() {
    let mut field = Field::new(true);
    field.send(1, 20);
    field.run(1);
    field.send(1, 5 + 6 * 40);
    let orders = field.marches();
    let deferred = orders.is_empty();
    field.step(orders);
    for _ in 0..120 {
        field.step(Vec::new());
    }
    assert!(deferred, "the turn is far enough");
    assert_ne!(field.state.divisions[0].location, ProvinceId(0));
    let view = field.view();
    field.staff.observe(&view);
    field.run(600);
    assert_eq!(field.state.divisions[0].location, ProvinceId(5 + 6 * 40));
}

/// 떠나며 한꺼번에 내면 서버의 길이 모두 바라는 끝으로 간다. 한 번 냈으면 또 내지 않는다.
#[test]
fn leaving_gives_every_deferred_march() {
    let mut field = Field::turned(true);
    field.run(1);
    let wishes = field.wishes();
    assert_ne!(field.ends(), wishes);
    let orders = only_marches(field.staff.send_deferred());
    assert_eq!(orders.len(), 7);
    field.step(orders);
    assert_eq!(field.ends(), wishes);
    let view = field.view();
    field.staff.observe(&view);
    assert_eq!(field.marches(), Vec::new());
    assert_eq!(only_marches(field.staff.send_deferred()), Vec::new());
}

/// 떠나며 낸 것이 닿지 않았으면, 그 전에 맡긴 계획이 미룬 것을 알아본다. 닿았으면 닿은 대로 간다.
#[test]
fn a_return_finds_its_places_whether_or_not_the_last_marches_arrived() {
    for arrived in [0, 3, 7] {
        let mut field = Field::turned(true);
        field.run(1);
        let (wishes, plans) = (field.wishes(), field.staff.plans());
        let mut orders = only_marches(field.staff.send_deferred());
        assert_eq!(orders.len(), 7);
        orders.truncate(arrived);
        field.step(orders);
        for _ in 0..3 {
            field.step(Vec::new());
        }
        let map = Map::of(field.engine.world());
        field.staff = Staff::restart(map, us(), &field.view(), &[], Some(&plans));
        field.staff.defer_far_turns();
        assert!(field.staff.cut_short().is_empty(), "{arrived} arrived");
        assert_eq!(field.wishes(), wishes, "{arrived} arrived");
        assert_eq!(field.marches(), Vec::new(), "{arrived} arrived");
        // 직접 보낸 사단은 다 간 다음 군단이 전선으로 부른다.
        field.run(500);
        let front: Vec<_> = (0..7).map(|row| ProvinceId(row * 40 + 38)).collect();
        let mut there: Vec<_> = field.state.divisions.iter().map(|d| d.location).collect();
        there.sort_unstable();
        assert_eq!(there, front, "{arrived} arrived");
    }
}

/// 계획을 맡긴 뒤에 낸 이동이 닿아 있으면, 그 전에 미룬 것보다 그것이 맞다.
#[test]
fn a_march_given_after_the_plans_were_kept_stands() {
    let mut field = Field::turned(true);
    field.run(1);
    let plans = field.staff.plans();
    // 첫 두 사단이 자리를 맞바꾼다: 저마다 옆줄의 앞으로 간다.
    let swap = [(0, 1), (1, 0)].map(|(at, row)| {
        let d = &field.state.divisions[at];
        let own_row = d.location.0 + 1..=u32::try_from(at).unwrap() * 40 + 37;
        let path = own_row.chain([row * 40 + 37, row * 40 + 38]);
        let path = path.map(ProvinceId).collect();
        Basic::March {
            division: d.id,
            path,
            afresh: false,
        }
    });
    field.step(swap.to_vec());
    let map = Map::of(field.engine.world());
    field.staff = Staff::restart(map, us(), &field.view(), &[], Some(&plans));
    field.staff.defer_far_turns();
    let ends = [40 + 38, 38].map(|at| Some(ProvinceId(at)));
    assert_eq!(field.wishes()[..2], ends);
}

/// 자리를 비운 사이에 적이 길을 막아 갈라지는 칸에서 되돌아와야 하면, 거기까지 갔다가 오지 않고 선 칸에서 바로 새 길로 간다.
#[test]
fn a_return_does_not_walk_to_the_turn_and_back() {
    let mut field = Field::new(true);
    field.send(1, 35);
    field.run(1);
    field.send(1, 30 + 6 * 40);
    assert_eq!(field.marches(), Vec::new(), "the turn is far enough");
    let plans = field.staff.plans();
    let held = &field.state.divisions[0].path;
    let wished = &field.staff.divisions()[0].path;
    let shared = held.iter().zip(wished).take_while(|(a, b)| a == b);
    let turn = shared.last().unwrap().0.index() % 40;
    assert!((10..35).contains(&turn), "{turn}");
    // 갈라지는 칸의 오른쪽과 아래가 막힌다. 맨 아랫줄만 남는다.
    let blocked = (0..6).map(|row| row * 40 + turn + 1);
    for at in blocked.chain((1..6).map(|row| row * 40 + turn)) {
        field.state.provinces[at].controller = Some(FactionId::from_index(1));
    }
    let map = Map::of(field.engine.world());
    let mut again = Staff::restart(map, us(), &field.view(), &[], Some(&plans));
    let path: Vec<_> = again.divisions()[0].path.iter().copied().collect();
    let mut once = path.clone();
    once.sort_unstable();
    once.dedup();
    assert_eq!(once.len(), path.len(), "{path:?}");
    assert_eq!(path.last(), Some(&ProvinceId(30 + 6 * 40)));
    assert_eq!(path.len(), 36);
}
