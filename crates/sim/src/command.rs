//! 명령과 그 결과(protocol.md §4, tick.md §4).

use alloc::vec::Vec;
use core::fmt;

use crate::Task;
use crate::id::{ArmyId, CommanderId, DivisionId, FactionId, ProvinceId, UnitTypeId, WorkId};
use crate::works::Claimant;

/// 진영 하나가 내린 명령.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    /// 명령을 낸 진영. 방이 접속에서 알아낸 값이고, 메시지에 적힌 값이 아니다.
    pub faction: FactionId,
    /// 무엇을 하라는가.
    pub order: Order,
}

/// [`Order::March`]의 길이의 상한(칸). 명령 하나를 집행하는 비용을 작게 묶어 둔다.
pub const MAX_PATH: usize = 128;

/// 명령의 내용.
///
/// 종류마다 필요한 데이터가 다르므로 데이터가 딸린 `enum`으로 둔다. 종류를 더하면
/// `match`가 그 종류를 다루지 않는 곳마다 컴파일 오류가 나서 처리를 빠뜨리지 않는다.
///
/// 군단과 야전군은 같은 작전 목록 제어를 사용한다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Order {
    /// 사단을 목적지로 보낸다. 경로는 엔진이 찾는다. 목적지가 지금 위치면 멈춘다.
    Move {
        /// 보낼 사단.
        division: DivisionId,
        /// 목적지.
        destination: ProvinceId,
    },
    /// 지금 가는 곳 다음에 들를 곳을 더한다(rules.md §1). 직접 받은 명령이 없는 사단이면
    /// [`Order::Move`]와 같다.
    MoveNext {
        /// 보낼 사단.
        division: DivisionId,
        /// 다음 목적지.
        destination: ProvinceId,
    },
    /// 사단이 걸을 길을 준다. 하던 이동은 이것으로 바뀐다(rules.md §1).
    ///
    /// 길은 보내는 쪽이 정한다. 서버는 칸이 차례로 이웃하는지와 길이만 본다.
    March {
        /// 보낼 사단.
        division: DivisionId,
        /// 차례로 지날 칸. 맨 앞은 지금 있는 칸의 이웃이고, [`MAX_PATH`]칸까지다.
        path: Vec<ProvinceId>,
    },
    /// 사단을 세운다. 적 칸에서 싸우고 있으면 그 칸을 계속 치라는 뜻이다.
    Halt {
        /// 세울 사단.
        division: DivisionId,
    },
    /// 명령 하나를 목록 끝에 등록한다.
    Queue {
        /// 군단.
        army: ArmyId,
        /// 서버가 다음에 발급할 것으로 기대하는 조직별 번호. 1부터다.
        order_id: u64,
        /// 등록할 명령.
        task: Task,
    },
    /// 기존 작전 대상 수정. 빈 점령으로 마지막 칸을 지울 수 있다.
    Replace {
        /// 지휘 조직.
        army: ArmyId,
        /// 조직 내에서 등록 이후 바뀌지 않는 번호.
        order_id: u64,
        /// 수정한 임무.
        task: Task,
    },
    /// 작전 목록을 보존하고 이동·공격을 중지한다.
    Stop {
        /// 지휘 조직.
        army: ArmyId,
    },
    /// 직접 이동·공격과 집결.
    MoveArmy {
        /// 지휘 조직.
        army: ArmyId,
        /// 이동할 칸.
        destination: ProvinceId,
    },
    /// 집결지에 다 모인 다음에 갈 곳을 더한다. 집결 중이 아니면 [`Order::MoveArmy`]와 같다.
    MoveArmyNext {
        /// 지휘 조직.
        army: ArmyId,
        /// 다음 집결지.
        destination: ProvinceId,
    },
    /// 소속 군단 하나로 야전군을 만든다.
    CreateField {
        /// 첫 군단.
        army: ArmyId,
    },
    /// 야전군을 해체한다.
    DisbandField {
        /// 해체할 야전군.
        army: ArmyId,
    },
    /// 군단 편입 또는 이탈.
    AttachCorps {
        /// 군단.
        army: ArmyId,
        /// 이탈은 None.
        field: Option<ArmyId>,
    },
    /// 야전군 전선의 담당 군단 변경.
    AssignSector {
        /// 야전군.
        army: ArmyId,
        /// 접경 아군 칸.
        province: ProvinceId,
        /// 자동 배분으로 되돌리면 None.
        corps: Option<ArmyId>,
    },
    /// 현재 목록의 작전을 개시하거나 재개한다.
    Start {
        /// 군단.
        army: ArmyId,
    },
    /// 군에 지휘관을 앉힌다. `None`이면 비운다.
    SetCommander {
        /// 군.
        army: ArmyId,
        /// 지휘관.
        commander: Option<CommanderId>,
    },
    /// 이 조직의 명령만 지운다. 하위 부대에 직접 내린 명령은 보존한다.
    CancelOrders {
        /// 군.
        army: ArmyId,
    },
    /// 사단들의 소속을 바꾼다. 목록에서 자기 사단이 아닌 번호(그 사이에 소멸한 것도)는
    /// 건너뛴다.
    Assign {
        /// 옮길 사단.
        divisions: Vec<DivisionId>,
        /// 갈 곳.
        to: Membership,
    },
    /// 생산 시설이나 허브를 목표 레벨까지 짓는다. 자기 칸이 아닌 것은 건너뛴다.
    Build {
        /// 무엇을.
        facility: Build,
        /// 어디에. 여럿이면 저마다 일이 된다.
        provinces: Vec<ProvinceId>,
        /// 목표 레벨.
        level: u8,
    },
    /// 이웃한 칸을 차례로 잇는 길의 모든 변에 철도를 목표 레벨까지 놓는다.
    BuildRail {
        /// 지나는 칸.
        route: Vec<ProvinceId>,
        /// 목표 레벨. 이미 그만한 변은 건너뛴다.
        level: u8,
    },
    /// 허브가 있는 칸에서 사단을 만든다.
    Raise {
        /// 허브가 있는 칸.
        at: ProvinceId,
        /// 유닛 타입.
        unit_type: UnitTypeId,
        /// 들어갈 군단. 없으면 독립 사단이다.
        army: Option<ArmyId>,
        /// 몇 개를.
        count: u8,
    },
    /// 일을 멈추거나 이어 한다.
    PauseWorks {
        /// 일의 번호.
        works: Vec<WorkId>,
        /// 참이면 멈춘다.
        paused: bool,
    },
    /// 일을 거둔다. 시설의 진행량은 남고 창설의 진행량은 사라진다. 돌려받는 것은 없다.
    CancelWorks {
        /// 일의 번호.
        works: Vec<WorkId>,
    },
    /// 생산품을 받는 차례를 바꾼다.
    Prioritize {
        /// 무엇을.
        who: Claimant,
        /// 이것의 바로 앞으로. 없으면 맨 뒤로.
        before: Option<Claimant>,
    },
    /// 차례를 자동으로 되돌린다.
    ResetPriority {
        /// 따로 준 자리 하나만 거둔다. 없으면 모두 되돌린다.
        who: Option<Claimant>,
    },
    /// 항복한다. 되돌릴 수 없다(rules.md §10).
    Surrender,
}

