//! 참모가 아는 지도와 규칙.
//!
//! 엔진의 [`World`]를 그대로 받지 않는다. 거기에는 상대의 처음 사단과 군단처럼 플레이어에게 보내지
//! 않는 것이 들어 있다. 여기에 있는 것은 모두 접속할 때 받는 정적 데이터에 있다.

use alloc::vec;
use alloc::vec::Vec;

use sim::{CommanderId, Hash, ModeThreshold, ProvinceId, Stance, UnitTypeId, World};

/// 판이 도는 동안 바뀌지 않는 공개 정보 가운데 참모가 쓰는 것.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Map {
    /// 데이터의 해시. 저장해 둔 기억이 이 지도의 것인지 가린다.
    pub data_hash: Hash,
    /// 프로빈스. 번호가 곧 칸 번호다.
    pub provinces: Vec<Place>,
    /// 칸마다 걸어서 이어진 땅덩어리의 번호. 주인을 가리지 않는다.
    pub landmass: Vec<usize>,
    /// 칸마다 배로 이어진 바다의 번호. 주인을 가리지 않는다. 바다가 아닌 칸의 것은 뜻이 없다.
    pub waters: Vec<usize>,
    /// 진영의 수.
    pub factions: usize,
    /// 유닛 타입. 번호가 곧 칸 번호다.
    pub unit_types: Vec<UnitType>,
    /// 규칙의 상수.
    pub rules: Rules,
    /// 경제의 상수. 자동 생산 목록과 자동 보급이 쓴다.
    pub economy: Economy,
}

/// 경제의 상수. 레벨마다의 값은 레벨 1부터 적고, 생산품은 1,000분의 1 단위다. 건설비의 길이가 지을 수 있는
/// 가장 높은 레벨이다(economy.md §9).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Economy {
    /// 생산 시설이 틱마다 만드는 양.
    pub factory_output: Vec<i64>,
    /// 허브가 있는 칸의 최대 저장량.
    pub hub_storage: Vec<i64>,
    /// 허브가 없는 칸의 최대 저장량.
    pub cell_storage: i64,
    /// 철도가 놓인 구간이 틱마다 나르는 양.
    pub rail_capacity: Vec<i64>,
    /// 철도가 없는 구간이 틱마다 나르는 양.
    pub road_capacity: i64,
    /// 병력 1을 채우는 값.
    pub repair_cost: i64,
    /// 조직력 1을 온전한 빠르기로 되찾는 값.
    pub org_cost: i64,
    /// 함께 걸어 둘 수 있는 보내기의 수.
    pub max_sends: usize,
    /// 보내기 하나의 최대 양.
    pub max_send: i64,
    /// 보내기의 길의 최대 칸 수. 양 끝을 센다.
    pub max_route: usize,
    /// 생산 시설을 바로 앞 레벨에서 올리는 값.
    pub factory_cost: Vec<i64>,
    /// 생산 시설 한 곳이 틱마다 받을 수 있는 양. 0보다 크다.
    pub factory_pace: i64,
    /// 허브를 올리는 값.
    pub hub_cost: Vec<i64>,
    /// 허브 한 곳이 틱마다 받을 수 있는 양. 0보다 크다.
    pub hub_pace: i64,
    /// 철도 한 변을 올리는 값.
    pub rail_cost: Vec<i64>,
    /// 철도 한 변이 틱마다 받을 수 있는 양. 0보다 크다.
    pub rail_pace: i64,
}

impl Economy {
    /// 허브의 레벨이 `hub`인 칸의 최대 저장량. 허브가 없으면(0) 보통 칸이다.
    pub(crate) fn storage(&self, hub: u8) -> i64 {
        match hub {
            0 => self.cell_storage,
            level => Map::at_level(&self.hub_storage, level),
        }
    }

    /// 철도의 레벨이 `rail`인 구간이 틱마다 나르는 양. 철도가 없으면(0) 보통 길이다.
    pub(crate) fn capacity(&self, rail: u8) -> i64 {
        match rail {
            0 => self.road_capacity,
            level => Map::at_level(&self.rail_capacity, level),
        }
    }
}

/// 프로빈스 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// 들어갈 수 있는가.
    pub passable: bool,
    /// 이웃으로 걸어가는 길. 이웃의 번호 순이다.
    pub roads: Vec<Road>,
    /// 바다인가. 바다에는 걸어 들어갈 수 없고 주인이 없다.
    pub sea: bool,
    /// 이웃으로 배를 타고 가는 길(rules.md §11). 이웃의 번호 순이다. 걸어가는 길과 따로 두어, 전선과 점령처럼 땅만 보는
    /// 것은 [`Self::roads`]만 본다.
    pub lanes: Vec<Road>,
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

