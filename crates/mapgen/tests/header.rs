//! 파일의 첫 줄: 다시 만드는 명령. 데이터 디렉토리가 기본값이 아니면 `--data`를 적고, 그 줄을
//! 명령을 돌린 곳의 셸에 붙여 넣으면 같은 자리에 같은 파일이 만들어진다.

#![allow(clippy::unwrap_used)]

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use mapgen::write::breaks_comment;
use mapgen::{DEFAULT_DATA, GENERATED_MARK, Map, Options, WriteError};

fn small() -> Map {
    common::make(&Options {
        land: 60,
        ..Options::default()
    })
}

fn first_line(text: &str) -> &str {
    text.lines().next().unwrap()
}

/// 기본 디렉토리는 어떻게 적어도 첫 줄에 넣지 않고, 다른 디렉토리는 정리해서 넣는다.
#[test]
fn the_header_names_the_data_directory() {
    let map = small();
    let main = std::path::MAIN_SEPARATOR_STR;
    for dir in [
        DEFAULT_DATA,
        "data/",
        "./data",
        "maps/../data",
        &format!(".{main}data{main}"),
    ] {
        let line = map.map_yaml(Path::new(dir));
        assert!(
            !first_line(&line).contains("--data"),
            "{dir:?}: {}",
            first_line(&line)
        );
    }
    let tmp = format!("{main}tmp{main}x");
    let cases = [
        (tmp.clone(), tmp.clone()),
        (format!("{tmp}{main}"), tmp.clone()), // 쓰는 자리 그대로
        (String::new(), ".".to_string()),
    ];
    for (dir, want) in cases {
        let line = map.map_yaml(Path::new(&dir));
        assert!(
            first_line(&line).ends_with(&format!(" --data {want}")),
            "{dir:?}: {}",
            first_line(&line)
        );
    }
    // 윈도우의 공유 폴더 뿌리는 끝의 구분자 없이.
    if cfg!(windows) {
        for (dir, want) in [
            (r"\\srv\my share\", r"'\\srv\my share'"),
            (r"\\srv\share\", r"\\srv\share"),
        ] {
            let line = map.map_yaml(Path::new(dir));
            assert!(
                first_line(&line).ends_with(&format!(" --data {want}")),
                "{dir:?}: {line}"
            );
        }
    }
}

/// 첫 줄(YAML 주석)에 들어갈 수 없는 디렉토리는 거부하고, 아무것도 만들지 않는다.
#[test]
fn a_directory_that_breaks_the_header_is_refused() {
    let map = small();
    let root = tempfile::tempdir().unwrap();
    for bad in [
        "\n", "\r", "\u{85}", "\u{2028}", "\u{2029}", "\u{b}", "\u{7f}", "\u{fffe}",
    ] {
        let dir = root.path().join(format!("a{bad}b"));
        let refused = matches!(map.write(&dir), Err(WriteError::BadDirectory(_)));
        assert!(refused, "{dir:?} written");
        assert!(!dir.exists(), "{dir:?} created");
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let dir = root.path().join(std::ffi::OsStr::from_bytes(b"a\xffb"));
        assert!(
            matches!(map.write(&dir), Err(WriteError::BadDirectory(_))),
            "a name that is not UTF-8 was written"
        );
        assert!(!dir.exists());
    }
    // 탭은 한 줄 안에 머문다: 서버가 읽는다. (윈도우는 파일 이름에 제어 문자를 받지 않는다.)
    if cfg!(unix) {
        common::load_in(&map, &root.path().join("a\tb"));
    }
}

/// `breaks_comment`는 서버의 YAML 읽기가 주석 한 줄 안에서 읽지 못하는 것을 정확히 거부한다.
/// 기본 평면의 모든 글자와 그 위의 몇 글자를 본다.
///
/// 하나 다른 것은 YAML 1.1이 줄바꿈으로 치는 세 글자(NEL, LS, PS)다. 러스트 로더(YAML 1.2)는
/// 주석 안에서 읽지만, 옛 Go 로더(YAML 1.1)는 거기서 주석을 끝낸다. 두 로더가 모두 읽게 거부한다.
#[test]
fn breaks_comment_matches_the_yaml_reader() {
    let above = ['\u{10000}', '\u{1fffe}', '\u{10fffd}', '\u{10ffff}'];
    let chars = (0..=0xffff).filter_map(char::from_u32).chain(above);
    for c in chars {
        let text = format!("# a{c}b: 2\nx: 1\n");
        let read = serde_saphyr::from_str::<BTreeMap<String, i64>>(&text);
        let breaks = read.map_or(true, |map| map.len() != 1);
        let yaml_1_1_break = matches!(c, '\u{85}' | '\u{2028}' | '\u{2029}');
        assert_eq!(
            breaks_comment(c),
            breaks || yaml_1_1_break,
            "U+{:04X}",
            u32::from(c)
        );
    }
}

/// 이 기계에서 첫 줄을 붙여 넣는 셸: 윈도우는 PowerShell, 그 밖은 POSIX 셸.
fn shell_command(line: &str) -> Command {
    let program = env!("CARGO_BIN_EXE_sandtable-mapgen");
    if cfg!(windows) {
        let quoted = format!("'{}'", program.replace('\'', "''"));
        let mut command = Command::new("powershell");
        command.args(["-NoProfile", "-NonInteractive", "-Command"]);
        command.arg(format!("& {quoted} {line}"));
        command
    } else {
        let mut command = Command::new("sh");
        command
            .arg("-c")
            .arg(format!("exec \"$0\" {line}"))
            .arg(program);
        command
    }
}

/// 첫 줄의 명령을 그 자리의 셸에 붙여 넣으면 같은 자리에 같은 파일이 만들어진다.
#[test]
fn the_header_command_runs() {
    let shell = if cfg!(windows) { "powershell" } else { "sh" };
    if Command::new(shell)
        .arg("-c")
        .arg("exit 0")
        .output()
        .is_err()
        && Command::new(shell)
            .args(["-NoProfile", "-Command", "exit 0"])
            .output()
            .is_err()
    {
        eprintln!("needs {shell}: the header quotes for it");
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let work = root.path().join("work"); // 명령을 돌리는 곳(레포의 루트에 해당). 기본 디렉토리는 그 안의 data다
    let elsewhere = root.path().join("my data").join("it's ‘q’");
    let trailing = format!(
        "{}{}",
        root.path().join("other data").display(),
        std::path::MAIN_SEPARATOR
    );
    let cases: [(&[&str], Option<String>); 6] = [
        (
            &[
                "--seed",
                "3",
                "--name",
                "copy",
                "--land",
                "60",
                "--factions",
                "3",
                "--spacing",
                "12",
            ],
            None,
        ),
        (&["--name", "whole", "--land", "60"], None), // 기본 간격
        (
            &["--seed", "5", "--name", "elsewhere", "--land", "60"],
            Some(elsewhere.display().to_string()),
        ),
        (
            &["--seed", "6", "--name", "trailing", "--land", "60"],
            Some(trailing),
        ), // 탭 완성이 주는 모양
        (
            &["--seed", "7", "--name", "dash", "--land", "60"],
            Some("-maps.v2".to_string()),
        ), // PowerShell은 -a.b를 나눈다
        (
            &["--seed", "8", "--name", "equals", "--land", "60"],
            Some("=data".to_string()),
        ), // zsh: 명령의 경로
    ];
    fs::create_dir_all(&work).unwrap();
    for (args, dir) in cases {
        let data = match &dir {
            Some(d) => work.join(d),
            None => work.join(DEFAULT_DATA),
        };
        common::copy_rules(&data);
        let mut first = Command::new(env!("CARGO_BIN_EXE_sandtable-mapgen"));
        first.current_dir(&work).args(args);
        if let Some(d) = &dir {
            first.arg("--data").arg(d);
        }
        assert!(first.output().unwrap().status.success(), "{args:?} {dir:?}");
        let name = args[args.iter().position(|&a| a == "--name").unwrap() + 1];
        let files: [PathBuf; 2] = [
            data.join("maps").join(format!("{name}.yaml")),
            data.join("scenarios").join(format!("{name}.yaml")),
        ];
        let before = files.each_ref().map(|f| fs::read(f).unwrap());
        for f in &files {
            fs::remove_file(f).unwrap();
        }
        let text = String::from_utf8(before[0].clone()).unwrap();
        let line = first_line(&text)
            .strip_prefix(GENERATED_MARK)
            .unwrap()
            .trim_start();
        let again = shell_command(line).current_dir(&work).output().unwrap();
        assert!(
            again.status.success(),
            "{line}: {}",
            String::from_utf8_lossy(&again.stderr)
        );
        let after = files.each_ref().map(|f| fs::read(f).ok());
        assert!(
            after[0].as_ref() == Some(&before[0]) && after[1].as_ref() == Some(&before[1]),
            "{line} makes other files, or elsewhere"
        );
    }
}
