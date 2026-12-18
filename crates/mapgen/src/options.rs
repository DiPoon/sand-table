//! 생성기의 옵션과, 생성기가 `data/`의 규칙에서 가져오는 수치. 옵션과 한도의 검사.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use sim::World;

use crate::GenerateError;

/// 맵 하나를 만드는 옵션. 같은 옵션(과 같은 규칙)이면 늘 같은 맵이 나온다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    /// 시드. 같은 시드면 같은 맵이다.
    pub seed: u64,
    /// 파일 이름: `data/maps/<이름>.yaml`과 `data/scenarios/<이름>.yaml`. 영어 소문자, 숫자,
    /// `-`, `_`만 쓴다.
    pub name: String,
    /// 육지 프로빈스의 수(대략. 섬은 바다로 바뀐다).
    pub land: u32,
    /// 진영의 수(2~8).
    pub factions: u32,
    /// 이웃한 프로빈스 중심 사이의 간격(km). `None`이면 [`DEFAULT_SPACING`]이다.
    pub spacing: Option<u32>,
    /// 두 진영의 조건이 똑같은 점대칭 지도를 만든다(`symmetry.rs`). 대전용이다.
    pub symmetric: bool,
}

impl Default for Options {
    /// 기본 맵의 옵션: 시드 1, 이름 `generated`, 육지 800, 진영 2, 기본 간격.
    fn default() -> Self {
        Options {
            seed: 1,
            name: "generated".to_string(),
            land: 800,
            factions: 2,
            spacing: None,
            symmetric: false,
        }
    }
}

/// 간격을 정하지 않았을 때의 간격(km).
pub const DEFAULT_SPACING: u32 = 40;
/// 가장 좁은 간격(km).
pub const MIN_SPACING: u32 = 5;
/// 가장 넓은 간격(km). 이보다 넓으면 사단이 한 칸을 걷는 데 하루가 넘게 걸린다.
pub const MAX_SPACING: u32 = 40;
/// 가장 적은 육지 프로빈스 수.
pub const MIN_LAND: u32 = 50;
/// 가장 많은 육지 프로빈스 수. 주의 씨앗과 보급 허브를 하나 놓을 때마다 맵을 한 번씩 훑어서,
/// 이 부분의 시간은 육지의 제곱에 비례한다. 20,000에서 0.5초쯤이다(기본 800의 25배에 시간은
/// 50배쯤). 서버는 이보다 훨씬 큰 맵도 읽는다(`tests/limits.rs`).
pub const MAX_LAND: u32 = 20_000;
/// 진영 수의 범위.
pub const MIN_FACTIONS: u32 = 2;
/// 진영 수의 범위.
pub const MAX_FACTIONS: u32 = 8;

/// 생성기가 `data/rules.yaml`과 `data/units.yaml`에서 가져오는 것. 파일에서 읽으므로(옮겨
/// 적지 않으므로) 맵이 데이터를 따른다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rules {
    /// 지나갈 수 있는 지형마다 이동 비용(‰, 평지가 1,000).
    pub move_cost: BTreeMap<String, i64>,
    /// 지나갈 수 없는 지형의 키.
    pub impassable: BTreeSet<String>,
    /// 유닛 타입의 키.
    pub unit_types: BTreeSet<String>,
    /// 시설마다 가장 높은 레벨.
    pub levels: Levels,
}

/// 규칙의 표에 있는 가장 높은 레벨. 생성기가 놓는 시설은 이 안에 있어야 서버가 읽는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Levels {
    /// 생산 시설.
    pub factory: usize,
    /// 허브.
    pub hub: usize,
    /// 철도.
    pub rail: usize,
}

/// 생성기가 육지에 주는 지형의 키.
pub(crate) const LAND_TERRAINS: [&str; 6] =
    ["plains", "forest", "hills", "mountain", "marsh", "urban"];
/// 생성기가 물에 주는 지형의 키.
pub(crate) const WATER_TERRAINS: [&str; 2] = ["sea", "lake"];
/// 처음 사단의 유닛 타입 키.
pub(crate) const UNITS_USED: [&str; 3] = ["infantry", "breakthrough", "armor"];

/// 어느 육지도 가장 가까운 허브에서 평지로 친 거리로 간격의 이만큼보다 멀지 않게 허브를 놓는다
/// (`supply.rs`). 이웃한 프로빈스는 간격보다 가깝지 않으므로 칸 수로도 이보다 멀지 않고, 홉마다의
/// 효율(economy.md §9)이 5홉까지 있어 처음에는 모든 육지에 보급이 닿는다. 재 보니 허브가 육지
/// 아홉에 하나꼴로 남는다.
pub(crate) const HUB_SPAN: u64 = 5;

