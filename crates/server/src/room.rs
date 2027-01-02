//! 방 하나: 상태, 명령 큐, 대기실, 접속한 참가자(tick.md §1~§4, protocol.md §2, §4, §6).
//!
//! [`Room`]은 동기 코드다. 시계도 채널을 기다리는 일도 없다. 무엇을 언제 부르는지는
//! `room_loop` 모듈이 정하고, 이 파일은 "부르면 무엇이 바뀌는가"만 다룬다. 그래서 테스트가
//! 런타임 없이 `tick`과 `handle`을 바로 부를 수 있다.
//!
//! 방은 참가자에게 메시지를 보낼 때 기다리지 않는다(`Room::send`). 송신 큐가 가득 찬
//! 참가자는 기다리는 대신 끊는다. 느린 클라이언트 하나가 틱 루프를 멈추게 할 수 없다.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use opponent::{Policy, Written};
use persist::{Header, LimitFrom, PersistError, Tape};
use sim::{Command, Defeat, Engine, FactionId, Order, RejectReason, SIM_VERSION, State, World};
use tokio::sync::{OwnedSemaphorePermit, mpsc, oneshot, watch};
use view::{Delta, View};

use crate::crew::{CrewRecord, Handed, Place, SeatId};
use crate::film::{Ask, Film, Reel, Source, Watched};
use crate::maps::{Map, Maps};
use crate::message::{
    Absence, ErrorCode, ErrorMessage, MatchResult, Outgoing, Pause, Person, Phase, PlayerInfo,
    Status,
};
use crate::nation::{Caller, Departed, Nation, Player, Seat, Seated, Turn, Unread, seat_people};
use crate::outbox::Outbox;
use crate::seat::News;
use crate::shelf::{File, Kept, Shelf};
use crate::sight::Sight;
use crate::storage::{BeforeVersus, OpenError, RecoveryNotes, Storage, saved_scenario};

mod party;

/// 사람 하나가 쌓아 둘 수 있는 대기 명령의 수(tick.md §4). 사단에 직접 내리는 명령은 세지 않는다. 한 나라를 여럿이 맡아도
/// 저마다 세므로, 한 사람이 다 써서 친구의 명령이 막히는 일이 없다.
const MAX_QUEUED: usize = 256;
/// 한 사람이 한 틱에 낼 수 있는, 거부된 것까지 센 명령의 수. 거부될 것을 쏟아부어 서버에 검사만 시키지 못한다.
const MAX_TRIED: usize = 2 * MAX_QUEUED;

/// 맡아 두는 계획 하나의 가장 큰 크기(protocol.md §3). 이보다 큰 것을 보내면 끊는다.
pub const MOST_KEPT: usize = 256 << 10;

/// 틱의 소요 시간을 몇 틱마다 로그로 요약하는가.
const STATS_EVERY: u32 = 500;

/// 고를 수 있는 가장 긴 제한 시간(틱). 시나리오에 적을 수 있는 값과 같다.
const MAX_TIME_LIMIT: u64 = 1_000_000;

/// 방을 여는 설정.
#[derive(Debug)]
pub struct RoomConfig {
    /// 방의 이름.
    pub id: String,
    /// 고를 수 있는 지도들. 새 방은 그 첫 지도로, 있는 방은 로그에 적힌 지도로 연다.
    pub maps: Arc<Maps>,
    /// 새 판의 시드. 있는 판은 로그의 시드를 쓴다.
    pub seed: u64,
    /// 로그와 스냅샷을 두는 방의 디렉토리. `None`이면 파일에 남기지 않는다.
    pub dir: Option<PathBuf>,
    /// 몇 틱마다 상태 해시를 로그에 남기는가.
    pub hash_interval: u64,
    /// 몇 틱마다 스냅샷을 남기는가. `hash_interval`의 배수.
    pub snapshot_interval: u64,
    /// 배속마다의 틱 간격. 첫 칸이 배속 1이다.
    pub speeds: Vec<Duration>,
    /// 빈 진영을 상대가 맡는가의 처음 값. 호스트가 대기실에서 바꿀 수 있다.
    pub fill: bool,
    /// 대전의 상대를 찾는 시간. 0이면 찾지 않고 바로 상대가 맡는다.
    pub search: Duration,
}

/// 접속 하나를 가리키는 번호. 서버가 접속마다 새로 붙인다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct ClientId(pub u64);

/// 세션이 방에 보내는 일.
#[derive(Debug)]
pub enum Event {
    /// 진영을 잡는다(`Hello`).
    Join {
        /// 접속.
        client: ClientId,
        /// 참가자의 이름.
        name: String,
        /// 잡으려는 진영의 키.
        faction: Box<str>,
        /// 다시 접속할 때의 토큰. 처음이면 빈 문자열.
        token: String,
        /// 그 나라를 누가 맡고 있으면, 함께 앉기를 청하고 기다리는가.
        beside: bool,
        /// 그 진영이 있는 지도. `None`이면 방의 지금 지도다. 아무도 없는 대기실이나 끝난 판이면 이 지도로 새로 연다.
        /// `faction`처럼 `String`보다 작은 `Box<str>`에 담는다: 이 열거형의 크기는 가장 큰 일이 정한다.
        scenario: Option<Box<str>>,
        /// 대전의 상대를 찾는가. 그러면 진영과 지도는 보지 않는다.
        versus: bool,
        /// 이 접속의 송신 큐. 방이 버리면 세션의 쓰기 태스크가 연결을 닫는다.
        outbox: Outbox,
        /// 송신 큐가 넘쳐 끊을 때, 그 이유를 큐 밖으로 알리는 통로.
        dropped: oneshot::Sender<ErrorMessage>,
    },
    /// 연결이 끊겼다.
    Leave {
        /// 접속.
        client: ClientId,
    },
    /// 스스로 나간다. 끊긴 사람과 달리 돌아오기를 기다리며 판을 멈추지 않는다.
    Quit {
        /// 접속.
        client: ClientId,
    },
    /// 접속의 `Welcome`이 클라이언트에 닿았다.
    Welcomed {
        /// 접속.
        client: ClientId,
    },
    /// 접속에 보낸 [`Outgoing::HandedOver`]가 `nth`번째 것까지 클라이언트에 닿았다. 같은 말이 여러 번 온다: 소식을
    /// 쓴 바로 뒤의 ping에 한 번, 그 뒤로는 1초마다 가는 ping에 한 번씩.
    HeardHandOver {
        /// 접속.
        client: ClientId,
        /// 마지막으로 닿은 것의 번호.
        nth: u32,
        /// 1초마다 가는 ping에 대한 답인가.
        regular: bool,
    },
    /// 연결은 닫히지 않았는데 한동안 소식이 없거나(`quiet`), 다시 소식이 왔다.
    Quiet {
        /// 접속.
        client: ClientId,
        /// 조용한가.
        quiet: bool,
    },
    /// 명령. 해석할 수 없는 명령이면 `order`가 `None`이다.
    Command {
        /// 접속.
        client: ClientId,
        /// 클라이언트가 붙인 번호.
        seq: u32,
        /// 명령의 내용.
        order: Option<Order>,
    },
    /// 이름이 `match_key`인 판을 두고 한 말. 사람의 세션은 `Join`과 `Leave`와 `Kick` 말고는 모두 여기에 담아 보낸다(`Quiet`도 아니다: 판을 두고
    /// 한 말이 아니다).
    ///
    /// 새 판은 같은 연결 위에서 열리므로, 앞 판을 보고 보낸 것이 새 판에 닿을 수 있다. 군단과 일의 번호는 판마다 처음부터
    /// 세므로 그대로 받으면 새 판의 다른 것에 적용된다.
    Said {
        /// 보낸 쪽이 보던 판([`Outgoing::Welcome`]의 `match_key`).
        match_key: String,
        /// 한 말.
        event: Box<Event>,
    },
    /// 정한 것을 맡긴다. 서버는 읽지 않고, 이 진영에 다시 접속하면 돌려준다.
    Keep {
        /// 접속.
        client: ClientId,
        /// 맡기는 것.
        kept: Kept,
        /// 방이 이 일을 끝내면 버려지는 표. 세션은 이것이 돌아와야 다음 것을 보내므로, 큰 것을 쏟아부어도 방에 쌓이지 않는다.
        slot: Option<OwnedSemaphorePermit>,
    },
    /// 맡은 것을 같은 나라의 다른 사람에게 넘긴다.
    HandOver {
        /// 접속.
        client: ClientId,
        /// 넘길 것.
        what: Handed,
        /// 받을 자리.
        to: SeatId,
    },
    /// 인사참모를 임명하거나 해임한다. 지금 총사령관의 일을 하는 사람만.
    Appoint {
        /// 접속.
        client: ClientId,
        /// 임명할 사람의 자리. 없으면 해임한다.
        seat: Option<SeatId>,
    },
    /// 자리를 비운 사람을 내보낸다. 누가 무엇을 맡을지 정하는 사람만.
    RemovePartner {
        /// 접속.
        client: ClientId,
        /// 내보낼 사람의 자리.
        seat: SeatId,
    },
    /// 함께 앉겠다는 청에 답한다. 누가 무엇을 맡을지 정하는 사람만.
    AnswerJoin {
        /// 접속.
        client: ClientId,
        /// 청의 번호([`crate::message::JoinRequest`]).
        request: u32,
        /// 받는가.
        accept: bool,
    },
    /// 시작한다. 호스트만.
    Start {
        /// 접속.
        client: ClientId,
    },
    /// 첫 판 따라 하기를 읽는지, 대기실에서는 읽으려고 하는지 말한다.
    SetReading {
        /// 접속.
        client: ClientId,
        /// 읽고 있는가.
        reading: bool,
    },
    /// 일시정지하거나 재개한다.
    SetPause {
        /// 접속.
        client: ClientId,
        /// 참이면 일시정지.
        paused: bool,
    },
    /// 배속을 바꾼다. 호스트만.
    SetSpeed {
        /// 접속.
        client: ClientId,
        /// 배속(1부터).
        speed: u32,
    },
    /// 시작할 때 빈 진영을 상대가 맡을지 고른다. 호스트만, 대기실에서.
    SetOpponents {
        /// 접속.
        client: ClientId,
        /// 맡는가.
        fill: bool,
    },
    /// 제한 시간을 고른다. 호스트만, 대기실에서.
    SetTimeLimit {
        /// 접속.
        client: ClientId,
        /// 이 틱을 마치면 판이 끝난다. 0이면 제한이 없다.
        ticks: u64,
    },
    /// 지도를 바꾼다. 호스트만, 대기실에서.
    SetScenario {
        /// 접속.
        client: ClientId,
        /// 지도. 시나리오의 이름이다.
        scenario: String,
    },
    /// 아무도 없는 다른 진영으로 옮겨 앉는다. 대기실에서 누구나.
    TakeFaction {
        /// 접속.
        client: ClientId,
        /// 진영의 키.
        faction: String,
    },
    /// 끝난 판이나 흐르던 판을 접고 같은 시나리오의 새 판을 연다. 호스트만, 대기실에서는 아니다.
    Rematch {
        /// 접속.
        client: ClientId,
    },
    /// 상대만 남은 판을 여기서 끝낸다. 호스트만, 전체가 보이는 판에서만([`Room::stop`]).
    Stop {
        /// 접속.
        client: ClientId,
    },
    /// 끝난 판의 한때를 안개 없이 보여 달라(`Film`). WebSocket이 아니라 HTTP로 온다.
    Watch {
        /// 청하는 사람의 토큰([`Outgoing::Welcome`]의 `token`).
        token: String,
        /// 어느 판인가([`Outgoing::Welcome`]의 `match_key`).
        match_key: String,
        /// 볼 틱.
        tick: u64,
        /// 답할 곳.
        reply: oneshot::Sender<Watched>,
    },
    /// 치명적인 오류를 보내고 끊는다(해석할 수 없는 메시지를 보낸 세션).
    Kick {
        /// 접속.
        client: ClientId,
        /// 오류.
        error: ErrorMessage,
    },
}

/// 접속하기 전에 보여 줄 방의 요약(`GET /api/match`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Info {
    /// 어느 판인가(`Welcome.match_key`와 같은 값). 운영체제의 난수라 판의 시드나 앞일을 알려 주지 않고, 이것만으로 할 수 있는 일도 없다.
    pub match_key: String,
    /// 시나리오의 이름. 화면이 지도의 이름을 여기서 찾는다.
    pub scenario: String,
    /// 이 판의 제한 시간(틱). 없으면 `None`이다.
    pub time_limit: Option<u64>,
    /// 시작할 때 빈 진영을 상대가 맡는가.
    pub fill: bool,
    /// 대전의 상대를 찾는 대기실인가. 그러면 누가 있는지 적지 않는다: 붙기 전에 상대를 보고 고르지 않게 한다.
    pub searching: bool,
    /// 단계.
    pub phase: Phase,
    /// 지금 틱.
    pub tick: u64,
    /// 호스트의 이름. 접속한 사람이 없으면 `None`이다.
    pub host: Option<String>,
    /// 진영 번호 순.
    pub factions: Vec<FactionSlot>,
}

