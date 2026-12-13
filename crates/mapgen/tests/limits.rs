//! 옵션과 규칙의 검사: 받을 것과 거부할 것, 그리고 규칙을 서버처럼 읽는가.

#![allow(clippy::unwrap_used)]

mod common;

use std::fs;

use clap::Parser;
use mapgen::cli::Args;
use mapgen::{DEFAULT_SPACING, GenerateError, MAX_LAND, MIN_SPACING, Options, Rules, generate};

fn small() -> Options {
    Options {
        land: 60,
        ..Options::default()
    }
}

#[test]
fn bad_names_and_rules_are_refused() {
    for name in ["../x", "Sample", "a/b", "-a", "a.b"] {
        let options = Options {
            name: name.to_string(),
            ..small()
        };
        let error = generate(&options, &common::rules()).unwrap_err();
        assert!(
            matches!(error, GenerateError::BadName(_)),
            "{name}: {error}"
        );
    }
    let mut no_armor = common::rules();
    no_armor.unit_types.remove("armor");
    assert!(matches!(
        generate(&small(), &no_armor),
        Err(GenerateError::MissingUnitType("armor"))
    ));
    let mut no_breakthrough = common::rules();
    no_breakthrough.unit_types.remove("breakthrough");
    assert!(matches!(
        generate(&small(), &no_breakthrough),
        Err(GenerateError::MissingUnitType("breakthrough"))
    ));
    let empty = Rules {
        move_cost: Default::default(),
        impassable: Default::default(),
        supply_max_range: 240,
        unit_types: Default::default(),
    };
    assert!(generate(&small(), &empty).is_err());
}

#[test]
fn water_terrains_must_be_impassable() {
    let mut no_sea = common::rules();
    no_sea.impassable.remove("sea");
    assert!(matches!(
        generate(&small(), &no_sea),
        Err(GenerateError::MissingWaterTerrain("sea"))
    ));
    let mut passable_lake = common::rules();
    passable_lake.impassable.remove("lake");
    passable_lake.move_cost.insert("lake".to_string(), 1_000);
    assert!(generate(&small(), &passable_lake).is_err());
}

#[test]
fn spacing_limits() {
    let rules = common::rules();
    let top = rules.max_spacing();
    assert_eq!(top, 40, "supply.max_range 240 allows 40 km");
    for spacing in [0, 1, MIN_SPACING - 1, top + 1, 1_001, 60_000] {
        let options = Options {
            spacing: Some(spacing),
            ..small()
        };
        assert!(
            matches!(
                generate(&options, &rules),
                Err(GenerateError::OutOfRange { .. })
            ),
            "spacing {spacing} was accepted"
        );
    }
    // 가장 넓은 간격도 서버가 읽는 맵이 되고, 허브는 소수다: 보급 거리가 프로빈스 몇 개를 넘는다.
    let map = common::make(&Options {
        seed: 4,
        land: 200,
        spacing: Some(top),
        ..Options::default()
    });
    let world = common::load(&map);
    let land = world
        .provinces
        .iter()
        .filter(|p| !p.edges.is_empty())
        .count();
    let hubs = world.provinces.iter().filter(|p| p.hub).count();
    assert!(
        hubs <= land / 8,
        "spacing {top} km: {hubs} hubs for {land} land provinces"
    );
}

/// 간격을 정하지 않으면 40km, 규칙이 그보다 적게 허락하면 그만큼이다.
#[test]
fn default_spacing_follows_the_rules() {
    assert_eq!(common::make(&small()).geometry.spacing, DEFAULT_SPACING);
    let mut short = common::rules();
    short.supply_max_range = 239; // 39.8km를 허락한다: 정수로 39
    assert_eq!(short.max_spacing(), 39);
    assert_eq!(generate(&small(), &short).unwrap().geometry.spacing, 39);
    let error = generate(
        &Options {
            spacing: Some(DEFAULT_SPACING),
            ..small()
        },
        &short,
    )
    .unwrap_err();
    assert!(error.to_string().contains("5 to 39 km"), "{error}");
}

/// 어떤 간격도 받을 수 없을 만큼 짧은 보급 거리는 그것이 까닭이라고 말한다.
#[test]
fn too_short_supply_range() {
    let mut rules = common::rules();
    rules.supply_max_range = 24; // 4km를 허락한다
    for spacing in [None, Some(MIN_SPACING)] {
        let error = generate(&Options { spacing, ..small() }, &rules).unwrap_err();
        let text = error.to_string();
        assert!(
            text.contains("supply.max_range in rules.yaml (24 km) is too short"),
            "{spacing:?}: {text}"
        );
    }
}

