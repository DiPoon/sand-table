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

/// 소스 파일에서 코드만 남긴다: 주석(`//`, `/* */`), 문자열(`"…"`, 원시 문자열 `r#"…"#`),
/// 문자 리터럴(`'x'`, `'\''`)을 공백으로 바꾼다. 줄의 수와 위치는 그대로라 줄 번호를 알릴 수 있다.
///
/// 이 규칙을 설명하는 주석과 오류 문구가 `f64` 같은 낱말을 쓰고, 문자열에 `"1.5"` 같은 글이
/// 들어갈 수 있어서 그것들을 빼고 본다. 한 글자씩 훑으며 지금 문자열이나 주석 안인지를 기억하므로,
/// 여러 줄에 걸친 문자열과 주석, 문자열 안의 `//`와 `\"`도 바르게 다룬다.
fn code_only(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    // 지운 글자는 공백으로 바꾸되 줄바꿈은 남긴다.
    let blank = |out: &mut String, c: char| out.push(if c == '\n' { '\n' } else { ' ' });
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        if c == '/' && next == Some('/') {
            // 줄 주석: 줄 끝까지.
            while i < chars.len() && chars[i] != '\n' {
                blank(&mut out, chars[i]);
                i += 1;
            }
        } else if c == '/' && next == Some('*') {
            // 블록 주석. 러스트의 블록 주석은 겹칠 수 있다.
            let mut depth = 0;
            while i < chars.len() {
                if chars[i] == '/' && chars.get(i + 1) == Some(&'*') {
                    depth += 1;
                    blank(&mut out, '/');
                    blank(&mut out, '*');
                    i += 2;
                } else if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
                    depth -= 1;
                    blank(&mut out, '*');
                    blank(&mut out, '/');
                    i += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    blank(&mut out, chars[i]);
                    i += 1;
                }
            }
        } else if c == 'r' && raw_prefix(&chars, i) && matches!(next, Some('"' | '#')) {
            // 원시 문자열 `r"…"`, `r#"…"#`(앞에 `b`나 `c`가 붙은 것도): 같은 수의 `#`가 붙은
            // 따옴표에서 끝난다.
            let mut j = i + 1;
            while chars.get(j) == Some(&'#') {
                j += 1;
            }
            if chars.get(j) != Some(&'"') {
                out.push(c); // `r#ident`(원시 식별자) 따위
                i += 1;
                continue;
            }
            let hashes = j - i - 1;
            let mut k = j + 1;
            while k < chars.len() {
                if chars[k] == '"' && (1..=hashes).all(|h| chars.get(k + h) == Some(&'#')) {
                    k += 1 + hashes;
                    break;
                }
                k += 1;
            }
            for &skipped in &chars[i..k.min(chars.len())] {
                blank(&mut out, skipped);
            }
            i = k;
        } else if c == '"' {
            // 보통 문자열: `\`는 다음 글자를 감춘다.
            blank(&mut out, c);
            i += 1;
            while i < chars.len() {
                let d = chars[i];
                blank(&mut out, d);
                i += 1;
                if d == '\\' {
                    if let Some(&escaped) = chars.get(i) {
                        blank(&mut out, escaped);
                        i += 1;
                    }
                } else if d == '"' {
                    break;
                }
            }
        } else if c == '\'' && (next == Some('\\') || chars.get(i + 2) == Some(&'\'')) {
            // 문자 리터럴 `'x'`, `'\n'`, `'\''`. 수명(`'a`)은 닫는 따옴표가 없어 여기 오지 않는다.
            blank(&mut out, c);
            i += 1;
            if chars.get(i) == Some(&'\\') {
                blank(&mut out, '\\');
                i += 1;
            }
            // 감춘 글자 하나(`'\''`의 `'`)를 넘긴 뒤 닫는 따옴표까지.
            if i < chars.len() {
                blank(&mut out, chars[i]);
                i += 1;
            }
            while i < chars.len() && chars[i] != '\'' {
                blank(&mut out, chars[i]);
                i += 1;
            }
            if i < chars.len() {
                blank(&mut out, '\'');
                i += 1;
            }
        } else {
            out.push(c);
            i += 1;
        }
    }
    out
}

/// `chars[at]`의 `r`이 원시 문자열의 머리일 수 있는가: 식별자의 가운데가 아니어야 한다. 바이트
/// 원시 문자열 `br"…"`와 C 원시 문자열 `cr"…"`는 앞에 글자 하나가 더 붙는다.
fn raw_prefix(chars: &[char], at: usize) -> bool {
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    match at {
        0 => true,
        1 => !ident(chars[0]) || matches!(chars[0], 'b' | 'c'),
        _ => !ident(chars[at - 1]) || (matches!(chars[at - 1], 'b' | 'c') && !ident(chars[at - 2])),
    }
}

