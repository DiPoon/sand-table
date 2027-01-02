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
use tokio::sync::{Semaphore, oneshot};
use tokio::time::{MissedTickBehavior, timeout};

use crate::crew::SeatId;
use crate::http::{Hosted, Server, read_limit};
use crate::message::{ErrorCode, ErrorMessage, Outgoing};
use crate::outbox::{self, OUTBOX_CAPACITY, Queue};
use crate::room::{ClientId, Event, MOST_KEPT};
use crate::shelf::Kept;
use crate::wire::{error_message, handed_from_message, server_message};

/// 첫 메시지(`Hello`)를 기다리는 시간.
const HELLO_TIMEOUT: Duration = Duration::from_secs(10);
/// `Hello`의 가장 큰 크기(바이트). 이름 셋과 토큰 하나다.
const MOST_HELLO: usize = 4 << 10;
/// 참가자의 이름의 가장 긴 길이(글자). 이름은 방의 상태마다 모두에게 가므로, 길면 남의 망을 채운다. 기본 화면의 입력
/// 칸(`client/src/ui/join.ts`)과 같다.
const MOST_NAME: usize = 32;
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

/// `Welcome`을 쓴 다음에 보내는 ping의 내용. pong은 ping의 내용을 그대로 돌려주고 연결은 보낸 차례를 지키므로,
/// 이것이 돌아오면 `Welcome`도 닿은 것이다. 브라우저는 밀린 ping 가운데 마지막 것에만 답해도 되므로, 그 뒤의
/// ping에 모두 싣는다.
///
/// 이 뒤에는 마지막으로 쓴 `HandedOver`의 번호(u32, 리틀 엔디언)와, 1초마다 가는 ping인지(1이면 그렇다)를 붙인다([`mark_after`]).
const WELCOMED: &[u8] = b"welcomed";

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
        Ok(Ok((message, size))) if size <= MOST_HELLO => message,
        Ok(Ok(_) | Err(ReadError::Bad)) => {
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
    // 자르지 않고 거부한다. 자르면 남에게 보이는 이름이 적은 것과 다른데 적은 사람은 모른다.
    if hello.player_name.chars().count() > MOST_NAME {
        let message = format!("a player name has at most {MOST_NAME} characters");
        return refuse(&mut sender, ErrorCode::BadMessage, &message).await;
    }
    let Some(hosted) = server.rooms.get(&hello.match_id) else {
        return refuse(&mut sender, ErrorCode::UnknownMatch, "unknown match").await;
    };

    let client = server.new_client_id();
    let (outbox, queue) = outbox::channel(OUTBOX_CAPACITY);
    let (dropped, drop_reason) = oneshot::channel();
    let join = Event::Join {
        client,
        name: hello.player_name,
        faction: hello.faction.into(),
        token: hello.session_token,
        beside: hello.beside,
        scenario: (!hello.scenario.is_empty()).then(|| hello.scenario.into()),
        versus: hello.versus,
        outbox,
        dropped,
    };
    if !hosted.handle.send(join).await {
        return; // 방이 멈췄다
    }

    let most = read_limit(server.maps.most_provinces());
    let writing = write_loop(sender, queue, drop_reason);
    tokio::pin!(writing);
    let (socket, mut queue) = tokio::select! {
        () = read_loop(receiver, hosted, client, most) => {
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
            // 연결이 닫힌 것은 소식이 아니다. 소식이라고 하면 방은 그 사람이 돌아왔다가 나간 것으로 안다.
            // 나간다는 말도 그렇다.
            if matches!(&frame, Some(Ok(message)) if !is_goodbye(message)) {
                tell(false).await;
            }
            frame
        }
    };
    // 끝났거나 오류다.
    frame.and_then(Result::ok).ok_or(ReadError::Closed)
}

/// 연결을 끝내는 말인가: 닫는 프레임이나 `LeaveMatch`.
fn is_goodbye(frame: &Message) -> bool {
    match frame {
        Message::Close(_) => true,
        Message::Binary(bytes) => matches!(
            pb::ClientMessage::decode(bytes.clone()),
            Ok(pb::ClientMessage {
                msg: Some(pb::client_message::Msg::LeaveMatch(_)),
                ..
            })
        ),
        _ => false,
    }
}

