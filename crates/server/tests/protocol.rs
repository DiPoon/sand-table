//! 프로토콜을 실제 WebSocket으로 확인한다(protocol.md): 접속과 재접속, 대기실, 명령,
//! 안개, 델타 동기화, 오류 코드, 해석할 수 없는 메시지, 종료할 때의 스냅샷과 복구, HTTP.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

use std::collections::{BTreeMap, BTreeSet};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use prost::Message as _;
use proto::convert::{delta_from_message, static_data, view_from_message};
use proto::pb;
use server::http::{FactionInfo, Hosted, MatchInfo, Server, router};
use server::room::{Room, RoomConfig};
use server::room_loop::{self, Stopped};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};
use view::View;

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

fn sample_world() -> sim::World {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    data::load(&data, "sample").unwrap()
}

/// 방 하나를 연 서버.
struct TestServer {
    addr: SocketAddr,
    stop: Option<oneshot::Sender<()>>,
    room: JoinHandle<Stopped>,
}

impl TestServer {
    async fn start(config: RoomConfig, web: Option<&Path>) -> TestServer {
        let static_data = Arc::new(static_data(&config.world));
        let room = tokio::task::block_in_place(|| Room::open(config)).unwrap();
        let (stop, stopped) = oneshot::channel::<()>();
        let (handle, room) = room_loop::spawn(room, async {
            let _ = stopped.await;
        });
        let mut rooms = BTreeMap::new();
        rooms.insert(
            "m".to_string(),
            Hosted {
                handle,
                static_data,
            },
        );
        let app = router(Arc::new(Server::new(rooms)), web);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await });
        TestServer {
            addr,
            stop: Some(stop),
            room,
        }
    }

    fn url(&self) -> String {
        format!("ws://{}/ws", self.addr)
    }

    /// 방을 멈추고 멈춘 방을 돌려받는다. HTTP는 계속 답한다.
    async fn stop_room(&mut self) -> Room {
        self.stop.take().unwrap().send(()).unwrap();
        let (room, result) = (&mut self.room).await.unwrap();
        result.unwrap();
        room
    }

    async fn match_info(&self, id: &str) -> (u16, Option<MatchInfo>, Option<String>) {
        get(self.addr, &format!("/api/match?id={id}")).await.json()
    }
}

/// 아주 작은 HTTP/1.1 GET. 테스트가 보는 것은 상태 코드, 헤더 몇 개, 본문뿐이다.
struct HttpResponse {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

impl HttpResponse {
    fn header(&self, name: &str) -> Option<String> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.clone())
    }

    fn json(self) -> (u16, Option<MatchInfo>, Option<String>) {
        let content_type = self.header("content-type");
        let body = (self.status == 200).then(|| serde_json::from_str(&self.body).unwrap());
        (self.status, body, content_type)
    }
}