/// 유닛 타입에서 출발 문턱을 재고 새 사단의 종류를 고르는 데 쓰는 것.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnitType {
    /// 군함인가. 바다로만 다니고 군단에 들지 않는다.
    pub naval: bool,
    /// 틱마다 가는 거리(km). 배를 탄 사단은 [`Rules::transport_speed`]로 간다.
    pub speed: i64,
    /// 최대 병력.
    pub max_strength: i32,
    /// 최대 조직력.
    pub max_org: i32,
    /// 방어 측으로 받는 피해의 감소(‰).
    pub defense: i64,
    /// 새로 만드는 데 드는 생산품(1,000분의 1 단위).
    pub raise_cost: i64,
    /// 만드는 동안 틱마다 받을 수 있는 생산품. 0보다 크다.
    pub raise_pace: i64,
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
    /// 배를 탄 사단이 틱마다 가는 거리(km). 모든 사단이 같다.
    pub transport_speed: i64,
    /// 바닷길 한 구간이 틱마다 나르는 양.
    pub lane_capacity: i64,
    /// 온전한 군함 하나가 틱마다 가라앉히는 보급의 양.
    pub raid: i64,
    /// 성향마다의 출발 문턱. 신중, 균형, 공격적의 순서다.
    pub modes: [ModeThreshold; 3],
    /// 군단장마다의 성향. 번호 순이다. 이런 사람들이 있다는 것은 모두에게 공개이고, 누가 어느 군단에 앉았는지는 제 뷰에만 있다.
    pub commanders: Vec<Stance>,
}

impl Rules {
    /// 이 사람이 앉은 군단의 성향. 아무도 앉지 않았으면 균형이다.
    pub fn stance(&self, commander: Option<CommanderId>) -> Stance {
        let of = |id: CommanderId| self.commanders.get(id.index());
        commander.and_then(of).copied().unwrap_or_default()
    }
}

/// 칸마다 걸어서 이어진 땅덩어리의 번호([`Map::landmass`]). 그 땅덩어리에서 번호가 가장 작은 칸의 번호다.
pub fn landmasses(provinces: &[Place]) -> Vec<usize> {
    pieces(provinces, |here| {
        let roads = here.roads.iter().filter(|road| road.passable());
        roads.map(|road| road.to)
    })
}

/// 칸마다 배로 이어진 바다의 번호([`Map::waters`]). 그 바다에서 번호가 가장 작은 칸의 번호다. 땅은 저마다 따로다.
pub fn waters(provinces: &[Place]) -> Vec<usize> {
    pieces(provinces, |here| {
        let lanes = here.lanes.iter().map(|lane| lane.to);
        lanes.filter(|to| here.sea && provinces[to.index()].sea)
    })
}

