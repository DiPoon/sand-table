//! Rust에서 계산한 예약 돌파와 채우기 결과를 웹 미리보기와 대조한다.
//! 정적 지도는 실제 접속과 같은 StaticData 메시지다.
#![allow(clippy::unwrap_used)]

use prost::Message;
use sim::area;
use sim::testkit::reference::REGENERATE;
use sim::testkit::{add_army, grid};
use sim::{Engine, FactionId, Front, FrontKind, ProvinceId, Task};
use std::fs;
use std::path::PathBuf;

fn area_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/reference/area")
}

fn files() -> Vec<(String, Vec<u8>)> {
    let mut world = grid(10, 6, 2, 0);
    add_army(&mut world, 0, "A");
    let bytes = proto::convert::static_data(&world).encode_to_vec();
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    let world = engine.world();
    let front: Vec<_> = (0..6).map(|y| ProvinceId(y * 10 + 4)).collect();
    let a = (25..30).map(ProvinceId).collect::<Vec<_>>();
    let b = (45..50).map(ProvinceId).collect::<Vec<_>>();
    state.armies[0].front = Some(Front::new(FrontKind::Tracking, &front));
    state.armies[0].queue = vec![Task::Occupy(a.clone()), Task::Occupy(b.clone())];
    let picture = area::projection(world, &state, &state.armies[0]);
    let seed = ProvinceId(39);
    let fill = area::fill(world, &picture.control, state.armies[0].faction, seed);
    assert_eq!(fill, (35..40).map(ProvinceId).collect::<Vec<_>>());
    let ids = |ps: &[ProvinceId]| ps.iter().map(|p| p.0).collect::<Vec<_>>();
    let control = |cs: &area::Control| {
        cs.iter()
            .map(|p| p.map_or(0, FactionId::get))
            .collect::<Vec<_>>()
    };
    let json = format!(
        r#"{{
  "control": {:?},
  "faction": 1,
  "front": {{"kind":"tracking","original":{f:?},"current":{f:?}}},
  "queue": [{{"kind":"occupy","provinces":{:?}}},{{"kind":"occupy","provinces":{:?}}}],
  "expectedControl": {:?},
  "expectedFront": {:?},
  "seed": {},
  "fill": {:?}
}}
"#,
        control(&world.initial_control),
        ids(&a),
        ids(&b),
        control(&picture.control),
        ids(&picture.front.unwrap().current),
        seed.0,
        ids(&fill),
        f = ids(&front)
    );
    vec![
        ("projection.static.bin".into(), bytes),
        ("projection.json".into(), json.into_bytes()),
    ]
}

#[test]
fn area_reference_is_current() {
    let dir = area_dir();
    let mut expected = Vec::new();
    for (file, bytes) in files() {
        let path = dir.join(&file);
        let committed = fs::read(&path)
            .unwrap_or_else(|e| panic!("{}: {e}. Write it with: {REGENERATE}", path.display()));
        assert!(
            committed == bytes,
            "{} is not what the server writes now. If the rules changed on purpose, write the \
             reference again: {REGENERATE}",
            path.display()
        );
        expected.push(file);
    }
    let mut found: Vec<String> = fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    found.sort();
    expected.sort();
    assert_eq!(found, expected, "testdata/reference/area has stray files");
}

/// 구역의 기준 자료를 다시 쓴다. 규칙을 일부러 바꾸는 날에만 `make reference`로 부른다.
#[test]
#[ignore = "writes testdata/reference/area: run it with `make reference`"]
fn write_reference_area() {
    let dir = area_dir();
    fs::create_dir_all(&dir).unwrap();
    for (file, bytes) in files() {
        fs::write(dir.join(file), bytes).unwrap();
    }
}
