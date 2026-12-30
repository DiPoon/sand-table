//! 로더가 받아야 할 것과 거부해야 할 것. 작은 맵과 시나리오를 임시 디렉토리에 쓰고,
//! 한 군데씩 고쳐 가며 읽어 본다. 오류 문구는 옛 Go 로더와 같다.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use data::Policy;
use serde_json::Value;
use sim::{FactionId, ProvinceId, River, World};

/// 줄로 놓인 프로빈스 a-b-c-d와 호수 x.
const BASE_MAP: &str = "
provinces:
  - {id: a, name: A, terrain: plains, pos: [0, 0], hub: 2, factory: 3}
  - {id: b, name: B, terrain: plains, pos: [40, 0]}
  - {id: c, name: C, terrain: forest, pos: [80, 0]}
  - {id: d, name: D, terrain: plains, pos: [120, 0], hub: 1, factory: 1}
  - {id: x, name: X, terrain: lake, pos: [60, 40]}
edges:
  - [a, b, 40]
  - [b, c, 40]
  - [c, d, 40]
  - [c, x, 30]
rivers:
  - [b, c, large]
railways:
  - [a, b, 1]
";

const BASE_SCENARIO: &str = "
map: m
stock: 250
factions:
  - {id: west, name: West, provinces: [a, b]}
  - {id: east, name: East, provinces: [c, d]}
armies:
  - {id: wa, faction: west, name: West Army, commander: aggressive_1}
  - {id: ea, faction: east, name: East Army}
divisions:
  - {faction: west, type: infantry, name: W1, at: b, army: wa}
";

/// 테스트마다 따로 쓰는 임시 디렉토리. 테스트는 나란히 돌므로 이름이 겹치지 않게 한다.
fn temp_dir() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("sandtable-data-test-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("maps")).unwrap();
    fs::create_dir_all(dir.join("scenarios")).unwrap();
    dir
}

fn repo_data() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data")
}

/// 레포의 규칙과 유닛에, 주어진 맵과 시나리오를 더해 읽는다.
fn load_with(map: &str, scenario: &str) -> Result<World, data::LoadError> {
    let dir = temp_dir();
    for file in ["rules.yaml", "units.yaml", "commanders.yaml"] {
        fs::copy(repo_data().join(file), dir.join(file)).unwrap();
    }
    fs::write(dir.join("maps/m.yaml"), map).unwrap();
    fs::write(dir.join("scenarios/s.yaml"), scenario).unwrap();
    let result = data::load(&dir, "s");
    fs::remove_dir_all(&dir).unwrap();
    result
}

/// 성향은 셋 가운데 하나다. 모르는 것을 균형으로 읽지 않는다.
#[test]
fn a_commander_of_an_unknown_stance_is_refused() {
    let dir = temp_dir();
    for file in ["rules.yaml", "units.yaml", "commanders.yaml"] {
        let mut text = fs::read_to_string(repo_data().join(file)).unwrap();
        if file == "commanders.yaml" {
            text = text.replacen("stance: balanced", "stance: reckless", 1);
        }
        fs::write(dir.join(file), text).unwrap();
    }
    fs::write(dir.join("maps/m.yaml"), BASE_MAP).unwrap();
    fs::write(dir.join("scenarios/s.yaml"), BASE_SCENARIO).unwrap();
    let refused = data::load(&dir, "s").unwrap_err().to_string();
    fs::remove_dir_all(&dir).unwrap();
    let why = r#"commander "balanced_1": stance "reckless""#;
    assert!(refused.contains(why), "{refused}");
}

/// 규칙 파일 하나를 고쳐 읽는다.
fn load_with_rules(file: &str, from: &str, to: &str) -> Result<World, data::LoadError> {
    let dir = temp_dir();
    for name in ["rules.yaml", "units.yaml"] {
        let mut text = fs::read_to_string(repo_data().join(name)).unwrap();
        if name == file {
            assert!(text.contains(from), "{from:?} is not in {name}");
            text = text.replacen(from, to, 1);
        }
        fs::write(dir.join(name), text).unwrap();
    }
    let result = data::load_rules(&dir);
    fs::remove_dir_all(&dir).unwrap();
    result
}

fn province(world: &World, key: &str) -> ProvinceId {
    let index = world.provinces.iter().position(|p| p.key == key).unwrap();
    ProvinceId::from_index(index)
}

