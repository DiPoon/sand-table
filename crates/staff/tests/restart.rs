//! 새로 시작한 참모를 끊기지 않은 참모와 견준다(operations.md §8). 정한 것이 모두 서버에 닿았으면 어느 사단도 새 이동을 받지 않는다.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

mod common;

use common::script::{Mood, Script};
use common::worlds::Dice;
use common::{Game, play, worlds};
use sim::testkit::{add_army, add_division, grid};
use sim::{ArmyId, Command, DivisionId, Engine, FactionId, Order as Basic, ProvinceId};
use staff::{Assignment, Change, Division, Map, Order, Plans, Staff, Task};
use view::View;

/// 맡겨 둔 바이트에서 새로 시작한다.
fn restarted(
    map: &Map,
    faction: FactionId,
    view: &View,
    pending: &[Basic],
    staff: &mut Staff,
) -> Staff {
    let plans = staff.plans();
    let read = Plans::read(map, faction, &plans.write(map, faction)).unwrap();
    assert_eq!(read, plans);
    Staff::restart(map.clone(), faction, view, pending, Some(&read))
}

fn moves(orders: &[Basic]) -> Vec<&Basic> {
    orders.iter().filter(|o| o.division().is_some()).collect()
}

/// 사단이 받아 둔 일. 후퇴의 길은 서버의 것이다. 집결하는 사단이 적지 너머로 갈 길은 아무 데도 적혀 있지 않으므로, 아군 땅의
/// 길과 목적지만 본다.
fn doing(view: &View, d: &Division) -> impl PartialEq + std::fmt::Debug + use<> {
    let mut path: Vec<_> = d.path.iter().copied().collect();
    if matches!(d.assignment, Assignment::Rally | Assignment::Recovering) {
        let ours = |p: &ProvinceId| view.provinces[p.index()].own.is_some();
        let end = path.last().copied();
        path = path.into_iter().take_while(ours).chain(end).collect();
        path.dedup();
    }
    let path = (!d.retreating).then_some(path);
    (d.id, d.corps, path, d.waypoints.clone())
}

/// 진영마다 틱마다 다시 접속해 본다: 답이 새 이동을 하나도 담지 않고, 정한 것과 사단의 길과 직접 보낸 것이 그대로다. 한 자리에서
/// 다섯 번 되풀이해도 같다.
#[test]
fn a_restart_moves_nobody() {
    // 다음 틱에 달라지는 이동: 공장이 그대로인 판, 공장이 바뀌는 판.
    let mut late = [0, 0];
    let (mut reasons, mut unlike) = (0, 0);
    let (mut restarts, mut walking, mut by_hand, mut fields) = (0, 0, 0, 0);
    // 36과 116은 이 틱에 이미 정한 것에서 한 번 더 정하면 답이 달라지는 판, 32는 가던 곳은 그대로이고 길만 바뀌는 판이다.
    // 32와 116은 뒤쪽 틱에서, 맡긴 지 오래된 계획의 묵은 표시도 본다.
    let moods = [Mood::Everything, Mood::Field, Mood::Sectors, Mood::Mainland];
    let plain = (0..24).chain([32, 36, 116]);
    let plain = plain.map(|seed| {
        (
            seed,
            moods[seed % 4],
            if seed < 24 { 200 } else { 260 },
            false,
        )
    });
    // 7은 따로 명령받은 소속 군단에 나설 사단이 없는 판, 392는 걷던 사단이 선 칸으로 모이게 하는 판이다.
    let plain = plain.chain([
        (7, Mood::Sectors, 420, false),
        (392, Mood::Sectors, 40, false),
    ]);
    // 공장이 늘고 주는 판. 땅의 주인이 그대로여도 상대의 본토가 달라진다.
    let moods = [Mood::Sweep, Mood::Everything];
    let built = (0..12).map(|seed| (seed, moods[seed % 2], 200, true));
    for (seed, mood, last, builds) in plain.chain(built) {
        let seed = u64::try_from(seed).unwrap();
        let mut dice = Dice::new(seed);
        let mut game = Game::new(worlds::random(seed), seed);
        let map = Map::of(&game.world);
        let factions: Vec<_> = (0..map.factions).map(FactionId::from_index).collect();
        let mut scripts: Vec<_> = factions
            .iter()
            .map(|&f| Script::new(f, seed, mood))
            .collect();
        let mut kept: Vec<Option<Plans>> = vec![None; factions.len()];
        while game.state.tick < last && !game.is_over() {
            let (orders, works) = play(&mut game, &mut scripts);
            // 이 틱의 명령을 모두 내고, 그것이 적용되기 전에 끊긴다.
            let (mut next, mut given) = (Vec::new(), Vec::new());
            for (index, &faction) in factions.iter().enumerate() {
                let mut staff = game.staffs[index].clone();
                let mine = orders.iter().filter(|(f, _)| *f == faction);
                for (_, order) in mine {
                    let _ = staff.order(order);
                }
                let own = works.iter().filter(|c: &&Command| c.faction == faction);
                let mut pending: Vec<_> = own.map(|c| c.order.clone()).collect();
                pending.extend(staff.commands());
                let what = format!("seed {seed}, tick {}, {faction:?}", game.state.tick);
                let view = &game.views[index];
                // 처음에는 서버에 있는 것에서 시작한다. 정한 것이 달라졌을 때만 맡기므로 몇 틱 전의 것일 수 있다.
                let plans = staff.plans();
                given.push(plans.clone());
                let changed = |kept: &Plans| plans.since(kept) != Change::Nothing;
                if kept[index].as_ref().is_none_or(changed) {
                    kept[index] = Some(plans);
                }
                let old = kept[index].as_ref();
                let mut again = Staff::restart(map.clone(), faction, view, &pending, old);
                assert_eq!(moves(&again.commands()), Vec::<&Basic>::new(), "{what}");
                let waits = |s: &mut Staff| s.armies().map(|a| a.wait).collect::<Vec<_>>();
                reasons += usize::from(waits(&mut again) != waits(&mut staff));
                for _ in 0..5 {
                    again = restarted(&map, faction, view, &pending, &mut again);
                    let given = again.commands();
                    assert_eq!(moves(&given), Vec::<&Basic>::new(), "{what}");
                    assert_eq!(again.plans(), staff.plans(), "{what}");
                    let then: Vec<_> = staff.divisions().iter().map(|d| doing(view, d)).collect();
                    let now: Vec<_> = again.divisions().iter().map(|d| doing(view, d)).collect();
                    assert_eq!(now, then, "{what}");
                    assert!(again.cut_short().is_empty(), "{what}");
                    // 멈춰 둔 야전군이 보이는 구간은 멈춘 때의 것일 수도 있다. 그래도 없던 구간이 생기지는 않는다.
                    let drawn = |s: &mut Staff| -> Vec<_> {
                        s.armies().map(|a| !a.sectors.is_empty()).collect()
                    };
                    assert_eq!(drawn(&mut again), drawn(&mut staff), "{what}");
                    let sectors = |s: &mut Staff| -> Vec<_> {
                        let running = s.armies().filter(|a| a.running);
                        running.map(|a| a.sectors.clone()).collect()
                    };
                    assert_eq!(sectors(&mut again), sectors(&mut staff), "{what}");
                    restarts += 1;
                }
                let divisions = staff.divisions();
                let walks = |d: &&Division| !d.path.is_empty();
                walking += divisions.iter().filter(walks).count();
                let manual = |d: &&Division| d.assignment == Assignment::Manual;
                by_hand += divisions.iter().filter(manual).count();
                next.push(again);
                fields += staff.armies().filter(|a| !a.sectors.is_empty()).count();
            }
            if builds && dice.roll(4) == 0 {
                let at = dice.roll(game.state.provinces.len());
                game.state.provinces[at].factory = u8::try_from(dice.roll(6)).unwrap();
            }
            game.step(&orders, &works);
            // 그 틱이 지난 뒤에 내는 이동도 같다. 적지 앞에서 길이 끊긴 채 모이던 사단만 다를 수 있다: 쉬던 중인지 가던 중인지
            // 서버의 길로는 알 수 없어 쉬던 것으로 본다. 그런 사단은 조직력을 조금 더 채우고 간다.
            for (index, mut again) in next.into_iter().enumerate() {
                let mut staff = game.staffs[index].clone();
                // 명령이 적용된 것을 보지 못한 채 돌아왔다. 끊기지 않았어도 낼 것이 없으면 돌아온 참모도 내지 않는다.
                let (view, map) = (&game.views[index], map.clone());
                let mut unseen =
                    Staff::restart(map, factions[index], view, &[], Some(&given[index]));
                let waits = |s: &mut Staff| s.armies().map(|a| a.wait).collect::<Vec<_>>();
                // 이동을 다음 뷰로 미뤄도 기다리는 까닭은 바로 보인다.
                let shown = waits(&mut unseen)
                    .into_iter()
                    .zip(waits(&mut staff.clone()));
                unlike += shown.filter(|(now, then)| now != then).count();
                if moves(&staff.clone().commands()).is_empty() {
                    let tick = game.state.tick;
                    let given = unseen.commands();
                    assert_eq!(
                        moves(&given),
                        Vec::<&Basic>::new(),
                        "seed {seed}, tick {tick}"
                    );
                }
                again.observe(&game.views[index]);
                let (now, then) = (again.commands(), staff.commands());
                let mut gathers = |id| {
                    let d = staff.divisions().iter().find(|d| d.id == id).unwrap();
                    matches!(d.assignment, Assignment::Rally | Assignment::Recovering)
                };
                let (now, then) = (moves(&now), moves(&then));
                let odd = |a: &[&Basic], b: &[&Basic]| -> Vec<DivisionId> {
                    let odd = a.iter().filter(|o| !b.contains(o));
                    odd.filter_map(|o| o.division()).collect()
                };
                for id in odd(&now, &then).into_iter().chain(odd(&then, &now)) {
                    let tick = game.state.tick;
                    assert!(gathers(id), "seed {seed}, tick {tick}, {id:?}");
                    late[usize::from(builds)] += 1;
                }
            }
        }
    }
    println!(
        "{restarts} restarts, {walking} walking, {by_hand} by hand, {fields} with sectors, {late:?} late, {reasons} reasons, {unlike} unlike"
    );
    assert!(late[0] <= 24 && late[1] <= 30);
    assert!(restarts > 10_000 && walking > 5_000 && by_hand > 500 && fields > 200);
    assert!(reasons <= 5 && unlike <= 20);
}