/// 육지가 너무 많으면 만들기 전에 거부한다. 그 한도의 맵은 서버가 읽는다: 주는 많아야
/// 육지 ÷ 9(반올림)개, 자리는 간격²마다 많아야 1.16개라 맵의 넓이에 놓이는 자리는 육지의
/// 세 배를 넘지 않는다.
#[test]
fn land_limit_fits_the_loader() {
    let most = usize::try_from(MAX_LAND).unwrap();
    assert!((most + 4) / 9 <= data::MAX_STATES && 3 * most <= data::MAX_PROVINCES);
    let error = generate(
        &Options {
            land: MAX_LAND + 1,
            ..Options::default()
        },
        &common::rules(),
    )
    .unwrap_err();
    assert!(
        error.to_string().contains("50 to 20000 land provinces"),
        "{error}"
    );
}

#[test]
fn bad_arguments() {
    let bad: [&[&str]; 8] = [
        &["--spacing", "0"],
        &["--spacing", "NaN"],
        &["--spacing", "12.5"],
        &["--spacing", "12.5."],
        &["--land", "0"],
        &["--factions", "-1"],
        &["--name", ""],
        &["extra"],
    ];
    for args in bad {
        let line = std::iter::once("sandtable-mapgen").chain(args.iter().copied());
        assert!(Args::try_parse_from(line).is_err(), "{args:?} accepted");
    }
    let args = Args::try_parse_from(["sandtable-mapgen"]).unwrap();
    assert_eq!(args.options(), Options::default());
    assert_eq!(args.data, std::path::PathBuf::from(mapgen::DEFAULT_DATA));
}

/// 생성기는 규칙을 서버처럼 읽는다: 서버가 거부하는 것은 거부하고, 서버가 받는 것에서는 같은
/// 수치를 읽는다. 그래서 게임이 쓰는 규칙과 다른 규칙으로 맵을 만들 일이 없다.
#[test]
fn rules_are_read_like_the_server() {
    let map = common::make(&Options {
        name: "agree".to_string(),
        ..small()
    });
    let rules_file = fs::read_to_string(common::data_dir().join("rules.yaml")).unwrap();
    let units_file = fs::read_to_string(common::data_dir().join("units.yaml")).unwrap();
    // `old`를 `new`로 바꾼 rules.yaml(`old`가 "units:"로 시작하면 units.yaml)로 둘 다 읽는다.
    let both = |old: &str, new: &str| {
        let dir = tempfile::tempdir().unwrap();
        let (mut rules, mut units) = (rules_file.clone(), units_file.clone());
        match old.strip_prefix("units:") {
            Some(old) => {
                assert!(units.contains(old), "units.yaml has no {old:?}");
                units = units.replacen(old, new, 1);
            }
            None => {
                assert!(rules.contains(old), "rules.yaml has no {old:?}");
                rules = rules.replacen(old, new, 1);
            }
        }
        fs::write(dir.path().join("rules.yaml"), rules).unwrap();
        fs::write(dir.path().join("units.yaml"), units).unwrap();
        let commanders = common::data_dir().join("commanders.yaml");
        fs::copy(commanders, dir.path().join("commanders.yaml")).unwrap();
        map.write(dir.path()).unwrap();
        (data::load(dir.path(), "agree"), Rules::read(dir.path()))
    };
    // 서버가 거부하므로 생성기도 거부한다.
    let refused = [
        ("max_range: 240", "max_range: 80"), // full_range보다 길어야 한다
        ("max_range: 240", "max_range: 1000001"),
        ("max_range: 240", "max_range: 250.5"), // 정수 자리의 소수
        ("full_range: 80", "full_range: -1"),
        ("move_cost: 1000,", "move_cost: 0,"),
        ("move_cost: 1000,", "move_cost: 100001,"),
        // 평지가 둘, 둘째가 더 비싸다: 생성기가 어느 쪽 비용으로 허브를 놓을지 모른다.
        (
            "move_cost: 1000,",
            "move_cost: 1000, defense_bonus: 0, combat_width: 80}\n  - {id: plains, name: Plains, move_cost: 3000,",
        ),
        ("max_range: 240", "max_range: 240\n  railway_bonus: 2"), // 서버가 모르는 필드
        (
            "defense_bonus: 150, combat_width: 70}",
            "defense_bonus: 150, combat_width: 0}",
        ),
        ("units:  max_org: 1000", "  max_org: 0"),
        ("army_size: 20", "army_size: 0"), // 작전의 상수도 규칙이다
        ("units:  speed: 4", "  speed: 4\n  morale: 3"),
    ];
    for (old, new) in refused {
        let (server, generator) = both(old, new);
        assert!(
            server.is_err(),
            "{new}: the server accepts it; the case tests nothing"
        );
        assert!(
            generator.is_err(),
            "{new}: the server refuses it, the generator accepts it"
        );
    }
    // 서버가 받으면 같은 수치를 읽는다.
    let (server, generator) = both("max_range: 240", "max_range: 250");
    let (world, rules) = (server.unwrap(), generator.unwrap());
    assert_eq!(rules.supply_max_range, world.rules.supply_max_range);
    for terrain in world.terrains.iter().filter(|t| t.passable) {
        assert_eq!(
            rules.move_cost[&terrain.key], terrain.move_cost,
            "{}",
            terrain.key
        );
    }
}
