//! 정적 데이터: 판이 만들어진 뒤로 바뀌지 않는 것(state.md §1, §3).
//!
//! 모든 수치는 정수다. 비율은 천분율(‰, 1000 = 100%), 거리는 km, 속도는 km/틱이다.
//! 인력과 장비의 수는 여기서는 낱개(명, 개)다. 상태에서는 포인트(낱개의 1/1000)로 센다([`POINTS`]).
//! [`World`]는 보통 `data` 크레이트가 YAML 파일에서 읽어 만든다.

use alloc::string::String;
use alloc::vec::Vec;

use crate::POINTS;
use crate::id::{ArmyId, CommanderId, FactionId, ProvinceId, RegionId, TerrainId, UnitTypeId};

/// 지형의 종류(rules.md §8).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Terrain {
    /// 데이터 파일의 키(`plains`).
    pub key: String,
    /// 표시용 이름.
    pub name: String,
    /// 이 지형으로 들어가는 이동 비용(‰). 평지가 1000이다.
    pub move_cost: i64,
    /// 이 지형에서 방어하는 쪽이 받는 피해 감소(‰).
    pub defense_bonus: i64,
    /// 이 지형을 공격할 때의 전투 폭(rules.md §2).
    pub combat_width: i64,
    /// 들어갈 수 있는가. 호수와 바다는 들어갈 수 없다.
    pub passable: bool,
}

/// 유닛 타입(state.md §3의 `units.yaml`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnitType {
    /// 데이터 파일의 키(`infantry`).
    pub key: String,
    /// 표시용 이름.
    pub name: String,
    /// 최대 병력.
    pub max_strength: i32,
    /// 최대 조직력.
    pub max_org: i32,
    /// 공격력.
    pub attack: i64,
    /// 받는 피해 감소(‰).
    pub defense: i64,
    /// 이동 속도(km/틱).
    pub speed: i64,
    /// 보급 100%일 때 틱당 조직력 회복량.
    pub org_recovery: i64,
    /// 전투 폭에서 차지하는 너비.
    pub width: i64,
    /// 예비대에서 전선으로 합류할 틱당 확률(‰).
    pub reinforce_chance: i64,
    /// 인력의 정원(명). 상태의 인력은 포인트라 `manpower × POINTS`와 견준다(m2-plan.md §6.1).
    pub manpower: i64,
    /// 장비 종류마다의 정원(개). 장비 종류 번호 순이고 길이는 장비 종류 수다. 쓰지 않는 장비는 0이다.
    pub equipment: Vec<i64>,
}

impl UnitType {
    /// 인력의 정원(포인트).
    pub fn manpower_points(&self) -> i64 {
        self.manpower * POINTS
    }

    /// 장비 종류 칸 `kind`의 정원(포인트).
    pub fn equipment_points(&self, kind: usize) -> i64 {
        self.equipment[kind] * POINTS
    }
}

/// 장비의 종류(`rules.yaml`의 `equipment`). 진영이 함께 쓰는 정적 데이터다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EquipmentKind {
    /// 데이터 파일의 키(`small_arms`).
    pub key: String,
    /// 표시용 이름.
    pub name: String,
    /// 병력을 셀 때의 가중치(m2-plan.md §6.3). 이 장비가 없으면 사단이 얼마나 약해지는가.
    pub weight: i64,
}

/// 두 프로빈스의 경계를 따라 흐르는 강.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum River {
    /// 작은 강.
    Small,
    /// 큰 강.
    Large,
}

/// 한 프로빈스에서 이웃 프로빈스로 가는 간선. 간선은 양쪽 프로빈스에 하나씩 있다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edge {
    /// 이웃 프로빈스.
    pub to: ProvinceId,
    /// 거리(km).
    pub distance: i64,
    /// 경계를 따라 흐르는 강. 시뮬레이션은 아직 쓰지 않는다.
    pub river: Option<River>,
    /// 간선을 따라 놓인 철도의 등급(1~10). 시뮬레이션은 아직 쓰지 않는다.
    pub rail: Option<u8>,
}

/// 프로빈스: 지도의 칸 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Province {
    /// 데이터 파일의 키(`p01`).
    pub key: String,
    /// 표시용 이름.
    pub name: String,
    /// 지형.
    pub terrain: TerrainId,
    /// 지도 위의 x 좌표(km).
    pub x: i32,
    /// 지도 위의 y 좌표(km).
    pub y: i32,
    /// 보급 허브인가(rules.md §5). 통제하는 진영의 보급원이 된다.
    pub hub: bool,
    /// 속한 주. 바다, 호수, 주가 없는 맵의 프로빈스는 `None`이다.
    pub region: Option<RegionId>,
    /// 승점.
    pub victory_points: i32,
    /// 이웃으로 가는 간선. 이웃의 번호 순으로 정렬되어 있다.
    pub edges: Vec<Edge>,
}

