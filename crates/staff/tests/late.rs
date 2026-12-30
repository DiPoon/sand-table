//! 뷰가 늦게 읽히는 접속. 서버는 앞서 가고, 참모가 보는 뷰에는 제가 낸 이동이 아직 없다. 서버의 답을 들려주면
//! ([`Staff::expect_answers`]) 가는 중인 이동을 다시 내지 않고, 정말 잃은 것은 다시 낸다.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

use std::collections::{BTreeMap, VecDeque};

use sim::SplitMix64;
use sim::testkit::{add_army, add_division, flood, grid, infantry, warship};
use sim::{
    ArmyId, Command, DivisionId, Engine, FactionId, Membership, ProvinceId, State, UnitTypeId,
    World,
};
use staff::{Map, Order, Staff, Task};
use view::View;

const DELAYS: [usize; 5] = [0, 1, 2, 5, 20];

fn us() -> FactionId {
    FactionId::from_index(0)
}

fn p(id: u32) -> ProvinceId {
    ProvinceId(id)
}

/// 서버와, 뷰를 `delay`틱 늦게 읽는 참모.
struct Late {
    engine: Engine,
    state: State,
    staff: Staff,
    delay: usize,
    /// 아직 읽지 않은 것: 답과, 그다음에 온 뷰.
    unread: VecDeque<(Vec<u32>, View)>,
    /// 낸 이동과 정지와 편입과 해체의 수.
    given: u32,
    last: BTreeMap<DivisionId, Vec<ProvinceId>>,
    /// 사단마다 바로 앞에 낸 것과 길이 똑같은 것을 다시 낸 수.
    again: usize,
    /// 낸 것을 틱마다.
    log: Vec<Vec<sim::Order>>,
    /// 이 번호의 이동이나 편입은 답이 왔는데 적용되지 않는다.
    lost: Option<u32>,
    /// 서버가 해체를 거부한다.
    refuses: bool,
    /// 다음 틱에 다른 브라우저가 해체하는 군단. 참모는 뷰에서야 안다.
    elsewhere: Option<ArmyId>,
    /// 서버가 거부한 이동의 수.
    refused: usize,
}

impl Late {
    fn new(world: World, delay: usize) -> Self {
        let mut staff = Staff::new(Map::of(&world), us());
        staff.expect_answers();
        let mut engine = Engine::new(world);
        let state = engine.initial_state(3);
        staff.observe(&View::build(engine.world(), &state, us()));
        Self {
            engine,
            state,
            staff,
            delay,
            unread: VecDeque::new(),
            given: 0,
            last: BTreeMap::new(),
            again: 0,
            log: Vec::new(),
            lost: None,
            refuses: false,
            elsewhere: None,
            refused: 0,
        }
    }

    /// 12 × 5 격자의 왼쪽 반에 사단 셋의 군단 하나. 오른쪽에는 아무도 없다.
    fn corps(delay: usize) -> Self {
        let mut world = grid(12, 5, 2, 0);
        let corps = add_army(&mut world, 0, "A");
        for at in [12, 24, 36] {
            add_division(&mut world, 0, at, Some(corps));
        }
        Self::new(world, delay)
    }

    /// 10 × 3 격자를 가운데의 바다 두 줄(4, 5)이 가른다. 왼쪽 땅에 사단 셋의 군단 하나(1)와 빈 군단 하나(2), 바다에 우리 군함
    /// 하나. 오른쪽 땅은 `theirs`면 적의 것이고 해안(16)을 적의 사단이 지킨다. 아니면 그 끝의 칸만 적의 것이다.
    fn coast(delay: usize, theirs: bool) -> Self {
        let mut world = grid(10, 3, 2, 0);
        world.unit_types = vec![infantry(), warship()];
        for (at, owner) in world.initial_control.iter_mut().enumerate() {
            let left = at % 10 < if theirs { 6 } else { 9 };
            *owner = Some(FactionId::from_index(usize::from(!left)));
        }
        for at in (0..30).filter(|at| (4..6).contains(&(at % 10))) {
            world.initial_control[at] = None;
            let near: Vec<usize> = (0..30_usize)
                .filter(|n| (n / 10).abs_diff(at / 10) + (n % 10).abs_diff(at % 10) == 1)
                .collect();
            flood(&mut world, at, &near);
        }
        world.provinces[0].factory = 1; // 시설이 없는 진영은 진다
        world.provinces[29].factory = 1;
        let corps = add_army(&mut world, 0, "A");
        add_army(&mut world, 0, "B");
        for at in [1, 11, 21] {
            add_division(&mut world, 0, at, Some(corps));
        }
        add_division(&mut world, 0, 4, None);
        world.initial_divisions[3].unit_type = UnitTypeId(1);
        if theirs {
            add_division(&mut world, 1, 16, None);
        }
        Self::new(world, delay)
    }

    /// 참모가 보는 뷰에서 군단의 사단이 바다에 뜰 때까지.
    fn sail(&mut self) {
        for _ in 0..200 {
            let seen = self.staff.observed().1;
            if seen.iter().any(|d| d.id.0 <= 3 && d.location.0 % 10 == 4) {
                return;
            }
            self.lead(1);
        }
        panic!("never at sea");
    }

    fn order(&mut self, order: &Order) {
        self.staff.order(order).unwrap();
    }

    fn lead(&mut self, ticks: usize) {
        for _ in 0..ticks {
            let mut answered = Vec::new();
            let mut commands = Vec::new();
            let orders = self.staff.commands();
            self.log.push(orders.clone());
            for order in orders {
                if matches!(order, sim::Order::Assign { .. }) {
                    self.given += 1;
                    answered.push(self.given);
                    if self.lost == Some(self.given) {
                        continue;
                    }
                }
                if matches!(order, sim::Order::DissolveCorps { .. }) {
                    self.given += 1;
                    answered.push(self.given);
                    if self.refuses {
                        continue;
                    }
                }
                if let Some(division) = order.division() {
                    self.given += 1;
                    answered.push(self.given);
                    let path = match &order {
                        sim::Order::March { path, .. } => path.clone(),
                        _ => Vec::new(),
                    };
                    let before = self.last.insert(division, path.clone());
                    self.again += usize::from(before == Some(path));
                    if self.lost == Some(self.given) {
                        continue;
                    }
                }
                commands.push(Command {
                    faction: us(),
                    order,
                });
            }
            if let Some(army) = self.elsewhere.take() {
                let army = army.since(0);
                let order = sim::Order::DissolveCorps { army };
                let faction = us();
                commands.push(Command { faction, order });
            }
            let result = self.engine.step(&mut self.state, &commands);
            let marches = result.rejections.iter();
            let marches = marches.filter(|r| commands[r.index].order.division().is_some());
            self.refused += marches.count();
            let view = View::build(self.engine.world(), &self.state, us());
            self.unread.push_back((answered, view));
            while self.unread.len() > self.delay {
                let (answered, view) = self.unread.pop_front().unwrap();
                for number in answered {
                    self.staff.hear(number);
                }
                self.staff.observe(&view);
            }
        }
    }