impl Info {
    /// 지금은 앉을 자리가 없지만 새 판을 열면 생기는가. 새 판은 상대의 나라를 비우고, 사람의 나라는 그대로 둔다.
    ///
    /// 연결이 끊긴 사람의 자리는 누구나 앉을 수 있지만, 화면이 늦게 온 사람에게 권하지 않으므로 빈자리로 치지 않는다.
    pub fn keeps_newcomers_out(&self) -> bool {
        let held = |f: &FactionSlot| f.opponent || f.player.is_some() || f.away.is_some();
        self.phase != Phase::Lobby
            && self.factions.iter().all(held)
            && self.factions.iter().any(|f| f.opponent)
    }
}

/// 진영 하나의 자리.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FactionSlot {
    /// 진영의 키.
    pub key: String,
    /// 진영의 이름.
    pub name: String,
    /// 잡고 있는 참가자의 이름. 비어 있거나 상대가 맡았으면 `None`이다.
    pub player: Option<String>,
    /// 비어 있지만 연결이 끊긴 사람의 자리이면, 그 사람(여럿이면 자리가 앞선 사람)의 이름. 누구나 앉을 수 있는 것은 같다.
    pub away: Option<String>,
    /// 상대가 맡았는가.
    pub opponent: bool,
    /// `player`와 함께 맡은 다른 사람의 이름. 자리 순이다.
    pub partners: Vec<String>,
    /// 사람이 앉은 나라에서는 자리를 비운 사람의 이름이고, 그 이름으로 청하면 제자리로 돌아간다. 빈 나라에서는 `away`와
    /// 함께 맡다가 같이 끊긴 사람의 이름이다.
    pub missing: Vec<String>,
    /// 새로 온 사람이 함께 앉기를 청할 수 있는가.
    pub shares: bool,
}

impl FactionSlot {
    /// 아무도 없는 것으로 보이는 자리.
    fn empty(faction: &sim::Faction) -> FactionSlot {
        FactionSlot {
            key: faction.key.clone(),
            name: faction.name.clone(),
            player: None,
            away: None,
            opponent: false,
            partners: Vec::new(),
            missing: Vec::new(),
            shares: false,
        }
    }
}

/// 한 나라에 상대를 앉히는 한도. 상대의 스레드가 거듭 죽는 것은 버그라, 끝없이 되풀이하지 않고 그 나라를
/// 상대가 맡지 않는 빈 나라로 되돌린다.
const MOST_SEATINGS: u32 = 10;

/// 지도를 바꿀 때 남겨 두는, 나간 사람의 차례의 수. 오래된 것부터 잊는다.
const MOST_TURNS: usize = 64;

/// 들어오려는 접속 하나([`Event::Join`]).
#[derive(Debug)]
struct Hello {
    caller: Caller,
    faction: Box<str>,
    beside: bool,
    scenario: Option<Box<str>>,
    versus: bool,
}

/// 들어오려는 사람이 갈 곳([`Room::find_seat`]).
enum Door {
    /// 지금 판의 이 진영 칸.
    Seat(usize),
    /// 이 지도로 새로 연 판.
    Open(Arc<Map>),
}

/// 루프가 열어 줄 지도([`Room::change_map`]).
#[derive(Debug)]
struct Wanted {
    map: Arc<Map>,
    /// 새 판의 제한 시간. 대개 그 지도의 것이다.
    limit: Option<u64>,
    /// 이 지도를 정해 들어오려던 접속. 연 다음에 앉힌다.
    then: Option<Box<Hello>>,
}

/// 대전의 상대를 찾는 대기실([`Event::Join`]의 `versus`). 앉은 사람은 찾는 사람이고, 막 끊긴 사람은 3초를 기다린다.
#[derive(Debug)]
struct Search {
    /// 남은 시간. 방은 시계를 보지 않으므로 루프가 일마다 새로 적는다([`Room::set_search_left`]).
    left: Duration,
}

/// 대전을 누르기 전의 방. 대전을 하던 사람들이 모두 나가면 이대로 돌아간다([`Room::go_home`]).
#[derive(Debug)]
struct Home {
    map: Arc<Map>,
    limit: Option<u64>,
    /// 빈 진영을 상대가 맡는가.
    fill: bool,
    /// 대전을 한 뒤 막 끊긴 사람의 자리. 새로 고치는 중이면 보던 결과로 돌아온다. 얼마나 기다릴지는 루프가 정한다
    /// ([`Room::stop_expecting`]).
    away: Vec<Place>,
    /// 마지막 사람이 스스로 나갔고, `away`의 사람들만 기다리는 중인가.
    leaving: bool,
}

/// 큐에서 다음 틱을 기다리는 명령.
#[derive(Debug)]
struct Queued {
    client: ClientId,
    seq: u32,
    command: Command,
}

/// 틱의 소요 시간. 코어 밖에서만 시간을 잰다(tick.md §8).
#[derive(Debug, Default)]
struct TickStats {
    ticks: u32,
    step: Duration,
    sync: Duration,
    max_step: Duration,
    max_total: Duration,
    /// 상대들이 낸 명령과, 그 가운데 거부한 것. 거부는 대개 늦은 이동이다.
    orders: u32,
    refused: u32,
}

/// 방 하나.
pub struct Room {
    id: String,
    /// 고를 수 있는 지도들. 서버의 다른 방과 함께 쓴다.
    maps: Arc<Maps>,
    /// 이 판의 지도.
    map: Arc<Map>,
    engine: Engine,
    state: State,
    storage: Option<Storage>,
    /// 기록을 남기지 않는 판의 명령. 끝난 뒤에 다시 보는 데만 쓴다. 기록을 남기는 판은 로그에 있으므로 비어 있다.
    tape: Tape,
    /// 끝난 판을 다시 돌리는 스레드. 누가 처음 청할 때 띄운다.
    film: Option<Film>,
    /// 맡아 둔 계획([`Seat::kept`])을 파일에 적는 곳. 영속성을 끈 판에는 없다.
    shelf: Option<Shelf>,
    /// 어느 판인가([`match_key`]).
    match_key: String,
    speeds: Vec<Duration>,

    phase: Phase,
    /// 멈춰 있으면 그 까닭.
    paused: Option<Pause>,
    /// 마지막으로 판을 다시 흐르게 한 사람([`Status::resumed_by`]).
    resumed_by: Option<Person>,
    speed: u32,
    /// 이 배속을 고른 사람([`Status::speed_by`]).
    speed_by: Option<Person>,
    /// 나라마다의 것. 진영의 칸 번호(0부터)로 찾는다.
    nations: Vec<Nation>,
    /// 나간 사람들의 차례. 한 자리에는 마지막으로 나간 사람의 것만 있다. 대기실과 끝난 판에서도 남고, 새 판을 열어도
    /// 그대로다. 디스크에는 적지 않는다.
    turns: Vec<Turn>,
    joins: u64,
    /// 지금까지 받은, 함께 앉겠다는 청의 수. 청의 번호다.
    requests: u32,
    /// 들어올 자리가 없어 기다리는 사람이 있는가([`Status::newcomer`]).
    newcomer: bool,
    /// 시작할 때 빈 진영을 상대가 맡는가.
    fill: bool,
    /// 대전의 상대를 찾는 시간의 처음 값.
    search_time: Duration,
    /// 대전의 상대를 찾는 중이면 그것. 대기실에서만 있다.
    search: Option<Search>,
    /// 대전으로 시작한 판인가. 다시 하기로 연 판은 아니다.
    versus: bool,
    /// 대전을 누른 뒤로, 그 전의 방. 대전으로 시작한 판이면 디스크에도 적는다([`Storage::save_versus`]).
    home: Option<Home>,
    /// 사람이 더 할 것이 없어 앉은 사람 모두에게 전체 지도를 보이는가. 한 번 켜지면 새 판을 열 때까지 그대로다.
    /// 켜는 곳은 [`Room::reveal`]이다.
    revealed: bool,
    /// 이 판의 제한 시간. 호스트가 도중에 끝낸 판에서는 엔진의 세계에 있는 것(끝낸 틱)과 다르다.
    limit: Option<u64>,
    /// 상대가 볼 세계. 처음 앉힐 때 한 번 복제한다.
    scene: Option<Arc<World>>,
    queue: Vec<Queued>,
    /// 이번 일(메시지 하나나 틱 하나)에서 단계·일시정지·배속·호스트·참가자가 바뀌었는가.
    /// [`Room::settle`]이 일이 끝난 뒤에 한 번 상태를 보낸다.
    status_dirty: bool,
    /// 지도를 바꿔 달라고 했다. 디스크를 쓰는 일이라 루프가 [`Room::change_map`]을 따로 부른다.
    map_wanted: Option<Wanted>,
    /// 호스트가 새 판을 청했다. 디스크를 쓰는 일이라 루프가 [`Room::rematch`]를 따로 부른다.
    rematch_wanted: bool,
    /// 호스트가 판을 끝냈다. 위와 같이 루프가 [`Room::stop`]을 부른다.
    stop_wanted: bool,
    /// 고른 제한 시간을 아직 적지 않았다. 위와 같이 루프가 [`Room::save_time_limit`]을 부른다.
    limit_unsaved: bool,
    /// 누가 무엇을 맡았는지가 달라졌는데 아직 적지 않았다. 계획처럼 기다리지 않고 적으므로 [`Room::settle`]이 바로 한다.
    crews_unsaved: bool,
    info: watch::Sender<Info>,
    stats: TickStats,
}

impl Room {
    /// 방을 연다. 디렉토리에 로그가 있으면 복구한다(persistence.md §5).
    ///
    /// 디스크를 읽고 쓰므로 런타임 밖에서, 또는 `block_in_place` 안에서 부른다.
    pub fn open(config: RoomConfig) -> Result<Room, OpenError> {
        let RoomConfig {
            id,
            maps,
            seed,
            dir,
            hash_interval,
            snapshot_interval,
            speeds,
            fill,
            search: search_time,
        } = config;
        // 영속성을 끈 판도 같은 설정을 받는다(옛 Go 서버와 같다. 검사의 순서도 같다).
        if hash_interval == 0
            || snapshot_interval == 0
            || !snapshot_interval.is_multiple_of(hash_interval)
        {
            return Err(OpenError::Config(
                "the snapshot interval must be a positive multiple of the hash interval",
            ));
        }
        if speeds.is_empty() || speeds.contains(&Duration::ZERO) {
            return Err(OpenError::Config(
                "each speed level needs a tick interval of at least 1 ms",
            ));
        }
        // 이름은 방의 디렉토리 이름이 된다. 점을 받으면 옆의 `.next`, `.finished`와 겹치고 `..`로
        // 밖을 가리킬 수도 있다.
        let plain = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
        if id.is_empty() || !id.chars().all(plain) {
            return Err(OpenError::Config(
                "the match ID may only have letters, digits, - and _",
            ));
        }
        // 있는 판은 그 판의 지도로 연다. 이 서버에 없는 지도면 첫 지도로 열려다가 `OtherMatch`로 거부된다.
        let saved = match &dir {
            Some(dir) => saved_scenario(dir)?,
            None => None,
        };
        let map = saved.as_deref().and_then(|saved| maps.get(saved));
        let map = Arc::clone(map.unwrap_or(maps.first()));
        if map != *maps.first() {
            tracing::info!(
                room = %id,
                scenario = map.scenario(),
                asked = maps.first().scenario(),
                "the saved match is on another map than a new one would be: it goes on with its own"
            );
        }
        let mut engine = Engine::new(map.world.clone());
        let (mut storage, state, notes) = match dir {
            None => (None, engine.initial_state(seed), RecoveryNotes::default()),
            Some(dir) => {
                let known: Vec<Header> = maps.iter().map(|map| header(&id, map, seed)).collect();
                let (storage, state, notes) = Storage::open(
                    &dir,
                    header(&id, &map, seed),
                    &known,
                    &mut engine,
                    hash_interval,
                    snapshot_interval,
                )?;
                (Some(storage), state, notes)
            }
        };
        log_recovery(&id, &state, &notes);
        let limit = match &storage {
            Some(_) => notes.limit,
            None => engine.world().time_limit,
        };
        let match_key = match_key(storage.as_ref())?;
        let shelf = storage
            .as_ref()
            .map(|storage| Shelf::open(storage.dir(), &match_key));

        // 복구한 판은 시작한 판의 일시정지 상태로, 끝난 판은 끝난 채로 연다(tick.md §3).
        let resumed = state.tick > 0;
        let over = state.is_over(engine.world());
        // 시작하지 않은 판에 남은 것은 첫 틱 전에 꺼진 것이다. 다시 고른다.
        let led = match &storage {
            Some(storage) if resumed => storage.opponents(),
            _ => Vec::new(),
        };
        let versus = match &storage {
            Some(storage) if resumed => storage.versus(),
            _ => None,
        };
        let home = versus.as_ref().and_then(|before| {
            // 그 지도를 이제 열지 않는 서버면 돌아갈 곳이 없다.
            let map = Arc::clone(maps.get(&before.scenario)?);
            Some(Home {
                limit: before.limit(map.world.time_limit),
                map,
                fill: before.fill,
                away: Vec::new(), // 껐다 켠 뒤에는 막 끊긴 사람이 없다
                leaving: false,
            })
        });
        let factions = engine.world().factions.iter().zip(&map.policies);
        let mut nations: Vec<Nation> = factions
            .map(|(faction, &written)| Nation::new(written, led.contains(&faction.key)))
            .collect();
        if let Some(shelf) = &shelf {
            // 시작하지 않은 판의 사람들은 모두 떠났고, 아직 나눈 것도 없다.
            let crews = if resumed { shelf.crews() } else { None };
            restore_seats(shelf, crews, &state, &mut nations);
        }
        if let Some(storage) = &mut storage {
            storage.mark_log()?;
        }
        let info = watch::Sender::new(Info {
            match_key: String::new(),
            scenario: String::new(),
            time_limit: None,
            fill,
            searching: false,
            phase: Phase::Lobby,
            host: None,
            tick: 0,
            factions: Vec::new(),
        });
        let mut room = Room {
            id,
            maps,
            map,
            engine,
            state,
            storage,
            tape: Tape::default(),
            film: None,
            shelf,
            match_key,
            speeds,
            phase: match (over, resumed) {
                (true, _) => Phase::Ended,
                (false, true) => Phase::Running,
                (false, false) => Phase::Lobby,
            },
            paused: (resumed && !over).then_some(Pause::Unattended),
            resumed_by: None,
            speed: 0,
            speed_by: None,
            nations,
            turns: Vec::new(),
            joins: 0,
            requests: 0,
            newcomer: false,
            fill: fill || versus.is_some(), // 대전은 이것을 켜고 시작한다
            search_time,
            search: None,
            versus: versus.is_some(),
            home,
            revealed: false,
            limit,
            scene: None,
            queue: Vec::new(),
            status_dirty: false,
            map_wanted: None,
            rematch_wanted: false,
            stop_wanted: false,
            limit_unsaved: false,
            crews_unsaved: false,
            info,
            stats: TickStats::default(),
        };
        room.speed = room.first_speed();
        // 시작하지 않은 판에 남은 앞의 것을 지운다.
        room.crews_unsaved = room.phase == Phase::Lobby;
        if room.stopped() {
            room.revealed = true; // 전체를 보다가 끝낸 판이다
        } else if resumed && !over && room.only_opponents_left() {
            room.reveal()?;
        }
        room.publish_info();
        Ok(room)
    }

