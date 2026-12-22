//! 접속 하나(세션): WebSocket으로 받은 메시지를 방의 일로 바꾸고, 방이 보낸 메시지를
//! WebSocket으로 보낸다(protocol.md §2, §7).
//!
//! 세션은 둘로 나뉘어 동시에 돈다.
//! - 읽기: 클라이언트의 메시지를 읽어 방에 보낸다(`read_loop`).
//! - 쓰기: 방이 송신 큐에 넣은 메시지를 클라이언트에 쓴다(`write_loop`). 연결에 쓰는
//!   곳은 여기 하나뿐이다.
//!
//! 방은 송신 큐를 버리는 것으로 "이 접속은 끝났다"를 알린다. 쓰기는 큐에 남은 것을 다 쓴
//! 뒤 연결을 닫는다.

use std::sync::Arc;
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::ws::{CloseFrame, Message, WebSocket, close_code};
use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use prost::Message as _;
use proto::convert::order_from_message;
use proto::pb;
use tokio::sync::{Semaphore, mpsc, oneshot};
use tokio::time::{MissedTickBehavior, timeout};

use crate::http::{Hosted, Server, read_limit};
use crate::message::{ErrorCode, ErrorMessage, Outgoing};
use crate::room::{ClientId, Event, MOST_KEPT, OUTBOX_CAPACITY};
use crate::shelf::Kept;
use crate::wire::{error_message, server_message};

/// 첫 메시지(`Hello`)를 기다리는 시간.
const HELLO_TIMEOUT: Duration = Duration::from_secs(10);
/// 메시지 하나를 쓰는 데 기다리는 시간. 넘으면 연결이 죽은 것으로 본다.
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);
/// 서버가 ping을 보내는 간격. 그때마다 `Alive`도 보낸다: 브라우저의 코드는 ping을 보지 못한다.
const PING_INTERVAL: Duration = Duration::from_secs(1);
/// 클라이언트에게서 이만큼 아무것도(pong 포함) 오지 않으면 조용하다고 방에 알린다. 끊지는 않는다: 느린 망에서 큰 스냅샷에
/// ping이 밀려도 이만큼은 조용할 수 있다.
const QUIET_AFTER: Duration = Duration::from_secs(5);
/// 클라이언트에게서 아무것도(pong 포함) 오지 않으면 연결이 죽은 것으로 보는 시간.
/// 브라우저는 ping마다 pong을 보내므로, 살아 있는 연결은 이보다 자주 무언가를 보낸다.
const READ_TIMEOUT: Duration = Duration::from_secs(50);

/// 읽기가 메시지를 얻지 못한 이유.
enum ReadError {
    /// 연결이 닫혔거나 끊겼다.
    Closed,
    /// 해석할 수 없는 메시지(디코딩 실패, 텍스트 프레임, 빈 `oneof`).
    Bad,
}

type Sender = SplitSink<WebSocket, Message>;
type Receiver = SplitStream<WebSocket>;

/// WebSocket 접속 하나를 끝까지 다룬다.
pub async fn run(socket: WebSocket, server: Arc<Server>) {
    // 읽는 쪽과 쓰는 쪽을 나눠 따로 쥔다. 둘이 동시에 기다릴 수 있다.
    let (mut sender, mut receiver) = socket.split();

    let first = match timeout(HELLO_TIMEOUT, read_message(&mut receiver, None)).await {
        Ok(Ok((message, _))) => message,
        Ok(Err(ReadError::Bad)) => {
            return refuse(&mut sender, ErrorCode::BadMessage, "malformed message").await;
        }
        // 닫혔거나 시간이 지났다. 알릴 것이 없다.
        Ok(Err(ReadError::Closed)) | Err(_) => return,
    };
    let Some(pb::client_message::Msg::Hello(hello)) = first.msg else {
        return refuse(
            &mut sender,
            ErrorCode::NotJoined,
            "the first message must be Hello",
        )
        .await;
    };
    if hello.protocol_version != proto::PROTOCOL_VERSION {
        return refuse(
            &mut sender,
            ErrorCode::UnsupportedVersion,
            "unsupported protocol version",
        )
        .await;
    }
    let Some(hosted) = server.rooms.get(&hello.match_id) else {
        return refuse(&mut sender, ErrorCode::UnknownMatch, "unknown match").await;
    };

    let client = server.new_client_id();
    let (outbox, queue) = mpsc::channel(OUTBOX_CAPACITY);
    let (dropped, drop_reason) = oneshot::channel();
    let join = Event::Join {
        client,
        name: hello.player_name,
        faction: hello.faction,
        token: hello.session_token,
        outbox,
        dropped,
    };
    if !hosted.handle.send(join).await {
        return; // 방이 멈췄다
    }

    let writing = write_loop(sender, queue, drop_reason, Arc::clone(&hosted.static_data));
    tokio::pin!(writing);
    tokio::select! {
        () = read_loop(receiver, hosted, client) => {
            // 클라이언트가 닫았거나 쫓겨났다. 방이 자리를 비우면 송신 큐가 닫히고, 쓰기는
            // 남은 것(쫓아낸 이유)을 쓴 뒤 끝난다.
            hosted.handle.send(Event::Leave { client }).await;
            writing.await;
        }
        () = &mut writing => {
            // 방이 이 접속을 끝냈거나 연결이 끊겼다. 읽기는 여기서 멈춘다(퓨처를 버린다).
            hosted.handle.send(Event::Leave { client }).await;
        }
    }
}

