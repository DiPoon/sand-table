//! 접속 하나의 송신 큐: 방이 넣고([`Outbox`]), 세션의 쓰기 태스크가 꺼낸다([`Queue`]).
//!
//! tokio의 채널(`mpsc`)과 다른 점은 하나다. **방의 상태와 스냅샷처럼 지금의 모습을 통째로 말하는 것(`Kind`)은 아직 나가지 않은
//! 앞의 것이 있으면 쌓이지 않고 그것을 대신한다.** "지금은 이렇다"는 말이라 낡은 것을 받을 까닭이 없다. 쌓이게 두면 한 사람이 일시정지를
//! 연타하는 것만으로 다른 사람의 큐를 채워 접속을 끊을 수 있다(protocol.md §7).
//!
//! 방의 태스크와 쓰기 태스크는 다른 스레드에서 함께 돌 수 있으므로, 둘이 함께 보는 것은 잠금(`Mutex`) 안에 둔다.
//! 잠근 동안에는 큐에 넣고 빼기만 하고 기다리지 않는다.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Waker};

use tokio::sync::mpsc::error::TryRecvError;

use crate::crew::SeatId;
use crate::message::Outgoing;

/// 뷰와 오류가 이만큼 나가지 못하고 쌓이면 그 세션을 끊는다(protocol.md §7). 틱마다 뷰가 하나이므로, 가장 빠른
/// 배속에서도 열 초 넘게 읽지 않은 것이다.
const MOST_UNREAD: usize = 256;

/// 세션 하나의 송신 큐의 크기. 넘쳐도 끊는다.
///
/// 명령의 결과는 느린지를 가리는 데 세지 않는다. 명령마다 하나씩이라, 큰 군에 작전을 걸면 잘 읽고 있는 세션에도
/// 한순간에 수백, 수천 개가 쌓인다. 다만 쏟아붓기만 하고 읽지 않는 세션이 메모리를 끝없이 쓰지 못하게 묶는다.
pub const OUTBOX_CAPACITY: usize = 16_384;

/// 너무 밀려서 더 보내지 않는다. 방은 이 접속을 끊는다.
#[derive(Debug, PartialEq, Eq)]
pub struct TooSlow;

/// 지금의 모습을 통째로 말하는 것의 종류. 새것이 앞의 것을 대신한다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Status,
    Snapshot,
    Charges,
    Requests,
    /// 이 자리의 사람이 맡긴 계획.
    Plans(SeatId),
}

impl Kind {
    fn of(message: &Outgoing) -> Option<Self> {
        match message {
            Outgoing::Status(_) => Some(Self::Status),
            Outgoing::Snapshot { .. } => Some(Self::Snapshot),
            Outgoing::Charges(_) => Some(Self::Charges),
            Outgoing::JoinRequests(_) => Some(Self::Requests),
            Outgoing::PartnerPlans { seat, .. } => Some(Self::Plans(*seat)),
            Outgoing::Welcome { .. }
            | Outgoing::Delta(_)
            | Outgoing::CommandResult { .. }
            | Outgoing::HandedOver { .. }
            | Outgoing::Error(_) => None,
        }
    }
}

/// 두 쪽이 함께 보는 것.
#[derive(Debug, Default)]
struct Shared {
    /// 아직 나가지 않은 것. 앞의 것부터 나간다.
    waiting: VecDeque<Outgoing>,
    /// 지금까지 나간 수. `waiting[i]`는 처음부터 세어 `taken + i`번째다.
    taken: usize,
    /// 새것으로 바꿔 넣어도 되는 것이 종류마다 몇 번째인가. 이미 나갔을 수도 있다.
    latest: BTreeMap<Kind, usize>,
    /// `waiting` 가운데 느린지를 가리는 데 세는 것의 수([`counts`]).
    unread: usize,
    /// 방이 큐를 버렸다. 남은 것이 나가면 끝이다.
    ended: bool,
    /// 세션이 끝나 꺼낼 쪽이 없다.
    deserted: bool,
    /// 큐가 비어 기다리는 쓰기 태스크.
    waker: Option<Waker>,
}

