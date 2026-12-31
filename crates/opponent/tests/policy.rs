//! 방침: 뷰를 주고 무엇을 지시하는지 본다. 서버는 없다. 엔진이 상대의 기본 명령만 받아 판을 돌린다.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

use std::collections::BTreeSet;
use std::path::Path;

use opponent::{Goal, Offensive, Opponent, Policy, Written, settle, tuning};
use sim::testkit::{add_army, add_division, give, grid, plain_commanders};
use sim::{ArmyId, Command, Engine, FactionId, Order, ProvinceId, Stance, State, World};
use staff::{Army, Mission};
use view::View;

/// 나라마다 상대가 앉은 판. 빈 자리는 아무것도 하지 않는다.
struct Match {
    world: World,
    engine: Engine,
    state: State,
    opponents: Vec<Option<Opponent>>,
}

fn nation(index: usize) -> FactionId {
    FactionId::from_index(index)
}

fn cell(index: usize) -> ProvinceId {
    ProvinceId::from_index(index)
}

impl Match {
    fn new(world: World, policies: &[Option<Policy>]) -> Self {
        let mut engine = Engine::new(world.clone());
        let seat = |(i, policy): (usize, &Option<Policy>)| {
            policy.map(|policy| Opponent::of(&world, nation(i), policy))
        };
        Self {
            state: engine.initial_state(7),
            opponents: policies.iter().enumerate().map(seat).collect(),
            engine,
            world,
        }
    }

    fn view(&self, of: usize) -> View {
        View::build(&self.world, &self.state, nation(of))
    }

    fn tick(&mut self) {
        let mut commands = Vec::new();
        for of in 0..self.opponents.len() {
            let view = self.view(of);
            if self.state.factions[of].defeat.is_some() {
                continue;
            }
            if let Some(opponent) = &mut self.opponents[of] {
                let faction = nation(of);
                let orders = opponent.turn(&view).into_iter();
                commands.extend(orders.map(|order| Command { faction, order }));
            }
        }
        self.engine.step(&mut self.state, &commands);
    }

    fn run(&mut self, ticks: u64) {
        for _ in 0..ticks {
            self.tick();
        }
    }

    fn opponent(&self, of: usize) -> &Opponent {
        self.opponents[of].as_ref().unwrap()
    }

    fn offensive(&self, of: usize) -> Option<&Offensive> {
        self.opponent(of).general().offensive()
    }

    /// 공세를 벌일 때까지 돌린다.
    fn until_offensive(&mut self, of: usize, ticks: u64) {
        for _ in 0..ticks {
            if self.offensive(of).is_some() {
                return;
            }
            self.tick();
        }
        panic!("{ticks}틱 동안 치지 않았다");
    }

    fn armies(&self, of: usize) -> Vec<Army> {
        let armies = self.opponent(of).staff().observed().0;
        armies.iter().filter(|a| !a.dissolved).cloned().collect()
    }

    fn land(&self, of: usize) -> BTreeSet<ProvinceId> {
        let all = self.state.provinces.iter().enumerate();
        let ours = all.filter(|(_, p)| p.controller == Some(nation(of)));
        ours.map(|(i, _)| cell(i)).collect()
    }

    fn give(&mut self, cells: &[usize], to: usize) {
        for &p in cells {
            give(&mut self.state, cell(p), nation(to));
        }
    }

    /// 이어진 땅마다의 칸.
    fn pieces(&self, of: usize) -> Vec<BTreeSet<ProvinceId>> {
        let mut left = self.land(of);
        let mut pieces = Vec::new();
        while let Some(first) = left.pop_first() {
            let mut piece = BTreeSet::from([first]);
            let mut queue = vec![first];
            while let Some(p) = queue.pop() {
                for edge in &self.world.province(p).edges {
                    if self.world.passable(edge.to) && left.remove(&edge.to) {
                        piece.insert(edge.to);
                        queue.push(edge.to);
                    }
                }
            }
            pieces.push(piece);
        }
        pieces
    }

    /// 사단이 있는 이어진 땅마다, 그 국경 전체를 실행 중인 전선 하나가 맡고 있는가.
    fn assert_borders_held(&self, of: usize) {
        let (us, key) = (nation(of), &self.world.factions[of].key);
        let armies = self.armies(of);
        for piece in self.pieces(of) {
            let mut border = BTreeSet::new();
            for &p in &piece {
                let beyond = self.world.province(p).edges.iter().map(|e| e.to);
                let hostile = beyond
                    .filter(|&q| self.world.passable(q) && self.state.controller(q) != Some(us));
                border.extend(hostile.map(|q| (p, q)));
            }
            let mut troops = self.state.divisions.iter().filter(|d| d.faction == us);
            let manned = troops.any(|d| piece.contains(&d.location));
            if border.is_empty() || !manned {
                continue;
            }
            let fronts = armies.iter().filter(|a| a.field && a.running);
            let mut holding = fronts.filter(|a| match a.queue.first() {
                Some(Mission::Front { edges, .. }) => edges.iter().any(|e| border.contains(e)),
                _ => false,
            });
            let front = holding.next().unwrap_or_else(|| panic!("{key}: 빈 국경"));
            assert!(holding.next().is_none(), "{key}: 한 국경에 전선이 둘");
            let Some(Mission::Front { edges, .. }) = front.queue.first() else {
                unreachable!()
            };
            assert!(border.iter().all(|e| edges.contains(e)), "{key}: 빠진 국경");
        }
    }
}

/// 세로 띠 셋. 가운데의 1번이 둘과 맞닿는다. 사단의 수를 나라마다 정한다.
fn strips(divisions: [usize; 3]) -> World {
    let mut world = grid(15, 6, 3, 0);
    for (f, n) in divisions.into_iter().enumerate() {
        for i in 0..n {
            // 띠의 가운데 세로줄들에 고루 놓는다.
            add_division(&mut world, f, (i % 6) * 15 + f * 5 + 1 + i / 6 % 3, None);
        }
    }
    world
}

const ATTACK: Option<Policy> = Some(Policy::Attack);
const DEFEND: Option<Policy> = Some(Policy::Defend);

/// 시작하고 곧 유럽의 열 나라가 모두 국경을 전선 하나로 맡고, 걷기 시작한다.
#[test]
fn every_nation_of_europe_stands_on_its_borders() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let (world, policies) = data::load_with_policies(&data, "europe").unwrap();
    let written = |p| match p {
        data::Policy::Attack => Written::Fixed(Policy::Attack),
        data::Policy::Defend => Written::Fixed(Policy::Defend),
        data::Policy::Free => Written::Free,
    };
    let written: Vec<_> = policies.into_iter().map(written).collect();
    let policies: Vec<_> = settle(&written, 1).into_iter().map(Some).collect();
    assert!(policies.contains(&ATTACK) && policies.iter().any(|&p| p != ATTACK));
    let mut game = Match::new(world, &policies);
    let start = game.state.divisions.clone();
    game.run(16);
    for of in 0..policies.len() {
        game.assert_borders_held(of);
        let moved = game.state.divisions.iter().any(|d| {
            let before = start.iter().find(|s| s.id == d.id).unwrap();
            d.faction == nation(of) && d.location != before.location
        });
        assert!(moved, "{}은 가만히 있다", game.world.factions[of].key);
    }
}

/// 나중에 깨어나는 나라는 그때까지 지키는 나라와 똑같은 명령을 내고, 깨어나면 공세를 벌인다. 늦게 앉은 상대
/// (서버를 껐다 켠 판)도 깨어날 때가 지났으면 바로 치는 나라다.
#[test]
fn a_nation_that_wakes_defends_until_then() {
    let wakes = 120;
    let start = |policy| Match::new(strips([2, 24, 2]), &[None, Some(policy), None]);
    let mut game = start(Policy::AttackFrom(wakes));
    let mut defending = start(Policy::Defend);
    let mut attacking = start(Policy::Attack);
    while game.state.tick < wakes {
        game.tick();
        defending.tick();
        attacking.tick();
        assert_eq!(game.state.hash(), defending.state.hash());
        assert_eq!(game.offensive(1), None);
    }
    assert!(
        attacking.state.hash() != game.state.hash(),
        "치는 나라는 벌써 나섰다"
    );
    let mut again = start(Policy::Defend);
    again.state = game.state.clone();
    again.opponents[1] = Some(Opponent::of(
        &again.world,
        nation(1),
        Policy::AttackFrom(wakes),
    ));

    game.until_offensive(1, tuning::JUDGE_EVERY + 1);
    assert!(matches!(game.offensive(1).unwrap().goal, Goal::Nation(_)));
    again.until_offensive(1, tuning::SETTLE + tuning::JUDGE_EVERY + 1);
    defending.run(100);
    assert_eq!(defending.offensive(1), None);
}

/// 갈라진 땅은 저마다 지키고, 이어지면 야전군 하나로 합친다.
#[test]
fn a_border_is_never_held_twice() {
    let mut world = strips([12, 2, 2]);
    // 0번의 땅을 가로줄 하나로 가른다.
    for x in 0..5 {
        world.initial_control[3 * 15 + x] = Some(nation(1));
    }
    let cut: Vec<_> = (0..5).map(|x| 3 * 15 + x).collect();
    world
        .initial_divisions
        .retain(|d| !cut.contains(&d.location.index()));
    let mut game = Match::new(world, &[DEFEND, None, None]);
    game.run(8);
    assert_eq!(game.pieces(0).len(), 2);
    game.assert_borders_held(0);
    let fields = |game: &Match| game.armies(0).iter().filter(|a| a.field).count();
    assert_eq!(fields(&game), 2);
    game.give(&cut, 0);
    game.run(2 * tuning::JUDGE_EVERY);
    assert_eq!(game.pieces(0).len(), 1);
    game.assert_borders_held(0);
    assert_eq!(fields(&game), 1);
}

/// 군단이 없는 사단은 군단에 들어가고, 너무 큰 군단은 나뉜다.
#[test]
fn every_division_has_a_corps_of_a_useful_size() {
    let mut game = Match::new(strips([30, 2, 2]), &[DEFEND, None, None]);
    game.run(4 * tuning::JUDGE_EVERY);
    let mut sizes = std::collections::BTreeMap::new();
    for d in game
        .state
        .divisions
        .iter()
        .filter(|d| d.faction == nation(0))
    {
        *sizes.entry(d.army.expect("군단이 있다")).or_insert(0) += 1;
    }
    assert!(
        sizes.values().all(|&n| n <= tuning::CORPS_MOST),
        "{sizes:?}"
    );
    assert!(sizes.len() > 1);
}

/// 처음부터 큰 군단도 나눈다.
#[test]
fn a_large_corps_is_split() {
    let mut world = strips([0, 2, 2]);
    let corps = add_army(&mut world, 0, "하나뿐인 군단");
    for i in 0..30 {
        add_division(&mut world, 0, i % 6 * 15 + 1, Some(corps));
    }
    let mut game = Match::new(world, &[DEFEND, None, None]);
    game.run(6 * tuning::JUDGE_EVERY);
    let mut sizes = std::collections::BTreeMap::new();
    let ours = game.state.divisions.iter();
    for d in ours.filter(|d| d.faction == nation(0)) {
        *sizes.entry(d.army.unwrap()).or_insert(0) += 1;
    }
    assert!(sizes.len() >= 3, "{sizes:?}");
    assert!(
        sizes.values().all(|&n| n <= tuning::CORPS_MOST),
        "{sizes:?}"
    );
}

