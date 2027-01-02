//! 방이 나라마다 하나씩 두는 것([`Nation`])과, 거기 앉는 사람과 상대.
//!
//! 나라의 것과 사람의 자리([`Seat`])의 것을 가른다. 한 나라에 자리가 여럿일 수 있고, 누가 무엇을 맡았는지의 표는
//! [`crate::crew`]에 있다. 새 판을 열 때 무엇이 남고 무엇이 새로 시작하는지는
//! [`Nation::begin_again`] 한 곳이 정한다.

use std::sync::Arc;

use opponent::Written;
use sim::{FactionId, Planned, State};
use tokio::sync::{mpsc, oneshot};
use view::View;

use crate::crew::{Crew, Place, SeatId};
use crate::maps::Map;
use crate::message::{ErrorCode, ErrorMessage, HandedOver, JoinRequest, Outgoing};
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
    /// 사람의 자리. 하나는 늘 있다. 칸 번호가 곧 자리의 번호([`SeatId`])라, 사람이 떠나도 당기지 않는다.
    pub(crate) seats: Vec<Seat>,
    /// 누가 무엇을 맡았는가. 자리가 하나뿐이면 쓰지 않는다: 모두 그 사람의 것이다.
    pub(crate) crew: Crew,
    /// 함께 앉기를 청하고 기다리는 사람. 먼저 온 차례다.
    pub(crate) asking: Vec<Asking>,
    /// 얼마 전에 거절당한 청의 번호와 그 사람의 이름([`crate::room::Room::declined`]).
    pub(crate) declined: Vec<(u32, String)>,
    /// 표나 자리가 달라질 때마다 오른다. 이 나라 사람마다 어디까지 들었는지를 이것으로 안다([`Player::told`]).
    pub(crate) version: u32,
}

impl Nation {
    /// 아무도 앉지 않은 나라. `led`는 복구한 판에서 상대가 맡고 있었는가이다.
    pub(crate) fn new(written: Written, led: bool) -> Nation {
        Nation {
            written,
            led,
            opponent: None,
            seatings: 0,
            planned: Planned::default(),
            seats: vec![Seat::default()],
            crew: Crew::new(SeatId::FIRST),
            asking: Vec::new(),
            declined: Vec::new(),
            version: 0,
        }
    }

    /// 새 판을 연다. 앉은 사람과 시나리오에 적힌 방침은 남고, 나머지는 앞 판의 것이라 버린다. 스스로 나간 사람의
    /// 자리도 비운다. 맡은 것은 모두 총사령관인 `commander`의 것에서 다시 시작한다. `state`는 새 판의 처음 상태다.
    pub(crate) fn begin_again(&mut self, state: &State, faction: FactionId, commander: SeatId) {
        self.led = false;
        self.opponent = None;
        self.seatings = 0;
        self.declined.clear();
        self.forget_orders();
        for seat in &mut self.seats {
            seat.departed = None;
            seat.kept = None;
            seat.missed.clear();
            seat.unread.clear();
            if let Some(player) = &mut seat.player {
                player.reading = false; // 새 판에서 읽을지는 화면이 다시 말한다
            }
        }
        let shared = self.seats.len() > 1;
        if self.is_empty() {
            self.start_over();
        } else if shared {
            for seat in &mut self.seats {
                if seat.quit {
                    *seat = Seat::default();
                }
            }
            self.drop_unused();
            self.crew = Crew::new(commander);
            self.crew.claim_all(state, faction, commander);
            self.version += 1;
        }
    }

    /// 자리를 처음으로 되돌린다: 빈 자리 하나. 아무도 앉아 있지 않을 때 부른다.
    pub(crate) fn start_over(&mut self) {
        self.seats = vec![Seat::default()];
        self.crew = Crew::new(SeatId::FIRST);
        self.version += 1;
    }

    /// 끝에 남은, 아무도 앉은 적이 없는 자리를 없앤다. 앞의 자리는 남의 번호가 바뀌지 않게 빈 채로 둔다.
    pub(crate) fn drop_unused(&mut self) {
        while self.seats.len() > 1 && self.seats.last().is_some_and(|seat| !seat.used) {
            self.seats.pop();
        }
    }