/// `Hello` 전의 거부: 오류를 보내고 연결을 닫는다.
async fn refuse(sender: &mut Sender, code: ErrorCode, message: &str) {
    let error = pb::ServerMessage {
        msg: Some(pb::server_message::Msg::Error(error_message(
            &ErrorMessage {
                code,
                message: message.into(),
                fatal: true,
            },
        ))),
    };
    // 이미 끊긴 연결이면 보내지 못할 뿐이다.
    write(sender, &error).await;
    let close = CloseFrame {
        code: close_code::POLICY,
        reason: message.into(),
    };
    let _ = timeout(WRITE_TIMEOUT, sender.send(Message::Close(Some(close)))).await;
}

/// 프레임 하나를 기다린다. 그동안 조용하면 `seat`의 방에 알리고, 다시 소식이 오면 그것도 알린다.
async fn next_frame(
    receiver: &mut Receiver,
    seat: Option<(&Hosted, ClientId)>,
) -> Result<Message, ReadError> {
    let tell = async |quiet| {
        if let Some((hosted, client)) = seat {
            hosted.handle.send(Event::Quiet { client, quiet }).await;
        }
    };
    let frame = match timeout(QUIET_AFTER, receiver.next()).await {
        Ok(frame) => frame,
        Err(_) => {
            tell(true).await;
            let frame = timeout(READ_TIMEOUT - QUIET_AFTER, receiver.next()).await;
            // 너무 오래 조용했으면 끊는다.
            let frame = frame.map_err(|_| ReadError::Closed)?;
            tell(false).await;
            frame
        }
    };
    // 끝났거나 오류다.
    frame.and_then(Result::ok).ok_or(ReadError::Closed)
}

/// 메시지 하나와 그 크기(바이트)를 읽는다. ping과 pong은 건너뛴다(pong은 라이브러리가 알아서 보낸다). `seat`는 앉은
/// 방과 접속이다. 앉기 전이면 `None`이다.
async fn read_message(
    receiver: &mut Receiver,
    seat: Option<(&Hosted, ClientId)>,
) -> Result<(pb::ClientMessage, usize), ReadError> {
    loop {
        let frame = next_frame(receiver, seat).await?;
        match frame {
            Message::Binary(bytes) => {
                let size = bytes.len();
                let message = pb::ClientMessage::decode(bytes).map_err(|_| ReadError::Bad)?;
                return if message.msg.is_some() {
                    Ok((message, size))
                } else {
                    Err(ReadError::Bad)
                };
            }
            Message::Text(_) => return Err(ReadError::Bad),
            Message::Ping(_) | Message::Pong(_) => {}
            Message::Close(_) => return Err(ReadError::Closed),
        }
    }
}