/// 군단의 사단 하나를 직접 보낸 것만 잃었으면, 돌아와도 그 군단의 다른 사단은 그대로다.
#[test]
fn a_move_by_hand_that_never_arrived_leaves_the_rest_of_the_corps() {
    let mut losses = 0;
    for seed in [2, 58] {
        let mut game = Game::new(worlds::random(seed), seed);
        let map = Map::of(&game.world);
        let factions: Vec<_> = (0..map.factions).map(FactionId::from_index).collect();
        let scripts = factions
            .iter()
            .map(|&f| Script::new(f, seed, Mood::Sectors));
        let mut scripts: Vec<_> = scripts.collect();
        while game.state.tick < 100 && !game.is_over() {
            let (orders, works) = play(&mut game, &mut scripts);
            for (index, &faction) in factions.iter().enumerate() {
                let view = &game.views[index];
                let mut staff = game.staffs[index].clone();
                let pending = staff.commands();
                let walks =
                    |d: &&Division| d.corps.is_some() && !d.retreating && !d.path.is_empty();
                let walking: Vec<_> = staff
                    .divisions()
                    .iter()
                    .filter(walks)
                    .map(|d| d.id)
                    .collect();
                for division in walking {
                    for destination in (0..map.provinces.len()).step_by(3).map(p) {
                        let mut staff = staff.clone();
                        let order = Order::Move {
                            division,
                            destination,
                        };
                        if staff.order(&order).is_err() {
                            continue;
                        }
                        let plans = staff.plans();
                        let lost = staff.commands();
                        let alone = |o: &&Basic| o.division() == Some(division);
                        if lost.is_empty() || !moves(&lost).iter().all(alone) {
                            continue;
                        }
                        let map = map.clone();
                        let mut again = Staff::restart(map, faction, view, &pending, Some(&plans));
                        let given = again.commands();
                        let tick = game.state.tick;
                        assert!(moves(&given).iter().all(alone), "{seed} {tick} {given:?}");
                        losses += 1;
                    }
                }
            }
            game.step(&orders, &works);
        }
    }
    assert!(losses > 1_000, "{losses}");
}

/// 한 나라의 판. 상대는 없고, 검사가 땅의 주인을 바로 바꾼다.
struct Away {
    engine: Engine,
    state: sim::State,
    staff: Staff,
}

impl Away {
    const US: usize = 0;

    /// 가로 `width`, 세로 `height`의 격자. 앞의 `ours`열이 우리 땅이고, 군단 하나의 사단들이 `at`에 있다.
    fn new(width: usize, height: usize, ours: usize, at: &[usize]) -> (Self, ArmyId) {
        let mut world = grid(width, height, 2, 0);
        let army = add_army(&mut world, Self::US, "A");
        for &at in at {
            add_division(&mut world, Self::US, at, Some(army));
        }
        (Self::of(world, width, ours), army)
    }

    /// 가로 `width`의 격자에서 앞의 `ours`열이 우리 땅인 판.
    fn of(world: sim::World, width: usize, ours: usize) -> Self {
        let mut engine = Engine::new(world);
        let mut state = engine.initial_state(1);
        for (index, province) in state.provinces.iter_mut().enumerate() {
            let owner = usize::from(index % width >= ours);
            province.controller = Some(FactionId::from_index(owner));
        }
        let staff = Staff::new(Map::of(engine.world()), Self::us());
        let mut game = Self {
            engine,
            state,
            staff,
        };
        let view = game.view();
        game.staff.observe(&view);
        game
    }

    fn us() -> FactionId {
        FactionId::from_index(Self::US)
    }

    fn view(&self) -> View {
        View::build(self.engine.world(), &self.state, Self::us())
    }

    fn start(&mut self, army: ArmyId, task: Task) {
        let order_id = 1;
        self.staff
            .order(&Order::Queue {
                army,
                order_id,
                task,
            })
            .unwrap();
        self.staff.order(&Order::Start { army }).unwrap();
    }

    fn run(&mut self, ticks: u64) {
        for _ in 0..ticks {
            let orders = self.staff.commands().into_iter();
            let faction = Self::us();
            let commands: Vec<_> = orders.map(|order| Command { faction, order }).collect();
            self.engine.step(&mut self.state, &commands);
            let view = self.view();
            self.staff.observe(&view);
        }
    }

