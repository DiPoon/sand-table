//! 바다의 규칙(rules.md §11)이 장면으로 맞는가.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

mod common;

use common::{Game, p, send, side, world};
use sim::testkit::{add_division, armor, faction, flood, grid, idle_factories, warship};
use sim::{
    Build, Command, DefeatCause, Division, FactionId, Membership, Order, PRODUCT, ProvinceId,
    RejectReason, SplitMix64, State, UnitTypeId, World,
};

/// 좁은 바다. 칸 0과 1이 진영 0의 땅, 2와 3이 바다, 4와 5가 진영 1의 땅이다. 이웃한 번호끼리 이어져 있고,
/// 바닷길 하나는 40km라 다섯 틱이다. 아무도 저절로 지지 않게 양쪽의 안쪽 칸에 시설을 둔다.
fn channel() -> World {
    let mut world = world("000111", &[(0, 1), (4, 5)]);
    flood(&mut world, 2, &[1, 3]);
    flood(&mut world, 3, &[2, 4]);
    idle_factories(&mut world, &[0, 5]);
    world
}

fn game(troops: &[(usize, usize)]) -> Game {
    let mut world = channel();
    for &(side, at) in troops {
        add_division(&mut world, side, at, None);
    }
    Game::new(world)
}

impl Game {
    fn wait(&mut self, ticks: usize) {
        for _ in 0..ticks {
            self.step();
        }
    }

    fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        for _ in 0..2000 {
            if done(self) {
                return;
            }
            self.step();
        }
        panic!("never: {what}");
    }

    fn set_org(&mut self, id: u32, org: i32) {
        let index = self.state.division_index(sim::DivisionId(id)).unwrap();
        self.state.divisions[index].org = org;
    }

    fn alive(&self, id: u32) -> bool {
        self.state.division(sim::DivisionId(id)).is_some()
    }
}

/// 사단은 해안에서 배를 타고 바다를 지나 건너편 빈 땅에 내려 차지한다.
#[test]
fn a_division_sails_across_and_takes_an_empty_shore() {
    let mut g = game(&[(0, 1)]);
    g.order(vec![g.march(1, &[2, 3, 4])]);
    g.wait(4);
    assert_eq!(g.d(1).location, p(2));
    // 바다는 지나가도 주인이 생기지 않는다.
    assert_eq!(g.state.controller(p(2)), None);
    g.wait(5);
    assert_eq!(g.d(1).location, p(3));
    g.wait(5);
    assert_eq!(g.d(1).location, p(4));
    assert_eq!(g.state.controller(p(4)), Some(side(0)));
    assert_eq!(g.state.controller(p(2)), None);
}

/// 바다에서는 어느 사단이나 같은 빠르기다. 땅에서 두 배 빠른 기갑도 그렇다.
#[test]
fn every_division_sails_at_the_same_speed() {
    let mut world = channel();
    world.unit_types.push(armor());
    add_division(&mut world, 0, 1, None);
    add_division(&mut world, 0, 1, None);
    world.initial_divisions[1].unit_type = UnitTypeId(1);
    let mut g = Game::new(world);
    g.order(vec![g.march(1, &[2, 3, 4]), g.march(2, &[2, 3, 4])]);
    while g.d(1).location != p(4) {
        assert_eq!(g.d(1).location, g.d(2).location);
        assert_eq!(g.d(1).progress, g.d(2).progress);
        g.step();
    }
    assert_eq!(g.d(2).location, p(4));
}

/// 길은 이웃한 칸만 잇는다. 해안이 아닌 땅에서 바다로, 바다 한 칸을 건너뛰어서는 가지 못한다.
#[test]
fn a_route_cannot_skip_the_shore_or_a_sea() {
    let mut g = game(&[(0, 0)]);
    let refused = |g: &mut Game, path: &[usize]| {
        let order = g.march(1, path);
        let command = sim::Command {
            faction: side(0),
            order,
        };
        g.give(&[command])
    };
    assert_eq!(refused(&mut g, &[2]), [RejectReason::InvalidRoute]);
    assert_eq!(refused(&mut g, &[1, 3]), [RejectReason::InvalidRoute]);
    assert_eq!(refused(&mut g, &[1, 2, 4]), [RejectReason::InvalidRoute]);
    assert_eq!(refused(&mut g, &[1, 2, 3, 4]), []);
}

/// 바다에서는 싸우지 못하고, 적대 사단끼리 지나치며, 조직력이 돌아오지 않는다.
#[test]
fn divisions_at_sea_neither_fight_nor_rest() {
    let mut g = game(&[(0, 1), (1, 4), (0, 1)]);
    for id in [1, 2, 3] {
        g.set_org(id, 500);
    }
    g.order(vec![g.march(1, &[2, 3]), g.march(2, &[3, 2])]);
    g.wait(20);
    assert_eq!((g.d(1).location, g.d(2).location), (p(3), p(2)));
    // 한쪽이 먼저 나선 길을 다른 쪽이 거슬러 가도 막히지 않는다.
    g.order(vec![g.march(1, &[2])]);
    g.order(vec![g.march(2, &[3])]);
    g.wait(5);
    assert_eq!((g.d(1).location, g.d(2).location), (p(2), p(3)));
    // 다른 나라의 부대가 없으면 교전이 아니다.
    assert!(!g.state.is_embattled(p(2)) && !g.state.embattled()[2]);
    // 같은 틱에 마주 나서도 그렇다. 어느 쪽도 한 틱을 기다리지 않는다.
    let together = vec![g.march(1, &[3]), g.march(2, &[2])];
    g.order(together);
    g.wait(4);
    assert_eq!((g.d(1).location, g.d(2).location), (p(3), p(2)));
    let together = vec![g.march(1, &[2]), g.march(2, &[3])];
    g.order(together);
    g.wait(4);
    assert_eq!((g.d(1).location, g.d(2).location), (p(2), p(3)));
    // 같은 칸에 함께 서 있어도 그렇다.
    g.order(vec![g.march(2, &[2])]);
    g.wait(20);
    assert_eq!((g.d(1).location, g.d(2).location), (p(2), p(2)));
    assert!(!g.state.provinces[2].in_battle);
    assert!(g.state.is_embattled(p(2)) && g.state.embattled()[2]);
    for id in [1, 2] {
        assert_eq!((g.d(id).strength, g.d(id).role), (10_000, None));
        assert!(g.d(id).org < 600, "바다에서 쉬었다: {}", g.d(id).org);
    }
    // 해안에 남은 사단은 되찾았다.
    assert!(g.d(3).org > 600);
    let org = g.d(1).org;
    g.wait(30);
    assert_eq!(g.d(1).org, org);
}

/// 조직력이 나아갈 만큼 없으면 적의 해안 앞에서 멈춘다. 내 해안으로는 돌아갈 수 있다.
#[test]
fn a_spent_division_waits_off_an_enemy_shore() {
    let mut g = game(&[(0, 1)]);
    g.order(vec![g.march(1, &[2, 3, 4])]);
    g.until("at sea", |g| g.d(1).location == p(2));
    g.set_org(1, 249);
    g.wait(60);
    // 바다로는 조직력과 상관없이 나선다.
    assert_eq!((g.d(1).location, g.d(1).progress), (p(3), 0));
    assert_eq!(g.d(1).path, [p(4)]);
    g.order(vec![g.march(1, &[2, 1])]);
    g.until("home", |g| g.d(1).location == p(1));
}

/// 배에서 내리는 사이에 지친 사단도 남의 땅에는 발을 딛지 못한다. 빈 땅, 주인 없는 땅도 그렇다. 내 땅에는 내린다.
#[test]
fn a_division_worn_out_on_the_last_leg_does_not_land() {
    for (owner, org, lands) in [
        (Some(1), 249, false),
        (Some(1), 250, true),
        (None, 249, false),
        (Some(0), 0, true),
    ] {
        let mut g = game(&[(0, 1)]);
        g.state.provinces[4].controller = owner.map(side);
        g.order(vec![g.march(1, &[2, 3, 4])]);
        g.until("the last leg", |g| {
            g.d(1).location == p(3) && g.d(1).progress > 0
        });
        g.set_org(1, org);
        g.wait(30);
        let d = g.d(1);
        assert_eq!(d.location == p(4), lands, "{owner:?} {org}");
        if !lands {
            // 길은 남고, 왜 섰는지 알린다. 내 해안으로 돌아갈 수 있다.
            assert_eq!((d.location, d.progress), (p(3), 0));
            assert_eq!(d.path, [p(4)]);
            let halts = g.state.halts(g.engine.world());
            assert_eq!(halts, [Some(sim::Halt::Organization)]);
            g.order(vec![g.march(1, &[2, 1])]);
            g.until("home", |g| g.d(1).location == p(1));
        }
    }
}

/// 상륙하다 진 사단은 떠나온 바다로 물러난다. 싸움에서 입은 것 말고는 잃지 않는다.
#[test]
fn a_beaten_landing_falls_back_to_the_sea_it_came_from() {
    let mut g = game(&[(0, 1), (1, 4), (1, 4), (1, 4)]);
    g.order(vec![g.march(1, &[2, 3, 4])]);
    g.until("ashore", |g| g.d(1).location == p(4));
    assert_eq!(g.d(1).entry.map(|e| e.from), Some(p(3)));
    assert!(g.state.is_embattled(p(4)));
    let mut before = g.d(1).strength;
    while !g.d(1).retreating {
        before = g.d(1).strength;
        g.step();
    }
    assert_eq!(g.d(1).path, [p(3)]);
    assert!(before - g.d(1).strength < 1000, "쫓겨난 것으로 쳤다");
    let left = g.d(1).strength;
    g.wait(20);
    // 바다에 닿으면 후퇴가 끝나고, 스스로는 어디로도 가지 않는다.
    let d = g.d(1);
    assert_eq!((d.location, d.retreating, d.strength), (p(3), false, left));
    assert!(d.path.is_empty() && d.org == 0 && d.entry.is_none());
}

