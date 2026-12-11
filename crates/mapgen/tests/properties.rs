//! 만든 맵이 지키는 성질(docs/land-war-plan.md §12의 M1 기록): 서버가 읽는다, 육지가 이어져
//! 있다, 주와 진영이 이어져 있다, 진영의 몫이 범위 안이다, 처음부터 보급이 닿는다, 판이 돈다.

#![allow(clippy::unwrap_used)]

mod common;

use mapgen::{
    ARMIES_EACH, ARMOR_EACH, BORDER_EACH, BREAKTHROUGH_EACH, Options, RESERVE_SHARE, Unit,
};
use sim::testkit::Script;
use sim::{Engine, FactionId, ProvinceId, World};

/// `inside`가 참인 프로빈스들이 간선으로 한 덩어리인가.
fn connected(world: &World, inside: impl Fn(usize) -> bool) -> bool {
    let all: Vec<usize> = (0..world.provinces.len()).filter(|&p| inside(p)).collect();
    let Some(&start) = all.first() else {
        return true;
    };
    let mut seen = vec![false; world.provinces.len()];
    seen[start] = true;
    let mut queue = vec![start];
    let mut reached = 0;
    while let Some(p) = queue.pop() {
        reached += 1;
        for edge in &world.provinces[p].edges {
            let to = edge.to.index();
            if !seen[to] && inside(to) {
                seen[to] = true;
                queue.push(to);
            }
        }
    }
    reached == all.len()
}

fn passable(world: &World, p: usize) -> bool {
    world.terrains[world.provinces[p].terrain.index()].passable
}

/// 진영의 수가 많은 것까지: 가장 가까운 수도로만 나누면 진영이 늘수록 몫이 벌어진다.
#[test]
fn generated_maps_are_playable() {
    let cases = [
        Options::default(),
        Options {
            seed: 2,
            land: 300,
            factions: 3,
            ..Options::default()
        },
        Options {
            seed: 4,
            land: 400,
            factions: 5,
            ..Options::default()
        },
        Options {
            factions: 8,
            ..Options::default()
        },
    ];
    for options in cases {
        let map = common::make(&options);
        let world = common::load(&map);
        let label = format!(
            "seed {}, land {}, {} factions",
            options.seed, options.land, options.factions
        );

        let (mut land, mut rivers, mut rails, mut hubs, mut vp) = (0, 0, 0, 0, 0);
        for (p, province) in world.provinces.iter().enumerate() {
            if !passable(&world, p) {
                assert!(
                    province.edges.is_empty() && province.region.is_none(),
                    "{label}: water {} has edges or a state",
                    province.key
                );
                continue;
            }
            land += 1;
            assert!(
                province.region.is_some() && world.initial_control[p].is_some(),
                "{label}: land {} has no state or no controller",
                province.key
            );
            hubs += usize::from(province.hub);
            vp += province.victory_points;
            rivers += province.edges.iter().filter(|e| e.river.is_some()).count();
            rails += province.edges.iter().filter(|e| e.rail.is_some()).count();
        }
        let asked = usize::try_from(options.land).unwrap();
        assert!(land >= asked * 9 / 10, "{label}: {land} land provinces");
        assert!(
            connected(&world, |p| passable(&world, p)),
            "{label}: the land is not one piece"
        );

        let factions = world.factions.len();
        for f in 0..factions {
            let id = FactionId::from_index(f);
            let own = |p: usize| world.initial_control[p] == Some(id);
            let held = (0..world.provinces.len()).filter(|&p| own(p)).count();
            assert!(
                connected(&world, own),
                "{label}: faction {f} is not one piece"
            );
            // 몫 = held ÷ (land ÷ factions), 0.75 ~ 1.3.
            assert!(
                held * factions * 4 >= 3 * land && held * factions * 10 <= 13 * land,
                "{label}: faction {f} holds {held} of {land}"
            );
            let capital = world.factions[f]
                .capital
                .expect("every faction has a capital");
            let capital = &world.provinces[capital.index()];
            assert!(
                capital.victory_points >= 10 && capital.hub,
                "{label}: capital of faction {f}"
            );
        }
        for region in &world.regions {
            let inside = |p: usize| region.provinces.contains(&ProvinceId::from_index(p));
            assert!(
                connected(&world, inside),
                "{label}: state {} is not one piece",
                region.key
            );
        }
        assert!(
            rivers > 0 && rails > 0 && hubs >= factions && vp > 0,
            "{label}"
        );
        // 허브는 소수다: 진영마다 몇 개이지, 구석마다 하나가 아니다.
        assert!(
            hubs <= land / 8,
            "{label}: {hubs} hubs for {land} land provinces"
        );

        // 처음부터 모든 육지에 그 통제자의 보급이 닿는다.
        let mut engine = Engine::new(world.clone());
        let mut state = engine.initial_state(1);
        for p in 0..world.provinces.len() {
            if let Some(f) = world.initial_control[p] {
                let level = engine
                    .supply_level(&state, f, ProvinceId::from_index(p))
                    .unwrap();
                assert!(
                    level > 0,
                    "{label}: {} has no supply at the start",
                    world.provinces[p].key
                );
            }
        }
        // 판이 돈다.
        let mut script = Script::new(&world, 3);
        for _ in 0..300 {
            let commands = script.commands(&state, 20);
            engine.step(&mut state, &commands);
        }
        assert!(!state.divisions.is_empty(), "{label}: no divisions left");
    }
}

