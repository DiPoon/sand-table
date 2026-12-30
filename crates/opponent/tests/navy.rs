//! 바다에서 상대가 하는 것(opponents.md §6): 항구 지키기, 군함, 상륙, 바다로 물러난 사단. 서버는 없다.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

use std::collections::BTreeSet;

use opponent::{Landing, Opponent, Phase, Policy, tuning};
use sim::testkit::{add_army, add_division, flood, grid, infantry, plain_commanders, warship};
use sim::{
    Command, Division, DivisionId, Engine, Entry, FactionId, Job, Order, ProvinceId, Role, Stance,
    State, UnitTypeId, World,
};
use view::View;

const ATTACK: Option<Policy> = Some(Policy::Attack);
const DEFEND: Option<Policy> = Some(Policy::Defend);
const SHIP: UnitTypeId = UnitTypeId(1);

fn p(id: usize) -> ProvinceId {
    ProvinceId::from_index(id)
}

fn side(index: usize) -> FactionId {
    FactionId::from_index(index)
}

/// 줄마다 한 글자가 한 칸이다: `A`와 `B`는 두 나라의 땅, `a`와 `b`는 허브가 있는 땅, `1`과 `2`는 허브와 공장이 있는 땅,
/// `~`는 바다, `.`은 주인 없는 땅. 위아래와 옆으로 이어지고 칸 사이는 40km다. 번호는 왼쪽 위에서부터 줄을 따라 붙는다.
fn chart(rows: &[&str]) -> World {
    let width = rows[0].len();
    let mut world = grid(width, rows.len(), 2, 0);
    world.unit_types = vec![infantry(), warship()];
    let cells: Vec<char> = rows.iter().flat_map(|row| row.chars()).collect();
    for (at, cell) in cells.iter().enumerate() {
        world.provinces[at].hub = if cell.is_lowercase() || cell.is_numeric() {
            2
        } else {
            0
        };
        world.provinces[at].factory = if cell.is_numeric() { 5 } else { 0 };
        world.initial_control[at] = match cell {
            'A' | 'a' | '1' => Some(side(0)),
            'B' | 'b' | '2' => Some(side(1)),
            _ => None,
        };
    }
    for at in (0..cells.len()).filter(|&at| cells[at] == '~') {
        let column = at % width;
        let beside = [
            at.checked_sub(width),
            (column > 0).then(|| at - 1),
            (column + 1 < width).then_some(at + 1),
            Some(at + width).filter(|&n| n < cells.len()),
        ];
        flood(
            &mut world,
            at,
            &beside.into_iter().flatten().collect::<Vec<_>>(),
        );
    }
    world
}

fn add_ship(world: &mut World, faction: usize, at: usize) {
    add_division(world, faction, at, None);
    world.initial_divisions.last_mut().unwrap().unit_type = SHIP;
}

struct Match {
    world: World,
    engine: Engine,
    state: State,
    opponents: Vec<Option<Opponent>>,
}

impl Match {
    fn new(world: World, policies: [Option<Policy>; 2]) -> Self {
        let mut engine = Engine::new(world.clone());
        let seat = |(i, policy): (usize, &Option<Policy>)| {
            policy.map(|policy| Opponent::of(&world, side(i), policy))
        };
        Self {
            state: engine.initial_state(7),
            opponents: policies.iter().enumerate().map(seat).collect(),
            engine,
            world,
        }
    }

    /// 진영 0이 제 땅 사이로 병력을 나눈다. 처음에는 꺼져 있는 것이다.
    fn sharing(world: World, policies: [Option<Policy>; 2]) -> Self {
        let mut g = Self::new(world, policies);
        g.opponents[0] = g.opponents[0].take().map(|o| o.sharing_over_sea(3));
        g
    }

    /// 한 틱. `extra`는 사람이 낸 명령이다.
    fn tick(&mut self, extra: &[Command]) {
        let mut commands = extra.to_vec();
        for of in 0..self.opponents.len() {
            if self.state.factions[of].defeat.is_some() {
                continue;
            }
            let faction = side(of);
            let view = View::build(&self.world, &self.state, faction);
            if let Some(opponent) = &mut self.opponents[of] {
                let orders = opponent.turn(&view).into_iter();
                commands.extend(orders.map(|order| Command { faction, order }));
            }
        }
        let result = self.engine.step(&mut self.state, &commands);
        let rejected = result.rejections;
        assert!(rejected.is_empty(), "{rejected:?}: {commands:?}");
    }

    fn run(&mut self, ticks: u64) {
        for _ in 0..ticks {
            self.tick(&[]);
        }
    }

    /// 그렇게 될 때까지 돌린다.
    fn until(&mut self, what: &str, ticks: u64, done: impl Fn(&Self) -> bool) {
        for _ in 0..ticks {
            if done(self) {
                return;
            }
            self.tick(&[]);
        }
        panic!("{what}: {ticks}틱이 지나도 그렇게 되지 않았다");
    }

    fn of(&self, faction: usize, ship: bool) -> impl Iterator<Item = &Division> {
        let all = self.state.divisions.iter();
        all.filter(move |d| d.faction == side(faction) && (d.unit_type == SHIP) == ship)
    }

    fn at(&self, faction: usize, cell: usize) -> usize {
        self.of(faction, false)
            .filter(|d| d.location == p(cell))
            .count()
    }

    fn opponent(&self, of: usize) -> &Opponent {
        self.opponents[of].as_ref().unwrap()
    }
}

/// 여섯 칸 바다를 사이에 둔 두 섬. 0번의 섬에는 사단 `ours`, 1번의 항구(11)에는 사단 `theirs`가 있다.
///
/// ```text
///  0  1  2  3 | 4  5  6  7 | 8  9 10 11
/// ```
fn two_islands(ours: usize, theirs: usize, ships: usize) -> World {
    let mut world = chart(&["A1Aa~~~~bBBB", "AAAA~~~~BB2B"]);
    for i in 0..ours {
        add_division(&mut world, 0, [1, 2, 13, 14][i % 4], None);
    }
    for _ in 0..theirs {
        add_division(&mut world, 1, 8, None);
    }
    for _ in 0..ships {
        add_ship(&mut world, 0, 4);
    }
    world
}

/// 치는 나라는 군함을 먼저 세우고, 군단 하나를 건너보내 항구를 따고, 거기서 넓힌다.
#[test]
fn an_attacker_lands_on_an_empty_coast() {
    let mut world = two_islands(16, 0, 3);
    world.unit_types[1].speed = 2; // 군함이 군단보다 늦게 온다
    world.commanders = plain_commanders();
    let mut g = Match::new(world, [ATTACK, None]);
    g.until("a landing is planned", 300, |g| {
        g.opponent(0).general().landing().is_some()
    });
    let landing = g.opponent(0).general().landing().unwrap().clone();
    assert_eq!((landing.from, landing.port), (p(3), p(8)));
    // 사단이 바다에 나서기 전에 군함이 앞바다에 와 있다.
    while g.of(0, false).all(|d| !g.world.is_sea(d.location)) {
        g.tick(&[]);
        assert!(g.state.tick < 600, "떠나지 않는다");
    }
    let escorts = g.of(0, true).filter(|d| d.location == landing.waters);
    assert!(escorts.count() >= tuning::ESCORT);
    // 건너가는 군단에는 공격적인 사람이, 남는 군단에는 신중한 사람이 앉아 있다.
    for army in &View::build(&g.world, &g.state, side(0)).armies {
        let leads = army.commander.map(|c| g.world.commanders[c.index()].stance);
        let expected = [Stance::Cautious, Stance::Aggressive][usize::from(army.id == landing.army)];
        assert_eq!(leads, Some(expected), "{}", army.name);
    }
    g.until("the port is taken", 400, |g| {
        g.state.controller(p(8)) == Some(side(0))
    });
    // 한 군단만 갔다.
    let home = g.of(0, false).filter(|d| d.location.index() % 12 < 4);
    assert!(home.count() >= 8);
    // 딴 뒤에는 그 땅의 군단으로 싸워 섬을 다 차지한다.
    g.until("the island is taken", 1500, |g| {
        g.state.controller(p(22)) == Some(side(0))
    });
}

/// 지키는 나라는 상륙하러 나서지 않는다. 군함이 없으면 치는 나라도 그렇다.
#[test]
fn a_defender_or_a_nation_without_ships_stays_home() {
    let mut poor = two_islands(16, 0, 0);
    poor.unit_types[1].raise_cost = 1_000_000 * sim::PRODUCT;
    for (world, policy) in [(two_islands(16, 0, 3), DEFEND), (poor, ATTACK)] {
        let mut g = Match::new(world, [policy, None]);
        for _ in 0..600 {
            g.tick(&[]);
            assert_eq!(g.opponent(0).general().landing(), None);
        }
        assert!(g.of(0, false).all(|d| d.location.index() % 12 < 4));
    }
}

/// 나중에 깨어나는 나라는 그때까지 바다에서도 지키는 나라와 똑같다: 군함을 적의 항구로 보내지도, 상륙하지도 않는다. 깨어나면 항구를
/// 딴다.
#[test]
fn a_nation_that_wakes_goes_to_sea_only_then() {
    let wakes = 240;
    let start = |policy| Match::new(two_islands(16, 0, 3), [Some(policy), None]);
    let mut g = start(Policy::AttackFrom(wakes));
    let mut defending = start(Policy::Defend);
    let mut attacking = start(Policy::Attack);
    while g.state.tick < wakes {
        g.tick(&[]);
        defending.tick(&[]);
        attacking.tick(&[]);
        assert_eq!(g.state.hash(), defending.state.hash());
        assert_eq!(g.opponent(0).general().landing(), None);
    }
    // 처음부터 치는 나라는 벌써 건너갔다.
    assert_eq!(attacking.state.controller(p(8)), Some(side(0)));
    g.until("a landing is planned", 2 * tuning::JUDGE_EVERY, |g| {
        g.opponent(0).general().landing().is_some()
    });
    g.until("the port is taken", 900, |g| {
        g.state.controller(p(8)) == Some(side(0))
    });
}

/// 지키는 나라도 빼앗긴 제 항구는 바다 건너라도 되찾는다.
#[test]
fn a_defender_retakes_its_own_port_over_the_sea() {
    let mut g = Match::new(two_islands(16, 0, 3), [DEFEND, None]);
    g.run(6);
    let mut world = two_islands(16, 0, 3);
    for at in [8, 9, 10, 11, 20, 21, 22, 23] {
        world.initial_control[at] = Some(side(0));
    }
    let mut g2 = Match::new(world, [DEFEND, None]);
    for at in [8, 9, 10, 11, 20, 21, 22, 23] {
        g2.state.provinces[at].controller = Some(side(1));
    }
    g2.until("the port is taken back", 900, |g| {
        g.state.controller(p(8)) == Some(side(0))
    });
    assert!(g.opponent(0).general().landing().is_none());
}

/// 건너는 사이에 지키는 군이 몰려오면 거두고, 남은 사단은 떠난 항구로 돌아온다. 그 항구로는 한동안 다시 가지 않는다.
#[test]
fn a_landing_that_fails_is_called_off() {
    let mut world = two_islands(16, 0, 3);
    for _ in 0..14 {
        add_division(&mut world, 1, 23, None);
    }
    let mut g = Match::new(world, [ATTACK, None]);
    g.until("they cross", 600, |g| {
        let landing = g.opponent(0).general().landing();
        landing.is_some_and(|l| l.phase == Phase::Crossing)
    });
    let port = g.opponent(0).general().landing().unwrap().port;
    for (i, d) in g.state.divisions.iter_mut().enumerate() {
        if d.faction == side(1) {
            d.location = p([8, 20][i % 2]);
        }
    }
    g.until(
        "it is called off",
        tuning::CROSS + 6 * tuning::CROSS_CELL,
        |g| {
            let landing = g.opponent(0).general().landing();
            landing.is_none_or(|l| l.phase == Phase::Returning)
        },
    );
    assert_eq!(g.state.controller(port), Some(side(1)));
    for _ in 0..200 {
        g.tick(&[]);
        let again = g.opponent(0).general().landing();
        assert!(again.is_none_or(|l| l.port != port || l.phase == Phase::Returning));
    }
    assert!(g.of(0, false).all(|d| d.location.index() % 12 < 4));
    let left = g.of(0, false).count();
    assert!(left >= 12, "{left}사단이 남았다");
}

/// 내린 뒤에 항구를 따지 못하면 거두어, 딴 해안에 남지 않고 떠난 항구로 돌아온다.
#[test]
fn a_beachhead_without_a_port_is_given_up() {
    let mut world = two_islands(16, 1, 3);
    for _ in 0..14 {
        add_division(&mut world, 1, 23, None);
    }
    let mut g = Match::new(world, [ATTACK, None]);
    g.until("they are ashore", 700, |g| {
        let landing = g.opponent(0).general().landing();
        landing.is_some_and(|l| l.phase == Phase::Ashore)
    });
    for d in &mut g.state.divisions {
        if d.faction == side(1) {
            (d.location, d.org, d.strength) = (p(8), 1000, 10_000);
        }
    }
    let ashore = |g: &Match| {
        let there = g.of(0, false).filter(|d| d.location.index() % 12 >= 4);
        there.count()
    };
    assert!(ashore(&g) > 0);
    g.until("they are home", 500, |g| ashore(g) == 0);
}

/// 내린 군단이 지치지 않아도, 정한 때까지 항구를 따지 못하면 돌아온다.
#[test]
fn a_beachhead_that_makes_no_way_is_given_up_in_time() {
    let mut g = Match::new(two_islands(16, 1, 3), [ATTACK, None]);
    let phase = |g: &Match| g.opponent(0).general().landing().map(|l| l.phase);
    g.until("they are ashore", 700, |g| phase(g) == Some(Phase::Ashore));
    let start = g.state.tick;
    while phase(&g) == Some(Phase::Ashore) {
        // 싸움이 끝나지 않는다.
        for d in &mut g.state.divisions {
            if d.unit_type != SHIP {
                (d.org, d.strength) = (1000, 10_000);
            }
        }
        g.tick(&[]);
        assert!(g.state.tick <= start + tuning::WIDEN + tuning::JUDGE_EVERY);
    }
    assert_eq!(phase(&g), Some(Phase::Returning));
}

/// 땅으로 돌아갈 수 있는 항구에도 배로 간다.
#[test]
fn a_landing_goes_by_sea_though_a_road_leads_there() {
    let rows = ["1Aa~~~~bB2", "AAA~~~~BBB", ".........."];
    let mut world = chart(&rows);
    for i in 0..18 {
        add_division(&mut world, 0, [1, 2, 11, 12][i % 4], None);
    }
    for _ in 0..3 {
        add_ship(&mut world, 0, 3);
    }
    let mut g = Match::new(world, [ATTACK, None]);
    g.until("they cross", 700, |g| {
        let landing = g.opponent(0).general().landing();
        landing.is_some_and(|l| l.phase == Phase::Crossing)
    });
    let army = g.opponent(0).general().landing().unwrap().army;
    g.until("most of them are at sea together", 60, |g| {
        let troops: Vec<_> = g.of(0, false).filter(|d| d.army == Some(army)).collect();
        let afloat = troops.iter().filter(|d| g.world.is_sea(d.location)).count();
        afloat * 2 > troops.len()
    });
}

/// 호위할 배가 다른 바다에 있으면 나서지 않는다.
#[test]
fn ships_on_another_sea_are_no_escort() {
    let mut world = chart(&["1Aa~~~~bB2", "AAA~~~~BBB", "A~AAAAABBB"]);
    for i in 0..18 {
        add_division(&mut world, 0, [1, 2, 11, 12][i % 4], None);
    }
    world.unit_types[1].raise_cost = 1_000_000 * sim::PRODUCT;
    for _ in 0..3 {
        add_ship(&mut world, 0, 21);
    }
    let mut g = Match::new(world, [ATTACK, None]);
    for _ in 0..400 {
        g.tick(&[]);
        assert_eq!(g.opponent(0).general().landing(), None);
    }
}

/// 두 항구가 막힌 바다(4)와 이어진 바다에 함께 닿으면 이어진 바다로 간다. 막힌 바다에는 호위가 오지 못한다.
#[test]
fn a_landing_does_not_go_by_a_closed_sea() {
    let mut world = chart(&["A1Aa~bB2", "AAA~.~BB", "AAA~~~BB"]);
    assert!(!world.leads_out(p(4)) && world.leads_out(p(11)));
    for i in 0..16 {
        add_division(&mut world, 0, [1, 2, 8, 9][i % 4], None);
    }
    for _ in 0..3 {
        add_ship(&mut world, 0, 11);
    }
    let mut g = Match::new(world, [ATTACK, None]);
    g.until("a landing is planned", 300, |g| {
        g.opponent(0).general().landing().is_some()
    });
    let landing = g.opponent(0).general().landing().unwrap();
    assert_eq!((landing.port, landing.waters), (p(5), p(13)));
}

/// 이길 수 없게 많은 군이 보이는 해안으로는 나서지 않는다.
#[test]
fn a_coast_seen_to_be_held_is_left_alone() {
    let mut g = Match::new(two_islands(16, 9, 3), [ATTACK, None]);
    for _ in 0..900 {
        g.tick(&[]);
        let landing = g.opponent(0).general().landing();
        assert!(landing.is_none_or(|l| l.phase == Phase::Gathering));
    }
    assert!(g.of(0, false).count() >= 16);
}