/// 남는 생산품으로 시설을 짓고 사단을 만든다. 새 사단은 군단에 들어가 국경에 선다.
#[test]
fn products_become_factories_and_divisions_at_the_border() {
    let mut world = strips([6, 6, 6]);
    for unit in &mut world.unit_types {
        unit.raise_cost = 40 * sim::PRODUCT;
        unit.raise_pace = 20 * sim::PRODUCT;
    }
    world
        .rules
        .economy
        .factory_build
        .cost
        .fill(20 * sim::PRODUCT);
    let mut game = Match::new(world, &[DEFEND, DEFEND, DEFEND]);
    let levels = |game: &Match| {
        let ours = game.state.provinces.iter();
        let ours = ours.filter(|p| p.controller == Some(nation(1)));
        ours.map(|p| u32::from(p.factory)).sum::<u32>()
    };
    let before = levels(&game);
    game.run(tuning::LIST_EVERY + 120);
    assert!(levels(&game) > before, "{before} -> {}", levels(&game));
    let ours = game
        .state
        .divisions
        .iter()
        .filter(|d| d.faction == nation(1));
    assert!(ours.clone().count() > 6);
    for d in ours {
        assert!(d.army.is_some(), "{d:?}");
        let at_border = self_border(&game, 1).contains(&d.location);
        assert!(at_border || !d.path.is_empty(), "{d:?}");
    }
}

/// 앞에 앉았던 상대의 참모가 멈춰 둔 일은, 새로 앉은 상대가 차례가 오면 잇는다. 참모의 기억은 저장하지 않지만 목록이 멈춘 것은
/// 일에 적혀 있다.
#[test]
fn a_new_seat_resumes_what_the_last_one_had_paused() {
    let mut world = strips([6, 6, 6]);
    world
        .rules
        .economy
        .factory_build
        .cost
        .fill(300 * sim::PRODUCT);
    let mut game = Match::new(world, &[DEFEND, DEFEND, DEFEND]);
    let paused = |game: &Match| -> Vec<_> {
        let works = game.state.factions[1].works.iter();
        works.filter(|w| w.paused()).map(|w| w.id).collect()
    };
    let mut ticks = 0;
    while paused(&game).is_empty() {
        assert!(ticks < 1000, "멈추는 일이 없다");
        game.tick();
        ticks += 1;
    }
    let before = paused(&game);
    game.opponents[1] = Some(Opponent::of(&game.world, nation(1), Policy::Defend));
    for id in before {
        let mut ticks = 0;
        while paused(&game).contains(&id) {
            assert!(ticks < 300, "{id:?}");
            game.tick();
            ticks += 1;
        }
    }
}

/// 거부된 보내기는 참모가 알고 다음에 따질 때 다시 건다. 모르면 하루 동안 걸린 줄 알고 기다린다.
#[test]
fn a_refused_send_is_given_again() {
    let world = strips([6, 6, 6]);
    for told in [true, false] {
        let mut game = Match::new(world.clone(), &[DEFEND, DEFEND, DEFEND]);
        let mut given = Vec::new();
        for province in &mut game.state.provinces {
            province.stock += 400 * sim::PRODUCT; // 거둘 만큼 쌓여 있다
        }
        // 서버는 아무것도 받지 않는다. 뷰의 시각만 흐른다.
        for tick in 0..12 {
            let mut view = game.view(1);
            view.tick = tick;
            let seat = game.opponents[1].as_mut().unwrap();
            for order in seat.turn(&view) {
                if matches!(order, Order::Send { .. }) {
                    given.push((tick, order.clone()));
                    if told {
                        seat.refused(order);
                    }
                }
            }
        }
        let (first, send) = given.first().expect("보낼 것이 있다").clone();
        let again = given.iter().any(|(t, o)| *t > first && *o == send);
        assert_eq!(again, told, "{given:?}");
    }
}

fn self_border(game: &Match, of: usize) -> BTreeSet<ProvinceId> {
    let faces = |&p: &ProvinceId| {
        let mut beyond = game.world.province(p).edges.iter();
        beyond.any(|e| game.state.controller(e.to) != Some(nation(of)))
    };
    game.land(of).into_iter().filter(faces).collect()
}

/// 지키는 나라는 남의 땅에 들어가지 않는다. 빼앗긴 제 땅만 되찾는다.
#[test]
fn a_defender_takes_back_its_own_land_and_nothing_else() {
    let mut game = Match::new(strips([12, 2, 2]), &[DEFEND, None, None]);
    let home = game.land(0);
    game.run(300);
    assert_eq!(game.land(0), home);
    // 국경의 네 칸을 빼앗긴다. 지키는 사단은 없다.
    let lost: Vec<_> = (1..5).map(|y| y * 15 + 4).collect();
    for d in &mut game.state.divisions {
        if lost.contains(&d.location.index()) {
            d.location = cell(d.location.index() - 2);
            d.path.clear();
            d.progress = 0;
        }
    }
    game.give(&lost, 1);
    game.until_offensive(0, 2 * tuning::JUDGE_EVERY);
    assert_eq!(game.offensive(0).unwrap().goal, Goal::Home);
    for _ in 0..200 {
        game.tick();
        assert!(game.land(0).is_subset(&home));
    }
    assert_eq!(game.land(0), home);
    assert!(game.offensive(0).is_none(), "다 되찾으면 거둔다");
    game.assert_borders_held(0);
}

/// 치는 나라는 한 번에 한 나라를 치고, 그 나라가 지면 다음 나라를 고른다. 치는 동안에도 절반은 남아 국경
/// 전체를 맡는다.
#[test]
fn an_attacker_beats_one_nation_and_then_turns_to_the_next() {
    let mut game = Match::new(strips([2, 24, 2]), &[None, ATTACK, None]);
    let (mut struck, mut checked) = (Vec::new(), 0);
    while !game.state.is_over(&game.world) && game.state.tick < 1500 {
        let before = game.land(1);
        game.tick();
        let Some(Offensive { goal, corps, .. }) = game.offensive(1).cloned() else {
            continue;
        };
        if let Goal::Nation(target) = goal
            && struck.last() != Some(&target)
        {
            let beaten = |f: &FactionId| game.state.factions[f.index()].defeat.is_some();
            assert!(struck.iter().all(beaten), "{struck:?} -> {target:?}");
            struck.push(target);
        }
        let used = |id| corps.iter().any(|&(c, _)| c == id);
        let ours = game.state.divisions.iter();
        let ours: Vec<_> = ours.filter(|d| d.faction == nation(1)).collect();
        let sent = ours.iter().filter(|d| d.army.is_some_and(used)).count();
        assert!(sent * 2 <= ours.len() + 2, "{sent} / {}", ours.len());
        // 이 틱에 얻거나 잃은 칸은 참모가 아직 보지 못했다.
        if game.state.tick.is_multiple_of(10) && game.land(1) == before {
            game.assert_borders_held(1);
            checked += 1;
        }
    }
    assert!(checked > 5, "{checked}");
    assert!(game.state.is_over(&game.world), "{struck:?}");
    assert_eq!(struck.len(), 2);
}

/// 보이는 적이 더 강하면 치지 않는다. 약해지면 친다.
#[test]
fn a_stronger_neighbour_is_left_alone() {
    let mut game = Match::new(strips([0, 8, 30]), &[None, ATTACK, DEFEND]);
    // 0번 나라의 땅은 처음부터 없는 것으로 한다.
    let west: Vec<_> = game.land(0).iter().map(|p| p.index()).collect();
    game.give(&west, 1);
    for _ in 0..300 {
        game.tick();
        assert_eq!(game.offensive(1), None, "틱 {}", game.state.tick);
    }
    let theirs = |d: &sim::Division| d.faction == nation(2);
    let mut kept = 0;
    game.state.divisions.retain(|d| {
        kept += usize::from(theirs(d));
        !theirs(d) || kept <= 2
    });
    game.until_offensive(1, 2 * tuning::JUDGE_EVERY);
    assert_eq!(game.offensive(1).unwrap().goal, Goal::Nation(nation(2)));
}

/// 다른 국경에 강한 적이 서 있으면, 약한 이웃이 있어도 군을 빼 치러 가지 않는다.
#[test]
fn the_border_with_a_strong_neighbour_is_not_stripped() {
    let offensives = |strong: usize| {
        let mut game = Match::new(strips([0, 16, strong]), &[None, ATTACK, DEFEND]);
        game.run(120);
        game.offensive(1).map(|o| o.goal)
    };
    assert_eq!(offensives(36), None);
    let weak = [0, 2].map(|n| Goal::Nation(nation(n)));
    assert!(weak.contains(&offensives(6).unwrap()));
}

/// 치는 힘은 보이는 적의 힘의 문턱을 넘어야 하고, 군의 절반을 넘지 않는다. 문턱에 모자라면 더 보내는 대신
/// 기다린다.
#[test]
fn an_offensive_needs_the_odds_but_never_more_than_its_share() {
    // 국경 여섯 칸에 적이 칸마다 `each`만큼 선 판에서, 군단 셋(사단 24)이 보내는 사단의 수.
    let sent = |each: usize| {
        let mut world = strips([0, 24, 0]);
        for y in 0..6 {
            for _ in 0..each {
                add_division(&mut world, 2, y * 15 + 10, None);
            }
        }
        let mut game = Match::new(world, &[None, ATTACK, None]);
        let west: Vec<_> = game.land(0).iter().map(|p| p.index()).collect();
        game.give(&west, 1);
        for _ in 1..tuning::STANDOFF {
            game.tick();
            if let Some(o) = game.offensive(1) {
                let used = |id| o.corps.iter().any(|&(c, _)| c == id);
                let ours = game.state.divisions.iter();
                return ours.filter(|d| d.army.is_some_and(used)).count();
            }
        }
        0
    };
    // 적이 적으면 한 군단, 많아도 절반까지, 절반으로 모자라면 치지 않는다.
    assert_eq!(sent(0), 8);
    assert_eq!(sent(1), 8);
    assert_eq!(sent(3), 0);
}

/// 꺾인 공세는 거둔다: 군단은 국경의 전선으로 돌아가고, 그 나라를 한동안 다시 치지 않는다.
#[test]
fn a_beaten_offensive_is_called_off_for_a_while() {
    let mut game = Match::new(strips([0, 24, 2]), &[None, ATTACK, None]);
    let west: Vec<_> = game.land(0).iter().map(|p| p.index()).collect();
    game.give(&west, 1);
    game.until_offensive(1, 100);
    let sent = game.offensive(1).unwrap().corps.clone();
    let used = |id| sent.iter().any(|&(c, _)| c == id);
    for d in &mut game.state.divisions {
        if d.army.is_some_and(used) {
            d.strength = 2000;
        }
    }
    game.run(tuning::JUDGE_EVERY);
    assert_eq!(game.offensive(1), None);
    let armies = game.armies(1);
    for (id, _) in &sent {
        let corps = armies.iter().find(|a| a.id == *id).unwrap();
        assert!(
            corps.queue.is_empty() && corps.parent.is_some(),
            "{corps:?}"
        );
    }
    // 병력이 바로 돌아와도 그렇다.
    for d in &mut game.state.divisions {
        d.strength = 10_000;
    }
    for _ in 0..tuning::REST - 2 * tuning::JUDGE_EVERY {
        game.tick();
        assert_eq!(game.offensive(1), None, "틱 {}", game.state.tick);
    }
    game.until_offensive(1, 4 * tuning::JUDGE_EVERY);
}

/// 먼 군단이 걸어가는 동안은 꺾인 것으로 보지 않는다.
#[test]
fn a_long_march_is_not_a_stalled_offensive() {
    let mut world = grid(60, 3, 3, 0);
    for i in 0..16 {
        add_division(&mut world, 0, i % 3 * 60 + 1, None);
    }
    let mut game = Match::new(world, &[ATTACK, None, None]);
    let start = game.land(0).len();
    game.until_offensive(0, 100);
    let began = game.state.tick;
    while game.land(0).len() == start {
        assert!(
            game.offensive(0).is_some(),
            "틱 {}에 거뒀다",
            game.state.tick
        );
        game.tick();
    }
    assert!(
        game.state.tick > began + tuning::STALL,
        "걷는 데 오래 걸리는 판이어야 한다"
    );
}

