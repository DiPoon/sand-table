//! 동적 상태: 틱마다 바뀌는 것(state.md §4).
//!
//! [`State`]를 바꾸는 곳은 [`crate::Engine::step`] 하나뿐이다. 나머지 코드는 빌려서(`&State`)
//! 읽기만 한다. 필드의 순서는 정규 인코딩의 순서와 같다(state.md §5, [`crate::codec`]).

use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::vec::Vec;

use crate::id::{ArmyId, CommanderId, DivisionId, FactionId, ProvinceId, UnitTypeId};
use crate::world::World;

/// 한 전투에서 사단이 서 있는 자리(rules.md §2).
///
/// 전투에 참가하지 않으면 `Option<Role>`의 `None`이다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// 예비대. 피해를 주지도 받지도 않고, 틱마다 확률로 전선에 합류한다.
    Reserve,
    /// 전선. 피해를 주고받는다.
    Front,
}

/// 프로빈스 하나의 동적 상태.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProvinceState {
    /// 통제하는 진영. 아무도 통제하지 않으면 `None`이다.
    pub controller: Option<FactionId>,
    /// 직전 전투 단계에서 공격받고 있었는가.
    pub in_battle: bool,
}

/// 사단.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Division {
    /// 번호.
    pub id: DivisionId,
    /// 진영.
    pub faction: FactionId,
    /// 유닛 타입.
    pub unit_type: UnitTypeId,
    /// 표시용 이름.
    pub name: String,
    /// 지금 있는 프로빈스. 다음 프로빈스에 도착하는 순간까지 출발한 프로빈스에 있다.
    pub location: ProvinceId,
    /// 인력(포인트, m2-plan.md §6.1). 0이 되면 소멸한다.
    pub manpower: i64,
    /// 장비(포인트). 장비 종류 번호 순이고 길이는 장비 종류 수다. 종류가 쓰지 않는 장비는 0이다.
    pub equipment: Vec<i64>,
    /// 조직력.
    pub org: i32,
    /// 마지막으로 계산한 보급 수준(‰).
    pub supply: i32,
    /// 후퇴 중인가(rules.md §3).
    pub retreating: bool,
    /// 공격하는 전투에서의 자리.
    pub attack_role: Option<Role>,
    /// 자기 프로빈스를 지키는 전투에서의 자리.
    pub defense_role: Option<Role>,
    /// 남은 경유지. 맨 앞이 다음 프로빈스이고, 비어 있으면 멈춰 있다.
    ///
    /// 도착할 때마다 맨 앞을 빼므로 앞에서 빼는 일이 싼 `VecDeque`(양쪽 끝 큐)를 쓴다.
    pub path: VecDeque<ProvinceId>,
    /// 다음 프로빈스까지 쌓은 진행도. 간선 비용과 같은 단위(km × ‰)다.
    pub progress: i64,
    /// 속한 군. 군에 들지 않았으면 `None`이다.
    pub army: Option<ArmyId>,
    /// 서버가 정해 준 자리: 지킬 곳이거나 향할 곳(operations-plan.md §5.3). 없을 수 있다.
    pub post: Option<ProvinceId>,
    /// 계획 보너스. 단위는 1/24‰다: 하루(24틱)의 수치를 틱마다 그대로 더한다(§5.6).
    pub planning: i32,
}

impl Division {
    /// 살아 있는가: 인력이 남아 있다. 소멸한 사단은 틱이 끝날 때 목록에서 빠지므로, 틱
    /// 안에서만 거짓이 된다.
    pub fn is_alive(&self) -> bool {
        self.manpower > 0
    }

    /// 병력(m2-plan.md §6.3): 인력의 비율과 (가중치를 곱한) 장비의 비율 가운데 작은 쪽에
    /// 최대 병력을 곱한 값. 상태에 저장하지 않고 늘 이렇게 계산한다. 전투, 실행 방식의 문턱,
    /// 뷰가 모두 이 함수를 부른다.
    ///
    /// ```text
    /// s_m      = max_strength × manpower / 인력 정원
    /// s_e      = max_strength × Σ(weight × 장비) / Σ(weight × 장비 정원)    (장비가 필요 없으면 max_strength)
    /// strength = min(s_m, s_e)
    /// ```
    pub fn strength(&self, world: &World) -> i32 {
        let unit = world.unit_type(self.unit_type);
        let max = i64::from(unit.max_strength);
        let from_manpower = max * self.manpower / unit.manpower_points();

        // Σ는 장비 종류 번호 순이다. 곱셈과 덧셈뿐이라 순서가 결과를 바꾸지는 않는다.
        let mut have = 0;
        let mut need = 0;
        for (kind, equipment) in world.equipment.iter().enumerate() {
            have += equipment.weight * self.equipment[kind];
            need += equipment.weight * unit.equipment_points(kind);
        }
        let from_equipment = if need == 0 { max } else { max * have / need };

        let strength = from_manpower.min(from_equipment);
        i32::try_from(strength).expect("병력은 최대 병력(i32)을 넘지 않는다")
    }