async fn get(addr: SocketAddr, path: &str) -> HttpResponse {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let request = format!("GET {path} HTTP/1.1\r\nHost: test\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.unwrap();
    let text = String::from_utf8_lossy(&raw).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").unwrap();
    let mut lines = head.lines();
    let status = lines
        .next()
        .unwrap()
        .split(' ')
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let headers = lines
        .filter_map(|l| l.split_once(": "))
        .map(|(n, v)| (n.to_string(), v.to_string()))
        .collect();
    // 본문이 조각(chunked)으로 오면 첫 조각만 본다. JSON 응답은 한 조각이다.
    let body = match head
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked")
    {
        true => body.split("\r\n").nth(1).unwrap_or("").to_string(),
        false => body.to_string(),
    };
    HttpResponse {
        status,
        headers,
        body,
    }
}

/// 테스트의 참가자 하나: 받은 것으로 뷰를 따라간다.
struct Player {
    socket: Socket,
    token: String,
    faction: u32,
    static_data: Option<pb::StaticData>,
    pending: Vec<pb::Command>,
    view: Option<View>,
    status: Option<pb::MatchStatus>,
    results: BTreeMap<u32, pb::CommandResult>,
    /// 받은 오류: (코드, `fatal`). `fatal`이면 서버가 연결을 닫는다(protocol.md §3).
    errors: Vec<(pb::ErrorCode, bool)>,
    battles: BTreeSet<usize>,
    closed: bool,
}

fn client_message(msg: pb::client_message::Msg) -> Message {
    Message::Binary(pb::ClientMessage { msg: Some(msg) }.encode_to_vec().into())
}

fn order(seq: u32, order: &sim::Order) -> Message {
    client_message(pb::client_message::Msg::Command(pb::Command {
        client_seq: seq,
        cmd: Some(proto::convert::order_message(order)),
    }))
}

fn move_order(seq: u32, division: u32, destination: u32) -> Message {
    client_message(pb::client_message::Msg::Command(pb::Command {
        client_seq: seq,
        cmd: Some(pb::command::Cmd::MoveDivision(pb::MoveDivision {
            division_id: division,
            destination,
            append: false,
        })),
    }))
}

impl Player {
    async fn dial(url: &str, faction: &str, token: &str) -> Player {
        let (mut socket, _) = tokio_tungstenite::connect_async(url).await.unwrap();
        let hello = pb::Hello {
            protocol_version: proto::PROTOCOL_VERSION,
            match_id: "m".into(),
            faction: faction.into(),
            player_name: faction.into(),
            session_token: token.into(),
        };
        socket
            .send(client_message(pb::client_message::Msg::Hello(hello)))
            .await
            .unwrap();
        Player {
            socket,
            token: String::new(),
            faction: 0,
            static_data: None,
            pending: Vec::new(),
            view: None,
            status: None,
            results: BTreeMap::new(),
            errors: Vec::new(),
            battles: BTreeSet::new(),
            closed: false,
        }
    }

    async fn send(&mut self, message: Message) {
        self.socket.send(message).await.unwrap();
    }

    /// `done`이 참이 될 때까지 받는다.
    async fn pump(&mut self, what: &str, done: impl Fn(&Player) -> bool) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
        while !done(self) {
            let frame = tokio::time::timeout_at(deadline, self.socket.next())
                .await
                .unwrap_or_else(|_| panic!("waiting for {what}: timed out"));
            let bytes = match frame {
                Some(Ok(Message::Binary(bytes))) => bytes,
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => {
                    self.closed = true;
                    assert!(done(self), "waiting for {what}: the connection closed");
                    return;
                }
                Some(Ok(_)) => continue,
            };
            self.receive(pb::ServerMessage::decode(bytes).unwrap());
        }
    }

    fn receive(&mut self, message: pb::ServerMessage) {
        use pb::server_message::Msg;
        match message.msg.unwrap() {
            Msg::Welcome(welcome) => {
                self.token = welcome.session_token;
                self.faction = welcome.faction_id;
                self.static_data = welcome.r#static;
                self.pending = welcome.pending_army_commands;
                self.status = welcome.status;
            }
            Msg::Snapshot(snapshot) => self.view = Some(view_from_message(&snapshot).unwrap()),
            Msg::Delta(delta) => {
                let delta = delta_from_message(&delta).unwrap();
                let view = self.view.as_mut().unwrap();
                assert_eq!(delta.tick, view.tick + 1, "a delta skipped a tick");
                assert!(
                    delta.fits(view),
                    "the delta names a province outside the view"
                );
                view.apply(&delta);
                for (i, p) in view.provinces.iter().enumerate() {
                    if p.in_battle {
                        self.battles.insert(i);
                    }
                }
            }
            Msg::CommandResult(result) => {
                self.results.insert(result.client_seq, result);
            }
            Msg::MatchStatus(status) => self.status = Some(status),
            Msg::Error(error) => self
                .errors
                .push((pb::ErrorCode::try_from(error.code).unwrap(), error.fatal)),
        }
    }

    async fn result(&mut self, seq: u32) -> pb::CommandResult {
        self.pump("a command result", |p| p.results.contains_key(&seq))
            .await;
        self.results[&seq]
    }

    fn province(&self, key: &str) -> u32 {
        let provinces = &self.static_data.as_ref().unwrap().provinces;
        let index = provinces.iter().position(|p| p.key == key).unwrap();
        u32::try_from(index).unwrap()
    }

    fn tick(&self) -> u64 {
        self.view.as_ref().map_or(0, |v| v.tick)
    }

    fn phase(&self) -> pb::MatchPhase {
        pb::MatchPhase::try_from(self.status.as_ref().unwrap().phase).unwrap()
    }
}

fn faction_info(key: &str, name: &str, player: Option<&str>) -> FactionInfo {
    FactionInfo {
        key: key.into(),
        name: name.into(),
        taken: player.is_some(),
        player: player.map(Into::into),
    }
}

