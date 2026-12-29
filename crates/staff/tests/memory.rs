//! 참모의 기억: 맡겨 둔 것에서 새로 시작하기, 틱을 놓치기, 명령이 늦게 닿기. 끊기지 않은 참모와 견주는 것은 `restart.rs`다.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

mod common;

use common::latest;
use common::script::{Mood, Script};
use common::worlds::{self, Dice};
use sim::testkit::{add_army, add_division, grid};
use sim::{
    ArmyId, Command, DecodeError, DivisionId, Engine, FactionId, MAX_PATH, Membership, ProvinceId,
    RejectReason, State, World,
};
use staff::{Assignment, Change, Map, Order, Plans, Staff, Task};
use view::View;

fn us() -> FactionId {
    FactionId::from_index(0)
}

fn p(id: u32) -> ProvinceId {
    ProvinceId(id)
}

/// 참모가 이끄는 진영 하나와, 명령이 없는 상대.
struct Match {
    engine: Engine,
    state: State,
    staff: Staff,
}

impl Match {
    fn new(world: World) -> Self {
        let staff = Staff::new(Map::of(&world), us());
        let mut engine = Engine::new(world);
        let state = engine.initial_state(3);
        let mut game = Self {
            engine,
            state,
            staff,
        };
        game.look();
        game
    }

    fn map(&self) -> Map {
        Map::of(self.engine.world())
    }

    /// 맡겨 둔 바이트.
    fn plans(&mut self) -> Vec<u8> {
        let map = self.map();
        self.staff.plans().write(&map, us())
    }

    /// `kept`를 맡겨 둔 채 다시 접속한다. `pending`은 서버가 접수했고 아직 적용하지 않은 명령이다.
    fn come_back(&mut self, kept: &[u8], pending: &[sim::Order]) {
        let map = self.map();
        let plans = Plans::read(&map, us(), kept).unwrap();
        let view = View::build(self.engine.world(), &self.state, us());
        self.staff = Staff::restart(map, us(), &view, pending, Some(&plans));
    }

    fn look(&mut self) {
        let view = View::build(self.engine.world(), &self.state, us());
        self.staff.observe(&view);
    }

    fn step(&mut self, orders: Vec<sim::Order>) -> Vec<RejectReason> {
        let commands: Vec<_> = orders
            .into_iter()
            .map(|order| Command {
                faction: us(),
                order,
            })
            .collect();
        let result = self.engine.step(&mut self.state, &commands);
        result.rejections.iter().map(|r| r.reason).collect()
    }

    /// 참모가 보고 명령하며 `ticks`틱을 돌린다.
    fn lead(&mut self, ticks: usize) {
        for _ in 0..ticks {
            let orders = self.staff.commands();
            assert_eq!(self.step(orders), []);
            self.look();
        }
    }
}

/// 12 × 3 격자에서 왼쪽 반의 군단(사단 넷)이 오른쪽의 빈 본토를 점령한다.
fn offensive() -> Match {
    let mut world = grid(12, 3, 2, 0);
    let corps = add_army(&mut world, 0, "A");
    for at in [0, 12, 24, 13] {
        add_division(&mut world, 0, at, Some(corps));
    }
    add_division(&mut world, 1, 11, None);
    let mut game = Match::new(world);
    let area = (0..36).filter(|i| i % 12 >= 6).map(p).collect();
    for order in [
        Order::Queue {
            army: corps,
            order_id: 1,
            task: Task::Occupy(area),
        },
        Order::Start { army: corps },
    ] {
        game.staff.order(&order).unwrap();
    }
    game
}

fn taken(game: &Match) -> usize {
    let owners = game.state.provinces.iter().map(|p| p.controller);
    owners.filter(|&f| f == Some(us())).count()
}

/// 창을 닫은 동안 군은 받은 길까지만 가고 선다. 다시 열면 저장해 둔 계획으로 이어서 나아간다.
#[test]
fn a_closed_window_stops_the_army_and_an_opened_one_goes_on() {
    let mut game = offensive();
    game.lead(80);
    let memory = game.plans();
    let held = taken(&game);
    assert!(held > 18, "{held}");

    for _ in 0..120 {
        game.step(Vec::new());
    }
    let alone = taken(&game);
    assert!(alone <= held + 4, "받은 길까지만 간다: {held} → {alone}");
    assert!(game.state.divisions.iter().all(|d| d.path.is_empty()));

    game.come_back(&memory, &[]);
    assert!(game.staff.armies().next().unwrap().running);
    game.lead(200);
    assert!(taken(&game) > alone + 4, "{alone} → {}", taken(&game));
}

