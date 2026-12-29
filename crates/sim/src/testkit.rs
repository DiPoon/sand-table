//! 테스트와 벤치가 쓰는 세계와 명령 스크립트. `testkit` 기능을 켜야 생긴다.
//!
//! 옛 Go 엔진의 `simtest` 패키지와 같은 세계와 같은 명령열을 만든다. 그래서 처음에 Go로 뽑은
//! 기준 자료(`testdata/reference/`)를 러스트 엔진이 같은 바이트로 다시 쓸 수 있다
//! ([`reference`]).

pub mod reference;

mod path;

pub use path::order_to;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::command::{Command, Order};
use crate::id::{ArmyId, CommanderId, FactionId, ProvinceId, TerrainId, UnitTypeId};
use crate::state::State;
use crate::world::{
    BuildRules, Commander, EconomyRules, Edge, Faction, InitialArmy, InitialDivision, Lane,
    ModeThreshold, NavalRules, OperationRules, PRODUCT, Province, Rules, Stance, Terrain, UnitType,
    World,
};

/// 칸의 주인을 바꾼다. 점령처럼, 잃은 칸에서 하던 일도 거둔다.
pub fn give(state: &mut State, at: ProvinceId, to: FactionId) {
    state.provinces[at.index()].controller = Some(to);
    crate::works::release_lost(&state.provinces, &mut state.factions);
}

/// 규칙 검사와 기준 격자가 쓰는 상수. `data/rules.yaml`의 첫 값이고, 데이터의 밸런스를 고쳐도
/// 따라 바꾸지 않는다: 검사가 보는 것은 식이지 수치가 아니다.
pub fn sample_rules() -> Rules {
    Rules {
        roll_min: 800,
        roll_max: 1200,
        org_damage: 1000,
        strength_damage: 400,
        max_reduction: 800,
        extra_direction_width: 500,
        min_advance_org: 250,
        vision_range: 1,
        operations: sample_operations(),
        economy: sample_economy(),
        naval: sample_naval(),
    }
}

/// 경제의 상수. [`sample_rules`]처럼 첫 값에 머문다.
pub fn sample_economy() -> EconomyRules {
    let levels = |count: i64, each: i64| (1..=count).map(|n| n * each * PRODUCT).collect();
    let build = |count, each: i64, pace: i64| BuildRules {
        cost: alloc::vec![each * PRODUCT; count],
        pace: pace * PRODUCT,
    };
    EconomyRules {
        factory_output: levels(10, 3),
        hub_storage: levels(5, 3000),
        cell_storage: 500 * PRODUCT,
        rail_capacity: levels(5, 60),
        road_capacity: 10 * PRODUCT,
        repair_cost: PRODUCT,
        org_cost: PRODUCT / 5,
        unsupplied_recovery: 1000,
        factory_build: build(10, 1800, 30),
        hub_build: build(5, 3000, 40),
        rail_build: build(5, 500, 20),
        demolish_ticks: 24,
        max_sends: 1000,
        max_send: 20_000 * PRODUCT,
        max_route: 128,
    }
}

/// 바다의 상수. [`sample_rules`]처럼 첫 값에 머문다.
pub fn sample_naval() -> NavalRules {
    NavalRules {
        transport_speed: 8,
        lane_capacity: 240 * PRODUCT,
        raid: 60 * PRODUCT,
        rout_loss: 500,
    }
}

/// 샘플 데이터의 군단과 작전의 상수.
pub fn sample_operations() -> OperationRules {
    OperationRules {
        max_queued: 3,
        army_size: 20,
        modes: [
            ModeThreshold {
                min_org: 900,
                min_strength: 750,
            },
            ModeThreshold {
                min_org: 650,
                min_strength: 450,
            },
            ModeThreshold {
                min_org: 300,
                min_strength: 150,
            },
        ],
    }
}

/// 진영.
pub fn faction(key: String, name: String) -> Faction {
    Faction { key, name }
}

/// 샘플 데이터의 기갑(`data/units.yaml`).
pub fn armor() -> UnitType {
    UnitType {
        key: String::from("armor"),
        name: String::from("Armored"),
        max_strength: 6000,
        max_org: 800,
        attack: 110,
        defense: 100,
        speed: 8,
        org_recovery: 8,
        width: 20,
        reinforce_chance: 40,
        raise_cost: 11500 * PRODUCT,
        raise_pace: 100 * PRODUCT,
        naval: false,
    }
}