    /// 사단들이 선 칸. 칸의 번호 순이고, 겹쳐 섰으면 그만큼 되풀이한다.
    fn stands(&self) -> Vec<ProvinceId> {
        let mut at: Vec<_> = self.state.divisions.iter().map(|d| d.location).collect();
        at.sort_unstable();
        at
    }

    /// 끊긴 사이에 한 틱이 흐르며 땅의 주인이 바뀌었다. 다시 접속한 참모와, 끊기지 않고 그것을 본 참모.
    fn lose_sight(mut self, change: &[(usize, usize)]) -> (Staff, Staff) {
        let _ = self.staff.commands();
        let plans = self.staff.plans();
        self.engine.step(&mut self.state, &[]);
        for &(at, owner) in change {
            self.state.provinces[at].controller = Some(FactionId::from_index(owner));
        }
        let view = self.view();
        let map = Map::of(self.engine.world());
        let again = Staff::restart(map, Self::us(), &view, &[], Some(&plans));
        self.staff.observe(&view);
        (again, self.staff)
    }
}

fn p(index: usize) -> ProvinceId {
    ProvinceId::from_index(index)
}

/// 조직마다 남은 작전, 실행하는가, 끝난 까닭.
fn operations(staff: &mut Staff) -> impl PartialEq + std::fmt::Debug + use<> {
    let armies = staff.armies();
    let of = |a: &staff::Army| (a.queue.clone(), a.running, a.wait, a.ended);
    armies.map(of).collect::<Vec<_>>()
}

fn same(again: &mut Staff, staff: &mut Staff, moved: usize) {
    let (given, expected) = (again.commands(), staff.commands());
    assert_eq!(moves(&given), moves(&expected));
    assert_eq!(moves(&given).len(), moved);
    assert_eq!(operations(again), operations(staff));
}

/// 끊긴 사이에 전선이 옮겨 갔으면 사단들이 새 전선으로 간다.
#[test]
fn a_front_that_moved_out_of_sight_is_manned_again() {
    let (mut game, army) = Away::new(8, 4, 4, &[3, 11, 19, 27]);
    game.start(army, Task::Front(p(3)));
    game.run(3);
    let gained = [(4, 0), (12, 0), (20, 0), (28, 0)];
    let (mut again, mut staff) = game.lose_sight(&gained);
    same(&mut again, &mut staff, 4);
}

/// 적의 땅을 마주한 전선은 그 나라가 우리에게서 빼앗은 칸도 따라간다. 이어지던 칸을 우리가 얻어 외따로 남았어도 그렇다.
#[test]
fn a_front_against_a_land_follows_what_was_lost_out_of_sight() {
    let (mut game, army) = Away::new(8, 1, 4, &[1]);
    game.start(army, Task::Front(p(4)));
    game.run(1);
    let (mut again, mut staff) = game.lose_sight(&[(3, 1), (4, 0)]);
    let (given, expected) = (again.commands(), staff.commands());
    assert_eq!(moves(&given), moves(&expected));
    assert_eq!(operations(&mut again), operations(&mut staff));
}

/// 끊긴 사이에 칠 칸을 다 얻었으면 그 칸들에 나눠 선다.
#[test]
fn an_area_that_was_taken_out_of_sight_is_held() {
    let (mut game, army) = Away::new(8, 4, 4, &[11, 11, 11]);
    game.start(army, Task::Occupy(vec![p(4), p(12), p(20)]));
    game.run(1);
    for d in &mut game.state.divisions {
        (d.location, d.path) = (p(12), Default::default());
    }
    let (mut again, mut staff) = game.lose_sight(&[(4, 0), (12, 0), (20, 0)]);
    same(&mut again, &mut staff, 2);
}

/// 포위한 땅이 보지 못한 사이에 본토와 이어졌으면 그 작전은 실패한 것이다.
#[test]
fn a_pocket_that_was_relieved_out_of_sight_is_lost() {
    let (mut game, army) = Away::new(8, 1, 5, &[2]);
    game.state.provinces[3].controller = Some(FactionId::from_index(1));
    game.state.tick += 1;
    let view = game.view();
    game.staff.observe(&view);
    game.start(army, Task::Destroy(p(3)));
    game.run(1);
    let (mut again, mut staff) = game.lose_sight(&[(4, 1)]);
    let (given, expected) = (again.commands(), staff.commands());
    assert_eq!(moves(&given), moves(&expected));
    assert_eq!(moves(&given).len(), 1, "가던 사단을 세운다");
    assert_eq!(operations(&mut again), operations(&mut staff));
}

/// 포위한 땅이 이미 그 나라의 본토이면, 보지 못한 사이에 칸 하나를 되찾겼다고 포위가 풀린 것은 아니다.
#[test]
fn a_pocket_that_only_grew_out_of_sight_is_still_fought() {
    // 남은 땅이 공장이 있어 더 큰 때와, 되찾긴 칸과 크기가 같은 때.
    for factory in [1, 0] {
        let (mut game, army) = Away::new(9, 1, 5, &[1]);
        // 3은 외딴 땅이고 본토는 5부터다. 맡은 뒤에 본토를 모두 얻어 3이 본토가 된다.
        game.state.provinces[3].controller = Some(FactionId::from_index(1));
        game.state.tick += 1;
        let view = game.view();
        game.staff.observe(&view);
        game.start(army, Task::Destroy(p(3)));
        for province in &mut game.state.provinces[5..9] {
            province.controller = Some(FactionId::from_index(0));
        }
        game.state.provinces[3].factory = factory;
        game.run(1);
        let (mut again, mut staff) = game.lose_sight(&[(2, 1)]);
        let (given, expected) = (again.commands(), staff.commands());
        assert_eq!(moves(&given), moves(&expected));
        assert_eq!(operations(&mut again), operations(&mut staff));
        assert!(again.armies().all(|a| a.running), "{factory}");
    }
}

/// 땅의 주인은 그대로이고 공장만 줄어 상대의 본토가 달라졌다. 끊기지 않은 참모는 소탕의 대상을 다시 구하지 않으므로, 멈춘 판에서
/// 다시 접속해도 그렇다. 주인이 바뀌면 둘 다 다시 구한다.
#[test]
fn a_sweep_keeps_its_targets_when_only_factories_changed() {
    // 우리 땅이 상대의 땅을 둘로 가른다. 공장이 있는 오른쪽이 본토이고, 왼쪽이 소탕할 곳이다.
    let (mut game, army) = Away::new(9, 1, 9, &[5]);
    for (at, factory) in [(0, 0), (1, 0), (2, 0), (3, 0), (7, 3), (8, 0)] {
        game.state.provinces[at].controller = Some(FactionId::from_index(1));
        game.state.provinces[at].factory = factory;
    }
    game.state.tick += 1;
    let view = game.view();
    game.staff.observe(&view);
    game.start(army, Task::Destroy(p(5)));
    let targets = |staff: &mut Staff| staff.armies().next().unwrap().queue[0].targets().to_vec();
    assert_eq!(targets(&mut game.staff), [0, 1, 2, 3].map(p));
    game.state.provinces[7].factory = 0;
    game.run(1);
    let map = Map::of(game.engine.world());
    let pending = game.staff.commands();
    let (view, plans) = (game.view(), game.staff.plans());
    let mut again = Staff::restart(map, Away::us(), &view, &pending, Some(&plans));
    assert_eq!(moves(&again.commands()), Vec::<&Basic>::new());
    assert_eq!(targets(&mut again), [0, 1, 2, 3].map(p));
    assert_eq!(operations(&mut again), operations(&mut game.staff));
    let (mut again, mut staff) = game.lose_sight(&[(6, 1)]);
    let (given, expected) = (again.commands(), staff.commands());
    assert_eq!(moves(&given), moves(&expected));
    assert_eq!(targets(&mut again), [6, 7, 8].map(p));
    assert_eq!(operations(&mut again), operations(&mut staff));
}

