//! 통합 테스트가 함께 쓰는 도우미. `tests/` 아래의 파일은 저마다 따로 컴파일되는 크레이트라,
//! 함께 쓰는 것은 이렇게 하위 디렉토리의 모듈로 두고 `mod common;`으로 가져온다.

// 이 모듈을 가져오는 테스트 파일마다 쓰지 않는 함수가 있다.
#![allow(dead_code, clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use mapgen::{Map, Options, Rules, generate};
use sim::World;

/// 레포의 `data/`.
pub fn data_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data")
}

/// 레포의 규칙.
pub fn rules() -> Rules {
    Rules::read(&data_dir()).unwrap()
}

/// 레포의 규칙으로 맵을 만든다.
pub fn make(options: &Options) -> Map {
    generate(options, &rules()).unwrap()
}

/// `dir`에 레포의 `rules.yaml`, `units.yaml`, `commanders.yaml`을 넣는다.
pub fn copy_rules(dir: &Path) {
    fs::create_dir_all(dir).unwrap();
    for file in ["rules.yaml", "units.yaml", "commanders.yaml"] {
        fs::copy(data_dir().join(file), dir.join(file)).unwrap();
    }
}

/// `dir/geo/europe`에 레포의 유럽 자료를 넣고, 사람이 정한 표(`setup.yaml`)의 글을 돌려준다.
pub fn copy_europe(dir: &Path) -> String {
    let to = dir.join("geo/europe");
    fs::create_dir_all(&to).unwrap();
    for file in fs::read_dir(data_dir().join("geo/europe")).unwrap() {
        let file = file.unwrap();
        fs::copy(file.path(), to.join(file.file_name())).unwrap();
    }
    fs::read_to_string(to.join("setup.yaml")).unwrap()
}

/// `dir`의 모든 파일과 디렉토리: 자리마다 그 내용(디렉토리는 `None`).
pub fn contents(dir: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    let mut all = BTreeMap::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            all.extend(contents(&path));
            all.insert(path, None);
        } else {
            let bytes = fs::read(&path).unwrap();
            all.insert(path, Some(bytes));
        }
    }
    all
}

/// 맵을 레포의 규칙과 함께 `dir`에 쓰고 서버의 로더로 읽는다.
pub fn load_in(map: &Map, dir: &Path) -> World {
    copy_rules(dir);
    map.write(dir).unwrap();
    data::load(dir, &map.name).unwrap()
}

/// [`load_in`]을 새 임시 디렉토리에서.
pub fn load(map: &Map) -> World {
    let dir = tempfile::tempdir().unwrap();
    load_in(map, dir.path())
}

/// 진영마다, 제 땅만 지나 제 허브에 닿는 칸. 생산품은 자기 땅으로만 오가므로, 여기에 들지 않는 칸에는 처음부터
/// 아무것도 보낼 수 없다.
pub fn joined_to_a_hub(world: &World) -> Vec<bool> {
    let mut joined: Vec<bool> = world.provinces.iter().map(|p| p.hub > 0).collect();
    let mut queue: Vec<usize> = (0..joined.len()).filter(|&p| joined[p]).collect();
    while let Some(here) = queue.pop() {
        for to in world.provinces[here].edges.iter().map(|e| e.to.index()) {
            if !joined[to] && world.initial_control[to] == world.initial_control[here] {
                joined[to] = true;
                queue.push(to);
            }
        }
    }
    joined
}
