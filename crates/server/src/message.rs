//! 방이 접속(세션)에 보내는 메시지와 오류 코드(protocol.md §3, §7).
//!
//! 방은 와이어의 형식을 모른다. 이 타입들로 보내고, 세션의 쓰기 태스크가 보내기 직전에
//! Protobuf로 바꾼다([`crate::wire`]).

use std::sync::Arc;
use std::time::Duration;

use sim::{CorpsRef, Defeat, DivisionId, FactionId, Order, Outcome, RejectReason};
use view::{Delta, View};

use crate::crew::{Handed, Place, SeatId};
use crate::maps::Map;
use crate::shelf::Kept;

/// 방의 단계(tick.md §3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// 진영을 고르며 기다린다. 틱이 돌지 않는다.
    Lobby,
    /// 시작했다.
    Running,
    /// 끝났다. 틱이 멈추고 명령을 받지 않는다.
    Ended,
}

impl Phase {
    /// `GET /api/match`에 쓰는 이름.
    pub fn name(self) -> &'static str {
        match self {
            Phase::Lobby => "LOBBY",
            Phase::Running => "RUNNING",
            Phase::Ended => "ENDED",
        }
    }
}

/// 프로토콜 오류의 코드. 와이어의 `ErrorCode`와 같다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorCode {
    /// 메시지를 해석할 수 없다.
    BadMessage,
    /// 프로토콜의 번호가 다르다.
    UnsupportedVersion,
    /// 없는 방이다.
    UnknownMatch,
    /// 없는 진영이다.
    UnknownFaction,
    /// 다른 접속이 잡고 있는 진영이다.
    FactionTaken,
    /// `Hello`를 먼저 보내야 한다.
    NotJoined,
    /// 호스트만 할 수 있다.
    NotHost,
    /// 범위 밖의 배속이다.
    InvalidSpeed,
    /// 범위 밖의 제한 시간이다.
    InvalidTimeLimit,
    /// 없는 지도이거나, 남이 연 방의 지도와 다르다.
    WrongScenario,
    /// 그 지도의 나라가 대기실의 사람보다 적다.
    TooManyPlayers,
    /// 지금은 대전을 시작할 수 없거나, 상대를 찾는 사람이 있는데 들어오려는 사람은 찾지 않는다.
    NoVersus,
    /// 송신 큐가 넘쳤다.
    SlowConsumer,
    /// 서버가 멈춘다.
    ServerShutdown,
    /// 함께 앉기를 청했는데 받아 주지 않았다.
    JoinRefused,
    /// 제 것이 아닌 것을 넘기려 했다.
    NotYourCharge,
}

/// 오류 메시지.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorMessage {
    /// 코드.
    pub code: ErrorCode,
    /// 사람이 읽는 설명(영어).
    pub message: String,
    /// 참이면 서버가 이 메시지 뒤에 연결을 닫는다.
    pub fatal: bool,
}

/// 참가자 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerInfo {
    /// 앉은 자리.
    pub place: Place,
    /// 이름.
    pub name: String,
    /// 자리에 없으면 어떻게 없는가.
    pub absence: Option<Absence>,
    /// 첫 판 따라 하기를 읽고 있는가. 대기실에서는 읽으려고 하는가다.
    pub reading: bool,
}

/// 참가자가 자리에 없는 모양. 스스로 나간 사람은 참가자가 아니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Absence {
    /// 연결은 닫히지 않았는데 한동안 소식이 없다. 컴퓨터가 멈췄거나, 느린 망에서 큰 것을 받고 있다.
    Silent,
    /// 연결이 끊겼고 기다려도 돌아오지 않았다. 자리는 비어 있어, 다른 사람이 앉을 수도 있다.
    Gone,
}

/// 무엇을 한 사람. 그때의 이름을 적어 둔다: 그 뒤에 나가거나 그 자리에 다른 사람이 앉을 수 있다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Person {
    /// 그때 앉아 있던 자리.
    pub place: Place,
    /// 이름.
    pub name: String,
}

