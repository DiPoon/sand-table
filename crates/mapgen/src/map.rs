//! 생성한 맵: 프로빈스, 간선, 주, 진영, 처음 사단. 파일로 쓰기 전의 모양이다.
//!
//! 생성기 안에서 프로빈스, 주, 진영, 간선은 모두 `Vec`의 칸 번호(`usize`)로 가리킨다.
//! 번호는 이 크레이트 밖으로 나가지 않는다: 파일에 쓸 때 키(`p0001`, `s01`, 진영 이름)로
//! 바뀌고, 서버는 그 키를 다시 읽어 자기 번호를 붙인다.

use std::collections::BTreeSet;

use crate::geometry::Point;
use sim::world::MapGeometry;

/// 지형. 키는 `data/rules.yaml`의 지형 키다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Terrain {
    /// 평지.
    Plains,
    /// 숲.
    Forest,
    /// 언덕.
    Hills,
    /// 산.
    Mountain,
    /// 습지.
    Marsh,
    /// 도시. 주도 가운데 일부가 된다.
    Urban,
    /// 바다(지나갈 수 없다).
    Sea,
    /// 호수(지나갈 수 없다). 바다와 이어지지 않은 물이다.
    Lake,
}

impl Terrain {
    /// 데이터 파일의 키.
    pub fn key(self) -> &'static str {
        match self {
            Terrain::Plains => "plains",
            Terrain::Forest => "forest",
            Terrain::Hills => "hills",
            Terrain::Mountain => "mountain",
            Terrain::Marsh => "marsh",
            Terrain::Urban => "urban",
            Terrain::Sea => "sea",
            Terrain::Lake => "lake",
        }
    }

    /// 육지인가.
    pub fn is_land(self) -> bool {
        !matches!(self, Terrain::Sea | Terrain::Lake)
    }
}

/// 프로빈스 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Province {
    /// 키(`p0001`).
    pub key: String,
    /// 이름. 바다는 비어 있고, 호수는 호수 전체가 한 이름이다.
    pub name: String,
    /// 지형.
    pub terrain: Terrain,
    /// 중심의 좌표(km).
    pub at: Point,
    /// 속한 주. 물에는 없다.
    pub state: Option<usize>,
    /// 보급 허브의 레벨. 없으면 0이다.
    pub hub: u32,
    /// 생산 시설의 레벨. 없으면 0이다. 주도에만 있다.
    pub factory: u32,
    /// 바다와 맞닿은 육지인가(attack-lines-plan.md §5.10). 호수와 맞닿은 것은 아니다.
    pub coast: bool,
}

/// 강의 크기.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum River {
    /// 작은 강. 물줄기 한두 개가 지난다.
    Small,
    /// 큰 강. 물줄기 셋 이상이 모인다.
    Large,
}

/// 경계를 맞댄 두 육지 프로빈스를 잇는 간선. `a < b`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edge {
    /// 한쪽 끝(번호가 작은 쪽).
    pub a: usize,
    /// 다른 쪽 끝.
    pub b: usize,
    /// 두 중심 사이의 거리(km, 1 이상).
    pub distance: i64,
    /// 두 셀의 경계를 따라 흐르는 강.
    pub river: Option<River>,
    /// 철도의 레벨(1, 2).
    pub rail: Option<u32>,
}

impl Edge {
    /// 끝 `p`의 반대쪽 끝.
    pub fn other(&self, p: usize) -> usize {
        if self.a == p { self.b } else { self.a }
    }
}

/// 주: 이어진 육지 프로빈스 몇 개의 묶음. 진영의 처음 영토를 나누고 도시와 생산 시설을 놓는
/// 자리를 정하는 데만 쓰고, 파일에는 쓰지 않는다(시뮬레이션에는 고정된 주가 없다).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct State {
    /// 키(`s01`).
    pub key: String,
    /// 이름.
    pub name: String,
    /// 주도 프로빈스.
    pub capital: usize,
    /// 속한 프로빈스. 번호 순.
    pub provinces: Vec<usize>,
    /// 이 주를 처음에 가진 진영.
    pub faction: usize,
}