fn config(dir: Option<PathBuf>, speeds: Vec<Duration>) -> RoomConfig {
    RoomConfig {
        id: "m".into(),
        world: sample_world(),
        seed: 42,
        dir,
        hash_interval: 24,
        snapshot_interval: 120,
        speeds,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_whole_match_over_the_wire() {
    let dir = tempfile::tempdir().unwrap();
    let speeds = vec![Duration::from_millis(2), Duration::from_millis(1)];
    let mut server = TestServer::start(config(Some(dir.path().to_path_buf()), speeds), None).await;
    let url = server.url();

    // 아무도 들어오기 전: 빈 진영들.
    let mut want = MatchInfo {
        id: "m".into(),
        phase: "LOBBY".into(),
        tick: 0,
        factions: vec![
            faction_info("azure", "Azure League", None),
            faction_info("crimson", "Crimson Pact", None),
        ],
    };
    let (status, info, content_type) = server.match_info("m").await;
    assert_eq!((status, info.as_ref()), (200, Some(&want)));
    assert_eq!(content_type.as_deref(), Some("application/json"));
    let response = get(server.addr, "/api/match?id=m").await;
    assert_eq!(
        response.header("cache-control").as_deref(),
        Some("no-store")
    );
    assert_eq!(server.match_info("nope").await.0, 404);

    // 들어온다. 먼저 들어온 쪽이 호스트다.
    let mut a = Player::dial(&url, "azure", "").await;
    a.pump("snapshot", |p| p.view.is_some()).await;
    let mut b = Player::dial(&url, "crimson", "").await;
    b.pump("snapshot", |p| p.view.is_some()).await;
    assert_eq!(a.phase(), pb::MatchPhase::Lobby);
    want.factions = vec![
        faction_info("azure", "Azure League", Some("azure")),
        faction_info("crimson", "Crimson Pact", Some("crimson")),
    ];
    assert_eq!(server.match_info("m").await.1, Some(want));

    // 안개: azure는 자기 사단 4개와 경계의 crimson 사단 3개를 보고, 뒤쪽의 하나는 보지 못한다.
    let view = a.view.as_ref().unwrap();
    assert_eq!(view.divisions.len(), 7);
    assert!(view.divisions.iter().all(|d| d.id.0 != 8));
    assert!(
        view.divisions
            .iter()
            .filter(|d| d.faction.get() != 1)
            .all(|d| d.own.is_none())
    );
    // 허브의 재고는 자기 것만 온다(economy.md §10). 샘플의 허브는 4분의 1이 차 있다.
    let stock = |key: &str| {
        let province = &view.provinces[usize::try_from(a.province(key)).unwrap()];
        (province.hub, province.own.map(|own| own.stock))
    };
    assert_eq!(stock("p02"), (2, Some(1_000_000)));
    assert_eq!(stock("p15"), (2, None));

    // 잡힌 진영에는 토큰 없이 들어갈 수 없다.
    let mut c = Player::dial(&url, "azure", "").await;
    c.pump("a refusal", |p| !p.errors.is_empty()).await;
    assert_eq!(c.errors[0], (pb::ErrorCode::FactionTaken, true));

    // 대기실의 규칙.
    let p10 = a.province("p10");
    a.send(move_order(1, 2, p10)).await;
    assert_eq!(
        a.result(1).await.reason,
        i32::from(pb::RejectReason::MatchNotStarted)
    );
    b.send(client_message(pb::client_message::Msg::StartMatch(
        pb::StartMatch {},
    )))
    .await;
    b.pump("NOT_HOST", |p| !p.errors.is_empty()).await;
    assert_eq!(b.errors[0], (pb::ErrorCode::NotHost, false));
    b.send(client_message(pb::client_message::Msg::SetSpeed(
        pb::SetSpeed { speed: 9 },
    )))
    .await;
    b.pump("NOT_HOST", |p| p.errors.len() == 2).await;
    assert_eq!(b.errors[1], (pb::ErrorCode::NotHost, false));
    a.send(client_message(pb::client_message::Msg::SetSpeed(
        pb::SetSpeed { speed: 9 },
    )))
    .await;
    a.pump("INVALID_SPEED", |p| !p.errors.is_empty()).await;
    assert_eq!(a.errors[0], (pb::ErrorCode::InvalidSpeed, false));
    a.send(client_message(pb::client_message::Msg::StartMatch(
        pb::StartMatch {},
    )))
    .await;
    a.pump("running", |p| p.phase() == pb::MatchPhase::Running)
        .await;
    assert_eq!(server.match_info("m").await.1.unwrap().phase, "RUNNING");

    // 명령: 공격 하나, 남의 사단에 내린 명령 하나, 해석할 수 없는 명령 하나.
    a.send(move_order(2, 2, p10)).await;
    let accepted = a.result(2).await;
    assert_eq!(accepted.status, i32::from(pb::CommandStatus::Accepted));
    assert!(accepted.apply_tick > 0);
    a.send(move_order(3, 5, p10)).await;
    assert_eq!(
        a.result(3).await.reason,
        i32::from(pb::RejectReason::NotYourDivision)
    );
    a.send(client_message(pb::client_message::Msg::Command(
        pb::Command {
            client_seq: 4,
            cmd: None,
        },
    )))
    .await;
    assert_eq!(
        a.result(4).await.reason,
        i32::from(pb::RejectReason::Malformed)
    );
    let p14 = b.province("p14");
    b.send(move_order(1, 8, p14)).await;
    assert_eq!(
        b.result(1).await.status,
        i32::from(pb::CommandStatus::Accepted)
    );

    // 양쪽이 각자의 델타로 p10의 전투를 본다.
    let p10 = usize::try_from(p10).unwrap();
    a.pump("the battle, seen by azure", |p| p.battles.contains(&p10))
        .await;
    b.pump("the battle, seen by crimson", |p| p.battles.contains(&p10))
        .await;
    a.pump("tick 300", |p| p.tick() >= 300).await;

    // 일시정지한 뒤, 델타로 만든 뷰가 새 접속의 스냅샷과 같은지 본다.
    a.send(client_message(pb::client_message::Msg::SetPause(
        pb::SetPause { paused: true },
    )))
    .await;
    a.pump("paused", |p| p.status.as_ref().unwrap().paused)
        .await;
    b.pump("paused", |p| {
        let status = p.status.as_ref().unwrap();
        status.paused && p.tick() == status.tick
    })
    .await;
    assert_eq!(a.tick(), a.status.as_ref().unwrap().tick);
    let mut fresh_players = Vec::new();
    for old in [&mut a, &mut b] {
        let key = if old.faction == 1 { "azure" } else { "crimson" };
        // 토큰으로 다시 들어가 옛 연결을 바꾼다.
        let mut fresh = Player::dial(&url, key, &old.token).await;
        fresh.pump("snapshot", |p| p.view.is_some()).await;
        assert_eq!(
            old.view, fresh.view,
            "{key}: the view made of deltas differs from a fresh snapshot"
        );
        // 옛 연결은 닫힌다.
        old.pump("the old connection closes", |p| p.closed).await;
        fresh_players.push(fresh);
    }

    // 멈춘 뒤: 처음부터 다시 돌린 것과 복구한 것이 같은 상태에 닿는다.
    let room = server.stop_room().await;
    let (tick, hash) = (room.state().tick, room.state().hash());
    for player in &mut fresh_players {
        player.pump("SERVER_SHUTDOWN", |p| p.closed).await;
        assert_eq!(player.errors, [(pb::ErrorCode::ServerShutdown, true)]);
    }
    let (status, info, _) = server.match_info("m").await;
    assert_eq!((status, info.unwrap().tick), (200, tick));

    let report = persist::verify_dir(sample_world(), dir.path()).unwrap();
    assert_eq!((report.last_tick, report.final_hash), (tick, hash));
    assert!(report.snapshots > 0 && report.hashes > 0);

    let recovered = tokio::task::block_in_place(|| {
        Room::open(config(
            Some(dir.path().to_path_buf()),
            vec![Duration::from_secs(1)],
        ))
    })
    .unwrap();
    assert_eq!(
        (recovered.state().tick, recovered.state().hash()),
        (tick, hash)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn operations_over_the_wire() {
    use sim::{ArmyId, Mission, Order, ProvinceId, Task, Wait};
    let dir = tempfile::tempdir().unwrap();
    let speeds = vec![Duration::from_millis(2)];
    let mut server = TestServer::start(config(Some(dir.path().to_path_buf()), speeds), None).await;
    let url = server.url();
    let mut a = Player::dial(&url, "azure", "").await;
    a.pump("snapshot", |p| p.view.is_some()).await;
    let mut b = Player::dial(&url, "crimson", "").await;
    b.pump("snapshot", |p| p.view.is_some()).await;
    // 군은 자기 진영의 것만 온다. 지휘관 목록은 정적 데이터에 있다.
    let armies = |p: &Player| -> Vec<u32> {
        p.view
            .as_ref()
            .unwrap()
            .armies
            .iter()
            .map(|a| a.id.0)
            .collect()
    };
    assert_eq!((armies(&a), armies(&b)), (vec![1], vec![2]));
    assert_eq!(a.static_data.as_ref().unwrap().commanders.len(), 3);
    assert_eq!(a.static_data.as_ref().unwrap().max_queued, 3);

    let keys: Vec<String> = a
        .static_data
        .as_ref()
        .unwrap()
        .provinces
        .iter()
        .map(|p| p.key.clone())
        .collect();
    let id =
        |key: &str| ProvinceId(u32::try_from(keys.iter().position(|k| k == key).unwrap()).unwrap());
    let line = |names: &[&str]| names.iter().map(|k| id(k)).collect::<Vec<_>>();
    // 시작하기 전에는 받지 않는다(지금의 방).
    let world = sample_world();
    let destroy = |key| {
        Task::destroy(
            &world,
            &world.initial_control,
            sim::FactionId::from_index(0),
            id(key),
        )
        .unwrap()
    };
    let queue = |order_id, task| Order::Queue {
        order_id,
        army: ArmyId(1),
        task,
    };
    let front = queue(1, Task::Front(id("p05")));
    a.send(order(1, &front)).await;
    assert_eq!(
        a.result(1).await.reason,
        i32::from(pb::RejectReason::MatchNotStarted)
    );
    a.send(client_message(pb::client_message::Msg::StartMatch(
        pb::StartMatch {},
    )))
    .await;
    a.pump("running", |p| p.phase() == pb::MatchPhase::Running)
        .await;

    // 남의 군에는 내릴 수 없다.
    let theirs = Order::Start { army: ArmyId(2) };
    a.send(order(2, &theirs)).await;
    assert_eq!(
        a.result(2).await.reason,
        i32::from(pb::RejectReason::NotYourArmy)
    );

    // 같은 틱의 선행 입력은 대기열을 바꾼다. 임무의 대상은 현재 통제권으로 정한다.
    a.pump("tick 10", |p| p.tick() >= 10).await;
    let pause = |paused| client_message(pb::client_message::Msg::SetPause(pb::SetPause { paused }));
    a.send(pause(true)).await;
    a.pump("paused", |p| p.status.as_ref().unwrap().paused)
        .await;
    let paused_at = a.tick();
    let start = Order::Start { army: ArmyId(1) };
    a.send(order(3, &start)).await;
    assert_eq!(
        a.result(3).await.reason,
        i32::from(pb::RejectReason::NoObjective)
    );
    a.send(order(4, &queue(1, Task::Front(id("p09"))))).await;
    assert_eq!(
        a.result(4).await.reason,
        i32::from(pb::RejectReason::InvalidLine)
    );
    let mut orders = vec![
        front.clone(),
        queue(2, destroy("p09")),
        queue(3, Task::Front(id("p08"))),
        queue(4, destroy("p10")),
    ];
    for (seq, o) in (5..).zip(&orders) {
        a.send(order(seq, o)).await;
        let result = a.result(seq).await;
        assert_eq!(
            result.status,
            i32::from(pb::CommandStatus::Accepted),
            "{o:?}"
        );
        assert_eq!(result.apply_tick, paused_at + 1);
    }
    // 현재 명령 하나와 후속 명령 셋. 마지막 명령을 점령으로 바꾸면 추가할 수 없다.
    a.send(order(9, &front)).await;
    assert_eq!(
        a.result(9).await.reason,
        i32::from(pb::RejectReason::PlanFull)
    );
    let area = line(&["p09", "p10"]);
    let replace = Order::Replace {
        army: ArmyId(1),
        order_id: 4,
        task: Task::Occupy(area.clone()),
    };
    a.send(order(10, &replace)).await;
    assert_eq!(
        a.result(10).await.status,
        i32::from(pb::CommandStatus::Accepted)
    );
    orders.push(replace);
    a.send(order(11, &front)).await;
    assert_eq!(
        a.result(11).await.reason,
        i32::from(pb::RejectReason::Persistent)
    );
    assert!(a.view.as_ref().unwrap().armies[0].queue.is_empty());
    // 일시정지 중 재접속해도 적용 전 계획만 따로 온다. 상대에게는 노출하지 않는다.
    let mut other = Player::dial(&url, "crimson", &b.token).await;
    other.pump("other snapshot", |p| p.view.is_some()).await;
    assert!(other.pending.is_empty());
    let mut b = other;
    let mut fresh = Player::dial(&url, "azure", &a.token).await;
    fresh.pump("pending snapshot", |p| p.view.is_some()).await;
    assert_eq!(fresh.view, a.view);
    assert_eq!(fresh.pending.len(), orders.len());
    assert!(fresh.pending.iter().all(|cmd| cmd.client_seq == 0));
    let restored = fresh
        .pending
        .iter()
        .map(|cmd| proto::convert::order_from_message(cmd).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(restored, orders);
    let mut a = fresh;
    a.send(pause(false)).await;
    a.pump("the front", |p| {
        !p.view.as_ref().unwrap().armies[0].queue.is_empty()
    })
    .await;
    assert_eq!(a.tick(), paused_at + 1);
    let army = &a.view.as_ref().unwrap().armies[0];
    let front = Mission::Front(vec![
        (id("p05"), id("p09")),
        (id("p06"), id("p10")),
        (id("p07"), id("p12")),
        (id("p08"), id("p12")),
    ]);
    // 샘플은 수도가 없다. 호수 p11을 제외한 적 영토 전체가 포위 지역이다.
    let pocket = Mission::Pocket(line(&["p09", "p10", "p12", "p13", "p14", "p15", "p16"]));
    assert_eq!(
        army.queue,
        [front.clone(), pocket, front, Mission::Occupy(area.clone())]
    );
    assert!(!army.running);
    assert_eq!(army.wait, Some(Wait::Start));

    // 개시 전에는 이동하거나 공격하지 않는다. 재접속하면 같은 대기열이 온다.
    a.pump("waiting for start", |p| p.tick() >= paused_at + 10)
        .await;
    a.send(pause(true)).await;
    a.pump("paused again", |p| p.status.as_ref().unwrap().paused)
        .await;
    assert_eq!(a.view.as_ref().unwrap().armies[0].wait, Some(Wait::Start));
    assert!(a.battles.is_empty());
    let mut fresh = Player::dial(&url, "azure", &a.token).await;
    fresh
        .pump("snapshot of waiting plan", |p| p.view.is_some())
        .await;
    assert_eq!(fresh.view, a.view);
    assert!(fresh.pending.is_empty());
    let mut a = fresh;

    // 기존 전선과 예약을 지우고 같은 틱에 점령 명령을 등록해 개시한다.
    for (seq, cmd) in [
        (12, Order::CancelOrders { army: ArmyId(1) }),
        (13, queue(5, Task::Occupy(area))),
    ] {
        a.send(order(seq, &cmd)).await;
        assert_eq!(
            a.result(seq).await.status,
            i32::from(pb::CommandStatus::Accepted)
        );
    }
    a.send(order(14, &start)).await;
    let accepted = a.result(14).await;
    assert_eq!(accepted.status, i32::from(pb::CommandStatus::Accepted));
    a.send(pause(false)).await;
    a.pump("the running plan", |p| {
        p.view.as_ref().unwrap().armies[0].running
    })
    .await;
    let ready = a.view.as_ref().unwrap().armies[0].ready_tick;
    assert_eq!(ready, accepted.apply_tick + 4);
    // 사단은 지연이 끝난 뒤 선택한 땅으로 간다. 자리와 계획 보너스는 자기 사단에만 있다.
    a.pump("posts on the selected ground", |p| {
        p.view
            .as_ref()
            .unwrap()
            .divisions
            .iter()
            .filter_map(|d| d.own.as_ref())
            .any(|own| own.post.is_some_and(|q| q == id("p09") || q == id("p10")))
    })
    .await;
    assert!(a.tick() >= ready);
    b.pump("tick 200", |p| p.tick() >= 200).await;
    for d in &b.view.as_ref().unwrap().divisions {
        if d.faction.get() == 1 {
            assert!(d.own.is_none(), "crimson sees no azure post or planning");
        }
    }
    assert_eq!(armies(&b), vec![2], "crimson never sees the azure army");

    // 작전을 중지해도 대기열은 남는다.
    a.send(order(15, &Order::Stop { army: ArmyId(1) })).await;
    assert_eq!(
        a.result(15).await.status,
        i32::from(pb::CommandStatus::Accepted)
    );
    a.pump("stopped operation", |p| {
        p.view.as_ref().unwrap().armies[0].wait == Some(Wait::Paused)
    })
    .await;
    let stopped = &a.view.as_ref().unwrap().armies[0];
    assert!(!stopped.running);
    assert_eq!(stopped.queue, [Mission::Occupy(line(&["p09", "p10"]))]);

    // 방을 다시 열면 군과 작전 대기열이 그대로다. 리플레이 검증도 통과한다.
    let room = server.stop_room().await;
    let (tick, hash) = (room.state().tick, room.state().hash());
    let armies_before = room.state().armies.clone();
    let report = persist::verify_dir(sample_world(), dir.path()).unwrap();
    assert_eq!((report.last_tick, report.final_hash), (tick, hash));
    let recovered = tokio::task::block_in_place(|| {
        Room::open(config(
            Some(dir.path().to_path_buf()),
            vec![Duration::from_secs(1)],
        ))
    })
    .unwrap();
    assert_eq!(
        (recovered.state().tick, recovered.state().hash()),
        (tick, hash)
    );
    assert_eq!(recovered.state().armies, armies_before);
}

/// 확정된 야전군을 대상으로 일시정지 중에 접수한 전선과 수동 분담을 복원한다.
/// 해체한 야전군은 델타로도 표시가 바뀌며, 상대에게는 편성 자체가 보이지 않는다.
#[tokio::test(flavor = "multi_thread")]
async fn field_army_sectors_remain_private_across_reconnection() {
    use sim::{ArmyId, Order, ProvinceId, Task};

    let mut server = TestServer::start(config(None, vec![Duration::from_millis(5)]), None).await;
    let url = server.url();
    let mut player = Player::dial(&url, "azure", "").await;
    player.pump("snapshot", |p| p.view.is_some()).await;
    player
        .send(client_message(pb::client_message::Msg::StartMatch(
            pb::StartMatch {},
        )))
        .await;
    player
        .pump("running", |p| p.phase() == pb::MatchPhase::Running)
        .await;
    let corps = ArmyId(1);
    player
        .send(order(1, &Order::CreateField { army: corps }))
        .await;
    assert_eq!(
        player.result(1).await.status,
        i32::from(pb::CommandStatus::Accepted)
    );
    player
        .pump("field army", |p| {
            p.view.as_ref().unwrap().armies[0].parent.is_some()
        })
        .await;
    let army = player.view.as_ref().unwrap().armies[0].parent.unwrap();
    let pause = |paused| client_message(pb::client_message::Msg::SetPause(pb::SetPause { paused }));
    player.send(pause(true)).await;
    player
        .pump("paused", |p| p.status.as_ref().unwrap().paused)
        .await;
    let province = ProvinceId(player.province("p05"));
    let pin = |corps| Order::AssignSector {
        army,
        province,
        corps: Some(corps),
    };
    player.send(order(2, &pin(ArmyId(2)))).await;
    assert_eq!(
        player.result(2).await.reason,
        i32::from(pb::RejectReason::InvalidFormation)
    );
    let pending = [
        Order::Queue {
            army,
            order_id: 1,
            task: Task::Front(province),
        },
        pin(corps),
        Order::Start { army },
    ];
    for (seq, cmd) in (3..).zip(&pending) {
        player.send(order(seq, cmd)).await;
        assert_eq!(
            player.result(seq).await.status,
            i32::from(pb::CommandStatus::Accepted)
        );
    }
    let mut enemy = Player::dial(&url, "crimson", "").await;
    enemy.pump("other faction", |p| p.view.is_some()).await;
    assert!(enemy.pending.is_empty());
    let mut fresh = Player::dial(&url, "azure", &player.token).await;
    fresh.pump("pending sectors", |p| p.view.is_some()).await;
    let restored: Vec<_> = fresh
        .pending
        .iter()
        .map(|cmd| proto::convert::order_from_message(cmd).unwrap())
        .collect();
    assert_eq!(restored, pending);
    fresh.send(pause(false)).await;
    fresh
        .pump("assigned sectors", |p| {
            p.view
                .as_ref()
                .unwrap()
                .armies
                .iter()
                .any(|a| a.id == army && a.sectors.contains(&(province, corps)))
        })
        .await;
    let field = fresh
        .view
        .as_ref()
        .unwrap()
        .armies
        .iter()
        .find(|a| a.id == army)
        .unwrap();
    assert!(field.field && !field.dissolved && field.running);
    assert_eq!(field.pins, [(province, corps)]);
    fresh.send(order(6, &Order::DisbandField { army })).await;
    assert_eq!(
        fresh.result(6).await.status,
        i32::from(pb::CommandStatus::Accepted)
    );
    fresh
        .pump("disbanded", |p| {
            p.view
                .as_ref()
                .unwrap()
                .armies
                .iter()
                .any(|a| a.id == army && a.dissolved)
        })
        .await;
    assert!(fresh.view.as_ref().unwrap().armies[0].parent.is_none());
    enemy
        .pump("other faction after disband", |p| p.tick() >= fresh.tick())
        .await;
    assert!(
        enemy
            .view
            .as_ref()
            .unwrap()
            .armies
            .iter()
            .all(|a| a.id == ArmyId(2))
    );
    server.stop_room().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_that_cannot_be_read_ends_the_connection() {
    let server = TestServer::start(config(None, vec![Duration::from_secs(1)]), None).await;
    let mut a = Player::dial(&server.url(), "azure", "").await;
    a.pump("snapshot", |p| p.view.is_some()).await;
    // 들어온 뒤에 텍스트 프레임은 ClientMessage가 아니다.
    a.send(Message::Text("hello?".into())).await;
    a.pump("BAD_MESSAGE", |p| p.closed).await;
    assert_eq!(a.errors, [(pb::ErrorCode::BadMessage, true)]);
    // 진영이 다시 빈다. 방은 연결을 끊은 뒤 일을 마칠 때 요약을 올리므로, 끊긴 것을 본
    // 직후의 요약은 한 박자 늦을 수 있다. 잠깐 동안 다시 묻는다.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let info = server.match_info("m").await.1.unwrap();
        if !info.factions[0].taken {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "azure is still taken"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// `Hello` 전의 거부: 버전, 방, 첫 메시지.
#[tokio::test(flavor = "multi_thread")]
async fn refusals_before_joining() {
    let server = TestServer::start(config(None, vec![Duration::from_secs(1)]), None).await;
    let url = server.url();
    let hello = |version, match_id: &str| {
        client_message(pb::client_message::Msg::Hello(pb::Hello {
            protocol_version: version,
            match_id: match_id.into(),
            faction: "azure".into(),
            player_name: "x".into(),
            session_token: String::new(),
        }))
    };
    let cases = [
        (hello(4, "m"), pb::ErrorCode::UnsupportedVersion),
        (hello(5, "m"), pb::ErrorCode::UnsupportedVersion),
        (hello(99, "m"), pb::ErrorCode::UnsupportedVersion),
        (
            hello(proto::PROTOCOL_VERSION, "nope"),
            pb::ErrorCode::UnknownMatch,
        ),
        (
            client_message(pb::client_message::Msg::StartMatch(pb::StartMatch {})),
            pb::ErrorCode::NotJoined,
        ),
        (
            Message::Binary(vec![0xff, 0xff].into()),
            pb::ErrorCode::BadMessage,
        ),
    ];
    for (first, code) in cases {
        let (socket, _) = tokio_tungstenite::connect_async(url.as_str())
            .await
            .unwrap();
        let mut player = Player {
            socket,
            token: String::new(),
            faction: 0,
            static_data: None,
            pending: Vec::new(),
            view: None,
            status: None,
            results: BTreeMap::new(),
            errors: Vec::new(),
            battles: BTreeSet::new(),
            closed: false,
        };
        player.send(first).await;
        player.pump("the refusal", |p| p.closed).await;
        assert_eq!(player.errors, [(code, true)]);
    }
    // 진영 이름이 틀리면 Hello 뒤에 방이 거부한다.
    let mut player = Player::dial(&url, "nobody", "").await;
    player.pump("the refusal", |p| p.closed).await;
    assert_eq!(player.errors, [(pb::ErrorCode::UnknownFaction, true)]);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_web_client_is_served_when_its_directory_exists() {
    let web = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(web.path().join("assets")).unwrap();
    std::fs::write(web.path().join("index.html"), "<!doctype html>").unwrap();
    std::fs::write(web.path().join("assets/index-abc123.js"), "1").unwrap();
    let server =
        TestServer::start(config(None, vec![Duration::from_secs(1)]), Some(web.path())).await;
    // 페이지는 매번 다시 확인하고, 해시가 붙은 파일은 그러지 않는다.
    for (path, cache) in [("/", Some("no-cache")), ("/assets/index-abc123.js", None)] {
        let response = get(server.addr, path).await;
        assert_eq!(response.status, 200, "{path}");
        assert_eq!(response.header("cache-control").as_deref(), cache, "{path}");
    }

    // 디렉토리가 없으면 페이지는 없지만 API는 답한다.
    let missing = web.path().join("missing");
    let server =
        TestServer::start(config(None, vec![Duration::from_secs(1)]), Some(&missing)).await;
    assert_eq!(get(server.addr, "/").await.status, 404);
    assert_eq!(server.match_info("m").await.0, 200);
}

/// 실제 WebSocket 프레임을 만들어 둔 뒤 점령으로 대기열과 섬멸 대상이 바뀐 후 전송한다.
/// 벽시계의 지연 대신 뷰에서 통제권 변경을 확인하므로 실행 환경의 속도와 무관하다.
#[tokio::test(flavor = "multi_thread")]
async fn delayed_edits_and_destruction_orders_keep_the_original_intent() {
    use sim::testkit::{add_army, add_division, grid};
    use sim::{ArmyId, FactionId, Mission, Order, ProvinceId as P, Task, Wait};
    let us = FactionId::from_index(0);
    let enemy = FactionId::from_index(1);
    // 1은 아군이 점령하고, 6과 12는 적군이 점령한다.
    // 5는 적 수도 8과 이어진다. 11은 적 13~16과 합쳐지며 포위 상태는 유지된다.
    let mut world = grid(17, 1, 2, 0);
    world.initial_control.fill(Some(enemy));
    for i in [0, 2, 3, 4, 6, 9, 10, 12] {
        world.initial_control[i] = Some(us);
    }
    world.factions[1].capital = Some(P(8));
    for name in ["A", "B", "C"] {
        add_army(&mut world, 0, name);
    }
    add_division(&mut world, 0, 0, None);
    add_division(&mut world, 1, 7, None);
    add_division(&mut world, 1, 13, None);
    let destroy = |i| Task::destroy(&world, &world.initial_control, us, P(i)).unwrap();
    let mut server = TestServer::start(
        RoomConfig {
            world: world.clone(),
            ..config(None, vec![Duration::from_millis(5)])
        },
        None,
    )
    .await;
    let mut a = Player::dial(&server.url(), "f1", "").await;
    a.pump("first snapshot", |p| p.view.is_some()).await;
    let mut b = Player::dial(&server.url(), "f2", "").await;
    b.pump("second snapshot", |p| p.view.is_some()).await;
    a.send(client_message(pb::client_message::Msg::StartMatch(
        pb::StartMatch {},
    )))
    .await;
    a.pump("start", |p| p.phase() == pb::MatchPhase::Running)
        .await;

    let queue = |id, order_id, task| Order::Queue {
        army: ArmyId(id),
        order_id,
        task,
    };
    let edit = |id, order_id, task| Order::Replace {
        army: ArmyId(id),
        order_id,
        task,
    };
    // 첫 임무가 각각 완료, 실패하는 두 군단. 같은 종류의 명령도 구분해야 한다.
    for (id, seed) in [(1, 1), (2, 5)] {
        for (n, task) in (1..).zip([destroy(seed), Task::Front(P(4)), Task::Occupy(vec![P(8)])]) {
            let seq = id * 10 + n;
            a.send(order(seq, &queue(id, u64::from(n), task))).await;
            assert_eq!(a.result(seq).await.status(), pb::CommandStatus::Accepted);
        }
        a.send(order(id * 10 + 4, &Order::Start { army: ArmyId(id) }))
            .await;
    }
    a.pump("three orders", |p| {
        p.view.as_ref().unwrap().armies[1].running
    })
    .await;
    let before = &a.view.as_ref().unwrap().armies;
    let mut delayed = vec![];
    for (id, army) in (1..).zip(before).take(2) {
        assert_eq!(army.order_ids, [1, 2, 3]);
        delayed.push(order(id, &edit(id, army.order_ids[1], Task::Front(P(9)))));
        delayed.push(order(
            2 + id,
            &edit(id, army.order_ids[0], Task::Front(P(4))),
        ));
    }
    for (seq, point) in [(5, 5), (6, 6), (7, 1), (8, 11), (9, 8)] {
        delayed.push(order(seq, &queue(3, 1, destroy(point))));
    }
    delayed.push(order(10, &edit(1, 2, destroy(5))));
    a.send(move_order(31, 1, 1)).await;
    b.send(move_order(32, 2, 6)).await;
    b.send(move_order(33, 3, 12)).await;
    a.pump("captures", |p| {
        let v = &p.view.as_ref().unwrap().provinces;
        v[1].controller == Some(us)
            && v[6].controller == Some(enemy)
            && v[12].controller == Some(enemy)
    })
    .await;
    for msg in delayed {
        a.send(msg).await;
    }
    for seq in 1..=10 {
        let result = a.result(seq).await;
        match seq {
            1 | 2 => assert_eq!(result.status(), pb::CommandStatus::Accepted),
            3 | 4 => assert_eq!(result.reason(), pb::RejectReason::StaleOrder),
            _ => assert_eq!(result.reason(), pb::RejectReason::TargetChanged),
        }
    }
    let applied = a.result(2).await.apply_tick;
    a.pump("edits", |p| p.tick() >= applied).await;
    let armies = &a.view.as_ref().unwrap().armies;
    for army in &armies[..2] {
        assert_eq!(army.order_ids, [2, 3]);
        assert_eq!(
            army.queue,
            [
                Mission::Front(vec![(P(9), P(8)), (P(10), P(11))]),
                Mission::Occupy(vec![P(8)])
            ]
        );
    }
    assert!(armies[0].running);
    assert_eq!(armies[1].wait, Some(Wait::Failed));
    assert!(armies[2].queue.is_empty());
    assert_eq!(armies[2].last_order_id, 0);
    server.stop_room().await;
}

/// 항복, 결과, 새 판이 같은 연결 위로 오간다.
#[tokio::test(flavor = "multi_thread")]
async fn a_surrender_and_a_rematch_over_the_wire() {
    use pb::client_message::Msg;
    let mut server = TestServer::start(config(None, vec![Duration::from_millis(2)]), None).await;
    let url = server.url();
    let mut a = Player::dial(&url, "azure", "").await;
    a.pump("snapshot", |p| p.view.is_some()).await;
    let mut b = Player::dial(&url, "crimson", "").await;
    b.pump("snapshot", |p| p.view.is_some()).await;
    a.send(client_message(Msg::StartMatch(pb::StartMatch {})))
        .await;
    b.pump("a few ticks", |p| p.tick() > 3).await;
    b.send(order(1, &sim::Order::Surrender)).await;
    for player in [&mut a, &mut b] {
        player
            .pump("the end", |p| p.phase() == pb::MatchPhase::Ended)
            .await;
        let status = player.status.clone().unwrap();
        assert_eq!(player.tick(), status.tick);
        let cause = i32::from(pb::DefeatCause::Surrendered);
        assert_eq!(
            status.defeats,
            [pb::Defeat {
                faction_id: 2,
                cause
            }]
        );
        let result = status.result.unwrap();
        assert_eq!(result.winner, 1);
        let ids: Vec<_> = result.factions.iter().map(|f| f.faction_id).collect();
        assert_eq!(ids, [1, 2]);
        assert!(result.factions.iter().all(|f| f.gathered > 0));
    }

    a.send(client_message(Msg::Rematch(pb::Rematch {}))).await;
    for player in [&mut a, &mut b] {
        player
            .pump("a new match", |p| {
                p.phase() == pb::MatchPhase::Lobby && p.tick() == 0
            })
            .await;
        assert_eq!(player.status.as_ref().unwrap().result, None);
    }
    a.send(client_message(Msg::StartMatch(pb::StartMatch {})))
        .await;
    b.pump("the new match runs", |p| p.tick() > 3).await;
    server.stop_room().await;
}