/// 국경이 사단보다 짧은 진영도 같은 구성으로 시작한다: 보병 21, 돌파 3, 기갑 6. 인력 풀과
/// 장비 비축은 그 진영 군의 정원 합의 200‰(버림)이다(m2-plan.md §10).
#[test]
fn every_faction_starts_with_the_same_divisions_and_reserves() {
    let map = common::make(&Options {
        land: 400,
        factions: 8,
        ..Options::default()
    });
    let rules = common::rules();
    for f in 0..map.factions.len() {
        let count = |unit| {
            map.divisions
                .iter()
                .filter(|d| d.faction == f && d.unit == unit)
                .count()
        };
        assert_eq!(
            count(Unit::Infantry),
            BORDER_EACH - BREAKTHROUGH_EACH,
            "faction {f}"
        );
        assert_eq!(count(Unit::Breakthrough), BREAKTHROUGH_EACH, "faction {f}");
        assert_eq!(count(Unit::Armor), ARMOR_EACH, "faction {f}");

        let complement = |unit: Unit| &rules.unit_types[unit.key()];
        let total = |of: &dyn Fn(Unit) -> i64| {
            map.divisions
                .iter()
                .filter(|d| d.faction == f)
                .map(|d| of(d.unit))
                .sum::<i64>()
        };
        let faction = &map.factions[f];
        let manpower = total(&|u| complement(u).manpower);
        assert_eq!(faction.manpower, manpower * RESERVE_SHARE / 1000);
        let keys: Vec<&str> = faction.stockpile.keys().map(String::as_str).collect();
        assert_eq!(keys, ["artillery", "small_arms", "tanks"]);
        for (key, &n) in &faction.stockpile {
            let need = total(&|u| complement(u).equipment[key]);
            assert_eq!(n, need * RESERVE_SHARE / 1000, "faction {f} {key}");
        }
    }
    // 기본 맵의 수치(m2-plan.md 부록 A): 인력 68,760명, 보병 화기 6,060, 포 266, 전차 240.
    let map = common::make(&Options::default());
    let faction = &map.factions[0];
    assert_eq!(faction.manpower, 68_760);
    let stockpile: Vec<i64> = faction.stockpile.values().copied().collect();
    assert_eq!(stockpile, [266, 6060, 240]);
}