/// 진영.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Faction {
    /// 키(이름의 첫 낱말을 소문자로).
    pub key: String,
    /// 이름(`Veldora Pact`).
    pub name: String,
    /// 사람이 없을 때 상대가 이끄는 방침. 정하지 않은 지도에서는 시나리오에 적지 않는다.
    pub policy: Option<data::Policy>,
    /// 중심 도시: 철도가 여기서 뻗고, 허브가 가장 크다. 게임에는 수도가 없다. 이것은 지도를 만드는
    /// 동안의 자리라서 파일에는 쓰지 않는다.
    pub center: usize,
    /// 처음에 가진 주. 번호 순.
    pub states: Vec<usize>,
}

/// 처음 사단의 유닛 타입.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    /// 보병. 국경을 따라 선다.
    Infantry,
    /// 돌파. 국경을 따라 군마다 하나, 보병 사이에 선다.
    Breakthrough,
    /// 기갑. 중심 도시 둘레에 선다.
    Armor,
    /// 군함. 항구의 앞바다에 있고 군에 들지 않는다.
    Warship,
}

impl Unit {
    /// `data/units.yaml`의 키.
    pub fn key(self) -> &'static str {
        match self {
            Unit::Infantry => "infantry",
            Unit::Breakthrough => "breakthrough",
            Unit::Armor => "armor",
            Unit::Warship => "warship",
        }
    }
}

/// 처음 사단 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Division {
    /// 진영.
    pub faction: usize,
    /// 유닛 타입.
    pub unit: Unit,
    /// 이름(`1st Infantry`).
    pub name: String,
    /// 처음 자리.
    pub at: usize,
    /// 속한 군. [`Map::armies`]의 칸 번호다. 군함이면 없다.
    pub army: Option<usize>,
}

/// 처음 군 하나(operations-plan.md §5.1). 진영마다 [`crate::ARMIES_EACH`]개다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Army {
    /// 키(`a1`). 시나리오 전체에서 겹치지 않는다.
    pub key: String,
    /// 진영.
    pub faction: usize,
    /// 이름(`1st Army`).
    pub name: String,
}

/// 생성한 맵과 시나리오.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Map {
    /// 이름(파일 이름).
    pub name: String,
    /// 시드.
    pub seed: u64,
    /// 요청한 육지 프로빈스 수.
    pub land: u32,
    /// 두 진영의 조건이 똑같은 점대칭 지도인가.
    pub symmetric: bool,
    /// 실제 땅의 지도이면 그 지리 자료의 이름(`data/geo/<이름>/`).
    pub geo: Option<String>,
    /// 간격(km), 공유 꼭짓점(1/1024 km), 프로빈스마다 그 경계를 이루는 꼭짓점 번호.
    pub geometry: MapGeometry,
    /// 맵의 가로 크기(km).
    pub width: i64,
    /// 맵의 세로 크기(km).
    pub height: i64,
    /// 프로빈스. 번호가 곧 칸 번호다.
    pub provinces: Vec<Province>,
    /// 간선. `a`의 번호 순, 같으면 `b`의 번호 순.
    pub edges: Vec<Edge>,
    /// 주.
    pub states: Vec<State>,
    /// 진영.
    pub factions: Vec<Faction>,
    /// 처음 군. 이 순서대로 군 번호가 1부터 붙는다.
    pub armies: Vec<Army>,
    /// 처음 사단. 이 순서대로 사단 번호가 1부터 붙는다.
    pub divisions: Vec<Division>,
    /// 프로빈스마다 그 프로빈스에 닿는 간선의 번호.
    pub(crate) edges_of: Vec<Vec<usize>>,
    /// 육지 프로빈스마다 그와 경계를 맞댄 바다.
    pub(crate) seas_of: Vec<Vec<usize>>,
    /// 프로빈스마다, 다른 바다와 경계를 맞댄 바다인가.
    pub(crate) open_seas: Vec<bool>,
}

