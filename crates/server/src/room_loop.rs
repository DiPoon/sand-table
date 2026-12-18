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

use persist::PersistError;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::Instant;

use crate::room::{Event, Info, Room};
use crate::seat;

/// 방의 받은편지함의 크기. 가득 차면 세션이 자리가 날 때까지 기다린다. 그동안 그 세션은
/// 클라이언트의 메시지를 더 읽지 않으므로, 너무 빨리 보내는 클라이언트가 방의 메모리를
/// 늘리지 못한다.
const INBOX_CAPACITY: usize = 256;

/// 세션이 방에 말하는 통로. 복제해서 세션마다 하나씩 쥔다.
#[derive(Debug, Clone)]
pub struct RoomHandle {
    inbox: mpsc::Sender<Event>,
    info: watch::Receiver<Info>,
}

impl RoomHandle {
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
    let mut failure = None;
    loop {
        // 막 시작했거나 복구한 판의 상대를 앉힌다. 끊긴 상대도 다시 앉힌다.
        seat::fill(&mut room, &seats);
        room.settle();
        let running = room.is_running();
        tokio::select! {
            () = &mut shutdown => break,
            event = events.recv() => {
                // 핸들이 모두 사라졌다: 서버가 끝나는 중이다.
                let Some(event) = event else { break };
                let interval = room.interval();
                room.handle(event);
                let written = if room.rematch_wanted() {
                    tokio::task::block_in_place(|| room.rematch())
                } else if room.limit_unsaved() {
                    tokio::task::block_in_place(|| room.save_time_limit())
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
            () = tokio::time::sleep_until(next_tick), if running => {
                let started = Instant::now();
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
