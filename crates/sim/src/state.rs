//! 동적 상태: 틱마다 바뀌는 것(state.md §4).
//!
//! [`State`]를 바꾸는 곳은 [`crate::Engine::step`] 하나뿐이다. 나머지 코드는 빌려서(`&State`)
//! 읽기만 한다. 필드의 순서는 정규 인코딩의 순서와 같다(state.md §5, [`crate::codec`]).

use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::vec::Vec;

use crate::id::{DivisionId, FactionId, ProvinceId, UnitTypeId};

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
    /// 병력. 0 이하가 되면 소멸한다.
    pub strength: i32,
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
}

impl Division {
    /// 살아 있는가. 소멸한 사단은 틱이 끝날 때 목록에서 빠지므로, 틱 안에서만 거짓이 된다.
    pub fn is_alive(&self) -> bool {
        self.strength > 0
    }

    /// 경로의 다음 프로빈스. 멈춰 있으면 `None`이다.
    pub fn next_province(&self) -> Option<ProvinceId> {
        self.path.front().copied()
    }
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

    /// 프로빈스를 통제하는 진영.
    pub fn controller(&self, province: ProvinceId) -> Option<FactionId> {
        self.provinces[province.index()].controller
    }
}