/// 상륙해 싸우는 사단을 명령으로 바다로 뺄 수 있다.
#[test]
fn a_landing_can_be_called_off() {
    let mut g = game(&[(0, 1), (1, 4), (1, 4), (1, 4)]);
    g.order(vec![g.march(1, &[2, 3, 4])]);
    g.until("ashore", |g| g.d(1).location == p(4));
    g.order(vec![g.march(1, &[3])]);
    g.wait(5);
    assert_eq!((g.d(1).location, g.d(1).entry), (p(3), None));
}

/// 적의 칸 1에 들어가 싸우고 있는 판. 칸 1은 떠나온 땅 0, 바다 2, 다른 아군 땅 3, 빈 적지 4와 닿아 있다. 사단 1이 0에서 들어가고
/// 사단 2가 지킨다.
fn inside_the_enemys() -> Game {
    let mut world = world("01001", &[(0, 1), (1, 3), (1, 4)]);
    flood(&mut world, 2, &[1]);
    idle_factories(&mut world, &[0, 4]);
    add_division(&mut world, 0, 0, None);
    add_division(&mut world, 1, 1, None);
    let mut g = Game::new(world);
    g.order(vec![g.march(1, &[1])]);
    g.until("inside", |g| g.d(1).location == p(1));
    assert_eq!(g.d(1).entry.map(|e| e.from), Some(p(0)));
    g
}

/// 적의 칸에서 싸우는 사단은 이기지 않고도 이웃한 바다나, 들어온 칸이 아닌 아군 땅으로 나온다(rules.md §1). 떠날 때까지 맞을 뿐이고,
/// 그 칸은 적의 것으로 남는다.
#[test]
fn an_attacker_leaves_a_fight_by_the_sea_or_any_land_of_its_own() {
    for beyond in [2, 3] {
        let mut g = inside_the_enemys();
        let arrived = g.d(1).strength;
        g.order(vec![g.march(1, &[beyond])]);
        while g.d(1).location == p(1) {
            assert!(!g.d(1).retreating, "to {beyond}: 물러난 것이 아니다");
            assert!(g.state.is_embattled(p(1)), "to {beyond}");
            g.step();
        }
        let d = g.d(1);
        assert_eq!((d.location, d.entry), (p(beyond), None));
        assert!(d.strength < arrived && d.org > 0, "to {beyond}: {d:?}");
        assert_eq!(g.state.controller(p(1)), Some(side(1)), "to {beyond}");
        assert_eq!(g.d(2).location, p(1));
    }
}

/// 너머가 적지면 비어 있어도 나서지 못한다. 남아 싸우다가, 지면 떠나온 칸으로 물러난다.
#[test]
fn an_attacker_goes_no_deeper_before_it_has_won() {
    let mut g = inside_the_enemys();
    // 버티지 못하게 해, 이기는 일이 없게 한다.
    g.set_org(1, 300);
    g.order(vec![g.march(1, &[4])]);
    while !g.d(1).retreating {
        assert_eq!((g.d(1).location, g.d(1).progress), (p(1), 0));
        g.step();
    }
    g.until("back", |g| g.d(1).location == p(0));
    assert_eq!(g.state.controller(p(1)), Some(side(1)));
    assert_eq!(g.state.controller(p(4)), Some(side(1)));
}

/// 상륙당한 사단은 적이 떠나온 바다로도 배를 타고 나갈 수 있다. 육지에서는 둘이 자리를 맞바꾸지 못한다.
#[test]
fn a_defender_may_leave_by_the_sea_the_landing_came_from() {
    let mut g = game(&[(0, 1), (1, 4)]);
    g.order(vec![g.march(1, &[2, 3, 4])]);
    g.until("ashore", |g| g.d(1).location == p(4));
    g.order(vec![g.march(2, &[3])]);
    g.wait(5);
    assert_eq!(g.d(2).location, p(3));
    assert_eq!(g.state.controller(p(4)), Some(side(0)));
}

/// 해안 칸 1을 진영 1의 사단 셋이 친다. 물러날 땅이 있는지와 항구인지는 부르는 쪽이 정한다.
fn cornered(owners: &str, hub: u8) -> Game {
    corner(owners, hub, 500)
}

/// `cornered`와 같고, 바다로 쫓겨나며 잃는 병력(‰)도 정한다.
fn corner(owners: &str, hub: u8, rout_loss: i64) -> Game {
    // 바다 2의 너머에 바다 6이 있다.
    let mut world = world(&format!("{owners}0"), &[(0, 1), (1, 3), (3, 4)]);
    flood(&mut world, 2, &[1, 6]);
    flood(&mut world, 6, &[2]);
    world.provinces[1].hub = hub;
    world.rules.naval.rout_loss = rout_loss;
    idle_factories(&mut world, &[4, 5]);
    add_division(&mut world, 0, 1, None);
    for _ in 0..3 {
        add_division(&mut world, 1, 3, None);
    }
    let mut g = Game::new(world);
    g.order((2..=4).map(|id| g.march(id, &[1])).collect());
    g
}

/// 물러날 때 한 틱에 잃는 병력의 몫(‰).
fn lost_on_leaving(g: &mut Game) -> i32 {
    loop {
        let before = g.d(1).strength;
        g.step();
        if g.d(1).retreating {
            return (before - g.d(1).strength) * 1000 / before;
        }
    }
}

/// 물러날 땅이 없는 해안의 사단은 바다로 쫓겨나며 병력을 잃는다. 항구에서는 잃지 않는다.
#[test]
fn a_cornered_division_takes_to_the_sea() {
    // 칸 5는 진영 0의 것이라 판이 이어진다.
    let mut beach = cornered("101110", 0);
    let mut port = cornered("101110", 1);
    let lost = lost_on_leaving(&mut beach);
    assert!((500..600).contains(&lost), "{lost}");
    assert_eq!(beach.d(1).path, [p(2)]);
    let lost = lost_on_leaving(&mut port);
    assert!(lost < 100, "{lost}");
    assert_eq!(port.d(1).path, [p(2)]);
    // 두 번 잃지 않는다.
    let left = beach.d(1).strength;
    beach.wait(10);
    assert_eq!((beach.d(1).location, beach.d(1).strength), (p(2), left));
    assert_eq!(beach.state.controller(p(1)), Some(side(1)));
}

/// 적의 항구에 쳐들어가 싸우다 무너지면 항구라도 병력을 잃는다. 배를 댈 수 있는 것은 그 항구의 주인뿐이다.
#[test]
fn an_enemy_port_is_no_way_out() {
    let mut world = world("111010", &[(0, 1), (1, 3), (3, 4)]);
    flood(&mut world, 2, &[1]);
    world.provinces[1].hub = 1;
    idle_factories(&mut world, &[4, 5]);
    add_division(&mut world, 0, 3, None);
    for _ in 0..3 {
        add_division(&mut world, 1, 1, None);
    }
    let mut g = Game::new(world);
    g.order(vec![g.march(1, &[1])]);
    g.until("in the port", |g| g.d(1).location == p(1));
    g.state.provinces[3].controller = Some(side(1)); // 떠나온 땅을 잃었다
    let lost = lost_on_leaving(&mut g);
    assert!((500..600).contains(&lost), "{lost}");
    assert_eq!(g.d(1).path, [p(2)]);
}

/// 이웃한 바다가 여럿이면 가까운 쪽으로 나간다. 번호가 작은 쪽이 아니다.
#[test]
fn a_cornered_division_takes_the_nearest_sea() {
    let mut world = world("1000110", &[(0, 1), (1, 4), (4, 5)]);
    flood(&mut world, 2, &[1]);
    flood(&mut world, 3, &[1]);
    for (from, to) in [(1, 2), (2, 1)] {
        let lanes = &mut world.provinces[from].lanes;
        lanes.iter_mut().find(|l| l.to == p(to)).unwrap().distance = 80;
    }
    idle_factories(&mut world, &[5, 6]);
    add_division(&mut world, 0, 1, None);
    for _ in 0..3 {
        add_division(&mut world, 1, 4, None);
    }
    let mut g = Game::new(world);
    g.order((2..=4).map(|id| g.march(id, &[1])).collect());
    lost_on_leaving(&mut g);
    assert_eq!(g.d(1).path, [p(3)]);
}

/// 바다로 쫓겨나며 병력을 모두 잃는 규칙이면 그 자리에서 사라지고, 칸은 이긴 쪽의 것이 된다.
#[test]
fn a_division_that_loses_everything_on_leaving_is_gone() {
    let mut g = corner("101110", 0, 1000);
    g.until("the defender is gone", |g| !g.alive(1));
    assert_eq!(g.state.controller(p(1)), Some(side(1)));
    g.wait(5);
}

/// 물러날 내 땅이 있으면 바다로 가지 않는다.
#[test]
fn a_division_prefers_its_own_land_to_the_sea() {
    let mut g = cornered("001110", 0);
    assert!(lost_on_leaving(&mut g) < 100);
    assert_eq!(g.d(1).path, [p(0)]);
}

/// 물러나던 땅을 빼앗기면 바다로 바꿔 간다. 이때도 항구가 아니면 병력을 잃는다.
#[test]
fn a_retreat_cut_off_on_land_turns_to_the_sea() {
    let mut g = cornered("001110", 0);
    lost_on_leaving(&mut g);
    g.state.provinces[0].controller = Some(side(1));
    let before = g.d(1).strength;
    g.step();
    assert_eq!(g.d(1).path, [p(2)]);
    assert_eq!(g.d(1).strength, before - before / 2);
}