/// 국경이 없는 섬의 군단은 항구를 지키고, 앞바다에 적의 사단이 보이면 그 해안으로 모여 물리친다.
#[test]
fn a_landing_on_a_guarded_island_is_thrown_back() {
    let mut world = chart(&["1Aa~~~~bBBB", "AAA~~~~BB2B", "AAA~~~~bBBB"]);
    for _ in 0..3 {
        add_division(&mut world, 0, 2, None);
    }
    for i in 0..10 {
        add_division(&mut world, 1, [20, 21, 9, 8][i % 4], None);
    }
    let mut g = Match::new(world, [None, DEFEND]);
    g.run(120);
    assert!(g.at(1, 7) > 0 && g.at(1, 29) > 0, "두 항구에 사단이 있다");
    let march = |g: &Match, path: &[usize]| -> Vec<Command> {
        let sent = g.of(0, false).map(|d| Command {
            faction: side(0),
            order: Order::March {
                division: d.id,
                path: path.iter().copied().map(p).collect(),
                afresh: false,
            },
        });
        sent.collect()
    };
    let orders = march(&g, &[3, 14, 15, 16, 17]);
    g.tick(&orders);
    g.until("they are seen off the shore", 100, |g| g.at(0, 17) > 0);
    g.run(30);
    // 앞바다(17)와 닿은 해안은 항구가 아닌 18 하나다.
    let called = g.at(1, 18);
    assert!(called >= 4, "{called}");
    let orders = march(&g, &[18]);
    g.tick(&orders);
    g.run(300);
    assert!(
        (0..g.world.provinces.len())
            .all(|at| { at % 11 < 7 || g.state.controller(p(at)) == Some(side(1)) }),
        "섬이 온전하다"
    );
}

/// 국경이 있는 땅의 전선은, 앞바다에 적의 사단이 한 번 보인 뒤부터 값진 항구에도 사단을 하나 세운다. 나머지는 국경에 선다.
#[test]
fn a_port_behind_a_border_is_guarded_once_the_enemy_came_by_sea() {
    let mut world = chart(&["~1AABBB", "~AAABBB", "~~~~~~~"]);
    world.provinces[6].factory = 5;
    for _ in 0..12 {
        add_division(&mut world, 0, 3, None);
    }
    add_division(&mut world, 1, 6, None);
    add_ship(&mut world, 1, 20);
    add_ship(&mut world, 0, 16); // 남의 앞바다(18)까지 보이게
    world.unit_types[0].raise_cost = 1_000_000 * sim::PRODUCT;
    let mut g = Match::new(world, [DEFEND, None]);
    // 앞바다에 적의 사단이 보이기 전에는 모두 국경에 선다.
    g.run(200);
    assert_eq!(g.at(0, 1), 0);
    // 적의 군함이 앞바다에 와도, 적의 사단이 남의 해안 앞(18)에 떠도 그대로다.
    let warship = g.of(1, true).next().unwrap().id;
    put(&mut g, warship, 0);
    g.run(20);
    put(&mut g, warship, 20);
    let eyes = g.of(0, true).next().unwrap().id;
    put(&mut g, eyes, 17);
    scare(&mut g, 18);
    g.run(100);
    assert_eq!(g.at(0, 1), 0);
    scare(&mut g, 0);
    g.run(200);
    assert_eq!(g.at(0, 1), 1);
    let at_border = [3, 10].map(|at| g.at(0, at)).iter().sum::<usize>();
    assert!(at_border >= 4, "{at_border}");
    // 모두 군단에 있다.
    assert!(g.of(0, false).all(|d| d.army.is_some()));
}

/// 바다로 물러난 사단은 제 해안으로 돌아와 군단의 일을 다시 한다.
#[test]
fn a_division_driven_into_the_sea_comes_home() {
    let mut g = Match::new(two_islands(4, 0, 0), [DEFEND, None]);
    g.run(60);
    // 싸움에서 져 물러난 것처럼, 가운데 바다에 지친 채로 있다.
    let id = g.of(0, false).next().unwrap().id;
    let d = g.state.divisions.iter_mut().find(|d| d.id == id).unwrap();
    (d.location, d.org) = (p(6), 100);
    d.path.clear();
    let home = |g: &Match, id: DivisionId| {
        let d = g.state.divisions.iter().find(|d| d.id == id).unwrap();
        !g.world.is_sea(d.location) && d.org > 900
    };
    g.until("it is home and rested", 400, |g| home(g, id));
    let d = g.state.divisions.iter().find(|d| d.id == id).unwrap();
    assert!(d.army.is_some());
}

/// 군함은 정한 수까지 하나씩 만들고, 저마다 다른 항구의 앞바다에 선다.
#[test]
fn ships_are_built_one_by_one_and_spread_over_the_ports() {
    ships_of(true);
}

/// 다른 나라의 해안이 없는 바다에는 군함을 만들지 않는다.
#[test]
fn no_ships_are_built_on_a_sea_of_our_own() {
    ships_of(false);
}

/// 만을 낀 나라가 군함을 만드는 것을 본다. `shared`면 만의 한 해안이 상대의 것이다.
fn ships_of(shared: bool) {
    let mut world = chart(&["1~~~~~1", "A~~~~~A", "A~~~~~A", "AAAAAAA"]);
    if shared {
        world.initial_control[20] = Some(side(1));
    }
    world.unit_types[1].raise_cost = 200 * sim::PRODUCT;
    world.unit_types[1].raise_pace = 5 * sim::PRODUCT;
    world.provinces[21].factory = 5;
    add_division(&mut world, 0, 21, None);
    world.initial_control[27] = Some(side(1));
    world.provinces[27].factory = 1;
    let mut g = Match::new(world, [DEFEND, None]);
    let mut most = 0;
    for _ in 0..900 {
        g.tick(&[]);
        let works = g.state.factions[0].works.iter();
        let ships = works.filter(|w| {
            matches!(
                w.job,
                Job::Raise {
                    unit_type: SHIP,
                    ..
                }
            )
        });
        most = most.max(ships.count());
    }
    if !shared {
        assert_eq!((most, g.of(0, true).count()), (0, 0));
        return;
    }
    assert_eq!(most, 1);
    let ships: Vec<_> = g.of(0, true).map(|d| d.location).collect();
    assert!((2..=tuning::SHIPS_MOST).contains(&ships.len()), "{ships:?}");
    let at: BTreeSet<_> = ships.iter().copied().collect();
    assert!(at.contains(&p(1)) && at.contains(&p(5)), "{at:?}");
}

/// 다친 군함은 항구로 돌아가 고치고 나서 다시 나선다.
#[test]
fn a_damaged_ship_goes_to_a_port_and_back() {
    let mut world = chart(&["A~~~~~B", "1~~~~~2"]);
    add_division(&mut world, 0, 0, None);
    add_ship(&mut world, 0, 1);
    add_ship(&mut world, 0, 1);
    world.unit_types[1].raise_cost = 1_000_000 * sim::PRODUCT;
    let mut g = Match::new(world, [ATTACK, None]);
    // 하나는 제 항구(7)의 앞바다, 다른 하나는 적 항구(13)의 앞바다에 선다.
    g.until("one is off the port of the enemy", 200, |g| {
        g.of(0, true).any(|d| d.location == p(12))
    });
    let at = g.of(0, true).find(|d| d.location == p(12)).unwrap().id;
    let hurt = g.state.divisions.iter_mut().find(|d| d.id == at).unwrap();
    (hurt.strength, hurt.org) = (1000, 300);
    let ship = |g: &Match| {
        let d = g.state.divisions.iter().find(|d| d.id == at).unwrap();
        (d.location, d.strength)
    };
    g.until("it is mended at home", 400, |g| {
        let (location, strength) = ship(g);
        location == p(8) && strength > 3600
    });
    g.until("a ship is off the port of the enemy again", 200, |g| {
        g.of(0, true).any(|d| d.location == p(12))
    });
}

/// 군함만 남은 나라도 첫 사단을 만든다.
#[test]
fn a_nation_with_ships_alone_raises_a_division() {
    let mut g = Match::new(two_islands(0, 0, 2), [DEFEND, None]);
    g.until("a division", 900, |g| g.of(0, false).count() > 0);
}

/// 앞바다에 적의 사단이 보여 부른 사단은 그 해안에 닿는다. 두 해안이 함께 부르거나, 항구에 세워 둔 사단을 이웃 해안이 부를 때도
/// 번갈아 당기지 않는다.
#[test]
fn a_division_is_called_to_one_shore_at_a_time() {
    // 국경이 없는 섬의 두 해안 앞에 적의 사단이 하나씩 떠 있다. 값진 항구(18)에는 하나가 남는다.
    let mut world = chart(&["1Aa~bBBBBb~", "AAA~BBB2BB~", "~~~~~~~~~~~"]);
    for _ in 0..2 {
        add_division(&mut world, 0, 0, None);
    }
    for _ in 0..5 {
        add_division(&mut world, 1, 7, None);
    }
    let mut g = Match::new(world, [None, DEFEND]);
    g.run(60);
    let foes: Vec<_> = g.of(0, false).map(|d| d.id).collect();
    put(&mut g, foes[0], 3);
    put(&mut g, foes[1], 10);
    g.run(72);
    for shore in [[4, 15], [9, 20]] {
        let there = shore.iter().map(|&at| g.at(1, at)).sum::<usize>();
        assert!(there >= 2, "{shore:?}: {there}");
    }
    assert!(g.at(1, 18) >= 1);

    // 국경이 있는 땅. 항구 1에 세워 둔 사단을, 앞바다 16에 적이 뜬 해안 17이 부른다.
    let mut world = chart(&["~1AAABBB", "~AAAABBB", "~AAAABBB", "~~~~~~~~"]);
    world.provinces[7].factory = 5;
    for _ in 0..14 {
        add_division(&mut world, 0, 4, None);
    }
    add_division(&mut world, 1, 7, None);
    let mut g = Match::new(world, [DEFEND, None]);
    scare(&mut g, 0);
    g.run(150);
    assert_eq!(g.at(0, 1), 1);
    let foe = g.of(1, false).next().unwrap().id;
    put(&mut g, foe, 16);
    g.until("two go to the shore", 40, |g| g.at(0, 17) >= 2);
    // 적이 가면 항구로 돌아온다.
    put(&mut g, foe, 7);
    g.until("one is at the port", 60, |g| {
        g.at(0, 1) == 1 && g.at(0, 17) < 2
    });
}

/// 적의 사단 하나가 한 틱 동안 `sea`에 보인다. 진영 0의 상대가 항구를 지키기 시작한다.
fn scare(g: &mut Match, sea: usize) {
    let (id, at) = (g.of(1, false).next())
        .map(|d| (d.id, d.location.index()))
        .unwrap();
    put(g, id, sea);
    g.tick(&[]);
    put(g, id, at);
}

fn put(g: &mut Match, id: DivisionId, at: usize) {
    let d = g.state.divisions.iter_mut().find(|d| d.id == id).unwrap();
    d.location = p(at);
    d.path.clear();
}

/// 적 군함이 지키고 선 바다로는 그보다 많고 힘에서도 밀리지 않을 때만 가고, 막힌 항구에서는 군함을 만들지 않는다.
#[test]
fn ships_do_not_trickle_into_a_stronger_fleet() {
    // 우리 항구 7의 앞바다는 8 하나이고, 거기 적 군함 둘이 선다.
    // (우리 배의 수와 조직력, 가는가). 조직력이 절반이면 셋이 둘에게 밀리고, 다섯이면 이긴다.
    for (ours, org, goes) in [
        (0, 600, false),
        (1, 600, false),
        (2, 600, false),
        (3, 600, true),
        (3, 300, false),
        (5, 300, true),
    ] {
        let mut world = chart(&["A~~~~~B", "1~~~~~2"]);
        add_division(&mut world, 0, 0, None);
        add_division(&mut world, 1, 6, None);
        world.unit_types[1].raise_cost = 100 * sim::PRODUCT;
        world.unit_types[1].raise_pace = 5 * sim::PRODUCT;
        for _ in 0..ours {
            add_ship(&mut world, 0, 1);
        }
        for _ in 0..2 {
            add_ship(&mut world, 1, 8);
        }
        let mut g = Match::new(world, [DEFEND, None]);
        for d in &mut g.state.divisions {
            let ship = d.unit_type == SHIP;
            d.org = if ship && d.faction == side(0) {
                org
            } else {
                600
            };
        }
        let mut went = false;
        for _ in 0..30 {
            g.tick(&[]);
            went |= g.of(0, true).any(|d| d.path.contains(&p(8)));
            assert!(
                goes || g.state.factions[0].works.is_empty(),
                "{ours}: 막힌 항구에서 만든다"
            );
        }
        assert_eq!(went, goes, "{ours} {org}");
    }
}

/// 자리로 가는 길에 저보다 센 적 군함이 보이면 가지 않는다. 이길 만한 적이면 지나간다.
#[test]
fn a_ship_does_not_go_to_its_station_past_a_stronger_one() {
    // 우리 항구 0의 앞바다는 1이고 배는 5에 있다. 적은 그 사이의 3에 선다.
    for (ours, theirs, goes) in [(300, 600, false), (600, 300, true)] {
        let mut world = chart(&["1~~~~~~~~2"]);
        add_division(&mut world, 0, 0, None);
        add_division(&mut world, 1, 9, None);
        add_ship(&mut world, 0, 5);
        add_ship(&mut world, 1, 3);
        let mut g = Match::new(world, [DEFEND, None]);
        g.world.rules.vision_range = 3;
        for d in &mut g.state.divisions {
            if d.unit_type == SHIP {
                d.org = if d.faction == side(0) { ours } else { theirs };
            }
        }
        let mut went = false;
        for _ in 0..12 {
            g.tick(&[]);
            went |= g.of(0, true).any(|d| d.path.contains(&p(3)));
        }
        assert_eq!(went, goes, "{ours} {theirs}");
    }
}

/// 길이나 자리에서 본 적 군함은 보이지 않게 돼도 하루는 있다고 친다. 바로 잊으면 비켜서서 다시 보내고, 가서 보고 또 비켜선다.
#[test]
fn a_ship_does_not_turn_back_to_those_it_no_longer_sees() {
    // 지키는 나라의 배 하나는 제 항구 앞의 1로, 치는 나라의 둘째 배는 적 항구 앞의 6으로 간다. 적은 그 길이나 자리에 선다.
    // (방침, 갈 자리, 적의 칸, 적마다의 조직력, 잊기 전에도 가는가)
    for (policy, to, foe, theirs, goes) in [
        (DEFEND, 1, 3, &[600][..], false),
        (DEFEND, 1, 3, &[100], true),
        (ATTACK, 6, 6, &[600], false),
        (ATTACK, 6, 6, &[120, 120], false), // 힘으로는 이기지만 수가 모자란다
    ] {
        let mut world = chart(&["1~~~~~~2"]);
        add_division(&mut world, 0, 0, None);
        add_division(&mut world, 1, 7, None);
        if policy == ATTACK {
            add_ship(&mut world, 0, 1);
            add_ship(&mut world, 0, 3);
        } else {
            add_ship(&mut world, 0, 5);
        }
        theirs.iter().for_each(|_| add_ship(&mut world, 1, foe));
        let mut g = Match::new(world, [policy, None]);
        g.world.rules.vision_range = 4;
        let set = |g: &mut Match| {
            let mut foes = theirs.iter();
            for d in &mut g.state.divisions {
                if d.unit_type == SHIP {
                    let ours = d.faction == side(0);
                    d.org = if ours { 300 } else { *foes.next().unwrap() };
                }
            }
        };
        set(&mut g);
        g.tick(&[]);
        g.world.rules.vision_range = 1;
        let leaves = |g: &Match| g.of(0, true).any(|d| d.path.contains(&p(to)));
        let mut went = leaves(&g);
        for _ in 1..20 {
            set(&mut g); // 서 있는 동안 회복하지 않는다
            g.tick(&[]);
            went |= leaves(&g);
        }
        assert_eq!(went, goes, "{to} {foe} {theirs:?}");
        if !goes {
            g.until("하루가 지나면 다시 간다", 24, leaves);
        }
    }
}

/// 적 때문에 여럿을 보낸 자리의 배는, 그 적이 보이지 않게 돼도 하루는 그 수대로 둔다. 바로 하나로 줄이면 나머지가 빈 자리로 뽑혀 가고,
/// 남은 한 척이 더 센 적에게 혼자 간다.
#[test]
fn a_fleet_keeps_its_number_for_those_it_no_longer_sees() {
    // 우리 항구 0의 앞바다는 1, 적 항구 7의 앞바다는 6이다. 6에 선 적 군함은 우리 배 하나보다 세고 둘보다 약하다.
    let mut world = chart(&["1~~~~~~2"]);
    add_division(&mut world, 0, 0, None);
    add_division(&mut world, 1, 7, None);
    for at in [1, 2, 3] {
        add_ship(&mut world, 0, at);
    }
    add_ship(&mut world, 1, 6);
    world.unit_types[1].speed = 2; // 가는 동안 6이 보이지 않게, 하루에 한 칸쯤 간다
    world.unit_types[1].raise_cost = 1_000_000 * sim::PRODUCT;
    let mut g = Match::new(world, [ATTACK, None]);
    g.world.rules.vision_range = 8;
    for d in &mut g.state.divisions {
        if d.unit_type == SHIP {
            d.org = if d.faction == side(0) { 300 } else { 450 };
        }
    }
    g.tick(&[]);
    g.world.rules.vision_range = 1;
    let bound = |g: &Match, to: usize| {
        let ships = g.of(0, true);
        ships.filter(|d| d.path.back() == Some(&p(to))).count()
    };
    // 앞바다의 배는 제자리에 있고, 나머지 둘이 함께 적의 앞바다로 간다.
    assert_eq!((bound(&g, 1), bound(&g, 6)), (0, 2));
    // 앞바다의 배를 잃어 그 자리가 빈다.
    let home = g.of(0, true).find(|d| d.location == p(1)).unwrap().id;
    g.state.divisions.retain(|d| d.id != home);
    while g.state.tick < tuning::REMEMBER {
        g.tick(&[]);
        assert_eq!((bound(&g, 1), bound(&g, 6)), (0, 2), "{}", g.state.tick);
    }
    // 하루가 지나면 하나는 빈 자리로 간다.
    let soon = 2 * tuning::JUDGE_EVERY;
    g.until("one goes home", soon, |g| bound(g, 1) == 1);
    assert_eq!(bound(&g, 6), 1);
}