impl Rules {
    /// `dir`의 `rules.yaml`, `units.yaml`을 서버의 로더로 읽는다. 그래서 서버가 거부하는
    /// 규칙으로는 맵을 만들지 않고, 서버가 받는 규칙에서는 서버와 같은 수치를 읽는다.
    pub fn read(dir: &Path) -> Result<Rules, GenerateError> {
        let world = data::load_rules(dir)?;
        let rules = Rules::from_world(&world);
        rules.check()?;
        Ok(rules)
    }

    /// 규칙만 담은 세계에서 생성기가 쓰는 것을 꺼낸다.
    pub fn from_world(world: &World) -> Rules {
        let mut move_cost = BTreeMap::new();
        let mut impassable = BTreeSet::new();
        for terrain in &world.terrains {
            if terrain.passable {
                move_cost.insert(terrain.key.clone(), terrain.move_cost);
            } else {
                impassable.insert(terrain.key.clone());
            }
        }
        Rules {
            move_cost,
            impassable,
            unit_types: world.unit_types.iter().map(|u| u.key.clone()).collect(),
            levels: Levels {
                factory: world.rules.economy.factory_output.len(),
                hub: world.rules.economy.hub_storage.len(),
                rail: world.rules.economy.rail_capacity.len(),
            },
        }
    }

    /// 생성기가 쓰는 지형, 유닛 타입, 시설의 레벨이 규칙에 있는가.
    pub fn check(&self) -> Result<(), GenerateError> {
        for key in LAND_TERRAINS {
            if self.move_cost.get(key).is_none_or(|&cost| cost <= 0) {
                return Err(GenerateError::MissingLandTerrain(key));
            }
        }
        for key in WATER_TERRAINS {
            if !self.impassable.contains(key) {
                return Err(GenerateError::MissingWaterTerrain(key));
            }
        }
        for key in UNITS_USED {
            if !self.unit_types.contains(key) {
                return Err(GenerateError::MissingUnitType(key));
            }
        }
        let most = crate::economy::MAX_FACTORY;
        if self.levels.factory < usize::try_from(most).expect("작은 수") {
            return Err(GenerateError::MissingLevel("factory_output", most));
        }
        let most = crate::supply::MAX_HUB;
        if self.levels.hub < usize::try_from(most).expect("작은 수") {
            return Err(GenerateError::MissingLevel("hub_storage", most));
        }
        let most = crate::supply::MAX_RAIL;
        if self.levels.rail < usize::try_from(most).expect("작은 수") {
            return Err(GenerateError::MissingLevel("rail_capacity", most));
        }
        Ok(())
    }

    /// 지형 `key`의 이동 비용(‰). 생성기가 쓰는 육지 지형에는 늘 있다([`Rules::check`]).
    pub(crate) fn cost_of(&self, key: &str) -> i64 {
        self.move_cost
            .get(key)
            .copied()
            .expect("육지 지형의 이동 비용은 check가 확인했다")
    }
}

/// 옵션을 검사하고, 간격을 정하지 않았으면 채운 간격을 돌려준다.
pub(crate) fn resolve_spacing(options: &Options, rules: &Rules) -> Result<u32, GenerateError> {
    rules.check()?;
    let spacing = options.spacing.unwrap_or(DEFAULT_SPACING);
    let in_range = (MIN_LAND..=MAX_LAND).contains(&options.land)
        && (MIN_FACTIONS..=MAX_FACTIONS).contains(&options.factions)
        && (MIN_SPACING..=MAX_SPACING).contains(&spacing);
    if !in_range {
        return Err(GenerateError::OutOfRange);
    }
    if options.symmetric && options.factions != 2 {
        return Err(GenerateError::SymmetricFactions);
    }
    if !valid_name(&options.name) {
        return Err(GenerateError::BadName(options.name.clone()));
    }
    Ok(spacing)
}

/// [`valid_name`]을 지키지 않은 이름에 덧붙이는 말.
pub(crate) const NAME_RULE: &str = "use lower case letters, digits, - and _";

/// 파일 이름이나 나라의 ID로 쓸 수 있는가: 영어 소문자나 숫자로 시작하고, 그 뒤는 소문자, 숫자, `-`, `_`.
pub(crate) fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit();
    chars.next().is_some_and(plain) && chars.all(|c| plain(c) || c == '-' || c == '_')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        for good in ["generated", "a", "map-2", "x_y", "0"] {
            assert!(valid_name(good), "{good}");
        }
        for bad in ["", "Sample", "../x", "a/b", "-a", "_a", "a.b", "가"] {
            assert!(!valid_name(bad), "{bad}");
        }
    }
}