impl Shared {
    /// `nth`번째 것이 아직 나가지 않았으면 그 자리.
    fn still_waiting(&mut self, nth: Option<usize>) -> Option<&mut Outgoing> {
        let index = nth?.checked_sub(self.taken)?;
        self.waiting.get_mut(index)
    }

    /// 아직 나가지 않은 것 가운데 오류만 남긴다. `Welcome`과 그 뒤의 스냅샷은 판을 처음부터 다시 말하므로 앞의 것을 받을
    /// 까닭이 없다. 쌓이게 두면 호스트가 지도를 연타하는 것만으로 느린 사람의 접속이 끊긴다.
    fn start_over(&mut self) {
        self.waiting.retain(|m| matches!(m, Outgoing::Error(_)));
        self.unread = self.waiting.len(); // 오류는 모두 센다
        self.latest.clear();
    }

    /// 맨 앞의 것을 꺼낸다.
    fn take(&mut self) -> Result<Outgoing, TryRecvError> {
        match self.waiting.pop_front() {
            Some(message) => {
                self.taken += 1;
                self.unread -= usize::from(counts(&message));
                Ok(message)
            }
            None if self.ended => Err(TryRecvError::Disconnected),
            None => Err(TryRecvError::Empty),
        }
    }
}

/// 이것이 쌓이면 느린 것인가. 명령의 결과는 제가 낸 만큼 온다. 상태와 맡은 것과 친구의 계획과 청은 다른 것 사이마다 하나까지만
/// 남으므로 세지 않아도 한없이 쌓이지 않고, 세면 남이 그것을 자주 바꿀수록 빨리 끊긴다.
fn counts(message: &Outgoing) -> bool {
    match message {
        Outgoing::Welcome { .. }
        | Outgoing::Snapshot { .. }
        | Outgoing::Delta(_)
        | Outgoing::HandedOver { .. }
        | Outgoing::Error(_) => true,
        Outgoing::CommandResult { .. }
        | Outgoing::Status(_)
        | Outgoing::Charges(_)
        | Outgoing::PartnerPlans { .. }
        | Outgoing::JoinRequests(_) => false,
    }
}

/// 잠근다. 잠근 채 패닉하는 코드가 없으므로 "잠근 쪽이 죽었다"는 표시(poison)는 보지 않는다.
fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

/// 넣는 쪽. 버리면 큐가 닫힌다.
#[derive(Debug)]
pub struct Outbox {
    shared: Arc<Mutex<Shared>>,
    capacity: usize,
}

/// 꺼내는 쪽.
#[derive(Debug)]
pub struct Queue {
    shared: Arc<Mutex<Shared>>,
}

/// `capacity`개까지 담는 큐를 만든다.
pub fn channel(capacity: usize) -> (Outbox, Queue) {
    let shared = Arc::new(Mutex::new(Shared::default()));
    let queue = Queue {
        shared: Arc::clone(&shared),
    };
    (Outbox { shared, capacity }, queue)
}

impl Outbox {
    /// 지금까지 넣은 것을 뒤의 것으로 바꾸지 않는다. 뒤에 넣는 것은 모두 그 뒤에 나간다.
    ///
    /// 넘어간 군단의 작전은 받은 쪽이 새 표를 볼 때 친구의 계획에서 옮긴다. 그 표가 기다리는 앞의 표를 대신하면, 그 뒤에서 기다리는
    /// 친구의 계획보다 먼저 나간다.
    pub fn hold_order(&self) {
        lock(&self.shared).latest.clear();
    }

