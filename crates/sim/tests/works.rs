//! 짓고 만드는 일과 생산품을 받는 차례(docs/economy.md §7, §8). 이슈 #37 §27.5의 검사와, §27.1,
//! §27.3, §27.4 가운데 완공과 손으로 정한 순위에 걸린 것이다.
#![allow(clippy::unwrap_used)]

use sim::economy::Reach;
use sim::testkit::{
    add_army, add_division, add_rail, edge, empty_world, faction, grid, province, sample_commanders,
};
use sim::{
    ArmyId, Assignment, Build, Claimant, Command, DivisionId, Engine, Entry, FactionId, Job, Order,
    PRODUCT, ProvinceId, RejectReason, Shortage, SplitMix64, State, UnitTypeId, Work, WorkId,
    World,
};

fn side(index: usize) -> FactionId {
    FactionId::from_index(index)
}

fn p(index: usize) -> ProvinceId {
    ProvinceId::from_index(index)
}

/// 한 줄로 이은 칸. 글자는 처음 주인이다. 허브, 생산 시설, 재고는 없다.
fn line(owners: &str) -> World {
    let mut world = empty_world("works");
    world.factions = vec![
        faction("a".into(), "A".into()),
        faction("b".into(), "B".into()),
    ];
    for (i, owner) in owners.bytes().enumerate() {
        let mut cell = province(format!("c{i:02}"));
        if i > 0 {
            cell.edges.push(edge(i - 1));
        }
        if i + 1 < owners.len() {
            cell.edges.push(edge(i + 1));
        }
        world.provinces.push(cell);
        world
            .initial_control
            .push(Some(side(usize::from(owner - b'0'))));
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
        let state = engine.initial_state(1);
        Self { engine, state }
    }

    /// 허브가 칸 0에 있고 재고가 가득한 한 줄.
    fn rich(owners: &str) -> Self {
        let mut world = line(owners);
        world.provinces[0].hub = 5;
        let mut g = Self::new(world);
        g.set_stock(0, 15_000);
        g
    }

    fn step(&mut self, orders: &[Order]) {
        assert_eq!(self.try_step(0, orders), []);
    }

    /// 한 틱. 생산품이 생기거나 사라지지 않았는지도 본다.
    fn try_step(&mut self, faction: usize, orders: &[Order]) -> Vec<RejectReason> {
        let stocks = |s: &State| s.provinces.iter().map(|p| p.stock).sum::<i64>();
        let before = stocks(&self.state);
        let commands: Vec<_> = orders
            .iter()
            .cloned()
            .map(|order| Command {
                faction: side(faction),
                order,
            })
            .collect();
        let result = self.engine.step(&mut self.state, &commands);
        assert_eq!(result.approximated, []);
        self.state.check(self.engine.world()).unwrap();
        let mut left = before;
        for f in &self.state.factions {
            left += f.gathered - f.repaired - f.built - f.mustered - f.wasted;
        }
        assert_eq!(stocks(&self.state), left, "tick {}", self.state.tick);
        result.rejections.iter().map(|r| r.reason).collect()
    }

    fn run(&mut self, ticks: usize) {
        for _ in 0..ticks {
            self.step(&[]);
        }
    }

    fn set_stock(&mut self, at: usize, products: i64) {
        self.state.provinces[at].stock = products * PRODUCT;
    }

    fn stock(&self, at: usize) -> i64 {
        self.state.provinces[at].stock / PRODUCT
    }

    fn factory(&self, at: usize) -> (u8, i64) {
        let p = &self.state.provinces[at];
        (p.factory, p.factory_work / PRODUCT)
    }

    fn rail(&self, a: usize, b: usize) -> Option<(u8, i64)> {
        let rail = self.state.rails.iter().find(|r| (r.a, r.b) == (p(a), p(b)));
        rail.map(|r| (r.level, r.work / PRODUCT))
    }

    fn works(&self) -> &[Work] {
        &self.state.factions[0].works
    }

    /// 일마다 지난 틱에 받은 양.
    fn received(&self) -> Vec<i64> {
        self.works().iter().map(|w| w.received / PRODUCT).collect()
    }

    fn built(&self) -> i64 {
        self.state.factions[0].built / PRODUCT
    }

    fn d(&self, id: u32) -> &sim::Division {
        self.state.division(DivisionId(id)).expect("살아 있다")
    }

    fn hurt(&mut self, id: u32, lost: i32) {
        let index = self.state.division_index(DivisionId(id)).unwrap();
        self.state.divisions[index].strength = 10_000 - lost;
    }

    /// 사단 `id`를 이웃한 남의 칸 `at`에 이미 들어가 있는 것으로 놓는다.
    fn break_in(&mut self, id: u32, at: usize) {
        let index = self.state.division_index(DivisionId(id)).unwrap();
        let d = &mut self.state.divisions[index];
        d.entry = Some(Entry {
            from: d.location,
            tick: self.state.tick,
        });
        d.location = p(at);
    }
}

fn build(facility: Build, at: &[usize], level: u8) -> Order {
    Order::Build {
        facility,
        provinces: at.iter().map(|&i| p(i)).collect(),
        level,
    }
}

fn factory(at: usize, level: u8) -> Order {
    build(Build::Factory, &[at], level)
}

fn rail(route: &[usize], level: u8) -> Order {
    Order::BuildRail {
        route: route.iter().map(|&i| p(i)).collect(),
        level,
    }
}

fn raise(at: usize, army: Option<ArmyId>, count: u8) -> Order {
    Order::Raise {
        at: p(at),
        unit_type: UnitTypeId(0),
        army,
        count,
    }
}

fn cancel(work: u32) -> Order {
    Order::CancelWorks {
        works: vec![WorkId(work)],
    }
}