/// 상륙의 호위를 고를 때에도 내릴 곳의 앞바다에서 하루 안에 본 적 군함을 센다. 지금 보이는 것만 세면, 적이 눈에서 사라지자마자 그보다
/// 적은 배를 보낸다.
#[test]
fn escorts_do_not_sail_to_those_they_saw_within_a_day() {
    // 내릴 곳의 앞바다(7)에 적 군함 셋이 선다. 우리 배도 셋이라 가지 않는다. 시야가 한 칸이라 그 바다는 가끔 한 틱씩만 보인다.
    let mut world = two_islands(16, 0, 3);
    world.unit_types[1].raise_cost = 1_000_000 * sim::PRODUCT;
    for _ in 0..3 {
        add_ship(&mut world, 1, 7);
    }
    let mut g = Match::new(world, [ATTACK, None]);
    g.world.rules.vision_range = 1;
    let landing = |g: &Match| g.opponent(0).general().landing().cloned();
    let sails = |g: &Match| g.of(0, true).any(|d| d.path.contains(&p(7)));
    let mut seen = 0;
    while landing(&g).is_none() {
        if g.state.tick.is_multiple_of(12) {
            seen = g.state.tick;
            g.world.rules.vision_range = 8;
        }
        g.tick(&[]);
        g.world.rules.vision_range = 1;
        assert!(!sails(&g), "{}", g.state.tick);
        assert!(g.state.tick < 300, "상륙을 정하지 않는다");
    }
    assert_eq!(landing(&g).unwrap().waters, p(7));
    // 상륙을 정한 뒤에도, 본 지 하루가 되지 않은 적보다 많지 않은 배는 떠나지 않는다.
    while g.state.tick < seen + tuning::REMEMBER {
        g.tick(&[]);
        assert!(!sails(&g), "{}", g.state.tick);
    }
    // 하루가 지나면 호위가 떠난다.
    g.until("the escorts sail", 2 * tuning::JUDGE_EVERY, sails);
}

/// 좁은 바다로 갈라진 제 땅끼리, 남는 사단을 모자란 땅으로 보낸다. 받는 땅에는 국경의 칸과 항구를 더한 다섯까지만 간다. 먼 땅과
/// 적 군함이 막은 땅에는 보내지 않는다.
#[test]
fn troops_are_shared_between_lands_across_a_strait() {
    // 왼쪽의 땅은 국경이 한 칸이고, 바다 건너의 땅은 국경이 네 칸이고 비어 있다.
    for (strait, blocked, goes) in [
        ("~", false, true),
        ("~", true, false),
        ("~~~", false, true),
        ("~~~~", false, false),
    ] {
        let far = |c: char| format!("A{strait}A{c}");
        let port = format!("1{strait}1B");
        let last = format!("B{strait}A2");
        let rows = [far('B'), port, far('B'), last];
        let rows: Vec<_> = rows.iter().map(String::as_str).collect();
        let mut world = chart(&rows);
        let width = 3 + strait.len();
        for _ in 0..12 {
            add_division(&mut world, 0, width, None);
        }
        add_division(&mut world, 1, 4 * width - 1, None);
        world.unit_types[1].raise_cost = 1_000_000 * sim::PRODUCT;
        if blocked {
            for row in 0..4 {
                add_ship(&mut world, 1, row * width + 1);
            }
        }
        let mut g = Match::sharing(world, [DEFEND, None]);
        for d in &mut g.state.divisions {
            if d.faction == side(1) {
                d.org = 600;
            }
        }
        let beyond = |g: &Match| {
            let over = |d: &&sim::Division| d.location.index() % width == width - 2;
            g.of(0, false).filter(over).count()
        };
        let mut counts = Vec::new();
        for _ in 0..400 {
            g.tick(&[]);
            counts.push(beyond(&g));
        }
        let settled = &counts[300..];
        if goes {
            assert!(settled.iter().all(|&n| n == 5), "{strait}: {counts:?}");
            // 건너간 뒤에는 오락가락하지 않는다.
            assert!(counts.is_sorted(), "{strait}: {counts:?}");
            // 건너간 사단은 그 땅의 군단에 들어 국경에 선다.
            assert!(g.of(0, false).all(|d| d.army.is_some()), "{strait}");
        } else {
            assert_eq!(counts.iter().max(), Some(&0), "{strait} {blocked}");
        }
    }
}

/// 떠나는 땅에는 거기 필요한 수(국경의 칸 하나와 항구 하나)를 남긴다. 건너편이 더 모자라도 그렇다.
#[test]
fn a_land_sends_only_what_it_can_spare() {
    for (troops, sent) in [(2, 0), (3, 1), (4, 2), (5, 3), (6, 4), (9, 5)] {
        let (mut world, width) = divided(1);
        for _ in 0..troops {
            add_division(&mut world, 0, width, None);
        }
        add_division(&mut world, 1, 4 * width - 1, None);
        let mut g = Match::sharing(world, [DEFEND, None]);
        g.run(400);
        let over = |d: &&Division| d.location.index() % width > 1;
        assert_eq!(g.of(0, false).filter(over).count(), sent, "{troops}");
    }
}

/// 켜지 않으면 아무도 보내지 않는다.
#[test]
fn nobody_is_shared_unless_asked() {
    let (mut world, width) = divided(1);
    for _ in 0..9 {
        add_division(&mut world, 0, width, None);
    }
    add_division(&mut world, 1, 4 * width - 1, None);
    let mut g = Match::new(world, [DEFEND, None]);
    g.run(400);
    assert!(g.of(0, false).all(|d| d.location.index() % width <= 1));
}

/// 하나만 모자란 땅에는 보내지 않고, 보급이 바다로 닿지 못하는(항구가 없는) 땅에도 보내지 않는다.
#[test]
fn a_land_short_of_one_or_without_a_port_gets_nobody() {
    // 건너편에 필요한 수는 다섯이고, 항구가 없으면 넷이다.
    for (there, port, sent) in [(3, true, 2), (4, true, 0), (1, false, 0)] {
        let (mut world, width) = divided(1);
        for at in core::iter::repeat_n(width, 9).chain(core::iter::repeat_n(width + 2, there)) {
            add_division(&mut world, 0, at, None);
        }
        add_division(&mut world, 1, 4 * width - 1, None);
        if !port {
            let there = &mut world.provinces[width + 2];
            (there.factory, there.hub) = (0, 0);
        }
        let mut g = Match::sharing(world, [DEFEND, None]);
        g.run(200);
        let over = |d: &&Division| d.location.index() % width > 1;
        let over = g.of(0, false).filter(over).count();
        assert_eq!(over, there + sent, "{there} {port}");
    }
}

/// 너무 먼 항구, 배로 닿지 않는 항구로는 상륙하지 않는다. 하나뿐인 군단을 보내 제 땅을 비우지도 않는다.
#[test]
fn a_landing_needs_a_port_in_reach_and_troops_to_spare() {
    let across = |sea: usize| {
        let sea = "~".repeat(sea);
        [format!("A1Aa{sea}bBB"), format!("AAAA{sea}B2B")]
    };
    let reach = usize::try_from(tuning::REACH).unwrap();
    // 가운데의 우리 땅이 바다를 둘로 가른다. 이쪽 바다에는 항구 없는 적의 해안만 있다.
    let parted = ["1Aa~~A~bBB", "AAA~~A~B2B", "AAAAB...BB"].map(String::from);
    for (rows, troops, goes) in [
        (across(reach + 1).to_vec(), 16, true),
        (across(reach + 2).to_vec(), 16, false),
        (across(reach + 1).to_vec(), 8, false),
        (parted.to_vec(), 16, false),
    ] {
        let rows: Vec<_> = rows.iter().map(String::as_str).collect();
        let mut world = chart(&rows);
        let width = rows[0].len();
        world.unit_types[1].raise_cost = 1_000_000 * sim::PRODUCT;
        for i in 0..troops {
            add_division(&mut world, 0, [1, 2, width + 1, width + 2][i % 4], None);
        }
        let ship = rows[0].find('~').unwrap();
        for _ in 0..3 {
            add_ship(&mut world, 0, ship);
        }
        let mut g = Match::new(world, [ATTACK, None]);
        let mut planned = false;
        for _ in 0..300 {
            g.tick(&[]);
            planned |= g.opponent(0).general().landing().is_some();
        }
        assert_eq!(planned, goes, "{rows:?} {troops}");
    }
}

/// 군함이 먼저 와 있어도 군단이 항구에 모인 다음에 떠나고, 뒤처진 사단이 다 내린 다음에 넓힌다.
#[test]
fn a_landing_goes_and_spreads_together() {
    let mut world = two_islands(16, 1, 3); // 항구에 하나가 있어 그 옆에 내린다
    world.unit_types[0].speed = 1;
    let mut g = Match::new(world, [ATTACK, None]);
    let phase = |g: &Match| g.opponent(0).general().landing().map(|l| l.phase);
    g.until("they cross", 700, |g| phase(g) == Some(Phase::Crossing));
    let landing = g.opponent(0).general().landing().unwrap().clone();
    let corps: Vec<_> = g
        .of(0, false)
        .filter(|d| d.army == Some(landing.army))
        .map(|d| (d.id, d.location))
        .collect();
    let gathered = corps.iter().filter(|c| c.1 == landing.from).count();
    assert!(gathered * 1000 >= corps.len() * tuning::GATHERED);
    // 함께 내리기 시작한 뒤에 하나만 앞바다에서 늦어진다.
    let hold = |g: &mut Match| {
        let of = |g: &Match, id| {
            g.state
                .divisions
                .iter()
                .find(|d| d.id == id)
                .unwrap()
                .clone()
        };
        let landing_now = corps[1..].iter().any(|&(id, _)| {
            let d = of(g, id);
            d.location == landing.shore || (d.location == landing.waters && d.progress > 0)
        });
        let late = g.state.divisions.iter_mut().find(|d| d.id == corps[0].0);
        let late = late.unwrap();
        if landing_now && late.location == landing.waters {
            late.progress = 0;
        }
    };
    for _ in 0..150 {
        hold(&mut g);
        g.tick(&[]);
        if g.state.controller(landing.shore) == Some(side(0)) {
            break;
        }
    }
    assert_eq!(g.state.controller(landing.shore), Some(side(0)));
    for _ in 0..2 * tuning::JUDGE_EVERY {
        hold(&mut g);
        g.tick(&[]);
        assert_eq!(phase(&g), Some(Phase::Crossing));
    }
    g.until("the last one is ashore", 60, |g| {
        phase(g) != Some(Phase::Crossing)
    });
}

/// 정한 때까지 군함이 오지 못하면 상륙을 거두고, 그 항구는 한동안 고르지 않는다.
#[test]
fn a_landing_past_its_time_is_given_up() {
    let mut world = two_islands(16, 0, 3);
    world.unit_types[1].raise_cost = 1_000_000 * sim::PRODUCT;
    let mut g = Match::new(world, [ATTACK, None]);
    let landing = |g: &Match| g.opponent(0).general().landing().cloned();
    g.until("a landing is planned", 300, |g| landing(g).is_some());
    let port = landing(&g).unwrap().port;
    for _ in 0..tuning::GATHER + tuning::JUDGE_EVERY {
        for d in &mut g.state.divisions {
            if d.unit_type == SHIP {
                (d.location, d.progress) = (p(16), 0);
                d.path.clear();
            }
        }
        g.tick(&[]);
    }
    assert!(landing(&g).is_none_or(|l| l.port != port));
}

/// 건너는 사이에 힘이 떨어져 거두면, 바다에서 바로 돌아선다. 가던 적의 해안에 먼저 내리지 않는다.
#[test]
fn a_crossing_that_is_given_up_turns_back_at_sea() {
    let mut world = two_islands(16, 1, 3);
    world.rules.naval.transport_speed = 2; // 상대가 따지는 사이에 내려 버리지 않게
    let mut g = Match::new(world, [ATTACK, None]);
    let landing = |g: &Match| g.opponent(0).general().landing().cloned();
    let crossing = |g: &Match| {
        let landing = landing(g).filter(|l| l.phase == Phase::Crossing)?;
        let mut corps = g
            .of(0, false)
            .filter(|d| d.army == Some(landing.army))
            .peekable();
        corps.peek()?;
        corps
            .all(|d| g.world.is_sea(d.location) && d.path.back() == Some(&landing.shore))
            .then_some(landing.army)
    };
    g.until("all of them make for the shore", 700, |g| {
        crossing(g).is_some()
    });
    let army = crossing(&g).unwrap();
    for d in &mut g.state.divisions {
        if d.army == Some(army) {
            d.strength /= 4;
        }
    }
    for _ in 0..150 {
        g.tick(&[]);
        let mut corps = g.of(0, false).filter(|d| d.army == Some(army));
        assert!(corps.all(|d| d.location.index() % 12 < 8));
    }
    let home = |d: &Division| d.location.index() % 12 < 4;
    assert!(g.of(0, false).all(home));
}

/// 건너는 사이에 거두면, 뒤처져 아직 항구로 걷던 사단은 서지 않고 가던 걸음을 잇는다.
#[test]
fn a_crossing_that_is_given_up_does_not_stop_those_still_walking() {
    let mut world = two_islands(16, 1, 3);
    world.rules.naval.transport_speed = 2;
    world.unit_types[0].speed = 1; // 거두는 틱에 걷던 칸의 가운데에 있게
    let mut g = Match::new(world, [ATTACK, None]);
    let phase = |g: &Match| g.opponent(0).general().landing().map(|l| l.phase);
    g.until("they are at sea", 3000, |g| {
        let sails = |d: &Division| g.world.is_sea(d.location);
        phase(g) == Some(Phase::Crossing) && g.of(0, false).any(sails)
    });
    let army = g.opponent(0).general().landing().unwrap().army;
    let of = |d: &Division| d.army == Some(army);
    let late = g.state.divisions.iter().position(of).unwrap();
    // 하나를 섬 안쪽에 떼어 놓고, 다음 칸에 닿으면 도로 데려다 놓는다.
    let back = |d: &mut Division| (d.location, d.progress, d.path) = (p(0), 0, [].into());
    back(&mut g.state.divisions[late]);
    g.run(20);
    for d in &mut g.state.divisions {
        if d.army == Some(army) {
            d.strength /= 4;
        }
    }
    let mut walked = 0;
    for _ in 0..200 {
        if phase(&g) != Some(Phase::Crossing) {
            break;
        }
        if g.state.divisions[late].location != p(0) {
            back(&mut g.state.divisions[late]);
        }
        walked = g.state.divisions[late].progress;
        g.tick(&[]);
    }
    assert_eq!(phase(&g), Some(Phase::Returning));
    let d = &g.state.divisions[late];
    assert!(walked > 0 && d.progress > walked, "{walked}, {d:?}");
}

// ---- 군함과 함께 건너기

/// 군함과 함께 떠나는 순간까지 둔 판과, 그 군단.
fn set_out(ships: usize, theirs: usize) -> (Match, Landing) {
    let mut world = two_islands(16, theirs, ships);
    world.unit_types[1].raise_cost = 1_000_000 * sim::PRODUCT;
    let mut g = Match::new(world, [ATTACK, None]);
    let phase = |g: &Match| g.opponent(0).general().landing().map(|l| l.phase);
    g.until("they set out", 700, |g| phase(g) == Some(Phase::Crossing));
    let landing = g.opponent(0).general().landing().unwrap().clone();
    (g, landing)
}

/// 내릴 곳의 앞바다에 둘을 세우고도 군함이 남으면, 나머지는 떠나는 항구에서 군단과 함께 건넌다. 사단이 뜬 바다마다 군함이 있다.
#[test]
fn ships_to_spare_cross_with_the_corps() {
    let (mut g, landing) = set_out(5, 0);
    assert!(landing.escorted);
    let [escort] = g.opponent(0).staff().escorts() else {
        panic!("호위가 하나가 아니다");
    };
    assert_eq!((escort.ships.len(), escort.to), (2, landing.shore));
    let ahead = g.of(0, true).filter(|d| d.location == landing.waters);
    assert_eq!(ahead.count(), tuning::ESCORT);
    let mut afloat = 0;
    while g.state.controller(landing.shore) != Some(side(0)) {
        g.tick(&[]);
        assert!(g.state.tick < 1000, "내리지 못한다");
        for d in g.of(0, false).filter(|d| g.world.is_sea(d.location)) {
            let mut ships = g.of(0, true);
            assert!(ships.any(|s| s.location == d.location), "{d:?}");
            afloat += 1;
        }
    }
    assert!(afloat > 0);
    g.until("the island is taken", 1500, |g| {
        g.state.controller(p(22)) == Some(side(0))
    });
}

/// 군함이 넉넉하지 않으면 전처럼 앞바다에만 세우고 건넌다.
#[test]
fn a_landing_with_few_ships_goes_as_before() {
    let (g, landing) = set_out(3, 0);
    assert!(!landing.escorted && g.opponent(0).staff().escorts().is_empty());
}

/// 해안에서 싸우는 중에 호위를 잃어도, 해안을 딴 사단은 거기를 비우고 바다로 되돌아 나가지 않는다.
#[test]
fn those_that_won_the_shore_do_not_sail_again() {
    let mut world = two_islands(16, 2, 5);
    world.unit_types[1].raise_cost = 1_000_000 * sim::PRODUCT;
    world.rules.naval.transport_speed = 12; // 다음에 따지기 전에 배를 탈 만큼 빠르다
    let mut g = Match::new(world, [ATTACK, None]);
    let landing = |g: &Match| g.opponent(0).general().landing().cloned();
    let sails = |g: &Match| landing(g).is_some_and(|l| l.phase == Phase::Crossing);
    g.until("they set out", 900, sails);
    let Landing { shore, waters, .. } = landing(&g).unwrap();
    let ships = g.opponent(0).staff().escorts()[0].ships.clone();
    g.until("they are off the shore", 200, |g| {
        g.of(0, false).any(|d| d.location == waters)
    });
    let foes = |g: &mut Match, org| {
        let all = g.state.divisions.iter_mut();
        all.filter(|d| d.faction == side(1)).for_each(|d| {
            d.org = org;
            d.location = if d.retreating { d.location } else { shore };
        });
    };
    for _ in 0..200 {
        foes(&mut g, 1000);
        if g.of(0, false).any(|d| d.location == shore) {
            break;
        }
        g.tick(&[]);
    }
    g.state.divisions.retain(|d| !ships.contains(&d.id));
    while !landing(&g).unwrap().broken {
        foes(&mut g, 1000);
        g.tick(&[]);
    }
    foes(&mut g, 1);
    let there = |g: &Match| g.of(0, false).filter(|d| d.location == shore).count();
    let before = there(&g);
    for _ in 0..12 {
        g.tick(&[]);
        assert!(there(&g) >= before, "{} < {before}", there(&g));
    }
    assert_eq!(g.state.controller(shore), Some(side(0)));
}

