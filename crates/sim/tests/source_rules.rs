//! 결정론을 지키는 크레이트의 소스에 부동소수점과 해시맵이 없는지, `no_std` 크레이트가 정해 둔
//! 크레이트에만 기대는지 본다(docs/rust-plan.md §4.3).
//!
//! 컴파일러와 clippy가 대부분을 막는다: `sim`은 `no_std`라 `HashMap`이 없고, clippy의
//! `float_arithmetic`이 부동소수점 연산을, `disallowed_types`가 다른 크레이트의 해시맵을
//! 막는다. 그래도 타입 이름으로만 쓰는 `f64`(필드, 변환)와 연산 없이 쓴 리터럴(`let r = 0.5;`)은
//! 린트에 걸리지 않으므로 소스를 한 번 더 본다. 결정론을 지키는 크레이트가 늘면
//! `DETERMINISTIC`에, 그 밖의 서버 쪽 크레이트가 늘면 `OTHERS`에 더한다. 어느 쪽에도 넣지 않은 크레이트가
//! 있으면 실패한다. 서버 쪽 전체에 부동소수점이 없다(§3).
//!
//! 소스는 글자로 읽지 않고 러스트의 토큰으로 읽는다. 토큰으로 나누는 일은 `proc-macro2`의
//! 렉서(컴파일러의 어휘 규칙을 따르도록 만든 것. 컴파일러가 거부하는 드문 모양을 받아들이기는
//! 한다)가 하고, 리터럴이 수인지 문자열인지는 `syn`이 가른다.
//! 그래서 주석은 처음부터 없고, 문자열 안의 `"1.5"`나 `f64`는 문자열 토큰 하나일 뿐이다.
//!
//! `no_std`는 표준 라이브러리의 시계·스레드·파일을 막지만, 그런 것을 쓰는 외부 크레이트를
//! 가져오는 것까지 막지는 않는다. 그래서 `sim`, `view`, `staff`, `opponent`가 기대는 크레이트의 목록도 본다
//! (Go의 결정론 린트가 import의 허용 목록으로 하던 일). 목록은 Cargo에게 묻는다
//! (`cargo metadata`). 그 크레이트 안에 `extern crate std;`를 적으면 표준 라이브러리가 통째로
//! 돌아오므로 그 줄도 막는다. 전역 상태(`static`)와, 빌드나 실행마다 달라지는 값(주소, `TypeId`)은 `core`에도
//! 있어 이름으로 막는다.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::str::FromStr;

use proc_macro2::{Delimiter, Group, TokenStream, TokenTree};
use syn::Lit;

/// 결정론을 지키는 크레이트: 부동소수점도 해시맵도 없다(docs/rust-plan.md §4.3).
const DETERMINISTIC: [&str; 7] = [
    "sim", "data", "view", "persist", "mapgen", "staff", "opponent",
];
/// 그 밖의 서버 쪽 크레이트: 부동소수점이 없다(docs/rust-plan.md §3).
const OTHERS: [&str; 4] = ["proto", "server", "tools", "staff-client"];
/// `#![no_std]`인 크레이트. 소스에서 다시 세어 견준다.
const NO_STD: [&str; 4] = ["opponent", "sim", "staff", "view"];
/// 부동소수점 타입의 이름. 뒤의 둘은 C의 이름으로 부르는 같은 타입이다(`core::ffi`).
const FLOATS: [&str; 6] = ["f16", "f32", "f64", "f128", "c_float", "c_double"];
const HASH_MAPS: [&str; 2] = ["HashMap", "HashSet"];
/// 데이터, 시드, 명령에 없는 것을 `core`만으로 들여오는 이름: 판과 판 사이에 남는 전역 상태와, 실행이나 빌드마다
/// 달라지는 값(메모리의 주소, 타입의 번호). 바뀌지 않는 표는 `static`이 아니라 `const`로 적는다. `type_id`는 부르는
/// 것만 본다([`collect`]).
const HIDDEN_INPUTS: [&str; 6] = [
    "static",
    "thread_local",
    "TypeId",
    "type_id",
    "addr",
    "expose_provenance",
];

/// 레포의 `crates/`.
fn crates_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}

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

