//! 생성 맵의 해안 연결과 해안까지의 점령 목표 검사.

#![allow(clippy::unwrap_used)]

mod common;

use std::collections::VecDeque;

use mapgen::Options;
use sim::{FactionId, ProvinceId, World};
use staff::objectives::{Sites, designate};
use staff::{Map, Mission, Task};

#[test]
fn coast_and_bridges_are_one_piece() {
    for seed in 1..=5 {
        let map = common::make(&Options {
            seed,
            name: "generated".to_string(),
            land: 800,
            factions: 2,
            spacing: Some(40),
            symmetric: false,
        });
        let n = map.provinces.len();
        let coast = |p: usize| map.provinces[p].coast;
        let land = |p: usize| map.provinces[p].terrain.is_land();
        let bridge = |p: usize| land(p) && !coast(p) && map.neighbours(p).any(|(_, q)| coast(q));
        let shore: Vec<usize> = (0..n).filter(|&p| coast(p) || bridge(p)).collect();
        assert!(!shore.is_empty(), "seed {seed}");
        // 해안 칸과 다리 칸만 지나는 너비 우선 탐색.
        let mut seen = vec![false; n];
        let mut queue = VecDeque::from([shore[0]]);
        seen[shore[0]] = true;
        let mut count = 0;
        while let Some(p) = queue.pop_front() {
            count += 1;
            for (_, q) in map.neighbours(p) {
                if !seen[q] && (coast(q) || bridge(q)) {
                    seen[q] = true;
                    queue.push_back(q);
                }
            }
        }
        assert_eq!(count, shore.len(), "seed {seed}: the shore falls apart");
    }
}

/// 진영 `us`의 접촉 프로빈스 `from`에서 적의 칸만 지나 가장 가까운 적의 해안 칸까지의 가장 적은
/// 칸 수의 길. 같으면 번호가 작은 이웃부터 넓힌 너비 우선 탐색이다. `from`을 넣는다.
fn to_the_sea(world: &World, us: FactionId, from: ProvinceId) -> Option<Vec<ProvinceId>> {
    let n = world.provinces.len();
    let enemy = |p: ProvinceId| world.passable(p) && world.initial_control[p.index()] != Some(us);
    let mut previous = vec![None; n];
    let mut seen = vec![false; n];
    seen[from.index()] = true;
    let mut queue = VecDeque::from([from]);
    while let Some(here) = queue.pop_front() {
        if here != from && world.province(here).coast {
            let mut path = vec![here];
            let mut at = here;
            while let Some(back) = previous[at.index()] {
                path.push(back);
                at = back;
            }
            path.reverse();
            return Some(path);
        }
        for edge in &world.province(here).edges {
            let next = edge.to;
            if !seen[next.index()] && enemy(next) {
                seen[next.index()] = true;
                previous[next.index()] = Some(here);
                queue.push_back(next);
            }
        }
    }
    None
}

/// 실제 생성 지도에서 국경부터 바다까지의 좁은 돌파와 본토 전체 채우기를 검증한다.
#[test]
fn targets_to_the_sea_are_valid_on_the_generated_map() {
    let world = data::load(&common::data_dir(), "generated").unwrap();
    let map = Map::of(&world);
    let factories: Vec<_> = world.provinces.iter().map(|p| p.factory).collect();
    let hubs: Vec<_> = world.provinces.iter().map(|p| p.hub).collect();
    let sites = Sites {
        factories: &factories,
        hubs: &hubs,
    };
    let designate = |control, us, task: &Task| designate(&map, control, sites, us, task);
    let mut counts = Vec::new();
    for index in 0..world.factions.len() {
        let us = FactionId::from_index(index);
        let control = &world.initial_control;
        let mut count = 0;
        for p in 0..world.provinces.len() {
            let from = ProvinceId::from_index(p);
            if control[p] != Some(us) {
                continue;
            }
            let Some(line) = to_the_sea(&world, us, from) else {
                continue;
            };
            let Some(Mission::Front { edges, .. }) = designate(control, us, &Task::Front(from))
            else {
                panic!("expected a border")
            };
            assert_eq!(edges.len(), 68);
            assert!(designate(control, us, &Task::Occupy(line[1..].to_vec())).is_some());
            let task = Task::Destroy(line[1]);
            let Some(Mission::Mainland { area: fill, .. }) = designate(control, us, &task) else {
                panic!("expected a mainland")
            };
            assert!(fill.len() > 256);
            count += 1;
        }
        counts.push(count);
    }
    assert_eq!(counts, [34, 35]);
}