/// 군은 적힌 순서대로 1부터 번호를 받고, 지휘관은 키의 사전순으로 1부터다.
#[test]
fn armies_and_commanders() {
    let w = load_with(BASE_MAP, BASE_SCENARIO).unwrap();
    let keys: Vec<&str> = w.commanders.iter().map(|c| c.key.as_str()).collect();
    let types = ["aggressive", "balanced", "careful"];
    let three = |kind| (1..=3).map(move |n| format!("{kind}_{n}"));
    assert_eq!(keys, types.into_iter().flat_map(three).collect::<Vec<_>>());
    // 같은 유형은 같은 것을 준다. 유형마다 셋이라 군단 아홉에 하나씩 앉힐 수 있다.
    let given = |c: &sim::Commander| (c.stance, c.attack_bonus, c.defense_bonus);
    let given: Vec<_> = w.commanders.iter().map(given).collect();
    let expected = [
        (sim::Stance::Aggressive, 60, 0),
        (sim::Stance::Balanced, 30, 25),
        (sim::Stance::Cautious, 0, 50),
    ];
    assert_eq!(given, expected.map(|of| [of; 3]).concat());
    let armies: Vec<(&str, u8, Option<u16>)> = w
        .armies
        .iter()
        .map(|a| {
            (
                a.key.as_str(),
                a.faction.get(),
                a.commander.map(|c| c.get()),
            )
        })
        .collect();
    // 진영은 키의 사전순이라 east가 1, west가 2다.
    assert_eq!(armies, [("wa", 2, Some(1)), ("ea", 1, None)]);
    assert_eq!(w.initial_divisions[0].army, Some(sim::ArmyId(1)));
    assert_eq!(w.rules.operations.max_queued, 3);
    assert_eq!(w.rules.operations.army_size, 20);
    assert_eq!(w.rules.operations.modes[2].min_org, 300);

    // 군이 없는 시나리오도 읽힌다.
    let plain = BASE_SCENARIO
        .replace(
            "  - {id: wa, faction: west, name: West Army, commander: aggressive_1}\n",
            "",
        )
        .replace("  - {id: ea, faction: east, name: East Army}\n", "")
        .replace("armies:\n", "")
        .replace(", army: wa", "");
    let w = load_with(BASE_MAP, &plain).unwrap();
    assert!(w.armies.is_empty() && w.initial_divisions[0].army.is_none());
}

#[test]
fn facilities_rivers_railways_and_owners() {
    let w = load_with(BASE_MAP, BASE_SCENARIO).unwrap();
    let [a, b, c, d, x] = ["a", "b", "c", "d", "x"].map(|k| province(&w, k));

    let levels = |p| (w.province(p).hub, w.province(p).factory);
    assert_eq!([a, b, d].map(levels), [(2, 3), (0, 0), (1, 1)]);
    assert_eq!((w.initial_stock, w.time_limit), (250, None));
    assert_eq!(w.surrender_below, None);
    let ends = "stock: 250\ntime_limit: 600\nsurrender_below: 200";
    let w = load_with(BASE_MAP, &BASE_SCENARIO.replace("stock: 250", ends)).unwrap();
    assert_eq!((w.time_limit, w.surrender_below), (Some(600), Some(200)));

    let edge = |p, q| w.edge(p, q).unwrap();
    assert_eq!(edge(b, c).river, Some(River::Large));
    assert_eq!(edge(c, b).river, Some(River::Large));
    assert_eq!(edge(a, b).river, None);
    assert_eq!(
        (edge(a, b).rail, edge(b, a).rail, edge(c, d).rail),
        (Some(1), Some(1), None)
    );
    assert_eq!(edge(c, x).distance, 30);
    assert!(
        w.provinces
            .iter()
            .all(|p| p.edges.is_sorted_by_key(|e| e.to))
    );

    // 진영 번호는 키의 사전순: east가 1, west가 2.
    let (east, west) = (FactionId::new(1).unwrap(), FactionId::new(2).unwrap());
    assert_eq!(w.factions[east.index()].key, "east");
    assert_eq!(w.factions[west.index()].key, "west");
    assert_eq!(w.initial_control[c.index()], Some(east));
    assert_eq!(w.initial_control[b.index()], Some(west));
    assert_eq!(w.initial_control[x.index()], None);
    assert_eq!(w.initial_divisions[0].location, b);
}

/// 경제의 상수를 읽는다. 생산품의 양은 코어의 단위(1,000분의 1)가 되고, 비율과 수는 그대로다.
#[test]
fn economy_tables_are_read_in_thousandths() {
    let economy = load_with(BASE_MAP, BASE_SCENARIO).unwrap().rules.economy;
    assert_eq!(economy.factory_output[..2], [2_000, 4_000]);
    assert_eq!(economy.hub_storage[0], 2_000_000);
    assert_eq!(economy.cell_storage, 500_000);
    assert_eq!(economy.rail_capacity[1], 120_000);
    assert_eq!(economy.road_capacity, 20_000);
    assert_eq!(economy.repair_cost, 1_000);
    assert_eq!(economy.demolish_ticks, 24);
    let limits = (economy.max_sends, economy.max_send, economy.max_route);
    assert_eq!(limits, (1000, 20_000_000, 128));
    let build = |b: &sim::BuildRules| (b.cost[0], b.pace);
    assert_eq!(build(&economy.factory_build), (2_800_000, 80_000));
    assert_eq!(build(&economy.hub_build), (2_000_000, 25_000));
    assert_eq!(build(&economy.rail_build), (300_000, 15_000));
}

