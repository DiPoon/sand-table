//! 생산품의 흐름(docs/economy.md). 이슈 #37 §27의 검사 가운데 생산, 집결, 철도, 분배, 비축,
//! 회복을 작은 지도에서 하나씩 본다. 분배 계산이 최적인지는 allocation.rs가 본다.
#![allow(clippy::unwrap_used)]

use sim::economy::Reach;
use sim::testkit::{
    Script, add_army, add_division, add_rail, edge, empty_world, faction, grid, mixed_grid, plains,
    province,
};
use sim::{
    Command, DivisionId, Engine, Entry, FactionId, Order, PRODUCT, ProvinceId, Shortage, State,
    Terrain, TerrainId, World,
};

/// 진영 0과 1.
fn side(index: usize) -> FactionId {
    FactionId::from_index(index)
}

fn p(index: usize) -> ProvinceId {
    ProvinceId::from_index(index)
}

/// 칸마다의 처음 주인(`0`, `1`)을 글자로 적고 이웃을 잇는다. 허브, 생산 시설, 재고는 없다.
fn world(owners: &str, edges: &[(usize, usize)]) -> World {
    let mut world = empty_world("economy");
    world.factions = vec![
        faction("a".into(), "A".into()),
        faction("b".into(), "B".into()),
    ];
    for (i, owner) in owners.bytes().enumerate() {
        let mut cell = province(format!("c{i:02}"));
        for &(a, b) in edges {
            if a == i {
                cell.edges.push(edge(b));
            } else if b == i {
                cell.edges.push(edge(a));
            }
        }
        cell.edges.sort_by_key(|e| e.to);
        world.provinces.push(cell);
        let owner = usize::from(owner - b'0');
        world.initial_control.push(Some(side(owner)));
    }
    world
}

/// 한 줄로 이은 칸.
fn line(owners: &str) -> World {
    let edges: Vec<_> = (1..owners.len()).map(|i| (i - 1, i)).collect();
    world(owners, &edges)
}

/// 엔진과 상태.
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

    /// 한 틱. 생산품이 생기거나 사라지지 않았는지도 본다.
    fn step(&mut self) {
        self.order(&[]);
    }

    fn order(&mut self, commands: &[Command]) {
        let before = stocks(&self.state);
        let result = self.engine.step(&mut self.state, commands);
        assert_eq!(result.rejections, []);
        assert_eq!(result.approximated, []);
        assert_conserved(before, &self.state);
        self.state.check(self.engine.world()).unwrap();
    }

    /// 허브의 재고(생산품 1 단위).
    fn stock(&self, at: usize) -> i64 {
        self.state.provinces[at].stock / PRODUCT
    }

    fn set_stock(&mut self, at: usize, products: i64) {
        self.state.provinces[at].stock = products * PRODUCT;
    }

    /// 철도가 한 틱에 나른 양(작은 번호에서 큰 번호로, 생산품 1 단위).
    fn flow(&self, a: usize, b: usize) -> i64 {
        let rail = self.state.rails.iter().find(|r| (r.a, r.b) == (p(a), p(b)));
        rail.expect("철도").flow / PRODUCT
    }

    fn gathered(&self, side: usize) -> i64 {
        self.state.factions[side].gathered / PRODUCT
    }

    /// 사단 `id`(1부터).
    fn d(&self, id: u32) -> &sim::Division {
        self.state.division(DivisionId(id)).expect("살아 있다")
    }

    fn hurt(&mut self, id: u32, lost: i32) {
        let index = self.state.division_index(DivisionId(id)).unwrap();
        self.state.divisions[index].strength = 10_000 - lost;
    }

    /// 진영 0의 사단 `id`를 이웃한 적의 칸 `at`에 이미 들어가 있는 것으로 놓는다.
    fn break_in(&mut self, id: u32, at: usize) {
        let index = self.state.division_index(DivisionId(id)).unwrap();
        let d = &mut self.state.divisions[index];
        d.entry = Some(Entry {
            from: d.location,
            tick: self.state.tick,
        });
        d.location = p(at);
    }

    /// 칸의 생산품이 모이는 허브와 효율.
    fn zone(&self, side_index: usize, at: usize) -> Option<(usize, i32)> {
        let world = self.engine.world();
        let reach = Reach::now(world, &self.state, side(side_index));
        let (hub, efficiency) = reach.state_of(world, p(at))?;
        Some((hub.index(), efficiency))
    }
}

/// 모든 허브의 재고의 합.
fn stocks(state: &State) -> i64 {
    state.provinces.iter().map(|p| p.stock).sum()
}

/// 있던 재고 + 집결 = 소비 + 소멸 + 남은 재고.
fn assert_conserved(before: i64, state: &State) {
    let mut expected = before;
    for book in &state.factions {
        expected += book.gathered - book.repaired - book.built - book.mustered - book.wasted;
        assert!(book.gathered <= book.potential);
    }
    assert_eq!(stocks(state), expected, "tick {}", state.tick);
}

// ---- 생산과 스테이트 (§27.1)