    /// 방의 이름.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// 세계. 읽기만 한다.
    pub fn world(&self) -> &World {
        self.engine.world()
    }

    /// 지금 상태. 읽기만 한다.
    pub fn state(&self) -> &State {
        &self.state
    }

    /// `GET /api/match`가 읽을 요약을 받는 쪽. 방이 일을 마칠 때마다 새 값이 올라간다.
    pub fn info(&self) -> watch::Receiver<Info> {
        self.info.subscribe()
    }

    /// 틱이 도는 중인가: 시작했고 일시정지하지 않았다.
    pub fn is_running(&self) -> bool {
        self.phase == Phase::Running && self.paused.is_none()
    }

    /// 지금 배속의 틱 간격.
    pub fn interval(&self) -> Duration {
        self.speeds[self.speed_index()]
    }

    /// 판을 여는 배속. 제한 시간은 배속 2에서 알맞은 길이로 정하므로(economy.md §9), 그런 판은
    /// 2로 연다.
    fn first_speed(&self) -> u32 {
        let timed = self.engine.world().time_limit.is_some();
        if timed && self.speeds.len() >= 2 {
            2
        } else {
            1
        }
    }

    fn speed_index(&self) -> usize {
        usize::try_from(self.speed - 1).expect("배속은 1 이상이고 배속 수보다 작다")
    }

    // ---- 틱 ----

    /// 틱 하나(tick.md §2): 명령 확정과 기록, `step`, 해시와 스냅샷, 참가자마다 델타.
    ///
    /// 로그를 쓰지 못하면 오류를 돌려준다. 그때 방은 멈춰야 한다: 기록하지 못한 입력으로
    /// 판을 이어 가면 복구한 판이 지금의 판과 달라진다.
    pub fn tick(&mut self) -> Result<(), PersistError> {
        let started = Instant::now();
        // 큐를 꺼내 "누가 보냈는가"와 명령으로 나눈다. 큐는 비고, 명령은 복제하지 않는다.
        let (senders, commands): (Vec<(ClientId, u32)>, Vec<Command>) =
            std::mem::take(&mut self.queue)
                .into_iter()
                .map(|q| ((q.client, q.seq), q.command))
                .unzip();
        if let Some(storage) = &mut self.storage {
            if self.state.tick == 0 {
                storage.save_opponents(&led_keys(self.engine.world(), &self.nations))?;
                let home = self.home.as_ref().filter(|_| self.versus);
                let before =
                    home.map(|home| BeforeVersus::new(home.map.scenario(), home.limit, home.fill));
                storage.save_versus(before.as_ref())?;
            }
            let limit = self.engine.world().time_limit;
            storage.before_step(self.state.tick + 1, &commands, limit)?;
        } else {
            self.tape.push_commands(self.state.tick + 1, &commands);
        }
        let defeated = self.defeats().count();
        let result = self.engine.step(&mut self.state, &commands);
        let stepped = Instant::now();

        // 적용할 때 거부된 명령을 알리고, 진영마다의 수를 0으로 되돌린다.
        for rejection in &result.rejections {
            let (client, seq) = senders[rejection.index];
            self.answer(client, seq, Err(rejection.reason), self.state.tick);
        }
        for nation in &mut self.nations {
            nation.forget_orders();
        }
        let over = self.state.is_over(self.engine.world());
        if let Some(storage) = &mut self.storage {
            storage.after_step(&self.state)?;
            if over {
                storage.seal(&self.state)?;
            }
        }
        if over {
            self.phase = Phase::Ended;
            tracing::info!(room = %self.id, tick = self.state.tick, "match ended");
        }
        if over || self.defeats().count() != defeated {
            self.status_dirty = true;
            // 진 나라의 상대는 할 일이 없다. 끝난 판에서는 모두 그렇다.
            for index in 0..self.nations.len() {
                if over || self.state.factions[index].defeat.is_some() {
                    self.nations[index].opponent = None;
                    self.turn_away_late(FactionId::from_index(index));
                }
            }
        }
        let synced = Instant::now();
        // 새 사단과 군단이 누구의 것인지를 그것이 보이기 전에 알린다.
        self.follow_crews();
        self.tell_partners();
        self.send_deltas(&result.deaths);
        if !over && !self.revealed && self.only_opponents_left() {
            self.reveal()?;
        }
        self.show_opponents();
        self.give_up_seats()?;
        self.record_timing(started, stepped, synced);
        Ok(())
    }

    /// 참가자마다 새 뷰를 만들어 직전에 보낸 뷰와의 델타를 보낸다.
    fn send_deltas(&mut self, deaths: &[sim::Death]) {
        for index in 0..self.nations.len() {
            let faction = FactionId::from_index(index);
            let seated = self.seated(faction);
            if seated.is_empty() {
                continue;
            }
            // 같은 나라 사람은 같은 것을 본다. 한 번 만들어 나눠 쓴다.
            let current = Arc::new(self.view_for(faction));
            for place in seated {
                let Some(player) = self.player_mut(place) else {
                    continue;
                };
                let delta = Delta::between(&player.last_view, &current, deaths);
                player.last_view = Arc::clone(&current);
                self.send(place, Outgoing::Delta(delta));
            }
        }
    }

    /// 앉은 사람에게 보낼 이번 틱의 뷰. **흐르는 판에서 안개 없는 지도로 가는 문은 이것 하나다.** 사람에게 가는 뷰는
    /// 모두 여기서 만든다.
    fn view_for(&self, faction: FactionId) -> View {
        let world = self.engine.world();
        if !self.revealed {
            return View::build(world, &self.state, faction);
        }
        let mut view = View::whole(&self.state);
        if self.limit.is_some() {
            view.scores = self.state.output(world); // 전부터 모두에게 보이던 것이다
        }
        view
    }

    /// 지지 않은 나라가 모두 상대가 맡은 나라인가. 사람이 앉았거나 앉을 수 있는 나라가 하나라도 남아 있으면 거짓이다.
    fn only_opponents_left(&self) -> bool {
        let mut factions = self.state.factions.iter().zip(&self.nations);
        factions.all(|(faction, nation)| nation.led || faction.defeat.is_some())
    }

    /// 이제부터 앉은 사람 모두에게 전체 지도를 보인다(rules.md §10.3).
    ///
    /// 보이기 **전에** 이 틱을 디스크에 내린다. 복구는 로그의 마지막 레코드까지라, 그러지 않으면 서버가 갑자기 꺼졌을 때
    /// 마지막 사람이 지기 전으로 되감기고, 전체를 본 사람이 다시 판에 들어온다.
    fn reveal(&mut self) -> Result<(), PersistError> {
        if let Some(storage) = &mut self.storage {
            storage.seal(&self.state)?;
        }
        self.revealed = true;
        tracing::info!(room = %self.id, tick = self.state.tick, "only opponents are left: everybody sees the whole map");
        self.send_snapshots();
        Ok(())
    }

    /// 앉은 사람마다 지금 보이는 것을 처음부터 다시 보낸다.
    fn send_snapshots(&mut self) {
        for index in 0..self.nations.len() {
            let faction = FactionId::from_index(index);
            for place in self.seated(faction) {
                let view = self.view_for(faction);
                let Some(player) = self.player_mut(place) else {
                    continue;
                };
                player.last_view = Arc::new(view.clone());
                let whole = self.revealed;
                self.send(place, Outgoing::Snapshot { view, whole });
            }
        }
    }

    /// 앉아 있는 상대마다 이번 틱의 판을 보인다. 상태를 한 번 복제해 함께 보고, 나라마다의 뷰는 저마다의
    /// 스레드가 만든다([`Sight`]). 그래서 상대가 몇이든 틱이 길어지지 않는다.
    ///
    /// 늦어서 큐가 찬 상대에게는 이번 것을 건너뛴다. 다음에 더 새 것을 본다.
    fn show_opponents(&mut self) {
        if self.nations.iter().all(|n| n.opponent.is_none()) {
            return;
        }
        let scene = self
            .scene
            .get_or_insert_with(|| Arc::new(self.engine.world().clone()));
        let state = Arc::new(self.state.clone());
        for (index, nation) in self.nations.iter_mut().enumerate() {
            let seat = &mut nation.opponent;
            let Some(seated) = seat else { continue };
            let faction = FactionId::from_index(index);
            let sight = Sight::new(Arc::clone(scene), Arc::clone(&state), faction);
            let sent = seated.line.try_send(News::Look(sight));
            if matches!(sent, Err(mpsc::error::TrySendError::Closed(_))) {
                // 받는 쪽이 멈췄다. 자리를 비우면 루프가 다시 앉힌다.
                tracing::error!(faction = index + 1, "an opponent stopped");
                *seat = None;
            }
        }
    }

    /// 상대가 거듭 죽어 더 앉히지 않는 나라는 상대가 맡은 것이 아니다. 아무도 움직이지 않는 나라를 상대가 맡고
    /// 있다고 보이지 않게 하고, 사람이 들어올 수 있게 한다. 껐다 켜도 그렇다.
    ///
    /// 전체를 보이는 판에서는 비우지 않는다. 전체를 본 사람이 거기 앉을 수 있기 때문이다. 그 나라는 움직이지 않는 채로 남는다.
    fn give_up_seats(&mut self) -> Result<(), PersistError> {
        if self.revealed {
            return Ok(());
        }
        for index in 0..self.nations.len() {
            let spent = self.nations[index].seatings >= MOST_SEATINGS;
            if !(self.nations[index].led && spent && self.nations[index].opponent.is_none()) {
                continue;
            }
            if self.state.factions[index].defeat.is_some() || self.phase != Phase::Running {
                continue; // 죽은 것이 아니라 할 일이 없어 비운 자리다
            }
            tracing::error!(
                faction = %self.engine.world().factions[index].name,
                seatings = self.nations[index].seatings,
                "gave the faction up: its opponents keep stopping, and it stays empty"
            );
            self.nations[index].led = false;
            self.status_dirty = true;
            if let Some(storage) = &self.storage {
                storage.save_opponents(&led_keys(self.engine.world(), &self.nations))?;
            }
        }
        Ok(())
    }

    fn record_timing(&mut self, started: Instant, stepped: Instant, synced: Instant) {
        let done = Instant::now();
        let stats = &mut self.stats;
        let step = stepped - started;
        stats.ticks += 1;
        stats.step += step;
        stats.sync += done - synced;
        stats.max_step = stats.max_step.max(step);
        stats.max_total = stats.max_total.max(done - started);
        if stats.ticks == STATS_EVERY {
            tracing::info!(
                room = %self.id,
                tick = self.state.tick,
                ticks = stats.ticks,
                step_avg = ?stats.step / stats.ticks,
                step_max = ?stats.max_step,
                sync_avg = ?stats.sync / stats.ticks,
                total_max = ?stats.max_total,
                "tick timing"
            );
            if stats.orders > 0 {
                tracing::info!(
                    room = %self.id,
                    orders = stats.orders,
                    refused = stats.refused,
                    "opponents"
                );
            }
            *stats = TickStats::default();
        }
    }