    fn places(&self) -> Vec<ProvinceId> {
        self.state.divisions.iter().map(|d| d.location).collect()
    }

    fn standing(&self) -> bool {
        self.state.divisions.iter().all(|d| d.path.is_empty())
    }
}

/// 군단을 보내다가 어느 틱에 전선으로 돌린다. 얼마나 늦게 읽든 늦지 않은 판과 같은 자리에 서고, 같은 이동을 다시 내지 않는다.
#[test]
fn a_late_view_neither_repeats_marches_nor_moves_the_places() {
    for turn in [0, 1, 7, 16, 24] {
        let mut on_time = None;
        for delay in DELAYS {
            let mut game = Late::corps(delay);
            let army = ArmyId(1);
            game.order(&Order::MoveArmy {
                army,
                destination: p(48),
            });
            game.lead(turn);
            for order in [
                Order::Cancel { army },
                Order::Queue {
                    army,
                    order_id: 1,
                    task: Task::Front(p(5)),
                },
                Order::Start { army },
            ] {
                game.order(&order);
            }
            game.lead(250);
            assert!(game.standing(), "delay {delay}, turned at {turn}");
            assert!(
                game.again <= 1,
                "delay {delay}, turned at {turn}: {} again",
                game.again
            );
            let mut places = game.places();
            places.sort_unstable(); // 누가 어느 칸을 맡는가는 돌린 때 선 자리에 달렸다
            let expected = on_time.get_or_insert_with(|| places.clone());
            assert_eq!(places, *expected, "delay {delay}, turned at {turn}");
        }
    }
}

/// 직접 보낸 사단도 그렇다. 도중에 돌려도, 온 길로 되돌려도 마지막에 고른 곳에 선다.
#[test]
fn a_division_sent_elsewhere_gets_there_however_late_the_views() {
    for delay in DELAYS {
        for turn in [0, 1, 7, 16, 24] {
            for to in [48, 12, 29] {
                let mut game = Late::corps(delay);
                let go = |to| Order::Move {
                    division: DivisionId(2),
                    destination: p(to),
                };
                game.order(&go(29));
                game.lead(turn);
                game.order(&go(to));
                game.lead(250);
                let case = format!("delay {delay}, turned at {turn} to {to}");
                assert_eq!(game.places()[1], p(to), "{case}");
                assert!(game.again <= 1, "{case}: {} again", game.again);
            }
        }
    }
}

/// 뷰가 제때 오면, 답을 듣는 참모가 내는 것은 듣지 않는 참모와 틱마다 똑같다.
#[test]
fn on_time_the_answers_change_nothing() {
    let play = |answers: bool| {
        let mut game = Late::corps(0);
        if !answers {
            game.staff = Staff::new(Map::of(game.engine.world()), us());
            let view = View::build(game.engine.world(), &game.state, us());
            game.staff.observe(&view);
        }
        game.lost = Some(2);
        let army = ArmyId(1);
        game.order(&Order::MoveArmy {
            army,
            destination: p(48),
        });
        game.lead(20);
        game.order(&Order::Cancel { army });
        game.order(&Order::Move {
            division: DivisionId(2),
            destination: p(29),
        });
        game.lead(120);
        game.log
    };
    let heard = play(true);
    assert!(heard.iter().flatten().any(|o| o.division().is_some()));
    assert_eq!(heard, play(false));
}

/// 답이 왔는데 다음 뷰에 보이지 않는 이동은 잃은 것이다. 다시 낸다.
#[test]
fn a_march_that_was_lost_is_given_again() {
    for delay in DELAYS {
        let mut game = Late::corps(delay);
        game.lost = Some(1);
        game.order(&Order::Move {
            division: DivisionId(2),
            destination: p(29),
        });
        game.lead(200);
        assert_eq!(game.places()[1], p(29), "delay {delay}");
        assert_eq!(game.again, 1, "delay {delay}");
    }
}

/// 걷던 쪽으로 처음부터 다시 걷게 한 것도 한 번만 낸다. 닿기 전의 뷰에는 걸어온 만큼이 남아 있다.
#[test]
fn a_march_from_the_start_is_given_once() {
    // 더 늦으면 사단이 그사이 한 칸을 넘어가 거부된다. 그것은 다시 내는 것이 맞다.
    for delay in [0, 1, 2, 5] {
        let mut game = Late::corps(delay);
        let go = |to| Order::Move {
            division: DivisionId(2),
            destination: p(to),
        };
        game.order(&go(29));
        game.lead(3 + delay);
        let given = game.given;
        // 거뒀다가 같은 곳으로 다시 보낸다. 거두면 걸어온 만큼을 잃는다.
        game.order(&go(24));
        game.order(&go(29));
        game.lead(1);
        assert_eq!(game.given, given + 1, "delay {delay}");
        game.lead(3 + delay);
        assert_eq!(game.given, given + 1, "delay {delay}");
    }
}

/// 답이 오지 않은 동안에는 기다린다. 답이 없으면 가는 중이고, 접속이 끊기면 참모가 새로 시작한다.
#[test]
fn without_an_answer_a_march_is_on_its_way() {
    let mut game = Late::corps(0);
    game.order(&Order::Move {
        division: DivisionId(2),
        destination: p(29),
    });
    let marches = |staff: &mut Staff| {
        let given = staff.commands().into_iter();
        given.filter(|order| order.division().is_some()).count()
    };
    let look = |game: &mut Late| {
        game.engine.step(&mut game.state, &[]);
        let view = View::build(game.engine.world(), &game.state, us());
        game.staff.observe(&view);
    };
    assert_eq!(marches(&mut game.staff), 1);
    for _ in 0..30 {
        look(&mut game);
        assert_eq!(marches(&mut game.staff), 0);
    }
    game.staff.hear(1);
    look(&mut game);
    assert_eq!(marches(&mut game.staff), 1);
}