/// 계획은 닿고 이동이 닿지 않았으면(그 사이에 끊겼거나, 멈춘 판에서 서버를 껐다 켰다) 자리를 다시 나눠 낸다. 일부만 닿았어도, 돌아온 뒤에
/// 틱이 지나 있어도 그렇다. 모두 닿았으면 새로 낼 것이 없다.
#[test]
fn posts_whose_marches_never_arrived_are_given_again() {
    let area = [3, 11, 19, 27];
    for (arrived, later) in [(0, 0), (1, 0), (2, 0), (0, 1), (0, 5), (0, 50)] {
        let (mut game, army) = Away::new(8, 4, 4, &[3, 3, 11, 11]);
        game.start(army, Task::Occupy(area.map(p).to_vec()));
        let plans = game.staff.plans();
        let given = game.staff.commands();
        assert_eq!(moves(&given).len(), 2);
        for _ in 0..later {
            game.engine.step(&mut game.state, &[]);
        }
        let map = Map::of(game.engine.world());
        let view = game.view();
        let pending = &given[..arrived];
        let what = format!("{arrived} arrived, {later} ticks later");
        game.staff = Staff::restart(map, Away::us(), &view, pending, Some(&plans));
        if arrived == given.len() {
            assert_eq!(moves(&game.staff.clone().commands()), Vec::<&Basic>::new());
        }
        let faction = Away::us();
        let pending = pending.iter().cloned();
        let pending: Vec<_> = pending.map(|order| Command { faction, order }).collect();
        let more = game.staff.commands();
        let more = more.into_iter().map(|order| Command { faction, order });
        let all: Vec<_> = pending.into_iter().chain(more).collect();
        game.engine.step(&mut game.state, &all);
        let view = game.view();
        game.staff.observe(&view);
        game.run(100);
        let mut held: Vec<_> = game.state.divisions.iter().map(|d| d.location).collect();
        held.sort();
        assert_eq!(held, area.map(p), "{what}");
    }
}

/// 앞의 명령은 닿아 기다리고 뒤의 것만 잃었을 때도 같다. 앞에서 보낸 곳도 새 작전이 맡은 칸이라, 가는 곳만 봐서는 제자리로 보인다.
/// 서버를 껐다 켜 둘 다 사라졌어도 같고, 둘 다 닿았으면 새로 낼 것이 없다.
#[test]
fn a_later_order_that_never_arrived_is_told_from_the_one_before_it() {
    // 서 있던 칸, 먼저 맡긴 칸, 고쳐 맡긴 칸. 앞의 판은 먼저 보낸 곳이, 뒤의 판은 서 있던 곳이 고친 작전에도 들어 있다.
    let wide: [(&[usize], &[usize], &[usize]); 2] = [
        (&[2, 2, 10, 10], &[3, 11], &[3, 11, 19, 27]),
        (&[3, 3, 3, 3], &[11], &[3, 19, 27]),
    ];
    let cells = |cells: &[usize]| cells.iter().copied().map(p).collect::<Vec<_>>();
    let cases = [(0, false), (1, false), (2, false), (1, true), (2, true)];
    for ((stood, one, other), (arrived, applied)) in
        wide.into_iter().flat_map(|w| cases.map(|c| (w, c)))
    {
        let (mut game, army) = Away::new(8, 4, 4, stood);
        game.start(army, Task::Occupy(cells(one)));
        let first = game.staff.commands();
        let task = Task::Occupy(cells(other));
        let order_id = 1;
        let wider = Order::Replace {
            army,
            order_id,
            task,
        };
        game.staff.order(&wider).unwrap();
        let plans = game.staff.plans();
        let second = game.staff.commands();
        assert!(!moves(&first).is_empty() && !moves(&second).is_empty());
        let mut pending = [first, second][..arrived].concat();
        if applied {
            let faction = Away::us();
            let all = core::mem::take(&mut pending).into_iter();
            let all: Vec<_> = all.map(|order| Command { faction, order }).collect();
            game.engine.step(&mut game.state, &all);
        }
        let map = Map::of(game.engine.world());
        let view = game.view();
        game.staff = Staff::restart(map, Away::us(), &view, &pending, Some(&plans));
        let faction = Away::us();
        let more = game.staff.commands();
        assert_eq!(moves(&more).is_empty(), arrived == 2, "{arrived}");
        let all = pending.into_iter().chain(more);
        let all: Vec<_> = all.map(|order| Command { faction, order }).collect();
        game.engine.step(&mut game.state, &all);
        let view = game.view();
        game.staff.observe(&view);
        game.run(150);
        let mut held: Vec<_> = game.state.divisions.iter().map(|d| d.location).collect();
        held.sort();
        held.dedup();
        assert_eq!(held, cells(other), "{stood:?} {arrived}");
    }
}

/// 적 칸에서 싸우던 군단 없는 사단을 돌려세운 것이 닿지 않았으면 다시 물러난다. 그 칸에 멈춰 세우지 않는다.
#[test]
fn a_withdrawal_that_never_arrived_is_given_again() {
    let mut world = grid(8, 1, 2, 0);
    add_division(&mut world, Away::US, 3, None);
    add_division(&mut world, 1, 4, None);
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    for (index, province) in state.provinces.iter_mut().enumerate() {
        province.controller = Some(FactionId::from_index(usize::from(index >= 4)));
    }
    let staff = Staff::new(Map::of(engine.world()), Away::us());
    let mut game = Away {
        engine,
        state,
        staff,
    };
    let view = game.view();
    game.staff.observe(&view);
    let division = DivisionId(1);
    let destination = p(5);
    let order = Order::Move {
        division,
        destination,
    };
    game.staff.order(&order).unwrap();
    while game.staff.divisions()[0].entered_from.is_none() {
        assert!(game.state.tick < 300);
        game.run(1);
    }
    game.staff.order(&Order::Recall { division }).unwrap();
    let plans = game.staff.plans();
    let expected = game.staff.commands();
    assert!(!expected.is_empty());
    let map = Map::of(game.engine.world());
    let mut again = Staff::restart(map, Away::us(), &game.view(), &[], Some(&plans));
    assert_eq!(again.commands(), expected);
}

/// 싸우던 군단을 멈추거나 후방으로 모은 것이 닿지 않았으면, 돌아온 틱에 바로 다시 물러난다.
#[test]
fn a_corps_called_off_in_vain_is_called_off_again() {
    let mut world = grid(8, 1, 2, 0);
    let army = add_army(&mut world, Away::US, "A");
    add_division(&mut world, Away::US, 3, Some(army));
    add_division(&mut world, 1, 4, None);
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    for (index, province) in state.provinces.iter_mut().enumerate() {
        province.controller = Some(FactionId::from_index(usize::from(index >= 4)));
    }
    let staff = Staff::new(Map::of(engine.world()), Away::us());
    let mut game = Away {
        engine,
        state,
        staff,
    };
    let view = game.view();
    game.staff.observe(&view);
    game.start(army, Task::Occupy(vec![p(4)]));
    while game.staff.divisions()[0].entered_from.is_none() {
        assert!(game.state.tick < 300);
        game.run(1);
    }
    let destination = p(0);
    let rally = Order::MoveArmy { army, destination };
    for order in [Order::Stop { army }, Order::Cancel { army }, rally] {
        let mut staff = game.staff.clone();
        staff.order(&order).unwrap();
        let plans = staff.plans();
        let expected = staff.commands();
        assert!(!expected.is_empty());
        let map = Map::of(game.engine.world());
        let mut again = Staff::restart(map, Away::us(), &game.view(), &[], Some(&plans));
        assert_eq!(again.commands(), expected, "{order:?}");
    }
}