/// 생산량은 레벨을 따르고, 허브까지의 칸 수에 따라 덜 모인다. 멀면 모이지 않는다.
#[test]
fn output_follows_level_and_gathering_follows_hops() {
    for level in [1u8, 2, 10] {
        let mut world = line("00000001");
        world.provinces[0].hub = 5;
        world.provinces[0].factory = level;
        let mut g = Game::new(world);
        g.step();
        assert_eq!(g.gathered(0), 3 * i64::from(level));
    }
    // 2홉까지 온전하고 3, 4, 5홉에서 75, 50, 25%다. 6홉은 0이다.
    for (hops, percent) in [(0, 100), (2, 100), (3, 75), (4, 50), (5, 25), (6, 0)] {
        let mut world = line("00000001");
        world.provinces[0].hub = 1;
        world.provinces[hops].factory = 4;
        let mut g = Game::new(world);
        g.step();
        let book = &g.state.factions[0];
        assert_eq!(book.potential, 12 * PRODUCT);
        assert_eq!(book.gathered, 120 * i64::from(percent), "{hops} hops");
        assert_eq!(g.state.provinces[0].stock, book.gathered);
        let zone = (percent > 0).then_some((0, percent * 10));
        assert_eq!(g.zone(0, hops), zone, "효율이 0이면 미소속이다");
    }
}

/// 가장 가까운 허브 하나에만 모이고, 같은 거리면 번호가 작은 허브다.
#[test]
fn products_gather_at_the_nearest_hub_only() {
    let mut world = line("000001");
    world.provinces[0].hub = 1;
    world.provinces[4].hub = 1;
    for province in &mut world.provinces[..5] {
        province.factory = 1;
    }
    let mut g = Game::new(world);
    g.step();
    assert_eq!(
        (g.stock(0), g.stock(4)),
        (9, 6),
        "가운데 칸은 번호가 작은 쪽"
    );
    assert_eq!(g.gathered(0), 15, "한 시설은 한 번만 모인다");
    assert_eq!(g.zone(0, 2), Some((0, 1000)));
    assert_eq!(g.zone(0, 3), Some((4, 1000)));
}

/// 허브를 빼앗기면 남은 허브로 모이고, 되찾으면 돌아온다. 재고는 그 칸에 남아 새 주인의 것이
/// 된다. 재고나 수요가 바뀌는 것만으로는 달라지지 않는다.
#[test]
fn states_follow_control_but_not_stock_or_demand() {
    let mut world = line("0000011");
    world.provinces[0].hub = 1;
    world.provinces[4].hub = 1;
    world.provinces[6].hub = 1;
    world.provinces[3].factory = 1;
    add_division(&mut world, 0, 3, None);
    let mut g = Game::new(world);
    g.set_stock(4, 700);
    assert_eq!(g.zone(0, 3), Some((4, 1000)));
    g.hurt(1, 5000);
    g.set_stock(0, 3000);
    g.step();
    assert_eq!(g.zone(0, 3), Some((4, 1000)));

    let kept = g.stock(4);
    g.state.provinces[4].controller = Some(side(1));
    assert_eq!(g.zone(0, 3), Some((0, 750)));
    assert_eq!(g.zone(1, 5), Some((4, 1000)), "새 주인의 허브로 돈다");
    g.state.divisions.clear();
    g.step();
    assert_eq!(g.stock(4), kept, "재고가 넘어갔다");
    g.state.provinces[4].controller = Some(side(0));
    assert_eq!(g.zone(0, 3), Some((4, 1000)));
}

/// 적의 땅이 가로막으면 모이지 않는다. 생산 시설과 같은 칸에 있어도 직접 받지 못한다.
#[test]
fn an_isolated_factory_feeds_nobody() {
    let mut world = line("010");
    world.provinces[0].hub = 1;
    world.provinces[2].factory = 5;
    add_division(&mut world, 0, 2, None);
    let mut g = Game::new(world);
    g.hurt(1, 100);
    g.step();
    assert_eq!((g.gathered(0), g.stock(0)), (0, 0));
    assert_eq!(g.zone(0, 2), None);
    assert_eq!(g.d(1).strength, 9_900);
    assert_eq!(g.d(1).shortage, Some(Shortage::NoHub));
}

/// 싸움이 나면 그 칸의 생산, 집결, 지나가기가 멈추고, 끝나면 바로 돌아온다. 공격자가 떠나온
/// 칸은 멈추지 않는다.
#[test]
fn a_battle_stops_the_province_and_only_that() {
    // 1의 사단이 0의 땅 2로 들어와 싸운다. 0의 허브는 0에, 생산 시설은 1, 2, 3에 있다.
    let edges = [(0, 1), (1, 2), (2, 3), (2, 4)];
    let mut world = world("00001", &edges);
    world.provinces[0].hub = 1;
    world.provinces[4].hub = 1;
    for province in &mut world.provinces[1..5] {
        province.factory = 1;
    }
    add_division(&mut world, 1, 4, None);
    add_division(&mut world, 0, 2, None);
    let mut g = Game::new(world);
    g.step();
    let all = 8 * PRODUCT + PRODUCT / 4; // 3 + 3 + 3의 75%(3홉)
    assert_eq!(g.state.factions[0].gathered, all);
    assert_eq!(g.gathered(1), 3);
    g.break_in(1, 2);
    g.step();
    assert!(g.state.provinces[2].in_battle);
    assert_eq!(g.gathered(0), 3, "싸우는 칸과, 그 너머의 칸이 멈춘다");
    assert_eq!(g.state.factions[0].potential, 9 * PRODUCT);
    assert_eq!(g.gathered(1), 3, "공격자가 떠나온 칸은 그대로 돈다");
    g.state.divisions.remove(0);
    g.step();
    assert_eq!(g.state.factions[0].gathered, all, "끝나면 바로 돌아온다");
}

