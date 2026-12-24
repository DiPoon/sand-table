//! 서버의 `--seed`: 주면 그 시드이고, 주지 않으면 켤 때마다 다른 판이다. 있는 판은 어느 쪽이든 제 시드를 지킨다.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Command, Stdio};

use persist::{LOG_FILE, read_header};

/// `home`에 방을 두는 서버를 켜고, 방을 열면 끈다. 서버가 말한 시드와 로그에 적힌 시드가 같은지 보고
/// 돌려준다.
fn opened(home: &Path, args: &[&str]) -> u64 {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let mut child = Command::new(env!("CARGO_BIN_EXE_sandtable-server"))
        .args(["--addr", "127.0.0.1:0", "--match", "m"])
        .args(args)
        .arg("--state-dir")
        .arg(home)
        .arg("--data")
        .arg(data)
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // 서버가 끝나면 줄도 끝나므로, 방을 열지 못한 서버를 끝없이 기다리지 않는다.
    let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
    let said = lines
        .by_ref()
        .map(Result::unwrap)
        .find(|line| line.contains("the seed of this match"));
    child.kill().unwrap();
    child.wait().unwrap();
    let said = said.unwrap();
    let said = said.split("seed=").nth(1).unwrap().split(' ').next();
    let seed = read_header(&home.join("m").join(LOG_FILE)).unwrap().seed;
    assert_eq!(said.unwrap().parse(), Ok(seed));
    seed
}

#[test]
fn a_match_has_the_seed_that_was_given_or_one_of_its_own() {
    let homes = [(); 3].map(|()| tempfile::tempdir().unwrap());
    let given = opened(homes[0].path(), &["--seed", "42"]);
    assert_eq!(given, 42);
    let picked = opened(homes[1].path(), &[]);
    let another = opened(homes[2].path(), &[]);
    assert_ne!(picked, another, "켤 때마다 같은 시드다");

    // 다시 켠 서버는 로그의 시드를 쓴다.
    assert_eq!(opened(homes[0].path(), &[]), 42);
    assert_eq!(opened(homes[1].path(), &[]), picked);
    assert_eq!(opened(homes[1].path(), &["--seed", "42"]), picked);
}