/// 다른 나라에게 제 땅을 빼앗기고 있으면 치던 것을 거두고 그쪽으로 돌린다.
#[test]
fn an_invasion_calls_the_offensive_off() {
    let mut game = Match::new(strips([2, 24, 2]), &[None, ATTACK, None]);
    game.until_offensive(1, 100);
    let Goal::Nation(target) = game.offensive(1).unwrap().goal else {
        panic!("빼앗긴 땅이 없다")
    };
    // 치고 있지 않은 쪽에서 세로줄 하나를 빼앗긴다.
    let (other, column) = if target == nation(2) { (0, 5) } else { (2, 9) };
    let lost: Vec<_> = (0..6).map(|y| y * 15 + column).collect();
    for d in &mut game.state.divisions {
        if lost.contains(&d.location.index()) {
            d.location = cell(d.location.index() / 15 * 15 + 7);
            d.path.clear();
            d.progress = 0;
        }
    }
    game.give(&lost, other);
    game.run(tuning::JUDGE_EVERY);
    let goal = game.offensive(1).map(|o| o.goal);
    assert_eq!(goal, Some(Goal::Home), "바로 되찾으러 나선다");
    let home = Offensive::clone(game.offensive(1).unwrap());
    assert!(home.area.iter().all(|p| lost.contains(&p.index())));
}

/// 값이 똑같은 두 이웃 가운데 번호가 작은 쪽이 늘 뽑히지 않는다: 우리 다음 번호부터 본다.
#[test]
fn of_two_equal_neighbours_the_lower_number_is_not_favoured() {
    let mut world = strips([0, 24, 0]);
    for p in &mut world.provinces {
        p.factory = 0;
    }
    // 가운데에서 같은 거리에, 같은 크기로.
    for at in [2 * 15 + 2, 2 * 15 + 12, 2 * 15 + 7] {
        world.provinces[at].factory = 2;
    }
    let mut game = Match::new(world, &[None, ATTACK, None]);
    game.until_offensive(1, 100);
    assert_eq!(game.offensive(1).unwrap().goal, Goal::Nation(nation(2)));
}

/// 같은 뷰면 같은 명령이다. 안개 뒤의 적이 어디에 있든, 상대의 재고가 얼마든 달라지지 않는다.
#[test]
fn the_same_views_give_the_same_orders_whatever_the_fog_hides() {
    let mut game = Match::new(strips([12, 18, 6]), &[DEFEND, ATTACK, DEFEND]);
    let mut shadow = Opponent::of(&game.world, nation(1), Policy::Attack);
    let (mut moved, mut given) = (0, 0);
    for _ in 0..400 {
        let view = game.view(1);
        let mut altered = game.state.clone();
        let hidden = |p: ProvinceId| !view.provinces[p.index()].visible;
        for d in altered.divisions.iter_mut().filter(|d| hidden(d.location)) {
            // 보이지 않는 사단을 다른 보이지 않는 칸으로 옮긴다.
            let cells = (0..view.provinces.len()).map(cell);
            let behind: Vec<_> = cells.filter(|&p| hidden(p)).collect();
            d.location = behind[usize::try_from(d.id.0).unwrap() % behind.len()];
            d.org = 1;
            moved += 1;
        }
        for p in &mut altered.provinces {
            if p.controller != Some(nation(1)) {
                p.stock = 12_345;
            }
        }
        let altered = View::build(&game.world, &altered, nation(1));
        let mut twin = game.opponents[1].clone().unwrap();
        let orders = twin.turn(&view);
        assert_eq!(orders, shadow.turn(&altered), "틱 {}", game.state.tick);
        given += orders.len();
        game.tick();
    }
    assert!(moved > 100 && given > 30, "{moved} {given}");
}

/// 가운데의 1번만 치는 나라이고, 서쪽은 처음부터 비어 있다가 1번의 것이 된 판.
fn against_the_east(ours: usize, theirs: usize) -> Match {
    let mut game = Match::new(strips([0, ours, theirs]), &[None, ATTACK, None]);
    let west: Vec<_> = game.land(0).iter().map(|p| p.index()).collect();
    game.give(&west, 1);
    game
}

/// 1번이 공세에 쓰는 사단의 수.
fn sent(game: &Match) -> usize {
    let corps = &game.offensive(1).unwrap().corps;
    let used = |id| corps.iter().any(|&(c, _)| c == id);
    let ours = game.state.divisions.iter();
    ours.filter(|d| d.army.is_some_and(used)).count()
}

fn task_of(game: &Match, id: ArmyId) -> Mission {
    let armies = game.armies(1);
    armies.iter().find(|a| a.id == id).unwrap().queue[0].clone()
}

/// 크게 앞서면 땅 전체를 한꺼번에 친다. 절반은 그래도 남는다.
#[test]
fn an_overwhelming_force_takes_on_the_whole_land() {
    let mut game = against_the_east(48, 1);
    game.until_offensive(1, 100);
    let (id, _) = game.offensive(1).unwrap().corps[0];
    assert!(matches!(task_of(&game, id), Mission::Mainland { .. }));
    assert!(game.offensive(1).unwrap().corps.len() > 1);
    assert!(sent(&game) * 2 <= 48);
}

/// 군단이 하나뿐이면 치면서 국경도 지킨다.
#[test]
fn a_lone_corps_paints_the_border_along_with_the_way() {
    let mut game = against_the_east(8, 0);
    game.until_offensive(1, 100);
    let (id, _) = game.offensive(1).unwrap().corps[0];
    let Mission::Occupy(cells) = task_of(&game, id) else {
        panic!("길을 칠한다")
    };
    let border = self_border(&game, 1);
    assert!(!border.is_empty() && border.iter().all(|p| cells.contains(p)));
}

/// 가둔 땅을 치던 중에 그 땅이 다시 이어지면 작전은 실패한다. 군단은 세워 둔 채로 남지 않고 국경으로
/// 돌아간다.
#[test]
fn a_failed_destroy_lets_its_corps_go() {
    let mut game = Match::new(strips([0, 48, 1]), &[None, ATTACK, None]);
    let west: Vec<_> = game.land(0).iter().map(|p| p.index()).collect();
    game.give(&west, 1);
    // 2번의 것이지만 떨어져 있는 구석. 공장을 더한 것은 본토보다 적지만 가까워서 먼저 친다.
    let pocket = [0, 1, 15, 16, 30, 31];
    game.give(&pocket, 2);
    let east: Vec<_> = game.land(2).iter().map(|p| p.index()).collect();
    for p in east.into_iter().filter(|p| p % 15 >= 10) {
        game.state.provinces[p].factory = if matches!(p, 14 | 74) { 3 } else { 0 };
    }
    for &p in &pocket {
        game.state.provinces[p].factory = if p == 1 { 3 } else { 0 };
    }
    game.until_offensive(1, 100);
    let struck = game.offensive(1).unwrap().corps.clone();
    let pocketed = struck
        .iter()
        .any(|&(id, _)| matches!(task_of(&game, id), Mission::Pocket { .. }));
    assert!(pocketed, "{struck:?}");
    // 가로줄 하나로 본토와 이어진다.
    let row: Vec<_> = (2..10).map(|x| 15 + x).collect();
    game.give(&row, 2);
    // 다시 칠 수도 되찾을 수도 없게 강한 적이 들어선다. 놓아주지 않으면 그대로 서 있게 된다.
    for i in 0..60 {
        let mut d = game.state.divisions[0].clone();
        d.id = sim::DivisionId(1000 + i);
        d.faction = nation(2);
        d.army = None;
        d.path.clear();
        d.progress = 0;
        d.entry = None;
        d.location = cell(row[usize::try_from(i).unwrap() % row.len()]);
        (d.strength, d.org) = (10_000, 1000);
        game.state.divisions.push(d);
    }
    game.run(3 * tuning::JUDGE_EVERY);
    let used = |id| {
        let now = game.offensive(1);
        now.is_some_and(|o| o.corps.iter().any(|&(c, _)| c == id))
    };
    for corps in game.armies(1).iter().filter(|a| !a.field && !used(a.id)) {
        assert!(!corps.independent(), "{corps:?}");
    }
}

/// 칠 곳으로 가는 길이 없어지면 오래 붙들지 않고 거둔다.
#[test]
fn an_offensive_with_no_way_is_given_up_soon() {
    let mut game = against_the_east(24, 1);
    // 국경은 동쪽 띠의 첫 세로줄이고, 제 땅으로 시작한 곳이 아니다.
    let edge: Vec<_> = (0..6).map(|y| y * 15 + 10).collect();
    for d in &mut game.state.divisions {
        if edge.contains(&d.location.index()) {
            d.location = cell(d.location.index() + 3);
        }
    }
    game.give(&edge, 1);
    game.until_offensive(1, 100);
    let was = game.offensive(1).unwrap().clone();
    for d in &mut game.state.divisions {
        if d.faction == nation(1) && d.location.index() % 15 >= 9 {
            d.location = cell(d.location.index() / 15 * 15 + 7);
        }
        if d.faction == nation(1) {
            d.path.clear();
            d.progress = 0;
            d.entry = None;
        }
    }
    game.give(&edge, 0);
    game.run(5 * tuning::JUDGE_EVERY);
    let now = game.offensive(1);
    let same = now.is_some_and(|o| o.planned == was.planned);
    assert!(!same, "{now:?}");
}

/// 한 칸도 얻지 못하는 공세는 나흘 만에 거둔다.
#[test]
fn an_offensive_that_gains_nothing_ends() {
    let mut game = against_the_east(24, 6);
    let fresh = |game: &mut Match| {
        for d in &mut game.state.divisions {
            (d.strength, d.org) = (10_000, 1000);
        }
    };
    game.until_offensive(1, 100);
    let start = game.offensive(1).unwrap().clone();
    while game.offensive(1).is_some() {
        // 아무도 지치지 않으므로 아무도 이기지 못한다. 빈 칸은 바로 되돌린다.
        let land = game.land(1);
        game.tick();
        fresh(&mut game);
        for p in game.land(1).difference(&land).copied().collect::<Vec<_>>() {
            game.state.provinces[p.index()].controller = Some(nation(2));
        }
        assert!(game.state.tick < start.gained + tuning::STALL + 2 * tuning::JUDGE_EVERY);
    }
    assert!(game.state.tick >= start.planned + tuning::STALL);
}

/// 치는 곳에 훨씬 강한 적이 나타나면 힘이 남아 있어도 거둔다.
#[test]
fn an_outmatched_offensive_is_called_off() {
    let mut game = against_the_east(24, 0);
    game.until_offensive(1, 100);
    let goal = game.offensive(1).unwrap().clone();
    let front: Vec<_> = goal
        .area
        .iter()
        .copied()
        .filter(|p| p.index() % 15 >= 10)
        .collect();
    let template = game.state.divisions[0].clone();
    for i in 0..40 {
        let mut d = template.clone();
        d.id = sim::DivisionId(1000 + i);
        d.faction = nation(2);
        d.army = None;
        d.path.clear();
        d.progress = 0;
        d.location = front[usize::try_from(i).unwrap() % front.len()];
        (d.strength, d.org) = (10_000, 1000);
        game.state.divisions.push(d);
    }
    game.run(tuning::JUDGE_EVERY);
    assert_eq!(game.offensive(1), None);
}

/// 지친 군단은 부르지 않는다. 회복하면 나선다.
#[test]
fn a_worn_corps_is_not_sent() {
    let mut game = against_the_east(24, 0);
    for _ in 0..120 {
        for d in &mut game.state.divisions {
            d.strength = 6000;
        }
        game.tick();
        assert_eq!(game.offensive(1), None);
    }
    for d in &mut game.state.divisions {
        d.strength = 10_000;
    }
    game.until_offensive(1, 2 * tuning::JUDGE_EVERY);
}