fn pause(work: u32, paused: bool) -> Order {
    Order::PauseWorks {
        works: vec![WorkId(work)],
        paused,
    }
}

fn first(who: Claimant, before: Claimant) -> Order {
    Order::Prioritize {
        who,
        before: Some(before),
    }
}

// ---- 건설 (§27.5)

/// 받은 만큼 나아가고, 넉넉해도 틱당 한도를 넘지 않는다. 다 받으면 그 레벨이 되고, 목표에 닿으면
/// 일이 끝난다. 새 레벨은 다음 틱의 경제부터 쓰인다.
#[test]
fn a_factory_grows_with_what_it_receives() {
    let mut g = Game::rich("0001");
    g.step(&[factory(1, 2)]);
    assert_eq!((g.factory(1), g.built()), ((0, 30), 30));
    // 레벨 하나가 1,800이고 틱에 30이다.
    g.run(58);
    assert_eq!(g.factory(1), (0, 1770));
    assert_eq!(
        g.state.factions[0].potential, 0,
        "완공 전에는 만들지 않는다"
    );
    g.step(&[]);
    assert_eq!(g.factory(1), (1, 0));
    assert_eq!(g.state.factions[0].potential, 0);
    g.step(&[]);
    assert_eq!(g.state.factions[0].gathered, 3 * PRODUCT);
    assert_eq!(g.factory(1), (1, 30), "목표까지 이어 짓는다");
    g.run(59);
    assert_eq!(g.factory(1), (2, 0));
    assert!(g.works().is_empty());
    assert_eq!(g.stock(0), 15_000 - 2 * 1800 + 60 * 3);
}

/// 재고나 분배 능력이 모자라면 모자란 만큼 느리다. 까닭이 남는다.
#[test]
fn scarce_products_slow_construction_down() {
    let mut g = Game::rich("0001");
    g.set_stock(0, 10);
    g.step(&[factory(1, 1)]);
    assert_eq!(g.factory(1), (0, 10));
    assert_eq!(g.works()[0].shortage, Some(Shortage::Stock));
    g.step(&[]);
    assert_eq!((g.factory(1), g.received()), ((0, 10), vec![0]));

    // 레벨 1의 허브는 5홉에서 틱에 40을 준다.
    let mut world = line("0000001");
    world.provinces[0].hub = 1;
    let mut g = Game::new(world);
    g.set_stock(0, 3000);
    g.step(&[factory(5, 1), factory(4, 1)]);
    assert_eq!(
        g.received(),
        [30, 20],
        "30 ÷ 25%로 120을 쓰고, 남은 40의 절반"
    );
    assert_eq!(g.works()[1].shortage, Some(Shortage::Throughput));
    // 닿는 허브가 없는 곳에는 받지 못한다.
    g.state.provinces[0].controller = Some(side(1));
    g.step(&[]);
    assert_eq!(g.received(), [0, 0]);
    assert_eq!(g.works()[0].shortage, Some(Shortage::NoHub));
}

/// 여러 곳을 한 명령으로, 함께 짓는다. 같은 시설을 거듭 시키면 일이 늘지 않고 목표만 바뀐다.
#[test]
fn sites_are_built_in_parallel_and_only_once() {
    let mut g = Game::rich("0001");
    g.step(&[
        build(Build::Factory, &[0, 1, 3, 1], 1),
        factory(2, 1),
        factory(1, 3),
    ]);
    let sites: Vec<_> = g.works().iter().map(|w| w.job.clone()).collect();
    let job = |at: usize, level| Job::Factory { at: p(at), level };
    assert_eq!(
        sites,
        [job(0, 1), job(1, 3), job(2, 1)],
        "남의 칸은 건너뛴다"
    );
    assert_eq!(g.built(), 90);
    // 허브와 생산 시설은 같은 칸에서 따로다.
    g.step(&[build(Build::Hub, &[1], 1)]);
    assert_eq!(g.works().len(), 4);
    assert_eq!(g.built(), 90 + 40);
}

/// 증설하는 동안 지금 레벨은 그대로 돈다. 허브가 커져도 재고의 양은 그대로다.
#[test]
fn a_facility_works_while_it_is_extended() {
    let mut world = line("0001");
    world.provinces[0].hub = 1;
    world.provinces[0].factory = 1;
    let mut g = Game::new(world);
    g.set_stock(0, 3000);
    g.step(&[build(Build::Hub, &[0], 2)]);
    for _ in 0..73 {
        g.step(&[]);
        assert_eq!(g.state.factions[0].gathered, 3 * PRODUCT);
        assert_eq!(g.state.provinces[0].hub, 1);
    }
    let before = g.stock(0);
    g.step(&[]);
    assert_eq!(g.state.provinces[0].hub, 2);
    assert_eq!(
        g.stock(0),
        before + 3 - 40,
        "완공이 재고를 늘리거나 줄이지 않는다"
    );
    let used = (3000 + 75 * 3) - 75 * 40;
    assert_eq!(g.stock(0), used);
}

/// 지을 수 있는 레벨은 값의 표까지다. 지도가 처음부터 놓은 더 높은 시설은 그대로 돌고, 더 넓히지는
/// 못한다.
#[test]
fn what_can_be_built_ends_before_what_can_stand() {
    let mut world = line("0001");
    world.rules.economy.factory_build.cost.truncate(3);
    world.provinces[0].hub = 5;
    world.provinces[0].factory = 8;
    let mut g = Game::new(world);
    g.set_stock(0, 15_000);
    for at in [0, 1] {
        assert_eq!(
            g.try_step(0, &[factory(at, 4)]),
            [RejectReason::MaxLevel],
            "{at}"
        );
    }
    // 함께 시키면 더 오를 수 없는 칸만 빠진다.
    g.step(&[build(Build::Factory, &[0, 1, 2], 3)]);
    let sites: Vec<_> = g.works().iter().map(|w| w.job.sites().0).collect();
    assert_eq!(sites, [p(1), p(2)]);
    g.run(200);
    assert_eq!((g.factory(0), g.factory(1).0), ((8, 0), 3));
    assert_eq!(g.state.factions[0].gathered, (8 + 3 + 3) * 3 * PRODUCT);
}

