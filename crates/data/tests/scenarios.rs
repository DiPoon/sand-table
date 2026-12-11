//! 커밋된 시나리오로 돌리는 테스트: 골든 해시와 기준 자료와의 틱별 대조(docs/rust-plan.md §6).

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use sim::testkit::Script;
use sim::testkit::reference::{parse, replay};
use sim::{
    Commander, Edge, Engine, EquipmentKind, Faction, InitialArmy, InitialDivision, ModeThreshold,
    OperationRules, Province, Region, River, Rules, State, Terrain, UnitType, World,
};

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn scenario(name: &str) -> World {
    data::load(&repo().join("data"), name).unwrap()
}

fn run(world: World, seed: u64, script_seed: u64, ticks: usize) -> State {
    let mut script = Script::new(&world, script_seed);
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(seed);
    for _ in 0..ticks {
        let commands = script.commands(&state, 30);
        engine.step(&mut state, &commands);
    }
    state
}

/// 샘플 시나리오, 시드 42, 스크립트 시드 7, 1,500틱의 마지막 상태 해시. 어느 CPU에서나
/// 같아야 한다. 규칙을 일부러 바꿀 때만(`SIM_VERSION`을 올리며) 고친다.
#[test]
fn golden_hash() {
    let state = run(scenario("sample"), 42, 7, 1500);
    assert_eq!(
        state.hash().to_string(),
        "512d19d81f620c64516620da1ede356a391f2a20a6fe9ee5c5d7e1fb32dd73a6"
    );
}

/// 스크립트로 돌린 판이 실제로 규칙을 건드려야 위의 테스트가 뜻이 있다.
#[test]
fn scripted_run_has_action() {
    let world = scenario("sample");
    let initial_divisions = world.initial_divisions.len();
    let initial_control = world.initial_control.clone();
    let state = run(world, 42, 7, 1500);
    assert!(
        state.divisions.len() < initial_divisions,
        "no division was destroyed"
    );
    let changed = state
        .provinces
        .iter()
        .zip(&initial_control)
        .filter(|(now, before)| now.controller != **before)
        .count();
    assert!(changed > 0, "no province changed hands");
}

#[test]
fn seed_changes_the_result() {
    let a = run(scenario("sample"), 1, 7, 1500);
    let b = run(scenario("sample"), 2, 7, 1500);
    assert_ne!(a.hash(), b.hash());
}

/// 기준 자료(처음에 옛 Go 엔진으로 뽑았다)의 샘플 시나리오와 생성 맵의 판 여섯을 틱마다
/// 대조한다. 데이터 해시도 대조하므로, 세계가 기준 자료를 뽑을 때와 같은지도 함께 확인된다.
#[test]
fn every_tick_matches_the_reference_on_the_committed_scenarios() {
    let mut checked = 0;
    let dir = repo().join("testdata/reference");
    // 판의 파일만 본다. `views/`는 뷰의 기준 자료다(view 크레이트의 테스트가 본다).
    let mut entries: Vec<PathBuf> = fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_file())
        .collect();
    entries.sort();
    for path in entries {
        let text = fs::read_to_string(&path).unwrap();
        let run = parse(&text).unwrap();
        if run.world.starts_with("grid-") {
            continue; // sim 크레이트의 테스트가 본다
        }
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(run.ticks.len(), 1500, "{name}");
        if let Err(m) = replay(scenario(&run.world), &run) {
            panic!("{name}: first mismatch at tick {}: {}", m.tick, m.what);
        }
        checked += 1;
    }
    assert_eq!(checked, 6);
}

/// 장비 종류 칸(번호 순: artillery, small_arms, tanks)마다의 이름. 칸이 하나라도 늘 0이면
/// 로더가 그 칸을 읽지 않는 것이다.
const KIND_FIELDS: [&str; 3] = [
    "unit_type.equipment[artillery]",
    "unit_type.equipment[small_arms]",
    "unit_type.equipment[tanks]",
];
const STOCKPILE_FIELDS: [&str; 3] = [
    "faction.stockpile[artillery]",
    "faction.stockpile[small_arms]",
    "faction.stockpile[tanks]",
];