/// 배를 타고 내리는 이동도 그렇다. 바다에 뜬 채 명령이 거둬져 내린 다음에 멈출 때도, 해안에서 져 바다로 물러날 때도, 군함도 같은
/// 이동을 다시 내지 않는다.
#[test]
fn marches_over_the_sea_are_given_once() {
    let army = ArmyId(1);
    type Act<'a> = &'a dyn Fn(&mut Late);
    let none: Act = &|_| {};
    let acts: [(&str, Act); 5] = [
        ("goes on", none),
        ("cancel", &|g| g.order(&Order::Cancel { army })),
        ("dissolve", &|g| {
            let army = g.staff.observed().0[0].named();
            g.order(&Order::DissolveCorps { army });
        }),
        ("another corps", &|g| {
            let to = Membership::Corps(g.staff.observed().0[1].named());
            let divisions = vec![DivisionId(1), DivisionId(2), DivisionId(3)];
            g.order(&Order::Assign { divisions, to });
        }),
        ("turn back", &|g| {
            let destination = p(11);
            g.order(&Order::MoveArmy { army, destination });
        }),
    ];
    for theirs in [false, true] {
        for (what, act) in acts {
            let ends = if what == "turn back" { 11 } else { 16 };
            for delay in [0, 2] {
                let mut game = Late::coast(delay, theirs);
                let destination = p(16);
                game.order(&Order::MoveArmy { army, destination });
                game.order(&Order::Move {
                    division: DivisionId(4),
                    destination: p(25),
                });
                game.sail();
                act(&mut game);
                game.lead(250);
                let case = format!("{what}, delay {delay}, theirs {theirs}");
                assert!(game.state.tick > 250, "{case}: it is over");
                assert_eq!(game.again, 0, "{case}");
                let places = game.places();
                if !theirs {
                    assert_eq!(places[..3], [p(ends); 3], "{case}");
                }
            }
        }
    }
}

/// 모이는 군단을 해체하라고 했는데 서버가 거부했다. 뷰가 늦어도 사단들은 모이라고 한 곳에 서고, 같은 이동을 거듭 내지 않는다.
#[test]
fn a_corps_that_is_not_dissolved_gathers_however_late_the_views() {
    for turn in [0, 1, 7, 16, 24] {
        for heard_after in [0, 1, 3] {
            for delay in DELAYS {
                let case = format!("delay {delay}, turned at {turn}, heard after {heard_after}");
                let mut game = Late::corps(delay);
                let army = ArmyId(1);
                game.order(&Order::MoveArmy {
                    army,
                    destination: p(48),
                });
                game.lead(turn);
                let before = game.again;
                game.refuses = true;
                game.order(&Order::DissolveCorps {
                    army: army.since(0),
                });
                game.lead(heard_after);
                game.order(&Order::Dropped(sim::Order::DissolveCorps {
                    army: army.since(0),
                }));
                game.lead(250);
                assert_eq!(game.places(), [p(48); 3], "{case}");
                assert!(game.standing(), "{case}");
                assert!(game.again <= before + 1, "{case}: {} again", game.again);
            }
        }
    }
}

/// 해체되면 사단들이 서는 곳은 뷰가 늦어도 같다.
#[test]
fn a_corps_that_is_dissolved_leaves_its_divisions_where_they_would_be_on_time() {
    for turn in [0, 1, 7, 16, 24] {
        let mut on_time = None;
        for delay in DELAYS {
            let mut game = Late::corps(delay);
            let army = ArmyId(1);
            game.order(&Order::MoveArmy {
                army,
                destination: p(48),
            });
            game.lead(turn);
            game.order(&Order::DissolveCorps {
                army: army.since(0),
            });
            game.lead(250);
            assert!(game.standing(), "delay {delay}, turned at {turn}");
            let places = game.places();
            let expected = on_time.get_or_insert_with(|| places.clone());
            assert_eq!(places, *expected, "delay {delay}, turned at {turn}");
        }
    }
}

/// 해체하라고 한 군단은, 뷰가 늦어 아직 거기 있는 것으로 보여도 되돌아오지 않는다(이슈 #261).
#[test]
fn a_corps_that_is_dissolved_does_not_come_back_however_late_the_views() {
    for delay in DELAYS {
        let mut game = Late::corps(delay);
        let army = ArmyId(1);
        game.order(&Order::MoveArmy {
            army,
            destination: p(48),
        });
        game.order(&Order::Receive { army, on: true });
        game.lead(7);
        game.order(&Order::DissolveCorps {
            army: army.since(0),
        });
        for tick in 0..delay + 5 {
            let case = format!("delay {delay}, {tick} after");
            assert!(game.staff.armies().all(|a| a.id != army), "{case}");
            assert!(game.staff.receivers().is_empty(), "{case}");
            game.lead(1);
        }
        let view = View::build(game.engine.world(), &game.state, us());
        assert!(view.armies.iter().all(|a| a.id != army));
    }
}

/// 답이 거부였으면, 뷰가 얼마나 늦었든 그때 걸어 둔 것이 모두 돌아온다. 거부됐다는 말을 따로 듣지 못했어도 그렇다.
#[test]
fn a_corps_that_is_not_dissolved_comes_back_with_the_answer() {
    for delay in DELAYS {
        for told in [false, true] {
            let mut game = Late::corps(delay);
            let army = ArmyId(1);
            game.order(&Order::MoveArmy {
                army,
                destination: p(48),
            });
            game.order(&Order::Receive { army, on: true });
            game.lead(7);
            game.refuses = true;
            let corps = army.since(0);
            game.order(&Order::DissolveCorps { army: corps });
            game.lead(delay);
            assert!(game.staff.armies().all(|a| a.id != army) || delay == 0);
            if told {
                game.order(&Order::Dropped(sim::Order::DissolveCorps { army: corps }));
            } else {
                game.lead(1);
            }
            let case = format!("delay {delay}, told {told}");
            let back = game.staff.armies().find(|a| a.id == army);
            assert_eq!(back.unwrap().destination, Some(p(48)), "{case}");
            assert_eq!(game.staff.receivers().len(), 1, "{case}");
        }
    }
}