/// 새 허브는 빈 채로 시작하고, 완공되면 집결 구역이 바뀐다.
#[test]
fn a_new_hub_starts_empty_and_redraws_the_states() {
    let mut world = line("0000001");
    world.provinces[0].hub = 5;
    world.provinces[5].factory = 4;
    let mut g = Game::new(world);
    g.set_stock(0, 15_000);
    g.step(&[build(Build::Hub, &[4], 1)]);
    let zone = |g: &Game, at| {
        let world = g.engine.world();
        let reach = Reach::now(world, &g.state, side(0));
        reach.state_of(world, p(at)).map(|(hub, _)| hub.index())
    };
    while g.state.provinces[4].hub == 0 {
        assert_eq!(zone(&g, 5), Some(0));
        assert_eq!(
            g.state.factions[0].gathered,
            3 * PRODUCT,
            "5홉이라 12의 25%"
        );
        g.step(&[]);
    }
    assert_eq!(g.stock(4), 0);
    assert_eq!(zone(&g, 5), Some(4));
    g.step(&[]);
    assert_eq!(
        (g.stock(4), g.state.factions[0].gathered),
        (12, 12 * PRODUCT)
    );
}

/// 멈추면 받지 않고, 취소하면 일이 없어진다. 진행량은 어느 쪽이든 시설에 남고 돌려받는 것은 없다.
/// 다시 지으면 이어서 짓는다.
#[test]
fn progress_stays_with_the_facility() {
    let mut g = Game::rich("0001");
    g.step(&[factory(1, 1), rail(&[0, 1], 1)]);
    g.run(9);
    let (stock, at, along) = (g.stock(0), g.factory(1), g.rail(0, 1));
    assert_eq!((at, along), ((0, 300), Some((0, 200))));
    g.step(&[pause(1, true), cancel(2)]);
    assert_eq!(g.works().len(), 1);
    assert_eq!((g.received(), g.works()[0].shortage), (vec![0], None));
    g.run(5);
    assert_eq!((g.stock(0), g.factory(1), g.rail(0, 1)), (stock, at, along));
    g.step(&[pause(1, false), rail(&[1, 0], 1)]);
    assert_eq!((g.factory(1), g.rail(0, 1)), ((0, 330), Some((0, 220))));
    assert_eq!(g.works()[1].id, WorkId(3), "번호는 다시 쓰지 않는다");
}

/// 교전 중인 칸에서는 짓지 못하고, 끝나면 이어서 짓는다. 빼앗기면 명령은 사라지고 진행량은 남아,
/// 새 주인이 이어 짓는다.
#[test]
fn battles_halt_and_captures_hand_over() {
    let mut world = line("00011");
    world.provinces[0].hub = 5;
    world.provinces[4].hub = 5;
    add_division(&mut world, 0, 2, None);
    add_division(&mut world, 1, 3, None);
    let mut g = Game::new(world);
    g.set_stock(0, 15_000);
    g.set_stock(4, 15_000);
    g.step(&[factory(2, 1), rail(&[1, 2], 1)]);
    g.run(1);
    assert_eq!((g.factory(2), g.rail(1, 2)), ((0, 60), Some((0, 40))));
    g.break_in(2, 2);
    g.step(&[]);
    assert_eq!(g.received(), [0, 0]);
    assert!(
        g.works()
            .iter()
            .all(|w| w.shortage == Some(Shortage::Severed))
    );
    assert_eq!(g.factory(2), (0, 60));
    // 지키던 사단이 사라진다: 칸이 넘어간다.
    g.state.divisions.remove(0);
    g.step(&[]);
    assert_eq!(g.state.controller(p(2)), Some(side(1)));
    assert!(g.works().is_empty(), "옛 주인의 명령은 없어진다");
    assert_eq!((g.factory(2), g.rail(1, 2)), ((0, 60), Some((0, 40))));
    // 철도는 양쪽을 다 가져야 짓는다.
    assert_eq!(
        g.try_step(1, &[rail(&[1, 2], 1)]),
        [RejectReason::InvalidSite]
    );
    assert_eq!(g.try_step(1, &[factory(2, 1)]), []);
    assert_eq!(g.factory(2), (0, 90), "이어서 짓는다");
}

/// 싸움이 끝나면 멈춘 일이 저절로 이어진다.
#[test]
fn a_halted_site_goes_on_after_the_battle() {
    let mut world = line("00011");
    world.provinces[0].hub = 5;
    add_division(&mut world, 0, 2, None);
    add_division(&mut world, 1, 3, None);
    let mut g = Game::new(world);
    g.set_stock(0, 15_000);
    g.step(&[factory(2, 1)]);
    g.break_in(2, 2);
    g.step(&[]);
    assert_eq!(g.factory(2), (0, 30));
    g.state.divisions.remove(1);
    g.step(&[]);
    assert_eq!((g.factory(2), g.works()[0].shortage), ((0, 60), None));
}