/// 막힌 바다와 이어진 바다에 함께 닿은 칸에서는 이어진 바다로 나간다. 막힌 바다가 더 가깝고, 이어진 바다에 적 군함이
/// 있어도 그렇다. 만든 군함도, 쫓겨난 사단도 같다.
#[test]
fn a_closed_sea_is_the_last_way_out() {
    // 2는 막힌 바다, 3과 4는 이어진 바다다. 칸 1은 2와 3에 닿는다.
    let mut world = world("10000110", &[(0, 1), (1, 5), (5, 6)]);
    world.unit_types.push(warship());
    world.unit_types[1].raise_cost = 100 * PRODUCT;
    flood(&mut world, 2, &[1]);
    flood(&mut world, 3, &[1, 4]);
    flood(&mut world, 4, &[3]);
    let far = world.provinces[1].lanes.iter_mut().find(|l| l.to == p(3));
    far.unwrap().distance = 80;
    idle_factories(&mut world, &[6, 7]);
    world.provinces[1].hub = 1;
    for blocked in [false, true] {
        let mut world = world.clone();
        if blocked {
            add_ship(&mut world, 1, 3);
        }
        let mut g = Game::new(world.clone());
        g.set_stock(1, 1000);
        g.order(vec![raise_ship(1, None)]);
        let ours = |g: &Game| {
            let all = g.state.divisions.iter();
            let mut ships = all.filter(|d| d.faction == side(0));
            ships.next().map(|d| d.location)
        };
        g.until("it is launched", |g| ours(g).is_some());
        assert_eq!(ours(&g), Some(p(3)));

        add_division(&mut world, 0, 1, None);
        let id = u32::from(blocked) + 1;
        for _ in 0..3 {
            add_division(&mut world, 1, 5, None);
        }
        let mut g = Game::new(world);
        g.order((id + 1..=id + 3).map(|id| g.march(id, &[1])).collect());
        g.until("it is driven off", |g| g.d(id).retreating);
        assert_eq!(g.d(id).path, [p(3)]);
    }
}

/// 다른 바다로 나갈 수 없는 한 칸짜리 바다에 닿은 허브는 항구가 아니다: 군함을 만들지 못하고, 쫓겨나며 병력을 잃고, 보급을
/// 싣지 못한다.
#[test]
fn a_hub_on_a_closed_sea_is_no_port() {
    let closed = |world: &mut World| {
        for (sea, other) in [(2, 3), (3, 2)] {
            world.provinces[sea].lanes.retain(|l| l.to != p(other));
        }
    };
    for shut in [false, true] {
        let mut world = navy(&[], &[]);
        world.provinces[1].hub = 1;
        if shut {
            closed(&mut world);
        }
        assert_eq!(world.is_harbor(p(1)), !shut);
        let want = if shut {
            vec![RejectReason::NoPort]
        } else {
            Vec::new()
        };
        assert_eq!(give(&mut Game::new(world), raise_ship(1, None)), want);

        let mut world = world_of_one_bay();
        if !shut {
            flood(&mut world, 4, &[2]);
        }
        let mut g = Game::new(world);
        g.set_stock(1, 100);
        g.order(vec![send(&[1, 2, 3], 50)]);
        g.wait(2);
        assert_eq!(g.stock(3), if shut { 0 } else { 50 });
    }
    let mut world = world("101110", &[(0, 1), (1, 3), (3, 4)]);
    flood(&mut world, 2, &[1]);
    world.provinces[1].hub = 1;
    idle_factories(&mut world, &[4, 5]);
    add_division(&mut world, 0, 1, None);
    for _ in 0..3 {
        add_division(&mut world, 1, 3, None);
    }
    let mut g = Game::new(world);
    g.order((2..=4).map(|id| g.march(id, &[1])).collect());
    let lost = lost_on_leaving(&mut g);
    assert!((500..600).contains(&lost), "{lost}");
}

/// 진영 0의 허브 1과 3 사이에 바다 2가 있다. 칸 5는 진영 1의 것이다.
fn world_of_one_bay() -> World {
    let mut world = world("000001", &[(0, 1)]);
    flood(&mut world, 2, &[1, 3]);
    (world.provinces[1].hub, world.provinces[3].hub) = (1, 1);
    idle_factories(&mut world, &[0, 5]);
    world
}

/// 땅에 선 사단도 시설도 없으면 진다. 바다 위의 사단은 세지 않고, 지는 틱에 함께 사라진다.
#[test]
fn an_army_at_sea_does_not_keep_a_nation_alive() {
    let mut world = channel();
    world.provinces[0].factory = 0;
    add_division(&mut world, 0, 1, None);
    add_division(&mut world, 0, 1, None);
    let mut g = Game::new(world);
    g.order(vec![g.march(1, &[2])]);
    g.wait(20);
    assert!(g.alive(1) && g.state.factions[0].defeat.is_none());
    g.order(vec![g.march(2, &[2])]);
    g.wait(3);
    assert!(g.state.factions[0].defeat.is_none());
    g.step();
    let defeat = g.state.factions[0].defeat.unwrap();
    assert_eq!(defeat.cause, DefeatCause::Destroyed);
    assert!(!g.alive(1) && !g.alive(2));
}

/// 바다에 멈춰 선 사단은 명령을 받고, 멈추라면 멈춘다.
#[test]
fn a_division_can_halt_at_sea() {
    let mut g = game(&[(0, 1)]);
    g.order(vec![g.march(1, &[2, 3, 4])]);
    g.until("at sea", |g| g.d(1).location == p(2));
    let division = g.d(1).id;
    g.order(vec![Order::Halt { division }]);
    g.wait(20);
    assert_eq!(g.d(1).location, p(2));
}

/// [`channel`]에 군함을 만들 수 있게 한 것. 군함은 유닛 타입 1이다.
fn navy(troops: &[(usize, usize)], ships: &[(usize, usize)]) -> World {
    let mut world = channel();
    world.unit_types.push(warship());
    for &(side, at) in troops {
        add_division(&mut world, side, at, None);
    }
    for &(side, at) in ships {
        add_ship(&mut world, side, at);
    }
    world
}

fn add_ship(world: &mut World, side: usize, at: usize) {
    add_division(world, side, at, None);
    world.initial_divisions.last_mut().unwrap().unit_type = UnitTypeId(1);
}

fn raise_ship(at: usize, army: Option<sim::CorpsRef>) -> Order {
    Order::Raise {
        at: p(at),
        unit_type: UnitTypeId(1),
        army,
        count: 1,
        by: None,
    }
}

fn give(g: &mut Game, order: Order) -> Vec<RejectReason> {
    g.give(&[Command {
        faction: side(0),
        order,
    }])
}

/// 항구에서 군함을 만들면 다 된 틱에 그 앞바다에 나온다.
#[test]
fn a_warship_is_built_in_a_port_and_comes_out_at_sea() {
    let mut world = navy(&[], &[(0, 2)]);
    world.provinces[1].hub = 5;
    world.unit_types[1].raise_cost = 300 * PRODUCT;
    let mut g = Game::new(world);
    g.set_stock(1, 1000);
    g.order(vec![raise_ship(1, None)]);
    g.wait(2);
    let ship = g.state.divisions.last().unwrap();
    assert_eq!((ship.location, ship.faction), (p(2), side(0)));
    assert_eq!((ship.name.as_str(), ship.org), ("Warship 2호", 0));
    assert_eq!((ship.strength, ship.army), (4000, None));
}

/// 앞바다가 여럿이면 적 군함이 없는 쪽으로 나온다. 모두 막혔어도 나온다.
#[test]
fn a_new_warship_avoids_a_blockade_if_it_can() {
    for (blockaded, expected) in [(vec![], 2), (vec![2], 6), (vec![2, 6], 2)] {
        let mut world = navy(&[], &[]);
        for name in ["bay", "beyond"] {
            world.provinces.push(sim::testkit::province(name.into()));
            world.initial_control.push(None);
        }
        flood(&mut world, 6, &[1]);
        flood(&mut world, 7, &[6]);
        for at in blockaded {
            add_ship(&mut world, 1, at);
        }
        world.provinces[1].hub = 1;
        world.unit_types[1].raise_cost = 100 * PRODUCT;
        let mut g = Game::new(world);
        g.set_stock(1, 1000);
        g.order(vec![raise_ship(1, None)]);
        assert_eq!(g.state.divisions.last().unwrap().location, p(expected));
    }
}

/// 군함은 항구에서만 만들고, 군단에 들지 않는다.
#[test]
fn warships_need_a_port_and_no_corps() {
    let mut world = navy(&[(0, 1)], &[(0, 2)]);
    world.provinces[0].hub = 1;
    let mut g = Game::new(world);
    // 0은 바다에 닿지 않은 허브이고, 1은 허브가 없는 해안이다.
    assert_eq!(give(&mut g, raise_ship(0, None)), [RejectReason::NoPort]);
    assert_eq!(give(&mut g, raise_ship(1, None)), [RejectReason::NoHub]);
    let found = |divisions: &[u32]| Order::Assign {
        divisions: divisions.iter().map(|&d| sim::DivisionId(d)).collect(),
        to: Membership::New,
    };
    assert_eq!(
        give(&mut g, found(&[2])),
        [RejectReason::NotYourDivision],
        "군함만으로 군단을 만들었다"
    );
    assert_eq!(give(&mut g, found(&[1, 2])), []);
    assert!(g.d(1).army.is_some() && g.d(2).army.is_none());
    let corps = g.d(1).army.unwrap().since(g.state.armies[0].founded);
    g.state.provinces[1].hub = 1;
    let order = raise_ship(1, Some(corps));
    assert_eq!(give(&mut g, order), [RejectReason::Malformed]);
    assert_eq!(give(&mut g, raise_ship(1, None)), []);
}

/// 군함은 바다만 다닌다. 제 빠르기로 간다.
#[test]
fn warships_keep_to_the_sea() {
    let mut g = Game::new(navy(&[], &[(0, 2)]));
    for path in [vec![1], vec![3, 4]] {
        let order = g.march(1, &path);
        assert_eq!(give(&mut g, order), [RejectReason::InvalidRoute]);
    }
    g.order(vec![g.march(1, &[3])]);
    // 40km를 한 틱에 16km로 간다.
    g.wait(1);
    assert_eq!(g.d(1).location, p(2));
    g.step();
    assert_eq!(g.d(1).location, p(3));
    assert_eq!(g.state.controller(p(3)), None);
}

