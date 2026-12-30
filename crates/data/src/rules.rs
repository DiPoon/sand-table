//! `rules.yaml`과 `units.yaml`: 규칙의 상수, 지형, 유닛 타입.

use std::path::Path;

use sim::{
    BuildRules, Commander, EconomyRules, ModeThreshold, NavalRules, OperationRules, PRODUCT, Rules,
    Stance, Terrain, UnitType, World,
};

use crate::error::Problems;
use crate::files::{
    CommanderFile, EconomyFile, ModeFile, NavalFile, OperationsFile, RulesFile, UnitFile,
};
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
    // 사단 하나를 처음부터 채우는 생산품도 칸의 재고를 셈할 때 넘치지 않는 크기 안에 든다.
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
        surrender_below: None,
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
        naval,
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
        economy: economy_from(economy)?,
        naval: naval_from(naval)?,
    })
}

/// 경제의 상수. 생산품의 양을 코어의 단위(1,000분의 1)로 바꾼다.
fn economy_from(file: &EconomyFile) -> Result<EconomyRules, LoadError> {
    let EconomyFile {
        factory_output,
        hub_storage,
        cell_storage,
        rail_capacity,
        road_capacity,
        repair_cost,
        factory_cost,
        factory_pace,
        hub_cost,
        hub_pace,
        rail_cost,
        rail_pace,
        demolish_ticks,
        max_sends,
        max_send,
        max_route,
    } = file;
    let products = |table: &[i64]| -> Vec<i64> { table.iter().map(|n| n * PRODUCT).collect() };
    let build = |cost: &[i64], pace: &i64| BuildRules {
        cost: products(cost),
        pace: pace * PRODUCT,
    };
    // check_economy가 범위를 봤다. 음수는 여기 오지 않는다.
    let count = |n: i64| usize::try_from(n).map_err(|e| LoadError::invalid(e.to_string()));
    Ok(EconomyRules {
        factory_output: products(factory_output),
        hub_storage: products(hub_storage),
        cell_storage: cell_storage * PRODUCT,
        rail_capacity: products(rail_capacity),
        road_capacity: road_capacity * PRODUCT,
        // 병력 1,000에 드는 생산품은 1에 드는 1,000분의 1 단위의 생산품과 같은 수다.
        repair_cost: *repair_cost,
        factory_build: build(factory_cost, factory_pace),
        hub_build: build(hub_cost, hub_pace),
        rail_build: build(rail_cost, rail_pace),
        demolish_ticks: *demolish_ticks,
        max_sends: count(*max_sends)?,
        max_send: max_send * PRODUCT,
        max_route: count(*max_route)?,
    })
}

/// 바다의 상수.
fn naval_from(file: &NavalFile) -> Result<NavalRules, LoadError> {
    let NavalFile {
        transport_speed,
        lane_capacity,
        raid,
        rout_loss,
    } = file;
    let mut p = Problems::default();
    p.range("naval.transport_speed", *transport_speed, 1, 100_000);
    // 잃은 양을 나눌 때 한 보내기의 양과 한 칸을 지나는 모두의 양을 곱한다. 그 곱은 i128로 센다.
    p.range("naval.lane_capacity", *lane_capacity, 1, 100_000);
    p.range("naval.raid", *raid, 0, 1_000_000);
    p.range("naval.rout_loss", *rout_loss, 0, 1000);
    p.finish("rules.yaml")?;
    Ok(NavalRules {
        transport_speed: *transport_speed,
        lane_capacity: lane_capacity * PRODUCT,
        raid: raid * PRODUCT,
        rout_loss: *rout_loss,
    })
}