/// 철도는 길을 따라 한 번에 놓고, 변마다 저마다 나아간다. 이미 그만한 변은 건너뛴다. 완공 전에는
/// 나르지 못하고, 넓히면 더 나른다.
#[test]
fn a_railway_is_laid_along_a_route() {
    let mut world = line("00001");
    world.provinces[0].hub = 5;
    world.provinces[3].hub = 5;
    add_rail(&mut world, 1, 2, 2);
    let mut g = Game::new(world);
    g.set_stock(0, 15_000);
    g.step(&[rail(&[3, 2, 1, 0], 1)]);
    let edges: Vec<_> = g.works().iter().map(|w| w.job.sites()).collect();
    assert_eq!(edges, [(p(2), Some(p(3))), (p(0), Some(p(1)))]);
    g.run(24);
    assert_eq!((g.rail(0, 1), g.rail(2, 3)), (Some((1, 0)), Some((1, 0))));
    assert_eq!(g.stock(3), 0, "완공된 틱까지는 나르지 않는다");
    g.step(&[]);
    assert_eq!(g.stock(3), 60);
    // 좁은 곳을 모두 넓히면 앞의 허브가 더 빨리 찬다.
    g.step(&[rail(&[0, 1, 2, 3], 2)]);
    while !g.works().is_empty() {
        g.step(&[]);
    }
    let before = g.stock(3);
    g.step(&[]);
    assert_eq!(g.stock(3) - before, 120);
}

/// 철도의 자재는 양 끝 가운데 허브에서 가까운 쪽으로 받는다.
#[test]
fn a_railway_is_supplied_at_either_end() {
    let mut world = line("00000001");
    world.provinces[0].hub = 1;
    let mut g = Game::new(world);
    g.set_stock(0, 3000);
    g.step(&[rail(&[6, 5], 1)]);
    assert_eq!(
        g.received(),
        [20],
        "6홉인 끝은 닿지 않지만 5홉인 끝으로 받는다"
    );
    assert_eq!(g.state.provinces[0].load, 80 * PRODUCT, "5홉의 25%로 센다");
    // 번호가 큰 쪽이 가까워도, 양 끝이 모두 닿아도 가까운 쪽이다.
    for (hub, load) in [(7, 80), (6, 40), (5, 27), (4, 20)] {
        let mut world = line("00000000");
        world.provinces[hub].hub = 1;
        let mut g = Game::new(world);
        g.set_stock(hub, 3000);
        g.step(&[rail(&[1, 2], 1)]);
        assert_eq!(g.received(), [20], "허브가 {hub}");
        let used = g.state.provinces[hub].load;
        assert_eq!((used + PRODUCT - 1) / PRODUCT, load, "허브가 {hub}");
    }
}

/// 일하는 칸이 조용해도 허브에서 오는 길이 교전으로 막히면 끊긴 것이다. 길이 처음부터 없으면 허브가
/// 닿지 않는 것이다.
#[test]
fn a_site_behind_a_battle_is_cut_off() {
    let mut world = line("00001");
    world.provinces[1].edges.push(edge(4));
    world.provinces[4].edges.push(edge(1));
    world.provinces[0].hub = 5;
    add_division(&mut world, 0, 1, None);
    add_division(&mut world, 1, 4, None);
    let mut g = Game::new(world);
    g.set_stock(0, 15_000);
    g.step(&[factory(3, 1)]);
    assert_eq!(g.received(), [30]);
    g.break_in(2, 1);
    g.step(&[]);
    assert_eq!(g.received(), [0]);
    assert_eq!(g.works()[0].shortage, Some(Shortage::Severed));
    let p0 = &mut g.state.provinces[0];
    (p0.hub, p0.stock, p0.load) = (0, 0, 0);
    g.step(&[]);
    assert_eq!(g.works()[0].shortage, Some(Shortage::NoHub));
}

/// 빼앗기거나 이웃하지 않는 칸, 없는 레벨은 거부한다.
#[test]
fn construction_orders_are_checked() {
    let mut g = Game::rich("00011");
    g.state.provinces[1].factory = 10;
    let cases = [
        (factory(3, 1), RejectReason::InvalidSite),
        (factory(99, 1), RejectReason::InvalidSite),
        (build(Build::Factory, &[], 1), RejectReason::InvalidSite),
        (factory(0, 11), RejectReason::MaxLevel),
        (factory(0, 0), RejectReason::MaxLevel),
        (factory(1, 10), RejectReason::MaxLevel),
        (build(Build::Hub, &[0], 5), RejectReason::MaxLevel),
        (rail(&[0], 1), RejectReason::InvalidSite),
        (rail(&[1, 2, 3], 1), RejectReason::InvalidSite),
        (rail(&[0, 2], 1), RejectReason::InvalidRoute),
        (rail(&[0, 0], 1), RejectReason::InvalidRoute),
        (rail(&[0, 1], 6), RejectReason::MaxLevel),
        (pause(1, true), RejectReason::UnknownWork),
        (cancel(1), RejectReason::UnknownWork),
        // 같은 칸을 한없이 되풀이해 적은 것. 서버가 헛일을 하지 않는다.
        (build(Build::Hub, &[0; 6], 5), RejectReason::Malformed),
        (
            rail(&[0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0], 1),
            RejectReason::Malformed,
        ),
        (
            Order::CancelWorks {
                works: vec![WorkId(1); 201],
            },
            RejectReason::Malformed,
        ),
    ];
    for (order, reason) in cases {
        assert_eq!(
            g.try_step(0, std::slice::from_ref(&order)),
            [reason],
            "{order:?}"
        );
    }
    assert!(g.works().is_empty() && g.state.rails.is_empty());
    // 벌여 둘 수 있는 일은 200까지다.
    for _ in 0..10 {
        g.step(&[raise(0, None, 20)]);
    }
    assert_eq!(g.try_step(0, &[factory(0, 1)]), [RejectReason::WorksFull]);
}

// ---- 창설 (§27.5)