/// 떠날 때 걸어오던 사단이 있어도, 해안을 딴 사단은 떠난 항구로 도로 불려 가지 않는다. 물러나는 사단은 집결에서 세지 않으므로 이 장면이
/// 되지 않는다.
#[test]
fn those_that_landed_are_not_called_back_for_the_late() {
    let mut world = chart(&["1AAAAAa~~~~~b2BB", "AAAAAAA~~~~~~BBB", "AAAAAAA~~~~~~BBB"]);
    for i in 0..16 {
        // 첫 사단만 멀리 있다.
        add_division(&mut world, 0, if i == 0 { 33 } else { 6 }, None);
    }
    for _ in 0..5 {
        add_ship(&mut world, 0, 7);
    }
    world.unit_types[1].raise_cost = 1_000_000 * sim::PRODUCT;
    let mut g = Match::new(world, [ATTACK, None]);
    let landing = |g: &Match| g.opponent(0).general().landing().cloned();
    g.until("they set out", 700, |g| {
        landing(g).is_some_and(|l| l.phase == Phase::Crossing)
    });
    let l = landing(&g).unwrap();
    let walks = g
        .of(0, false)
        .any(|d| d.army == Some(l.army) && d.location != l.from && !d.retreating);
    assert!(l.escorted && walks);
    let mut landed = 0;
    for _ in 0..200 {
        g.tick(&[]);
        for d in g.of(0, false).filter(|d| d.location == l.shore) {
            landed += 1;
            assert_ne!(d.path.back(), Some(&l.from), "{}", g.state.tick);
        }
    }
    assert!(landed > 0);
}

/// 지쳐서 물러났던 사단은 되찾은 다음에 뒤따른다. 바로 보내면 바다에 나서자마자 도로 불러들인다.
#[test]
fn one_that_is_worn_out_follows_once_it_has_recovered() {
    let mut world = two_islands(16, 2, 5);
    world.rules.naval.transport_speed = 8;
    world.unit_types[1].raise_cost = 1_000_000 * sim::PRODUCT;
    let mut g = Match::new(world, [ATTACK, None]);
    let landing = |g: &Match| g.opponent(0).general().landing().cloned();
    g.until("a landing is planned", 300, |g| landing(g).is_some());
    let army = landing(&g).unwrap().army;
    let late = g.of(0, false).find(|d| d.army == Some(army)).unwrap().id;
    for _ in 0..300 {
        if landing(&g).is_some_and(|l| l.phase == Phase::Crossing) {
            break;
        }
        let d = g.state.divisions.iter_mut().find(|d| d.id == late).unwrap();
        if d.location == p(3) {
            (d.retreating, d.path, d.org, d.progress) = (true, [p(2)].into(), 0, 0);
        }
        g.tick(&[]);
    }
    let mut trips = 0;
    let mut was_afloat = false;
    for _ in 0..100 {
        g.tick(&[]);
        let d = g.of(0, false).find(|d| d.id == late).unwrap();
        let afloat = g.world.is_sea(d.location);
        trips += usize::from(afloat && !was_afloat);
        was_afloat = afloat;
        let back = d
            .path
            .back()
            .is_some_and(|&to| g.state.controller(to) == Some(side(0)));
        assert!(
            !(afloat && back && d.path.back().unwrap().index() % 12 < 4),
            "{}",
            g.state.tick
        );
    }
    assert_eq!(trips, 1);
    let d = g.of(0, false).find(|d| d.id == late).unwrap();
    assert!(d.location.index() % 12 >= 8, "{:?}", d.location);
}

/// 떠날 때 물러나기는 마쳤지만 아직 지친 사단도 함께 나서지 않는다.
#[test]
fn one_that_is_worn_out_when_they_sail_stays_until_it_has_recovered() {
    let mut world = two_islands(16, 2, 5);
    world.rules.naval.transport_speed = 8;
    world.unit_types[1].raise_cost = 1_000_000 * sim::PRODUCT;
    let mut g = Match::new(world, [ATTACK, None]);
    let landing = |g: &Match| g.opponent(0).general().landing().cloned();
    g.until("a landing is planned", 300, |g| landing(g).is_some());
    let army = landing(&g).unwrap().army;
    let late = g.of(0, false).find(|d| d.army == Some(army)).unwrap().id;
    for _ in 0..300 {
        if landing(&g).is_some_and(|l| l.phase == Phase::Crossing) {
            break;
        }
        let d = g.state.divisions.iter_mut().find(|d| d.id == late).unwrap();
        if d.location == p(3) {
            d.org = 100;
        }
        g.tick(&[]);
    }
    assert!(landing(&g).is_some_and(|l| l.escorted));
    let mut trips = 0;
    let mut was_afloat = false;
    for _ in 0..100 {
        g.tick(&[]);
        let d = g.of(0, false).find(|d| d.id == late).unwrap();
        let afloat = g.world.is_sea(d.location);
        trips += usize::from(afloat && !was_afloat);
        was_afloat = afloat;
    }
    assert_eq!(trips, 1);
}

/// 되찾았을 때 나머지가 이미 해안을 땄어도 뒤따른다.
#[test]
fn one_that_recovers_after_the_landing_follows_too() {
    let (mut g, l) = set_out(5, 2);
    let late = g.of(0, false).find(|d| d.army == Some(l.army)).unwrap().id;
    let phase = |g: &Match| g.opponent(0).general().landing().map(|l| l.phase);
    for _ in 0..200 {
        if phase(&g) == Some(Phase::Ashore) {
            break;
        }
        // 떠난 땅에서 지친 채로 있다.
        put(&mut g, late, 2);
        let d = g.state.divisions.iter_mut().find(|d| d.id == late).unwrap();
        d.org = 100;
        g.tick(&[]);
    }
    assert_eq!(phase(&g), Some(Phase::Ashore));
    let d = g.state.divisions.iter_mut().find(|d| d.id == late).unwrap();
    d.org = 500;
    g.until("it follows", 12, |g| {
        let d = g.of(0, false).find(|d| d.id == late).unwrap();
        d.path.back() == Some(&l.shore)
    });
}

/// 떠날 때 물러나던 사단도 다 물러나면 뒤따라 건넌다.
#[test]
fn one_that_was_driven_back_follows_once_it_stands() {
    let mut world = two_islands(16, 0, 5);
    world.unit_types[1].raise_cost = 1_000_000 * sim::PRODUCT;
    let mut g = Match::new(world, [ATTACK, None]);
    let landing = |g: &Match| g.opponent(0).general().landing().cloned();
    g.until("a landing is planned", 300, |g| landing(g).is_some());
    let army = landing(&g).unwrap().army;
    let late = g.of(0, false).find(|d| d.army == Some(army)).unwrap().id;
    for _ in 0..300 {
        if landing(&g).is_some_and(|l| l.phase == Phase::Crossing) {
            break;
        }
        put(&mut g, late, 13);
        let d = g.state.divisions.iter_mut().find(|d| d.id == late).unwrap();
        (d.retreating, d.path) = (true, [p(12)].into());
        g.tick(&[]);
    }
    let waters = landing(&g).unwrap().waters;
    g.until("it follows", 20, |g| {
        let d = g.of(0, false).find(|d| d.id == late).unwrap();
        d.path.back() == Some(&waters)
    });
}

/// 함께 건너기로 한 군함은 지키던 함대의 것이라도 가까운 적을 쫓으러 가지 않는다.
#[test]
fn a_ship_that_sails_with_the_corps_does_not_chase() {
    let world = || {
        let mut world = chart(&["A1Aa~~~~bBBB", "AAAA~~~~BB2B", "AAAA~~~~BBBB"]);
        for i in 0..16 {
            add_division(&mut world, 0, [1, 2, 13, 14][i % 4], None);
        }
        for _ in 0..3 {
            add_ship(&mut world, 0, 4);
        }
        add_ship(&mut world, 1, 30);
        world.unit_types[1].raise_cost = 1_000_000 * sim::PRODUCT;
        world.rules.vision_range = 4;
        world
    };
    let phase = |g: &Match| g.opponent(0).general().landing().map(|l| l.phase);
    let mut g = Match::new(world(), [ATTACK, None]);
    g.until("they set out", 700, |g| phase(g) == Some(Phase::Crossing));
    let at = g.state.tick;
    // 같은 판에서, 떠나기 바로 앞에 넷째 군함이 생겨 떠나는 바다를 지킨다.
    let mut g = Match::new(world(), [ATTACK, None]);
    g.run(at - 3);
    let last = g.state.divisions.iter().map(|d| d.id.0).max().unwrap();
    let fourth = Division {
        id: DivisionId(last + 1),
        location: p(4),
        path: [].into(),
        ..g.of(0, true).next().unwrap().clone()
    };
    g.state.divisions.push(fourth);
    let mut escorted = 0;
    for _ in 0..12 {
        foe(&mut g, 29, 100);
        g.tick(&[]);
        let staff = g.opponent(0).staff();
        assert!(staff.broken_escorts().is_empty());
        for ship in staff.escorts().iter().flat_map(|e| &e.ships) {
            escorted += 1;
            assert!(staff.fleets().iter().all(|f| !f.ships.contains(ship)));
        }
    }
    assert!(escorted > 0);
}

/// 군함이 와야 떠나는 호위를 거두면, 떠날 항구에 이미 서 있던 사단도 나중에 혼자 떠나지 않는다.
#[test]
fn those_that_wait_for_the_ships_do_not_sail_once_it_is_given_up() {
    let (mut g, landing) = set_out(5, 0);
    let ships = g.opponent(0).staff().escorts()[0].ships.clone();
    let corps = g.state.divisions.iter_mut();
    corps
        .filter(|d| d.army == Some(landing.army))
        .for_each(|d| d.strength /= 4);
    for tick in 0..60 {
        if tick < 12 {
            ships.iter().for_each(|&id| put(&mut g, id, 5));
        }
        g.tick(&[]);
        assert!(
            !g.of(0, false).any(|d| g.world.is_sea(d.location)),
            "{tick}"
        );
    }
    assert!(g.opponent(0).staff().escorts().is_empty());
}

/// 호위하다 크게 다친 배는, 조직력이 남아 있어도 그 배만 빠져 고치러 간다. 고칠 앞바다에 마침 서 있어도 그렇다. 나머지가 이어서 지킨다.
#[test]
fn an_escort_that_is_badly_hurt_goes_to_mend() {
    let (mut g, _) = set_out(5, 0);
    let ships = g.opponent(0).staff().escorts()[0].ships.clone();
    assert!(ships.len() > 1);
    let sails = |g: &Match, ship| {
        let escorts = g.opponent(0).staff().escorts();
        escorts.iter().any(|e| e.ships.contains(&ship))
    };
    // 따진 다음 틱에 빠진다.
    for _ in 0..tuning::JUDGE_EVERY + 2 {
        let mut all = g.state.divisions.iter_mut();
        all.find(|d| d.id == ships[0]).unwrap().strength = 1000;
        g.tick(&[]);
    }
    assert!(!sails(&g, ships[0]));
    assert!(sails(&g, ships[1]));
    // 떨어진 바다에서 다치면, 빠지는 바로 그때 고칠 앞바다(4)로 간다.
    let (mut g, _) = set_out(5, 0);
    let ship = g.opponent(0).staff().escorts()[0].ships[0];
    for _ in 0..tuning::JUDGE_EVERY + 2 {
        put(&mut g, ship, 6);
        let mut all = g.state.divisions.iter_mut();
        all.find(|d| d.id == ship).unwrap().strength = 1000;
        g.tick(&[]);
        if !sails(&g, ship) {
            break;
        }
    }
    g.tick(&[]);
    let d = g.of(0, true).find(|d| d.id == ship).unwrap();
    assert_eq!(d.path.back(), Some(&p(4)));
}

/// 고칠 앞바다가 모두 적 군함에 막혔어도, 크게 다친 배는 호위에서 빠져 기다린다.
#[test]
fn an_escort_that_is_badly_hurt_leaves_though_no_port_is_free() {
    let (mut g, _) = set_out(5, 0);
    let ship = g.opponent(0).staff().escorts()[0].ships[0];
    let last = g.state.divisions.iter().map(|d| d.id.0).max().unwrap();
    let foes = [(1, 4), (2, 16)].map(|(n, at)| Division {
        id: DivisionId(last + n),
        faction: side(1),
        location: p(at),
        path: [].into(),
        ..g.of(0, true).next().unwrap().clone()
    });
    for _ in 0..tuning::JUDGE_EVERY + 2 {
        for foe in &foes {
            g.state.divisions.retain(|d| d.id != foe.id);
            g.state.divisions.push(foe.clone());
        }
        put(&mut g, ship, 5);
        let mut all = g.state.divisions.iter_mut();
        let d = all.find(|d| d.id == ship).unwrap();
        (d.strength, d.org) = (1000, 600);
        g.tick(&[]);
    }
    let escorts = g.opponent(0).staff().escorts();
    assert!(!escorts.iter().any(|e| e.ships.contains(&ship)));
}

/// 바다 한 칸만 건너면 앞바다에 선 군함이 이미 지킨다.
#[test]
fn a_strait_needs_no_escort() {
    let mut world = chart(&["A1Aa~bBBB", "AAAA~BB2B"]);
    for i in 0..16 {
        add_division(&mut world, 0, [1, 2, 10, 11][i % 4], None);
    }
    for _ in 0..5 {
        add_ship(&mut world, 0, 4);
    }
    world.unit_types[1].raise_cost = 1_000_000 * sim::PRODUCT;
    let mut g = Match::new(world, [ATTACK, None]);
    for _ in 0..700 {
        g.tick(&[]);
        if let Some(l) = g.opponent(0).general().landing() {
            assert!(!l.escorted);
            if l.phase == Phase::Crossing {
                return;
            }
        }
    }
    panic!("건너지 않는다");
}

/// 떠날 때 아직 항구에 오지 못한 사단은 뒤따라 건넌다.
#[test]
fn those_that_come_late_follow_the_convoy() {
    let mut world = two_islands(16, 0, 5);
    world.unit_types[1].raise_cost = 1_000_000 * sim::PRODUCT;
    let mut g = Match::new(world, [ATTACK, None]);
    let landing = |g: &Match| g.opponent(0).general().landing().cloned();
    g.until("a landing is planned", 300, |g| landing(g).is_some());
    let army = landing(&g).unwrap().army;
    let late = g.of(0, false).find(|d| d.army == Some(army)).unwrap().id;
    for _ in 0..300 {
        if landing(&g).is_some_and(|l| l.phase == Phase::Crossing) {
            break;
        }
        put(&mut g, late, 0);
        g.tick(&[]);
    }
    let escorts = g.opponent(0).staff().escorts();
    assert!(!escorts[0].troops.contains(&late));
    g.run(3);
    let waters = landing(&g).unwrap().waters;
    let d = g.of(0, false).find(|d| d.id == late).unwrap();
    assert_eq!(d.path.back(), Some(&waters), "{d:?}");
}

/// 떠나자마자 군함이 져서 호위가 깨지면 아무도 바다로 나서지 않고, 군단은 상륙을 거두고 제 일로 돌아간다.
#[test]
fn a_convoy_beaten_before_it_sails_is_called_off() {
    let (mut g, landing) = set_out(5, 0);
    let escorts = g.opponent(0).staff().escorts()[0].ships.clone();
    let retreat = |g: &mut Match| {
        for d in &mut g.state.divisions {
            if escorts.contains(&d.id) {
                (d.retreating, d.org) = (true, 0);
            }
        }
    };
    let port = landing.port;
    let shuns = |g: &Match| {
        let landing = g.opponent(0).general().landing();
        landing.is_none_or(|l| l.phase == Phase::Returning)
    };
    for _ in 0..2 * tuning::JUDGE_EVERY {
        retreat(&mut g);
        g.tick(&[]);
        if shuns(&g) {
            break;
        }
    }
    assert!(shuns(&g));
    g.run(30);
    assert!(g.of(0, false).all(|d| !g.world.is_sea(d.location)));
    // 놓아준 군단은 멈춰 있지 않는다: 다른 상륙이나 국경의 일을 한다. 그 항구는 한동안 고르지 않는다.
    let army = g.opponent(0).staff().observed().0;
    let army = army.iter().find(|a| a.id == landing.army).unwrap();
    assert!(!army.independent(), "{army:?}");
    let again = g.opponent(0).general().landing();
    assert!(again.is_none_or(|l| l.port != port));
}

/// 건너는 사이에 군함을 모두 잃으면 바다에 뜬 사단은 가던 해안에 내리고, 상륙은 이어진다. 멈춘 채로 남지 않는다.
#[test]
fn a_convoy_that_loses_its_ships_at_sea_still_lands_and_spreads() {
    let (mut g, landing) = set_out(5, 0);
    let escorts = g.opponent(0).staff().escorts()[0].ships.clone();
    let of = |d: &Division| d.army == Some(landing.army);
    g.until("all are at sea", 60, |g| {
        g.of(0, false)
            .filter(|d| of(d))
            .all(|d| g.world.is_sea(d.location))
    });
    g.state.divisions.retain(|d| !escorts.contains(&d.id));
    let noticed = |g: &Match| {
        let landing = g.opponent(0).general().landing();
        landing.is_some_and(|l| l.broken || l.phase == Phase::Ashore)
    };
    for _ in 0..2 * tuning::JUDGE_EVERY {
        g.tick(&[]);
        let mut afloat = g.of(0, false).filter(|d| g.world.is_sea(d.location));
        let onwards = [Some(&landing.shore), Some(&landing.waters)];
        assert!(afloat.all(|d| onwards.contains(&d.path.back())));
    }
    assert!(noticed(&g));
    g.until("the port is taken", 200, |g| {
        g.state.controller(landing.port) == Some(side(0))
    });
    g.until("the island is taken", 1500, |g| {
        g.state.controller(p(22)) == Some(side(0))
    });
}