    /// 큐에 넣는다. 기다리지 않는다. 세션이 이미 끝났으면 버린다: 곧 올 `Leave`가 자리를 비운다.
    pub fn send(&self, message: Outgoing) -> Result<(), TooSlow> {
        let mut guard = lock(&self.shared);
        let shared = &mut *guard;
        if shared.deserted {
            return Ok(());
        }
        // 앞의 것 뒤에 순서를 따지지 않는 것밖에 없을 때만 대신한다. 델타나 새 판의 `Welcome`을 넘어 앞으로 가면
        // 순서가 틀어진다.
        let kind = Kind::of(&message);
        let old = kind.and_then(|kind| shared.latest.get(&kind).copied());
        if let Some(old) = shared.still_waiting(old) {
            *old = message;
            return Ok(());
        }
        if matches!(message, Outgoing::Welcome { .. }) {
            shared.start_over();
        }
        if shared.waiting.len() >= self.capacity {
            return Err(TooSlow);
        }
        let in_any_order = matches!(
            message,
            Outgoing::CommandResult { .. }
                | Outgoing::Status(_)
                | Outgoing::PartnerPlans { .. }
                | Outgoing::JoinRequests(_)
        );
        if !in_any_order {
            // 이것 앞의 것을 뒤의 것으로 바꾸지 않는다.
            shared.latest.clear();
        }
        if let Some(kind) = kind {
            shared
                .latest
                .insert(kind, shared.taken + shared.waiting.len());
        }
        shared.unread += usize::from(counts(&message));
        shared.waiting.push_back(message);
        let slow = shared.unread > MOST_UNREAD;
        let waker = shared.waker.take();
        drop(guard); // 깨어난 쪽이 곧바로 잠글 수 있게 먼저 푼다
        if let Some(waker) = waker {
            waker.wake();
        }
        if slow { Err(TooSlow) } else { Ok(()) }
    }

    /// 아직 나가지 않은 뷰와 오류의 수.
    pub fn unread(&self) -> usize {
        lock(&self.shared).unread
    }
}

impl Drop for Outbox {
    fn drop(&mut self) {
        let mut shared = lock(&self.shared);
        shared.ended = true;
        let waker = shared.waker.take();
        drop(shared);
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}

impl Queue {
    /// 다음 것을 기다려 꺼낸다. 방이 큐를 버렸고 남은 것도 없으면 `None`이다.
    ///
    /// `select!`에서 버려져도 잃는 것이 없다: 꺼냈으면 바로 돌려준다.
    pub async fn recv(&mut self) -> Option<Outgoing> {
        std::future::poll_fn(|context| self.poll_recv(context)).await
    }

    /// [`Queue::recv`]의 한 걸음. 비어 있으면 부른 태스크를 적어 두었다가, 새것이 오거나 큐가 닫히면 깨운다.
    pub fn poll_recv(&mut self, context: &mut Context<'_>) -> Poll<Option<Outgoing>> {
        // 비었는지 보는 것과 적어 두는 것을 한 번에 잠그고 한다. 그 사이에 온 것을 놓치지 않는다.
        let mut shared = lock(&self.shared);
        match shared.take() {
            Ok(message) => Poll::Ready(Some(message)),
            Err(TryRecvError::Disconnected) => Poll::Ready(None),
            Err(TryRecvError::Empty) => {
                shared.waker = Some(context.waker().clone());
                Poll::Pending
            }
        }
    }

    /// 기다리지 않고 꺼낸다.
    pub fn try_recv(&mut self) -> Result<Outgoing, TryRecvError> {
        lock(&self.shared).take()
    }
}

impl Drop for Queue {
    fn drop(&mut self) {
        let mut shared = lock(&self.shared);
        shared.deserted = true;
        shared.waiting.clear();
    }
}

#[cfg(test)]
mod tests {
    use sim::testkit::grid;
    use sim::{Engine, FactionId};
    use view::{Delta, View};

    use super::*;
    use crate::crew::Place;
    use crate::maps::Map;
    use crate::message::{Charges, ErrorCode, ErrorMessage, JoinRequest, Phase, Status};

    fn status(tick: u64) -> Outgoing {
        Outgoing::Status(status_of(tick))
    }

    fn status_of(tick: u64) -> Status {
        Status {
            scenario: "sample".into(),
            phase: Phase::Running,
            paused: None,
            resumed_by: None,
            speed: 1,
            speed_by: None,
            tick,
            host: None,
            players: Vec::new(),
            fill: false,
            search_left: None,
            opponents: Vec::new(),
            defeats: Vec::new(),
            result: None,
            time_limit: None,
            newcomer: false,
        }
    }

