//! `scenarios/<이름>.yaml`: 진영(인력 풀과 장비 비축 포함), 처음 통제, 군, 처음 사단.

use std::collections::BTreeMap;

use sim::{
    ArmyId, CommanderId, Faction, FactionId, InitialArmy, InitialDivision, ProvinceId, UnitTypeId,
    World,
};

use crate::LoadError;
use crate::error::Problems;
use crate::files::{FactionFile, ScenarioFile, key_or_none};
use crate::keys::Keys;
use crate::map::MapKeys;
use crate::rules::{RuleKeys, amounts};

/// 시나리오 파일을 검증해 `world`의 진영, 처음 통제, 군, 처음 사단을 채운다.
pub(crate) fn build(
    world: &mut World,
    rule_keys: &RuleKeys,
    commander_keys: &Keys,
    map_keys: &MapKeys,
    file: ScenarioFile,
) -> Result<(), LoadError> {
    let factions = crate::keys::Keys::new(
        "faction",
        file.factions.iter().map(|f| f.id.as_str()).collect(),
    )?;
    if !(2..=200).contains(&factions.len()) {
        return Err(LoadError::invalid(
            "scenario needs between 2 and 200 factions",
        ));
    }

    let mut list: Vec<Option<Faction>> = vec![None; factions.len()];
    world.initial_control = vec![None; world.provinces.len()];
    for f in &file.factions {
        let index = factions.get(&f.id).expect("Keys는 이 목록에서 만들었다");
        let id = FactionId::from_index(index);
        assign_territory(world, map_keys, f, id)?;
        let capital = match key_or_none(&f.capital) {
            None => None,
            Some(key) => Some(capital(world, map_keys, f, id, key)?),
        };
        // 인력 풀과 장비 비축(m2-plan.md §6.6). 둘 다 적지 않으면 0이다.
        let mut p = Problems::default();
        p.range("manpower", f.manpower, 0, 1_000_000_000);
        p.finish(format_args!("faction {:?}", f.id))?;
        let stockpile = amounts(
            &f.stockpile,
            &rule_keys.equipment,
            1_000_000_000,
            "stockpile",
            format_args!("faction {:?}", f.id),
        )?;
        list[index] = Some(Faction {
            key: f.id.clone(),
            name: f.name.clone(),
            capital,
            manpower: f.manpower,
            stockpile,
        });
    }
    world.factions = list.into_iter().flatten().collect();

    // 군: 적힌 순서대로 번호 1, 2, …를 받는다(키의 사전순이 아니다).
    let mut army_keys: BTreeMap<&str, ArmyId> = BTreeMap::new();
    for (index, a) in file.armies.iter().enumerate() {
        if a.id.is_empty() {
            return Err(LoadError::invalid("army: empty id"));
        }
        let id = ArmyId::from_index(index);
        if army_keys.insert(a.id.as_str(), id).is_some() {
            return Err(LoadError::invalid(format!("army: duplicate id {:?}", a.id)));
        }
        let faction = factions.get(&a.faction).ok_or_else(|| {
            LoadError::invalid(format!("army {:?}: unknown faction {:?}", a.id, a.faction))
        })?;
        let commander = match key_or_none(&a.commander) {
            None => None,
            Some(key) => {
                let index = commander_keys.get(key).ok_or_else(|| {
                    LoadError::invalid(format!("army {:?}: unknown commander {key:?}", a.id))
                })?;
                Some(CommanderId::from_index(index))
            }
        };
        world.armies.push(InitialArmy {
            key: a.id.clone(),
            faction: FactionId::from_index(faction),
            name: a.name.clone(),
            commander,
        });
    }
    // 한 진영의 군들이 같은 지휘관을 함께 둘 수 없다(SetCommander가 지키는 것과 같다).
    for (i, a) in world.armies.iter().enumerate() {
        let shared = world.armies[..i]
            .iter()
            .any(|b| b.faction == a.faction && a.commander.is_some() && b.commander == a.commander);
        if shared {
            return Err(LoadError::invalid(format!(
                "army {:?}: its commander already leads another army of the faction",
                a.key
            )));
        }
    }

    for (n, d) in file.divisions.iter().enumerate() {
        let (Some(faction), Some(unit), Some(at)) = (
            factions.get(&d.faction),
            rule_keys.unit.get(&d.unit_type),
            map_keys.province.get(&d.at),
        ) else {
            return Err(LoadError::invalid(format!(
                "division {n} ({:?}): unknown faction, type or province",
                d.name
            )));
        };
        let (faction, at) = (FactionId::from_index(faction), ProvinceId::from_index(at));
        if !world.passable(at) {
            return Err(LoadError::invalid(format!(
                "division {:?} starts in an impassable province",
                d.name
            )));
        }
        if world.initial_control[at.index()] != Some(faction) {
            return Err(LoadError::invalid(format!(
                "division {:?} must start in a province its faction controls",
                d.name
            )));
        }
        let army = match key_or_none(&d.army) {
            None => None,
            Some(key) => {
                let id = army_keys.get(key).copied().ok_or_else(|| {
                    LoadError::invalid(format!("division {:?}: unknown army {key:?}", d.name))
                })?;
                let army = &world.armies[id.index().expect("군 번호는 1부터")];
                if army.faction != faction {
                    return Err(LoadError::invalid(format!(
                        "division {:?}: army {key:?} belongs to another faction",
                        d.name
                    )));
                }
                Some(id)
            }
        };
        world.initial_divisions.push(InitialDivision {
            faction,
            unit_type: UnitTypeId(u16::try_from(unit).expect("유닛 타입 수는 제한했다")),
            name: d.name.clone(),
            location: at,
            army,
        });
    }
    Ok(())
}

