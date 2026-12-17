//! 참모의 기억을 바이트로 쓰고 되읽는다.
//!
//! 브라우저가 판과 진영마다 저장해 두었다가 새로고침한 다음에 되읽는다. 방식은 코어의 정규 인코딩과
//! 같다([`sim::codec`]). 저장소의 내용은 믿을 수 없으므로, 되읽은 번호가 지도 안의 것인지까지 본다.

use alloc::collections::VecDeque;
use alloc::vec::Vec;

use sim::{
    ArmyId, Command, DecodeError, Decoder, DivisionId, Encoder, FactionId, ProvinceId, UnitTypeId,
};

use crate::army::{Army, Stance, Wait};
use crate::desk::Desk;
use crate::division::{Assignment, Division};
use crate::map::Map;
use crate::objectives::{Enemy, Mission};

/// 맨 앞의 네 글자.
const MAGIC: [u8; 4] = *b"STAF";
/// 저장 형식의 번호. 모양이 바뀌면 올린다. 다른 번호로 쓴 것은 읽지 않는다.
const FORMAT: u32 = 1;

type Result<T> = core::result::Result<T, DecodeError>;

/// 저장했던 것.
pub(crate) struct Saved {
    pub desk: Desk,
    pub decided: Option<Desk>,
    pub postings: Vec<sim::Order>,
    pub sent: Vec<DivisionId>,
}

pub(crate) fn save(
    map: &Map,
    desk: &Desk,
    decided: Option<&Desk>,
    postings: &[sim::Order],
    sent: &[DivisionId],
) -> Vec<u8> {
    let mut e = Encoder::new();
    for byte in MAGIC {
        e.u8(byte);
    }
    e.u32(FORMAT);
    e.hash(&map.data_hash);
    e.u8(desk.faction.get());
    write_desk(&mut e, desk);
    e.bool(decided.is_some());
    if let Some(decided) = decided {
        write_desk(&mut e, decided);
    }
    write_all(&mut e, postings, |e, order| {
        let command = Command {
            faction: desk.faction,
            order: order.clone(),
        };
        command.encode(e);
    });
    write_all(&mut e, sent, |e, id| e.u32(id.0));
    e.into_bytes()
}

pub(crate) fn load(map: &Map, faction: FactionId, bytes: &[u8]) -> Result<Saved> {
    let mut d = Decoder::new(bytes);
    for byte in MAGIC {
        if d.u8()? != byte {
            return Err(DecodeError::Invalid("staff memory"));
        }
    }
    let format = d.u32()?;
    if format != FORMAT {
        return Err(DecodeError::UnknownFormat(format));
    }
    if d.hash()? != map.data_hash {
        return Err(DecodeError::Invalid("map of the staff memory"));
    }
    if FactionId::new(d.u8()?) != Some(faction) || faction.index() >= map.capitals.len() {
        return Err(DecodeError::Invalid("faction of the staff memory"));
    }
    let desk = read_desk(&mut d, map, faction)?;
    let decided = match d.bool()? {
        true => Some(read_desk(&mut d, map, faction)?),
        false => None,
    };
    let postings = read_all(
        &mut d,
        Command::MIN_BYTES,
        |d| Ok(Command::decode(d)?.order),
    )?;
    let sent = read_all(&mut d, 4, |d| Ok(DivisionId(d.u32()?)))?;
    d.finish()?;
    Ok(Saved {
        desk,
        decided,
        postings,
        sent,
    })
}

// ---- 한 값씩 ----

fn write_all<T>(e: &mut Encoder, items: &[T], mut write: impl FnMut(&mut Encoder, &T)) {
    e.write_len(items.len());
    for item in items {
        write(e, item);
    }
}

fn read_all<'a, T>(
    d: &mut Decoder<'a>,
    min_size: usize,
    mut read: impl FnMut(&mut Decoder<'a>) -> Result<T>,
) -> Result<Vec<T>> {
    (0..d.read_len(min_size)?).map(|_| read(d)).collect()
}

/// 번호는 1부터라 0을 "없음"으로 쓴다.
fn write_army_id(e: &mut Encoder, id: Option<ArmyId>) {
    e.u32(id.map_or(0, |id| id.0));
}

fn read_army_id(d: &mut Decoder<'_>) -> Result<Option<ArmyId>> {
    let id = d.u32()?;
    Ok((id != 0).then_some(ArmyId(id)))
}

fn write_place(e: &mut Encoder, p: Option<ProvinceId>) {
    e.bool(p.is_some());
    e.u32(p.map_or(0, |p| p.0));
}

fn read_place(d: &mut Decoder<'_>, map: &Map) -> Result<Option<ProvinceId>> {
    let some = d.bool()?;
    let p = read_province(d, map)?;
    Ok(some.then_some(p))
}