/// 칸마다 `next`로 이어진 덩어리의 번호. 그 덩어리에서 번호가 가장 작은 칸의 번호다. 길은 양쪽으로 나 있다.
fn pieces<'a, I>(provinces: &'a [Place], next: impl Fn(&'a Place) -> I) -> Vec<usize>
where
    I: Iterator<Item = ProvinceId>,
{
    let mut known: Vec<Option<usize>> = vec![None; provinces.len()];
    for start in 0..provinces.len() {
        if known[start].is_some() {
            continue;
        }
        known[start] = Some(start);
        let mut queue = vec![start];
        while let Some(here) = queue.pop() {
            for to in next(&provinces[here]).map(ProvinceId::index) {
                if known[to].is_none() {
                    known[to] = Some(start);
                    queue.push(to);
                }
            }
        }
    }
    known.into_iter().flatten().collect()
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
            let lane = |lane: &sim::Lane| Road {
                to: lane.to,
                cost: Some(world.lane_cost(lane)),
            };
            Place {
                passable: world.passable(id),
                roads: world.province(id).edges.iter().map(road).collect(),
                sea: world.is_sea(id),
                lanes: world.province(id).lanes.iter().map(lane).collect(),
            }
        };
        let operations = &world.rules.operations;
        let economy = &world.rules.economy;
        let provinces: Vec<_> = (0..world.provinces.len()).map(place).collect();
        Self {
            data_hash: world.data_hash(),
            landmass: landmasses(&provinces),
            waters: waters(&provinces),
            provinces,
            factions: world.factions.len(),
            unit_types: world
                .unit_types
                .iter()
                .map(|unit| UnitType {
                    naval: unit.naval,
                    speed: unit.speed,
                    max_strength: unit.max_strength,
                    max_org: unit.max_org,
                    defense: unit.defense,
                    raise_cost: unit.raise_cost,
                    raise_pace: unit.raise_pace,
                })
                .collect(),
            rules: Rules {
                max_queued: operations.max_queued,
                min_advance_org: world.rules.min_advance_org,
                vision_range: world.rules.vision_range,
                transport_speed: world.rules.naval.transport_speed,
                lane_capacity: world.rules.naval.lane_capacity,
                raid: world.rules.naval.raid,
                modes: operations.modes,
                commanders: world.commanders.iter().map(|c| c.stance).collect(),
            },
            economy: Economy {
                factory_output: economy.factory_output.clone(),
                hub_storage: economy.hub_storage.clone(),
                cell_storage: economy.cell_storage,
                rail_capacity: economy.rail_capacity.clone(),
                road_capacity: economy.road_capacity,
                repair_cost: economy.repair_cost,
                org_cost: economy.org_cost,
                max_sends: economy.max_sends,
                max_send: economy.max_send,
                max_route: economy.max_route,
                factory_cost: economy.factory_build.cost.clone(),
                factory_pace: economy.factory_build.pace,
                hub_cost: economy.hub_build.cost.clone(),
                hub_pace: economy.hub_build.pace,
                rail_cost: economy.rail_build.cost.clone(),
                rail_pace: economy.rail_build.pace,
            },
        }
    }

    /// 레벨 `level`의 값. 시설이 없거나(0) 표에 없는 레벨이면 0이다.
    pub(crate) fn at_level(table: &[i64], level: u8) -> i64 {
        let index = usize::from(level).checked_sub(1);
        index.and_then(|i| table.get(i)).copied().unwrap_or(0)
    }

    /// 전선을 지키게 할 종류: 사단 가운데 방어가 가장 높은 것. 같으면 싼 것, 그다음은 번호가 작은 것이다. 지금의
    /// 데이터에서는 보병이다.
    pub fn garrison(&self) -> UnitTypeId {
        let best = self
            .unit_types
            .iter()
            .enumerate()
            .filter(|(_, unit)| !unit.naval)
            .min_by_key(|(_, unit)| (core::cmp::Reverse(unit.defense), unit.raise_cost));
        let index = best.map_or(0, |(index, _)| index);
        UnitTypeId(u16::try_from(index).expect("유닛 타입의 번호는 u16에 들어간다"))
    }

    /// 이웃으로 가는 길.
    pub(crate) fn roads(&self, from: ProvinceId) -> &[Road] {
        &self.provinces[from.index()].roads
    }

    /// 이웃 `from`에서 `to`로 들어가는 비용. 이웃이 아니거나 들어갈 수 없으면 `None`이다.
    pub(crate) fn step_cost(&self, from: ProvinceId, to: ProvinceId) -> Option<i64> {
        self.roads(from).iter().find(|road| road.to == to)?.cost
    }

    /// 이웃으로 배를 타고 가는 길.
    pub(crate) fn lanes(&self, from: ProvinceId) -> &[Road] {
        &self.provinces[from.index()].lanes
    }

    /// 이웃 `from`에서 `to`로 가는 데 걸리는 시간. 걸음과 뱃길을 견줄 수 있게 두 빠르기를 곱해 둔 값이다. 군함은 언제나
    /// 제 빠르기로 간다. 이웃이 아니거나 들어갈 수 없으면 `None`이다.
    pub(crate) fn pace(&self, unit: UnitType, from: ProvinceId, to: ProvinceId) -> Option<i64> {
        if let Some(cost) = self.step_cost(from, to) {
            return Some(cost * self.rules.transport_speed);
        }
        let lane = self.lanes(from).iter().find(|lane| lane.to == to)?;
        Some(lane.cost? * unit.speed)
    }

    /// 허브를 놓으면 항구가 되는 땅인가: 다른 바다로 나갈 수 있는 바다에 닿아 있다([`World::is_harbor`]와 같다).
    pub fn is_harbor(&self, p: ProvinceId) -> bool {
        let leads_out = |sea: ProvinceId| self.lanes(sea).iter().any(|lane| self.is_sea(lane.to));
        !self.is_sea(p) && self.lanes(p).iter().any(|lane| leads_out(lane.to))
    }

    /// 바다인가.
    pub(crate) fn is_sea(&self, p: ProvinceId) -> bool {
        self.provinces[p.index()].sea
    }

    /// 걸어서 들어갈 수 있는 칸인가.
    pub(crate) fn passable(&self, p: ProvinceId) -> bool {
        self.provinces[p.index()].passable
    }

    pub(crate) fn unit_type(&self, id: UnitTypeId) -> UnitType {
        self.unit_types[id.index()]
    }
}