#[test]
fn bad_maps_and_scenarios_are_refused() {
    // (이름, 바꿀 것, 바꿀 값, 오류에 들어 있어야 할 말, 시나리오를 바꾸는가)
    let cases = [
        // 표에 있는 레벨만 쓸 수 있다: 생산 시설은 10까지, 허브와 철도는 5까지다.
        (
            "factory above the highest level",
            "factory: 3}",
            "factory: 11}",
            "factory level 11 out of range [0, 10]",
            false,
        ),
        (
            "negative hub level",
            "hub: 2,",
            "hub: -1,",
            "hub level -1 out of range [0, 5]",
            false,
        ),
        ("old style hub", "hub: 2,", "hub: true,", "invalid", false),
        (
            "railway above the highest level",
            "  - [a, b, 1]",
            "  - [a, b, 6]",
            "railway 0: level 6 out of range [1, 5]",
            false,
        ),
        (
            "river where there is no border",
            "  - [b, c, large]",
            "  - [a, c, large]",
            "not adjacent",
            false,
        ),
        (
            "river of an unknown kind",
            "  - [b, c, large]",
            "  - [b, c, huge]",
            "huge",
            false,
        ),
        (
            "railway level",
            "  - [a, b, 1]",
            "  - [a, b, 0]",
            "level",
            false,
        ),
        (
            "river along a lake shore",
            "  - [b, c, large]",
            "  - [c, x, small]",
            "passable",
            false,
        ),
        // 수도와 승점은 없어졌다(이슈 #46).
        (
            "a capital",
            "{id: west, name: West, ",
            "{id: west, name: West, capital: a, ",
            "capital",
            true,
        ),
        (
            "victory points",
            "factory: 3}",
            "factory: 3, vp: 10}",
            "vp",
            false,
        ),
        (
            "a faction with nothing to fight with",
            "hub: 1, factory: 1}",
            "hub: 1}",
            r#"faction "east" starts with neither a division nor a factory"#,
            false,
        ),
        (
            "surrender at more than everything",
            "stock: 250",
            "stock: 250\nsurrender_below: 1001",
            "scenario: surrender_below = 1001 out of range",
            true,
        ),
        (
            "province given to two factions",
            "provinces: [c, d]}",
            "provinces: [c, d, a]}",
            "two factions",
            true,
        ),
        (
            "province listed twice",
            "provinces: [a, b]}",
            "provinces: [a, b, a]}",
            "listed twice",
            true,
        ),
        (
            "more stock than storage",
            "stock: 250",
            "stock: 1001",
            "scenario: stock = 1001 out of range",
            true,
        ),
        (
            "a match that ends before it starts",
            "stock: 250",
            "stock: 250\ntime_limit: 0",
            "scenario: time_limit = 0 out of range",
            true,
        ),
        (
            "a faction without land",
            "{id: west, name: West, provinces: [a, b]}",
            "{id: west, name: West, provinces: []}",
            r#"faction "west" controls no province at the start"#,
            true,
        ),
        (
            "a lake in a faction's hands",
            "provinces: [a, b]}",
            "provinces: [a, b, x]}",
            r#"faction "west": province "x" must be passable"#,
            true,
        ),
        // 아래는 옛 Go 테스트에 없던 경우다.
        (
            "unknown army",
            "at: b, army: wa}",
            "at: b, army: zz}",
            r#"division "W1": unknown army "zz""#,
            true,
        ),
        (
            "army of another faction",
            "at: b, army: wa}",
            "at: b, army: ea}",
            r#"division "W1": army "ea" belongs to another faction"#,
            true,
        ),
        (
            "unknown commander",
            "commander: aggressive_1}",
            "commander: nobody}",
            r#"army "wa": unknown commander "nobody""#,
            true,
        ),
        (
            "army of an unknown faction",
            "{id: ea, faction: east,",
            "{id: ea, faction: north,",
            r#"army "ea": unknown faction "north""#,
            true,
        ),
        (
            "duplicate army",
            "{id: ea, faction: east,",
            "{id: wa, faction: east,",
            r#"army: duplicate id "wa""#,
            true,
        ),
        (
            "one commander for two armies",
            "  - {id: wa, faction: west, name: West Army, commander: aggressive_1}",
            "  - {id: wa, faction: west, name: West Army, commander: aggressive_1}\n  - {id: wb, faction: west, name: B, commander: aggressive_1}",
            r#"army "wb": its commander already leads another army of the faction"#,
            true,
        ),
        (
            "a faction of two lines",
            "{id: west,",
            r#"{id: "west\nother","#,
            r#"faction: id "west\nother" has a line break or another control character"#,
            true,
        ),
        (
            "duplicate province",
            "  - {id: b, name: B,",
            "  - {id: a, name: B,",
            r#"province: duplicate id "a""#,
            false,
        ),
        (
            "unknown field",
            "{id: a, name: A,",
            "{id: a, nmae: A,",
            "unknown field",
            false,
        ),
        (
            "duplicate key",
            "{id: a, name: A,",
            "{id: a, id: a2, name: A,",
            "duplicate",
            false,
        ),
        (
            "decimal distance",
            "  - [a, b, 40]",
            "  - [a, b, 40.5]",
            "edges",
            false,
        ),
        (
            "decimal coordinate",
            "pos: [40, 0]",
            "pos: [40.0, 0]",
            "m.yaml",
            false,
        ),
        (
            "one coordinate",
            "pos: [40, 0]",
            "pos: [40]",
            "m.yaml",
            false,
        ),
        (
            "self edge",
            "  - [a, b, 40]",
            "  - [a, a, 40]",
            "self edge",
            false,
        ),
        (
            "duplicate edge",
            "  - [c, d, 40]",
            "  - [b, a, 40]",
            "duplicate edge",
            false,
        ),
        (
            "zero distance",
            "  - [a, b, 40]",
            "  - [a, b, 0]",
            "distance = 0 out of range",
            false,
        ),
        (
            "edge to nowhere",
            "  - [a, b, 40]",
            "  - [a, q, 40]",
            "unknown province",
            false,
        ),
        (
            "hub in a lake",
            "pos: [60, 40]}",
            "pos: [60, 40], hub: 1}",
            "a hub or a factory must be passable",
            false,
        ),
        (
            "unknown terrain",
            "terrain: forest",
            "terrain: jungle",
            "unknown terrain",
            false,
        ),
        (
            "one faction",
            "  - {id: east, name: East, provinces: [c, d]}\n",
            "",
            "between 2 and 200 factions",
            true,
        ),
        (
            "division of an unknown type",
            "type: infantry",
            "type: cavalry",
            "unknown faction, type or province",
            true,
        ),
        (
            "division on enemy ground",
            "at: b,",
            "at: c,",
            "its faction controls",
            true,
        ),
        // 강과 철도가 없는 프로빈스를 가리키면 항목 전체를 보인다(옛 Go 로더와 같은 문구).
        (
            "river to nowhere",
            "  - [b, c, large]",
            "  - [b, q, large]",
            "river 0: unknown province in [b q large]",
            false,
        ),
        (
            "railway to nowhere",
            "  - [a, b, 1]",
            "  - [a, q, 1]",
            "railway 0: unknown province in [a q 1]",
            false,
        ),
    ];
    for (name, from, to, want, in_scenario) in cases {
        let (mut map, mut scenario) = (BASE_MAP.to_string(), BASE_SCENARIO.to_string());
        let target = if in_scenario { &mut scenario } else { &mut map };
        assert!(
            target.contains(from),
            "{name}: the replacement does not apply"
        );
        *target = target.replacen(from, to, 1);
        match load_with(&map, &scenario) {
            Ok(_) => panic!("{name}: loaded, want an error containing {want:?}"),
            Err(e) => assert!(
                e.to_string().contains(want),
                "{name}: got {e}, want {want:?}"
            ),
        }
    }
}

