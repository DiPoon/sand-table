//! 옵션과 규칙의 검사: 받을 것과 거부할 것, 그리고 규칙을 서버처럼 읽는가.

#![allow(clippy::unwrap_used)]

mod common;

use std::fs;

use clap::Parser;
use mapgen::cli::Args;
use mapgen::{
    DEFAULT_SPACING, GenerateError, MAX_LAND, MAX_SPACING, MIN_SPACING, Options, Rules, generate,
};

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
        unit_types: Default::default(),
        levels: common::rules().levels,
    };
    assert!(generate(&small(), &empty).is_err());
}

/// 생성기가 놓는 레벨이 규칙의 표에 없으면 만들지 않는다. 만들면 서버가 그 맵을 거부한다.
#[test]
fn facility_levels_must_be_in_the_rules() {
    let mut few_factories = common::rules();
    few_factories.levels.factory = 9;
    assert!(matches!(
        generate(&small(), &few_factories),
        Err(GenerateError::MissingLevel("factory_output", 10))
    ));
    let mut few_rails = common::rules();
    few_rails.levels.rail = 1;
    assert!(matches!(
        generate(&small(), &few_rails),
        Err(GenerateError::MissingLevel("rail_capacity", 2))
    ));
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
    for spacing in [0, 1, MIN_SPACING - 1, MAX_SPACING + 1, 1_001, 60_000] {
        let options = Options {
            spacing: Some(spacing),
            ..small()
        };
        assert!(
            matches!(generate(&options, &rules), Err(GenerateError::OutOfRange)),
            "spacing {spacing} was accepted"
        );
    }
    // 양 끝의 간격도 서버가 읽는 맵이 되고, 허브는 소수다. 간격이 좁아도 허브는 칸 수로 놓는다.
    for spacing in [MIN_SPACING, MAX_SPACING] {
        let map = common::make(&Options {
            seed: 4,
            land: 200,
            spacing: Some(spacing),
            ..Options::default()
        });
        let world = common::load(&map);
        let land = world.provinces.iter().filter(|p| !p.edges.is_empty());
        let land = land.count();
        let hubs = world.provinces.iter().filter(|p| p.hub > 0).count();
        assert!(
            (land / 40..=land / 8).contains(&hubs),
            "spacing {spacing} km: {hubs} hubs for {land} land provinces"
        );
    }
    assert_eq!(common::make(&small()).geometry.spacing, DEFAULT_SPACING);
}

/// 육지가 너무 많으면 만들기 전에 거부한다. 그 한도의 맵은 서버가 읽는다: 자리는 간격²마다 많아야 1.16개라 맵의 넓이에 놓이는 자리는 육지의
/// 세 배를 넘지 않는다.
#[test]
fn land_limit_fits_the_loader() {
    let most = usize::try_from(MAX_LAND).unwrap();
    assert!(3 * most <= data::MAX_PROVINCES);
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
        ("repair_cost: 1000", "repair_cost: 0"),
        ("repair_cost: 1000", "repair_cost: 250.5"), // 정수 자리의 소수
        ("hub_storage:    [2000,", "hub_storage: [20000,"), // 레벨이 오르면 줄지 않는다
        ("move_cost: 1000,", "move_cost: 0,"),
        ("move_cost: 1000,", "move_cost: 100001,"),
        // 평지가 둘, 둘째가 더 비싸다: 생성기가 어느 쪽 비용으로 허브를 놓을지 모른다.
        (
            "move_cost: 1000,",
            "move_cost: 1000, defense_bonus: 0, combat_width: 80}\n  - {id: plains, name: Plains, move_cost: 3000,",
        ),
        ("repair_cost: 1000", "repair_cost: 1000\n  railway_bonus: 2"), // 서버가 모르는 필드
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
    let (server, generator) = both("move_cost: 1500,", "move_cost: 1600,");
    let (world, rules) = (server.unwrap(), generator.unwrap());
    for terrain in world.terrains.iter().filter(|t| t.passable) {
        assert_eq!(
            rules.move_cost[&terrain.key], terrain.move_cost,
            "{}",
            terrain.key
        );
    }
}
