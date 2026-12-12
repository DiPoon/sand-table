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

/// 군이 지금 하는 일(operations-plan.md §5.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Execution {
    /// 전선 지키기. 처음 값이다.
    Hold,
    /// 공격: 맨 앞 단계(공세선이나 지역 점령)를 실행한다.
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
    /// 단계들(attack-lines-plan.md §5.2): 공세선과 지역 점령이 내린 순서대로 늘어선다.
    /// 맨 앞이 지금 것이다.
    pub stages: Vec<Stage>,
    /// 물러날 선. 그은 순서.
    pub fallback: Vec<ProvinceId>,
    /// 맨 앞 단계의 구역: 차지할 칸들, 번호의 오름차순(attack-lines-plan.md §5.4).
    ///
    /// `None`은 "아직 정하지 않음"이다. 빈 목록과 다르다: 빈 목록은 "모두 우리 땅"을 공허하게
    /// 만족해 공세가 곧바로 끝나 버린다(§8). 정한 구역이 비면 그 단계를 건너뛰므로, 있으면
    /// 늘 비어 있지 않다.
    pub area: Option<Vec<ProvinceId>>,
    /// 전부 취소를 받았다: 지연이 끝난 틱에 군의 사단을 모두 멈춘다(§5.8).
    pub halt: bool,
    /// 공세가 지금 어떤지 플레이어에게 알릴 것(이슈 #29의 총괄 댓글 둘, attack-lines-plan.md
    /// "계획과 달라진 점"). 기다리는 중([`Notice::Waiting`])이거나, 계획이 틀어져 멈췄다
    /// ([`Notice::Stopped`]). 멈췄다는 알림은 플레이어가 그 군에 단계나 실행이나 전부 취소를
    /// 내리면 지운다.
    pub notice: Option<Notice>,
}

/// 군이 플레이어에게 알리는 것. 화면이 군 카드와 알림에 쓴다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Notice {
    /// 맨 앞 단계의 때가 아직 오지 않아 전선을 지키며 기다린다. 때가 오면 저절로 시작한다.
    Waiting(Wait),
    /// 계획이 틀어져 공세를 멈추고 걸어 둔 단계를 모두 지웠다. 저절로 다시 시작하지 않는다.
    Stopped(Stop),
}

/// 기다리는 까닭.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wait {
    /// 지목한 땅이 아직 갇히지 않았다(attack-lines-plan.md 제안 15).
    NotTrapped,
    /// 공세선의 끝이 다른 군이 아직 차지하지 않은 땅에 닿아 있다(예상 모습에서는 이어졌다).
    LineNotReady,
}

/// 멈춘 까닭.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    /// 공세선의 끝이 예상 모습에서도 전선이나 지도의 끝과 떨어졌다.
    LineCut,
    /// 점령하던 땅이 다시 적의 본토와 이어졌다.
    Reopened,
    /// 땅에 남은 칸이 있는데 그 어느 것도 우리 땅과 맞닿지 않아 칠 수 없다.
    CutOff,
    /// 갇히기를 기다리던 땅이, 걸어 둔 공세가 다 끝나도 갇히지 않게 되었다(가둘 다른 군의
    /// 공세선이 지워졌다 등).
    Untrappable,
}

impl Army {
    /// 맨 앞 단계의 때를 기다리는 중인가.
    pub fn waiting(&self) -> bool {
        matches!(self.notice, Some(Notice::Waiting(_)))
    }

    /// 단계를 실제로 치고 있는가: 공격이고, 구역을 정했고, 기다리지 않는다.
    pub fn attacking(&self) -> bool {
        self.executing == Execution::Offensive && self.area.is_some() && !self.waiting()
    }
}

/// 단계의 종류(attack-lines-plan.md §5.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StageKind {
    /// 공세선: 전선을 그 모양으로 만들 때까지 공격한다. 줄은 그은 칸들이다.
    Line,
    /// 지역 점령, 끊길 땅의 지목: 지목한 칸이 든 갇힌 땅을 모두 차지한다. 아직 갇히지 않았으면
    /// 기다린다. 줄은 지목한 칸 하나다.
    Pocket,
    /// 지역 점령, 본토의 지목: 지목한 칸이 든 덩어리를, 차례가 왔을 때의 모습 그대로 모두
    /// 차지한다. 끊기를 기다리지 않는다. 줄은 지목한 칸 하나다.
    ///
    /// 플레이어에게는 [`StageKind::Pocket`]과 같은 명령이다. 지목할 때의 뜻을 종류로 기억해, 가둘
    /// 공세선이 지워진 지목이 본토로 진격하는 명령으로 바뀌지 않게 한다(이슈 #29의 다섯째 댓글).
    /// 이미 갇힌 땅이 이름만 본토가 되면, 끊길 땅의 지목이 이것으로 바뀐다(2.3a).
    Mainland,
}

/// 군의 명령 하나: 종류와 프로빈스의 줄.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stage {
    /// 종류.
    pub kind: StageKind,
    /// 공세선은 그은 순서의 칸들(같은 칸이 여러 번 들 수 있다), 지역 점령은 지목한 칸 하나.
    pub provinces: Vec<ProvinceId>,
}

impl Stage {
    /// 공세선 단계.
    pub fn line(provinces: Vec<ProvinceId>) -> Self {
        Self {
            kind: StageKind::Line,
            provinces,
        }
    }

    /// 끊길 땅을 지목한 지역 점령 단계.
    pub fn pocket(province: ProvinceId) -> Self {
        Self {
            kind: StageKind::Pocket,
            provinces: Vec::from([province]),
        }
    }

    /// 본토를 지목한 지역 점령 단계.
    pub fn mainland(province: ProvinceId) -> Self {
        Self {
            kind: StageKind::Mainland,
            provinces: Vec::from([province]),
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
