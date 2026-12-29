//! 정적 데이터: 판이 만들어진 뒤로 바뀌지 않는 것(state.md §1, §3).
//!
//! 모든 수치는 정수다. 비율은 천분율(‰, 1000 = 100%), 거리는 km, 속도는 km/틱이다.
//! [`World`]는 보통 `data` 크레이트가 YAML 파일에서 읽어 만든다.

use alloc::string::String;
use alloc::vec::Vec;

use crate::id::{ArmyId, CommanderId, FactionId, ProvinceId, TerrainId, UnitTypeId};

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
    /// 걸어 들어갈 수 있는가. 호수와 바다는 그럴 수 없다.
    pub passable: bool,
    /// 바다인가. 걸어서는 못 가고 배로만 간다([`Lane`]). 호수는 바다가 아니다.
    pub sea: bool,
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
    /// 싸우지 않고 선 칸에 생산품이 있을 때 틱당 조직력 회복량.
    pub org_recovery: i64,
    /// 전투 폭에서 차지하는 너비.
    pub width: i64,
    /// 예비대에서 전선으로 합류할 틱당 확률(‰).
    pub reinforce_chance: i64,
    /// 사단 하나를 만드는 데 드는 생산품(1,000분의 1 단위).
    pub raise_cost: i64,
    /// 사단 하나가 틱마다 받을 수 있는 생산품(1,000분의 1 단위).
    pub raise_pace: i64,
    /// 군함인가. 바다 칸에만 있고, 군단에 들지 않는다(rules.md §11).
    pub naval: bool,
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
    /// 간선을 따라 처음에 놓인 철도의 레벨(1부터). 판이 시작되면 상태의 [`crate::Rail`]이 된다.
    pub rail: Option<u8>,
}

/// 바닷길: 바다 칸에서 이웃한 바다나 해안으로, 또는 해안에서 앞바다로 가는 이웃. 양쪽에 하나씩 있다.
///
/// 육지의 간선([`Edge`])과 따로 둔다. 전선, 이어진 땅, 철도처럼 걸어서 가는 것만 따지는 곳은 간선만 보므로,
/// 바다가 거기로 새어 들지 않는다. 어디가 바다를 아는지는 `lanes`를 찾으면 나온다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lane {
    /// 이웃 프로빈스.
    pub to: ProvinceId,
    /// 거리(km).
    pub distance: i64,
}

/// 이웃한 칸으로 가는 한 걸음.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Step {
    /// 비용(km × ‰).
    pub cost: i64,
    /// 배로 가는가. 두 끝 가운데 하나라도 바다면 그렇다.
    pub by_ship: bool,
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
    /// 처음 보급 허브의 레벨(1부터). 허브가 없으면 0이다.
    pub hub: u8,
    /// 처음 생산 시설의 레벨(1부터). 생산 시설이 없으면 0이다.
    pub factory: u8,
    /// 바다나 지도의 끝과 맞닿은 육지인가(attack-lines-plan.md §5.10). 호수와 맞닿은 것은
    /// 아니다. 공세선의 끝과 닫는 길이 쓴다.
    pub coast: bool,
    /// 이웃으로 가는 간선. 이웃의 번호 순으로 정렬되어 있다.
    pub edges: Vec<Edge>,
    /// 배로 가는 이웃. 이웃의 번호 순으로 정렬되어 있다. 바다에 닿지 않은 땅이면 비어 있다.
    pub lanes: Vec<Lane>,
}

/// 진영.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Faction {
    /// 데이터 파일의 키(`azure`).
    pub key: String,
    /// 표시용 이름.
    pub name: String,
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
    /// 공격 방향이 하나 늘 때마다 늘어나는 전투 폭(‰).
    pub extra_direction_width: i64,
    /// 적을 새로 공격하거나 적지에 새로 들어가는 데 필요한 최소 조직력, 최대 조직력
    /// 대비(‰). 어느 명령에나 같다.
    pub min_advance_org: i64,
    /// 시야가 닿는 칸 수. rules.md §7.
    pub vision_range: i32,
    /// 군단과 작전의 상수. rules.md §9, operations.md.
    pub operations: OperationRules,
    /// 생산품의 흐름의 상수. economy.md.
    pub economy: EconomyRules,
    /// 바다의 상수. rules.md §11.
    pub naval: NavalRules,
}

/// 바다의 상수(`rules.yaml`의 `naval`). 뜻과 근거는 rules.md §11에 있다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NavalRules {
    /// 사단이 배로 가는 빠르기(km/틱). 어느 사단이나 같다. 타고 내리는 걸음도 이 빠르기다.
    pub transport_speed: i64,
    /// 바닷길 한 구간이 틱당 나르는 양(1,000분의 1 단위). 나라마다 따로 센다.
    pub lane_capacity: i64,
    /// 온전한 군함 하나가 틱당 가라앉히는 보급(1,000분의 1 단위).
    pub raid: i64,
    /// 항구가 아닌 해안에서 바다로 물러날 때 잃는 병력(‰).
    pub rout_loss: i64,
}