/// 로더가 커밋된 두 시나리오의 모든 필드를 채운다. 두 세계를 통틀어 늘 비어 있거나 0인 필드가
/// 있으면 로더가 그 필드를 읽지 않는 것이다(옛 Go의 `TestLoadCoversEveryField`가 보던 것).
///
/// 구조체마다 `..` 없이 풀어 쓴다. `World`에 필드를 더하면 여기서 그 필드를 받지 않는 한
/// 컴파일되지 않고, 받고 쓰지 않으면 쓰지 않은 변수라는 경고(CI에서는 오류)가 난다.
#[test]
fn committed_scenarios_fill_every_field() {
    // 필드 이름 → 두 세계 어디서든 "채워진" 값을 한 번이라도 보았는가.
    let mut seen: BTreeMap<&str, bool> = BTreeMap::new();
    let mut mark = |field: &'static str, filled: bool| *seen.entry(field).or_default() |= filled;

    for name in ["sample", "generated"] {
        let World {
            scenario: scenario_name,
            rules,
            terrains,
            unit_types,
            equipment,
            provinces,
            regions,
            factions,
            initial_control,
            initial_divisions,
            commanders,
            armies,
        } = scenario(name);
        mark("scenario", !scenario_name.is_empty());

        let Rules {
            roll_min,
            roll_max,
            org_damage,
            strength_damage,
            max_reduction,
            min_supply_effect,
            extra_direction_width,
            supply_full_range,
            supply_max_range,
            attrition,
            equipment_loss,
            manpower_rate,
            equipment_rate,
            vision_range,
            operations,
        } = rules;
        mark("rules.roll_min", roll_min > 0);
        mark("rules.roll_max", roll_max > 0);
        mark("rules.org_damage", org_damage > 0);
        mark("rules.strength_damage", strength_damage > 0);
        mark("rules.max_reduction", max_reduction > 0);
        mark("rules.min_supply_effect", min_supply_effect > 0);
        mark("rules.extra_direction_width", extra_direction_width > 0);
        mark("rules.supply_full_range", supply_full_range > 0);
        mark("rules.supply_max_range", supply_max_range > 0);
        mark("rules.attrition", attrition > 0);
        mark("rules.equipment_loss", equipment_loss > 0);
        mark("rules.manpower_rate", manpower_rate > 0);
        mark("rules.equipment_rate", equipment_rate > 0);
        mark("rules.vision_range", vision_range > 0);
        let OperationRules {
            army_size,
            order_delay,
            planning_max,
            planning_gain,
            planning_decay,
            modes,
        } = operations;
        mark("operations.army_size", army_size > 0);
        mark("operations.order_delay", order_delay > 0);
        mark("operations.planning_max", planning_max > 0);
        mark("operations.planning_gain", planning_gain > 0);
        mark("operations.planning_decay", planning_decay > 0);
        // 세 방식이 서로 다른 값이어야 세 칸을 모두 읽은 것이다.
        let [careful, balanced, aggressive] = modes;
        for (
            mode,
            ModeThreshold {
                min_org,
                min_strength,
            },
        ) in [
            ("careful", careful),
            ("balanced", balanced),
            ("aggressive", aggressive),
        ] {
            mark(mode, min_org > 0 && min_strength > 0);
        }
        mark(
            "operations.modes differ",
            careful != balanced && balanced != aggressive,
        );

        for Commander {
            key,
            name,
            attack_bonus,
            defense_bonus,
            planning_max_bonus,
            planning_gain_bonus,
            mode_shift,
        } in commanders
        {
            mark("commander.key", !key.is_empty());
            mark("commander.name", !name.is_empty());
            mark("commander.attack_bonus", attack_bonus != 0);
            mark("commander.defense_bonus", defense_bonus != 0);
            mark("commander.planning_max_bonus", planning_max_bonus != 0);
            mark("commander.planning_gain_bonus", planning_gain_bonus != 0);
            mark("commander.mode_shift", mode_shift != 0);
        }

        for InitialArmy {
            key,
            faction,
            name,
            commander,
        } in armies
        {
            mark("army.key", !key.is_empty());
            mark("army.faction", faction.get() > 1);
            mark("army.name", !name.is_empty());
            mark("army.commander", commander.is_some());
        }

        for Terrain {
            key,
            name,
            move_cost,
            defense_bonus,
            combat_width,
            passable,
        } in terrains
        {
            mark("terrain.key", !key.is_empty());
            mark("terrain.name", !name.is_empty());
            mark("terrain.move_cost", move_cost > 0);
            mark("terrain.defense_bonus", defense_bonus > 0);
            mark("terrain.combat_width", combat_width > 0);
            // bool은 두 값을 모두 보아야 읽은 것이다.
            mark("terrain.passable true", passable);
            mark("terrain.passable false", !passable);
        }

        for UnitType {
            key,
            name,
            max_strength,
            max_org,
            attack,
            defense,
            speed,
            org_recovery,
            width,
            reinforce_chance,
            manpower,
            equipment: complement,
        } in unit_types
        {
            mark("unit_type.manpower", manpower > 0);
            // 칸마다 한 번이라도 0이 아니어야 모든 장비 종류를 읽은 것이다.
            for (kind, n) in complement.iter().enumerate() {
                mark(KIND_FIELDS[kind], *n > 0);
            }
            mark("unit_type.key", !key.is_empty());
            mark("unit_type.name", !name.is_empty());
            mark("unit_type.max_strength", max_strength > 0);
            mark("unit_type.max_org", max_org > 0);
            mark("unit_type.attack", attack > 0);
            mark("unit_type.defense", defense > 0);
            mark("unit_type.speed", speed > 0);
            mark("unit_type.org_recovery", org_recovery > 0);
            mark("unit_type.width", width > 0);
            mark("unit_type.reinforce_chance", reinforce_chance > 0);
        }

        for Province {
            key,
            name,
            terrain,
            x,
            y,
            hub,
            region,
            victory_points,
            edges,
        } in provinces
        {
            mark("province.key", !key.is_empty());
            mark("province.name", !name.is_empty());
            // 번호는 0도 올바른 값이다. 늘 0이면 첫 번째 것만 읽은 것이다.
            mark("province.terrain", terrain.0 > 0);
            mark("province.x", x > 0);
            mark("province.y", y > 0);
            mark("province.hub true", hub);
            mark("province.hub false", !hub);
            mark("province.region", region.is_some());
            mark("province.victory_points", victory_points > 0);
            mark("province.edges", !edges.is_empty());
            for Edge {
                to,
                distance,
                river,
                rail,
            } in edges
            {
                mark("edge.to", to.0 > 0);
                mark("edge.distance", distance > 0);
                mark("edge.river small", river == Some(River::Small));
                mark("edge.river large", river == Some(River::Large));
                mark("edge.rail", rail.is_some());
            }
        }

        for Region {
            key,
            name,
            capital,
            provinces,
            manpower,
            factories,
            infrastructure,
        } in regions
        {
            mark("region.key", !key.is_empty());
            mark("region.name", !name.is_empty());
            mark("region.capital", capital.0 > 0);
            mark("region.provinces", !provinces.is_empty());
            mark("region.manpower", manpower > 0);
            mark("region.factories", factories > 0);
            mark("region.infrastructure", infrastructure > 0);
        }

        for Faction {
            key,
            name,
            capital,
            manpower,
            stockpile,
        } in factions
        {
            mark("faction.key", !key.is_empty());
            mark("faction.name", !name.is_empty());
            mark("faction.capital", capital.is_some());
            mark("faction.manpower", manpower > 0);
            for (kind, n) in stockpile.iter().enumerate() {
                mark(STOCKPILE_FIELDS[kind], *n > 0);
            }
        }

        for EquipmentKind { key, name, weight } in equipment {
            mark("equipment.key", !key.is_empty());
            mark("equipment.name", !name.is_empty());
            // 가중치가 모두 같으면 어느 칸을 읽었는지 가려낼 수 없다.
            mark("equipment.weight > 1", weight > 1);
        }

        mark(
            "initial_control",
            initial_control.iter().any(Option::is_some),
        );

        for InitialDivision {
            faction,
            unit_type,
            name,
            location,
            army,
        } in initial_divisions
        {
            mark("initial_division.army", army.is_some_and(|a| a.0 > 1));
            mark("initial_division.faction", faction.get() > 1);
            mark("initial_division.unit_type", unit_type.0 > 0);
            mark("initial_division.name", !name.is_empty());
            mark("initial_division.location", location.0 > 0);
        }
    }

    let unseen: Vec<&str> = seen
        .iter()
        .filter(|(_, filled)| !**filled)
        .map(|(field, _)| *field)
        .collect();
    assert!(
        unseen.is_empty(),
        "never filled in either scenario: {unseen:?}"
    );
}