#[test]
fn queued_task_limit_may_be_zero() {
    for (setting, expected) in [("max_queued: 0", 0), ("max_queued: 16", 16)] {
        let world = load_with_rules("rules.yaml", "max_queued: 3", setting).unwrap();
        assert_eq!(world.rules.operations.max_queued, expected);
    }
}

/// `value` 안의 모든 키의 자리(`terrain/0/move_cost`).
fn keys_in(value: &Value, at: &str, out: &mut Vec<String>) {
    let mut visit = |key: &str, inner: &Value, is_key: bool| {
        let here = format!("{at}/{key}");
        if is_key {
            out.push(here.clone());
        }
        keys_in(inner, &here, out);
    };
    match value {
        Value::Object(fields) => fields.iter().for_each(|(key, v)| visit(key, v, true)),
        Value::Array(items) => {
            let items = items.iter().enumerate();
            items.for_each(|(i, v)| visit(&i.to_string(), v, false));
        }
        _ => {}
    }
}

/// 저장소의 네 파일과 맵·시나리오에서 키를 하나씩 빼며 읽어, 그래도 읽히는 자리를 모은다. 거부한 것은 모두 그
/// 키의 이름을 대야 한다.
fn keys_that_may_be_missing(files: &[(&str, Value)]) -> Vec<String> {
    let dir = temp_dir();
    // 한 줄짜리 JSON은 YAML이기도 하다.
    let write = |file: &str, value: &Value| fs::write(dir.join(file), value.to_string()).unwrap();
    for (file, value) in files {
        write(file, value);
    }
    data::load(&dir, "s").expect("빼기 전에는 읽힌다");
    let mut optional = Vec::new();
    for (file, whole) in files {
        let mut keys = Vec::new();
        keys_in(whole, "", &mut keys);
        for at in keys {
            let (parent, key) = at.rsplit_once('/').unwrap();
            let mut without = whole.clone();
            let holder = without.pointer_mut(parent).unwrap();
            holder.as_object_mut().unwrap().remove(key).unwrap();
            write(file, &without);
            match data::load(&dir, "s") {
                Ok(_) => optional.push(format!("{file}{at}")),
                Err(e) => {
                    let names = [
                        format!("missing field `{key}`"),
                        // 지형의 수치와, 그것을 적지 않아도 되게 하는 표시.
                        format!("missing {key} "),
                        format!("{key}: false"),
                        format!("{key}: true"),
                    ];
                    let said = e.to_string();
                    assert!(names.iter().any(|n| said.contains(n)), "{file}{at}: {said}");
                }
            }
        }
        write(file, whole);
    }
    fs::remove_dir_all(&dir).unwrap();
    optional
}

