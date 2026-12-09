//! 명령과 그 결과(protocol.md §4, tick.md §4).

use alloc::vec::Vec;
use core::fmt;

use crate::id::{DivisionId, FactionId, ProvinceId};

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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    /// 사단을 목적지로 보낸다. 경로는 엔진이 찾는다. 목적지가 지금 위치면 멈춘다.
    Move {
        /// 보낼 사단.
        division: DivisionId,
        /// 목적지.
        destination: ProvinceId,
    },
}

/// 명령을 거부한 이유. [`RejectReason::code`]가 와이어 프로토콜의 `RejectReason` 번호다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RejectReason {
    /// 메시지를 해석할 수 없다. 엔진은 내지 않고 서버가 쓴다.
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
