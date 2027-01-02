//! 같은 판을 서버 둘이 열지 못한다(persistence.md §5의 잠금). 실행 파일을 실제로 띄워서 본다.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus};
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use persist::LOG_FILE;
use prost::Message as _;
use proto::pb;
use proto::pb::client_message::Msg;
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

/// 바쁜 기계에서도 넉넉한 시간. 다 되면 바로 넘어간다.
const PATIENCE: Duration = Duration::from_secs(60);

fn data_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data")
}

/// 띄운 서버 하나. 버리면 갑자기 죽인다.
struct Process {
    child: Child,
    /// 서버가 쓴 글(표준 오류).
    said: PathBuf,
}

impl Process {
    /// `home`을 `--state-dir`로 쓰는 서버를 띄운다. `name`은 이 서버의 글을 담을 파일의 이름이다.
    fn spawn(home: &Path, name: &str, addr: &str) -> Process {
        let said = home.join(format!("{name}.txt"));
        let child = Command::new(env!("CARGO_BIN_EXE_sandtable-server"))
            .args(["--addr", addr, "--match", "m", "--no-opponents"])
            .args(["--seed", "42"])
            .args(["--speeds", "5", "--hash-interval", "4"])
            // 스냅샷은 두지 않는다. 도는 판을 읽는 사이에 서버가 오래된 것을 지울 수 있다.
            .args(["--snapshot-interval", "100000"])
            .arg("--state-dir")
            .arg(home)
            .arg("--data")
            .arg(data_dir())
            .stderr(File::create(&said).unwrap())
            .spawn()
            .unwrap();
        Process { child, said }
    }

    fn said(&self) -> String {
        std::fs::read_to_string(&self.said).unwrap()
    }

