//! `scenarios/<이름>.yaml`: 진영, 처음 통제, 처음 사단.

use sim::{Faction, FactionId, InitialDivision, ProvinceId, UnitTypeId, World};

use crate::LoadError;
use crate::files::{FactionFile, ScenarioFile, key_or_none};
use crate::map::MapKeys;
use crate::rules::RuleKeys;

/// 시나리오 파일을 검증해 `world`의 진영, 처음 통제, 처음 사단을 채운다.
pub(crate) fn build(
    world: &mut World,
    rule_keys: &RuleKeys,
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
        list[index] = Some(Faction {
            key: f.id.clone(),
            name: f.name.clone(),
            capital,
        });
    }
    world.factions = list.into_iter().flatten().collect();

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
        world.initial_divisions.push(InitialDivision {
            faction,
            unit_type: UnitTypeId(u16::try_from(unit).expect("유닛 타입 수는 제한했다")),
            name: d.name.clone(),
            location: at,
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
