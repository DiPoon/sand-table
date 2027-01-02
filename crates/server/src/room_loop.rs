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

use std::collections::BTreeMap;
use std::future::Future;
use std::time::Duration;

use persist::PersistError;
use sim::FactionId;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::Instant;

use crate::crew::Place;
use crate::room::{Event, Info, Room};
use crate::seat;

/// 방의 받은편지함의 크기. 가득 차면 세션이 자리가 날 때까지 기다린다. 그동안 그 세션은
/// 클라이언트의 메시지를 더 읽지 않으므로, 너무 빨리 보내는 클라이언트가 방의 메모리를
/// 늘리지 못한다.
const INBOX_CAPACITY: usize = 1024;

/// 틱과 틱 사이에 처리하는 일의 수. 이만큼 했는데 틱의 때가 되었으면 남은 일은 그 틱 뒤로 미룬다. 명령을 끝없이
/// 쏟아붓는 세션이 판을 세우지 못하게 한다.
const MOST_BETWEEN_TICKS: usize = 2048;

/// 연결이 끊긴 사람이 돌아오기를 기다리는 시간. 그 안에 돌아오면 판은 멈추지 않고, 남은 사람에게 아무 말도 하지 않는다.
///
/// 후반의 판을 새로고침하고 돌아오는 데 한가한 기계에서 0.1초, 바쁜 기계에서 길게는 1.2초가 걸렸다. 느린 망과 느린
/// 기계의 몫을 더했다. 길수록 정말 나간 사람의 판이 지휘 없이 더 흐른다(가장 빠른 배속에서 60틱).
const RETURN_WAIT: Duration = Duration::from_secs(3);

/// 접속 화면이 기다린다고 다시 말하지 않으면 떠난 것으로 보는 시간. 화면은 2초마다 말한다.
const NEWCOMER_GONE: Duration = Duration::from_secs(6);

/// 기다린다는 말을 방에 전하는 간격. 누가 쏟아 물어도 방은 이만큼에 한 번만 깬다.
const KNOCK_INTERVAL: Duration = Duration::from_secs(1);

/// 흐르는 판에 함께 앉기를 청했다가 거절당한 사람이 다시 청할 수 있을 때까지. 지휘하는 사람이 거듭 불리지 않을 만큼이다.
const ASK_AGAIN: Duration = Duration::from_secs(30);

/// 무엇마다 언제까지 기다리는가. 기다리기 시작할 때 한 번 정하고, 그동안의 틱마다 미루지 않는다. 더 기다리지 않는 것은 빠진다.
fn keep_waiting<K: Ord>(waits: &mut BTreeMap<K, Instant>, now: Vec<K>, wait: Duration) {
    let ends = now.into_iter().map(|key| {
        let end = waits.get(&key).copied();
        (key, end.unwrap_or_else(|| Instant::now() + wait))
    });
    *waits = ends.collect();
}

/// 가장 먼저 끝나는 기다림.
fn first_end<K: Copy + Ord>(waits: &BTreeMap<K, Instant>) -> Option<(Instant, K)> {
    waits.iter().map(|(&key, &end)| (end, key)).min()
}

/// 세션이 방에 말하는 통로. 복제해서 세션마다 하나씩 쥔다.
#[derive(Debug, Clone)]
pub struct RoomHandle {
    inbox: mpsc::Sender<Event>,
    info: watch::Receiver<Info>,
    /// 들어올 자리가 없는 사람이 기다린다고 마지막으로 말한 때. 받은편지함과 따로라, 쏟아부어도 플레이어의 일이 그 뒤에
    /// 서지 않는다.
    knocked: watch::Sender<Option<Instant>>,
}

impl RoomHandle {
    /// 방 없이 만든 통로. 테스트가 방 노릇을 한다.
    #[cfg(test)]
    pub(crate) fn to(inbox: mpsc::Sender<Event>, info: watch::Receiver<Info>) -> RoomHandle {
        let knocked = watch::Sender::new(None);
        RoomHandle {
            inbox,
            info,
            knocked,
        }
    }

    /// 방에 일을 보낸다. 방이 이미 멈췄으면 거짓이다.
    pub async fn send(&self, event: Event) -> bool {
        self.inbox.send(event).await.is_ok()
    }

    /// 방의 요약(`GET /api/match`). 방이 멈춘 뒤에는 마지막 값이다.
    pub fn info(&self) -> Info {
        self.info.borrow().clone()
    }

