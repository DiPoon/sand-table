//! `rules.yaml`과 `units.yaml`: 규칙의 상수, 지형, 장비 종류, 유닛 타입.

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;

use sim::{
    Commander, EquipmentKind, ModeThreshold, OperationRules, POINTS, Rules, Terrain, UnitType,
    World,
};

use crate::error::Problems;
use crate::files::{CommanderFile, EquipmentFile, ModeFile, OperationsFile, RulesFile, UnitFile};
use crate::keys::Keys;
use crate::{LoadError, read_yaml};

/// 장비 종류는 8가지까지다. 병력의 식이 `i64`를 넘지 않게 하려는 한도다(m2-plan.md §5.2).
pub(crate) const MAX_EQUIPMENT_KINDS: usize = 8;

/// 지형, 유닛 타입, 장비 종류의 키 → 번호. 맵과 시나리오가 키로 가리키므로 함께 넘긴다.
pub(crate) struct RuleKeys {
    pub terrain: Keys,
    pub unit: Keys,
    pub equipment: Keys,
}

/// 두 파일(`rules.yaml`, `units.yaml`)을 읽고 검증해, 맵이 없는 세계와 키 표를 돌려준다.
pub(crate) fn read(dir: &Path) -> Result<(World, RuleKeys), LoadError> {
    let rules_file: RulesFile = read_yaml(&dir.join("rules.yaml"))?;
    let unit_files: Vec<UnitFile> = read_yaml(&dir.join("units.yaml"))?;

    let rules = rules_from(&rules_file)?;
    check_rules(&rules)?;

    // 번호는 작은 정수(u16)다. 번호를 붙일 수 없을 만큼 많으면 거부한다.
    let mut problems = Problems::default();
    let id_limit = usize::from(u16::MAX) + 1;
    problems.at_most("terrain types", rules_file.terrain.len(), id_limit);
    problems.at_most("unit types", unit_files.len(), id_limit);
    problems.at_most(
        "equipment kinds",
        rules_file.equipment.len(),
        MAX_EQUIPMENT_KINDS,
    );
    problems.finish("")?;

    let terrain = Keys::new(
        "terrain",
        rules_file.terrain.iter().map(|t| t.id.as_str()).collect(),
    )?;
    let terrains = terrains_from(&rules_file, &terrain)?;
    let equipment_keys = Keys::new(
        "equipment",
        rules_file.equipment.iter().map(|e| e.id.as_str()).collect(),
    )?;
    let equipment = equipment_from(&rules_file.equipment, &equipment_keys)?;
    let unit = Keys::new(
        "unit type",
        unit_files.iter().map(|u| u.id.as_str()).collect(),
    )?;
    let unit_types = unit_types_from(&unit_files, &unit, &equipment_keys)?;

    let world = World {
        scenario: String::new(),
        rules,
        terrains,
        unit_types,
        equipment,
        provinces: Vec::new(),
        regions: Vec::new(),
        factions: Vec::new(),
        initial_control: Vec::new(),
        initial_divisions: Vec::new(),
        commanders: Vec::new(),
        armies: Vec::new(),
    };
    Ok((
        world,
        RuleKeys {
            terrain,
            unit,
            equipment: equipment_keys,
        },
    ))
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
        supply,
        vision,
        operations,
        reinforce,
        terrain: _,   // terrains_from이 읽는다
        equipment: _, // equipment_from이 읽는다
    } = file;
    Ok(Rules {
        roll_min: combat.roll_min,
        roll_max: combat.roll_max,
        org_damage: combat.org_damage,
        strength_damage: combat.strength_damage,
        max_reduction: combat.max_reduction,
        min_supply_effect: combat.min_supply_effect,
        extra_direction_width: combat.extra_direction_width,
        supply_full_range: supply.full_range,
        supply_max_range: supply.max_range,
        attrition: supply.attrition,
        equipment_loss: combat.equipment_loss,
        manpower_rate: reinforce.manpower_rate,
        equipment_rate: reinforce.equipment_rate,
        vision_range: vision.range,
        operations: operations_from(operations)?,
    })
}