/// 치고 있는 나라가 되쳐 얻은 것보다 많이 빼앗아 가도 거둔다.
#[test]
fn losing_more_to_the_target_than_it_gives_ends_the_offensive() {
    let mut game = Match::new(strips([0, 24, 0]), &[None, ATTACK, None]);
    let west: Vec<_> = game.land(0).iter().map(|p| p.index()).collect();
    game.give(&west, 1);
    game.until_offensive(1, 100);
    let area = game.offensive(1).unwrap().area.clone();
    let won = area.iter().filter(|p| game.land(1).contains(p)).count();
    assert_eq!(won, 0);
    let lost: Vec<_> = (0..6).map(|y| y * 15 + 9).collect();
    for d in &mut game.state.divisions {
        if d.location.index() % 15 >= 9 {
            d.location = cell(d.location.index() / 15 * 15 + 7);
            d.path.clear();
            d.progress = 0;
            d.entry = None;
        }
    }
    game.give(&lost, 2);
    game.run(tuning::JUDGE_EVERY);
    let goal = game.offensive(1).map(|o| o.goal);
    assert_ne!(goal, Some(Goal::Nation(nation(2))));
}

/// 사단이 있는 군단마다 (번호, 앉은 군단장의 성향).
fn stances(game: &Match, of: usize) -> Vec<(ArmyId, Option<Stance>)> {
    let manned = |id| game.state.divisions.iter().any(|d| d.army == Some(id));
    let corps = game.view(of).armies.into_iter().filter(|a| manned(a.id));
    let people = &game.world.commanders;
    let stance = |a: view::ArmyView| (a.id, a.commander.map(|c| people[c.index()].stance));
    corps.map(stance).collect()
}

/// 치러 나간 군단에는 공격적인 사람, 국경의 군단에는 신중한 사람이 앉는다. 거두면 다시 바뀐다.
#[test]
fn a_corps_gets_the_commander_that_fits_its_duty() {
    let mut world = strips([0, 48, 1]);
    world.commanders = plain_commanders();
    let mut game = Match::new(world, &[None, ATTACK, None]);
    game.run(tuning::SETTLE);
    let seated = stances(&game, 1);
    assert!(seated.len() > 1);
    assert!(seated.iter().all(|&(_, s)| s == Some(Stance::Cautious)));
    game.until_offensive(1, 100);
    game.run(2);
    let out: Vec<_> = game.offensive(1).unwrap().corps.clone();
    for (id, stance) in stances(&game, 1) {
        let sent = out.iter().any(|&(c, _)| c == id);
        let expected = [Stance::Cautious, Stance::Aggressive][usize::from(sent)];
        assert_eq!(stance, Some(expected), "{id:?}");
    }
    // 땅에 하나뿐인 군단은 치면서 국경도 지킨다.
    let mut world = strips([0, 8, 0]);
    world.commanders = plain_commanders();
    let mut game = Match::new(world, &[None, ATTACK, None]);
    game.until_offensive(1, 100);
    game.run(2);
    let stances: Vec<_> = stances(&game, 1).into_iter().map(|(_, s)| s).collect();
    assert_eq!(stances, [Some(Stance::Balanced)]);
}

/// 레포의 군단장은 유형마다 셋이다. 나라마다 사단이 있는 군단에 모두 다른 사람이 앉고, 하는 일이 그대로면 바꾸지 않는다.
#[test]
fn every_corps_of_europe_has_a_commander_and_keeps_it() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let world = data::load(&data, "europe").unwrap();
    let nations = world.factions.len();
    let mut game = Match::new(world, &vec![DEFEND; nations]);
    game.run(tuning::SETTLE);
    let seats = |game: &Match| -> Vec<_> {
        let corps = |of| game.view(of).armies;
        let seat = |a: view::ArmyView| (a.id, a.commander);
        (0..nations).flat_map(corps).map(seat).collect()
    };
    for of in 0..nations {
        let seated = stances(&game, of);
        assert!(seated.iter().all(|(_, s)| s.is_some()), "{seated:?}");
        let cautious = seated.iter().filter(|(_, s)| *s == Some(Stance::Cautious));
        assert_eq!(cautious.count(), seated.len().min(3), "{seated:?}");
    }
    let before = seats(&game);
    game.run(tuning::JUDGE_EVERY + 2);
    assert_eq!(seats(&game), before);
}

/// 되찾을 때는 절반보다 많이 쓰되 다 쓰지는 않는다.
#[test]
fn taking_land_back_leaves_a_share_behind() {
    let mut world = strips([0, 24, 8]);
    world.commanders = plain_commanders();
    let mut game = Match::new(world, &[None, DEFEND, None]);
    game.run(60);
    let lost: Vec<_> = (0..6).flat_map(|y| [y * 15 + 8, y * 15 + 9]).collect();
    for d in &mut game.state.divisions {
        let (row, east) = (d.location.index() / 15, d.faction == nation(2));
        d.location = cell(row * 15 + if east { 8 } else { 6 });
        (d.strength, d.org) = (10_000, 1000);
        d.path.clear();
        d.progress = 0;
        d.entry = None;
    }
    game.give(&lost, 2);
    game.until_offensive(1, 2 * tuning::JUDGE_EVERY);
    assert_eq!(sent(&game), 16);
    // 되찾는 군단은 치면서 지킨다.
    game.run(2);
    let out: Vec<_> = game.offensive(1).unwrap().corps.clone();
    for (id, stance) in stances(&game, 1) {
        let sent = out.iter().any(|&(c, _)| c == id);
        let expected = [Stance::Cautious, Stance::Balanced][usize::from(sent)];
        assert_eq!(stance, Some(expected), "{id:?}");
    }
}

/// 1번의 사단을 앞의 `large`개와 나머지로 몰아 두 군단에 넣는다. 큰 군단이 치는 쪽에 가깝다. 칠 수 있게 된
/// 다음의 첫 판단이 이것을 본다.
fn uneven(total: usize, large: usize) -> (Match, [ArmyId; 2]) {
    let mut game = against_the_east(total, 0);
    while game.state.tick <= tuning::SETTLE {
        assert_eq!(game.offensive(1), None);
        game.tick();
    }
    let corps: BTreeSet<_> = game.state.divisions.iter().filter_map(|d| d.army).collect();
    let two = [0, 1].map(|n| *corps.iter().nth(n).unwrap());
    for (i, d) in game.state.divisions.iter_mut().enumerate() {
        d.army = Some(two[usize::from(i >= large)]);
        d.location = cell(i % 6 * 15 + if i < large { 9 } else { 6 });
        d.path.clear();
        d.progress = 0;
    }
    (game, two)
}

/// 가까운 군단이 군의 거의 전부면 보내지 않는다. 셋에 하나는 남는다.
#[test]
fn a_nation_never_sends_nearly_everything() {
    let (mut game, _) = uneven(11, 8);
    game.until_offensive(1, 4 * tuning::JUDGE_EVERY);
    for _ in 0..60 {
        if game.offensive(1).is_some() {
            assert!(sent(&game) * 3 <= 11 * 2, "{}", sent(&game));
        }
        game.tick();
    }
}

/// 한 군단에 몰려 있으면 고르게 나눈다.
#[test]
fn corps_are_kept_of_like_sizes() {
    let (mut game, two) = uneven(16, 14);
    game.run(4 * tuning::JUDGE_EVERY);
    let [large, small] = two.map(|id| {
        let ours = game.state.divisions.iter();
        ours.filter(|d| d.army == Some(id)).count()
    });
    assert!(large <= 2 * small + 2, "{large} {small}");
}

/// 땅이 갈라지면 조각마다 야전군이 따로 맡는다: 다른 군단의 사단 하나가 처져 있어도 거기 선 군단이 선다.
#[test]
fn land_that_splits_gets_a_field_army_each() {
    let mut game = Match::new(strips([24, 2, 2]), &[DEFEND, None, None]);
    game.run(20);
    let fields = |game: &Match| game.armies(0).iter().filter(|a| a.field).count();
    assert_eq!(fields(&game), 1);
    let cut: Vec<_> = (0..5).map(|x| 3 * 15 + x).collect();
    for d in &mut game.state.divisions {
        if cut.contains(&d.location.index()) {
            d.location = cell(d.location.index() - 15);
            d.path.clear();
            d.progress = 0;
        }
    }
    game.give(&cut, 1);
    // 갈라진 채로 두 판단을 지나게 되찾은 칸은 도로 빼앗는다.
    for _ in 0..2 * tuning::JUDGE_EVERY {
        game.tick();
        game.give(&cut, 1);
        game.assert_borders_held(0);
    }
    assert_eq!(game.pieces(0).len(), 2);
    assert_eq!(fields(&game), 2);
}

/// 한 군단이 떨어진 두 땅에 걸쳐 있으면 한쪽을 다른 군단으로 옮긴다. 두 국경이 모두 맡겨진다.
#[test]
fn a_corps_cut_in_two_becomes_two() {
    let mut world = strips([0, 2, 2]);
    for x in 0..5 {
        world.initial_control[3 * 15 + x] = Some(nation(1));
    }
    let corps = add_army(&mut world, 0, "갈라진 군단");
    for i in 0..11 {
        let row = if i < 6 { 0 } else { 5 };
        add_division(&mut world, 0, row * 15 + i % 3, Some(corps));
    }
    let mut game = Match::new(world, &[DEFEND, None, None]);
    game.run(3 * tuning::JUDGE_EVERY);
    let pieces = game.pieces(0);
    assert_eq!(pieces.len(), 2);
    game.assert_borders_held(0);
    for piece in &pieces {
        let here = game.state.divisions.iter();
        let here = here.filter(|d| piece.contains(&d.location));
        let corps: BTreeSet<_> = here.map(|d| d.army.unwrap()).collect();
        let others = game.state.divisions.iter();
        let mut others = others.filter(|d| d.faction == nation(0) && !piece.contains(&d.location));
        assert!(
            others.all(|d| !corps.contains(&d.army.unwrap())),
            "{corps:?}"
        );
    }
}

/// 늦어서 틱을 건너뛰어 보는 상대도 따진다.
#[test]
fn an_opponent_that_misses_ticks_still_judges() {
    for skip in 0..2 {
        let mut game = against_the_east(24, 0);
        while game.offensive(1).is_none() {
            let seat = game.opponents[1].take();
            if game.state.tick % 2 == skip {
                game.opponents[1] = seat;
                game.tick();
            } else {
                game.tick();
                game.opponents[1] = seat;
            }
            assert!(game.state.tick < 100);
        }
    }
}

/// 1번의 세로줄들을 빼앗는다. 거기 있던 사단은 안쪽으로 물러난다. 칸마다 새 주인의 사단 `guards`개가 선다.
fn seize(
    game: &mut Match,
    columns: std::ops::Range<usize>,
    to: usize,
    guards: usize,
) -> Vec<usize> {
    let cells: Vec<_> = (0..6)
        .flat_map(|y| columns.clone().map(move |x| y * 15 + x))
        .collect();
    seize_cells(game, &cells, to, guards);
    cells
}

fn seize_cells(game: &mut Match, cells: &[usize], to: usize, guards: usize) {
    let template = game.state.divisions[0].clone();
    for d in &mut game.state.divisions {
        if cells.contains(&d.location.index()) {
            d.location = cell(d.location.index() / 15 * 15 + 7);
            d.path.clear();
            d.progress = 0;
            d.entry = None;
        }
    }
    game.give(cells, to);
    for i in 0..cells.len() * guards {
        let mut d = template.clone();
        let next = game.state.divisions.iter().map(|d| d.id.0).max().unwrap() + 1;
        d.id = sim::DivisionId(next);
        d.faction = nation(to);
        d.army = None;
        d.path.clear();
        d.progress = 0;
        d.entry = None;
        d.location = cell(cells[i / guards]);
        (d.strength, d.org) = (10_000, 1000);
        game.state.divisions.push(d);
    }
}

