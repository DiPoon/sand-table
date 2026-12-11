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
    /// 이웃한 프로빈스 중심 사이의 간격(km). `None`이면 40km, 규칙의 보급 거리가 그보다
    /// 적게 허락하면 그만큼이다([`Rules::max_spacing`]).
    pub spacing: Option<u32>,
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
        }
    }
}

/// 간격을 정하지 않았을 때의 간격(km). 규칙이 더 적게 허락하면 그만큼이다.
pub const DEFAULT_SPACING: u32 = 40;
/// 가장 좁은 간격(km).
pub const MIN_SPACING: u32 = 5;
/// 규칙과 무관하게 가장 넓은 간격(km). 로더가 간선을 100,000km까지 받는다.
const SPACING_CAP: u32 = 1_000;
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
    /// 보급이 0이 되는 거리(평지로 친 km).
    pub supply_max_range: i64,
    /// 유닛 타입의 키 → 그 종류의 정원. 진영의 인력 풀과 장비 비축을 군의 정원에서 셀 때
    /// 쓴다(`divisions.rs`).
    pub unit_types: BTreeMap<String, Complement>,
}

/// 유닛 타입 하나의 정원(`units.yaml`의 `manpower`와 `equipment`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Complement {
    /// 인력(명).
    pub manpower: i64,
    /// 장비 종류의 키 → 수(개). 규칙의 장비 종류가 모두 들고, 쓰지 않는 종류는 0이다.
    pub equipment: BTreeMap<String, i64>,
}

/// 생성기가 육지에 주는 지형의 키.
pub(crate) const LAND_TERRAINS: [&str; 6] =
    ["plains", "forest", "hills", "mountain", "marsh", "urban"];
/// 생성기가 물에 주는 지형의 키.
pub(crate) const WATER_TERRAINS: [&str; 2] = ["sea", "lake"];
/// 처음 사단의 유닛 타입 키.
pub(crate) const UNITS_USED: [&str; 3] = ["infantry", "breakthrough", "armor"];

/// 보급 허브 하나가 맡는 거리: 보급 거리의 5/6. 어느 육지도 가장 가까운 허브에서 이보다
/// 멀지 않게 허브를 놓는다(`supply.rs`).
pub(crate) const HUB_SHARE: (i64, i64) = (5, 6);
/// 허브 하나가 닿아야 할 간격의 수. 간격이 이보다 넓으면 프로빈스마다 허브가 필요해진다.
/// 재 보니 허브가 육지 아홉에 하나꼴로 남는다.
const HUB_SPAN: i64 = 5;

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
            supply_max_range: world.rules.supply_max_range,
            unit_types: world
                .unit_types
                .iter()
                .map(|u| {
                    // 장비는 장비 종류 번호 순의 목록이다. 번호는 키의 사전순이라 키와 짝짓는다.
                    let equipment = world
                        .equipment
                        .iter()
                        .zip(&u.equipment)
                        .map(|(kind, &n)| (kind.key.clone(), n))
                        .collect();
                    let complement = Complement {
                        manpower: u.manpower,
                        equipment,
                    };
                    (u.key.clone(), complement)
                })
                .collect(),
        }
    }

    /// 생성기가 쓰는 지형과 유닛 타입이 규칙에 있는가.
    pub fn check(&self) -> Result<(), GenerateError> {
        if self.supply_max_range <= 0 {
            return Err(GenerateError::NoSupplyRange);
        }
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
            if !self.unit_types.contains_key(key) {
                return Err(GenerateError::MissingUnitType(key));
            }
        }
        Ok(())
    }

    /// 이 규칙에서 받는 가장 넓은 간격(km). 그보다 넓으면 보급 거리가 프로빈스 몇 개에
    /// 못 미쳐, 거의 모든 프로빈스에 허브가, 모든 간선에 철도가 필요해진다.
    pub fn max_spacing(&self) -> u32 {
        let reach = self.supply_max_range * HUB_SHARE.0 / HUB_SHARE.1 / HUB_SPAN;
        u32::try_from(reach.clamp(0, i64::from(SPACING_CAP))).expect("0..=1000은 u32에 들어간다")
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
    let top = rules.max_spacing();
    if top < MIN_SPACING {
        return Err(GenerateError::SupplyRangeTooShort {
            max_range: rules.supply_max_range,
            top,
        });
    }
    let spacing = options.spacing.unwrap_or(DEFAULT_SPACING.min(top));
    let in_range = (MIN_LAND..=MAX_LAND).contains(&options.land)
        && (MIN_FACTIONS..=MAX_FACTIONS).contains(&options.factions)
        && (MIN_SPACING..=top).contains(&spacing);
    if !in_range {
        return Err(GenerateError::OutOfRange { top });
    }
    if !valid_name(&options.name) {
        return Err(GenerateError::BadName(options.name.clone()));
    }
    Ok(spacing)
}

/// 파일 이름으로 쓸 수 있는가: 영어 소문자나 숫자로 시작하고, 그 뒤는 소문자, 숫자, `-`, `_`.
fn valid_name(name: &str) -> bool {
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
