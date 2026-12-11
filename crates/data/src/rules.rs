//! `rules.yaml`과 `units.yaml`: 규칙의 상수, 지형, 유닛 타입.

use std::path::Path;

use sim::{Rules, Terrain, UnitType, World};

use crate::error::Problems;
use crate::files::{RulesFile, UnitFile};
use crate::keys::Keys;
use crate::{LoadError, read_yaml};

/// 지형과 유닛 타입의 키 → 번호. 맵과 시나리오가 키로 가리키므로 함께 넘긴다.
pub(crate) struct RuleKeys {
    pub terrain: Keys,
    pub unit: Keys,
}

/// 두 파일을 읽고 검증해, 맵이 없는 세계와 키 표를 돌려준다.
pub(crate) fn read(dir: &Path) -> Result<(World, RuleKeys), LoadError> {
    let rules_file: RulesFile = read_yaml(&dir.join("rules.yaml"))?;
    let unit_files: Vec<UnitFile> = read_yaml(&dir.join("units.yaml"))?;

    let rules = rules_from(&rules_file);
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

    let world = World {
        scenario: String::new(),
        rules,
        terrains,
        unit_types,
        provinces: Vec::new(),
        regions: Vec::new(),
        factions: Vec::new(),
        initial_control: Vec::new(),
        initial_divisions: Vec::new(),
    };
    Ok((world, RuleKeys { terrain, unit }))
}

fn rules_from(file: &RulesFile) -> Rules {
    let RulesFile {
        combat,
        supply,
        vision,
        terrain: _,
    } = file;
    Rules {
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
        vision_range: vision.range,
    }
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
    p.range("vision.range", i64::from(r.vision_range), 0, 100);
    p.finish("rules.yaml")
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
        });
    }
    Ok(units.into_iter().flatten().collect())
}