    /// 방을 멈춘다: 모두에게 `SERVER_SHUTDOWN`을 보내고 끊은 뒤, 마지막 틱의 스냅샷을 남긴다.
    pub fn shutdown(&mut self) -> Result<(), PersistError> {
        const WHY: &str = "server is shutting down";
        for place in self.places() {
            self.send(
                place,
                Outgoing::Error(ErrorMessage {
                    code: ErrorCode::ServerShutdown,
                    message: WHY.into(),
                    fatal: true,
                }),
            );
            self.drop_player(place, false);
        }
        for nation in &mut self.nations {
            for asked in nation.asking.drain(..) {
                asked.caller.refuse(ErrorCode::ServerShutdown, WHY);
            }
        }
        self.send_computers_away();
        self.status_dirty = false;
        self.save_crews();
        self.publish_info();
        self.shelf = None; // 남은 것을 다 적는다
        self.film = None; // 도중이어도 멈춘다
        match self.storage.take() {
            Some(storage) => storage.shutdown(&self.state),
            None => Ok(()),
        }
    }

    // ---- 참가자에게 보내기 ----

    /// 이 자리의 참가자에게 보낸다. 기다리지 않는다: 읽지 못하고 밀린 참가자는 끊고, 왜 끊었는지는 큐 밖의
    /// 통로로 알린다(protocol.md §7).
    fn send(&mut self, place: Place, message: Outgoing) {
        let Some(player) = self.player_mut(place) else {
            return;
        };
        if player.outbox.send(message).is_ok() {
            return;
        }
        let (unread, faction) = (player.outbox.unread(), place.faction.get());
        tracing::warn!(name = %player.name, faction, unread, "dropping slow client");
        if let Some(dropped) = player.dropped.take() {
            // 세션이 이미 끝났으면 받을 쪽이 없다. 알릴 곳이 없을 뿐이다.
            let _ = dropped.send(ErrorMessage {
                code: ErrorCode::SlowConsumer,
                message: "the send queue is full".into(),
                fatal: true,
            });
        }
        self.drop_player(place, false);
    }

    /// 연결은 그대로 두고, 하려던 일을 하지 않은 까닭을 알린다.
    fn warn(&mut self, place: Place, code: ErrorCode, message: String) {
        self.send(
            place,
            Outgoing::Error(ErrorMessage {
                code,
                message,
                fatal: false,
            }),
        );
    }

    /// 참가자를 빼고 자리를 비운다. 송신 큐를 버리므로 세션은 남은 메시지를 다 보내고 닫는다.
    /// `quit`는 스스로 나갔는가이다.
    fn drop_player(&mut self, place: Place, quit: bool) {
        let running = self.phase == Phase::Running;
        let searching = self.is_searching();
        let seat = self.seat_mut(place);
        if let Some(left) = seat.player.take() {
            seat.quit = quit;
            seat.tokens = vec![left.token.clone(), left.came_with.clone()];
            // 상대를 찾다가 스스로 나간 사람은 기다리지 않는다.
            if running || (searching && !quit) {
                seat.departed = Some(Departed {
                    name: left.name.clone(),
                    // 조용하던 사람은 이미 없는 사람이다. 새로 기다리지 않는다.
                    awaited: !left.quiet || searching,
                    quit,
                    reading: left.reading,
                });
            }
            if !quit
                && !searching
                && let Some(home) = &mut self.home
            {
                home.away.push(place);
            }
            self.status_dirty = true;
            self.turns.retain(|turn| turn.place != Some(place));
            self.turns.push(Turn {
                place: Some(place),
                name: left.name.clone(),
                order: left.order,
                commanded: false,
            });
            self.touch(place.faction); // 총사령관의 일을 하는 사람이 바뀔 수 있다
            // 먼저 올린다. 접속이 닫힌 것을 본 사람이 곧바로 물어도 자리가 잡혔다고 답하지 않게.
            self.publish_info();
            drop(left);
        }
    }

    fn seat_at(&self, place: Place) -> &Seat {
        &self.nations[place.faction.index()].seats[place.seat.index()]
    }

    fn seat_mut(&mut self, place: Place) -> &mut Seat {
        &mut self.nations[place.faction.index()].seats[place.seat.index()]
    }

    fn player_mut(&mut self, place: Place) -> Option<&mut Player> {
        let nation = self.nations.get_mut(place.faction.index())?;
        nation.seats.get_mut(place.seat.index())?.player.as_mut()
    }

    /// 자리마다, 비었든 찼든. 진영 번호 순이고, 한 진영 안에서는 자리 순이다.
    fn seats(&self) -> impl Iterator<Item = (Place, &Seat)> {
        self.nations.iter().enumerate().flat_map(|(index, nation)| {
            let faction = FactionId::from_index(index);
            let seats = nation.seats.iter().enumerate();
            seats.map(move |(i, seat)| {
                let seat_id = SeatId::from_index(i);
                (
                    Place {
                        faction,
                        seat: seat_id,
                    },
                    seat,
                )
            })
        })
    }

    /// 사람이 앉아 있는 자리. 위와 같은 차례다.
    fn places(&self) -> Vec<Place> {
        let seated = self.seats().filter(|(_, seat)| seat.player.is_some());
        seated.map(|(place, _)| place).collect()
    }

    /// 앉아 있는 사람들. 위와 같은 차례다.
    fn players(&self) -> impl Iterator<Item = &Player> {
        self.seats().filter_map(|(_, seat)| seat.player.as_ref())
    }

    /// 상대의 자리를 모두 비운다. 통로를 버리므로 상대의 스레드도 끝난다.
    fn send_computers_away(&mut self) {
        for nation in &mut self.nations {
            nation.opponent = None;
        }
    }

    /// 이 접속이 앉은 자리. 아니면 `None`이다.
    ///
    /// 세션은 `Hello`를 받자마자 `Join`을 보내고, 방은 일을 받은 순서대로 처리한다. 그래서
    /// 참가자가 아닌 접속의 일은 함께 앉기를 청하고 기다리는 접속의 것이거나, 방이 이미 끝낸 접속이 남긴 것이다: 거부된
    /// `Join`, 같은 토큰의 재접속으로 밀려난 옛 연결, 쫓겨난(`Kick`) 연결, 느려서 끊긴 연결. 어느 쪽이든 무시하면 된다.
    fn find(&self, client: ClientId) -> Option<Place> {
        let mut seats = self.seats();
        let own = |seat: &Seat| seat.player.as_ref().is_some_and(|p| p.client == client);
        seats.find(|(_, seat)| own(seat)).map(|(place, _)| place)
    }

    /// 호스트: 접속해 있는 참가자 가운데 가장 먼저 들어온 사람(tick.md §3). 막 끊겨 돌아오기를 기다리는 사람도 친다.
    /// 그래야 새로고침하는 동안 호스트가 남에게 갔다가 돌아오지 않는다.
    fn host(&self) -> Option<Person> {
        // 끊긴 지 3초 안에 판이 끝나면 더 기다리지 않는다. 남은 사람이 바로 다시 하기를 누를 수 있다.
        let soon_back = |seat: &Seat| self.phase == Phase::Running && seat.is_soon_back();
        let candidates = self.seats().filter_map(|(place, seat)| {
            let turn = self.turns.iter().find(|turn| turn.place == Some(place));
            let (order, name) = match (&seat.player, turn) {
                (Some(player), _) => (player.order, &player.name),
                (None, Some(turn)) if soon_back(seat) => (turn.order, &turn.name),
                (None, _) => return None,
            };
            Some((order, place, name))
        });
        let (_, place, name) = candidates.min_by_key(|&(order, ..)| order)?;
        Some(Person {
            place,
            name: name.clone(),
        })
    }

    /// `place`에 앉는 `name`이 돌아온 사람이면 그 차례를 꺼낸다. 같은 사람인지는 자리와 이름으로 본다. 다른
    /// 자리에 앉아도, 그 이름으로 나간 사람이 하나뿐이면 그 사람이다.
    fn take_turn(&mut self, place: Place, name: &str) -> Option<Turn> {
        let own = |turn: &Turn| turn.place == Some(place) && turn.name == name;
        let at = self.turns.iter().position(own).or_else(|| {
            let mut left = (0..self.turns.len()).filter(|&i| self.turns[i].name == name);
            match (left.next(), left.next()) {
                (Some(only), None) => Some(only),
                _ => None,
            }
        })?;
        Some(self.turns.remove(at))
    }

    /// 상대가 맡은 진영. 번호 순이다.
    fn opponents(&self) -> impl Iterator<Item = FactionId> {
        let led = self.nations.iter().enumerate();
        let led = led.filter(|(_, nation)| nation.led);
        led.map(|(index, _)| FactionId::from_index(index))
    }

    fn status(&self) -> Status {
        Status {
            scenario: self.map.scenario().into(),
            phase: self.phase,
            paused: self.paused.clone(),
            resumed_by: self.resumed_by.clone(),
            speed: self.speed,
            speed_by: self.speed_by.clone(),
            tick: self.state.tick,
            host: self.host().map(|host| host.place),
            fill: self.fill,
            opponents: self.opponents().collect(),
            players: self.player_infos(),
            defeats: self.defeats().collect(),
            result: self
                .state
                .outcome(self.engine.world())
                .map(|outcome| MatchResult {
                    outcome,
                    lost: self.state.factions.iter().map(|f| f.lost).collect(),
                    stopped: self.stopped(),
                }),
            time_limit: self.limit,
            newcomer: self.newcomer,
            search_left: self.search.as_ref().map(|search| search.left),
        }
    }

    /// 들어올 자리가 없어 접속 화면에서 기다리는 사람이 있는지 적는다. 얼마나 지나면 떠난 것인지는 루프가 정한다.
    /// 들어올 자리가 있으면 [`Room::settle`]이 지운다.
    pub fn set_newcomer(&mut self, newcomer: bool) {
        if self.newcomer != newcomer {
            self.newcomer = newcomer;
            self.status_dirty = true;
        }
    }

    /// 앉은 사람과 연결이 끊긴 사람. 진영 번호 순이고, 한 진영 안에서는 자리 순이다.
    fn player_infos(&self) -> Vec<PlayerInfo> {
        let mut infos = Vec::new();
        for (place, seat) in self.seats() {
            let (name, reading, absence) = match (&seat.player, &seat.departed) {
                (Some(player), _) => {
                    let silent = player.quiet.then_some(Absence::Silent);
                    (&player.name, player.reading, silent)
                }
                // 상대를 찾다가 끊긴 사람은 아직 누구의 상대도 아니다.
                (None, Some(gone)) if !gone.quit && self.search.is_none() => {
                    let away = (!gone.awaited).then_some(Absence::Gone);
                    (&gone.name, gone.reading, away)
                }
                (None, _) => continue,
            };
            infos.push(PlayerInfo {
                place,
                name: name.clone(),
                absence,
                reading,
            });
        }
        infos
    }

    /// 진 진영과 그 까닭, 남은 땅이 간 곳.
    fn defeats(&self) -> impl Iterator<Item = (FactionId, Defeat)> {
        let factions = self.state.factions.iter().enumerate();
        factions.filter_map(|(index, f)| Some((FactionId::from_index(index), f.defeat?)))
    }

    /// 판을 지휘할 사람이 없는가: 아무도 앉아 있지 않거나, 앉은 사람이 모두 조용하다.
    fn is_unheard(&self) -> bool {
        self.players().all(|p| p.quiet)
    }

    /// 막 나가, 돌아오기를 기다리는 중인 사람들의 자리.
    ///
    /// 새로고침한 사람과, 화면이 뒤처져 스스로 다시 접속하는 사람은 곧 돌아온다. 그래서 바로 멈추거나 알리지 않고
    /// 기다린다. 방은 시계를 보지 않는다. 얼마나 기다릴지는 루프가 정하고, 다 기다렸으면
    /// [`Room::stop_awaiting`]을 부른다.
    pub fn awaited(&self) -> Vec<Place> {
        let awaited = self.seats().filter(|(_, seat)| seat.is_awaited());
        awaited.map(|(place, _)| place).collect()
    }

    /// 이 자리의 사람이 돌아오기를 그만 기다린다. 이제 끊긴 사람이다.
    pub fn stop_awaiting(&mut self, place: Place) {
        let nation = self.nations.get_mut(place.faction.index());
        let seat = nation.and_then(|nation| nation.seats.get_mut(place.seat.index()));
        let Some(departed) = seat.and_then(|seat| seat.departed.as_mut()) else {
            return;
        };
        departed.awaited = false;
        let quit = departed.quit;
        if self.is_searching() {
            self.seat_mut(place).departed = None;
            self.go_on_searching();
        } else if !quit {
            self.lose(place);
        }
        self.touch(place.faction); // 이제부터 총사령관의 일을 남은 사람이 한다
        self.turn_away_unanswered(place.faction);
        self.status_dirty = true;
    }

