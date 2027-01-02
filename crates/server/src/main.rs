//! `sandtable-server`: 방 하나를 WebSocket으로 연다.
//!
//! ```sh
//! sandtable-server                                   # http://127.0.0.1:8080, 상태는 var/default/
//! sandtable-server --scenario generated --state-dir var/generated
//! sandtable-server --in-memory                       # 파일에 남기지 않는 판(테스트용)
//! ```

use std::collections::BTreeMap;
use std::io::IsTerminal;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, anyhow};
use clap::Parser;
use server::http::{self, Hosted, Server};
use server::maps::Maps;
use server::room::{Room, RoomConfig};
use server::room_loop;
use tokio::net::TcpListener;
use tokio::sync::oneshot;

/// 명령줄 옵션. 이름은 옛 Go 서버와 같고 줄표가 둘이다(`--addr`). 경로의 기본값은 레포의 루트에서
/// 띄운다고 보고 정한다(`data`, `var`, `client/dist`).
#[derive(Debug, Parser)]
#[command(name = "sandtable-server", about = "Hosts one match over WebSocket")]
struct Options {
    /// Listen address
    #[arg(long, default_value = "127.0.0.1:8080")]
    addr: String,
    /// Data directory
    #[arg(long, default_value = "data")]
    data: PathBuf,
    /// Map a new match opens on: the name of a scenario. A saved match keeps its own, and the host can pick another in the lobby
    #[arg(long, default_value = "sample")]
    scenario: String,
    /// Match ID: letters, digits, - and _
    #[arg(long = "match", default_value = "default")]
    match_id: String,
    /// Seed for a new match (an existing match keeps its own). Left out, each start picks another
    #[arg(long)]
    seed: Option<u64>,
    /// Directory for command logs and snapshots; the match lives in STATE_DIR/MATCH
    #[arg(long, default_value = "var")]
    state_dir: PathBuf,
    /// Keep the match in memory only: no command log, no snapshots, no recovery
    #[arg(long, conflicts_with = "state_dir")]
    in_memory: bool,
    /// Ticks between state hashes in the log
    #[arg(long, default_value_t = 24)]
    hash_interval: u64,
    /// Ticks between snapshots (multiple of hash-interval)
    #[arg(long, default_value_t = 720)]
    snapshot_interval: u64,
    /// Start with the lobby's "opponents take the factions nobody holds" turned off
    #[arg(long)]
    no_opponents: bool,
    /// How long someone who wants a versus match is looked an opponent for, before the computer takes the seat. 0 = not at all
    #[arg(long, default_value_t = 30)]
    search_seconds: u32,
    /// Tick interval in ms for each speed level
    #[arg(long, default_value = "1000,500,250,100,50", value_delimiter = ',')]
    speeds: Vec<u64>,
    /// Directory of the built web client, served at / if it exists
    #[arg(long, default_value = "client/dist")]
    web: PathBuf,
    /// Least important lines to log: error, warn, info, debug or trace. debug gives away the policies of opponents
    #[arg(long, default_value = "info")]
    log_level: tracing::Level,
}

/// HTTP 서버가 열린 연결을 정리하기를 기다리는 시간.
const HTTP_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(3);

fn main() -> ExitCode {
    let options = Options::parse();
    // 터미널이 아니면(파일이나 다른 프로그램으로 넘기면) 색 코드를 넣지 않는다.
    let colors = std::io::stderr().is_terminal();
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_ansi(colors)
        .with_max_level(options.log_level)
        .init();
    match run(options) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            // `{:#}`는 오류와 그 원인들을 한 줄에 이어 쓴다.
            tracing::error!(error = format!("{e:#}"), "fatal");
            ExitCode::FAILURE
        }
    }
}

