//! `rules.yaml`과 `units.yaml`: 규칙의 상수, 지형, 유닛 타입.

use std::path::Path;

use sim::{
    BuildRules, Commander, EconomyRules, ModeThreshold, OperationRules, PRODUCT, Rules, Terrain,
    UnitType, World,
};

use crate::error::Problems;
use crate::files::{CommanderFile, EconomyFile, ModeFile, OperationsFile, RulesFile, UnitFile};
use crate::keys::Keys;
use crate::{LoadError, read_yaml};

/// 지형과 유닛 타입의 키 → 번호. 맵과 시나리오가 키로 가리키므로 함께 넘긴다.
pub(crate) struct RuleKeys {
    pub terrain: Keys,
    pub unit: Keys,
}

/// 두 파일(`rules.yaml`, `units.yaml`)을 읽고 검증해, 맵이 없는 세계와 키 표를 돌려준다.
pub(crate) fn read(dir: &Path) -> Result<(World, RuleKeys), LoadError> {
    let rules_file: RulesFile = read_yaml(&dir.join("rules.yaml"))?;
    let unit_files: Vec<UnitFile> = read_yaml(&dir.join("units.yaml"))?;

    check_economy(&rules_file.economy)?;
    let rules = rules_from(&rules_file)?;
    check_rules(&rules)?;

    // 번호는 작은 정수(u16)다. 번호를 붙일 수 없을 만큼 많으면 거부한다.
    let mut problems = Problems::default();
    let id_limit = usize::from(u16::MAX) + 1;
    problems.at_most("terrain types", rules_file.terrain.len(), id_limit);
    problems.at_most("unit types", unit_files.len(), id_limit);
    problems.finish("")?;

    let terrain = Keys::new(
        "terrain",
        rules_file.terrain.iter().map(|t| t.id.as_str()).collect(),
    )?;
    let terrains = terrains_from(&rules_file, &terrain)?;
    let unit = Keys::new(
        "unit type",
        unit_files.iter().map(|u| u.id.as_str()).collect(),
    )?;
    let unit_types = unit_types_from(&unit_files, &unit)?;
    // 사단 하나를 처음부터 채우는 생산품도 분배 계산이 다루는 크기 안에 든다.
    for u in &unit_types {
        if i64::from(u.max_strength) * rules.economy.repair_cost > 100_000_000_000 {
            return Err(LoadError::invalid(format!(
                "unit type {:?}: max_strength times economy.repair_cost is more than 100000000000",
                u.key
            )));
        }
    }

    let world = World {
        scenario: String::new(),
        rules,
        terrains,
        unit_types,
        provinces: Vec::new(),
        geometry: None,
        factions: Vec::new(),
        initial_control: Vec::new(),
        initial_divisions: Vec::new(),
        commanders: Vec::new(),
        armies: Vec::new(),
        initial_stock: 0,
        time_limit: None,
    };
    Ok((world, RuleKeys { terrain, unit }))
}

/// `commanders.yaml`을 읽어 `world.commanders`를 채우고, 지휘관의 키 표를 돌려준다.
///
/// 지휘관은 시나리오의 군이 가리킨다. 맵 생성기가 쓰는 [`crate::load_rules`]는 읽지 않는다.
pub(crate) fn read_commanders(dir: &Path, world: &mut World) -> Result<Keys, LoadError> {
    let files: Vec<CommanderFile> = read_yaml(&dir.join("commanders.yaml"))?;
    let mut problems = Problems::default();
    // 지휘관 번호 0은 "없음"이라 65,535명까지다.
    problems.at_most("commanders", files.len(), usize::from(u16::MAX));
    problems.finish("")?;
    let keys = Keys::new("commander", files.iter().map(|c| c.id.as_str()).collect())?;
    world.commanders = commanders_from(&files, &keys)?;
    Ok(keys)
}

