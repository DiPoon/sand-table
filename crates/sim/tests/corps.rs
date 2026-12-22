//! 군단(rules.md §9): 사단의 소속, 판 중의 창설, 군단장.

use sim::testkit::{
    Script, add_army, add_division, grid, order_to, sample_commanders, without_products,
};
use sim::{
    Army, ArmyId, Command, CommanderId, CorpsRef, DivisionId, Engine, FactionId, Membership, Order,
    ProvinceId, RejectReason, State, World,
};

const A: ArmyId = ArmyId(1);
const B: ArmyId = ArmyId(2);
/// 공격력 +60‰.
const BOLD: u16 = 1;
/// 받는 피해의 감소 +50‰.
const STEADY: u16 = 2;

fn side(index: usize) -> FactionId {
    FactionId::from_index(index)
}

fn assign(divisions: &[u32], to: Membership) -> Order {
    Order::Assign {
        divisions: divisions.iter().copied().map(DivisionId).collect(),
        to,
    }
}

fn seat(army: ArmyId, commander: u16) -> Order {
    Order::SetCommander {
        army: army.since(0),
        commander: CommanderId::new(commander),
    }
}

/// 한 줄로 이은 여덟 칸. 앞의 넷이 진영 0의 것이고 거기에 군단 A와 B가 있다. 사단은 (진영, 칸)
/// 순서대로 번호 1, 2, …를 받고, 진영 0의 사단은 A에 든다.
fn line(troops: &[(usize, usize)]) -> World {
    let mut world = grid(8, 1, 2, 0);
    world.provinces[0].hub = 1;
    world.provinces[7].hub = 1;
    without_products(&mut world);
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

    /// 군단 `id`를 가리키는 법. 지금 그 번호인 군단의 것이다.
    fn named(&self, id: ArmyId) -> CorpsRef {
        id.since(self.state.army(id).expect("군단").founded)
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

    fn d(&self, id: u32) -> &sim::Division {
        self.state.division(DivisionId(id)).expect("살아 있다")
    }

    fn d_mut(&mut self, id: u32) -> &mut sim::Division {
        let index = self.state.division_index(DivisionId(id));
        &mut self.state.divisions[index.expect("살아 있다")]
    }

    fn go(&self, division: u32, to: u32) -> Order {
        order_to(
            self.engine.world(),
            &self.state,
            DivisionId(division),
            ProvinceId(to),
        )
        .expect("길이 있다")
    }

    fn commander(&self, army: ArmyId) -> Option<u16> {
        self.state
            .army(army)
            .expect("있다")
            .commander
            .map(CommanderId::get)
    }
}

/// 소속을 바꾸는 것은 사단이 하던 이동, 공격, 후퇴를 건드리지 않는다.
#[test]
fn a_transfer_leaves_the_march_the_fight_and_the_retreat_alone() {
    for to in [
        Membership::Corps(B.since(0)),
        Membership::Independent,
        Membership::New,
    ] {
        let mut g = Game::new(line(&[(0, 2), (1, 4)]));
        let march = g.go(1, 4);
        g.step(&[march]);
        let walked = g.d(1).progress;
        assert!(walked > 0);
        let mut plain = g.state.clone();
        for stage in ["march", "fight", "retreat"] {
            match stage {
                "march" => {}
                "fight" => g.until("the fight", |s| s.provinces[4].in_battle),
                _ => {
                    g.d_mut(1).org = 1;
                    g.until("the retreat", |s| s.divisions[0].retreating);
                }
            }
            g.step(&[assign(&[1], Membership::Corps(A.since(0)))]);
            plain.clone_from(&g.state);
            g.engine.step(&mut plain, &[]);
            g.step(&[assign(&[1], to)]);
            assert_ne!(g.d(1).army, Some(A), "{stage}");
            g.d_mut(1).army = Some(A);
            assert_eq!(g.state.divisions, plain.divisions, "{stage}");
        }
    }
}

/// 새 군단은 진영 안의 순서로 이름을 받고, 아홉까지다. 번호는 상대가 만든 것과 관계가 없다.
#[test]
fn new_corps_are_numbered_within_the_faction() {
    let mut g = Game::new(line(&[(0, 0), (0, 1), (1, 7)]));
    let mut alone = Game::new(line(&[(0, 0), (0, 1), (1, 7)]));
    assert_eq!(g.try_step(1, &[assign(&[3], Membership::New)]), []);
    assert_eq!(g.try_step(1, &[assign(&[3], Membership::New)]), []);
    alone.step(&[]);
    alone.step(&[]);
    assert_eq!(Army::MAX_CORPS, 9, "숫자키 1~9");
    for n in 3..=Army::MAX_CORPS {
        for game in [&mut g, &mut alone] {
            game.step(&[assign(&[1], Membership::New)]);
            let corps = game.d(1).army.expect("새 군단");
            let army = game.state.army(corps).expect("있다");
            assert_eq!(army.name, format!("제{n}군단"));
            assert_eq!((army.commander, army.vacant), (None, false));
            assert_eq!(army.faction, side(0));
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
    let empty = g.d(1).army.expect("군단");
    g.step(&[assign(&[1], Membership::Independent)]);
    assert!(!g.state.army(empty).expect("남는다").vacant);
    g.step(&[assign(&[1, 2], Membership::Corps(g.named(empty)))]);
    assert_eq!(g.d(2).army, Some(empty));
}

/// 뒤 번호의 군단이 먼저 생기면 앞의 자리는 빈 채로 남는다. 아무도 그 자리를 가리킬 수 없고, 그
/// 사이에 저장했다 되읽어도 같다.
#[test]
fn slots_of_the_other_faction_stay_vacant() {
    let mut g = Game::new(line(&[(0, 0), (1, 7)]));
    assert_eq!(g.try_step(1, &[assign(&[2], Membership::New)]), []);
    let vacant = ArmyId(3);
    assert!(g.state.army(vacant).expect("자리").vacant);
    assert_eq!(g.d(2).army, Some(ArmyId(4)));
    g.state = State::decode(&g.state.to_bytes()).expect("되읽는다");
    let not_yours = [RejectReason::NotYourArmy];
    for order in [
        assign(&[1], Membership::Corps(vacant.since(0))),
        seat(vacant, BOLD),
        assign(&[1], Membership::Corps(ArmyId(4).since(0))),
        seat(ArmyId(99), BOLD),
    ] {
        assert_eq!(g.try_step(0, &[order]), not_yours);
    }
    g.step(&[assign(&[1], Membership::New)]);
    assert_eq!(g.d(1).army, Some(vacant));
}

/// 목록에서 내 사단이 아닌 것은 건너뛴다. 하나도 없으면 거부하고, 왜인지 가리지 않는다.
#[test]
fn only_living_divisions_of_the_faction_are_moved() {
    let mut g = Game::new(line(&[(0, 0), (1, 7)]));
    g.step(&[assign(&[99, 2, 1], Membership::Corps(B.since(0)))]);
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
    let theirs = g.try_step(1, &[assign(&[2], Membership::Corps(A.since(0)))]);
    assert_eq!(theirs, [RejectReason::NotYourArmy]);
}

/// 같은 틱에 먼저 접수한 명령 위에서 검증한다: 멈춘 동안에도 열 번째 군단은 바로 거부된다. 아직
/// 만들지 않은 군단은 가리킬 수 없다.
#[test]
fn pending_corps_count_toward_the_limit() {
    let g = Game::new(line(&[(0, 0)]));
    let give = |order| Command {
        faction: side(0),
        order,
    };
    let create = give(assign(&[1], Membership::New));
    let mut pending = Vec::new();
    for _ in 3..=Army::MAX_CORPS {
        let checked = g.engine.validate_pending(&g.state, &create, pending.iter());
        assert_eq!(checked, Ok(()));
        pending.push(create.clone());
    }
    let checked = g.engine.validate_pending(&g.state, &create, pending.iter());
    assert_eq!(checked, Err(RejectReason::CorpsFull));
    let guess = give(assign(&[1], Membership::Corps(ArmyId(3).since(0))));
    let checked = g.engine.validate_pending(&g.state, &guess, pending.iter());
    assert_eq!(checked, Err(RejectReason::Stale));
}

/// 한 진영의 군단장은 한 군단에만 앉는다. 다른 군단에 앉히면 앞의 군단에서 빠진다. 상대가 앉힌
/// 사람과는 관계가 없다.
#[test]
fn a_commander_leads_one_corps() {
    let mut world = line(&[]);
    let enemy = add_army(&mut world, 1, "E");
    let mut g = Game::new(world);
    assert_eq!(g.try_step(1, &[seat(enemy, BOLD)]), []);
    g.step(&[seat(A, BOLD), seat(B, STEADY)]);
    assert_eq!((g.commander(A), g.commander(B)), (Some(BOLD), Some(STEADY)));
    g.step(&[seat(B, BOLD)]);
    assert_eq!((g.commander(A), g.commander(B)), (None, Some(BOLD)));
    assert_eq!(g.commander(enemy), Some(BOLD));
    g.step(&[seat(B, 0)]);
    assert_eq!(g.commander(B), None);
    let unknown = [RejectReason::UnknownCommander];
    assert_eq!(g.try_step(0, &[seat(A, 3)]), unknown);
    assert_eq!(
        g.try_step(0, &[seat(enemy, BOLD)]),
        [RejectReason::NotYourArmy]
    );
}

/// 진영 0의 사단 `size`개가 든 군단에서 하나가 공격한 첫 라운드에 (방어 측, 공격 측)이 잃은
/// 조직력. 군단장은 (공격 측, 방어 측)이다.
fn first_blow(size: usize, attacker: u16, defender: u16) -> (i32, i32) {
    let mut world = line(&[(0, 3)]);
    for _ in 1..size {
        add_division(&mut world, 0, 0, Some(A));
    }
    let enemy = add_army(&mut world, 1, "E");
    add_division(&mut world, 1, 4, Some(enemy));
    // 피해가 50 안팎이면 1% 차이를 잴 수 없다. 공격력과 최대 조직력을 100배로 키운다.
    world.unit_types[0].attack *= 100;
    world.unit_types[0].max_org = 100_000;
    world.armies[0].commander = CommanderId::new(attacker);
    world.armies[2].commander = CommanderId::new(defender);
    let mut g = Game::new(world);
    let attack = g.go(1, 4);
    g.step(&[attack]);
    let last = u32::try_from(size + 1).expect("작다");
    g.until("the first round", |s| s.provinces[4].in_battle);
    (100_000 - g.d(last).org, 100_000 - g.d(1).org)
}

/// 두 피해의 비(‰).
fn ratio(with: i32, without: i32) -> i32 {
    with * 1000 / without
}

/// 군단장 둘의 차이가 수치대로 난다: `bold`는 공격 +60‰, `steady`는 방어 측으로 받는 피해의 감소
/// +50‰. 되받아치는 쪽에는 보정이 없다. 군단이 `army_size`(20)를 넘으면 수치에 20 / 사단 수를
/// 곱한다.
#[test]
fn commanders_change_the_blow() {
    let (base, back) = first_blow(1, 0, 0);
    let (bold, bold_back) = first_blow(1, BOLD, 0);
    assert!(
        (1055..=1065).contains(&ratio(bold, base)),
        "{bold} / {base}"
    );
    assert_eq!(bold_back, back);
    // 보병의 방어 200‰에 50‰을 더하면 받는 피해가 750 / 800이 된다.
    let (steady, steady_back) = first_blow(1, 0, STEADY);
    assert!(
        (932..=943).contains(&ratio(steady, base)),
        "{steady} / {base}"
    );
    assert_eq!(steady_back, back, "steady does not hit harder");
    // 방어하는 쪽의 공격 보정과 공격하는 쪽의 방어 보정은 쓰이지 않는다.
    assert_eq!(first_blow(1, STEADY, BOLD), (base, back));
    // 사단 20개까지는 온전하고, 40개의 군단에서는 공격 보정이 절반(30‰)이 된다.
    assert_eq!(first_blow(20, BOLD, 0).0, bold);
    let (large, _) = first_blow(40, 0, 0);
    let (large_bold, _) = first_blow(40, BOLD, 0);
    assert_eq!(large, base);
    assert!(
        (1025..=1035).contains(&ratio(large_bold, large)),
        "{large_bold} / {large}"
    );
}

/// 군단은 군단장이 없으면 판에 영향을 주지 않는다. 격자의 모든 사단을 진영마다 군단 하나에 넣어도
/// 1,500틱의 궤적이 군단이 없을 때와 같다.
#[test]
fn corps_without_commanders_change_nothing() {
    let without = grid(12, 8, 3, 20);
    let mut with = without.clone();
    for f in 0..3 {
        add_army(&mut with, f, "Army");
    }
    for d in &mut with.initial_divisions {
        d.army = Some(ArmyId(u32::from(d.faction.get())));
    }
    let mut script = Script::new(&without, 7);
    let mut engines = [without.clone(), with].map(Engine::new);
    let mut states = engines.each_mut().map(|e| e.initial_state(42));
    for _ in 0..1500 {
        let commands = script.commands(&without, &states[0], 30);
        for (engine, state) in engines.iter_mut().zip(&mut states) {
            engine.step(state, &commands);
        }
        let mut seen = states.each_ref().map(|state| state.divisions.clone());
        seen[1].iter_mut().for_each(|d| d.army = None);
        assert_eq!(seen[0], seen[1], "tick {}", states[0].tick);
    }
    assert!(states[0].divisions.len() < 60, "싸우지 않은 판이다");
}

// ---- 해체 ----

fn dissolve(army: ArmyId) -> Order {
    Order::DissolveCorps {
        army: army.since(0),
    }
}

/// 진영의 군단: 번호와 이름. 빈 자리는 뺀다.
fn corps(state: &State, faction: usize) -> Vec<(u32, &str)> {
    let of = state.armies.iter().filter(|a| a.faction == side(faction));
    let of = of.filter(|a| !a.vacant);
    of.map(|a| (a.id.0, a.name.as_str())).collect()
}

/// 남은 사단은 군단 없이 남아 하던 이동과 전투와 후퇴를 이어 간다. 소속을 바꿀 때와 같다.
#[test]
fn dissolving_a_corps_leaves_its_divisions_to_what_they_do() {
    let mut g = Game::new(line(&[(0, 2), (0, 3), (0, 0), (1, 4)]));
    let (march, attack) = (g.go(1, 3), g.go(2, 4));
    g.step(&[march, attack, seat(A, BOLD)]);
    g.until("the attack is under way", |s| s.is_embattled(ProvinceId(4)));
    g.d_mut(3).retreating = true;
    let before: Vec<_> = [1, 2, 3].map(|id| g.d(id).clone()).into();
    g.step(&[dissolve(A)]);
    assert_eq!(corps(&g.state, 0), [(2, "B")]);
    for was in &before {
        let now = g.d(was.id.0);
        assert_eq!(now.army, None);
        assert_eq!(now.retreating, was.retreating);
        assert!(now.retreating || now.path == was.path, "{:?}", was.id);
    }
    assert!(g.d(2).entry.is_some(), "싸움을 이어 간다");
    // 군단장은 풀려났다. 다른 군단에 앉는다.
    g.step(&[seat(B, BOLD)]);
    assert_eq!(g.commander(B), Some(BOLD));
    let gone = [
        seat(A, STEADY),
        assign(&[1], Membership::Corps(A.since(0))),
        dissolve(A),
    ];
    assert_eq!(g.try_step(0, &gone), [RejectReason::NotYourArmy; 3]);
}

/// 그 군단에 넣으려고 만들던 사단은 다 되면 군단 없이 남는다. 그 번호로 새 군단이 생겨도 거기 들지 않는다.
#[test]
fn what_is_raised_for_a_dissolved_corps_ends_up_in_none() {
    let mut world = line(&[(0, 2), (1, 5)]);
    world.provinces[0].hub = 5;
    world.unit_types[0].raise_cost = world.unit_types[0].raise_pace * 4;
    let mut g = Game::new(world);
    let raise = |army| Order::Raise {
        at: ProvinceId(0),
        unit_type: sim::UnitTypeId(0),
        army: Some(army),
        count: 1,
        by: None,
    };
    let storage = g.engine.world().rules.economy.storage(5);
    g.state.provinces[0].stock = storage;
    g.step(&[raise(A.since(0)), raise(B.since(0))]);
    g.step(&[dissolve(A), assign(&[1], Membership::New)]);
    assert_eq!(g.d(1).army, Some(A), "새 군단이 그 번호를 받았다");
    let mut raised = Vec::new();
    for _ in 0..20 {
        g.step(&[]);
        let new = g.state.divisions.iter().filter(|d| d.id.0 > 2);
        raised = new
            .filter(|d| d.faction == side(0))
            .map(|d| d.army)
            .collect();
    }
    raised.sort_unstable();
    assert_eq!(raised, [None, Some(B)]);
}

/// 다음에 만드는 군단이 빈 자리 가운데 앞의 것을 받는다. 시나리오가 준 자리도 그렇다. 아홉이 찬 진영은 하나를 해체하면 하나를
/// 만들 수 있다. 같은 틱에도 된다.
#[test]
fn a_new_corps_takes_the_first_place_that_was_left() {
    let troops: Vec<_> = (0..9).map(|_| (0, 1)).chain([(1, 6)]).collect();
    let mut g = Game::new(line(&troops));
    let new = |id| assign(&[id], Membership::New);
    for id in 1..=7 {
        g.step(&[new(id)]);
    }
    let nine = corps(&g.state, 0);
    let names: Vec<_> = nine.iter().map(|c| c.1.to_string()).collect();
    let ids: Vec<_> = nine.iter().map(|c| c.0).collect();
    assert_eq!(ids.len(), 9);
    assert_eq!(g.try_step(0, &[new(8)]), [RejectReason::CorpsFull]);

    let fifth = ArmyId(ids[4]);
    let army = g.named(fifth);
    g.step(&[Order::DissolveCorps { army }, new(8)]);
    assert_eq!(g.d(8).army, Some(fifth));
    assert_eq!(g.state.army(fifth).unwrap().founded, g.state.tick);
    assert_eq!(corps(&g.state, 0)[4].1, names[4]);
    assert_eq!(g.try_step(0, &[new(9)]), [RejectReason::CorpsFull]);

    // 시나리오가 준 군단의 자리와 그 뒤의 자리가 함께 비면 앞의 것부터다.
    let again = Order::DissolveCorps {
        army: g.named(fifth),
    };
    assert_eq!(g.try_step(0, &[dissolve(fifth)]), [RejectReason::Stale]);
    g.step(&[again, dissolve(B)]);
    g.step(&[new(1)]);
    assert_eq!(g.d(1).army, Some(B));
    assert_eq!(g.state.army(B).unwrap().name, "제2군단");
    g.step(&[new(2)]);
    assert_eq!(g.d(2).army, Some(fifth));
    // 상대의 군단과 자리는 그대로다. 남의 군단은 만든 틱이 맞든 틀리든 같은 답이라, 언제 만들었는지 떠볼 수 없다.
    assert_eq!(corps(&g.state, 1), []);
    for founded in [0, 7] {
        let army = B.since(founded);
        let theirs = g.try_step(1, &[Order::DissolveCorps { army }]);
        assert_eq!(theirs, [RejectReason::NotYourArmy]);
    }
}

/// 한 틱에 해체하고 새로 만들면 같은 번호의 다른 군단이다. 앞의 군단을 가리키고 온 명령은 새 군단에 닿지 않는다. 접수할 때와
/// 적용할 때가 같다.
#[test]
fn an_order_for_the_old_corps_does_not_reach_the_new_one_of_its_number() {
    let mut g = Game::new(line(&[(0, 0), (0, 1), (1, 5)]));
    let raise = Order::Raise {
        at: ProvinceId(0),
        unit_type: sim::UnitTypeId(0),
        army: Some(A.since(0)),
        count: 1,
        by: None,
    };
    let orders = [
        dissolve(A),
        assign(&[1], Membership::New),
        assign(&[2], Membership::Corps(A.since(0))),
        seat(A, BOLD),
        raise,
        dissolve(A),
    ];
    let mut accepted: Vec<Command> = Vec::new();
    for (i, order) in orders.iter().enumerate() {
        let command = Command {
            faction: side(0),
            order: order.clone(),
        };
        let pending = accepted.iter();
        let told = g.engine.validate_pending(&g.state, &command, pending);
        let want = if i < 2 {
            Ok(())
        } else {
            Err(RejectReason::Stale)
        };
        assert_eq!(told, want, "{order:?}");
        if told.is_ok() {
            accepted.push(command);
        }
    }
    assert_eq!(g.try_step(0, &orders), [RejectReason::Stale; 4]);
    assert_eq!((g.d(1).army, g.d(2).army), (Some(A), None));
    // 만든 틱을 맞춰 적어도, 만든 그 틱에는 아직 알린 적이 없어 가리키지 못한다.
    let now = g.state.tick + 1;
    let army = A.since(now);
    let guess = [
        Order::DissolveCorps { army: g.named(A) },
        assign(&[1], Membership::New),
        Order::DissolveCorps { army },
    ];
    assert_eq!(g.try_step(0, &guess), [RejectReason::Stale]);
    // 늦게 닿아도 마찬가지다. 새 군단은 만든 틱까지 적어야 가리킨다.
    let made = g.state.tick;
    assert_eq!(g.try_step(0, &orders[2..]), [RejectReason::Stale; 4]);
    g.step(&[assign(&[2], Membership::Corps(A.since(made)))]);
    assert_eq!(g.d(2).army, Some(A));
}