    /// 들어올 자리가 없는 사람이 기다린다고 방에 알린다. 누구인지, 몇인지는 적지 않는다.
    pub fn knock(&self) {
        let now = Instant::now();
        self.knocked.send_if_modified(|last| {
            let due = last.is_none_or(|last| now >= last + KNOCK_INTERVAL);
            if due {
                *last = Some(now);
            }
            due
        });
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
    let (knocked, knocks) = watch::channel(None);
    let handle = RoomHandle {
        inbox,
        info: room.info(),
        knocked,
    };
    (
        handle,
        tokio::spawn(run(room, events, seats, knocks, shutdown)),
    )
}

async fn run(
    mut room: Room,
    mut events: mpsc::Receiver<Event>,
    seats: mpsc::WeakSender<Event>,
    mut knocks: watch::Receiver<Option<Instant>>,
    shutdown: impl Future<Output = ()>,
) -> Stopped {
    // `select!`이 매번 같은 퓨처를 다시 기다리게 고정(pin)한다.
    tokio::pin!(shutdown);
    let mut next_tick = Instant::now();
    let mut handled = 0; // 지난 틱 뒤로 처리한 일의 수
    let mut failure = None;
    // 나간 사람을 언제까지 기다리는가.
    let mut waits: BTreeMap<Place, Instant> = BTreeMap::new();
    // 답할 사람이 없어진 나라의 청을 언제까지 두는가.
    let mut unanswered: BTreeMap<FactionId, Instant> = BTreeMap::new();
    // 거절당한 사람이 언제부터 다시 청할 수 있는가.
    let mut declined: BTreeMap<u32, Instant> = BTreeMap::new();
    // 대전 뒤에 끊긴 사람이 보던 결과로 돌아오기를 언제까지 기다리는가.
    let mut expected: BTreeMap<Place, Instant> = BTreeMap::new();
    // 들어올 자리가 없어 기다리는 사람을 언제까지 있는 것으로 보는가.
    let mut newcomer_until: Option<Instant> = None;
    // 대전의 상대를 언제까지 찾는가.
    let mut search_until: Option<Instant> = None;
    loop {
        // 막 시작했거나 복구한 판의 상대를 앉힌다. 끊긴 상대도 다시 앉힌다.
        seat::fill(&mut room, &seats);
        room.settle();
        search_until = room
            .search_left()
            .map(|left| search_until.unwrap_or_else(|| Instant::now() + left));
        keep_waiting(&mut waits, room.awaited(), RETURN_WAIT);
        keep_waiting(&mut unanswered, room.unanswered(), RETURN_WAIT);
        keep_waiting(&mut declined, room.declined(), ASK_AGAIN);
        keep_waiting(&mut expected, room.expected(), RETURN_WAIT);
        let (returns, answers) = (first_end(&waits), first_end(&unanswered));
        let forgiven = first_end(&declined);
        let gone = first_end(&expected);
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
                tell_search_left(&mut room, search_until);
                room.handle(event);
                if let Err(e) = write_what_is_wanted(&mut room) {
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
            () = tokio::time::sleep_until(returns.map_or(next_tick, |(end, _)| end)), if returns.is_some() => {
                if let Some((_, place)) = returns {
                    tell_search_left(&mut room, search_until);
                    room.stop_awaiting(place);
                    // 상대를 찾던 사람이 돌아오지 않으면 지도를 되돌린다.
                    if let Err(e) = write_what_is_wanted(&mut room) {
                        tracing::error!(room = %room.id(), error = %e, "match stopped");
                        failure = Some(e);
                        break;
                    }
                    if room.is_running() && !running {
                        next_tick = Instant::now() + room.interval(); // 기다리던 대전이 시작했다
                    }
                }
            }
            () = tokio::time::sleep_until(search_until.unwrap_or(next_tick)), if search_until.is_some() => {
                room.set_search_left(Duration::ZERO);
                if room.is_running() {
                    next_tick = Instant::now() + room.interval();
                }
            }
            () = tokio::time::sleep_until(gone.map_or(next_tick, |(end, _)| end)), if gone.is_some() => {
                if let Some((_, place)) = gone {
                    room.stop_expecting(place);
                    // 이제 아무도 없으면 대전 전의 지도로 돌아간다.
                    if let Err(e) = write_what_is_wanted(&mut room) {
                        tracing::error!(room = %room.id(), error = %e, "match stopped");
                        failure = Some(e);
                        break;
                    }
                }
            }
            () = tokio::time::sleep_until(answers.map_or(next_tick, |(end, _)| end)), if answers.is_some() => {
                if let Some((_, faction)) = answers {
                    room.turn_away_unanswered(faction);
                }
            }
            () = tokio::time::sleep_until(forgiven.map_or(next_tick, |(end, _)| end)), if forgiven.is_some() => {
                if let Some((_, request)) = forgiven {
                    room.forgive(request);
                }
            }
            // 핸들이 모두 사라지면 오류가 오고, 그때는 이 갈래를 건너뛴다. 끝내는 것은 위의 `events`가 한다.
            Ok(()) = knocks.changed() => {
                newcomer_until = knocks.borrow_and_update().map(|at| at + NEWCOMER_GONE);
                room.set_newcomer(newcomer_until.is_some());
            }
            () = tokio::time::sleep_until(newcomer_until.unwrap_or(next_tick)), if newcomer_until.is_some() => {
                newcomer_until = None;
                room.set_newcomer(false);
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

/// 상대를 찾는 남은 시간을 방에 적는다. 때가 지났어도 0으로 적지는 않는다: 그만 찾게 하는 것은 타이머의 일이다.
fn tell_search_left(room: &mut Room, until: Option<Instant>) {
    if let Some(until) = until {
        let left = until.saturating_duration_since(Instant::now());
        room.set_search_left(left.max(Duration::from_millis(1)));
    }
}

/// 방이 디스크에 쓰려고 미뤄 둔 일을 한다. 실패하면 방을 멈춰야 한다.
fn write_what_is_wanted(room: &mut Room) -> Result<(), PersistError> {
    if room.map_wanted() {
        tokio::task::block_in_place(|| room.change_map())
    } else if room.rematch_wanted() {
        tokio::task::block_in_place(|| room.rematch())
    } else if room.limit_unsaved() {
        tokio::task::block_in_place(|| room.save_time_limit())
    } else if room.stop_wanted() {
        tokio::task::block_in_place(|| room.stop())
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use sim::{DivisionId, Order};
    use tokio::sync::oneshot;

    use super::*;
    use crate::maps::{Map, Maps};
    use crate::message::{ErrorCode, ErrorMessage, Outgoing, Pause, Phase, Status};
    use crate::outbox::{self, OUTBOX_CAPACITY};
    use crate::room::{ClientId, RoomConfig};

    const HOST: ClientId = ClientId(1);
    const GUEST: ClientId = ClientId(2);

    /// 틱 간격이 가장 짧고 틱마다 디스크를 기다리는 판. 다음 틱의 때가 거의 늘 되어 있다.
    fn late_room(dir: &Path) -> Room {
        open(Some(dir.join("m")), Duration::from_millis(1))
    }

    fn open(dir: Option<PathBuf>, interval: Duration) -> Room {
        let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
        Room::open(RoomConfig {
            fill: false,
            search: Duration::ZERO,
            id: "m".into(),
            maps: Maps::only(data::load(&data, "sample").unwrap(), Vec::new()),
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
            let (outbox, queue) = outbox::channel(OUTBOX_CAPACITY);
            let (dropped, reason) = oneshot::channel();
            queues.push(queue);
            reasons.push(reason);
            let join = Event::Join {
                client,
                name: faction.into(),
                faction: faction.into(),
                token: String::new(),
                beside: false,
                scenario: None,
                versus: false,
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
        let task = tokio::spawn(run(
            room,
            events,
            seats,
            watch::channel(None).1,
            std::future::pending(),
        ));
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
        then.push(Event::Quit { client: GUEST });
        then.push(Event::SetPause {
            client: HOST,
            paused: true,
        });
        let (room, got) = run_with(dir.path(), then).await;
        let last = statuses(&got).last().unwrap();
        assert!(last.paused.is_some());
        assert_eq!((last.speed, last.players.len()), (2, 1));
        assert!(room.state().tick <= 2, "{}", room.state().tick);

        // 그 틱들에 접수한 명령도 기록에서 같은 차례로 읽힌다.
        let (tick, hash) = (room.state().tick, room.state().hash());
        drop(room);
        let again = late_room(dir.path());
        assert_eq!((again.state().tick, again.state().hash()), (tick, hash));
    }

    /// 다음 틱의 때가 늘 이미 되어 있는 판도 마지막 사람이 나가면 멈춘다: 기다림의 끝을 틱보다 먼저 보고, 틱마다 새로
    /// 기다리지 않는다. 돌아왔다가 다시 나가면 앞의 기다림에 이어 세지 않는다.
    ///
    /// 멈췄는지는 조용히 앉아 있는 사람이 받는 것으로 본다. 다시 들어가서 물으면, 기계가 오래 멎었다 깨어날 때 방이 그
    /// 사람을 제때 돌아온 사람으로 볼 수 있다. 너무 늦게 멈추는지는 시간이 아니라 틱의 수로 본다: 한 바퀴가 `LAP`보다
    /// 짧을 수 없으므로, 기계가 멎거나 느리면 틱은 줄기만 한다.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_match_that_ticks_all_the_time_stops_without_its_last_player() {
        const LAP: Duration = Duration::from_millis(20);
        // 때가 된 것을 런타임이 조금 늦게 알아도 되는 몫.
        const SPARE: u128 = 25;

        // 루프는 바퀴마다 종료를 먼저 본다. 거기서 시간을 끌면 1밀리초 간격인 틱의 때가 늘 지나 있다.
        let slow = std::future::poll_fn(|_| {
            std::thread::sleep(LAP);
            std::task::Poll::Pending
        });
        // 타이머의 시계는 런타임이 타이머를 기다릴 때 앞으로 간다. 방이 시간을 끄는 동안에도 가게 한다.
        tokio::spawn(async {
            loop {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        });
        let dir = tempfile::tempdir().unwrap();
        let (handle, task) = spawn(late_room(dir.path()), slow);
        let join = async |client, name: &str, faction: &str| {
            let (outbox, queue) = outbox::channel(OUTBOX_CAPACITY);
            let event = Event::Join {
                client,
                name: name.into(),
                faction: faction.into(),
                token: String::new(),
                beside: false,
                scenario: None,
                versus: false,
                outbox,
                dropped: oneshot::channel().0,
            };
            assert!(handle.send(event).await);
            queue
        };
        let _first = join(HOST, "host", "azure").await;
        let mut seen = join(GUEST, "guest", "crimson").await;
        let quiet = Event::Quiet {
            client: GUEST,
            quiet: true,
        };
        let resume = || Event::SetPause {
            client: HOST,
            paused: false,
        };
        assert!(handle.send(quiet).await);
        assert!(handle.send(Event::Start { client: HOST }).await);
        assert!(handle.send(resume()).await); // 조용한 사람이 있는 판은 멈춘 채 시작한다
        assert!(handle.send(Event::Leave { client: HOST }).await);
        tokio::time::sleep(RETURN_WAIT / 3).await;

        let _second = join(HOST, "again", "azure").await;
        // 기계가 멎어 벌써 멈췄으면 다시 흐르게 한다. 흐르고 있으면 아무 일도 아니다.
        assert!(handle.send(resume()).await);
        loop {
            if let Outgoing::Status(status) = seen.recv().await.unwrap()
                && status.players[0].name == "again"
                && status.paused.is_none()
            {
                break;
            }
        }
        while seen.try_recv().is_ok() {} // 앞의 틱은 세지 않는다
        let left = Instant::now();
        assert!(handle.send(Event::Leave { client: HOST }).await);

        // 두 번째로 나간 뒤로, 멈출 때까지 돈 틱을 센다.
        let most = RETURN_WAIT.as_millis() / LAP.as_millis() + SPARE;
        let mut ticks = 0;
        let status = loop {
            match seen.recv().await.unwrap() {
                Outgoing::Status(status) if status.paused.is_some() => break status,
                Outgoing::Delta(_) => {
                    ticks += 1;
                    assert!(ticks <= most, "틱이 늘 늦는 판이 제때 멈추지 않는다");
                }
                _ => {}
            }
        };
        assert_eq!(status.paused, Some(Pause::Unattended));
        assert!(status.tick > 0, "나간 다음에도 틱이 돌았다");
        assert!(
            left.elapsed() >= RETURN_WAIT,
            "앞의 기다림에 이어 세지 않는다"
        );
        drop(handle);
        let (room, result) = task.await.unwrap();
        result.unwrap();
        assert!(!room.is_running());
    }

    /// 사람마다 따로 기다린다: 한 사람을 기다리는 중에 다른 사람이 끊겨도, 그 사람도 제 3초를 받는다.
    #[tokio::test(start_paused = true)]
    async fn everybody_has_their_own_three_seconds() {
        let (handle, task) = spawn(
            open(None, Duration::from_secs(3600)),
            std::future::pending(),
        );
        let join = async |client, faction: &str| {
            let (outbox, queue) = outbox::channel(OUTBOX_CAPACITY);
            let event = Event::Join {
                client,
                name: faction.into(),
                faction: faction.into(),
                token: String::new(),
                beside: false,
                scenario: None,
                versus: false,
                outbox,
                dropped: oneshot::channel().0,
            };
            assert!(handle.send(event).await);
            queue
        };
        let ms = Duration::from_millis;
        let _host = join(HOST, "azure").await;
        let _guest = join(GUEST, "crimson").await;
        assert!(handle.send(Event::Start { client: HOST }).await);
        assert!(handle.send(Event::Leave { client: HOST }).await);
        tokio::time::sleep(ms(2000)).await;
        assert!(handle.send(Event::Leave { client: GUEST }).await);
        tokio::time::sleep(ms(500)).await;
        let _host = join(ClientId(3), "azure").await; // 2.5초 만에
        tokio::time::sleep(ms(2400)).await;
        let mut guest = join(ClientId(4), "crimson").await; // 2.9초 만에
        tokio::time::sleep(ms(5000)).await;
        let mut got = Vec::new();
        while let Ok(message) = guest.try_recv() {
            got.push(message);
        }
        assert_eq!(statuses(&got).last().unwrap().paused, None);
        task.abort();
    }

    /// 대전의 지도(sample)와 `others`가 있는 방. 상대를 `search` 동안 찾고, 틱은 한 시간에 한 번이다.
    fn search_room(others: &[&str], search: Duration) -> Room {
        let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
        let duel = data::load(&data, "sample").unwrap();
        let mut maps: Vec<Map> = Vec::new();
        for &scenario in others {
            let mut other = duel.clone();
            other.scenario = scenario.into();
            maps.push(Map::new(other, Vec::new()));
        }
        maps.push(Map::new(duel, Vec::new()));
        Room::open(RoomConfig {
            id: "m".into(),
            maps: Maps::of(maps, None, Some("sample".into())),
            seed: 1,
            dir: None,
            hash_interval: 1,
            snapshot_interval: 1000,
            speeds: vec![Duration::from_secs(3600)],
            fill: false,
            search,
        })
        .unwrap()
    }

    /// 대전을 누르거나(`versus`) 토큰으로 돌아온다. 받은편지함과 새 토큰과, 찾는 남은 시간(초로 반올림)을 돌려준다.
    async fn press(
        handle: &RoomHandle,
        client: ClientId,
        token: String,
        versus: bool,
    ) -> (outbox::Queue, String, u64) {
        let (outbox, mut queue) = outbox::channel(OUTBOX_CAPACITY);
        let event = Event::Join {
            client,
            name: "a".into(),
            faction: "azure".into(),
            token,
            beside: false,
            scenario: None,
            versus,
            outbox,
            dropped: oneshot::channel().0,
        };
        assert!(handle.send(event).await);
        match queue.recv().await {
            Some(Outgoing::Welcome { status, token, .. }) => {
                let left = status.search_left.unwrap() + Duration::from_millis(500);
                (queue, token, left.as_secs())
            }
            other => panic!("not welcome: {other:?}"),
        }
    }

    /// 방의 요약이 `seen`이 될 때까지 기다려, 그때의 요약을 돌려준다. 그사이의 요약을 놓치지 않고, 시간을 재지 않는다.
    async fn until(handle: &RoomHandle, seen: impl Fn(&Info) -> bool) -> Info {
        let mut info = handle.info.clone();
        let wait = info.wait_for(|info| seen(info));
        let found = tokio::time::timeout(Duration::from_secs(60), wait).await;
        found.unwrap().unwrap().clone()
    }

    fn drain(queue: &mut outbox::Queue) -> Vec<Outgoing> {
        let mut got = Vec::new();
        while let Ok(message) = queue.try_recv() {
            got.push(message);
        }
        got
    }

    /// 아직 한 틱도 돌지 않았다. 시계를 멈춘 런타임은 스레드가 하나라, 틱을 돌리려는 방은
    /// 멈춘다(`block_in_place`).
    fn no_tick_yet(task: &JoinHandle<Stopped>, got: &[Outgoing]) -> bool {
        !task.is_finished() && !got.iter().any(|m| matches!(m, Outgoing::Delta(_)))
    }

    /// 상대를 찾는 시간은 누른 때부터 센다: 그사이의 일이 늘리지 않고, 새로 고친 사람은 남은 만큼을 듣는다. 다 되면 컴퓨터가
    /// 맡는다.
    #[tokio::test(start_paused = true)]
    async fn the_search_ends_when_its_time_is_up() {
        let room = search_room(&[], Duration::from_secs(30));
        let (handle, task) = spawn(room, std::future::pending());
        let seconds = Duration::from_secs;
        let (_first, token, left) = press(&handle, HOST, String::new(), true).await;
        assert_eq!(left, 30);
        tokio::time::sleep(seconds(10)).await;
        assert!(handle.send(Event::Leave { client: HOST }).await);
        tokio::time::sleep(seconds(2)).await;
        let (mut queue, _, left) = press(&handle, GUEST, token, false).await;
        assert_eq!(left, 18);
        // 빈자리를 묻는 사람이 있어도 늘지 않는다.
        for _ in 0..17 {
            tokio::time::sleep(seconds(1)).await;
            handle.knock();
        }
        assert!(handle.info().searching);
        tokio::time::sleep(seconds(2)).await;
        let info = handle.info();
        assert!(!info.searching && info.phase == Phase::Running && info.factions[1].opponent);

        // 그동안 상태는 달라질 때만 갔다.
        let got = drain(&mut queue);
        assert!(statuses(&got).count() <= 3, "{}", statuses(&got).count());
        assert!(no_tick_yet(&task, &got), "첫 틱은 한 간격 뒤다");
        task.abort();
    }

    /// 먼저 누른 사람이 끊겨 돌아오지 않으면 그때 컴퓨터와 시작한다. 그 판의 첫 틱도 한 간격 뒤다.
    #[tokio::test(start_paused = true)]
    async fn it_starts_without_the_one_who_stays_away() {
        let room = search_room(&[], Duration::from_secs(30));
        let (handle, task) = spawn(room, std::future::pending());
        let _host = press(&handle, HOST, String::new(), true).await;
        assert!(handle.send(Event::Leave { client: HOST }).await);
        let (mut queue, ..) = press(&handle, GUEST, String::new(), true).await;
        assert!(handle.send(Event::Start { client: GUEST }).await);
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert!(handle.info().searching, "곧 돌아올 수 있다");
        tokio::time::sleep(Duration::from_secs(3)).await;
        assert_eq!(handle.info().phase, Phase::Running);
        assert!(no_tick_yet(&task, &drain(&mut queue)));
        task.abort();
    }

    /// 상대를 찾다가 끊겨 3초 안에 돌아오지 않으면, 방은 누르기 전의 지도로 돌아간다.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_map_goes_back_when_the_one_who_searched_stays_away() {
        let room = search_room(&["first"], Duration::from_secs(3600));
        let (handle, task) = spawn(room, std::future::pending());
        let _host = press(&handle, HOST, String::new(), true).await;
        // `Welcome`은 요약보다 먼저 온다. 기다리지 않으면 누르기 전의 지도를 보고 벌써 돌아갔다고 여긴다.
        until(&handle, |info| info.scenario == "sample" && info.searching).await;
        assert!(handle.send(Event::Leave { client: HOST }).await);
        // 방이 제 일로 바뀌기를 기다린다: 여기서 말을 걸면 그 말이 지도를 바꾸게 할 수 있다.
        let back = until(&handle, |info| info.scenario == "first").await;
        assert!(!back.searching);
        task.abort();
    }

    /// 대전의 결과를 보던 사람이 막 끊긴 사이에 다른 사람이 나가면, 3초를 기다렸다가 누르기 전의 지도로 돌아간다.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_result_waits_three_seconds_for_who_reloads() {
        let mut room = search_room(&["first"], Duration::from_secs(3600));
        let mut queues = Vec::new();
        for client in [HOST, GUEST] {
            let (outbox, queue) = outbox::channel(OUTBOX_CAPACITY);
            queues.push(queue);
            room.handle(Event::Join {
                client,
                name: "a".into(),
                faction: "".into(),
                token: String::new(),
                beside: false,
                scenario: None,
                versus: true,
                outbox,
                dropped: oneshot::channel().0,
            });
            if room.map_wanted() {
                tokio::task::block_in_place(|| room.change_map()).unwrap();
            }
        }
        room.handle(Event::Command {
            client: HOST,
            seq: 1,
            order: Some(Order::Surrender),
        });
        tokio::task::block_in_place(|| room.tick()).unwrap();
        room.settle();

        let (handle, task) = spawn(room, std::future::pending());
        assert!(handle.send(Event::Leave { client: HOST }).await);
        let left = Instant::now();
        assert!(handle.send(Event::Quit { client: GUEST }).await);
        let next = until(&handle, |info| info.phase != Phase::Ended).await;
        assert_eq!(next.scenario, "first");
        assert!(left.elapsed() > RETURN_WAIT - Duration::from_millis(100));
        task.abort();
    }

    /// 대기실에서 답할 사람이 새로 고치는 동안 청은 남고, 3초가 지나도 아무도 없으면 돌려보낸다.
    #[tokio::test(start_paused = true)]
    async fn a_request_waits_three_seconds_for_who_answers() {
        let hour = Duration::from_secs(3600);
        let (handle, task) = spawn(open(None, hour), std::future::pending());
        let join = async |client, name: &str, beside| {
            let (outbox, queue) = outbox::channel(OUTBOX_CAPACITY);
            let event = Event::Join {
                client,
                name: name.into(),
                faction: "azure".into(),
                token: String::new(),
                beside,
                scenario: None,
                versus: false,
                outbox,
                dropped: oneshot::channel().0,
            };
            assert!(handle.send(event).await);
            queue
        };
        let _first = join(HOST, "ann", false).await;
        let mut asked = join(GUEST, "ben", true).await;
        let heard = |queue: &mut outbox::Queue| match queue.try_recv() {
            Ok(Outgoing::Error(error)) => Some(error.code),
            _ => None,
        };
        assert!(handle.send(Event::Leave { client: HOST }).await);
        tokio::time::sleep(Duration::from_millis(2900)).await;
        assert_eq!(heard(&mut asked), None);
        let _again = join(ClientId(3), "ann", false).await;
        tokio::time::sleep(Duration::from_millis(5000)).await;
        assert_eq!(heard(&mut asked), None, "돌아왔으니 답할 수 있다");
        let client = ClientId(3);
        assert!(handle.send(Event::Leave { client }).await);
        tokio::time::sleep(Duration::from_millis(2900)).await;
        assert_eq!(heard(&mut asked), None, "새로 기다린다");
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(heard(&mut asked), Some(ErrorCode::JoinRefused));
        task.abort();
    }

    /// 흐르는 판에서 거절당한 사람은 30초 뒤에 다시 청할 수 있다. 그동안 다시 청해도 더 길어지지 않는다.
    #[tokio::test(start_paused = true)]
    async fn who_was_turned_down_may_ask_again_after_thirty_seconds() {
        let hour = Duration::from_secs(3600);
        let (handle, task) = spawn(open(None, hour), std::future::pending());
        let join = async |client, name: &str, beside| {
            let (outbox, queue) = outbox::channel(OUTBOX_CAPACITY);
            let event = Event::Join {
                client,
                name: name.into(),
                faction: "azure".into(),
                token: String::new(),
                beside,
                scenario: None,
                versus: false,
                outbox,
                dropped: oneshot::channel().0,
            };
            assert!(handle.send(event).await);
            tokio::time::sleep(Duration::from_millis(10)).await;
            queue
        };
        let _first = join(HOST, "ann", false).await;
        assert!(handle.send(Event::Start { client: HOST }).await);
        let _asked = join(GUEST, "ben", true).await;
        let no = Event::AnswerJoin {
            client: HOST,
            request: 1,
            accept: false,
        };
        assert!(handle.send(no).await);
        let refused = |queue: &mut outbox::Queue| matches!(queue.try_recv(), Ok(Outgoing::Error(e)) if e.code == ErrorCode::JoinRefused);
        tokio::time::sleep(Duration::from_secs(15)).await;
        assert!(refused(&mut join(ClientId(3), "ben", true).await));
        tokio::time::sleep(Duration::from_millis(14_900)).await;
        assert!(refused(&mut join(ClientId(4), "ben", true).await));
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(!refused(&mut join(ClientId(5), "ben", true).await));
        task.abort();
    }

    /// 들어올 자리가 없는 사람이 거듭 말하는 동안 있는 것으로 보고, 6초 동안 말이 없으면 떠난 것으로 본다. 쏟아 말해도
    /// 방이 내보내는 것은 바뀔 때의 상태 하나씩이다.
    #[tokio::test(start_paused = true)]
    async fn a_newcomer_is_there_as_long_as_they_say_so() {
        let hour = Duration::from_secs(3600);
        let (handle, task) = spawn(open(None, hour), std::future::pending());
        let (outbox, mut queue) = outbox::channel(OUTBOX_CAPACITY);
        let join = Event::Join {
            client: HOST,
            name: "a".into(),
            faction: "azure".into(),
            token: String::new(),
            beside: false,
            scenario: None,
            versus: false,
            outbox,
            dropped: oneshot::channel().0,
        };
        assert!(handle.send(join).await);
        // 빈 나라를 상대가 맡아야 들어올 자리가 없다.
        let fill = Event::SetOpponents {
            client: HOST,
            fill: true,
        };
        assert!(handle.send(fill).await);
        assert!(handle.send(Event::Start { client: HOST }).await);
        let ms = Duration::from_millis;
        tokio::time::sleep(ms(10)).await;
        let mut told = || {
            let mut got = Vec::new();
            while let Ok(message) = queue.try_recv() {
                got.push(message);
            }
            statuses(&got).map(|s| s.newcomer).collect::<Vec<_>>()
        };
        assert!(!told().contains(&true));
        for _ in 0..500 {
            handle.knock();
            tokio::time::sleep(ms(20)).await; // 모두 10초
        }
        assert_eq!(told(), [true]);
        tokio::time::sleep(ms(4500)).await;
        assert!(told().is_empty());
        tokio::time::sleep(ms(1600)).await;
        assert_eq!(told(), [false]);
        handle.knock();
        tokio::time::sleep(ms(10)).await;
        assert_eq!(told(), [true], "다시 왔다");
        task.abort();
    }

    /// 쏟아 말해도 방은 1초에 한 번만 깬다.
    #[tokio::test(start_paused = true)]
    async fn a_flood_of_knocks_wakes_the_room_once_a_second() {
        let (inbox, _events) = mpsc::channel(1);
        let handle = RoomHandle::to(inbox, open(None, Duration::from_secs(1)).info());
        let mut knocks = handle.knocked.subscribe();
        let mut woken = 0;
        for _ in 0..1000 {
            handle.knock();
            if knocks.has_changed().unwrap() {
                knocks.borrow_and_update();
                woken += 1;
            }
            tokio::time::sleep(Duration::from_millis(5)).await; // 모두 5초
        }
        assert_eq!(woken, 5);
    }

    /// 기다리는 것은 3초다: 2.9초 만에 돌아오면 흐르고 있고, 3.1초면 멈춰 있다. 돌아왔다가 다시 나가면 앞의 기다림에
    /// 이어 세지 않고 새로 기다린다.
    ///
    /// 시계를 멈춰 두고 건너뛰므로 기계의 빠르기와 상관없다. 틱과 종료는 스레드가 여럿인 런타임에서만 돌아, 틱이 오지 않는 판을 끝내지 않고 버린다.
    #[tokio::test(start_paused = true)]
    async fn the_last_player_has_three_seconds_to_come_back() {
        let hour = Duration::from_secs(3600);
        let (handle, task) = spawn(open(None, hour), std::future::pending());
        // 들어가서 받은 마지막 상태가 멈춰 있는가.
        let join = async |client| {
            let (outbox, mut queue) = outbox::channel(OUTBOX_CAPACITY);
            let event = Event::Join {
                client,
                name: "a".into(),
                faction: "azure".into(),
                token: String::new(),
                beside: false,
                scenario: None,
                versus: false,
                outbox,
                dropped: oneshot::channel().0,
            };
            assert!(handle.send(event).await);
            tokio::time::sleep(Duration::from_millis(1)).await;
            let mut got = Vec::new();
            while let Ok(message) = queue.try_recv() {
                got.push(message);
            }
            let paused = statuses(&got).last().unwrap().paused.is_some();
            (queue, paused)
        };
        let (_first, _) = join(HOST).await;
        assert!(handle.send(Event::Start { client: HOST }).await);
        assert!(handle.send(Event::Leave { client: HOST }).await);
        tokio::time::sleep(Duration::from_millis(2900)).await;
        let (_second, paused) = join(GUEST).await;
        assert!(!paused);
        assert!(handle.send(Event::Leave { client: GUEST }).await);
        tokio::time::sleep(Duration::from_millis(2900)).await;
        let (_third, paused) = join(HOST).await;
        assert!(!paused, "앞의 기다림에 이어 세지 않는다");
        assert!(handle.send(Event::Leave { client: HOST }).await);
        tokio::time::sleep(Duration::from_millis(3100)).await;
        let (_fourth, paused) = join(GUEST).await;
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