/// 아직 내지 않은 편성은 다시 접속하면 버린다. 소속은 뷰로 돌아왔는데 명령만 나가면 참모와 서버가 갈린다.
#[test]
fn a_change_of_corps_not_given_out_yet_is_dropped_on_joining_again() {
    let mut game = offensive();
    let leave = Order::Assign {
        divisions: vec![DivisionId(1)],
        to: Membership::Independent,
    };
    game.staff.order(&leave).unwrap();
    let mut staff = game.staff.clone();
    let assigns = |orders: Vec<sim::Order>| orders.iter().filter(|o| o.organizes()).count();
    assert_eq!(assigns(staff.commands()), 1);
    let kept = game.plans();
    game.come_back(&kept, &[]);
    assert_eq!(assigns(game.staff.commands()), 0);
    assert!(game.staff.divisions()[0].corps.is_some());
}

/// 다른 지도, 다른 진영, 다른 형식의 기억과 망가진 기억은 읽지 않는다.
#[test]
fn a_memory_that_is_not_ours_is_refused() {
    let mut game = offensive();
    game.lead(30);
    let memory = game.plans();
    let map = Map::of(game.engine.world());
    assert!(Plans::read(&map, us(), &memory).is_ok());
    assert!(Plans::read(&map, FactionId::from_index(1), &memory).is_err());
    let other = Map::of(&grid(12, 4, 2, 0));
    assert!(Plans::read(&other, us(), &memory).is_err());
    let mut newer = memory.clone();
    newer[4] += 1;
    assert!(matches!(
        Plans::read(&map, us(), &newer),
        Err(DecodeError::UnknownFormat(_))
    ));
    for end in 0..memory.len() {
        assert!(Plans::read(&map, us(), &memory[..end]).is_err());
    }
    let mut longer = memory;
    longer.push(0);
    assert!(Plans::read(&map, us(), &longer).is_err());
}

/// 저장소의 바이트가 바뀌어도 멈추지 않는다: 거부하거나, 읽혔으면 그 뒤로도 돈다.
#[test]
fn a_damaged_memory_never_brings_the_staff_down() {
    let mut game = offensive();
    game.lead(40);
    let memory = game.plans();
    let map = Map::of(game.engine.world());
    let mut dice = Dice::new(11);
    let mut read = 0;
    for _ in 0..4000 {
        let mut bytes = memory.clone();
        for _ in 0..1 + dice.roll(3) {
            let at = 41 + dice.roll(bytes.len() - 41);
            bytes[at] = u8::try_from(dice.roll(256)).unwrap();
        }
        let Ok(plans) = Plans::read(&map, us(), &bytes) else {
            continue;
        };
        read += 1;
        let mut view = View::build(game.engine.world(), &game.state, us());
        let mut staff = Staff::restart(map.clone(), us(), &view, &[], Some(&plans));
        staff.commands();
        view.tick += 1;
        staff.observe(&view);
        staff.commands();
    }
    assert!(read > 100, "{read}");
}

/// 명령이 몇 틱 늦게 닿는 접속. 낸 순서대로 닿고, 그사이 걸어가 버린 사단의 명령은 서버가 거부한다.
struct Slow {
    game: Match,
    underway: std::collections::VecDeque<Vec<sim::Order>>,
    refused: usize,
}

impl Slow {
    /// 12 × 5 격자의 왼쪽 반에 사단 셋의 군단 하나. 오른쪽에는 아무도 없다.
    fn new(delay: usize) -> Self {
        let mut world = grid(12, 5, 2, 0);
        let corps = add_army(&mut world, 0, "A");
        for at in [12, 24, 36] {
            add_division(&mut world, 0, at, Some(corps));
        }
        Self {
            game: Match::new(world),
            underway: vec![Vec::new(); delay].into(),
            refused: 0,
        }
    }