/// 공격 명령과 걸어오는 것만으로는 멈추지 않는다.
#[test]
fn an_approaching_attack_does_not_stop_a_province() {
    let mut world = line("0011");
    world.provinces[2].hub = 1;
    world.provinces[2].factory = 2;
    add_division(&mut world, 0, 1, None);
    add_division(&mut world, 1, 2, None);
    let mut g = Game::new(world);
    let attack = Order::March {
        division: DivisionId(1),
        path: vec![p(2)],
        afresh: false,
    };
    g.order(&[Command {
        faction: side(0),
        order: attack,
    }]);
    while g.d(1).entry.is_none() {
        assert_eq!(g.gathered(1), 6);
        g.step();
    }
    assert_eq!(g.gathered(1), 0, "들어온 틱부터 멈춘다");
}

// ---- 철도 (§27.2)

/// 허브 0(앞)과 3(뒤)을 철도로 잇고, 뒤에만 재고가 있다.
fn two_hubs(level: u8) -> Game {
    let mut world = line("00001");
    world.provinces[0].hub = 1;
    world.provinces[3].hub = 1;
    for at in 0..3 {
        add_rail(&mut world, at, at + 1, level);
    }
    let mut g = Game::new(world);
    g.set_stock(3, 2000);
    g
}

/// 철도는 레벨만큼 나르고, 허브가 없는 칸을 지난다. 가장 좁은 곳이 전체를 정한다. 분배 능력은
/// 쓰지 않는다.
#[test]
fn rails_carry_up_to_their_level_through_provinces_without_hubs() {
    for level in [1u8, 2, 5] {
        let mut g = two_hubs(level);
        g.step();
        let carried = 60 * i64::from(level);
        assert_eq!(g.stock(0), carried);
        assert_eq!(g.flow(0, 1), -carried, "큰 번호에서 작은 번호로");
        assert_eq!(g.flow(1, 2), -carried);
        assert!(g.state.provinces.iter().all(|p| p.load == 0));
    }
    let mut g = two_hubs(5);
    g.state.rails[1].level = 1;
    g.step();
    assert_eq!(g.stock(0), 60);
}

/// 흐름의 부호는 철도마다의 번호 순서를 따른다: 가운데 칸의 번호가 양 끝보다 커도 맞다.
#[test]
fn the_sign_of_a_flow_follows_each_rail() {
    let mut world = world("001", &[(0, 2), (1, 2)]);
    world.initial_control[2] = Some(side(0));
    world.provinces[0].hub = 1;
    world.provinces[1].hub = 1;
    add_rail(&mut world, 0, 2, 1);
    add_rail(&mut world, 1, 2, 1);
    let mut g = Game::new(world);
    g.set_stock(1, 1000);
    g.step();
    assert_eq!(
        (g.flow(1, 2), g.flow(0, 2)),
        (60, -60),
        "1에서 2를 지나 0으로"
    );
}

/// 재고는 양이 아니라 저장량에 대한 비율로 고르게 된다. 고르면 더 나르지 않는다.
#[test]
fn stocks_level_out_by_share_of_storage() {
    let mut g = two_hubs(2);
    g.state.provinces[0].hub = 2; // 6,000까지. 뒤는 3,000까지
    for _ in 0..40 {
        g.step();
    }
    assert!((g.stock(0) - 1333).abs() <= 1, "{}", g.stock(0));
    assert!((g.stock(3) - 667).abs() <= 1, "{}", g.stock(3));
    g.step();
    assert_eq!(g.flow(0, 1), 0);
}

/// 분배 능력이 다한 허브에 재고가 남아 있으면 까닭은 분배 능력이다. 단위로 내리고 남은 자투리
/// 능력 때문에 있지도 않은 철도를 탓하지 않는다.
#[test]
fn leftover_throughput_is_not_blamed_on_a_railway() {
    let mut world = line("0000001");
    world.provinces[0].hub = 1;
    for at in [3, 5, 0] {
        add_division(&mut world, 0, at, None);
    }
    let mut g = Game::new(world);
    g.set_stock(0, 1500);
    for (id, lost) in [(1, 50), (2, 100), (3, 300)] {
        g.hurt(id, lost);
    }
    g.step();
    let why = [1, 2, 3].map(|id| g.d(id).shortage);
    let full = Some(Shortage::Throughput);
    assert!(g.stock(0) > 1000);
    assert_eq!(why, [None, full, full]);
}

/// 딱 채울 수 있는 만큼은 한 단위도 덜 주지 않는다: 효율 75%의 두 사단이 120을 어떻게 나눠도
/// 허브의 160을 딱 쓴다.
#[test]
fn a_hub_gives_exactly_what_its_throughput_allows() {
    let mut world = line("00001");
    world.provinces[0].hub = 1;
    add_division(&mut world, 0, 3, None);
    add_division(&mut world, 0, 3, None);
    for first in 1..120 {
        let mut g = Game::new(world.clone());
        g.set_stock(0, 1500);
        g.hurt(1, first);
        g.hurt(2, 500);
        g.step();
        assert_eq!(g.state.factions[0].repaired, 120 * PRODUCT, "{first}");
        assert_eq!(g.state.provinces[0].load, 160 * PRODUCT);
    }
}

/// 효율들의 최소공배수가 너무 커서 능력을 정확히 쪼개 셀 수 없는 표에서도 같다.
#[test]
fn an_odd_table_does_not_cost_a_unit() {
    let mut world = line("00000000001");
    world.rules.economy.delivery = vec![997, 991, 983, 977, 971, 967, 953, 947, 941, 750];
    world.provinces[0].hub = 1;
    for at in [9, 0, 1, 2, 3, 4, 5, 6, 7, 8] {
        add_division(&mut world, 0, at, None);
    }
    let mut g = Game::new(world);
    g.set_stock(0, 1500);
    for id in 1..=10 {
        g.hurt(id, 500);
    }
    g.step();
    assert_eq!(g.d(1).strength, 9_500 + 120);
}

