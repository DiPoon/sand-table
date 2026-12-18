//! 상대의 자리: 사람이 없는 나라를 맡은 [`Opponent`]를 방에 앉힌다(docs/opponents.md).
//!
//! 상대는 사람처럼 틱마다 제 나라의 뷰를 받고, 사람의 세션이 쓰는 것과 같은 통로로 같은 명령을 보낸다. 나라마다
//! 스레드가 따로라 여러 코어에서 함께 돌고, 방은 어느 상대의 계산도 기다리지 않는다. 늦은 명령은 다음 틱에
//! 들거나, 그사이 사단이 한 칸을 걸었으면 거부된다. 사람과 같다.
//!
//! [`Seat`]는 스레드도 채널도 모른다. 뷰를 받아 명령을 낸다. 그래서 테스트가 바로 부를 수 있다.

use std::collections::BTreeMap;
use std::sync::Arc;

use opponent::{Opponent, Policy};
use sim::{FactionId, Order, State, World};
use tokio::sync::mpsc;
use view::View;

use crate::room::{ClientId, Event, Room};

/// 자리로 가는 통로의 크기. 계산이 이만큼의 틱보다 늦으면 사이의 틱을 건너뛰어 본다.
pub const SEAT_CAPACITY: usize = 64;

/// 방이 자리에 보내는 것.
#[derive(Debug)]
pub enum News {
    /// 새 틱의 판.
    Look(Sight),
    /// 이 번호의 명령을 거부했다.
    Refused(u32),
}

/// 한 틱의 판을 한 나라의 눈으로 본 것. 꺼낼 수 있는 것은 그 나라의 뷰뿐이고, 사람에게 보내는 것과 같은
/// 함수([`View::build`])로 만든다.
///
/// 뷰 대신 이것을 보내는 까닭은 시간이다. 큰 지도에서 나라 아홉의 뷰를 방이 만들면 틱이 몇 ms 길어진다.
/// 상태를 한 번 복제하는 것은 0.1ms가 안 되고, 뷰는 자리마다 제 스레드에서 만든다. 상태는 밖에서 꺼낼 수
/// 없다.
pub struct Sight {
    world: Arc<World>,
    state: Arc<State>,
    faction: FactionId,
}

impl Sight {
    pub(crate) fn new(world: Arc<World>, state: Arc<State>, faction: FactionId) -> Self {
        Self {
            world,
            state,
            faction,
        }
    }

    /// 그 나라에게 보이는 것.
    pub fn view(&self) -> View {
        View::build(&self.world, &self.state, self.faction)
    }
}

impl std::fmt::Debug for Sight {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self { state, faction, .. } = self;
        write!(f, "Sight({faction:?}, tick {})", state.tick)
    }
}

/// 나라 하나의 자리.
pub struct Seat {
    opponent: Opponent,
    tick: u64,
    seq: u32,
    /// 낸 짓기와 만들기. 거부되면 참모에게 알려야 하므로 두 틱 동안 기억한다. (낸 틱, 명령)이다.
    works: BTreeMap<u32, (u64, Order)>,
}

impl Seat {
    /// 자리에 앉을 준비를 한다. 세계에서 공개된 것만 옮긴다.
    pub fn new(room: &Room, faction: FactionId, policy: Policy) -> Self {
        Self {
            opponent: Opponent::of(room.world(), faction, policy),
            tick: 0,
            seq: 0,
            works: BTreeMap::new(),
        }
    }

    /// 새 뷰를 보고, 보낼 명령과 그 번호를 낸다.
    pub fn turn(&mut self, view: &View) -> Vec<(u32, Order)> {
        self.tick = view.tick;
        self.works.retain(|_, (given, _)| *given + 2 > view.tick);
        let orders = self.opponent.turn(view).into_iter();
        let numbered = orders.map(|order| {
            self.seq = self.seq.wrapping_add(1);
            if order.plans_works() {
                self.works.insert(self.seq, (self.tick, order.clone()));
            }
            (self.seq, order)
        });
        numbered.collect()
    }

    /// 방이 이 번호의 명령을 거부했다.
    pub fn refused(&mut self, seq: u32) {
        if let Some((_, order)) = self.works.remove(&seq) {
            self.opponent.refused(order);
        }
    }

    /// 앉아 있는 상대.
    pub fn opponent(&self) -> &Opponent {
        &self.opponent
    }
}

/// 빈 자리마다 상대를 앉히고 스레드를 하나씩 띄운다. 스레드는 방이 자리를 비우거나(진 나라, 새 판, 종료)
/// 방이 없어지면 끝난다.
///
/// `inbox`는 약한 통로다: 상대만 남은 방이 자기 자신 때문에 살아 있지 않게 한다.
pub(crate) fn fill(room: &mut Room, inbox: &mpsc::WeakSender<Event>) {
    for (faction, policy) in room.vacant_seats() {
        let seat = Seat::new(room, faction, policy);
        let (line, news) = mpsc::channel(SEAT_CAPACITY);
        let client = room.seat(faction, line);
        let inbox = inbox.clone();
        let spawned = std::thread::Builder::new()
            .name(format!("opponent-{}", faction.get()))
            .spawn(move || run(seat, client, news, &inbox));
        if let Err(e) = spawned {
            tracing::error!(faction = faction.get(), error = %e, "no thread for an opponent");
        }
    }
}

fn run(
    mut seat: Seat,
    client: ClientId,
    mut news: mpsc::Receiver<News>,
    inbox: &mpsc::WeakSender<Event>,
) {
    while let Some(first) = news.blocking_recv() {
        let mut latest = None;
        let mut next = Some(first);
        // 밀린 것이 있으면 가장 새 틱만 본다. 지난 틱의 명령은 이미 늦었다.
        while let Some(message) = next {
            match message {
                News::Look(sight) => latest = Some(sight),
                News::Refused(seq) => seat.refused(seq),
            }
            next = news.try_recv().ok();
        }
        let Some(sight) = latest else { continue };
        for (seq, order) in seat.turn(&sight.view()) {
            let event = Event::Command {
                client,
                seq,
                order: Some(order),
            };
            let sent = inbox.upgrade().map(|inbox| inbox.blocking_send(event));
            if !matches!(sent, Some(Ok(()))) {
                return; // 방이 멈췄다
            }
        }
    }
}
