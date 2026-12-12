//! 명령과 그 결과(protocol.md §4, tick.md §4).

use alloc::vec::Vec;
use core::fmt;

use crate::id::{ArmyId, CommanderId, DivisionId, FactionId, ProvinceId};
use crate::state::Task;

/// 진영 하나가 내린 명령.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    /// 명령을 낸 진영. 방이 접속에서 알아낸 값이고, 메시지에 적힌 값이 아니다.
    pub faction: FactionId,
    /// 무엇을 하라는가.
    pub order: Order,
}

/// 명령의 내용.
///
/// 종류마다 필요한 데이터가 다르므로 데이터가 딸린 `enum`으로 둔다. 종류를 더하면
/// `match`가 그 종류를 다루지 않는 곳마다 컴파일 오류가 나서 처리를 빠뜨리지 않는다.
///
/// 작전 목록에는 명령 하나를 덧붙이거나 전체를 지울 수 있다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Order {
    /// 사단을 목적지로 보낸다. 경로는 엔진이 찾는다. 목적지가 지금 위치면 멈춘다.
    Move {
        /// 보낼 사단.
        division: DivisionId,
        /// 목적지.
        destination: ProvinceId,
    },
    /// 군단의 현재 작전 뒤에 명령을 하나 등록한다.
    Queue {
        /// 군단.
        army: ArmyId,
        /// 등록할 명령.
        task: Task,
    },
    /// 현재 목록의 점령 작전을 개시한다.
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
    /// 유지 임무와 전체 작전, 사단 이동을 즉시 지운다. 전술적 후퇴는 계속한다.
    CancelOrders {
        /// 군.
        army: ArmyId,
    },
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
        }
    }

    /// 군단에 내린 명령이면 그 번호를 돌려준다.
    pub fn army(&self) -> Option<ArmyId> {
        match self {
            Self::Move { .. } => None,
            Self::Queue { army, .. }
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
    /// 전선이 끊어졌거나 중복 또는 통행할 수 없는 칸이 있다.
    InvalidLine,
    /// 지휘관 번호가 없다.
    UnknownCommander,
    /// 집결지나 전선이 아군 영토가 아니다.
    NotFriendly,
    /// 점령할 수 없는 칸을 지정했다.
    InvalidTarget,
    /// 점령 목표 중 담당 전선과 연결되지 않은 구역이 있다.
    OutOfReach,
    /// 군단별 후속 예약 한도에 닿았다.
    PlanFull,
    /// 실행할 점령 명령이 없다.
    NoObjective,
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
            Self::NotFriendly => 11,
            Self::InvalidTarget => 12,
            Self::OutOfReach => 13,
            Self::PlanFull => 14,
            Self::NoObjective => 15,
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
            Self::NotFriendly => "NOT_FRIENDLY",
            Self::InvalidTarget => "INVALID_TARGET",
            Self::OutOfReach => "OUT_OF_REACH",
            Self::PlanFull => "PLAN_FULL",
            Self::NoObjective => "NO_OBJECTIVE",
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
    /// 소멸한 사단. 사단 번호 순.
    pub deaths: Vec<Death>,
}