/// 마주친 군함은 서로 친다. 진 쪽은 이웃한 바다로 물러나고, 물러나는 동안에는 치지도 맞지도 않는다.
#[test]
fn warships_that_meet_fight_until_one_breaks_off() {
    let mut g = Game::new(navy(&[], &[(0, 2), (1, 2), (1, 2)]));
    g.step();
    for id in [1, 2, 3] {
        assert!(!g.d(id).retreating);
    }
    let org = |g: &Game| [1, 2, 3].map(|id| g.d(id).org);
    let [mine, a, b] = org(&g);
    assert!(mine < 600, "맞지 않았다");
    assert!((a < 600) != (b < 600), "한 번에 하나만 친다");
    assert!(g.state.is_embattled(p(2)));
    g.until("one breaks off", |g| g.d(1).retreating);
    assert_eq!(g.d(1).path, [p(3)]);
    let (left, theirs) = (g.d(1).strength, org(&g));
    g.wait(2);
    assert_eq!((g.d(1).location, g.d(1).retreating), (p(2), true));
    assert_eq!(g.d(1).strength, left);
    assert_eq!(org(&g)[1..], theirs[1..]);
    assert!(!g.state.is_embattled(p(2)));
    g.step();
    assert_eq!((g.d(1).location, g.d(1).retreating), (p(3), false));
}

/// 군함끼리의 피해는 맞는 배의 방어로 줄어든다.
#[test]
fn a_warships_defense_softens_the_blow() {
    let lost = |defense: i64| {
        let mut world = navy(&[], &[(0, 2), (1, 2)]);
        world.unit_types[1].defense = defense;
        let mut g = Game::new(world);
        g.step();
        i64::from(4000 - g.d(1).strength)
    };
    let (bare, half) = (lost(0), lost(500));
    assert!(bare > 0);
    assert!((bare / 2 - 1..=bare / 2).contains(&half), "{bare} {half}");
}

/// 함께 무너진 적대 군함은 서로 다른 바다로 물러난다. 같은 바다로 가면 닿자마자 또 싸우고 물러나, 명령을 받을 틈이 없다.
/// 누가 가까운 쪽을 고르는지는 판마다 다르다.
#[test]
fn enemies_that_break_off_together_go_different_ways() {
    let mut nearest = [0; 2];
    for seed in 0..40 {
        let mut world = world("0000001", &[(0, 1), (5, 6)]);
        world.unit_types.push(warship());
        flood(&mut world, 2, &[1, 3]);
        flood(&mut world, 3, &[2, 4]);
        flood(&mut world, 4, &[3]);
        idle_factories(&mut world, &[0, 6]);
        for side in [0, 1] {
            add_ship(&mut world, side, 3);
        }
        let mut engine = sim::Engine::new(world);
        let mut state = engine.initial_state(seed);
        for d in &mut state.divisions {
            d.org = 1; // 이번 틱에 둘 다 무너진다
        }
        engine.step(&mut state, &[]);
        let ways: Vec<_> = state.divisions.iter().map(|d| d.path[0]).collect();
        assert!(state.divisions.iter().all(|d| d.retreating));
        assert_ne!(ways[0], ways[1], "{seed}");
        nearest[usize::from(ways[1] == p(2))] += 1;
        for _ in 0..10 {
            engine.step(&mut state, &[]);
        }
        assert!(state.divisions.iter().all(|d| !d.retreating));
    }
    assert!(nearest.iter().all(|&n| n >= 10), "{nearest:?}");
}

/// 물러날 바다가 모두 막혔어도 군함은 사라지지 않고 그리로 간다. 물러날 바다가 아예 없으면 그 자리에서 싸운다.
#[test]
fn a_cornered_warship_is_not_lost_for_want_of_a_way_out() {
    let mut g = Game::new(navy(&[], &[(0, 2), (1, 2), (1, 3)]));
    g.until("one breaks off", |g| g.d(1).retreating || g.d(2).retreating);
    let first = if g.d(1).retreating { 1 } else { 2 };
    assert_eq!(g.d(first).path, [p(3)]);

    let mut world = navy(&[], &[(0, 3), (1, 3)]);
    flood_alone(&mut world);
    let mut g = Game::new(world);
    g.wait(20);
    assert!(
        g.state
            .divisions
            .iter()
            .all(|d| !d.retreating && d.org < 100)
    );
    assert_eq!(g.state.divisions.len(), 2);
    g.until("one is sunk", |g| !g.alive(1) || !g.alive(2));
    // 잃은 사단으로는 세지 않는다.
    assert!(g.state.factions.iter().all(|f| f.lost == 0));
}

/// 칸 3을 다른 바다와 이어지지 않게 한다.
fn flood_alone(world: &mut World) {
    world.provinces[3].lanes.retain(|l| l.to != p(2));
    world.provinces[2].lanes.retain(|l| l.to != p(3));
}

/// 적 군함이 있는 바다를 건너는 사단은 맞으면서도 계속 가고, 되받아치지 못한다. 병력이 다하면 사라진다.
#[test]
fn a_crossing_without_an_escort_is_shot_at() {
    let mut g = Game::new(navy(&[(0, 1)], &[(1, 3)]));
    g.order(vec![g.march(1, &[2, 3, 4])]);
    g.until("in range", |g| g.d(1).location == p(3));
    let (org, strength) = (g.d(1).org, g.d(1).strength);
    assert!(org < 1000 && strength < 10_000);
    // 방어력 없이 맞는다. 군함 하나의 한 틱은 공격력 100에 굴림 0.8~1.2배다.
    assert!((80..=120).contains(&(1000 - org)), "{org}");
    g.wait(3);
    assert!(g.d(1).progress > 0 && !g.d(1).retreating);
    assert_eq!((g.d(2).org, g.d(2).strength), (600, 4000));
    g.set_org(1, 1);
    g.order(vec![g.march(1, &[2, 1])]);
    let index = g.state.division_index(sim::DivisionId(1)).unwrap();
    g.state.divisions[index].org = 0;
    g.step();
    assert!(!g.d(1).retreating, "바다에서 물러났다");
    g.state.divisions[index].strength = 1;
    g.step();
    assert!(!g.alive(1));
    // 싸울 사단이 없어진 군함은 그대로 서 있다.
    assert_eq!(g.state.divisions[0].location, p(3));
}

/// 내 군함이 함께 있는 칸에서는 사단이 맞지 않는다. 군함이 물러나면 그때부터 맞는다.
#[test]
fn an_escort_takes_the_blows() {
    let mut g = Game::new(navy(&[(0, 3)], &[(0, 3), (1, 3), (1, 3)]));
    g.step();
    assert!(g.d(2).org < 600 && !g.d(2).retreating);
    while !g.d(2).retreating {
        assert_eq!((g.d(1).org, g.d(1).strength), (1000, 10_000));
        g.step();
    }
    g.step();
    assert!(g.d(1).org < 1000);
}

/// 군함은 해안의 사단을 치지 않고, 해안의 사단도 군함을 치지 않는다.
#[test]
fn warships_and_the_shore_leave_each_other_alone() {
    let mut g = Game::new(navy(&[(0, 1)], &[(1, 2)]));
    g.wait(10);
    assert_eq!((g.d(1).org, g.d(2).org), (1000, 600));
    assert!(!g.state.is_embattled(p(2)) && !g.state.is_embattled(p(1)));
}

/// 군함은 제 항구의 앞바다에서만, 그 항구의 재고로 고친다. 적 군함과 함께 있으면 고치지 못한다.
#[test]
fn warships_are_repaired_off_their_own_port() {
    let hurt = |g: &mut Game, id: u32| {
        let index = g.state.division_index(sim::DivisionId(id)).unwrap();
        g.state.divisions[index].strength = 3000;
        g.state.divisions[index].org = 100;
    };
    let facts = |g: &Game, id: u32| (g.d(id).strength, g.d(id).org);
    let world = || {
        let mut world = navy(&[], &[(0, 2), (0, 3)]);
        world.provinces[1].hub = 1;
        world
    };
    let mut g = Game::new(world());
    hurt(&mut g, 1);
    hurt(&mut g, 2);
    // 재고가 없어도 항구 앞에서는 조직력이 온전한 빠르기로 돌아온다. 먼바다에서는 그러지 않는다.
    g.wait(4);
    assert_eq!((facts(&g, 1), facts(&g, 2)), ((3000, 124), (3000, 100)));
    g.set_stock(1, 500);
    g.step();
    assert_eq!((facts(&g, 1), facts(&g, 2)), ((3500, 130), (3000, 100)));
    g.set_stock(1, 2000);
    g.step();
    assert_eq!((facts(&g, 1), facts(&g, 2)), ((4000, 136), (3000, 100)));
    assert_eq!(g.d(1).received, 500 * PRODUCT, "병력에만 든다");

    // 남의 항구 앞에서는 고치지 못한다.
    let mut g = Game::new(world());
    g.state.provinces[1].controller = Some(side(1));
    g.set_stock(1, 2000);
    hurt(&mut g, 1);
    g.wait(4);
    assert_eq!(facts(&g, 1), (3000, 100));

    let mut world = world();
    add_ship(&mut world, 1, 2);
    let mut g = Game::new(world);
    g.set_stock(1, 2000);
    hurt(&mut g, 1);
    g.step();
    assert!(g.d(1).strength < 3000 && g.d(1).org < 100);
}