/// 해체를 기다리는 군단의 사단에 따로 내린 명령은 뷰가 늦어도 남는다.
#[test]
fn a_division_sent_from_a_corps_being_dissolved_gets_there_however_late_the_views() {
    for delay in DELAYS {
        for refuses in [false, true] {
            let mut game = Late::corps(delay);
            let army = ArmyId(1);
            game.order(&Order::MoveArmy {
                army,
                destination: p(48),
            });
            game.lead(7);
            game.refuses = refuses;
            game.order(&Order::DissolveCorps {
                army: army.since(0),
            });
            game.order(&Order::Move {
                division: DivisionId(2),
                destination: p(29),
            });
            game.lead(250);
            let case = format!("delay {delay}, refused {refuses}");
            assert_eq!(game.places()[1], p(29), "{case}");
        }
    }
}

/// 바다를 건너는 군단을 해체하라고 했는데 서버가 거부하면, 하던 대로 모두 건너가 모인다.
#[test]
fn a_corps_at_sea_that_is_not_dissolved_goes_on_over_it() {
    for heard_after in [0, 1, 3] {
        for delay in [0, 2] {
            let mut game = Late::coast(delay, false);
            let army = ArmyId(1);
            let destination = p(17); // 해안(16)의 안쪽
            game.order(&Order::MoveArmy { army, destination });
            game.sail();
            let named = army.since(0);
            game.refuses = true;
            game.order(&Order::DissolveCorps { army: named });
            game.lead(heard_after);
            let refused = sim::Order::DissolveCorps { army: named };
            game.order(&Order::Dropped(refused));
            game.lead(250);
            let case = format!("delay {delay}, heard after {heard_after}");
            assert_eq!(game.places()[..3], [p(17); 3], "{case}");
        }
    }
}

/// 부두에서 바다 건너로 모이라고 하자마자 해체하라고 했고, 거부된 것을 듣지 못한 채 다시 접속했다. 우리 땅으로 건너려던 것이면 길 없이
/// 서 있어도 쉬는 것이 아니다. 적의 해안에 내리려던 것이면 지친 사단은 부두에서 쉰다.
#[test]
fn a_corps_on_the_quay_that_was_not_dissolved_sails_after_joining_again() {
    for theirs in [false, true] {
        let mut game = Late::coast(0, theirs);
        let army = ArmyId(1);
        let to = |at| Order::MoveArmy {
            army,
            destination: p(at),
        };
        game.order(&to(13));
        game.lead(200);
        assert_eq!(game.places()[..3], [p(13); 3]);
        for d in &mut game.state.divisions[..3] {
            d.org = 300;
        }
        game.order(&to(16));
        // 같은 틱 안에, 떠나라는 이동을 낸 다음에 해체하라고 했다. 그 이동은 정지로 덮인다.
        assert_eq!(game.staff.commands().len(), 3);
        let army = army.since(0);
        game.order(&Order::DissolveCorps { army });
        game.staff.commands();
        let plans = game.staff.plans();
        game.engine.step(&mut game.state, &[]);
        let map = Map::of(game.engine.world());
        let view = View::build(game.engine.world(), &game.state, us());
        game.staff = Staff::restart(map, us(), &view, &[], Some(&plans));
        game.lead(2);
        let resting = |d: &staff::Division| d.assignment == staff::Assignment::Recovering;
        let resting = game.staff.observed().1.iter().filter(|d| resting(d));
        assert_eq!(resting.count(), if theirs { 3 } else { 0 });
        if !theirs {
            game.lead(250);
            assert_eq!(game.places()[..3], [p(16); 3]);
        }
    }
}

/// 해체하라고 하고 바로 끊겼는데, 서버가 해체한 다음에 돌아왔다. 바다 칸을 거쳐 해안으로 가던 사단들은 그래도 첫 해안에 내린다.
#[test]
fn a_corps_dissolved_at_sea_while_the_page_was_away_lands() {
    let mut game = Late::coast(0, false);
    let army = ArmyId(1);
    game.order(&Order::MoveArmy {
        army,
        destination: p(15),
    });
    game.order(&Order::MoveArmyNext {
        army,
        destination: p(17),
    });
    game.sail();
    let army = army.since(0);
    game.order(&Order::DissolveCorps { army });
    let plans = game.staff.plans();
    let order = sim::Order::DissolveCorps { army };
    let faction = us();
    let command = Command { faction, order };
    game.engine.step(&mut game.state, &[command]);
    let map = Map::of(game.engine.world());
    let view = View::build(game.engine.world(), &game.state, us());
    game.staff = Staff::restart(map, us(), &view, &[], Some(&plans));
    game.lead(250);
    assert_eq!(game.places()[..3], [p(16); 3]);
}

/// 안쪽으로 건너가던 군단을 거뒀는데, 계획만 닿고 길을 줄이는 이동은 닿지 않았다. 바다에 있을 때 돌아오든 이미 내려 안쪽으로 걷고 있을
/// 때 돌아오든, 바다에 나갔던 사단은 처음 닿은 해안에서 멈춘다.
#[test]
fn a_crossing_whose_shorter_way_was_lost_still_stops_on_the_shore() {
    let (mut at_sea, mut ashore) = (0, 0);
    for away in 0..60 {
        let mut game = Late::coast(0, false);
        let army = ArmyId(1);
        game.order(&Order::MoveArmy {
            army,
            destination: p(17),
        });
        game.sail();
        game.order(&Order::Cancel { army });
        let plans = game.staff.plans();
        for _ in 0..away {
            game.engine.step(&mut game.state, &[]);
        }
        let map = Map::of(game.engine.world());
        let view = View::build(game.engine.world(), &game.state, us());
        let inland: Vec<_> = game.places().iter().map(|&at| at == p(17)).collect();
        for d in &game.state.divisions[..3] {
            at_sea += usize::from(game.engine.world().is_sea(d.location));
            ashore += usize::from(d.location == p(16) && !d.path.is_empty());
        }
        game.staff = Staff::restart(map, us(), &view, &[], Some(&plans));
        assert_eq!(game.staff.cut_short(), [], "{away}"); // 뜻대로 멈추는 것이다
        game.lead(250);
        let world = game.engine.world();
        for (&at, inland) in game.places()[..3].iter().zip(inland) {
            assert!(
                !world.is_sea(at) && (at == p(17)) == inland,
                "{away}: {at:?}"
            );
        }
    }
    assert!(at_sea > 0 && ashore > 0, "{at_sea} {ashore}");
}