/// 칸에 짓는 시설.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Build {
    /// 생산 시설.
    Factory,
    /// 보급 허브.
    Hub,
}

/// 사단이 들어갈 곳.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Membership {
    /// 어느 군단에도 들지 않는다.
    Independent,
    /// 있는 군단.
    Corps(ArmyId),
    /// 이 명령으로 새로 만드는 군단.
    New,
}

impl Order {
    /// 명령 로그에 쓰는 종류의 번호(persistence.md §3). 1은 이동이다.
    pub fn kind(&self) -> u8 {
        match self {
            Self::Move { .. } => 1,
            Self::Queue { .. } => 2,
            Self::Start { .. } => 3,
            Self::SetCommander { .. } => 4,
            Self::CancelOrders { .. } => 5,
            Self::Stop { .. } => 6,
            Self::Replace { .. } => 7,
            Self::MoveArmy { .. } => 8,
            Self::CreateField { .. } => 9,
            Self::DisbandField { .. } => 10,
            Self::AttachCorps { .. } => 11,
            Self::AssignSector { .. } => 12,
            Self::Assign { .. } => 13,
            Self::MoveNext { .. } => 14,
            Self::MoveArmyNext { .. } => 15,
            Self::Build { .. } => 16,
            Self::BuildRail { .. } => 17,
            Self::Raise { .. } => 18,
            Self::PauseWorks { .. } => 19,
            Self::CancelWorks { .. } => 20,
            Self::Prioritize { .. } => 21,
            Self::ResetPriority { .. } => 22,
            Self::Surrender => 23,
            Self::March { .. } => 24,
            Self::Halt { .. } => 25,
        }
    }