    /// 이 자리의 사람이 끊기거나 조용해졌다. 그 사람이 두고 있던 판이 흐르고 있으면 멈춘다.
    ///
    /// 그 순간에 한 번만 멈춘다. 남은 사람이 다시 흐르게 한 판은, 그 사람이 여전히 없어도 흐른다. 여럿이 맡은 나라에 아직 사람이
    /// 있으면 멈추지 않는다([`Room::carries_on`]).
    fn lose(&mut self, place: Place) {
        let defeated = self.state.factions[place.faction.index()].defeat.is_some();
        if !self.is_running() || defeated || self.carries_on(place.faction) {
            return;
        }
        let Some(person) = self.person(place) else {
            return;
        };
        tracing::info!(room = %self.id, tick = self.state.tick, name = %person.name, "paused: a player is lost");
        self.pause(if self.is_unheard() {
            Pause::Unattended
        } else {
            Pause::Lost(person)
        });
    }

    /// 일(메시지 하나나 틱 하나)을 마친다. 진행 중인 판에 지휘할 사람이 없으면 일시정지하고(막 나간 사람을
    /// 기다리는 동안은 두고 본다), 바뀐 상태를 모두에게 한 번 보낸다.
    ///
    /// 일하는 도중에는 "바뀌었다"고 표시만 한다. 참가자를 차례로 도는 중에 누가 끊기면 그
    /// 뒤의 참가자에게 낡은 상태가 새 상태보다 늦게 갈 수 있기 때문이다. 보내다가 또 누가
    /// 끊기면 다시 표시되므로, 표시가 남지 않을 때까지 되풀이한다.
    pub fn settle(&mut self) {
        loop {
            self.tell_partners();
            if !self.status_dirty {
                break;
            }
            self.status_dirty = false;
            let awaited = !self.awaited().is_empty();
            if self.is_running() && self.is_unheard() && !awaited {
                self.pause(Pause::Unattended);
                tracing::info!(room = %self.id, tick = self.state.tick, "paused: nobody is heard from");
            }
            // 먼저 올린다. 시작을 전해 들은 사람이 곧바로 물어도 대기실이라고 답하지 않게.
            self.publish_info();
            // 들어올 자리가 났으면 새 판을 기다리는 사람은 없다. 떠났는지 알게 될 때까지 두지 않는다.
            self.newcomer &= self.info.borrow().keeps_newcomers_out();
            let status = self.status();
            for place in self.places() {
                self.send(place, Outgoing::Status(status.clone()));
            }
        }
        self.save_crews();
        self.publish_info();
    }

    /// `GET /api/match`가 읽을 요약을 새로 올린다.
    fn publish_info(&mut self) {
        let searching = self.search.is_some();
        let factions = self
            .engine
            .world()
            .factions
            .iter()
            .enumerate()
            .map(|(index, faction)| {
                if searching {
                    return FactionSlot::empty(faction); // 누가 찾는지는 알리지 않는다
                }
                let nation = &self.nations[index];
                let seats = || nation.seats.iter();
                let mut seated = seats().filter_map(|s| Some(s.player.as_ref()?.name.clone()));
                let player = seated.next();
                let absent = seats().filter(|seat| seat.player.is_none() && seat.used);
                let lost = |seat: &Seat| seat.departed.as_ref().is_some_and(|gone| !gone.quit);
                // 아무도 없는 나라에는 누구나 바로 앉는다. 그래도 누구의 자리인지는 모두 말한다.
                let first_lost = seats().position(lost).filter(|_| player.is_none());
                let away = first_lost.map(|i| nation.seats[i].name.clone());
                let missing = if player.is_some() {
                    absent.map(|seat| seat.name.clone()).collect()
                } else if away.is_some() {
                    let others =
                        absent.filter(|seat| !seat.quit && Some(&seat.name) != away.as_ref());
                    others.map(|seat| seat.name.clone()).collect()
                } else {
                    Vec::new()
                };
                FactionSlot {
                    key: faction.key.clone(),
                    name: faction.name.clone(),
                    partners: seated.collect(),
                    missing,
                    shares: player.is_some()
                        && self.free_seat(FactionId::from_index(index)).is_some(),
                    away,
                    player,
                    opponent: nation.led,
                }
            })
            .collect();
        // 대전을 하던 사람들이 끊겨 빈 방을 새로 여는 사람은 그 전의 설정에서 시작한다([`Room::join`]).
        let home = self.home.as_ref().filter(|_| !searching && self.is_free());
        let info = Info {
            match_key: self.match_key.clone(),
            scenario: self.map.scenario().into(),
            time_limit: self.limit,
            fill: home.map_or(self.fill, |home| home.fill),
            searching,
            phase: self.phase,
            tick: self.state.tick,
            host: self.host().filter(|_| !searching).map(|host| host.name),
            factions,
        };
        // 받는 쪽이 없어도(HTTP 서버가 없는 테스트) 값은 남겨 둔다.
        self.info.send_replace(info);
    }

    // ---- 세션이 보낸 일 ----

    /// 세션이 보낸 일 하나를 처리한다. 끝나면 [`Room::settle`]을 부른다.
    pub fn handle(&mut self, event: Event) {
        match event {
            Event::Join {
                client,
                name,
                faction,
                token,
                beside,
                scenario,
                versus,
                outbox,
                dropped,
            } => {
                let hello = Hello {
                    caller: Caller {
                        client,
                        name,
                        token,
                        outbox,
                        dropped,
                    },
                    faction,
                    beside,
                    scenario,
                    versus,
                };
                self.join(hello);
            }
            Event::Leave { client } => {
                if let Some(place) = self.find(client) {
                    tracing::info!(name = %self.seat_at(place).name, "player left");
                    self.drop_player(place, false);
                } else {
                    self.forget_asking(client);
                }
            }
            Event::Quit { client } => {
                if let Some(place) = self.find(client) {
                    tracing::info!(name = %self.seat_at(place).name, "player quit");
                    let carried_on = self.carries_on(place.faction);
                    self.drop_player(place, true);
                    if carried_on {
                        self.lose_the_last(place.faction);
                    }
                    self.give_up_seat(place);
                    self.turn_away_unanswered(place.faction);
                    self.go_on_searching();
                    if !self.is_searching() {
                        self.go_home();
                    }
                } else {
                    self.forget_asking(client);
                }
            }
            Event::Said { match_key, event } if match_key == self.match_key => self.handle(*event),
            Event::Said { event, .. } => {
                // 다른 판의 이야기다. 명령에는 까닭을 답하고, 나머지는 답이 없는 메시지라 버린다.
                if let Event::Command { client, seq, .. } = *event {
                    self.answer(client, seq, Err(RejectReason::Stale), self.state.tick + 1);
                }
            }
            Event::Welcomed { client } => {
                if let Some(place) = self.find(client)
                    && let Some(player) = self.player_mut(place)
                {
                    player.came_with.clear();
                }
            }
            Event::HeardHandOver {
                client,
                nth,
                regular,
            } => {
                if let Some(place) = self.find(client)
                    && let Some(player) = self.player_mut(place)
                {
                    player.heard = nth;
                    // 소식마다 가는 ping까지 세면, 소식이 잇달아 갈 때 금방 차 버린다.
                    if regular {
                        let unread = &mut self.seat_mut(place).unread;
                        let reached = |unread: &Unread| unread.nth.is_some_and(|at| at <= nth);
                        for unread in unread.iter_mut().filter(|unread| reached(unread)) {
                            unread.answers += 1;
                        }
                        unread.retain(|unread| !unread.is_settled());
                    }
                }
            }
            Event::Quiet { client, quiet } => {
                if let Some(place) = self.find(client)
                    && let Some(player) = self.player_mut(place)
                {
                    player.quiet = quiet;
                    if quiet {
                        self.lose(place);
                    }
                    self.status_dirty = true;
                }
            }
            Event::Command { client, seq, order } => self.command(client, seq, order),
            Event::Keep { client, kept, slot } => {
                self.keep(client, kept);
                drop(slot);
            }
            Event::HandOver { client, what, to } => self.hand_over(client, &what, to),
            Event::Appoint { client, seat } => self.appoint(client, seat),
            Event::RemovePartner { client, seat } => self.remove_partner(client, seat),
            Event::AnswerJoin {
                client,
                request,
                accept,
            } => self.answer_join(client, request, accept),
            Event::Start { client } => self.start(client),
            Event::SetPause { client, paused } => self.set_pause(client, paused),
            Event::SetReading { client, reading } => {
                if let Some(place) = self.find(client)
                    && let Some(player) = self.player_mut(place)
                    && player.reading != reading
                {
                    player.reading = reading;
                    self.status_dirty = true;
                }
            }
            Event::SetSpeed { client, speed } => self.set_speed(client, speed),
            Event::SetTimeLimit { client, ticks } => self.set_time_limit(client, ticks),
            Event::SetOpponents { client, fill } => {
                if self.as_host(client).is_some() && self.in_open_lobby() && self.fill != fill {
                    self.fill = fill;
                    self.status_dirty = true;
                }
            }
            Event::SetScenario { client, scenario } => self.set_scenario(client, &scenario),
            Event::TakeFaction { client, faction } => self.take_faction(client, &faction),
            Event::Rematch { client } => {
                self.rematch_wanted = self.as_host(client).is_some() && self.phase != Phase::Lobby;
            }
            Event::Stop { client } => {
                self.stop_wanted =
                    self.as_host(client).is_some() && self.phase == Phase::Running && self.revealed;
            }
            Event::Watch {
                token,
                match_key,
                tick,
                reply,
            } => self.watch(&token, &match_key, tick, reply),
            Event::Kick { client, error } => {
                if let Some(place) = self.find(client) {
                    self.send(place, Outgoing::Error(error));
                    self.drop_player(place, false);
                } else if let Some(caller) = self.forget_asking(client) {
                    caller.refuse(error.code, error.message);
                }
            }
        }
    }

    /// 들어오겠다는 접속을 앉히거나, 함께 앉겠다는 청으로 받거나, 돌려보낸다. 새로 열 지도를 정해 왔으면 루프가 그 지도를 연 다음에
    /// 다시 부른다([`Room::change_map`]).
    fn join(&mut self, hello: Hello) {
        let seat = self.find_seat(&hello);
        if seat.is_ok() && !self.is_searching() {
            if hello.versus {
                self.leave_home();
            } else if hello.scenario.is_some() && self.is_free() {
                // 대전을 하던 사람들이 끊겨 빈 방을 새로 여는 사람이다. 지도는 이 사람이 정했다.
                self.fill = self.home.take().map_or(self.fill, |home| home.fill);
            }
        }
        let index = match seat {
            Ok(Door::Seat(index)) => index,
            Ok(Door::Open(map)) => {
                self.map_wanted = Some(Wanted {
                    limit: map.world.time_limit,
                    map,
                    then: Some(Box::new(hello)),
                });
                return;
            }
            Err((code, message)) => return hello.caller.refuse(code, message),
        };
        let Hello {
            caller,
            faction: faction_key,
            beside,
            scenario: _,
            versus,
        } = hello;
        let faction = FactionId::from_index(index);
        let nation = &self.nations[index];

        // 시작할 때 비어 있던 나라는 그 판이 끝날 때까지 상대가 맡는다.
        if nation.led {
            let why = format!("faction {faction_key:?} is led by an opponent");
            caller.refuse(ErrorCode::FactionTaken, why);
            return;
        }

        let token = &caller.token;
        let held = |seat: &Seat| {
            let player = seat.player.as_ref();
            player.map_or_else(|| seat.was_held_by(token), |p| p.is_proven_by(token))
        };
        let seat = match nation.seats.iter().position(held) {
            _ if nation.is_empty() => self.seat_in_empty(faction, &caller.name, token),
            Some(own) => SeatId::from_index(own),
            None if beside => {
                self.ask(faction, caller);
                return;
            }
            None => {
                let why = format!("faction {faction_key:?} is taken");
                caller.refuse(ErrorCode::FactionTaken, why);
                return;
            }
        };
        if versus && self.search.is_none() {
            self.search = Some(Search {
                left: self.search_time,
            });
            self.fill = true;
            tracing::info!(room = %self.id, "looking for an opponent");
        }
        self.sit(Place { faction, seat }, caller);
    }

