//! 점대칭 지도(이슈 #37 §22.1): 두 진영의 조건이 똑같은가를, 서버가 읽은 세계에서 본다. 생성기의
//! 번호 매기기를 믿지 않고, 좌표로 짝을 찾아 하나씩 견준다.

#![allow(clippy::unwrap_used)]

mod common;

use std::collections::BTreeMap;

use mapgen::{GenerateError, Options, SHIPS_EACH, generate};
use sim::{FactionId, ProvinceId, World};

fn symmetric(seed: u64, land: u32) -> Options {
    Options {
        seed,
        land,
        name: "pairs".into(),
        symmetric: true,
        ..Options::default()
    }
}

/// 프로빈스마다 그 짝: 맵의 가운데에 대해 반대쪽에 있는 프로빈스.
fn twins(world: &World) -> Vec<ProvinceId> {
    let at: BTreeMap<(i32, i32), ProvinceId> = world
        .provinces
        .iter()
        .enumerate()
        .map(|(i, p)| ((p.x, p.y), ProvinceId::from_index(i)))
        .collect();
    // 가운데의 두 배 = 가로와 세로의 크기. 꼭짓점의 가장 큰 좌표가 맵의 크기다.
    let vertices = &world.geometry.as_ref().unwrap().vertices;
    let size = |k: usize| vertices.iter().map(|v| v[k]).max().unwrap() / 1024;
    let (width, height) = (size(0), size(1));
    world
        .provinces
        .iter()
        .map(|p| {
            *at.get(&(width - p.x, height - p.y))
                .unwrap_or_else(|| panic!("{} has no twin", p.key))
        })
        .collect()
}

/// 이슈 §22.1의 목록을 차례로 본다: 인접, 거리, 지형, 영토, 시설, 허브, 철도, 사단, 재고.
fn check(world: &World, label: &str) {
    let twin = twins(world);
    let other = |f: FactionId| FactionId::from_index(1 - f.index());
    assert_eq!(world.factions.len(), 2);
    for (i, p) in world.provinces.iter().enumerate() {
        let id = ProvinceId::from_index(i);
        let q = world.province(twin[i]);
        assert!(twin[i] != id && twin[twin[i].index()] == id, "{label}");
        let facts = |p: &sim::Province| (p.terrain, p.hub, p.factory, p.coast);
        assert_eq!(facts(p), facts(q), "{label}: {} and {}", p.key, q.key);
        let mut edges: Vec<_> = p
            .edges
            .iter()
            .map(|e| (twin[e.to.index()], e.distance, e.river, e.rail))
            .collect();
        edges.sort_by_key(|e| e.0);
        let theirs = q.edges.iter().map(|e| (e.to, e.distance, e.river, e.rail));
        assert!(
            theirs.eq(edges),
            "{label}: edges of {} and {}",
            p.key,
            q.key
        );
        assert_eq!(
            world.initial_control[i].map(other),
            world.initial_control[twin[i].index()],
            "{label}: owner of {}",
            p.key
        );
        // 같은 값끼리는 번호가 작은 쪽을 고른다. 짝의 번호가 차례를 지켜야 고른 것도 짝이 된다.
        for later in (i + 1..world.provinces.len()).filter(|&q| q != twin[i].index()) {
            assert!(
                twin[i] < twin[later],
                "{label}: the numbers favour one side"
            );
        }
    }
    // 사단과 군단: k번째끼리 짝이다.
    let of = |f: usize| {
        let divisions = world.initial_divisions.iter().enumerate();
        divisions.filter(move |(_, d)| d.faction.index() == f)
    };
    let corps = |f: usize| {
        let armies = world.armies.iter().enumerate();
        armies.filter(move |(_, a)| a.faction.index() == f)
    };
    let nth = |army: Option<sim::ArmyId>, f: usize| {
        let index = army?.index().unwrap(); // 군함은 군단에 들지 않는다
        corps(f).position(|(i, _)| i == index)
    };
    let ships = |f: usize| of(f).filter(|(_, d)| world.is_sea(d.location)).count();
    // 항구가 없는 작은 지도에는 양쪽 모두 군함이 없다.
    assert!([0, SHIPS_EACH].contains(&ships(0)), "{label}");
    assert_eq!(ships(0), ships(1), "{label}");
    assert_eq!(of(0).count(), 30 + ships(0), "{label}");
    assert_eq!(of(1).count(), 30 + ships(1), "{label}");
    assert_eq!((corps(0).count(), corps(1).count()), (3, 3), "{label}");
    for ((i, a), (j, b)) in of(0).zip(of(1)) {
        assert_eq!((a.unit_type, &a.name), (b.unit_type, &b.name), "{label}");
        assert_eq!(twin[a.location.index()], b.location, "{label}: {}", a.name);
        assert_eq!(nth(a.army, 0), nth(b.army, 1), "{label}: {}", a.name);
        assert_eq!(i.abs_diff(j), 1, "{label}: 번호를 번갈아 받는다");
    }
    // 재고는 시나리오가 허브마다 같은 비율로 준다.
    assert!(world.initial_stock > 0);
    assert_eq!(world.time_limit, Some(1200));
}

#[test]
fn both_sides_start_the_same() {
    let rules = common::rules();
    // 홀수인 81은 짝수로 올린다. 거기서는 지형의 몫도 홀수에서 끊긴다.
    for (land, fewest) in [(800, 10), (200, 6), (81, 6)] {
        let mut made = 0;
        for seed in 1..=12 {
            let map = match generate(&symmetric(seed, land), &rules) {
                Ok(map) => map,
                // 육지가 가운데에서 갈라지는 시드는 거부한다.
                Err(GenerateError::Asymmetric(_)) => continue,
                Err(e) => panic!("seed {seed}, land {land}: {e}"),
            };
            check(&common::load(&map), &format!("seed {seed}, land {land}"));
            made += 1;
        }
        assert!(made >= fewest, "land {land}: {made} of 12 seeds");
    }
}

/// 꼭짓점까지 반 바퀴 돌리면 겹친다.
#[test]
fn the_borders_turn_onto_themselves() {
    let map = common::make(&symmetric(1, 800));
    let mut vertices = map.geometry.vertices.clone();
    let mut turned: Vec<_> = vertices
        .iter()
        .map(|&[x, y]| {
            let side = |n: i64| i32::try_from(n * 1024).unwrap();
            [side(map.width) - x, side(map.height) - y]
        })
        .collect();
    vertices.sort_unstable();
    turned.sort_unstable();
    assert_eq!(vertices, turned);
}

#[test]
fn only_two_factions_mirror_each_other() {
    let options = Options {
        factions: 3,
        ..symmetric(1, 300)
    };
    let result = generate(&options, &common::rules());
    assert!(matches!(result, Err(GenerateError::SymmetricFactions)));
}
