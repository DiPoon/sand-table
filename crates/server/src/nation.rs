//! 방이 나라마다 하나씩 두는 것([`Nation`])과, 거기 앉는 사람과 상대.
//!
//! 나라의 것과 사람의 자리([`Seat`])의 것을 가른다. 새 판을 열 때 무엇이 남고 무엇이 새로 시작하는지는
//! [`Nation::begin_again`] 한 곳이 정한다.

use opponent::Written;
use sim::{FactionId, Planned};
use tokio::sync::{mpsc, oneshot};
use view::View;

use crate::maps::Map;
use crate::message::ErrorMessage;
use crate::outbox::Outbox;
use crate::room::ClientId;
use crate::seat::News;
use crate::shelf::Kept;

/// 나라 하나에 대해 방이 아는 것. 판의 상태([`sim::State`])에는 들지 않는다.
#[derive(Debug)]
pub(crate) struct Nation {
    /// 시나리오에 적힌 상대의 방침. 이 판의 방침은 `Room::policies`다.
    pub(crate) written: Written,
    /// 상대가 맡았는가. 시작할 때 정해지고 그 판이 끝날 때까지 그대로다. 앉힌 상대가 거듭 죽은 나라만
    /// 빠진다(`Room::give_up_seats`).
    pub(crate) led: bool,
    /// 앉아 있는 상대. 사람의 자리와 따로다: 호스트도, 참가자의 목록도, 판을 멈출지도 여기를 보지 않는다.
    pub(crate) opponent: Option<Seated>,
    /// 이 판에서 상대를 앉힌 횟수.
    pub(crate) seatings: u32,
    /// 큐의 짓고 만드는 명령과 보내기까지 적용한 것([`sim::Engine::plan`]). 틱마다 비운다.
    pub(crate) planned: Planned,
    /// 사람의 자리.
    pub(crate) seat: Seat,
}

impl Nation {
    /// 아무도 앉지 않은 나라. `led`는 복구한 판에서 상대가 맡고 있었는가이다.
    pub(crate) fn new(written: Written, led: bool, kept: Option<Kept>) -> Nation {
        Nation {
            written,
            led,
            opponent: None,
            seatings: 0,
            planned: Planned::default(),
            seat: Seat {
                kept,
                ..Seat::default()
            },
        }
    }

    /// 같은 지도에서 새 판을 연다. 앉은 사람과 시나리오에 적힌 방침은 남고, 나머지는 앞 판의 것이라 버린다. `kept`는 새
    /// 판에 맡아 둔 계획이다.
    pub(crate) fn begin_again(&mut self, kept: Option<Kept>) {
        self.led = false;
        self.opponent = None;
        self.seatings = 0;
        self.forget_orders();
        self.seat.departed = None;
        self.seat.kept = kept;
        if let Some(player) = &mut self.seat.player {
            player.reading = false; // 새 판에서 읽을지는 화면이 다시 말한다
        }
    }

    /// 기다리던 명령이 틱에 들어갔다. 센 것을 처음으로 되돌린다.
    pub(crate) fn forget_orders(&mut self) {
        self.planned = Planned::default();
        self.seat.queued = 0;
        self.seat.tried = 0;
    }
}

/// 사람의 자리 하나.
#[derive(Debug, Default)]
pub(crate) struct Seat {
    /// 지금 앉아 있는 사람.
    pub(crate) player: Option<Player>,
    /// 시작한 판에서 이 자리를 비운 사람. 지금 누가 앉아 있으면 `None`이다.
    pub(crate) departed: Option<Departed>,
    /// 맡아 둔 계획. 자리를 비워도 이 판이 있는 동안 남는다.
    pub(crate) kept: Option<Kept>,
    /// 큐에 든 명령의 수. 사단에 직접 내린 것은 세지 않는다. 틱마다 0으로 되돌린다.
    pub(crate) queued: usize,
    /// 이 틱에 낸, 거부된 것까지 센 명령의 수.
    pub(crate) tried: usize,
}

impl Seat {
    /// 막 나간 사람이 돌아오기를 기다리는 중인가.
    pub(crate) fn is_awaited(&self) -> bool {
        self.departed.as_ref().is_some_and(|d| d.awaited)
    }
}