    fn order(&mut self, orders: &[Order]) {
        for order in orders {
            self.game.staff.order(order).unwrap();
        }
    }

    fn lead(&mut self, ticks: usize) {
        for _ in 0..ticks {
            self.underway.push_back(self.game.staff.commands());
            let arrived = self.underway.pop_front().unwrap();
            self.refused += self.game.step(arrived).len();
            self.game.look();
        }
    }

    fn hold_front(&mut self) {
        let army = ArmyId(1);
        let order_id = self.game.staff.armies().next().unwrap().last_order_id + 1;
        self.order(&[
            Order::Cancel { army },
            Order::Queue {
                army,
                order_id,
                task: Task::Front(p(5)),
            },
            Order::Start { army },
        ]);
    }

    /// 모두 맡은 자리에 서 있다.
    fn in_place(&mut self) -> bool {
        let divisions = self.game.staff.divisions();
        divisions.iter().all(|d| {
            d.assignment == Assignment::Hold && d.post == Some(d.location) && d.path.is_empty()
        })
    }
}

/// 걷던 사단의 방향을 어느 틱에 바꾸고 명령이 얼마나 늦게 닿든, 군단은 전선의 자리에, 우클릭한 사단은
/// 그 목적지에 선다.
#[test]
fn late_orders_still_get_the_divisions_there() {
    let mut refused = 0;
    for delay in 0..=3 {
        for turn in 0..=24 {
            let mut slow = Slow::new(delay);
            slow.order(&[Order::MoveArmy {
                army: ArmyId(1),
                destination: p(48),
            }]);
            slow.lead(turn);
            slow.hold_front();
            slow.lead(150);
            assert!(slow.in_place(), "delay {delay}, turned at {turn}");
            refused += slow.refused;

            let mut slow = Slow::new(delay);
            let go = |to| Order::Move {
                division: DivisionId(2),
                destination: p(to),
            };
            slow.order(&[go(29)]);
            slow.lead(turn);
            slow.order(&[go(48)]);
            slow.lead(120);
            let at = slow.game.state.divisions[1].location;
            assert_eq!(at, p(48), "delay {delay}, turned at {turn}");
            refused += slow.refused;
        }
    }
    assert!(
        refused > 20,
        "늦은 명령이 거부되는 일이 있어야 한다: {refused}"
    );
}

/// 적 칸에서 물러나던 사단에게 그 칸을 계속 치라고 하면, 명령이 그사이 물러난 뒤에 닿아도 돌아가 친다.
#[test]
fn a_late_order_to_fight_on_is_not_forgotten() {
    for delay in 0..=2 {
        for turn in 0..=12 {
            let mut world = grid(4, 1, 2, 0);
            world.unit_types[0].attack = 1;
            add_division(&mut world, 0, 1, None);
            add_division(&mut world, 1, 2, None);
            let mut slow = Slow {
                game: Match::new(world),
                underway: vec![Vec::new(); delay].into(),
                refused: 0,
            };
            let go = |to| Order::Move {
                division: DivisionId(1),
                destination: p(to),
            };
            slow.order(&[go(2)]);
            slow.lead(20);
            assert_eq!(slow.game.state.divisions[0].location, p(2));
            slow.order(&[go(1)]);
            slow.lead(turn);
            slow.order(&[go(2)]);
            slow.lead(30);
            let at = slow.game.state.divisions[0].location;
            assert_eq!(at, p(2), "delay {delay}, turned at {turn}");
        }
    }
}

