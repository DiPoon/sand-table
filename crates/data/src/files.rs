//! YAML 파일의 모양. serde가 파일을 이 구조체들로 읽는다(역직렬화, deserialize).
//!
//! 여기서는 모양만 본다: 모르는 필드, 겹치는 키, 정수 자리의 소수나 문자열은 serde가
//! 거부한다. 값이 범위 안인지, 참조하는 키가 있는지는 다음 단계(`rules`, `map`,
//! `scenario` 모듈)가 본다.
//!
//! - `#[serde(deny_unknown_fields)]`: 모르는 필드가 있으면 오류다. 오타를 잡는다.
//! - 빠진 필드도 오류다. 값이 빠진 것을 0으로 읽으면, 서버와 `data/`의 버전이 어긋났을 때 아무 말 없이 다른 규칙으로
//!   돈다(이슈 #253). 0이 맞는 값이면 0이라고 적는다.
//! - 적지 않아도 되는 필드에만 `#[serde(default)]`를 달거나 `Option`으로 읽고(serde는 빠진 `Option`을 `None`으로
//!   읽는다), 적지 않은 것이 무슨 뜻인지를 그 필드에 적는다. 구조체 전체에는 달지 않는다.

use serde::Deserialize;

use crate::Policy;

/// 적지 않은 키와 빈 문자열(`army: ""`)을 똑같이 "없음"으로 본다. 옛 Go 로더와 같다.
pub(crate) fn key_or_none(key: &Option<String>) -> Option<&str> {
    key.as_deref().filter(|k| !k.is_empty())
}

/// `rules.yaml`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RulesFile {
    pub combat: CombatFile,
    pub vision: VisionFile,
    pub operations: OperationsFile,
    pub economy: EconomyFile,
    pub naval: NavalFile,
    pub terrain: Vec<TerrainFile>,
}

/// `rules.yaml`의 `naval`(rules.md §11). 생산품의 양은 1 단위다.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NavalFile {
    pub transport_speed: i64,
    pub lane_capacity: i64,
    pub raid: i64,
    pub rout_loss: i64,
}

/// `rules.yaml`의 `economy`(economy.md §9). 생산품의 양은 1 단위다.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EconomyFile {
    /// 레벨마다의 값. 레벨 1부터.
    pub factory_output: Vec<i64>,
    pub hub_storage: Vec<i64>,
    /// 허브가 없는 칸의 것.
    pub cell_storage: i64,
    pub rail_capacity: Vec<i64>,
    /// 철도가 없는 구간의 것.
    pub road_capacity: i64,
    /// 병력 1,000을 채우는 데 드는 생산품.
    pub repair_cost: i64,
    /// 레벨마다 바로 앞 레벨에서 올리는 값과, 한 곳이 틱마다 받는 한도.
    pub factory_cost: Vec<i64>,
    pub factory_pace: i64,
    pub hub_cost: Vec<i64>,
    pub hub_pace: i64,
    pub rail_cost: Vec<i64>,
    pub rail_pace: i64,
    /// 한 레벨을 철거하는 틱.
    pub demolish_ticks: i64,
    /// 보내기의 한도: 함께 걸어 두는 수, 하나의 양, 길의 칸 수.
    pub max_sends: i64,
    pub max_send: i64,
    pub max_route: i64,
}

/// `rules.yaml`의 `operations`: 군단장의 지휘 규모(rules.md §9)와, 참모가 쓰는 예약 한도와 문턱
/// (operations.md §5, §6).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct OperationsFile {
    pub max_queued: i64,
    pub army_size: i64,
    pub modes: ModesFile,
}

/// `operations.modes`의 성향마다 다른 문턱.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ModesFile {
    pub careful: ModeFile,
    pub balanced: ModeFile,
    pub aggressive: ModeFile,
}

/// 성향 하나의 문턱(‰).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ModeFile {
    pub min_org: i64,
    pub min_strength: i64,
}

/// `commanders.yaml`의 한 항목. 파일 전체는 이것의 목록이다.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CommanderFile {
    pub id: String,
    pub name: String,
    /// `careful`, `balanced`, `aggressive` 가운데 하나. `operations.modes`의 이름과 같다.
    pub stance: String,
    pub attack_bonus: i64,
    pub defense_bonus: i64,
}

/// `rules.yaml`의 `combat`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CombatFile {
    pub roll_min: i64,
    pub roll_max: i64,
    pub org_damage: i64,
    pub strength_damage: i64,
    pub max_reduction: i64,
    pub extra_direction_width: i64,
    pub min_advance_org: i64,
}

/// `rules.yaml`의 `vision`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct VisionFile {
    pub range: i32,
}