    /// 사단에 직접 내리는 이동인가.
    pub fn moves_a_division(&self) -> bool {
        matches!(
            self,
            Self::Move { .. } | Self::MoveNext { .. } | Self::March { .. } | Self::Halt { .. }
        )
    }

    /// 짓고 만드는 일과 생산품을 받는 차례를 바꾸는가.
    pub fn plans_works(&self) -> bool {
        matches!(
            self,
            Self::Build { .. }
                | Self::BuildRail { .. }
                | Self::Raise { .. }
                | Self::PauseWorks { .. }
                | Self::CancelWorks { .. }
                | Self::Prioritize { .. }
                | Self::ResetPriority { .. }
        )
    }

    /// 군단이나 야전군의 명령과 편성을 바꾸는가. 같은 틱에 먼저 접수한 것 위에서 검증한다.
    pub fn organizes(&self) -> bool {
        !self.moves_a_division() && !self.plans_works() && *self != Self::Surrender
    }

    /// 이미 있는 조직을 가리키는 명령이면 그 번호를 돌려준다.
    pub fn army(&self) -> Option<ArmyId> {
        match self {
            Self::Move { .. }
            | Self::MoveNext { .. }
            | Self::March { .. }
            | Self::Halt { .. }
            | Self::Surrender => None,
            Self::Build { .. }
            | Self::BuildRail { .. }
            | Self::Raise { .. }
            | Self::PauseWorks { .. }
            | Self::CancelWorks { .. }
            | Self::Prioritize { .. }
            | Self::ResetPriority { .. } => None,
            Self::Assign { to, .. } => match to {
                Membership::Corps(army) => Some(*army),
                Membership::Independent | Membership::New => None,
            },
            Self::Queue { army, .. }
            | Self::Replace { army, .. }
            | Self::MoveArmy { army, .. }
            | Self::MoveArmyNext { army, .. }
            | Self::CreateField { army }
            | Self::DisbandField { army }
            | Self::AttachCorps { army, .. }
            | Self::AssignSector { army, .. }
            | Self::Stop { army }
            | Self::Start { army }
            | Self::SetCommander { army, .. }
            | Self::CancelOrders { army } => Some(*army),
        }
    }
}

/// 명령을 거부한 이유. [`RejectReason::code`]가 와이어 프로토콜의 `RejectReason` 번호다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RejectReason {
    /// 잘못된 메시지 또는 입력 크기.
    Malformed,
    /// 사단이 없거나 이 진영의 것이 아니다. 둘을 일부러 구분하지 않는다(protocol.md §4).
    NotYourDivision,
    /// 사단이 후퇴 중이다.
    DivisionRetreating,
    /// 목적지 프로빈스가 없다.
    UnknownProvince,
    /// 목적지로 가는 경로가 없다.
    NoPath,
    /// 진영의 대기 명령이 상한을 넘었다. 엔진은 내지 않고 서버가 쓴다.
    QueueFull,
    /// 방이 아직 시작하지 않았다. 엔진은 내지 않고 서버가 쓴다.
    MatchNotStarted,
    /// 군이 없거나 이 진영의 것이 아니다. 둘을 일부러 구분하지 않는다(사단과 같은 까닭).
    NotYourArmy,
    /// 아군 접경 칸을 선택하지 않았다.
    InvalidLine,
    /// 지휘관 번호가 없다.
    UnknownCommander,
    /// 유효한 작전 대상을 지정하지 않았다.
    InvalidTarget,
    /// 후속 예약의 한도에 닿았다. 조직의 작전이나 우클릭으로 쌓은 목적지다.
    PlanFull,
    /// 수행하거나 수정할 작전이 없다.
    NoObjective,
    /// 지속 임무 뒤에 명령을 둘 수 없다.
    Persistent,
    /// 조직의 종류나 소속이 맞지 않는다.
    InvalidFormation,
    /// 등록할 번호가 달라졌거나 수정할 작전이 사라졌다.
    StaleOrder,
    /// 섬멸을 지정할 때와 유형 또는 영역이 달라졌다.
    TargetChanged,
    /// 진영의 군단이 이미 [`crate::Army::MAX_CORPS`]개다.
    CorpsFull,
    /// 자기가 통제하는 칸이 아니다.
    InvalidSite,
    /// 이미 그 레벨이거나, 없는 레벨이다.
    MaxLevel,
    /// 철도가 지날 칸이나 사단이 걸을 칸이 차례로 이웃하지 않는다.
    InvalidRoute,
    /// 가동 중인 자기 허브가 있는 칸이 아니다.
    NoHub,
    /// 일이나 차례의 자리가 이미 없다.
    UnknownWork,
    /// 벌여 둔 일이 [`crate::works::MAX_WORKS`]개다.
    WorksFull,
    /// 판이 끝났거나, 이 진영이 이미 졌다.
    MatchOver,
}