/// 철도가 없으면 이웃한 허브끼리도 나르지 못한다.
#[test]
fn hubs_without_a_rail_do_not_share() {
    let mut world = line("001");
    world.provinces[0].hub = 1;
    world.provinces[1].hub = 1;
    let mut g = Game::new(world);
    g.set_stock(1, 2000);
    g.step();
    assert_eq!((g.stock(0), g.stock(1)), (0, 2000));
}

/// 철도가 지나는 칸에서 싸우면 그 길이 끊기고, 다른 길이 있으면 돌아간다. 빼앗겨도 같다. 길이
/// 다시 열리면 바로 쓴다.
#[test]
fn a_fight_on_the_railway_cuts_it_and_a_detour_takes_over() {
    // 허브 0과 4. 가까운 길 0-1-4, 먼 길 0-2-3-4. 5의 적이 1로 들어온다.
    let edges = [(0, 1), (1, 4), (0, 2), (2, 3), (3, 4), (1, 5)];
    let mut world = world("000001", &edges);
    world.provinces[0].hub = 1;
    world.provinces[4].hub = 1;
    for (a, b) in [(0, 1), (1, 4), (0, 2), (2, 3), (3, 4)] {
        add_rail(&mut world, a, b, 1);
    }
    add_division(&mut world, 1, 5, None);
    add_division(&mut world, 0, 1, None);
    let mut g = Game::new(world);
    g.set_stock(4, 100);
    g.step();
    assert_eq!((g.flow(0, 1), g.flow(0, 2)), (-50, 0), "가까운 길로 나른다");

    g.set_stock(4, 1000);
    g.break_in(1, 1);
    g.step();
    assert_eq!(
        (g.flow(0, 1), g.flow(1, 4)),
        (0, 0),
        "싸우는 칸은 지나지 못한다"
    );
    assert_eq!((g.flow(0, 2), g.flow(3, 4)), (-60, -60), "돌아간다");

    g.state.provinces[2].controller = Some(side(1));
    let before = g.stock(0);
    g.step();
    assert_eq!(g.flow(0, 2), 0, "빼앗긴 칸도 지나지 못한다");
    assert!(g.stock(0) <= before);

    g.state.divisions.remove(0);
    g.step();
    assert_eq!(g.flow(0, 1), -60, "싸움이 끝나면 바로 이어진다");
}

// ---- 분배 (§27.2, §27.3)

/// 먼 사단에게 주면 분배 능력이 더 든다. 받은 생산품의 값어치는 그대로다.
#[test]
fn distance_costs_throughput_not_products() {
    for (hops, given) in [(0, 160), (2, 160), (3, 120), (4, 80), (5, 40), (6, 0)] {
        let mut world = line("00000001");
        world.provinces[0].hub = 1;
        add_division(&mut world, 0, hops, None);
        let mut g = Game::new(world);
        g.set_stock(0, 3000);
        g.hurt(1, 1000);
        g.step();
        assert_eq!(g.d(1).strength, 9_000 + given, "{hops} hops");
        assert_eq!(g.stock(0), 3000 - i64::from(given), "준 만큼만 준다");
        let full = if given > 0 { 160 * PRODUCT } else { 0 };
        assert_eq!(g.state.provinces[0].load, full);
        let why = if given > 0 {
            Shortage::Throughput
        } else {
            Shortage::NoHub
        };
        assert_eq!(g.d(1).shortage, Some(why));
    }
}

/// 여러 허브에서 함께 받고, 모자란 만큼보다 더 받지 않는다.
#[test]
fn several_hubs_feed_one_division_up_to_its_need() {
    let mut world = line("0001");
    world.provinces[0].hub = 1;
    world.provinces[2].hub = 1;
    add_division(&mut world, 0, 1, None);
    let mut g = Game::new(world);
    g.set_stock(0, 1000);
    g.set_stock(2, 1000);
    g.hurt(1, 300);
    g.step();
    assert_eq!(g.d(1).strength, 10_000, "한 허브로는 160까지다");
    assert_eq!(g.d(1).shortage, None);
    assert_eq!(g.stock(0) + g.stock(2), 1700);
    g.step();
    assert_eq!(g.stock(0) + g.stock(2), 1700, "다 찬 사단은 쓰지 않는다");
}

/// 싸우는 사단이 먼저다. 그다음은 군 번호, 사단 번호 순이다. 위의 것이 다 받지 못해도 남는
/// 것은 다음으로 간다.
#[test]
fn fighting_divisions_come_first() {
    let mut world = line("00011");
    world.provinces[0].hub = 1;
    world.provinces[4].hub = 1;
    add_division(&mut world, 0, 1, None); // 1: 쉰다
    add_division(&mut world, 0, 1, None); // 2: 쉰다
    add_division(&mut world, 0, 2, None); // 3: 3에 들어가 싸운다(0에서 3홉)
    add_division(&mut world, 1, 3, None);
    let mut g = Game::new(world);
    g.set_stock(0, 100);
    for id in 1..=3 {
        g.hurt(id, 80);
    }
    g.break_in(3, 3);
    g.step();
    assert_eq!(g.state.factions[0].repaired, 100 * PRODUCT);
    assert_eq!((g.d(1).strength, g.d(2).strength), (9_940, 9_920));
    assert_eq!(g.d(1).shortage, Some(Shortage::Stock));
    assert!(g.d(3).shortage.is_none(), "싸우는 사단은 다 받았다");
}