/// 되찾으러 나선 뒤에 더 넓은 곳을 또 빼앗기면 그쪽으로 돌린다.
#[test]
fn a_larger_loss_elsewhere_turns_the_counterattack() {
    let mut game = Match::new(strips([0, 24, 0]), &[None, DEFEND, None]);
    game.run(60);
    seize(&mut game, 9..10, 2, 0);
    game.until_offensive(1, 2 * tuning::JUDGE_EVERY);
    let west = seize(&mut game, 5..7, 0, 0);
    game.run(tuning::JUDGE_EVERY);
    let now = game.offensive(1).unwrap();
    assert!(
        now.area.iter().all(|p| west.contains(&p.index())),
        "{now:?}"
    );
}

/// 다른 곳에 강한 적이 들어서도, 되찾을 수 있는 곳을 되찾던 것은 잇는다.
#[test]
fn a_stronger_enemy_elsewhere_does_not_stop_a_counterattack() {
    let mut game = Match::new(strips([0, 24, 0]), &[None, DEFEND, None]);
    game.run(60);
    let east = seize(&mut game, 9..10, 2, 0);
    game.until_offensive(1, 2 * tuning::JUDGE_EVERY);
    seize(&mut game, 5..6, 0, 8);
    game.run(tuning::JUDGE_EVERY);
    let now = game.offensive(1).expect("되찾던 것을 잇는다");
    assert!(
        now.area.iter().all(|p| east.contains(&p.index())),
        "{now:?}"
    );
}

/// 한 곳이 강한 적에게 막혀 있어도 다른 곳은 되찾으러 나선다.
#[test]
fn each_lost_piece_is_judged_on_its_own() {
    let mut game = Match::new(strips([0, 24, 0]), &[None, DEFEND, None]);
    game.run(60);
    seize(&mut game, 5..6, 0, 4);
    let east = seize(&mut game, 9..10, 2, 0);
    game.until_offensive(1, 2 * tuning::JUDGE_EVERY);
    let now = game.offensive(1).unwrap();
    assert!(
        now.area.iter().all(|p| east.contains(&p.index())),
        "{now:?}"
    );
}

/// 치던 나라를 다시 칠 힘이 모자라면 한동안 기다린다. 바로 다른 나라로 옮겨 가지 않는다.
#[test]
fn the_target_is_kept_for_a_while() {
    let mut game = Match::new(strips([1, 24, 1]), &[None, ATTACK, None]);
    game.until_offensive(1, 100);
    let Goal::Nation(target) = game.offensive(1).unwrap().goal else {
        panic!("빼앗긴 땅이 없다")
    };
    // 맡은 칸을 다 얻은 순간, 그 너머에 강한 적이 선다.
    let area: Vec<_> = game
        .offensive(1)
        .unwrap()
        .area
        .iter()
        .map(|p| p.index())
        .collect();
    game.give(&area, 1);
    let template = game.state.divisions[0].clone();
    let ours = game.land(1);
    let beyond = game.land(target.index()).into_iter().filter(|&p| {
        let mut next = game.world.province(p).edges.iter();
        next.any(|e| ours.contains(&e.to))
    });
    let beyond: Vec<_> = beyond.collect();
    for i in 0..20 {
        let mut d = template.clone();
        d.id = sim::DivisionId(1000 + i);
        d.faction = target;
        d.army = None;
        d.path.clear();
        d.progress = 0;
        d.entry = None;
        d.location = beyond[usize::try_from(i).unwrap() % beyond.len()];
        (d.strength, d.org) = (10_000, 1000);
        game.state.divisions.push(d);
    }
    let done = game.state.tick;
    let mut waited = None;
    while game.state.tick < done + 2 * tuning::PATIENCE {
        game.tick();
        if let Some(o) = game.offensive(1)
            && o.goal != Goal::Nation(target)
        {
            waited = Some(game.state.tick - done);
            break;
        }
    }
    let waited = waited.expect("기다린 다음에는 다른 나라를 친다");
    assert!(waited >= tuning::PATIENCE, "{waited}");
}

/// 사단을 다 잃은 군단을 다시 쓴다. 군단의 자리가 다 찼어도 큰 군단을 나눌 수 있다.
#[test]
fn emptied_corps_are_used_again() {
    let mut world = strips([0, 2, 2]);
    let corps: Vec<_> = (0..Army::MAX_CORPS)
        .map(|n| add_army(&mut world, 0, &format!("군단 {n}")))
        .collect();
    for i in 0..30 {
        add_division(&mut world, 0, i % 6 * 15 + 1, Some(corps[0]));
    }
    let mut game = Match::new(world, &[DEFEND, None, None]);
    game.run(8 * tuning::JUDGE_EVERY);
    let mut sizes = std::collections::BTreeMap::new();
    let ours = game.state.divisions.iter();
    for d in ours.filter(|d| d.faction == nation(0)) {
        *sizes.entry(d.army.unwrap()).or_insert(0) += 1;
    }
    assert!(
        sizes.len() >= 3 && sizes.values().all(|&n| n <= tuning::CORPS_MOST),
        "{sizes:?}"
    );
}

/// 하나뿐인 군단은 절반으로 치므로, 앞의 적도 절반의 힘에 견준다.
#[test]
fn a_lone_corps_is_outmatched_by_half_as_many() {
    let mut game = against_the_east(8, 0);
    game.until_offensive(1, 100);
    assert_eq!(game.offensive(1).unwrap().corps.len(), 1);
    // 다 합친 힘의 0.8배면 군단 전체로는 견디지만 절반으로는 모자란다.
    seize(&mut game, 10..11, 2, 0);
    let template = game.state.divisions[0].clone();
    for i in 0..10 {
        let mut d = template.clone();
        d.id = sim::DivisionId(1000 + i);
        d.faction = nation(2);
        d.army = None;
        d.path.clear();
        d.progress = 0;
        d.entry = None;
        let front = &game.offensive(1).unwrap().area;
        d.location = front[usize::try_from(i).unwrap() % front.len()];
        (d.strength, d.org) = (10_000, 1000);
        game.state.divisions.push(d);
    }
    game.run(tuning::JUDGE_EVERY);
    assert_eq!(game.offensive(1), None);
}

/// 보내는 군단에 견줘 너무 넓은 땅은 한꺼번에 치지 않는다.
#[test]
fn a_vast_land_is_not_taken_on_all_at_once() {
    let mut world = grid(120, 6, 3, 0);
    for i in 0..32 {
        add_division(&mut world, 1, i % 6 * 120 + 78, None);
    }
    let mut game = Match::new(world, &[None, ATTACK, None]);
    game.until_offensive(1, 100);
    let (id, _) = game.offensive(1).unwrap().corps[0];
    assert!(matches!(task_of(&game, id), Mission::Occupy(_)));
}

/// 침공을 받는데 되찾을 힘이 없는 나라는 치러 나서지 않는다. 걸자마자 거둘 공세를 되풀이하지 않는다.
#[test]
fn a_nation_losing_land_it_cannot_retake_starts_no_offensive() {
    let mut game = Match::new(strips([0, 24, 0]), &[None, ATTACK, None]);
    game.run(20);
    // 서쪽 세로줄에 강한 적이 들어선다. 동쪽에는 아무도 없다.
    seize(&mut game, 5..6, 0, 4);
    let lost = game.state.tick;
    while game.state.tick < lost + tuning::ALARM_WINDOW {
        game.tick();
        assert_eq!(game.offensive(1), None, "틱 {}", game.state.tick);
    }
    // 더 빼앗기지 않으면 다시 나선다.
    game.until_offensive(1, 3 * tuning::JUDGE_EVERY);
}

/// 조금씩 계속 밀리는 나라도 그렇다: 거두는 문턱 바로 아래에서 공세를 걸고 다음에 거두기를 되풀이하지
/// 않는다.
#[test]
fn a_nation_pushed_back_cell_by_cell_does_not_start_and_stop() {
    let mut game = Match::new(strips([0, 24, 0]), &[None, ATTACK, None]);
    game.run(20);
    let mut launched = 0;
    for step in 0..12 {
        // 열여덟 틱에 한 칸씩이면 돌아보는 이틀 안에 두 칸과 세 칸을 오간다. 강한 적이 서쪽에서 들어온다.
        let p = step % 6 * 15 + 5 + step / 6;
        seize_cells(&mut game, &[p], 0, 3);
        for _ in 0..18 {
            let before = game.offensive(1).is_some();
            game.tick();
            let now = game.offensive(1).map(|o| o.goal);
            launched += usize::from(!before && matches!(now, Some(Goal::Nation(_))));
        }
    }
    assert_eq!(launched, 0);
}

/// 껐다 켜거나 스레드가 다시 서서 새로 앉은 상대도, 앞의 참모가 재고를 채우느라 멈춰 둔 일을 재고가 비어 있는 동안 그대로 두고
/// 차면 잇는다.
#[test]
fn works_paused_before_a_restart_go_on_after_it() {
    let mut world = strips([6, 6, 6]);
    world
        .rules
        .economy
        .factory_build
        .cost
        .fill(400 * sim::PRODUCT);
    let mut game = Match::new(world, &[None, DEFEND, None]);
    let paused = |game: &Match| -> Vec<_> {
        let works = game.state.factions[1].works.iter();
        works.filter(|w| w.paused()).map(|w| w.id).collect()
    };
    game.run(12);
    assert!(!game.state.factions[1].works.is_empty(), "짓고 있다");
    // 허브가 비면 참모가 하던 일을 멈추고 재고부터 채운다.
    let drain = |game: &mut Match| {
        for p in &mut game.state.provinces {
            p.stock = 0;
        }
    };
    for _ in 0..3 * tuning::JUDGE_EVERY {
        drain(&mut game);
        game.tick();
    }
    let held = paused(&game);
    assert!(!held.is_empty(), "재고를 채우느라 멈췄다");
    // 자리를 지키는 상대는 제 참모가 멈춰 둔 것을 풀지 않는다.
    for _ in 0..2 * tuning::JUDGE_EVERY {
        drain(&mut game);
        game.tick();
        assert_eq!(paused(&game), held);
    }

    game.opponents[1] = Some(Opponent::of(&game.world, nation(1), Policy::Defend));
    for _ in 0..2 * tuning::JUDGE_EVERY {
        drain(&mut game);
        game.tick();
        assert_eq!(paused(&game), held, "새로 앉아도 재고부터 채운다");
    }
    let storage = game.world.rules.economy.hub_storage.clone();
    for p in &mut game.state.provinces {
        p.stock = storage[usize::from(p.hub).max(1) - 1];
    }
    game.run(2 * tuning::JUDGE_EVERY);
    let still = paused(&game);
    let still: Vec<_> = still.iter().filter(|id| held.contains(id)).collect();
    assert!(still.is_empty(), "재고가 찼는데도 멈춰 있다: {still:?}");
}

/// 여섯 칸의 두 나라. 0번에게 넉넉한 공장과 허브와 재고를 준다. 0번에게는 군단도 사단도 없다.
fn without_an_army() -> World {
    let mut world = grid(6, 1, 2, 0);
    world.initial_stock = 1000;
    world.provinces[0].hub = 3;
    world.provinces[0].factory = 3;
    world.provinces[1].factory = 3;
    add_division(&mut world, 1, 5, None);
    world
}