fn parsed(text: &str) -> Value {
    serde_saphyr::from_str(text).unwrap()
}

fn repo_file(name: &str) -> Value {
    parsed(&fs::read_to_string(repo_data().join(name)).unwrap())
}

/// 규칙의 값은 0이 맞는 값인 것까지 하나라도 빠지면 거부한다. 빠진 것을 0으로 읽으면 `data/`와 버전이 어긋난 서버가
/// 다른 규칙으로 돈다(이슈 #253). 빼도 되는 것은 여기 적은 것이 전부다.
#[test]
fn a_missing_value_is_refused_by_its_name() {
    // 동쪽도 사단을 하나 두어, 공장이 없어도 이미 진 진영이 아니게 한다. 사단은 군에 들지 않아, 군을 빼도
    // 없는 군을 가리키지 않는다.
    let east = "  - {faction: east, type: infantry, name: E1, at: c}\n";
    let scenario = format!("{BASE_SCENARIO}{east}").replace(", army: wa", "");
    let files = [
        ("rules.yaml", repo_file("rules.yaml")),
        ("units.yaml", repo_file("units.yaml")),
        ("commanders.yaml", repo_file("commanders.yaml")),
        ("maps/m.yaml", parsed(BASE_MAP)),
        ("scenarios/s.yaml", parsed(&scenario)),
    ];
    // 군함이라는 표시가 없으면 땅의 사단이다.
    let units = files[1].1.as_array().unwrap();
    let warship = units.iter().position(|u| u["id"] == "warship").unwrap();
    let mut expected = vec![
        format!("units.yaml/{warship}/naval"),
        // 시설이 없는 칸, 강과 철도가 없는 지도.
        "maps/m.yaml/provinces/0/factory".into(),
        "maps/m.yaml/provinces/0/hub".into(),
        "maps/m.yaml/provinces/3/factory".into(),
        "maps/m.yaml/provinces/3/hub".into(),
        "maps/m.yaml/railways".into(),
        "maps/m.yaml/rivers".into(),
        // 지휘관이 없는 군, 군이 없는 판, 빈 허브로 시작하는 판.
        "scenarios/s.yaml/armies".into(),
        "scenarios/s.yaml/armies/0/commander".into(),
        "scenarios/s.yaml/stock".into(),
    ];
    expected.sort();
    let mut optional = keys_that_may_be_missing(&files);
    optional.sort();
    assert_eq!(optional, expected);
}

#[test]
fn bad_rules_are_refused() {
    let cases = [
        (
            "rules.yaml",
            "roll_max: 1200",
            "roll_max: 100",
            "combat.roll_max = 100 out of range",
        ),
        // 허브가 없는 칸이 허브보다, 철도가 없는 길이 철도보다 낫지 않다.
        (
            "rules.yaml",
            "cell_storage:   500 ",
            "cell_storage:   2001 ",
            "economy.cell_storage = 2001 out of range [0, 2000]",
        ),
        (
            "rules.yaml",
            "road_capacity:  20 ",
            "road_capacity:  61 ",
            "economy.road_capacity = 61 out of range [0, 60]",
        ),
        (
            "rules.yaml",
            "demolish_ticks: 24 ",
            "demolish_ticks: 0 ",
            "economy.demolish_ticks = 0 out of range",
        ),
        (
            "rules.yaml",
            "max_sends: 1000",
            "max_sends: 0",
            "economy.max_sends = 0 out of range",
        ),
        (
            "rules.yaml",
            "max_send: 20000 ",
            "max_send: 0 ",
            "economy.max_send = 0 out of range",
        ),
        (
            "rules.yaml",
            "max_route: 128 ",
            "max_route: 1 ",
            "economy.max_route = 1 out of range [2, 10000]",
        ),
        // 레벨이 오르면 줄지 않고, 정해 둔 크기를 넘지 않는다.
        (
            "rules.yaml",
            "factory_output: [2, 4,",
            "factory_output: [3, 2,",
            "economy.factory_output[1] = 2 out of range [3, 1000000]",
        ),
        (
            "rules.yaml",
            "rail_capacity:  [60, 120, 180, 240, 300]",
            "rail_capacity:  [60, 120, 180, 240, 1000001]",
            "economy.rail_capacity[4] = 1000001 out of range",
        ),
        (
            "units.yaml",
            "max_strength: 10000",
            "max_strength: 1000000000",
            "max_strength times",
        ),
        (
            "rules.yaml",
            "repair_cost: 1000",
            "repair_cost: 0",
            "economy.repair_cost = 0 out of range",
        ),
        (
            "rules.yaml",
            "hub_cost:  [2000, ",
            "hub_cost:  [2000, 2000, ",
            "economy.hub_cost needs a level, and no more",
        ),
        (
            "rules.yaml",
            "rail_cost: [300, ",
            "rail_cost: [0, ",
            "economy.rail_cost[0] = 0 out of range",
        ),
        (
            "rules.yaml",
            "factory_pace: 80",
            "factory_pace: 0",
            "economy.factory_pace = 0 out of range",
        ),
        (
            "units.yaml",
            "raise_cost: 13000",
            "raise_cost: 0",
            r#"unit type "infantry": raise_cost = 0 out of range"#,
        ),
        (
            "rules.yaml",
            "roll_min: 800",
            "roll_min: 800.5",
            "rules.yaml",
        ),
        (
            "units.yaml",
            "speed: 4",
            "speed: 0",
            r#"unit type "infantry": speed = 0 out of range"#,
        ),
        ("units.yaml", "width: 20", "widht: 20", "unknown field"),
        (
            "rules.yaml",
            "max_queued: 3",
            "max_queued: -1",
            "operations.max_queued = -1 out of range",
        ),
        (
            "rules.yaml",
            "max_queued: 3",
            "max_queued: 17",
            "operations.max_queued = 17 out of range",
        ),
        (
            "rules.yaml",
            "army_size: 20",
            "army_size: 0",
            "operations.army_size = 0 out of range",
        ),
        (
            "rules.yaml",
            "careful:    {min_org: 900,",
            "careful:    {min_org: 1900,",
            "operations.modes.careful.min_org = 1900 out of range",
        ),
    ];
    for (file, from, to, want) in cases {
        match load_with_rules(file, from, to) {
            Ok(_) => panic!("{to}: loaded, want an error containing {want:?}"),
            Err(e) => assert!(e.to_string().contains(want), "{to}: got {e}, want {want:?}"),
        }
    }
    // 고치지 않은 규칙은 읽힌다.
    let w = load_with_rules("rules.yaml", "roll_max: 1200", "roll_max: 1200").unwrap();
    assert!(w.provinces.is_empty() && !w.terrains.is_empty() && !w.unit_types.is_empty());
}