/// 같은 부류에서는 군 번호, 사단 번호 순이고 군에 들지 않은 사단이 마지막이다.
#[test]
fn armies_order_the_divisions_of_one_kind() {
    let mut world = line("001");
    world.provinces[0].hub = 1;
    let (first, second) = (add_army(&mut world, 0, "A"), add_army(&mut world, 0, "B"));
    for army in [None, Some(second), Some(first), Some(first)] {
        add_division(&mut world, 0, 0, army);
    }
    let mut g = Game::new(world);
    for id in 1..=4 {
        g.hurt(id, 40);
    }
    let mut healed = Vec::new();
    for _ in 0..4 {
        g.set_stock(0, 40);
        g.step();
        healed.push((1..=4).filter(|&id| g.d(id).strength == 10_000).count());
        if healed.len() == 1 {
            assert_eq!(g.d(3).strength, 10_000, "군 1의 앞 번호가 먼저다");
        } else if healed.len() == 2 {
            assert_eq!(g.d(4).strength, 10_000, "그다음 군 1의 뒤 번호");
        } else if healed.len() == 3 {
            assert_eq!(g.d(2).strength, 10_000, "그다음 군 2");
        }
    }
    assert_eq!(healed, [1, 2, 3, 4], "한 틱에 하나씩 찼다");
}

/// 교전 중인 칸에 있어도 후퇴하는 사단은 싸우는 사단보다 뒤다.
#[test]
fn a_retreating_division_yields_to_those_who_fight() {
    let mut world = line("00011");
    world.provinces[0].hub = 1;
    world.provinces[4].hub = 1;
    add_division(&mut world, 0, 1, None); // 1: 후퇴한다
    add_division(&mut world, 0, 1, None); // 2: 싸운다
    add_division(&mut world, 1, 3, None);
    let mut g = Game::new(world);
    g.hurt(1, 80);
    g.hurt(2, 80);
    g.set_stock(0, 100);
    let invader = &mut g.state.divisions[2];
    invader.entry = Some(Entry {
        from: p(2),
        tick: 0,
    });
    invader.location = p(1);
    let d = &mut g.state.divisions[0];
    (d.retreating, d.org) = (true, 0);
    d.path.push_back(p(0));
    g.step();
    assert_eq!(g.state.factions[0].repaired, 100 * PRODUCT);
    assert!(g.d(2).shortage.is_none(), "싸우는 사단은 다 받았다");
    assert_eq!(g.d(1).strength, 9_940);
}

/// 주인이 있어도 들어갈 수 없는 칸(호수)으로는 모이지도 나눠 주지도 못한다.
#[test]
fn products_do_not_cross_impassable_land() {
    let mut world = line("0001");
    world.terrains.push(Terrain {
        key: "lake".into(),
        name: "Lake".into(),
        passable: false,
        ..plains()
    });
    world.provinces[1].terrain = TerrainId(1);
    world.provinces[0].hub = 1;
    world.provinces[2].factory = 1;
    add_division(&mut world, 0, 2, None);
    let mut g = Game::new(world);
    assert_eq!(g.d(1).supply, 0);
    g.set_stock(0, 1000);
    g.hurt(1, 100);
    g.step();
    assert_eq!((g.gathered(0), g.zone(0, 2)), (0, None));
    assert_eq!((g.d(1).strength, g.d(1).supply), (9_900, 0));
    assert_eq!(g.stock(0), 1000);

    // 다른 허브가 닿아도, 호수 너머의 허브까지 더해지지는 않는다.
    g.state.provinces[2].hub = 1;
    g.step();
    assert_eq!((g.d(1).strength, g.stock(0)), (9_900 + 3, 1000));
    assert_eq!(g.d(1).shortage, Some(Shortage::Stock));
}

/// 시작할 때 이미 사단마다 닿는 허브의 효율이 적혀 있다.
#[test]
fn the_first_state_knows_how_well_hubs_reach() {
    let mut world = line("00000001");
    world.provinces[0].hub = 1;
    for at in [0, 3, 6] {
        add_division(&mut world, 0, at, None);
    }
    let g = Game::new(world);
    assert_eq!([1, 2, 3].map(|id| g.d(id).supply), [1000, 750, 0]);
}

/// 나눠 주는 길도 적의 땅을 지나지 못한다. 가까운 허브가 비었다고 적 너머의 허브가 주지 않는다.
#[test]
fn delivery_does_not_cross_enemy_land() {
    let mut world = line("0010");
    world.provinces[0].hub = 1;
    world.provinces[3].hub = 1;
    add_division(&mut world, 0, 1, None);
    let mut g = Game::new(world);
    g.set_stock(3, 1000);
    g.hurt(1, 100);
    g.step();
    assert_eq!((g.d(1).strength, g.stock(3)), (9_900, 1000));
    assert_eq!(g.d(1).shortage, Some(Shortage::Stock));
    g.state.provinces[2].controller = Some(side(0));
    g.step();
    assert_eq!((g.d(1).strength, g.stock(3)), (10_000, 900));
}