/// 직접 이동은 계획이 먼저 닿고 명령이 닿는다. 명령을 잃었으면 다시 내지 않는다: 서버에 남은 길까지만 가고, 그 사단을 알린다.
/// 명령이 닿았으면 끝까지 간다.
#[test]
fn a_move_that_never_arrived_is_not_given_again_and_is_told() {
    for before in [None, Some(p(5))] {
        for arrived in [false, true] {
            let what = format!("{before:?}, arrived {arrived}");
            let mut slow = Slow::new(0);
            let go = |to| Order::Move {
                division: DivisionId(2),
                destination: to,
            };
            slow.order(&before.map(go).into_iter().collect::<Vec<_>>());
            slow.lead(5);
            slow.order(&[go(p(48))]);
            let kept = slow.game.plans();
            let given = slow.game.staff.commands();
            let pending = if arrived { given } else { Vec::new() };
            slow.game.come_back(&kept, &pending);
            let cut: &[_] = if arrived { &[] } else { &[DivisionId(2)] };
            assert_eq!(slow.game.staff.cut_short(), cut, "{what}");
            assert_eq!(slow.game.staff.commands(), [], "{what}");
            assert_eq!(slow.game.step(pending), []);
            slow.game.look();
            slow.lead(100);
            let end = if arrived {
                p(48)
            } else {
                before.unwrap_or(p(24))
            };
            assert_eq!(slow.game.state.divisions[1].location, end, "{what}");
        }
    }
}

/// 창을 닫은 사이에 공격이 깨져 물러난 사단은, 다시 열어도 혼자 그 적 칸을 또 치러 가지 않는다. 계속
/// 보고 있었을 때와 같이 물러난 곳에 선다. 집결하던 사단은 문턱까지 회복한 뒤에 나선다.
#[test]
fn an_attack_that_broke_unseen_is_not_resumed() {
    // 적 칸 앞에서 막 나선 때와, 들어가 싸우는 때. 그다음에 갈 곳이 있을 때와 없을 때.
    for saved_at in [3, 14] {
        for rally in [false, true] {
            for beyond in [false, true] {
                let mut world = grid(4, 1, 2, 0);
                world.provinces[0].hub = 1;
                let corps = add_army(&mut world, 0, "A");
                add_division(&mut world, 0, 1, Some(corps));
                for _ in 0..3 {
                    add_division(&mut world, 1, 2, None);
                }
                let mut game = Match::new(world);
                let goal = p(if beyond { 3 } else { 2 });
                let order = match rally {
                    true => Order::MoveArmy {
                        army: corps,
                        destination: goal,
                    },
                    false => Order::Move {
                        division: DivisionId(1),
                        destination: goal,
                    },
                };
                game.staff.order(&order).unwrap();
                game.lead(saved_at);
                let fighting = game.state.divisions[0].entry.is_some();
                assert_eq!(fighting, saved_at == 14);
                let memory = game.plans();
                let mut broke = false;
                while !broke || game.state.divisions[0].retreating {
                    game.step(Vec::new());
                    broke |= game.state.divisions[0].retreating;
                }
                assert_eq!(game.state.divisions[0].location, p(1));

                game.come_back(&memory, &[]);
                // 조직력 25%(250)를 넘기고도 남는다. 균형의 문턱은 650이다.
                game.lead(50);
                let d = &game.state.divisions[0];
                assert!((300..650).contains(&d.org), "{}", d.org);
                assert_eq!(
                    (d.location, d.progress),
                    (p(1), 0),
                    "{saved_at} {rally} {beyond}"
                );
                let plan = &game.staff.divisions()[0];
                if rally {
                    assert_eq!(plan.assignment, Assignment::Recovering);
                } else {
                    assert_eq!(plan.assignment, Assignment::Idle);
                    assert!(plan.path.is_empty() && plan.waypoints.is_empty());
                }
            }
        }
    }
}

/// 오래된 기억으로 이어 해도 사단이 엉뚱한 곳에 서 있지 않는다.
#[test]
fn an_old_memory_sends_the_divisions_to_their_posts_again() {
    let mut slow = Slow::new(0);
    slow.hold_front();
    slow.lead(12);
    let memory = slow.game.plans();
    let army = ArmyId(1);
    slow.order(&[
        Order::Cancel { army },
        Order::MoveArmy {
            army,
            destination: p(48),
        },
    ]);
    slow.lead(15);
    slow.game.come_back(&memory, &[]);
    slow.lead(150);
    assert!(slow.in_place());
}