    /// 아무도 앉아 있지 않은가.
    pub(crate) fn is_empty(&self) -> bool {
        self.seats.iter().all(|seat| seat.player.is_none())
    }

    /// 앉아 있는 사람 가운데 가장 먼저 들어온 사람의 차례([`Player::order`]). 아무도 없으면 `None`이다.
    fn first_order(&self) -> Option<u64> {
        let players = self.seats.iter().filter_map(|seat| seat.player.as_ref());
        players.map(|player| player.order).min()
    }

    /// 지도를 바꾸기 전의 나라 `old`에 있던 사람들을 이 나라 `here`로 데려온다. 앞 판의 것은 [`Nation::begin_again`]이 버린다.
    fn take_people(&mut self, old: Nation, here: FactionId) {
        self.seats = old.seats;
        self.crew = old.crew;
        self.asking = old.asking;
        for player in self.seats.iter_mut().filter_map(|s| s.player.as_mut()) {
            player.place.faction = here;
        }
    }

    /// 답할 사람이 없는 청을 모두 돌려보낸다.
    pub(crate) fn turn_everyone_away(&mut self) {
        for asked in self.asking.drain(..) {
            let why = "nobody is left to answer the request";
            asked.caller.refuse(ErrorCode::JoinRefused, why);
        }
    }

    /// 아무도 앉아 있지 않고, 막 끊겨 기다리는 사람도 없는가.
    pub(crate) fn is_deserted(&self) -> bool {
        self.is_empty() && !self.seats.iter().any(Seat::is_awaited)
    }

    /// 기다리던 명령이 틱에 들어갔다. 센 것을 처음으로 되돌린다.
    pub(crate) fn forget_orders(&mut self) {
        self.planned = Planned::default();
        for seat in &mut self.seats {
            seat.queued = 0;
            seat.tried = 0;
        }
    }
}

/// 사람의 자리 하나.
#[derive(Debug, Default)]
pub(crate) struct Seat {
    /// 누가 앉은 적이 있는가. 대기실에서 스스로 나간 사람의 자리는 처음으로 돌아간다.
    pub(crate) used: bool,
    /// 지금 앉았거나 마지막으로 앉은 사람의 이름. 이름을 적지 않은 사람이면 비어 있다.
    pub(crate) name: String,
    /// 지금 앉아 있는 사람.
    pub(crate) player: Option<Player>,
    /// 마지막으로 앉은 사람이 스스로 나갔는가. 새 판을 열 때 그 자리를 비운다.
    pub(crate) quit: bool,
    /// 시작한 판에서 이 자리를 비운 사람. 지금 누가 앉아 있으면 `None`이다.
    pub(crate) departed: Option<Departed>,
    /// 맡아 둔 계획. 자리를 비워도 이 판이 있는 동안 남는다.
    pub(crate) kept: Option<Kept>,
    /// 마지막으로 앉았던 사람의 토큰([`Player::token`], [`Player::came_with`]). 같은 나라에 누가 남아 있어도 이것으로 묻지 않고
    /// 돌아온다. 누가 앉아 있는 동안에는 보지 않고, 그 사람이 나가면 그 사람의 것으로 바뀐다. 아무도 없던 나라에
    /// 누가 토큰 없이 앉으면 모두 지운다. 디스크에는 적지 않는다.
    pub(crate) tokens: Vec<String>,
    /// 자리를 비운 동안 이 자리에서 넘어간 것. 돌아오면 알린다.
    pub(crate) missed: Vec<HandedOver>,
    /// 넘겨받았는데, 읽고 제 계획에 넣었는지 아직 모르는 것. 넘겨받은 차례다.
    pub(crate) unread: Vec<Unread>,
    /// 큐에 든 명령의 수. 사단에 직접 내린 것은 세지 않는다. 틱마다 0으로 되돌린다.
    pub(crate) queued: usize,
    /// 이 틱에 낸, 거부된 것까지 센 명령의 수.
    pub(crate) tried: usize,
}

impl Seat {
    /// 이 자리의 사람이 맡긴 계획. 맡긴 적이 없으면 비어 있다.
    pub(crate) fn plans(&self) -> Arc<[u8]> {
        let kept = self.kept.as_ref();
        kept.map_or_else(|| Arc::from([]), |kept| Arc::clone(&kept.plans))
    }