/// 교전 중인 허브는 들이지도 내지도 못하고 재고는 남는다. 거기서 싸우는 사단은 뒤의 허브가
/// 먹인다. 빼앗기면 재고가 넘어간다.
#[test]
fn a_hub_in_battle_is_frozen_and_changes_hands_with_its_stock() {
    let mut world = line("00011");
    world.provinces[1].hub = 1;
    world.provinces[2].hub = 1;
    world.provinces[4].hub = 1;
    world.provinces[2].factory = 5;
    add_rail(&mut world, 1, 2, 5);
    add_division(&mut world, 1, 3, None);
    add_division(&mut world, 0, 2, None);
    let mut g = Game::new(world);
    g.set_stock(1, 500);
    g.set_stock(2, 900);
    // 싸움이 나기 전에는 이 허브가 준다.
    g.hurt(2, 50);
    g.step();
    assert!(g.state.provinces[2].load > 0);
    g.set_stock(1, 500);
    g.set_stock(2, 900);
    g.hurt(2, 50);
    g.break_in(1, 2);
    g.step();
    assert!(g.state.provinces[2].in_battle);
    assert_eq!(g.stock(2), 900);
    assert_eq!(g.state.provinces[2].load, 0);
    assert_eq!(g.flow(1, 2), 0);
    assert_eq!(g.stock(1), 450, "뒤의 허브에서 받았다");
    assert_eq!(g.state.factions[0].repaired, 50 * PRODUCT);
    // 지키던 사단이 사라지면 그 틱에 주인이 바뀌고 재고도 그쪽의 것이다.
    g.state.divisions.remove(1);
    g.step();
    assert_eq!(g.state.provinces[2].controller, Some(side(1)));
    assert_eq!(g.gathered(1), 15, "새 주인의 생산 시설로 돈다");
    let used = g.state.factions[1].repaired / PRODUCT;
    assert_eq!(g.stock(2), 900 + 15 - used);
}

/// 전선의 허브가 마르면 뒤에서 철도로 채운다. 철도가 좁으면 다 채우지 못하고, 까닭은 철도다.
/// 뒤에도 없으면 재고 부족이다.
#[test]
fn a_narrow_railway_is_named_as_the_reason() {
    let mut g = two_hubs(1);
    g.state.divisions.clear();
    let mut world = g.engine.world().clone();
    add_division(&mut world, 0, 0, None);
    world.provinces[3].hub = 1;
    // 3의 허브는 0에서 3홉이라 직접도 닿는다. 닿지 않게 표를 줄인다.
    world.rules.economy.delivery = vec![1000, 1000, 1000];
    let mut g = Game::new(world);
    g.set_stock(3, 2000);
    g.hurt(1, 5000);
    g.step();
    assert_eq!(g.d(1).strength, 5_060);
    assert_eq!(g.d(1).shortage, Some(Shortage::Rail));
    assert_eq!(g.flow(2, 3).abs(), 60);
    g.set_stock(3, 10);
    g.step();
    assert_eq!(g.d(1).strength, 5_070);
    assert_eq!(g.d(1).shortage, Some(Shortage::Stock));
}

/// 철도를 넓히면 정말 더 받는 것에만 철도를 까닭으로 적는다. 남은 재고를 앞의 순위가 먼저 가져갈
/// 것이면 뒤의 순위는 재고 부족이고, 낮은 순위가 가까이서 써 버린 재고를 높은 순위가 철도 때문에
/// 받지 못했으면 철도다.
#[test]
fn the_railway_is_the_reason_only_if_a_wider_one_would_bring_more() {
    // 허브 0과 4를 철도(틱당 60)가 잇는다. 허브에서 1홉까지만 닿는다.
    let mut world = line("000001");
    for at in [0, 4] {
        world.provinces[at].hub = 1;
    }
    for at in 0..4 {
        add_rail(&mut world, at, at + 1, 1);
    }
    world.rules.economy.delivery = vec![1000, 1000];
    for at in [4, 4, 0] {
        add_division(&mut world, 0, at, None);
    }
    let reasons = |near: i64, hurt: [i32; 3]| {
        let mut g = Game::new(world.clone());
        g.set_stock(0, near);
        for (id, lost) in (1..).zip(hurt) {
            g.hurt(id, lost);
        }
        g.step();
        [(1, hurt[0]), (2, hurt[1]), (3, hurt[2])].map(|(id, lost)| {
            let d = g.d(id);
            (d.strength - (10_000 - lost), d.shortage)
        })
    };
    let (rail, stock) = (Some(Shortage::Rail), Some(Shortage::Stock));
    // 뒤에 40이 남았지만, 철도가 넓었으면 앞의 사단이 가져갔다.
    assert_eq!(
        reasons(100, [500, 500, 0]),
        [(60, rail), (0, stock), (0, None)]
    );
    // 넓었으면 둘째도 받았다.
    assert_eq!(
        reasons(600, [100, 50, 0]),
        [(60, rail), (0, rail), (0, None)]
    );
    // 남은 것이 없어도, 첫째가 받을 것을 셋째가 가까이서 써 버렸다.
    assert_eq!(
        reasons(100, [500, 0, 500]),
        [(60, rail), (0, None), (40, stock)]
    );
}

// ---- 비축 (§27.4)

/// 처음 재고는 시나리오의 비율이고, 넘치는 것은 사라진다.
#[test]
fn storage_has_a_limit_and_the_scenario_sets_the_start() {
    let mut world = line("001");
    world.provinces[0].hub = 2;
    world.provinces[0].factory = 10;
    world.initial_stock = 250;
    let mut g = Game::new(world);
    assert_eq!(g.stock(0), 1500);
    g.set_stock(0, 5990);
    g.step();
    assert_eq!(g.stock(0), 6000);
    assert_eq!(g.state.factions[0].wasted, 20 * PRODUCT);
}