impl RejectReason {
    /// 와이어와 기록에 쓰는 번호.
    pub fn code(self) -> u8 {
        match self {
            Self::Malformed => 1,
            Self::NotYourDivision => 2,
            Self::DivisionRetreating => 3,
            Self::UnknownProvince => 4,
            Self::NoPath => 5,
            Self::QueueFull => 6,
            Self::MatchNotStarted => 7,
            Self::NotYourArmy => 8,
            Self::InvalidLine => 9,
            Self::UnknownCommander => 10,
            Self::InvalidTarget => 12,
            Self::PlanFull => 14,
            Self::NoObjective => 15,
            Self::Persistent => 16,
            Self::InvalidFormation => 17,
            Self::StaleOrder => 18,
            Self::TargetChanged => 19,
            Self::CorpsFull => 20,
            Self::InvalidSite => 21,
            Self::MaxLevel => 22,
            Self::InvalidRoute => 23,
            Self::NoHub => 24,
            Self::UnknownWork => 25,
            Self::WorksFull => 26,
            Self::MatchOver => 27,
        }
    }
}

impl fmt::Display for RejectReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            Self::Malformed => "MALFORMED",
            Self::NotYourDivision => "NOT_YOUR_DIVISION",
            Self::DivisionRetreating => "DIVISION_RETREATING",
            Self::UnknownProvince => "UNKNOWN_PROVINCE",
            Self::NoPath => "NO_PATH",
            Self::QueueFull => "QUEUE_FULL",
            Self::MatchNotStarted => "MATCH_NOT_STARTED",
            Self::NotYourArmy => "NOT_YOUR_ARMY",
            Self::InvalidLine => "INVALID_LINE",
            Self::UnknownCommander => "UNKNOWN_COMMANDER",
            Self::InvalidTarget => "INVALID_TARGET",
            Self::PlanFull => "PLAN_FULL",
            Self::NoObjective => "NO_OBJECTIVE",
            Self::Persistent => "PERSISTENT",
            Self::InvalidFormation => "INVALID_FORMATION",
            Self::StaleOrder => "STALE_ORDER",
            Self::TargetChanged => "TARGET_CHANGED",
            Self::CorpsFull => "CORPS_FULL",
            Self::InvalidSite => "INVALID_SITE",
            Self::MaxLevel => "MAX_LEVEL",
            Self::InvalidRoute => "INVALID_ROUTE",
            Self::NoHub => "NO_HUB",
            Self::UnknownWork => "UNKNOWN_WORK",
            Self::WorksFull => "WORKS_FULL",
            Self::MatchOver => "MATCH_OVER",
        };
        f.write_str(text)
    }
}

/// `step`이 적용하지 못한 명령.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rejection {
    /// `step`에 넘긴 명령 목록에서의 칸 번호.
    pub index: usize,
    /// 거부한 이유.
    pub reason: RejectReason,
}

/// 한 틱 동안 소멸한 사단과 그 자리.
///
/// 사단은 같은 틱에 움직이고 소멸할 수 있으므로, 어디서 죽었는지는 여기에만 남는다.
/// 뷰는 이것으로 보는 쪽이 볼 수 없던 죽음을 숨긴다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Death {
    /// 소멸한 사단.
    pub division: DivisionId,
    /// 소멸한 곳.
    pub location: ProvinceId,
}

/// 한 틱의 결과.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StepResult {
    /// 적용하지 못한 명령. 명령 순.
    pub rejections: Vec<Rejection>,
    /// 소멸했거나 진영이 져서 사라진 사단. 사단 번호 순.
    pub deaths: Vec<Death>,
    /// 분배 계산이 한도를 넘어 대체 답을 쓴 진영(economy.md §6). 보통은 비어 있고, 있으면
    /// 서버가 경고를 남긴다.
    pub approximated: Vec<FactionId>,
}
