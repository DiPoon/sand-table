//! 명령과 그 결과(protocol.md §4, tick.md §4).

use alloc::vec::Vec;
use core::fmt;

use crate::id::{
    CommanderId, CorpsRef, DivisionId, FactionId, ProvinceId, SendId, UnitTypeId, WorkId,
};
use crate::works::ByList;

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
/// 모두 한 번 하고 끝나는 명령이다. 서버는 계획을 모르고 길을 찾지 않으므로, 명령 하나를 집행하는 데는
/// 칸과 그 이웃만 보면 된다. 전선이나 섬멸 같은 작전은 보내는 쪽의 참모가 이것으로 바꿔 낸다
/// (operations.md).
///
/// 종류마다 필요한 데이터가 다르므로 데이터가 딸린 `enum`으로 둔다. 종류를 더하면
/// `match`가 그 종류를 다루지 않는 곳마다 컴파일 오류가 나서 처리를 빠뜨리지 않는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Order {
    /// 사단이 걸을 길을 준다. 하던 이동은 이것으로 바뀐다(rules.md §1).
    ///
    /// 길은 보내는 쪽이 정한다. 서버는 칸이 차례로 이웃하는지와 길이만 본다.
    March {
        /// 보낼 사단.
        division: DivisionId,
        /// 차례로 지날 칸. 맨 앞은 지금 있는 칸의 이웃이고, [`MAX_PATH`]칸까지다. 그 사이에 들어선 칸이 맨
        /// 앞이면 그 칸은 떼고 받는다.
        path: Vec<ProvinceId>,
        /// 첫 걸음을 처음부터 걷는가. 거짓이면 첫 칸이 지금 향하던 칸과 같을 때 걸어온 만큼을 잇는다.
        afresh: bool,
    },
    /// 사단을 세운다. 적 칸에서 싸우고 있으면 그 칸을 계속 치라는 뜻이다.
    Halt {
        /// 세울 사단.
        division: DivisionId,
    },
    /// 군단에 군단장을 앉힌다. `None`이면 비운다.
    SetCommander {
        /// 군단.
        army: CorpsRef,
        /// 군단장.
        commander: Option<CommanderId>,
    },
    /// 군단을 해체한다. 남은 사단과 그 군단에 넣으려고 만들던 사단은 군단 없이 남고, 군단장은 풀려난다.
    DissolveCorps {
        /// 군단.
        army: CorpsRef,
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
        /// 자동 생산 목록이 냈으면 그 표지.
        by: Option<ByList>,
    },
    /// 이웃한 칸을 차례로 잇는 길의 모든 변에 철도를 목표 레벨까지 놓는다.
    BuildRail {
        /// 지나는 칸.
        route: Vec<ProvinceId>,
        /// 목표 레벨. 이미 그만한 변은 건너뛴다.
        level: u8,
        /// 자동 생산 목록이 냈으면 그 표지.
        by: Option<ByList>,
    },
    /// 허브가 있는 칸에서 사단을 만든다.
    Raise {
        /// 허브가 있는 칸.
        at: ProvinceId,
        /// 유닛 타입.
        unit_type: UnitTypeId,
        /// 들어갈 군단. 없으면 독립 사단이다.
        army: Option<CorpsRef>,
        /// 몇 개를.
        count: u8,
        /// 자동 생산 목록이 냈으면 그 표지.
        by: Option<ByList>,
    },
    /// 일을 멈추거나 이어 한다.
    PauseWorks {
        /// 일의 번호.
        works: Vec<WorkId>,
        /// 참이면 멈춘다.
        paused: bool,
        /// 자동 생산 목록이 냈으면 그 표지.
        by: Option<ByList>,
    },
    /// 일을 거둔다. 시설의 진행량은 남고 창설의 진행량은 사라진다. 돌려받는 것은 없다.
    CancelWorks {
        /// 일의 번호.
        works: Vec<WorkId>,
        /// 자동 생산 목록이 냈으면 그 표지.
        by: Option<ByList>,
    },
    /// 시설을 철거한다. 자기 칸이 아니거나 그 시설이 없는 칸은 건너뛴다(economy.md §2).
    Demolish {
        /// 무엇을.
        facility: Build,
        /// 어디의 것을.
        provinces: Vec<ProvinceId>,
    },
    /// 이웃한 칸을 차례로 잇는 길의 철도를 철거한다. 철도가 없는 변은 건너뛴다.
    DemolishRail {
        /// 지나는 칸.
        route: Vec<ProvinceId>,
    },
    /// 길의 첫 칸의 재고를 마지막 칸으로 보낸다(economy.md §4).
    ///
    /// 길은 보내는 쪽이 정한다. 서버는 칸이 차례로 이웃하는지와 길이, 그리고 바다를 지나면 양 끝만 땅인지를 본다: 배는
    /// 항구에서 떠나 항구에 내린다(rules.md §11.4).
    Send {
        /// 차례로 지날 칸. 떠나는 칸과 받는 칸이 든다.
        path: Vec<ProvinceId>,
        /// 보낼 양(1,000분의 1 단위).
        amount: i64,
    },
    /// 걸어 둔 보내기를 거둔다. 이미 옮긴 것은 돌아오지 않는다.
    CancelSends {
        /// 보내기의 번호.
        sends: Vec<SendId>,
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
    Corps(CorpsRef),
    /// 이 명령으로 새로 만드는 군단.
    New,
}