/// 맞닿은 항구가 여럿이면 재고가 가장 많은 곳에서 고친다. 허브가 아닌 해안과 적이 들어온 항구에서는 고치지 못한다.
#[test]
fn a_warship_uses_the_fullest_open_port() {
    let mut world = navy(&[(1, 4)], &[(0, 2)]);
    for hub in [1, 1, 0] {
        let mut shore = sim::testkit::province(format!("shore{hub}"));
        shore.hub = hub;
        world.provinces.push(shore);
        world.initial_control.push(Some(side(0)));
    }
    flood(&mut world, 2, &[1, 3, 6, 7, 8]);
    world.provinces[1].hub = 1;
    let mut g = Game::new(world);
    for (at, stock) in [(1, 100), (6, 300), (7, 200), (8, 400)] {
        g.set_stock(at, stock);
    }
    g.state.divisions[1].strength = 1000;
    let stocks = |g: &Game| [1, 6, 7, 8].map(|at| g.stock(at));
    g.step();
    assert_eq!((g.d(2).strength, stocks(&g)), (1300, [100, 0, 200, 400]));
    // 7에 적이 들어오고 지키는 사단이 있으면 그 항구는 쓰지 못한다.
    let mut guard = g.state.divisions[1].clone();
    guard.unit_type = UnitTypeId(0);
    guard.location = p(7);
    guard.strength = 10_000;
    g.state.divisions[0].location = p(7);
    g.state.divisions[0].entry = Some(sim::Entry {
        from: p(2),
        tick: 0,
    });
    g.state.divisions.push(guard);
    g.state.divisions[2].id = sim::DivisionId(3);
    g.state.factions[0].raised[0] = 1;
    g.step();
    assert_eq!((g.d(2).strength, stocks(&g)), (1400, [0, 0, 200, 400]));
}

/// 한 항구에 사단과 군함이 함께 있고 재고가 모자라면, 잃은 만큼에 비례해 나눈다.
#[test]
fn a_port_shares_its_stock_between_troops_and_ships() {
    let mut world = navy(&[(0, 1)], &[(0, 2)]);
    world.provinces[1].hub = 1;
    let mut g = Game::new(world);
    g.state.divisions[0].strength = 7000;
    g.state.divisions[1].strength = 3000;
    g.set_stock(1, 400);
    g.step();
    assert_eq!((g.d(1).strength, g.d(2).strength), (7300, 3100));
}

/// 군함만 남은 나라는 진다. 군함도 함께 사라진다.
#[test]
fn warships_do_not_keep_a_nation_alive() {
    let mut world = navy(&[(0, 1), (1, 4), (1, 4), (1, 4)], &[(0, 2), (0, 2)]);
    world.provinces[0].factory = 0;
    let mut g = Game::new(world);
    let index = g.state.division_index(sim::DivisionId(1)).unwrap();
    g.state.divisions.remove(index);
    // 칸 0을 진영 1에게 준다. 땅을 잃은 틱에 지는 조건을 본다.
    g.state.divisions[0].location = p(1);
    g.state.divisions[0].entry = Some(sim::Entry {
        from: p(0),
        tick: 0,
    });
    g.step();
    assert!(g.state.factions[0].defeat.is_some());
    assert!(g.state.divisions.iter().all(|d| d.faction == side(1)));
}

/// 세 나라가 한 바다에서 만나도 진영의 번호가 결과에 닿지 않는다. 같은 부대에 진영의 번호만 바꿔 끼우면 부대마다
/// 같은 일을 겪는다.
#[test]
fn three_nations_at_sea_fight_the_same_whoever_is_numbered_first() {
    let play = |nations: [usize; 3]| {
        let mut world = navy(&[], &[]);
        world.factions.push(faction("c".into(), "C".into()));
        for unit in &mut world.unit_types {
            unit.max_strength = 300; // 금세 가라앉게
        }
        for at in 6..9 {
            // 저마다 시설이 있는 땅 하나씩.
            let mut home = sim::testkit::province(format!("home{at}"));
            home.factory = 1;
            world.provinces.push(home);
            let owner = FactionId::from_index(nations[at - 6]);
            world.initial_control.push(Some(owner));
        }
        for at in [0, 1, 4, 5] {
            world.initial_control[at] = None;
        }
        for (n, at) in [(0, 2), (0, 2), (1, 2), (2, 2), (2, 3), (1, 3), (1, 2)] {
            add_ship(&mut world, nations[n], at);
        }
        for (n, at) in [(0, 2), (1, 3), (2, 2)] {
            add_division(&mut world, nations[n], at, None);
        }
        let mut g = Game::new(world);
        let mut story = Vec::new();
        for _ in 0..120 {
            g.step();
            let facts = |d: &Division| {
                let path: Vec<_> = d.path.iter().copied().collect();
                (d.id, d.location, d.strength, d.org, d.retreating, path)
            };
            story.push(g.state.divisions.iter().map(facts).collect::<Vec<_>>());
        }
        story
    };
    let first = play([0, 1, 2]);
    let last = first.last().unwrap();
    assert!(last.len() < 10, "아무도 가라앉지 않았다");
    for nations in [[1, 2, 0], [2, 0, 1], [1, 0, 2], [0, 2, 1], [2, 1, 0]] {
        assert!(play(nations) == first, "{nations:?}");
    }
}

/// 조직력이 나아갈 만큼 없는 군함은 사단도 보급도 치지 못한다. 적 군함과는 싸운다.
#[test]
fn a_weary_warship_holds_nothing_up() {
    for (org, holds) in [(149, false), (150, true)] {
        // 군함의 조직력은 600까지다.
        let mut g = Game::new(navy(&[(0, 2)], &[(1, 2)]));
        g.set_org(2, org);
        g.step();
        assert_eq!(g.d(1).strength < 10_000, holds, "{org}");

        let mut g = two_ports(&[(1, 3)]);
        g.set_org(1, org);
        g.order(vec![send(&ACROSS, 100)]);
        assert_eq!(!sunk(&g, 0).is_empty(), holds, "{org}");
        assert_eq!(g.d(1).raided, holds);

        let mut g = Game::new(navy(&[], &[(0, 2), (1, 2)]));
        g.set_org(1, org);
        g.step();
        assert!(g.d(2).strength < 4000, "{org}");
    }
}

/// 바다를 사이에 둔 진영 0의 항구 1과 4. 진영 1은 섬 하나뿐이다. `ships`는 (진영, 칸)이다.
fn two_ports(ships: &[(usize, usize)]) -> Game {
    let mut world = navy(&[], ships);
    world.initial_control[4] = Some(side(0));
    world.provinces[5].edges.clear();
    world.provinces[4].edges.clear();
    world.provinces[1].hub = 1;
    world.provinces[4].hub = 1;
    let mut g = Game::new(world);
    g.set_stock(1, 3000);
    g
}

const ACROSS: [usize; 4] = [1, 2, 3, 4];

/// 진영 0이 지난 틱에 바다 칸마다 잃은 양(생산품 1,000분의 1).
fn sunk(g: &Game, faction: usize) -> Vec<(usize, i64)> {
    let sunk = g.state.factions[faction].sunk.iter();
    sunk.map(|loss| (loss.at.index(), loss.amount)).collect()
}

/// 보급은 내 항구에서 내 항구로 바다를 건넌다. 바닷길의 폭까지다.
#[test]
fn supplies_cross_the_sea_between_ports() {
    let mut g = two_ports(&[]);
    g.order(vec![send(&ACROSS, 500)]);
    assert_eq!((g.stock(4), g.moved()), (240, vec![240]));
    g.wait(2);
    assert_eq!((g.stock(1), g.stock(4)), (2500, 500));
}

/// 항구가 아닌 해안에는 싣지도 내리지도 못한다. 거부하지는 않고, 열릴 때까지 기다린다.
#[test]
fn supplies_wait_for_a_port_at_both_ends() {
    for closed in [1, 4] {
        let mut g = two_ports(&[]);
        g.state.provinces[closed].hub = 0;
        g.set_stock(1, 100);
        g.order(vec![send(&ACROSS, 50)]);
        g.wait(3);
        assert_eq!((g.stock(1), g.stock(4)), (100, 0));
        g.state.provinces[closed].hub = 1;
        g.step();
        assert_eq!((g.stock(1), g.stock(4)), (50, 50));
    }
}

fn build_hub(at: usize, level: u8) -> Order {
    Order::Build {
        facility: Build::Hub,
        provinces: vec![p(at)],
        level,
        by: None,
    }
}

/// 허브가 없는 섬의 해안 4에 허브를 짓는 판. 하나에 1,000이 들고 한 틱에 30까지 받는다.
fn first_port(ships: &[(usize, usize)], level: u8) -> Game {
    first_port_with(&[(0, 4)], ships, level)
}

fn first_port_with(troops: &[(usize, usize)], ships: &[(usize, usize)], level: u8) -> Game {
    let mut world = navy(troops, ships);
    world.initial_control[4] = Some(side(0));
    world.provinces[5].edges.clear();
    world.provinces[4].edges.clear();
    world.provinces[1].hub = 1;
    world.rules.economy.hub_build.cost.fill(1000 * PRODUCT);
    world.rules.economy.hub_build.pace = 30 * PRODUCT;
    let mut g = Game::new(world);
    g.set_stock(1, 3000);
    g.order(vec![build_hub(4, level), send(&ACROSS, 2000)]);
    g
}

fn hub(g: &Game, at: usize) -> (u8, i64) {
    let province = &g.state.provinces[at];
    (province.hub, province.hub_work / PRODUCT)
}

/// 허브를 짓고 있는 해안에는 항구가 아니어도 내린다. 공사가 한 틱에 받는 만큼이고, 다 지어지면 항구가 되어 그 뒤로는 재고로
/// 내린다.
#[test]
fn the_first_port_is_built_from_the_sea() {
    let mut g = first_port(&[], 1);
    assert_eq!((hub(&g, 4), g.stock(4), g.moved()), ((0, 30), 0, vec![30]));
    assert_eq!(g.state.factions[0].works[0].received, 30 * PRODUCT);
    g.wait(32);
    assert_eq!((hub(&g, 4), g.stock(1)), ((0, 990), 3000 - 990));
    g.step();
    assert_eq!((hub(&g, 4), g.stock(4)), ((1, 0), 0));
    assert!(g.state.factions[0].works.is_empty());
    g.step();
    assert_eq!((g.moved(), g.stock(4)), (vec![240], 240));
}