/// 주(state): 프로빈스 몇 개를 묶은 지역. 인구와 공업을 가진다.
///
/// 시뮬레이션은 아직 쓰지 않는다(state.md §3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Region {
    /// 데이터 파일의 키(`s19`).
    pub key: String,
    /// 표시용 이름.
    pub name: String,
    /// 주도. 이 주에 속한 프로빈스다.
    pub capital: ProvinceId,
    /// 이 주에 속한 프로빈스. 번호 순.
    pub provinces: Vec<ProvinceId>,
    /// 모집할 수 있는 인구.
    pub manpower: i64,
    /// 군수 공장 수.
    pub factories: i32,
    /// 기반 시설 수준.
    pub infrastructure: i32,
}

/// 진영.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Faction {
    /// 데이터 파일의 키(`azure`).
    pub key: String,
    /// 표시용 이름.
    pub name: String,
    /// 수도. 샘플 시나리오처럼 수도가 없는 진영은 `None`이다.
    pub capital: Option<ProvinceId>,
    /// 처음 인력 풀(명). 이 값은 바뀌지 않는다. 판 동안 증원으로 주는 것은 상태의
    /// [`crate::FactionState`]다(m2-plan.md §6.6).
    pub manpower: i64,
    /// 처음 장비 비축(개). 장비 종류 번호 순이고 길이는 장비 종류 수다. 판 동안의 값은 위와
    /// 같이 상태에 있다.
    pub stockpile: Vec<i64>,
}

/// 규칙의 상수(`rules.yaml`). 각 값의 뜻은 rules.md의 해당 절에 있다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rules {
    /// 전투 굴림의 최솟값(‰). rules.md §2.
    pub roll_min: i64,
    /// 전투 굴림의 최댓값(‰).
    pub roll_max: i64,
    /// 피해 가운데 조직력으로 가는 몫(‰).
    pub org_damage: i64,
    /// 피해 가운데 병력으로 가는 몫(‰).
    pub strength_damage: i64,
    /// 피해 감소의 상한(‰).
    pub max_reduction: i64,
    /// 보급 0일 때의 전투력(‰).
    pub min_supply_effect: i64,
    /// 공격 방향이 하나 늘 때마다 늘어나는 전투 폭(‰).
    pub extra_direction_width: i64,
    /// 보급이 100%인 거리(평지 기준 km). rules.md §5.
    pub supply_full_range: i64,
    /// 보급이 0이 되는 거리(평지 기준 km).
    pub supply_max_range: i64,
    /// 보급 0일 때 틱마다 잃는 병력.
    pub attrition: i64,
    /// 병력 피해 가운데 장비가 잃는 몫(‰). 인력은 1000‰을 잃는다(m2-plan.md §6.4).
    pub equipment_loss: i64,
    /// 보급 100%일 때 하루에 채우는 인력, 정원 대비(‰/일). m2-plan.md §6.7.
    pub manpower_rate: i64,
    /// 보급 100%일 때 하루에 채우는 장비, 정원 대비(‰/일).
    pub equipment_rate: i64,
    /// 시야가 닿는 칸 수. rules.md §7.
    pub vision_range: i32,
    /// 작전 계층의 상수. operations-plan.md §5.1.
    pub operations: OperationRules,
}

/// 작전 계층의 상수(`rules.yaml`의 `operations`). 모두 직접 정한 값이다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperationRules {
    /// 군 하나가 온전히 지휘하는 사단 수. 넘으면 지휘관의 효과가 비율만큼 준다(§5.7).
    pub army_size: i64,
    /// 선이나 실행을 바꾼 뒤 군이 따르기 시작할 때까지의 틱(§5.8).
    pub order_delay: u64,
    /// 계획 보너스의 상한(‰). §5.6.
    pub planning_max: i64,
    /// 계획 보너스가 하루에 쌓이는 양(‰/일).
    pub planning_gain: i64,
    /// 계획 보너스가 하루에 주는 양(‰/일).
    pub planning_decay: i64,
    /// 실행 방식마다 새로 출발하는 데 필요한 최소 조직력과 병력. 신중, 균형, 공격적의 순서다.
    pub modes: [ModeThreshold; 3],
}

/// 실행 방식 하나의 문턱(‰). operations-plan.md §5.5.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModeThreshold {
    /// 조직력 ÷ 최대 조직력의 최솟값(‰).
    pub min_org: i64,
    /// 병력 ÷ 최대 병력의 최솟값(‰).
    pub min_strength: i64,
}