/// 전선의 군단을 후방으로 모은 것이 닿지 않았으면 지금 있는 칸에서 바로 간다. 적지를 거치지 않고, 걷던 곳을 들르지도 않는다.
#[test]
fn a_rally_that_never_arrived_goes_straight_from_where_it_is() {
    for heading in [None, Some(27), Some(4)] {
        let (mut game, army) = Away::new(8, 4, 4, &[3, 11]);
        if let Some(to) = heading {
            game.start(army, Task::Occupy(vec![p(to)]));
            game.run(2);
        }
        let destination = p(0);
        let order = Order::MoveArmy { army, destination };
        game.staff.order(&order).unwrap();
        let plans = game.staff.plans();
        let expected = game.staff.commands();
        assert!(!moves(&expected).is_empty());
        let map = Map::of(game.engine.world());
        let mut again = Staff::restart(map, Away::us(), &game.view(), &[], Some(&plans));
        assert_eq!(moves(&again.commands()), moves(&expected), "{heading:?}");
    }
}

/// 나눠 준 이동이 적용된 것을 보지 못하고 끊겼어도, 돌아오면 가던 자리로 마저 간다.
#[test]
fn posts_whose_marches_were_applied_unseen_are_walked_on_to() {
    for later in [1, 3, 10] {
        let (mut game, army) = Away::new(8, 4, 4, &[3, 3, 11, 11]);
        game.start(army, Task::Occupy([3, 11, 19, 27].map(p).to_vec()));
        let plans = game.staff.plans();
        let faction = Away::us();
        let given = game.staff.commands().into_iter();
        let mut given: Vec<_> = given.map(|order| Command { faction, order }).collect();
        for _ in 0..later {
            game.engine.step(&mut game.state, &given);
            given.clear();
        }
        let map = Map::of(game.engine.world());
        let mut again = Staff::restart(map, faction, &game.view(), &[], Some(&plans));
        assert_eq!(moves(&again.commands()), Vec::<&Basic>::new(), "{later}");
    }
}

/// 야전군이 나눠 준 구간도 같다. 구간은 야전군이 정하고 이동은 군단의 사단들이 받는다.
#[test]
fn a_sector_whose_marches_never_arrived_is_given_again() {
    let mut world = grid(8, 4, 2, 0);
    let corps = ["A", "B"].map(|name| add_army(&mut world, Away::US, name));
    for (n, at) in [3, 11, 19, 27].into_iter().enumerate() {
        add_division(&mut world, Away::US, at, Some(corps[n / 2]));
    }
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    for (index, province) in state.provinces.iter_mut().enumerate() {
        province.controller = Some(FactionId::from_index(usize::from(index % 8 >= 4)));
    }
    let staff = Staff::new(Map::of(engine.world()), Away::us());
    let mut game = Away {
        engine,
        state,
        staff,
    };
    let view = game.view();
    game.staff.observe(&view);
    let order = Order::CreateField { army: corps[0] };
    game.staff.order(&order).unwrap();
    let field = game.staff.armies().find(|a| a.field).unwrap().id;
    let order = Order::AttachCorps {
        army: corps[1],
        field: Some(field),
    };
    game.staff.order(&order).unwrap();
    game.start(field, Task::Front(p(3)));
    game.run(60);
    let order = Order::AssignSector {
        army: field,
        province: p(3),
        corps: Some(corps[1]),
    };
    game.staff.order(&order).unwrap();
    let plans = game.staff.plans();
    let expected = game.staff.commands();
    assert!(!moves(&expected).is_empty());
    let map = Map::of(game.engine.world());
    let mut again = Staff::restart(map, Away::us(), &game.view(), &[], Some(&plans));
    assert_eq!(moves(&again.commands()), moves(&expected));
}

/// 직접 멈춘 것도 닿지 않았으면 다시 멈춘다. 군단이 없는 사단도 그렇다.
#[test]
fn a_halt_that_never_arrived_is_given_again() {
    for independent in [false, true] {
        for later in [0, 2] {
            let (mut game, _) = Away::new(8, 1, 7, &[0]);
            let division = DivisionId(1);
            if independent {
                let divisions = vec![division];
                let to = sim::Membership::Independent;
                game.staff.order(&Order::Assign { divisions, to }).unwrap();
            }
            let go = |destination| Order::Move {
                division,
                destination,
            };
            game.staff.order(&go(p(6))).unwrap();
            game.run(2);
            let here = game.state.divisions[0].location;
            game.staff.order(&go(here)).unwrap();
            let plans = game.staff.plans();
            assert_eq!(game.staff.commands(), [Basic::Halt { division }]);
            for _ in 0..later {
                game.engine.step(&mut game.state, &[]);
            }
            let map = Map::of(game.engine.world());
            let mut again = Staff::restart(map, Away::us(), &game.view(), &[], Some(&plans));
            let given = again.commands();
            assert_eq!(given, [Basic::Halt { division }], "{independent} {later}");
            // 그사이 다른 브라우저가 보낸 이동이 기다리고 있으면 그것을 따른다.
            if independent {
                let path = vec![p(here.index() + 1)];
                let afresh = false;
                let other = Basic::March {
                    division,
                    path,
                    afresh,
                };
                let map = Map::of(game.engine.world());
                let view = game.view();
                let mut again = Staff::restart(map, Away::us(), &view, &[other], Some(&plans));
                assert_eq!(again.commands(), []);
            }
        }
    }
}

/// 서버에는 길의 앞부분만 있다. 다시 접속해도 가려던 곳까지 마저 간다.
#[test]
fn a_way_longer_than_the_server_keeps_is_walked_to_its_end() {
    let (mut game, _) = Away::new(200, 1, 199, &[0]);
    let division = DivisionId(1);
    let to = p(198);
    let order = Order::Move {
        division,
        destination: to,
    };
    game.staff.order(&order).unwrap();
    game.run(2);
    let (mut again, mut staff) = game.lose_sight(&[]);
    assert!(again.cut_short().is_empty());
    assert_eq!(again.divisions()[0].path, staff.divisions()[0].path);
    assert_eq!(again.divisions()[0].path.back(), Some(&to));
}

