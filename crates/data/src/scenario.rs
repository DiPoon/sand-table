//! `scenarios/<이름>.yaml`: 진영, 처음 통제, 군, 처음 사단, 허브의 처음 재고, 제한 시간, 항복의 기준.

use std::collections::BTreeMap;

use sim::{
    Army, ArmyId, CommanderId, Faction, FactionId, InitialArmy, InitialDivision, ProvinceId,
    UnitTypeId, World,
};

use crate::error::Problems;
use crate::files::{FactionFile, ScenarioFile, key_or_none};
use crate::keys::Keys;
use crate::rules::RuleKeys;
use crate::{LoadError, Policy};

/// 가장 긴 제한 시간(틱). 가장 빠른 배속으로도 열네 시간쯤이다.
const MAX_TIME_LIMIT: i64 = 1_000_000;

/// 시나리오 파일을 검증해 `world`의 진영, 처음 통제, 군, 처음 사단을 채운다. 나라마다의 방침을 번호 순으로
/// 돌려준다.
pub(crate) fn build(
    world: &mut World,
    rule_keys: &RuleKeys,
    commander_keys: &Keys,
    provinces: &Keys,
    file: ScenarioFile,
) -> Result<Vec<Policy>, LoadError> {
    let mut p = Problems::default();
    p.range("stock", file.stock, 0, 1000);
    if let Some(limit) = file.time_limit {
        p.range("time_limit", limit, 1, MAX_TIME_LIMIT);
    }
    if let Some(limit) = file.surrender_below {
        p.range("surrender_below", limit, 1, 1000);
    }
    p.finish("scenario")?;
    world.initial_stock = file.stock;
    world.surrender_below = file.surrender_below;
    world.time_limit = file
        .time_limit
        .map(|limit| u64::try_from(limit).expect("1 이상이다"));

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
    let mut policies = vec![Policy::default(); factions.len()];
    world.initial_control = vec![None; world.provinces.len()];
    for f in &file.factions {
        let index = factions.get(&f.id).expect("Keys는 이 목록에서 만들었다");
        let id = FactionId::from_index(index);
        assign_territory(world, provinces, f, id)?;
        policies[index] = f.policy;
        list[index] = Some(Faction {
            key: f.id.clone(),
            name: f.name.clone(),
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
    for (index, faction) in world.factions.iter().enumerate() {
        let id = FactionId::from_index(index);
        let count = world.armies.iter().filter(|a| a.faction == id).count();
        if count > Army::MAX_CORPS {
            return Err(LoadError::invalid(format!(
                "faction {:?} has {count} armies, more than {}",
                faction.key,
                Army::MAX_CORPS
            )));
        }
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
            provinces.get(&d.at),
        ) else {
            return Err(LoadError::invalid(format!(
                "division {n} ({:?}): unknown faction, type or province",
                d.name
            )));
        };
        let (faction, at) = (FactionId::from_index(faction), ProvinceId::from_index(at));
        let ship = world.unit_types[unit].naval;
        if ship {
            // 군함은 제 항구의 앞바다에서 시작한다. 허브로 가는 바닷길이 있는 칸은 바다뿐이다.
            let shores = world.province(at).lanes.iter().map(|lane| lane.to);
            let mut ports = shores.filter(|&p| {
                let hub = world.province(p).hub > 0 && world.is_harbor(p);
                hub && world.initial_control[p.index()] == Some(faction)
            });
            if ports.next().is_none() || !world.leads_out(at) {
                return Err(LoadError::invalid(format!(
                    "warship {:?} must start on an open sea beside a port of its faction",
                    d.name
                )));
            }
            if key_or_none(&d.army).is_some() {
                return Err(LoadError::invalid(format!(
                    "warship {:?} cannot belong to an army",
                    d.name
                )));
            }
        }
        if !ship && !world.passable(at) {
            return Err(LoadError::invalid(format!(
                "division {:?} starts in an impassable province",
                d.name
            )));
        }
        if !ship && world.initial_control[at.index()] != Some(faction) {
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
    no_one_starts_beaten(world)?;
    Ok(policies)
}

/// 사단도 생산 시설도 없이 시작하는 진영은 이미 진 것이다(rules.md §10). 군함은 세지 않는다.
fn no_one_starts_beaten(world: &World) -> Result<(), LoadError> {
    for (index, faction) in world.factions.iter().enumerate() {
        let id = FactionId::from_index(index);
        let mut own = world.provinces.iter().zip(&world.initial_control);
        let on_land = |d: &InitialDivision| !world.is_sea(d.location);
        let mut own_units = world.initial_divisions.iter().filter(|d| d.faction == id);
        let armed = own_units.any(on_land);
        if !armed && !own.any(|(p, &held)| held == Some(id) && p.factory > 0) {
            return Err(LoadError::invalid(format!(
                "faction {:?} starts with neither a division nor a factory",
                faction.key
            )));
        }
    }
    Ok(())
}

/// 진영이 처음에 통제하는 프로빈스를 정한다. 한 프로빈스는 한 진영에게 한 번만 줄 수
/// 있고, 들어갈 수 없는 칸은 줄 수 없다.
fn assign_territory(
    world: &mut World,
    provinces: &Keys,
    f: &FactionFile,
    id: FactionId,
) -> Result<(), LoadError> {
    // 땅이 없는 진영은 할 것이 없다.
    if f.provinces.is_empty() {
        return Err(LoadError::invalid(format!(
            "faction {:?} controls no province at the start",
            f.id
        )));
    }
    for key in &f.provinces {
        let p = provinces.get(key).ok_or_else(|| {
            LoadError::invalid(format!("faction {:?}: unknown province {key:?}", f.id))
        })?;
        give(world, f, id, ProvinceId::from_index(p))?;
    }
    Ok(())
}

fn give(world: &mut World, f: &FactionFile, id: FactionId, p: ProvinceId) -> Result<(), LoadError> {
    let key = &world.province(p).key;
    // 아무도 들어가지 못하는 칸은 주인이 있어도 쓸 데가 없다.
    if !world.passable(p) {
        return Err(LoadError::invalid(format!(
            "faction {:?}: province {key:?} must be passable",
            f.id
        )));
    }
    match world.initial_control[p.index()] {
        None => {}
        Some(owner) if owner == id => {
            return Err(LoadError::invalid(format!(
                "faction {:?}: province {key:?} is listed twice",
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