/// 지휘관(`commanders.yaml`). 군에 앉아 그 군의 사단에 다섯 수치를 준다(operations-plan.md §5.7).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commander {
    /// 데이터 파일의 키(`bold`).
    pub key: String,
    /// 표시용 이름.
    pub name: String,
    /// 공격 전선에 선 사단의 공격력(‰).
    pub attack_bonus: i64,
    /// 방어 측으로 받는 피해의 감소(‰).
    pub defense_bonus: i64,
    /// 계획 보너스의 상한에 더하는 값(‰).
    pub planning_max_bonus: i64,
    /// 계획 보너스가 쌓이는 속도에 더하는 비율(‰).
    pub planning_gain_bonus: i64,
    /// 실행 방식의 문턱을 옮기는 값(‰). 음수면 더 일찍 출발한다.
    pub mode_shift: i64,
}

/// 시나리오가 정하는 군. 이 순서대로 군 번호 1, 2, …를 받는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InitialArmy {
    /// 데이터 파일의 키(`a1`).
    pub key: String,
    /// 진영.
    pub faction: FactionId,
    /// 표시용 이름.
    pub name: String,
    /// 처음에 앉은 지휘관. 없을 수 있다.
    pub commander: Option<CommanderId>,
}

/// 시나리오가 처음에 놓는 사단.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InitialDivision {
    /// 진영.
    pub faction: FactionId,
    /// 유닛 타입.
    pub unit_type: UnitTypeId,
    /// 표시용 이름.
    pub name: String,
    /// 처음 위치.
    pub location: ProvinceId,
    /// 속한 군. 군에 들지 않은 사단은 `None`이다.
    pub army: Option<ArmyId>,
}

/// 판이 만들어진 뒤로 바뀌지 않는 모든 것(state.md §1의 정적 데이터).
///
/// 각 `Vec`은 번호로 찾는다. 프로빈스, 지형, 유닛 타입은 번호가 곧 칸 번호이고, 주와
/// 진영은 번호가 1부터라 칸 번호는 번호 − 1이다([`FactionId::index`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct World {
    /// 시나리오의 이름(`sample`).
    pub scenario: String,
    /// 규칙의 상수.
    pub rules: Rules,
    /// 지형. 키의 사전순.
    pub terrains: Vec<Terrain>,
    /// 유닛 타입. 키의 사전순.
    pub unit_types: Vec<UnitType>,
    /// 장비 종류. 키의 사전순이고, 칸 번호가 장비 종류의 번호다.
    pub equipment: Vec<EquipmentKind>,
    /// 프로빈스. 키의 사전순.
    pub provinces: Vec<Province>,
    /// 주. 키의 사전순. 주가 없는 맵이면 비어 있다.
    pub regions: Vec<Region>,
    /// 진영. 키의 사전순.
    pub factions: Vec<Faction>,
    /// 프로빈스마다 처음의 통제 진영. `provinces`와 길이가 같다.
    pub initial_control: Vec<Option<FactionId>>,
    /// 처음에 놓는 사단. 이 순서대로 사단 번호 1, 2, …를 받는다.
    pub initial_divisions: Vec<InitialDivision>,
    /// 지휘관. 키의 사전순이고, 번호는 칸 번호 + 1이다([`CommanderId`]).
    pub commanders: Vec<Commander>,
    /// 시나리오의 군. 적힌 순서이고, 번호는 칸 번호 + 1이다([`ArmyId`]).
    pub armies: Vec<InitialArmy>,
}

impl World {
    /// 프로빈스.
    pub fn province(&self, id: ProvinceId) -> &Province {
        &self.provinces[id.index()]
    }

    /// 프로빈스의 지형.
    pub fn terrain_of(&self, id: ProvinceId) -> &Terrain {
        &self.terrains[self.province(id).terrain.index()]
    }

    /// 유닛 타입.
    pub fn unit_type(&self, id: UnitTypeId) -> &UnitType {
        &self.unit_types[id.index()]
    }

    /// 프로빈스에 들어갈 수 있는가.
    pub fn passable(&self, id: ProvinceId) -> bool {
        self.terrain_of(id).passable
    }

    /// 이웃 프로빈스 `from`에서 `to`로 가는 비용(rules.md §1):
    /// `거리(km) × to의 지형의 이동 비용(‰)`.
    ///
    /// 이웃이 아니거나 `to`에 들어갈 수 없으면 `None`이다.
    pub fn edge_cost(&self, from: ProvinceId, to: ProvinceId) -> Option<i64> {
        self.cost_into(self.edge(from, to)?)
    }

    /// `from`에서 이웃 `to`로 가는 간선. 이웃이 아니면 `None`이다.
    pub fn edge(&self, from: ProvinceId, to: ProvinceId) -> Option<&Edge> {
        self.province(from).edges.iter().find(|e| e.to == to)
    }

    /// 지휘관.
    pub fn commander(&self, id: CommanderId) -> &Commander {
        &self.commanders[id.index()]
    }

    /// 간선을 따라 이웃으로 들어가는 비용. 이웃에 들어갈 수 없으면 `None`이다.
    pub fn cost_into(&self, edge: &Edge) -> Option<i64> {
        let terrain = self.terrain_of(edge.to);
        terrain.passable.then(|| edge.distance * terrain.move_cost)
    }
}