/// 군함과 함께 건너다 힘이 떨어져 거두면 사단도 군함도 돌아온다. 사단은 직접 받은 명령으로 건너고 있어 군단의 집결만으로는 돌아서지 않는다.
#[test]
fn a_convoy_that_is_given_up_turns_back() {
    let mut world = two_islands(16, 1, 5);
    world.unit_types[1].raise_cost = 1_000_000 * sim::PRODUCT;
    world.rules.naval.transport_speed = 2;
    let mut g = Match::new(world, [ATTACK, None]);
    let landing = |g: &Match| g.opponent(0).general().landing().cloned();
    g.until("they are at sea", 900, |g| {
        landing(g).is_some_and(|l| l.phase == Phase::Crossing && l.escorted)
            && g.of(0, false).any(|d| g.world.is_sea(d.location))
    });
    let army = landing(&g).unwrap().army;
    for d in &mut g.state.divisions {
        if d.army == Some(army) {
            d.strength /= 4;
        }
    }
    for _ in 0..200 {
        g.tick(&[]);
        assert!(g.of(0, false).all(|d| d.location.index() % 12 < 8));
    }
    assert!(g.of(0, false).all(|d| d.location.index() % 12 < 4));
    assert!(g.opponent(0).staff().escorts().is_empty());
}

/// 상륙하러 나선 군단은 땅의 공세에 불려 가지 않는다.
#[test]
fn a_landing_corps_is_not_called_to_a_land_offensive() {
    let mut world = chart(&["1Aa~~~~bBB", "AAA~~~~BBB", "AAAAABBB2B"]);
    for i in 0..24 {
        add_division(&mut world, 0, [1, 2, 11, 21][i % 4], None);
    }
    for _ in 0..3 {
        add_ship(&mut world, 0, 3);
    }
    let mut g = Match::new(world, [ATTACK, None]);
    let mut both = 0;
    for _ in 0..500 {
        g.tick(&[]);
        let general = g.opponent(0).general();
        if let (Some(landing), Some(offensive)) = (general.landing(), general.offensive()) {
            both += 1;
            let called = offensive.corps.iter().any(|c| c.0 == landing.army);
            assert!(!called, "{}", g.state.tick);
        }
    }
    assert!(both > 0, "함께 벌인 적이 없다");
}

/// 떠날 항구에서 먼 국경에 선 군단은 때맞춰 모이지 못하므로 상륙에 부르지 않는다.
#[test]
fn a_corps_far_from_the_port_is_not_sent_to_land() {
    for (inland, goes) in [(3, true), (18, false)] {
        let row = format!("2b~~~a{}B2", "A".repeat(inland));
        let mut world = chart(&[&row]);
        world.unit_types[0].raise_cost = 1_000_000 * sim::PRODUCT;
        world.unit_types[1].raise_cost = 1_000_000 * sim::PRODUCT;
        for _ in 0..24 {
            add_division(&mut world, 0, 5 + inland, None);
        }
        for _ in 0..24 {
            add_division(&mut world, 1, 6 + inland, None);
        }
        for _ in 0..3 {
            add_ship(&mut world, 0, 4);
        }
        let mut g = Match::new(world, [ATTACK, None]);
        let mut planned = false;
        for _ in 0..200 {
            g.tick(&[]);
            planned |= g.opponent(0).general().landing().is_some();
        }
        assert_eq!(planned, goes, "{inland}");
    }
}

/// 상륙하는 동안 적 군함이 우리만큼 나타나도, 앞바다에 이미 선 배는 사단을 두고 떠나지 않는다.
#[test]
fn escorts_stay_with_the_divisions_that_cross() {
    let mut world = two_islands(16, 0, 3);
    // 지킬 항구가 둘이라, 떠날 배가 갈 자리가 있다.
    for port in [3, 15] {
        (world.provinces[port].hub, world.provinces[port].factory) = (2, 5);
    }
    for _ in 0..3 {
        add_ship(&mut world, 1, 18);
    }
    let mut g = Match::new(world, [ATTACK, None]);
    // 적의 배는 아직 바다에 없다.
    let (away, here): (Vec<_>, Vec<_>) = core::mem::take(&mut g.state.divisions)
        .into_iter()
        .partition(|d| d.faction == side(1) && d.unit_type == SHIP);
    g.state.divisions = here;
    g.until("they cross", 600, |g| {
        let landing = g.opponent(0).general().landing();
        landing.is_some_and(|l| l.phase == Phase::Crossing)
    });
    let waters = g.opponent(0).general().landing().unwrap().waters;
    let escorts = |g: &Match| g.of(0, true).filter(|d| d.location == waters).count();
    let before = escorts(&g);
    assert!(before >= tuning::ESCORT, "{before}");
    for mut ship in away {
        ship.location = waters;
        g.state.divisions.push(ship);
    }
    for _ in 0..2 * tuning::JUDGE_EVERY {
        g.tick(&[]);
        for d in &mut g.state.divisions {
            if d.unit_type == SHIP {
                (d.org, d.strength) = (600, 4000); // 싸움은 보지 않는다
            }
        }
        let landing = g.opponent(0).general().landing();
        assert!(landing.is_some_and(|l| l.phase == Phase::Crossing));
        assert_eq!(escorts(&g), before);
    }
}

/// 우클릭은 가장 빠른 길로 간다. 그 길에 적 군함이 보이면, 돌아갈 길이 비어 있어도 사단을 옮기지 않는다.
#[test]
fn troops_do_not_go_by_a_strait_that_is_watched() {
    for watched in [false, true] {
        // 가운데 줄의 해협이 가장 짧고, 아랫줄로 돌아가는 길도 세 칸 안이다.
        let mut world = chart(&["AAA~AAAB", "AA1~1AAB", "AAA~AAAB", "BBB~B22B"]);
        for _ in 0..12 {
            add_division(&mut world, 0, 9, None);
        }
        add_division(&mut world, 1, 31, None);
        world.unit_types[1].raise_cost = 1_000_000 * sim::PRODUCT;
        if watched {
            for sea in [3, 11] {
                add_ship(&mut world, 1, sea);
            }
        }
        let mut g = Match::sharing(world, [DEFEND, None]);
        let mut crossed = false;
        for _ in 0..200 {
            for d in &mut g.state.divisions {
                if d.unit_type == SHIP {
                    d.org = 600;
                }
            }
            g.tick(&[]);
            crossed |= g.of(0, false).any(|d| d.location.index() % 8 > 3);
            let struck = g.of(0, false).any(|d| [p(3), p(11)].contains(&d.location));
            assert!(!(watched && struck));
        }
        assert!(watched || crossed);
    }
}

/// 해협 건너의 비어 있는 제 땅으로 사단을 나누는 장면. 왼쪽이 0~2열, 오른쪽이 `2 + sea`열부터다.
fn divided(sea: usize) -> (World, usize) {
    let sea = "~".repeat(sea);
    let far = format!("A{sea}AB");
    let rows = [far.clone(), format!("1{sea}1B"), far, format!("B{sea}A2")];
    let rows: Vec<_> = rows.iter().map(String::as_str).collect();
    let mut world = chart(&rows);
    world.unit_types[1].raise_cost = 1_000_000 * sim::PRODUCT;
    (world, rows[0].len())
}

/// 건너는 사이에 갈 해안을 빼앗기면 적의 해안을 치지 않고 돌아온다.
#[test]
fn a_division_does_not_storm_a_shore_that_was_lost_meanwhile() {
    let (mut world, width) = divided(3);
    for _ in 0..12 {
        add_division(&mut world, 0, width, None);
    }
    add_division(&mut world, 1, 4 * width - 1, None);
    let mut g = Match::sharing(world, [DEFEND, None]);
    let at_sea = |g: &Match| {
        g.of(0, false)
            .filter(|d| g.world.is_sea(d.location))
            .count()
    };
    g.until("they are at sea", 100, |g| at_sea(g) > 0);
    for row in 0..4 {
        g.state.provinces[row * width + width - 2].controller = Some(side(1));
    }
    for _ in 0..100 {
        g.tick(&[]);
        let over = |d: &Division| d.location.index() % width >= width - 2;
        assert!(!g.of(0, false).any(over), "{}", g.state.tick);
    }
    assert_eq!(at_sea(&g), 0);
}

/// 앞바다에 적의 사단이 보이는 땅에서는 건너보내지 않는다. 전선이 그 해안으로 부르고 있다.
#[test]
fn a_threatened_land_sends_nobody_over_the_sea() {
    let crossed = |threatened: bool| {
        let (mut world, width) = divided(1);
        for _ in 0..12 {
            add_division(&mut world, 0, width, None);
        }
        add_division(&mut world, 1, 4 * width - 1, None);
        let mut g = Match::sharing(world, [DEFEND, None]);
        let foe = g.of(1, false).next().unwrap().id;
        if threatened {
            put(&mut g, foe, 1);
        }
        let mut crossed = false;
        for _ in 0..60 {
            g.tick(&[]);
            crossed |= g.of(0, false).any(|d| g.world.is_sea(d.location));
        }
        crossed
    };
    assert!(crossed(false));
    assert!(!crossed(true));
}

/// 군단의 자리가 모두 찼으면, 건너가서 들 군단이 없는 땅으로는 보내지 않는다.
#[test]
fn nobody_crosses_to_a_land_without_a_corps_to_join() {
    let (mut world, width) = divided(1);
    for corps in 0..9 {
        let army = add_army(&mut world, 0, &format!("{corps}"));
        for _ in 0..4 {
            add_division(&mut world, 0, width, Some(army));
        }
    }
    add_division(&mut world, 1, 4 * width - 1, None);
    let mut g = Match::sharing(world, [DEFEND, None]);
    for _ in 0..100 {
        g.tick(&[]);
        assert!(g.of(0, false).all(|d| d.location.index() % width == 0));
    }
}

/// 상륙하러 모이는 군단은 곧 떠난다. 그것을 남는 사단으로 세어 나머지를 모두 다른 땅으로 보내지 않는다.
#[test]
fn a_corps_about_to_land_is_not_counted_as_staying() {
    let mut world = chart(&[
        "A1Aa~~~~bBBB",
        "AAAA~~~~BB2B",
        "~~~~~~~~~~~~",
        "aAAAAAAB....",
        "BBBBBBBB....",
    ]);
    for i in 0..16 {
        add_division(&mut world, 0, [1, 2, 13, 14][i % 4], None);
    }
    for _ in 0..32 {
        add_division(&mut world, 0, 37, None);
    }
    for at in 43..56 {
        add_division(&mut world, 1, at, None);
    }
    for _ in 0..3 {
        add_ship(&mut world, 0, 4);
    }
    world.unit_types[0].raise_cost = 1_000_000 * sim::PRODUCT;
    let mut g = Match::sharing(world, [ATTACK, None]);
    let gathering = |g: &Match| {
        let landing = g.opponent(0).general().landing()?;
        (landing.phase == Phase::Gathering).then_some(landing.army)
    };
    g.until("a corps gathers", 600, |g| gathering(g).is_some());
    let army = gathering(&g).unwrap();
    // 작은 땅의 군이 없어진다.
    g.state
        .divisions
        .retain(|d| d.faction == side(1) || d.location.index() < 36);
    let staying = |g: &Match| {
        let home = |d: &&Division| d.location.index() < 24 && d.location.index() % 12 < 4;
        g.of(0, false)
            .filter(home)
            .filter(|d| d.army != Some(army))
            .count()
    };
    let before = staying(&g);
    let mut least = before;
    for _ in 0..40 {
        g.tick(&[]);
        least = least.min(staying(&g));
    }
    // 떠날 군단을 남는 것으로 세면 하나도 남지 않는다. 여기 필요한 것은 항구를 지킬 하나다.
    assert!((1..before).contains(&least), "{before} -> {least}");
}

/// 받을 땅의 군단이 싸우러 나서도 그 땅이 빈 것으로 보고 더 보내지 않는다. 적의 칸을 치고 있는 사단도 거기 군이다.
#[test]
fn a_land_whose_corps_attacks_is_not_filled_again() {
    for (all, stay) in [(12, 8), (16, 12)] {
        let width = 7;
        let mut world = chart(&["AAA~ABB", "AA1~1BB", "AAA~AB2", "~~~B~~~"]);
        world.unit_types[1].raise_cost = 1_000_000 * sim::PRODUCT;
        // 왼쪽에서 지킬 것은 항구 하나다. 나머지는 국경이 있는 오른쪽으로 간다.
        let port = &mut world.provinces[width + 2];
        (port.factory, port.hub) = (6, 2);
        for _ in 0..all {
            add_division(&mut world, 0, width, None);
        }
        add_division(&mut world, 1, 3 * width - 1, None);
        let mut g = Match::sharing(world, [ATTACK, None]);
        let mut least = all;
        for _ in 0..300 {
            g.tick(&[]);
            let left = |d: &&Division| d.location.index() % width < 3;
            least = least.min(g.of(0, false).filter(left).count());
        }
        assert!((stay..all).contains(&least), "{all} -> {least}");
    }
}

/// 땅에서 치러 나가는 군단도 곧 떠난다. 그것을 남는 사단으로 세어 지키던 나머지를 모두 건너보내지 않는다.
#[test]
fn a_corps_on_the_attack_is_not_counted_as_staying() {
    let rows = [
        "BBAAA~AAB",
        "2BAA1~1AB",
        "BBAAA~AAB",
        "BBAAA~AAB",
        "BBAAA~AAB",
    ];
    let width = rows[0].len();
    let mut world = chart(&rows);
    world.unit_types[0].raise_cost = 1_000_000 * sim::PRODUCT;
    world.unit_types[1].raise_cost = 1_000_000 * sim::PRODUCT;
    for _ in 0..16 {
        add_division(&mut world, 0, width + 3, None);
        add_division(&mut world, 0, width + 7, None);
    }
    add_division(&mut world, 1, width, None);
    let mut g = Match::sharing(world, [ATTACK, None]);
    let over = |d: &Division| d.location.index() % width > 5;
    let armies = |g: &Match| {
        let offensive = g.opponent(0).general().offensive();
        offensive.map_or(Vec::new(), |o| {
            o.corps.iter().map(|c| c.0).collect::<Vec<_>>()
        })
    };
    let from_here = |g: &Match| {
        let armies = armies(g);
        let mut theirs = g
            .of(0, false)
            .filter(|d| d.army.is_some_and(|a| armies.contains(&a)));
        !armies.is_empty() && !theirs.any(over)
    };
    g.until("a corps attacks", 600, from_here);
    let attack = armies(&g);
    // 건너편의 군이 없어진다.
    g.state
        .divisions
        .retain(|d| d.faction == side(1) || !over(d));
    let staying = |g: &Match| {
        let here = g
            .of(0, false)
            .filter(|d| !over(d) && !g.world.is_sea(d.location));
        here.filter(|d| d.army.is_none_or(|a| !attack.contains(&a)))
            .count()
    };
    let before = staying(&g);
    let mut least = before;
    for _ in 0..80 {
        g.tick(&[]);
        least = least.min(staying(&g));
    }
    assert!((5..before).contains(&least), "{before} -> {least}");
}

/// 바다 건너로 떠난 사단은 아직 여기 있어도 남는 군이 아니다. 그것을 믿고 나머지로 상륙하면 땅이 빈다.
#[test]
fn a_landing_does_not_count_on_divisions_that_are_crossing() {
    // 왼쪽 위가 본토, 아래가 국경이 있는 다른 땅, 오른쪽이 상륙할 섬이다.
    let mut world = chart(&[
        "A1Aa~~~~bBBB",
        "AAAA~~~~BB2B",
        "~~~~~~~~~~~~",
        "aAAAAAAB....",
        "BBBBBBBB....",
    ]);
    for i in 0..16 {
        add_division(&mut world, 0, [1, 2, 13, 14][i % 4], None);
    }
    for _ in 0..32 {
        add_division(&mut world, 0, 37, None);
    }
    for at in 43..56 {
        add_division(&mut world, 1, at, None);
    }
    for _ in 0..3 {
        add_ship(&mut world, 0, 4);
    }
    world.unit_types[0].raise_cost = 1_000_000 * sim::PRODUCT;
    let lands = |g: &Match| g.opponent(0).general().landing().map(|l| l.army);
    let mut g = Match::sharing(world.clone(), [ATTACK, None]);
    g.until("a landing", 600, |g| lands(g).is_some());
    let first = g.state.tick;
    // 상륙할 군단을 고르기 바로 앞에 아래 땅의 군이 없어져, 나누는 것이 먼저다. 같은 때와 한 번, 두 번 앞이다.
    for before in [3, 9, 15] {
        let mut g = Match::sharing(world.clone(), [ATTACK, None]);
        g.run(first - before);
        let ours = |d: &Division| d.faction == side(1) || d.location.index() < 36;
        g.state.divisions.retain(ours);
        let mut crossed = false;
        for _ in 0..60 {
            g.tick(&[]);
            let to = |d: &Division| d.path.back().copied().unwrap_or(d.location);
            let crossing = |d: &Division| to(d).index() >= 36 && d.location.index() < 36;
            let crossing = g.of(0, false).any(crossing);
            crossed |= crossing;
            let landing = lands(&g).is_some();
            assert!(!(crossing && landing), "{before}: tick {}", g.state.tick);
        }
        assert!(crossed);
    }
}

/// 군단 하나가 통째로 건너가고 있으면, 남은 군단까지 상륙에 보내지 않는다.
#[test]
fn a_land_whose_other_corps_is_crossing_does_not_send_its_last() {
    let mut world = chart(&[
        "A1Aa~~~~bBBB",
        "AAAA~~~~BB2B",
        "~~~~~~~~~~~~",
        "AaAB........",
    ]);
    for i in 0..16 {
        add_division(&mut world, 0, [1, 2, 13, 14][i % 4], None);
    }
    for _ in 0..32 {
        add_division(&mut world, 0, 37, None);
    }
    add_division(&mut world, 1, 39, None);
    for _ in 0..3 {
        add_ship(&mut world, 0, 4);
    }
    world.unit_types[0].raise_cost = 1_000_000 * sim::PRODUCT;
    let lands = |g: &Match| g.opponent(0).general().landing().map(|l| l.army);
    let mut g = Match::sharing(world.clone(), [ATTACK, None]);
    g.until("a landing", 600, |g| lands(g).is_some());
    let (first, army) = (g.state.tick, lands(&g));
    let mut g = Match::sharing(world, [ATTACK, None]);
    g.run(first - 1);
    // 아래 땅의 군을 열둘로 줄인다. 건너가는 군단을 더하면 두 땅이 고르게 되어, 더 나눌 것이 없다.
    let mut below = 0;
    g.state.divisions.retain(|d| {
        let here = d.faction == side(0) && d.location.index() >= 36;
        below += usize::from(here);
        !here || below <= 12
    });
    for d in &mut g.state.divisions {
        if d.faction == side(0) && d.location.index() < 36 && d.army != army && d.unit_type != SHIP
        {
            (d.location, d.progress) = (p(12), 0);
            d.path = [p(24), p(36)].into();
        }
    }
    g.tick(&[]);
    assert_eq!(lands(&g), None);
}