/// 러스트 소스 하나에서 금지한 것이 나오는 자리: (줄 번호, 무엇).
///
/// - 이름(식별자)이 `names`의 하나인 곳. `let x: f64`의 `f64`, `HashMap::new()`의 `HashMap`.
/// - 부동소수점 리터럴: `0.5`, `1e9`, `2.`(`syn`의 `Lit::Float`), 그리고 `3f64`처럼 접미사가
///   부동소수점인 정수 리터럴(`syn`은 접미사가 붙은 `Lit::Int`로 가른다).
/// - 부동소수점을 주고받는 메서드: 이름이 `_f32`나 `_f64`로 끝난다(`Duration::as_secs_f64`).
///
/// `file`은 토큰으로 나누지 못했을 때 알리는 데만 쓴다.
fn forbidden(file: &Path, source: &str, names: &[&str]) -> Vec<(usize, String)> {
    let mut found = Vec::new();
    collect(tokens_of(file, source), names, &mut found);
    found
}

fn tokens_of(file: &Path, source: &str) -> TokenStream {
    TokenStream::from_str(source).unwrap_or_else(|e| {
        let line = e.span().start().line;
        panic!("{}:{line}: cannot split into tokens: {e}", file.display())
    })
}

/// 테스트에만 컴파일되는 항목(`#[cfg(test)]`가 붙은 것)을 뺀 토큰. 항목은 처음 나오는 중괄호 무리나 `;`, `,`에서
/// 끝난 것으로 본다. 더 긴 항목이면 나머지가 남아 검사에 걸릴 뿐이다. 꺾쇠 안의 인자에 붙인 것(`<#[cfg(test)] T>`)만은
/// 그 뒤까지 빠진다.
fn without_tests(tokens: TokenStream) -> TokenStream {
    let mut kept = Vec::new();
    let mut tokens = tokens.into_iter().peekable();
    while let Some(token) = tokens.next() {
        let marked = matches!(&token, TokenTree::Punct(p) if p.as_char() == '#')
            && tokens.peek().is_some_and(|next| {
                // 토큰을 글로 적을 때 사이에 빈칸이 든다.
                next.to_string().replace(' ', "") == "[cfg(test)]"
            });
        if marked {
            for skipped in tokens.by_ref() {
                let ends = match &skipped {
                    TokenTree::Group(group) => group.delimiter() == Delimiter::Brace,
                    TokenTree::Punct(p) => matches!(p.as_char(), ';' | ','),
                    _ => false,
                };
                if ends {
                    break;
                }
            }
            continue;
        }
        kept.push(match token {
            TokenTree::Group(group) => {
                let mut inside = Group::new(group.delimiter(), without_tests(group.stream()));
                inside.set_span(group.span());
                TokenTree::Group(inside)
            }
            other => other,
        });
    }
    kept.into_iter().collect()
}

