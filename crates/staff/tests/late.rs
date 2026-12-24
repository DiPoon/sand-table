//! 뷰가 늦게 읽히는 접속. 서버는 앞서 가고, 참모가 보는 뷰에는 제가 낸 이동이 아직 없다. 서버의 답을 들려주면
//! ([`Staff::expect_answers`]) 가는 중인 이동을 다시 내지 않고, 정말 잃은 것은 다시 낸다.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

use std::collections::{BTreeMap, VecDeque};

use sim::testkit::{add_army, add_division, grid};
use sim::{ArmyId, Command, DivisionId, Engine, FactionId, Membership, ProvinceId, State, World};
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
    /// 낸 이동과 정지와 편입의 수.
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
                if self.refuses && matches!(order, sim::Order::DissolveCorps { .. }) {
                    continue;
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
            self.engine.step(&mut self.state, &commands);
            let view = View::build(self.engine.world(), &self.state, us());
            self.unread.push_back((answered, view));
            if self.unread.len() > self.delay {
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
        let army = corps[1].since(0);
        game.order(&Order::DissolveCorps { army });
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