/// 샘플 데이터의 돌파사단(`data/units.yaml`, m2-plan.md §6.2).
pub fn breakthrough() -> UnitType {
    UnitType {
        key: String::from("breakthrough"),
        name: String::from("Breakthrough"),
        max_strength: 8000,
        max_org: 500,
        attack: 130,
        defense: 50,
        speed: 3,
        org_recovery: 5,
        width: 20,
        reinforce_chance: 20,
        raise_cost: 14500 * PRODUCT,
        raise_pace: 100 * PRODUCT,
        naval: false,
    }
}

/// 샘플 데이터의 보병.
pub fn infantry() -> UnitType {
    UnitType {
        key: String::from("infantry"),
        name: String::from("Infantry"),
        max_strength: 10_000,
        max_org: 1000,
        attack: 60,
        defense: 200,
        speed: 4,
        org_recovery: 10,
        width: 20,
        reinforce_chance: 20,
        raise_cost: 13000 * PRODUCT,
        raise_pace: 100 * PRODUCT,
        naval: false,
    }
}

/// 샘플 데이터의 군함.
pub fn warship() -> UnitType {
    UnitType {
        key: String::from("warship"),
        name: String::from("Warship"),
        max_strength: 4000,
        max_org: 600,
        attack: 100,
        defense: 200,
        speed: 16,
        org_recovery: 6,
        width: 20,
        reinforce_chance: 0,
        raise_cost: 16_000 * PRODUCT,
        raise_pace: 100 * PRODUCT,
        naval: true,
    }
}

/// 평지.
pub fn plains() -> Terrain {
    Terrain {
        key: String::from("plains"),
        name: String::from("Plains"),
        move_cost: 1000,
        defense_bonus: 0,
        combat_width: 80,
        passable: true,
        sea: false,
    }
}

/// 바다.
pub fn sea() -> Terrain {
    Terrain {
        key: String::from("sea"),
        name: String::from("Sea"),
        passable: false,
        sea: true,
        ..plains()
    }
}

/// `at`을 바다로 바꾸고 `neighbours`와 40km 바닷길로 잇는다. 걸어서 드나들던 길은 없앤다. 바다에는 주인이 없다. 바다 지형이 아직 없으면
/// 끝에 더한다.
pub fn flood(world: &mut World, at: usize, neighbours: &[usize]) {
    let known = world.terrains.iter().position(|t| t.sea);
    let terrain = known.unwrap_or_else(|| {
        world.terrains.push(sea());
        world.terrains.len() - 1
    });
    let cell = &mut world.provinces[at];
    cell.terrain = TerrainId(u16::try_from(terrain).expect("지형은 몇뿐이다"));
    world.initial_control[at] = None;
    let gone = ProvinceId::from_index(at);
    for edge in core::mem::take(&mut world.provinces[at].edges) {
        world.provinces[edge.to.index()]
            .edges
            .retain(|back| back.to != gone);
    }
    for (a, b) in neighbours.iter().flat_map(|&n| [(at, n), (n, at)]) {
        let to = ProvinceId::from_index(b);
        let lanes = &mut world.provinces[a].lanes;
        if let Err(place) = lanes.binary_search_by_key(&to, |lane| lane.to) {
            lanes.insert(place, Lane { to, distance: 40 });
        }
    }
}

/// 프로빈스 하나. 간선과 좌표는 비어 있다.
pub fn province(key: String) -> Province {
    Province {
        name: key.clone(),
        key,
        terrain: TerrainId(0),
        x: 0,
        y: 0,
        hub: 0,
        factory: 0,
        coast: false,
        edges: Vec::new(),
        lanes: Vec::new(),
    }
}

/// 40km 간선.
pub fn edge(to: usize) -> Edge {
    Edge {
        to: ProvinceId::from_index(to),
        distance: 40,
        river: None,
        rail: None,
    }
}

/// 평지와 보병 하나뿐이고 프로빈스와 진영이 없는 세계. 허브의 처음 재고도 0이라, 허브를 놓아도
/// 병력은 채워지지 않는다. 테스트가 이것을 고쳐 쓴다.
pub fn empty_world(scenario: &str) -> World {
    World {
        scenario: String::from(scenario),
        rules: sample_rules(),
        terrains: Vec::from([plains()]),
        unit_types: Vec::from([infantry()]),
        provinces: Vec::new(),
        geometry: None,
        factions: Vec::new(),
        initial_control: Vec::new(),
        initial_divisions: Vec::new(),
        commanders: Vec::new(),
        armies: Vec::new(),
        initial_stock: 0,
        time_limit: None,
        surrender_below: None,
    }
}