#[test]
fn file_order_does_not_change_the_world() {
    // 프로빈스, 간선, 진영의 순서를 뒤집어도 같은 세계(같은 데이터 해시)다.
    let mut lines: Vec<&str> = BASE_MAP.lines().collect();
    lines[2..7].reverse();
    lines[8..12].reverse();
    let reordered_map = lines.join("\n");
    let mut lines: Vec<&str> = BASE_SCENARIO.lines().collect();
    lines.swap(4, 5);
    let reordered_scenario = lines.join("\n");
    let a = load_with(BASE_MAP, BASE_SCENARIO).unwrap();
    let b = load_with(&reordered_map, &reordered_scenario).unwrap();
    assert_eq!(a, b);
    assert_eq!(a.data_hash(), b.data_hash());
}

/// 큰 맵도 읽힌다. YAML 크레이트의 기본 한도(노드 25만 개, 이벤트 100만 개)에 걸리면
/// 로더의 한도(`MAX_PROVINCES`)보다 한참 작은 맵에서 멈춘다. 프로빈스 3만 개를 한 줄로
/// 이은 맵은 노드가 50만 개쯤이다.
#[test]
fn a_large_map_loads() {
    const N: usize = 30_000;
    let mut map = String::from("provinces:\n");
    for i in 0..N {
        let factory = if i < 2 { ", factory: 1" } else { "" };
        map.push_str(&format!(
            "  - {{id: p{i:05}, name: P, terrain: plains, pos: [{i}, 0]{factory}}}\n"
        ));
    }
    map.push_str("edges:\n");
    for i in 1..N {
        map.push_str(&format!("  - [p{:05}, p{i:05}, 40]\n", i - 1));
    }
    let scenario = "
map: m
factions:
  - {id: west, name: West, provinces: [p00000]}
  - {id: east, name: East, provinces: [p00001]}
divisions: []
";
    let w = load_with(&map, scenario).unwrap();
    assert_eq!(w.provinces.len(), N);
}

/// 좌표가 없는 프로빈스는 옛 Go 로더처럼 거부한다. 빠진 좌표를 (0, 0)으로 채우지 않는다.
#[test]
fn a_province_needs_a_position() {
    let map = BASE_MAP.replacen(", pos: [40, 0]", "", 1);
    let e = load_with(&map, BASE_SCENARIO).err().unwrap();
    assert!(
        e.to_string().contains("m.yaml") && e.to_string().contains("missing field `pos`"),
        "{e}"
    );
}

/// 빈 문자열로 적은 "없음"(`commander: ""`, `army: ""`)은 적지 않은 것과 같다. 옛 Go 로더와 같다.
#[test]
fn empty_string_means_none() {
    let scenario = BASE_SCENARIO
        .replacen("commander: aggressive_1", "commander: \"\"", 1)
        .replacen("army: wa", "army: \"\"", 1);
    let w = load_with(BASE_MAP, &scenario).unwrap();
    assert_eq!(w.initial_divisions[0].army, None);
    assert_eq!(w.armies[0].commander, None);
}