    /// 경로의 다음 프로빈스. 멈춰 있으면 `None`이다.
    pub fn next_province(&self) -> Option<ProvinceId> {
        self.path.front().copied()
    }
}

/// 군이 지금 하는 일(operations-plan.md §5.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Execution {
    /// 전선 지키기. 처음 값이다.
    Hold,
    /// 공세: 첫 공세선으로 나아간다.
    Offensive,
    /// 물러나기: 물러날 선으로 간다.
    Fallback,
}

/// 공세에서 얼마나 몰아붙이는가(operations-plan.md §5.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// 신중: 충분히 회복한 뒤에 출발한다.
    Careful,
    /// 균형. 처음 값이다.
    Balanced,
    /// 공격적: 덜 회복해도 출발한다.
    Aggressive,
}

impl Mode {
    /// `Rules::operations.modes`의 칸 번호.
    pub fn index(self) -> usize {
        match self {
            Self::Careful => 0,
            Self::Balanced => 1,
            Self::Aggressive => 2,
        }
    }
}

/// 군 하나의 동적 상태(operations-plan.md §5.11).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Army {
    /// 번호. 1부터.
    pub id: ArmyId,
    /// 진영.
    pub faction: FactionId,
    /// 표시용 이름.
    pub name: String,
    /// 앉은 지휘관. 없을 수 있다.
    pub commander: Option<CommanderId>,
    /// 지금 하는 일.
    pub executing: Execution,
    /// 실행 방식.
    pub mode: Mode,
    /// 이 틱부터 선과 실행을 따른다(명령 전달 지연, §5.8). 그 전에는 하던 일을 계속한다.
    pub ready_tick: u64,
    /// 자리를 다시 나눠야 한다(§5.3).
    pub redeploy: bool,
    /// 전선: 맡은 접촉 프로빈스. 번호의 오름차순.
    pub front: Vec<ProvinceId>,
    /// 공세선들. 맨 앞이 지금 것이고, 줄 안은 그은 순서다.
    pub offensives: Vec<Vec<ProvinceId>>,
    /// 물러날 선. 그은 순서.
    pub fallback: Vec<ProvinceId>,
}

/// 진영 하나의 동적 상태(m2-plan.md §6.6): 군 밖에 쌓아 둔 예비.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FactionState {
    /// 인력 풀(포인트).
    pub manpower: i64,
    /// 장비 비축(포인트). 장비 종류 번호 순이고 길이는 장비 종류 수다.
    pub stockpile: Vec<i64>,
}

/// 판의 동적 상태 전부. 이것의 정규 인코딩이 상태 해시와 스냅샷이 된다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct State {
    /// 진행된 틱 수. 처음은 0이다.
    pub tick: u64,
    /// 방의 시드. 난수는 모두 이 값에서 나온다(tick.md §6).
    pub seed: u64,
    /// 다음에 붙일 사단 번호.
    pub next_division_id: u32,
    /// 프로빈스마다 하나. 프로빈스 번호 순.
    pub provinces: Vec<ProvinceState>,
    /// 살아 있는 사단. 사단 번호의 오름차순.
    pub divisions: Vec<Division>,
    /// 군. 군 번호의 오름차순이고, 칸 번호는 군 번호 − 1이다. 사단이 모두 소멸해도 남는다.
    pub armies: Vec<Army>,
    /// 진영마다 하나. 진영 번호 순이고, 칸 번호는 진영 번호 − 1이다.
    pub factions: Vec<FactionState>,
}

impl State {
    /// 번호로 사단을 찾는다. 없으면 `None`이다.
    ///
    /// 사단이 번호 순으로 정렬되어 있으므로 이진 탐색을 한다.
    pub fn division(&self, id: DivisionId) -> Option<&Division> {
        let index = self.division_index(id)?;
        Some(&self.divisions[index])
    }

    /// 번호로 사단의 칸 번호를 찾는다.
    pub fn division_index(&self, id: DivisionId) -> Option<usize> {
        self.divisions.binary_search_by_key(&id, |d| d.id).ok()
    }

    /// 번호로 군을 찾는다. 없으면 `None`이다.
    pub fn army(&self, id: ArmyId) -> Option<&Army> {
        self.armies.get(id.index()?)
    }

    /// 프로빈스를 통제하는 진영.
    pub fn controller(&self, province: ProvinceId) -> Option<FactionId> {
        self.provinces[province.index()].controller
    }
}
