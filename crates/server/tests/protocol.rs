//! 프로토콜을 실제 WebSocket으로 확인한다(protocol.md): 접속과 재접속, 대기실, 명령,
//! 안개, 델타 동기화, 오류 코드, 해석할 수 없는 메시지, 종료할 때의 스냅샷과 복구, HTTP.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use common::match_dir;
use futures_util::{SinkExt, StreamExt};
use prost::Message as _;
use proto::convert::{delta_from_message, view_from_message};
use proto::pb;
use server::http::{FactionInfo, Hosted, MatchInfo, MenuInfo, Server, router};
use server::maps::{Map, Maps};
use server::room::{MOST_KEPT, Room, RoomConfig};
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
        let maps = Arc::clone(&config.maps);
        let room = tokio::task::block_in_place(|| Room::open(config)).unwrap();
        let (stop, stopped) = oneshot::channel::<()>();
        let (handle, room) = room_loop::spawn(room, async {
            let _ = stopped.await;
        });
        let mut rooms = BTreeMap::new();
        rooms.insert("m".to_string(), Hosted { handle });
        let app = router(Arc::new(Server::new(rooms, maps)), web);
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

/// 아주 작은 HTTP/1.1 응답. 테스트가 보는 것은 상태 코드, 헤더 몇 개, 본문뿐이다.
struct HttpResponse {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
    /// 머리 뒤에 온 바이트 그대로. 글자가 아닌 본문을 볼 때 쓴다.
    bytes: Vec<u8>,
}

impl HttpResponse {
    fn header(&self, name: &str) -> Option<String> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.clone())
    }

    fn json<T: serde::de::DeserializeOwned>(self) -> (u16, Option<T>, Option<String>) {
        let content_type = self.header("content-type");
        let body = (self.status == 200).then(|| serde_json::from_str(&self.body).unwrap());
        (self.status, body, content_type)
    }
}

async fn get(addr: SocketAddr, path: &str) -> HttpResponse {
    request(addr, "GET", path, &[]).await
}

async fn request(addr: SocketAddr, method: &str, path: &str, body: &[u8]) -> HttpResponse {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let length = body.len();
    let head = format!(
        "{method} {path} HTTP/1.1\r\nHost: test\r\nConnection: close\r\nContent-Length: {length}\r\n\r\n"
    );
    stream
        .write_all(&[head.as_bytes(), body].concat())
        .await
        .unwrap();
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
    let start = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
    HttpResponse {
        status,
        headers,
        body,
        bytes: raw.split_off(start),
    }
}

/// 테스트의 참가자 하나: 받은 것으로 뷰를 따라간다.
struct Player {
    socket: Socket,
    token: String,
    match_key: String,
    faction: u32,
    static_data: Option<pb::StaticData>,
    pending: Vec<pb::Command>,
    kept: Option<pb::KeepPlans>,
    view: Option<View>,
    status: Option<pb::MatchStatus>,
    results: BTreeMap<u32, pb::CommandResult>,
    /// 받은 오류: (코드, `fatal`). `fatal`이면 서버가 연결을 닫는다(protocol.md §3).
    errors: Vec<(pb::ErrorCode, bool)>,
    battles: BTreeSet<usize>,
    /// 받은 `Alive`의 수.
    alive: u32,
    /// 받은 `HandedOver`의 수.
    handed: u32,
    /// 함께 맡기를 청하고 기다리는 사람들의 번호.
    asking: Vec<u32>,
    closed: bool,
}

/// 판의 이름은 [`Player::send`]가 채운다.
fn client_message(msg: pb::client_message::Msg) -> pb::ClientMessage {
    pb::ClientMessage {
        msg: Some(msg),
        match_key: String::new(),
    }
}

fn binary(message: &pb::ClientMessage) -> Message {
    Message::Binary(message.encode_to_vec().into())
}

fn order(seq: u32, order: &sim::Order) -> pb::ClientMessage {
    client_message(pb::client_message::Msg::Command(pb::Command {
        client_seq: seq,
        cmd: Some(proto::convert::order_message(order)),
    }))
}

/// 사단을 이웃한 칸으로 보낸다.
fn march(seq: u32, division: u32, to: u32) -> pb::ClientMessage {
    let order = sim::Order::March {
        division: sim::DivisionId(division),
        path: vec![sim::ProvinceId(to)],
        afresh: false,
    };
    self::order(seq, &order)
}

impl Player {
    async fn dial(url: &str, faction: &str, token: &str) -> Player {
        let hello = pb::Hello {
            protocol_version: proto::PROTOCOL_VERSION,
            match_id: "m".into(),
            faction: faction.into(),
            player_name: faction.into(),
            session_token: token.into(),
            ..Default::default()
        };
        Player::dial_with(url, hello).await
    }

    async fn dial_with(url: &str, hello: pb::Hello) -> Player {
        let (mut socket, _) = tokio_tungstenite::connect_async(url).await.unwrap();
        socket
            .send(binary(&client_message(pb::client_message::Msg::Hello(
                hello,
            ))))
            .await
            .unwrap();
        Player {
            socket,
            token: String::new(),
            match_key: String::new(),
            faction: 0,
            static_data: None,
            pending: Vec::new(),
            kept: None,
            view: None,
            status: None,
            results: BTreeMap::new(),
            errors: Vec::new(),
            battles: BTreeSet::new(),
            alive: 0,
            handed: 0,
            asking: Vec::new(),
            closed: false,
        }
    }