/// 군단도 사단도 없는 나라도 사단을 만들어 군단으로 묶는다.
#[test]
fn a_nation_without_any_army_raises_its_first() {
    for policy in [ATTACK, DEFEND] {
        let mut game = Match::new(without_an_army(), &[policy, None]);
        let troops = |game: &Match| {
            let ours = game.state.divisions.iter();
            let ours = ours.filter(|d| d.faction == nation(0));
            ours.map(|d| d.army).collect::<Vec<_>>()
        };
        let raising = |game: &Match, loose: bool| {
            let works = game.state.factions[0].works.iter();
            let army = works.filter_map(|w| match w.job {
                sim::Job::Raise { army, .. } => Some(army),
                _ => None,
            });
            army.filter(|a| a.is_none() == loose).count()
        };
        let mut most = 0;
        for _ in 0..720 {
            game.tick();
            most = most.max(raising(&game, true));
        }
        let ours = troops(&game);
        assert!(!ours.is_empty(), "{policy:?}: 첫 사단이 없다");
        assert!(ours.iter().all(Option::is_some), "{policy:?}: {ours:?}");
        assert_eq!(most, 1, "{policy:?}: 첫 사단은 하나만 시킨다");
        // 그다음은 자동 생산 목록이 그 군단에 만든다.
        game.run(480);
        let ours = troops(&game);
        assert!(ours.len() > 1, "{policy:?}: {ours:?}");
    }
}

/// 위의 판에, 공장이 없는 따로 떨어진 땅(6)을 0번에게 하나 준다. 거기 허브에는 5,000이 쌓여 있고 본토의 허브(0)에는
/// `home`만 있다.
fn with_an_island(home: i64) -> Match {
    let mut world = without_an_army();
    sim::testkit::add_island(&mut world, 0);
    (world.provinces[6].factory, world.provinces[6].hub) = (0, 3);
    let mut game = Match::new(world, &[ATTACK, None]);
    game.state.provinces[0].stock = home * sim::PRODUCT;
    game.state.provinces[6].stock = 5000 * sim::PRODUCT;
    game
}

/// 0번의 사단이 모두 본토에 있고, 그 수.
fn raised_at_home(game: &Match) -> usize {
    let ours = game
        .state
        .divisions
        .iter()
        .filter(|d| d.faction == nation(0));
    ours.inspect(|d| assert!(d.location < cell(6), "{d:?}"))
        .count()
}

/// 재고가 가장 많아도 만드는 것이 없는 땅에서는 첫 사단을 시키지 않는다. 거기 쌓인 것을 다 쓰면 그대로 굳고, 만드는
/// 중인 것이 있어 본토에서도 시키지 않게 된다.
#[test]
fn the_first_division_is_raised_where_products_are_made() {
    let mut game = with_an_island(100);
    for _ in 0..1800 {
        game.tick();
        for work in &game.state.factions[0].works {
            let island = matches!(work.job, sim::Job::Raise { at, .. } if at == cell(6));
            assert!(!island, "{work:?}");
        }
    }
    assert!(raised_at_home(&game) > 1, "첫 사단 뒤로 이어지지 않는다");
}

/// 만들던 땅이 공장과 갈라졌으면 거두고, 만드는 땅에서 다시 시킨다.
#[test]
fn a_first_division_that_stands_still_is_raised_elsewhere() {
    let mut game = with_an_island(100);
    let raise = Command {
        faction: nation(0),
        order: sim::Order::Raise {
            at: cell(6),
            unit_type: sim::UnitTypeId(0),
            army: None,
            count: 1,
            by: None,
        },
    };
    let begun = game.engine.step(&mut game.state, &[raise]);
    assert!(begun.rejections.is_empty());
    game.run(1800);
    assert!(raised_at_home(&game) > 1, "굳은 일에 매여 있다");
}

/// 바다 건너의 작은 땅에 공장이 하나 있고 허브가 더 차 있어도, 가장 많이 만드는 본토에서 시킨다. 거기서 시키면 그 군단에
/// 넣을 사단도 거기서만 나와, 본토에는 군이 생기지 않는다.
#[test]
fn the_first_division_is_raised_where_the_most_is_made() {
    let mut game = with_an_island(300);
    game.state.provinces[6].factory = 1;
    game.state.provinces[6].stock = 1500 * sim::PRODUCT;
    game.run(1800);
    assert!(raised_at_home(&game) > 1);
}

/// 첫 사단을 거두는 것은 공장 없는 땅에서 아무것도 받지 못할 때뿐이다. 받고 있거나, 멈춰 있거나, 그 땅에 공장이 있거나,
/// 공장과 허브가 함께 있는 다른 땅이 없으면 그대로 둔다.
#[test]
fn a_first_division_is_cancelled_only_when_it_stands_still_for_want_of_a_factory() {
    for (received, paused, island_factory, home_hub, cancelled) in [
        (0, false, 0, 3, true),
        (1000, false, 0, 3, false),
        (0, true, 0, 3, false),
        (0, false, 1, 3, false),
        (0, false, 0, 0, false),
    ] {
        let mut game = with_an_island(100);
        let raise = Command {
            faction: nation(0),
            order: sim::Order::Raise {
                at: cell(6),
                unit_type: sim::UnitTypeId(0),
                army: None,
                count: 1,
                by: None,
            },
        };
        game.engine.step(&mut game.state, &[raise]);
        game.state.provinces[0].hub = home_hub;
        game.state.provinces[6].factory = island_factory;
        let work = &mut game.state.factions[0].works[0];
        work.received = received;
        work.hold = if paused {
            sim::Hold::ByHand
        } else {
            sim::Hold::None
        };
        let (id, view) = (work.id, game.view(0));
        let orders = game.opponents[0].as_mut().unwrap().turn(&view);
        let cancels =
            |o: &sim::Order| matches!(o, sim::Order::CancelWorks { works, .. } if *works == [id]);
        let case = (received, paused, island_factory, home_hub);
        assert_eq!(orders.iter().any(cancels), cancelled, "{case:?}");
        let again = |o: &sim::Order| matches!(o, sim::Order::Raise { .. });
        assert!(!orders.iter().any(again), "{case:?}");
    }
}

/// 만드는 땅의 허브 가운데는 재고가 가장 많은 곳이고, 만드는 땅이 없으면 어디든 재고가 가장 많은 곳이다.
#[test]
fn the_first_division_is_raised_where_the_stock_is_largest() {
    for (factories, stocks, at) in [
        (3, [300, 900, 600], 1),
        (3, [900, 300, 600], 0),
        (0, [300, 600, 900], 2),
    ] {
        let mut world = without_an_army();
        for province in &mut world.provinces[..3] {
            (province.hub, province.factory) = (3, factories);
        }
        let mut game = Match::new(world, &[ATTACK, None]);
        for (index, stock) in stocks.into_iter().enumerate() {
            game.state.provinces[index].stock = stock * sim::PRODUCT;
        }
        let orders = game.opponents[0].as_mut().unwrap().turn(&View::build(
            &game.world,
            &game.state,
            nation(0),
        ));
        let raised: Vec<_> = orders
            .into_iter()
            .filter_map(|o| match o {
                sim::Order::Raise { at, .. } => Some(at),
                _ => None,
            })
            .collect();
        assert_eq!(raised, [cell(at)], "{stocks:?}");
    }
}

/// 1번의 땅에서 동쪽으로 두 칸 떨어진 2번의 땅 한 칸에 1번의 사단이 끊겨 있는 판. 1번은 지키는 나라이고 0번의
/// 땅도 가져 국경이 동쪽에만 있다.
///
/// 군단은 세워 둔 채 시작한다. `ours`는 이어진 땅의 사단, `trapped`는 끊긴 사단의 (수, 조직력), `between`은 사이의 칸마다
/// 선 2번의 사단이다.
fn with_a_pocket(ours: usize, trapped: (usize, i32), between: usize) -> Match {
    let mut world = strips([0, ours, 0]);
    let east = add_army(&mut world, 1, "끊긴 군단");
    for _ in 0..trapped.0 {
        add_division(&mut world, 1, POCKET, Some(east));
    }
    for at in WAY {
        for _ in 0..between {
            add_division(&mut world, 2, at, None);
        }
    }
    for (index, p) in world.provinces.iter_mut().enumerate() {
        if index % 15 >= 10 {
            (p.hub, p.factory) = (0, 0);
        }
        if index % 15 < 5 {
            world.initial_control[index] = Some(nation(1));
        }
    }
    // 2번이 지지 않게 구석에 공장 하나를 남긴다.
    (world.provinces[89].hub, world.provinces[89].factory) = (1, 3);
    world.initial_control[POCKET] = Some(nation(1));
    let mut game = Match::new(world, &[None, DEFEND, None]);
    for d in &mut game.state.divisions {
        if d.location == cell(POCKET) {
            d.org = trapped.1;
        }
    }
    game
}

/// [`with_a_pocket`]의 끊긴 칸과, 이어진 땅에서 거기로 가는 가장 짧은 길. 셋째 가로줄이다.
const POCKET: usize = 2 * 15 + 12;
const WAY: [usize; 2] = [2 * 15 + 10, 2 * 15 + 11];

fn relief(game: &Match) -> Option<&Offensive> {
    game.opponent(1).general().relief()
}

/// `ticks`틱 안에 1번의 땅이 하나로 이어지는가.
fn joins_within(game: &mut Match, ticks: u64) -> bool {
    for _ in 0..ticks {
        if game.pieces(1).len() == 1 {
            return true;
        }
        game.tick();
    }
    false
}

/// 끊긴 사단이 지쳐 스스로 나오지 못하면 밖에서 그 길만 열고, 이으면 거둔다. 적이 선 칸은 돌아간다.
#[test]
fn a_weary_pocket_is_opened_from_outside() {
    let around = vec![15 + 10, 15 + 11, 15 + 12];
    for (between, way) in [(0, WAY.to_vec()), (1, around)] {
        let mut game = with_a_pocket(24, (2, 100), between);
        game.run(2 * tuning::JUDGE_EVERY);
        let going = relief(&game).expect("구하러 나선다").clone();
        let area: Vec<_> = going.area.iter().map(|p| p.index()).collect();
        assert_eq!(area, way);
        let pocket = game.state.divisions.iter();
        let mut pocket = pocket.filter(|d| d.location == cell(POCKET));
        assert!(pocket.all(|d| going.corps.iter().all(|c| d.army != Some(c.0))));
        assert!(joins_within(&mut game, 150));
        game.run(2 * tuning::JUDGE_EVERY);
        assert_eq!(relief(&game), None);
        // 지키는 나라는 그 길 말고 다른 남의 땅을 얻지 않는다.
        assert_eq!(game.land(1).len(), 60 + 1 + way.len());
    }
}

/// 길에 선 적이 강하거나, 사이가 너무 멀거나, 끊긴 땅에 허브가 있으면 나서지 않는다. 그 하나씩을 되돌리면 나선다.
#[test]
fn a_pocket_is_left_when_it_cannot_or_need_not_be_opened() {
    let starts = |game: &mut Match| {
        (0..60).any(|_| {
            game.tick();
            relief(game).is_some()
        })
    };
    assert!(starts(&mut with_a_pocket(8, (2, 100), 1)));
    assert!(!starts(&mut with_a_pocket(8, (2, 100), 6)), "강한 적");

    let mut far = with_a_pocket(8, (2, 100), 0);
    let (near, away) = (cell(POCKET), cell(POCKET + 2));
    far.give(&[POCKET], 2);
    far.give(&[POCKET + 2], 1);
    for d in far
        .state
        .divisions
        .iter_mut()
        .filter(|d| d.location == near)
    {
        d.location = away;
    }
    assert!(!starts(&mut far), "네 칸 떨어진 곳");

    let mut fed = with_a_pocket(8, (2, 100), 0);
    fed.state.provinces[POCKET].hub = 1;
    assert!(!starts(&mut fed), "허브가 있는 곳");
    fed.state.provinces[POCKET].hub = 0;
    assert!(starts(&mut fed));

    let mut dry = with_a_pocket(8, (2, 100), 0);
    for p in &mut dry.state.provinces {
        if p.controller == Some(nation(1)) {
            (p.hub, p.factory) = (0, 0);
        }
    }
    assert!(!starts(&mut dry), "이어 봐야 보급이 없다");
}