/// 메시지 하나와 그 크기(바이트)를 읽는다. ping은 건너뛴다(pong은 라이브러리가 알아서 보낸다). `Welcome` 뒤의
/// ping에 대한 pong은 방에 알린다([`mark_after`]). `seat`는 앉은 방과 접속이다. 앉기 전이면 `None`이다.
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
            Message::Pong(told) => {
                if let Some((hosted, client)) = seat
                    && let Some((nth, regular)) = heard_in(&told)
                {
                    hosted.handle.send(Event::Welcomed { client }).await;
                    if nth > 0 {
                        let heard = Event::HeardHandOver {
                            client,
                            nth,
                            regular,
                        };
                        hosted.handle.send(heard).await;
                    }
                }
            }
            Message::Ping(_) => {}
            Message::Close(_) => return Err(ReadError::Closed),
        }
    }
}

/// `Hello` 뒤의 메시지를 방의 일로 바꿔 보낸다. 연결이 닫히거나 해석할 수 없는 메시지가
/// 오면 끝난다(`most`는 계획이 아닌 메시지의 가장 큰 크기다). 후자는 `BAD_MESSAGE`로 쫓아내 달라고 방에 보낸 뒤 끝난다.
async fn read_loop(mut receiver: Receiver, hosted: &Hosted, client: ClientId, most: usize) {
    use pb::client_message::Msg;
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
            Some(Msg::SetReading(pb::SetReading { reading })) => {
                Event::SetReading { client, reading }
            }
            Some(Msg::SetSpeed(pb::SetSpeed { speed })) => Event::SetSpeed { client, speed },
            Some(Msg::SetOpponents(pb::SetOpponents { fill })) => {
                Event::SetOpponents { client, fill }
            }
            // 지도를 고르는 말은 판의 무엇도 가리키지 않으므로 이것도 담지 않는다. 앞에 고른 지도가 아직 화면에 닿지 않았을 때
            // 다시 고른 것도 들어야, 마지막에 고른 지도가 된다.
            Some(Msg::SetScenario(pb::SetScenario { scenario })) => {
                let event = Event::SetScenario { client, scenario };
                if !hosted.handle.send(event).await {
                    return; // 방이 멈췄다
                }
                continue;
            }
            Some(Msg::TakeFaction(pb::TakeFaction { faction })) => {
                Event::TakeFaction { client, faction }
            }
            Some(Msg::Rematch(_)) => Event::Rematch { client },
            Some(Msg::EndMatch(_)) => Event::Stop { client },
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
            // 없는 자리나 빈 것을 적은 말은 넘길 것이 없는 말이다.
            Some(Msg::HandOver(pb::HandOver { what, seat })) => {
                let to = u8::try_from(seat).ok().and_then(SeatId::new);
                let (Some(what), Some(to)) = (what, to) else {
                    continue;
                };
                let what = handed_from_message(&what);
                Event::HandOver { client, what, to }
            }
            Some(Msg::AppointPersonnel(pb::AppointPersonnel { seat })) => Event::Appoint {
                client,
                seat: u8::try_from(seat).ok().and_then(SeatId::new),
            },
            Some(Msg::RemovePartner(pb::RemovePartner { seat })) => {
                let Some(seat) = u8::try_from(seat).ok().and_then(SeatId::new) else {
                    continue;
                };
                Event::RemovePartner { client, seat }
            }
            Some(Msg::AnswerJoin(pb::AnswerJoin { request, accept })) => Event::AnswerJoin {
                client,
                request,
                accept,
            },
            // 어느 판에서든 나가는 것은 나가는 것이라 `Said`에 담지 않는다. 남은 것은 연결을 닫는 일뿐이다.
            Some(Msg::LeaveMatch(_)) => {
                hosted.handle.send(Event::Quit { client }).await;
                return;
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
/// 방이 큐 밖으로 알린 이유(느린 클라이언트, 자리를 넘김)가 있으면 그것까지 쓴 뒤 연결을 닫는다.
///
/// 연결의 쓰는 쪽과 큐를 돌려준다. 쓰는 쪽을 버리면 연결이 끊기므로, 언제 버릴지는 부르는 쪽이 정한다.
async fn write_loop(
    mut sender: Sender,
    mut queue: Queue,
    mut drop_reason: oneshot::Receiver<ErrorMessage>,
) -> (Sender, Queue) {
    let mut ping = tokio::time::interval(PING_INTERVAL);
    ping.set_missed_tick_behavior(MissedTickBehavior::Delay); // 쓰기가 밀렸다고 ping을 몰아 보내지 않는다
    ping.tick().await; // 첫 tick은 바로 온다. 첫 ping은 한 간격 뒤에 보낸다.
    let mut handed = None; // `Welcome` 앞에는 없다
    loop {
        tokio::select! {
            message = queue.recv() => {
                let Some(message) = message else { break };
                if !write(&mut sender, &server_message(&message)).await {
                    return (sender, queue); // 연결이 죽었다
                }
                match message {
                    Outgoing::Welcome { .. } => handed = Some(0),
                    Outgoing::HandedOver { nth, .. } => handed = Some(nth),
                    _ => continue,
                }
                // 닿은 것을 되도록 일찍 알려고 다음 ping의 때를 기다리지 않는다.
                if !write_ping(&mut sender, mark_after(handed, false)).await {
                    return (sender, queue);
                }
            }
            _ = ping.tick() => {
                if !write_ping(&mut sender, mark_after(handed, true)).await {
                    return (sender, queue);
                }
                let alive = pb::server_message::Msg::Alive(pb::Alive {});
                if !write(&mut sender, &pb::ServerMessage { msg: Some(alive) }).await {
                    return (sender, queue);
                }
            }
        }
    }
    // 큐가 가득 차 끊긴 접속과 다른 연결에 자리를 넘긴 접속은 그 이유를 여기서야 안다.
    if let Ok(error) = drop_reason.try_recv() {
        let message = pb::ServerMessage {
            msg: Some(pb::server_message::Msg::Error(error_message(&error))),
        };
        write(&mut sender, &message).await;
    }
    let _ = timeout(WRITE_TIMEOUT, sender.send(Message::Close(None))).await;
    (sender, queue)
}

/// `Welcome`과 `handed`번째까지의 `HandedOver`를 쓴 뒤의 ping에 싣는 것. `Welcome` 앞이면 비어 있다. `regular`는 1초마다
/// 가는 ping인가다.
fn mark_after(handed: Option<u32>, regular: bool) -> Bytes {
    let Some(handed) = handed else {
        return Bytes::new();
    };
    [WELCOMED, &handed.to_le_bytes(), &[u8::from(regular)]]
        .concat()
        .into()
}

/// 이 pong이 [`mark_after`]에 대한 것이면, 거기 실었던 번호와 1초마다 가는 ping이었는지. `Welcome` 앞의 ping에 대한 것이면
/// `None`이다.
fn heard_in(pong: &[u8]) -> Option<(u32, bool)> {
    let (regular, handed) = pong.strip_prefix(WELCOMED)?.split_last()?;
    Some((u32::from_le_bytes(handed.try_into().ok()?), *regular == 1))
}

/// ping을 쓴다. 쓰지 못했으면 거짓이다.
async fn write_ping(sender: &mut Sender, mark: Bytes) -> bool {
    let sent = timeout(WRITE_TIMEOUT, sender.send(Message::Ping(mark))).await;
    matches!(sent, Ok(Ok(())))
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
    use tokio::sync::{mpsc, watch};
    use tokio_tungstenite::tungstenite;

    use super::*;
    use crate::maps::Maps;
    use crate::message::Phase;
    use crate::room::Info;
    use crate::room_loop::RoomHandle;

    /// 방 하나를 둔 서버를 띄우고 그 주소를 돌려준다. 방 대신 테스트가 `inbox`로 온 일을 받는다.
    async fn serve(inbox: mpsc::Sender<Event>) -> String {
        let (_, info) = watch::channel(Info {
            match_key: String::new(),
            scenario: String::new(),
            time_limit: None,
            fill: true,
            searching: false,
            phase: Phase::Lobby,
            tick: 0,
            host: None,
            factions: Vec::new(),
        });
        let maps = Maps::only(sim::testkit::grid(2, 2, 1, 1), Vec::new());
        let hosted = Hosted {
            handle: RoomHandle::to(inbox, info),
        };
        let server = Arc::new(Server::new(
            BTreeMap::from([("m".to_string(), hosted)]),
            maps,
        ));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}/ws", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, crate::http::router(server, None)).await });
        url
    }

    fn hello() -> tungstenite::Message {
        let hello = pb::ClientMessage {
            msg: Some(pb::client_message::Msg::Hello(pb::Hello {
                protocol_version: proto::PROTOCOL_VERSION,
                match_id: "m".into(),
                ..Default::default()
            })),
            ..Default::default()
        };
        tungstenite::Message::Binary(hello.encode_to_vec().into())
    }

    /// `Welcome`을 쓰기 전의 ping에도 pong이 온다. 그것은 `Welcome`이 닿았다는 말이 아니다.
    #[tokio::test]
    async fn an_answer_from_before_the_welcome_does_not_say_that_it_came() {
        let (inbox, mut events) = mpsc::channel(8);
        let (mut socket, _) = tokio_tungstenite::connect_async(serve(inbox).await)
            .await
            .unwrap();
        socket.send(hello()).await.unwrap();
        // 방이 바빠 아직 `Welcome`을 넣지 않았다. 큐를 쥐고 있는 동안 연결은 살아 있다.
        let Some(Event::Join { outbox: _queue, .. }) = events.recv().await else {
            panic!("the first event is the join");
        };
        let mut pings = 0;
        while pings < 2 {
            if socket.next().await.unwrap().unwrap().is_ping() {
                pings += 1; // 다음 것을 읽을 때 pong이 나간다
            }
        }
        // 서버는 이것을 pong 다음에 읽는다. 나갔다는 말이 먼저 오면 pong으로는 아무것도 알리지 않은 것이다.
        socket.close(None).await.unwrap();
        assert!(matches!(events.recv().await, Some(Event::Leave { .. })));
    }

    /// 클라이언트가 닫은 뒤에 보낼 것이 남아 있어도, 방이 자리를 비우기 전에는 연결이 끊기지 않는다.
    #[tokio::test]
    async fn the_connection_of_who_left_outlives_their_place() {
        let (inbox, mut events) = mpsc::channel(8);
        let (mut socket, _) = tokio_tungstenite::connect_async(serve(inbox).await)
            .await
            .unwrap();
        socket.send(hello()).await.unwrap();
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
        outbox.send(Outgoing::Error(late)).unwrap();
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

    /// 조용하던 연결이 닫히면 나간 것뿐이다. 그 앞에 다시 소식이 왔다고 하지 않는다. 무엇이라도 말하면 소식이다.
    #[tokio::test]
    async fn the_end_of_a_silent_connection_is_no_news_of_it() {
        /// 조용해진 다음에 하는 일.
        #[derive(Debug, Clone, Copy, PartialEq)]
        enum Then {
            Speaks,
            Leaves,
            Closes,
            IsCut,
        }
        let after = async |then: Then| {
            let (inbox, mut events) = mpsc::channel(8);
            let (mut socket, _) = tokio_tungstenite::connect_async(serve(inbox).await)
                .await
                .unwrap();
            socket.send(hello()).await.unwrap();
            let Some(Event::Join { outbox: _queue, .. }) = events.recv().await else {
                panic!("the first event is the join");
            };
            // 읽지 않으므로 ping에 답하지 않는다.
            assert!(matches!(
                events.recv().await,
                Some(Event::Quiet { quiet: true, .. })
            ));
            match then {
                Then::Speaks => {
                    let pong = tungstenite::Message::Pong(Bytes::new());
                    socket.send(pong).await.unwrap();
                }
                Then::Leaves => {
                    let leave = pb::ClientMessage {
                        msg: Some(pb::client_message::Msg::LeaveMatch(pb::LeaveMatch {})),
                        ..Default::default()
                    };
                    let leave = tungstenite::Message::Binary(leave.encode_to_vec().into());
                    socket.send(leave).await.unwrap();
                }
                Then::Closes => socket.close(None).await.unwrap(),
                Then::IsCut => drop(socket),
            }
            events.recv().await
        };
        let (speaks, leaves, closes, cut) = tokio::join!(
            after(Then::Speaks),
            after(Then::Leaves),
            after(Then::Closes),
            after(Then::IsCut)
        );
        assert!(matches!(leaves, Some(Event::Quit { .. })), "{leaves:?}");
        assert!(matches!(speaks, Some(Event::Quiet { quiet: false, .. })));
        assert!(matches!(closes, Some(Event::Leave { .. })), "{closes:?}");
        assert!(matches!(cut, Some(Event::Leave { .. })), "{cut:?}");
    }
}
