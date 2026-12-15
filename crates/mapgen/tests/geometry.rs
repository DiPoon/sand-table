//! 최종 지도에서 변을 직접 모아 육지 간선, 해안, 최소 길이, 면적을 대조한다.
#![allow(clippy::unwrap_used)]

mod common;

use std::collections::{BTreeMap, BTreeSet};

use mapgen::{Map, Options, Terrain, geometry::SUBUNITS};

fn check_borders(map: &Map) {
    let mesh = &map.geometry;
    let unit = i128::from(SUBUNITS);
    let width = i128::from(map.width) * unit;
    let height = i128::from(map.height) * unit;
    let mut area2 = 0;
    let mut sides = BTreeMap::new();
    let mut land = BTreeSet::new();
    let mut coast = vec![false; map.provinces.len()];
    let mut under_one_km = false;
    assert_eq!(mesh.polygons.len(), map.provinces.len());
    let vertex = |id| mesh.vertices[usize::try_from(id).unwrap()].map(i128::from);
    for (i, ring) in mesh.polygons.iter().enumerate() {
        assert!(ring.len() >= 3 && ring.first() != ring.last());
        let p = map.provinces[i].at;
        let (x, y) = (i128::from(p.x) * unit, i128::from(p.y) * unit);
        for (&a, &b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
            let [ax, ay] = vertex(a);
            let [bx, by] = vertex(b);
            assert!((0..=width).contains(&ax) && (0..=height).contains(&ay));
            assert!((ax - x) * (by - y) >= (ay - y) * (bx - x));
            area2 += ax * by - ay * bx;
            if (ax == bx && (ax == 0 || ax == width)) || (ay == by && (ay == 0 || ay == height)) {
                continue;
            }
            assert!(sides.insert((a, b), i).is_none());
        }
    }
    assert_eq!(area2, 2 * width * height);
    for (&(a, b), &i) in &sides {
        let j = sides[&(b, a)];
        let [ax, ay] = vertex(a);
        let [bx, by] = vertex(b);
        let length2 = (ax - bx).pow(2) + (ay - by).pow(2);
        assert!(
            length2 * 1600 >= (i128::from(mesh.spacing) * unit).pow(2),
            "short edge {a}-{b}"
        );
        under_one_km |= length2 < unit.pow(2);
        if map.provinces[i].terrain.is_land() {
            coast[i] |= map.provinces[j].terrain == Terrain::Sea;
            if i < j && map.provinces[j].terrain.is_land() {
                assert!(land.insert((i, j)));
            }
        }
    }
    assert!(land.into_iter().eq(map.edges.iter().map(|e| (e.a, e.b))));
    assert!(coast.into_iter().eq(map.provinces.iter().map(|p| p.coast)));
    if map.land >= 800 {
        assert_eq!(under_one_km, mesh.spacing < 40);
    }
}

#[test]
fn borders_scale_with_spacing() {
    for spacing in [5, 20, 40] {
        for land in [50, 800, 2000] {
            let map = common::make(&Options {
                seed: 5,
                land,
                spacing: Some(spacing),
                ..Options::default()
            });
            check_borders(&map);
            if land == 800 {
                let world = common::load(&map);
                assert_eq!(world.geometry.as_ref(), Some(&map.geometry));
            }
        }
    }
}

/// 이 경계는 보로노이에서 약 795m다. 두 중심은 그대로 두고 끝점을 벌려 1km를 확보한다.
#[test]
fn the_default_map_keeps_the_short_border_between_50_and_52() {
    let map = common::make(&Options::default());
    let p = map.provinces[49].at;
    let q = map.provinces[51].at;
    assert_eq!((p.x, p.y, q.x, q.y), (1065, 688, 1090, 624));
    let mesh = &map.geometry;
    let shared: Vec<_> = mesh.polygons[49]
        .iter()
        .filter(|v| mesh.polygons[51].contains(v))
        .map(|&v| mesh.vertices[usize::try_from(v).unwrap()].map(i64::from))
        .collect();
    let [[ax, ay], [bx, by]] = shared[..] else {
        panic!("expected one shared segment")
    };
    let (dx, dy) = (bx - ax, by - ay);
    assert!((SUBUNITS.pow(2)..=(SUBUNITS + 3).pow(2)).contains(&(dx * dx + dy * dy)));
    assert!((dx * (q.x - p.x) + dy * (q.y - p.y)).abs() < p.distance(q));
    let edge = map.edge_between(49, 51).unwrap();
    assert_eq!(map.edges[edge].distance, 69);
}