/// 군단이 통째로 적의 칸에 들어가 있어도 떠나온 땅의 군이다.
#[test]
fn a_corps_wholly_in_hostile_land_still_holds_its_own() {
    let rows = ["AA1~1AB", "AAA~AAB", "AAA~AAB", "~~~B~~~"];
    let width = rows[0].len();
    let mut world = chart(&rows);
    world.unit_types[1].raise_cost = 1_000_000 * sim::PRODUCT;
    let port = &mut world.provinces[2];
    (port.factory, port.hub) = (6, 2);
    for _ in 0..3 {
        add_division(&mut world, 0, 1, None);
    }
    for _ in 0..9 {
        add_division(&mut world, 0, width + 5, None);
    }
    for _ in 0..12 {
        add_division(&mut world, 1, width + 6, None);
    }
    let mut g = Match::sharing(world, [ATTACK, None]);
    // 바로 다음 틱에 따진다.
    g.run(17);
    let left = |g: &Match| {
        let to = |d: &Division| d.path.back().copied().unwrap_or(d.location);
        let here = |d: &&Division| to(d).index() % width < 3;
        g.of(0, false).filter(here).count()
    };
    let before = left(&g);
    // 오른쪽의 군단이 모두 적의 칸에서 싸운다.
    for d in &mut g.state.divisions {
        if d.faction == side(0) && d.location.index() % width > 3 {
            let (from, tick) = (p(width + 5), g.state.tick);
            (d.location, d.entry) = (p(width + 6), Some(Entry { from, tick }));
            d.role = Some(Role::Front);
            d.path.clear();
            d.progress = 0;
        }
    }
    g.run(4);
    assert_eq!(left(&g), before);
}

/// 지킬 것이 없는 땅에서도 항구가 있으면 하나는 남는다.
#[test]
fn a_land_with_a_port_is_never_left_empty() {
    let rows = ["AA1~1AB", "AA1~AAB", "AAA~AAB"];
    let width = rows[0].len();
    let mut world = chart(&rows);
    world.unit_types[1].raise_cost = 1_000_000 * sim::PRODUCT;
    // 항구가 둘이고 작아서, 따로 지킬 만큼 값지지 않다.
    for port in [2, 9] {
        let port = &mut world.provinces[port];
        (port.factory, port.hub) = (0, 1);
    }
    for _ in 0..3 {
        add_division(&mut world, 0, 1, None);
    }
    let mut g = Match::sharing(world, [ATTACK, None]);
    g.run(400);
    let left = g.of(0, false).filter(|d| d.location.index() % width < 3);
    assert_eq!(left.count(), 1);
}

/// 자리에 세운 군함은 그 바다를 지킨다: 내 해안에 다가온 적의 사단에게 나섰다가 돌아온다. 그동안 다른 자리로 뽑히지 않는다.
#[test]
fn a_ship_on_its_station_meets_a_landing_and_comes_back() {
    let mut world = chart(&["A~~~~~B", "1~~~~~2"]);
    add_division(&mut world, 0, 0, None);
    add_division(&mut world, 1, 6, None);
    add_ship(&mut world, 0, 1);
    world.rules.vision_range = 2;
    world.unit_types[1].raise_cost = 1_000_000 * sim::PRODUCT;
    let mut g = Match::new(world, [DEFEND, None]);
    g.run(40);
    let at = |g: &Match| g.of(0, true).next().unwrap().location;
    assert_eq!(at(&g), p(8));
    let foe = g.of(1, false).next().unwrap().id;
    put(&mut g, foe, 2);
    g.until("it goes there", 20, |g| at(g) == p(2));
    for _ in 0..20 {
        g.tick(&[]);
        let watch = g.opponent(0).staff().fleets()[0].watch.as_ref().unwrap();
        assert_eq!((at(&g), watch.out.map(|out| out.at)), (p(2), Some(p(2))));
    }
    assert!(g.of(1, false).next().unwrap().org < 100);
    put(&mut g, foe, 6);
    g.until("it is back", 60, |g| at(g) == p(8));
    g.run(40);
    assert_eq!(at(&g), p(8));
}

/// 자리를 지키던 배가 다치면 고칠 때까지 함대에서 뺀다. 지키기는 더 지쳐야 쉬게 하므로, 두면 다친 채로 나선다.
#[test]
fn a_damaged_ship_leaves_the_watch() {
    let mut world = chart(&["A~~~~~B", "1~~~~~2"]);
    add_division(&mut world, 0, 0, None);
    add_division(&mut world, 1, 6, None);
    add_ship(&mut world, 0, 1);
    world.rules.vision_range = 2;
    world.unit_types[1].raise_cost = 1_000_000 * sim::PRODUCT;
    let mut g = Match::new(world, [DEFEND, None]);
    g.run(40);
    let ship = g.of(0, true).next().unwrap().id;
    let watches = |g: &Match| {
        let mut fleets = g.opponent(0).staff().fleets().iter();
        fleets.any(|f| f.watch.is_some() && f.ships.contains(&ship))
    };
    assert!(watches(&g));
    let hurt = g.state.divisions.iter_mut().find(|d| d.id == ship);
    hurt.unwrap().org = 160;
    // 상대는 몇 틱에 한 번 따진다.
    g.until("it is out of the fleet", 12, |g| !watches(g));
    let foe = g.of(1, false).next().unwrap().id;
    put(&mut g, foe, 2);
    for tick in 0..20 {
        g.tick(&[]);
        let at = g.of(0, true).next().unwrap().location;
        assert_eq!((watches(&g), at), (false, p(8)), "{tick}");
    }
    g.until("it is mended and watches again", 400, watches);
}

/// 적 때문에 여럿을 세운 자리에서 함대가 나서 있으면, 적이 그 자리를 떠났어도 도중에 쪼개지 않는다.
#[test]
fn a_fleet_that_is_out_is_not_split() {
    let mut world = chart(&["A~~~~~B", "1~~~~~2"]);
    add_division(&mut world, 0, 0, None);
    add_division(&mut world, 1, 6, None);
    for _ in 0..3 {
        add_ship(&mut world, 0, 1);
    }
    for _ in 0..2 {
        add_ship(&mut world, 1, 8);
    }
    world.rules.vision_range = 2;
    world.unit_types[1].raise_cost = 1_000_000 * sim::PRODUCT;
    let mut g = Match::new(world, [DEFEND, None]);
    let foes: Vec<_> = g.of(1, true).map(|d| d.id).collect();
    let fleet = |g: &Match| {
        let fleets = g.opponent(0).staff().fleets().iter();
        fleets.map(|f| f.ships.len()).max().unwrap_or(0)
    };
    g.until("three go together", 40, |g| fleet(g) == 3);
    for foe in foes {
        put(&mut g, foe, 12);
    }
    let troop = g.of(1, false).next().unwrap().id;
    put(&mut g, troop, 2);
    let is_out = |g: &Match| {
        let mut fleets = g.opponent(0).staff().fleets().iter();
        fleets.any(|f| f.watch.as_ref().is_some_and(|w| w.out.is_some()))
    };
    g.until("it goes out", 60, is_out);
    assert_eq!(fleet(&g), 3, "split before it went");
    for _ in 0..20 {
        g.tick(&[]);
        assert_eq!((is_out(&g), fleet(&g)), (true, 3));
    }
}

/// 같은 자리를 지키던 함대의 배가 물러나는 동안 대신 선 배도, 나서 있으면 그대로 둔다.
#[test]
fn a_ship_that_stands_in_is_left_to_its_work() {
    let mut world = chart(&["A~~~~~B", "1~~~~~2"]);
    add_division(&mut world, 0, 0, None);
    add_division(&mut world, 1, 6, None);
    for _ in 0..2 {
        add_ship(&mut world, 0, 1);
    }
    world.rules.vision_range = 2;
    world.unit_types[1].raise_cost = 1_000_000 * sim::PRODUCT;
    let mut g = Match::new(world, [DEFEND, None]);
    g.run(40);
    let first = g.opponent(0).staff().fleets()[0].ships[0];
    let beaten = |g: &mut Match| {
        let mut ships = g.state.divisions.iter_mut();
        ships.find(|d| d.id == first).unwrap().retreating = true;
    };
    for _ in 0..12 {
        beaten(&mut g);
        g.tick(&[]);
    }
    let troop = g.of(1, false).next().unwrap().id;
    put(&mut g, troop, 2);
    let out = |g: &Match| {
        let mut fleets = g.opponent(0).staff().fleets().iter();
        fleets.any(|f| f.watch.as_ref().is_some_and(|w| w.out.is_some()))
    };
    let mut ticks = 0;
    for tick in 0..30 {
        if tick < 20 {
            beaten(&mut g); // 그 뒤로는 다시 쓸 수 있다
        }
        g.tick(&[]);
        assert!(ticks == 0 || out(&g), "{ticks}");
        ticks += usize::from(out(&g));
    }
    assert!(ticks > 20, "{ticks}");
}

/// 자리의 함대에 속해도 멀리 나서 있는 배는 그 자리의 적과 견줄 때 세지 않는다. 세면 남은 배가 저보다 센 적에게 간다. 수로 견줄 때도
/// (온전한 한 척이 남음), 힘으로 견줄 때도(다친 세 척이 남음) 그렇다.
#[test]
fn a_ship_that_is_out_does_not_count_at_its_station() {
    for (spares, org, theirs) in [(1, 600, 1), (3, 290, 2)] {
        let mut world = chart(&["A~~~~~B", "1~~~~~2"]);
        add_division(&mut world, 0, 0, None);
        add_division(&mut world, 1, 6, None);
        for _ in 0..=spares {
            add_ship(&mut world, 0, 1);
        }
        for _ in 0..theirs {
            add_ship(&mut world, 1, 12);
        }
        world.rules.vision_range = 2;
        world.unit_types[1].raise_cost = 1_000_000 * sim::PRODUCT;
        let mut g = Match::new(world, [DEFEND, None]);
        g.run(40);
        let fleets = g.opponent(0).staff().fleets();
        let posted = fleets.iter().find(|f| f.watch.is_some()).unwrap().ships[0];
        let spare: Vec<_> = g
            .of(0, true)
            .map(|d| d.id)
            .filter(|&id| id != posted)
            .collect();
        let troop = g.of(1, false).next().unwrap().id;
        let foes: Vec<_> = g.of(1, true).map(|d| d.id).collect();
        put(&mut g, troop, 3);
        g.until("it goes out", 20, |g| {
            g.of(0, true).any(|d| d.id == posted && d.location == p(3))
        });
        for &id in &spare {
            put(&mut g, id, 1);
        }
        for &foe in &foes {
            put(&mut g, foe, 8);
        }
        let bound = |d: &sim::Division| d.path.back().copied().unwrap_or(d.location);
        let mut ticks = 0;
        // 나서 있던 배가 돌아오기 시작하면 함께 갈 만하다.
        while ticks < 30 && g.of(0, true).any(|d| d.id == posted && bound(d) != p(8)) {
            for d in g.of(0, true).filter(|d| d.id != posted) {
                assert_ne!(bound(d), p(8), "{spares} {ticks}");
            }
            // 항구의 앞바다라 그대로 두면 회복한다.
            let hurt = g.state.divisions.iter_mut();
            for d in hurt.filter(|d| spare.contains(&d.id)) {
                d.org = org;
            }
            g.tick(&[]);
            ticks += 1;
        }
        assert!(ticks > tuning::JUDGE_EVERY, "{spares} {ticks}");
    }
}

// ---- 쫓기

/// 폭 12의 바다. 항구는 왼쪽 아래(12)와 오른쪽 아래(23)이고, 우리 배는 앞바다(13)에 선다. 시야는 네 칸이다.
fn open_sea(ships: usize) -> Match {
    let mut world = chart(&["A~~~~~~~~~~B", "1~~~~~~~~~~2"]);
    add_division(&mut world, 0, 0, None);
    add_division(&mut world, 1, 11, None);
    for _ in 0..ships {
        add_ship(&mut world, 0, 1);
    }
    add_ship(&mut world, 1, 22);
    world.rules.vision_range = 4;
    world.unit_types[1].raise_cost = 1_000_000 * sim::PRODUCT;
    let mut g = Match::new(world, [DEFEND, None]);
    g.run(40);
    assert!(g.of(0, true).any(|d| d.location == p(13)));
    g
}

fn chases(g: &Match) -> usize {
    g.opponent(0).staff().chases().len()
}

/// 적의 배를 거기 두고 힘을 정한다.
fn foe(g: &mut Match, at: usize, org: i32) -> DivisionId {
    let id = g.of(1, true).next().unwrap().id;
    put(g, id, at);
    g.state
        .divisions
        .iter_mut()
        .find(|d| d.id == id)
        .unwrap()
        .org = org;
    id
}

/// 다친 배는 적 군함이 보이는 바다에 있거나 그 너머에 있는 앞바다로 고치러 가지 않는다. 다른 항구가 있으면 거기로 가고, 없으면
/// 기다리되 바로 옆에 적이 있으면 비킨다. 적이 떠나면 다시 고치러 가되, 이미 다른 항구로
/// 가고 있었으면 바꾸지 않는다.
#[test]
fn a_hurt_ship_does_not_go_to_mend_where_an_enemy_lies() {
    // 항구 0의 앞바다는 1 하나, 항구 6의 앞바다는 5와 7과 18이다.
    for (row, at, foe_at, org, to) in [
        ("1~~~~~a~~~~2", 3, 22, 1000, 1),
        ("1~~~~~a~~~~2", 3, 1, 1000, 5),
        ("1~~~~~~~~~~2", 3, 1, 1000, 3),
        // 앞바다 1은 비어 있지만, 배가 선 3에서 가려면 적이 선 2를 지난다.
        ("1~~~~~a~~~~2", 3, 2, 1000, 5),
        ("1~~~~~~~~~~2", 3, 2, 1000, 4),
        // 옆 바다의 적이 우리보다 약하면 비키지 않는다.
        ("1~~~~~~~~~~2", 3, 2, 50, 3),
        // 고치던 앞바다에 적이 왔다.
        ("1~~~~~~~~~~2", 1, 1, 1000, 3),
    ] {
        let mut world = chart(&[row, "A~~~~~~~~~~~"]);
        add_division(&mut world, 0, 0, None);
        add_division(&mut world, 1, 11, None);
        add_ship(&mut world, 0, 1);
        add_ship(&mut world, 1, 10);
        world.rules.vision_range = 4;
        world.unit_types[1].raise_cost = 1_000_000 * sim::PRODUCT;
        let mut g = Match::new(world, [DEFEND, None]);
        g.run(6);
        let ours = g.of(0, true).next().unwrap().id;
        // 처음에는 적이 멀리 있어 가장 가까운 앞바다로 나선다. 그다음에 적이 왔다가 떠난다.
        for tick in 0..21 {
            // 옮기지 않고 어디로 가려는지만 본다.
            let bound = g.of(0, true).next().unwrap().path.clone();
            put(&mut g, ours, at);
            let d = g.state.divisions.iter_mut().find(|d| d.id == ours).unwrap();
            (d.path, d.org, d.progress) = (bound, 100, 0);
            foe(&mut g, if tick / 7 == 1 { foe_at } else { 22 }, org);
            g.tick(&[]);
            if tick % 7 == 6 {
                let d = g.of(0, true).next().unwrap();
                let bound = d.path.back().copied().unwrap_or(d.location);
                // 적이 떠나도, 다른 항구로 가고 있었으면 그대로 간다.
                let keeps = tick > 7 && to == 5;
                let to = if tick / 7 == 1 || keeps { to } else { 1 };
                assert_eq!(bound, p(to), "{row} {at} {foe_at} {tick}");
            }
        }
    }
}

/// 고치러 가는 배는 바로 앞에 적이 나타나면 그 틱에 선다. 먼 앞을 스쳐 가는 적에게는 서지 않는다: 설 때마다 건너던 것을 잃어, 적이 자주
/// 지나는 바다에서는 떠나지 못한다.
#[test]
fn a_hurt_ship_stops_for_a_foe_close_ahead_only() {
    // 배는 6에서 항구 0의 앞바다 1로 간다. 적은 한 틱만 보였다 사라진다. 따지는 여섯 틱의 어디에서 보여도 그런지 본다.
    let stops = |foe_at: usize| {
        let stopped = |offset: u64| {
            let mut world = chart(&["1~~~~~~~~~~2"]);
            add_division(&mut world, 0, 0, None);
            add_division(&mut world, 1, 11, None);
            add_ship(&mut world, 0, 6);
            add_ship(&mut world, 1, 10);
            world.rules.vision_range = 4;
            world.unit_types[1].speed = 1; // 보는 동안 칸을 옮기지 않는다
            world.unit_types[1].raise_cost = 1_000_000 * sim::PRODUCT;
            let mut g = Match::new(world, [DEFEND, None]);
            for d in g.state.divisions.iter_mut().filter(|d| d.unit_type == SHIP) {
                d.org = if d.faction == side(0) { 100 } else { 1000 };
            }
            let goes = |g: &Match| g.of(0, true).next().unwrap().path.back() == Some(&p(1));
            g.until("it goes to mend", 12, goes);
            g.run(offset);
            assert!(goes(&g));
            foe(&mut g, foe_at, 1000);
            g.tick(&[]);
            assert_eq!(g.of(0, true).next().unwrap().location, p(6));
            !goes(&g)
        };
        (0..tuning::JUDGE_EVERY).filter(|&n| stopped(n)).count()
    };
    assert_eq!((stops(5), stops(4)), (6, 6));
    // 따지는 틱에 보인 것만 센다.
    assert_eq!(stops(3), 1);
}