    fn answer(seq: u32) -> Outgoing {
        Outgoing::CommandResult {
            seq,
            result: Ok(()),
            apply_tick: 1,
        }
    }

    fn error() -> Outgoing {
        Outgoing::Error(ErrorMessage {
            code: ErrorCode::NotHost,
            message: String::new(),
            fatal: false,
        })
    }

    fn view(tick: u64) -> View {
        let world = grid(2, 1, 2, 0);
        let state = Engine::new(world.clone()).initial_state(1);
        View {
            tick,
            ..View::build(&world, &state, FactionId::from_index(0))
        }
    }

    fn snapshot(tick: u64) -> Outgoing {
        Outgoing::Snapshot {
            view: view(tick),
            whole: false,
        }
    }

    fn delta(tick: u64) -> Outgoing {
        Outgoing::Delta(Delta::between(&view(tick - 1), &view(tick), &[]))
    }

    fn drain(queue: &mut Queue) -> Vec<Outgoing> {
        std::iter::from_fn(|| queue.try_recv().ok()).collect()
    }

    /// 새 상태는 밀린 상태를 대신하지만, 그 사이의 다른 것을 넘어 앞으로 가지 않는다.
    #[test]
    fn a_status_takes_the_place_of_one_that_has_not_gone_out() {
        let (outbox, mut queue) = channel(8);
        for message in [status(1), answer(1), status(2)] {
            outbox.send(message).unwrap();
        }
        assert_eq!(drain(&mut queue), [status(2), answer(1)]);
        // 앞의 것이 이미 나갔으면 새로 넣는다.
        for message in [status(3), error(), status(4), status(5)] {
            outbox.send(message).unwrap();
        }
        assert_eq!(drain(&mut queue), [status(3), error(), status(5)]);
    }

    /// 새 `Welcome`은 밀린 것을 모두 대신하지만 오류는 남긴다. 그 뒤의 상태는 앞의 것이 있던 자리로 가지 않는다.
    #[test]
    fn a_welcome_takes_the_place_of_all_but_errors() {
        let (outbox, mut queue) = channel(8);
        let welcome = || Outgoing::Welcome {
            map: Arc::new(Map::new(grid(2, 1, 2, 0), Vec::new())),
            place: Place::first(FactionId::from_index(0)),
            token: String::new(),
            status: status_of(2),
            match_key: String::new(),
            pending_commands: Vec::new(),
            kept_plans: None,
        };
        for message in [snapshot(1), status(1), error(), delta(2), answer(1)] {
            outbox.send(message).unwrap();
        }
        outbox.send(welcome()).unwrap();
        assert_eq!(outbox.unread(), 2);
        for message in [snapshot(2), status(2)] {
            outbox.send(message).unwrap();
        }
        let expected = [error(), welcome(), snapshot(2), status(2)];
        assert_eq!(drain(&mut queue), expected);
    }

    /// 새 스냅샷은 밀린 델타를 넘어 앞으로 가지 않는다. 넘어가면 받는 쪽이 새 스냅샷 위에 옛 델타를 얹는다.
    #[test]
    fn a_snapshot_does_not_go_ahead_of_a_delta() {
        let (outbox, mut queue) = channel(8);
        for message in [snapshot(1), delta(2), snapshot(2), delta(3)] {
            outbox.send(message).unwrap();
        }
        let expected = [snapshot(1), delta(2), snapshot(2), delta(3)];
        assert_eq!(drain(&mut queue), expected);
    }

