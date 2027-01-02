//! HTTP: WebSocket 엔드포인트(`/ws`), 방 정보(`/api/match`), 지도(`/api/map`), 끝난 판의 다시 보기
//! (`/api/replay`), 웹 클라이언트의 정적 파일(protocol.md §1, §8, §9).

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use axum::Router;
use axum::body::Bytes;
use axum::extract::ws::WebSocketUpgrade;
use axum::extract::{DefaultBodyLimit, Query, Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use prost::Message as _;
use proto::pb;
use serde::{Deserialize, Serialize};
use tokio::sync::oneshot;
use tower_http::services::ServeDir;

use crate::maps::Maps;
use crate::message::Phase;
use crate::room::{ClientId, Event, MOST_KEPT};
use crate::room_loop::RoomHandle;
use crate::{session, wire};

/// 다시 보기를 청하는 본문의 가장 큰 크기. 이름 셋과 틱 하나다.
const MOST_ASKED: usize = 1 << 10;

/// 가장 큰 지도의 전체를 한 번에 칠할 수 있게 한다. 프로빈스 ID 하나는 최대
/// 5바이트의 varint다. 작은 지도에서는 기존 한도를 유지한다.
pub(crate) fn read_limit(provinces: usize) -> usize {
    (64 << 10).max(provinces.saturating_mul(5).saturating_add(64))
}

/// 서버가 여는 방 하나.
#[derive(Debug)]
pub struct Hosted {
    /// 방에 말하는 통로.
    pub handle: RoomHandle,
}

/// 모든 요청이 함께 보는 것.
#[derive(Debug)]
pub struct Server {
    /// 방 이름으로 찾는다.
    pub rooms: BTreeMap<String, Hosted>,
    /// 방들이 함께 쓰는 지도.
    pub maps: Arc<Maps>,
    next_client: AtomicU64,
}

impl Server {
    /// 방들과 지도들로 서버를 만든다.
    pub fn new(rooms: BTreeMap<String, Hosted>, maps: Arc<Maps>) -> Server {
        Server {
            rooms,
            maps,
            next_client: AtomicU64::new(1),
        }
    }

    /// 접속마다 새 번호.
    pub fn new_client_id(&self) -> ClientId {
        // 여러 접속이 동시에 번호를 받아도 겹치지 않는다. 순서는 상관없어서 가장 느슨한
        // 순서(Relaxed)로 충분하다.
        ClientId(self.next_client.fetch_add(1, Ordering::Relaxed))
    }
}

/// 라우터를 만든다. `web`이 있는 디렉토리면 `/`에서 웹 클라이언트를 제공한다.
pub fn router(server: Arc<Server>, web: Option<&Path>) -> Router {
    let router = Router::new()
        .route("/ws", get(websocket))
        .route("/api/match", get(match_info))
        .route("/api/map", get(match_map))
        .route("/api/menu", get(menu))
        .route(
            "/api/replay",
            post(replay).layer(DefaultBodyLimit::max(MOST_ASKED)),
        )
        .with_state(server);
    match web {
        Some(dir) if dir.is_dir() => router
            .fallback_service(ServeDir::new(dir))
            .layer(middleware::from_fn(no_cache_page)),
        _ => router,
    }
}

async fn websocket(ws: WebSocketUpgrade, State(server): State<Arc<Server>>) -> Response {
    // 아무 출처(origin)나 받는다. 쿠키로 하는 인증이 없어서 지킬 것이 없다.
    // 맡기는 계획은 다른 메시지보다 클 수 있다. 나머지는 세션이 `read_limit`까지만 받는다.
    let limit = read_limit(server.maps.most_provinces()).max(MOST_KEPT + 128);
    ws.max_message_size(limit)
        .max_frame_size(limit)
        .on_upgrade(move |socket| session::run(socket, server))
}

#[derive(Deserialize)]
struct MatchQuery {
    #[serde(default)]
    id: String,
    /// 들어올 자리가 없어 기다리는 화면이 묻는 것이면 `1`이다.
    #[serde(default)]
    waiting: u8,
}

#[derive(Deserialize)]
struct MapQuery {
    #[serde(default)]
    id: String,
    /// 볼 지도. 비우면 그 방의 지금 지도다.
    #[serde(default)]
    scenario: String,
}

/// `GET /api/match`의 본문.
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct MatchInfo {
    /// 방의 이름.
    pub id: String,
    /// 어느 판인가. `Welcome.match_key`와 같다. 새 판이면 다른 값이고, 서버를 껐다 켜도 같은 판이면 같다.
    pub match_key: String,
    /// 시나리오의 이름.
    pub scenario: String,
    /// 이 판의 제한 시간(틱). 없으면 0이다.
    pub time_limit: u64,
    /// 시작할 때 빈 진영을 상대가 맡는가.
    pub fill: bool,
    /// 누가 대전의 상대를 찾고 있는가. 그동안은 대전을 누른 사람만 들어올 수 있고, 누구인지는 어디에도 싣지 않는다.
    pub searching: bool,
    /// `LOBBY`, `RUNNING`, `ENDED`.
    pub phase: String,
    /// 지금 틱.
    pub tick: u64,
    /// 호스트의 이름. 접속한 사람이 없으면 JSON에 싣지 않는다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    /// 진영 번호 순.
    pub factions: Vec<FactionInfo>,
}

/// 진영 하나의 자리.
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct FactionInfo {
    /// 진영의 키.
    pub key: String,
    /// 진영의 이름.
    pub name: String,
    /// 들어갈 수 없는가: 살아 있는 연결이 잡고 있거나 상대가 맡았다.
    pub taken: bool,
    /// 잡고 있는 참가자의 이름. 비어 있으면 JSON에 싣지 않는다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub player: Option<String>,
    /// 비어 있지만 연결이 끊긴 사람의 자리이면 그 이름. 아니면 JSON에 싣지 않는다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub away: Option<String>,
    /// 상대가 맡았는가. 아니면 JSON에 싣지 않는다.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub opponent: bool,
    /// `player`와 함께 맡은 다른 사람의 이름. 없으면 JSON에 싣지 않는다. 아래의 둘도 그렇다.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub partners: Vec<String>,
    /// 사람이 앉은 나라에서는 자리를 비운 사람의 이름. 빈 나라에서는 `away` 말고 함께 끊긴 사람의 이름.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing: Vec<String>,
    /// 새로 온 사람이 함께 앉기를 청할 수 있는가.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub shares: bool,
}

async fn match_info(
    Query(query): Query<MatchQuery>,
    State(server): State<Arc<Server>>,
) -> Response {
    let Some(hosted) = server.rooms.get(&query.id) else {
        return (StatusCode::NOT_FOUND, "unknown match\n").into_response();
    };
    let info = hosted.handle.info();
    if query.waiting == 1 && info.keeps_newcomers_out() {
        hosted.handle.knock();
    }
    let body = MatchInfo {
        id: query.id,
        match_key: info.match_key,
        scenario: info.scenario,
        time_limit: info.time_limit.unwrap_or(0),
        fill: info.fill,
        searching: info.searching,
        phase: info.phase.name().into(),
        tick: info.tick,
        host: info.host,
        factions: info
            .factions
            .into_iter()
            .map(|slot| FactionInfo {
                key: slot.key,
                name: slot.name,
                taken: info.searching || slot.player.is_some() || slot.opponent,
                player: slot.player,
                away: slot.away,
                opponent: slot.opponent,
                partners: slot.partners,
                missing: slot.missing,
                shares: slot.shares,
            })
            .collect(),
    };
    json(&body)
}

/// `GET /api/menu`의 본문: 들어오기 전에 고를 수 있는 지도.
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct MenuInfo {
    /// 화면에 보이는 차례다.
    pub maps: Vec<MapInfo>,
    /// 서버를 켤 때 준 지도의 `scenario`. 아직 고른 적이 없는 사람에게 권한다.
    pub first: String,
    /// 튜토리얼이 여는 지도의 `scenario`. 없으면 JSON에 싣지 않는다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tutorial: Option<String>,
    /// 대전이 여는 지도의 `scenario`. 없으면 JSON에 싣지 않는다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub versus: Option<String>,
}

/// 지도 하나.
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct MapInfo {
    /// 시나리오의 이름.
    pub scenario: String,
    /// 이 지도를 고르면 정해지는 제한 시간(틱). 0이면 없다.
    pub time_limit: u64,
    /// 진영 번호 순.
    pub factions: Vec<NationInfo>,
}

/// 지도의 나라 하나.
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct NationInfo {
    /// 진영의 키.
    pub key: String,
    /// 진영의 이름.
    pub name: String,
}

/// `GET /api/menu`. 서버를 켤 때 읽은 것이라 판마다 다르지 않다.
async fn menu(State(server): State<Arc<Server>>) -> Response {
    let maps = server.maps.iter().map(|map| MapInfo {
        scenario: map.scenario().into(),
        time_limit: map.world.time_limit.unwrap_or(0),
        factions: map
            .world
            .factions
            .iter()
            .map(|f| NationInfo {
                key: f.key.clone(),
                name: f.name.clone(),
            })
            .collect(),
    });
    json(&MenuInfo {
        maps: maps.collect(),
        first: server.maps.first().scenario().into(),
        tutorial: server.maps.tutorial().map(Into::into),
        versus: server.maps.versus().map(Into::into),
    })
}

/// JSON 하나를 본문으로. 브라우저가 묵은 것을 보이지 않게 한다.
fn json(body: &impl Serialize) -> Response {
    let headers = [(header::CACHE_CONTROL, "no-store")];
    (headers, axum::Json(body)).into_response()
}

/// `GET /api/map`의 본문: 참가하면 `Welcome`에 실려 올 정적 데이터를 그대로, protobuf로.
///
/// `scenario`를 붙이면 아직 열지 않은 지도도 준다. 켤 때 시나리오와 지도에서 만들어 둔 것이라 판이 어떻게 흘렀는지는 들어 있지 않다.
async fn match_map(Query(query): Query<MapQuery>, State(server): State<Arc<Server>>) -> Response {
    let Some(hosted) = server.rooms.get(&query.id) else {
        return (StatusCode::NOT_FOUND, "unknown match\n").into_response();
    };
    let scenario = match query.scenario {
        empty if empty.is_empty() => hosted.handle.info().scenario,
        asked => asked,
    };
    match server.maps.get(&scenario) {
        Some(map) => protobuf(&map.static_data),
        None => (StatusCode::NOT_FOUND, "unknown map\n").into_response(),
    }
}

/// protobuf 메시지 하나를 본문으로.
fn protobuf(message: &impl prost::Message) -> Response {
    let headers = [
        (header::CONTENT_TYPE, "application/x-protobuf"),
        (header::CACHE_CONTROL, "no-store"),
    ];
    (headers, message.encode_to_vec()).into_response()
}

/// `POST /api/replay`: 끝난 판의 한때를 안개 없이 보여 준다(protocol.md §9). 볼 수 있는지는 방이 정한다.
async fn replay(State(server): State<Arc<Server>>, body: Bytes) -> Response {
    let Ok(asked) = pb::ReplayRequest::decode(body) else {
        return (StatusCode::BAD_REQUEST, "not a ReplayRequest\n").into_response();
    };
    let Some(hosted) = server.rooms.get(&asked.match_id) else {
        return (StatusCode::NOT_FOUND, "unknown match\n").into_response();
    };
    let refused = || (StatusCode::FORBIDDEN, "nothing to watch\n").into_response();
    // 흐르는 판의 방에는 묻지도 않는다. 누가 쏟아부어도 플레이어의 명령이 그 뒤에 서지 않는다.
    if hosted.handle.info().phase != Phase::Ended {
        return refused();
    }
    let (reply, answer) = oneshot::channel();
    let sent = hosted.handle.send(Event::Watch {
        token: asked.session_token,
        match_key: asked.match_key,
        tick: asked.tick,
        reply,
    });
    if !sent.await {
        return (StatusCode::SERVICE_UNAVAILABLE, "the match has stopped\n").into_response();
    }
    // 답 없이 버려졌다: 같은 사람이 새로 청했거나 새 판이 열렸다.
    let Ok(watched) = answer.await else {
        return (StatusCode::CONFLICT, "asked again meanwhile\n").into_response();
    };
    match wire::replay_frame(&watched) {
        Some(frame) => protobuf(&frame),
        None => refused(),
    }
}

/// 페이지 자체(`/`, `*.html`)는 매번 다시 확인하게 해서 새 빌드가 새로고침으로 반영되게 한다.
/// 해시가 붙은 `assets/`의 파일은 기본 캐시를 그대로 둔다.
async fn no_cache_page(request: Request, next: Next) -> Response {
    let path = request.uri().path();
    let is_page = path == "/" || path.ends_with(".html");
    let mut response = next.run(request).await;
    if is_page {
        response
            .headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    }
    response
}

#[cfg(test)]
mod tests {
    use super::{pb, read_limit};
    use prost::Message as _;

    #[test]
    fn a_large_fill_fits_in_one_message() {
        let order = sim::Order::Build {
            facility: sim::Build::Factory,
            provinces: (25_000..50_000).map(sim::ProvinceId).collect(),
            level: 1,
            by: None,
        };
        let msg = pb::ClientMessage {
            msg: Some(pb::client_message::Msg::Command(pb::Command {
                client_seq: u32::MAX,
                cmd: Some(proto::convert::order_message(&order)),
            })),
            match_key: "0".repeat(32),
        };
        assert!(msg.encoded_len() > read_limit(100));
        assert!(msg.encoded_len() <= read_limit(50_000));
    }
}