/// 진영마다 군 셋이고, 군마다 보병 일곱, 돌파 하나, 기갑 둘이다(operations-plan.md §5.1,
/// m2-plan.md §10). 국경의 사단(보병과 돌파)은 국경을 따라 줄 세운 순서로 끊으므로, 한 군의
/// 국경 사단은 국경의 덩어리 하나에 서고 덩어리가 끝나는 곳에서만 다음 덩어리로 넘어간다.
/// 기본 맵에서 국경이 한 덩어리인 진영은 군마다 이어진 구간에 서고, 두 덩어리인 진영(23칸과
/// 11칸)은 한 군이 덩어리 둘에 걸친다.
#[test]
fn armies_split_the_border_into_stretches() {
    let map = common::make(&Options::default());
    let world = common::load(&map);
    assert_eq!(world.armies.len(), map.factions.len() * ARMIES_EACH);
    let mut spans = Vec::new();
    for (a, army) in map.armies.iter().enumerate() {
        let of = |unit| {
            map.divisions
                .iter()
                .filter(|d| d.army == a && d.unit == unit)
                .collect::<Vec<_>>()
        };
        let (infantry, breakthrough, armor) =
            (of(Unit::Infantry), of(Unit::Breakthrough), of(Unit::Armor));
        assert_eq!(infantry.len(), 7, "army {}", army.key);
        assert_eq!(breakthrough.len(), 1, "army {}", army.key);
        assert_eq!(armor.len(), ARMOR_EACH / ARMIES_EACH, "army {}", army.key);
        assert!(
            infantry
                .iter()
                .chain(&breakthrough)
                .chain(&armor)
                .all(|d| d.faction == army.faction)
        );
        // 국경의 사단: 보병과 돌파.
        let infantry: Vec<_> = infantry.into_iter().chain(breakthrough).collect();

        // 국경의 덩어리마다 번호를 매긴다.
        let f = army.faction;
        let border = |p: usize| {
            map.faction_of(p) == Some(f)
                && map.neighbours(p).any(|(_, n)| map.faction_of(n) != Some(f))
        };
        let mut piece = vec![usize::MAX; map.provinces.len()];
        let mut pieces = 0;
        for start in (0..map.provinces.len()).filter(|&p| border(p)) {
            if piece[start] != usize::MAX {
                continue;
            }
            piece[start] = pieces;
            let mut stack = vec![start];
            while let Some(p) = stack.pop() {
                for (_, n) in map.neighbours(p) {
                    if piece[n] == usize::MAX && border(n) {
                        piece[n] = pieces;
                        stack.push(n);
                    }
                }
            }
            pieces += 1;
        }
        let mut touched: Vec<usize> = infantry.iter().map(|d| piece[d.at]).collect();
        touched.sort_unstable();
        touched.dedup();
        spans.push((pieces, touched.len()));
    }
    // (국경의 덩어리 수, 그 군의 보병이 선 덩어리 수)
    assert_eq!(spans, [(1, 1), (1, 1), (1, 1), (2, 2), (2, 1), (2, 1)]);
}

#[test]
fn same_seed_same_files_other_seed_other_map() {
    let dir = std::path::Path::new(mapgen::DEFAULT_DATA);
    let options = Options {
        seed: 7,
        land: 300,
        ..Options::default()
    };
    let (a, b) = (common::make(&options), common::make(&options));
    assert_eq!(a.map_yaml(dir), b.map_yaml(dir));
    assert_eq!(a.scenario_yaml(dir), b.scenario_yaml(dir));
    let c = common::make(&Options { seed: 8, ..options });
    assert_ne!(a.map_yaml(dir), c.map_yaml(dir));
}

/// 생성기가 받는 이름이면 서버가 읽는다. YAML이 글이 아닌 것으로 읽을 이름까지.
#[test]
fn any_valid_name_loads() {
    for name in ["null", "true", "no", "0", "1e3", "0x1f"] {
        let map = common::make(&Options {
            name: name.to_string(),
            land: 60,
            ..Options::default()
        });
        let world = common::load(&map);
        assert_eq!(world.provinces.len(), map.provinces.len(), "{name}");
    }
}

