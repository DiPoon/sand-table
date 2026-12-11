//! 엔진의 기준 자료(`testdata/reference/*.txt`)가 지금의 러스트 엔진이 쓰는 것과 바이트까지
//! 같은가(docs/rust-plan.md §6).
//!
//! 세계 넷(샘플 시나리오, 생성 맵, 격자 둘)을 모두 이 테스트가 다룬다. 시나리오를 읽는 로더가
//! 이 크레이트에 있어서다. 환경 변수 `SANDTABLE_WRITE_REFERENCE`가 있으면 대조하지 않고 파일을
//! 다시 쓴다. 규칙을 일부러 바꾸는 날에 쓴다(`sim::testkit::reference::REGENERATE`).
//!
//! 틱마다 무엇이 어긋났는지(해시, 거부, 소멸)를 자세히 알리는 대조는 따로 있다:
//! `tests/scenarios.rs`(시나리오)와 `sim`의 `tests/determinism.rs`(격자).

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::{Path, PathBuf};

use sim::testkit::reference::{
    REGENERATE, SETUPS, WORLDS, WRITE_VAR, built_in_world, first_difference, run_text,
};

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn writing() -> bool {
    std::env::var_os(WRITE_VAR).is_some_and(|v| !v.is_empty())
}

/// 파일을 다시 쓰거나(쓰는 날), 커밋된 파일과 대조한다.
fn check_or_write(path: &Path, text: &str) {
    if writing() {
        // 쓰는 날에는 대조하지 않으므로 통과한다. 모르고 켜 둔 것이 아닌지 알 수 있게 알린다.
        eprintln!("{WRITE_VAR} is set: wrote {}", path.display());
        fs::write(path, text).unwrap();
        return;
    }
    let committed = fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("{}: {e}. Write it with: {REGENERATE}", path.display()));
    if let Some(difference) = first_difference(text, &committed) {
        panic!(
            "{} is not what the engine writes now ({difference}). If the rules changed on \
             purpose, write the reference again: {REGENERATE}",
            path.display()
        );
    }
}

#[test]
fn engine_reference_is_current() {
    let dir = repo().join("testdata/reference");
    if writing() {
        fs::create_dir_all(&dir).unwrap();
    }
    let mut expected = Vec::new();
    for name in WORLDS {
        for setup in SETUPS {
            let world = built_in_world(name)
                .unwrap_or_else(|| data::load(&repo().join("data"), name).unwrap());
            let file = setup.file_name(name);
            check_or_write(&dir.join(&file), &run_text(name, world, setup));
            expected.push(file);
        }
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