impl Map {
    /// 육지 프로빈스의 번호들.
    pub fn land_provinces(&self) -> impl Iterator<Item = usize> + '_ {
        (0..self.provinces.len()).filter(|&p| self.provinces[p].terrain.is_land())
    }

    /// 프로빈스 `p`에 닿는 간선마다 `(간선 번호, 반대쪽 프로빈스)`.
    pub fn neighbours(&self, p: usize) -> impl Iterator<Item = (usize, usize)> + '_ {
        self.edges_of[p]
            .iter()
            .map(move |&e| (e, self.edges[e].other(p)))
    }

    /// 허브를 놓으면 항구가 되는가: 다른 바다와 맞닿은 바다에 닿아 있다(`sim::World::is_harbor`와 같다).
    pub(crate) fn is_harbor(&self, p: usize) -> bool {
        self.seas_of[p].iter().any(|&sea| self.open_seas[sea])
    }

    /// `inside`인 육지와 경계를 맞댄 바다들.
    pub(crate) fn seas_beside(&self, inside: impl Fn(usize) -> bool) -> BTreeSet<usize> {
        let shores = self.land_provinces().filter(|&p| inside(p));
        shores
            .flat_map(|p| self.seas_of[p].iter().copied())
            .collect()
    }

    /// 항구 `port`의 앞바다: 경계를 맞댄 바다 가운데 가장 가까운 것, 같으면 번호가 작은 것. 다른 바다로 나갈 수
    /// 없는 바다는 맨 뒤다(엔진이 새 군함을 내보낼 때와 같다).
    pub(crate) fn roadstead(&self, port: usize) -> Option<usize> {
        let at = self.provinces[port].at;
        let seas = self.seas_of[port].iter().copied();
        seas.min_by_key(|&sea| {
            let far = self.provinces[sea].at.distance_squared(at);
            (!self.open_seas[sea], far, sea)
        })
    }

    /// 두 프로빈스를 잇는 간선의 번호.
    pub fn edge_between(&self, a: usize, b: usize) -> Option<usize> {
        self.neighbours(a).find(|&(_, n)| n == b).map(|(e, _)| e)
    }

    /// 육지 프로빈스 `p`를 처음에 가진 진영. 물이면 `None`.
    pub fn faction_of(&self, p: usize) -> Option<usize> {
        self.provinces[p].state.map(|s| self.states[s].faction)
    }

    /// 진영마다 가진 육지 프로빈스의 수.
    pub fn land_held(&self) -> Vec<usize> {
        let mut held = vec![0; self.factions.len()];
        for p in self.land_provinces() {
            if let Some(f) = self.faction_of(p) {
                held[f] += 1;
            }
        }
        held
    }

    /// 진영마다 육지가 공정한 몫(육지 ÷ 진영 수)의 몇 배인가를 100분의 1 단위로(1.00배가
    /// 100). 반올림한다.
    pub fn shares_percent(&self) -> Vec<u64> {
        let held = self.land_held();
        let total: usize = held.iter().sum();
        let factions = held.len();
        held.iter()
            .map(|&h| {
                let share = u64::try_from(h * factions * 200 / total.max(1))
                    .expect("usize는 u64에 들어간다");
                share.div_ceil(2) // 200분의 1로 계산해 반올림
            })
            .collect()
    }

    /// 모든 진영의 육지가 공정한 몫의 0.75배에서 1.3배 사이인가(`factions.rs`의 맞추기가
    /// 목표로 하는 범위).
    pub fn balanced(&self) -> bool {
        let held = self.land_held();
        let total: usize = held.iter().sum();
        crate::factions::shares_in_range(&held, total)
    }
}