/// 첫 레벨만 바다에서 바로 짓는다. 다음 레벨은 여느 허브처럼 칸의 재고로 짓는다.
#[test]
fn the_next_level_is_built_from_the_stock() {
    let mut g = first_port(&[], 2);
    g.wait(33);
    assert_eq!((hub(&g, 4), g.stock(4)), ((1, 0), 0));
    assert_eq!(g.state.factions[0].works.len(), 1);
    g.wait(2);
    assert_eq!(hub(&g, 4), (1, 30));
    assert!(g.stock(4) > 0);
}

/// 내린 것은 그 공사의 몫이다. 거기 선 사단은 쓰지 못한다.
#[test]
fn what_lands_for_the_port_feeds_no_division() {
    let mut g = first_port(&[], 1);
    let strength = 5000;
    g.state.divisions[0].strength = strength;
    g.wait(20);
    assert_eq!((g.d(1).strength, g.stock(4)), (strength, 0));
    assert_eq!(hub(&g, 4).1, 21 * 30);
    g.until("the port is there", |g| hub(g, 4).0 == 1);
    g.wait(3);
    assert!(g.d(1).strength > strength);
}

/// 짓지 않거나, 멈췄거나, 다른 것을 짓는 해안에는 내리지 않는다.
#[test]
fn nothing_lands_where_no_port_is_being_built() {
    let paused = |paused| Order::PauseWorks {
        works: vec![sim::WorkId(1)],
        paused,
        by: None,
    };
    let mut g = first_port(&[], 1);
    g.order(vec![paused(true)]);
    let before = (hub(&g, 4), g.stock(1));
    g.wait(5);
    assert_eq!(
        (hub(&g, 4), g.stock(1), g.moved()),
        (before.0, before.1, vec![0])
    );
    g.order(vec![paused(false)]);
    g.step();
    assert!(hub(&g, 4) > before.0);

    let mut g = two_ports(&[]);
    g.state.provinces[4].hub = 0;
    let factory = Order::Build {
        facility: Build::Factory,
        provinces: vec![p(4)],
        level: 1,
        by: None,
    };
    g.order(vec![factory, send(&ACROSS, 500)]);
    g.wait(3);
    assert_eq!((g.stock(1), g.stock(4)), (3000, 0));
}

/// 그 배도 적 군함에게 맞는다. 공사가 한 틱에 받는 만큼은 군함 하나가 다 가라앉힌다. 군함이 물러나면 이어 짓는다.
#[test]
fn a_warship_stops_the_first_port() {
    let mut g = first_port(&[(1, 3)], 1);
    g.wait(5);
    assert_eq!(hub(&g, 4), (0, 0));
    assert_eq!(sunk(&g, 0), [(3, 30 * PRODUCT)]);
    g.state.divisions.retain(|d| d.faction == side(0));
    g.step();
    assert_eq!(hub(&g, 4), (0, 30));
}

/// 공사 중에 빼앗긴 해안에는 내리지 않는다. 지은 만큼은 칸에 남는다.
#[test]
fn a_lost_shore_keeps_what_was_built() {
    let mut g = first_port(&[], 1);
    g.wait(3);
    g.state.provinces[4].controller = Some(side(1));
    g.state.divisions.clear();
    let (built, stock) = (hub(&g, 4), g.stock(1));
    g.state.factions[0].works.clear();
    g.wait(3);
    assert_eq!((hub(&g, 4), g.stock(1)), (built, stock));
    assert_eq!(built, (0, 120));
}

/// 막힌 바다의 해안은 허브를 놓아도 항구가 아니다. 짓고 있어도 내리지 않는다.
#[test]
fn nothing_lands_on_a_closed_bay() {
    let mut world = navy(&[(0, 4)], &[]);
    // 3은 1과 4에만 닿은 막힌 바다다. 1은 2와 6으로 나갈 수 있어 항구이고, 4는 아니다.
    world.provinces.push(sim::testkit::province("open".into()));
    world.initial_control.push(None);
    flood_alone(&mut world);
    flood(&mut world, 3, &[1, 4]);
    flood(&mut world, 6, &[2]);
    world.initial_control[4] = Some(side(0));
    world.provinces[1].hub = 1;
    let mut g = Game::new(world);
    assert_eq!(
        [1, 4].map(|at| g.engine.world().is_harbor(p(at))),
        [true, false]
    );
    g.set_stock(1, 3000);
    g.order(vec![build_hub(4, 1), send(&[1, 3, 4], 500)]);
    g.wait(5);
    assert_eq!((hub(&g, 4), g.stock(1)), ((0, 0), 3000));
}

/// 보내기가 여럿이어도 공사가 받는 만큼만 내린다. 땅에서 받은 것도 함께 센다.
#[test]
fn the_first_port_takes_no_more_than_its_share() {
    let mut g = first_port(&[], 1);
    g.set_stock(4, 20);
    g.order(vec![send(&ACROSS, 500)]);
    // 칸에 있던 20과 배로 온 10.
    assert_eq!(
        (hub(&g, 4), g.moved(), g.stock(4)),
        ((0, 60), vec![10, 0], 0)
    );
}

/// 땅으로 온 것은 짓고 있는 해안이라도 여느 칸처럼 재고가 된다. 공사의 몫까지로 줄지 않는다.
#[test]
fn what_comes_by_land_to_the_first_port_is_stock() {
    let mut world = navy(&[(0, 4)], &[]);
    world.initial_control[4] = Some(side(0));
    world.initial_control[5] = Some(side(0));
    world.provinces[5].hub = 1;
    world.rules.economy.hub_build.cost.fill(1000 * PRODUCT);
    world.rules.economy.hub_build.pace = 5 * PRODUCT;
    let mut g = Game::new(world);
    g.set_stock(5, 3000);
    g.order(vec![build_hub(4, 1), send(&[5, 4], 10)]);
    assert_eq!((hub(&g, 4), g.moved(), g.stock(4)), ((0, 0), vec![10], 10));
}

/// 땅으로 온 것과 배로 온 것이 한 틱에 함께 닿아도 서로의 자리를 줄이지 않는다: 하나는 재고가 되고 하나는 공사에 들어간다.
#[test]
fn what_comes_by_land_leaves_the_first_port_its_share() {
    // 항구 0 ~~ 짓는 해안 3 - 항구 4. 1과 2가 바다다.
    let mut world = grid(5, 1, 2, 0);
    world.initial_control.fill(Some(side(0)));
    flood(&mut world, 1, &[0, 2]);
    flood(&mut world, 2, &[1, 3]);
    for (at, province) in world.provinces.iter_mut().enumerate() {
        province.hub = u8::from(at == 0 || at == 4);
    }
    idle_factories(&mut world, &[0]);
    world.rules.economy.cell_storage = 30 * PRODUCT; // 한 틱에 배로 오는 것만으로 찬다
    world.rules.economy.hub_build.cost.fill(1000 * PRODUCT);
    world.rules.economy.hub_build.pace = 30 * PRODUCT;
    let by_land = send(&[4, 3], 10);
    let by_ship = send(&[0, 1, 2, 3], 500);
    for (sends, moved) in [
        ([by_land.clone(), by_ship.clone()], [10, 30]),
        ([by_ship, by_land], [30, 10]),
    ] {
        let mut g = Game::new(world.clone());
        g.set_stock(0, 1000);
        g.set_stock(4, 100);
        g.order([vec![build_hub(3, 1)], sends.to_vec()].concat());
        assert_eq!((hub(&g, 3), g.stock(3)), ((0, 30), 10));
        assert_eq!(g.moved(), moved);
    }
}

/// 배는 항구에서 떠나 항구에 내린다. 바다를 지나는 보내기에 땅이 끼어 있으면, 지나는 해안이 모두 내 항구여도 받지 않는다.
#[test]
fn a_ship_goes_from_port_to_port_only() {
    // 땅 0 - 항구 1 ~~ 항구 4 - 땅 5 - 항구 6 ~~ 항구 8 - 땅 9. 2, 3과 7이 바다다.
    let mut world = grid(10, 1, 2, 0);
    world.initial_control.fill(Some(side(0)));
    for sea in [2, 3, 7] {
        flood(&mut world, sea, &[sea - 1, sea + 1]);
    }
    for at in [0, 1, 4, 5, 6, 8, 9] {
        world.provinces[at].hub = 1;
    }
    let mut g = Game::new(world);
    for path in [
        &[1, 2, 3, 4][..],
        &[4, 3, 2, 1],
        &[6, 7, 8],
        &[0, 1],
        &[4, 5, 6],
    ] {
        assert_eq!(give(&mut g, send(path, 10)), [], "{path:?}");
    }
    for path in [
        &[0, 1, 2, 3, 4][..],      // 내륙에서 싣는다
        &[1, 2, 3, 4, 5],          // 내륙까지 나른다
        &[0, 1, 2, 3, 4, 5],       // 둘 다
        &[1, 2, 3, 4, 5, 6, 7, 8], // 두 번 탄다
    ] {
        let refused = give(&mut g, send(path, 10));
        assert_eq!(refused, [RejectReason::InvalidRoute], "{path:?}");
    }
}

