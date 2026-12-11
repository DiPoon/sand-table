//! 결정론을 지키는 크레이트의 소스에 부동소수점 타입과 해시맵이 없는지 본다
//! (docs/rust-plan.md §4.3).
//!
//! 컴파일러와 clippy가 대부분을 막는다: `sim`은 `no_std`라 `HashMap`이 없고, clippy의
//! `float_arithmetic`이 부동소수점 연산을, `disallowed_types`가 다른 크레이트의 해시맵을
//! 막는다. 그래도 타입 이름으로만 쓰는 `f64`(필드, 변환)는 린트에 걸리지 않으므로 글자로
//! 한 번 더 찾는다. 결정론을 지키는 크레이트가 늘면 `DETERMINISTIC`에, 그 밖의 서버
//! 쪽 크레이트가 늘면 `OTHERS`에 더한다. 서버 쪽 전체에 부동소수점이 없다(§3).

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::{Path, PathBuf};

/// 결정론을 지키는 크레이트: 부동소수점도 해시맵도 없다(docs/rust-plan.md §4.3).
const DETERMINISTIC: [&str; 5] = ["sim", "data", "view", "persist", "mapgen"];
/// 그 밖의 서버 쪽 크레이트: 부동소수점이 없다(docs/rust-plan.md §3).
const OTHERS: [&str; 3] = ["proto", "server", "tools"];
const FLOATS: [&str; 2] = ["f32", "f64"];
const HASH_MAPS: [&str; 2] = ["HashMap", "HashSet"];

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// `word`가 식별자의 일부가 아니라 낱말로 나오는가(`f64`는 찾고 `buf64`는 건너뛴다).
///
/// 숫자 리터럴의 접미사(`1.5f64`, `2.0_f64`)도 찾는다. 앞에 붙은 식별자 글자들이 숫자로
/// 시작하면 식별자가 아니라 숫자의 일부이기 때문이다. clippy의 `float_arithmetic`은 연산자만
/// 보므로 `2.0_f64.sqrt()` 같은 메서드 호출은 여기서 잡아야 한다.
fn has_word(line: &str, word: &str) -> bool {
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    line.match_indices(word).any(|(at, _)| {
        let after = line[at + word.len()..].chars().next();
        if after.is_some_and(ident) {
            return false;
        }
        // 바로 앞에 붙은 식별자 글자들. 비어 있으면 낱말이고, 숫자로 시작하면 리터럴의 접미사다.
        // 다만 16진·8진·2진 정수(`0xf64`)는 `f64`가 접미사가 아니라 숫자의 일부다.
        let mut prefix: Vec<char> = line[..at].chars().rev().take_while(|&c| ident(c)).collect();
        prefix.reverse();
        match prefix.as_slice() {
            [] => true,
            ['0', 'x' | 'o' | 'b', ..] => false,
            [first, ..] => first.is_ascii_digit(),
        }
    })
}

/// 크레이트 `name`의 소스에서 `words`가 나오는 곳을 `found`에 적는다.
fn find_words(name: &str, words: &[&str], found: &mut Vec<String>) {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut files = Vec::new();
    rust_files(&root.join(name).join("src"), &mut files);
    assert!(!files.is_empty(), "no sources under crates/{name}/src");
    for file in files {
        let text = fs::read_to_string(&file).unwrap();
        for (n, line) in text.lines().enumerate() {
            // 주석은 설명이라 건너뛴다(이 규칙을 설명하는 주석이 이 낱말들을 쓴다).
            let code = line.split("//").next().unwrap_or("");
            for word in words {
                if has_word(code, word) {
                    found.push(format!("{}:{}: {word}", file.display(), n + 1));
                }
            }
        }
    }
}

#[test]
fn no_floats_or_hash_maps_in_deterministic_crates() {
    let mut found = Vec::new();
    for name in DETERMINISTIC {
        find_words(name, &[FLOATS, HASH_MAPS].concat(), &mut found);
    }
    assert!(
        found.is_empty(),
        "forbidden in deterministic crates:\n{}",
        found.join("\n")
    );
}

/// 생성 코드(`proto/src/gen`)도 함께 본다. 스키마에 `float`, `double`이 생기면 걸린다.
#[test]
fn no_floats_anywhere_on_the_server_side() {
    let mut found = Vec::new();
    for name in OTHERS {
        find_words(name, &FLOATS, &mut found);
    }
    assert!(
        found.is_empty(),
        "floats on the server side:\n{}",
        found.join("\n")
    );
}

#[test]
fn word_matching() {
    assert!(has_word("let x: f64 = 1;", "f64"));
    assert!(!has_word("let buf64 = 1;", "f64"));
    assert!(!has_word("let f64x = 1;", "f64"));
    assert!(!has_word("let x_f64 = 1;", "f64"));
    // 숫자 리터럴의 접미사
    assert!(has_word("let x = 2.0_f64.sqrt();", "f64"));
    assert!(has_word("let x = 1.5f64;", "f64"));
    assert!(has_word("let x = 3f32;", "f32"));
    // 16진 정수의 일부는 부동소수점이 아니다
    assert!(!has_word("let x = 0xf64;", "f64"));
    assert!(!has_word("let x = 0x1f32;", "f32"));
}