    /// 접속을 받기 시작하면 그 주소를, 그러지 않고 꺼지면 종료 코드를 돌려준다.
    fn wait(&mut self) -> Result<String, ExitStatus> {
        let started = Instant::now();
        while started.elapsed() < PATIENCE {
            let ended = self.child.try_wait().unwrap();
            let said = self.said();
            // 줄이 다 쓰였을 때만 읽는다.
            let line = said.split_inclusive('\n').find(|l| l.contains("listening"));
            if let Some(line) = line.filter(|l| l.ends_with('\n')) {
                let (_, rest) = line.split_once("addr=").unwrap();
                return Ok(rest.split_whitespace().next().unwrap().to_owned());
            }
            if let Some(status) = ended {
                return Err(status);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("neither listening nor gone: {}", self.said());
    }

    /// 서버를 갑자기 죽인다. 잠금을 풀 틈을 주지 않는다.
    fn kill(mut self) {
        self.child.kill().unwrap();
        self.child.wait().unwrap();
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        // 이미 꺼졌으면 할 일이 없다.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// 같은 판에 서버를 하나 더 띄우면, 기록을 건드리지 않고 까닭을 말하며 꺼진다.
fn assert_second_refused(home: &Path, name: &str, addr: &str) {
    let mut second = Process::spawn(home, name, addr);
    let ended = second.wait();
    let said = second.said();
    let status = ended.expect_err("the second server opened the same match");
    assert_eq!(status.code(), Some(1), "{said}");
    assert!(
        said.contains("another server has this match open"),
        "{said}"
    );
}

/// 판의 호스트.
struct Host {
    socket: WebSocketStream<MaybeTlsStream<TcpStream>>,
    /// 하고 있는 판의 이름. 보내는 말마다 싣는다. 서버는 다른 판을 두고 한 말을 듣지 않는다.
    match_key: String,
}

impl Host {
    async fn join(addr: &str) -> Host {
        let url = format!("ws://{addr}/ws");
        let (socket, _) = tokio_tungstenite::connect_async(url).await.unwrap();
        let mut host = Host {
            socket,
            match_key: String::new(), // `Welcome`이 알려 준다
        };
        host.send(Msg::Hello(pb::Hello {
            protocol_version: proto::PROTOCOL_VERSION,
            match_id: "m".into(),
            faction: "azure".into(),
            player_name: "azure".into(),
            session_token: String::new(),
            ..Default::default()
        }))
        .await;
        host.wait_for_match().await;
        host
    }

    async fn send(&mut self, msg: Msg) {
        let message = pb::ClientMessage {
            msg: Some(msg),
            match_key: self.match_key.clone(),
        };
        self.socket
            .send(Message::Binary(message.encode_to_vec().into()))
            .await
            .unwrap();
    }

    /// `done`이 참인 메시지가 올 때까지 받는다.
    async fn wait(&mut self, what: &str, done: impl Fn(&pb::server_message::Msg) -> bool) {
        let deadline = tokio::time::Instant::now() + PATIENCE;
        loop {
            let frame = tokio::time::timeout_at(deadline, self.socket.next())
                .await
                .unwrap_or_else(|_| panic!("waiting for {what}: timed out"));
            let Message::Binary(bytes) = frame.unwrap().unwrap() else {
                continue;
            };
            let message = pb::ServerMessage::decode(bytes).unwrap();
            let message = message.msg.unwrap();
            if let pb::server_message::Msg::Welcome(welcome) = &message {
                self.match_key.clone_from(&welcome.match_key);
            }
            if done(&message) {
                return;
            }
        }
    }

    /// 판이 열리기를 기다린다: 들어왔을 때와 새 판이 열렸을 때 온다.
    async fn wait_for_match(&mut self) {
        self.wait("the match", |m| {
            matches!(m, pb::server_message::Msg::Welcome(_))
        })
        .await;
    }

    /// 지금부터 `ticks`틱이 흐를 때까지 기다린다.
    async fn ticks(&mut self, ticks: usize) {
        for _ in 0..ticks {
            self.wait("a tick", |m| matches!(m, pb::server_message::Msg::Delta(_)))
                .await;
        }
    }

    async fn wait_for_phase(&mut self, phase: pb::MatchPhase) {
        self.wait(
            phase.as_str_name(),
            |m| matches!(m, pb::server_message::Msg::MatchStatus(s) if s.phase() == phase),
        )
        .await;
    }
}

/// 서버가 켜져 있는데 같은 명령을 한 번 더 치거나 포트만 바꿔 켜도, 하던 판은 이어지고 기록은 온전하다.
/// 첫 서버가 갑자기 죽은 다음에는 바로 다시 열린다.
#[tokio::test(flavor = "multi_thread")]
async fn a_match_that_is_played_cannot_be_opened_by_another_server() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join("m");
    let mut first = Process::spawn(home.path(), "first", "127.0.0.1:0");
    let addr = first.wait().unwrap_or_else(|_| panic!("{}", first.said()));
    let mut host = Host::join(&addr).await;
    host.send(Msg::StartMatch(pb::StartMatch {})).await;
    host.ticks(30).await;

    // 같은 명령을 한 번 더 쳤다. 포트가 아니라 판이 까닭이다: 포트를 보기 전에 이미 기록을 읽기 때문이다.
    assert_second_refused(home.path(), "same-command", &addr);
    // 포트만 다르게 켰다.
    assert_second_refused(home.path(), "other-port", "127.0.0.1:0");

    // 도는 판의 기록을 읽는 것은 막지 않는다. `sandtable-replay`가 부르는 함수다.
    host.ticks(30).await;
    host.send(Msg::SetPause(pb::SetPause { paused: true }))
        .await;
    host.wait(
        "the pause",
        |m| matches!(m, pb::server_message::Msg::MatchStatus(s) if s.paused),
    )
    .await;
    let world = || data::load(&data_dir(), "sample").unwrap();
    let running = persist::verify_dir(world(), &dir).unwrap();
    assert!(running.last_tick >= 56, "{}", running.last_tick);

    // 죽은 서버의 잠금 파일은 남지만 막지 않는다. 판은 그대로 이어진다.
    first.kill();
    assert!(home.path().join("m.lock").exists());
    let mut again = Process::spawn(home.path(), "again", "127.0.0.1:0");
    again.wait().unwrap_or_else(|_| panic!("{}", again.said()));
    let reopened = persist::verify_dir(world(), &dir).unwrap();
    assert_eq!(
        (reopened.last_tick, reopened.final_hash),
        (running.last_tick, running.final_hash)
    );
}

/// 새 판을 열면 판의 디렉토리가 옮겨진다. 그 뒤에도 잠겨 있다.
#[tokio::test(flavor = "multi_thread")]
async fn a_rematch_stays_locked() {
    let home = tempfile::tempdir().unwrap();
    let mut first = Process::spawn(home.path(), "first", "127.0.0.1:0");
    let addr = first.wait().unwrap_or_else(|_| panic!("{}", first.said()));
    let mut host = Host::join(&addr).await;
    host.send(Msg::StartMatch(pb::StartMatch {})).await;
    host.ticks(5).await;
    host.send(Msg::Command(pb::Command {
        client_seq: 1,
        cmd: Some(proto::convert::order_message(&sim::Order::Surrender)),
    }))
    .await;
    host.wait_for_phase(pb::MatchPhase::Ended).await;
    host.send(Msg::Rematch(pb::Rematch {})).await;
    host.wait_for_match().await;
    assert!(home.path().join("m.finished/0001").join(LOG_FILE).exists());

    assert_second_refused(home.path(), "second", "127.0.0.1:0");
    host.send(Msg::StartMatch(pb::StartMatch {})).await;
    host.ticks(5).await;
}
