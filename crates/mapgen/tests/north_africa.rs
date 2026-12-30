//! 커밋된 북아프리카 지도가 전역 하나인가: 땅이 한 덩어리이고, 두 나라의 전선이 하나로 이어지고, 두 나라 모두 판 안에서
//! 만들고 나르고 배를 띄운다. 자료를 잘라 쓰는 `cut`도 본다.
//!
//! 지도가 생성기와 같은지는 `committed.rs`가 본다.

#![allow(clippy::unwrap_used)]

mod common;

use std::collections::BTreeSet;
use std::fs;

use mapgen::earth::Geography;
use sim::{FactionId, ProvinceId, World};

fn north_africa() -> World {
    data::load(&common::data_dir(), "north-africa").unwrap()
}

fn at(world: &World, name: &str) -> ProvinceId {
    let i = world.provinces.iter().position(|p| p.name == name);
    ProvinceId::from_index(i.unwrap_or_else(|| panic!("no province is called {name}")))
}

fn faction(world: &World, key: &str) -> FactionId {
    let i = world.factions.iter().position(|f| f.key == key);
    FactionId::from_index(i.unwrap())
}

/// `from`에서 `inside`인 칸만 걸어 닿는 칸들.
fn walk(
    world: &World,
    from: ProvinceId,
    inside: impl Fn(ProvinceId) -> bool,
) -> BTreeSet<ProvinceId> {
    let mut seen = BTreeSet::from([from]);
    let mut stack = vec![from];
    while let Some(p) = stack.pop() {
        let next = world.province(p).edges.iter().map(|e| e.to);
        stack.extend(next.filter(|&q| inside(q) && seen.insert(q)));
    }
    seen
}

fn land(world: &World) -> Vec<ProvinceId> {
    let all = (0..world.provinces.len()).map(ProvinceId::from_index);
    all.filter(|&p| world.passable(p) && !world.is_sea(p))
        .collect()
}

#[test]
fn two_countries_hold_all_of_one_piece_of_land() {
    let world = north_africa();
    let keys: Vec<&str> = world.factions.iter().map(|f| f.key.as_str()).collect();
    assert_eq!(keys, ["france", "italy"]);
    let land = land(&world);
    assert!((300..=600).contains(&land.len()), "{}", land.len());
    // 섬이 없다: 바다 건너의 둘째 땅은 둘째 전역이 된다.
    assert_eq!(walk(&world, land[0], |_| true).len(), land.len());
    for &p in &land {
        assert!(world.initial_control[p.index()].is_some());
    }
    for (city, key) in [
        ("튀니스", "france"),
        ("콩스탕틴", "france"),
        ("스팍스", "france"),
        ("가베스", "france"),
        ("트리폴리", "italy"),
        ("미스라타", "italy"),
        ("시르테", "italy"),
        ("가다메스", "italy"),
    ] {
        let holder = world.initial_control[at(&world, city).index()];
        assert_eq!(holder, Some(faction(&world, key)), "{city}");
    }
}

/// 두 나라가 맞닿은 칸들이 나라마다 한 줄로 이어진다. 끊긴 데가 있으면 전선이 둘이다.
#[test]
fn there_is_one_front() {
    let world = north_africa();
    let holder = |p: ProvinceId| world.initial_control[p.index()];
    for key in ["france", "italy"] {
        let us = Some(faction(&world, key));
        let faces = |p: ProvinceId| {
            let mut near = world.province(p).edges.iter().map(|e| e.to);
            holder(p) == us && near.any(|q| holder(q) != us)
        };
        let front: BTreeSet<_> = land(&world).into_iter().filter(|&p| faces(p)).collect();
        assert!((10..=18).contains(&front.len()), "{key}: {}", front.len());
        let joined = walk(&world, *front.first().unwrap(), faces);
        assert_eq!(joined, front, "{key}: the front is in pieces");
    }
}

/// 판 밖에서 오는 것은 없다. 나라마다 공장, 허브, 항구 둘 이상, 사단 스물에서 마흔, 군함이 있다. 군함은 한 척이다: 둘이면
/// 상대가 열흘 안에 비어 있는 수도에 상륙한다(`data/geo/north-africa/setup.yaml`).
#[test]
fn both_countries_can_fight_on_their_own() {
    let world = north_africa();
    for key in ["france", "italy"] {
        let us = faction(&world, key);
        let own = land(&world)
            .into_iter()
            .filter(|p| world.initial_control[p.index()] == Some(us));
        let own: Vec<_> = own.map(|p| world.province(p)).collect();
        let works: u32 = own.iter().map(|p| u32::from(p.factory)).sum();
        assert_eq!(works, 18, "{key}");
        let harbors = own.iter().filter(|p| p.hub > 0 && p.coast).count();
        assert!(harbors >= 2, "{key}: {harbors} harbors");
        let (ships, troops): (Vec<_>, Vec<_>) = (world.initial_divisions.iter())
            .filter(|d| d.faction == us)
            .partition(|d| world.unit_type(d.unit_type).naval);
        assert_eq!(ships.len(), 1, "{key}");
        assert!((20..=40).contains(&troops.len()), "{key}");
    }
}

/// 자르는 표가 자료와 맞지 않으면 까닭을 알린다.
#[test]
fn a_wrong_cut_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    common::copy_europe(dir.path());
    let to = dir.path().join("geo/north-africa");
    fs::create_dir_all(&to).unwrap();
    let table = fs::read_to_string(common::data_dir().join("geo/north-africa/setup.yaml")).unwrap();
    let read = |text: String| {
        fs::write(to.join("setup.yaml"), text).unwrap();
        Geography::read(dir.path(), "north-africa").map(|_| ()) // 자료는 찍기에 길다
    };
    read(table.clone()).unwrap();
    for (old, new, why) in [
        ("from: europe", "from: ../europe", "use lower case letters"),
        ("from: europe", "from: asia", "asia"),
        ("west: 1390", "west: 1395", "must be multiples of 10"),
        ("west: 1390", "west: 2370", "must be multiples of 10"),
        ("south: 4450", "south: 4680", "within the 5530 x 4670 km"),
        ("[DZA, TUN, LBY]}", "[DZA, TUN, XXX]}", "no country \"XXX\""),
        // 남기지 않은 나라와 범위 밖의 것은 이 지도에 없다.
        ("land: [LBY]", "land: [LBY, ITA]", "no land \"ITA\""),
        (
            "Surt: 3",
            "Surt: 3, Palermo: 1",
            "no city \"Palermo\" on this map",
        ),
        (
            "Surt: 3",
            "Surt: 3, Banghazi: 1",
            "no city \"Banghazi\" on this map",
        ),
        (
            "at: 32.31N 10.39E",
            "at: 48N 10.39E",
            "레마다 is off the map",
        ),
    ] {
        assert!(table.contains(old), "{old}");
        let error = read(table.replacen(old, new, 1)).expect_err(why);
        assert!(error.to_string().contains(why), "{new}: {error}");
    }
}