/// 토큰을 차례로 보며 `found`에 모은다. 괄호로 묶인 무리(`Group`)는 그 안으로 들어간다.
fn collect(tokens: TokenStream, names: &[&str], found: &mut Vec<(usize, String)>) {
    // 바로 앞에 이어진 점(`.`)의 수. 튜플 필드를 알아보는 데 쓴다(아래).
    let mut dots_before = 0;
    // 바로 앞이 작은따옴표인가. 그러면 다음 이름은 수명이다(`'static`).
    let mut after_quote = false;
    // 바로 앞에 이어진 쌍점(`:`)의 수. 둘이면 경로의 다음 이름이다.
    let mut colons_before = 0;
    let mut tokens = tokens.into_iter().peekable();
    while let Some(token) = tokens.next() {
        // 줄 번호는 proc-macro2의 `span-locations` 기능이 준다. 1부터 센다.
        let line = token.span().start().line;
        let is_dot = matches!(&token, TokenTree::Punct(punct) if punct.as_char() == '.');
        let is_quote = matches!(&token, TokenTree::Punct(punct) if punct.as_char() == '\'');
        let is_colon = matches!(&token, TokenTree::Punct(punct) if punct.as_char() == ':');
        let is_called = matches!(tokens.peek(), Some(TokenTree::Group(group))
            if group.delimiter() == Delimiter::Parenthesis);
        match token {
            TokenTree::Group(group) => collect(group.stream(), names, found),
            // 사단의 종류를 담은 변수나 필드의 이름일 수 있다. 타입의 번호를 읽으려면 부르거나(`x.type_id()`)
            // 경로로 가리켜야 한다(`Any::type_id`).
            TokenTree::Ident(ident) if ident == "type_id" && !is_called && colons_before != 2 => {}
            TokenTree::Ident(_) if after_quote => {}
            TokenTree::Ident(ident) => {
                // 원시 식별자(`r#f64`)도 같은 이름이다. 앞의 `r#`를 떼고 견준다.
                let text = ident.to_string();
                let bare = text.strip_prefix("r#").unwrap_or(&text);
                if names.contains(&bare) || bare.ends_with("_f32") || bare.ends_with("_f64") {
                    found.push((line, text));
                }
            }
            // `pair.0.1`의 `0.1`도 렉서에게는 부동소수점 토큰 하나다(컴파일러의 렉서도 그렇게
            // 나누고, 필드 자리에서 파서가 다시 쪼갠다). 점 하나 바로 뒤의 수는 튜플 필드라서
            // 건너뛴다. 점 둘 뒤(`0..0.5`, 범위)는 필드가 아니다.
            TokenTree::Literal(literal) if dots_before != 1 => {
                let float = match Lit::new(literal) {
                    Lit::Float(float) => Some(float.token()),
                    Lit::Int(int) if matches!(int.suffix(), "f32" | "f64") => Some(int.token()),
                    _ => None,
                };
                if let Some(float) = float {
                    found.push((line, format!("float literal {float}")));
                }
            }
            TokenTree::Literal(_) | TokenTree::Punct(_) => {}
        }
        dots_before = if is_dot { dots_before + 1 } else { 0 };
        after_quote = is_quote;
        colons_before = if is_colon { colons_before + 1 } else { 0 };
    }
}

/// 크레이트 `name`의 소스(`src/` 아래 모두)에서 `names`와 부동소수점 리터럴을 찾아 `found`에
/// `파일:줄: 무엇` 꼴로 적는다.
fn find_in_crate(name: &str, names: &[&str], found: &mut Vec<String>) {
    let mut files = Vec::new();
    rust_files(&crates_dir().join(name).join("src"), &mut files);
    assert!(!files.is_empty(), "no sources under crates/{name}/src");
    for file in files {
        let source = fs::read_to_string(&file).unwrap();
        for (line, what) in forbidden(&file, &source, names) {
            found.push(format!("{}:{line}: {what}", file.display()));
        }
    }
}

/// 워크스페이스의 크레이트는 모두 `crates/` 바로 아래에 있고, [`DETERMINISTIC`]이나 [`OTHERS`]에 있다. 새 크레이트를
/// 더하면 어느 쪽인지 정해야 한다.
#[test]
fn every_crate_is_on_one_of_the_lists() {
    let listed = [&DETERMINISTIC[..], &OTHERS].concat();
    let mut listed: Vec<PathBuf> = listed.iter().map(|n| Path::new("crates").join(n)).collect();
    listed.sort();
    assert_eq!(crate_dirs(), listed);
}

/// 워크스페이스에 든 크레이트의 폴더. 레포의 맨 위에서 본 경로이고, 경로 순이다. Cargo에게 물으므로 어디에 두었든 나온다.
fn crate_dirs() -> Vec<PathBuf> {
    let metadata = metadata();
    let path = |value: &serde_json::Value| PathBuf::from(value.as_str().unwrap());
    let root = path(&metadata["workspace_root"]);
    let packages = metadata["packages"].as_array().unwrap().iter();
    let manifests = packages.map(|package| path(&package["manifest_path"]));
    let mut dirs: Vec<PathBuf> = manifests
        .map(|manifest| {
            let dir = manifest.parent().unwrap();
            dir.strip_prefix(&root).unwrap().to_path_buf()
        })
        .collect();
    dirs.sort();
    dirs
}

/// `Cargo.toml`에서 `[section]`의 줄들. 주석과 빈 줄은 뺀다.
fn section(manifest: &Path, section: &str) -> Vec<String> {
    let text = fs::read_to_string(manifest).unwrap();
    let lines = text.lines().map(str::trim);
    let lines = lines
        .skip_while(|line| *line != format!("[{section}]"))
        .skip(1);
    let lines = lines.take_while(|line| !line.starts_with('['));
    lines
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_owned)
        .collect()
}

