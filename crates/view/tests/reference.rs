//! Go의 뷰와 같은 뷰를 내는가(docs/rust-plan.md §6의 "뷰").
//!
//! Go로 뽑은 `testdata/reference/views/*.txt`에는 판마다, 진영마다 틱마다의 델타와
//! 100틱마다의 뷰 전체를 정해진 글로 적어 해시한 값이 있다. 글의 형식은 Go 쪽
//! `server/internal/view/reference_test.go`의 `viewText`, `deltaText`와 같다. 이 테스트는
//! 같은 판을 러스트 엔진으로 돌리며 같은 글을 만들어 해시를 대조한다. 명령은 엔진의 기준
//! 자료(`testdata/reference/*.txt`)에 적힌 것을 그대로 넣는다.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use sim::testkit::{grid, mixed_grid, reference};
use sim::{Engine, FactionId, World};
use view::{Delta, DivisionView, ProvinceView, RemoveReason, View};

fn reference_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/reference")
}

fn world_named(name: &str) -> World {
    match name {
        "grid-12x8-3-20" => grid(12, 8, 3, 20),
        "grid-mixed-12x8-3-20" => mixed_grid(),
        scenario => {
            let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
            data::load(&dir, scenario).unwrap()
        }
    }
}

fn province_line(text: &mut String, id: usize, p: &ProvinceView) {
    let controller = p.controller.map_or(0, FactionId::get);
    let (visible, in_battle) = (u8::from(p.visible), u8::from(p.in_battle));
    writeln!(text, "p {id} {controller} {visible} {in_battle}").unwrap();
}

fn division_line(text: &mut String, d: &DivisionView) {
    write!(
        text,
        "d {} f{} t{} @{} s{} o{} r{}",
        d.id.0,
        d.faction.get(),
        d.unit_type.0,
        d.province.0,
        d.strength,
        d.org,
        u8::from(d.retreating)
    )
    .unwrap();
    if let Some(own) = &d.own {
        let path: Vec<String> = own.path.iter().map(|p| p.0.to_string()).collect();
        write!(
            text,
            " own g{} u{} path{}",
            own.progress,
            own.supply,
            path.join(",")
        )
        .unwrap();
    }
    writeln!(text, " name={}", d.name).unwrap();
}

fn view_text(view: &View) -> String {
    let mut text = format!("tick {}\n", view.tick);
    for (id, p) in view.provinces.iter().enumerate() {
        province_line(&mut text, id, p);
    }
    for d in &view.divisions {
        division_line(&mut text, d);
    }
    text
}

fn delta_text(delta: &Delta) -> String {
    let mut text = format!("tick {}\n", delta.tick);
    for update in &delta.provinces {
        province_line(&mut text, update.id.index(), &update.view);
    }
    for d in &delta.divisions {
        division_line(&mut text, d);
    }
    for r in &delta.removed {
        let reason = match r.reason {
            RemoveReason::Destroyed => "destroyed",
            RemoveReason::OutOfSight => "out_of_sight",
        };
        writeln!(text, "x {} {reason}", r.division.0).unwrap();
    }
    text
}

/// SHA-256의 앞 8바이트를 16진수로.
fn short_hash(text: &str) -> String {
    Sha256::digest(text.as_bytes())[..8]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// 판 하나를 대조한다. 처음 어긋난 줄을 알린다.
fn check_run(file_name: &str) {
    let expected = fs::read_to_string(reference_dir().join("views").join(file_name)).unwrap();
    let run_text = fs::read_to_string(reference_dir().join(file_name)).unwrap();
    let run = reference::parse(&run_text).unwrap();

    let world = world_named(&run.world);
    let factions = world.factions.len();
    let ids: Vec<FactionId> = (0..factions).map(FactionId::from_index).collect();

    let mut lines = vec![
        format!("world {}", run.world),
        format!("data {}", world.data_hash()),
    ];
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(run.seed);
    let views_line = |tick: u64, views: &[View]| {
        let hashes: Vec<String> = views.iter().map(|v| short_hash(&view_text(v))).collect();
        format!("view {tick} {}", hashes.join(" "))
    };
    let mut last: Vec<View> = ids
        .iter()
        .map(|&f| View::build(engine.world(), &state, f))
        .collect();
    lines.push(views_line(0, &last));
    for tick in &run.ticks {
        let result = engine.step(&mut state, &tick.commands);
        let mut hashes = Vec::new();
        for (faction, last) in ids.iter().zip(&mut last) {
            let current = View::build(engine.world(), &state, *faction);
            hashes.push(short_hash(&delta_text(&Delta::between(
                last,
                &current,
                &result.deaths,
            ))));
            *last = current;
        }
        lines.push(format!("delta {} {}", state.tick, hashes.join(" ")));
        if state.tick.is_multiple_of(100) {
            lines.push(views_line(state.tick, &last));
        }
    }

    // 머리의 `run`과 `factions` 줄은 입력이므로 빼고, 나머지를 줄마다 대조한다.
    let want: Vec<&str> = expected
        .lines()
        .filter(|l| !l.starts_with("run ") && !l.starts_with("factions "))
        .collect();
    assert_eq!(want.len(), lines.len(), "{file_name}: line count");
    for (got, want) in lines.iter().zip(want) {
        assert_eq!(got, want, "{file_name}: first line that differs");
    }
    let factions_line = format!("factions {factions}");
    assert!(expected.lines().any(|l| l == factions_line), "{file_name}");
}

#[test]
fn views_and_deltas_match_the_go_engine_in_every_run() {
    let mut names: Vec<String> = fs::read_dir(reference_dir().join("views"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(names.len(), 12, "views reference files: {names:?}");
    for name in &names {
        check_run(name);
    }
}
