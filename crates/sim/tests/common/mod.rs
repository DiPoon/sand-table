//! 경제의 검사들이 함께 쓰는 작은 판.

// 검사 파일마다 쓰는 것이 다르다.
#![allow(dead_code, clippy::unwrap_used)]

use sim::testkit::{edge, empty_world, faction, province};
use sim::{
    Command, DivisionId, Engine, Entry, FactionId, Order, PRODUCT, ProvinceId, RejectReason, State,
    World,
};

/// 진영 0과 1.
pub fn side(index: usize) -> FactionId {
    FactionId::from_index(index)
}

pub fn p(index: usize) -> ProvinceId {
    ProvinceId::from_index(index)
}

/// 칸마다의 처음 주인(`0`, `1`)을 글자로 적고 이웃을 잇는다. 허브, 생산 시설, 재고는 없다.
pub fn world(owners: &str, edges: &[(usize, usize)]) -> World {
    let mut world = empty_world("economy");
    world.rules.economy.unsupplied_recovery = 250;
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
pub fn line(owners: &str) -> World {
    let edges: Vec<_> = (1..owners.len()).map(|i| (i - 1, i)).collect();
    world(owners, &edges)
}

/// 엔진과 상태.
pub struct Game {
    pub engine: Engine,
    pub state: State,
}

impl Game {
    pub fn new(world: World) -> Self {
        let mut engine = Engine::new(world);
        let state = engine.initial_state(1);
        Self { engine, state }
    }

    /// 한 틱. 생산품이 생기거나 사라지지 않았는지도 본다.
    pub fn step(&mut self) {
        self.give(&[]);
    }

    /// 진영 0의 명령들과 함께 한 틱. 거부되면 안 된다.
    pub fn order(&mut self, orders: Vec<Order>) {
        let command = |order| Command {
            faction: side(0),
            order,
        };
        // 첫 명령이 남의 사단의 이동이면 그 진영의 것이다.
        let commands: Vec<_> = orders
            .into_iter()
            .map(|order| {
                let mut command = command(order);
                if let Some(d) = command.order.division() {
                    command.faction = self.d(d.0).faction;
                }
                command
            })
            .collect();
        assert_eq!(self.give(&commands), []);
    }

    /// 명령들과 함께 한 틱. 거부된 까닭을 돌려준다.
    pub fn give(&mut self, commands: &[Command]) -> Vec<RejectReason> {
        let before = stocks(&self.state);
        let result = self.engine.step(&mut self.state, commands);
        assert_conserved(before, &self.state);
        assert_segments(self.engine.world(), &self.state);
        self.state.check(self.engine.world()).unwrap();
        result.rejections.iter().map(|r| r.reason).collect()
    }

    /// 칸의 재고(생산품 1 단위).
    pub fn stock(&self, at: usize) -> i64 {
        self.state.provinces[at].stock / PRODUCT
    }

    pub fn set_stock(&mut self, at: usize, products: i64) {
        self.state.provinces[at].stock = products * PRODUCT;
    }

    pub fn made(&self, side: usize) -> i64 {
        self.state.factions[side].made / PRODUCT
    }

    /// 사단 `id`(1부터).
    pub fn d(&self, id: u32) -> &sim::Division {
        self.state.division(DivisionId(id)).expect("살아 있다")
    }

    pub fn hurt(&mut self, id: u32, lost: i32) {
        let index = self.state.division_index(DivisionId(id)).unwrap();
        self.state.divisions[index].strength = 10_000 - lost;
    }

    /// 사단 `id`를 이웃한 적의 칸 `at`에 이미 들어가 있는 것으로 놓는다.
    pub fn break_in(&mut self, id: u32, at: usize) {
        let index = self.state.division_index(DivisionId(id)).unwrap();
        let d = &mut self.state.divisions[index];
        d.entry = Some(Entry {
            from: d.location,
            tick: self.state.tick,
        });
        d.location = p(at);
    }

    pub fn march(&self, id: u32, path: &[usize]) -> Order {
        Order::March {
            division: DivisionId(id),
            path: path.iter().map(|&at| p(at)).collect(),
            afresh: false,
        }
    }

    /// 진영 0의 보내기가 지난 틱에 옮긴 양(생산품 1 단위). 걸린 차례다.
    pub fn moved(&self) -> Vec<i64> {
        let sends = self.state.sends[0].list.iter();
        sends.map(|s| s.moved / PRODUCT).collect()
    }
}

/// `path`로 `products`를 보낸다.
pub fn send(path: &[usize], products: i64) -> Order {
    Order::Send {
        path: path.iter().map(|&at| p(at)).collect(),
        amount: products * PRODUCT,
    }
}

/// 모든 칸의 재고의 합.
pub fn stocks(state: &State) -> i64 {
    state.provinces.iter().map(|p| p.stock).sum()
}

/// 있던 재고 + 만든 것 = 쓴 것 + 바다에서 잃은 것 + 남은 재고. 진 진영은 장부를 비우므로, 누가 진 틱부터는 보지 않는다.
fn assert_conserved(before: i64, state: &State) {
    if state.factions.iter().any(|f| f.defeat.is_some()) {
        return;
    }
    let mut expected = before;
    for book in &state.factions {
        expected += book.made - book.repaired - book.built - book.mustered;
        expected -= book.sunk.iter().map(|loss| loss.amount).sum::<i64>();
        assert!(book.made + book.wasted <= book.potential);
    }
    assert_eq!(stocks(state), expected, "tick {}", state.tick);
}

/// 보내기들이 지난 틱에 구간마다 지나간 양의 합이 용량을 넘지 않는다.
///
/// 철도의 레벨은 그 틱의 일로 오르거나 내렸을 수 있으므로 한 레벨의 차이는 봐준다.
fn assert_segments(world: &World, state: &State) {
    let mut used = std::collections::BTreeMap::new();
    for send in state.sends.iter().flat_map(|s| &s.list) {
        for pair in send.path.windows(2) {
            let key = (pair[0].min(pair[1]), pair[0].max(pair[1]));
            *used.entry(key).or_insert(0) += send.moved;
        }
    }
    for ((a, b), used) in used {
        if world.is_sea(a) || world.is_sea(b) {
            continue; // 바닷길의 폭은 나라마다 따로 센다
        }
        let rail = state.rails.iter().find(|r| (r.a, r.b) == (a, b));
        let level = rail.map_or(0, |r| r.level);
        let highest = u8::try_from(world.rules.economy.rail_capacity.len()).unwrap();
        let most = world.rules.economy.capacity((level + 1).min(highest));
        assert!(used <= most, "tick {}: {a:?}-{b:?}", state.tick);
    }
}