/// `width × height` 격자. 프로빈스는 40km 간격의 평지이고, 세로 띠로 진영마다 나눈다.
/// 둘레의 칸이 해안(지도의 끝)이다.
/// 진영마다 띠의 프로빈스 7개에 하나꼴로 보급 허브를, 5개에 하나꼴로 생산 시설을 두고, 가로줄
/// 둘에 하나와 띠의 첫 세로줄에 철도를 놓고, 사단을 띠에 고루 놓는다.
pub fn grid(width: usize, height: usize, factions: usize, divisions_per_faction: usize) -> World {
    let mut world = empty_world(&format!("grid-{width}x{height}"));
    world.initial_stock = 500;
    world.factions = (1..=factions)
        .map(|f| faction(format!("f{f}"), format!("Faction {f}")))
        .collect();

    // 진영마다 가진 프로빈스(번호 순).
    let mut owned: Vec<Vec<usize>> = (0..factions).map(|_| Vec::new()).collect();
    for y in 0..height {
        for x in 0..width {
            let id = y * width + x;
            let mut p = province(format!("g{id:05}"));
            p.x = i32::try_from(x * 100).expect("격자는 작다");
            p.y = i32::try_from(y * 100).expect("격자는 작다");
            // 둘레의 칸은 지도의 끝과 맞닿았다(attack-lines-plan.md §5.10).
            p.coast = x == 0 || y == 0 || x + 1 == width || y + 1 == height;
            // 이웃은 번호 순: 위, 왼쪽, 오른쪽, 아래.
            if y > 0 {
                p.edges.push(edge(id - width));
            }
            if x > 0 {
                p.edges.push(edge(id - 1));
            }
            if x + 1 < width {
                p.edges.push(edge(id + 1));
            }
            if y + 1 < height {
                p.edges.push(edge(id + width));
            }
            world.provinces.push(p);
            let faction = x * factions / width;
            world
                .initial_control
                .push(Some(FactionId::from_index(faction)));
            owned[faction].push(id);
        }
    }
    for (f, provinces) in owned.iter().enumerate() {
        for &p in provinces.iter().step_by(7) {
            world.provinces[p].hub = 1;
        }
        for (n, &p) in provinces.iter().step_by(5).enumerate() {
            world.provinces[p].factory = u8::try_from(n % 3 + 1).expect("작다");
        }
        // 철도의 레벨은 번호에 따라 1과 2가 섞인다.
        for &p in provinces {
            let first_column =
                p % width == 0 || world.initial_control[p - 1] != world.initial_control[p];
            let below = p + width;
            if first_column && below < world.provinces.len() {
                add_rail(&mut world, p, below, 1);
            }
            let right = p + 1;
            let along = (p / width).is_multiple_of(2) && right % width != 0;
            if along && world.initial_control[p] == world.initial_control[right] {
                add_rail(&mut world, p, right, u8::try_from(p % 2 + 1).expect("작다"));
            }
        }
        for i in 0..divisions_per_faction {
            world.initial_divisions.push(InitialDivision {
                faction: FactionId::from_index(f),
                unit_type: UnitTypeId(0),
                name: format!("D{}-{i}", f + 1),
                location: ProvinceId::from_index(
                    provinces[i * provinces.len() / divisions_per_faction],
                ),
                army: None,
            });
        }
    }
    world
}

/// [`grid`]`(12, 8, 3, 20)`에 폭이 다른 유닛 셋(20, 50, 10)을 번갈아 놓은 세계.
///
/// 커밋된 데이터의 유닛은 모두 폭이 20이라, 전선을 채울 때 "들어가지 않는 사단은
/// 건너뛰고 다음 사단을 본다"가 갈리는 판이 없다. 이 세계가 그 판을 만든다. 옛 Go 쪽의
/// `mixedGrid`와 같은 세계다.
pub fn mixed_grid() -> World {
    let mut world = grid(12, 8, 3, 20);
    world.scenario = String::from("grid-mixed-12x8");
    world.unit_types.push(UnitType {
        key: String::from("heavy"),
        name: String::from("Heavy"),
        max_strength: 8000,
        max_org: 900,
        attack: 90,
        defense: 150,
        speed: 3,
        org_recovery: 9,
        width: 50,
        reinforce_chance: 300,
        raise_cost: 12000 * PRODUCT,
        raise_pace: 100 * PRODUCT,
        naval: false,
    });
    world.unit_types.push(UnitType {
        key: String::from("light"),
        name: String::from("Light"),
        max_strength: 4000,
        max_org: 700,
        attack: 40,
        defense: 100,
        speed: 6,
        org_recovery: 12,
        width: 10,
        reinforce_chance: 500,
        raise_cost: 6000 * PRODUCT,
        raise_pace: 100 * PRODUCT,
        naval: false,
    });
    for (i, division) in world.initial_divisions.iter_mut().enumerate() {
        division.unit_type = UnitTypeId(u16::try_from(i % 3).expect("0, 1, 2"));
    }
    world
}

