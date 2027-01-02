//! # data: 데이터 파일을 읽어 `World`를 만든다
//!
//! `data/` 아래의 YAML 파일(state.md §3)을 읽고 검증해 [`sim::World`]를 만든다.
//! 잘못된 데이터는 판을 시작하기 전에 여기서 막는다: 겹치는 키, 없는 참조, 겹치거나
//! 자기 자신으로 가는 간선, 범위 밖의 수치, 모르는 필드, 정수 자리의 소수.
//!
//! ## 읽는 순서
//!
//! 1. [`load`]와 [`load_rules`]: 바깥에서 부르는 두 함수(이 파일).
//! 2. `files`: YAML 파일의 모양. serde가 파일을 이 구조체들로 읽는다.
//! 3. `keys`: 문자열 키에 번호를 붙인다. 키의 사전순이라 파일 안의 순서와 무관하다.
//! 4. `rules` → `map` → `scenario`: 규칙과 유닛과 지휘관, 맵(프로빈스·간선·강·철도),
//!    시나리오(진영·처음 통제·군·사단·처음 재고)를 차례로 검증해 `World`에 채운다.
//! 5. [`LoadError`]: 실패의 종류.

use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde::de::DeserializeOwned;
use sim::World;

mod error;
mod files;
mod geometry;
mod keys;
mod map;
mod rules;
mod scenario;

pub use error::LoadError;
pub use geometry::validate_geometry;

/// 맵이 담을 수 있는 프로빈스의 수(2^24). 클라이언트가 간선을 `a × n + b`로 만든
/// 부동소수점 키로 찾는데, (2^24)²이 2^53보다 작아야 정확하다.
pub const MAX_PROVINCES: usize = 1 << 24;

/// 사람이 없는 나라를 상대가 맡을 때의 방침(docs/opponents.md). 시나리오가 나라마다 하나씩 적는다.
///
/// 판의 규칙이 아니라 [`World`]에 넣지 않는다. 그래서 방침을 고쳐도 데이터의 해시가 그대로이고, 하던 판을
/// 이어 갈 수 있다.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Policy {
    /// 국경을 지키고, 빼앗긴 제 땅을 되찾는 데만 나선다.
    Defend,
    /// 국경을 지키면서 한 번에 한 나라를 골라 친다. 시나리오에 적지 않은 나라도 이렇다.
    #[default]
    Attack,
    /// 자유: 위의 둘 가운데 무엇인지를 판마다 정한다. 정하는 일은 `opponent` 크레이트가 한다.
    Free,
}

/// `dir`의 `rules.yaml`, `units.yaml`, `commanders.yaml`과 시나리오 `scenario`, 그 시나리오의
/// 맵을 읽는다.
///
/// `dir`은 보통 레포의 `data/`이고, 시나리오는 `dir/scenarios/<scenario>.yaml`이다.
pub fn load(dir: &Path, scenario: &str) -> Result<World, LoadError> {
    load_with_policies(dir, scenario).map(|(world, _)| world)
}

/// [`load`]에 나라마다의 방침을 더한 것. 방침은 나라의 번호 순이다.
pub fn load_with_policies(dir: &Path, scenario: &str) -> Result<(World, Vec<Policy>), LoadError> {
    let (mut world, rule_keys) = rules::read(dir)?;
    let commander_keys = rules::read_commanders(dir, &mut world)?;
    world.scenario = scenario.to_string();
    let scenario_file: files::ScenarioFile =
        read_yaml(&dir.join("scenarios").join(format!("{scenario}.yaml")))?;
    let map_file: files::MapFile =
        read_yaml(&dir.join("maps").join(format!("{}.yaml", scenario_file.map)))?;

    let map_keys = map::build(&mut world, &rule_keys, map_file)?;
    let policies = scenario::build(
        &mut world,
        &rule_keys,
        &commander_keys,
        &map_keys,
        scenario_file,
    )?;
    Ok((world, policies))
}

/// 화면에서 고를 수 있는 지도(`menu.yaml`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Menu {
    /// 시나리오의 이름. 화면에 보이는 차례다.
    pub maps: Vec<String>,
    /// 튜토리얼이 여는 지도. `maps` 가운데 하나다.
    pub tutorial: String,
    /// 대전이 여는 지도. `maps` 가운데 하나다.
    pub versus: String,
}

/// `dir`의 `menu.yaml`을 읽는다. 적힌 시나리오가 있는지는 읽을 때([`load`]) 안다.
pub fn menu(dir: &Path) -> Result<Menu, LoadError> {
    let menu: Menu = read_yaml(&dir.join("menu.yaml"))?;
    for (what, map) in [("tutorial", &menu.tutorial), ("versus", &menu.versus)] {
        if !menu.maps.contains(map) {
            return Err(LoadError::Invalid(format!(
                "menu: {what} {map:?} is not among the maps"
            )));
        }
    }
    Ok(menu)
}

/// `rules.yaml`과 `units.yaml`만 읽는다: 규칙, 지형, 유닛 타입만 있고 맵이 없는 세계.
///
/// [`load`]도 이것으로 시작하므로, 맵 생성기가 이 함수로 규칙을 읽으면 서버가 거부하는
/// 규칙으로는 맵을 만들지 않는다.
pub fn load_rules(dir: &Path) -> Result<World, LoadError> {
    let (world, _keys) = rules::read(dir)?;
    Ok(world)
}

/// YAML 파일 하나를 읽어 `T`로 바꾼다.
///
/// `T: DeserializeOwned`는 "serde가 읽어 만들 수 있고, 읽은 문자열을 빌리지 않는 타입"
/// 이라는 뜻의 트레이트 경계(trait bound)다. 파일 내용은 이 함수가 끝나면 사라지므로
/// 빌리지 않는 타입이어야 한다.
fn read_yaml<T: DeserializeOwned>(path: &Path) -> Result<T, LoadError> {
    let text = fs::read_to_string(path).map_err(|reason| LoadError::Read {
        path: PathBuf::from(path),
        reason,
    })?;
    // serde-saphyr는 기본으로 문서 하나의 크기에 한도(노드 25만 개 등)를 둔다. 그 한도면
    // 프로빈스 1만 1천 개쯤의 맵에서 멈춘다. 로더는 내용으로 한도를 둔다(MAX_PROVINCES
    // 따위). 그래서 크기 한도는 끈다. 데이터 파일은 레포에 커밋한 것이고, 옛
    // Go 로더에도 크기 한도는 없었다. 별칭(alias)을 부풀리는 공격을 막는 한도는 그대로 둔다.
    // `Options`는 필드가 나중에 늘 수 있다고 표시된(`#[non_exhaustive]`) 구조체라
    // 기본값을 만든 뒤 필드 하나만 바꾼다.
    let mut options = serde_saphyr::Options::default();
    options.budget = None;
    serde_saphyr::from_str_with_options(&text, options).map_err(|reason| LoadError::Parse {
        path: PathBuf::from(path),
        reason: Box::new(reason),
    })
}
