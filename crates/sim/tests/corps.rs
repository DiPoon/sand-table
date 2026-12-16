//! 사단의 소속을 바꾸고 군단을 새로 만드는 명령(rules.md §9.1).

use sim::testkit::{add_army, add_division, grid, sample_commanders, without_products};
use sim::{
    Army, ArmyId, Assignment, Command, DivisionId, Engine, FactionId, Membership, Order,
    ProvinceId, RejectReason, State, Task, World, ordinal,
};

const A: ArmyId = ArmyId(1);
const B: ArmyId = ArmyId(2);

fn p(id: u32) -> ProvinceId {
    ProvinceId(id)
}

fn side(index: usize) -> FactionId {
    FactionId::from_index(index)
}

fn assign(divisions: &[u32], to: Membership) -> Order {
    Order::Assign {
        divisions: divisions.iter().copied().map(DivisionId).collect(),
        to,
    }
}

/// 한 줄로 이은 여덟 칸. 앞의 넷이 진영 0의 것이고 거기에 군단 A와 B가 있다. 사단은 (진영, 칸)
/// 순서대로 번호 1, 2, …를 받고, 진영 0의 사단은 A에 든다.
fn line(troops: &[(usize, usize)]) -> World {
    let mut world = grid(8, 1, 2, 0);
    world.provinces[0].hub = 1;
    world.provinces[7].hub = 1;
    without_products(&mut world);
    world.rules.operations.order_delay = 0;
    world.commanders = sample_commanders();
    assert_eq!(add_army(&mut world, 0, "A"), A);
    assert_eq!(add_army(&mut world, 0, "B"), B);
    for &(faction, at) in troops {
        add_division(&mut world, faction, at, (faction == 0).then_some(A));
    }
    world
}

struct Game {
    engine: Engine,
    state: State,
}

impl Game {
    fn new(world: World) -> Self {
        let mut engine = Engine::new(world);
        let state = engine.initial_state(7);
        Self { engine, state }
    }

    /// 진영 0의 명령으로 한 틱.
    fn step(&mut self, orders: &[Order]) {
        assert_eq!(self.try_step(0, orders), []);
    }

    fn try_step(&mut self, faction: usize, orders: &[Order]) -> Vec<RejectReason> {
        let commands: Vec<_> = orders
            .iter()
            .cloned()
            .map(|order| Command {
                faction: side(faction),
                order,
            })
            .collect();
        let result = self.engine.step(&mut self.state, &commands);
        self.state.check(self.engine.world()).expect("유효한 상태");
        result.rejections.iter().map(|r| r.reason).collect()
    }

    fn until(&mut self, what: &str, done: impl Fn(&State) -> bool) {
        let limit = self.state.tick + 300;
        while !done(&self.state) {
            assert!(self.state.tick < limit, "{what}: {:?}", self.state);
            self.step(&[]);
        }
    }

    fn operate(&mut self, army: ArmyId, task: Task) {
        let order_id = self.state.army(army).expect("있는 군").last_order_id + 1;
        let queue = Order::Queue {
            army,
            order_id,
            task,
        };
        self.step(&[queue, Order::Start { army }]);
    }

    fn d(&self, id: u32) -> &sim::Division {
        self.state.division(DivisionId(id)).expect("살아 있다")
    }

    fn d_mut(&mut self, id: u32) -> &mut sim::Division {
        let index = self.state.division_index(DivisionId(id));
        &mut self.state.divisions[index.expect("살아 있다")]
    }
}

/// 옮긴 틱에 바로 새 군단의 자리를 받는다. 걷던 길의 첫 걸음이 같으면 이어서 걷는다.
#[test]
fn a_transferred_division_follows_its_new_corps_at_once() {
    let mut g = Game::new(line(&[(0, 0), (0, 0)]));
    g.operate(A, Task::Occupy(vec![p(2)]));
    g.operate(B, Task::Front(p(3)));
    assert_eq!(g.d(1).post, Some(p(2)));
    let walked = g.d(1).progress;
    assert!(walked > 0);
    g.step(&[assign(&[1], Membership::Corps(B))]);
    assert_eq!((g.d(1).army, g.d(1).post), (Some(B), Some(p(3))));
    assert_eq!(g.d(1).assignment, Assignment::Hold);
    assert_eq!(g.d(1).progress, walked + 4000, "같은 길을 이어 걷는다");
    assert_eq!((g.d(2).army, g.d(2).post), (Some(A), Some(p(2))));
}

