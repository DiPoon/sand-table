//! 로더가 받아야 할 것과 거부해야 할 것. 작은 맵과 시나리오를 임시 디렉토리에 쓰고,
//! 한 군데씩 고쳐 가며 읽어 본다. 오류 문구는 옛 Go 로더와 같다.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use sim::{FactionId, ProvinceId, River, World};

/// 줄로 놓인 프로빈스 a-b-c-d와 호수 x.
const BASE_MAP: &str = "
provinces:
  - {id: a, name: A, terrain: plains, pos: [0, 0], state: s1, vp: 10, hub: true}
  - {id: b, name: B, terrain: plains, pos: [40, 0], state: s1}
  - {id: c, name: C, terrain: forest, pos: [80, 0], state: s2, vp: 2}
  - {id: d, name: D, terrain: plains, pos: [120, 0], state: s2}
  - {id: x, name: X, terrain: lake, pos: [60, 40]}
edges:
  - [a, b, 40]
  - [b, c, 40]
  - [c, d, 40]
  - [c, x, 30]
states:
  - {id: s1, name: One, capital: a, manpower: 1000, factories: 2, infrastructure: 3}
  - {id: s2, name: Two, capital: d, manpower: 500, factories: 0, infrastructure: 1}
rivers:
  - [b, c, large]
railways:
  - [a, b, 1]
";

const BASE_SCENARIO: &str = "
map: m
factions:
  - {id: west, name: West, capital: a, states: [s1]}
  - {id: east, name: East, capital: d, states: [s2]}
armies:
  - {id: wa, faction: west, name: West Army, commander: bold}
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
    assert_eq!(keys, ["bold", "planner", "steady"]);
    assert_eq!(w.commanders[0].attack_bonus, 60);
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
    assert_eq!(w.rules.operations.army_size, 20);
    assert_eq!(w.rules.operations.modes[2].min_org, 400);

    // 군이 없는 시나리오도 읽힌다.
    let plain = BASE_SCENARIO
        .replace(
            "  - {id: wa, faction: west, name: West Army, commander: bold}\n",
            "",
        )
        .replace("  - {id: ea, faction: east, name: East Army}\n", "")
        .replace("armies:\n", "")
        .replace(", army: wa", "");
    let w = load_with(BASE_MAP, &plain).unwrap();
    assert!(w.armies.is_empty() && w.initial_divisions[0].army.is_none());
}

#[test]
fn states_rivers_railways_and_capitals() {
    let w = load_with(BASE_MAP, BASE_SCENARIO).unwrap();
    let [a, b, c, d, x] = ["a", "b", "c", "d", "x"].map(|k| province(&w, k));

    assert_eq!(w.regions.len(), 2);
    assert_eq!(w.regions[0].key, "s1");
    assert_eq!(w.regions[0].capital, a);
    assert_eq!(w.regions[0].factories, 2);
    assert_eq!(w.regions[0].provinces, [a, b]);
    assert_eq!(w.province(c).region.map(|r| r.get()), Some(2));
    assert_eq!(w.province(x).region, None);
    assert_eq!(w.province(a).victory_points, 10);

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
    assert_eq!(w.factions[east.index()].capital, Some(d));
    assert_eq!(w.factions[west.index()].capital, Some(a));
    assert_eq!(w.initial_control[c.index()], Some(east));
    assert_eq!(w.initial_control[b.index()], Some(west));
    assert_eq!(w.initial_control[x.index()], None);
    assert_eq!(w.initial_divisions[0].location, b);
}

/// 장비 종류는 키의 사전순으로 번호를 받는다. 종류의 정원과 진영의 비축은 그 번호 순의
/// 목록이고, 적지 않은 종류는 0이다(m2-plan.md §5).
#[test]
fn equipment_and_reserves() {
    let scenario = BASE_SCENARIO.replace(
        "{id: west, name: West, capital: a, states: [s1]}",
        "{id: west, name: West, capital: a, states: [s1], manpower: 500, stockpile: {tanks: 7, small_arms: 9}}",
    );
    let w = load_with(BASE_MAP, &scenario).unwrap();
    let keys: Vec<&str> = w.equipment.iter().map(|e| e.key.as_str()).collect();
    assert_eq!(keys, ["artillery", "small_arms", "tanks"]);
    let weights: Vec<i64> = w.equipment.iter().map(|e| e.weight).collect();
    assert_eq!(weights, [10, 1, 25]);
    assert_eq!(w.rules.equipment_loss, 750);
    assert_eq!((w.rules.manpower_rate, w.rules.equipment_rate), (100, 50));

    let unit = |key: &str| w.unit_types.iter().find(|u| u.key == key).unwrap();
    assert_eq!(unit("infantry").manpower, 12_000);
    assert_eq!(unit("infantry").equipment, [36, 1200, 0]);
    assert_eq!(unit("armor").equipment, [24, 500, 200]);

    // 진영 번호는 키의 사전순: east가 1, west가 2. east는 풀과 비축을 적지 않았다.
    let (east, west) = (&w.factions[0], &w.factions[1]);
    assert_eq!(
        (east.manpower, east.stockpile.as_slice()),
        (0, &[0, 0, 0][..])
    );
    assert_eq!(
        (west.manpower, west.stockpile.as_slice()),
        (500, &[0, 9, 7][..])
    );
}

