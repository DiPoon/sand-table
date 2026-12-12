//! 명령과 그 결과(protocol.md §4, tick.md §4).

use alloc::vec::Vec;
use core::fmt;

use crate::id::{ArmyId, CommanderId, DivisionId, FactionId, ProvinceId};
use crate::state::{Execution, Mode, Stage};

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
/// 작전 명령(군에 내리는 것)은 그 군의 그 선 **전체**를 싣는다. 고친 부분만 보내지 않는다.
/// 그래서 아직 적용되지 않은 앞선 명령에 기대는 검증이 없다(operations-plan.md §5.12).
/// 목록을 들고 있어 복사가 싸지 않으므로 `Copy`가 아니다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Order {
    /// 사단을 목적지로 보낸다. 경로는 엔진이 찾는다. 목적지가 지금 위치면 멈춘다.
    Move {
        /// 보낼 사단.
        division: DivisionId,
        /// 목적지.
        destination: ProvinceId,
    },
    /// 군의 전선을 이 프로빈스들로 바꾼다. 비어 있으면 지운다. 접촉 프로빈스가 아닌 것은
    /// 거부하지 않고 적용할 때 걸러 낸다(§5.2).
    SetFrontLine {
        /// 군.
        army: ArmyId,
        /// 전선에 둘 프로빈스. 순서는 상관없다.
        provinces: Vec<ProvinceId>,
    },
    /// 군의 단계(공세선과 지역 점령) 전부를 이것으로 바꾼다. 비어 있으면 모두 지운다.
    /// 와이어의 이름을 따라 이름이 "공세선"이다(attack-lines-plan.md 제안 29).
    SetOffensiveLines {
        /// 군.
        army: ArmyId,
        /// 단계들. 맨 앞이 먼저 할 것이다.
        lines: Vec<Stage>,
    },
    /// 군의 물러날 선을 이 줄로 바꾼다. 비어 있으면 지운다.
    SetFallbackLine {
        /// 군.
        army: ArmyId,
        /// 그은 순서의 프로빈스.
        provinces: Vec<ProvinceId>,
    },
    /// 군의 실행과 실행 방식을 정한다.
    SetExecution {
        /// 군.
        army: ArmyId,
        /// 할 일.
        executing: Execution,
        /// 실행 방식.
        mode: Mode,
    },
    /// 군에 지휘관을 앉힌다. `None`이면 비운다.
    SetCommander {
        /// 군.
        army: ArmyId,
        /// 지휘관.
        commander: Option<CommanderId>,
    },
    /// 전부 취소(attack-lines-plan.md §5.8): 군의 선과 단계를 모두 지우고, 지연이 끝나면 그
    /// 군의 사단을 모두 멈춘다.
    CancelOrders {
        /// 군.
        army: ArmyId,
    },
}

impl Order {
    /// 와이어 기록과 명령 로그에 쓰는 종류의 번호(persistence.md §3). 1은 이동이다.
    pub fn kind(&self) -> u8 {
        match self {
            Self::Move { .. } => 1,
            Self::SetFrontLine { .. } => 2,
            Self::SetOffensiveLines { .. } => 3,
            Self::SetFallbackLine { .. } => 4,
            Self::SetExecution { .. } => 5,
            Self::SetCommander { .. } => 6,
            Self::CancelOrders { .. } => 7,
        }
    }

    /// 이 명령이 가리키는 군. 사단에 내리는 명령이면 `None`이다.
    pub fn army(&self) -> Option<ArmyId> {
        match self {
            Self::Move { .. } => None,
            Self::SetFrontLine { army, .. }
            | Self::SetOffensiveLines { army, .. }
            | Self::SetFallbackLine { army, .. }
            | Self::SetExecution { army, .. }
            | Self::SetCommander { army, .. }
            | Self::CancelOrders { army } => Some(*army),
        }
    }
}

/// 명령을 거부한 이유. [`RejectReason::code`]가 와이어 프로토콜의 `RejectReason` 번호다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RejectReason {
    /// 메시지를 해석할 수 없다. 서버가 쓰고, 엔진은 선이 너무 길거나 공세선이 너무 많을 때
    /// 쓴다(operations-plan.md §5.12).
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
    /// 선에 들어갈 수 없는 프로빈스가 있거나, 전선이나 물러날 선에 같은 프로빈스가 두 번
    /// 있거나, 공세선의 이웃한 두 칸이 지도에서 이웃하지 않는다.
    InvalidLine,
    /// 지휘관 번호가 없다.
    UnknownCommander,
    /// 공세선의 끝이 전선이나 지도의 끝과 이어지지 않는다(attack-lines-plan.md §5.3).
    OpenLine,
    /// 끊길 땅으로 지목한 땅이 걸어 둔 공세가 끝나도 갇히지 않는다(§5.3). 지목한 뒤에 가둘
    /// 공세선이 바뀌었을 때다.
    NotTrapped,
    /// 지역 점령으로 지목한 땅의 어느 칸도 우리 땅과 맞닿지 않는다(§5.3).
    OutOfReach,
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
            Self::OpenLine => 11,
            Self::NotTrapped => 12,
            Self::OutOfReach => 13,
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
            Self::OpenLine => "OPEN_LINE",
            Self::NotTrapped => "NOT_TRAPPED",
            Self::OutOfReach => "OUT_OF_REACH",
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