/// 이미 자리를 지키고 있는 두 군단 사이에서 옮겨도, 남은 사단은 빈자리를 메우고 온 사단은 자리를
/// 받는다.
#[test]
fn both_corps_spread_again_after_a_transfer() {
    let mut world = line(&[]);
    let wide = grid(8, 2, 2, 0);
    (world.provinces, world.initial_control) = (wide.provinces, wide.initial_control);
    world.provinces[0].hub = 1;
    world.provinces[7].hub = 1;
    without_products(&mut world);
    for army in [A, A, A, B] {
        add_division(&mut world, 0, 2, Some(army));
    }
    let mut g = Game::new(world);
    g.operate(A, Task::Front(p(3)));
    g.operate(B, Task::Occupy(vec![p(2)]));
    for _ in 0..60 {
        g.step(&[]);
    }
    assert!((1..=4).all(|id| g.d(id).assignment == Assignment::Hold));
    // 전선은 두 칸이다. A의 셋 가운데 혼자 한 칸을 지키는 사단을 옮긴다.
    let posts: Vec<_> = (1..=3).map(|id| g.d(id).post).collect();
    let alone = (0..3).find(|&i| posts.iter().filter(|&&q| q == posts[i]).count() == 1);
    let alone = alone.expect("한 칸에 둘, 한 칸에 하나");
    let id = u32::try_from(alone).unwrap() + 1;
    g.step(&[assign(&[id], Membership::Corps(B))]);
    assert_eq!(g.d(id).post, Some(p(2)), "새 군단의 자리");
    let left: Vec<_> = (1..=3).filter(|&i| i != id).map(|i| g.d(i).post).collect();
    assert!(
        left.contains(&posts[alone]),
        "남은 둘이 두 칸을 나눈다: {left:?}"
    );
    assert_ne!(left[0], left[1]);
}

/// 작전이 없는 군단으로 옮기거나 군단에서 빼면 옛 군단의 자리로 더 걷지 않는다.
#[test]
fn leaving_a_corps_ends_its_orders() {
    for to in [Membership::Corps(B), Membership::Independent] {
        let mut g = Game::new(line(&[(0, 0)]));
        g.operate(A, Task::Front(p(3)));
        assert!(!g.d(1).path.is_empty());
        g.step(&[assign(&[1], to)]);
        let d = g.d(1);
        assert_eq!((d.post, d.assignment), (None, Assignment::Idle));
        assert!(d.path.is_empty() && d.progress == 0);
    }
}

/// 적 칸으로 걷고 있거나 거기서 싸우는 사단은 그 일을 마친 뒤에 새 군단의 자리를 받는다.
#[test]
fn an_attack_under_way_is_finished_first() {
    for fighting in [false, true] {
        for to in [Membership::Corps(B), Membership::Independent] {
            let mut g = Game::new(line(&[(0, 3), (0, 3), (1, 4)]));
            g.operate(
                A,
                Task::destroy(g.engine.world(), &control(&g.state), side(0), p(4)).unwrap(),
            );
            g.until("walking or fighting", |s| {
                s.divisions[0].entry.is_some() == fighting
                    && s.divisions[0].progress.max(i64::from(fighting)) > 0
            });
            g.operate(B, Task::Front(p(3)));
            g.step(&[assign(&[1], to)]);
            assert_eq!(g.d(1).assignment, Assignment::Manual);
            g.until("the enemy is beaten", |s| {
                s.controller(p(4)) == Some(side(0))
            });
            assert_eq!(g.d(1).location, p(4), "물러나지 않고 끝까지 싸웠다");
            g.step(&[]);
            let post = (to == Membership::Corps(B)).then_some(p(4));
            assert_eq!(g.d(1).post, post, "이긴 뒤에 새 군단의 전선으로");
        }
    }
}

