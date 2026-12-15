//! 현재 통제권에서 정한 임무를 웹 미리보기와 대조한다.
//! 정적 지도는 실제 접속과 같은 StaticData 메시지다.
#![allow(clippy::unwrap_used)]

use prost::Message;
use proto::convert::{mission_message, static_data, task_message};
use sim::objectives;
use sim::testkit::grid;
use sim::testkit::reference::REGENERATE;
use sim::{FactionId, ProvinceId, Task};
use std::fs;
use std::path::PathBuf;

fn area_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/reference/area")
}

fn files() -> Vec<(String, Vec<u8>)> {
    let mut world = grid(10, 6, 2, 0);
    let us = FactionId::from_index(0);
    // 오른쪽 적 영토를 수도가 있는 위쪽 본토와 아래쪽 포위 지역으로 가른다.
    world.factions[1].capital = Some(ProvinceId(9));
    world.initial_control[35..40].fill(Some(us));
    let control: Vec<_> = world
        .initial_control
        .iter()
        .map(|c| c.map_or(0, FactionId::get))
        .collect();
    let destroy = |p| Task::destroy(&world, &world.initial_control, us, ProvinceId(p)).unwrap();
    let mut cases = Vec::new();
    for task in [
        Task::Front(ProvinceId(4)),
        Task::Front(ProvinceId(35)),
        destroy(0),
        destroy(59),
        destroy(5),
        Task::Occupy(vec![ProvinceId(59), ProvinceId(0), ProvinceId(59)]),
        Task::Front(ProvinceId(0)),
        Task::Front(ProvinceId(9)),
    ] {
        let expected = objectives::designate(&world, &world.initial_control, us, &task)
            .map_or_else(
                || "null".into(),
                |mission| {
                    let m = mission_message(&mission);
                    let borders = m
                        .borders
                        .iter()
                        .map(|e| {
                            format!(r#"{{"friendly":{},"hostile":{}}}"#, e.friendly, e.hostile)
                        })
                        .collect::<Vec<_>>()
                        .join(",");
                    format!(
                        r#"{{"kind":{},"targets":{:?},"territory":{:?},"borders":[{borders}]}}"#,
                        m.kind, m.targets, m.territory
                    )
                },
            );
        let task = task_message(&task);
        // u64 해시를 JSON 수로 쓰면 자바스크립트에서 정밀도를 잃는다.
        let hash = task
            .area_hash
            .map_or_else(String::new, |h| format!(r#","areaHash":"{h}""#));
        cases.push(format!(
            r#"    {{"task":{{"kind":{},"provinces":{:?}}},"expected":{expected}{hash}}}"#,
            task.kind, task.provinces
        ));
    }
    let json = format!(
        r#"{{
  "control": {control:?},
  "faction": 1,
  "cases": [
{}
  ]
}}
"#,
        cases.join(",\n")
    );
    vec![
        (
            "designation.static.bin".into(),
            static_data(&world).encode_to_vec(),
        ),
        ("designation.json".into(), json.into_bytes()),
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
