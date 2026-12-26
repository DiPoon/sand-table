//! 참모가 이끄는 판. 엔진은 기본 명령만 받고, 진영마다 참모 하나가 자기 뷰를 보고 그것을 낸다.

// 이 모듈을 쓰는 파일마다 쓰는 함수가 다르다.
#![allow(dead_code)]
#![allow(clippy::unwrap_used)]

pub mod script;
pub mod table;
pub mod worlds;

use sim::{Command, Engine, FactionId, State, World};
use staff::{Map, Order, Plans, Staff};
use view::View;

/// 맡긴 계획은 언제 끊겨도 그대로 다시 읽힌다. 번호의 차례 하나만 틀려도 계획 전체가 버려지므로 명령과 뷰마다 본다.
pub fn check_kept(staff: &mut Staff, map: &Map, faction: FactionId) {
    let plans = staff.plans();
    let again = Plans::read(map, faction, &plans.write(map, faction));
    assert_eq!(again.unwrap(), plans);
}

/// 참모마다 저마다의 계획으로 두는 판 하나.
pub struct Game {
    pub world: World,
    map: Map,
    engine: Engine,
    pub state: State,
    pub staffs: Vec<Staff>,
    pub views: Vec<View>,
}

impl Game {
    pub fn new(world: World, seed: u64) -> Self {
        let mut engine = Engine::new(world.clone());
        let state = engine.initial_state(seed);
        let factions = (0..world.factions.len()).map(FactionId::from_index);
        let map = Map::of(&world);
        let staffs = factions.map(|f| Staff::new(map.clone(), f)).collect();
        let mut game = Self {
            world,
            map,
            engine,
            state,
            staffs,
            views: Vec::new(),
        };
        game.look();
        game
    }

    pub fn is_over(&self) -> bool {
        self.state.is_over(&self.world)
    }

    /// 참모마다 지금의 뷰를 본다.
    fn look(&mut self) {
        let factions = (0..self.staffs.len()).map(FactionId::from_index);
        let views = factions.map(|f| View::build(&self.world, &self.state, f));
        self.views = views.collect();
        for (staff, view) in self.staffs.iter_mut().zip(&self.views) {
            staff.observe(view);
        }
    }

    /// 계획을 고치는 명령(`orders`)과 참모를 거치지 않는 명령(`works`)을 주고 한 틱을 돌린다.
    /// 참모들이 낸 명령을 돌려준다. 엔진은 그것을 모두 받아야 한다.
    pub fn step(&mut self, orders: &[(FactionId, Order)], works: &[Command]) -> Vec<Command> {
        for (faction, order) in orders {
            // 각본은 받을 수 없는 명령도 낸다. 그때는 계획이 그대로다.
            let staff = &mut self.staffs[faction.index()];
            let _ = staff.order(order);
            check_kept(staff, &self.map, *faction);
        }
        let mut given = Vec::new();
        for (index, staff) in self.staffs.iter_mut().enumerate() {
            let faction = FactionId::from_index(index);
            let orders = staff.commands().into_iter();
            given.extend(orders.map(|order| Command { faction, order }));
        }
        let commands = [works, &given].concat();
        let result = self.engine.step(&mut self.state, &commands);
        let refused = |r: &&sim::Rejection| r.index >= works.len();
        assert_eq!(result.rejections.iter().find(refused), None, "{given:?}");
        self.look();
        given
    }
}

/// 각본마다 이번 틱의 명령: (계획을 고치는 것, 참모를 거치지 않는 것).
pub fn play(
    game: &mut Game,
    scripts: &mut [script::Script],
) -> (Vec<(FactionId, Order)>, Vec<Command>) {
    let (mut orders, mut works) = (Vec::new(), Vec::new());
    for (f, script) in scripts.iter_mut().enumerate() {
        // 진 진영은 명령하지 않는다.
        if game.state.factions[f].defeat.is_some() {
            continue;
        }
        let faction = FactionId::from_index(f);
        let given = script.orders(&game.world, &game.views[f], &mut game.staffs[f]);
        orders.extend(given.into_iter().map(|order| (faction, order)));
        works.extend(script.works(&game.world, &game.views[f]));
    }
    (orders, works)
}

/// 방이 하는 일(tick.md §4): 같은 사단에게 내린 명령은 마지막 것만 남긴다.
pub fn latest(orders: Vec<sim::Order>) -> Vec<sim::Order> {
    let mut kept: Vec<sim::Order> = Vec::new();
    for order in orders {
        if order.division().is_some() {
            kept.retain(|earlier| earlier.division() != order.division());
        }
        kept.push(order);
    }
    kept
}
