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
use tokio::sync::{mpsc, oneshot};
use tokio::time::timeout;

use crate::http::{Hosted, Server};
use crate::message::{ErrorCode, ErrorMessage, Outgoing};
use crate::room::{ClientId, Event, OUTBOX_CAPACITY};
use crate::wire::{error_message, server_message};

/// 첫 메시지(`Hello`)를 기다리는 시간.
const HELLO_TIMEOUT: Duration = Duration::from_secs(10);
/// 메시지 하나를 쓰는 데 기다리는 시간. 넘으면 연결이 죽은 것으로 본다.
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);
/// 서버가 ping을 보내는 간격.
const PING_INTERVAL: Duration = Duration::from_secs(20);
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

    let first = match timeout(HELLO_TIMEOUT, read_message(&mut receiver)).await {
        Ok(Ok(message)) => message,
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
    let (socket, mut queue) = tokio::select! {
        () = read_loop(receiver, hosted, client) => {
            // 클라이언트가 닫았거나 쫓겨났다. 방이 자리를 비우면 송신 큐가 닫히고, 쓰기는
            // 남은 것(쫓아낸 이유)을 쓴 뒤 끝난다.
            hosted.handle.send(Event::Leave { client }).await;
            writing.await
        }
        rest = &mut writing => {
            // 방이 이 접속을 끝냈거나 연결이 끊겼다. 읽기는 여기서 멈춘다(퓨처를 버린다).
            hosted.handle.send(Event::Leave { client }).await;
            rest
        }
    };
    // 클라이언트가 닫은 연결에는 더 쓸 수 없어, 보낼 것이 남아 있으면 쓰기가 먼저 끝난다. 그래도 방이 자리를
    // 비울 때까지(큐가 닫힐 때까지) 연결을 놓지 않는다. 연결이 닫힌 것을 본 클라이언트가 곧바로 물으면 그 자리는
    // 비어 있어야 한다(protocol.md §8).
    while queue.recv().await.is_some() {}
    drop(socket);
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

/// 메시지 하나를 읽는다. ping과 pong은 건너뛴다(pong은 라이브러리가 알아서 보낸다).
async fn read_message(receiver: &mut Receiver) -> Result<pb::ClientMessage, ReadError> {
    loop {
        let frame = match timeout(READ_TIMEOUT, receiver.next()).await {
            Ok(Some(Ok(frame))) => frame,
            // 끝났거나, 오류이거나, 너무 오래 조용했다.
            Ok(None | Some(Err(_))) | Err(_) => return Err(ReadError::Closed),
        };
        match frame {
            Message::Binary(bytes) => {
                let message = pb::ClientMessage::decode(bytes).map_err(|_| ReadError::Bad)?;
                return if message.msg.is_some() {
                    Ok(message)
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
    loop {
        let message = match read_message(&mut receiver).await {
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
            // 두 번째 `Hello`는 무시한다(옛 Go 서버와 같다). `read_message`가 빈 메시지는 거른다.
            Some(Msg::Hello(_)) | None => continue,
        };
        if !hosted.handle.send(event).await {
            return; // 방이 멈췄다
        }
    }
}

/// 송신 큐의 메시지를 연결에 쓴다. 큐가 닫히면(방이 이 접속을 끝냈으면) 남은 것을 다 쓰고,
/// 방이 큐 밖으로 알린 이유(느린 클라이언트)가 있으면 그것까지 쓴 뒤 연결을 닫는다.
///
/// 연결의 쓰는 쪽과 큐를 돌려준다. 쓰는 쪽을 버리면 연결이 끊기므로, 언제 버릴지는 부르는 쪽이 정한다.
async fn write_loop(
    mut sender: Sender,
    mut queue: mpsc::Receiver<Outgoing>,
    mut drop_reason: oneshot::Receiver<ErrorMessage>,
    static_data: Arc<pb::StaticData>,
) -> (Sender, mpsc::Receiver<Outgoing>) {
    let mut ping = tokio::time::interval(PING_INTERVAL);
    ping.tick().await; // 첫 tick은 바로 온다. 첫 ping은 한 간격 뒤에 보낸다.
    loop {
        tokio::select! {
            message = queue.recv() => {
                let Some(message) = message else { break };
                if !write(&mut sender, &server_message(&message, &static_data)).await {
                    return (sender, queue); // 연결이 죽었다
                }
            }
            _ = ping.tick() => {
                let sent = timeout(WRITE_TIMEOUT, sender.send(Message::Ping(Bytes::new()))).await;
                if !matches!(sent, Ok(Ok(()))) {
                    return (sender, queue);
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
    (sender, queue)
}

/// 와이어 메시지 하나를 바이너리 프레임 하나로 쓴다. 쓰지 못했으면(연결이 죽었거나 시간이
/// 지났으면) 거짓이다. 이미 끊긴 연결에 마지막 오류를 쓰는 곳에서는 결과를 보지 않는다.
async fn write(sender: &mut Sender, message: &pb::ServerMessage) -> bool {
    let bytes = message.encode_to_vec();
    let sent = timeout(WRITE_TIMEOUT, sender.send(Message::Binary(bytes.into()))).await;
    matches!(sent, Ok(Ok(())))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use tokio::net::TcpListener;
    use tokio::sync::watch;
    use tokio_tungstenite::tungstenite;

    use super::*;
    use crate::message::Phase;
    use crate::room::Info;
    use crate::room_loop::RoomHandle;

    /// 클라이언트가 닫은 뒤에 보낼 것이 남아 있어도, 방이 자리를 비우기 전에는 연결이 끊기지 않는다.
    #[tokio::test]
    async fn the_connection_of_who_left_outlives_their_place() {
        // 방 대신 테스트가 일을 받는다.
        let (inbox, mut events) = mpsc::channel(8);
        let (_, info) = watch::channel(Info {
            phase: Phase::Lobby,
            tick: 0,
            factions: Vec::new(),
        });
        let hosted = Hosted {
            handle: RoomHandle::to(inbox, info),
            static_data: Arc::default(),
        };
        let server = Arc::new(Server::new(BTreeMap::from([("m".to_string(), hosted)])));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}/ws", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, crate::http::router(server, None)).await });

        let (mut socket, _) = tokio_tungstenite::connect_async(url).await.unwrap();
        let hello = pb::ClientMessage {
            msg: Some(pb::client_message::Msg::Hello(pb::Hello {
                protocol_version: proto::PROTOCOL_VERSION,
                match_id: "m".into(),
                ..Default::default()
            })),
        };
        let hello = tungstenite::Message::Binary(hello.encode_to_vec().into());
        socket.send(hello).await.unwrap();
        let Some(Event::Join { outbox, .. }) = events.recv().await else {
            panic!("the first event is the join");
        };
        socket.close(None).await.unwrap();
        assert!(matches!(events.recv().await, Some(Event::Leave { .. })));

        // 방은 아직 앞선 일을 하고 있고, 그 결과를 이 참가자에게 보낸다.
        let late = ErrorMessage {
            code: ErrorCode::BadMessage,
            message: String::new(),
            fatal: false,
        };
        outbox.try_send(Outgoing::Error(late)).unwrap();
        let end = async { while let Some(Ok(_)) = socket.next().await {} };
        tokio::pin!(end);
        let early = timeout(Duration::from_millis(300), &mut end).await;
        assert!(
            early.is_err(),
            "the connection ended before the place was free"
        );
        drop(outbox); // 자리를 비운다
        timeout(Duration::from_secs(20), end).await.unwrap();
    }
}