fn control(state: &State) -> Vec<Option<FactionId>> {
    state.provinces.iter().map(|p| p.controller).collect()
}

/// 직접 내린 명령은 끝까지 간다. 후퇴하는 사단은 마친 뒤에 합류한다.
#[test]
fn direct_orders_and_retreats_go_on() {
    let mut g = Game::new(line(&[(0, 0), (0, 3), (1, 4)]));
    g.operate(B, Task::Front(p(3)));
    let order = Order::Move {
        division: DivisionId(1),
        destination: p(1),
    };
    g.step(&[order, assign(&[1], Membership::Corps(B))]);
    assert_eq!(g.d(1).path, [p(1)]);
    g.until("it arrives", |s| s.divisions[0].location == p(1));
    g.step(&[]);
    assert_eq!(g.d(1).post, Some(p(3)));

    // A의 집결로 공격하다 지친 사단이 후퇴하는 동안 옮긴다.
    g.step(&[Order::MoveArmy {
        army: A,
        destination: p(4),
    }]);
    g.until("in battle", |s| s.divisions[1].entry.is_some());
    g.d_mut(2).org = 1;
    g.until("it falls back", |s| s.divisions[1].retreating);
    assert_eq!(g.d(2).assignment, Assignment::Recovering);
    let path = g.d(2).path.clone();
    g.step(&[assign(&[2], Membership::Corps(B))]);
    assert_eq!((g.d(2).army, &g.d(2).path), (Some(B), &path));
    assert!(g.d(2).retreating);
    g.until("it is back", |s| !s.divisions[1].retreating);
    g.step(&[]);
    assert_eq!(g.d(2).assignment, Assignment::Hold);
}

/// 새 군단은 진영 안의 순서로 이름을 받고, 아홉까지다. 번호는 상대가 만든 것과 관계가 없다.
#[test]
fn new_corps_are_numbered_within_the_faction() {
    let mut g = Game::new(line(&[(0, 0), (0, 1), (1, 7)]));
    let mut alone = Game::new(line(&[(0, 0), (0, 1), (1, 7)]));
    assert_eq!(g.try_step(1, &[assign(&[3], Membership::New)]), []);
    alone.step(&[]);
    assert_eq!(Army::MAX_CORPS, 9, "숫자키 1~9");
    for n in 3..=Army::MAX_CORPS {
        for game in [&mut g, &mut alone] {
            game.step(&[assign(&[1], Membership::New)]);
            let corps = game.d(1).army.expect("새 군단");
            let army = game.state.army(corps).expect("있다");
            assert_eq!(army.name, format!("{} Corps", ordinal(n)));
            assert_eq!(
                (army.commander, army.parent, army.field),
                (None, None, false)
            );
        }
        assert_eq!(g.d(1).army, alone.d(1).army);
    }
    let full = [RejectReason::CorpsFull];
    assert_eq!(g.try_step(0, &[assign(&[1], Membership::New)]), full);
    assert_eq!(
        g.try_step(1, &[assign(&[3], Membership::New)]),
        [],
        "상대의 자리는 따로다"
    );
    // 비워 둔 군단도 남고, 다시 넣을 수 있다.
    let empty = ArmyId(g.d(1).army.unwrap().0);
    g.step(&[assign(&[1], Membership::Independent)]);
    assert!(!g.state.army(empty).unwrap().dissolved);
    g.step(&[assign(&[1, 2], Membership::Corps(empty))]);
    assert_eq!(g.d(2).army, Some(empty));
}