/// 지도를 바꾼 대기실에 사람들을 다시 앉힌다. `old`는 지도 `from`의 나라들이고, `new`는 지도 `to`의 빈 나라들이다.
///
/// 새 지도에 같은 나라가 있으면 거기에, 없으면 들어온 차례대로 남은 나라 가운데 앞의 것에 앉는다.
///
/// # Panics
///
/// 사람이 새 지도의 나라보다 많으면 멈춘다. 방은 그런 지도로 바꾸지 않는다.
pub(crate) fn seat_people(old: Vec<Nation>, from: &Map, new: &mut [Nation], to: &Map) {
    let mut homeless = Vec::new();
    for (nation, faction) in old.into_iter().zip(&from.world.factions) {
        let Some(player) = nation.seat.player else {
            continue;
        };
        match to.faction(&faction.key) {
            Some(index) => seat(new, index, player),
            None => homeless.push(player),
        }
    }
    homeless.sort_by_key(|player| player.order);
    for player in homeless {
        let free = new.iter().position(|n| n.seat.player.is_none());
        seat(new, free.expect("나라가 모자라면 바꾸지 않는다"), player);
    }
}

fn seat(nations: &mut [Nation], index: usize, mut player: Player) {
    player.faction = FactionId::from_index(index);
    player.reading = false; // 읽을지는 화면이 다시 말한다
    nations[index].seat.player = Some(player);
}

/// 진영을 잡은 참가자 하나. 사람이다.
#[derive(Debug)]
pub(crate) struct Player {
    pub(crate) client: ClientId,
    pub(crate) name: String,
    pub(crate) faction: FactionId,
    /// 들어온 순서. 가장 작은 참가자가 호스트다. 나갔다 돌아온 사람은 처음 것을 이어받는다([`Turn`]).
    pub(crate) order: u64,
    pub(crate) token: String,
    /// 들어올 때 낸 토큰. `Welcome`이 닿은 것을 알면([`crate::room::Event::Welcomed`]) 비운다. 그 전에 연결이 끊기면
    /// 클라이언트가 가진 것은 이것뿐이라, 그때까지는 이것으로도 돌아올 수 있다.
    pub(crate) came_with: String,
    /// 한동안 소식이 없는가([`crate::room::Event::Quiet`]).
    pub(crate) quiet: bool,
    /// 첫 판 따라 하기를 읽고 있는가([`crate::room::Event::SetReading`]).
    pub(crate) reading: bool,
    /// 마지막으로 보낸 뷰. 다음 틱의 델타는 이것과의 차이다.
    pub(crate) last_view: View,
    pub(crate) outbox: Outbox,
    pub(crate) dropped: Option<oneshot::Sender<ErrorMessage>>,
}

impl Player {
    /// 이 자리를 이어받을 토큰인가.
    pub(crate) fn is_proven_by(&self, token: &str) -> bool {
        is_one_of(token, [&self.token, &self.came_with])
    }
}

impl Departed {
    /// 나간 사람이 내는 토큰인가.
    pub(crate) fn is_proven_by(&self, token: &str) -> bool {
        is_one_of(token, self.tokens.each_ref())
    }
}

fn is_one_of(token: &str, known: [&String; 2]) -> bool {
    !token.is_empty() && known.into_iter().any(|known| known == token)
}

/// 시작한 판이나 대전의 상대를 찾던 대기실에서 자리를 비운 사람. 자리는 비어 있고, 누가 앉으면 지워진다.
#[derive(Debug)]
pub(crate) struct Departed {
    pub(crate) name: String,
    /// 막 나가, 돌아오기를 기다리는 중인가([`crate::room::Room::awaits_return`]). 그동안은 남에게 끊겼다고 하지 않는다.
    pub(crate) awaited: bool,
    /// 스스로 나갔는가.
    pub(crate) quit: bool,
    /// 첫 판 따라 하기를 읽던 중인가. 같은 사람이 돌아오면 이어 읽는다.
    pub(crate) reading: bool,
    /// 그 사람의 토큰들([`Player::token`], [`Player::came_with`]). 상대를 찾던 사람은 이것으로 알아본다: 아무나 그 자리에
    /// 앉으면 안 된다.
    pub(crate) tokens: [String; 2],
}

/// 나간 사람의 차례. 그 사람이 돌아오면 이어받아, 먼저 들어와 호스트였던 사람은 다시 호스트가 된다.
#[derive(Debug)]
pub(crate) struct Turn {
    /// 나간 자리의 진영. 그 뒤로 지도가 바뀌었으면 `None`이고, 이름으로만 찾는다.
    pub(crate) faction: Option<FactionId>,
    pub(crate) name: String,
    pub(crate) order: u64,
}

/// 상대가 앉은 자리 하나.
#[derive(Debug)]
pub(crate) struct Seated {
    pub(crate) client: ClientId,
    pub(crate) line: mpsc::Sender<News>,
}