/// 바다까지만 보낸 군단을 건너편으로 다시 보냈다가 거뒀는데, 그 이동이 모두 닿지 않았다. 서버의 길은 바다에서 끝난다. 가는 중에 돌아오면
/// 해안까지 이어 간다. 이미 그 바다에 서 버렸으면 거기 남고, 그런 사단만 알린다.
#[test]
fn a_crossing_left_at_sea_by_a_lost_order_is_told() {
    let mut most = 0;
    for away in 0..60 {
        let mut game = Late::coast(0, false);
        let army = ArmyId(1);
        let to = |at| Order::MoveArmy {
            army,
            destination: p(at),
        };
        game.order(&to(15));
        game.sail();
        game.order(&to(17));
        assert_eq!(game.staff.commands().len(), 3); // 닿지 않는다
        game.engine.step(&mut game.state, &[]);
        let view = View::build(game.engine.world(), &game.state, us());
        game.staff.observe(&view);
        game.order(&Order::Cancel { army });
        let plans = game.staff.plans();
        for _ in 0..away {
            game.engine.step(&mut game.state, &[]);
        }
        let map = Map::of(game.engine.world());
        let view = View::build(game.engine.world(), &game.state, us());
        game.staff = Staff::restart(map, us(), &view, &[], Some(&plans));
        let told = game.staff.cut_short().to_vec();
        most = most.max(told.len());
        game.lead(250);
        let world = game.engine.world();
        let troops = game.state.divisions[..3].iter();
        let left = troops.filter(|d| world.is_sea(d.location));
        assert_eq!(left.map(|d| d.id).collect::<Vec<_>>(), told, "{away}");
    }
    assert_eq!(most, 3);
}

/// 페이지는 떠 있는데 길을 줄이는 이동만 잃었다. 서버의 길이 안쪽까지 남아 있어도 처음 닿는 해안에서 멈춘다.
#[test]
fn a_crossing_whose_shorter_way_never_arrived_stops_on_the_shore() {
    let mut game = Late::coast(0, false);
    let army = ArmyId(1);
    game.order(&Order::MoveArmy {
        army,
        destination: p(17),
    });
    game.sail();
    game.order(&Order::Cancel { army });
    assert_ne!(game.staff.commands(), []);
    for _ in 0..3 {
        game.engine.step(&mut game.state, &[]); // 그사이의 뷰도 보지 못했다
    }
    game.lead(250);
    assert!(game.places()[..3].iter().all(|&at| at != p(17)));
    assert!(game.places().contains(&p(16)));
}

/// 바다 칸을 거쳐 모이던 야전군에서, 군단을 해체하라고 하고 바로 야전군의 명령도 거뒀다. 서버가 해체를 거부해도 바다에 남지 않는다.
#[test]
fn a_corps_that_was_not_dissolved_lands_when_its_field_army_is_called_off() {
    for heard_after in [0, 1, 3] {
        for steps in [0, 3, 6, 9, 12] {
            let mut game = Late::coast(0, false);
            let army = ArmyId(1);
            game.order(&Order::CreateField { army });
            let mut armies = game.staff.observed().0.iter();
            let army = armies.find(|a| a.field && !a.dissolved).unwrap().id;
            let destination = p(15);
            game.order(&Order::MoveArmy { army, destination });
            let destination = p(17);
            game.order(&Order::MoveArmyNext { army, destination });
            game.sail();
            game.lead(steps);
            let named = ArmyId(1).since(0);
            game.refuses = true;
            game.order(&Order::DissolveCorps { army: named });
            game.order(&Order::Cancel { army });
            game.lead(heard_after);
            let refused = sim::Order::DissolveCorps { army: named };
            game.order(&Order::Dropped(refused));
            game.lead(250);
            let places = &game.places()[..3];
            let sea = places.iter().any(|&at| game.engine.world().is_sea(at));
            assert!(!sea, "{heard_after}, {steps}: {places:?}");
        }
    }
}

/// 지키는 함대는 뷰를 늦게 읽어도 나서라는 이동과 돌아오라는 이동을 한 번씩만 낸다.
#[test]
fn a_late_view_does_not_repeat_the_moves_of_a_watch() {
    for delay in DELAYS {
        let mut game = Late::coast(delay, false);
        // 왼쪽 해안 앞(24)에 적의 사단이 떠 있다.
        let mut foe = game.state.divisions[0].clone();
        (foe.id, foe.faction) = (DivisionId(9), FactionId::from_index(1));
        (foe.location, foe.army) = (p(24), None);
        game.state.divisions.push(foe);
        game.order(&Order::WatchFleet { fleet: 1, on: true });
        game.lead(30 + delay);
        let at = |game: &Late| {
            let ship = game.state.divisions.iter().find(|d| d.id.0 == 4);
            ship.unwrap().location
        };
        assert_eq!((at(&game), game.given), (p(24), 1), "{delay}");
        game.state.divisions.retain(|d| d.id.0 != 9);
        game.lead(40 + 2 * delay);
        assert_eq!((at(&game), game.given), (p(4), 2), "{delay}");
    }
}

/// 두 군단이 저마다 `to`로 모이는 중이다. 둘째 사단은 첫 군단의 것이다.
fn two_corps(delay: usize, to: [u32; 2]) -> (Late, [ArmyId; 2]) {
    let mut world = grid(12, 5, 2, 0);
    let corps = [(); 2].map(|()| add_army(&mut world, 0, "A"));
    for (at, corps) in [(12, corps[0]), (24, corps[0]), (0, corps[1])] {
        add_division(&mut world, 0, at, Some(corps));
    }
    let mut game = Late::new(world, delay);
    for (army, to) in corps.into_iter().zip(to) {
        let destination = p(to);
        game.order(&Order::MoveArmy { army, destination });
    }
    (game, corps)
}

/// 둘째 사단을 그 군단에 넣는다.
fn join(corps: ArmyId) -> Order {
    Order::Assign {
        divisions: vec![DivisionId(2)],
        to: Membership::Corps(corps.since(0)),
    }
}