/// `Cargo.toml`이 루트의 린트를 물려받는가. Cargo에서 같은 뜻인 세 꼴을 모두 안다.
fn inherits_lints(manifest: &str) -> bool {
    let mut section = String::new();
    for line in manifest.lines() {
        // 주석과 빈칸을 뺀다. 여기서 볼 줄에는 문자열이 없다.
        let line = line.split('#').next().unwrap().replace([' ', '\t'], "");
        if line.starts_with('[') {
            section = line;
            continue;
        }
        let inherits = match section.as_str() {
            "" => matches!(&*line, "lints.workspace=true" | "lints={workspace=true}"),
            "[lints]" => line == "workspace=true",
            _ => false,
        };
        if inherits {
            return true;
        }
    }
    false
}

#[test]
fn which_manifests_inherit_the_lints() {
    for yes in [
        "[package]\n[lints]\nworkspace = true\n",
        "[lints] # all\n# why\nworkspace=true # yes\n[features]\n",
        "lints.workspace = true\n[package]\n",
        "lints = { workspace = true }\n[package]\n",
    ] {
        assert!(inherits_lints(yes), "{yes}");
    }
    for no in [
        "[package]\n",
        "[lints]\n# workspace = true\n",
        "[lints]\nworkspace = false\n",
        "[lints]\n[dependencies.x]\nworkspace = true\n",
        "[package]\nlints.workspace = true\n",
    ] {
        assert!(!inherits_lints(no), "{no}");
    }
}

/// 루트의 린트가 모든 크레이트에 걸린다. `staff-client`만 물려받지 않고 옮겨 적는데, 다른 것은 `unsafe_code`
/// 하나다(까닭은 그 `Cargo.toml`에 있다).
#[test]
fn every_crate_has_the_lints_of_the_workspace() {
    let root = crates_dir().join("../Cargo.toml");
    for dir in crate_dirs() {
        let manifest = crates_dir().join("..").join(&dir).join("Cargo.toml");
        let name = dir.display();
        if !dir.ends_with("staff-client") {
            let text = fs::read_to_string(&manifest).unwrap();
            assert!(inherits_lints(&text), "{name} has its own lints");
            continue;
        }
        for of in ["rust", "clippy"] {
            let mut lints = section(&root, &format!("workspace.lints.{of}"));
            assert!(!lints.is_empty());
            for lint in &mut lints {
                if lint == r#"unsafe_code = "forbid""# {
                    *lint = r#"unsafe_code = "deny""#.into();
                }
            }
            assert_eq!(section(&manifest, &format!("lints.{of}")), lints, "{name}");
        }
    }
}

/// `no_std` 크레이트에는 전역 상태도, 주소나 타입의 번호를 읽는 곳도 없다(docs/tick.md §5의 6).
#[test]
fn no_std_crates_have_no_hidden_inputs() {
    let mut found = Vec::new();
    for name in NO_STD {
        find_in_crate(name, &HIDDEN_INPUTS, &mut found);
    }
    assert!(
        found.is_empty(),
        "global state or addresses in no_std crates:\n{}",
        found.join("\n")
    );
}

#[test]
fn no_floats_or_hash_maps_in_deterministic_crates() {
    let mut found = Vec::new();
    for name in DETERMINISTIC {
        find_in_crate(name, &[&FLOATS[..], &HASH_MAPS].concat(), &mut found);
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
        find_in_crate(name, &FLOATS, &mut found);
    }
    assert!(
        found.is_empty(),
        "floats on the server side:\n{}",
        found.join("\n")
    );
}

