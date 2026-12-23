//! 바다의 규칙(rules.md §11)이 장면으로 맞는가.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

mod common;

use common::{Game, p, side, world};
use sim::testkit::{add_division, armor, flood, idle_factories};
use sim::{DefeatCause, Order, RejectReason, UnitTypeId, World};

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
    let mut world = world(owners, &[(0, 1), (1, 3), (3, 4)]);
    flood(&mut world, 2, &[1]);
    world.provinces[1].hub = hub;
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