/// 13,000을 틱에 100씩 받아 130틱에 하나가 나온다. 병력은 가득하고 조직력은 0이다.
#[test]
fn a_division_is_raised_at_a_hub() {
    let mut world = line("0001");
    world.provinces[0].hub = 5;
    let army = add_army(&mut world, 0, "A");
    add_division(&mut world, 0, 2, Some(army));
    add_division(&mut world, 1, 3, None);
    let mut g = Game::new(world);
    g.set_stock(0, 15_000);
    g.step(&[raise(0, Some(army), 1)]);
    assert_eq!(g.state.factions[0].mustered, 100 * PRODUCT);
    g.run(128);
    assert_eq!(g.state.divisions.len(), 2);
    g.step(&[]);
    assert!(g.works().is_empty());
    let d = g.d(3);
    assert_eq!((d.strength, d.org, d.location), (10_000, 0, p(0)));
    assert_eq!((d.faction, d.army), (side(0), Some(army)));
    assert_eq!(d.name, "2nd Infantry");
    assert_eq!((d.supply, d.shortage), (1000, None));
    assert_eq!(g.stock(0), 15_000 - 13_000);
    g.run(3);
    assert_eq!(
        (g.d(3).org, g.d(3).retreating),
        (30, false),
        "보통의 회복을 따른다"
    );
}

/// 나오자마자 군단의 작전에 든다. 군단을 고르지 않으면 독립 사단이다.
#[test]
fn a_new_division_joins_the_operations_of_its_corps() {
    let mut world = line("00001");
    world.rules.operations.order_delay = 0;
    world.commanders = sample_commanders();
    world.provinces[0].hub = 5;
    let army = add_army(&mut world, 0, "A");
    add_division(&mut world, 0, 3, Some(army));
    let mut g = Game::new(world);
    g.set_stock(0, 15_000);
    let front = Order::Queue {
        army,
        order_id: 1,
        task: sim::Task::Front(p(3)),
    };
    g.step(&[front, Order::Start { army }, raise(0, Some(army), 1)]);
    g.run(129);
    g.step(&[]);
    let d = g.d(2);
    assert_eq!((d.assignment, d.post), (Assignment::Hold, Some(p(3))));

    let mut g = Game::rich("0001");
    g.step(&[raise(0, None, 1)]);
    g.run(130);
    let only = &g.state.divisions[0];
    assert_eq!((only.army, only.assignment), (None, Assignment::Idle));
}

/// 여럿을 함께 만든다. 번호는 진영마다 따로라, 자기 번호에 상대가 만든 수가 드러나지 않는다.
#[test]
fn several_are_raised_at_once_with_numbers_of_their_own() {
    let ids = |theirs: u8| {
        let mut world = line("0001");
        world.provinces[0].hub = 5;
        world.provinces[3].hub = 5;
        for unit in &mut world.unit_types {
            unit.raise_cost = 300 * PRODUCT;
        }
        let mut g = Game::new(world);
        g.set_stock(0, 15_000);
        g.set_stock(3, 15_000);
        if theirs > 0 {
            assert_eq!(g.try_step(1, &[raise(3, None, theirs)]), []);
        }
        g.step(&[raise(0, None, 3)]);
        assert_eq!(g.received(), [100, 100, 100]);
        g.run(4);
        let ours = g.state.divisions.iter().filter(|d| d.faction == side(0));
        ours.map(|d| (d.id, d.name.clone())).collect::<Vec<_>>()
    };
    let alone = ids(0);
    let names: Vec<_> = alone.iter().map(|(_, name)| name.as_str()).collect();
    assert_eq!(names, ["1st Infantry", "2nd Infantry", "3rd Infantry"]);
    assert_eq!(ids(2), alone);
}

/// 전투가 나면 멈췄다가 이어서 만든다. 빼앗기면 진행량까지 사라지고, 새 주인이 이어받지 못한다.
#[test]
fn raising_stops_in_battle_and_is_lost_with_the_province() {
    let mut world = line("0011");
    world.provinces[1].hub = 5;
    world.provinces[0].hub = 5;
    add_division(&mut world, 0, 1, None);
    add_division(&mut world, 1, 2, None);
    let mut g = Game::new(world);
    g.set_stock(0, 15_000);
    g.step(&[raise(1, None, 1)]);
    let progress = |g: &Game| match g.works()[0].job {
        Job::Raise { progress, .. } => progress / PRODUCT,
        _ => panic!("창설이다"),
    };
    assert_eq!(progress(&g), 100);
    g.break_in(2, 1);
    g.step(&[]);
    assert_eq!(progress(&g), 100);
    assert_eq!(g.try_step(0, &[raise(1, None, 1)]), [RejectReason::NoHub]);
    let invader = g.state.divisions.remove(1);
    g.step(&[]);
    assert_eq!(progress(&g), 200);
    g.state.divisions = vec![invader];
    g.step(&[]);
    assert_eq!(g.state.controller(p(1)), Some(side(1)));
    assert!(g.state.factions.iter().all(|f| f.works.is_empty()));
}

/// 취소하면 진행량이 사라지고 돌려받지 못한다.
#[test]
fn cancelling_a_division_loses_what_was_spent() {
    let mut g = Game::rich("0001");
    g.step(&[raise(0, None, 1)]);
    g.step(&[cancel(1)]);
    assert!(g.works().is_empty());
    assert_eq!(g.stock(0), 15_000 - 100);
    g.step(&[raise(0, None, 1)]);
    assert_eq!(g.state.factions[0].mustered, 100 * PRODUCT);
    assert_eq!(g.works()[0].id, WorkId(2));
}