/// 검사가 찾아야 할 것을 찾고, 찾지 말아야 할 것은 지나친다. 줄마다 하나씩 적었다.
#[test]
fn what_the_check_finds() {
    let source = r##"
        let a: f64 = 1;
        let b = 0.5;
        let c = 1e9;
        let d = 2.;
        let e = 3f64;
        let f = HashMap::new();
        // 주석 안의 f64와 0.5는 토큰이 아니다
        /// 문서 주석도 f64, 0.5
        let g = "f64 1.5 \" 2.5";
        let h = r#"a "1.5" b"#;
        let i = pair.0.1 + (0..=9).len() + 1.max(2) + 0x1e5 + 7_u64;
        let buf64 = f64x;
        let j = 0..0.5;
        let k = x.0 .1;
        let l: r#f64 = 1;
        let m = wait.as_secs_f64() > limit;
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let n: &'static str = "static";
        let type_id = Kind { type_id, of: type_id, n: d.type_id };
        let o = unit.type_id();
        let p = Any::type_id;
    "##;
    let names = ["f64", "HashMap", "static", "type_id"];
    let found = forbidden(Path::new("example.rs"), source, &names);
    let lines: Vec<usize> = found.iter().map(|(line, _)| *line).collect();
    assert_eq!(
        lines,
        [2, 3, 4, 5, 6, 7, 14, 16, 17, 18, 21, 22],
        "{found:?}"
    );
}