    /// 대신하는 것은 앞의 것이 있던 자리에 들어간다. 그래서 상태는 먼저 넣은 명령의 결과보다 앞서 나갈 수 있고, 새 스냅샷은
    /// 먼저 넣은 상태보다 앞서 나갈 수 있다. 뒤의 것이면 다음 상태가 올 때까지 상태가 스냅샷보다 옛것이다.
    ///
    /// 뒤의 차례는 대기실에서 제한 시간을 거듭 고를 때만 생기고, 방은 스냅샷에 이어 늘 새 상태를 보낸다.
    #[test]
    fn what_replaces_goes_out_in_the_old_place() {
        let (outbox, mut queue) = channel(8);
        for message in [status(1), answer(1), status(2)] {
            outbox.send(message).unwrap();
        }
        assert_eq!(drain(&mut queue), [status(2), answer(1)]);
        for message in [snapshot(1), status(1), snapshot(2)] {
            outbox.send(message).unwrap();
        }
        assert_eq!(drain(&mut queue), [snapshot(2), status(1)]);
        for message in [snapshot(3), status(3), snapshot(4), status(4)] {
            outbox.send(message).unwrap();
        }
        assert_eq!(drain(&mut queue), [snapshot(4), status(4)]);
    }

    fn plans(seat: u8, plan: u8) -> Outgoing {
        Outgoing::PartnerPlans {
            seat: SeatId::new(seat).unwrap(),
            plans: [plan].into(),
        }
    }

    /// 맡은 것과 친구의 계획과 청도 마지막 것만 남는다. 친구의 계획은 사람마다 따로이고, 어느 것도 표나 뷰를 넘어 앞으로 가지
    /// 않는다. 순서를 지키라고 한 뒤의 표는 친구의 계획도 넘지 않는다.
    #[test]
    fn only_the_last_word_of_each_partner_waits() {
        let charges = |tick| {
            Outgoing::Charges(Charges {
                tick,
                seats: Vec::new(),
                commander: SeatId::FIRST,
                personnel: None,
                acting_commander: SeatId::FIRST,
                acting_personnel: SeatId::FIRST,
                works: SeatId::FIRST,
                corps: Vec::new(),
                divisions: Vec::new(),
                pending_commands: Vec::new(),
            })
        };
        let asked = |request| {
            let name = String::new();
            Outgoing::JoinRequests(vec![JoinRequest {
                request,
                name,
                seat_of: None,
            }])
        };
        let (outbox, mut queue) = channel(16);
        for message in [plans(1, 1), plans(2, 1), asked(1), plans(1, 2), asked(2)] {
            outbox.send(message).unwrap();
        }
        assert_eq!(drain(&mut queue), [plans(1, 2), plans(2, 1), asked(2)]);
        for message in [plans(1, 1), charges(1), plans(1, 2), charges(2), delta(3)] {
            outbox.send(message).unwrap();
        }
        outbox.send(charges(4)).unwrap();
        let expected = [plans(1, 1), charges(2), plans(1, 2), delta(3), charges(4)];
        assert_eq!(drain(&mut queue), expected);
        outbox.send(charges(1)).unwrap();
        outbox.send(plans(1, 1)).unwrap();
        outbox.hold_order();
        outbox.send(charges(2)).unwrap();
        let expected = [charges(1), plans(1, 1), charges(2)];
        assert_eq!(drain(&mut queue), expected);
        // 친구가 아무리 자주 바꿔도 느린 사람으로 치지 않는다.
        for tick in 0..1000 {
            outbox.send(charges(tick)).unwrap();
            outbox.send(plans(1, 1)).unwrap();
        }
        assert_eq!(outbox.unread(), 0);
    }

    /// 비어 있는 큐를 기다리는 쪽은 새것이 올 때도, 큐가 닫힐 때도 깨어난다. 닫히기 전에 넣은 것은 다 나간다.
    #[tokio::test]
    async fn who_waits_is_woken_by_a_message_and_by_the_end() {
        let (outbox, mut queue) = channel(8);
        let reader = tokio::spawn(async move {
            let mut got = Vec::new();
            while let Some(message) = queue.recv().await {
                got.push(message);
            }
            got
        });
        tokio::task::yield_now().await; // 기다리기 시작한다
        outbox.send(answer(1)).unwrap();
        tokio::task::yield_now().await;
        outbox.send(answer(2)).unwrap();
        tokio::task::yield_now().await; // 다 읽고 다시 기다린다
        drop(outbox);
        assert_eq!(reader.await.unwrap(), [answer(1), answer(2)]);
    }
}