/// 자리를 비운 사이에 사단이 맡은 땅의 다른 칸에 서도, 돌아오면 끊기지 않은 판과 같은 칸들을 지킨다. 직접 보낸 이동이 끝났을 때도,
/// 새 사단이 나왔을 때도 그렇다. 사단이 칸보다 적어 겹쳐 서지 않았어도 고르게 다시 선다.
#[test]
fn a_front_is_manned_evenly_after_moves_that_ended_out_of_sight() {
    let area = || Task::Occupy(vec![p(3), p(11), p(19), p(27)]);
    // (사단들이 처음 있는 칸, 맡긴 일, 직접 보내는 곳. 없으면 그 군단에 새 사단이 나온다).
    let scenes: [(&str, &[usize], Task, Option<usize>); 6] = [
        ("칸마다 하나", &[3, 11, 19, 27], Task::Front(p(3)), Some(11)),
        ("칸보다 적음", &[3, 19], Task::Front(p(3)), Some(19)),
        (
            "칸보다 많음",
            &[3, 11, 19, 27, 3, 11],
            Task::Front(p(3)),
            Some(27),
        ),
        ("새 사단", &[3, 11, 19], Task::Front(p(3)), None),
        ("점령한 땅", &[3, 11, 19, 27], area(), Some(19)),
        ("점령한 땅의 새 사단", &[3, 11, 19], area(), None),
    ];
    for (what, at, task, to) in scenes {
        let (mut game, army) = Away::new(8, 4, 4, at);
        game.start(army, task);
        game.run(60);
        if let Some(to) = to {
            // 전선의 끝에 선 사단을 보낸다.
            let division = game.state.divisions.iter().find(|d| d.location != p(to));
            let division = division.unwrap().id;
            let destination = p(to);
            let order = Order::Move {
                division,
                destination,
            };
            game.staff.order(&order).unwrap();
        }
        game.run(1);
        let _ = game.staff.commands();
        let plans = game.staff.plans();
        if to.is_none() {
            let mut new = game.state.divisions[0].clone();
            new.id = DivisionId(99);
            game.state.divisions.push(new);
        }
        // 끊기지 않은 판.
        let (state, staff) = (game.state.clone(), game.staff.clone());
        let view = game.view();
        game.staff.observe(&view);
        game.run(400);
        let expected = game.stands();
        // 끊긴 판. 이미 낸 길만 마저 걷는다.
        (game.state, game.staff) = (state, staff);
        for _ in 0..100 {
            game.engine.step(&mut game.state, &[]);
        }
        let (view, map) = (game.view(), Map::of(game.engine.world()));
        assert_ne!(
            game.stands(),
            expected,
            "{what}: 돌아오기 전에 고르지 않게 서 있어야 한다"
        );
        // 판이 멈춘 채로 새로고침을 거듭한다. 그때마다 맡긴 계획은 이 틱의 것이 된다.
        let mut plans = plans;
        for _ in 0..3 {
            game.staff = Staff::restart(map.clone(), Away::us(), &view, &[], Some(&plans));
            assert_eq!(
                moves(&game.staff.commands()),
                Vec::<&Basic>::new(),
                "{what}"
            );
            plans = game.staff.plans();
        }
        game.run(300);
        assert_eq!(game.stands(), expected, "{what}");
        // 고르게 선 다음에는 다시 접속해도 아무도 움직이지 않는다.
        let plans = game.staff.plans();
        let before = game.state.divisions.clone();
        for _ in 0..3 {
            game.engine.step(&mut game.state, &[]);
        }
        let (view, map) = (game.view(), Map::of(game.engine.world()));
        game.staff = Staff::restart(map, Away::us(), &view, &[], Some(&plans));
        game.run(3);
        let places = |of: &[sim::Division]| -> Vec<_> {
            let of = of.iter();
            of.map(|d| (d.id, d.location, d.path.clone())).collect()
        };
        assert_eq!(places(&game.state.divisions), places(&before), "{what}");
    }
}

/// 틱이 흐른 뒤에 돌아온 참모를, 그사이를 지켜봤지만 명령은 하나도 닿지 않은 참모와 견준다. 전선이나 점령한 땅을 지키는 군단은
/// 같은 칸에 서고, 끊기지 않았으면 서 있었을 사단을 지키러 보내지 않는다.
#[test]
fn a_return_after_a_while_mans_the_same_provinces() {
    let (mut compared, mut unlike, mut restless) = (0, 0, 0);
    let moods = [Mood::Everything, Mood::Field, Mood::Sectors, Mood::Mainland];
    for seed in 0..24 {
        let mut game = Game::new(worlds::random(seed), seed);
        let map = Map::of(&game.world);
        let mut engine = Engine::new(game.world.clone());
        let factions: Vec<_> = (0..map.factions).map(FactionId::from_index).collect();
        let mood = moods[usize::try_from(seed).unwrap() % 4];
        let scripts = factions.iter().map(|&f| Script::new(f, seed, mood));
        let mut scripts: Vec<_> = scripts.collect();
        while game.state.tick < 300 && !game.is_over() {
            let (orders, works) = play(&mut game, &mut scripts);
            game.step(&orders, &works);
            if !game.state.tick.is_multiple_of(7) {
                continue;
            }
            for (index, &faction) in factions.iter().enumerate() {
                let mut watching = game.staffs[index].clone();
                let given = watching.commands().into_iter();
                let given: Vec<_> = given.map(|order| Command { faction, order }).collect();
                let plans = watching.plans();
                let mut state = game.state.clone();
                engine.step(&mut state, &given);
                let mut view = View::build(&game.world, &state, faction);
                watching.observe(&view);
                for _ in 0..20 {
                    engine.step(&mut state, &[]);
                    view = View::build(&game.world, &state, faction);
                    watching.observe(&view);
                }
                let mut again = Staff::restart(map.clone(), faction, &view, &[], Some(&plans));
                // 돌아온 참모는 다음 뷰에서 정한다.
                let _ = again.commands();
                engine.step(&mut state, &[]);
                view = View::build(&game.world, &state, faction);
                again.observe(&view);
                watching.observe(&view);
                let posts = |staff: &mut Staff, corps: ArmyId| -> Option<Vec<ProvinceId>> {
                    let divisions = staff.divisions().iter();
                    let mine = divisions.filter(|d| d.corps == Some(corps) && !d.retreating);
                    let mut posts = Vec::new();
                    for d in mine.filter(|d| d.assignment != Assignment::Manual) {
                        posts.push(d.post.filter(|_| d.assignment == Assignment::Hold)?);
                    }
                    posts.sort_unstable();
                    Some(posts)
                };
                let corps: Vec<_> = view.armies.iter().map(|a| a.id).collect();
                for corps in corps {
                    let expected = posts(&mut watching, corps).filter(|p| !p.is_empty());
                    let Some(expected) = expected else { continue };
                    compared += 1;
                    unlike += usize::from(posts(&mut again, corps).as_ref() != Some(&expected));
                }
                let (now, then) = (again.commands(), watching.commands());
                let still: Vec<_> = moves(&then).iter().map(|o| o.division()).collect();
                let moving = moves(&now);
                let extra = moving.iter().filter(|o| !still.contains(&o.division()));
                // 공격과 집결은 고를 자리가 같은 값일 때 달라질 수 있다(operations.md §8).
                let guards = |id| {
                    let mut divisions = again.observed().1.iter();
                    divisions.any(|d| Some(d.id) == id && d.assignment == Assignment::Hold)
                };
                restless += extra.filter(|o| guards(o.division())).count();
            }
        }
    }
    println!("{compared} corps on guard, {unlike} on other provinces, {restless} moves too many");
    // 자리를 다시 나누지 않으면 38이다. 남은 셋은 지키는 것과 집결이나 공격을 달리 읽은 것이다. 더 간 하나는 끊긴 사이에 둘레의
    // 땅이 여러 번 바뀐 전선이다: 돌아온 참모는 지금의 땅에서 다시 그어, 줄어든 채로 있던 전선보다 넓게 지킨다(operations.md §8).
    assert!(compared > 1_000 && unlike <= 3 && restless <= 1);
}