/// 생산품의 흐름의 상수(`rules.yaml`의 `economy`). 뜻과 근거는 economy.md에 있다.
///
/// 레벨마다의 표는 레벨 1부터 적는다. 표의 길이가 그 시설의 최대 레벨이다. 생산품의 양은
/// 데이터 파일에서는 1 단위이고, 여기서는 상태와 같은 1,000분의 1 단위([`PRODUCT`])다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EconomyRules {
    /// 생산 시설의 레벨마다 틱당 생산량.
    pub factory_output: Vec<i64>,
    /// 허브의 레벨마다 최대 저장량.
    pub hub_storage: Vec<i64>,
    /// 허브가 없는 칸의 최대 저장량.
    pub cell_storage: i64,
    /// 철도의 레벨마다 그 구간이 틱당 나르는 양.
    pub rail_capacity: Vec<i64>,
    /// 철도가 없는 구간이 틱당 나르는 양.
    pub road_capacity: i64,
    /// 병력 1을 채우는 데 드는 생산품.
    pub repair_cost: i64,
    /// 조직력 1을 온전한 빠르기로 되찾는 데 드는 생산품.
    pub org_cost: i64,
    /// 선 칸에 생산품이 없을 때 조직력이 돌아오는 빠르기(‰).
    pub unsupplied_recovery: i64,
    /// 생산 시설을 짓는 값.
    pub factory_build: BuildRules,
    /// 허브를 짓는 값.
    pub hub_build: BuildRules,
    /// 철도를 놓는 값. 변 하나의 것이다.
    pub rail_build: BuildRules,
    /// 시설 한 레벨을 철거하는 데 걸리는 틱.
    pub demolish_ticks: i64,
    /// 한 진영이 함께 걸어 둘 수 있는 보내기의 수.
    pub max_sends: usize,
    /// 보내기 하나의 최대 양.
    pub max_send: i64,
    /// 보내기의 길의 최대 칸 수. 양 끝을 센다.
    pub max_route: usize,
}

/// 시설 한 종류를 짓는 값. `cost`의 길이가 지어서 올릴 수 있는 가장 높은 레벨이다. 지도가 처음부터
/// 놓은 시설은 그보다 높을 수 있다(economy.md §2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildRules {
    /// 레벨마다, 바로 앞 레벨에서 그 레벨로 올리는 데 드는 생산품. 레벨 1부터다.
    pub cost: Vec<i64>,
    /// 한 곳이 틱마다 받을 수 있는 생산품.
    pub pace: i64,
}

/// 생산품 1. 상태와 규칙은 생산품을 이것의 1,000분의 1 단위로 센다.
pub const PRODUCT: i64 = 1000;

impl EconomyRules {
    /// 허브의 레벨이 `hub`인 칸의 최대 저장량. 허브가 없으면(0) 보통 칸이다.
    pub fn storage(&self, hub: u8) -> i64 {
        match hub {
            0 => self.cell_storage,
            level => Self::at_level(&self.hub_storage, level),
        }
    }

    /// 철도의 레벨이 `rail`인 구간이 틱당 나르는 양. 철도가 없으면(0) 보통 길이다.
    pub fn capacity(&self, rail: u8) -> i64 {
        match rail {
            0 => self.road_capacity,
            level => Self::at_level(&self.rail_capacity, level),
        }
    }

    /// 레벨 `level`의 값. 시설이 없으면(0) 0이다.
    pub fn at_level(table: &[i64], level: u8) -> i64 {
        let Some(index) = usize::from(level).checked_sub(1) else {
            return 0;
        };
        table[index]
    }
}

/// 군단과 작전의 상수(`rules.yaml`의 `operations`). 모두 직접 정한 값이다.
///
/// `max_queued`와 `modes`는 엔진이 쓰지 않는다. 접속할 때 정적 데이터로 나가 참모가 쓴다
/// (operations.md §5, §6).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperationRules {
    /// 현재 명령을 제외한 후속 예약 한도.
    pub max_queued: u32,
    /// 군단장 한 사람이 온전히 지휘하는 사단 수. 넘으면 효과가 비율만큼 준다(rules.md §9).
    pub army_size: i64,
    /// 군단의 성향마다 새로 공격에 나서는 데 필요한 최소 조직력과 병력. 신중, 균형, 공격적의 순서다.
    pub modes: [ModeThreshold; 3],
}

/// 성향 하나의 문턱(‰). operations.md §6.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModeThreshold {
    /// 조직력 ÷ 최대 조직력의 최솟값(‰).
    pub min_org: i64,
    /// 병력 ÷ 최대 병력의 최솟값(‰).
    pub min_strength: i64,
}

/// 군단의 성향. 군단에 앉은 군단장의 것이고, 군단장이 없으면 균형이다(operations.md §6).
///
/// 엔진은 쓰지 않는다. 참모가 언제 사단을 내보내고 얼마나 남겨 둘지를 이것으로 정한다.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stance {
    /// 신중: 접경 한 칸에 한 사단을 남기고, 많이 회복한 뒤에 나선다.
    Cautious,
    /// 균형: 절반까지 내보낸다.
    #[default]
    Balanced,
    /// 공격적: 전부 내보낼 수 있고, 덜 회복해도 나선다.
    Aggressive,
}

