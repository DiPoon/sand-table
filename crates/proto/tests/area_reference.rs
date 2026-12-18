//! 현재 통제권에서 정한 임무를 웹 미리보기와 대조한다.
//! 정적 지도는 실제 접속과 같은 StaticData 메시지다.
#![allow(clippy::unwrap_used)]

use prost::Message;
use proto::convert::static_data;
use proto::staff::{mission_message, task_message};
use sim::testkit::grid;
use sim::testkit::reference::REGENERATE;
use sim::{FactionId, ProvinceId, World};
use staff::{Map, Task, objectives};
use std::fs;
use std::path::PathBuf;

fn area_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/reference/area")
}

/// 한 판의 칸들과 클릭들을 화면이 읽는 모양으로 쓴다.
fn board(name: &str, world: &World, tasks: &[Task]) -> Vec<(String, Vec<u8>)> {
    let us = FactionId::from_index(0);
    let control: Vec<_> = world
        .initial_control
        .iter()
        .map(|c| c.map_or(0, FactionId::get))
        .collect();
    let factories: Vec<_> = world.provinces.iter().map(|p| p.factory).collect();
    let map = Map::of(world);
    let mut cases = Vec::new();
    for task in tasks {
        let expected = objectives::designate(&map, &world.initial_control, &factories, us, task)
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
                        r#"{{"kind":{},"targets":{:?},"territory":{:?},"borders":[{borders}],"nations":{:?},"everyone":{}}}"#,
                        m.kind, m.targets, m.territory, m.nations, m.everyone
                    )
                },
            );
        let task = task_message(task);
        cases.push(format!(
            r#"    {{"task":{{"kind":{},"provinces":{:?}}},"expected":{expected}}}"#,
            task.kind, task.provinces
        ));
    }
    let json = format!(
        r#"{{
  "control": {control:?},
  "factories": {factories:?},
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
            format!("{name}.static.bin"),
            static_data(world).encode_to_vec(),
        ),
        (format!("{name}.json"), json.into_bytes()),
    ]
}

fn files() -> Vec<(String, Vec<u8>)> {
    let destroy = |p| Task::Destroy(ProvinceId(p));
    // 나라가 둘인 판. 오른쪽 적 영토를 공장이 있는 위쪽 본토와 아래쪽 포위 지역으로 가른다.
    let mut world = grid(10, 6, 2, 0);
    let us = FactionId::from_index(0);
    world.initial_control[35..40].fill(Some(us));
    for province in &mut world.provinces[40..60] {
        province.factory = 0;
    }
    let mut out = board(
        "designation",
        &world,
        &[
            Task::Front(ProvinceId(4)),
            Task::Front(ProvinceId(35)),
            destroy(0),
            destroy(59),
            destroy(5),
            Task::Occupy(vec![ProvinceId(59), ProvinceId(0), ProvinceId(59)]),
            Task::Front(ProvinceId(0)),
            Task::Front(ProvinceId(9)),
            Task::Front(ProvinceId(59)),
        ],
    );
    // 나라가 셋인 판(12×6). 왼쪽 넷째 줄까지가 우리, 가운데가 b, 오른쪽이 c다.
    // - 7은 b와 c를 함께 맞댄 우리 칸이다.
    // - 25는 우리 땅에 갇힌 b의 땅이고, 26은 그 옆에 붙은 c의 땅이다.
    // - 48·49는 우리 땅에 갇힌 c의 땅인데 공장이 가장 많아 c의 본토다.
    // - 61은 c의 본토 옆에 붙은 주인 없는 칸이고, 62는 그 칸과 맞댄 우리 칸이다.
    let mut world = grid(12, 6, 3, 0);
    let (b, c) = (FactionId::from_index(1), FactionId::from_index(2));
    world.initial_control[7] = Some(us);
    world.initial_control[25] = Some(b);
    world.initial_control[26] = Some(c);
    world.initial_control[48] = Some(c);
    world.initial_control[49] = Some(c);
    world.initial_control[61] = None;
    for p in [25, 26] {
        world.provinces[p].factory = 0;
    }
    for p in [48, 49] {
        world.provinces[p].factory = 9;
    }
    out.extend(board(
        "nations",
        &world,
        &[
            Task::Front(ProvinceId(0)),
            Task::Front(ProvinceId(7)),
            Task::Front(ProvinceId(5)),
            Task::Front(ProvinceId(10)),
            Task::Front(ProvinceId(25)),
            Task::Front(ProvinceId(48)),
            Task::Front(ProvinceId(61)),
            destroy(5),
            destroy(10),
            destroy(25),
            destroy(26),
            destroy(48),
            destroy(61),
            destroy(0),
            destroy(7),
        ],
    ));
    out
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
            "{} is not what the staff answers now. If the rules changed on purpose, write the \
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