/// 걷던 사단을 다른 군단으로 옮기면, 뷰가 늦어도 서지 않고 새 군단의 일을 하러 간다. 옛 소속이 적힌 뷰를 보고 되돌리지 않는다.
#[test]
fn a_division_changes_corps_on_the_way_without_a_stop() {
    for (turn, to) in [(7, 5), (16, 53), (24, 29)] {
        let mut on_time = None;
        // 더 늦으면 새 길이 이미 지나온 칸에서 시작해 거부된다(이슈 #133).
        for delay in [0, 1, 2, 5] {
            let (mut game, corps) = two_corps(delay, [28, to]);
            game.lead(turn);
            game.order(&join(corps[1]));
            let mut ticks = 0;
            while game.places()[1] != p(to) {
                game.lead(1);
                ticks += 1;
                assert!(ticks < 400, "delay {delay}, turned at {turn}");
            }
            let expected = *on_time.get_or_insert(ticks);
            assert_eq!(ticks, expected, "delay {delay}, turned at {turn}");
        }
    }
}

/// 편입이 거부됐으면 옛 군단으로 돌아간다.
#[test]
fn a_division_whose_change_of_corps_was_refused_goes_on_with_its_own() {
    for delay in DELAYS {
        let (mut game, corps) = two_corps(delay, [28, 5]);
        game.lead(7);
        game.lost = Some(game.given + 1);
        game.order(&join(corps[1]));
        game.lead(300);
        assert_eq!(game.places()[1], p(28), "delay {delay}");
        let mut divisions = game.staff.divisions().iter();
        let division = divisions.find(|d| d.id == DivisionId(2)).unwrap();
        assert_eq!(division.corps, Some(corps[0]), "delay {delay}");
    }
}

/// 옮겨 갈 군단이 편입의 답보다 먼저 없어진 것을 보면, 사단을 없는 군단에 두지 않는다.
#[test]
fn a_division_does_not_wait_for_a_corps_that_is_gone() {
    for delay in DELAYS {
        let (mut game, corps) = two_corps(delay, [28, 5]);
        game.lead(25);
        game.elsewhere = Some(corps[1]);
        game.lead(1);
        // 늦게 읽으면 군단이 아직 뷰에 있어 넣을 수 있다. 서버는 거부한다.
        let taken = game.staff.order(&join(corps[1])).is_ok();
        assert_eq!(taken, delay > 0, "delay {delay}");
        for tick in 0..60 {
            game.lead(1);
            let corps: Vec<_> = game.staff.armies().map(|a| a.id).collect();
            let of = game.staff.divisions()[1].corps.unwrap();
            assert!(corps.contains(&of), "delay {delay}, {tick} ticks later");
        }
        game.lead(300);
        // 더 늦으면 지나온 칸에서 시작하는 길이 거부되는 일(이슈 #133)이 섞여, 집결지 앞에 서기도 한다.
        if delay <= 5 {
            assert_eq!(game.places()[1], p(28), "delay {delay}");
        }
    }
}

/// 다른 쪽으로 가라고 낸 것이 닿지 않은 동안 마음을 되돌리면, 걸어온 만큼을 그대로 둔다.
#[test]
fn a_change_of_mind_that_never_arrived_costs_no_steps() {
    let mut game = Late::corps(0);
    let to = |at| Order::Move {
        division: DivisionId(2),
        destination: p(at),
    };
    game.order(&to(26));
    game.lead(6);
    let walked = |game: &Late| {
        let d = &game.state.divisions[1];
        assert_eq!((d.location, d.path.front()), (p(24), Some(&p(25))));
        d.progress
    };
    let before = walked(&game);
    game.lost = Some(game.given + 1);
    game.order(&to(36));
    game.lead(1);
    game.order(&to(26));
    // 화면은 틱 사이에도 낼 것을 묻는다. 같은 것을 또 내지 않는다.
    let back = game.staff.commands();
    assert!(matches!(
        &back[..],
        [sim::Order::March { afresh: false, .. }]
    ));
    assert_eq!(game.staff.commands(), []);
    // 같은 틱에 몇 번을 더 바꿔도, 되돌리기 전의 다른 쪽을 잊지 않는다.
    let mut back = back;
    for at in [27, 28] {
        game.order(&to(at));
        back = game.staff.commands();
        let keeps = matches!(&back[..], [sim::Order::March { afresh: false, .. }]);
        assert!(keeps, "{at}: {back:?}");
    }
    let commands = back.into_iter().map(|order| Command {
        faction: us(),
        order,
    });
    let commands: Vec<_> = commands.collect();
    game.engine.step(&mut game.state, &commands);
    assert!(walked(&game) > before);
}

/// 쫓는 군함도 그렇다. 적이 그대로 보이지 않으면 늦은 뷰를 볼 때마다 이동을 다시 내지 않는다.
#[test]
fn a_chase_seen_late_does_not_repeat_its_orders() {
    for delay in DELAYS {
        let mut game = Late::coast(delay, true);
        game.order(&Order::Chase {
            ships: vec![DivisionId(4)],
            prey: vec![DivisionId(5)],
            at: p(24),
        });
        game.lead(40);
        assert_eq!((game.given, game.again), (1, 0), "delay {delay}");
    }
}

/// 60틱마다 사단과 군함 모두에 새 목적지를 준다. 격자의 위 일곱 줄은 땅이고 아래 다섯 줄은 바다다. 낸 이동과 거부된 이동의 수, 그리고 모두
/// 멈춘 다음에 선 곳.
fn wander(delay: usize, defers: bool, seed: u64) -> (u32, usize, Vec<ProvinceId>) {
    const WIDTH: usize = 24;
    let (land, all) = (7 * WIDTH, 12 * WIDTH);
    let mut world = grid(WIDTH, 12, 2, 0);
    world.unit_types = vec![infantry(), warship()];
    for owner in &mut world.initial_control {
        *owner = Some(us());
    }
    for at in land..all {
        world.initial_control[at] = None;
        let near: Vec<_> = (0..all)
            .filter(|n| (n / WIDTH).abs_diff(at / WIDTH) + (n % WIDTH).abs_diff(at % WIDTH) == 1)
            .collect();
        flood(&mut world, at, &near);
    }
    world.initial_control[WIDTH - 1] = Some(FactionId::from_index(1));
    world.provinces[0].factory = 1; // 시설이 없는 진영은 진다
    world.provinces[WIDTH - 1].factory = 1;
    for i in 0..12 {
        let ship = i >= 6;
        add_division(&mut world, 0, if ship { land + i } else { i }, None);
        world.initial_divisions[i].unit_type = UnitTypeId(u8::from(ship).into());
    }
    let mut game = Late::new(world, delay);
    if defers {
        game.staff.defer_far_turns();
    }
    let mut dice = SplitMix64::new(seed);
    let mut roll = |from: usize, to: usize| {
        let span = u64::try_from(to - from).unwrap();
        from + usize::try_from(dice.next_u64() % span).unwrap()
    };
    for _ in 0..12 {
        for i in 0..12 {
            // 땅의 사단은 오른쪽 끝 줄의 적을 건드리지 않는다.
            let to = match i < 6 {
                true => roll(1, 7) * WIDTH + roll(0, WIDTH),
                false => roll(land, all),
            };
            let sent = game.staff.order(&Order::Move {
                division: DivisionId(u32::try_from(i).unwrap() + 1),
                destination: ProvinceId::from_index(to),
            });
            sent.unwrap();
        }
        game.lead(60);
    }
    game.lead(600);
    assert!(game.standing(), "delay {delay}, seed {seed}");
    (game.given, game.refused, game.places())
}