fn rules_from(file: &RulesFile) -> Result<Rules, LoadError> {
    let RulesFile {
        combat,
        vision,
        operations,
        economy,
        terrain: _, // terrains_from이 읽는다
    } = file;
    Ok(Rules {
        roll_min: combat.roll_min,
        roll_max: combat.roll_max,
        org_damage: combat.org_damage,
        strength_damage: combat.strength_damage,
        max_reduction: combat.max_reduction,
        extra_direction_width: combat.extra_direction_width,
        min_advance_org: combat.min_advance_org,
        vision_range: vision.range,
        operations: operations_from(operations)?,
        economy: economy_from(economy),
    })
}

/// 경제의 상수. 생산품의 양을 코어의 단위(1,000분의 1)로 바꾼다.
fn economy_from(file: &EconomyFile) -> EconomyRules {
    let EconomyFile {
        gathering,
        delivery,
        factory_output,
        hub_storage,
        hub_throughput,
        rail_capacity,
        repair_cost,
        factory_cost,
        factory_pace,
        hub_cost,
        hub_pace,
        rail_cost,
        rail_pace,
    } = file;
    let products = |table: &[i64]| -> Vec<i64> { table.iter().map(|n| n * PRODUCT).collect() };
    let build = |cost: &[i64], pace: &i64| BuildRules {
        cost: products(cost),
        pace: pace * PRODUCT,
    };
    EconomyRules {
        gathering: gathering.clone(),
        delivery: delivery.clone(),
        factory_output: products(factory_output),
        hub_storage: products(hub_storage),
        hub_throughput: products(hub_throughput),
        rail_capacity: products(rail_capacity),
        // 병력 1,000에 드는 생산품은 병력 1에 드는 1,000분의 1 단위의 생산품과 같은 수다.
        repair_cost: *repair_cost,
        factory_build: build(factory_cost, factory_pace),
        hub_build: build(hub_cost, hub_pace),
        rail_build: build(rail_cost, rail_pace),
    }
}

/// 경제의 상수의 범위. 분배 계산의 고정소수점이 다루는 크기 안에 둔다(economy.md §6).
fn check_economy(e: &EconomyFile) -> Result<(), LoadError> {
    let mut p = Problems::default();
    for (name, table) in [("gathering", &e.gathering), ("delivery", &e.delivery)] {
        let name = format!("economy.{name}");
        p.range(&format!("{name} length"), length(table), 1, 100);
        // 멀수록 높을 수 없다: 가장 가까운 허브가 늘 가장 좋은 허브여야 한다.
        let mut ceiling = 1000;
        for (hops, &efficiency) in table.iter().enumerate() {
            p.range(&format!("{name}[{hops}]"), efficiency, 0, ceiling);
            // 효율이 아주 낮으면 분배 능력의 소모(1 ÷ 효율)가 너무 커진다.
            if (1..10).contains(&efficiency) {
                p.add(format!(
                    "{name}[{hops}] = {efficiency} must be 0 or at least 10"
                ));
            }
            ceiling = efficiency.clamp(0, ceiling);
        }
    }
    for (name, table) in [
        ("factory_output", &e.factory_output),
        ("hub_storage", &e.hub_storage),
        ("hub_throughput", &e.hub_throughput),
        ("rail_capacity", &e.rail_capacity),
    ] {
        let name = format!("economy.{name}");
        p.range(&format!("{name} length"), length(table), 1, 100);
        let mut floor = 0;
        for (index, &amount) in table.iter().enumerate() {
            // 레벨이 오르면 줄지 않는다.
            p.range(&format!("{name}[{index}]"), amount, floor, 1_000_000);
            floor = amount.clamp(floor, 1_000_000);
        }
    }
    if e.hub_storage.len() != e.hub_throughput.len() {
        p.add("economy.hub_storage and economy.hub_throughput must have the same levels".into());
    }
    for (name, cost, pace, levels) in [
        (
            "factory",
            &e.factory_cost,
            e.factory_pace,
            &e.factory_output,
        ),
        ("hub", &e.hub_cost, e.hub_pace, &e.hub_storage),
        ("rail", &e.rail_cost, e.rail_pace, &e.rail_capacity),
    ] {
        if cost.is_empty() || cost.len() > levels.len() {
            p.add(format!(
                "economy.{name}_cost needs a level, and no more of them than the facility has"
            ));
        }
        for (index, &amount) in cost.iter().enumerate() {
            p.range(
                &format!("economy.{name}_cost[{index}]"),
                amount,
                1,
                1_000_000,
            );
        }
        p.range(&format!("economy.{name}_pace"), pace, 1, 1_000_000);
    }
    // 충족률을 고르게 하는 계산은 저장량의 비율을 쓴다. 너무 벌어지면 정확히 풀지 못한다.
    let smallest = e.hub_storage.iter().copied().find(|&n| n > 0).unwrap_or(0);
    let largest = e.hub_storage.last().copied().unwrap_or(0);
    if largest > smallest.saturating_mul(100) {
        p.add(format!(
            "economy.hub_storage: {largest} is more than 100 times {smallest}"
        ));
    }
    p.range("economy.repair_cost", e.repair_cost, 1, 1_000_000);
    p.finish("rules.yaml")
}