    /// 지금 보는 판을 두고 말한다.
    async fn send(&mut self, message: pb::ClientMessage) {
        let match_key = self.match_key.clone();
        self.send_about(match_key, message).await;
    }

    async fn send_about(&mut self, match_key: String, message: pb::ClientMessage) {
        let message = pb::ClientMessage {
            match_key,
            ..message
        };
        self.socket.send(binary(&message)).await.unwrap();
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
                self.match_key = welcome.match_key;
                self.faction = welcome.faction_id;
                self.static_data = welcome.r#static;
                self.pending = welcome.pending_commands;
                self.kept = welcome.kept_plans;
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
            Msg::Alive(_) => self.alive += 1,
            Msg::Charges(_) | Msg::PartnerPlans(_) => {}
            Msg::JoinRequests(all) => {
                self.asking = all.requests.iter().map(|r| r.request).collect();
            }
            Msg::HandedOver(_) => self.handed += 1,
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
        away: None,
        opponent: false,
        partners: Vec::new(),
        missing: Vec::new(),
        shares: player.is_some(), // 대기실에서 묻는다,
    }
}

fn config(dir: Option<PathBuf>, speeds: Vec<Duration>) -> RoomConfig {
    RoomConfig {
        fill: false,
        search: Duration::ZERO,
        id: "m".into(),
        maps: Maps::only(sample_world(), Vec::new()),
        seed: 42,
        dir,
        hash_interval: 24,
        snapshot_interval: 120,
        speeds,
    }
}

/// 들어올 자리가 없는 사람이 기다린다고 말하며 물으면 호스트가 안다. 그냥 물은 것이나, 대기실을 두고 물은 것은 아니다.
#[tokio::test(flavor = "multi_thread")]
async fn a_newcomer_who_asks_is_told_to_the_host() {
    let filled = RoomConfig {
        fill: true,
        search: Duration::ZERO,
        ..config(None, vec![Duration::from_secs(3600)])
    };
    let server = TestServer::start(filled, None).await;
    let waits = || get(server.addr, "/api/match?id=m&waiting=1");
    let mut a = Player::dial(&server.url(), "azure", "").await;
    a.pump("snapshot", |p| p.view.is_some()).await;
    assert_eq!(waits().await.status, 200);
    a.send(client_message(pb::client_message::Msg::StartMatch(
        pb::StartMatch {},
    )))
    .await;
    a.pump("start", |p| p.phase() == pb::MatchPhase::Running)
        .await;
    assert_eq!(server.match_info("m").await.0, 200);
    tokio::time::sleep(Duration::from_millis(300)).await;
    a.send(client_message(pb::client_message::Msg::SetPause(
        pb::SetPause { paused: true },
    )))
    .await;
    a.pump("pause", |p| p.status.as_ref().is_some_and(|s| s.paused))
        .await;
    assert!(!a.status.as_ref().unwrap().newcomer);
    assert_eq!(waits().await.status, 200);
    a.pump("newcomer", |p| {
        p.status.as_ref().is_some_and(|s| s.newcomer)
    })
    .await;
}

/// 들어오기 전에 지도를 보고 고르고, 대기실에서 바꾸면 같은 연결로 새 지도가 온다. 나라가 는 판에서도 끊긴 사람을 기다린다.
#[tokio::test(flavor = "multi_thread")]
async fn the_map_is_picked_over_the_wire() {
    let mut three = sim::testkit::grid(6, 6, 3, 1);
    three.scenario = "three".into();
    three.time_limit = Some(900);
    let maps = [sample_world(), three].map(|world| Map::new(world, Vec::new()));
    let config = RoomConfig {
        maps: Maps::of(maps.into(), Some("three".into()), None),
        ..config(None, vec![Duration::from_millis(20)])
    };
    let server = TestServer::start(config, None).await;
    let response = get(server.addr, "/api/menu").await;
    assert_eq!(response.status, 200);
    let (_, menu, _) = response.json::<MenuInfo>();
    let menu = menu.unwrap();
    assert_eq!(menu.tutorial.as_deref(), Some("three"));
    assert_eq!(menu.first, "sample");
    let maps: Vec<_> = menu
        .maps
        .iter()
        .map(|m| (m.scenario.as_str(), m.time_limit))
        .collect();
    assert_eq!(maps, [("sample", 0), ("three", 900)]);
    let nations: Vec<_> = menu.maps[1]
        .factions
        .iter()
        .map(|f| f.key.as_str())
        .collect();
    assert_eq!(nations, ["f1", "f2", "f3"]);
    let provinces = async |query: &str| {
        let response = get(server.addr, &format!("/api/map?id=m{query}")).await;
        let map = pb::StaticData::decode(&response.bytes[..]).unwrap_or_default();
        (response.status, map.provinces.len())
    };
    assert_eq!(provinces("").await, (200, 16));
    assert_eq!(provinces("&scenario=three").await, (200, 36));
    assert_eq!(provinces("&scenario=nowhere").await.0, 404);

    let mut a = Player::dial(&server.url(), "azure", "").await;
    let mut b = Player::dial(&server.url(), "crimson", "").await;
    for player in [&mut a, &mut b] {
        player.pump("snapshot", |p| p.view.is_some()).await;
    }
    let scenario = "three".into();
    let set = pb::client_message::Msg::SetScenario(pb::SetScenario { scenario });
    a.send(client_message(set)).await;
    let moved = |p: &Player| p.status.as_ref().is_some_and(|s| s.scenario == "three");
    for player in [&mut a, &mut b] {
        player.pump("the other map", moved).await;
        assert_eq!(player.static_data.as_ref().unwrap().provinces.len(), 36);
    }
    assert_eq!(provinces("").await, (200, 36));

    // 앞에 고른 지도를 아직 못 본 채 다시 골라도 마지막에 고른 지도가 된다.
    let first_match = a.match_key.clone();
    for scenario in ["sample", "three"] {
        let scenario = scenario.into();
        let msg = pb::client_message::Msg::SetScenario(pb::SetScenario { scenario });
        a.send_about(first_match.clone(), client_message(msg)).await;
    }
    a.pump("the map picked last", |p| {
        p.match_key != first_match && moved(p)
    })
    .await;
    b.pump("the map picked last", |p| p.match_key == a.match_key)
        .await;
    assert_eq!(server.match_info("m").await.1.unwrap().scenario, "three");

    let faction = "f3".into();
    let take = pb::client_message::Msg::TakeFaction(pb::TakeFaction { faction });
    b.send(client_message(take)).await;
    a.pump("b in the third faction", |p| {
        let players = p.status.iter().flat_map(|s| &s.players);
        players.map(|p| p.faction_id).eq([1, 3])
    })
    .await;
    a.send(client_message(pb::client_message::Msg::StartMatch(
        pb::StartMatch {},
    )))
    .await;
    a.pump("start", |p| p.phase() == pb::MatchPhase::Running)
        .await;
    drop(b);
    a.pump("the pause for who is lost", |p| {
        let lost = i32::from(pb::PauseCause::Lost);
        p.status.as_ref().is_some_and(|s| s.pause_cause == lost)
    })
    .await;
}

