//! YAML 파일의 모양. serde가 파일을 이 구조체들로 읽는다(역직렬화, deserialize).
//!
//! 여기서는 모양만 본다: 모르는 필드, 겹치는 키, 정수 자리의 소수나 문자열은 serde가
//! 거부한다. 값이 범위 안인지, 참조하는 키가 있는지는 다음 단계(`rules`, `map`,
//! `scenario` 모듈)가 본다.
//!
//! - `#[serde(deny_unknown_fields)]`: 모르는 필드가 있으면 오류다. 오타를 잡는다.
//! - `#[serde(default)]`: 빠진 필드는 0, 빈 문자열, 빈 목록이다. 지금의 데이터 파일이
//!   그렇게 쓴다(예: 들어갈 수 없는 지형에는 `move_cost`가 없다).

use std::collections::BTreeMap;

use serde::Deserialize;

/// 적지 않은 키와 빈 문자열(`state: ""`)을 똑같이 "없음"으로 본다. 옛 Go 로더와 같다.
pub(crate) fn key_or_none(key: &Option<String>) -> Option<&str> {
    key.as_deref().filter(|k| !k.is_empty())
}

/// `rules.yaml`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct RulesFile {
    pub combat: CombatFile,
    pub supply: SupplyFile,
    pub vision: VisionFile,
    pub operations: OperationsFile,
    pub reinforce: ReinforceFile,
    pub terrain: Vec<TerrainFile>,
    pub equipment: Vec<EquipmentFile>,
}

/// `rules.yaml`의 `reinforce`(m2-plan.md §6.7).
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct ReinforceFile {
    pub manpower_rate: i64,
    pub equipment_rate: i64,
}

/// `rules.yaml`의 `equipment` 한 항목: 장비 종류.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct EquipmentFile {
    pub id: String,
    pub name: String,
    pub weight: i64,
}

/// `rules.yaml`의 `operations`(operations-plan.md §5.1).
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct OperationsFile {
    pub army_size: i64,
    pub order_delay: i64,
    pub planning_max: i64,
    pub planning_gain: i64,
    pub planning_decay: i64,
    pub modes: ModesFile,
}

/// `operations.modes`: 실행 방식마다의 문턱.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct ModesFile {
    pub careful: ModeFile,
    pub balanced: ModeFile,
    pub aggressive: ModeFile,
}

/// 실행 방식 하나의 문턱(‰).
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct ModeFile {
    pub min_org: i64,
    pub min_strength: i64,
}

/// `commanders.yaml`의 한 항목. 파일 전체는 이것의 목록이다.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct CommanderFile {
    pub id: String,
    pub name: String,
    pub attack_bonus: i64,
    pub defense_bonus: i64,
    pub planning_max_bonus: i64,
    pub planning_gain_bonus: i64,
    pub mode_shift: i64,
}

/// `rules.yaml`의 `combat`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct CombatFile {
    pub roll_min: i64,
    pub roll_max: i64,
    pub org_damage: i64,
    pub strength_damage: i64,
    pub max_reduction: i64,
    pub min_supply_effect: i64,
    pub extra_direction_width: i64,
    pub equipment_loss: i64,
}

/// `rules.yaml`의 `supply`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct SupplyFile {
    pub full_range: i64,
    pub max_range: i64,
    pub attrition: i64,
}

/// `rules.yaml`의 `vision`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct VisionFile {
    pub range: i32,
}

/// `rules.yaml`의 `terrain` 한 항목.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct TerrainFile {
    pub id: String,
    pub name: String,
    pub move_cost: i64,
    pub defense_bonus: i64,
    pub combat_width: i64,
    /// 적지 않으면 들어갈 수 있다.
    pub passable: Option<bool>,
}

/// `units.yaml`의 한 항목. 파일 전체는 이것의 목록이다.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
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
    /// 인력의 정원(명).
    pub manpower: i64,
    /// 장비 종류의 키 → 정원(개). 적지 않은 종류는 0이다. 같은 키를 두 번 적으면 serde-saphyr가
    /// 거부한다. 순회 순서가 정해진 `BTreeMap`을 쓴다(`HashMap`을 쓰지 않는 까닭은 keys.rs).
    pub equipment: BTreeMap<String, i64>,
}

/// `maps/<이름>.yaml`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct MapFile {
    pub provinces: Vec<ProvinceFile>,
    /// `[a, b, 거리(km)]`. 양방향 간선 하나.
    pub edges: Vec<(String, String, i64)>,
    pub states: Vec<StateFile>,
    /// `[a, b, small | large]`: a와 b의 경계를 따라 흐르는 강.
    pub rivers: Vec<(String, String, RiverFile)>,
    /// `[a, b, 등급]`: 간선 a-b를 따라 놓인 철도.
    pub railways: Vec<(String, String, i64)>,
}

/// 맵의 프로빈스 하나.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct ProvinceFile {
    pub id: String,
    pub name: String,
    pub terrain: String,
    /// `[x, y]`(km). 원소가 둘이 아니면 serde가 거부한다.
    ///
    /// 구조체의 `#[serde(default)]`는 빠진 필드를 기본값으로 채운다. 좌표는 빠지면 (0, 0)이
    /// 되어 버리므로 `Option`으로 읽고, 빠졌으면 `map` 모듈이 거부한다.
    pub pos: Option<[i32; 2]>,
    pub hub: bool,
    /// 속한 주. 없으면 바다, 호수, 또는 주가 없는 맵. 빈 문자열도 없음이다([`key_or_none`]).
    pub state: Option<String>,
    pub vp: i32,
}

/// 맵의 주(state) 하나.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct StateFile {
    pub id: String,
    pub name: String,
    pub capital: String,
    pub manpower: i64,
    pub factories: i32,
    pub infrastructure: i32,
}

/// 강의 크기. 파일에는 `small`과 `large` 둘만 올 수 있다.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum RiverFile {
    Small,
    Large,
}

/// `scenarios/<이름>.yaml`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct ScenarioFile {
    pub map: String,
    pub factions: Vec<FactionFile>,
    /// 군. 적힌 순서대로 군 번호 1, 2, …를 받는다. 없어도 된다.
    pub armies: Vec<ArmyFile>,
    pub divisions: Vec<DivisionFile>,
}

/// 시나리오의 군 하나.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct ArmyFile {
    pub id: String,
    pub faction: String,
    pub name: String,
    /// 처음에 앉은 지휘관의 키. 빈 문자열도 없음이다([`key_or_none`]).
    pub commander: Option<String>,
}

/// 시나리오의 진영 하나.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct FactionFile {
    pub id: String,
    pub name: String,
    /// 수도. 빈 문자열도 없음이다([`key_or_none`]).
    pub capital: Option<String>,
    /// 처음에 통제하는 프로빈스.
    pub provinces: Vec<String>,
    /// 처음에 통제하는 주. 그 주의 프로빈스를 모두 받는다.
    pub states: Vec<String>,
    /// 인력 풀(명). 적지 않으면 0이다.
    pub manpower: i64,
    /// 장비 종류의 키 → 비축(개). 적지 않은 종류는 0이다.
    pub stockpile: BTreeMap<String, i64>,
}

/// 시나리오가 처음에 놓는 사단 하나.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct DivisionFile {
    pub faction: String,
    #[serde(rename = "type")]
    pub unit_type: String,
    pub name: String,
    pub at: String,
    /// 속한 군의 키. 빈 문자열도 없음이다([`key_or_none`]).
    pub army: Option<String>,
}