fn length(table: &[i64]) -> i64 {
    i64::try_from(table.len()).expect("길이는 i64에 들어간다")
}

fn operations_from(file: &OperationsFile) -> Result<OperationRules, LoadError> {
    let OperationsFile {
        max_queued,
        army_size,
        order_delay,
        planning_max,
        planning_gain,
        planning_decay,
        modes,
    } = file;
    let mode = |m: &ModeFile| ModeThreshold {
        min_org: m.min_org,
        min_strength: m.min_strength,
    };
    // 부호 없는 수로 바꾸기 전에 범위를 확인한다.
    let max_queued = u32::try_from(*max_queued)
        .ok()
        .filter(|&n| n <= 16)
        .ok_or_else(|| {
            LoadError::invalid(format!(
                "rules.yaml: operations.max_queued = {max_queued} out of range [0, 16]"
            ))
        })?;
    let order_delay = u64::try_from(*order_delay).map_err(|_| {
        LoadError::invalid(format!(
            "rules.yaml: operations.order_delay = {order_delay} out of range [0, 10000]"
        ))
    })?;
    Ok(OperationRules {
        max_queued,
        army_size: *army_size,
        order_delay,
        planning_max: *planning_max,
        planning_gain: *planning_gain,
        planning_decay: *planning_decay,
        modes: [
            mode(&modes.careful),
            mode(&modes.balanced),
            mode(&modes.aggressive),
        ],
    })
}

/// 규칙 상수의 범위. 한도는 옛 Go 로더와 같다.
fn check_rules(r: &Rules) -> Result<(), LoadError> {
    let mut p = Problems::default();
    p.range("combat.roll_min", r.roll_min, 1, 10_000);
    p.range("combat.roll_max", r.roll_max, r.roll_min, 10_000);
    p.range("combat.org_damage", r.org_damage, 0, 100_000);
    p.range("combat.strength_damage", r.strength_damage, 0, 100_000);
    p.range("combat.max_reduction", r.max_reduction, 0, 1000);
    p.range(
        "combat.extra_direction_width",
        r.extra_direction_width,
        0,
        10_000,
    );
    p.range("combat.min_advance_org", r.min_advance_org, 0, 1000);
    p.range("vision.range", i64::from(r.vision_range), 0, 100);
    let o = &r.operations;
    // 군의 크기로 나누는 식이 있어 1 이상이다(operations-plan.md §5.7).
    p.range("operations.army_size", o.army_size, 1, 10_000);
    let delay = i64::try_from(o.order_delay).unwrap_or(i64::MAX);
    p.range("operations.order_delay", delay, 0, 10_000);
    p.range("operations.planning_max", o.planning_max, 0, 10_000);
    p.range("operations.planning_gain", o.planning_gain, 0, 10_000);
    p.range("operations.planning_decay", o.planning_decay, 0, 10_000);
    for (name, mode) in ["careful", "balanced", "aggressive"]
        .into_iter()
        .zip(&o.modes)
    {
        p.range(
            &format!("operations.modes.{name}.min_org"),
            mode.min_org,
            0,
            1000,
        );
        p.range(
            &format!("operations.modes.{name}.min_strength"),
            mode.min_strength,
            0,
            1000,
        );
    }
    p.finish("rules.yaml")
}

