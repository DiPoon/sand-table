//! 참모가 아는 지도와 규칙.
//!
//! 엔진의 [`World`]를 그대로 받지 않는다. 거기에는 상대의 처음 사단과 군단처럼 플레이어에게 보내지
//! 않는 것이 들어 있다. 여기에 있는 것은 모두 접속할 때 받는 정적 데이터에 있다.

use alloc::vec::Vec;

use sim::{FactionId, Hash, ModeThreshold, ProvinceId, UnitTypeId, World};

/// 판이 도는 동안 바뀌지 않는 공개 정보 가운데 참모가 쓰는 것.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Map {
    /// 데이터의 해시. 저장해 둔 기억이 이 지도의 것인지 가린다.
    pub data_hash: Hash,
    /// 프로빈스. 번호가 곧 칸 번호다.
    pub provinces: Vec<Place>,
    /// 진영마다의 수도. 진영 번호 − 1이 칸 번호다.
    pub capitals: Vec<Option<ProvinceId>>,
    /// 유닛 타입. 번호가 곧 칸 번호다.
    pub unit_types: Vec<UnitType>,
    /// 규칙의 상수.
    pub rules: Rules,
}

/// 프로빈스 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// 들어갈 수 있는가.
    pub passable: bool,
    /// 이웃으로 가는 길. 이웃의 번호 순이다.
    pub roads: Vec<Road>,
}

/// 이웃으로 가는 길.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Road {
    /// 이웃.
    pub to: ProvinceId,
    /// 이웃으로 들어가는 비용(rules.md §1). 들어갈 수 없으면 `None`이다.
    pub cost: Option<i64>,
}

impl Road {
    /// 이웃으로 들어갈 수 있는가.
    pub(crate) fn passable(&self) -> bool {
        self.cost.is_some()
    }
}

/// 유닛 타입에서 출발 문턱을 재는 데 쓰는 것.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnitType {
    /// 최대 병력.
    pub max_strength: i32,
    /// 최대 조직력.
    pub max_org: i32,
}

/// 참모의 판단에 쓰는 규칙의 상수.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rules {
    /// 현재 작전 말고 예약할 수 있는 수.
    pub max_queued: u32,
    /// 적지로 나서는 데 필요한 최소 조직력(‰). 모든 사단에 공통인 서버의 규칙이다.
    pub min_advance_org: i64,
    /// 시야가 닿는 칸 수.
    pub vision_range: i32,
    /// 성향마다의 출발 문턱. 신중, 균형, 공격적의 순서다.
    pub modes: [ModeThreshold; 3],
}

impl Map {
    /// 엔진의 세계에서 공개된 것만 옮긴다.
    pub fn of(world: &World) -> Self {
        let place = |index| {
            let id = ProvinceId::from_index(index);
            let road = |edge: &sim::Edge| Road {
                to: edge.to,
                cost: world.cost_into(edge),
            };
            Place {
                passable: world.passable(id),
                roads: world.province(id).edges.iter().map(road).collect(),
            }
        };
        let operations = &world.rules.operations;
        Self {
            data_hash: world.data_hash(),
            provinces: (0..world.provinces.len()).map(place).collect(),
            capitals: world.factions.iter().map(|f| f.capital).collect(),
            unit_types: world
                .unit_types
                .iter()
                .map(|unit| UnitType {
                    max_strength: unit.max_strength,
                    max_org: unit.max_org,
                })
                .collect(),
            rules: Rules {
                max_queued: operations.max_queued,
                min_advance_org: world.rules.min_advance_org,
                vision_range: world.rules.vision_range,
                modes: operations.modes,
            },
        }
    }

    /// 이웃으로 가는 길.
    pub(crate) fn roads(&self, from: ProvinceId) -> &[Road] {
        &self.provinces[from.index()].roads
    }

    /// 이웃 `from`에서 `to`로 들어가는 비용. 이웃이 아니거나 들어갈 수 없으면 `None`이다.
    pub(crate) fn step_cost(&self, from: ProvinceId, to: ProvinceId) -> Option<i64> {
        self.roads(from).iter().find(|road| road.to == to)?.cost
    }

    /// 들어갈 수 있는 칸인가.
    pub(crate) fn passable(&self, p: ProvinceId) -> bool {
        self.provinces[p.index()].passable
    }

    /// 지도에 있는, 들어갈 수 있는 칸인가. 밖에서 온 번호에 쓴다.
    pub(crate) fn enterable(&self, p: ProvinceId) -> bool {
        self.provinces.get(p.index()).is_some_and(|p| p.passable)
    }

    pub(crate) fn unit_type(&self, id: UnitTypeId) -> UnitType {
        self.unit_types[id.index()]
    }

    pub(crate) fn capital(&self, faction: FactionId) -> Option<ProvinceId> {
        self.capitals[faction.index()]
    }
}