/// `rules.yaml`의 `terrain` 한 항목.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TerrainFile {
    pub id: String,
    pub name: String,
    /// 들어갈 수 없는 지형(호수)에는 쓸 곳이 없어 셋 다 적지 않는다. 바다는 배가 건너므로 `move_cost`만 적는다. 걸어
    /// 들어가는 지형에서 빠지면 `rules` 모듈이 거부한다.
    pub move_cost: Option<i64>,
    pub defense_bonus: Option<i64>,
    pub combat_width: Option<i64>,
    /// 적지 않으면 들어갈 수 있다. 바다는 적지 않아도 걸어 들어갈 수 없다.
    pub passable: Option<bool>,
    /// 적지 않으면 바다가 아니다.
    #[serde(default)]
    pub sea: bool,
}

/// `units.yaml`의 한 항목. 파일 전체는 이것의 목록이다.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct UnitFile {
    pub id: String,
    pub name: String,
    pub max_strength: i32,
    pub max_org: i32,
    pub attack: i64,
    pub defense: i64,
    pub speed: i64,
    pub org_recovery: i64,
    pub width: i64,
    pub reinforce_chance: i64,
    pub raise_cost: i64,
    pub raise_pace: i64,
    /// 적지 않으면 땅에서 싸우는 사단이다.
    #[serde(default)]
    pub naval: bool,
}

/// `maps/<이름>.yaml`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MapFile {
    /// 손으로 쓴 지도에는 다각형이 없다.
    pub geometry: Option<GeometryFile>,
    pub provinces: Vec<ProvinceFile>,
    /// `[a, b, 거리(km)]`. 양방향 간선 하나.
    pub edges: Vec<(String, String, i64)>,
    /// `[a, b, small | large]`: a와 b의 경계를 따라 흐르는 강. 적지 않으면 없다.
    #[serde(default)]
    pub rivers: Vec<(String, String, RiverFile)>,
    /// `[a, b, 레벨]`: 간선 a-b를 따라 놓인 철도. 적지 않으면 없다.
    #[serde(default)]
    pub railways: Vec<(String, String, i64)>,
}

/// 생성기가 후처리한 다각형의 공유 꼭짓점.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct GeometryFile {
    pub spacing: u32,
    pub vertices: Vec<[i32; 2]>,
}

/// 맵의 프로빈스 하나.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProvinceFile {
    pub id: String,
    pub name: String,
    pub terrain: String,
    /// `[x, y]`(km). 원소가 둘이 아니면 serde가 거부한다.
    pub pos: [i32; 2],
    /// `geometry.vertices`의 번호. `geometry`가 없는 지도에는 적지 않는다.
    #[serde(default)]
    pub polygon: Vec<u32>,
    /// 보급 허브의 레벨. 적지 않으면 허브가 없다(0).
    #[serde(default)]
    pub hub: i64,
    /// 생산 시설의 레벨. 적지 않으면 생산 시설이 없다(0).
    #[serde(default)]
    pub factory: i64,
    /// 바다나 지도의 끝과 맞닿은 육지(attack-lines-plan.md §5.10). 적지 않으면 거짓이다.
    #[serde(default)]
    pub coast: bool,
}

/// 강의 크기. 파일에는 `small`과 `large` 둘만 올 수 있다.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum RiverFile {
    Small,
    Large,
}

/// `scenarios/<이름>.yaml`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ScenarioFile {
    pub map: String,
    pub factions: Vec<FactionFile>,
    /// 군. 적힌 순서대로 군 번호 1, 2, …를 받는다. 없어도 된다.
    #[serde(default)]
    pub armies: Vec<ArmyFile>,
    pub divisions: Vec<DivisionFile>,
    /// 판을 시작할 때 허브의 재고(최대 저장량 대비 ‰). 적지 않으면 빈 채로 시작한다(0).
    #[serde(default)]
    pub stock: i64,
    /// 제한 시간(틱). 적지 않으면 시간으로는 끝나지 않는다.
    pub time_limit: Option<i64>,
    /// 가진 생산 시설 레벨의 합이 시작할 때의 이만큼(‰)보다 적으면 항복한다(rules.md §10). 적지 않으면
    /// 그렇게 지는 일은 없다.
    pub surrender_below: Option<i64>,
}

/// 시나리오의 군 하나.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ArmyFile {
    pub id: String,
    pub faction: String,
    pub name: String,
    /// 처음에 앉은 지휘관의 키. 적지 않으면 없고, 빈 문자열도 없음이다([`key_or_none`]).
    pub commander: Option<String>,
}

/// 시나리오의 진영 하나.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FactionFile {
    pub id: String,
    pub name: String,
    /// 상대가 맡을 때의 방침. 적지 않으면 치는 나라다.
    #[serde(default)]
    pub policy: Policy,
    /// 처음에 통제하는 프로빈스.
    pub provinces: Vec<String>,
}

/// 시나리오가 처음에 놓는 사단 하나.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DivisionFile {
    pub faction: String,
    #[serde(rename = "type")]
    pub unit_type: String,
    pub name: String,
    pub at: String,
    /// 속한 군의 키. 적지 않으면 없고, 빈 문자열도 없음이다([`key_or_none`]).
    pub army: Option<String>,
}