/// 군함은 옆 바다까지만 본다. 비켜서 보이지 않게 된 적을 하루 동안 기억하므로, 다친 배가 도로 그 적에게 가지 않는다. 적이 떠나면 고친다.
#[test]
fn a_hurt_ship_remembers_the_enemy_it_steps_aside_from() {
    // 가까운 항구 0의 길목(2)에 적이 있다. 먼 항구가 있으면(칸 8) 거기로 가고, 없으면 적이 떠난 다음 0의 앞바다에서 고친다.
    for (row, other) in [("1~~~~~~~a~~~2", true), ("1~~~~~~~~~~~2", false)] {
        let mut world = chart(&[row, "A~~~~~~~~~~~~"]);
        add_division(&mut world, 0, 0, None);
        add_division(&mut world, 1, 12, None);
        add_ship(&mut world, 0, 3);
        add_ship(&mut world, 1, 2);
        world.rules.vision_range = 1;
        world.unit_types[1].raise_cost = 1_000_000 * sim::PRODUCT;
        let mut g = Match::new(world, [DEFEND, None]);
        let ours = g.of(0, true).next().unwrap().id;
        put(&mut g, ours, 3);
        let hurt = |g: &mut Match| {
            let d = g.state.divisions.iter_mut().find(|d| d.id == ours).unwrap();
            (d.org, d.strength) = (100, 4000);
        };
        hurt(&mut g);
        let mut places = vec![3];
        for _ in 0..60 {
            foe(&mut g, 2, 1000);
            if !other {
                hurt(&mut g);
            }
            g.tick(&[]);
            let at = g.of(0, true).next().unwrap().location.index();
            if places.last() != Some(&at) {
                places.push(at);
            }
        }
        assert!(!places.contains(&2), "{row} {places:?}");
        if other {
            assert!([7, 9, 21].contains(places.last().unwrap()), "{places:?}");
        } else {
            // 하루에 한 번 길을 살피러 다가갈 뿐, 줄곧 오가지 않는다.
            assert!(places.len() <= 8, "{places:?}");
            foe(&mut g, 23, 1000);
            g.until("it is mended", 200, |g| {
                [1, 13].contains(&g.of(0, true).next().unwrap().location.index())
            });
        }
    }
}

/// 앞바다 가까이에 약한 적 군함이 서 있으면 쫓아가고, 제자리에서 여섯 칸을 넘으면 그만두고 돌아온다.
#[test]
fn a_weaker_ship_near_a_port_is_chased_but_not_far() {
    let mut g = open_sea(1);
    foe(&mut g, 16, 200);
    g.until("it is chased", 12, |g| chases(g) == 1);
    // 싸우지 못하게 늘 두 칸 앞에 둔다.
    let mut farthest = 0;
    for _ in 0..200 {
        let at = g.of(0, true).next().unwrap().location.index() % 12;
        farthest = farthest.max(at);
        if chases(&g) == 0 {
            break;
        }
        foe(&mut g, 12 + (at + 2).clamp(4, 10), 200);
        g.tick(&[]);
    }
    assert_eq!(chases(&g), 0);
    // 여섯 칸을 넘은 것은 다음에 따질 때 안다.
    assert!((7..=9).contains(&farthest), "{farthest}");
    foe(&mut g, 22, 200);
    g.until("it is back", 100, |g| {
        g.of(0, true).next().unwrap().location == p(13)
    });
    let fleets = g.opponent(0).staff().fleets();
    assert_eq!(fleets[0].watch.as_ref().unwrap().home, p(13));
}

/// 세 칸보다 멀거나, 우리가 1.5배가 되지 않는 적은 쫓지 않는다.
#[test]
fn a_ship_far_off_or_as_strong_is_let_be() {
    for (at, org) in [(17, 200), (16, 500)] {
        let mut g = open_sea(1);
        for _ in 0..30 {
            foe(&mut g, at, org);
            g.tick(&[]);
            assert_eq!(chases(&g), 0, "{at} {org}");
        }
    }
}

/// 약한 적이라도 그 앞에 이기지 못할 적이 서 있으면 쫓지 않는다.
#[test]
fn a_weaker_ship_behind_a_stronger_one_is_let_be() {
    for (between, chased) in [(400, true), (600, false)] {
        let mut world = chart(&["1~~~~~~~~~2"]);
        add_division(&mut world, 0, 0, None);
        add_division(&mut world, 1, 10, None);
        add_ship(&mut world, 0, 1);
        add_ship(&mut world, 1, 4);
        add_ship(&mut world, 1, 2);
        world.rules.vision_range = 4;
        let mut g = Match::new(world, [DEFEND, None]);
        let mut seen = false;
        for _ in 0..30 {
            let mut foes = g.state.divisions.iter_mut();
            for (at, org) in [(4, 200), (2, between)] {
                let foe = foes.find(|d| d.unit_type == SHIP && d.faction == side(1));
                let foe = foe.unwrap();
                (foe.location, foe.org) = (p(at), org);
            }
            for d in g.state.divisions.iter_mut() {
                if d.unit_type == SHIP && d.faction == side(0) {
                    (d.location, d.org) = (p(1), 500);
                }
            }
            g.tick(&[]);
            let staff = g.opponent(0).staff();
            seen |= staff.chases().iter().any(|c| c.at == p(4));
        }
        assert_eq!(seen, chased, "{between}");
    }
}

/// 쫓으러 가는 길의 이기지 못할 적은, 지금 보이지 않아도 본 지 하루가 되지 않았으면 센다. 보이는 것만 세면 모르고 그 적에게 간다.
#[test]
fn a_stronger_one_on_the_way_is_remembered_before_a_chase() {
    for remembered in [true, false] {
        let mut world = chart(&["1~~~~~~~~~2"]);
        add_division(&mut world, 0, 0, None);
        add_division(&mut world, 0, 0, None);
        add_division(&mut world, 1, 10, None);
        add_ship(&mut world, 0, 1);
        add_ship(&mut world, 1, 4);
        add_ship(&mut world, 1, 3);
        world.rules.vision_range = 1;
        world.unit_types[1].raise_cost = 1_000_000 * sim::PRODUCT;
        let mut g = Match::new(world, [DEFEND, None]);
        let (ship, scout) = (
            g.of(0, true).next().unwrap().id,
            g.of(0, false).next().unwrap().id,
        );
        let foes: Vec<_> = g.of(1, true).map(|d| d.id).collect();
        let mut chased = None;
        while chased.is_none() && g.state.tick < 2 * tuning::REMEMBER {
            // 우리 배(1)는 2까지만 본다. 바다에 뜬 우리 사단(5)이 약한 적(4)을 보지만, 그 앞의 센 적(3)은 못 본다.
            for (id, at, org) in [
                (ship, 1, 500),
                (scout, 5, 500),
                (foes[0], 4, 200),
                (foes[1], 3, 600),
            ] {
                put(&mut g, id, at);
                let mut all = g.state.divisions.iter_mut();
                all.find(|d| d.id == id).unwrap().org = org;
            }
            // 처음 한 틱만 멀리 본다.
            let wide = remembered && g.state.tick == 0;
            g.world.rules.vision_range = if wide { 8 } else { 1 };
            let now = g.state.tick;
            g.tick(&[]);
            chased = (chases(&g) > 0).then_some(now);
        }
        let chased = chased.expect("쫓지 않는다");
        assert_eq!(chased >= tuning::REMEMBER, remembered, "{chased}");
    }
}

/// 배를 탄 사단도 쫓는다. 내 땅에서 세 칸 떨어져 있어 지키기는 나서지 않는 것이다.
#[test]
fn troops_at_sea_that_the_watch_lets_pass_are_chased() {
    let mut g = open_sea(1);
    let troop = g.of(1, false).next().unwrap().id;
    let mut chased = false;
    for _ in 0..12 {
        put(&mut g, troop, 16);
        g.tick(&[]);
        let staff = g.opponent(0).staff();
        let mut fleets = staff.fleets().iter();
        assert!(fleets.all(|f| f.watch.as_ref().is_none_or(|w| w.out.is_none())));
        chased |= staff.chases().iter().any(|c| c.prey == [troop]);
    }
    assert!(chased);
}

/// 쫓는 동안 적이 더 세지거나 우리 배가 다치면 그만둔다.
#[test]
fn a_chase_that_turns_bad_is_given_up() {
    for hurt in [false, true] {
        let mut g = open_sea(1);
        foe(&mut g, 16, 200);
        g.until("it is chased", 12, |g| chases(g) == 1);
        let ship = g.of(0, true).next().unwrap().id;
        for _ in 0..tuning::JUDGE_EVERY {
            // 다친 배는 힘에서는 앞서고, 밀리는 배는 다치지 않았다.
            let (ours, theirs) = if hurt { (200, 50) } else { (500, 600) };
            foe(&mut g, 16, theirs);
            let mut all = g.state.divisions.iter_mut();
            all.find(|d| d.id == ship).unwrap().org = ours;
            g.tick(&[]);
        }
        assert_eq!(chases(&g), 0, "{hurt}");
    }
}

/// 제자리에도 적 군함이 있으면 두고 떠나지 않는다.
#[test]
fn a_fleet_with_a_foe_at_home_does_not_chase_another() {
    let mut g = open_sea(1);
    let last = g.state.divisions.iter().map(|d| d.id.0).max().unwrap();
    let id = DivisionId(last + 1);
    let extra = g.of(1, true).next().unwrap().clone();
    g.state.divisions.push(Division { id, ..extra });
    for _ in 0..12 {
        put(&mut g, id, 13);
        foe(&mut g, 16, 100);
        g.tick(&[]);
        assert_eq!(chases(&g), 0);
    }
}

/// 지키던 자리가 없어져 함대가 풀리면 쫓기도 그친다. 함대가 없으면 멀어져도 거둘 이가 없다.
#[test]
fn a_chase_ends_with_the_fleet() {
    // 배 하나는 항구(0)의 앞바다에, 하나는 우리 땅(16)과 적의 땅(18) 사이의 해협(17)에 선다.
    let mut world = chart(&["1~~~~~~~~~~2", "A~~~A~B~~~~B"]);
    add_division(&mut world, 0, 0, None);
    add_division(&mut world, 1, 11, None);
    for _ in 0..2 {
        add_ship(&mut world, 0, 1);
    }
    add_ship(&mut world, 1, 10);
    world.rules.vision_range = 4;
    world.unit_types[1].raise_cost = 1_000_000 * sim::PRODUCT;
    let mut g = Match::new(world, [DEFEND, None]);
    g.run(60);
    let fleets = |g: &Match| g.opponent(0).staff().fleets().to_vec();
    let guards = |f: &staff::Fleet| f.watch.as_ref().is_some_and(|w| w.home == p(17));
    let guard = fleets(&g).into_iter().find(guards).unwrap().ships;
    for _ in 0..12 {
        foe(&mut g, 4, 100);
        g.tick(&[]);
        if chases(&g) == 1 {
            break;
        }
    }
    assert_eq!(g.opponent(0).staff().chases()[0].ships, guard);
    g.state.provinces[18].controller = Some(side(0)); // 이제 해협이 아니다
    for _ in 0..7 {
        foe(&mut g, 4, 100);
        g.tick(&[]);
    }
    assert!(!fleets(&g).iter().any(guards));
    assert_eq!(chases(&g), 0);
}

/// 쫓다가 크게 다친 배는, 적이 고치러 갈 바로 그 바다에 있어도 쫓기를 그친다. 두면 옮겨 가는 적을 따라 다시 나간다.
#[test]
fn a_ship_that_is_badly_hurt_ends_its_chase_at_home_too() {
    let mut g = open_sea(1);
    let ship = g.of(0, true).next().unwrap().id;
    for _ in 0..12 {
        foe(&mut g, 14, 100);
        g.tick(&[]);
        if chases(&g) == 1 {
            break;
        }
    }
    let mut ticks = 0;
    for _ in 0..12 {
        foe(&mut g, 13, 1);
        put(&mut g, ship, 13);
        let mut all = g.state.divisions.iter_mut();
        let ship = all.find(|d| d.id == ship).unwrap();
        (ship.org, ship.strength) = (600, 1000); // 싸울 수는 있다
        g.tick(&[]);
        ticks += chases(&g);
    }
    assert!((1..=6).contains(&ticks), "{ticks}");
}

/// 가까운 바다에 더 센 적이 함께 보이면 약한 적도 쫓지 않는다. 다른 우리 배가 벌써 있는 바다로도 가지 않는다.
#[test]
fn a_weak_ship_beside_a_strong_one_or_beside_ours_is_let_be() {
    for ours in [false, true] {
        let mut g = open_sea(1);
        let last = g.state.divisions.iter().map(|d| d.id.0).max().unwrap();
        let id = DivisionId(last + 1);
        let extra = g.of(usize::from(!ours), true).next().unwrap().clone();
        g.state.divisions.push(Division { id, ..extra });
        for _ in 0..12 {
            put(&mut g, id, if ours { 16 } else { 17 });
            foe(&mut g, 16, 100);
            g.tick(&[]);
            assert_eq!(chases(&g), 0, "{ours}");
        }
    }
}

/// 지키러 나선 함대는, 명령이 아직 닿지 않아 배가 제자리에 있어도 다른 바다의 적을 새로 쫓지 않는다.
#[test]
fn a_fleet_that_has_gone_out_does_not_chase_another() {
    let mut g = open_sea(1);
    let ship = g.of(0, true).next().unwrap().id;
    let troop = g.of(1, false).next().unwrap().id;
    let is_out = |g: &Match| {
        let mut fleets = g.opponent(0).staff().fleets().iter();
        fleets.any(|f| f.watch.as_ref().is_some_and(|w| w.out.is_some()))
    };
    put(&mut g, troop, 14); // 내 해안 가까이 온 사단: 지키기가 나선다
    g.tick(&[]);
    for _ in 0..12 {
        put(&mut g, troop, 14);
        foe(&mut g, 16, 100); // 세 칸 밖의 군함: 쫓을 만하다
        put(&mut g, ship, 13);
        g.tick(&[]);
        assert!(is_out(&g));
        assert_eq!(chases(&g), 0);
    }
}

/// 제자리에 닿지 않은 함대는 쫓지 않는다. 닿으면 나선다.
#[test]
fn a_fleet_on_its_way_home_does_not_chase() {
    let mut g = open_sea(1);
    let ship = g.of(0, true).next().unwrap().id;
    for _ in 0..12 {
        put(&mut g, ship, 1);
        foe(&mut g, 16, 100);
        g.tick(&[]);
        assert_eq!(chases(&g), 0);
    }
    let mut chased = 0;
    for _ in 0..30 {
        foe(&mut g, 16, 100);
        g.tick(&[]);
        chased = chased.max(chases(&g));
    }
    assert_eq!(chased, 1);
}

/// 지키기로 나섰다 지쳐 돌아온 배는 되찾을 때까지 쫓으러 나서지 않는다.
#[test]
fn a_fleet_that_rests_does_not_chase() {
    let mut g = open_sea(1);
    let ship = g.of(0, true).next().unwrap().id;
    let troop = g.of(1, false).next().unwrap().id;
    let watch = |g: &Match| g.opponent(0).staff().fleets()[0].watch.clone().unwrap();
    for _ in 0..20 {
        put(&mut g, troop, 2);
        g.tick(&[]);
    }
    assert!(watch(&g).out.is_some());
    put(&mut g, troop, 11);
    let tire = |g: &mut Match| {
        let mut all = g.state.divisions.iter_mut();
        all.find(|d| d.id == ship).unwrap().org = 400;
    };
    for _ in 0..60 {
        tire(&mut g);
        g.tick(&[]);
    }
    assert_eq!(watch(&g).resting, [ship]);
    for _ in 0..12 {
        tire(&mut g);
        foe(&mut g, 16, 50);
        g.tick(&[]);
        assert_eq!(chases(&g), 0);
    }
}

/// 적이 가까운 것은 제자리에서도 제 항구에서도다. 멀리 있는 다른 항구나, 항구에서 먼 자리의 앞은 아니다.
#[test]
fn only_a_ship_near_both_home_and_a_port_is_chased() {
    // 배는 하나이고 값진 항구(12)의 앞바다에 선다. 다른 항구(72)의 앞바다에 적이 온다.
    // 배가 둘이면 하나는 우리 땅(80)과 적의 땅(82) 사이(81)에 선다. 거기에 항구는 없다.
    for (ships, at, homes) in [(1, 74, vec![p(13)]), (2, 67, vec![p(13), p(81)])] {
        let mut world = chart(&[
            "A~~~~~~~~~~B",
            "1~~~~~~~~~~B",
            "A~~~~~~~~~~B",
            "A~~~~~~~~~~B",
            "A~~~~~~~~~~B",
            "A~~~~~~~~~~B",
            "A~~~~~~~A~B2",
        ]);
        if ships == 1 {
            world = chart(&[
                "A~~~~~~~~~~B",
                "1~~~~~~~~~~B",
                "A~~~~~~~~~~B",
                "A~~~~~~~~~~B",
                "A~~~~~~~~~~B",
                "A~~~~~~~~~~B",
                "a~~~~~~~~~~2",
            ]);
        }
        add_division(&mut world, 0, 0, None);
        add_division(&mut world, 1, 11, None);
        for _ in 0..ships {
            add_ship(&mut world, 0, 1);
        }
        add_ship(&mut world, 1, 10);
        world.rules.vision_range = 3;
        world.unit_types[1].raise_cost = 1_000_000 * sim::PRODUCT;
        let mut g = Match::new(world, [DEFEND, None]);
        g.run(90);
        let fleets = g.opponent(0).staff().fleets().iter();
        let mut stands: Vec<_> = fleets.map(|f| f.watch.as_ref().unwrap().home).collect();
        stands.sort_unstable();
        assert_eq!(stands, homes);
        for _ in 0..12 {
            let id = foe(&mut g, at, 100);
            let view = View::build(&g.world, &g.state, side(0));
            assert!(view.division(id).is_some(), "보여야 쫓을지 따진다");
            g.tick(&[]);
            assert_eq!(chases(&g), 0, "{ships}");
        }
    }
}