/// 자리를 비운 사이에 한 군단의 사단이 다른 칸에 섰어도, 같은 국경을 따로 맡은 다른 군단은 그대로 서 있다. 걷던 사단은 가던 칸으로
/// 간다.
#[test]
fn a_return_moves_only_the_corps_that_stands_unevenly() {
    for ticks in [1, 5, 60] {
        let mut world = grid(8, 6, 2, 0);
        let corps = [(); 2].map(|()| add_army(&mut world, Away::US, "A"));
        for (at, army) in [(0, 0), (8, 0), (16, 0), (3, 1), (19, 1), (43, 1)] {
            add_division(&mut world, Away::US, at, Some(corps[army]));
        }
        let mut game = Away::of(world, 8, 4);
        for army in corps {
            game.start(army, Task::Front(p(3)));
        }
        game.run(ticks);
        let other = |d: &&sim::Division| d.army == Some(corps[1]);
        let division = game.state.divisions.iter().find(other).unwrap().id;
        let destination = p(35);
        let order = Order::Move {
            division,
            destination,
        };
        game.staff.order(&order).unwrap();
        game.run(1);
        let _ = game.staff.commands();
        let plans = game.staff.plans();
        let going = |game: &Away, corps: ArmyId| -> Vec<_> {
            let mine = game
                .state
                .divisions
                .iter()
                .filter(|d| d.army == Some(corps));
            mine.map(|d| d.path.back().copied().unwrap_or(d.location))
                .collect()
        };
        let before = going(&game, corps[0]);
        for _ in 0..150 {
            game.engine.step(&mut game.state, &[]);
        }
        let moved = going(&game, corps[1]);
        let (view, map) = (game.view(), Map::of(game.engine.world()));
        game.staff = Staff::restart(map, Away::us(), &view, &[], Some(&plans));
        for _ in 0..200 {
            game.run(1);
            assert_eq!(going(&game, corps[0]), before, "{ticks}");
        }
        assert_ne!(going(&game, corps[1]), moved, "{ticks}");
    }
}

/// 직접 보낸 곳에 닿은 사단을 군단이 다시 부른다. 바로 맡기지 않아도 되는 계획([`Change::Ground`])이 서버에 닿지 않았더라도, 어느
/// 틱에 돌아오든 가다가 끊겼다고 알리지 않는다. 옆 칸에 잠깐 다녀올 때도 그렇다.
#[test]
fn a_division_that_got_there_and_was_called_back_is_not_cut_short() {
    for rally in [false, true] {
        for destination in [p(8), p(2)] {
            let (mut game, army) = Away::new(8, 4, 4, &[3, 11, 19, 27]);
            if rally {
                let destination = p(3);
                let order = Order::MoveArmy { army, destination };
                game.staff.order(&order).unwrap();
            } else {
                game.start(army, Task::Front(p(3)));
            }
            game.run(30);
            let division = game.state.divisions[0].id;
            let order = Order::Move {
                division,
                destination,
            };
            game.staff.order(&order).unwrap();
            let mut kept = game.staff.plans();
            let (mut arrived, mut back) = (false, false);
            for tick in 0..200 {
                // 명령을 정하고, 계획을 맡기고, 명령을 보낸다.
                let faction = Away::us();
                let given = game.staff.commands().into_iter();
                let given: Vec<_> = given.map(|order| Command { faction, order }).collect();
                let plans = game.staff.plans();
                if plans.since(&kept) == Change::Decisions {
                    kept = plans;
                }
                game.engine.step(&mut game.state, &given);
                let at = game.state.divisions[0].location;
                arrived |= at == destination;
                back |= arrived && at == p(3);
                let (view, map) = (game.view(), Map::of(game.engine.world()));
                let again = Staff::restart(map, faction, &view, &[], Some(&kept));
                let what = format!("to {destination:?}, {tick} ticks later, rally {rally}");
                assert_eq!(again.cut_short(), [], "{what}");
                game.staff.observe(&view);
            }
            // 집결을 마친 군단은 다시 부르지 않는다.
            assert!(arrived && back != rally, "{destination:?}, rally {rally}");
        }
    }
}

/// 같은 군단의 사단이라도 직접 보낸 곳에 정말 가지 못했으면 알린다. 선 칸이 군단의 자리여도 그렇다.
#[test]
fn a_division_of_a_corps_that_did_not_get_there_is_cut_short() {
    #[derive(Debug, PartialEq)]
    enum How {
        /// 명령이 닿지 않았다.
        Lost,
        /// 나서다 무너져 전선의 칸에 섰다.
        Broken,
        /// 길 한가운데에 섰다.
        Halfway,
        /// 서버가 되살아나며 판이 명령 전으로 되돌아갔다.
        Rewound,
        /// 무너져 아직 물러나고 있다(이슈 #178).
        Retreating,
    }
    let (rear, enemy) = (&[8][..], &[4][..]);
    let scenes = [
        (rear, How::Lost),
        (rear, How::Broken),
        (rear, How::Halfway),
        (rear, How::Rewound),
        (enemy, How::Broken),
        (&[4, 8], How::Broken), // 적의 칸을 들러 우리 칸으로
        (rear, How::Retreating),
        (enemy, How::Retreating),
        (&[2, 8], How::Retreating), // 들를 곳까지만 갔다
    ];
    for (to, how) in scenes {
        let what = format!("to {to:?}, {how:?}");
        let (mut game, army) = Away::new(8, 4, 4, &[3, 11, 19, 27]);
        game.start(army, Task::Front(p(3)));
        game.run(30);
        let before = game.state.clone();
        let division = game.state.divisions[0].id;
        for (n, &to) in to.iter().enumerate() {
            let destination = p(to);
            let order = match n {
                0 => Order::Move {
                    division,
                    destination,
                },
                _ => Order::MoveNext {
                    division,
                    destination,
                },
            };
            game.staff.order(&order).unwrap();
        }
        if how != How::Lost {
            game.run(1);
        }
        let plans = game.staff.plans();
        match how {
            How::Lost => {}
            How::Broken => game.state.divisions[0].path.clear(),
            How::Halfway => {
                while game.state.divisions[0].location != p(1) {
                    game.run(1);
                }
                game.state.divisions[0].path.clear();
            }
            How::Rewound => game.state = before,
            How::Retreating => {
                while to.len() > 1 && game.state.divisions[0].location != p(to[0]) {
                    game.run(1);
                }
                retreat(&mut game.state, p(11));
            }
        }
        let (view, map) = (game.view(), Map::of(game.engine.world()));
        let mut again = Staff::restart(map.clone(), Away::us(), &view, &[], Some(&plans));
        assert_eq!(again.cut_short(), [division], "{what}");
        // 알린 것은 계획에서 빠져, 또 들어와도 다시 알리지 않는다.
        if how == How::Retreating {
            let once = Staff::restart(map, Away::us(), &view, &[], Some(&again.plans()));
            assert_eq!(once.cut_short(), [], "{what}");
        }
    }
}

/// 첫 사단이 무너져 `to`로 물러난다. 하던 이동은 서버가 거둔다.
fn retreat(state: &mut sim::State, to: ProvinceId) {
    let d = &mut state.divisions[0];
    (d.retreating, d.org, d.progress) = (true, 0, 0);
    d.path.clear();
    d.path.push_back(to);
}