fn commanders_from(files: &[CommanderFile], keys: &Keys) -> Result<Vec<Commander>, LoadError> {
    let mut commanders: Vec<Option<Commander>> = vec![None; keys.len()];
    for c in files {
        let mut p = Problems::default();
        p.range("attack_bonus", c.attack_bonus, -1000, 10_000);
        p.range("defense_bonus", c.defense_bonus, -1000, 1000);
        p.range("planning_max_bonus", c.planning_max_bonus, -10_000, 10_000);
        p.range("planning_gain_bonus", c.planning_gain_bonus, -1000, 10_000);
        p.range("mode_shift", c.mode_shift, -1000, 1000);
        p.finish(format_args!("commander {:?}", c.id))?;

        let index = keys.get(&c.id).expect("Keys는 이 목록에서 만들었다");
        commanders[index] = Some(Commander {
            key: c.id.clone(),
            name: c.name.clone(),
            attack_bonus: c.attack_bonus,
            defense_bonus: c.defense_bonus,
            planning_max_bonus: c.planning_max_bonus,
            planning_gain_bonus: c.planning_gain_bonus,
            mode_shift: c.mode_shift,
        });
    }
    Ok(commanders.into_iter().flatten().collect())
}

fn terrains_from(file: &RulesFile, keys: &Keys) -> Result<Vec<Terrain>, LoadError> {
    // 키의 사전순 자리에 넣는다. 모든 칸이 채워지므로 `Option`을 푼다.
    let mut terrains: Vec<Option<Terrain>> = vec![None; keys.len()];
    for t in &file.terrain {
        let passable = t.passable.unwrap_or(true);
        if passable {
            let mut p = Problems::default();
            p.range("move_cost", t.move_cost, 1, 100_000);
            p.range("defense_bonus", t.defense_bonus, 0, 1000);
            p.range("combat_width", t.combat_width, 1, 100_000);
            p.finish(format_args!("terrain {:?}", t.id))?;
        }
        let index = keys.get(&t.id).expect("Keys는 이 목록에서 만들었다");
        terrains[index] = Some(Terrain {
            key: t.id.clone(),
            name: t.name.clone(),
            move_cost: t.move_cost,
            defense_bonus: t.defense_bonus,
            combat_width: t.combat_width,
            passable,
        });
    }
    Ok(terrains.into_iter().flatten().collect())
}

fn unit_types_from(files: &[UnitFile], keys: &Keys) -> Result<Vec<UnitType>, LoadError> {
    let mut units: Vec<Option<UnitType>> = vec![None; keys.len()];
    for u in files {
        let mut p = Problems::default();
        p.range("max_strength", i64::from(u.max_strength), 1, 1_000_000_000);
        p.range("max_org", i64::from(u.max_org), 1, 1_000_000_000);
        p.range("attack", u.attack, 0, 1_000_000);
        p.range("defense", u.defense, 0, 1000);
        p.range("speed", u.speed, 1, 100_000);
        p.range("org_recovery", u.org_recovery, 0, 1_000_000);
        p.range("width", u.width, 1, 100_000);
        p.range("reinforce_chance", u.reinforce_chance, 0, 1000);
        p.range("raise_cost", u.raise_cost, 1, 100_000_000);
        p.range("raise_pace", u.raise_pace, 1, 1_000_000);
        p.finish(format_args!("unit type {:?}", u.id))?;

        let index = keys.get(&u.id).expect("Keys는 이 목록에서 만들었다");
        units[index] = Some(UnitType {
            key: u.id.clone(),
            name: u.name.clone(),
            max_strength: u.max_strength,
            max_org: u.max_org,
            attack: u.attack,
            defense: u.defense,
            speed: u.speed,
            org_recovery: u.org_recovery,
            width: u.width,
            reinforce_chance: u.reinforce_chance,
            raise_cost: u.raise_cost * PRODUCT,
            raise_pace: u.raise_pace * PRODUCT,
        });
    }
    Ok(units.into_iter().flatten().collect())
}