/// 판이 멈춰 있는 까닭.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pause {
    /// 이 사람이 멈췄다.
    Player(Person),
    /// 지휘하는 사람이 모두 끊기거나 조용해서 서버가 멈췄다. 껐다 켠 판도 그렇다.
    Unattended,
    /// 판을 두고 있던 이 사람의 연결이 끊기거나 조용해져서 서버가 멈췄다. 남은 사람이 기다릴지 이어 갈지 정한다.
    Lost(Person),
    /// 여럿이 하는 판에 첫 판 따라 하기를 읽는 사람이 있어서 서버가 멈춘 채 시작했다. 누가 아직 읽는지는 참가자의 목록에 있다.
    Reading,
}

/// 방의 상태(`MatchStatus`). 바뀔 때마다 모두에게 보낸다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    /// 이 판의 지도. 시나리오의 이름이다.
    pub scenario: String,
    /// 단계.
    pub phase: Phase,
    /// 멈춰 있으면 그 까닭. 흐르거나 시작하기 전이면 `None`이다.
    pub paused: Option<Pause>,
    /// 마지막으로 판을 다시 흐르게 한 사람. 그런 적이 없거나 지금 멈춰 있으면 `None`이다.
    pub resumed_by: Option<Person>,
    /// 배속(1부터).
    pub speed: u32,
    /// 이 배속을 고른 사람. 판을 여는 배속 그대로면 `None`이다. 호스트의 이름으로 대신하지 못한다: 배속을 바꾼 호스트가
    /// 바로 나가면 다음 상태의 호스트는 다른 사람이다.
    pub speed_by: Option<Person>,
    /// 지금 틱.
    pub tick: u64,
    /// 호스트의 자리. 아무도 없으면 `None`이다.
    pub host: Option<Place>,
    /// 참가자. 진영 번호 순이고, 한 진영 안에서는 자리 순이다. 시작한 판에서는 연결이 끊긴 사람도 남아 있다. 상대는 들지 않는다.
    pub players: Vec<PlayerInfo>,
    /// 대기실에서: 시작할 때 비어 있는 진영을 상대가 맡는가.
    pub fill: bool,
    /// 상대가 맡은 진영. 번호 순이고, 모두에게 공개다.
    pub opponents: Vec<FactionId>,
    /// 진 진영과 그 까닭, 남은 땅이 간 곳. 진영 번호 순.
    pub defeats: Vec<(FactionId, Defeat)>,
    /// 끝난 판의 결과. 끝나기 전에는 `None`이다.
    pub result: Option<MatchResult>,
    /// 이 판의 제한 시간(틱). 대기실에서 호스트가 바꾼다. 없으면 시간으로는 끝나지 않는다.
    pub time_limit: Option<u64>,
    /// 들어올 자리가 없어 접속 화면에서 기다리는 사람이 있는가. 새 판을 열면 들어올 수 있을 때만이다.
    pub newcomer: bool,
    /// 대기실에서 대전의 상대를 찾고 있으면 그 남은 시간. 시간이 가는 것만으로는 다시 보내지 않는다.
    pub search_left: Option<Duration>,
}

/// 끝난 판의 결과. 상대의 생산량과 잃은 사단의 수는 여기서 처음 보인다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchResult {
    /// 이긴 진영과 진영마다의 생산량.
    pub outcome: Outcome,
    /// 진영마다 싸우다 잃은 사단의 수. 진영 번호 순.
    pub lost: Vec<u32>,
    /// 호스트가 끝냈는가. 판정은 제한 시간이 다 된 것과 같다.
    pub stopped: bool,
}

/// 한 나라를 여럿이 맡을 때, 누가 무엇을 맡았는가(party-plan.md §5.3). 그 나라 사람에게만 보낸다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Charges {
    /// 어느 틱의 표인가. 마지막으로 보낸 뷰보다 뒤의 틱이면 곧이어 보낼 델타의 것이다.
    pub tick: u64,
    /// 자리. 번호 순.
    pub seats: Vec<SeatInfo>,
    /// 총사령관.
    pub commander: SeatId,
    /// 총사령관이 임명한 인사참모.
    pub personnel: Option<SeatId>,
    /// 지금 총사령관의 일을 하는 사람.
    pub acting_commander: SeatId,
    /// 지금 누가 무엇을 맡을지 정하는 사람.
    pub acting_personnel: SeatId,
    /// 생산과 보급을 맡은 사람.
    pub works: SeatId,
    /// 군단마다 맡은 사람.
    pub corps: Vec<(CorpsRef, SeatId)>,
    /// 군단에 들지 않은 사단마다 맡은 사람.
    pub divisions: Vec<(DivisionId, SeatId)>,
    /// 접수한 뒤 아직 틱에 반영하지 않은 이 나라의 명령 전부. 접수한 차례다.
    pub pending_commands: Vec<Order>,
}