/// `Hello` 뒤의 메시지를 방의 일로 바꿔 보낸다. 연결이 닫히거나 해석할 수 없는 메시지가
/// 오면 끝난다. 후자는 `BAD_MESSAGE`로 쫓아내 달라고 방에 보낸 뒤 끝난다.
async fn read_loop(mut receiver: Receiver, hosted: &Hosted, client: ClientId) {
    use pb::client_message::Msg;
    let most = read_limit(hosted.static_data.provinces.len());
    // 방이 앞의 계획을 맡을 때까지 다음 것을 보내지 않는다. 방에 쌓이는 것은 접속마다 하나까지다.
    let slots = Arc::new(Semaphore::new(1));
    loop {
        let message = match read_message(&mut receiver, Some((hosted, client))).await {
            // 너무 큰 것은 읽을 수 없는 것과 같이 다룬다.
            Ok((message, size)) => match &message.msg {
                Some(Msg::KeepPlans(keep)) if keep.plans.len() <= MOST_KEPT => Ok(message),
                Some(Msg::KeepPlans(_)) => Err(ReadError::Bad),
                _ if size <= most => Ok(message),
                _ => Err(ReadError::Bad),
            },
            Err(e) => Err(e),
        };
        let message = match message {
            Ok(message) => message,
            Err(ReadError::Closed) => return,
            Err(ReadError::Bad) => {
                let error = ErrorMessage {
                    code: ErrorCode::BadMessage,
                    message: "malformed message".into(),
                    fatal: true,
                };
                hosted.handle.send(Event::Kick { client, error }).await;
                return;
            }
        };
        let event = match message.msg {
            Some(Msg::Command(command)) => Event::Command {
                client,
                seq: command.client_seq,
                order: order_from_message(&command),
            },
            Some(Msg::StartMatch(_)) => Event::Start { client },
            Some(Msg::SetPause(pb::SetPause { paused })) => Event::SetPause { client, paused },
            Some(Msg::SetSpeed(pb::SetSpeed { speed })) => Event::SetSpeed { client, speed },
            Some(Msg::SetOpponents(pb::SetOpponents { fill })) => {
                Event::SetOpponents { client, fill }
            }
            Some(Msg::Rematch(_)) => Event::Rematch { client },
            Some(Msg::SetTimeLimit(pb::SetTimeLimit { ticks })) => {
                Event::SetTimeLimit { client, ticks }
            }
            Some(Msg::KeepPlans(pb::KeepPlans { serial, plans })) => {
                let slot = Arc::clone(&slots).acquire_owned().await;
                let plans = plans.into();
                Event::Keep {
                    client,
                    kept: Kept { serial, plans },
                    slot: Some(slot.expect("닫지 않는 세마포어다")),
                }
            }
            // 두 번째 `Hello`는 무시한다(옛 Go 서버와 같다). `read_message`가 빈 메시지는 거른다.
            Some(Msg::Hello(_)) | None => continue,
        };
        let said = Event::Said {
            match_key: message.match_key,
            event: Box::new(event),
        };
        if !hosted.handle.send(said).await {
            return; // 방이 멈췄다
        }
    }
}

/// 송신 큐의 메시지를 연결에 쓴다. 큐가 닫히면(방이 이 접속을 끝냈으면) 남은 것을 다 쓰고,
/// 방이 큐 밖으로 알린 이유(느린 클라이언트)가 있으면 그것까지 쓴 뒤 연결을 닫는다.
async fn write_loop(
    mut sender: Sender,
    mut queue: mpsc::Receiver<Outgoing>,
    mut drop_reason: oneshot::Receiver<ErrorMessage>,
    static_data: Arc<pb::StaticData>,
) {
    let mut ping = tokio::time::interval(PING_INTERVAL);
    ping.set_missed_tick_behavior(MissedTickBehavior::Delay); // 쓰기가 밀렸다고 ping을 몰아 보내지 않는다
    ping.tick().await; // 첫 tick은 바로 온다. 첫 ping은 한 간격 뒤에 보낸다.
    loop {
        tokio::select! {
            message = queue.recv() => {
                let Some(message) = message else { break };
                if !write(&mut sender, &server_message(&message, &static_data)).await {
                    return; // 연결이 죽었다
                }
            }
            _ = ping.tick() => {
                let sent = timeout(WRITE_TIMEOUT, sender.send(Message::Ping(Bytes::new()))).await;
                if !matches!(sent, Ok(Ok(()))) {
                    return;
                }
                let alive = pb::server_message::Msg::Alive(pb::Alive {});
                if !write(&mut sender, &pb::ServerMessage { msg: Some(alive) }).await {
                    return;
                }
            }
        }
    }
    // 큐가 가득 차 끊긴 접속은 그 이유를 여기서야 알 수 있다. 큐에 자리가 없었다.
    if let Ok(error) = drop_reason.try_recv() {
        let message = pb::ServerMessage {
            msg: Some(pb::server_message::Msg::Error(error_message(&error))),
        };
        write(&mut sender, &message).await;
    }
    let _ = timeout(WRITE_TIMEOUT, sender.send(Message::Close(None))).await;
}

/// 와이어 메시지 하나를 바이너리 프레임 하나로 쓴다. 쓰지 못했으면(연결이 죽었거나 시간이
/// 지났으면) 거짓이다. 이미 끊긴 연결에 마지막 오류를 쓰는 곳에서는 결과를 보지 않는다.
async fn write(sender: &mut Sender, message: &pb::ServerMessage) -> bool {
    let bytes = message.encode_to_vec();
    let sent = timeout(WRITE_TIMEOUT, sender.send(Message::Binary(bytes.into()))).await;
    matches!(sent, Ok(Ok(())))
}