/// 가동 중인 자기 허브에서만, 있는 자기 군단으로만 만든다.
#[test]
fn raising_orders_are_checked() {
    let mut world = line("0001");
    world.provinces[0].hub = 1;
    world.provinces[3].hub = 1;
    let ours = add_army(&mut world, 0, "A");
    let theirs = add_army(&mut world, 1, "B");
    let mut g = Game::new(world);
    let unknown = Order::Raise {
        at: p(0),
        unit_type: UnitTypeId(9),
        army: None,
        count: 1,
    };
    let cases = [
        (raise(1, None, 1), RejectReason::NoHub),
        (raise(3, None, 1), RejectReason::NoHub),
        (raise(99, None, 1), RejectReason::NoHub),
        (raise(0, Some(theirs), 1), RejectReason::NotYourArmy),
        (raise(0, None, 0), RejectReason::Malformed),
        (raise(0, None, 21), RejectReason::Malformed),
        (unknown, RejectReason::Malformed),
    ];
    for (order, reason) in cases {
        assert_eq!(
            g.try_step(0, std::slice::from_ref(&order)),
            [reason],
            "{order:?}"
        );
    }
    g.step(&[Order::CreateField { army: ours }]);
    let field = g.state.armies[0].parent;
    assert_eq!(
        g.try_step(0, &[raise(0, field, 1)]),
        [RejectReason::InvalidFormation]
    );
}

// ---- 차례 (§27.3)

/// 손대지 않으면 싸우는 사단, 쉬는 사단, 창설, 허브, 철도, 생산 시설의 차례다. 모두 벌여 두고
/// 재고를 조금씩 늘려 가며 누구까지 받는지 본다.
#[test]
fn the_automatic_order_is_the_one_of_the_issue() {
    let want = [100, 100, 100, 40, 20, 30];
    for served in 1..=want.len() {
        let mut world = line("00001");
        world.provinces[0].hub = 5;
        add_division(&mut world, 0, 0, None); // 쉰다
        add_division(&mut world, 0, 3, None); // 4에 들어가 싸운다
        add_division(&mut world, 1, 4, None);
        let mut g = Game::new(world);
        g.set_stock(0, want[..served].iter().sum());
        g.hurt(1, 100);
        g.hurt(2, 100);
        g.break_in(2, 4);
        // 거꾸로 시킨다: 시킨 순서가 부류를 이기지 못한다.
        g.step(&[
            factory(1, 1),
            rail(&[0, 1], 1),
            build(Build::Hub, &[1], 1),
            raise(0, None, 1),
        ]);
        let fights = g.d(2).shortage.is_none();
        let rests = g.d(1).strength == 10_000;
        let works = g.received();
        let got = [
            i64::from(fights) * 100,
            i64::from(rests) * 100,
            works[3],
            works[2],
            works[1],
            works[0],
        ];
        let mut expected = [0; 6];
        expected[..served].copy_from_slice(&want[..served]);
        assert_eq!(got, expected, "{served}");
    }
}

/// 부류의 차례를 바꾸고, 일·군단·사단 하나에 따로 자리를 주고, 되돌린다.
#[test]
fn the_player_moves_claimants_and_takes_it_back() {
    let mut world = line("0001");
    world.provinces[0].hub = 5;
    let (a, b) = (add_army(&mut world, 0, "A"), add_army(&mut world, 0, "B"));
    for army in [a, b, b] {
        add_division(&mut world, 0, 0, Some(army));
    }
    let mut g = Game::new(world);
    let mut given = |orders: &[Order]| {
        for id in 1..=3 {
            g.hurt(id, 30);
        }
        g.set_stock(0, 60);
        g.step(orders);
        let healed = [1, 2, 3].map(|id| i64::from(g.d(id).strength - 9_970));
        (healed, g.received())
    };
    let raising = Claimant::Raising;
    let work = Claimant::Work(WorkId(2));
    // 두 생산 시설(일 1과 2). 재고 60으로는 사단 둘까지만 채운다.
    let start = [build(Build::Factory, &[0, 1], 1)];
    assert_eq!(given(&start), ([30, 30, 0], vec![0, 0]));
    // 부류를 앞으로.
    let factories_first = first(Claimant::Factories, Claimant::Fighting);
    assert_eq!(given(&[factories_first]), ([0, 0, 0], vec![30, 30]));
    // 일 하나만 앞으로. 부류를 되돌리면 나머지는 자동의 자리다.
    let reset = Order::ResetPriority { who: None };
    let one = first(work, Claimant::Fighting);
    assert_eq!(given(&[reset.clone(), one]), ([30, 0, 0], vec![0, 30]));
    // 군단 B가 A보다 먼저, 그 안에서 사단 3이 더 먼저.
    let army = first(Claimant::Army(b), Claimant::Resting);
    assert_eq!(given(&[army]), ([0, 30, 0], vec![0, 30]));
    let division = first(Claimant::Division(DivisionId(3)), work);
    assert_eq!(given(&[division]), ([0, 0, 30], vec![0, 30]));
    // 하나씩 거두면 앞의 것이 남는다.
    let take_back = |who| Order::ResetPriority { who: Some(who) };
    assert_eq!(given(&[take_back(work)]), ([0, 30, 30], vec![0, 0]));
    assert_eq!(
        given(&[
            take_back(Claimant::Division(DivisionId(3))),
            take_back(Claimant::Army(b))
        ]),
        ([30, 30, 0], vec![0, 0])
    );
    assert!(
        g.state.factions[0].order.is_empty(),
        "자동과 같으면 자동이다"
    );
    // 맨 뒤로.
    let last = Order::Prioritize {
        who: Claimant::Resting,
        before: None,
    };
    g.step(&[last]);
    assert_eq!(g.state.factions[0].order.last(), Some(&Claimant::Resting));

    let unknown = [RejectReason::UnknownWork];
    for order in [
        first(Claimant::Work(WorkId(9)), raising),
        first(Claimant::Army(ArmyId(9)), raising),
        first(Claimant::Division(DivisionId(9)), raising),
        first(raising, raising),
        first(raising, work), // 자리가 없는 것의 앞
        take_back(raising),   // 부류의 자리는 없앨 수 없다
        take_back(work),
    ] {
        assert_eq!(
            g.try_step(0, std::slice::from_ref(&order)),
            unknown,
            "{order:?}"
        );
    }
}