/// 한 나라의 자리 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeatInfo {
    /// 번호.
    pub seat: SeatId,
    /// 지금 앉았거나 마지막으로 앉은 사람의 이름.
    pub name: String,
    /// 지금 앉아 있는가.
    pub present: bool,
}

/// 함께 앉겠다고 청한 사람.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinRequest {
    /// 청의 번호.
    pub request: u32,
    /// 이름.
    pub name: String,
    /// 앉게 될 자리가 아직 자리를 비운 사람의 것이면 그 자리. 이름이 같은 제자리이거나, 다른 자리가 없어 내주는 남의 자리다.
    pub seat_of: Option<SeatId>,
}

/// 맡은 것이 넘어갔다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandedOver {
    /// 누가 넘겼는가. 가진 사람이거나, 나눠 주는 사람이다.
    pub by: SeatId,
    /// 누구의 것이었는가.
    pub from: SeatId,
    /// 누가 받았는가.
    pub to: SeatId,
    /// 무엇이 넘어갔는가.
    pub what: Handed,
    /// 받는 이가 자리를 비운 동안의 일인가. 돌아온 사람에게 보내는 것만 참이다.
    pub away: bool,
}

/// 방이 세션 하나에 보내는 것.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outgoing {
    /// 접속 승인. 새 판이 열리거나, 지도나 나라가 바뀌었을 때도 보낸다.
    Welcome {
        /// 이 판의 지도. 세션이 그 정적 데이터를 붙여 보낸다.
        map: Arc<Map>,
        /// 앉은 자리.
        place: Place,
        /// 다시 접속할 때 쓰는 토큰.
        token: String,
        /// 방의 상태.
        status: Status,
        /// 어느 판인가. 새 판이 열리면 바뀌고, 다시 접속하거나 복구한 같은 판에서는 그대로다.
        match_key: String,
        /// 접수한 뒤 아직 틱에 반영하지 않은 자기 진영의 명령 전부. 접수한 차례다.
        pending_commands: Vec<sim::Order>,
        /// 이 판에서 이 자리가 마지막으로 맡긴 계획.
        kept_plans: Option<Kept>,
    },
    /// 보이는 것 전체. 접속 직후에, 그리고 보이는 것의 범위가 달라질 때.
    Snapshot {
        /// 뷰.
        view: View,
        /// 안개 없는 전체 지도인가. 그러면 다음 스냅샷까지의 델타도 그렇다.
        whole: bool,
    },
    /// 직전 틱과의 차이. 틱마다.
    Delta(Delta),
    /// 명령의 결과.
    CommandResult {
        /// 클라이언트가 붙인 번호.
        seq: u32,
        /// 받았으면 `Ok`, 거부했으면 그 이유.
        result: Result<(), RejectReason>,
        /// 적용하는(또는 거부한) 틱.
        apply_tick: u64,
    },
    /// 방의 상태.
    Status(Status),
    /// 누가 무엇을 맡았는가.
    Charges(Charges),
    /// 같은 나라를 맡은 다른 사람이 마지막으로 맡긴 계획. 서버는 읽지 않는다.
    PartnerPlans {
        /// 그 사람의 자리.
        seat: SeatId,
        /// 계획.
        plans: Arc<[u8]>,
    },
    /// 함께 앉겠다고 청하고 기다리는 사람들. 받을지 정하는 사람에게만 보낸다.
    JoinRequests(Vec<JoinRequest>),
    /// 맡은 것이 넘어갔다.
    HandedOver {
        /// 무엇이 누구에게서 누구에게.
        news: HandedOver,
        /// 이 접속에 말한 것 가운데 몇 번째인가. 1부터다. 와이어에는 싣지 않고, 닿았는지를 알 때 쓴다
        /// ([`crate::room::Event::HeardHandOver`]).
        nth: u32,
    },
    /// 오류.
    Error(ErrorMessage),
}