#[test]
fn bad_maps_and_scenarios_are_refused() {
    // (이름, 바꿀 것, 바꿀 값, 오류에 들어 있어야 할 말, 시나리오를 바꾸는가)
    let cases = [
        // s1이 a, b, d가 된다. d는 c에만 닿는다.
        (
            "state in two pieces",
            "{id: d, name: D, terrain: plains, pos: [120, 0], state: s2}",
            "{id: d, name: D, terrain: plains, pos: [120, 0], state: s1}",
            "not connected",
            false,
        ),
        (
            "unknown state",
            "state: s2, vp: 2}",
            "state: s9, vp: 2}",
            "unknown state",
            false,
        ),
        (
            "water in a state",
            "{id: x, name: X, terrain: lake, pos: [60, 40]}",
            "{id: x, name: X, terrain: lake, pos: [60, 40], state: s1}",
            "impassable",
            false,
        ),
        (
            "capital outside its state",
            "capital: d, manpower: 500",
            "capital: a, manpower: 500",
            "another state",
            false,
        ),
        (
            "state capital in a lake",
            "capital: d, manpower: 500",
            "capital: x, manpower: 500",
            r#"capital "x" belongs to no state"#,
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
        (
            "capital the faction does not hold",
            "{id: west, name: West, capital: a",
            "{id: west, name: West, capital: c",
            "capital",
            true,
        ),
        (
            "state given to two factions",
            "states: [s2]}",
            "states: [s2, s1]}",
            "two factions",
            true,
        ),
        (
            "state listed twice",
            "states: [s1]}",
            "states: [s1, s1]}",
            "listed twice",
            true,
        ),
        (
            "province listed with its state",
            "{id: west, name: West, capital: a, states: [s1]}",
            "{id: west, name: West, capital: a, provinces: [a], states: [s1]}",
            "listed twice",
            true,
        ),
        (
            "capital in a lake",
            "{id: west, name: West, capital: a, states: [s1]}",
            "{id: west, name: West, capital: x, provinces: [x], states: [s1]}",
            "passable",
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
            "commander: bold}",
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
            "  - {id: wa, faction: west, name: West Army, commander: bold}",
            "  - {id: wa, faction: west, name: West Army, commander: bold}\n  - {id: wb, faction: west, name: B, commander: bold}",
            r#"army "wb": its commander already leads another army of the faction"#,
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
            "pos: [60, 40], hub: true}",
            "a hub must be passable",
            false,
        ),
        (
            "negative victory points",
            "vp: 2}",
            "vp: -2}",
            "vp = -2 out of range",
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
            "  - {id: east, name: East, capital: d, states: [s2]}\n",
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
            "negative manpower pool",
            "{id: west, name: West, capital: a, states: [s1]}",
            "{id: west, name: West, capital: a, states: [s1], manpower: -1}",
            r#"faction "west": manpower = -1 out of range"#,
            true,
        ),
        (
            "unknown equipment in a stockpile",
            "{id: west, name: West, capital: a, states: [s1]}",
            "{id: west, name: West, capital: a, states: [s1], stockpile: {rifles: 1}}",
            r#"faction "west": unknown equipment "rifles""#,
            true,
        ),
        (
            "stockpile out of range",
            "{id: west, name: West, capital: a, states: [s1]}",
            "{id: west, name: West, capital: a, states: [s1], stockpile: {tanks: 1000000001}}",
            r#"faction "west": stockpile.tanks = 1000000001 out of range"#,
            true,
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
fn bad_rules_are_refused() {
    let cases = [
        (
            "rules.yaml",
            "roll_max: 1200",
            "roll_max: 100",
            "combat.roll_max = 100 out of range",
        ),
        (
            "rules.yaml",
            "max_range: 240",
            "max_range: 80",
            "supply.max_range",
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
            "army_size: 20",
            "army_size: 0",
            "operations.army_size = 0 out of range",
        ),
        (
            "rules.yaml",
            "order_delay: 4",
            "order_delay: -1",
            "operations.order_delay = -1 out of range",
        ),
        (
            "rules.yaml",
            "careful:    {min_org: 800,",
            "careful:    {min_org: 1800,",
            "operations.modes.careful.min_org = 1800 out of range",
        ),
        // 범위 검사의 하한을 계산하다 넘치지 않는다(멈추지 않고 오류로 알린다).
        (
            "rules.yaml",
            "full_range: 80",
            "full_range: 9223372036854775807",
            "supply.full_range",
        ),
        // 인력과 장비(m2-plan.md §5.2).
        (
            "rules.yaml",
            "equipment_loss: 750",
            "equipment_loss: 1001",
            "combat.equipment_loss = 1001 out of range",
        ),
        (
            "rules.yaml",
            "manpower_rate: 100",
            "manpower_rate: -1",
            "reinforce.manpower_rate = -1 out of range",
        ),
        (
            "rules.yaml",
            "equipment_rate: 50",
            "equipment_rate: 1001",
            "reinforce.equipment_rate = 1001 out of range",
        ),
        (
            "rules.yaml",
            "name: Artillery,  weight: 10}",
            "name: Artillery,  weight: 0}",
            r#"equipment "artillery": weight = 0 out of range"#,
        ),
        (
            "rules.yaml",
            "name: Tanks,      weight: 25}",
            "name: Tanks,      weight: 25}\n  - {id: tanks, name: Again, weight: 1}",
            r#"equipment: duplicate id "tanks""#,
        ),
        (
            "rules.yaml",
            "name: Tanks,      weight: 25}",
            "name: Tanks,      weight: 25}\n  - {id: e4, weight: 1}\n  - {id: e5, weight: 1}\n  - {id: e6, weight: 1}\n  - {id: e7, weight: 1}\n  - {id: e8, weight: 1}\n  - {id: e9, weight: 1}",
            "too many equipment kinds: 9, at most 8",
        ),
        (
            "units.yaml",
            "max_strength: 10000",
            "max_strength: 1000001",
            r#"unit type "infantry": max_strength = 1000001 out of range"#,
        ),
        (
            "units.yaml",
            "manpower: 12000",
            "manpower: 0",
            r#"unit type "infantry": manpower = 0 out of range"#,
        ),
        // 인력 정원(포인트)이 최대 병력의 배수가 아니다: 12,001,000은 10,000의 배수가 아니다.
        (
            "units.yaml",
            "manpower: 12000",
            "manpower: 12001",
            "is not a multiple of max_strength 10000",
        ),
        (
            "units.yaml",
            "equipment: {small_arms: 1200, artillery: 36}",
            "equipment: {small_arms: 1200, artillery: 36, rifles: 3}",
            r#"unit type "infantry": unknown equipment "rifles""#,
        ),
        (
            "units.yaml",
            "equipment: {small_arms: 1200, artillery: 36}",
            "equipment: {small_arms: 100001, artillery: 36}",
            "equipment.small_arms = 100001 out of range",
        ),
        // 같은 장비를 두 번 적으면 YAML을 읽을 때 거부한다.
        (
            "units.yaml",
            "equipment: {small_arms: 1200, artillery: 36}",
            "equipment: {small_arms: 1200, artillery: 36, small_arms: 5}",
            "duplicate mapping key: small_arms",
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
    lines.swap(3, 4);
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
        map.push_str(&format!(
            "  - {{id: p{i:05}, name: P, terrain: plains, pos: [{i}, 0]}}\n"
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
        e.to_string()
            .contains(r#"province "b": pos must be [x, y]"#),
        "{e}"
    );
}

/// 빈 문자열로 적은 "없음"(`state: ""`, `capital: ""`)은 적지 않은 것과 같다. 옛 Go 로더와 같다.
#[test]
fn empty_string_means_none() {
    let map = BASE_MAP.replacen("pos: [60, 40]}", "pos: [60, 40], state: \"\"}", 1);
    let scenario = BASE_SCENARIO.replacen("capital: d, ", "capital: \"\", ", 1);
    let w = load_with(&map, &scenario).unwrap();
    assert_eq!(w.province(province(&w, "x")).region, None);
    assert_eq!(w.factions[0].capital, None); // east
}

#[test]
fn missing_files_name_the_path() {
    let e = data::load(Path::new("/nonexistent/sandtable"), "s")
        .err()
        .unwrap();
    assert!(e.to_string().contains("rules.yaml"), "{e}");
}