#[test]
fn missing_files_name_the_path() {
    let e = data::load(Path::new("/nonexistent/sandtable"), "s")
        .err()
        .unwrap();
    assert!(e.to_string().contains("rules.yaml"), "{e}");
}

/// 방침은 나라의 번호(키의 사전순)대로 나오고, 적지 않으면 치는 나라다. 세계에는 들어가지 않으므로
/// 데이터의 해시가 그대로다.
#[test]
fn policies_are_beside_the_world() {
    let dir = temp_dir();
    for file in ["rules.yaml", "units.yaml", "commanders.yaml"] {
        fs::copy(repo_data().join(file), dir.join(file)).unwrap();
    }
    fs::write(dir.join("maps/m.yaml"), BASE_MAP).unwrap();
    let load = |east: &str| {
        let written = BASE_SCENARIO.replace("name: East,", &format!("name: East, {east}"));
        fs::write(dir.join("scenarios/s.yaml"), written).unwrap();
        data::load_with_policies(&dir, "s")
    };
    let (plain, policies) = load("").unwrap();
    assert_eq!(policies, [Policy::Attack, Policy::Attack]);
    let (world, policies) = load("policy: defend,").unwrap();
    assert_eq!(policies, [Policy::Defend, Policy::Attack]);
    assert_eq!(world, plain);
    assert_eq!(world.data_hash(), plain.data_hash());
    let (world, policies) = load("policy: free,").unwrap();
    assert_eq!(policies, [Policy::Free, Policy::Attack]);
    assert_eq!(world.data_hash(), plain.data_hash());
    let refused = load("policy: hide,").unwrap_err().to_string();
    assert!(refused.contains("hide"), "{refused}");
    fs::remove_dir_all(&dir).unwrap();
}

/// 땅 a·b·c, 바다 s·t, 호수 k가 격자로 놓인 작은 지도. 바닷길은 파일에 없다.
///
/// ```text
/// a s t
/// b k c
/// ```
const SEA_MAP: &str = "
geometry:
  spacing: 40
  vertices: [[0, 0], [40960, 0], [81920, 0], [122880, 0],
             [0, 40960], [40960, 40960], [81920, 40960], [122880, 40960],
             [0, 81920], [40960, 81920], [81920, 81920], [122880, 81920]]
provinces:
  - {id: a, name: A, terrain: plains, pos: [20, 20], polygon: [0, 1, 5, 4], hub: 1, factory: 1, coast: true}
  - {id: b, name: B, terrain: plains, pos: [20, 60], polygon: [4, 5, 9, 8], coast: true}
  - {id: c, name: C, terrain: forest, pos: [110, 60], polygon: [6, 7, 11, 10], factory: 1, coast: true}
  - {id: k, name: K, terrain: lake, pos: [60, 60], polygon: [5, 6, 10, 9]}
  - {id: s, name: S, terrain: sea, pos: [60, 20], polygon: [1, 2, 6, 5]}
  - {id: t, name: T, terrain: sea, pos: [100, 20], polygon: [2, 3, 7, 6]}
edges:
  - [a, b, 40]
";

const SEA_SCENARIO: &str = "
map: m
factions:
  - {id: west, name: West, provinces: [a, b]}
  - {id: east, name: East, provinces: [c]}
";

/// 바다끼리, 바다와 땅은 바닷길이고, 호수는 아니다. 땅끼리는 간선이다.
#[test]
fn lanes_join_the_sea_with_the_sea_and_the_land_but_not_with_lakes() {
    let world = load_with(SEA_MAP, &format!("{SEA_SCENARIO}divisions: []\n")).unwrap();
    let lanes = |key: &str| -> Vec<(String, i64)> {
        let lanes = world.province(province(&world, key)).lanes.iter();
        lanes
            .map(|lane| (world.province(lane.to).key.clone(), lane.distance))
            .collect()
    };
    let to = |key: &str, distance| (key.to_string(), distance);
    assert_eq!(lanes("a"), [to("s", 40)]);
    assert_eq!(lanes("b"), []);
    // t에서 (110, 60)까지는 √1700 = 41.2.
    assert_eq!(lanes("c"), [to("t", 41)]);
    assert_eq!(lanes("k"), []);
    assert_eq!(lanes("s"), [to("a", 40), to("t", 40)]);
    assert_eq!(lanes("t"), [to("c", 41), to("s", 40)]);
    // 바다는 걸어서 못 가고, 육지의 이웃에도 없다.
    let [a, c, s] = ["a", "c", "s"].map(|key| province(&world, key));
    assert!(world.is_sea(s) && !world.passable(s));
    assert_eq!(world.edge(a, s), None);
    assert!(world.is_harbor(a) && world.is_harbor(c));
    assert!(!world.is_harbor(province(&world, "b")) && !world.is_harbor(s));
    // 내리는 비용에는 숲이 든다.
    let lane = *world.lane(province(&world, "t"), c).unwrap();
    assert_eq!(world.lane_cost(&lane), 41 * 1500);
}

