//! 실행 파일이 시드와 시나리오의 방침을 판에 넘기는가. 서버를 진짜로 띄워, 서버가 한 말(로그)로 본다.
//!
//! `--seed`를 주면 그 시드이고, 주지 않으면 새 판마다 다르다. 있는 판은 어느 쪽이든 제 시드를 지킨다.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use persist::{LOG_FILE, read_header};
use prost::Message as _;
use proto::pb;
use proto::pb::client_message::Msg;
use tokio_tungstenite::tungstenite::Message;

/// 바쁜 기계에서도 넉넉한 시간. 서버가 이만큼 말이 없으면 검사가 실패한다.
const PATIENCE: Duration = Duration::from_secs(60);

fn data() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data")
}

/// 띄운 서버 하나. 버리면 갑자기 죽인다.
struct Server {
    child: Child,
    /// 서버가 쓴 줄. 스레드 하나가 읽어 보낸다.
    said: mpsc::Receiver<String>,
}

impl Server {
    /// `home`에 방을 두는 서버를 켠다.
    fn start(home: &Path, args: &[&str]) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_sandtable-server"))
            .args(["--addr", "127.0.0.1:0", "--match", "m"])
            .args(args)
            .arg("--state-dir")
            .arg(home)
            .arg("--data")
            .arg(data())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let lines = BufReader::new(child.stderr.take().unwrap()).lines();
        let (say, said) = mpsc::channel();
        std::thread::spawn(move || {
            for line in lines.map_while(Result::ok) {
                if say.send(line).is_err() {
                    break; // 검사가 끝났다
                }
            }
        });
        Self { child, said }
    }

    /// `what`이 든 줄이 나올 때까지 읽는다. 읽은 줄을 모두 돌려주고, 마지막이 그 줄이다.
    fn until(&self, what: &str) -> Vec<String> {
        let mut said = Vec::new();
        while !said.last().is_some_and(|line: &String| line.contains(what)) {
            let next = self.said.recv_timeout(PATIENCE);
            said.push(next.unwrap_or_else(|e| panic!("{e} before {what:?}: {said:#?}")));
        }
        said
    }

    /// `what`이 든 줄에서 `key=` 뒤의 값.
    fn value(&self, what: &str, key: &str) -> String {
        let said = self.until(what);
        let (_, rest) = said.last().unwrap().split_once(key).unwrap();
        rest.split(' ').next().unwrap().to_owned()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// 서버를 켜서 방을 열게 하고 끈다. 서버가 말한 시드와 로그에 적힌 시드가 같은지 보고 돌려준다.
fn opened(home: &Path, args: &[&str]) -> u64 {
    let said = Server::start(home, args).value("the seed of this match", "seed=");
    let seed = read_header(&home.join("m").join(LOG_FILE)).unwrap().seed;
    assert_eq!(said.parse(), Ok(seed));
    seed
}

#[test]
fn a_match_has_the_seed_that_was_given_or_one_of_its_own() {
    let homes = [(); 3].map(|()| tempfile::tempdir().unwrap());
    let given = opened(homes[0].path(), &["--seed", "42"]);
    assert_eq!(given, 42);
    let picked = opened(homes[1].path(), &[]);
    let another = opened(homes[2].path(), &[]);
    assert_ne!(picked, another, "새 판마다 같은 시드다");

    // 다시 켠 서버는 로그의 시드를 쓴다.
    assert_eq!(opened(homes[0].path(), &[]), 42);
    assert_eq!(opened(homes[1].path(), &[]), picked);
    assert_eq!(opened(homes[1].path(), &["--seed", "42"]), picked);
}

/// 유럽을 시드 42로 열고 도나우로 시작했다가 나간다. 그때까지 서버가 한 말을 돌려준다.
async fn seats_of_europe(args: &[&str]) -> String {
    let home = tempfile::tempdir().unwrap();
    let args = [&["--scenario", "europe", "--seed", "42"], args].concat();
    let server = Server::start(home.path(), &args);
    let addr = server.value("listening", "addr=");
    let url = format!("ws://{addr}/ws");
    let (mut socket, _) = tokio_tungstenite::connect_async(url).await.unwrap();
    let frame = |msg, match_key| {
        let msg = Some(msg);
        let message = pb::ClientMessage { msg, match_key };
        Message::Binary(message.encode_to_vec().into())
    };
    let hello = Msg::Hello(pb::Hello {
        protocol_version: proto::PROTOCOL_VERSION,
        match_id: "m".into(),
        faction: "danube".into(),
        player_name: "danube".into(),
        session_token: String::new(),
        ..Default::default()
    });
    socket.send(frame(hello, String::new())).await.unwrap();
    // 처음 오는 것이 `Welcome`이다. 거기 든 판의 이름을 실어야 서버가 듣는다.
    let first = tokio::time::timeout(PATIENCE, socket.next()).await.unwrap();
    let Message::Binary(bytes) = first.unwrap().unwrap() else {
        panic!("not a message of the protocol")
    };
    let first = pb::ServerMessage::decode(bytes).unwrap().msg;
    let Some(pb::server_message::Msg::Welcome(welcome)) = first else {
        panic!("{first:?}")
    };
    let start = Msg::StartMatch(pb::StartMatch {});
    socket.send(frame(start, welcome.match_key)).await.unwrap();
    let mut said = Vec::new();
    for _ in 0..9 {
        said.extend(server.until("opponent seated"));
    }
    drop(socket);
    said.extend(server.until("player left"));
    said.join("\n")
}

/// 시나리오에 적힌 방침과 판의 시드가 앉은 상대까지 간다. 로그는 켰을 때만 방침을 말한다: 혼자 하는 사람은
/// 서버를 제 터미널에서 띄운다.
#[tokio::test(flavor = "multi_thread")]
async fn the_policies_of_the_scenario_reach_the_seats_and_only_debug_tells() {
    let said = seats_of_europe(&["--log-level", "debug"]).await;
    let (world, written) = data::load_with_policies(&data(), "europe").unwrap();
    let written: Vec<_> = written.into_iter().map(server::seat::written).collect();
    let settled = opponent::settle(&written, 42);
    for (faction, policy) in world.factions.iter().zip(settled) {
        let told = format!("faction={} policy={policy:?}", faction.name);
        let expected = faction.key != "danube";
        assert_eq!(said.contains(&told), expected, "{told}\n{said}");
    }

    let said = seats_of_europe(&[]).await.to_lowercase();
    for word in ["policy", "attack", "defend"] {
        assert!(!said.contains(word), "{word}\n{said}");
    }
}