/// 대전을 누른 사람은 남은 시간을 듣고, 밖에서는 찾는 사람이 있다는 것만 보인다. 둘째가 누르면 둘 다 시작을 듣는다.
#[tokio::test(flavor = "multi_thread")]
async fn two_find_each_other_over_the_wire() {
    let map = Map::new(sample_world(), Vec::new());
    let config = RoomConfig {
        maps: Maps::of(vec![map], None, Some("sample".into())),
        search: Duration::from_secs(600),
        ..config(None, vec![Duration::from_millis(20)])
    };
    let server = TestServer::start(config, None).await;
    let (_, menu, _) = get(server.addr, "/api/menu").await.json::<MenuInfo>();
    assert_eq!(menu.unwrap().versus.as_deref(), Some("sample"));
    let versus = || pb::Hello {
        protocol_version: proto::PROTOCOL_VERSION,
        match_id: "m".into(),
        player_name: "p".into(),
        versus: true,
        ..Default::default()
    };
    let mut a = Player::dial_with(&server.url(), versus()).await;
    a.pump("the search", |p| {
        let left = p.status.as_ref().and_then(|s| s.search_left_ms);
        left.is_some_and(|ms| ms > 0 && ms <= 600_000)
    })
    .await;
    let info = server.match_info("m").await.1.unwrap();
    assert!(info.searching && info.host.is_none());
    assert!(info.factions.iter().all(|f| f.taken && f.player.is_none()));
    let mut b = Player::dial_with(&server.url(), versus()).await;
    for player in [&mut a, &mut b] {
        player
            .pump("the match", |p| {
                // 둘째 사람에게는 아직 아무것도 오지 않았을 수 있다.
                p.status.is_some()
                    && p.phase() == pb::MatchPhase::Running
                    && p.status
                        .as_ref()
                        .is_some_and(|s| s.search_left_ms.is_none() && s.players.len() == 2)
            })
            .await;
    }
    assert!(!server.match_info("m").await.1.unwrap().searching);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_whole_match_over_the_wire() {
    let dir = match_dir();
    let speeds = vec![Duration::from_millis(2), Duration::from_millis(1)];
    let mut server = TestServer::start(config(Some(dir.path().to_path_buf()), speeds), None).await;
    let url = server.url();

    // 아무도 들어오기 전: 빈 진영들.
    let match_key = server.match_info("m").await.1.unwrap().match_key;
    let mut want = MatchInfo {
        id: "m".into(),
        match_key: match_key.clone(),
        scenario: "sample".into(),
        time_limit: 0,
        fill: false,
        searching: false,
        phase: "LOBBY".into(),
        tick: 0,
        host: None,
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
    assert_eq!(a.match_key, match_key);
    want.host = Some("azure".into());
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
    a.send(march(1, 2, p10)).await;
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
    a.send(march(2, 2, p10)).await;
    let accepted = a.result(2).await;
    assert_eq!(accepted.status, i32::from(pb::CommandStatus::Accepted));
    assert!(accepted.apply_tick > 0);
    a.send(march(3, 5, p10)).await;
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
    b.send(march(1, 8, p14)).await;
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
    // 둘이 함께 받는다. 한쪽이 기다리는 동안 다른 쪽이 읽지 않으면, 틱이 느린 기계에서는 서버가 그 사람을 끊긴 것으로 보고
    // 판을 멈춘다.
    tokio::join!(
        a.pump("tick 300", |p| p.tick() >= 300),
        b.pump("tick 300", |p| p.tick() >= 300),
    );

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
        assert_eq!(
            old.errors.last(),
            Some(&(pb::ErrorCode::FactionTaken, true))
        );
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
    // 껐다 켜도 같은 판이라, 화면이 제 판을 알아본다.
    assert_eq!(recovered.info().borrow().match_key, match_key);
}

/// 대기실에서 고른 제한 시간은 모두에게 가고, 방의 루프가 그 자리에서 적는다.
#[tokio::test(flavor = "multi_thread")]
async fn the_time_limit_over_the_wire() {
    let dir = match_dir();
    let config = || {
        config(
            Some(dir.path().to_path_buf()),
            vec![Duration::from_millis(2)],
        )
    };
    let mut server = TestServer::start(config(), None).await;
    let limit = |p: &Player| p.status.as_ref().map(|s| s.time_limit);
    let mut a = Player::dial(&server.url(), "azure", "").await;
    a.pump("snapshot", |p| p.view.is_some()).await; // 먼저 앉은 사람이 호스트다
    let mut b = Player::dial(&server.url(), "crimson", "").await;
    b.pump("snapshot", |p| p.view.is_some()).await;
    assert_eq!((limit(&a), limit(&b)), (Some(0), Some(0)));
    let pick = pb::SetTimeLimit { ticks: 2400 };
    a.send(client_message(pb::client_message::Msg::SetTimeLimit(pick)))
        .await;
    for player in [&mut a, &mut b] {
        player.pump("the limit", |p| limit(p) == Some(2400)).await;
        assert_eq!(player.view.as_ref().unwrap().scores.len(), 2);
    }
    server.stop_room().await;

    let server = TestServer::start(config(), None).await;
    let mut a = Player::dial(&server.url(), "azure", "").await;
    a.pump("snapshot", |p| p.view.is_some()).await;
    assert_eq!(limit(&a), Some(2400));
}

/// 군단의 편성과 군단장은 자기 진영에만 오고, 멈춘 동안 접수한 것은 다시 접속해도 따로 온다. 사단의
/// 이동과 항복은 거기에 들지 않는다.
#[tokio::test(flavor = "multi_thread")]
async fn corps_over_the_wire() {
    use sim::{ArmyId, CommanderId, DivisionId, Membership, Order};
    let dir = match_dir();
    let speeds = vec![Duration::from_millis(2)];
    let mut server = TestServer::start(config(Some(dir.path().to_path_buf()), speeds), None).await;
    let url = server.url();
    let mut a = Player::dial(&url, "azure", "").await;
    a.pump("snapshot", |p| p.view.is_some()).await;
    let mut b = Player::dial(&url, "crimson", "").await;
    b.pump("snapshot", |p| p.view.is_some()).await;
    // 군단은 자기 진영의 것만 온다. 지휘관 목록은 정적 데이터에 있다.
    let armies = |p: &Player| -> Vec<u32> {
        let view = p.view.as_ref().unwrap();
        view.armies.iter().map(|a| a.id.0).collect()
    };
    assert_eq!((armies(&a), armies(&b)), (vec![1], vec![2]));
    let data = a.static_data.as_ref().unwrap();
    assert_eq!((data.commanders.len(), data.max_queued), (9, 3));
    assert_eq!(data.operations.as_ref().unwrap().thresholds[0].min_org, 900);

    let seat = |army| Order::SetCommander {
        army: ArmyId(army).since(0),
        commander: CommanderId::new(2),
    };
    a.send(order(1, &seat(1))).await;
    assert_eq!(
        a.result(1).await.reason(),
        pb::RejectReason::MatchNotStarted
    );
    a.send(client_message(pb::client_message::Msg::StartMatch(
        pb::StartMatch {},
    )))
    .await;
    a.pump("running", |p| p.phase() == pb::MatchPhase::Running)
        .await;
    a.send(order(2, &seat(2))).await;
    assert_eq!(a.result(2).await.reason(), pb::RejectReason::NotYourArmy);

    a.pump("tick 10", |p| p.tick() >= 10).await;
    let pause = |paused| client_message(pb::client_message::Msg::SetPause(pb::SetPause { paused }));
    a.send(pause(true)).await;
    a.pump("paused", |p| p.status.as_ref().unwrap().paused)
        .await;
    let paused_at = a.tick();
    let edge = a.static_data.as_ref().unwrap().edges[0];
    let kept = [
        seat(1),
        Order::Assign {
            divisions: vec![DivisionId(1), DivisionId(2)],
            to: Membership::New,
        },
        Order::Assign {
            divisions: vec![DivisionId(3)],
            to: Membership::Independent,
        },
    ];
    let halt = Order::Halt {
        division: DivisionId(4),
    };
    let ship = Order::Send {
        path: vec![sim::ProvinceId(edge.a), sim::ProvinceId(edge.b)],
        amount: 1000,
    };
    let kept = [&kept[..], &[halt, ship]].concat();
    for (seq, o) in (3..).zip(&kept) {
        a.send(order(seq, o)).await;
        let result = a.result(seq).await;
        assert_eq!(result.status(), pb::CommandStatus::Accepted, "{o:?}");
        assert_eq!(result.apply_tick, paused_at + 1);
    }
    assert_eq!(a.view.as_ref().unwrap().armies[0].commander, None);

    // 상대에게는 아무것도 드러나지 않는다.
    let mut other = Player::dial(&url, "crimson", &b.token).await;
    other.pump("other snapshot", |p| p.view.is_some()).await;
    assert!(other.pending.is_empty());
    let mut b = other;
    let mut fresh = Player::dial(&url, "azure", &a.token).await;
    fresh.pump("pending snapshot", |p| p.view.is_some()).await;
    assert_eq!(fresh.view, a.view);
    assert!(fresh.pending.iter().all(|cmd| cmd.client_seq == 0));
    let restored = fresh.pending.iter();
    let restored: Vec<_> = restored
        .map(|cmd| proto::convert::order_from_message(cmd).unwrap())
        .collect();
    assert_eq!(restored, kept);
    let mut a = fresh;
    a.send(pause(false)).await;
    a.pump("the new corps", |p| armies(p).len() == 2).await;
    assert_eq!(a.tick(), paused_at + 1);
    let view = a.view.as_ref().unwrap();
    assert_eq!(view.armies[0].commander, CommanderId::new(2));
    assert_eq!(view.armies[1].name, "제2군단");
    let own = |id| view.division(DivisionId(id)).unwrap().own.as_ref().unwrap();
    assert_eq!(own(1).army, Some(view.armies[1].id));
    assert_eq!(own(3).army, None);

    b.pump("tick 60", |p| p.tick() >= 60).await;
    let seen = b.view.as_ref().unwrap();
    let foreign = |d: &&view::DivisionView| d.faction.get() == 1;
    assert!(
        seen.divisions
            .iter()
            .filter(foreign)
            .all(|d| d.own.is_none())
    );
    assert_eq!(armies(&b), vec![2], "crimson never sees the azure corps");

    // 방을 다시 열면 군단이 그대로다. 리플레이 검증도 통과한다.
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

#[tokio::test(flavor = "multi_thread")]
async fn a_message_that_cannot_be_read_ends_the_connection() {
    let server = TestServer::start(config(None, vec![Duration::from_secs(1)]), None).await;
    let mut a = Player::dial(&server.url(), "azure", "").await;
    a.pump("snapshot", |p| p.view.is_some()).await;
    // 들어온 뒤에 텍스트 프레임은 ClientMessage가 아니다.
    a.socket.send(Message::Text("hello?".into())).await.unwrap();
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
fn keep(serial: u32, size: usize) -> pb::ClientMessage {
    let plans = vec![7; size];
    client_message(pb::client_message::Msg::KeepPlans(pb::KeepPlans {
        serial,
        plans,
    }))
}

/// 정한 것을 맡기고 돌려받는다. 상한까지는 받고, 넘으면 끊는다. 다른 메시지의 상한은 그대로다.
#[tokio::test(flavor = "multi_thread")]
async fn plans_are_kept_over_the_wire() {
    let server = TestServer::start(config(None, vec![Duration::from_secs(1)]), None).await;
    let mut a = Player::dial(&server.url(), "azure", "").await;
    a.pump("the snapshot", |p| p.view.is_some()).await;
    assert_eq!(a.kept, None);
    a.send(keep(1, MOST_KEPT)).await;
    a.send_about("another match".into(), keep(2, 1)).await;
    a.send(keep(3, MOST_KEPT + 1)).await;
    a.pump("the end", |p| p.closed).await;
    assert_eq!(a.errors, [(pb::ErrorCode::BadMessage, true)]);

    let mut b = Player::dial(&server.url(), "azure", &a.token).await;
    b.pump("the snapshot", |p| p.view.is_some()).await;
    let kept = b.kept.take().unwrap();
    assert_eq!((kept.serial, kept.plans), (1, vec![7; MOST_KEPT]));
    let route = vec![sim::ProvinceId(1_000_000); 30_000];
    let by = None;
    b.send(order(
        1,
        &sim::Order::BuildRail {
            route,
            level: 1,
            by,
        },
    ))
    .await;
    b.pump("the end", |p| p.closed).await;
    assert_eq!(b.errors, [(pb::ErrorCode::BadMessage, true)]);
}

/// 넘겨받은 것을 읽고 계획을 맡긴 사람은 돌아와서 다시 듣지 않는다. 읽은 것을 알리는 것은 pong이라 클라이언트는 아무 말도 하지
/// 않는다. 잇달아 온 둘에 pong이 하나만 가도 그렇다.
#[tokio::test(flavor = "multi_thread")]
async fn what_was_handed_over_is_known_to_be_read() {
    use pb::client_message::Msg;
    let server = TestServer::start(config(None, vec![Duration::from_secs(1)]), None).await;
    let hello = |name: &str, token: &str| pb::Hello {
        protocol_version: proto::PROTOCOL_VERSION,
        match_id: "m".into(),
        faction: "azure".into(),
        player_name: name.into(),
        session_token: token.into(),
        beside: name == "ben",
        ..Default::default()
    };
    let mut ann = Player::dial_with(&server.url(), hello("ann", "")).await;
    ann.pump("the snapshot", |p| p.view.is_some()).await;
    let mut ben = Player::dial_with(&server.url(), hello("ben", "")).await;
    ann.pump("the request", |p| !p.asking.is_empty()).await;
    let request = ann.asking[0];
    let accept = true;
    let yes = Msg::AnswerJoin(pb::AnswerJoin { request, accept });
    ann.send(client_message(yes)).await;
    ben.pump("the snapshot", |p| p.view.is_some()).await;

    let corps = pb::CorpsNumber {
        army_id: 1,
        founded: 0,
    };
    for (corps, works) in [(vec![], true), (vec![corps], false)] {
        let divisions = Vec::new();
        let what = Some(pb::Handed {
            corps,
            divisions,
            works,
        });
        let give = Msg::HandOver(pb::HandOver { what, seat: 2 });
        ann.send(client_message(give)).await;
    }
    ben.pump("both", |p| p.handed == 2).await;
    let alive = ben.alive;
    ben.pump("alive", |p| p.alive > alive).await; // 그동안 pong이 나간다
    ben.send(keep(1, 1)).await;
    ben.pump("alive still", |p| p.alive > alive + 1).await;
    let mut back = Player::dial_with(&server.url(), hello("ben", &ben.token)).await;
    back.pump("alive", |p| p.alive >= 1).await;
    assert_eq!(back.kept.as_ref().unwrap().serial, 1);
    assert_eq!(back.handed, 0);

    // 잇달아 많이 넘어와 소식마다 답해도, 맡기기 전에 끊기면 다시 듣는다.
    let gives = [(true, 1), (true, 2)].into_iter();
    for (works, seat) in gives.chain([(false, 1), (false, 2)].repeat(12)) {
        let corps = if works { vec![] } else { vec![corps] };
        let divisions = Vec::new();
        let what = Some(pb::Handed {
            corps,
            divisions,
            works,
        });
        let give = Msg::HandOver(pb::HandOver { what, seat });
        ann.send(client_message(give)).await;
        let before = back.handed;
        back.pump("one more", |p| p.handed > before).await;
    }
    let token = back.token.clone();
    let mut again = Player::dial_with(&server.url(), hello("ben", &token)).await;
    again.pump("both", |p| p.handed == 2).await;

    // 소식이 닿은 채로 한동안 이어져 있으면, 맡길 것이 없었던 것이다.
    again.pump("ten answers", |p| p.alive >= 12).await;
    let mut settled = Player::dial_with(&server.url(), hello("ben", &again.token)).await;
    settled.pump("alive", |p| p.alive >= 1).await;
    assert_eq!(settled.handed, 0);
}

/// `Welcome`을 읽은 접속은 앞의 토큰을 듣지 않게 하고, 읽지 못한 접속은 듣게 둔다. 알리는 것은 pong이라 클라이언트는
/// 아무 말도 하지 않는다.
#[tokio::test(flavor = "multi_thread")]
async fn the_token_before_works_until_the_welcome_is_read() {
    let server = TestServer::start(config(None, vec![Duration::from_secs(1)]), None).await;
    let url = server.url();
    let mut first = Player::dial(&url, "azure", "").await;
    first.pump("the snapshot", |p| p.view.is_some()).await;
    // 소켓을 읽지 않으면 pong도 보내지 않는다. 망이 끊긴 것과 같다.
    let unread = Player::dial(&url, "azure", &first.token).await;
    first.pump("its place is taken", |p| p.closed).await;
    let mut back = Player::dial(&url, "azure", &first.token).await;
    back.pump("alive", |p| p.alive >= 1).await;
    assert_eq!(back.errors, []);
    drop(unread);
    let mut late = Player::dial(&url, "azure", &first.token).await;
    late.pump("the refusal", |p| p.closed).await;
    assert_eq!(late.errors, [(pb::ErrorCode::FactionTaken, true)]);
    back.pump("alive still", |p| p.alive >= 2).await;
}

/// 읽지 않는 접속은 ping에 답하지 않는다. 컴퓨터가 멈춘 사람이 그렇다. 한 사람이 그래도, 모두 그래도 판이 10초 안에 멈추고,
/// 연결은 그대로다. 할 말이 없는 서버는 1초마다 살아 있다고 알린다.
#[tokio::test(flavor = "multi_thread")]
async fn a_match_pauses_when_no_answer_comes_and_the_server_says_it_is_alive() {
    use pb::client_message::Msg;
    let server = TestServer::start(config(None, vec![Duration::from_millis(50)]), None).await;
    let mut a = Player::dial(&server.url(), "azure", "").await;
    a.pump("a joined", |p| p.view.is_some()).await; // 먼저 앉은 사람이 호스트다
    let mut b = Player::dial(&server.url(), "crimson", "").await;
    b.pump("b joined", |p| p.view.is_some()).await;
    a.pump("alive in the lobby", |p| p.alive >= 2).await;
    a.send(client_message(Msg::StartMatch(pb::StartMatch {})))
        .await;
    // 이제부터 a는 읽지 않는다.
    let began = std::time::Instant::now();
    let cause = |p: &Player| p.status.as_ref().map(pb::MatchStatus::pause_cause);
    b.pump("a is lost", |p| cause(p) == Some(pb::PauseCause::Lost))
        .await;
    assert!(began.elapsed() < Duration::from_secs(10));
    let status = b.status.clone().unwrap();
    assert_eq!(status.turned_by.unwrap().faction_id, 1);
    assert_eq!(status.players[0].absence(), pb::Absence::Silent);
    b.send(client_message(Msg::SetPause(pb::SetPause {
        paused: false,
    })))
    .await;
    let tick = async || server.match_info("m").await.1.unwrap().tick;
    tokio::time::sleep(Duration::from_millis(6500)).await;
    let stopped = tick().await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(tick().await, stopped, "모두 조용하면 멈춘다");
    a.pump("the cause", |p| {
        cause(p) == Some(pb::PauseCause::Unattended)
    })
    .await;
    a.send(client_message(Msg::SetPause(pb::SetPause {
        paused: false,
    })))
    .await;
    a.pump("on again", |p| p.tick() > stopped).await;
}

/// 읽는 중인 것과 배속을 고른 사람이 상대의 상태에 실리고, 나간다고 하고 나간 사람은 끊긴 사람으로 남지 않는다.
#[tokio::test(flavor = "multi_thread")]
async fn what_a_player_does_reaches_the_others() {
    use pb::client_message::Msg;
    let speeds = vec![Duration::from_millis(50); 2];
    let server = TestServer::start(config(None, speeds), None).await;
    let mut a = Player::dial(&server.url(), "azure", "").await;
    a.pump("a joined", |p| p.view.is_some()).await;
    let mut b = Player::dial(&server.url(), "crimson", "").await;
    b.pump("b joined", |p| p.view.is_some()).await;
    let status = |p: &Player| p.status.clone().unwrap();
    let reading = |p: &Player| status(p).players.iter().any(|p| p.reading);
    for reads in [true, false] {
        let set = Msg::SetReading(pb::SetReading { reading: reads });
        b.send(client_message(set)).await;
        a.pump("whether b reads", |p| reading(p) == reads).await;
    }
    a.send(client_message(Msg::StartMatch(pb::StartMatch {})))
        .await;
    a.send(client_message(Msg::SetSpeed(pb::SetSpeed { speed: 2 })))
        .await;
    b.pump("who chose the speed", |p| status(p).speed == 2)
        .await;
    assert_eq!(status(&b).speed_by.unwrap().faction_id, 1);
    b.send(client_message(Msg::LeaveMatch(pb::LeaveMatch {})))
        .await;
    a.pump("b left", |p| status(p).players.len() == 1).await;
}

fn hello_named(name: &str, token: &str) -> Message {
    binary(&client_message(pb::client_message::Msg::Hello(pb::Hello {
        protocol_version: proto::PROTOCOL_VERSION,
        match_id: "m".into(),
        faction: "azure".into(),
        player_name: name.into(),
        session_token: token.into(),
        ..Default::default()
    })))
}

/// 기본 화면이 받는 가장 긴 이름은 서버도 받는다. 바이트가 아니라 글자로 센다.
#[tokio::test(flavor = "multi_thread")]
async fn the_longest_name_is_taken_as_it_is() {
    let server = TestServer::start(config(None, vec![Duration::from_secs(1)]), None).await;
    let name = "가".repeat(32);
    let mut b = Player::dial(&server.url(), "crimson", "").await;
    b.pump("the snapshot", |p| p.view.is_some()).await;
    let (mut a, _) = tokio_tungstenite::connect_async(server.url())
        .await
        .unwrap();
    a.send(hello_named(&name, "")).await.unwrap();
    let there = |p: &Player| {
        let players = p.status.iter().flat_map(|s| &s.players);
        players.map(|p| p.name.as_str()).any(|n| n == name)
    };
    b.pump("the long name", there).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn refusals_before_joining() {
    let server = TestServer::start(config(None, vec![Duration::from_secs(1)]), None).await;
    let url = server.url();
    let hello = |version, match_id: &str| {
        binary(&client_message(pb::client_message::Msg::Hello(pb::Hello {
            protocol_version: version,
            match_id: match_id.into(),
            faction: "azure".into(),
            player_name: "x".into(),
            session_token: String::new(),
            ..Default::default()
        })))
    };
    let cases = [
        (hello(4, "m"), pb::ErrorCode::UnsupportedVersion),
        (hello(5, "m"), pb::ErrorCode::UnsupportedVersion),
        (
            hello(proto::PROTOCOL_VERSION - 1, "m"),
            pb::ErrorCode::UnsupportedVersion,
        ),
        (hello(99, "m"), pb::ErrorCode::UnsupportedVersion),
        (
            hello(proto::PROTOCOL_VERSION, "nope"),
            pb::ErrorCode::UnknownMatch,
        ),
        (
            binary(&client_message(pb::client_message::Msg::StartMatch(
                pb::StartMatch {},
            ))),
            pb::ErrorCode::NotJoined,
        ),
        (
            Message::Binary(vec![0xff, 0xff].into()),
            pb::ErrorCode::BadMessage,
        ),
        // 이름은 방의 상태마다 모두에게 간다. 긴 이름으로 남의 접속을 채우지 못한다.
        (hello_named(&"가".repeat(33), ""), pb::ErrorCode::BadMessage),
        // 다른 칸으로도 큰 것을 보내지 못한다.
        (
            hello_named("x", &"t".repeat(4 << 10)),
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
            match_key: String::new(),
            faction: 0,
            static_data: None,
            pending: Vec::new(),
            kept: None,
            view: None,
            status: None,
            results: BTreeMap::new(),
            errors: Vec::new(),
            battles: BTreeSet::new(),
            alive: 0,
            handed: 0,
            asking: Vec::new(),
            closed: false,
        };
        player.socket.send(first).await.unwrap();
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

/// 참가하기 전에 보는 지도(`GET /api/map`)는 시작할 때의 것이다. 판이 흐르고 한 진영의 사단이 모두
/// 사라진 뒤에도 바이트까지 같다. 지금의 것은 숨기는 것이라 실리지 않는다.
#[tokio::test(flavor = "multi_thread")]
async fn the_map_before_joining_tells_only_the_start() {
    use pb::client_message::Msg;
    let mut server = TestServer::start(config(None, vec![Duration::from_millis(2)]), None).await;
    let map = get(server.addr, "/api/map?id=m").await;
    assert_eq!(map.status, 200);
    assert_eq!(
        map.header("content-type").as_deref(),
        Some("application/x-protobuf")
    );
    assert_eq!(get(server.addr, "/api/map?id=nope").await.status, 404);
    let data = pb::StaticData::decode(&map.bytes[..]).unwrap();
    let divisions: Vec<_> = data.factions.iter().map(|f| f.start_divisions).collect();
    assert_eq!(divisions, [4, 4]);

    let mut a = Player::dial(&server.url(), "azure", "").await;
    a.pump("snapshot", |p| p.view.is_some()).await;
    assert_eq!(
        a.static_data.as_ref(),
        Some(&data),
        "참가하면 같은 것을 받는다"
    );
    let mut b = Player::dial(&server.url(), "crimson", "").await;
    b.pump("snapshot", |p| p.view.is_some()).await;
    a.send(client_message(Msg::StartMatch(pb::StartMatch {})))
        .await;
    b.pump("a few ticks", |p| p.tick() > 3).await;
    b.send(order(1, &sim::Order::Surrender)).await;
    a.pump("the end", |p| p.phase() == pb::MatchPhase::Ended)
        .await;
    let left = &a.view.as_ref().unwrap().divisions;
    assert!(left.iter().all(|d| d.faction.get() == 1), "사단이 사라졌다");
    assert_eq!(get(server.addr, "/api/map?id=m").await.bytes, map.bytes);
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
                cause,
                heir: 0,
                left: 7,
            }]
        );
        let result = status.result.unwrap();
        assert_eq!(result.winner, 1);
        let ids: Vec<_> = result.factions.iter().map(|f| f.faction_id).collect();
        assert_eq!(ids, [1, 2]);
        let makes: Vec<_> = result.factions.iter().map(|f| f.output > 0).collect();
        assert_eq!(makes, [true, false], "진 진영에는 땅이 없다");
    }

    let last = a.match_key.clone();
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
    let told = server.match_info("m").await.1.unwrap().match_key;
    assert_eq!(told, a.match_key);
    assert_ne!(told, last);
    // 앞 판을 보고 누른 항복이 새 판이 시작된 뒤에 닿는다.
    b.send_about(last, order(2, &sim::Order::Surrender)).await;
    assert_eq!(b.result(2).await.reason(), pb::RejectReason::Stale);
    server.stop_room().await;
}

/// 이 참가자의 토큰으로 `tick`을 다시 보자고 청한다. (상태 코드, 답).
async fn replay(server: &TestServer, player: &Player, tick: u64) -> (u16, pb::ReplayFrame) {
    let asked = pb::ReplayRequest {
        match_id: "m".into(),
        match_key: player.match_key.clone(),
        session_token: player.token.clone(),
        tick,
    };
    let answer = request(server.addr, "POST", "/api/replay", &asked.encode_to_vec()).await;
    let frame = match answer.status {
        200 => pb::ReplayFrame::decode(&answer.bytes[..]).unwrap(),
        _ => pb::ReplayFrame::default(),
    };
    (answer.status, frame)
}

/// 다시 보기는 판이 끝나야 열리고, 모든 나라의 사단이 있고, 어느 나라의 속사정도 없다.
#[tokio::test(flavor = "multi_thread")]
async fn a_finished_match_is_watched_over_http() {
    use pb::client_message::Msg;
    let mut server = TestServer::start(config(None, vec![Duration::from_millis(2)]), None).await;
    let url = server.url();
    let mut a = Player::dial(&url, "azure", "").await;
    a.pump("snapshot", |p| p.view.is_some()).await;
    let mut b = Player::dial(&url, "crimson", "").await;
    b.pump("snapshot", |p| p.view.is_some()).await;
    assert_eq!(replay(&server, &a, 0).await.0, 403);
    a.send(client_message(Msg::StartMatch(pb::StartMatch {})))
        .await;
    b.pump("a few ticks", |p| p.tick() > 3).await;
    assert_eq!(replay(&server, &a, 0).await.0, 403);
    b.send(order(1, &sim::Order::Surrender)).await;
    a.pump("the end", |p| p.phase() == pb::MatchPhase::Ended)
        .await;

    let end = a.tick();
    let shown = loop {
        let (status, frame) = replay(&server, &a, end - 1).await;
        assert_eq!((status, frame.end, frame.broken), (200, end, false));
        if frame.view.is_some() {
            break frame;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    };
    assert_eq!(shown.checked, end);
    let view = shown.view.unwrap();
    assert_eq!(view.tick, end - 1);
    let mut owners: Vec<_> = view.divisions.iter().map(|d| d.faction).collect();
    owners.sort_unstable();
    assert_eq!(owners, [1, 1, 1, 1, 2, 2, 2, 2]);
    assert!(view.provinces.iter().all(|p| p.visible));
    let view = view_from_message(&view).unwrap();
    assert!(view.divisions.iter().all(|d| d.own.is_none()));
    assert!(view.provinces.iter().all(|p| p.own.is_none()));
    assert!(view.armies.is_empty() && view.sends.is_empty());
    // 진 사람도, 끝을 넘은 틱도.
    let (status, frame) = replay(&server, &b, u64::MAX).await;
    assert_eq!((status, frame.view.unwrap().tick), (200, end));

    // 읽을 수 없는 청, 없는 방, 너무 큰 청.
    let post = |body: Vec<u8>| async move {
        request(server.addr, "POST", "/api/replay", &body)
            .await
            .status
    };
    assert_eq!(post(vec![0xff]).await, 400);
    let nowhere = pb::ReplayRequest {
        match_id: "nope".into(),
        ..Default::default()
    };
    assert_eq!(post(nowhere.encode_to_vec()).await, 404);
    assert_eq!(post(vec![0; 2000]).await, 413);
    assert_eq!(get(server.addr, "/api/replay").await.status, 405);

    // 방이 멈추면 청할 곳이 없다.
    server.stop_room().await;
    assert_eq!(replay(&server, &a, 0).await.0, 503);
}