/// 멈춰 둔 동안 받은 명령은 앞의 것까지 적용한 뒤에 대고 검사한다. 그래서 틱이 가지 않아도
/// 차례를 거듭 바꾸고 되돌릴 수 있고, 일의 한도도 함께 센다.
#[test]
fn orders_are_checked_after_those_still_pending() {
    let mut world = line("0001");
    world.provinces[0].hub = 5;
    add_division(&mut world, 0, 0, None);
    add_division(&mut world, 0, 0, None);
    let mut g = Game::new(world);
    let own = |id| Claimant::Division(DivisionId(id));
    let command = |order| Command {
        faction: side(0),
        order,
    };
    let reset = |id| Order::ResetPriority { who: Some(own(id)) };
    let pending = [
        first(own(1), Claimant::Fighting),
        first(own(2), own(1)),
        reset(2),
        reset(1),
    ]
    .map(command);
    let check = |g: &mut Game, n: usize, order: &Command| {
        g.engine
            .validate_pending(&g.state, order, pending[..n].iter())
    };
    for (n, order) in pending.iter().enumerate() {
        assert_eq!(check(&mut g, n, order), Ok(()), "{n}");
    }
    let unknown = Err(RejectReason::UnknownWork);
    assert_eq!(check(&mut g, 3, &pending[2]), unknown);
    assert_eq!(check(&mut g, 0, &pending[1]), unknown);
    // 다른 진영의 명령은 세지 않는다.
    let theirs = Command {
        faction: side(1),
        order: first(Claimant::Factories, Claimant::Fighting),
    };
    g.step(&[factory(0, 1)]);
    let ours = command(cancel(1));
    let checked = g
        .engine
        .validate_pending(&g.state, &ours, [&theirs].into_iter());
    assert_eq!(checked, Ok(()));

    let full: Vec<_> = (0..10).map(|_| command(raise(0, None, 20))).collect();
    let more = command(raise(0, None, 1));
    for (n, expected) in [(9, Ok(())), (10, Err(RejectReason::WorksFull))] {
        let checked = g.engine.validate_pending(&g.state, &more, full[..n].iter());
        assert_eq!(checked, expected);
    }
}

/// 손으로 정한 차례는 새 일이 생기거나 싸움이 나도 그대로다. 끝난 일과 사라진 사단의 자리만
/// 없어진다.
#[test]
fn the_automation_never_overwrites_the_players_order() {
    let mut world = line("0001");
    world.provinces[0].hub = 5;
    add_division(&mut world, 0, 0, None);
    let mut g = Game::new(world);
    g.set_stock(0, 15_000);
    let (work, division) = (Claimant::Work(WorkId(1)), Claimant::Division(DivisionId(1)));
    g.step(&[
        rail(&[0, 1], 1),
        first(work, Claimant::Fighting),
        first(division, Claimant::Hubs),
    ]);
    let order = g.state.factions[0].order.clone();
    assert_eq!(order.len(), 8);
    g.step(&[factory(1, 1), raise(0, None, 1)]);
    g.run(20);
    assert_eq!(g.state.factions[0].order, order);
    g.run(5);
    assert!(!g.state.factions[0].order.contains(&work), "다 지었다");
    assert!(g.state.factions[0].order.contains(&division));
    g.state.divisions.clear();
    g.step(&[]);
    assert!(
        g.state.factions[0].order.is_empty(),
        "남은 것이 자동과 같다"
    );
}

/// 앞의 일이 물류 때문에 다 받지 못해도 뒤로 남는 것이 간다.
#[test]
fn what_the_first_cannot_take_goes_to_the_next() {
    let mut world = line("0000001");
    world.provinces[0].hub = 1;
    let mut g = Game::new(world);
    g.set_stock(0, 3000);
    // 닿지 않는 곳(6홉이 아니라 5홉 너머는 없다), 5홉, 0홉의 생산 시설.
    g.state.provinces[6].controller = Some(side(0));
    g.step(&[build(Build::Factory, &[6, 5, 0], 1)]);
    assert_eq!(g.received(), [0, 30, 30]);
    assert_eq!(g.works()[0].shortage, Some(Shortage::NoHub));
}

/// 한 번에 풀기에 너무 많은 일을 벌여도 줄 것이 있으면 모두 받는다. 일보다 뒤에 둔 사단도 같다.
#[test]
fn many_works_are_all_served_while_there_are_products() {
    let mut world = grid(10, 10, 2, 0);
    for province in &mut world.provinces {
        (province.hub, province.factory) = (5, 0);
    }
    add_division(&mut world, 0, 0, None);
    let mut g = Game::new(world);
    let ours = (0..100).filter(|&at| g.state.controller(p(at)) == Some(side(0)));
    let ours: Vec<_> = ours.collect();
    for &at in &ours {
        g.set_stock(at, 1000);
    }
    g.hurt(1, 50);
    g.step(&[
        build(Build::Factory, &ours, 1),
        first(Claimant::Factories, Claimant::Fighting),
    ]);
    assert!(g.received().iter().all(|&r| r == 30), "{:?}", g.received());
    assert_eq!(g.d(1).strength, 10_000);
}