    /// 막 나간 사람이 돌아오기를 기다리는 중인가.
    pub(crate) fn is_awaited(&self) -> bool {
        self.departed.as_ref().is_some_and(|d| d.awaited)
    }

    /// 막 끊겨 곧 돌아올 수 있는 사람의 자리인가. 스스로 나간 사람은 그렇지 않다.
    pub(crate) fn is_soon_back(&self) -> bool {
        self.is_awaited() && !self.quit
    }

    /// 이 이름의 사람이 비운 자리인가.
    pub(crate) fn was_left_by(&self, name: &str) -> bool {
        self.used && self.player.is_none() && self.name == name
    }

    /// 여기 앉아 있던 사람의 토큰인가.
    pub(crate) fn was_held_by(&self, token: &str) -> bool {
        !token.is_empty() && self.tokens.iter().any(|t| t == token)
    }
}

/// 지도를 바꾼 대기실에 사람들을 다시 앉힌다. `old`는 지도 `from`의 나라들이고, `new`는 지도 `to`의 빈 나라들이다. 돌려주는 것은
/// 앞 지도의 나라마다 어느 나라가 되었는가이고, 아무도 앉아 있지 않던 나라는 `None`이다.
///
/// 새 지도에 같은 나라가 있으면 거기에, 없으면 들어온 차례대로 남은 나라 가운데 앞의 것에 앉는다. 한 나라를 함께 맡은 사람들은
/// 늘 함께 옮긴다: 잠깐 끊긴 사람의 자리도, 함께 앉기를 청하고 기다리는 사람도 따라간다.
///
/// # Panics
///
/// 사람이 앉은 나라가 새 지도의 나라보다 많으면 멈춘다. 방은 그런 지도로 바꾸지 않는다.
pub(crate) fn seat_people(
    old: Vec<Nation>,
    from: &Map,
    new: &mut [Nation],
    to: &Map,
) -> Vec<Option<FactionId>> {
    let mut moved = vec![None; old.len()];
    let mut homeless = Vec::new();
    for (index, (mut nation, faction)) in old.into_iter().zip(&from.world.factions).enumerate() {
        let Some(first) = nation.first_order() else {
            nation.turn_everyone_away();
            continue;
        };
        match to.faction(&faction.key) {
            Some(there) => {
                new[there].take_people(nation, FactionId::from_index(there));
                moved[index] = Some(FactionId::from_index(there));
            }
            None => homeless.push((first, index, nation)),
        }
    }
    homeless.sort_by_key(|&(first, ..)| first);
    for (_, index, nation) in homeless {
        let free = new.iter().position(Nation::is_empty);
        let there = free.expect("나라가 모자라면 바꾸지 않는다");
        new[there].take_people(nation, FactionId::from_index(there));
        moved[index] = Some(FactionId::from_index(there));
    }
    moved
}

/// 자리에 앉은 참가자 하나. 사람이다.
#[derive(Debug)]
pub(crate) struct Player {
    pub(crate) client: ClientId,
    pub(crate) name: String,
    pub(crate) place: Place,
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
    pub(crate) last_view: Arc<View>,
    /// 나라의 표를 여기까지 들었다([`Nation::version`]).
    pub(crate) told: u32,
    /// 마지막으로 알린, 기다리는 청들. 나눠 주는 사람이 아니면 비어 있다.
    pub(crate) asked: Vec<JoinRequest>,
    /// 이 접속에 보낸 [`Outgoing::HandedOver`]의 수.
    pub(crate) news: u32,
    /// 그 가운데 몇 번째까지 닿았는가([`crate::room::Event::HeardHandOver`]). 보낸 차례대로 닿는다.
    pub(crate) heard: u32,
    pub(crate) outbox: Outbox,
    pub(crate) dropped: Option<oneshot::Sender<ErrorMessage>>,
}

impl Player {
    /// 이 자리를 이어받을 토큰인가.
    pub(crate) fn is_proven_by(&self, token: &str) -> bool {
        !token.is_empty() && (token == self.token || token == self.came_with)
    }
}