/// 갇힌 사단이 없어지면 거둔다. 길에 강한 적이 들어서도 거두고, 그때는 한동안 다시 나서지 않는다.
#[test]
fn a_relief_is_called_off_when_it_is_pointless_or_beaten() {
    let begun = || {
        let mut game = with_a_pocket(8, (2, 100), 0);
        for _ in 0..2 * tuning::JUDGE_EVERY {
            if relief(&game).is_some() {
                return game;
            }
            game.tick();
        }
        panic!("구하러 나서지 않는다")
    };
    let mut lost = begun();
    let pocket = cell(POCKET);
    lost.state.divisions.retain(|d| d.location != pocket);
    lost.run(tuning::JUDGE_EVERY);
    assert_eq!(relief(&lost), None);

    let mut beaten = begun();
    let known: Vec<_> = beaten.state.divisions.iter().map(|d| d.id).collect();
    // 우리 국경에서 보이는, 길의 첫 칸이다.
    seize_cells(&mut beaten, &WAY[..1], 2, 20);
    beaten.run(tuning::JUDGE_EVERY);
    assert_eq!(relief(&beaten), None);
    // 적이 다시 비켜도 쉬는 동안은 기다린다.
    beaten.state.divisions.retain(|d| known.contains(&d.id));
    let since = beaten.state.tick;
    while relief(&beaten).is_none() {
        beaten.give(&WAY, 2);
        beaten.tick();
        assert!(beaten.state.tick < since + 2 * tuning::REST);
    }
    assert!(beaten.state.tick >= since + tuning::REST - tuning::JUDGE_EVERY);
}

/// 밖에서 열 힘이 없으면 안의 성한 군단이 모두 뚫고 나온다. 지친 군단은 나서지 않는다.
#[test]
fn a_fresh_pocket_breaks_out_when_nobody_can_come() {
    for (org, goes) in [(1000, true), (500, false)] {
        let mut game = with_a_pocket(1, (6, org), 1);
        let mut inside = game.state.divisions.iter();
        let corps = inside.find(|d| d.location == cell(POCKET)).unwrap().army;
        game.run(2 * tuning::JUDGE_EVERY);
        assert_eq!(relief(&game).is_some(), goes, "조직력 {org}");
        if goes {
            let going = relief(&game).unwrap();
            assert_eq!(
                going.corps.iter().map(|c| Some(c.0)).collect::<Vec<_>>(),
                [corps]
            );
            assert!(joins_within(&mut game, 150));
        }
    }
}

/// 남의 나라를 치는 동안에도 다른 군단으로 구하러 간다. 어느 쪽을 먼저 벌였든 한 군단을 함께 쓰지 않는다: 나머지가
/// 지쳤으면 나중 것은 벌이지 않는다.
#[test]
fn a_pocket_is_opened_while_another_offensive_goes_on() {
    for (relief_first, others_are_worn) in
        [(true, false), (true, true), (false, false), (false, true)]
    {
        let mut game = with_a_pocket(24, (2, 100), 0);
        game.opponents[1] = Some(Opponent::of(&game.world, nation(1), Policy::Attack));
        let mut together = 0;
        // 국경을 세운 다음 치러 나설 때를 지나도록 본다.
        for _ in 0..2 * tuning::SETTLE {
            let general = game.opponent(1).general();
            let struck = general.offensive().is_some();
            let all = general.relief().into_iter().chain(general.offensive());
            let out: Vec<_> = all.flat_map(|o| o.corps.clone()).collect();
            // 허브가 있는 동안은 끊긴 땅이 아니다.
            game.state.provinces[POCKET].hub = u8::from(!relief_first && !struck);
            for d in &mut game.state.divisions {
                if out.iter().any(|c| d.army == Some(c.0)) {
                    // 먼저 끝나지 않게 붙들어 둔다.
                    d.progress = 0;
                } else if others_are_worn && !out.is_empty() {
                    d.strength = 6000;
                }
            }
            game.tick();
            let (Some(relief), Some(offensive)) = (relief(&game), game.offensive(1)) else {
                continue;
            };
            together += 1;
            for (id, _) in &relief.corps {
                assert!(offensive.corps.iter().all(|c| c.0 != *id), "{id:?}");
            }
        }
        assert_eq!(
            together > 0,
            !others_are_worn,
            "구하기가 먼저 {relief_first}"
        );
    }
}

/// 꺾인 나라 말고 이웃이 없으면 쉬고 나서 그 나라를 다시 친다. 다른 이웃이 있으면 그리로 눈을 돌린다.
#[test]
fn a_beaten_nation_comes_back_to_its_only_neighbour() {
    for (other, next) in [(false, 2), (true, 0)] {
        let mut game = against_the_east(24, 2);
        game.until_offensive(1, 100);
        assert_eq!(game.offensive(1).unwrap().goal, Goal::Nation(nation(2)));
        if other {
            game.give(&[0, 15, 30, 45, 60, 75], 0);
        }
        wear_out_the_offensive(&mut game);
        let beaten = game.state.tick;
        game.until_offensive(1, tuning::REST + 3 * tuning::JUDGE_EVERY);
        assert!(game.state.tick >= beaten + tuning::REST - tuning::JUDGE_EVERY);
        assert_eq!(game.offensive(1).unwrap().goal, Goal::Nation(nation(next)));
    }
}

/// 1번의 공세를 꺾고, 병력은 바로 되돌린다.
fn wear_out_the_offensive(game: &mut Match) {
    let sent = game.offensive(1).unwrap().corps.clone();
    let used = |d: &sim::Division| sent.iter().any(|c| d.army == Some(c.0));
    for d in game.state.divisions.iter_mut().filter(|d| used(d)) {
        d.strength = 2000;
    }
    game.run(tuning::JUDGE_EVERY);
    assert_eq!(game.offensive(1), None);
    for d in &mut game.state.divisions {
        d.strength = 10_000;
    }
}

/// 1번의 땅 안에 끊긴 2번의 칸.
const RINGED: usize = 2 * 15 + 3;

/// 서쪽 두 띠가 1번의 땅이고, 그 안에 2번의 사단 `trapped`개가 끊겨 있다. 동쪽 국경의 바로 너머에는 2번의
/// 사단이 칸마다 `beyond`개 있다. 1번은 치는 나라다.
fn with_a_ring(ours: usize, trapped: usize, beyond: usize) -> Match {
    let mut world = strips([0, ours, 0]);
    for (index, owner) in world.initial_control.iter_mut().enumerate() {
        if index % 15 < 5 {
            *owner = Some(nation(1));
        }
    }
    for _ in 0..trapped {
        add_division(&mut world, 2, RINGED, None);
    }
    for y in 0..6 {
        for _ in 0..beyond {
            add_division(&mut world, 2, y * 15 + 10, None);
        }
    }
    world.initial_control[RINGED] = Some(nation(2));
    let p = &mut world.provinces[RINGED];
    (p.hub, p.factory) = (0, 0);
    Match::new(world, &[None, ATTACK, None])
}

fn pocket(game: &Match) -> Option<&Offensive> {
    game.opponent(1).general().pocket()
}

fn closes_in_within(game: &mut Match, ticks: u64) -> bool {
    (0..ticks).any(|_| {
        game.tick();
        pocket(game).is_some()
    })
}

/// 다른 국경에 큰 적이 서 있어 남의 나라를 치러 나서지 못해도, 끊긴 적은 친다. 없애면 거기서 끝난다.
#[test]
fn a_ringed_foe_is_struck_whatever_stands_on_the_other_border() {
    let mut game = with_a_ring(24, 2, 12);
    game.run(tuning::SETTLE - 1);
    assert_eq!(pocket(&game), None, "국경부터 세운다");
    assert!(closes_in_within(&mut game, 2 * tuning::JUDGE_EVERY));
    assert_eq!(pocket(&game).unwrap().area, [cell(RINGED)]);
    let sent: usize = {
        let corps = &pocket(&game).unwrap().corps;
        let ours = game.state.divisions.iter();
        ours.filter(|d| corps.iter().any(|c| d.army == Some(c.0)))
            .count()
    };
    assert!(sent * 1000 <= 24 * tuning::SHARE, "{sent}");
    for _ in 0..200 {
        assert_eq!(game.offensive(1), None, "큰 적은 치지 않는다");
        game.tick();
    }
    assert_eq!(game.state.controller(cell(RINGED)), Some(nation(1)));
    assert_eq!(pocket(&game), None);
}

/// 보급이 나오는 땅, 아무도 보이지 않는 땅, 센 적이 선 땅은 끊긴 적으로 치지 않는다. 지키는 나라도 나서지 않는다.
#[test]
fn a_ring_is_closed_only_on_a_foe_it_can_beat() {
    let ticks = tuning::SETTLE + 60;
    assert!(closes_in_within(&mut with_a_ring(24, 2, 12), ticks));
    assert!(
        !closes_in_within(&mut with_a_ring(24, 0, 12), ticks),
        "빈 땅"
    );
    assert!(
        !closes_in_within(&mut with_a_ring(24, 9, 12), ticks),
        "센 적"
    );
    let mut fed = with_a_ring(24, 2, 12);
    fed.state.provinces[RINGED].hub = 1;
    assert!(!closes_in_within(&mut fed, ticks), "허브가 있는 곳");
    let mut defending = with_a_ring(24, 2, 12);
    defending.opponents[1] = Some(Opponent::of(&defending.world, nation(1), Policy::Defend));
    assert!(!closes_in_within(&mut defending, ticks), "지키는 나라");
}

/// 끊긴 적이 다시 이어지거나, 다른 데서 제 땅을 빼앗기면 거둔다. 빼앗긴 것과 꺾인 것은 한동안 쉰다.
#[test]
fn closing_in_stops_when_the_ring_opens_or_the_front_gives_way() {
    let begun = || {
        let mut game = with_a_ring(24, 2, 12);
        assert!(closes_in_within(&mut game, tuning::SETTLE + 12));
        game
    };
    let rests = |game: &mut Match| {
        let since = game.state.tick;
        while pocket(game).is_none() {
            // 그동안 아무도 싸우지 않게 붙들어 둔다.
            for d in &mut game.state.divisions {
                (d.progress, d.strength, d.org) = (0, 10_000, 1000);
            }
            game.tick();
            assert!(game.state.tick < since + 2 * tuning::REST);
        }
        assert!(game.state.tick + tuning::JUDGE_EVERY >= since + tuning::REST);
    };
    let mut opened = begun();
    opened.state.provinces[RINGED].hub = 1;
    opened.run(tuning::JUDGE_EVERY);
    assert_eq!(pocket(&opened), None);
    // 다시 끊기면 바로 나선다.
    opened.state.provinces[RINGED].hub = 0;
    assert!(closes_in_within(&mut opened, 2 * tuning::JUDGE_EVERY));

    let mut losing = begun();
    let lost = [9, 24, 39];
    let known: Vec<_> = losing.state.divisions.iter().map(|d| d.id).collect();
    seize_cells(&mut losing, &lost, 2, 1);
    losing.run(tuning::JUDGE_EVERY);
    assert_eq!(pocket(&losing), None);
    losing.state.divisions.retain(|d| known.contains(&d.id));
    losing.give(&lost, 1);
    rests(&mut losing);

    let mut beaten = begun();
    let known: Vec<_> = beaten.state.divisions.iter().map(|d| d.id).collect();
    seize_cells(&mut beaten, &[RINGED], 2, 30);
    beaten.run(tuning::JUDGE_EVERY);
    assert_eq!(pocket(&beaten), None);
    beaten.state.divisions.retain(|d| known.contains(&d.id));
    rests(&mut beaten);
}