/// 지키기로 나선 함대가 가고 있는 바다로는 다른 함대가 쫓으러 가지 않는다.
#[test]
fn a_sea_the_watch_goes_to_is_left_to_it() {
    let mut world = chart(&["1~~~~~~B", "A~~~~~~B", "1~~~~~~2"]);
    add_division(&mut world, 0, 0, None);
    add_division(&mut world, 1, 7, None);
    for _ in 0..2 {
        add_ship(&mut world, 0, 1);
    }
    world.rules.vision_range = 4;
    world.unit_types[1].raise_cost = 1_000_000 * sim::PRODUCT;
    world.unit_types[1].speed = 1; // 가는 동안 따질 때가 온다
    let mut g = Match::new(world, [DEFEND, None]);
    let fleets = |g: &Match| g.opponent(0).staff().fleets().to_vec();
    g.run(200);
    let troop = g.of(1, false).next().unwrap().id;
    let mut out = 0;
    for _ in 0..12 {
        put(&mut g, troop, 10);
        g.tick(&[]);
        let is_out = |f: &staff::Fleet| f.watch.as_ref().is_some_and(|w| w.out.is_some());
        out += fleets(&g).iter().filter(|f| is_out(f)).count();
        assert_eq!(chases(&g), 0);
    }
    assert!(out > 6 && fleets(&g).len() == 2);
}

/// 같은 자리를 지키던 함대의 배가 물러나는 동안 대신 선 배도, 쫓고 있으면 그대로 둔다.
#[test]
fn a_ship_that_stands_in_and_chases_is_left_to_it() {
    let mut g = open_sea(2);
    let first = g.opponent(0).staff().fleets()[0].ships[0];
    let beaten = |g: &mut Match| {
        let mut ships = g.state.divisions.iter_mut();
        ships.find(|d| d.id == first).unwrap().retreating = true;
    };
    for _ in 0..12 {
        beaten(&mut g);
        g.tick(&[]);
    }
    let mut ticks = 0;
    for tick in 0..26 {
        if tick < 14 {
            beaten(&mut g); // 그 뒤로는 다시 쓸 수 있다
        }
        foe(&mut g, 16, 100);
        for d in g
            .state
            .divisions
            .iter_mut()
            .filter(|d| d.faction == side(0))
        {
            (d.org, d.strength) = (d.org.max(600), 4000); // 싸움은 보지 않는다
        }
        g.tick(&[]);
        assert!(ticks == 0 || chases(&g) == 1, "{tick}");
        ticks += chases(&g);
        for chase in g.opponent(0).staff().chases() {
            let mut fleets = g.opponent(0).staff().fleets().iter();
            let watches = |f: &staff::Fleet| f.watch.is_some() && f.ships == chase.ships;
            assert!(fleets.any(watches), "끝나면 돌아갈 자리가 있다");
        }
    }
    assert!(ticks > 14, "{ticks}");
}

/// 한 번에 한 함대만 나선다. 나선 동안 그 자리를 다른 배로 채우지 않는다.
#[test]
fn only_one_fleet_chases_at_a_time() {
    let mut world = chart(&[
        "1~~~~~~~~~~B",
        "A~~~~~~~~~~B",
        "A~~~~~~~~~~B",
        "A~~~~~~~~~~B",
        "A~~~~~~~~~~B",
        "1~~~~~~~~~~2",
    ]);
    add_division(&mut world, 0, 0, None);
    add_division(&mut world, 1, 11, None);
    for _ in 0..2 {
        add_ship(&mut world, 0, 1);
        add_ship(&mut world, 1, 70);
    }
    world.rules.vision_range = 4;
    world.unit_types[1].raise_cost = 1_000_000 * sim::PRODUCT;
    let mut g = Match::new(world, [DEFEND, None]);
    g.run(60);
    let homes = |g: &Match| -> Vec<_> {
        let fleets = g.opponent(0).staff().fleets().iter();
        fleets.map(|f| f.watch.as_ref().unwrap().home).collect()
    };
    let before = homes(&g);
    assert_eq!(
        BTreeSet::from_iter(before.iter()),
        [p(1), p(61)].iter().collect()
    );
    let foes: Vec<_> = g.of(1, true).map(|d| d.id).collect();
    let mut most = 0;
    for _ in 0..24 {
        for (&id, at) in foes.iter().zip([4, 64]) {
            put(&mut g, id, at);
            let foe = g.state.divisions.iter_mut().find(|d| d.id == id);
            foe.unwrap().org = 200;
        }
        g.tick(&[]);
        most = most.max(chases(&g));
        assert_eq!(homes(&g), before);
    }
    assert_eq!(most, 1);
}

// ---- 막은 바다

/// 본토의 항구(1)에서 섬의 항구로, 다친 사단들에게 보급이 간다. 곧은 길의 가운데에 적 군함이 서 있다.
fn raided(rows: &[&str], ship: usize, ships: usize) -> Match {
    let mut world = chart(rows);
    add_army(&mut world, 0, "A");
    for _ in 0..6 {
        add_division(&mut world, 0, 5, Some(sim::ArmyId(0)));
    }
    for _ in 0..ships {
        add_ship(&mut world, 1, ship);
    }
    world.rules.vision_range = 0; // 적 군함이 보이지 않아 참모가 잃어 보고서야 안다
    let mut g = Match::new(world, [DEFEND, None]);
    g.state.provinces[1].stock = 6000 * sim::PRODUCT;
    g
}

/// `ticks` 동안 사단을 계속 다치게 두고, 막거나 푼 틱마다 막혀 있는 바다를 적는다. 바다에서 잃은 양도 준다.
fn closings(g: &mut Match, ticks: u64) -> (Vec<(u64, Vec<ProvinceId>)>, i64) {
    let mut lost = 0;
    let mut seen: Vec<(u64, Vec<ProvinceId>)> = vec![(0, vec![])];
    for _ in 0..ticks {
        for d in g.state.divisions.iter_mut() {
            if d.unit_type != SHIP {
                d.strength = d.strength.min(4000);
            }
        }
        g.state.factions[0].works.clear(); // 재고를 다른 데 쓰지 않는다
        g.state.provinces[1].stock = g.state.provinces[1].stock.max(3000 * sim::PRODUCT);
        g.tick(&[]);
        let sunk = g.state.factions[0].sunk.iter();
        lost += sunk.map(|loss| loss.amount / sim::PRODUCT).sum::<i64>();
        let now = g.opponent(0).staff().forbidden_waters().to_vec();
        if seen.last().unwrap().1 != now {
            seen.push((g.state.tick, now));
        }
    }
    seen.remove(0);
    (seen, lost)
}

/// 며칠 동안 많이 잃은 바다는 막고 돌아간다. 닷새 뒤에 풀어 보고, 그래도 잃으면 다시 막는다. 하루에도 몇 번씩 오락가락하지 않는다.
#[test]
fn a_sea_that_loses_too_much_is_closed_for_some_days() {
    let rows = ["A1~~~aAB", "AA~~~AAB", "AA~~~AAB", "AA~~~AAB"];
    // 하나면 조금씩 잃으며 계속 보내고, 둘이면 참모가 길을 쉬게 해 하루에 한 번 시험하는 것만 잃는다.
    for ships in [1, 2] {
        let mut g = raided(&rows, 3, ships);
        let (seen, _) = closings(&mut g, 720);
        assert!(seen.len() >= 3, "{seen:?}");
        assert!(seen[0].1.contains(&p(3)), "{seen:?}");
        for pair in seen.windows(2) {
            assert!(pair[0].1.is_empty() != pair[1].1.is_empty(), "{seen:?}");
            let least = if pair[0].1.is_empty() { 2 } else { 120 };
            assert!(pair[1].0 - pair[0].0 >= least, "{seen:?}");
        }
    }
}

/// 둘레까지 피해 갈 수 있으면 둘레 한 칸도 막는다. 적 군함은 옆 칸을 오간다.
#[test]
fn the_seas_beside_are_closed_too_if_there_is_a_way_around() {
    let mut g = raided(&["A1~~~aAB", "A~~~~~AB", "A~~~~~AB", "A~~~~~AB"], 3, 1);
    let (seen, _) = closings(&mut g, 48);
    assert_eq!(seen[0].1, [2, 3, 4, 11].map(p));
}

/// 돌아갈 길이 없으면 아무리 잃어도 막지 않는다.
#[test]
fn the_only_way_is_never_closed() {
    let mut g = raided(&["A1~~~aAB", "AAAA.AAB"], 3, 2);
    let (seen, lost) = closings(&mut g, 480);
    assert_eq!(seen, []);
    assert!(lost > 500, "{lost}");
}

/// 실은 것에 견줘 조금 잃는 길은 그대로 두고, 잃은 양이 아직 적으면 기다려 본다.
#[test]
fn a_sea_that_takes_little_stays_open() {
    let rows = ["A1~~~aAB", "AA~~~AAB", "AA~~~AAB"];
    let mut g = raided(&rows, 3, 1);
    g.engine = {
        g.world.rules.naval.raid = 10 * sim::PRODUCT;
        Engine::new(g.world.clone())
    };
    let (seen, lost) = closings(&mut g, 480);
    assert_eq!(seen, []);
    assert!(lost > 500, "{lost}");

    // 몫으로는 많아도(4분의 1쯤) 한 틱에 조금씩 잃으면, 모두 150이 될 때까지 기다린다.
    let mut g = raided(&rows, 3, 1);
    g.engine = {
        g.world.rules.naval.lane_capacity = 60 * sim::PRODUCT;
        g.world.rules.naval.raid = 15 * sim::PRODUCT;
        Engine::new(g.world.clone())
    };
    let mut lost = 0;
    while g.opponent(0).staff().forbidden_waters().is_empty() {
        lost += closings(&mut g, 1).1;
        assert!(g.state.tick < 100);
    }
    assert!(lost >= 150, "{lost}");
}

/// 막은 바다 너머에 우리 항구가 새로 생기면, 닷새를 기다리지 않고 바로 푼다.
#[test]
fn a_closed_sea_opens_for_a_port_behind_it() {
    let rows = ["A1~~~aAB", "A~.b.~AB", "A~...~AB", "A~~~~~AB"];
    let mut g = raided(&rows, 3, 1);
    while g.opponent(0).staff().forbidden_waters().is_empty() {
        closings(&mut g, 1);
        assert!(g.state.tick < 48);
    }
    let closed = g.state.tick;
    g.state.provinces[11].controller = Some(side(0));
    let id = g.of(0, false).next().unwrap().id;
    put(&mut g, id, 11);
    let (seen, _) = closings(&mut g, 48);
    let (opened, now) = &seen[1];
    assert!(now.is_empty() && opened - closed < 36, "{closed} {seen:?}");
    // 풀고 나서 바로 다시 막지 않는다.
    assert_eq!(seen.len(), 2, "{seen:?}");
}

/// 서버가 받는 것보다 긴 길로만 돌아갈 수 있으면 막지 않는다.
#[test]
fn a_way_around_that_is_too_long_is_none() {
    let mut g = raided(&["A1~~~aAB", "AA~~~AAB", "AA~~~AAB"], 3, 1);
    // 돌아가는 길은 양 끝까지 일곱 칸이다.
    let mut world = g.world.clone();
    world.rules.economy.max_route = 6;
    g = Match::new(world, [DEFEND, None]);
    let (seen, lost) = closings(&mut g, 240);
    assert_eq!(seen, []);
    assert!(lost > 500, "{lost}");
}

/// 지금 보내는 항구에서는 돌아갈 수 있어도, 재고가 옮겨 가면 쓸 다른 항구의 길이 끊기면 막지 않는다. 그러지 않으면 막고 풀기를 되풀이한다.
#[test]
fn a_sea_that_another_port_needs_stays_open() {
    let mut g = raided(&["A1~~~aAB", "A~~.~~AB", "A~a~~~AB", "A~A~~~AB"], 3, 1);
    let mut changes = 0;
    for turn in 0..20 {
        let (full, dry) = if turn % 2 == 0 { (18, 1) } else { (1, 18) };
        for _ in 0..24 {
            for d in g.state.divisions.iter_mut().filter(|d| d.unit_type != SHIP) {
                d.strength = d.strength.min(4000);
            }
            g.state.factions[0].works.clear();
            g.state.provinces[full].stock = 3000 * sim::PRODUCT;
            g.state.provinces[dry].stock = 0;
            let before = g.opponent(0).staff().forbidden_waters().to_vec();
            g.tick(&[]);
            changes += usize::from(g.opponent(0).staff().forbidden_waters() != before);
        }
    }
    assert!(changes <= 4, "{changes}");
}

/// 많이 잃는 항구에서는 돌아갈 수 있어도, 지금 비어 있는 다른 항구가 그 바다로만 나갈 수 있으면 막지 않는다. 그 항구가 없으면 막는다.
#[test]
fn a_sea_that_an_idle_port_needs_is_not_closed() {
    // 10에서는 3을 지나는 길이 짧고 18로 돌아갈 수도 있다. 1에서는 2로만 나간다.
    let map = |first| [first, "A.a..~AB", "A.~~~~AB"];
    for (first, closes) in [("Aa~~~aAB", false), ("AA~~~aAB", true)] {
        let mut g = raided(&map(first), 3, 1);
        g.state.provinces[1].stock = 0;
        let mut lost = 0;
        for _ in 0..240 {
            for d in g.state.divisions.iter_mut().filter(|d| d.unit_type != SHIP) {
                d.strength = d.strength.min(4000);
            }
            g.state.factions[0].works.clear();
            g.state.provinces[10].stock = 3000 * sim::PRODUCT;
            g.tick(&[]);
            let sunk = g.state.factions[0].sunk.iter();
            lost += sunk.map(|loss| loss.amount / sim::PRODUCT).sum::<i64>();
            if !g.opponent(0).staff().forbidden_waters().is_empty() {
                break;
            }
        }
        let closed = !g.opponent(0).staff().forbidden_waters().is_empty();
        assert_eq!(closed, closes, "{first} {lost}");
        assert!(lost >= 150, "{first} {lost}");
    }
}

/// 사흘이 지난 손실은 잊는다. 조금씩 잃은 것이 몇 주에 걸쳐 쌓여도 막지 않는다.
#[test]
fn losses_of_long_ago_are_forgotten() {
    for (pause, closes) in [(12, true), (80, false)] {
        let mut g = raided(&["A1~~~aAB", "AA~~~AAB", "AA~~~AAB"], 3, 1);
        g.engine = {
            g.world.rules.naval.lane_capacity = 60 * sim::PRODUCT;
            g.world.rules.naval.raid = 20 * sim::PRODUCT;
            Engine::new(g.world.clone())
        };
        g.state.provinces[1].factory = 0; // 쉬는 동안 새로 만들어 보내지 않는다
        let ship = g.of(1, true).next().unwrap().id;
        let mut closed = false;
        for _ in 0..2 {
            let mut lost = 0;
            while lost < 90 {
                lost += closings(&mut g, 1).1;
                closed |= !g.opponent(0).staff().forbidden_waters().is_empty();
                assert!(g.state.tick < 400);
            }
            // 적 군함이 사라졌고, 보낼 것도 없다.
            put(&mut g, ship, 20);
            for _ in 0..pause {
                g.state.factions[0].works.clear();
                g.state.provinces[1].stock = 0;
                g.tick(&[]);
                closed |= !g.opponent(0).staff().forbidden_waters().is_empty();
            }
            put(&mut g, ship, 3);
        }
        assert_eq!(closed, closes, "{pause}");
    }
}

/// 바다로 물러난 지친 사단은 조직력이 돌아오는 해안으로 간다. 가까운 섬(10)에는 허브도 생산 시설도 없고, 조금 먼 본토(0, 1)에는 있다.
/// 섬의 허브가 가는 도중에 없어져도, 막 섬을 떠난 사단을 참모가 섬으로 되돌리려 해도 본토로 돌린다.
#[test]
fn a_division_driven_into_the_sea_rests_where_supply_gets_to() {
    for (from, lost_after) in [(7, 0), (7, 8), (10, 1)] {
        let mut world = chart(&["1A~~~~~~~~a~~2"]);
        let corps = add_army(&mut world, 0, "1st");
        for at in [1, 1, from] {
            add_division(&mut world, 0, at, Some(corps));
        }
        let corps = add_army(&mut world, 1, "2nd");
        add_division(&mut world, 1, 13, Some(corps));
        let mut g = Match::new(world, [DEFEND, None]);
        let id = g.of(0, false).find(|d| d.location == p(from)).unwrap().id;
        let worn = |g: &mut Match, at: usize| {
            let d = g.state.divisions.iter_mut().find(|d| d.id == id).unwrap();
            (d.location, d.org) = (p(at), 100);
            d.path.clear();
        };
        let of = |g: &Match| g.state.division(id).unwrap().clone();
        worn(&mut g, from);
        g.run(lost_after);
        if from == 10 {
            worn(&mut g, 9);
        } else if lost_after > 0 {
            assert_eq!(of(&g).path.back(), Some(&p(10)));
        }
        g.state.provinces[10].hub = 0;
        g.run(500);
        let d = of(&g);
        let at = d.location;
        assert!(d.org > 900, "{from} {lost_after}: at {at:?} with {}", d.org);
    }
}

/// 쉴 수 있는 해안이 하나도 없으면 전처럼 가장 가까운 제 해안으로 간다. 바다에 서 있으면 적 군함에게 맞기만 한다.
#[test]
fn a_division_driven_into_the_sea_goes_ashore_even_where_no_supply_is() {
    let mut world = chart(&["1A..~~~A~~2"]);
    for cell in [2, 3] {
        world.initial_control[cell] = Some(side(1));
    }
    let corps = add_army(&mut world, 0, "1st");
    for _ in 0..3 {
        add_division(&mut world, 0, 1, Some(corps));
    }
    let corps = add_army(&mut world, 1, "2nd");
    add_division(&mut world, 1, 10, Some(corps));
    let mut g = Match::new(world, [DEFEND, None]);
    g.run(30);
    let id = g.of(0, false).next().unwrap().id;
    let d = g.state.divisions.iter_mut().find(|d| d.id == id).unwrap();
    (d.location, d.org) = (p(5), 100);
    d.path.clear();
    g.run(60);
    let d = g.state.divisions.iter().find(|d| d.id == id).unwrap();
    assert_eq!(d.location, p(7));
}