/// 생산 시설과 처음 재고를 없앤다. 병력이 채워지지 않으므로 전투의 피해만 볼 수 있다. 조직력은 재고가
/// 없어도 온전한 빠르기로 돌아오게 둔다.
pub fn without_products(world: &mut World) {
    world.initial_stock = 0;
    world.rules.economy.unsupplied_recovery = 1000;
    for province in &mut world.provinces {
        province.factory = 0;
    }
}

/// `sites`마다 아무것도 만들지 않는 생산 시설을 둔다. 사단을 다 잃어도 지지 않아(rules.md §10) 판이
/// 이어진다.
pub fn idle_factories(world: &mut World, sites: &[usize]) {
    world.rules.economy.factory_output.fill(0);
    for &at in sites {
        world.provinces[at].factory = 1;
    }
}

/// 아무 데도 이어지지 않은 칸을 진영에게 하나 준다. 맨 끝의 번호다. 생산 시설이 하나 있어, 다른 것을
/// 모두 잃어도 지지 않는다(rules.md §10).
pub fn add_island(world: &mut World, faction: usize) {
    let mut island = province(String::from("island"));
    island.factory = 1;
    world.provinces.push(island);
    world
        .initial_control
        .push(Some(FactionId::from_index(faction)));
}

/// 이웃한 두 프로빈스 사이에 철도를 놓는다.
pub fn add_rail(world: &mut World, a: usize, b: usize, level: u8) {
    for (from, to) in [(a, b), (b, a)] {
        let to = ProvinceId::from_index(to);
        let edges = &mut world.provinces[from].edges;
        let edge = edges.iter_mut().find(|e| e.to == to).expect("이웃이다");
        edge.rail = Some(level);
    }
}

/// 진영(칸 번호 `faction`)에 지휘관 없는 군을 하나 더하고 그 번호를 돌려준다.
pub fn add_army(world: &mut World, faction: usize, name: &str) -> ArmyId {
    world.armies.push(InitialArmy {
        key: format!("army{}", world.armies.len() + 1),
        faction: FactionId::from_index(faction),
        name: String::from(name),
        commander: None,
    });
    ArmyId::from_index(world.armies.len() - 1)
}

/// 보병 사단 하나를 놓는다. 사단 번호는 놓은 순서다.
pub fn add_division(world: &mut World, faction: usize, at: usize, army: Option<ArmyId>) {
    let n = world.initial_divisions.len() + 1;
    world.initial_divisions.push(InitialDivision {
        faction: FactionId::from_index(faction),
        unit_type: UnitTypeId(0),
        name: format!("D{n}"),
        location: ProvinceId::from_index(at),
        army,
    });
}

/// 시험용 지휘관 둘: 공격만 주는 `bold`와 방어만 주는 `steady`(키의 사전순이라 번호 1, 2).
pub fn sample_commanders() -> Vec<Commander> {
    let commander = |key: &str, stance, attack_bonus, defense_bonus| Commander {
        key: String::from(key),
        name: format!("Test Commander ({key})"),
        stance,
        attack_bonus,
        defense_bonus,
    };
    Vec::from([
        commander("bold", Stance::Aggressive, 60, 0),
        commander("steady", Stance::Cautious, 0, 50),
    ])
}

/// 성향만 정하고 수치는 주지 않는 군단장: 성향마다 군단 아홉에 하나씩 앉힐 수 있게 아홉이다. 싸움을 바꾸지 않고
/// 참모의 판단만 보려는 검사가 쓴다. 번호는 [`plain_commander`]가 안다.
pub fn plain_commanders() -> Vec<Commander> {
    let stances = [Stance::Cautious, Stance::Balanced, Stance::Aggressive];
    let nine = |stance| {
        (1..=9).map(move |n| Commander {
            key: format!("{stance:?}{n}"),
            name: format!("{stance:?} {n}"),
            stance,
            attack_bonus: 0,
            defense_bonus: 0,
        })
    };
    stances.into_iter().flat_map(nine).collect()
}