/// 받을 수 없는 일은 뒤의 일을 막지 않는다. 고립된 땅의 일 예순이 앞에 서 있어도, 멀쩡한 후방의
/// 일이 나아간다. 고립된 곳에는 허브가 없거나, 있어도 재고나 분배 능력이 바닥나 있다.
#[test]
fn works_that_cannot_be_served_do_not_hold_the_others_up() {
    for pocket in ["허브 없음", "재고 없음", "분배 능력 없음"] {
        // 열두 열. 앞의 여섯이 고립된 땅, 가운데 둘이 적지, 뒤의 넷이 후방이다.
        let mut world = grid(12, 6, 2, 0);
        for at in 0..72 {
            let column = at % 12;
            let ours = !(6..8).contains(&column);
            world.initial_control[at] = Some(side(usize::from(!ours)));
            let hub = u8::from(column < 6 && pocket != "허브 없음");
            (world.provinces[at].hub, world.provinces[at].factory) = (hub, 0);
        }
        world.provinces[11].hub = 5;
        if pocket == "분배 능력 없음" {
            world.rules.economy.hub_throughput[0] = 1;
        }
        let mut g = Game::new(world);
        let isolated: Vec<_> = (0..72).filter(|at| at % 12 < 6).collect();
        for &at in &isolated {
            let stock = if pocket == "분배 능력 없음" {
                3000
            } else {
                0
            };
            g.set_stock(at, if pocket == "허브 없음" { 0 } else { stock });
        }
        g.set_stock(11, 10_000);
        g.step(&[
            build(Build::Hub, &isolated[..24], 2),
            build(Build::Factory, &isolated, 1),
            factory(11, 1),
        ]);
        assert_eq!(g.works().len(), 61);
        g.run(2);
        assert_eq!(g.factory(11), (0, 90), "{pocket}");
        let reason = match pocket {
            "허브 없음" => Shortage::NoHub,
            "재고 없음" => Shortage::Stock,
            _ => Shortage::Throughput,
        };
        let stuck = g.works()[..60].iter().filter(|w| w.received == 0);
        assert!(stuck.clone().count() > 20, "{pocket}");
        assert!(
            stuck.clone().all(|w| w.shortage == Some(reason)),
            "{pocket}"
        );
    }
}

// ---- 지켜야 할 것

/// 짓고, 만들고, 멈추고, 차례를 바꾸고, 싸우는 무작위 판. 틱마다 생산품이 맞고, 상태가 세계에
/// 맞고, 인코딩을 왕복한다(`try_step`이 앞의 둘을 본다). 끝난 상태의 해시는 고정해 두어, 어느
/// 플랫폼에서나 같은 판이 되는지 본다. 규칙이나 인코딩을 일부러 바꿨으면 실패가 보여 주는 값으로
/// 고친다.
#[test]
fn random_economies_hold_together() {
    let mut finished = [0; 3];
    let mut ends = Vec::new();
    for seed in 1..=6 {
        let mut rng = SplitMix64::new(seed);
        let mut roll = |n: usize| usize::try_from(rng.below(u64::try_from(n).unwrap())).unwrap();
        let mut world = grid(9, 6, 2, 8);
        for unit in &mut world.unit_types {
            unit.raise_cost = 900 * PRODUCT;
        }
        for rules in [
            &mut world.rules.economy.factory_build,
            &mut world.rules.economy.hub_build,
            &mut world.rules.economy.rail_build,
        ] {
            rules.cost.fill(200 * PRODUCT);
        }
        let mut g = Game::new(world);
        let given = g.state.divisions.len();
        let levels = |s: &State| {
            s.provinces
                .iter()
                .map(|p| usize::from(p.factory + p.hub))
                .sum::<usize>()
        };
        let rails = |s: &State| s.rails.iter().map(|r| usize::from(r.level)).sum::<usize>();
        let before = (levels(&g.state), rails(&g.state));
        for _ in 0..400 {
            let f = roll(2);
            let at = roll(54);
            let works = g.state.factions[f].works.clone();
            let some_work = works.get(roll(works.len().max(1))).map(|w| w.id);
            let level = u8::try_from(roll(5) + 1).unwrap();
            let who = match (roll(4), some_work) {
                (0, Some(id)) => Claimant::Work(id),
                (1, _) => Claimant::Division(DivisionId(u32::try_from(roll(20) + 1).unwrap())),
                _ => Claimant::AUTOMATIC[roll(6)],
            };
            let order = match roll(14) {
                0..=2 => build(Build::Factory, &[at, roll(54)], level),
                3 => build(Build::Hub, &[at], level),
                4..=6 => rail(&[at, at + 1, (at + 10) % 54], level),
                7 | 8 => raise(at, None, 1),
                9 => match some_work {
                    Some(WorkId(id)) => pause(id, roll(2) == 0),
                    None => continue,
                },
                10 => match some_work {
                    Some(WorkId(id)) => cancel(id),
                    None => continue,
                },
                11 | 12 => first(who, Claimant::AUTOMATIC[roll(6)]),
                _ => Order::ResetPriority { who: None },
            };
            g.try_step(f, &[order]);
            let mover = g.state.divisions.get(roll(g.state.divisions.len().max(1)));
            if let Some(d) = mover {
                let (faction, division) = (d.faction.index(), d.id);
                let destination = p(roll(54));
                let order = Order::Move {
                    division,
                    destination,
                };
                g.try_step(faction, &[order]);
            }
            let bytes = g.state.to_bytes();
            assert_eq!(State::decode(&bytes).unwrap(), g.state);
        }
        finished[0] += levels(&g.state) - before.0;
        finished[1] += rails(&g.state) - before.1;
        finished[2] += g
            .state
            .divisions
            .iter()
            .filter(|d| d.id.0 > u32::try_from(given).unwrap())
            .count();
        ends.push(g.state.hash().to_string()[..8].to_owned());
    }
    let expected = [
        "b70b9f41", "10dda242", "1ba8c922", "428113ae", "e36a5dd5", "265c3718",
    ];
    assert_eq!(ends, expected);
    assert!(finished.iter().all(|&n| n > 10), "{finished:?}");
}
