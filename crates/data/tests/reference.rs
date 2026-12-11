//! 엔진의 기준 자료(`testdata/reference/*.txt`)가 지금의 러스트 엔진이 쓰는 것과 바이트까지
//! 같은가(docs/rust-plan.md §6).
//!
//! 세계 넷(샘플 시나리오, 생성 맵, 격자 둘)을 모두 이 테스트가 다룬다. 시나리오를 읽는 로더가
//! 이 크레이트에 있어서다. 파일을 다시 쓰는 것은 `#[ignore]`가 붙은 `write_reference_engine`이고,
//! 규칙을 일부러 바꾸는 날에만 부른다(`make reference`, `sim::testkit::reference::REGENERATE`).
//!
//! 틱마다 무엇이 어긋났는지(해시, 거부, 소멸)를 자세히 알리는 대조는 따로 있다:
//! `tests/scenarios.rs`(시나리오)와 `sim`의 `tests/determinism.rs`(격자).

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::PathBuf;

use sim::testkit::reference::{
    REGENERATE, SETUPS, WORLDS, built_in_world, first_difference, run_text,
};

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn reference_dir() -> PathBuf {
    repo().join("testdata/reference")
}

/// 엔진의 기준 자료 파일들: (파일 이름, 지금의 엔진이 쓰는 글). 세계와 판의 순서다.
fn engine_files() -> Vec<(String, String)> {
    let mut files = Vec::new();
    for name in WORLDS {
        for setup in SETUPS {
            let world = built_in_world(name)
                .unwrap_or_else(|| data::load(&repo().join("data"), name).unwrap());
            files.push((setup.file_name(name), run_text(name, world, setup)));
        }
    }
    files
}

#[test]
fn engine_reference_is_current() {
    let dir = reference_dir();
    let mut expected = Vec::new();
    for (file, text) in engine_files() {
        let path = dir.join(&file);
        let committed = fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("{}: {e}. Write it with: {REGENERATE}", path.display()));
        if let Some(difference) = first_difference(&text, &committed) {
            panic!(
                "{} is not what the engine writes now ({difference}). If the rules changed on \
                 purpose, write the reference again: {REGENERATE}",
                path.display()
            );
        }
        expected.push(file);
    }
    // 세계나 판을 뺐는데 옛 파일이 남아 있으면 알린다. `views/`와 `persist/`는 디렉토리다.
    let mut found: Vec<String> = fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_file())
        .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    found.sort();
    expected.sort();
    assert_eq!(
        found, expected,
        "testdata/reference has files that no world writes: remove them"
    );
}

/// 엔진의 기준 자료를 다시 쓴다. 규칙을 일부러 바꾸는 날에만 `make reference`로 부른다.
#[test]
#[ignore = "writes testdata/reference: run it with `make reference`"]
fn write_reference_engine() {
    let dir = reference_dir();
    fs::create_dir_all(&dir).unwrap();
    for (file, text) in engine_files() {
        fs::write(dir.join(file), text).unwrap();
    }
}