/// 이번에 모인 것과 있던 재고를 함께 본다: 가득 찬 허브에 모여도, 철도로 빈 곳에 보낼 수
/// 있으면 버리지 않는다. 주는 것이 쌓는 것보다 먼저다.
#[test]
fn nothing_is_wasted_while_another_hub_has_room() {
    let mut world = line("00001");
    world.provinces[0].hub = 1;
    world.provinces[3].hub = 1;
    world.provinces[3].factory = 10;
    for at in 0..3 {
        add_rail(&mut world, at, at + 1, 1);
    }
    let mut g = Game::new(world);
    g.set_stock(3, 3000);
    g.set_stock(0, 2980);
    g.step();
    assert_eq!((g.stock(0), g.stock(3)), (3000, 3000));
    assert_eq!(g.state.factions[0].wasted, 10 * PRODUCT);
}

// ---- 회복과 전투 (§27.6)

/// 받은 만큼 한 틱에 다 찬다. 가만히 있거나 걷는 데는 들지 않는다.
#[test]
fn a_full_supply_heals_in_one_tick_and_idling_is_free() {
    let mut world = line("0001");
    world.provinces[0].hub = 1;
    add_division(&mut world, 0, 1, None);
    let mut g = Game::new(world);
    g.set_stock(0, 1000);
    g.hurt(1, 150);
    g.step();
    assert_eq!((g.d(1).strength, g.stock(0)), (10_000, 850));
    assert_eq!(g.d(1).received, 150 * PRODUCT);
    let walk = Order::March {
        division: DivisionId(1),
        path: vec![p(2)],
        afresh: false,
    };
    g.order(&[Command {
        faction: side(0),
        order: walk,
    }]);
    for _ in 0..12 {
        g.step();
    }
    assert_eq!((g.d(1).location, g.stock(0)), (p(2), 850));
    assert_eq!(g.d(1).received, 0, "지난 틱의 양이다");
}

/// 조직력은 허브가 닿기만 하면 돌아온다: 재고가 없어도, 멀어도 같은 빠르기다. 끊기면 병력도
/// 조직력도 돌아오지 않고, 저절로 줄지도 않는다.
#[test]
fn organization_needs_a_route_and_isolation_takes_nothing_away() {
    for at in [0, 5] {
        let mut world = line("0000001");
        world.provinces[0].hub = 1;
        add_division(&mut world, 0, at, None);
        let mut g = Game::new(world);
        g.hurt(1, 100);
        g.state.divisions[0].org = 300;
        g.step();
        assert_eq!((g.d(1).org, g.d(1).strength), (310, 9_900));
        assert_eq!(g.d(1).shortage, Some(Shortage::Stock));
        // 길을 끊는다. 허브 위의 사단은 허브를 잃은 것으로 친다.
        g.state.provinces[0].controller = Some(side(1));
        if at == 0 {
            g.state.provinces[0].controller = Some(side(0));
            g.state.provinces[0].hub = 0;
            g.state.provinces[0].stock = 0;
        }
        for _ in 0..30 {
            g.step();
        }
        assert_eq!((g.d(1).org, g.d(1).strength), (310, 9_900));
        assert_eq!(g.d(1).supply, 0);
        assert_eq!(g.d(1).shortage, Some(Shortage::NoHub));
    }
}

/// 싸우는 동안 병력은 채워지고 조직력은 돌아오지 않는다. 싸움은 채운 병력으로 한다.
#[test]
fn strength_heals_in_battle_before_the_blows_and_organization_does_not() {
    let fight = |stock: i64, lost: i32| {
        let mut world = line("0011");
        world.provinces[0].hub = 5;
        world.provinces[3].hub = 1;
        add_division(&mut world, 0, 1, None);
        add_division(&mut world, 1, 2, None);
        let mut g = Game::new(world);
        g.set_stock(0, stock);
        g.hurt(1, lost);
        g.break_in(1, 2);
        g.step();
        g
    };
    let (healed, fresh, hurt) = (fight(3000, 800), fight(3000, 0), fight(0, 800));
    let blow = |g: &Game| 1000 - g.d(2).org;
    assert_eq!(blow(&healed), blow(&fresh), "채운 다음에 친다");
    assert!(blow(&hurt) < blow(&fresh));
    assert_eq!(healed.state.factions[0].repaired, 800 * PRODUCT);
    assert_eq!(healed.d(1).strength, fresh.d(1).strength);
    assert!(healed.d(1).org < 1000);
}

/// 전투력에 보급은 들지 않는다: 허브가 닿지 않아도 병력이 같으면 똑같이 친다.
#[test]
fn being_cut_off_does_not_weaken_the_blow() {
    let blow = |hub: u8| {
        let mut world = line("0011");
        world.provinces[0].hub = hub;
        world.provinces[3].hub = 1;
        add_division(&mut world, 0, 1, None);
        add_division(&mut world, 1, 2, None);
        let mut g = Game::new(world);
        g.break_in(1, 2);
        g.step();
        assert_eq!(g.d(1).supply > 0, hub > 0);
        g.d(2).org
    };
    assert_eq!(blow(1), blow(0));
}

/// 길목이나 허브에서 싸우느라 닿지 않으면 교전 때문이라고 알린다.
#[test]
fn a_route_through_a_battle_is_reported_as_severed() {
    let mut world = world("00001", &[(0, 1), (1, 2), (1, 4)]);
    world.provinces[0].hub = 1;
    world.provinces[4].hub = 1;
    add_division(&mut world, 1, 4, None);
    add_division(&mut world, 0, 1, None);
    add_division(&mut world, 0, 2, None);
    let mut g = Game::new(world);
    g.break_in(1, 1);
    g.step();
    assert_eq!(g.d(3).shortage, Some(Shortage::Severed));
    assert_eq!(g.d(2).shortage, None, "싸우는 칸은 길의 끝이 될 수 있다");
}