/// 두 보내기가 같은 공사로 와도 마지막 몫까지만 내리고, 다 지어진 틱에 남는 것은 떠나지 않는다.
#[test]
fn two_sends_share_the_last_of_the_first_port() {
    let mut g = first_port(&[], 1);
    g.order(vec![send(&ACROSS, 500)]);
    g.wait(31);
    assert_eq!(hub(&g, 4), (0, 990));
    // 앞의 보내기에 남은 것이 마지막 몫 10보다 적다.
    g.state.sends[0].list[0].left = 4 * PRODUCT;
    g.step();
    assert_eq!((hub(&g, 4), g.moved(), g.stock(4)), ((1, 0), vec![4, 6], 0));
    assert_eq!(g.stock(1), 3000 - 1000);
}

/// 싸우는 항구에서는 싣지 못하고 기다리지만, 싸우는 항구에 내리는 것은 된다: 포위된 항구를 배로 버티게 할 수 있다.
#[test]
fn supplies_land_at_a_port_fought_over_but_do_not_leave_one() {
    for (port, inland, lands) in [(1, 0, false), (4, 5, true)] {
        let mut world = navy(&[(0, port), (1, inland)], &[]);
        world.initial_control[4] = Some(side(0));
        world.initial_control[inland] = Some(side(1));
        (world.provinces[1].hub, world.provinces[4].hub) = (1, 1);
        world.rules.org_damage = 0;
        world.rules.strength_damage = 0;
        let mut g = Game::new(world);
        g.set_stock(1, 100);
        g.order(vec![g.march(2, &[port])]);
        g.until("they fight", |g| g.d(2).location == p(port));
        g.order(vec![send(&ACROSS, 50)]);
        g.wait(3);
        assert!(g.state.is_embattled(p(port)));
        let landed = if lands { 50 } else { 0 };
        assert_eq!((g.stock(1), g.stock(4)), (100 - landed, landed), "{port}");
        g.order(vec![g.march(2, &[inland])]);
        g.until("they are gone", |g| g.d(2).location == p(inland));
        g.wait(2);
        assert_eq!((g.stock(1), g.stock(4)), (50, 50), "{port}");
    }
}

/// 첫 항구를 짓는 해안에서 싸우는 동안에는 공사가 멈추므로 배도 내리지 않는다.
#[test]
fn nothing_lands_for_a_first_port_fought_over() {
    let mut g = first_port_with(&[(0, 4), (1, 3)], &[], 1);
    let built = hub(&g, 4);
    g.break_in(2, 4); // 적이 앞바다에서 내렸다
    let stock = g.stock(1);
    g.step();
    assert!(g.state.is_embattled(p(4)));
    assert_eq!((hub(&g, 4), g.moved(), g.stock(1)), (built, vec![0], stock));
}

/// 바다에 쌓아 두거나, 바다에서 꺼내거나, 바다를 건너뛰는 보내기는 받지 않는다.
#[test]
fn a_send_must_go_from_shore_to_shore() {
    let mut g = two_ports(&[]);
    // 0과 5는 땅이다. 땅을 지나 바다에서 끝나거나 바다에서 떠나 땅을 지나는 것도 같다.
    for path in [
        &[1, 2][..],
        &[2, 3, 4],
        &[1, 4],
        &[1, 3, 4],
        &[0, 1, 2],
        &[2, 1, 0],
    ] {
        let refused = give(&mut g, send(path, 10));
        assert_eq!(refused, [RejectReason::InvalidRoute], "{path:?}");
    }
}

/// 적 군함이 있는 바다를 지나는 보급은 그 칸에서 깎인다. 나머지는 닿는다.
#[test]
fn a_warship_sinks_supplies_that_pass() {
    let mut g = two_ports(&[(1, 3)]);
    g.order(vec![send(&ACROSS, 2000)]);
    let lost = g.state.sends[0].list[0].lost;
    // 온전한 군함 하나가 60에 굴림 0.8~1.2배다.
    assert!((48_000..=72_000).contains(&lost), "{lost}");
    assert_eq!(sunk(&g, 0), [(3, lost)]);
    assert_eq!(g.state.provinces[4].stock, 240 * PRODUCT - lost);
    assert!(g.d(1).raided);
    // 병력이 절반이면 치는 양도 절반이다.
    g.state.divisions[0].strength = 2000;
    g.step();
    let half = g.state.sends[0].list[0].lost;
    assert!((24_000..=36_000).contains(&half), "{half}");
    // 지나가는 것이 없으면 친 것도 없다.
    g.wait(20);
    assert!(!g.d(1).raided && sunk(&g, 0).is_empty());
}

/// 내 군함이 함께 있으면 보급이 안 맞는다. 배를 탄 사단이 함께 있어도 군함은 그쪽을 친다.
#[test]
fn supplies_pass_under_an_escort() {
    let mut g = two_ports(&[(1, 3), (0, 3)]);
    g.order(vec![send(&ACROSS, 200)]);
    assert_eq!((g.stock(4), sunk(&g, 0)), (200, vec![]));
    assert!(!g.d(1).raided && g.d(2).org < 600);
    // 물러나는 군함은 지키지 못한다.
    g.state.divisions[1].retreating = true;
    g.state.divisions[1].path = [p(2)].into();
    g.order(vec![send(&ACROSS, 200)]);
    assert!(!sunk(&g, 0).is_empty());

    let mut world = navy(&[(0, 3)], &[(1, 3)]);
    world.initial_control[4] = Some(side(0));
    (world.provinces[1].hub, world.provinces[4].hub) = (1, 1);
    let mut g = Game::new(world);
    g.set_stock(1, 1000);
    g.order(vec![send(&ACROSS, 200)]);
    assert_eq!(g.stock(4), 200);
    assert!(g.d(1).org < 1000);
}

/// 제 군함은 제 보급을 치지 않는다.
#[test]
fn a_warship_leaves_its_own_supplies_alone() {
    let mut g = two_ports(&[(0, 2), (0, 3)]);
    g.order(vec![send(&ACROSS, 200)]);
    assert_eq!((g.stock(4), g.d(1).raided), (200, false));
}

/// 지나는 것보다 많이 칠 수 있으면 모두 사라지고, 앞의 바다에서 잃은 것을 뒤의 바다에서 또 잃지는 않는다.
#[test]
fn a_blockade_sinks_no_more_than_passes() {
    let mut g = two_ports(&[(1, 2), (1, 3), (1, 3)]);
    g.order(vec![send(&ACROSS, 30)]);
    assert_eq!((g.stock(1), g.stock(4)), (2970, 0));
    assert_eq!(sunk(&g, 0), [(2, 30 * PRODUCT)]);
    // 아무것도 닿지 않은 바다의 군함은 친 것이 없다.
    assert_eq!([1, 2, 3].map(|id| g.d(id).raided), [true, false, false]);
}

/// 앞의 보내기가 함께 쓰는 바닷길을 다 쓰면 뒤의 것은 하나도 떠나지 못한다. 뒤의 것만 지날 바다에 적 군함이 있어도
/// 친 것도 잃은 것도 없다.
#[test]
fn what_did_not_set_out_is_not_raided() {
    // 항구 1에서 바다 2로 나가, 3을 지나 항구 4로 가거나 6을 지나 항구 7로 간다.
    let mut world = navy(&[], &[(1, 6)]);
    for at in 6..8 {
        let name = format!("c{at}");
        world.provinces.push(sim::testkit::province(name));
        world.initial_control.push(Some(side(0)));
    }
    world.provinces[4].edges.clear();
    world.provinces[5].edges.clear();
    world.initial_control[4] = Some(side(0));
    flood(&mut world, 2, &[1, 3, 6]);
    flood(&mut world, 6, &[2, 7]);
    for port in [1, 4, 7] {
        world.provinces[port].hub = 1;
    }
    let mut g = Game::new(world);
    g.set_stock(1, 3000);
    let fork = [send(&ACROSS, 480), send(&[1, 2, 6, 7], 1000)];
    g.order(fork.to_vec());
    let sent = |g: &Game| {
        let list = g.state.sends[0].list.iter();
        list.map(|s| (s.moved, s.lost)).collect::<Vec<_>>()
    };
    assert_eq!(sent(&g), [(240 * PRODUCT, 0), (0, 0)]);
    assert!(sunk(&g, 0).is_empty() && !g.d(1).raided);
    // 앞의 것이 끝나면 뒤의 것이 떠나고, 그때 맞는다.
    g.wait(2);
    let [(moved, lost)] = sent(&g)[..] else {
        panic!("앞의 보내기가 남아 있다");
    };
    assert_eq!(moved, 240 * PRODUCT);
    assert!(lost > 0 && g.d(1).raided);
}

/// 규칙의 수치가 로더가 받는 양 끝에 있어도 엔진은 멈추지 않고, 보급이 저절로 생기거나 사라지지 않는다.
#[test]
fn the_widest_rules_do_not_break_the_engine() {
    for (capacity, raid) in [(0, 0), (0, 1_000_000), (100_000, 0), (100_000, 1_000_000)] {
        let mut world = navy(&[(0, 1), (0, 2), (1, 3)], &[(1, 3), (1, 3), (0, 2)]);
        world.initial_control[4] = Some(side(0));
        world.provinces[1].hub = 1;
        world.provinces[4].hub = 1;
        world.rules.naval.lane_capacity = capacity * PRODUCT;
        world.rules.naval.raid = raid * PRODUCT;
        let mut g = Game::new(world);
        g.set_stock(1, 3000);
        g.order(vec![send(&ACROSS, 400), send(&ACROSS, 400)]);
        for _ in 0..100 {
            g.step();
            for send in &g.state.sends[0].list {
                assert!((0..=send.moved).contains(&send.lost), "{send:?}");
            }
        }
    }
}