fn read_province(d: &mut Decoder<'_>, map: &Map) -> Result<ProvinceId> {
    let p = ProvinceId(d.u32()?);
    if p.index() >= map.provinces.len() {
        return Err(DecodeError::Invalid("province of the staff memory"));
    }
    Ok(p)
}

fn write_line(e: &mut Encoder, line: &[ProvinceId]) {
    write_all(e, line, |e, p| e.u32(p.0));
}

fn read_line(d: &mut Decoder<'_>, map: &Map) -> Result<Vec<ProvinceId>> {
    read_all(d, 4, |d| read_province(d, map))
}

fn write_shares(e: &mut Encoder, shares: &[(ProvinceId, ArmyId)]) {
    write_all(e, shares, |e, (p, corps)| {
        e.u32(p.0);
        e.u32(corps.0);
    });
}

fn read_shares(d: &mut Decoder<'_>, map: &Map) -> Result<Vec<(ProvinceId, ArmyId)>> {
    read_all(d, 8, |d| Ok((read_province(d, map)?, ArmyId(d.u32()?))))
}

// ---- 책상 ----

fn write_desk(e: &mut Encoder, desk: &Desk) {
    let Desk {
        faction: _, // 머리에 한 번 적는다
        tick,
        control,
        enemies,
        divisions,
        armies,
        founding,
    } = desk;
    e.bool(tick.is_some());
    e.u64(tick.unwrap_or(0));
    write_all(e, control, |e, f| e.u8(f.map_or(0, FactionId::get)));
    write_all(e, enemies, |e, enemy| {
        e.u32(enemy.location.0);
        e.bool(enemy.retreating);
    });
    write_all(e, divisions, write_division);
    write_all(e, armies, write_army);
    e.u32(*founding);
}

fn read_desk(d: &mut Decoder<'_>, map: &Map, faction: FactionId) -> Result<Desk> {
    let seen = d.bool()?;
    let tick = d.u64()?;
    let desk = Desk {
        faction,
        tick: seen.then_some(tick),
        control: read_all(d, 1, |d| Ok(FactionId::new(d.u8()?)))?,
        enemies: read_all(d, 5, |d| {
            Ok(Enemy {
                location: read_province(d, map)?,
                retreating: d.bool()?,
            })
        })?,
        divisions: read_all(d, 1, |d| read_division(d, map))?,
        armies: read_all(d, 1, |d| read_army(d, map))?,
        founding: d.u32()?,
    };
    let provinces = if seen { map.provinces.len() } else { 0 };
    let known = |f: &FactionId| f.index() < map.capitals.len();
    let sound = desk.control.len() == provinces
        && desk.control.iter().flatten().all(known)
        && desk.divisions.is_sorted_by(|a, b| a.id < b.id)
        && desk.armies.is_sorted_by(|a, b| a.id < b.id)
        && (seen || (desk.divisions.is_empty() && desk.armies.is_empty()));
    if !sound {
        return Err(DecodeError::Invalid("staff memory"));
    }
    Ok(desk)
}

fn write_division(e: &mut Encoder, division: &Division) {
    let Division {
        id,
        unit_type,
        location,
        strength,
        org,
        retreating,
        progress,
        entered_from,
        corps,
        path,
        waypoints,
        post,
        assignment,
    } = division;
    e.u32(id.0);
    e.u16(unit_type.0);
    e.u32(location.0);
    e.i32(*strength);
    e.i32(*org);
    e.bool(*retreating);
    e.i64(*progress);
    write_place(e, *entered_from);
    write_army_id(e, *corps);
    e.write_len(path.len());
    for p in path {
        e.u32(p.0);
    }
    write_line(e, waypoints);
    write_place(e, *post);
    e.u8(match assignment {
        Assignment::Idle => 0,
        Assignment::Manual => 1,
        Assignment::Hold => 2,
        Assignment::Rally => 3,
        Assignment::Occupy => 4,
        Assignment::Recovering => 5,
        Assignment::Withdraw => 6,
    });
}

fn read_division(d: &mut Decoder<'_>, map: &Map) -> Result<Division> {
    Ok(Division {
        id: DivisionId(d.u32()?),
        unit_type: {
            let unit = UnitTypeId(d.u16()?);
            if unit.index() >= map.unit_types.len() {
                return Err(DecodeError::Invalid("unit type of the staff memory"));
            }
            unit
        },
        location: read_province(d, map)?,
        strength: d.i32()?,
        org: d.i32()?,
        retreating: d.bool()?,
        progress: d.i64()?,
        entered_from: read_place(d, map)?,
        corps: read_army_id(d)?,
        path: VecDeque::from(read_line(d, map)?),
        waypoints: read_line(d, map)?,
        post: read_place(d, map)?,
        assignment: match d.u8()? {
            0 => Assignment::Idle,
            1 => Assignment::Manual,
            2 => Assignment::Hold,
            3 => Assignment::Rally,
            4 => Assignment::Occupy,
            5 => Assignment::Recovering,
            6 => Assignment::Withdraw,
            _ => return Err(DecodeError::Invalid("assignment")),
        },
    })
}