/// 서버가 죽었다 살아나 판이 계획보다 앞으로 되돌아가면, 자리를 나눠 준 명령도 없던 일이 된다. 정한 것은 그대로이고, 군단은 지금 선 곳에서
/// 자리를 다시 나눈다.
#[test]
fn a_match_that_went_back_keeps_the_plan_and_shares_the_posts_again() {
    let mut slow = Slow::new(0);
    // 전선의 칸 하나에 모두 모였다가 전선으로 흩어진다.
    slow.order(&[Order::MoveArmy {
        army: ArmyId(1),
        destination: p(29),
    }]);
    slow.lead(80);
    let divisions = &slow.game.state.divisions;
    assert!(divisions.iter().all(|d| d.location == p(29)));
    let before = slow.game.state.clone();
    slow.hold_front();
    slow.lead(20);
    let kept = slow.game.plans();
    slow.game.state = before;
    slow.game.come_back(&kept, &[]);
    let map = Map::of(slow.game.engine.world());
    let read = |bytes: &[u8]| Plans::read(&map, us(), bytes).unwrap();
    let change = read(&slow.game.plans()).since(&read(&kept));
    assert_eq!(change, Change::Nothing, "정한 것은 그대로다");
    slow.lead(100);
    assert!(slow.in_place());
    let posts = slow.game.state.divisions.iter().map(|d| d.location);
    let posts: std::collections::BTreeSet<_> = posts.collect();
    assert_eq!(posts.len(), 3);
}

/// 뷰를 몇 틱씩 건너뛰고 명령이 저마다 다르게 늦어도, 싸우는 판에서 멈추거나 상태를 망가뜨리지 않는다.
#[test]
fn missed_ticks_and_late_orders_are_survived() {
    for seed in 0..12 {
        let world = worlds::random(seed);
        let map = Map::of(&world);
        let mut engine = Engine::new(world.clone());
        let mut state = engine.initial_state(seed);
        let mut dice = Dice::new(seed);
        let factions: Vec<_> = (0..world.factions.len())
            .map(FactionId::from_index)
            .collect();
        let mut staffs: Vec<_> = factions
            .iter()
            .map(|&f| Staff::new(map.clone(), f))
            .collect();
        let mut scripts: Vec<_> = factions
            .iter()
            .map(|&f| Script::new(f, seed, Mood::Everything))
            .collect();
        // (닿는 틱, 명령).
        let mut underway: Vec<(u64, Command)> = Vec::new();
        for _ in 0..400 {
            for (f, staff) in staffs.iter_mut().enumerate() {
                if dice.roll(3) == 0 || state.factions[f].defeat.is_some() {
                    continue;
                }
                let view = View::build(&world, &state, factions[f]);
                staff.observe(&view);
                for order in scripts[f].orders(&world, &view, staff) {
                    let _ = staff.order(&order);
                }
                let arrives = state.tick + u64::try_from(dice.roll(4)).unwrap();
                let faction = factions[f];
                underway.extend(scripts[f].seats().into_iter().map(|seat| (arrives, seat)));
                let given = staff.commands().into_iter();
                underway.extend(given.map(|order| (arrives, Command { faction, order })));
            }
            let (now, later): (Vec<_>, Vec<_>) =
                underway.into_iter().partition(|(at, _)| *at <= state.tick);
            underway = later;
            let now: Vec<_> = now.into_iter().map(|(_, command)| command).collect();
            engine.step(&mut state, &now);
            state.check(&world).unwrap();
        }
    }
}

/// 같은 틱의 뷰를 다시 보여도(일시정지한 채 새로고침) 계획은 그대로다. 서버가 아직 모르는 명령은 다시
/// 낸다.
#[test]
fn seeing_the_same_tick_again_keeps_the_plan() {
    let mut game = offensive();
    game.lead(20);
    let order = Order::Move {
        division: DivisionId(1),
        destination: p(0),
    };
    game.staff.order(&order).unwrap();
    let given = game.staff.commands();
    assert!(!given.is_empty());
    assert_eq!(
        game.staff.commands(),
        [],
        "달라진 것이 없으면 다시 내지 않는다"
    );
    let memory = game.plans();
    game.look();
    assert_eq!(game.plans(), memory);
    assert_eq!(game.staff.commands(), given);
}