/// 지휘관(`commanders.yaml`). 군단에 앉아 그 군단의 사단에 두 수치를 준다(rules.md §9). 성향은 엔진이 쓰지 않는다.
/// 접속할 때 정적 데이터로 나가 참모가 쓴다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commander {
    /// 데이터 파일의 키(`careful_1`).
    pub key: String,
    /// 표시용 이름.
    pub name: String,
    /// 이 사람이 앉은 군단의 성향.
    pub stance: Stance,
    /// 공격 전선에 선 사단의 공격력(‰).
    pub attack_bonus: i64,
    /// 방어 측으로 받는 피해의 감소(‰).
    pub defense_bonus: i64,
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

/// 생성기가 확정한 지도. 구형 지도에는 없으며, 시뮬레이션은 언제나 맵의 간선만 사용한다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapGeometry {
    /// 생성 간격(km).
    pub spacing: u32,
    /// 공유 꼭짓점 좌표(1/1024 km).
    pub vertices: Vec<[i32; 2]>,
    /// 프로빈스 번호 순의 다각형. 화면에서 시계 방향으로 꼭짓점 번호를 나열한다.
    pub polygons: Vec<Vec<u32>>,
}

impl MapGeometry {
    /// 꼭짓점 좌표에서 1km에 해당하는 단위 수.
    pub const SUBUNITS: i64 = 1024;
    /// 생성 간격을 이 수로 나눈 값이 공유 경계의 최소 길이다.
    pub const BORDER_SHARE: i128 = 40;
}

/// 판이 만들어진 뒤로 바뀌지 않는 모든 것(state.md §1의 정적 데이터).
///
/// 각 `Vec`은 번호로 찾는다. 프로빈스, 지형, 유닛 타입은 번호가 곧 칸 번호이고, 진영은
/// 번호가 1부터라 칸 번호는 번호 − 1이다([`FactionId::index`]).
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
    /// 프로빈스. 키의 사전순.
    pub provinces: Vec<Province>,
    /// 생성기가 확정한 경계와 꼭짓점.
    pub geometry: Option<MapGeometry>,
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
    /// 판을 시작할 때 허브의 재고(최대 저장량 대비 ‰).
    pub initial_stock: i64,
    /// 제한 시간(틱). 이 틱을 마치면 판이 끝나고 가진 생산 시설의 생산량을 견준다(rules.md §10).
    /// 없으면 시간으로는 끝나지 않는다.
    pub time_limit: Option<u64>,
    /// 가진 생산 시설의 레벨을 모두 더한 것이 시작할 때의 이만큼(‰)보다 적으면 그 진영은
    /// 항복한다(rules.md §10). 없으면 생산 시설을 빼앗긴 것만으로는 항복하지 않는다.
    pub surrender_below: Option<i64>,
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

    /// 바다 칸인가.
    pub fn is_sea(&self, id: ProvinceId) -> bool {
        self.terrain_of(id).sea
    }

    /// 허브를 놓으면 항구가 되는 땅인가(rules.md §11.1): 다른 바다로 나갈 수 있는 바다에 닿아 있다. 한 칸뿐인 막힌
    /// 바다에만 닿은 땅은 아니다. 거기서 만든 군함은 어디로도 가지 못한다.
    pub fn is_harbor(&self, id: ProvinceId) -> bool {
        self.passable(id) && (self.province(id).lanes.iter()).any(|lane| self.leads_out(lane.to))
    }

    /// 다른 바다로 나갈 수 있는 칸인가. 바다인데 아니면 한 칸뿐인 막힌 바다다.
    pub fn leads_out(&self, sea: ProvinceId) -> bool {
        let lanes = &self.province(sea).lanes;
        lanes.iter().any(|lane| self.is_sea(lane.to))
    }

    /// `from`에서 이웃 `to`로 가는 바닷길. 배로 갈 수 없는 이웃이면 `None`이다.
    pub fn lane(&self, from: ProvinceId, to: ProvinceId) -> Option<&Lane> {
        let lanes = &self.province(from).lanes;
        let at = lanes.binary_search_by_key(&to, |lane| lane.to).ok()?;
        Some(&lanes[at])
    }

    /// 바닷길을 따라 이웃으로 가는 비용. 육지처럼 거리에 들어가는 칸의 지형을 곱한다.
    pub fn lane_cost(&self, lane: &Lane) -> i64 {
        lane.distance * self.terrain_of(lane.to).move_cost
    }

    /// `from`에서 이웃 `to`로 가는 한 걸음: 걷거나, 배로 가거나. 어느 쪽으로도 갈 수 없으면 `None`이다.
    pub fn step(&self, from: ProvinceId, to: ProvinceId) -> Option<Step> {
        if let Some(cost) = self.edge_cost(from, to) {
            return Some(Step {
                cost,
                by_ship: false,
            });
        }
        let cost = self.lane_cost(self.lane(from, to)?);
        Some(Step {
            cost,
            by_ship: true,
        })
    }

    /// 이웃 프로빈스 `from`에서 `to`로 걸어서 가는 비용(rules.md §1):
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
