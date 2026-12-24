//! 방의 루프: 언제 틱을 돌리고 언제 세션의 일을 처리하는가(tick.md §2, §3).
//!
//! 방 하나는 tokio 태스크 하나다. 이 태스크만 [`Room`]을 가지고(소유하고) 고치므로 잠금이
//! 없다. 세션은 채널([`RoomHandle::send`])로만 방에 말한다. 옛 Go 서버의 "방 하나 =
//! 고루틴 하나"와 같은 구조다.
//!
//! ## 디스크를 기다리는 곳
//!
//! 틱은 명령을 `step` 전에 로그에 써야 하고, 해시를 쓴 틱에는 `fsync`가 끝나기를 기다려야
//! 한다(persistence.md §3, §4). 이 순서는 바꿀 수 없으므로 방은 기다려야 한다. 그런데
//! 비동기 태스크 안에서 그냥 기다리면 그 태스크를 돌리는 작업 스레드가 묶여, 같은 스레드에
//! 있던 다른 방과 세션이 함께 멈춘다.
//!
//! 그래서 틱과 종료와 새 판을 여는 일을 `tokio::task::block_in_place` 안에서 돌린다. 이 함수는 "지금부터
//! 이 스레드는 기다릴 수 있다"고 런타임에 알리고, 런타임은 이 스레드에 있던 다른 태스크를
//! 다른 작업 스레드로 옮긴다. 방의 순서는 그대로 지키면서 다른 방을 굶기지 않는다. 대신
//! 런타임이 여러 스레드(multi-thread)여야 한다(`main.rs`가 그렇게 만든다).
//!
//! 다른 방법도 있었다. 파일 쓰기를 `spawn_blocking`으로 보내고 기다리면 같은 일이 되지만,
//! 상태를 그 작업에 넘겼다가 돌려받아야 해서 코드가 길어진다. 방마다 운영체제 스레드를 두면
//! 방 안이 모두 동기 코드라 읽기 쉽지만, 세션이 넣는 일에 상한(역압)을 두려면 동기와 비동기
//! 양쪽에서 기다릴 수 있는 채널이 따로 필요하다.

use std::future::Future;
use std::time::Duration;

use persist::PersistError;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::Instant;

use crate::room::{Event, Info, Room};
use crate::seat;

/// 방의 받은편지함의 크기. 가득 차면 세션이 자리가 날 때까지 기다린다. 그동안 그 세션은
/// 클라이언트의 메시지를 더 읽지 않으므로, 너무 빨리 보내는 클라이언트가 방의 메모리를
/// 늘리지 못한다.
const INBOX_CAPACITY: usize = 1024;

/// 틱과 틱 사이에 처리하는 일의 수. 이만큼 했는데 틱의 때가 되었으면 남은 일은 그 틱 뒤로 미룬다. 명령을 끝없이
/// 쏟아붓는 세션이 판을 세우지 못하게 한다.
const MOST_BETWEEN_TICKS: usize = 2048;

/// 지휘하던 마지막 사람이 나간 뒤로 돌아오기를 기다리는 시간. 그 안에 돌아오면 판은 멈추지 않는다.
///
/// 후반의 판을 새로고침하고 돌아오는 데 한가한 기계에서 0.1초, 바쁜 기계에서 길게는 1.2초가 걸렸다. 느린 망과 느린
/// 기계의 몫을 더했다. 길수록 정말 나간 사람의 판이 지휘 없이 더 흐른다(가장 빠른 배속에서 60틱).
const RETURN_WAIT: Duration = Duration::from_secs(3);

/// 세션이 방에 말하는 통로. 복제해서 세션마다 하나씩 쥔다.
#[derive(Debug, Clone)]
pub struct RoomHandle {
    inbox: mpsc::Sender<Event>,
    info: watch::Receiver<Info>,
}

impl RoomHandle {
    /// 방 없이 만든 통로. 테스트가 방 노릇을 한다.
    #[cfg(test)]
    pub(crate) fn to(inbox: mpsc::Sender<Event>, info: watch::Receiver<Info>) -> RoomHandle {
        RoomHandle { inbox, info }
    }

    /// 방에 일을 보낸다. 방이 이미 멈췄으면 거짓이다.
    pub async fn send(&self, event: Event) -> bool {
        self.inbox.send(event).await.is_ok()
    }

    /// 방의 요약(`GET /api/match`). 방이 멈춘 뒤에는 마지막 값이다.
    pub fn info(&self) -> Info {
        self.info.borrow().clone()
    }
}