/// 새 군단도 처음부터 있던 군단과 똑같이 작전을 하고 야전군에 든다. 해체한 야전군의 자리는 다시 쓴다.
#[test]
fn a_new_corps_is_a_corps_like_any_other() {
    let mut g = Game::new(line(&[(0, 0), (0, 1)]));
    g.step(&[assign(&[1], Membership::New)]);
    let corps = g.d(1).army.unwrap();
    g.step(&[Order::CreateField { army: corps }]);
    let field = g.state.army(corps).unwrap().parent.expect("야전군");
    g.step(&[Order::AttachCorps {
        army: A,
        field: Some(field),
    }]);
    g.operate(field, Task::Front(p(3)));
    assert_eq!(g.d(1).post, Some(p(3)));
    g.step(&[
        Order::DisbandField { army: field },
        Order::CreateField { army: B },
    ]);
    assert_eq!(g.state.army(B).unwrap().parent, Some(field));
    assert!(g.state.army(field).unwrap().last_order_id > 0);
}

/// 목록에서 내 사단이 아닌 것은 건너뛴다. 하나도 없으면 거부하고, 왜인지 가리지 않는다.
#[test]
fn only_living_divisions_of_the_faction_are_moved() {
    let mut g = Game::new(line(&[(0, 0), (1, 7)]));
    g.step(&[assign(&[99, 2, 1], Membership::Corps(B))]);
    assert_eq!((g.d(1).army, g.d(2).army), (Some(B), None));
    let nobody = [RejectReason::NotYourDivision];
    assert_eq!(g.try_step(0, &[assign(&[2], Membership::New)]), nobody);
    assert_eq!(g.try_step(0, &[assign(&[99], Membership::New)]), nobody);
    assert_eq!(g.try_step(0, &[assign(&[], Membership::New)]), nobody);
    // 같은 사단을 한없이 되풀이해 적은 것.
    let again = [RejectReason::Malformed];
    assert_eq!(g.try_step(0, &[assign(&[1; 4], Membership::New)]), again);
    assert_eq!(
        g.state.armies.len(),
        2,
        "거부한 명령은 군단을 만들지 않는다"
    );
    let theirs = g.try_step(1, &[assign(&[2], Membership::Corps(A))]);
    assert_eq!(theirs, [RejectReason::NotYourArmy]);
    g.step(&[Order::CreateField { army: A }]);
    let field = g.state.armies[0].parent.unwrap();
    let into_field = g.try_step(0, &[assign(&[1], Membership::Corps(field))]);
    assert_eq!(into_field, [RejectReason::InvalidFormation]);
}

/// 같은 틱에 먼저 접수한 명령 위에서 검증한다: 멈춘 동안에도 열 번째 군단은 바로 거부된다.
#[test]
fn pending_corps_count_toward_the_limit() {
    let mut g = Game::new(line(&[(0, 0)]));
    let create = Command {
        faction: side(0),
        order: assign(&[1], Membership::New),
    };
    let mut pending = Vec::new();
    for _ in 3..=Army::MAX_CORPS {
        let checked = g.engine.validate_pending(&g.state, &create, pending.iter());
        assert_eq!(checked, Ok(()));
        pending.push(create.clone());
    }
    let checked = g.engine.validate_pending(&g.state, &create, pending.iter());
    assert_eq!(checked, Err(RejectReason::CorpsFull));
}

/// 군단에서 쌓은 계획 보너스는 군단을 떠나도 똑같이 준다. 떠나는 것이 보너스를 아끼는 길이 되면
/// 안 된다.
#[test]
fn planning_is_spent_outside_a_corps_too() {
    let mut g = Game::new(line(&[(0, 3), (1, 4)]));
    g.d_mut(1).planning = 2400;
    let attack = Order::Move {
        division: DivisionId(1),
        destination: p(4),
    };
    g.step(&[assign(&[1], Membership::Independent), attack]);
    g.step(&[]);
    assert_eq!(g.d(1).planning, 2400 - 2 * 15);
}

#[test]
fn ordinals() {
    let got = [1, 2, 3, 4, 11, 12, 13, 21, 22, 101, 111, 112].map(ordinal);
    let want = [
        "1st", "2nd", "3rd", "4th", "11th", "12th", "13th", "21st", "22nd", "101st", "111th",
        "112th",
    ];
    assert_eq!(got, want);
}