fn operations_from(file: &OperationsFile) -> Result<OperationRules, LoadError> {
    let OperationsFile {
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
    // 지연은 틱 수라 음수일 수 없다. 범위 검사(`check_rules`) 전에 바꿔야 해서 여기서 본다.
    let order_delay = u64::try_from(*order_delay).map_err(|_| {
        LoadError::invalid(format!(
            "rules.yaml: operations.order_delay = {order_delay} out of range [0, 10000]"
        ))
    })?;
    Ok(OperationRules {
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
    p.range("combat.min_supply_effect", r.min_supply_effect, 0, 1000);
    p.range(
        "combat.extra_direction_width",
        r.extra_direction_width,
        0,
        10_000,
    );
    p.range("supply.full_range", r.supply_full_range, 0, 100_000);
    // 보급이 0이 되는 거리는 100%인 거리보다 멀어야 한다(보급 수준의 식이 0으로 나누지 않게).
    p.range(
        "supply.max_range",
        r.supply_max_range,
        r.supply_full_range.saturating_add(1),
        1_000_000,
    );
    p.range("supply.attrition", r.attrition, 0, 1_000_000);
    p.range("combat.equipment_loss", r.equipment_loss, 0, 1000);
    p.range("reinforce.manpower_rate", r.manpower_rate, 0, 1000);
    p.range("reinforce.equipment_rate", r.equipment_rate, 0, 1000);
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

fn equipment_from(files: &[EquipmentFile], keys: &Keys) -> Result<Vec<EquipmentKind>, LoadError> {
    let mut kinds: Vec<Option<EquipmentKind>> = vec![None; keys.len()];
    for e in files {
        let mut p = Problems::default();
        p.range("weight", e.weight, 1, 1000);
        p.finish(format_args!("equipment {:?}", e.id))?;
        let index = keys.get(&e.id).expect("Keys는 이 목록에서 만들었다");
        kinds[index] = Some(EquipmentKind {
            key: e.id.clone(),
            name: e.name.clone(),
            weight: e.weight,
        });
    }
    Ok(kinds.into_iter().flatten().collect())
}

/// 장비 종류의 키 → 수량 표를 장비 종류 번호 순의 목록으로 바꾼다. 적지 않은 종류는 0이다.
/// 모르는 키나 범위 밖의 수량은 오류다. `field`는 파일의 필드 이름(`equipment`, `stockpile`),
/// `what`은 그 필드를 가진 것(`unit type "infantry"`)이고, 둘 다 오류 문구에 쓴다.
pub(crate) fn amounts(
    table: &BTreeMap<String, i64>,
    keys: &Keys,
    limit: i64,
    field: &str,
    what: fmt::Arguments<'_>,
) -> Result<Vec<i64>, LoadError> {
    let mut list = vec![0; keys.len()];
    let mut p = Problems::default();
    for (key, &amount) in table {
        match keys.get(key) {
            Some(index) => {
                p.range(&format!("{field}.{key}"), amount, 0, limit);
                list[index] = amount;
            }
            None => {
                return Err(LoadError::invalid(format!(
                    "{what}: unknown equipment {key:?}"
                )));
            }
        }
    }
    p.finish(what)?;
    Ok(list)
}

fn unit_types_from(
    files: &[UnitFile],
    keys: &Keys,
    equipment_keys: &Keys,
) -> Result<Vec<UnitType>, LoadError> {
    let mut units: Vec<Option<UnitType>> = vec![None; keys.len()];
    for u in files {
        let mut p = Problems::default();
        // 병력과 장비의 식이 i64를 넘지 않게 하는 한도다(m2-plan.md §5.2).
        p.range("max_strength", i64::from(u.max_strength), 1, 1_000_000);
        p.range("max_org", i64::from(u.max_org), 1, 1_000_000_000);
        p.range("attack", u.attack, 0, 1_000_000);
        p.range("defense", u.defense, 0, 1000);
        p.range("speed", u.speed, 1, 100_000);
        p.range("org_recovery", u.org_recovery, 0, 1_000_000);
        p.range("width", u.width, 1, 100_000);
        p.range("reinforce_chance", u.reinforce_chance, 0, 1000);
        p.range("manpower", u.manpower, 1, 1_000_000);
        p.finish(format_args!("unit type {:?}", u.id))?;
        // 병력 피해 1이 인력을 정확히 정해진 포인트만큼 줄이려면 인력 정원(포인트)이 최대
        // 병력의 배수여야 한다(m2-plan.md §6.3). 그래야 계산한 병력이 버림 없이 "최대 병력 −
        // 받은 피해"가 된다.
        if (u.manpower * POINTS) % i64::from(u.max_strength) != 0 {
            return Err(LoadError::invalid(format!(
                "unit type {:?}: manpower × {POINTS} = {} is not a multiple of max_strength {}",
                u.id,
                u.manpower * POINTS,
                u.max_strength
            )));
        }
        let equipment = amounts(
            &u.equipment,
            equipment_keys,
            100_000,
            "equipment",
            format_args!("unit type {:?}", u.id),
        )?;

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
            manpower: u.manpower,
            equipment,
        });
    }
    Ok(units.into_iter().flatten().collect())
}