/// [`plain_commanders`] 가운데 성향이 `stance`인 `nth`번째(0부터) 사람의 번호.
pub fn plain_commander(stance: Stance, nth: usize) -> CommanderId {
    let kind = match stance {
        Stance::Cautious => 0,
        Stance::Balanced => 1,
        Stance::Aggressive => 2,
    };
    CommanderId::from_index(kind * 9 + nth % 9)
}

/// 테스트용으로 정해진 명령열을 만든다. 같은 시드면 같은 명령이 나온다.
#[derive(Debug, Clone)]
pub struct Script {
    state: u64,
    factions: u64,
    provinces: u64,
}

impl Script {
    /// 세계와 시드에서 스크립트를 만든다.
    pub fn new(world: &World, seed: u64) -> Self {
        Self {
            state: seed,
            factions: u64::try_from(world.factions.len()).expect("진영 수는 작다"),
            provinces: u64::try_from(world.provinces.len()).expect("프로빈스 수는 u64에 들어간다"),
        }
    }

    /// SplitMix64. 엔진의 난수와 같은 식이지만 상태를 이어 쓴다.
    fn next(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let z = self.state;
        let z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// 다음 틱의 명령. 사단마다 `rate`‰의 확률로 아무 프로빈스로나 보낸다([`order_to`]). 닿을 수 없는
    /// 곳이면 내지 않는다. 그 가운데 20분의 1은 일부러 다른 진영이 낸다(거부되어야 한다).
    pub fn commands(&mut self, world: &World, state: &State, rate: u64) -> Vec<Command> {
        let mut out = Vec::new();
        for division in &state.divisions {
            if self.next() % 1000 >= rate {
                continue;
            }
            let mut faction = division.faction;
            if self.next().is_multiple_of(20) {
                // 다음 진영(마지막 진영이면 첫 진영).
                let next = u64::from(faction.get()) % self.factions;
                faction = FactionId::from_index(usize::try_from(next).expect("진영 수는 작다"));
            }
            let destination = self.next() % self.provinces;
            let destination = ProvinceId(u32::try_from(destination).expect("프로빈스 번호는 u32"));
            let order = order_to(world, state, division.id, destination);
            out.extend(order.map(|order| Command { faction, order }));
        }
        out
    }

    /// 다음 틱의 보내기: 진영마다 열에 `rate`번꼴로 아무 칸에서나 무작위로 걸은 길로 보내고, 이따금 하나를
    /// 거둔다. 길의 칸이 누구의 것인지는 가리지 않는다.
    pub fn sends(&mut self, world: &World, state: &State, rate: u64) -> Vec<Command> {
        let mut out = Vec::new();
        for (faction, sends) in (0..world.factions.len())
            .map(FactionId::from_index)
            .zip(&state.sends)
        {
            if state.factions[faction.index()].defeat.is_some() || self.next() % 10 >= rate {
                continue;
            }
            for _ in 0..=self.next() % 4 {
                let start = self.next() % self.provinces;
                let start = u32::try_from(start).expect("프로빈스 번호는 u32");
                let mut path = Vec::from([ProvinceId(start)]);
                for _ in 0..=self.next() % 8 {
                    let here = path[path.len() - 1];
                    let edges = &world.province(here).edges;
                    let ways = u64::try_from(edges.len()).expect("이웃은 적다");
                    let to = usize::try_from(self.next() % ways.max(1)).expect("이웃은 적다");
                    let next = edges.get(to).map(|e| e.to);
                    path.extend(next.filter(|&p| world.passable(p) && !path.contains(&p)));
                }
                if path.len() > 1 && world.passable(path[0]) {
                    let most = u64::try_from(400 * PRODUCT).expect("양수다");
                    let amount = i64::try_from(self.next() % most + 1).expect("작다");
                    let order = Order::Send { path, amount };
                    out.push(Command { faction, order });
                }
            }
            if let Some(old) = sends.list.first().filter(|_| self.next().is_multiple_of(5)) {
                let order = Order::CancelSends {
                    sends: Vec::from([old.id]),
                };
                out.push(Command { faction, order });
            }
        }
        out
    }
}