/// 방의 태스크가 끝나며 돌려주는 것: 멈춘 방과, 멈춘 이유가 실패였다면 그 오류.
pub type Stopped = (Room, Result<(), PersistError>);

/// 방을 태스크로 띄운다. 받은 핸들은 세션에 나눠 준다.
///
/// 방은 `shutdown`이 끝나거나 로그를 쓰지 못하면 멈추고(마지막 스냅샷까지 남기고) 태스크가
/// 끝난다. 태스크는 멈춘 방을 돌려준다. 테스트가 그 상태를 본다.
///
/// 여러 스레드의 tokio 런타임 안에서 불러야 한다(이 모듈의 맨 위 주석).
pub fn spawn(
    room: Room,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> (RoomHandle, JoinHandle<Stopped>) {
    let (inbox, events) = mpsc::channel(INBOX_CAPACITY);
    let seats = inbox.downgrade();
    let handle = RoomHandle {
        inbox,
        info: room.info(),
    };
    (handle, tokio::spawn(run(room, events, seats, shutdown)))
}

async fn run(
    mut room: Room,
    mut events: mpsc::Receiver<Event>,
    seats: mpsc::WeakSender<Event>,
    shutdown: impl Future<Output = ()>,
) -> Stopped {
    // `select!`이 매번 같은 퓨처를 다시 기다리게 고정(pin)한다.
    tokio::pin!(shutdown);
    let mut next_tick = Instant::now();
    let mut handled = 0; // 지난 틱 뒤로 처리한 일의 수
    let mut failure = None;
    let mut wait_until: Option<Instant> = None; // 나간 사람을 언제까지 기다리는가
    loop {
        // 막 시작했거나 복구한 판의 상대를 앉힌다. 끊긴 상대도 다시 앉힌다.
        seat::fill(&mut room, &seats);
        room.settle();
        // 기다리기 시작할 때 한 번 정하고, 그동안의 틱마다 미루지 않는다.
        wait_until = room
            .awaits_return()
            .then(|| wait_until.unwrap_or_else(|| Instant::now() + RETURN_WAIT));
        let running = room.is_running();
        let tick_first = running && handled >= MOST_BETWEEN_TICKS && Instant::now() >= next_tick;
        tokio::select! {
            // 적힌 차례로 본다: 와 있는 일이 틱보다 먼저다. 틱이 간격보다 오래 걸리면 다음 틱의 때는 늘 이미 되어
            // 있다. 그때 아무거나 고르면 틱마다 일을 한두 개만 하게 되어, 참모의 명령 수백 개 뒤에 선 일시정지가
            // 수십 초씩 밀린다.
            biased;
            () = &mut shutdown => break,
            event = events.recv(), if !tick_first => {
                handled += 1;
                // 핸들이 모두 사라졌다: 서버가 끝나는 중이다.
                let Some(event) = event else { break };
                let interval = room.interval();
                room.handle(event);
                let written = if room.rematch_wanted() {
                    tokio::task::block_in_place(|| room.rematch())
                } else if room.limit_unsaved() {
                    tokio::task::block_in_place(|| room.save_time_limit())
                } else if room.stop_wanted() {
                    tokio::task::block_in_place(|| room.stop())
                } else {
                    Ok(())
                };
                if let Err(e) = written {
                    tracing::error!(room = %room.id(), error = %e, "match stopped");
                    failure = Some(e);
                    break;
                }
                room.settle();
                // 막 돌기 시작했거나 배속이 바뀌었으면 한 간격 뒤에 다음 틱을 돌린다.
                if room.is_running() && (!running || room.interval() != interval) {
                    next_tick = Instant::now() + room.interval();
                }
            }
            // 틱보다 먼저 본다. 틱이 늘 늦는 판도 제때 멈춘다.
            () = tokio::time::sleep_until(wait_until.unwrap_or(next_tick)), if wait_until.is_some() => {
                room.stop_awaiting();
            }
            () = tokio::time::sleep_until(next_tick), if running => {
                let started = Instant::now();
                handled = 0;
                if let Err(e) = tokio::task::block_in_place(|| room.tick()) {
                    tracing::error!(room = %room.id(), error = %e, "match stopped");
                    failure = Some(e);
                    break;
                }
                room.settle();
                // 따라잡지 않는다: 틱이 간격보다 오래 걸렸으면 다음 틱을 곧바로 시작할 뿐이다.
                next_tick = started + room.interval();
            }
        }
    }
    let stopped = tokio::task::block_in_place(|| room.shutdown());
    let result = match (failure, stopped) {
        (None, stopped) => stopped,
        (Some(failure), stopped) => {
            if let Err(e) = stopped {
                tracing::error!(room = %room.id(), error = %e, "shutdown after the failure also failed");
            }
            Err(failure)
        }
    };
    (room, result)
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use sim::{DivisionId, Order};
    use tokio::sync::oneshot;

    use super::*;
    use crate::message::{ErrorMessage, Outgoing, Status};
    use crate::room::{ClientId, OUTBOX_CAPACITY, RoomConfig};

    const HOST: ClientId = ClientId(1);
    const GUEST: ClientId = ClientId(2);

    /// 틱 간격이 가장 짧고 틱마다 디스크를 기다리는 판. 다음 틱의 때가 거의 늘 되어 있다.
    fn late_room(dir: &Path) -> Room {
        open(Some(dir.join("m")), Duration::from_millis(1))
    }

    fn open(dir: Option<PathBuf>, interval: Duration) -> Room {
        let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
        Room::open(RoomConfig {
            policies: Vec::new(),
            fill: false,
            id: "m".into(),
            world: data::load(&data, "sample").unwrap(),
            seed: 1,
            dir,
            hash_interval: 1,
            snapshot_interval: 1000,
            speeds: vec![interval; 2],
        })
        .unwrap()
    }

    fn halt(seq: u32) -> Event {
        let division = DivisionId(1);
        Event::Command {
            client: HOST,
            seq,
            order: Some(Order::Halt { division }),
        }
    }

    /// 두 사람이 들어와 시작한 판에, 처음부터 받은편지함에 쌓인 `then`을 처리하게 한다. 일이 끝나면 멈춘 방과
    /// 호스트가 받은 것을 돌려준다.
    async fn run_with(dir: &Path, then: Vec<Event>) -> (Room, Vec<Outgoing>) {
        let (inbox, events) = mpsc::channel(then.len() + 3);
        let mut queues = Vec::new();
        let mut reasons: Vec<oneshot::Receiver<ErrorMessage>> = Vec::new();
        for (client, faction) in [(HOST, "azure"), (GUEST, "crimson")] {
            let (outbox, queue) = mpsc::channel(OUTBOX_CAPACITY);
            let (dropped, reason) = oneshot::channel();
            queues.push(queue);
            reasons.push(reason);
            let join = Event::Join {
                client,
                name: faction.into(),
                faction: faction.into(),
                token: String::new(),
                outbox,
                dropped,
            };
            inbox.try_send(join).unwrap();
        }
        inbox.try_send(Event::Start { client: HOST }).unwrap();
        for event in then {
            inbox.try_send(event).unwrap();
        }
        let seats = inbox.downgrade();
        drop(inbox); // 쌓인 것을 다 처리하면 끝난다
        let room = late_room(dir);
        let task = tokio::spawn(run(room, events, seats, std::future::pending()));
        let (room, result) = task.await.unwrap();
        result.unwrap();
        let mut got = Vec::new();
        while let Ok(message) = queues[0].try_recv() {
            got.push(message);
        }
        (room, got)
    }

    fn statuses(got: &[Outgoing]) -> impl Iterator<Item = &Status> {
        got.iter().filter_map(|m| match m {
            Outgoing::Status(status) => Some(status),
            _ => None,
        })
    }

    /// 틱이 간격보다 오래 걸려도, 명령 수백 개 뒤에 선 일시정지와 배속과 나가기가 그만큼의 틱을 기다리지 않는다.
    #[tokio::test(flavor = "multi_thread")]
    async fn what_has_arrived_is_handled_before_a_late_tick() {
        let dir = tempfile::tempdir().unwrap();
        let mut then: Vec<Event> = (0..900).map(halt).collect();
        then.push(Event::SetSpeed {
            client: HOST,
            speed: 2,
        });
        then.push(Event::Leave { client: GUEST });
        then.push(Event::SetPause {
            client: HOST,
            paused: true,
        });
        let (room, got) = run_with(dir.path(), then).await;
        let last = statuses(&got).last().unwrap();
        assert!(last.paused);
        assert_eq!((last.speed, last.players.len()), (2, 1));
        assert!(room.state().tick <= 2, "{}", room.state().tick);

        // 그 틱들에 접수한 명령도 기록에서 같은 차례로 읽힌다.
        let (tick, hash) = (room.state().tick, room.state().hash());
        drop(room);
        let again = late_room(dir.path());
        assert_eq!((again.state().tick, again.state().hash()), (tick, hash));
    }

    /// 혼자 하던 사람이 나갔다가 곧 돌아오면 판은 계속 흐른다. 다시 나가면 그때부터 새로 기다린 다음에 멈춘다.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_match_waits_for_the_last_player_a_moment() {
        let dir = tempfile::tempdir().unwrap();
        let (handle, task) = spawn(late_room(dir.path()), std::future::pending());
        let join = async |client| {
            let (outbox, queue) = mpsc::channel(OUTBOX_CAPACITY);
            let (dropped, reason) = oneshot::channel();
            let event = Event::Join {
                client,
                name: "a".into(),
                faction: "azure".into(),
                token: String::new(),
                outbox,
                dropped,
            };
            assert!(handle.send(event).await);
            (queue, reason)
        };
        let short = RETURN_WAIT * 2 / 3;
        let _first = join(HOST).await;
        assert!(handle.send(Event::Start { client: HOST }).await);
        assert!(handle.send(Event::Leave { client: HOST }).await);
        tokio::time::sleep(short).await;
        let _second = join(GUEST).await;
        // 자리가 잡혔다고 올라온 다음에 나간다. 그래야 틱이 도는 채로 돌아온 것을 본다.
        while handle.info().factions[0].player.is_none() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let left = Instant::now();
        assert!(handle.send(Event::Leave { client: GUEST }).await);

        // 틱의 간격은 1ms다. 500ms 동안 그대로면 멈춘 것이다.
        let mut at = (handle.info().tick, Instant::now());
        while at.1.elapsed() < Duration::from_millis(500) {
            tokio::time::sleep(Duration::from_millis(5)).await;
            let tick = handle.info().tick;
            if tick != at.0 {
                at = (tick, Instant::now());
            }
        }
        let flowed = at.1 - left;
        assert!(flowed > short, "앞의 기다림에 이어 세지 않는다: {flowed:?}");
        assert!(flowed < RETURN_WAIT * 2, "{flowed:?}");
        drop(handle);
        let (room, result) = task.await.unwrap();
        result.unwrap();
        assert!(!room.is_running() && !room.awaits_return());
    }

    /// 기다리는 것은 3초다: 2.9초 만에 돌아오면 흐르고 있고, 3.1초면 멈춰 있다. 시계를 멈춰 두고 건너뛰므로 기계의
    /// 빠르기와 상관없다. 틱과 종료는 스레드가 여럿인 런타임에서만 돌아, 틱이 오지 않는 판을 끝내지 않고 버린다.
    #[tokio::test(start_paused = true)]
    async fn the_last_player_has_three_seconds_to_come_back() {
        let hour = Duration::from_secs(3600);
        let (handle, task) = spawn(open(None, hour), std::future::pending());
        // 들어가서 받은 마지막 상태가 멈춰 있는가.
        let join = async |client| {
            let (outbox, mut queue) = mpsc::channel(OUTBOX_CAPACITY);
            let event = Event::Join {
                client,
                name: "a".into(),
                faction: "azure".into(),
                token: String::new(),
                outbox,
                dropped: oneshot::channel().0,
            };
            assert!(handle.send(event).await);
            tokio::time::sleep(Duration::from_millis(1)).await;
            let mut got = Vec::new();
            while let Ok(message) = queue.try_recv() {
                got.push(message);
            }
            let paused = statuses(&got).last().unwrap().paused;
            (queue, paused)
        };
        let (_first, _) = join(HOST).await;
        assert!(handle.send(Event::Start { client: HOST }).await);
        assert!(handle.send(Event::Leave { client: HOST }).await);
        tokio::time::sleep(Duration::from_millis(2900)).await;
        let (_second, paused) = join(GUEST).await;
        assert!(!paused);
        assert!(handle.send(Event::Leave { client: GUEST }).await);
        tokio::time::sleep(Duration::from_millis(3100)).await;
        let (_third, paused) = join(HOST).await;
        assert!(paused);
        task.abort();
    }

    /// 한 참가자가 명령을 끝없이 쏟아도 틱은 돈다.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_flood_of_orders_does_not_hold_the_ticks_up() {
        let dir = tempfile::tempdir().unwrap();
        let passes = 4;
        let flood = u32::try_from(passes * MOST_BETWEEN_TICKS).unwrap();
        let (_, got) = run_with(dir.path(), (0..flood).map(halt).collect()).await;
        let applied = got.iter().filter_map(|m| match m {
            Outgoing::CommandResult { apply_tick, .. } => Some(*apply_tick),
            _ => None,
        });
        assert!(applied.max().unwrap() >= 3);
    }
}