/// 진영이 여럿이어도 땅이 넉넉하면 몫이 맞고, 진영마다 땅이 너무 적으면 맞추지 못한다.
#[test]
fn uneven_land_is_told() {
    let balanced = |land, factions, seed| {
        common::make(&Options {
            seed,
            land,
            factions,
            ..Options::default()
        })
        .balanced()
    };
    assert!(balanced(800, 2, 1));
    for seed in 1..=4 {
        assert!(balanced(400, 8, seed), "seed {seed}, land 400, 8 factions");
    }
    assert!(!balanced(60, 8, 3), "land 60, 8 factions");
    let map = common::make(&Options {
        seed: 3,
        land: 60,
        factions: 8,
        ..Options::default()
    });
    let warning = mapgen::cli::uneven_warning(&map).unwrap();
    assert!(warning.contains("times a fair share"), "{warning}");
    assert_eq!(
        mapgen::cli::uneven_warning(&common::make(&Options::default())),
        None
    );
}

/// 프로빈스가 아주 촘촘하면 수도의 보급 거리가 진영 전체를 덮어, 허브가 수도뿐이다. 그 맵도
/// 서버가 읽는다.
#[test]
fn lone_hubs_are_told() {
    for (land, spacing, lone) in [
        (800, Some(5), true),
        (400, Some(5), true),
        (800, None, false),
    ] {
        let map = common::make(&Options {
            land,
            spacing,
            ..Options::default()
        });
        let warning = mapgen::cli::lone_hub_warning(&map);
        // 허브가 수도뿐이면 철도가 하나도 없을 수 있다. 그런 맵도 서버가 읽는다.
        let world = common::load(&map);
        assert_eq!(world.provinces.len(), map.provinces.len());
        assert_eq!(
            warning.is_some(),
            lone,
            "land {land}, spacing {spacing:?}: {warning:?}"
        );
    }
}

/// 모서리보다 긴 경계를 맞댄 두 육지는 어느 간격에서나 이웃이다: 기준(간격의 1/40)이 셀의
/// 크기를 따른다. 그리고 그보다 짧은 경계의 간선은 없다.
#[test]
fn borders_scale_with_spacing() {
    use mapgen::delaunay::triangulate;
    use mapgen::geometry::{SUBUNITS, circumcenter};
    let top = common::rules().max_spacing();
    for spacing in [5, 20, top] {
        let map = common::make(&Options {
            seed: 3,
            land: 200,
            spacing: Some(spacing),
            ..Options::default()
        });
        let points: Vec<_> = map.provinces.iter().map(|p| p.at).collect();
        let tri = triangulate(&points).unwrap();
        let center = |t: usize| {
            let [a, b, c] = tri.triangles[t].map(|i| points[i]);
            circumcenter(a, b, c).unwrap()
        };
        let (mut long, mut short_but_over_a_km) = (0, 0);
        for t in 0..tri.triangles.len() {
            for k in 0..3 {
                let Some(o) = tri.neighbors[t][k].filter(|&o| o > t) else {
                    continue;
                };
                let (a, b) = tri.edge(t, k);
                if !(map.provinces[a].terrain.is_land() && map.provinces[b].terrain.is_land()) {
                    continue;
                }
                let (p, q) = (center(t), center(o));
                let length2 = (p.x - q.x).pow(2) + (p.y - q.y).pow(2);
                let threshold = i128::from(spacing) * i128::from(SUBUNITS);
                let is_edge = map.edge_between(a, b).is_some();
                // 길이 ≥ 간격/40 ⇔ (40 × 길이)² ≥ 간격²
                if 1_600 * length2 >= threshold * threshold {
                    long += 1;
                    assert!(is_edge, "spacing {spacing}: a land border without an edge");
                    if length2 < i128::from(SUBUNITS).pow(2) {
                        short_but_over_a_km += 1; // 1km로 고정한 기준이었다면 빠졌을 경계
                    }
                } else {
                    assert!(!is_edge, "spacing {spacing}: an edge across a corner");
                }
            }
        }
        assert_eq!(long, map.edges.len(), "spacing {spacing}");
        eprintln!("spacing {spacing} km: {long} edges, {short_but_over_a_km} of them under 1 km");
    }
}