fn run(options: Options) -> anyhow::Result<()> {
    // 지도는 모두 지금 읽는다. 대기실에서 바꿀 때 디스크를 읽지 않는다.
    let maps = Maps::load(&options.data, &options.scenario)
        .with_context(|| format!("loading the maps of {}", options.data.display()))?;

    // 새 판의 시드. 판의 난수는 모두 이 수 하나에서 나온다. 주지 않으면 운영체제의 난수로 고른다. 저장된 판이
    // 있으면 방이 이것을 버리고 로그의 시드를 쓴다.
    let seed = match options.seed {
        Some(seed) => seed,
        None => getrandom::u64().map_err(|e| anyhow!("no random seed from the system: {e}"))?,
    };

    // 방을 연다. 로그가 있으면 복구한다. 디스크를 읽으므로 런타임을 만들기 전에 한다.
    let room = Room::open(RoomConfig {
        id: options.match_id.clone(),
        maps: Arc::clone(&maps),
        seed,
        dir: (!options.in_memory).then(|| options.state_dir.join(&options.match_id)),
        hash_interval: options.hash_interval,
        snapshot_interval: options.snapshot_interval,
        speeds: options
            .speeds
            .iter()
            .copied()
            .map(Duration::from_millis)
            .collect(),
        fill: !options.no_opponents,
        search: Duration::from_secs(options.search_seconds.into()),
    })?;
    // 복구한 판이면 옵션이 아니라 로그에 있던 시드다. 같은 판을 다시 만들려면 이 수를 `--seed`로 준다.
    tracing::info!(r#match = %options.match_id, seed = room.state().seed, "the seed of this match");
    let world = room.world();
    let scenario = world.scenario.clone();
    let (provinces, divisions) = (world.provinces.len(), world.initial_divisions.len());

    // 방의 루프가 디스크를 기다릴 때 `block_in_place`를 쓰므로 여러 스레드의 런타임이어야
    // 한다(room_loop 모듈의 맨 위 주석).
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async move {
        let listener = TcpListener::bind(&options.addr)
            .await
            .with_context(|| format!("listening on {}", options.addr))?;
        let addr = listener.local_addr()?;

        let (handle, room_task) = room_loop::spawn(room, shutdown_signal());
        let mut rooms = BTreeMap::new();
        rooms.insert(
            options.match_id.clone(),
            Hosted { handle },
        );
        let app = http::router(Arc::new(Server::new(rooms, maps)), Some(&options.web));
        let (stop_http, http_stopped) = oneshot::channel::<()>();
        let http_task = tokio::spawn(async move {
            axum::serve(listener, app)
                .with_graceful_shutdown(async {
                    let _ = http_stopped.await;
                })
                .await
        });

        tracing::info!(
            addr = %addr,
            r#match = %options.match_id,
            scenario = %scenario,
            provinces,
            divisions,
            "listening"
        );
        if options.web.is_dir() {
            tracing::info!(dir = %options.web.display(), url = %format!("http://{addr}/"), "serving web client");
        } else {
            tracing::info!(dir = %options.web.display(), "no web client; build it with `make client`");
        }

        // 방은 종료 신호를 받으면(마지막 해시와 스냅샷을 남긴 뒤) 또는 로그를 쓰지 못하면 멈춘다.
        let (_room, result) = room_task.await.context("the match task panicked")?;
        let _ = stop_http.send(());
        match tokio::time::timeout(HTTP_SHUTDOWN_TIMEOUT, http_task).await {
            Ok(Ok(Ok(()))) | Err(_) => {}
            Ok(Ok(Err(e))) => tracing::warn!(error = %e, "http shutdown"),
            Ok(Err(e)) => tracing::warn!(error = %e, "the http task panicked"),
        }
        tracing::info!("stopped");
        result.context("the match stopped")
    })
}

/// Ctrl-C나 SIGTERM을 기다린다.
async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::terminate()) {
            Ok(mut terminate) => {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = terminate.recv() => {}
                }
                return;
            }
            Err(e) => {
                tracing::warn!(error = %e, "cannot listen for SIGTERM; only Ctrl-C stops the server")
            }
        }
    }
    if let Err(e) = tokio::signal::ctrl_c().await {
        tracing::error!(error = %e, "cannot listen for Ctrl-C");
        std::future::pending::<()>().await;
    }
}
