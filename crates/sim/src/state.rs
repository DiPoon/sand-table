//! 동적 상태: 틱마다 바뀌는 것(state.md §4).
//!
//! [`State`]를 바꾸는 곳은 [`crate::Engine::step`] 하나뿐이다. 나머지 코드는 빌려서(`&State`)
//! 읽기만 한다. 필드의 순서는 정규 인코딩의 순서와 같다(state.md §5, [`crate::codec`]).

use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::vec::Vec;

use crate::id::{ArmyId, CommanderId, DivisionId, FactionId, ProvinceId, UnitTypeId};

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
    /// 속한 군. 군에 들지 않았으면 `None`이다.
    pub army: Option<ArmyId>,
    /// 서버가 정해 준 자리: 지킬 곳이거나 향할 곳(operations-plan.md §5.3). 없을 수 있다.
    pub post: Option<ProvinceId>,
    /// 자리와 경로의 출처. 같은 목적지라도 허용되는 이동은 임무마다 다르다.
    pub assignment: Assignment,
    /// 계획 보너스. 단위는 1/24‰다: 하루(24틱)의 수치를 틱마다 그대로 더한다(§5.6).
    pub planning: i32,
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

/// 사단이 자리를 받은 이유. 전술적 후퇴는 이 값보다 앞선다.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Assignment {
    /// 배치 전 또는 정지.
    #[default]
    Idle,
    /// 플레이어의 직접 명령.
    Manual,
    /// 전선 배치.
    Hold,
    /// 군단 집결.
    Rally,
    /// 플레이어가 지정한 적지 점령.
    Occupy,
    /// 고정 전선 수복.
    Recover,
}

/// 연필로 정하는 전선 유지 방식.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrontKind {
    /// 접경이 되는 구간부터 통제권 변화를 따라간다.
    Tracking,
    /// 처음 그린 자리로 돌아간다.
    Fixed,
}

/// 유지 임무. 두 집합은 중복 없는 프로빈스 번호 오름차순이다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Front {
    /// 유지 방식.
    pub kind: FrontKind,
    /// 처음 그린 자리.
    pub original: Vec<ProvinceId>,
    /// 지금 담당하는 자리. 고정 전선은 잃은 자리도 포함한다.
    pub current: Vec<ProvinceId>,
}

impl Front {
    /// 유효성을 검사한 입력 순서를 집합으로 바꾼다.
    pub fn new(kind: FrontKind, provinces: &[ProvinceId]) -> Self {
        let mut original = provinces.to_vec();
        original.sort_unstable();
        original.dedup();
        Self {
            kind,
            current: original.clone(),
            original,
        }
    }
}

/// 군단의 일회성 명령. 실행 중에도 내용은 바꾸지 않는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Task {
    /// 전선 등록과 동시에 완료한다. 유지 임무는 따로 남는다.
    Front {
        /// 추적 또는 고정.
        kind: FrontKind,
        /// 연필이 지나간 순서대로 이웃한 칸들.
        provinces: Vec<ProvinceId>,
    },
    /// 확정한 점령 대상 전체. 군단에 저장할 때 중복 없는 번호 오름차순으로 만든다.
    Occupy(Vec<ProvinceId>),
    /// 소속 사단 전원이 도착하면 전선 유지를 재개한다.
    Rally(ProvinceId),
}

/// 현재 명령의 대기 사유. 뒤의 명령은 언제나 앞 명령의 완료를 기다린다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wait {
    /// 작전 실행 버튼을 아직 누르지 않았다.
    Start,
    /// 예약한 전선을 실제로 등록할 수 없다.
    FrontLost,
    /// 담당 전선과 남은 점령 목표가 끊어졌다.
    CutOff,
    /// 아군 영토를 지나는 경로가 없다.
    NoPath,
    /// 소속 사단이 없다.
    NoDivisions,
    /// 일부 구역만 진행할 수 있다.
    Partial,
    /// 출발할 사단이 준비되기를 기다린다.
    Recovering,
}

/// 군단 하나의 동적 상태. 유지 임무는 일회성 명령 수에 들지 않는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Army {
    /// 번호. 1부터.
    pub id: ArmyId,
    /// 진영.
    pub faction: FactionId,
    /// 표시용 이름.
    pub name: String,
    /// 앉은 지휘관.
    pub commander: Option<CommanderId>,
    /// 새 명령을 따르기 시작할 틱.
    pub ready_tick: u64,
    /// 다음 배치 때 자리를 다시 나눠야 하는가.
    pub redeploy: bool,
    /// 지속적인 전선 유지 임무.
    pub front: Option<Front>,
    /// 현재 명령이 맨 앞이고, 나머지는 예약 순서다.
    pub queue: Vec<Task>,
    /// 이 목록의 점령 작전에 실행 승인이 내려졌는가.
    pub running: bool,
    /// 맨 앞 명령의 대기 사유.
    pub wait: Option<Wait>,
}

impl Army {
    /// 현재 명령만 완료한다. 연속 작전은 추가 실행 입력이나 지연 없이 이어진다.
    pub(crate) fn finish_task(&mut self) {
        self.queue.remove(0);
        self.wait = None;
        self.redeploy = true;
        if self.queue.is_empty() {
            self.running = false;
        }
    }
}

/// 진영 하나의 동적 상태(m2-plan.md §6.6).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FactionState {
    /// 예비 병력: 사단이 잃은 병력을 날마다 채우는 풀. 증원으로만 줄어든다.
    pub reserve: i64,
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