/// 바다를 걸어 들어갈 수 있다고 적거나, 바다의 상수를 빠뜨리면 거부한다.
#[test]
fn bad_naval_rules_are_refused() {
    for (from, to, want) in [
        ("sea: true", "sea: true, passable: true", "on foot"),
        ("move_cost: 1000, sea: true", "sea: true", "move_cost"),
        (
            "transport_speed: 8",
            "transport_speed: 0",
            "transport_speed",
        ),
        ("rout_loss: 500", "rout_loss: 1001", "rout_loss"),
        (
            "lane_capacity: 240",
            "lane_capacity: 100001",
            "lane_capacity",
        ),
        ("lane_capacity: 240", "lane_capacity: 0", "lane_capacity"),
    ] {
        let error = load_with_rules("rules.yaml", from, to).unwrap_err();
        assert!(error.to_string().contains(want), "{to}: {error}");
    }
}

/// 군함은 제 항구의 앞바다에서만 시작하고, 군단에 들지 않고, 사단으로 치지 않는다.
#[test]
fn warships_start_off_their_own_ports() {
    let with = |factions: &str, units: &str| {
        let scenario = format!("{SEA_SCENARIO}{factions}divisions:\n{units}");
        load_with(SEA_MAP, &scenario)
    };
    let ship = "  - {faction: west, type: warship, name: W1, at: s}\n";
    let world = with("", ship).unwrap();
    assert_eq!(world.initial_divisions[0].location, province(&world, "s"));

    let corps = "armies:\n  - {id: wa, faction: west, name: West Army}\n";
    let beside = "on an open sea beside a port of its faction";
    for (factions, unit, want) in [
        ("", ship.replace("at: s", "at: a"), beside),
        // t에 닿은 땅은 동쪽의 c뿐이고, 거기에는 허브가 없다.
        ("", ship.replace("at: s", "at: t"), beside),
        ("", ship.replace("west", "east"), beside),
        (
            "",
            ship.replace("west", "east").replace("at: s", "at: t"),
            beside,
        ),
        (
            corps,
            ship.replace("at: s", "at: s, army: wa"),
            "cannot belong to an army",
        ),
        (
            "",
            ship.replace("warship", "infantry"),
            "impassable province",
        ),
    ] {
        let error = with(factions, &unit).unwrap_err().to_string();
        assert!(error.contains(want), "{unit}: {error}");
    }

    // 항구 b는 막힌 바다 k와, w로 이어지는 바다 u에 함께 닿는다. k에서는 시작하지 못한다.
    let bay = SEA_MAP
        .replace("terrain: sea", "terrain: plains")
        .replace("terrain: lake", "terrain: sea")
        .replace(
            "coast: true}\n  - {id: c",
            "coast: true, hub: 1}\n  - {id: c",
        )
        .replace(
            "[122880, 81920]]",
            "[122880, 81920], [0, 122880], [40960, 122880], [122880, 122880], [0, 163840], [122880, 163840]]",
        )
        .replace(
            "edges:",
            "  - {id: u, name: U, terrain: sea, pos: [20, 100], polygon: [8, 9, 13, 12]}
  - {id: w, name: W, terrain: sea, pos: [60, 140], polygon: [12, 13, 14, 16, 15]}
  - {id: x, name: X, terrain: lake, pos: [80, 100], polygon: [9, 10, 11, 14, 13]}
edges:
  - [a, s, 40]
  - [s, t, 40]
  - [t, c, 41]",
        );
    for (sea, refused) in [("k", true), ("u", false)] {
        let ship = ship.replace("at: s", &format!("at: {sea}"));
        let loaded = load_with(&bay, &format!("{SEA_SCENARIO}divisions:\n{ship}"));
        let error = loaded.err().map_or(String::new(), |e| e.to_string());
        assert_eq!(error.contains(beside), refused, "{sea}: {error}");
        assert_eq!(error.is_empty(), !refused, "{sea}: {error}");
    }

    // 군함만 있고 생산 시설이 없으면 이미 진 나라다.
    let map = SEA_MAP.replace("hub: 1, factory: 1", "hub: 1");
    let error = load_with(&map, &format!("{SEA_SCENARIO}divisions:\n{ship}")).unwrap_err();
    let want = r#"faction "west" starts with neither a division nor a factory"#;
    assert!(error.to_string().contains(want), "{error}");
}

/// 이웃 칸의 적을 보고 정해지는 것(나서지 못하는 까닭, 새 군함이 나오는 바다)이 제 뷰에 실린다. 이웃이 보이지 않는
/// 판에서는 그것이 안개 너머를 알려 준다.
#[test]
fn a_match_where_the_next_province_is_not_seen_is_refused() {
    let load = |range: &str| load_with_rules("rules.yaml", "range: 1", range);
    assert_eq!(load("range: 1").unwrap().rules.vision_range, 1);
    let refused = load("range: 0").unwrap_err().to_string();
    assert!(refused.contains("vision.range"), "{refused}");
}