    /// 이 자리에 앉힌다. 같은 참가자의 앞 연결이 앉아 있으면 그것을 밀어낸다.
    fn sit(&mut self, place: Place, caller: Caller) {
        let Caller {
            client,
            name,
            token: came_with,
            outbox,
            dropped,
        } = caller;
        let mut order = None;
        if let Some(old) = self.player_mut(place) {
            // 서버가 아직 살아 있다고 여기는 연결 위로 같은 참가자가 다시 접속했다. 들어온
            // 순서를 이어받으므로 호스트는 그대로 호스트다.
            order = Some(old.order);
            // 옛 연결이 다른 창의 것이면 그 창에 알린다. 그 창은 토큰을 버린다. 알리지 않으면 그 토큰으로 다시
            // 접속해, `Welcome`이 아직 닿지 않은 이 연결을 도로 밀어낼 수 있다.
            if let Some(dropped) = old.dropped.take() {
                let _ = dropped.send(ErrorMessage {
                    code: ErrorCode::FactionTaken,
                    message: "another connection took the place over".into(),
                    fatal: true,
                });
            }
            self.drop_player(place, false);
            self.turns.retain(|turn| turn.place != Some(place)); // 바로 위에서 이어받았다
        }
        if order.is_none()
            && let Some(turn) = self.take_turn(place, &name)
        {
            self.take_command_back(place, &turn);
            order = Some(turn.order);
        }
        let order = order.unwrap_or_else(|| {
            self.joins += 1;
            self.joins
        });

        let view = self.view_for(place.faction);
        let token = new_token();
        let (faction, number) = (place.faction.index(), place.seat.get());
        let key = &self.engine.world().factions[faction].key;
        tracing::info!(name = %name, faction = %key, seat = number, "player joined");
        let seat = self.seat_mut(place);
        // 새로고침한 사람이 다시 말할 때까지 다 읽은 것으로 보이지 않게, 읽던 것을 이어받는다.
        let before = seat.departed.take();
        let own = before.filter(|d| d.name == name);
        if seat.name != name {
            seat.missed.clear(); // 다른 사람이 겪은 일이다
        }
        let reading = own.as_ref().is_some_and(|d| d.reading);
        // 끊긴 사람이 다른 나라를 골라 돌아왔으면, 앞 나라의 끊긴 사람으로 남지 않는다. 이름이 같은 사람이 둘일 수 있으므로
        // (한 브라우저의 두 창은 같은 이름으로 시작한다), 제 나라로 돌아온 사람은 다른 나라에 있던 사람이 아니고, 그 이름으로
        // 끊긴 사람이 여럿이면 누가 돌아왔는지 모르므로 모두 둔다.
        // 끝난 판에서는 나간 자리를 적어 두지 않아 제 나라로 돌아온 사람인지 모르므로 그대로 둔다.
        if own.is_none() && self.phase == Phase::Running {
            let same_name = |seat: &Seat| seat.departed.as_ref().is_some_and(|d| d.name == name);
            let mut gone = self.seats().filter(|(_, seat)| same_name(seat));
            let only = match (gone.next(), gone.next()) {
                (Some((only, _)), None) => Some(only),
                _ => None,
            };
            drop(gone);
            if let Some(only) = only {
                self.seat_mut(only).departed = None;
                self.touch(only.faction); // 기다리던 총사령관이었으면 그 일을 이제 남은 사람이 한다
            }
        }
        // 받아 준 사람이다. 전의 거절로 막지 않는다.
        let declined = &mut self.nations[faction].declined;
        declined.retain(|(_, declined)| *declined != name);
        if let Some(home) = &mut self.home {
            home.away.retain(|&gone| gone != place);
            home.leaving = false;
        }
        let seat = self.seat_mut(place);
        seat.used = true;
        seat.quit = false;
        seat.name.clone_from(&name);
        seat.player = Some(Player {
            client,
            name,
            place,
            order,
            token: token.clone(),
            came_with,
            quiet: false,
            reading,
            last_view: Arc::new(view.clone()),
            told: 0,
            asked: Vec::new(),
            news: 0,
            heard: 0,
            outbox,
            dropped: Some(dropped),
        });
        self.go_on_searching(); // 이 사람이 기다리던 상대일 수 있다
        self.touch(place.faction);
        self.welcome(place, token, view);
        self.tell_missed(place);
        self.turn_away_late(place.faction); // 이 사람이 마지막 자리에 앉았을 수 있다
        self.status_dirty = true;
    }

    /// `hello`가 말하는 지도와 나라를 찾는다. 들어올 수 없으면 그 까닭이다.
    ///
    /// 지도를 정해 온 사람에게 방이 비어 있으면(아무도 없는 대기실이나 끝난 판) 그 지도로 새로 연다. 흐르는 판은 비어 있어도
    /// 접지 않는다.
    fn find_seat(&self, hello: &Hello) -> Result<Door, (ErrorCode, String)> {
        if self.search.is_some() {
            return self.find_rival_seat(hello);
        }
        if hello.versus {
            return self.find_versus_seat();
        }
        let map = match hello.scenario.as_deref() {
            None => &self.map,
            Some(asked) => self
                .maps
                .get(asked)
                .ok_or_else(|| (ErrorCode::WrongScenario, format!("unknown map {asked:?}")))?,
        };
        let index = map.faction(&hello.faction).ok_or_else(|| {
            let message = format!("unknown faction {:?}", hello.faction);
            (ErrorCode::UnknownFaction, message)
        })?;
        if hello.scenario.is_some() && self.is_free() && !self.is_fresh(map) {
            return Ok(Door::Open(Arc::clone(map)));
        }
        if *map != self.map {
            let message = format!("this match is on the map {:?}", self.map.scenario());
            return Err((ErrorCode::WrongScenario, message));
        }
        Ok(Door::Seat(index))
    }

    /// 아무도 없는 대기실이나 끝난 판인가. 들어오는 사람이 지도를 정할 수 있다.
    fn is_free(&self) -> bool {
        self.phase != Phase::Running && self.players().next().is_none()
    }

    /// 지도 `map`을 막 연 그대로인 대기실인가. 앞에 있던 사람이 제한 시간을 바꿔 두었으면 아니다.
    fn is_fresh(&self, map: &Map) -> bool {
        self.phase == Phase::Lobby && *map == *self.map && self.limit == self.map.world.time_limit
    }

    /// 대전의 상대를 처음 찾는 사람이 앉을 나라. 방이 비어 있어야 한다. 흐르는 판은 비어 있어도 접지 않는다.
    ///
    /// 누가 앉은 적이 있는 대기실은 새로 연다. 그 사람들의 자리와 토큰이 남아 있으면, 대전에 토큰으로 들어오거나 한 나라에
    /// 자리가 둘이 된다.
    fn find_versus_seat(&self) -> Result<Door, (ErrorCode, String)> {
        let refuse = |why: &str| (ErrorCode::NoVersus, why.to_string());
        let map = self.maps.versus().and_then(|name| self.maps.get(name));
        let map = map.ok_or_else(|| refuse("this server has no map for a versus match"))?;
        if !self.is_free() {
            return Err(refuse("there is a match here already"));
        }
        let untouched = self.seats().all(|(_, seat)| !seat.used);
        Ok(match untouched && self.is_fresh(map) {
            true => Door::Seat(0),
            false => Door::Open(Arc::clone(map)),
        })
    }

    /// 누가 상대를 찾는 대기실에 온 사람이 앉을 나라. 찾던 사람이 돌아왔으면 그 나라이고, 아니면 함께 찾는 사람만 남은
    /// 나라에 앉는다. 막 끊긴 사람의 나라는 그 사람을 기다린다. 대전은 나라마다 한 사람이라, 함께 앉겠다는 청은 받지 않는다.
    fn find_rival_seat(&self, hello: &Hello) -> Result<Door, (ErrorCode, String)> {
        let token = &hello.caller.token;
        let own = |(_, seat): &(Place, &Seat)| match &seat.player {
            Some(player) => player.is_proven_by(token),
            None => seat.was_held_by(token),
        };
        let refuse = |why: &str| (ErrorCode::NoVersus, why.to_string());
        if let Some((place, _)) = self.seats().find(own) {
            return Ok(Door::Seat(place.faction.index()));
        }
        if !hello.versus {
            return Err(refuse("someone looks for an opponent here"));
        }
        let index = self.nations.iter().position(Nation::is_deserted);
        let index = index.ok_or_else(|| refuse("two have found each other already"))?;
        Ok(Door::Seat(index))
    }

    /// 대전의 상대를 찾는 중인가.
    pub fn is_searching(&self) -> bool {
        self.search.is_some()
    }

    /// 상대를 찾는 남은 시간. 찾지 않거나 시간이 다 됐으면 `None`이다.
    pub fn search_left(&self) -> Option<Duration> {
        let left = self.search.as_ref()?.left;
        (!left.is_zero()).then_some(left)
    }

    /// 상대를 찾는 남은 시간을 적는다. 시간이 가는 것만으로는 상태를 보내지 않는다. 0이면 그만 찾는다.
    pub fn set_search_left(&mut self, left: Duration) {
        if let Some(search) = &mut self.search {
            search.left = left;
            if left.is_zero() {
                self.go_on_searching();
            }
        }
    }

    /// 상대를 찾는 대기실을 지금의 사람들로 다시 본다. 자리가 다 찼거나 그만 찾을 때가 되었으면 시작하고, 아무도 남지 않았으면
    /// 찾기 전으로 되돌린다. 막 끊긴 사람이 있으면 돌아오거나 기다림이 끝날 때까지 둔다.
    fn go_on_searching(&mut self) {
        let Some(search) = &self.search else {
            return;
        };
        let alone = self.nations.iter().any(Nation::is_empty);
        let nobody = self.players().next().is_none();
        let awaited = self.seats().any(|(_, seat)| seat.is_awaited());
        if !alone || (!nobody && !awaited && search.left.is_zero()) {
            self.search = None;
            self.versus = true;
            self.begin();
        } else if nobody && !awaited {
            tracing::info!(room = %self.id, "nobody looks for an opponent any more");
            self.search = None;
            self.go_home();
        }
    }

    /// 대전을 누른 사람이 빈방에 들어온다. 돌아갈 곳을 적어 두고, 전에 있던 사람들의 차례를 잊는다: 둘째로 누른 사람이 이
    /// 방에 먼저 왔던 적이 있어도, 호스트는 먼저 누른 사람이다.
    fn leave_home(&mut self) {
        // 대전이 끝난 자리에서 또 누르면, 돌아갈 곳은 처음의 방이다.
        let home = self.home.get_or_insert_with(|| Home {
            map: Arc::clone(&self.map),
            limit: self.limit,
            fill: self.fill,
            away: Vec::new(),
            leaving: false,
        });
        home.away.clear(); // 그 사람들이 보던 결과는 이제 없다
        self.turns.clear();
        // 막 끊긴 사람이 돌아와 답하기를 기다리던 청이다. 그 대기실은 이제 없다.
        for nation in &mut self.nations {
            nation.turn_everyone_away();
        }
    }

    /// 대전을 하던 방이 비었으면 누르기 전의 지도와 설정으로 돌아간다. 흐르는 판은 비어 있어도 접지 않는다.
    ///
    /// 스스로 나간 다음에만 부른다. 끊긴 사람은 새로고침하는 중일 수 있고, 지도가 바뀌면 보던 결과와 제 나라를 잃는다. 그래서
    /// 막 끊긴 사람이 있으면 그 사람을 그만 기다릴 때([`Room::stop_expecting`]) 돌아간다.
    fn go_home(&mut self) {
        if !self.is_free() {
            return;
        }
        if let Some(home) = &mut self.home
            && !home.away.is_empty()
        {
            home.leaving = true;
            return;
        }
        let Some(home) = self.home.take() else {
            return;
        };
        self.fill = home.fill;
        self.status_dirty = true;
        if home.map != self.map || home.limit != self.limit {
            self.map_wanted = Some(Wanted {
                map: home.map,
                limit: home.limit,
                then: None,
            });
        }
    }

    /// 대전을 한 뒤 막 끊겨, 돌아오면 보던 것을 다시 볼 사람들의 자리. 이들을 기다리는 동안 방은 대전 전으로 돌아가지 않는다.
    pub fn expected(&self) -> Vec<Place> {
        self.home.as_ref().map_or(Vec::new(), |h| h.away.clone())
    }

    /// 이 자리의 사람을 그만 기다린다. 다른 사람이 모두 스스로 나갔으면 방은 대전 전으로 돌아간다.
    pub fn stop_expecting(&mut self, place: Place) {
        let Some(home) = &mut self.home else {
            return;
        };
        home.away.retain(|&gone| gone != place);
        if home.leaving {
            self.go_home();
        }
    }

    /// 사람이 이것저것 고를 수 있는 대기실인가. 대전의 상대를 찾는 대기실은 아니다.
    fn in_open_lobby(&self) -> bool {
        self.phase == Phase::Lobby && self.search.is_none()
    }

    /// 대기실의 지도를 바꾸기로 한다. 바꾸는 것은 루프가 부르는 [`Room::change_map`]이다.
    fn set_scenario(&mut self, client: ClientId, scenario: &str) {
        let Some(place) = self.as_host(client) else {
            return;
        };
        if !self.in_open_lobby() {
            return;
        }
        let Some(map) = self.maps.get(scenario).map(Arc::clone) else {
            let message = format!("unknown map {scenario:?}");
            self.warn(place, ErrorCode::WrongScenario, message);
            return;
        };
        if map == self.map {
            return;
        }
        // 누구를 내보낼지는 서버가 정하지 않는다. 한 나라를 함께 맡은 사람들은 함께 옮기므로 나라로 센다.
        let taken = self.nations.iter().filter(|n| !n.is_empty()).count();
        let seats = map.world.factions.len();
        if taken > seats {
            let message = format!("the map has {seats} factions for the {taken} that are led");
            self.warn(place, ErrorCode::TooManyPlayers, message);
            return;
        }
        let limit = map.world.time_limit;
        if let Some(home) = &mut self.home {
            // 대전 뒤의 대기실에서 고른 지도다. 모두 나가도 보통 대기실처럼 남는다.
            home.map = Arc::clone(&map);
            home.limit = limit;
        }
        self.map_wanted = Some(Wanted {
            map,
            limit,
            then: None,
        });
    }

