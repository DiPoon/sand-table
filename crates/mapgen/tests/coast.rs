//! 생성 맵의 해안과 공세선(attack-lines-plan.md §5.4, §6의 C2).
//!
//! 생성기의 이웃은 경계가 아주 짧은 두 칸을 이웃으로 치지 않아, 해안 칸만으로는 바닷가가 한
//! 줄로 이어지지 않는다. 닫는 길은 그 틈을 다리 칸(해안과 맞닿은 육지)으로 건넌다. 그래서
//! 해안 칸과 다리 칸이 함께 한 덩어리여야 바닷가까지 그은 선이 닫힌다.

#![allow(clippy::unwrap_used)]

mod common;

use std::collections::VecDeque;

use mapgen::Options;
use sim::area::{self, Lumps};
use sim::{FactionId, ProvinceId, World};

#[test]
fn coast_and_bridges_are_one_piece() {
    for seed in 1..=5 {
        let map = common::make(&Options {
            seed,
            name: "generated".to_string(),
            land: 800,
            factions: 2,
            spacing: Some(40),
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

/// 시드 1의 생성 맵에서, 두 진영의 접촉 프로빈스마다 가장 가까운 적의 바닷가까지 그은 선이
/// 모두 닫히고, 구역에 적의 수도가 들지 않으며, 구역을 차지한 뒤 적의 수도와 끊기는 적의 칸이
/// 없다(계획서 부록 A: 첫째 진영 35개, 둘째 진영 34개).
#[test]
fn lines_to_the_sea_close_on_the_generated_map() {
    let world = data::load(&common::data_dir(), "generated").unwrap();
    let mut counts = Vec::new();
    for index in 0..world.factions.len() {
        let us = FactionId::from_index(index);
        let control = &world.initial_control;
        let mut count = 0;
        for p in 0..world.provinces.len() {
            let from = ProvinceId::from_index(p);
            let contact = control[p] == Some(us)
                && world
                    .province(from)
                    .edges
                    .iter()
                    .any(|e| world.passable(e.to) && control[e.to.index()] != Some(us));
            if !contact {
                continue;
            }
            let Some(line) = to_the_sea(&world, us, from) else {
                continue;
            };
            count += 1;
            assert_eq!(
                area::check_line(&world, control, us, &line),
                Ok(()),
                "{}: {line:?}",
                world.province(from).key
            );
            assert!(
                area::closing_path(&world, control, us, &line).is_some(),
                "{}",
                world.province(from).key
            );
            let taken = area::line_area(&world, control, us, &line);
            let capitals: Vec<ProvinceId> = world
                .factions
                .iter()
                .enumerate()
                .filter(|&(f, _)| f != index)
                .filter_map(|(_, f)| f.capital)
                .collect();
            assert!(taken.iter().all(|p| !capitals.contains(p)));
            let mut after = control.clone();
            for q in &taken {
                after[q.index()] = Some(us);
            }
            let lumps = Lumps::new(&world, &after, us);
            let cut: Vec<&str> = (0..world.provinces.len())
                .map(ProvinceId::from_index)
                .filter(|&q| lumps.trapped(q))
                .map(|q| world.province(q).key.as_str())
                .collect();
            assert!(
                cut.is_empty(),
                "{}: cut off {cut:?}",
                world.province(from).key
            );
        }
        counts.push(count);
    }
    assert_eq!(counts, [35, 34]);
}