/// 한 칸을 지나는 보내기들은 지나는 양에 비례해 잃는다. 걸린 차례도 나라의 번호도 상관이 없고, 바닷길의 폭은
/// 나라마다 따로다.
#[test]
fn losses_are_shared_in_proportion() {
    let play = |nations: [usize; 3]| {
        let mut world = navy(&[], &[(nations[2], 3)]);
        world.factions.push(faction("c".into(), "C".into()));
        world.provinces[4].edges.clear();
        world.provinces[5].edges.clear();
        for at in 6..10 {
            world
                .provinces
                .push(sim::testkit::province(format!("c{at}")));
            world.initial_control.push(None);
        }
        // 진영 a는 1에서 4로, 진영 b는 6에서 7로 보낸다. 둘 다 바다 2와 3을 지난다. 군함의
        // 주인도 3을 지나 8에서 9로 보낸다.
        flood(&mut world, 2, &[1, 3, 6]);
        flood(&mut world, 3, &[2, 4, 7, 8, 9]);
        for (at, n) in [
            (0, 0),
            (1, 0),
            (4, 0),
            (5, 1),
            (6, 1),
            (7, 1),
            (8, 2),
            (9, 2),
        ] {
            world.initial_control[at] = Some(side(nations[n]));
            world.provinces[at].hub = 1;
        }
        world.provinces[8].factory = 1;
        let mut g = Game::new(world);
        g.set_stock(1, 3000);
        g.set_stock(6, 3000);
        g.set_stock(8, 1000);
        let command = |n: usize, order| Command {
            faction: side(nations[n]),
            order,
        };
        let commands = [
            command(0, send(&ACROSS, 60)),
            command(0, send(&ACROSS, 180)),
            command(1, send(&[6, 2, 3, 7], 120)),
            command(2, send(&[8, 3, 9], 100)),
        ];
        assert_eq!(g.give(&commands), []);
        assert_eq!(g.stock(9), 100, "제 보급을 쳤다");
        let of = |n: usize| {
            let list = g.state.sends[nations[n]].list.iter();
            list.map(|s| (s.moved, s.lost)).collect::<Vec<_>>()
        };
        (of(0), of(1), sunk(&g, nations[0]), sunk(&g, nations[1]))
    };
    let first = play([0, 1, 2]);
    let (a, b, ..) = &first;
    // 240이 폭의 전부인데 다른 나라의 120도 그대로 지난다.
    assert_eq!([a[0].0, a[1].0, b[0].0], [60_000, 180_000, 120_000]);
    let unit = a[0].1;
    assert!(unit > 5000, "{unit}");
    assert!((a[1].1 - 3 * unit).abs() <= 3 && (b[0].1 - 2 * unit).abs() <= 2);
    for nations in [[1, 0, 2], [2, 1, 0], [1, 2, 0]] {
        assert_eq!(play(nations), first, "{nations:?}");
    }
}

/// 바다로 온 것은 같은 틱에 다시 떠나지 못한다. 맞고 남은 만큼만 있기 때문이다. 받는 항구가 넘치지도 않는다.
#[test]
fn what_is_afloat_cannot_be_sent_on_or_overfill_the_port() {
    let mut g = two_ports(&[]);
    g.set_stock(4, 2900);
    g.order(vec![send(&ACROSS, 80), send(&ACROSS, 80)]);
    assert_eq!((g.stock(4), g.moved()), (3000, vec![80, 20]));

    let mut g = two_ports(&[(1, 2), (1, 2), (1, 2)]);
    g.order(vec![send(&ACROSS, 100), send(&[4, 3, 2, 1], 100)]);
    assert_eq!((g.stock(4), g.moved()), (0, vec![100, 0]));
}

// ---- 무작위 판

/// 두 대륙 사이의 바다. 12×8 격자의 가운데 두 줄이 바다이고, 바다에 닿은 칸의 절반은 항구이고, 나머지에는 허브가
/// 없다.
fn two_continents() -> World {
    const WIDTH: usize = 12;
    let mut world = grid(WIDTH, 8, 2, 16);
    world.unit_types.push(warship());
    let cells = world.provinces.len();
    let is_sea = |at: usize| (5..7).contains(&(at % WIDTH));
    world
        .initial_divisions
        .retain(|d| !is_sea(d.location.index()));
    for at in (0..cells).filter(|&at| is_sea(at)) {
        let beside = [at.checked_sub(WIDTH), Some(at - 1), Some(at + 1)];
        let beside = beside.into_iter().chain([Some(at + WIDTH)]).flatten();
        flood(
            &mut world,
            at,
            &beside.filter(|&n| n < cells).collect::<Vec<_>>(),
        );
        world.provinces[at].hub = 0;
        world.provinces[at].factory = 0;
        add_ship(&mut world, at % 2, at);
    }
    for at in (0..cells).filter(|at| [4, 7].contains(&(at % WIDTH))) {
        world.provinces[at].hub = u8::from((at / WIDTH).is_multiple_of(2));
        world.provinces[at].factory = 5;
    }
    world
}

/// `from`에서 이웃으로, 걷거나 배로, 많아야 `steps`걸음을 아무렇게나 간다. 같은 칸을 두 번 밟지 않고, `end`가 참인
/// 칸에서 멈춘다. `open`이 거짓인 칸으로는 가지 않는다.
fn wander(
    world: &World,
    rng: &mut SplitMix64,
    from: ProvinceId,
    steps: usize,
    open: impl Fn(ProvinceId) -> bool,
    end: impl Fn(ProvinceId) -> bool,
) -> Vec<ProvinceId> {
    let mut path = vec![from];
    for _ in 0..steps {
        let here = world.province(path[path.len() - 1]);
        let near = here.edges.iter().map(|e| e.to);
        let near = near.chain(here.lanes.iter().map(|l| l.to));
        let near: Vec<_> = near.filter(|p| open(*p) && !path.contains(p)).collect();
        if near.is_empty() {
            break;
        }
        path.push(near[pick(rng, near.len())]);
        if end(path[path.len() - 1]) {
            break;
        }
    }
    path
}

fn pick(rng: &mut SplitMix64, count: usize) -> usize {
    usize::try_from(rng.below(u64::try_from(count).unwrap())).unwrap()
}

/// 한 틱의 무작위 명령: 부대마다 1/20로 어디론가 가고, 진영마다 항구에서 항구로 바다를 건너 보낸다.
fn random_orders(world: &World, state: &State, rng: &mut SplitMix64) -> Vec<Command> {
    let mut out = Vec::new();
    for d in &state.divisions {
        if d.retreating || pick(rng, 20) > 0 {
            continue;
        }
        let ship = world.unit_type(d.unit_type).naval;
        let open = |p| !ship || world.is_sea(p);
        let steps = 1 + pick(rng, 8);
        let mut path = wander(world, rng, d.location, steps, open, |_| false);
        path.remove(0);
        if !path.is_empty() {
            let (division, afresh) = (d.id, false);
            out.push(Command {
                faction: d.faction,
                order: Order::March {
                    division,
                    path,
                    afresh,
                },
            });
        }
    }
    for faction in [side(0), side(1)] {
        // 허브가 없는 해안에는 허브를 짓는다. 철거는 섞지 않는다: 허브가 작아지며 버리는 재고는 장부에 없다.
        let bare = |p: ProvinceId| {
            let shore = state.controller(p) == Some(faction) && world.is_harbor(p);
            shore && state.provinces[p.index()].hub == 0
        };
        for at in (0..world.provinces.len()).filter(|&at| bare(p(at))) {
            if pick(rng, 40) == 0 {
                let order = build_hub(at, 1);
                out.push(Command { faction, order });
            }
        }
        let port = |p: ProvinceId| {
            state.controller(p) == Some(faction) && world.is_harbor(p) && !world.is_sea(p)
        };
        let all = (0..world.provinces.len()).map(p);
        let ports: Vec<_> = all.filter(|&at| port(at)).collect();
        if ports.is_empty() || state.factions[faction.index()].defeat.is_some() {
            continue;
        }
        // 같은 항구에서 여럿이 나가야 앞의 바닷길을 함께 쓴다.
        let from = ports[pick(rng, ports.len())];
        for _ in 0..3 {
            let open = |p| world.is_sea(p) || port(p);
            let path = wander(world, rng, from, 12, open, port);
            if path.len() > 2 && port(path[path.len() - 1]) {
                let amount = i64::try_from(1 + rng.below(400)).unwrap() * PRODUCT;
                let order = Order::Send { path, amount };
                out.push(Command { faction, order });
            }
        }
    }
    out
}

/// 무작위로 건너고, 싸우고, 보내도 엔진이 멈추지 않고, 생산품은 잃은 것까지 더해 늘 맞는다([`Game::give`]가 본다).
#[test]
fn random_matches_at_sea_hold_together() {
    let (mut lost, mut waited, mut landed, mut routed, mut founded) = (0, 0, 0, 0, 0);
    for seed in 1..=6 {
        let world = two_continents();
        let mut rng = SplitMix64::new(seed);
        let mut g = Game::new(world.clone());
        for _ in 0..500 {
            let before: Vec<_> = g
                .state
                .divisions
                .iter()
                .map(|d| (d.id, d.location))
                .collect();
            let hubs: Vec<_> = g.state.provinces.iter().map(|p| p.hub).collect();
            let orders = random_orders(&world, &g.state, &mut rng);
            g.give(&orders);
            for send in g.state.sends.iter().flat_map(|s| &s.list) {
                assert!(send.lost <= send.moved, "{send:?}");
                lost += send.lost;
                waited += usize::from(send.moved == 0);
                // 이 틱을 허브 없이 시작한 해안에 닿았다.
                founded += usize::from(send.moved > send.lost && hubs[send.to().index()] == 0);
            }
            for (id, from) in before {
                let Some(d) = g.state.division(id) else {
                    continue;
                };
                landed += usize::from(world.is_sea(from) && !world.is_sea(d.location));
                let to_sea = d.path.front().is_some_and(|&to| world.is_sea(to));
                routed += usize::from(d.retreating && to_sea && !world.is_sea(d.location));
            }
        }
    }
    let seen = [lost > 0, waited > 0, landed > 0, routed > 0];
    assert_eq!(
        (seen, founded > 0),
        ([true; 4], true),
        "볼 것이 있는 판이다"
    );
}