/// 넘겨받은 것 한 묶음. 작전은 넘긴 사람의 참모와 받은 사람의 참모가 저마다 계획을 고쳐 옮긴다. 넘긴 쪽은 곧 제 계획에서 떼어
/// 내므로, 받은 쪽이 읽기 전에 끊기면 그 작전을 아는 계획이 없다. 그래서 받은 쪽이 제 계획에 넣어 맡길 때까지 여기 둔다.
#[derive(Debug, Clone)]
pub(crate) struct Unread {
    /// 누구에게서 무엇이 왔는가.
    pub(crate) news: HandedOver,
    /// 넘어갈 때의 넘긴 사람의 계획. 맡긴 적이 없으면 비어 있다.
    pub(crate) plans: Arc<[u8]>,
    /// 지금의 접속에 알린 것 가운데 몇 번째인가([`Player::news`]). 알리지 않았으면 `None`이다.
    pub(crate) nth: Option<u32>,
    /// 닿은 뒤로 그 접속이 1초마다 가는 ping에 답한 횟수.
    pub(crate) answers: u32,
}

impl Unread {
    /// 닿고도 이만큼(1초에 한 번이니 10초쯤) 새로 맡기지 않았으면 제 계획에 넣을 것이 없었던 것이다. 계획은 달라졌을 때만
    /// 맡긴다.
    const SETTLED: u32 = 10;

    /// 읽고 할 일을 마쳤다고 볼 만큼 지났는가.
    pub(crate) fn is_settled(&self) -> bool {
        self.answers >= Self::SETTLED
    }
}

/// 들어오겠다는 접속 하나. 아직 참가자가 아니다.
#[derive(Debug)]
pub(crate) struct Caller {
    pub(crate) client: ClientId,
    pub(crate) name: String,
    /// 들어올 때 낸 토큰. 처음이면 비어 있다.
    pub(crate) token: String,
    pub(crate) outbox: Outbox,
    pub(crate) dropped: oneshot::Sender<ErrorMessage>,
}

impl Caller {
    /// 까닭을 알리고 돌려보낸다. 송신 큐를 버리므로 세션은 그것을 보내고 닫는다.
    pub(crate) fn refuse(self, code: ErrorCode, message: impl Into<String>) {
        // 참가자가 된 적이 없어 큐가 찰 만큼 보낸 것이 없다.
        let _ = self.outbox.send(Outgoing::Error(ErrorMessage {
            code,
            message: message.into(),
            fatal: true,
        }));
    }
}

/// 함께 앉기를 청하고 답을 기다리는 사람.
#[derive(Debug)]
pub(crate) struct Asking {
    /// 청의 번호. 판이 바뀌어도 다시 쓰지 않는다.
    pub(crate) request: u32,
    pub(crate) caller: Caller,
}

/// 시작한 판이나 대전의 상대를 찾던 대기실에서 자리를 비운 사람. 자리는 비어 있고, 누가 앉으면 지워진다.
#[derive(Debug)]
pub(crate) struct Departed {
    pub(crate) name: String,
    /// 막 나가, 돌아오기를 기다리는 중인가([`crate::room::Room::awaited`]). 그동안은 남에게 끊겼다고 하지 않는다.
    pub(crate) awaited: bool,
    /// 스스로 나갔는가.
    pub(crate) quit: bool,
    /// 첫 판 따라 하기를 읽던 중인가. 같은 사람이 돌아오면 이어 읽는다.
    pub(crate) reading: bool,
}

/// 나간 사람의 차례. 그 사람이 돌아오면 이어받아, 먼저 들어와 호스트였던 사람은 다시 호스트가 된다.
#[derive(Debug)]
pub(crate) struct Turn {
    /// 나간 자리. 그 뒤로 지도가 바뀌어 없어졌으면 `None`이고, 이름으로만 찾는다.
    pub(crate) place: Option<Place>,
    pub(crate) name: String,
    pub(crate) order: u64,
    /// 총사령관이었는데 나간 사이에 그 일이 남에게 넘어갔는가. 돌아오면 되찾는다.
    pub(crate) commanded: bool,
}

/// 상대가 앉은 자리 하나.
#[derive(Debug)]
pub(crate) struct Seated {
    pub(crate) client: ClientId,
    pub(crate) line: mpsc::Sender<News>,
}