/// 경제의 상수의 범위.
fn check_economy(e: &EconomyFile) -> Result<(), LoadError> {
    let mut p = Problems::default();
    for (name, table) in [
        ("factory_output", &e.factory_output),
        ("hub_storage", &e.hub_storage),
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
    // 허브와 철도는 없는 것보다 나아야 한다. 아니면 지을수록 나빠진다.
    let least = |table: &[i64]| table.first().copied().unwrap_or(0).max(0);
    p.range(
        "economy.cell_storage",
        e.cell_storage,
        0,
        least(&e.hub_storage),
    );
    p.range(
        "economy.road_capacity",
        e.road_capacity,
        0,
        least(&e.rail_capacity),
    );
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
    p.range("economy.repair_cost", e.repair_cost, 1, 1_000_000);
    p.range("economy.demolish_ticks", e.demolish_ticks, 1, 1_000_000);
    p.range("economy.max_sends", e.max_sends, 1, 10_000);
    p.range("economy.max_send", e.max_send, 1, 1_000_000);
    p.range("economy.max_route", e.max_route, 2, 10_000);
    p.finish("rules.yaml")
}

fn length(table: &[i64]) -> i64 {
    i64::try_from(table.len()).expect("길이는 i64에 들어간다")
}

fn operations_from(file: &OperationsFile) -> Result<OperationRules, LoadError> {
    let OperationsFile {
        max_queued,
        army_size,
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
    Ok(OperationRules {
        max_queued,
        army_size: *army_size,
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
    // 이웃 칸은 보여야 한다. 이웃의 적을 보고 정해져 제 뷰에 실리는 것(`Halt`, 새 군함이 나오는 바다)이 그래야 새는
    // 것이 아니다(rules.md §7).
    p.range("vision.range", i64::from(r.vision_range), 1, 100);
    let o = &r.operations;
    // 군단의 사단 수로 나누는 식이 있어 1 이상이다(rules.md §9).
    p.range("operations.army_size", o.army_size, 1, 10_000);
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
        p.finish(format_args!("commander {:?}", c.id))?;

        let stance = match c.stance.as_str() {
            "careful" => Stance::Cautious,
            "balanced" => Stance::Balanced,
            "aggressive" => Stance::Aggressive,
            other => {
                return Err(LoadError::invalid(format!(
                    "commander {:?}: stance {other:?} is not careful, balanced or aggressive",
                    c.id
                )));
            }
        };
        let index = keys.get(&c.id).expect("Keys는 이 목록에서 만들었다");
        commanders[index] = Some(Commander {
            key: c.id.clone(),
            name: c.name.clone(),
            stance,
            attack_bonus: c.attack_bonus,
            defense_bonus: c.defense_bonus,
        });
    }
    Ok(commanders.into_iter().flatten().collect())
}

fn terrains_from(file: &RulesFile, keys: &Keys) -> Result<Vec<Terrain>, LoadError> {
    // 키의 사전순 자리에 넣는다. 모든 칸이 채워지므로 `Option`을 푼다.
    let mut terrains: Vec<Option<Terrain>> = vec![None; keys.len()];
    for t in &file.terrain {
        // 바다는 적지 않아도 걸어 들어갈 수 없다.
        let passable = t.passable.unwrap_or(!t.sea);
        let mut p = Problems::default();
        if t.sea && passable {
            p.add("a sea cannot be passable on foot".into());
        }
        // 쓰는 지형에서는 꼭 있어야 하고 범위 안이어야 한다. 쓰지 않는 지형에서는 적지 않은 것을 0으로 둔다.
        let mut amount = |name: &str, value: Option<i64>, used: bool, (lo, hi), but: &str| {
            match value {
                Some(value) if used => p.range(name, value, lo, hi),
                None if used => p.add(format!("missing {name} (only {but} goes without it)")),
                _ => {}
            }
            value.unwrap_or(0)
        };
        let (closed, closed_or_sea) = ("passable: false", "passable: false or sea: true");
        let crossed = passable || t.sea;
        let move_cost = amount("move_cost", t.move_cost, crossed, (1, 100_000), closed);
        let defense_bonus = amount(
            "defense_bonus",
            t.defense_bonus,
            passable,
            (0, 1000),
            closed_or_sea,
        );
        let combat_width = amount(
            "combat_width",
            t.combat_width,
            passable,
            (1, 100_000),
            closed_or_sea,
        );
        p.finish(format_args!("terrain {:?}", t.id))?;

        let index = keys.get(&t.id).expect("Keys는 이 목록에서 만들었다");
        terrains[index] = Some(Terrain {
            key: t.id.clone(),
            name: t.name.clone(),
            move_cost,
            defense_bonus,
            combat_width,
            passable,
            sea: t.sea,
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
            naval: u.naval,
        });
    }
    Ok(units.into_iter().flatten().collect())
}
