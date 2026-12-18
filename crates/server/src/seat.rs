//! 상대의 자리: 사람이 없는 나라를 맡은 [`Opponent`]를 방에 앉힌다(docs/opponents.md).
//!
//! 방에게 상대는 참가자 하나다. 사람의 세션처럼 송신 큐로 뷰와 델타를 받고 명령을 보낸다. 다른 것은 WebSocket
//! 대신 스레드 하나가 그 큐를 읽는다는 것뿐이다. 나라마다 스레드가 따로라 여러 코어에서 함께 돌고, 방은 어느
//! 상대의 계산도 기다리지 않는다. 늦은 명령은 다음 틱에 들거나, 그사이 사단이 한 칸을 걸었으면 거부된다.
//! 사람과 같다.
//!
//! [`Seat`]는 스레드도 채널도 모른다. 메시지를 받아 명령을 낸다. 그래서 테스트가 바로 부를 수 있다.

use std::collections::BTreeMap;

use opponent::{Opponent, Policy};
use sim::{FactionId, Order};
use tokio::sync::{mpsc, oneshot};
use view::View;

use crate::message::Outgoing;
use crate::room::{ClientId, Event, Room};

/// 상대의 송신 큐의 크기. 명령마다 결과가 오므로, 모든 사단에게 한꺼번에 명령해도 넘치지 않게 사람의 것보다
/// 크게 둔다.
pub const SEAT_CAPACITY: usize = 4096;

/// 나라 하나의 자리.
pub struct Seat {
    opponent: Opponent,
    view: Option<View>,
    seq: u32,
    /// 낸 짓기와 만들기. 거부되면 참모에게 알려야 하므로 두 틱 동안 기억한다. (낸 틱, 명령)이다.
    works: BTreeMap<u32, (u64, Order)>,
}

impl Seat {
    /// 자리에 앉을 준비를 한다. 세계에서 공개된 것만 옮긴다.
    pub fn new(room: &Room, faction: FactionId, policy: Policy) -> Self {
        Self {
            opponent: Opponent::of(room.world(), faction, policy),
            view: None,
            seq: 0,
            works: BTreeMap::new(),
        }
    }

    /// 방이 보낸 것 하나. 새 뷰가 되었으면 참이고, 그러면 [`Seat::orders`]를 부를 때다.
    pub fn receive(&mut self, message: Outgoing) -> bool {
        match message {
            Outgoing::Snapshot(view) => self.view = Some(view),
            Outgoing::Delta(delta) => {
                let Some(view) = &mut self.view else {
                    return false;
                };
                view.apply(&delta);
            }
            Outgoing::CommandResult {
                seq,
                result: Err(_),
                ..
            } => {
                if let Some((_, order)) = self.works.remove(&seq) {
                    self.opponent.refused(order);
                }
                return false;
            }
            _ => return false,
        }
        if let Some(view) = &self.view {
            self.opponent.see(view);
        }
        true
    }

    /// 지금 보낼 명령과 그 번호.
    pub fn orders(&mut self) -> Vec<(u32, Order)> {
        let tick = self.view.as_ref().map_or(0, |view| view.tick);
        self.works.retain(|_, (given, _)| *given + 2 > tick);
        let orders = self.opponent.orders().into_iter();
        let numbered = orders.map(|order| {
            self.seq = self.seq.wrapping_add(1);
            if order.plans_works() {
                self.works.insert(self.seq, (tick, order.clone()));
            }
            (self.seq, order)
        });
        numbered.collect()
    }

    /// 앉아 있는 상대.
    pub fn opponent(&self) -> &Opponent {
        &self.opponent
    }
}

/// 빈 자리마다 상대를 앉히고 스레드를 하나씩 띄운다. 스레드는 방이 자리를 비우거나(새 판, 종료) 방이 없어지면
/// 끝난다.
///
/// `inbox`는 약한 통로다: 상대만 남은 방이 자기 자신 때문에 살아 있지 않게 한다.
pub(crate) fn fill(room: &mut Room, inbox: &mpsc::WeakSender<Event>) {
    for (faction, policy) in room.vacant_seats() {
        let seat = Seat::new(room, faction, policy);
        let (outbox, queue) = mpsc::channel(SEAT_CAPACITY);
        let (dropped, _) = oneshot::channel();
        let client = room.seat(faction, outbox, dropped);
        let inbox = inbox.clone();
        let spawned = std::thread::Builder::new()
            .name(format!("opponent-{}", faction.get()))
            .spawn(move || run(seat, client, queue, &inbox));
        if let Err(e) = spawned {
            tracing::error!(faction = faction.get(), error = %e, "no thread for an opponent");
        }
    }
}

fn run(
    mut seat: Seat,
    client: ClientId,
    mut queue: mpsc::Receiver<Outgoing>,
    inbox: &mpsc::WeakSender<Event>,
) {
    while let Some(message) = queue.blocking_recv() {
        let mut news = seat.receive(message);
        // 밀린 것이 있으면 다 본 다음에 한 번만 명령한다. 지난 틱의 명령은 이미 늦었다.
        while let Ok(message) = queue.try_recv() {
            news |= seat.receive(message);
        }
        if !news {
            continue;
        }
        for (seq, order) in seat.orders() {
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