fn write_army(e: &mut Encoder, army: &Army) {
    let Army {
        id,
        name,
        field,
        dissolved,
        parent,
        stance,
        redeploy,
        last_order_id,
        order_ids,
        queue,
        running,
        wait,
        destination,
        waypoints,
        pins,
        sectors,
        sweep_lost,
    } = army;
    e.u32(id.0);
    e.str(name);
    e.bool(*field);
    e.bool(*dissolved);
    write_army_id(e, *parent);
    e.u8(match stance {
        Stance::Cautious => 0,
        Stance::Balanced => 1,
        Stance::Aggressive => 2,
    });
    e.bool(*redeploy);
    e.u64(*last_order_id);
    write_all(e, order_ids, |e, id| e.u64(*id));
    write_all(e, queue, write_mission);
    e.bool(*running);
    e.u8(match wait {
        None => 0,
        Some(Wait::Start) => 1,
        Some(Wait::Paused) => 2,
        Some(Wait::Failed) => 3,
        Some(Wait::NoPath) => 4,
        Some(Wait::NoDivisions) => 5,
        Some(Wait::Partial) => 6,
        Some(Wait::Recovering) => 7,
        Some(Wait::NoTargets) => 8,
    });
    write_place(e, *destination);
    write_line(e, waypoints);
    write_shares(e, pins);
    write_shares(e, sectors);
    e.bool(*sweep_lost);
}

fn read_army(d: &mut Decoder<'_>, map: &Map) -> Result<Army> {
    let army = Army {
        id: ArmyId(d.u32()?),
        name: d.str()?,
        field: d.bool()?,
        dissolved: d.bool()?,
        parent: read_army_id(d)?,
        stance: match d.u8()? {
            0 => Stance::Cautious,
            1 => Stance::Balanced,
            2 => Stance::Aggressive,
            _ => return Err(DecodeError::Invalid("stance")),
        },
        redeploy: d.bool()?,
        last_order_id: d.u64()?,
        order_ids: read_all(d, 8, |d| d.u64())?,
        queue: read_all(d, 1, |d| read_mission(d, map))?,
        running: d.bool()?,
        wait: match d.u8()? {
            0 => None,
            1 => Some(Wait::Start),
            2 => Some(Wait::Paused),
            3 => Some(Wait::Failed),
            4 => Some(Wait::NoPath),
            5 => Some(Wait::NoDivisions),
            6 => Some(Wait::Partial),
            7 => Some(Wait::Recovering),
            8 => Some(Wait::NoTargets),
            _ => return Err(DecodeError::Invalid("wait")),
        },
        destination: read_place(d, map)?,
        waypoints: read_line(d, map)?,
        pins: read_shares(d, map)?,
        sectors: read_shares(d, map)?,
        sweep_lost: d.bool()?,
    };
    // 실행 중인 조직에는 작전이 있고, 명령마다 번호가 있다.
    if army.order_ids.len() != army.queue.len() || (army.running && army.queue.is_empty()) {
        return Err(DecodeError::Invalid("orders of the staff memory"));
    }
    Ok(army)
}

fn write_mission(e: &mut Encoder, mission: &Mission) {
    match mission {
        Mission::Front(edges) => {
            e.u8(1);
            write_all(e, edges, |e, (ours, hostile)| {
                e.u32(ours.0);
                e.u32(hostile.0);
            });
        }
        Mission::Occupy(area) => {
            e.u8(2);
            write_line(e, area);
        }
        Mission::Sweep { territory, targets } => {
            e.u8(3);
            write_line(e, territory);
            write_line(e, targets);
        }
        Mission::Pocket(area) => {
            e.u8(4);
            write_line(e, area);
        }
        Mission::Mainland(area) => {
            e.u8(5);
            write_line(e, area);
        }
        Mission::Breached => e.u8(6),
    }
}

fn read_mission(d: &mut Decoder<'_>, map: &Map) -> Result<Mission> {
    Ok(match d.u8()? {
        1 => Mission::Front(read_all(d, 8, |d| {
            Ok((read_province(d, map)?, read_province(d, map)?))
        })?),
        2 => Mission::Occupy(read_line(d, map)?),
        3 => Mission::Sweep {
            territory: read_line(d, map)?,
            targets: read_line(d, map)?,
        },
        4 => Mission::Pocket(read_line(d, map)?),
        5 => Mission::Mainland(read_line(d, map)?),
        6 => Mission::Breached,
        _ => return Err(DecodeError::Invalid("mission")),
    })
}