/// 먼 데서 갈라지는 이동을 미뤄도, 뷰가 늦는 접속에서 거부되는 이동이 늘지 않고 모두 마지막에 고른 곳에 선다. 갈라지는 칸에 닿기 전에 새 길이
/// 닿기 때문이다([`Staff::defer_far_turns`]).
#[test]
fn deferring_far_turns_is_not_refused_more_often() {
    for delay in [0, 1, 3, 5, 10] {
        let (mut all, mut few) = ([0, 0], [0, 0]);
        for seed in 0..4 {
            let (given, refused, there) = wander(delay, false, seed);
            all = [all[0] + given, all[1] + u32::try_from(refused).unwrap()];
            let (given, refused, here) = wander(delay, true, seed);
            few = [few[0] + given, few[1] + u32::try_from(refused).unwrap()];
            assert_eq!(here, there, "delay {delay}, seed {seed}");
        }
        println!("delay {delay}: given, refused {all:?}, deferring {few:?}");
        assert!(few[1] <= all[1], "delay {delay}: {few:?}, not {all:?}");
        assert!(few[0] < all[0], "delay {delay}: {few:?}, not {all:?}");
    }
}

/// 건너던 것을 거두는 길. 군단의 사단은 1, 2, 3이고 군함은 4다.
#[derive(Clone, Copy, Debug)]
enum CallOff {
    /// 사단 하나의 `X`.
    Division,
    /// 전선을 맡은 군단의 사단 하나의 `X`. 돌아가면 군단의 일을 한다.
    WithFront,
    /// 군단을 모으다가 명령 취소.
    Corps,
    /// 호위하던 군함에 다른 명령을 내린다.
    Escort,
}