/// 부동소수점 리터럴이 있는가: `0.5`처럼 숫자 사이의 점, `1.`처럼 점으로 끝나는 수, `1e9`처럼
/// 지수가 붙은 수. 튜플 필드(`pair.0.1`), 범위(`0..1`), 정수의 메서드(`1.max(2)`)는 아니다.
/// `code`는 [`code_only`]를 거친 코드다(문자열과 주석이 없다).
fn has_float_literal(code: &str) -> bool {
    let chars: Vec<char> = code.chars().collect();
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
        let code = code_only(&fs::read_to_string(&file).unwrap());
        for (n, code) in code.lines().enumerate() {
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

/// 한 줄을 [`code_only`]로 거른 뒤 부동소수점 리터럴이 있는지 본다.
fn float_in(line: &str) -> bool {
    has_float_literal(&code_only(line))
}

#[test]
fn float_literals() {
    assert!(float_in("let r = 0.5;"));
    assert!(float_in("let r = 1_000.25;"));
    assert!(float_in("let big = 1e9;"));
    assert!(float_in("let small = 2E-3;"));
    assert!(float_in("let r = 1.;"));
    assert!(float_in("let r = 2. * x;"));
    assert!(!float_in("let x = pair.0.1;"));
    assert!(!float_in("for i in 0..10 {}"));
    assert!(!float_in("let r = 0..=9;"));
    assert!(!float_in("let m = 1.max(2);"));
    assert!(!float_in("let n = [1, 2].len();"));
    assert!(!float_in("let x = 0x1e5;"));
    assert!(!float_in("let p2e3 = 1;"));
}

/// 문자열, 문자 리터럴, 주석 안은 코드가 아니다. 그 뒤의 코드는 그대로 본다.
#[test]
fn strings_chars_and_comments_are_not_code() {
    assert!(!float_in(r#"let s = "version 1.5";"#));
    assert!(!float_in(r#"let s = "say \"1.5\"";"#));
    assert!(!float_in("let r = 1; // 0.5배"));
    assert!(!float_in("let r = 1; /* 0.5 */ let s = 2;"));
    assert!(!float_in(r##"let s = r#"a "1.5" b"#;"##));
    // 문자열이 끝난 뒤의 코드
    assert!(float_in(r#"let q = '"'; let r = 0.5;"#));
    assert!(float_in(r#"let s = "a\"b"; let r = 0.5;"#));
    assert!(float_in(r#"let s = "a\\"; let r = 0.5;"#));
    assert!(float_in(r#"let s = "http://x"; let r = 0.5;"#));
    assert!(float_in(r##"let s = r#"a"b"#; let r = 0.5;"##));
    assert!(!float_in(r##"let s = br#"a"b 0.5"#;"##));
    assert!(float_in(r##"let s = br#"a"b"#; let r = 0.5;"##));
    assert!(float_in(r#"let s = br"C:\"; let r = 0.5;"#));
    assert!(float_in(r#"let s = cr"a\"; let r = 0.5;"#));
    // 줄 맨 앞의 원시 문자열(`\"`가 문자열을 끝낸다)
    assert!(float_in(r#"r"\"; let r = 0.5;"#));
    assert!(float_in(r#"br"\"; let r = 0.5;"#));
    // 식별자 안의 r은 원시 문자열이 아니다. 보통 문자열로 읽으면 `\"`가 따옴표를 감춰 0.5까지
    // 문자열이다(러스트 코드는 아니지만 원시 문자열로 읽지 않는 것을 본다).
    assert!(!float_in(r#"let s = bar"\" 0.5";"#));
    assert!(!float_in(r#"let s = abr"\" 0.5";"#));
    assert!(!float_in(r#"let s = scr"\" 0.5";"#));
    assert!(!float_in(r#"ar"\" 0.5";"#)); // 줄 맨 앞의 식별자 안
    assert!(float_in(r#"(r"\"; let r = 0.5;"#)); // 줄의 둘째 글자, 앞이 식별자가 아니다
    assert!(float_in(r#"cr"\"; let r = 0.5;"#)); // 줄 맨 앞의 C 원시 문자열
    assert!(float_in(r"let c = '\''; let r = 0.5;"));
    // 수명은 문자 리터럴이 아니다
    assert!(float_in("fn f<'a>(x: &'a u8) { let r = 0.5; }"));
    // 여러 줄에 걸친 문자열과 주석: 줄 번호는 그대로다
    let text = "let s = \"a\n1.5\"; let r = 0.5;\n/* 2.5\n*/ let t = 1;";
    let lines: Vec<bool> = code_only(text).lines().map(has_float_literal).collect();
    assert_eq!(lines, [false, true, false, false]);
}

/// `[dependencies]` 절의 크레이트 이름들. 개발용(`[dev-dependencies]`)은 빼고 본다.
///
/// `[dependencies]`와 `[dev-dependencies]` 절 밖에서 `dependencies`라는 글자가 든 줄을 만나면
/// 실패한다. 이 함수가 읽지 못하는 모양으로 적은 의존(`[dependencies.이름]`,
/// `[target.….dependencies]`, `[build-dependencies]`, 절 머리 밖의 `dependencies.이름 = …`)이
/// 목록 검사를 조용히 빠져나가지 못하게 하려는 것이다.
fn dependencies(name: &str) -> Vec<String> {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(name)
        .join("Cargo.toml");
    let text = fs::read_to_string(manifest).unwrap();
    // 지금 어느 절에 있는가.
    let mut section = String::new();
    let mut names = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            section = line.to_string();
        }
        match section.as_str() {
            "[dependencies]" if !line.starts_with('[') => {
                names.push(line.split(['=', ' ', '.']).next().unwrap().to_string());
            }
            "[dependencies]" | "[dev-dependencies]" => {}
            _ => assert!(
                !line.contains("dependencies"),
                "crates/{name}/Cargo.toml: this test does not read `{line}`; put the crate in \
                 [dependencies] as `name = …` or teach the test to read it"
            ),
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