/// 함께 치던 사단이 그 칸을 차지해도, 도중에 무너져 물러나는 사단은 거기 닿은 것이 아니다. 물러나는 동안 돌아오든 다 물러난 다음에
/// 돌아오든 똑같이 알린다.
#[test]
fn a_division_that_broke_where_the_others_won_is_cut_short() {
    let (mut game, _) = Away::new(8, 4, 4, &[3, 11, 19, 27]);
    game.run(1);
    let (division, destination) = (game.state.divisions[0].id, p(2));
    let order = Order::Move {
        division,
        destination,
    };
    game.staff.order(&order).unwrap();
    game.run(1);
    let plans = game.staff.plans();
    while game.state.divisions[0].location != destination {
        game.run(1);
    }
    retreat(&mut game.state, p(1)); // 선 칸은 우리 것이다
    let mut during = 0;
    loop {
        let (view, map) = (game.view(), Map::of(game.engine.world()));
        let again = Staff::restart(map, Away::us(), &view, &[], Some(&plans));
        assert_eq!(again.cut_short(), [division]);
        if !game.state.divisions[0].retreating {
            break;
        }
        during += 1;
        game.engine.step(&mut game.state, &[]);
    }
    assert!(during > 0);
}

/// 야전군의 군단을 해체하라고 하고 끊겼다. 명령이 아직 기다리든 끊긴 사이에 적용됐든, 돌아오면 끊기지 않은 판처럼 남은 군단이 야전군의
/// 전선을 다 맡는다. 명령이 계획보다 먼저 가므로, 맡긴 계획은 해체를 모를 수도 있다(`told`가 거짓).
#[test]
fn a_field_army_covers_for_a_corps_that_was_dissolved_around_a_return() {
    for (applied, told) in [(false, true), (false, false), (true, true), (true, false)] {
        let mut world = grid(8, 4, 2, 0);
        let corps = [(); 2].map(|()| add_army(&mut world, Away::US, "A"));
        for (n, at) in [3, 3, 3, 3, 27, 27].into_iter().enumerate() {
            add_division(&mut world, Away::US, at, Some(corps[usize::from(n >= 4)]));
        }
        let mut game = Away::of(world, 8, 4);
        game.staff
            .order(&Order::CreateField { army: corps[0] })
            .unwrap();
        let field = game.staff.armies().find(|a| a.field).unwrap().id;
        let army = corps[1];
        let into = Some(field);
        game.staff
            .order(&Order::AttachCorps { army, field: into })
            .unwrap();
        game.start(field, Task::Front(p(3)));
        game.run(60);
        let before = game.stands();
        let earlier = game.staff.plans();
        let gone = corps[1].since(0);
        game.staff
            .order(&Order::DissolveCorps { army: gone })
            .unwrap();
        let given = game.staff.commands();
        assert!(given.contains(&Basic::DissolveCorps { army: gone }));
        let plans = if told { game.staff.plans() } else { earlier };
        let faction = Away::us();
        let commands = given.iter().cloned();
        let commands: Vec<_> = commands.map(|order| Command { faction, order }).collect();
        // 끊기지 않은 판.
        let state = game.state.clone();
        let staff = game.staff.clone();
        game.engine.step(&mut game.state, &commands);
        let view = game.view();
        game.staff.observe(&view);
        game.run(100);
        let expected = game.stands();
        assert_ne!(expected, before, "남은 군단이 빈 구간으로 가야 한다");
        // 끊긴 판.
        (game.state, game.staff) = (state, staff);
        if applied {
            game.engine.step(&mut game.state, &commands);
        }
        let pending: &[Basic] = if applied { &[] } else { &given };
        let map = Map::of(game.engine.world());
        game.staff = Staff::restart(map, faction, &game.view(), pending, Some(&plans));
        if !applied {
            let _ = game.staff.commands();
            game.engine.step(&mut game.state, &commands);
            let view = game.view();
            game.staff.observe(&view);
        }
        game.run(100);
        assert_eq!(game.stands(), expected, "applied {applied}, told {told}");
    }
}

/// 한 군단이 흐트러졌을 때 다른 군단의 사단들이 아직 걷고 있어도, 저마다 가던 칸으로 간다. 함께 다시 나누면 걷던 사단끼리 자리를
/// 바꾸는 때가 있다.
#[test]
fn a_return_leaves_the_divisions_of_another_corps_on_their_way() {
    for ticks in 1..60 {
        let mut world = grid(8, 6, 2, 0);
        let corps = [(); 2].map(|()| add_army(&mut world, Away::US, "A"));
        for (at, army) in [(0, 0), (8, 0), (16, 0), (3, 1), (19, 1), (43, 1)] {
            add_division(&mut world, Away::US, at, Some(corps[army]));
        }
        let mut game = Away::of(world, 8, 4);
        for army in corps {
            game.start(army, Task::Front(p(3)));
        }
        game.run(ticks);
        let _ = game.staff.commands();
        let plans = game.staff.plans();
        let going = |game: &Away| -> Vec<_> {
            let divisions = game.state.divisions.iter();
            let mine = divisions.filter(|d| d.army == Some(corps[0]));
            mine.map(|d| d.path.back().copied().unwrap_or(d.location))
                .collect()
        };
        let before = going(&game);
        // 끊긴 사이에 한 틱이 흐르고, 둘째 군단의 새 사단이 전선의 칸에 나왔다.
        game.engine.step(&mut game.state, &[]);
        let own = |d: &&sim::Division| d.army == Some(corps[1]);
        let mut new = game.state.divisions.iter().find(own).unwrap().clone();
        (new.id, new.location, new.path) = (DivisionId(99), p(35), Default::default());
        game.state.divisions.push(new);
        let (view, map) = (game.view(), Map::of(game.engine.world()));
        game.staff = Staff::restart(map, Away::us(), &view, &[], Some(&plans));
        for _ in 0..100 {
            game.run(1);
            assert_eq!(going(&game), before, "{ticks}");
        }
    }
}

/// 전선이나 집결지까지의 길이 서버가 받는 길이를 넘어도, 돌아온 참모는 걷던 사단을 세우지 않는다. 몇 칸을 걸은 다음이든, 먼 갈림길을
/// 미루는 참모든 그렇다.
#[test]
fn a_corps_on_a_way_longer_than_the_server_keeps_walks_on() {
    let army = ArmyId(1);
    for defers in [false, true] {
        for rallies in [false, true] {
            for ticks in [1, 30, 300, 700, 1200] {
                let (mut game, _) = Away::new(300, 1, 299, &[0]);
                if defers {
                    game.staff.defer_far_turns();
                }
                match rallies {
                    // 적의 칸에 모인다. 문턱에 못 미치면 그 앞에서 쉰다.
                    true => {
                        let destination = p(299);
                        let order = Order::MoveArmy { army, destination };
                        game.staff.order(&order).unwrap();
                    }
                    false => game.start(army, Task::Front(p(299))),
                }
                game.run(ticks);
                let (mut again, mut staff) = game.lose_sight(&[]);
                let note = format!("defers {defers}, rallies {rallies}, {ticks} ticks");
                if defers {
                    again.defer_far_turns();
                }
                let job = |staff: &mut Staff| {
                    let d = &staff.divisions()[0];
                    (d.assignment, d.post, d.path.clone())
                };
                assert_eq!(job(&mut again), job(&mut staff), "{note}");
                let orders = again.commands();
                let halts = orders.iter().any(|o| matches!(o, Basic::Halt { .. }));
                assert!(!halts, "{note}: {orders:?}");
            }
        }
    }
}
