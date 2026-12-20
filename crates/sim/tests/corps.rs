//! 군단(rules.md §9): 사단의 소속, 판 중의 창설, 군단장.

use sim::testkit::{
    Script, add_army, add_division, grid, order_to, sample_commanders, without_products,
};
use sim::{
    Army, ArmyId, Command, CommanderId, DivisionId, Engine, FactionId, Membership, Order,
    ProvinceId, RejectReason, State, World, ordinal,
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
        army,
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
        Membership::Corps(B),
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
            g.step(&[assign(&[1], Membership::Corps(A))]);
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
            assert_eq!(army.name, format!("{} Corps", ordinal(n)));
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
    g.step(&[assign(&[1, 2], Membership::Corps(empty))]);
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
        assign(&[1], Membership::Corps(vacant)),
        seat(vacant, BOLD),
        assign(&[1], Membership::Corps(ArmyId(4))),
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
    let guess = give(assign(&[1], Membership::Corps(ArmyId(3))));
    let checked = g.engine.validate_pending(&g.state, &guess, pending.iter());
    assert_eq!(checked, Err(RejectReason::NotYourArmy));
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

#[test]
fn ordinals() {
    let got = [1, 2, 3, 4, 11, 12, 13, 21, 22, 101, 111, 112].map(ordinal);
    let want = [
        "1st", "2nd", "3rd", "4th", "11th", "12th", "13th", "21st", "22nd", "101st", "111th",
        "112th",
    ];
    assert_eq!(got, want);
}