    /// 이 접속이 앉은 자리의 계획을 맡아 두고, 같은 나라의 다른 사람에게도 준다. 앞의 것은 버린다.
    fn keep(&mut self, client: ClientId, kept: Kept) {
        let Some(place) = self.find(client) else {
            return;
        };
        if let Some(shelf) = &self.shelf {
            shelf.put(File::Plans(place), kept.clone());
        }
        let plans = Arc::clone(&kept.plans);
        let seat = self.seat_mut(place);
        seat.kept = Some(kept);
        // 닿은 뒤에 맡긴 계획에는 넘겨받은 것이 들어 있다.
        let heard = seat.player.as_ref().map_or(0, |player| player.heard);
        seat.unread
            .retain(|unread| unread.nth.is_none_or(|nth| nth > heard));
        for partner in self.seated(place.faction) {
            if partner != place {
                let (seat, plans) = (place.seat, Arc::clone(&plans));
                self.send(partner, Outgoing::PartnerPlans { seat, plans });
            }
        }
    }

    /// 끝난 판을 다시 보게 한다. **끝난 판의 안개 없는 지도로 가는 문은 이것 하나다.** 판이 끝났고, 지금 이 판에 앉아 있는 사람이
    /// 이 판을 두고 청했을 때만 연다. 진 사람도 앉아 있으면 본다.
    fn watch(&mut self, token: &str, match_key: &str, tick: u64, reply: oneshot::Sender<Watched>) {
        let viewer = self.players().find(|p| p.token == token).map(|p| p.place);
        let (Phase::Ended, true, Some(viewer)) = (self.phase, match_key == self.match_key, viewer)
        else {
            let _ = reply.send(Watched::Refused);
            return;
        };
        let film = self.film.get_or_insert_with(|| {
            // 호스트가 끝낸 판도 원래의 제한 시간으로 돌린다. 어디서 끝났는지는 기록과 `end`가 안다.
            let mut world = self.engine.world().clone();
            world.time_limit = self.limit;
            Film::start(Reel {
                world,
                source: match &self.storage {
                    Some(storage) => Source::File(storage.log_path()),
                    None => Source::Memory(std::mem::take(&mut self.tape)),
                },
                seed: self.state.seed,
                end: self.state.tick,
                hash: self.state.hash(),
            })
        });
        film.ask(viewer, Ask { tick, reply });
    }

    /// 진영마다 이 판에서 상대의 방침. 적어 두지 않고 판의 시드로 다시 정한다. 시드는 로그와 상태에 있으므로
    /// 복구한 판에서도 같다.
    fn policies(&self) -> Vec<Policy> {
        let written: Vec<Written> = self.nations.iter().map(|n| n.written).collect();
        opponent::settle(&written, self.state.seed)
    }

    /// 상대가 맡았지만 아직(또는 이제) 아무도 앉지 않은 나라와 그 방침. 도는 판의 지지 않은 나라만이다.
    pub fn vacant_seats(&self) -> Vec<(FactionId, Policy)> {
        if self.phase != Phase::Running {
            return Vec::new();
        }
        let vacant = |f: &FactionId| {
            let index = f.index();
            self.nations[index].opponent.is_none()
                && self.state.factions[index].defeat.is_none()
                && self.nations[index].seatings < MOST_SEATINGS
        };
        let policies = self.policies();
        let seats = self.opponents().filter(vacant);
        seats.map(|f| (f, policies[f.index()])).collect()
    }

    /// 상대를 앉히고 지금의 판을 보인다. 이 자리의 명령([`Event::Command`])에 붙일 번호를 돌려준다. `line`을
    /// 방이 버리면 자리가 끝난 것이다.
    ///
    /// # Panics
    ///
    /// 상대가 맡은 진영([`Room::vacant_seats`])이 아니면 멈춘다.
    pub fn seat(&mut self, faction: FactionId, line: mpsc::Sender<News>) -> ClientId {
        let index = faction.index();
        assert!(self.nations[index].led, "상대가 맡은 진영에만 앉힌다");
        self.nations[index].seatings += 1;
        self.joins += 1;
        // 세션의 번호는 1부터 세므로 겹치지 않는다.
        let client = ClientId(u64::MAX - self.joins);
        let name = &self.engine.world().factions[index].name;
        tracing::info!(faction = %name, "opponent seated");
        // 혼자 하는 사람은 이 로그를 제 터미널에서 본다. 누가 언제 치러 나서는지는 켜야만 보인다(`--log-level`).
        tracing::debug!(faction = %name, policy = ?self.policies()[index], "the policy of an opponent");
        let scene = self
            .scene
            .get_or_insert_with(|| Arc::new(self.engine.world().clone()));
        let sight = Sight::new(Arc::clone(scene), Arc::new(self.state.clone()), faction);
        // 막 만든 통로라 자리가 있다.
        let _ = line.try_send(News::Look(sight));
        self.nations[index].opponent = Some(Seated { client, line });
        client
    }

    /// 참가자에게 판을 처음부터 보낸다: 접속했을 때와 새 판이 열렸을 때.
    fn welcome(&mut self, place: Place, token: String, view: View) {
        let welcome = Outgoing::Welcome {
            map: Arc::clone(&self.map),
            place,
            token,
            status: self.status(),
            match_key: self.match_key.clone(),
            pending_commands: self.pending(place.faction),
            kept_plans: self.seat_at(place).kept.clone(),
        };
        self.send(place, welcome);
        self.introduce_partners(place);
        let whole = self.revealed;
        self.send(place, Outgoing::Snapshot { view, whole });
        self.tell_unread(place);
    }

    /// 접수한 뒤 아직 틱에 반영하지 않은 이 진영의 명령. 접수한 차례다.
    fn pending(&self, faction: FactionId) -> Vec<Order> {
        let commands = self.queue.iter().map(|q| &q.command);
        let own = commands.filter(|c| c.faction == faction);
        own.map(|c| c.order.clone()).collect()
    }

    /// 호스트가 상대만 남은 판을 끝냈는가. 참이면 [`Room::stop`]을 부른다.
    pub fn stop_wanted(&self) -> bool {
        self.stop_wanted
    }

    /// 판을 지금 틱에서 끝낸다. 제한 시간을 지금 틱으로 당기는 것이라, 이기는 쪽은 제한 시간이 다 됐을 때와 같다
    /// (rules.md §10.3).
    ///
    /// 디스크에 쓰므로 [`Room::tick`]처럼 부른다. 실패하면 방을 멈춰야 한다.
    pub fn stop(&mut self) -> Result<(), PersistError> {
        self.stop_wanted = false;
        if let Some(storage) = &mut self.storage {
            storage.stop(&self.state, self.limit)?;
        }
        persist::stop_now(&mut self.engine, &self.state);
        self.phase = Phase::Ended;
        self.paused = None;
        self.resumed_by = None;
        self.queue.clear(); // 상대가 다음 틱에 하려던 것이다
        self.send_computers_away();
        self.status_dirty = true;
        tracing::info!(room = %self.id, tick = self.state.tick, "the host ended the match");
        Ok(())
    }

    /// 호스트가 도중에 끝낸 판인가.
    fn stopped(&self) -> bool {
        self.engine.world().time_limit != self.limit
    }

    /// 이 판의 제한 시간을 바꾼다.
    fn put_time_limit(&mut self, limit: Option<u64>) {
        let mut world = self.map.world.clone();
        world.time_limit = limit;
        self.engine = Engine::new(world);
        self.limit = limit;
        // 앞 판의 상대에게 보이던 판의 데이터다. 남겨 두면 새 판의 상대가 옛 제한 시간으로 본다.
        self.scene = None;
    }

    /// 호스트가 새 판을 청했는가. 참이면 [`Room::rematch`]를 부른다.
    pub fn rematch_wanted(&self) -> bool {
        self.rematch_wanted
    }

    /// 하던 판의 기록을 남겨 두고, 같은 시나리오의 새 판을 대기실에서 연다. 참가자는 진영을 잡은 채로
    /// 새 판의 `Welcome`과 스냅샷을 받는다. 시드는 하나 올린다. 같은 시드면 같은 명령에 같은
    /// 전투가 되풀이된다.
    ///
    /// 디스크를 읽고 쓰므로 [`Room::tick`]처럼 부른다. 실패하면 방을 멈춰야 한다.
    pub fn rematch(&mut self) -> Result<(), PersistError> {
        self.rematch_wanted = false;
        self.open_match(Arc::clone(&self.map), self.limit)
    }

    /// 지도를 바꿔 달라고 했는가. 참이면 [`Room::change_map`]을 부른다.
    pub fn map_wanted(&self) -> bool {
        self.map_wanted.is_some()
    }

    /// 고른 지도로 새 대기실을 연다. 사람은 나라에 새로 앉고(`seat_people`), 제한 시간과 배속은 그 지도의 것이 된다(대전 전으로
    /// 돌아갈 때의 제한 시간은 그때의 것이다).
    /// 그 지도를 정해 들어오려던 사람이 있으면 이어서 앉힌다.
    ///
    /// 디스크에 쓰므로 [`Room::tick`]처럼 부른다. 실패하면 방을 멈춰야 한다.
    pub fn change_map(&mut self) -> Result<(), PersistError> {
        let Some(Wanted { map, limit, then }) = self.map_wanted.take() else {
            return Ok(());
        };
        self.open_match(map, limit)?;
        if let Some(hello) = then {
            self.join(*hello);
        }
        Ok(())
    }

    /// 지금 판을 접고 지도 `map`에서 제한 시간이 `limit`인 새 판의 대기실을 연다.
    fn open_match(&mut self, map: Arc<Map>, limit: Option<u64>) -> Result<(), PersistError> {
        let seed = self.state.seed.wrapping_add(1);
        self.shelf = None; // 남은 것을 다 적은 다음에 판의 디렉토리를 옮긴다
        self.film = None; // 로그를 읽고 있으면 옮길 수 없다. 도중이어도 멈춘다
        self.tape = Tape::default();
        if let Some(storage) = self.storage.take() {
            self.storage = Some(storage.restart(&self.state, header(&self.id, &map, seed))?);
        }
        let changed = map != self.map;
        let before = std::mem::replace(&mut self.map, map);
        // 호스트가 끝낸 판은 엔진의 제한 시간이 끝낸 틱으로 당겨져 있다. 그래서 같은 지도라도 엔진을 새로 만든다.
        self.put_time_limit(limit);
        self.save_time_limit()?;
        self.match_key = match_key(self.storage.as_ref())?;
        self.shelf = self
            .storage
            .as_ref()
            .map(|storage| Shelf::open(storage.dir(), &self.match_key));
        if changed {
            let policies = self.map.policies.iter();
            let fresh = policies.map(|&written| Nation::new(written, false));
            let old = std::mem::replace(&mut self.nations, fresh.collect());
            let moved = seat_people(old, &before, &mut self.nations, &self.map);
            // 앞 지도의 번호는 새 지도에서 다른 나라다. 함께 맡던 사람이 옮긴 나라의 것만 따라가고, 나머지는 이름으로 알아본다.
            for turn in &mut self.turns {
                turn.place = turn.place.and_then(|Place { faction, seat }| {
                    let faction = moved[faction.index()]?;
                    Some(Place { faction, seat })
                });
            }
            let old_turns = self.turns.len().saturating_sub(MOST_TURNS);
            self.turns.drain(..old_turns);
        }
        self.state = self.engine.initial_state(seed);
        for index in 0..self.nations.len() {
            let faction = FactionId::from_index(index);
            let commander = self.acting_commander(faction);
            let before = self.nations[index].crew.commander;
            if commander != before {
                let seat = before;
                self.pass_command(Place { faction, seat }, commander);
            }
            self.nations[index].begin_again(&self.state, faction, commander);
        }
        self.crews_unsaved = true;
        self.phase = Phase::Lobby;
        self.versus = false;
        self.paused = None;
        self.resumed_by = None;
        self.speed = self.first_speed();
        self.speed_by = None;
        self.queue.clear();
        self.revealed = false;
        self.stats = TickStats::default();
        tracing::info!(room = %self.id, seed, scenario = self.map.scenario(), "a new match opened");
        for place in self.places() {
            self.welcome_again(place);
        }
        self.status_dirty = true;
        Ok(())
    }

    /// 이 자리에 사람이 앉아 있으면, 그 접속에 앉은 나라와 판을 처음부터 다시 알린다.
    fn welcome_again(&mut self, place: Place) {
        let view = self.view_for(place.faction);
        let Some(player) = self.player_mut(place) else {
            return;
        };
        player.last_view = Arc::new(view.clone());
        let token = player.token.clone();
        self.welcome(place, token, view);
    }

    /// 호스트인 참가자의 자리. 참가자지만 호스트가 아니면 `NOT_HOST`를 보낸다.
    fn as_host(&mut self, client: ClientId) -> Option<Place> {
        let place = self.find(client)?;
        if self.host().map(|host| host.place) != Some(place) {
            self.send(
                place,
                Outgoing::Error(ErrorMessage {
                    code: ErrorCode::NotHost,
                    message: "only the host can do that".into(),
                    fatal: false,
                }),
            );
            return None;
        }
        Some(place)
    }