/// 진영이 처음에 통제하는 프로빈스를 정한다: `provinces`에 적은 것과 `states`에 적은
/// 주의 모든 프로빈스. 한 프로빈스는 한 진영에게 한 번만 줄 수 있다.
fn assign_territory(
    world: &mut World,
    map_keys: &MapKeys,
    f: &FactionFile,
    id: FactionId,
) -> Result<(), LoadError> {
    for key in &f.provinces {
        let p = map_keys.province.get(key).ok_or_else(|| {
            LoadError::invalid(format!("faction {:?}: unknown province {key:?}", f.id))
        })?;
        give(world, f, id, ProvinceId::from_index(p))?;
    }
    for key in &f.states {
        let region = map_keys.state.get(key).ok_or_else(|| {
            LoadError::invalid(format!("faction {:?}: unknown state {key:?}", f.id))
        })?;
        // 칸 번호로 하나씩 꺼낸다. `for p in &world.regions[region].provinces`로 목록을
        // 빌린(`&`) 채로는 `give`가 같은 `world`를 고칠(`&mut`) 수 없기 때문이다.
        for i in 0..world.regions[region].provinces.len() {
            let p = world.regions[region].provinces[i];
            give(world, f, id, p)?;
        }
    }
    Ok(())
}

fn give(world: &mut World, f: &FactionFile, id: FactionId, p: ProvinceId) -> Result<(), LoadError> {
    let key = &world.province(p).key;
    match world.initial_control[p.index()] {
        None => {}
        Some(owner) if owner == id => {
            return Err(LoadError::invalid(format!(
                "faction {:?}: province {key:?} is listed twice (twice in provinces, in provinces and in one of its states, or its state twice in states)",
                f.id
            )));
        }
        Some(_) => {
            return Err(LoadError::invalid(format!(
                "province {key:?} is assigned to two factions"
            )));
        }
    }
    world.initial_control[p.index()] = Some(id);
    Ok(())
}

/// 수도는 그 진영이 통제하는, 들어갈 수 있는 프로빈스여야 한다.
fn capital(
    world: &World,
    map_keys: &MapKeys,
    f: &FactionFile,
    id: FactionId,
    key: &str,
) -> Result<ProvinceId, LoadError> {
    let p = map_keys
        .province
        .get(key)
        .map(ProvinceId::from_index)
        .filter(|&p| world.initial_control[p.index()] == Some(id))
        .ok_or_else(|| {
            LoadError::invalid(format!(
                "faction {:?}: capital {key:?} is not a province the faction controls",
                f.id
            ))
        })?;
    if !world.passable(p) {
        return Err(LoadError::invalid(format!(
            "faction {:?}: capital {key:?} must be passable",
            f.id
        )));
    }
    Ok(p)
}
