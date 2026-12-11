//! 결정론을 지키는 크레이트의 소스에 부동소수점 타입과 해시맵이 없는지 본다
//! (docs/rust-plan.md §4.3).
//!
//! 컴파일러와 clippy가 대부분을 막는다: `sim`은 `no_std`라 `HashMap`이 없고, clippy의
//! `float_arithmetic`이 부동소수점 연산을, `disallowed_types`가 다른 크레이트의 해시맵을
//! 막는다. 그래도 타입 이름으로만 쓰는 `f64`(필드, 변환)와 연산 없이 쓴 리터럴(`let r = 0.5;`)은
//! 린트에 걸리지 않으므로 글자로 한 번 더 찾는다. 결정론을 지키는 크레이트가 늘면
//! `DETERMINISTIC`에, 그 밖의 서버 쪽 크레이트가 늘면 `OTHERS`에 더한다. 서버 쪽 전체에
//! 부동소수점이 없다(§3).
//!
//! `no_std`는 표준 라이브러리의 시계·스레드·파일을 막지만, 그런 것을 쓰는 외부 크레이트를
//! 가져오는 것까지 막지는 않는다. 그래서 `sim`과 `view`가 기대는 크레이트의 목록도 본다
//! (Go의 결정론 린트가 import의 허용 목록으로 하던 일).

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

/// 부동소수점 리터럴이 있는가: `0.5`처럼 숫자 사이의 점, `1.`처럼 점으로 끝나는 수, `1e9`처럼
/// 지수가 붙은 수. 문자열 안(`"1.5"`)과 튜플 필드(`pair.0.1`), 범위(`0..1`), 정수의
/// 메서드(`1.max(2)`)는 아니다.
///
/// 한계: 한 줄씩 보므로 여러 줄에 걸친 문자열과 원시 문자열(`r#"…"#`) 안은 코드로 본다. 그런 곳의
/// 숫자가 잘못 걸리면 그 줄을 고쳐 쓴다. 걸려야 할 것을 놓치는 쪽으로는 틀리지 않는다.
fn has_float_literal(code: &str) -> bool {
    // 큰따옴표 사이(문자열)를 지운다. 따옴표를 짝지어 세므로, 짝에 들지 않는 따옴표(이스케이프한
    // `\"`와 문자 리터럴 `'"'`)를 먼저 지운다.
    let code = code.replace("\\\"", "").replace("'\"'", "");
    let outside: String = code.split('"').step_by(2).collect::<Vec<_>>().join(" ");
    let chars: Vec<char> = outside.chars().collect();
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    let mut i = 0;
    while i < chars.len() {
        let starts_number =
            chars[i].is_ascii_digit() && (i == 0 || !(ident(chars[i - 1]) || chars[i - 1] == '.'));
        if !starts_number {
            i += 1;
            continue;
        }
        // 16진·8진·2진 정수는 건너뛴다(`0x1e5`의 e는 숫자다).
        if chars[i] == '0' && matches!(chars.get(i + 1), Some('x' | 'o' | 'b')) {
            while i < chars.len() && ident(chars[i]) {
                i += 1;
            }
            continue;
        }
        let mut j = i;
        while j < chars.len() && (chars[j].is_ascii_digit() || chars[j] == '_') {
            j += 1;
        }
        let digit_at = |k: usize| chars.get(k).is_some_and(char::is_ascii_digit);
        // 점 뒤에 숫자가 오거나(`0.5`), 아무것도 없거나 숫자·점(범위)·식별자(메서드)가 아닌 글자가
        // 오면(`1.;`, `2. * x`) 부동소수점이다.
        let point = chars.get(j) == Some(&'.')
            && (digit_at(j + 1) || chars.get(j + 1).is_none_or(|&c| !(c == '.' || ident(c))));
        let exponent = matches!(chars.get(j), Some('e' | 'E'))
            && (digit_at(j + 1)
                || (matches!(chars.get(j + 1), Some('+' | '-')) && digit_at(j + 2)));
        if point || exponent {
            return true;
        }
        i = j;
    }
    false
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
            if words.contains(&"f64") && has_float_literal(code) {
                found.push(format!("{}:{}: a float literal", file.display(), n + 1));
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

#[test]
fn float_literals() {
    assert!(has_float_literal("let r = 0.5;"));
    assert!(has_float_literal("let r = 1_000.25;"));
    assert!(has_float_literal("let big = 1e9;"));
    assert!(has_float_literal("let small = 2E-3;"));
    assert!(!has_float_literal("let x = pair.0.1;"));
    assert!(!has_float_literal("for i in 0..10 {}"));
    assert!(!has_float_literal("let m = 1.max(2);"));
    assert!(!has_float_literal("let x = 0x1e5;"));
    assert!(!has_float_literal(r#"let s = "version 1.5";"#));
    assert!(!has_float_literal("let p2e3 = 1;"));
    assert!(has_float_literal("let r = 1.;"));
    assert!(has_float_literal("let r = 2. * x;"));
    assert!(!has_float_literal("let r = 0..=9;"));
    // 짝에 들지 않는 따옴표가 있어도 그 뒤의 코드를 본다.
    assert!(has_float_literal(r#"let q = '"'; let r = 0.5;"#));
    assert!(has_float_literal(r#"let s = "a\"b"; let r = 0.5;"#));
    assert!(!has_float_literal(r#"let s = "say \"1.5\"";"#));
}

/// `[dependencies]` 절의 크레이트 이름들. 개발용(`[dev-dependencies]`)은 빼고 본다.
///
/// 이 함수가 읽지 못하는 모양의 의존 절(`[dependencies.이름]`, `[target.….dependencies]`,
/// `[build-dependencies]`)이 있으면 실패한다. 조용히 건너뛰면 그 의존이 목록 검사를 빠져나간다.
fn dependencies(name: &str) -> Vec<String> {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(name)
        .join("Cargo.toml");
    let text = fs::read_to_string(manifest).unwrap();
    let mut inside = false;
    let mut names = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            inside = line == "[dependencies]";
            assert!(
                inside || line == "[dev-dependencies]" || !line.contains("dependencies"),
                "crates/{name}/Cargo.toml: this test does not read `{line}`; put its crates in \
                 [dependencies] or teach the test to read it"
            );
        } else if inside && !line.is_empty() && !line.starts_with('#') {
            names.push(line.split(['=', ' ']).next().unwrap().to_string());
        }
    }
    names
}

/// 브라우저에서도 돌 수 있는 두 크레이트(`no_std`)는 정해 둔 크레이트에만 기댄다. 하나를 더할
/// 때는 그 크레이트가 시계, 스레드, 운영체제의 난수, 해시맵의 순서에 기대지 않는지 보고 여기에
/// 더한다.
#[test]
fn no_std_crates_depend_only_on_what_is_allowed() {
    assert_eq!(dependencies("sim"), ["sha2"]);
    assert_eq!(dependencies("view"), ["sim"]);
}