/// 건너는 도중 어느 틱에 거둬도, 뷰가 얼마나 늦든, 사단은 뭍에서 멈춘다. 뷰에는 아직 부두에 있는데 서버에서는 이미 배를 탔을 수 있다.
#[test]
fn a_crossing_that_is_called_off_ends_ashore_however_late_the_views() {
    let ways = [
        CallOff::Division,
        CallOff::WithFront,
        CallOff::Corps,
        CallOff::Escort,
    ];
    let mut wrong = Vec::new();
    for way in ways {
        for delay in DELAYS {
            // 배를 타기 조금 전부터, 가장 늦은 뷰에 바다가 보일 때까지. 호위는 군함을 기다리느라 더 늦게 떠난다.
            let ticks = match way {
                CallOff::Escort => 34..60,
                _ => 20..40,
            };
            for tick in ticks {
                let mut game = Late::coast(delay, false);
                let (army, over) = (ArmyId(1), p(17));
                let cancelled = match way {
                    CallOff::Division | CallOff::WithFront => {
                        if matches!(way, CallOff::WithFront) {
                            let task = Task::Occupy(vec![p(0), p(10), p(20)]);
                            game.order(&Order::Queue {
                                army,
                                order_id: 1,
                                task,
                            });
                            game.order(&Order::Start { army });
                        }
                        let division = DivisionId(2);
                        game.order(&Order::Move {
                            division,
                            destination: over,
                        });
                        Order::Recall { division }
                    }
                    CallOff::Corps => {
                        game.order(&Order::MoveArmy {
                            army,
                            destination: over,
                        });
                        Order::Cancel { army }
                    }
                    CallOff::Escort => {
                        game.order(&Order::Escort {
                            ships: vec![DivisionId(4)],
                            troops: vec![DivisionId(1), DivisionId(2)],
                            to: over,
                        });
                        Order::Move {
                            division: DivisionId(4),
                            destination: p(25),
                        }
                    }
                };
                game.lead(tick);
                game.order(&cancelled);
                game.lead(110);
                let troops = game.state.divisions.iter().filter(|d| d.id.0 <= 3);
                let afloat = troops.filter(|d| (4..6).contains(&(d.location.0 % 10)));
                let count = afloat.count();
                if count > 0 || !game.standing() {
                    wrong.push((way, delay, tick, count));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}: {wrong:?}", wrong.len());
}

/// 플레이어가 바다 칸으로 보낸 사단은 거기 선다. 뷰가 늦어도 되돌리지 않는다.
#[test]
fn a_division_sent_to_sea_stays_there_however_late_the_views() {
    for delay in DELAYS {
        let mut game = Late::coast(delay, false);
        let division = DivisionId(2);
        game.order(&Order::Move {
            division,
            destination: p(15),
        });
        game.lead(120);
        assert_eq!(game.places()[1], p(15), "delay {delay}");
    }
}

/// 군함은 맨 앞의 사단보다 늦게 다음 바다에 닿지 않는다. 뷰가 늦으면 그만큼 먼저 나선다.
#[test]
fn an_escort_keeps_up_with_the_first_division_when_the_views_are_late() {
    for delay in [0, 1, 2, 5, 8] {
        // 부두(1)와 건너편(8) 사이가 바다 여섯 칸이다.
        let mut world = grid(10, 1, 2, 0);
        world.unit_types = vec![infantry(), warship()];
        world.unit_types[1].speed = 10; // 사단이 탄 배(8)보다 조금만 빠르다
        world.initial_control[9] = Some(FactionId::from_index(1));
        for sea in 2..8 {
            flood(&mut world, sea, &[sea - 1, sea + 1]);
        }
        for lane in world.provinces.iter_mut().flat_map(|p| &mut p.lanes) {
            lane.distance *= 4; // 한 칸이 스무 틱쯤이다
        }
        world.provinces[0].factory = 1;
        world.provinces[9].factory = 1;
        for at in [1, 1, 3] {
            add_division(&mut world, 0, at, None);
        }
        world.initial_divisions[2].unit_type = UnitTypeId(1);
        let mut game = Late::new(world, delay);
        game.order(&Order::Escort {
            ships: vec![DivisionId(3)],
            troops: vec![DivisionId(1), DivisionId(2)],
            to: p(8),
        });
        let mut waited = 0;
        for tick in 0..800 {
            game.lead(1);
            let [first, second, ship] = game.places()[..] else {
                panic!();
            };
            let ahead = first.max(second).0;
            if (2..8).contains(&ahead) {
                assert!(ship.0 >= ahead, "delay {delay}, tick {tick}: {ahead}");
                waited += usize::from(ship.0 > ahead);
            }
        }
        assert_eq!(game.places()[..2], [p(8); 2], "delay {delay}");
        // 앞서 가 기다리는 것도 늦은 만큼을 넘지 않는다. 늦지 않으면 늘 같은 틱에 닿는다.
        assert!(waited <= 6 * delay, "delay {delay}: {waited}");
    }
}

/// 접속이 크게 늦었다가 나아진 뒤에도 군함은 여덟 틱 넘게 앞서지 않는다.
#[test]
fn an_escort_does_not_run_ahead_after_the_views_were_very_late() {
    let mut world = grid(10, 1, 2, 0);
    world.unit_types = vec![infantry(), warship()];
    world.unit_types[1].speed = 10;
    world.initial_control[9] = Some(FactionId::from_index(1));
    for sea in 2..8 {
        flood(&mut world, sea, &[sea - 1, sea + 1]);
    }
    for lane in world.provinces.iter_mut().flat_map(|p| &mut p.lanes) {
        lane.distance *= 4;
    }
    world.provinces[0].factory = 1;
    world.provinces[9].factory = 1;
    for at in [1, 0, 3] {
        add_division(&mut world, 0, at, None);
    }
    world.initial_divisions[2].unit_type = UnitTypeId(1);
    let mut game = Late::new(world, 40);
    // 뷰가 밀린 뒤에 낸 이동으로 늦음을 재게 한다.
    game.lead(50);
    game.order(&Order::Move {
        division: DivisionId(2),
        destination: p(1),
    });
    game.lead(100);
    game.delay = 0;
    game.lead(1);
    game.order(&Order::Escort {
        ships: vec![DivisionId(3)],
        troops: vec![DivisionId(1)],
        to: p(8),
    });
    let (mut run, mut longest, mut together) = (0, 0, 0);
    for _ in 0..800 {
        game.lead(1);
        let (first, ship) = (game.places()[0].0, game.places()[2].0);
        if (2..8).contains(&first) {
            run = if ship == first { 0 } else { run + 1 };
            together += usize::from(ship == first);
            longest = longest.max(run);
        }
    }
    assert_eq!(game.places()[0], p(8));
    assert!(
        together > 0 && longest <= 8,
        "{longest} ticks apart, {together} together"
    );
}

/// 배를 타는 사이에 새 명령을 받은 사단은 되돌아가 서지 않고 새로 받은 곳으로 간다.
#[test]
fn a_new_order_while_boarding_is_carried_out_however_late_the_views() {
    let mut wrong = Vec::new();
    let ways = [(false, p(10)), (true, p(10)), (true, p(15))];
    for (corps, last) in ways {
        for delay in DELAYS {
            for tick in 20..40 {
                let mut game = Late::coast(delay, false);
                let (division, army) = (DivisionId(2), ArmyId(1));
                for destination in [p(17), last] {
                    game.order(&match corps {
                        true => Order::MoveArmy { army, destination },
                        false => Order::Move {
                            division,
                            destination,
                        },
                    });
                    game.lead(if destination == p(17) { tick } else { 200 });
                }
                if game.places()[1] != last {
                    wrong.push((corps, last, delay, tick, game.places()[1]));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}: {wrong:?}", wrong.len());
}

/// 떠나온 해안을 빼앗겼으면 거둔 사단을 되돌려 보내지 않는다. 돌아가는 도중에 빼앗겨도 바다에 선다. 시키지 않은 상륙이 되기 때문이다.
///
/// 해안까지 다섯 틱이다. 배를 탄 지 세 틱 안에 빼앗겼으면, 그 소식이 되돌리는 이동을 뒤따라가 해안에 닿기 전에 세운다. 그보다 뒤에
/// 빼앗기면 소식이 늦어 막을 수 없다.
#[test]
fn a_crossing_that_is_called_off_does_not_storm_the_shore_it_left() {
    let mut boards = 0;
    for delay in DELAYS {
        for tick in 20..40 {
            for later in [0, 2] {
                let mut game = Late::coast(delay, false);
                let (division, shore) = (DivisionId(2), p(13));
                game.order(&Order::Move {
                    division,
                    destination: p(17),
                });
                let mut afloat = 0;
                for _ in 0..tick {
                    game.lead(1);
                    afloat += usize::from(game.places()[1] == p(14));
                }
                // 서버에서는 배를 탔고 뷰에는 아직 해안에 있는 때만 본다.
                let seen = game.staff.observed().1;
                let ashore = seen.iter().any(|d| d.id == division && d.location == shore);
                if !ashore || afloat == 0 || afloat + later > 4 {
                    continue;
                }
                boards += 1;
                game.order(&Order::Recall { division });
                let taken = Some(FactionId::from_index(1));
                game.lead(later);
                game.state.provinces[shore.index()].controller = taken;
                game.lead(110);
                let why = format!("delay {delay}, tick {tick}, taken {later} later");
                assert_eq!(game.state.controller(shore), taken, "{why}");
                assert_eq!(game.places()[1], p(14), "{why}");
                assert!(game.standing(), "{why}");
            }
        }
    }
    assert_eq!(boards, 12);
}

/// 군단의 집결지를 바꾸는 사이에 배를 탄 사단은 떠나온 해안에 서지 않고 새 집결지로 간다.
#[test]
fn a_corps_that_gathers_elsewhere_while_boarding_leaves_nobody_behind() {
    for turn in [21, 23, 25, 27, 29] {
        let mut game = Late::coast(5, false);
        let army = ArmyId(1);
        for (destination, ticks) in [(p(26), turn), (p(23), 300)] {
            game.order(&Order::MoveArmy { army, destination });
            game.lead(ticks);
        }
        assert_eq!(game.places()[..3], [p(23); 3], "turned at {turn}");
    }
}