impl Order {
    /// 명령 로그에 쓰는 종류의 번호(persistence.md §3).
    ///
    /// 빠진 번호는 없어진 명령의 것이고 다시 쓰지 않는다: 1~3, 5~12, 14, 15는 버전 10에서 없어진, 목적지로
    /// 보내는 이동과 작전이고, 21과 22는 버전 12에서 없어진 받는 차례다.
    pub fn kind(&self) -> u8 {
        match self {
            Self::SetCommander { .. } => 4,
            Self::Assign { .. } => 13,
            Self::Build { .. } => 16,
            Self::BuildRail { .. } => 17,
            Self::Raise { .. } => 18,
            Self::PauseWorks { .. } => 19,
            Self::CancelWorks { .. } => 20,
            Self::Surrender => 23,
            Self::March { .. } => 24,
            Self::Halt { .. } => 25,
            Self::Send { .. } => 26,
            Self::CancelSends { .. } => 27,
            Self::Demolish { .. } => 28,
            Self::DemolishRail { .. } => 29,
            Self::DissolveCorps { .. } => 30,
        }
    }

    /// 사단에 직접 내리는 명령이면 그 사단. 같은 사단에게 한 틱에 여럿을 내리면 마지막 것만 뜻이
    /// 있으므로, 방은 앞선 것을 버린다(tick.md §4).
    pub fn division(&self) -> Option<DivisionId> {
        match self {
            Self::March { division, .. } | Self::Halt { division } => Some(*division),
            _ => None,
        }
    }

    /// 짓고 만들고 철거하는 일을 바꾸는가.
    pub fn plans_works(&self) -> bool {
        matches!(
            self,
            Self::Build { .. }
                | Self::BuildRail { .. }
                | Self::Raise { .. }
                | Self::PauseWorks { .. }
                | Self::CancelWorks { .. }
                | Self::Demolish { .. }
                | Self::DemolishRail { .. }
        )
    }

    /// 보내기를 걸거나 거두는가.
    pub fn ships(&self) -> bool {
        matches!(self, Self::Send { .. } | Self::CancelSends { .. })
    }