/// 끊긴 적을 치는 군단은 하던 공세의 군단이 아니고, 그 뒤에 벌이는 공세도 그 군단을 부르지 않는다: 군단
/// 하나 말고는 다 지쳤으면 둘을 함께 벌이지 못한다.
#[test]
fn closing_in_goes_on_beside_another_offensive() {
    for (ring_first, others_are_worn) in
        [(true, false), (true, true), (false, false), (false, true)]
    {
        let mut game = with_a_ring(32, 2, 0);
        game.run(3 * tuning::JUDGE_EVERY);
        let ours = game.state.divisions.iter();
        let fresh = ours.filter(|d| d.faction == nation(1)).find_map(|d| d.army);
        assert!(fresh.is_some());
        let mut together = 0;
        for _ in 0..2 * tuning::SETTLE {
            let general = game.opponent(1).general();
            let struck = general.offensive().is_some();
            let all = general.pocket().into_iter().chain(general.offensive());
            let out: Vec<_> = all.flat_map(|o| o.corps.clone()).collect();
            // 허브가 있는 동안은 끊긴 땅이 아니다.
            game.state.provinces[RINGED].hub = u8::from(!ring_first && !struck);
            for d in &mut game.state.divisions {
                if out.iter().any(|c| d.army == Some(c.0)) {
                    // 먼저 끝나지 않게 붙들어 둔다.
                    d.progress = 0;
                } else if others_are_worn && d.faction == nation(1) && d.army != fresh {
                    d.strength = 6000;
                }
            }
            game.tick();
            let (Some(ring), Some(other)) = (pocket(&game), game.offensive(1)) else {
                continue;
            };
            together += 1;
            for (id, _) in &ring.corps {
                assert!(other.corps.iter().all(|c| c.0 != *id), "{id:?}");
            }
        }
        assert_eq!(
            together > 0,
            !others_are_worn,
            "끊긴 적이 먼저 {ring_first}"
        );
    }
}

/// 끊긴 제 사단을 구할 때도 끊긴 적을 치는 군단은 부르지 않는다: 그 군단 말고는 다 지쳤으면 구하러 나서지 않는다.
#[test]
fn a_relief_leaves_the_corps_that_closes_in() {
    for others_are_worn in [false, true] {
        let mut world = with_a_ring(32, 2, 0).world;
        let cut_off = add_army(&mut world, 1, "끊긴 군단");
        for _ in 0..2 {
            add_division(&mut world, 1, POCKET, Some(cut_off));
        }
        world.initial_control[POCKET] = Some(nation(1));
        world.provinces[POCKET].factory = 0;
        let mut game = Match::new(world, &[None, ATTACK, None]);
        game.run(3 * tuning::JUDGE_EVERY);
        let mut ours = game.state.divisions.iter();
        let fresh = ours.find(|d| d.faction == nation(1)).unwrap().army;
        assert!(fresh.is_some());
        let mut together = 0;
        for _ in 0..2 * tuning::SETTLE {
            // 끊긴 적을 치러 나선 다음에 제 사단이 끊긴다. 허브가 있는 동안은 끊긴 땅이 아니다.
            game.state.provinces[POCKET].hub = u8::from(pocket(&game).is_none());
            for d in &mut game.state.divisions {
                // 먼저 끝나지 않게 붙들어 둔다.
                d.progress = 0;
                if d.location == cell(POCKET) {
                    d.org = 100;
                } else if others_are_worn && d.faction == nation(1) && d.army != fresh {
                    d.strength = 6000;
                }
            }
            game.tick();
            let (Some(ring), Some(relief)) = (pocket(&game), relief(&game)) else {
                continue;
            };
            together += 1;
            for (id, _) in &ring.corps {
                assert!(relief.corps.iter().all(|c| c.0 != *id), "{id:?}");
            }
        }
        assert_eq!(together > 0, !others_are_worn, "{together}");
    }
}

/// 빼앗긴 제 땅에 갇힌 적은 한 공세만 맡는다: 되찾으러 간 곳에 또 가지 않고, 끊긴 적을 치러 간 곳을 되찾으러 또
/// 나서지 않는다.
#[test]
fn a_ring_on_lost_land_is_one_offensive() {
    for hub in [0, 1] {
        let mut world = with_a_ring(24, 0, 2).world;
        world.initial_control[RINGED] = Some(nation(1));
        let mut game = Match::new(world, &[None, ATTACK, None]);
        game.run(tuning::SETTLE + tuning::JUDGE_EVERY);
        seize_cells(&mut game, &[RINGED], 2, 2);
        // 허브가 있으면 끊긴 땅이 아니라 되찾으러 간다. 나선 다음에 끊긴다.
        game.state.provinces[RINGED].hub = hub;
        let (mut closed, mut struck) = (false, false);
        for _ in 0..6 * tuning::JUDGE_EVERY {
            for d in &mut game.state.divisions {
                d.progress = 0;
            }
            game.tick();
            let home = |o: &Offensive| o.goal == Goal::Home;
            let retakes = game.offensive(1).is_some_and(home);
            if retakes {
                game.state.provinces[RINGED].hub = 0;
            }
            assert!(pocket(&game).is_none() || !retakes);
            closed |= pocket(&game).is_some();
            struck |= retakes;
        }
        assert_eq!((closed, struck), (hub == 0, hub == 1));
    }
}

/// 다른 데서 제 땅을 빼앗기는 동안에는 끊긴 적을 치러 나서지 않는다.
#[test]
fn a_nation_losing_land_does_not_close_in() {
    for (lost, goes) in [(&[9][..], true), (&[9, 24][..], false)] {
        let mut game = with_a_ring(24, 2, 12);
        game.run(tuning::SETTLE - tuning::JUDGE_EVERY);
        seize_cells(&mut game, lost, 2, 12);
        assert_eq!(closes_in_within(&mut game, 40), goes, "{lost:?}");
    }
}

/// 하나뿐인 전선에서 서로 오래 서 있으면 남길 군을 따지지 않고 다 부른다. 그래도 힘의 비는 되어야 한다. 이웃이 또
/// 있으면 남긴다.
#[test]
fn a_standoff_on_the_only_front_is_broken_with_everything() {
    for (beyond, other, goes) in STANDOFFS {
        let mut world = with_a_ring(24, 0, beyond).world;
        world.initial_control[RINGED] = Some(nation(1));
        if other {
            world.initial_control[0] = Some(nation(0));
            for _ in 0..12 {
                add_division(&mut world, 0, 0, None);
            }
        }
        let mut game = Match::new(world, &[None, ATTACK, None]);
        game.run(tuning::STANDOFF - 1);
        assert_eq!(game.offensive(1), None, "적이 칸마다 {beyond}");
        let mut struck = false;
        for _ in 0..tuning::STANDOFF {
            game.tick();
            if let Some(offensive) = game.offensive(1) {
                assert_eq!(offensive.goal, Goal::Nation(nation(2)));
                struck = true;
            }
        }
        assert_eq!(struck, goes, "적이 칸마다 {beyond}, 다른 이웃 {other}");
    }
}

/// 오래 서 있다가 다 부를 때도 힘의 비가 되면 거기서 그만 부른다: 군단 넷 가운데 셋으로 되면 하나는 남는다.
#[test]
fn a_standoff_is_broken_with_no_more_than_it_takes() {
    let mut world = with_a_ring(32, 0, 3).world;
    world.initial_control[RINGED] = Some(nation(1));
    let mut game = Match::new(world, &[None, ATTACK, None]);
    game.run(tuning::STANDOFF - 1);
    assert_eq!(game.offensive(1), None);
    game.until_offensive(1, 3 * tuning::JUDGE_EVERY);
    let sent = &game.offensive(1).unwrap().corps;
    let ours = |d: &&sim::Division| d.faction == nation(1);
    let all: BTreeSet<_> = (game.state.divisions.iter().filter(ours))
        .filter_map(|d| d.army)
        .collect();
    assert_eq!((sent.len(), all.len()), (3, 4));
}

/// 서 있던 동안은 우리 땅이 바뀌거나 공세가 끝난 때부터 다시 세고, 지키다가 깨어난 나라는 깨어난 때부터 센다.
#[test]
fn a_standoff_is_counted_from_the_last_move() {
    let start = |policy| {
        let mut world = with_a_ring(24, 0, 3).world;
        world.initial_control[RINGED] = Some(nation(1));
        Match::new(world, &[None, Some(policy), None])
    };
    // 다음 공세까지 기다린 틱. 그동안 아무도 싸우거나 지치지 않는다.
    let waits = |game: &mut Match| {
        let since = game.state.tick;
        while game.offensive(1).is_none() {
            hold(game);
            assert!(game.state.tick < since + 2 * tuning::STANDOFF);
        }
        game.state.tick - since
    };
    let whole = tuning::STANDOFF - tuning::JUDGE_EVERY..tuning::STANDOFF + 3 * tuning::JUDGE_EVERY;

    let mut woken = start(Policy::AttackFrom(200));
    woken.run(200);
    assert!(whole.contains(&waits(&mut woken)), "깨어난 다음");

    let mut gained = start(Policy::Attack);
    gained.run(90);
    // 적의 뒤에 있는 칸 하나가 우리 것이 된다.
    gained.give(&[14], 1);
    assert!(whole.contains(&waits(&mut gained)), "땅이 바뀐 다음");

    // 한 칸도 얻지 못한 공세가 꺾인다.
    while gained.offensive(1).is_some() {
        hold(&mut gained);
    }
    assert!(whole.contains(&waits(&mut gained)), "꺾인 다음");
}

/// 한 틱을 돌리되, 아무도 걷거나 지치지 않는다.
fn hold(game: &mut Match) {
    for d in &mut game.state.divisions {
        (d.progress, d.strength, d.org) = (0, 10_000, 1000);
    }
    game.tick();
}

/// 국경 너머 칸마다의 적, 다른 이웃이 있는가, 닷새 뒤에 나서는가.
const STANDOFFS: [(usize, bool, bool); 3] = [(3, false, true), (3, true, false), (8, false, false)];

/// 여럿이 갇혔으면 많이 갇힌 곳부터다. 제 사단을 구할 때도 끊긴 적을 칠 때도 같다.
#[test]
fn the_larger_pocket_comes_first() {
    let (small, large) = (RINGED, 4 * 15 + 1);
    for (few, many) in [(small, large), (large, small)] {
        let mut game = with_a_ring(24, 0, 12);
        let mut own = with_a_pocket(24, (0, 100), 0);
        own.give(&[POCKET], 2);
        // 끊긴 칸 둘은 셋째와 다섯째 가로줄이다.
        let row = |p: usize| p / 15 * 15 + 12;
        for (at, count) in [(few, 1), (many, 3)] {
            for (game, at, whose) in [(&mut game, at, 2), (&mut own, row(at), 1)] {
                (
                    game.state.provinces[at].hub,
                    game.state.provinces[at].factory,
                ) = (0, 0);
                seize_cells(game, &[at], whose, count);
            }
        }
        for d in &mut own.state.divisions {
            if d.location.index() % 15 == 12 {
                d.org = 100;
            }
        }
        assert!(closes_in_within(&mut game, tuning::SETTLE + 12));
        assert_eq!(pocket(&game).unwrap().area, [cell(many)]);
        own.run(3 * tuning::JUDGE_EVERY);
        let way = &relief(&own).expect("구하러 나선다").area;
        assert!(way.contains(&cell(row(many) - 1)), "{way:?}");
    }
}

/// 구하러 가던 길목을 잃은 것은 꺾인 것이 아니다. 다른 길이 있으면 쉬지 않고 그리로 간다.
#[test]
fn a_relief_that_lost_its_way_takes_another() {
    let mut game = with_a_pocket(24, (2, 100), 0);
    game.run(2 * tuning::JUDGE_EVERY);
    let area = relief(&game).unwrap().area.clone();
    assert_eq!(area, WAY.map(cell));
    // 길이 닿은 우리 칸에 적이 들어선다. 위아래의 가로줄은 그대로다.
    seize_cells(&mut game, &[2 * 15 + 9], 2, 1);
    let lost = game.state.tick;
    let turned = |game: &Match| relief(game).is_some_and(|r| r.area != area);
    while !turned(&game) {
        game.tick();
        assert!(game.state.tick < lost + tuning::REST / 2);
    }
}