/// 한 틱 안에서 계획을 몇 번 고치며 그때마다 명령을 보내도, 마지막 계획으로 한 번 정해 보낸 것과
/// 계획도 사단의 걸음도 같다. 되돌렸으면 걸어온 만큼도 잃지 않는다.
#[test]
fn changing_the_plan_many_times_in_one_tick_gives_the_last_one() {
    // 마지막에 고른 것: 새 목적지, 처음과 같은 곳, 걷던 쪽의 다른 곳.
    for last in [p(1), p(8), p(20)] {
        for walked in [0, 8] {
            let rally = |destination| Order::MoveArmy {
                army: ArmyId(1),
                destination,
            };
            let ready = || {
                let mut game = offensive();
                game.lead(20);
                game.staff.order(&rally(p(8))).unwrap();
                game.lead(walked);
                game
            };
            let (mut once, mut often) = (ready(), ready());
            once.staff.order(&rally(last)).unwrap();
            let mut sent = Vec::new();
            for to in [p(30), p(7), p(20), last] {
                often.staff.order(&rally(to)).unwrap();
                sent.extend(often.staff.commands());
            }
            let wanted = once.staff.commands();
            assert_eq!(once.staff.divisions(), often.staff.divisions());
            assert_eq!(once.step(wanted), []);
            assert_eq!(often.step(latest(sent)), []);
            assert_eq!(once.state.divisions, often.state.divisions, "{last:?}");
            if walked > 0 && last == p(8) {
                let walks = |d: &sim::Division| d.progress > 4000;
                assert!(often.state.divisions.iter().any(walks));
            }
        }
    }
}

/// 멈춘 채 새로고침한 다음에 명령을 되돌려도, 새로고침하기 전에 서버로 간 명령이 남지 않는다.
#[test]
fn an_order_taken_back_after_a_reload_is_taken_back_on_the_server_too() {
    for reload in [false, true] {
        let mut world = grid(12, 3, 2, 0);
        add_division(&mut world, 0, 13, None);
        let mut game = Match::new(world);
        let go = |to| Order::Move {
            division: DivisionId(1),
            destination: p(to),
        };
        game.staff.order(&go(0)).unwrap();
        let mut sent = game.staff.commands();
        sent.retain(|order| !order.ships());
        assert_eq!(sent.len(), 1);
        if reload {
            let kept = game.plans();
            game.come_back(&kept, &sent);
        } else {
            game.look();
        }
        game.staff.order(&go(13)).unwrap();
        sent.extend(game.staff.commands());
        assert_eq!(game.step(latest(sent)), []);
        let d = &game.state.divisions[0];
        assert!(d.path.is_empty() && d.progress == 0, "reload {reload}");
    }
}

/// 명령이 한 틱 늦은 접속에서, 늦은 줄 모르고 거둔 명령도 서버에서 거둬진다.
#[test]
fn an_order_taken_back_while_it_is_late_is_taken_back_on_the_server_too() {
    let mut world = grid(12, 3, 2, 0);
    add_division(&mut world, 0, 13, None);
    let mut game = Match::new(world);
    let go = |to| Order::Move {
        division: DivisionId(1),
        destination: p(to),
    };
    game.staff.order(&go(0)).unwrap();
    let mut sent = game.staff.commands();
    // 명령이 닿기 전에 틱이 먼저 돌았다.
    game.step(Vec::new());
    game.look();
    game.staff.order(&go(13)).unwrap();
    sent.extend(game.staff.commands());
    assert_eq!(game.step(latest(sent)), []);
    assert!(game.state.divisions[0].path.is_empty());
}

/// 서버가 받는 길이를 넘는 길은 앞부분부터 주고, 걷는 동안 나머지를 잇는다.
#[test]
fn a_route_longer_than_the_limit_is_given_in_parts() {
    let mut world = grid(300, 1, 2, 0);
    world.initial_control.fill(Some(us()));
    world.initial_control[299] = Some(FactionId::from_index(1));
    world.unit_types[0].speed = 40;
    add_division(&mut world, 0, 0, None);
    let mut game = Match::new(world);
    let order = Order::Move {
        division: DivisionId(1),
        destination: p(290),
    };
    game.staff.order(&order).unwrap();
    assert_eq!(game.staff.divisions()[0].path.len(), 290);
    game.lead(1);
    assert!(game.state.divisions[0].path.len() >= MAX_PATH - 1);
    game.lead(289);
    assert_eq!(game.state.divisions[0].location, p(290));
    assert_eq!(game.staff.divisions()[0].assignment, Assignment::Idle);
}