    /// 군단의 편성이나 군단장을 바꾸는가. 같은 틱에 먼저 접수한 것 위에서 검증한다.
    pub fn organizes(&self) -> bool {
        matches!(
            self,
            Self::SetCommander { .. } | Self::Assign { .. } | Self::DissolveCorps { .. }
        )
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
    /// 길에 없는 프로빈스가 들어 있다.
    UnknownProvince,
    /// 진영의 대기 명령이 상한을 넘었다. 엔진은 내지 않고 서버가 쓴다.
    QueueFull,
    /// 방이 아직 시작하지 않았다. 엔진은 내지 않고 서버가 쓴다.
    MatchNotStarted,
    /// 군단이 없거나 이 진영의 것이 아니다. 둘을 일부러 구분하지 않는다(사단과 같은 까닭).
    NotYourArmy,
    /// 지휘관 번호가 없다.
    UnknownCommander,
    /// 진영의 군단이 이미 [`crate::Army::MAX_CORPS`]개다.
    CorpsFull,
    /// 자기가 통제하는 칸이 아니다.
    InvalidSite,
    /// 이미 그 레벨이거나, 없는 레벨이다.
    MaxLevel,
    /// 철도나 보내기가 지날 칸, 사단이 걸을 칸이 차례로 이웃하지 않는다. 보내기가 같은 칸을 두 번 지나거나
    /// 바다와 땅을 섞어 지나도 이것이다.
    InvalidRoute,
    /// 가동 중인 자기 허브가 있는 칸이 아니다.
    NoHub,
    /// 군함을 만들라는 허브가 항구가 아니다: 바다에 닿아 있지 않거나, 다른 바다로 나갈 수 없는 막힌 바다에만 닿아 있다.
    NoPort,
    /// 일이 이미 없다.
    UnknownWork,
    /// 벌여 둔 일이 [`crate::works::MAX_WORKS`]개다.
    WorksFull,
    /// 판이 끝났거나, 이 진영이 이미 졌다.
    MatchOver,
    /// 걸어 둔 보내기가 [`crate::EconomyRules::max_sends`]개다.
    SendsFull,
    /// 거둘 보내기가 이미 없다.
    UnknownSend,
    /// 명령이 보고 있던 것이 이제 다른 것이다: 그 번호의 군단이 해체되고 새로 만들어졌다. 다른 판을 보고 낸
    /// 명령을 거부할 때 서버도 쓴다.
    Stale,
    /// 이 진영의 것이지만, 진영을 함께 맡은 다른 사람이 맡은 것이다. 엔진은 누가 무엇을 맡았는지 모르므로 내지 않고
    /// 서버가 쓴다.
    NotYourCharge,
}

impl RejectReason {
    /// 와이어에 쓰는 번호. 빠진 번호 가운데 5, 9, 12, 14~18은 참모가 계획을 고치지 못한 까닭에 쓴다
    /// (operations.md §8).
    pub fn code(self) -> u8 {
        match self {
            Self::Malformed => 1,
            Self::NotYourDivision => 2,
            Self::DivisionRetreating => 3,
            Self::UnknownProvince => 4,
            Self::QueueFull => 6,
            Self::MatchNotStarted => 7,
            Self::NotYourArmy => 8,
            Self::UnknownCommander => 10,
            Self::CorpsFull => 20,
            Self::InvalidSite => 21,
            Self::MaxLevel => 22,
            Self::InvalidRoute => 23,
            Self::NoHub => 24,
            Self::UnknownWork => 25,
            Self::WorksFull => 26,
            Self::MatchOver => 27,
            Self::SendsFull => 28,
            Self::UnknownSend => 29,
            Self::Stale => 30,
            Self::NoPort => 31,
            Self::NotYourCharge => 32,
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
            Self::QueueFull => "QUEUE_FULL",
            Self::MatchNotStarted => "MATCH_NOT_STARTED",
            Self::NotYourArmy => "NOT_YOUR_ARMY",
            Self::UnknownCommander => "UNKNOWN_COMMANDER",
            Self::CorpsFull => "CORPS_FULL",
            Self::InvalidSite => "INVALID_SITE",
            Self::MaxLevel => "MAX_LEVEL",
            Self::InvalidRoute => "INVALID_ROUTE",
            Self::NoHub => "NO_HUB",
            Self::NoPort => "NO_PORT",
            Self::UnknownWork => "UNKNOWN_WORK",
            Self::WorksFull => "WORKS_FULL",
            Self::MatchOver => "MATCH_OVER",
            Self::SendsFull => "SENDS_FULL",
            Self::UnknownSend => "UNKNOWN_SEND",
            Self::Stale => "STALE",
            Self::NotYourCharge => "NOT_YOUR_CHARGE",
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
}