/// 적의 칸에서 물러나는 사단에게는 주지 않는다. 아군 칸에 닿으면 다시 받는다.
#[test]
fn a_retreat_through_enemy_land_gets_nothing() {
    let mut world = line("0011");
    world.provinces[0].hub = 5;
    world.provinces[3].hub = 1;
    add_division(&mut world, 0, 1, None);
    add_division(&mut world, 1, 2, None);
    let mut g = Game::new(world);
    g.set_stock(0, 3000);
    g.hurt(1, 100);
    let d = &mut g.state.divisions[0];
    (d.location, d.retreating, d.org) = (p(2), true, 0);
    d.path.push_back(p(1));
    g.step();
    while g.d(1).retreating {
        assert_eq!(g.d(1).strength, 9_900);
        assert_eq!(g.d(1).shortage, Some(Shortage::Retreating));
        g.step();
    }
    assert_eq!(g.d(1).strength, 10_000);
}

// ---- 무작위 판 (§27.4, §27.9)

/// 허브가 없는 칸에는 쌓이지 않는다: 철도로 들어온 만큼 나간다.
fn assert_relays_keep_nothing(state: &State) {
    let mut net = vec![0; state.provinces.len()];
    for rail in &state.rails {
        net[rail.a.index()] -= rail.flow;
        net[rail.b.index()] += rail.flow;
    }
    for (province, net) in state.provinces.iter().zip(net) {
        assert!(province.hub > 0 || net == 0, "tick {}", state.tick);
    }
}

/// 무작위 판에서 생산품이 생기거나 사라지지 않고, 상태가 늘 규칙 안에 있고, 대체 답을 쓰지
/// 않는다.
#[test]
fn random_matches_never_create_or_lose_products() {
    for (world, seed) in [
        (grid(12, 8, 3, 20), 1),
        (grid(12, 8, 2, 30), 2),
        (mixed_grid(), 3),
    ] {
        let mut script = Script::new(&world, seed);
        let mut g = Game::new(world.clone());
        let (mut repaired, mut carried, mut short) = (0, 0, 0);
        for _ in 0..600 {
            let before = stocks(&g.state);
            let commands = script.commands(&world, &g.state, 40);
            let result = g.engine.step(&mut g.state, &commands);
            assert_eq!(result.approximated, []);
            assert_conserved(before, &g.state);
            assert_relays_keep_nothing(&g.state);
            g.state.check(&world).unwrap();
            repaired += g.state.factions.iter().map(|f| f.repaired).sum::<i64>();
            carried += g.state.rails.iter().map(|r| r.flow.abs()).sum::<i64>();
            short += g
                .state
                .divisions
                .iter()
                .filter(|d| d.shortage.is_some())
                .count();
        }
        assert!(
            repaired > 0 && carried > 0 && short > 0,
            "볼 것이 있는 판이다"
        );
    }
}

// ---- 규칙의 값마다 제자리에 쓰이는가

/// 집결표와 분배표는 따로다. 둘이 다르면 모이는 칸과 받는 칸이 갈린다.
#[test]
fn gathering_and_delivery_have_tables_of_their_own() {
    let mut world = line("00000001");
    world.rules.economy.gathering = vec![1000, 500, 0];
    world.rules.economy.delivery = vec![800, 800, 800, 400];
    world.provinces[0].hub = 1;
    for at in 0..5 {
        world.provinces[at].factory = 10;
        add_division(&mut world, 0, at, None);
    }
    let mut g = Game::new(world);
    g.set_stock(0, 1000);
    for id in 1..=5 {
        g.hurt(id, 8);
    }
    g.step();
    assert_eq!(
        g.gathered(0),
        30 + 15,
        "0홉은 모두, 1홉은 절반, 그 밖은 없다"
    );
    let supply = [1, 2, 3, 4, 5].map(|id| g.d(id).supply);
    assert_eq!(supply, [800, 800, 800, 400, 0]);
    assert_eq!(g.d(4).strength, 10_000, "모이지 않는 칸의 사단도 받는다");
    assert_eq!(g.d(5).strength, 9_992);
    let load = g.state.provinces[0].load;
    assert_eq!(load, (3 * 8 * 1000 / 800 + 8 * 1000 / 400) * PRODUCT);
    let zones = [0, 1, 2].map(|at| g.zone(0, at));
    assert_eq!(zones, [Some((0, 1000)), Some((0, 500)), None]);
}

/// 병력 1을 채우는 값이 1이 아니면 그만큼 더 들고, 모자라면 그만큼 덜 채운다.
#[test]
fn strength_costs_what_the_rules_say() {
    let mut world = line("0001");
    world.rules.economy.repair_cost = 2500;
    world.provinces[0].hub = 1;
    add_division(&mut world, 0, 0, None);
    let healed = |stock: i64, lost: i32| {
        let mut g = Game::new(world.clone());
        g.set_stock(0, stock);
        g.hurt(1, lost);
        g.step();
        let book = g.state.factions[0].repaired;
        (g.d(1).strength - (10_000 - lost), book, g.d(1).shortage)
    };
    assert_eq!(healed(1000, 40), (40, 100 * PRODUCT, None));
    let poor = healed(99, 40);
    assert_eq!(poor, (39, 97_500, Some(Shortage::Stock)));
    // 분배 능력 160으로 채우는 것은 64다.
    let slow = healed(1000, 500);
    assert_eq!(slow, (64, 160 * PRODUCT, Some(Shortage::Throughput)));
}