    fn start(&mut self, client: ClientId) {
        if self.as_host(client).is_none() || self.phase != Phase::Lobby {
            return;
        }
        if self.is_searching() {
            self.set_search_left(Duration::ZERO); // 상대를 그만 찾는다
        } else {
            self.begin();
        }
    }

    /// 대기실의 판을 시작한다.
    fn begin(&mut self) {
        self.gather_charges();
        self.phase = Phase::Running;
        for nation in &mut self.nations {
            nation.led = self.fill && nation.is_empty();
            if nation.led && nation.seats.len() > 1 {
                nation.start_over(); // 거기 앉던 사람들은 이제 돌아올 데가 없다
                self.crews_unsaved = true;
            }
        }
        for index in 0..self.nations.len() {
            self.turn_away_late(FactionId::from_index(index));
        }
        tracing::info!(room = %self.id, "match started");
        let quiet = self.players().find(|p| p.quiet).map(|p| p.place);
        if let Some(place) = quiet {
            self.lose(place); // 대기실에서 조용해진 사람이다
        }
        // 혼자 읽는 사람은 그 화면이 스스로 기다리게 한다(client/src/guide.ts).
        if self.players().count() > 1 && self.players().any(|p| p.reading) && self.is_running() {
            self.pause(Pause::Reading);
        }
        self.status_dirty = true;
    }

    fn set_pause(&mut self, client: ClientId, paused: bool) {
        let Some(person) = self.find(client).and_then(|place| self.person(place)) else {
            return;
        };
        // 대기실에서는 무시한다(protocol.md §6). 이미 그런 판도 그대로 둔다: 멈춘 판을 또 멈춰도 먼저 멈춘 까닭이 남는다.
        if self.phase != Phase::Running || self.paused.is_some() == paused {
            return;
        }
        if paused {
            self.pause(Pause::Player(person));
        } else {
            self.paused = None;
            self.resumed_by = Some(person);
        }
        self.status_dirty = true;
    }

    fn pause(&mut self, cause: Pause) {
        self.paused = Some(cause);
        self.resumed_by = None;
    }

    /// 이 자리에 앉아 있거나, 앉아 있다가 자리를 비운 사람.
    fn person(&self, place: Place) -> Option<Person> {
        let seat = self.seat_at(place);
        let name = match (&seat.player, &seat.departed) {
            (Some(player), _) => &player.name,
            (None, Some(departed)) => &departed.name,
            (None, None) => return None,
        };
        Some(Person {
            place,
            name: name.clone(),
        })
    }

    fn set_speed(&mut self, client: ClientId, speed: u32) {
        let Some(place) = self.as_host(client) else {
            return;
        };
        if self.is_searching() {
            return; // 둘째는 누가 고르지 않은 배속으로 시작한다
        }
        let levels = self.speeds.len();
        let in_range = usize::try_from(speed).is_ok_and(|s| (1..=levels).contains(&s));
        if !in_range {
            self.send(
                place,
                Outgoing::Error(ErrorMessage {
                    code: ErrorCode::InvalidSpeed,
                    message: format!("speed must be 1..{levels}"),
                    fatal: false,
                }),
            );
            return;
        }
        if self.speed != speed {
            self.speed = speed;
            self.speed_by = self.person(place);
            self.status_dirty = true;
        }
    }

    /// 이 판의 제한 시간을 고른다. 대기실이 아니면 무시한다. 다음에 여는 새 판도 이 값으로 시작한다.
    ///
    /// 제한 시간이 있는 판에서만 견줄 생산량을 실으므로(state.md §6) 뷰가 달라진다. 참가자마다 스냅샷을 다시
    /// 보낸다.
    fn set_time_limit(&mut self, client: ClientId, ticks: u64) {
        let Some(place) = self.as_host(client) else {
            return;
        };
        if ticks > MAX_TIME_LIMIT {
            self.send(
                place,
                Outgoing::Error(ErrorMessage {
                    code: ErrorCode::InvalidTimeLimit,
                    message: format!("the time limit must be 0..{MAX_TIME_LIMIT} ticks"),
                    fatal: false,
                }),
            );
            return;
        }
        let limit = (ticks != 0).then_some(ticks);
        if !self.in_open_lobby() || limit == self.limit {
            return;
        }
        // 배속을 고르지 않았으면 판의 길이에 맞는 것으로 함께 바꾼다.
        let untouched = self.speed == self.first_speed();
        if let Some(home) = &mut self.home
            && home.map == self.map
        {
            home.limit = limit; // 위와 같다([`Room::set_scenario`])
        }
        self.put_time_limit(limit);
        self.limit_unsaved = true;
        if untouched {
            self.speed = self.first_speed();
            self.speed_by = None;
        }
        self.send_snapshots();
        self.status_dirty = true;
    }

    /// 고른 제한 시간을 아직 적지 않았는가. 참이면 [`Room::save_time_limit`]을 부른다.
    pub fn limit_unsaved(&self) -> bool {
        self.limit_unsaved
    }

    /// 이 판의 제한 시간을 판의 디렉토리에 적는다. 서버를 껐다 켜도 대기실에서 고른 것이 남는다.
    ///
    /// 디스크에 쓰므로 [`Room::tick`]처럼 부른다. 실패하면 방을 멈춰야 한다: 적지 못한 채 판을 돌리면
    /// 복구한 판이 다른 틱에 끝난다.
    pub fn save_time_limit(&mut self) -> Result<(), PersistError> {
        self.limit_unsaved = false;
        match &self.storage {
            Some(storage) => storage.save_time_limit(self.limit),
            None => Ok(()),
        }
    }

    /// 명령을 접수한다(tick.md §4). 지금 상태로 검증해 결과를 바로 알리고, 통과하면 다음
    /// 틱의 큐에 넣는다. 다음 틱에 엔진이 다시 검증하며, 그때의 검증이 권위다.
    /// 자리에 앉은 사람의 명령에는 반드시 답한다. 브라우저의 참모는 답이 오지 않은 이동을 가는 중으로 보고 다시 내지 않는다
    /// (operations.md §7).
    fn command(&mut self, client: ClientId, seq: u32, order: Option<Order>) {
        let computer = |n: &Nation| n.opponent.as_ref().is_some_and(|s| s.client == client);
        let computer = self.nations.iter().position(computer);
        // 상대가 맡은 나라에는 사람이 없다. 명령의 수는 빈 첫 자리에 센다.
        let led = computer.map(|index| Place::first(FactionId::from_index(index)));
        let Some(place) = self.find(client).or(led) else {
            return;
        };
        self.stats.orders += u32::from(led.is_some());
        let faction = place.faction;
        // 검사의 순서가 거부 사유를 정한다: 단계, 큐, 해석, 누가 맡았는가, 엔진의 검증.
        // 사단에 직접 내리는 명령은 상한에 세지 않는다. 자기 사단의 것만 받고 사단마다 하나만 남으므로,
        // 사단의 수보다 많이 쌓이지 않는다.
        let moved = order.as_ref().and_then(Order::division);
        if moved.is_none() {
            self.seat_mut(place).tried += 1;
        }
        let seat = self.seat_at(place);
        let full = seat.queued >= MAX_QUEUED || seat.tried > MAX_TRIED;
        let result = match order {
            _ if self.phase == Phase::Lobby => Err(RejectReason::MatchNotStarted),
            _ if self.phase == Phase::Ended => Err(RejectReason::MatchOver),
            _ if full && moved.is_none() => Err(RejectReason::QueueFull),
            None => Err(RejectReason::Malformed),
            Some(order) if self.is_out_of_charge(place, &order) => Err(RejectReason::NotYourCharge),
            Some(order) => {
                let command = Command { faction, order };
                // 같은 틱에 먼저 받은 명령을 적용한 상태로 확인한다.
                let planned = &mut self.nations[faction.index()].planned;
                let checked = self.engine.plan(&self.state, &command, planned);
                if checked.is_ok() {
                    if moved.is_some() {
                        // 같은 사단의 앞선 것은 새 것이 대신한다. 사단은 한 나라의 것이고, 그 사이에 맡은
                        // 사람이 바뀌었으면 앞의 것은 다른 사람이 낸 것이다.
                        self.queue.retain(|q| q.command.order.division() != moved);
                    } else {
                        self.seat_mut(place).queued += 1;
                    }
                    self.queue.push(Queued {
                        client,
                        seq,
                        command,
                    });
                }
                checked
            }
        };
        let apply_tick = self.state.tick + 1;
        self.answer(client, seq, result, apply_tick);
    }

    /// 명령의 결과를 보낸 쪽에 알린다. 상대에게는 거부만 알린다.
    fn answer(
        &mut self,
        client: ClientId,
        seq: u32,
        result: Result<(), RejectReason>,
        apply_tick: u64,
    ) {
        let mut computers = self.nations.iter().filter_map(|n| n.opponent.as_ref());
        if let Some(seat) = computers.find(|s| s.client == client) {
            if result.is_err() {
                self.stats.refused += 1;
                // 큐가 찼으면 알리지 못한다. 참모는 시킨 일이 나타나지 않는 것으로 안다.
                let _ = seat.line.try_send(News::Refused(seq));
            }
            return;
        }
        let message = Outgoing::CommandResult {
            seq,
            result,
            apply_tick,
        };
        if let Some(place) = self.find(client) {
            self.send(place, message);
        }
    }
}

/// 방 `id`가 지도 `map`으로 여는 판의 로그의 머리.
fn header(id: &str, map: &Map, seed: u64) -> Header {
    Header {
        sim_version: SIM_VERSION,
        match_id: id.into(),
        scenario: map.scenario().into(),
        seed,
        data_hash: map.data_hash,
    }
}

/// 판의 디렉토리에 남은 자리와 맡은 것과 계획을 되살린다. 적힌 것이 없거나 이 판과 맞지 않으면 모두 첫 자리의 것이다.
fn restore_seats(
    shelf: &Shelf,
    crews: Option<Vec<CrewRecord>>,
    state: &State,
    nations: &mut [Nation],
) {
    let crews = crews.filter(|crews| crews.len() == nations.len());
    let crews = crews.into_iter().flatten().map(CrewRecord::open);
    for (index, (nation, crew)) in nations
        .iter_mut()
        .zip(crews.chain(std::iter::repeat_with(|| None)))
        .enumerate()
    {
        let faction = FactionId::from_index(index);
        if let Some((names, crew)) = crew.filter(|(names, _)| names.len() > 1 && !nation.led) {
            let named = |name: String| Seat {
                used: !name.is_empty(),
                name,
                ..Seat::default()
            };
            nation.seats = names.into_iter().map(named).collect();
            nation.crew = crew;
            nation.crew.follow(state, faction);
        }
        for (i, seat) in nation.seats.iter_mut().enumerate() {
            let place = Place {
                faction,
                seat: SeatId::from_index(i),
            };
            seat.kept = shelf.read(File::Plans(place));
        }
    }
}

/// 상대가 맡은 진영의 키. 번호 순이다.
fn led_keys<'a>(world: &'a World, nations: &[Nation]) -> Vec<&'a str> {
    let factions = world.factions.iter().zip(nations);
    let led = factions.filter(|(_, nation)| nation.led);
    led.map(|(f, _)| f.key.as_str()).collect()
}

/// 세션 토큰: 운영체제의 난수 16바이트를 16진수로.
fn new_token() -> String {
    let mut raw = [0u8; 16];
    // 운영체제의 난수를 읽지 못하는 기계에서는 토큰을 만들 수 없다. 그런 기계에서는
    // 서버를 돌리지 않는다(옛 Go 서버도 이 경우에 멈췄다).
    getrandom::fill(&mut raw).expect("운영체제의 난수를 읽을 수 있다");
    raw.iter().map(|b| format!("{b:02x}")).collect()
}

/// 판을 가리키는 이름. 화면이 새 판과 되감긴 같은 판을 가르는 데 쓴다. 기록이 없는 방의 판은
/// 서버가 꺼지면 사라지므로 아무 이름이나 새로 만든다.
fn match_key(storage: Option<&Storage>) -> Result<String, PersistError> {
    let fresh = new_token();
    match storage {
        Some(storage) => storage.match_key(fresh),
        None => Ok(fresh),
    }
}

fn log_recovery(id: &str, state: &State, notes: &RecoveryNotes) {
    if notes.torn_bytes > 0 {
        tracing::warn!(
            room = id,
            bytes = notes.torn_bytes,
            "cut off the torn end of the command log"
        );
    }
    for path in &notes.set_aside {
        tracing::warn!(room = id, file = %path.display(), "snapshot set aside: newer than the command log");
    }
    for reason in &notes.skipped {
        tracing::warn!(room = id, reason = %reason, "snapshot skipped");
    }
    if state.tick > 0 {
        let from = notes.from_snapshot.map_or_else(
            || "initial state".to_string(),
            |t| format!("snapshot at tick {t}"),
        );
        tracing::info!(room = id, from = %from, tick = state.tick, records = notes.records, "recovered");
        let used = match notes.limit_from {
            LimitFrom::Log => return,
            LimitFrom::File => "the time-limit file",
            LimitFrom::Scenario => "the scenario",
        };
        tracing::warn!(
            room = id,
            used,
            "the log does not say the time limit of this match, as it was written before logs did; \
             it is recorded with the next tick"
        );
    }
}