/// 테스트의 항목만 빠지고, 그 뒤의 코드는 남는다.
#[test]
fn what_is_left_without_tests() {
    let source = r##"
        #[cfg(test)] use sim::{State, World};
        fn a(state: &State) {}
        // #[cfg(test)]
        const B: &str = "#[cfg(test)]"; type C = State;
        #[cfg(test)]
        #[allow(dead_code)]
        mod tests { fn d(state: &State) {} }
        mod inner { #[cfg(test)] fn e(_: State) {} fn f(_: State) {} }
        #[cfg(not(test))] type G = State;
    "##;
    let file = Path::new("example.rs");
    let mut found = Vec::new();
    collect(
        without_tests(tokens_of(file, source)),
        &["State"],
        &mut found,
    );
    let lines: Vec<usize> = found.iter().map(|(line, _)| *line).collect();
    assert_eq!(lines, [3, 5, 9, 10], "{found:?}");
}

/// 토큰의 줄에서 `pattern`이 나오는 줄 번호. `pattern`은 토큰을 빈칸으로 띄어 적은 것이고, 괄호로
/// 묶인 무리는 토큰 하나다(`"# ! [no_std]"`). 무리의 안도 본다.
fn lines_with(tokens: TokenStream, pattern: &str) -> Vec<usize> {
    let pattern: Vec<&str> = pattern.split(' ').collect();
    let tokens: Vec<TokenTree> = tokens.into_iter().collect();
    let text: Vec<String> = tokens
        .iter()
        .map(|token| {
            let text = token.to_string();
            // 원시 식별자(`r#std`)도 같은 이름이다.
            text.strip_prefix("r#").map_or(text.clone(), str::to_owned)
        })
        .collect();
    let mut found: Vec<usize> = text
        .windows(pattern.len())
        .zip(&tokens)
        .filter(|(window, _)| *window == pattern)
        .map(|(_, first)| first.span().start().line)
        .collect();
    for token in tokens {
        if let TokenTree::Group(group) = token {
            found.extend(lines_with(group.stream(), &pattern.join(" ")));
        }
    }
    found
}

/// 표준 라이브러리를 도로 들여오는 줄.
const EXTERN_STD: &str = "extern crate std";

/// `#![no_std]`인 크레이트를 소스에서 세면 [`NO_STD`]와 같고, 그 안에 표준 라이브러리를 도로 들여오는
/// 줄이 없다.
#[test]
fn no_std_crates_do_not_bring_std_back() {
    let mut no_std = Vec::new();
    let mut found = Vec::new();
    for entry in fs::read_dir(crates_dir()).unwrap() {
        let dir = entry.unwrap().path();
        let Ok(root) = fs::read_to_string(dir.join("src/lib.rs")) else {
            continue;
        };
        let root = TokenStream::from_str(&root).unwrap();
        // `#![cfg_attr(…, no_std)]`로 적은 크레이트는 세지 못한다. 지금은 그런 크레이트가 없다.
        if lines_with(root, "# ! [no_std]").is_empty() {
            continue;
        }
        no_std.push(dir.file_name().unwrap().to_str().unwrap().to_owned());
        let mut files = Vec::new();
        rust_files(&dir.join("src"), &mut files);
        for file in files {
            let tokens = TokenStream::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
            for line in lines_with(tokens, EXTERN_STD) {
                found.push(format!("{}:{line}", file.display()));
            }
        }
    }
    no_std.sort();
    assert_eq!(no_std, NO_STD);
    assert!(
        found.is_empty(),
        "`{EXTERN_STD}` in no_std crates:\n{}",
        found.join("\n")
    );
}

/// 다른 이름을 붙이거나, 매크로나 모듈 안에 넣거나, 원시 식별자로 적어도 찾는다.
#[test]
fn what_the_std_check_finds() {
    let source = r##"
        extern crate std;
        pub extern crate std as other;
        mod inner { #[cfg(test)] extern crate r#std; }
        wrap! { extern crate
            std; }
        // extern crate std;
        let a = "extern crate std;";
        extern crate alloc;
        use other::std;
    "##;
    let lines = lines_with(TokenStream::from_str(source).unwrap(), EXTERN_STD);
    assert_eq!(lines, [2, 3, 4, 5]);
}

/// 크레이트 `name`이 기대는 크레이트의 이름. 개발용은 빼고, 빌드 스크립트용과 대상(target)별
/// 의존은 넣는다.
fn dependencies(name: &str) -> Vec<String> {
    let metadata = metadata();
    let package = metadata["packages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|package| package["name"] == name)
        .unwrap();
    // 의존마다 `kind`가 있다: 보통의 의존은 null, 개발용은 "dev", 빌드 스크립트용은 "build".
    let mut names: Vec<String> = package["dependencies"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|dependency| dependency["kind"] != "dev")
        .map(|dependency| dependency["name"].as_str().unwrap().to_string())
        .collect();
    names.sort();
    names
}

/// Cargo에게 묻는다: `cargo metadata`는 `Cargo.toml`을 Cargo가 읽는 그대로 읽은 결과를 JSON으로 준다. 외부
/// 크레이트를 내려받지 않게 `--no-deps`, `--offline`으로 돌린다.
fn metadata() -> serde_json::Value {
    // `CARGO`는 이 테스트를 빌드한 cargo의 경로다. 같은 툴체인으로 묻는다.
    let output = Command::new(env!("CARGO"))
        .args([
            "metadata",
            "--format-version",
            "1",
            "--no-deps",
            "--offline",
        ])
        .current_dir(crates_dir())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "cargo metadata failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

/// 브라우저에서도 돌 수 있는 세 크레이트(`no_std`)는 정해 둔 크레이트에만 기댄다. 하나를 더할
/// 때는 그 크레이트가 시계, 스레드, 운영체제의 난수, 해시맵의 순서에 기대지 않는지 보고 여기에
/// 더한다.
#[test]
fn no_std_crates_depend_only_on_what_is_allowed() {
    assert_eq!(dependencies("sim"), ["sha2"]);
    assert_eq!(dependencies("view"), ["sim"]);
    assert_eq!(dependencies("staff"), ["sim", "view"]);
    assert_eq!(dependencies("opponent"), ["sim", "staff", "view"]);
}

/// `sim`에서 `names`의 하나를 들여오는 곳: `sim::Division`, `use sim::{Order, Division}`. 참모에게도 이름이 같은 제
/// 타입이 있어 이름만으로는 가르지 못한다. 어느 이름이 들어오는지 가리는 꼴(`sim::*`, `sim as other`)도 찾는다.
fn from_sim(tokens: TokenStream, names: &[&str], found: &mut Vec<(usize, String)>) {
    let mut tokens = tokens.into_iter().peekable();
    while let Some(token) = tokens.next() {
        if let TokenTree::Group(group) = &token {
            from_sim(group.stream(), names, found);
        }
        if token.to_string() != "sim" {
            continue;
        }
        // 경로의 나머지: 이름, `::`, `as`, 그리고 `::` 바로 뒤의 목록(중괄호)과 `*`. 다른 자리의 중괄호는 값을
        // 만드는 것이고(`sim::Order::Assign { .. }`), 그 안은 위에서 따로 본다.
        let mut rest = Vec::new();
        let mut after_colon = false;
        while let Some(next) = tokens.next_if(|next| match next {
            TokenTree::Ident(_) => true,
            TokenTree::Punct(p) => p.as_char() == ':' || (after_colon && p.as_char() == '*'),
            TokenTree::Group(group) => after_colon && group.delimiter() == Delimiter::Brace,
            TokenTree::Literal(_) => false,
        }) {
            after_colon = matches!(&next, TokenTree::Punct(p) if p.as_char() == ':');
            rest.push(next);
        }
        let hiding = [names, &["*"]].concat();
        if rest.first().is_some_and(|next| next.to_string() == "as") {
            found.push((token.span().start().line, "sim as".into()));
        }
        named(rest.into_iter().collect(), &hiding, found);
    }
}

/// 무리의 안까지, `names`의 하나인 토큰과 `self as`. 타입에 딸린 이름(`Job::Rail`)은 그 타입의 것이라 지나간다.
fn named(tokens: TokenStream, names: &[&str], found: &mut Vec<(usize, String)>) {
    let mut before = String::new();
    // `::`로 이어진 앞의 이름이 타입인가. 타입만 대문자로 시작한다.
    let mut of_a_type = false;
    for token in tokens {
        let line = token.span().start().line;
        let text = token.to_string();
        if text == ":" {
            before = text;
            continue;
        }
        let owned = of_a_type && before == ":";
        of_a_type = owned || text.starts_with(char::is_uppercase);
        if owned {
            before = text;
            continue;
        }
        if names.contains(&&*text) || (before == "self" && text == "as") {
            found.push((line, format!("sim::{text}")));
        }
        if let TokenTree::Group(group) = token {
            named(group.stream(), names, found);
        }
        before = text;
    }
}

#[test]
fn what_comes_from_sim() {
    let source = r##"
        fn a(all: &[sim::Division]) {}
        use sim::{Order, Division as Theirs};
        use sim::*;
        use sim as rules;
        use sim::{self as rules, Order};
        mod inner { use ::sim::{testkit::{Division}}; }
        use crate::division::{Assignment, Division};
        fn b(own: &Division, order: sim::Order) -> crate::Division {}
        use sim::{Order, ProvinceId}; use crate::Division;
        let c = sim::PRODUCT + 2; struct Division { id: sim::DivisionId }
        // sim::Division
        let d = sim::Order::Assign { to: *to, of: Division::seen(a) }; let e = sim::PRODUCT * 2;
        let f = sim::Order::Assign { to: sim::Division::first() };
        use sim::state;
        fn g(all: &[sim::state::Entry]) {}
        use sim::{ProvinceId, state as board};
        let h = sim::Job::Division { a }; use sim::Job::{Division, Hub};
        use sim::{Job::Division as Job, Division};
        let i = view.state; let j = sim::ProvinceId(0).state;
    "##;
    let mut found = Vec::new();
    from_sim(
        tokens_of(Path::new("example.rs"), source),
        &["Division", "state"],
        &mut found,
    );
    let lines: Vec<usize> = found.iter().map(|(line, _)| *line).collect();
    assert_eq!(lines, [2, 3, 4, 5, 6, 7, 14, 15, 16, 17, 19], "{found:?}");
}

/// 참모(`staff`)와 상대(`opponent`)는 진영의 뷰만 본다. 판의 상태를 가리키는 이름이 소스에 없고, 세계는
/// 공개된 것만 옮겨 담는 파일 하나에서만 쓴다. 거기서도 다른 나라의 처음 배치는 건드리지 않는다. 상대는
/// 시작할 때 칸마다의 주인까지 옮긴다(모두에게 공개다).
#[test]
fn the_staff_and_the_opponent_name_nothing_but_the_view() {
    const STATE: [&str; 6] = [
        "State",
        "Engine",
        "ProvinceState",
        "FactionState",
        "Reach",
        "StepResult",
    ];
    // 상태에 든 것의 타입. 이것을 받으면 다른 진영의 것까지 받을 수 있다. 그 모듈도 막는다: `use sim::state;` 다음의
    // `state::Division`에는 `sim`이 없다. `Send`와 `Loss`는 넣지 않는다:
    // 뷰가 자기 진영의 보내기와 바다에서 잃은 보급을 그 타입 그대로 보여 준다.
    const PARTS: [&str; 8] = [
        "Army", "Division", "Entry", "Rail", "Role", "Sends", "sends", "state",
    ];
    const DEPLOYMENT: [&str; 3] = ["initial_divisions", "initial_stock", "armies"];
    let staff = [&DEPLOYMENT[..], &["initial_control"]].concat();
    for (name, door, hidden) in [
        ("staff", "map.rs", &staff[..]),
        ("opponent", "lib.rs", &DEPLOYMENT),
    ] {
        let mut files = Vec::new();
        rust_files(&crates_dir().join(name).join("src"), &mut files);
        assert!(!files.is_empty());
        for file in files {
            let source = fs::read_to_string(&file).unwrap();
            // 파일 안의 검사(`mod tests`)는 세계를 만들어 쓴다.
            let tokens = without_tests(tokens_of(&file, &source));
            let outside: &[&str] = &["World"];
            let names = if file.ends_with(door) {
                hidden
            } else {
                outside
            };
            let mut found = Vec::new();
            from_sim(tokens.clone(), &PARTS, &mut found);
            collect(tokens, &[&STATE[..], names].concat(), &mut found);
            assert!(found.is_empty(), "{}: {found:?}", file.display());
        }
    }
}

/// 상대의 스레드가 도는 파일에는 판의 상태를 가리키는 이름이 없다. 방이 건네는 값(`Sight`)은 상태를 쥐고
/// 있지만 제 파일에 있어 거기서는 읽히지 않는다(비공개는 모듈 단위다). 그 값을 이 파일로 옮기거나 상태를
/// 다른 길로 들여오면 여기서 걸린다.
#[test]
fn the_seat_of_an_opponent_never_names_the_state() {
    const HIDDEN: [&str; 9] = [
        "State",
        "state",
        "Engine",
        "engine",
        "ProvinceState",
        "FactionState",
        "initial_divisions",
        "initial_stock",
        "armies",
    ];
    let file = crates_dir().join("server/src/seat.rs");
    let found = forbidden(&file, &fs::read_to_string(&file).unwrap(), &HIDDEN);
    assert!(found.is_empty(), "{}: {found:?}", file.display());
    let sight = fs::read_to_string(crates_dir().join("server/src/sight.rs")).unwrap();
    assert!(sight.contains("pub struct Sight"));
}

/// 안개 없는 뷰를 만드는 곳은 둘뿐이다: 끝난 판의 다시 보기(`film.rs`)와, 상대만 남은 판을 보이는 방의 문 하나
/// (`Room::view_for`). 방에서 사람의 뷰를 만드는 곳도 그 문 하나다. 다른 데서 만들면 그 문의 조건을 지나지 않는다.
#[test]
fn the_whole_map_is_made_in_two_places() {
    let count = |source: &str, name: &str| source.matches(name).count();
    let mut files = Vec::new();
    rust_files(&crates_dir().join("server/src"), &mut files);
    let mut doors = Vec::new();
    for file in files {
        let source = fs::read_to_string(&file).unwrap();
        // 불러서 쓰는 것도, 이름만 넘기는 것도 센다. 문서에서 가리키는 것은 세지 않는다.
        let code: String = source
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .collect();
        let name = file.file_name().unwrap().to_string_lossy().into_owned();
        if count(&code, "::whole") > 0 {
            doors.push((name.clone(), count(&code, "::whole")));
        }
        if name == "room.rs" {
            assert_eq!(count(&code, "View::build"), 1);
        }
    }
    doors.sort();
    assert_eq!(doors, [("film.rs".into(), 1), ("room.rs".into(), 1)]);
}

/// 서버가 도는 코드에는 길 찾기와 작전이 없다: 칸 목록을 받아 걷게 할 뿐이고, 계획은 참모의 일이다
/// (operations.md). 길 찾기에는 싼 곳부터 꺼내는 큐가 있어야 하고, 작전에는 그 이름이 있다.
/// 시험 도구(`testkit`)는 서버의 빌드에 들어가지 않으므로 보지 않는다.
#[test]
fn the_server_finds_no_way_and_knows_no_plan() {
    const PLANNING: [&str; 8] = [
        "BinaryHeap",
        "Pathfinder",
        "Mission",
        "Task",
        "Assignment",
        "destination",
        "waypoints",
        "staff",
    ];
    for name in ["sim", "view", "persist", "server"] {
        let mut files = Vec::new();
        rust_files(&crates_dir().join(name).join("src"), &mut files);
        for file in files
            .iter()
            .filter(|f| !f.to_string_lossy().contains("testkit"))
        {
            let found = forbidden(file, &fs::read_to_string(file).unwrap(), &PLANNING);
            assert!(found.is_empty(), "{}: {found:?}", file.display());
        }
    }
}
