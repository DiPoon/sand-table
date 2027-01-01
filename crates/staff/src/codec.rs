//! 맡겨 둘 계획([`Plans`])을 바이트로 쓰고 되읽는다.
//!
//! 서버는 이 바이트를 읽지 않고 맡아 두었다가 다시 접속한 브라우저에 돌려준다. 방식은 코어의 정규 인코딩과 같다
//! ([`sim::codec`]). 다른 브라우저가 올린 것일 수도 있으므로, 되읽은 번호가 지도 안의 것인지까지 본다.
//!
//! 옛 형식은 읽지 않는다. 대개 `SIM_VERSION`이 함께 올라 서버가 그 판의 기록을 열지 않으므로, 옛 계획은 지금 하는 판의 것일 수 없다.
//! 예외가 하나 있다: 23은 22를 읽는다([`ALONE`]). 그보다 앞의 것은 읽지 않는다. 9까지는 브라우저가
//! 참모의 기억을 통째로 저장하던 것이다.

use alloc::string::String;
use alloc::vec::Vec;

use sim::{
    ArmyId, DecodeError, Decoder, DivisionId, Encoder, FactionId, ProvinceId, Stance, UnitTypeId,
    WorkId,
};

use crate::army::{AfterRally, Army, Ending, Wait};
use crate::chase::{Chase, Waits};
use crate::escort::Escort;
use crate::fleets::{Fleet, Fleets};
use crate::map::Map;
use crate::objectives::{Against, Coast, Mission};
use crate::plans::{Deferred, March, Plans, Waiting};
use crate::production::{
    Cancelled, GivenUp, Line, Phase, ProductionList, RefusedLink, RefusedRelief, ShutWater,
    Task as Job, Wishes,
};
use crate::watch::{Outmatched, Sighted, Sortie, Watch};

/// 맨 앞의 네 글자.
const MAGIC: [u8; 4] = *b"STAF";
/// 형식의 번호. 모양이 바뀌면 올리고 견본(`testdata/staff-plans.txt`)을 바꾼다. 올리지 않으면 검사가 실패한다. 다른 번호로 쓴 것은 읽지
/// 않는다.
///
/// 20부터 군단의 성향은 플레이어가 고른 것이 아니라, 사단의 자리를 나눌 때 앉아 있던 군단장의 것이다. 돌아왔을 때 다른 성향의 사람이
/// 앉아 있으면 자리를 다시 나눈다. 21부터 바다의 집결이 부르지 않는 사단([`Army::uncalled`])과, 그때까지 본 가장 큰 사단 번호, 적
/// 군함이 보여 보급을 보내지 못한 바다를 적는다. 22부터 야전군의 구간([`Army::sectors`])과 그것을 나눈 줄을 적는다: 다음에 나눌 때
/// 군단이 맡던 차례를 잇는다.
/// 23부터 넘겨주며 군함을 잃고 기다리는 사단([`Fleets::unguarded`])을 적는다.
const FORMAT: u32 = 23;
/// 이 번호로 쓴 것도 읽는다. 23은 `SIM_VERSION`을 그대로 둔 채 올라서, 서버가 22로 두던 판을 계속 연다. 읽지 않으면 하던 판의 작전이
/// 모두 비워진다. 더해진 것은 혼자 맡은 나라에는 없던 일의 목록 하나뿐이라, 비어 있는 것으로 읽으면 뜻이 같다.
///
/// `SIM_VERSION`을 올리면 그런 판이 없어지므로, 이 상수와 [`read_fleets`]의 갈래와 `tests/format22.rs`와 `testdata/staff-22`를 함께
/// 지운다. 그 전에 [`FORMAT`]을 또 올리는 사람은 22와 23을 이어서 읽을지 여기서 정한다.
const ALONE: u32 = 22;

type Result<T> = core::result::Result<T, DecodeError>;

pub(crate) fn write(map: &Map, faction: FactionId, plans: &Plans) -> Vec<u8> {
    let Plans {
        tick,
        armies,
        fleets,
        left,
        owners,
        marches,
        waiting,
        newest,
        deferred,
        wishes,
    } = plans;
    let mut e = Encoder::new();
    for byte in MAGIC {
        e.u8(byte);
    }
    e.u32(FORMAT);
    e.hash(&map.data_hash);
    e.u8(faction.get());
    e.u64(*tick);
    write_all(&mut e, armies, write_army);
    write_fleets(&mut e, fleets);
    write_all(&mut e, left, |e, (army, cells)| {
        e.u32(army.0);
        write_line(e, cells);
    });
    e.bool(owners.is_some());
    if let Some(owners) = owners {
        e.hash(owners);
    }
    write_all(&mut e, marches, |e, march| {
        let March {
            division,
            goals,
            landing,
        } = march;
        e.u32(division.0);
        write_line(e, goals);
        e.bool(*landing);
    });
    write_all(&mut e, waiting, |e, waiting| {
        let Waiting {
            division,
            seen,
            before,
        } = waiting;
        e.u32(division.0);
        write_place(e, *seen);
        write_place(e, *before);
    });
    e.u32(newest.map_or(0, |id| id.0)); // 번호는 1부터다
    write_all(&mut e, deferred, |e, deferred| {
        let Deferred {
            division,
            from,
            to,
            held,
        } = deferred;
        e.u32(division.0);
        for place in [from, to, held] {
            e.u32(place.0);
        }
    });
    write_wishes(&mut e, wishes);
    e.into_bytes()
}

pub(crate) fn read(map: &Map, faction: FactionId, bytes: &[u8]) -> Result<Plans> {
    let mut d = Decoder::new(bytes);
    for byte in MAGIC {
        if d.u8()? != byte {
            return Err(DecodeError::Invalid("staff plans"));
        }
    }
    let format = d.u32()?;
    if ![ALONE, FORMAT].contains(&format) {
        return Err(DecodeError::UnknownFormat(format));
    }
    if d.hash()? != map.data_hash {
        return Err(DecodeError::Invalid("map of the staff plans"));
    }
    if FactionId::new(d.u8()?) != Some(faction) || faction.index() >= map.factions {
        return Err(DecodeError::Invalid("faction of the staff plans"));
    }
    let plans = Plans {
        tick: d.u64()?,
        armies: read_all(&mut d, 1, |d| read_army(d, map, faction))?,
        fleets: read_fleets(&mut d, map, format)?,
        left: read_all(&mut d, 8, |d| Ok((ArmyId(d.u32()?), read_line(d, map)?)))?,
        owners: d.bool()?.then(|| d.hash()).transpose()?,
        marches: read_all(&mut d, 9, |d| {
            Ok(March {
                division: DivisionId(d.u32()?),
                goals: read_line(d, map)?,
                landing: d.bool()?,
            })
        })?,
        waiting: read_all(&mut d, 14, |d| {
            Ok(Waiting {
                division: DivisionId(d.u32()?),
                seen: read_place(d, map)?,
                before: read_place(d, map)?,
            })
        })?,
        newest: Some(d.u32()?).filter(|&id| id != 0).map(DivisionId),
        deferred: read_all(&mut d, 16, |d| {
            Ok(Deferred {
                division: DivisionId(d.u32()?),
                from: read_province(d, map)?,
                to: read_province(d, map)?,
                held: read_province(d, map)?,
            })
        })?,
        wishes: read_wishes(&mut d, map)?,
    };
    d.finish()?;
    // 번호로 찾아 쓰는 것은 번호 순이어야 하고, 직접 이동에는 갈 곳이 있어야 한다.
    let sound = plans.armies.is_sorted_by(|a, b| a.id < b.id)
        && plans.marches.is_sorted_by(|a, b| a.division < b.division)
        && plans.marches.iter().all(|m| !m.goals.is_empty())
        && plans.waiting.is_sorted_by(|a, b| a.division < b.division)
        && plans.deferred.is_sorted_by(|a, b| a.division < b.division);
    sound
        .then_some(plans)
        .ok_or(DecodeError::Invalid("staff plans"))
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
        return Err(DecodeError::Invalid("province of the staff plans"));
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

// ---- 함대 ----

fn write_fleets(e: &mut Encoder, fleets: &Fleets) {
    let Fleets {
        list,
        chases,
        escorts,
        unguarded,
        broken: _,  // 깨진 뷰에만 알린다
        landed: _,  // 끝난 뷰에만 알린다
        sighted: _, // 다음 뷰까지만 쓴다
        newest,
    } = fleets;
    write_all(e, list, |e, fleet| {
        let Fleet {
            number,
            ships,
            watch,
        } = fleet;
        e.u32(*number);
        write_all(e, ships, |e, ship| e.u32(ship.0));
        e.bool(watch.is_some());
        if let Some(watch) = watch {
            write_watch(e, watch);
        }
    });
    write_all(e, chases, |e, chase| {
        let Chase {
            ships,
            prey,
            at,
            waits,
        } = chase;
        write_all(e, ships, |e, ship| e.u32(ship.0));
        write_all(e, prey, |e, ship| e.u32(ship.0));
        write_place(e, Some(*at));
        e.bool(waits.is_some());
        if let Some(Waits { since, beaten }) = waits {
            e.u64(*since);
            e.bool(*beaten);
        }
    });
    write_all(e, escorts, |e, escort| {
        let Escort {
            ships,
            troops,
            gather,
            waters,
            to,
            sailing,
        } = escort;
        write_all(e, ships, |e, ship| e.u32(ship.0));
        write_all(e, troops, |e, id| e.u32(id.0));
        for place in [gather, waters, to] {
            write_place(e, Some(*place));
        }
        e.bool(*sailing);
    });
    write_all(e, unguarded, |e, id| e.u32(id.0));
    e.u32(newest.map_or(0, |id| id.0)); // 번호는 1부터다
}

fn read_fleets(d: &mut Decoder<'_>, map: &Map, format: u32) -> Result<Fleets> {
    let list = read_all(d, 9, |d| {
        Ok(Fleet {
            number: d.u32()?,
            ships: read_all(d, 4, |d| Ok(DivisionId(d.u32()?)))?,
            watch: d.bool()?.then(|| read_watch(d, map)).transpose()?,
        })
    })?;
    let chases = read_all(d, 15, |d| {
        Ok(Chase {
            ships: read_all(d, 4, |d| Ok(DivisionId(d.u32()?)))?,
            prey: read_all(d, 4, |d| Ok(DivisionId(d.u32()?)))?,
            at: read_place(d, map)?
                .filter(|&p| map.is_sea(p))
                .ok_or(DecodeError::Invalid("chases of the staff plans"))?,
            waits: d.bool()?.then(|| read_waits(d)).transpose()?,
        })
    })?;
    check_chases(&chases)?;
    let escorts = read_all(d, 21, |d| {
        let ships = read_all(d, 4, |d| Ok(DivisionId(d.u32()?)))?;
        let troops = read_all(d, 4, |d| Ok(DivisionId(d.u32()?)))?;
        let mut place = || {
            let place = read_place(d, map)?;
            place.ok_or(DecodeError::Invalid("escorts of the staff plans"))
        };
        Ok(Escort {
            ships,
            troops,
            gather: place()?,
            waters: place()?,
            to: place()?,
            sailing: d.bool()?,
        })
    })?;
    check_escorts(map, &escorts, &chases)?;
    let unguarded = match format {
        ALONE => Vec::new(),
        _ => read_all(d, 4, |d| Ok(DivisionId(d.u32()?)))?,
    };
    if !unguarded.is_sorted_by(|a, b| a < b) {
        return Err(DecodeError::Invalid("waiting divisions of the staff plans"));
    }
    let newest = d.u32()?;
    let mut ships: Vec<_> = list.iter().flat_map(|fleet| &fleet.ships).collect();
    let count = ships.len();
    ships.sort_unstable();
    ships.dedup();
    let sound = list.is_sorted_by(|a, b| a.number < b.number)
        && list.iter().all(|fleet| {
            (1..=Fleet::MAX).contains(&fleet.number)
                && !fleet.ships.is_empty()
                && fleet.ships.is_sorted()
        })
        && ships.len() == count; // 군함은 함대 하나에만 든다
    if !sound {
        return Err(DecodeError::Invalid("fleets of the staff plans"));
    }
    Ok(Fleets {
        list,
        chases,
        escorts,
        unguarded,
        broken: Vec::new(),
        landed: Vec::new(),
        sighted: Vec::new(),
        newest: (newest != 0).then_some(DivisionId(newest)),
    })
}

/// 군함은 하나도 없을 수 있다: 플레이어가 모두 다른 데로 보내고 아직 다음 뷰를 보지 않았다.
fn check_escorts(map: &Map, escorts: &[Escort], chases: &[Chase]) -> Result<()> {
    let in_order = |ids: &[DivisionId]| ids.is_sorted_by(|a, b| a < b);
    let ships = escorts.iter().flat_map(|escort| &escort.ships);
    let troops = escorts.iter().flat_map(|escort| &escort.troops);
    let chasing = chases.iter().flat_map(|chase| &chase.ships);
    let mut all: Vec<_> = ships.chain(troops).chain(chasing).collect();
    let count = all.len();
    all.sort_unstable();
    all.dedup();
    let sound = escorts.iter().all(|escort| {
        in_order(&escort.ships)
            && in_order(&escort.troops)
            && !escort.troops.is_empty()
            && map.is_sea(escort.waters)
            && !map.is_sea(escort.to)
    }) && escorts.is_sorted_by(|a, b| a.troops < b.troops)
        && all.len() == count; // 저마다 하나에만 든다
    if sound {
        Ok(())
    } else {
        Err(DecodeError::Invalid("escorts of the staff plans"))
    }
}

fn read_waits(d: &mut Decoder<'_>) -> Result<Waits> {
    Ok(Waits {
        since: d.u64()?,
        beaten: d.bool()?,
    })
}

fn check_chases(chases: &[Chase]) -> Result<()> {
    let in_order = |ids: &[DivisionId]| !ids.is_empty() && ids.is_sorted_by(|a, b| a < b);
    let mut ships: Vec<_> = chases.iter().flat_map(|chase| &chase.ships).collect();
    let count = ships.len();
    ships.sort_unstable();
    ships.dedup();
    let sound = chases
        .iter()
        .all(|chase| in_order(&chase.ships) && in_order(&chase.prey))
        && chases.is_sorted_by(|a, b| a.ships < b.ships)
        && ships.len() == count; // 군함은 쫓기 하나에만 든다
    if sound {
        Ok(())
    } else {
        Err(DecodeError::Invalid("chases of the staff plans"))
    }
}

fn write_watch(e: &mut Encoder, watch: &Watch) {
    let Watch {
        home,
        out,
        resting,
        outmatched,
        ordered,
        bound,
        berths,
        sighted,
    } = watch;
    write_place(e, Some(*home));
    e.bool(out.is_some());
    if let Some(sortie) = out {
        let Sortie {
            at,
            transport,
            quiet,
        } = sortie;
        write_place(e, Some(*at));
        e.u32(transport.map_or(0, |id| id.0));
        e.bool(quiet.is_some());
        e.u64(quiet.unwrap_or(0));
    }
    write_all(e, resting, |e, ship| e.u32(ship.0));
    write_all(e, outmatched, |e, o| {
        let Outmatched {
            at,
            by,
            might,
            since,
        } = o;
        write_place(e, Some(*at));
        write_place(e, Some(*by));
        e.i64(*might);
        e.u64(*since);
    });
    e.bool(*ordered);
    write_place(e, *bound);
    write_all(e, berths, |e, (ship, to)| {
        e.u32(ship.0);
        write_place(e, Some(*to));
    });
    write_all(e, sighted, |e, s| {
        let Sighted { at, might, since } = s;
        write_place(e, Some(*at));
        e.i64(*might);
        e.u64(*since);
    });
}

fn read_watch(d: &mut Decoder<'_>, map: &Map) -> Result<Watch> {
    // 바다가 아닌 칸으로는 군함이 가지 못한다.
    let sea = |place: Option<ProvinceId>| {
        let sea = place.filter(|&p| map.is_sea(p));
        sea.ok_or(DecodeError::Invalid("watch of the staff plans"))
    };
    let home = sea(read_place(d, map)?)?;
    let out = if d.bool()? {
        let at = sea(read_place(d, map)?)?;
        let transport = d.u32()?;
        let quiet = (d.bool()?, d.u64()?);
        Some(Sortie {
            at,
            transport: (transport != 0).then_some(DivisionId(transport)),
            quiet: quiet.0.then_some(quiet.1),
        })
    } else {
        None
    };
    let resting = read_all(d, 4, |d| Ok(DivisionId(d.u32()?)))?;
    let outmatched = read_all(d, 18, |d| {
        Ok(Outmatched {
            at: sea(read_place(d, map)?)?,
            by: sea(read_place(d, map)?)?,
            might: d.i64()?,
            since: d.u64()?,
        })
    })?;
    let ordered = d.bool()?;
    let bound = read_place(d, map)?;
    let berths = read_all(d, 5, |d| {
        Ok((DivisionId(d.u32()?), sea(read_place(d, map)?)?))
    })?;
    let sighted = read_all(d, 17, |d| {
        Ok(Sighted {
            at: sea(read_place(d, map)?)?,
            might: d.i64()?,
            since: d.u64()?,
        })
    })?;
    let in_order = resting.is_sorted_by(|a, b| a < b)
        && outmatched.is_sorted_by(|a, b| a.at < b.at)
        && berths.is_sorted_by(|a, b| a.0 < b.0)
        && sighted.is_sorted_by(|a, b| a.at < b.at);
    if !in_order {
        return Err(DecodeError::Invalid("watch of the staff plans"));
    }
    Ok(Watch {
        home,
        out,
        resting,
        outmatched,
        ordered,
        bound,
        berths,
        sighted,
    })
}

// ---- 조직 ----

fn write_army(e: &mut Encoder, army: &Army) {
    let Army {
        id,
        name: _,  // 군단은 뷰에 있고 야전군은 번호에서 나온다
        field: _, // 번호에서 나온다
        dissolved,
        founded,
        parent,
        stance,
        redeploy: _,
        last_order_id,
        order_ids,
        queue,
        running,
        wait,
        destination,
        after_rally,
        waypoints,
        uncalled,
        lies_at,
        pins,
        sectors,
        line,
        sweep_lost,
        gathered,
        ended,
    } = army;
    e.u32(id.0);
    e.bool(*dissolved);
    e.u64(founded.unwrap_or(0));
    write_army_id(e, *parent);
    e.u8(match stance {
        Stance::Cautious => 0,
        Stance::Balanced => 1,
        Stance::Aggressive => 2,
    });
    e.u64(*last_order_id);
    write_all(e, order_ids, |e, id| e.u64(*id));
    write_all(e, queue, write_mission);
    e.bool(*running);
    e.u8(match wait {
        Some(Wait::Start) => 1,
        Some(Wait::Paused) => 2,
        Some(Wait::Failed) => 3,
        // 나머지는 뷰를 보고 다시 안다.
        _ => 0,
    });
    write_place(e, *destination);
    e.u8(match after_rally {
        AfterRally::Resume => 0,
        AfterRally::Start => 1,
        AfterRally::Stopped => 2,
    });
    write_line(e, waypoints);
    e.bool(uncalled.is_some());
    write_all(e, uncalled.as_deref().unwrap_or_default(), |e, id| {
        e.u32(id.0);
    });
    write_place(e, *lies_at);
    write_shares(e, pins);
    write_shares(e, sectors);
    write_shares(e, line);
    e.bool(*sweep_lost);
    e.bool(*gathered);
    e.bool(ended.is_some());
    if let Some((order_id, why)) = ended {
        e.u64(*order_id);
        e.u8(match why {
            Ending::Front => 0,
            Ending::Destroy => 1,
        });
    }
}

fn read_army(d: &mut Decoder<'_>, map: &Map, faction: FactionId) -> Result<Army> {
    let id = ArmyId(d.u32()?);
    let mut army = match Army::nth_field(id) {
        Some(nth) if nth < Army::MAX_CORPS => Army::field_army(nth),
        Some(_) => return Err(DecodeError::Invalid("field army of the staff plans")),
        None => Army::corps(id, String::new()),
    };
    army.dissolved = d.bool()?;
    let founded = d.u64()?;
    army.founded = (!army.field).then_some(founded);
    army.parent = read_army_id(d)?;
    army.stance = match d.u8()? {
        0 => Stance::Cautious,
        1 => Stance::Balanced,
        2 => Stance::Aggressive,
        _ => return Err(DecodeError::Invalid("stance")),
    };
    army.last_order_id = d.u64()?;
    army.order_ids = read_all(d, 8, |d| d.u64())?;
    army.queue = read_all(d, 1, |d| read_mission(d, map, faction))?;
    army.running = d.bool()?;
    army.wait = match d.u8()? {
        0 => None,
        1 => Some(Wait::Start),
        2 => Some(Wait::Paused),
        3 => Some(Wait::Failed),
        _ => return Err(DecodeError::Invalid("wait")),
    };
    army.destination = read_place(d, map)?;
    army.after_rally = match d.u8()? {
        0 => AfterRally::Resume,
        1 => AfterRally::Start,
        2 => AfterRally::Stopped,
        _ => return Err(DecodeError::Invalid("after the rally")),
    };
    army.waypoints = read_line(d, map)?;
    let at_sea = d.bool()?;
    let uncalled = read_all(d, 4, |d| Ok(DivisionId(d.u32()?)))?;
    army.lies_at = read_place(d, map)?;
    // 바다에 모이거나 모여서 기다리는 조직에만 있고, 번호로 찾으므로 번호 순이다.
    let lies = army.lies_at.is_some();
    let possible = match at_sea {
        true => army.destination.is_some() != lies && uncalled.is_sorted_by(|a, b| a < b),
        false => uncalled.is_empty() && !lies,
    };
    if !possible {
        return Err(DecodeError::Invalid("rally of the staff plans"));
    }
    army.uncalled = at_sea.then_some(uncalled);
    army.pins = read_shares(d, map)?;
    army.sectors = read_shares(d, map)?;
    army.line = read_shares(d, map)?;
    army.sweep_lost = d.bool()?;
    army.gathered = d.bool()?;
    if d.bool()? {
        let order_id = d.u64()?;
        let why = match d.u8()? {
            0 => Ending::Front,
            1 => Ending::Destroy,
            _ => return Err(DecodeError::Invalid("end of an operation")),
        };
        army.ended = Some((order_id, why));
    }
    // 실행 중인 조직에는 작전이 있다.
    if army.order_ids.len() != army.queue.len() || (army.running && army.queue.is_empty()) {
        return Err(DecodeError::Invalid("orders of the staff plans"));
    }
    Ok(army)
}

fn write_nation(e: &mut Encoder, nation: Option<FactionId>) {
    e.u8(nation.map_or(0, FactionId::get));
}

/// 맡은 나라. 우리 나라나 지도에 없는 나라는 받지 않는다. `None`은 주인 없는 땅이다.
fn read_nation(d: &mut Decoder<'_>, map: &Map, faction: FactionId) -> Result<Option<FactionId>> {
    let nation = FactionId::new(d.u8()?);
    if nation.is_some_and(|f| f == faction || f.index() >= map.factions) {
        return Err(DecodeError::Invalid("nation of the staff plans"));
    }
    Ok(nation)
}

fn write_mission(e: &mut Encoder, mission: &Mission) {
    match mission {
        Mission::Front {
            against,
            edges,
            coast,
        } => {
            e.u8(1);
            e.u8(match against {
                Against::Everyone => 0,
                Against::Land { .. } => 1,
                Against::Border => 2,
                Against::Shore => 3,
            });
            if let Against::Land { nation, area } = against {
                write_nation(e, *nation);
                write_line(e, area);
            }
            write_all(e, edges, |e, (ours, hostile)| {
                e.u32(ours.0);
                e.u32(hostile.0);
            });
            let Coast { ports, near, rest } = coast;
            write_all(e, ports, |e, p| e.u32(p.0));
            write_line(e, near);
            write_line(e, rest);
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
        Mission::Pocket { nation, area } => {
            e.u8(4);
            write_nation(e, *nation);
            write_line(e, area);
        }
        Mission::Mainland { nation, area } => {
            e.u8(5);
            write_nation(e, Some(*nation));
            write_line(e, area);
        }
        Mission::Breached => e.u8(6),
    }
}

fn read_mission(d: &mut Decoder<'_>, map: &Map, faction: FactionId) -> Result<Mission> {
    Ok(match d.u8()? {
        1 => Mission::Front {
            against: match d.u8()? {
                0 => Against::Everyone,
                1 => Against::Land {
                    nation: read_nation(d, map, faction)?,
                    area: read_line(d, map)?,
                },
                2 => Against::Border,
                3 => Against::Shore,
                _ => return Err(DecodeError::Invalid("front")),
            },
            edges: read_all(d, 8, |d| read_edge(d, map))?,
            coast: Coast {
                ports: read_all(d, 4, |d| read_province(d, map))?,
                near: read_line(d, map)?,
                rest: read_line(d, map)?,
            },
        },
        2 => Mission::Occupy(read_line(d, map)?),
        3 => Mission::Sweep {
            territory: read_line(d, map)?,
            targets: read_line(d, map)?,
        },
        4 => Mission::Pocket {
            nation: read_nation(d, map, faction)?,
            area: read_line(d, map)?,
        },
        5 => Mission::Mainland {
            nation: read_nation(d, map, faction)?
                .ok_or(DecodeError::Invalid("nation of the staff plans"))?,
            area: read_line(d, map)?,
        },
        6 => Mission::Breached,
        _ => return Err(DecodeError::Invalid("mission")),
    })
}

/// 이웃한 두 칸.
fn read_edge(d: &mut Decoder<'_>, map: &Map) -> Result<(ProvinceId, ProvinceId)> {
    Ok((read_province(d, map)?, read_province(d, map)?))
}

fn write_edge(e: &mut Encoder, (a, b): &(ProvinceId, ProvinceId)) {
    e.u32(a.0);
    e.u32(b.0);
}

// ---- 자동 생산 ----

fn write_wishes(e: &mut Encoder, wishes: &Wishes) {
    let Wishes {
        list:
            ProductionList {
                lines,
                stock,
                raise,
                per_corps,
                works,
            },
        engaged,
        receivers,
        given_up,
        refused,
        unrelieved,
        cancelled,
        rally,
        favored,
        forbidden,
        shut,
        barred,
        failed,
    } = wishes;
    write_all(e, lines, |e, &(line, on)| {
        write_line_of(e, line);
        e.bool(on);
    });
    e.i64(*stock);
    e.u16(raise.0);
    e.u32(per_corps.unwrap_or(0)); // 0은 정할 수 없는 값이다
    e.write_len(*works);
    e.bool(*engaged);
    write_all(e, receivers, |e, army| e.u32(army.0));
    write_all(e, given_up, |e, what| match *what {
        GivenUp::Factory(at) => {
            e.u8(1);
            e.u32(at.0);
        }
        GivenUp::Rail(line, a, b) => {
            e.u8(2);
            write_line_of(e, line);
            e.u32(a.0);
            e.u32(b.0);
        }
        GivenUp::Corps(line, corps) => {
            e.u8(3);
            write_line_of(e, line);
            write_army_id(e, corps);
        }
    });
    write_all(e, refused, |e, RefusedLink { sides, edges }| {
        write_line(e, &sides.0);
        write_line(e, &sides.1);
        write_all(e, edges, write_edge);
    });
    write_all(e, unrelieved, |e, RefusedRelief { at, edges }| {
        e.u32(at.0);
        write_all(e, edges, write_edge);
    });
    write_all(e, cancelled, |e, work| {
        let Cancelled {
            id,
            task,
            from,
            aim,
            progress,
        } = work;
        e.u32(id.0);
        write_job(e, task);
        e.bool(from.is_some());
        if let Some(line) = *from {
            write_line_of(e, line);
        }
        for end in aim {
            write_place(e, *end);
        }
        e.i64(*progress);
    });
    write_line(e, rally);
    write_all(e, favored, |e, army| e.u32(army.0));
    write_line(e, forbidden);
    write_all(e, shut, |e, &ShutWater { at, phase, since }| {
        e.u32(at.0);
        e.u8(match phase {
            Phase::Raided => 0,
            Phase::Resting => 1,
            Phase::Trial => 2,
        });
        e.u64(since);
    });
    write_line(e, barred);
    e.bool(failed.is_some());
    e.u64(failed.unwrap_or(0));
}

fn read_wishes(d: &mut Decoder<'_>, map: &Map) -> Result<Wishes> {
    let list = ProductionList {
        lines: read_all(d, 2, |d| Ok((read_line_of(d)?, d.bool()?)))?,
        stock: d.i64()?,
        raise: UnitTypeId(d.u16()?),
        per_corps: Some(d.u32()?).filter(|&n| n > 0),
        works: usize::try_from(d.u32()?).unwrap_or(usize::MAX),
    };
    let wishes = Wishes {
        list,
        engaged: d.bool()?,
        receivers: read_all(d, 4, |d| Ok(ArmyId(d.u32()?)))?,
        given_up: read_all(d, 5, |d| {
            Ok(match d.u8()? {
                1 => GivenUp::Factory(read_province(d, map)?),
                2 => GivenUp::Rail(
                    read_line_of(d)?,
                    read_province(d, map)?,
                    read_province(d, map)?,
                ),
                3 => GivenUp::Corps(read_line_of(d)?, read_army_id(d)?),
                _ => return Err(DecodeError::Invalid("cancelled work")),
            })
        })?,
        refused: read_all(d, 12, |d| {
            Ok(RefusedLink {
                sides: (read_line(d, map)?, read_line(d, map)?),
                edges: read_all(d, 8, |d| read_edge(d, map))?,
            })
        })?,
        unrelieved: read_all(d, 8, |d| {
            Ok(RefusedRelief {
                at: read_province(d, map)?,
                edges: read_all(d, 8, |d| read_edge(d, map))?,
            })
        })?,
        cancelled: read_all(d, 29, |d| {
            Ok(Cancelled {
                id: WorkId(d.u32()?),
                task: read_job(d, map)?,
                from: match d.bool()? {
                    true => Some(read_line_of(d)?),
                    false => None,
                },
                aim: [read_place(d, map)?, read_place(d, map)?],
                progress: d.i64()?,
            })
        })?,
        rally: read_line(d, map)?,
        favored: read_all(d, 4, |d| Ok(ArmyId(d.u32()?)))?,
        forbidden: read_line(d, map)?,
        shut: read_all(d, 13, |d| {
            Ok(ShutWater {
                at: read_province(d, map)?,
                phase: match d.u8()? {
                    0 => Phase::Raided,
                    1 => Phase::Resting,
                    2 => Phase::Trial,
                    _ => return Err(DecodeError::Invalid("water of the staff plans")),
                },
                since: d.u64()?,
            })
        })?,
        barred: read_line(d, map)?,
        failed: {
            let (some, tick) = (d.bool()?, d.u64()?);
            some.then_some(tick)
        },
    };
    let sound = wishes.list.sound(map)
        && wishes.receivers.is_sorted_by(|a, b| a < b)
        && wishes.rally.is_sorted_by(|a, b| a < b)
        && wishes.favored.is_sorted_by(|a, b| a < b)
        && wishes.forbidden.is_sorted_by(|a, b| a < b)
        && wishes.shut.is_sorted_by(|a, b| a.at < b.at)
        && wishes.barred.is_sorted_by(|a, b| a < b);
    sound
        .then_some(wishes)
        .ok_or(DecodeError::Invalid("production of the staff plans"))
}

/// 목록의 줄. 번호는 [`Line::STANDARD`]의 차례다.
fn write_line_of(e: &mut Encoder, line: Line) {
    e.u8(u8::try_from(line.index()).expect("줄은 아홉이다"));
}

fn read_line_of(d: &mut Decoder<'_>) -> Result<Line> {
    let line = Line::STANDARD.get(usize::from(d.u8()?)).copied();
    line.ok_or(DecodeError::Invalid("production line"))
}

fn write_job(e: &mut Encoder, job: &Job) {
    match *job {
        Job::Factory { at, level } => {
            e.u8(1);
            e.u32(at.0);
            e.u8(level);
        }
        Job::Rail { a, b, level } => {
            e.u8(2);
            e.u32(a.0);
            e.u32(b.0);
            e.u8(level);
        }
        Job::Raise {
            at,
            unit_type,
            corps,
        } => {
            e.u8(3);
            e.u32(at.0);
            e.u16(unit_type.0);
            write_army_id(e, corps);
        }
    }
}

fn read_job(d: &mut Decoder<'_>, map: &Map) -> Result<Job> {
    Ok(match d.u8()? {
        1 => Job::Factory {
            at: read_province(d, map)?,
            level: d.u8()?,
        },
        2 => Job::Rail {
            a: read_province(d, map)?,
            b: read_province(d, map)?,
            level: d.u8()?,
        },
        3 => Job::Raise {
            at: read_province(d, map)?,
            unit_type: {
                let unit = UnitTypeId(d.u16()?);
                if unit.index() >= map.unit_types.len() {
                    return Err(DecodeError::Invalid("unit type of the staff plans"));
                }
                unit
            },
            corps: read_army_id(d)?,
        },
        _ => return Err(DecodeError::Invalid("work of the staff plans")),
    })
}

#[cfg(test)]
mod tests {
    use alloc::format;

    use super::*;
    use crate::desk::Desk;
    use crate::objectives::{self, Task};
    use crate::plans::Change;
    use crate::production::Production;
    use crate::{Order, Staff};
    use sim::testkit::{add_army, flood, grid, infantry};
    use sim::{Command, Engine, Hash};
    use view::View;

    /// 군단 하나에 전선, 지역 점령, 본토 섬멸을 걸어 둔 책상. `factions`는 나라의 수다.
    fn desk(factions: usize) -> (Map, Desk) {
        let mut world = grid(3 * factions, 3, factions, 0);
        add_army(&mut world, 0, "A");
        let map = Map::of(&world);
        let us = FactionId::from_index(0);
        let mut desk = Desk::new(us);
        desk.tick = Some(5);
        desk.control.clone_from(&world.initial_control);
        desk.factories = world.provinces.iter().map(|p| p.factory).collect();
        desk.hubs = world.provinces.iter().map(|p| p.hub).collect();
        desk.armies.push(Army::corps(ArmyId(1), "A".into()));
        desk.armies[0].founded = Some(0);
        let tasks = [
            Task::Occupy(Vec::from([ProvinceId(0)])),
            Task::Front(ProvinceId(3)),
            Task::Destroy(ProvinceId(3)),
        ];
        for (id, task) in (1..).zip(tasks) {
            let mission =
                crate::objectives::designate(&map, &desk.control, desk.sites(), us, &task);
            desk.armies[0].push_order(id, mission.unwrap());
        }
        desk.armies[0].running = true;
        (map, desk)
    }

    /// 이 책상의 계획. 자동 생산에는 아무것도 정하지 않았다.
    fn plans(map: &Map, desk: &Desk) -> Plans {
        Plans::of(desk, Production::new(map).wishes())
    }

    /// 썼다가 되읽는다.
    fn again(map: &Map, plans: &Plans) -> Result<Plans> {
        let us = FactionId::from_index(0);
        read(map, us, &write(map, us, plans))
    }

    #[test]
    fn a_plan_keeps_its_nations_and_what_ended() {
        let (map, mut desk) = desk(3);
        desk.armies[0].ended = Some((7, Ending::Destroy));
        let kept = plans(&map, &desk);
        assert_eq!(again(&map, &kept).unwrap(), kept);
        let front = &kept.armies[0].queue[1];
        assert_eq!(front.nations(), [FactionId::from_index(1)]);
        assert_eq!(kept.armies[0].ended, desk.armies[0].ended);
    }

    /// 집결하는 조직의 작전과, 다 모였다는 표시가 남는다.
    #[test]
    fn a_rally_and_its_end_are_kept() {
        let (map, mut desk) = desk(3);
        desk.armies[0].rally(ProvinceId(1), false);
        let mut other = Army::corps(ArmyId(2), "B".into());
        other.founded = Some(0);
        other.finish_rally();
        desk.armies.push(other);
        let read = again(&map, &plans(&map, &desk)).unwrap();
        assert_eq!(read, plans(&map, &desk));
        assert_eq!(read.armies[0].order_ids, [1, 2, 3]);
        assert_eq!(read.armies[0].after_rally, AfterRally::Resume);
        assert!(read.armies[1].gathered);
    }

    /// 바다의 집결이 부르지 않는 사단이 남는다. 모으지 않는 조직에 그 명단이 있거나 번호 순이 아니면 읽지 않는다.
    #[test]
    fn whom_a_rally_at_sea_does_not_call_is_kept() {
        let (map, mut desk) = desk(3);
        desk.armies[0].rally(ProvinceId(1), true);
        for id in [7, 3, 7] {
            desk.armies[0].leave_out(DivisionId(id));
        }
        let kept = plans(&map, &desk);
        let read = again(&map, &kept).unwrap();
        let ids = Vec::from([DivisionId(3), DivisionId(7)]);
        assert_eq!(read.armies[0].uncalled, Some(ids));
        assert_eq!(read, kept);
        let mut nowhere = kept.clone();
        nowhere.armies[0].destination = None;
        let mut mixed = kept;
        mixed.armies[0].uncalled.as_mut().unwrap().reverse();
        // 다 모여 바다에서 기다리는 동안에도 남는다. 모이는 곳과 기다리는 곳이 함께 있지는 않다.
        desk.armies[0].clear();
        desk.armies[0].rally(ProvinceId(1), true);
        desk.armies[0].leave_out(DivisionId(3));
        desk.armies[0].finish_rally_at(ProvinceId(1));
        let kept = plans(&map, &desk);
        let read = again(&map, &kept).unwrap();
        assert_eq!(read, kept);
        let army = &read.armies[0];
        assert_eq!(army.lies_at, Some(ProvinceId(1)));
        assert_eq!(army.uncalled, Some(Vec::from([DivisionId(3)])));
        let mut both = kept;
        both.armies[0].destination = Some(ProvinceId(1));
        for wrong in [nowhere, mixed, both] {
            assert!(again(&map, &wrong).is_err());
        }
    }

    /// 군함이 두 함대에 들었거나, 번호가 틀렸거나, 빈 함대가 있으면 읽지 않는다.
    #[test]
    fn fleets_that_cannot_be_are_refused() {
        let (map, desk) = desk(3);
        let fleet = |number, ships: &[u32]| Fleet {
            watch: None,
            number,
            ships: ships.iter().copied().map(DivisionId).collect(),
        };
        let with = |list: &[Fleet]| {
            let mut desk = desk.clone();
            desk.fleets.list = list.to_vec();
            desk.fleets.newest = Some(DivisionId(8));
            plans(&map, &desk)
        };
        let good = with(&[fleet(1, &[3, 5]), fleet(9, &[4])]);
        assert_eq!(again(&map, &good).unwrap(), good);
        let bad = [
            with(&[fleet(1, &[3, 5]), fleet(2, &[5])]),
            with(&[fleet(1, &[3, 3])]),
            with(&[fleet(1, &[5, 3])]),
            with(&[fleet(1, &[])]),
            with(&[fleet(0, &[3])]),
            with(&[fleet(10, &[3])]),
            with(&[fleet(2, &[3]), fleet(1, &[4])]),
        ];
        for plans in bad {
            assert!(again(&map, &plans).is_err(), "{:?}", plans.fleets);
        }
    }

    #[test]
    fn a_chase_is_kept_and_one_that_cannot_be_is_refused() {
        let mut world = grid(4, 1, 2, 0);
        flood(&mut world, 1, &[0, 2]);
        flood(&mut world, 2, &[1, 3]);
        let map = Map::of(&world);
        let sea = ProvinceId(1);
        let ids = |ids: &[u32]| ids.iter().copied().map(DivisionId).collect::<Vec<_>>();
        let chase = |ships: &[u32], prey: &[u32]| Chase {
            ships: ids(ships),
            prey: ids(prey),
            at: sea,
            waits: None,
        };
        let with = |chases: &[Chase]| {
            let mut desk = Desk::new(FactionId::from_index(0));
            desk.fleets.chases = chases.to_vec();
            plans(&map, &desk)
        };
        let (since, beaten) = (77, true);
        let waiting = Chase {
            waits: Some(Waits { since, beaten }),
            ..chase(&[4], &[9, 10])
        };
        let good = with(&[chase(&[3, 5], &[9]), waiting]);
        assert_eq!(again(&map, &good).unwrap(), good);
        let ashore = Chase {
            at: ProvinceId(0),
            ..chase(&[3], &[9])
        };
        for plans in [
            with(&[chase(&[3, 5], &[9]), chase(&[5], &[10])]),
            with(&[chase(&[5, 3], &[9])]),
            with(&[chase(&[], &[9])]),
            with(&[chase(&[3], &[])]),
            with(&[chase(&[4], &[9]), chase(&[3], &[9])]),
            with(&[ashore]),
        ] {
            assert!(again(&map, &plans).is_err(), "{:?}", plans.fleets);
        }
    }

    #[test]
    fn an_escort_is_kept_and_one_that_cannot_be_is_refused() {
        let mut world = grid(4, 1, 2, 0);
        flood(&mut world, 1, &[0, 2]);
        flood(&mut world, 2, &[1, 3]);
        let map = Map::of(&world);
        let ids = |ids: &[u32]| ids.iter().copied().map(DivisionId).collect::<Vec<_>>();
        let escort = |ships: &[u32], troops: &[u32]| Escort {
            ships: ids(ships),
            troops: ids(troops),
            gather: ProvinceId(0),
            waters: ProvinceId(1),
            to: ProvinceId(3),
            sailing: true,
        };
        let with = |escorts: &[Escort], chasing: &[u32]| {
            let mut desk = Desk::new(FactionId::from_index(0));
            desk.fleets.escorts = escorts.to_vec();
            if !chasing.is_empty() {
                desk.fleets.chases.push(Chase {
                    ships: ids(chasing),
                    prey: ids(&[99]),
                    at: ProvinceId(1),
                    waits: None,
                });
            }
            plans(&map, &desk)
        };
        let good = with(&[escort(&[3, 5], &[1]), escort(&[], &[2, 4])], &[6]);
        assert_eq!(again(&map, &good).unwrap(), good);
        let at = |waters: u32, to: u32| Escort {
            waters: ProvinceId(waters),
            to: ProvinceId(to),
            ..escort(&[3], &[1])
        };
        for plans in [
            with(&[escort(&[3], &[1]), escort(&[3], &[2])], &[]),
            with(&[escort(&[3], &[1]), escort(&[5], &[1, 2])], &[]),
            with(&[escort(&[5, 3], &[1])], &[]),
            with(&[escort(&[3], &[2, 1])], &[]),
            with(&[escort(&[3], &[])], &[]),
            with(&[escort(&[3], &[2]), escort(&[5], &[1])], &[]),
            with(&[escort(&[3], &[1])], &[3]),
            with(&[at(0, 3)], &[]),
            with(&[at(1, 2)], &[]),
        ] {
            assert!(again(&map, &plans).is_err(), "{:?}", plans.fleets);
        }
    }

    /// 지키기가 하던 일까지 남는다. 바다가 아닌 칸을 지키거나 차례가 틀린 것은 읽지 않는다.
    #[test]
    fn a_watch_is_kept_and_one_that_cannot_be_is_refused() {
        let mut world = grid(4, 1, 2, 0);
        flood(&mut world, 1, &[0, 2]);
        flood(&mut world, 2, &[1, 3]);
        let map = Map::of(&world);
        let [land, one, two] = [0, 1, 2].map(ProvinceId);
        let good = Watch {
            home: one,
            out: Some(Sortie {
                at: two,
                transport: Some(DivisionId(9)),
                quiet: Some(0),
            }),
            resting: Vec::from([DivisionId(3), DivisionId(5)]),
            outmatched: Vec::from([
                Outmatched {
                    at: one,
                    by: two,
                    might: 7,
                    since: 4,
                },
                Outmatched {
                    at: two,
                    by: two,
                    might: 9,
                    since: 0,
                },
            ]),
            ordered: true,
            bound: Some(two),
            berths: Vec::from([(DivisionId(3), one), (DivisionId(5), two)]),
            sighted: Vec::from(
                [(one, 7, 3), (two, 8, 4)].map(|(at, might, since)| Sighted { at, might, since }),
            ),
        };
        let with = |change: fn(&mut Watch)| {
            let mut watch = good.clone();
            change(&mut watch);
            let mut desk = Desk::new(FactionId::from_index(0));
            desk.fleets.list = Vec::from([Fleet {
                number: 1,
                ships: Vec::from([DivisionId(3), DivisionId(5)]),
                watch: Some(watch),
            }]);
            plans(&map, &desk)
        };
        for plans in [with(|_| ()), with(|w| *w = Watch::at(w.home))] {
            assert_eq!(again(&map, &plans).unwrap(), plans);
        }
        assert!(!map.is_sea(land));
        let bad = [
            with(|w| w.home = ProvinceId(0)),
            with(|w| w.out.as_mut().unwrap().at = ProvinceId(3)),
            with(|w| w.outmatched[0].at = ProvinceId(0)),
            with(|w| w.outmatched[0].by = ProvinceId(0)),
            with(|w| w.outmatched.reverse()),
            with(|w| w.berths[0].1 = ProvinceId(0)),
            with(|w| w.berths.reverse()),
            with(|w| w.sighted[0].at = ProvinceId(0)),
            with(|w| w.sighted.reverse()),
            with(|w| w.resting.reverse()),
        ];
        for plans in bad {
            assert!(again(&map, &plans).is_err(), "{:?}", plans.fleets);
        }
    }

    /// 참모가 계산하는 것은 맡기지 않는다: 다시 나누라는 표시, 뷰를 보고 아는 까닭, 군단의 이름.
    #[test]
    fn what_the_staff_works_out_is_not_kept() {
        let (map, mut desk) = desk(3);
        let bare = plans(&map, &desk);
        let army = &mut desk.armies[0];
        army.redeploy = true;
        army.wait = Some(Wait::Partial);
        army.name.push('B');
        assert_eq!(plans(&map, &desk), bare);
        desk.armies[0].wait = Some(Wait::Failed);
        assert_ne!(plans(&map, &desk), bare);
    }

    #[test]
    fn a_plan_whose_nation_is_ours_or_unknown_is_refused() {
        let (map, desk) = desk(3);
        let us = FactionId::from_index(0);
        for stranger in [us, FactionId::from_index(5)] {
            let mut front = desk.clone();
            let Mission::Front {
                against: Against::Land { nation, .. },
                ..
            } = &mut front.armies[0].queue[1]
            else {
                panic!("the second order is a front")
            };
            *nation = Some(stranger);
            let mut destroy = desk.clone();
            destroy.armies[0].queue[2] = Mission::Mainland {
                nation: stranger,
                area: Vec::new(),
            };
            for bad in [front, destroy] {
                assert!(again(&map, &plans(&map, &bad)).is_err());
            }
        }
    }

    #[test]
    fn a_front_of_own_land_is_kept_as_one_with_everyone() {
        let (map, mut desk) = desk(3);
        let task = Task::Front(ProvinceId(0));
        let (control, built, us) = (&desk.control, desk.sites(), desk.faction);
        let home = objectives::designate(&map, control, built, us, &task).unwrap();
        assert!(home.nations().is_empty());
        desk.armies[0].queue[1] = home;
        let kept = plans(&map, &desk);
        assert_eq!(again(&map, &kept).unwrap(), kept);
    }

    /// 다른 형식의 것은 말없이 다른 뜻으로 읽지 않고 형식이 다르다고 알린다.
    #[test]
    fn a_plan_of_another_format_is_refused() {
        let (map, desk) = desk(2);
        let whole = write(&map, desk.faction, &plans(&map, &desk));
        assert_eq!(whole[4..8], FORMAT.to_le_bytes());
        assert!(read(&map, desk.faction, &whole).is_ok());
        for format in (0..ALONE).chain([FORMAT + 1]) {
            let mut other = whole.clone();
            other[4..8].copy_from_slice(&format.to_le_bytes());
            let refused = read(&map, desk.faction, &other).err();
            assert_eq!(refused, Some(DecodeError::UnknownFormat(format)));
        }
    }

    /// 플레이어가 자동 생산과 보급에 정한 것이 모두 남는다. 번호로 찾는 것이 번호 순이 아니면 거부한다.
    #[test]
    fn everything_set_for_the_production_is_kept() {
        let (map, desk) = desk(3);
        let edge = (ProvinceId(0), ProvinceId(1));
        let rail = Job::Rail {
            a: edge.0,
            b: edge.1,
            level: 2,
        };
        let mut kept = plans(&map, &desk);
        kept.marches = Vec::from([1, 4].map(|id| March {
            division: DivisionId(id),
            goals: Vec::from([ProvinceId(2), ProvinceId(1)]),
            landing: id == 4,
        }));
        let mut list = ProductionList::standard(&map);
        list.lines.reverse();
        list.lines[0].1 = true;
        (list.stock, list.per_corps, list.works) = (700, Some(4), 3);
        kept.wishes = Wishes {
            list,
            engaged: true,
            receivers: Vec::from([ArmyId(1), ArmyId(3)]),
            given_up: Vec::from([
                GivenUp::Factory(ProvinceId(2)),
                GivenUp::Rail(Line::Rails, edge.0, edge.1),
                GivenUp::Corps(Line::Raise, Some(ArmyId(1))),
                GivenUp::Corps(Line::Front, None),
            ]),
            refused: Vec::from([RefusedLink {
                sides: (Vec::from([ProvinceId(0)]), Vec::from([ProvinceId(1)])),
                edges: Vec::from([edge]),
            }]),
            unrelieved: Vec::from([RefusedRelief {
                at: ProvinceId(2),
                edges: Vec::from([edge]),
            }]),
            cancelled: Vec::from([Cancelled {
                id: WorkId(7),
                task: rail,
                from: Some(Line::Connect),
                aim: [Some(ProvinceId(0)), Some(ProvinceId(3))],
                progress: 40,
            }]),
            rally: Vec::from([ProvinceId(1), ProvinceId(2)]),
            favored: Vec::from([ArmyId(1), ArmyId(2)]),
            forbidden: Vec::from([ProvinceId(0), ProvinceId(3)]),
            shut: Vec::from(
                [(0, Phase::Raided), (1, Phase::Resting), (2, Phase::Trial)].map(|(at, phase)| {
                    ShutWater {
                        at: ProvinceId(at),
                        phase,
                        since: 90,
                    }
                }),
            ),
            barred: Vec::from([ProvinceId(1), ProvinceId(3)]),
            failed: Some(80),
        };
        assert_eq!(again(&map, &kept).unwrap(), kept);
        let swaps: [fn(&mut Plans); 7] = [
            |p| p.marches.reverse(),
            |p| p.wishes.receivers.reverse(),
            |p| p.wishes.rally.reverse(),
            |p| p.wishes.favored.reverse(),
            |p| p.wishes.forbidden.reverse(),
            |p| p.wishes.shut.reverse(),
            |p| p.wishes.barred.reverse(),
        ];
        for swap in swaps {
            let mut wrong = kept.clone();
            swap(&mut wrong);
            assert!(again(&map, &wrong).is_err());
        }
        kept.marches[0].goals.clear();
        assert!(again(&map, &kept).is_err());
    }

    /// 견본: 맡기는 것이 저마다 하나 이상 든 계획. 구조체를 `..` 없이 적어, 새 필드가 생기면 여기에도 넣게 한다. 비어 있거나 없는 것은
    /// 그 안의 모양을 보여 주지 못하므로 모두 채운다.
    fn sample() -> (Map, Plans) {
        let mut world = grid(4, 1, 2, 0);
        flood(&mut world, 1, &[0, 2]);
        flood(&mut world, 2, &[1, 3]);
        world.unit_types.push(infantry());
        let mut map = Map::of(&world);
        map.data_hash = Hash([7; 32]); // 지도의 수치가 바뀌어도 견본은 그대로다
        let at = ProvinceId;
        let ids = |ids: &[u32]| ids.iter().copied().map(DivisionId).collect::<Vec<_>>();
        let nation = FactionId::from_index(1);
        let coast = Coast {
            ports: Vec::from([at(3)]),
            near: Vec::from([at(0)]),
            rest: Vec::from([at(0), at(3)]),
        };
        let front = |against, coast| Mission::Front {
            against,
            edges: Vec::from([(at(0), at(3))]),
            coast,
        };
        let land = Against::Land {
            nation: Some(nation),
            area: Vec::from([at(3)]),
        };
        let area = Vec::from([at(3)]);
        let queue = Vec::from([
            front(land, Coast::default()),
            front(Against::Everyone, coast.clone()),
            front(Against::Border, Coast::default()),
            front(Against::Shore, coast),
            Mission::Occupy(Vec::from([at(0), at(3)])),
            Mission::Sweep {
                territory: Vec::from([at(0)]),
                targets: area.clone(),
            },
            Mission::Pocket {
                nation: Some(nation),
                area: area.clone(),
            },
            Mission::Mainland { nation, area },
            Mission::Breached,
        ]);
        let army = Army {
            id: ArmyId(1),
            name: "A".into(),
            field: false,
            dissolved: true,
            founded: Some(12),
            parent: Some(ArmyId(9)),
            stance: Stance::Aggressive,
            redeploy: false,
            last_order_id: 31,
            order_ids: (20..29).collect(),
            queue,
            running: true,
            wait: Some(Wait::Paused),
            destination: Some(at(3)),
            after_rally: AfterRally::Stopped,
            waypoints: Vec::from([at(0)]),
            uncalled: Some(ids(&[1, 4])),
            lies_at: None,
            pins: Vec::from([(at(0), ArmyId(1))]),
            sectors: Vec::from([(at(0), ArmyId(1)), (at(3), ArmyId(2))]),
            line: Vec::from([(at(3), ArmyId(2)), (at(0), ArmyId(1))]),
            sweep_lost: true,
            gathered: false, // 이웃한 둘이 다르다: 자리가 바뀌면 드러난다
            ended: Some((19, Ending::Destroy)),
        };
        // 번호로 적는 값(성향, 기다리는 까닭, 집결 뒤, 끝난 까닭)이 저마다 한 번은 나오게 한다.
        let other = |id, stance, wait, after_rally, ended| Army {
            stance,
            wait,
            after_rally,
            ended,
            ..Army::corps(ArmyId(id), "B".into())
        };
        let front = Some((18, Ending::Front));
        let second = other(
            2,
            Stance::Cautious,
            Some(Wait::Start),
            AfterRally::Resume,
            front,
        );
        let third = other(
            3,
            Stance::Balanced,
            Some(Wait::Failed),
            AfterRally::Start,
            None,
        );
        let fourth = other(4, Stance::Balanced, None, AfterRally::Resume, None);
        let watch = Watch {
            home: at(1),
            out: Some(Sortie {
                at: at(2),
                transport: Some(DivisionId(40)),
                quiet: Some(6),
            }),
            resting: ids(&[3]),
            outmatched: Vec::from([Outmatched {
                at: at(2),
                by: at(1),
                might: 700,
                since: 5,
            }]),
            ordered: true,
            bound: Some(at(2)),
            berths: Vec::from([(DivisionId(3), at(1))]),
            sighted: Vec::from([Sighted {
                at: at(2),
                might: 800,
                since: 6,
            }]),
        };
        let fleets = Fleets {
            list: Vec::from([Fleet {
                number: 2,
                ships: ids(&[3, 5]),
                watch: Some(watch),
            }]),
            chases: Vec::from([Chase {
                ships: ids(&[5]),
                prey: ids(&[41, 42]),
                at: at(2),
                waits: Some(Waits {
                    since: 70,
                    beaten: true,
                }),
            }]),
            escorts: Vec::from([Escort {
                ships: ids(&[6]),
                troops: ids(&[1, 2]),
                gather: at(0),
                waters: at(1),
                to: at(3),
                sailing: true,
            }]),
            unguarded: ids(&[7, 8]),
            broken: Vec::new(),
            landed: Vec::new(),
            sighted: Vec::new(),
            newest: Some(DivisionId(6)),
        };
        let edge = (at(0), at(3));
        let work = |id, task, from| Cancelled {
            id: WorkId(id),
            task,
            from,
            aim: [Some(at(0)), None],
            progress: 40,
        };
        let shut = [Phase::Raided, Phase::Resting, Phase::Trial];
        let wishes = Wishes {
            list: ProductionList {
                lines: Line::STANDARD.map(|line| (line, true)).into(),
                stock: 700,
                raise: UnitTypeId(1),
                per_corps: Some(4),
                works: 3,
            },
            engaged: true,
            receivers: Vec::from([ArmyId(1)]),
            given_up: Vec::from([
                GivenUp::Factory(at(3)),
                GivenUp::Rail(Line::Rails, edge.0, edge.1),
                GivenUp::Corps(Line::Raise, Some(ArmyId(1))),
            ]),
            refused: Vec::from([RefusedLink {
                sides: (Vec::from([at(0)]), Vec::from([at(3)])),
                edges: Vec::from([edge]),
            }]),
            unrelieved: Vec::from([RefusedRelief {
                at: at(3),
                edges: Vec::from([edge]),
            }]),
            cancelled: Vec::from([
                work(
                    7,
                    Job::Factory {
                        at: at(0),
                        level: 2,
                    },
                    None,
                ),
                work(
                    8,
                    Job::Rail {
                        a: edge.0,
                        b: edge.1,
                        level: 3,
                    },
                    Some(Line::Connect),
                ),
                work(
                    9,
                    Job::Raise {
                        at: at(0),
                        unit_type: UnitTypeId(1),
                        corps: Some(ArmyId(1)),
                    },
                    Some(Line::Raise),
                ),
            ]),
            rally: Vec::from([at(0)]),
            favored: Vec::from([ArmyId(1)]),
            forbidden: Vec::from([at(3)]),
            shut: (0..)
                .zip(shut)
                .map(|(p, phase)| ShutWater {
                    at: at(p),
                    phase,
                    since: 90,
                })
                .collect(),
            barred: Vec::from([at(1), at(2)]),
            failed: Some(80),
        };
        let plans = Plans {
            tick: 95,
            armies: Vec::from([army, second, third, fourth]),
            fleets,
            left: Vec::from([(ArmyId(1), Vec::from([at(3)]))]),
            owners: Some(Hash([9; 32])),
            marches: Vec::from([March {
                division: DivisionId(1),
                goals: Vec::from([at(3)]),
                landing: true,
            }]),
            waiting: Vec::from([Waiting {
                division: DivisionId(2),
                seen: Some(at(0)),
                before: Some(at(3)),
            }]),
            newest: Some(DivisionId(9)),
            deferred: Vec::from([Deferred {
                division: DivisionId(3),
                from: at(1),
                to: at(3),
                held: at(2),
            }]),
            wishes,
        };
        (map, plans)
    }

    /// 견본을 쓴 것. 첫 줄은 형식의 번호이고, 그 아래는 바이트를 서른둘씩 적은 것이다.
    fn written() -> String {
        let (map, plans) = sample();
        let bytes = write(&map, FactionId::from_index(0), &plans);
        let mut text = format!("format {FORMAT}\n");
        for line in bytes.chunks(32) {
            text.extend(line.iter().map(|byte| format!("{byte:02x}")));
            text.push('\n');
        }
        text
    }

    /// 모양이 바뀌었는데 [`FORMAT`]이 그대로이면 실패한다. 썼다가 되읽는 검사는 둘을 함께 고치므로 그것을 잡지 못한다.
    #[test]
    fn a_changed_shape_comes_with_a_new_format() {
        let (map, plans) = sample();
        assert_eq!(again(&map, &plans).err(), None, "견본이 읽히지 않는다");
        let kept = include_str!("../../../testdata/staff-plans.txt");
        let now = written();
        let same_format = kept.lines().next() == now.lines().next();
        assert!(
            !same_format || kept == now,
            "맡기는 계획의 모양이 바뀌었는데 형식의 번호가 그대로다. codec.rs의 FORMAT을 올린다"
        );
        assert!(
            kept == now,
            "형식을 올렸다. testdata/staff-plans.txt를 이것으로 바꾼다:\n{now}"
        );
    }

    /// 앞 형식으로 맡긴 계획은 그대로 읽힌다. 거기에는 [`Fleets::unguarded`]의 줄만 없다.
    #[test]
    fn a_plan_of_who_led_alone_before_is_still_read() {
        let (map, mut plans) = sample();
        plans.fleets.unguarded = [0x7e57_0001, 0x7e57_0002].map(DivisionId).into();
        let whole = write(&map, FactionId::from_index(0), &plans);
        let list = [2, 0x7e57_0001_u32, 0x7e57_0002]
            .map(u32::to_le_bytes)
            .concat();
        let at = whole.windows(list.len()).position(|w| w == list).unwrap();
        let mut old = [&whole[..at], &whole[at + list.len()..]].concat();
        old[4..8].copy_from_slice(&ALONE.to_le_bytes());
        plans.fleets.unguarded.clear();
        assert_eq!(
            read(&map, FactionId::from_index(0), &old),
            again(&map, &plans)
        );
    }

    /// 미룬 이동의 목록만 달라져도 다시 맡긴다. 그러지 않으면 돌아온 참모가 옛 목록을 읽어, 사단을 옛 자리로 보낸다. 저절로 달라지는
    /// 것이라 늦게 맡겨도 된다.
    #[test]
    fn a_change_of_the_deferred_marches_alone_is_kept() {
        let (_, plans) = sample();
        let mut without = plans.clone();
        without.deferred.clear();
        assert_eq!(plans.since(&plans), Change::Nothing);
        assert_eq!(plans.since(&without), Change::Ground);
        assert_eq!(without.since(&plans), Change::Ground);
    }

    /// 판을 돌려, 켠 줄들이 일을 벌이고 보내기를 걸어 둔 참모의 계획. 잘리면 거부한다. 망가졌는데 읽힌 것으로 새로 시작해도 멈추지
    /// 않고, 다시 맡긴 것도 읽힌다.
    #[test]
    fn a_damaged_plan_at_work_never_brings_the_staff_down() {
        damage(&[Task::Destroy(ProvinceId(4)), Task::Front(ProvinceId(4))]);
        // 소탕이 있고 땅의 주인이 그대로면, 맡긴 대상을 다시 구하지 않고 그대로 쓴다.
        damage(&[Task::Destroy(ProvinceId(0))]);
    }

    fn damage(tasks: &[Task]) {
        let mut world = grid(8, 4, 2, 1);
        world.initial_stock = 900;
        let army = add_army(&mut world, 0, "A");
        world.initial_divisions[0].army = Some(army);
        let map = Map::of(&world);
        let us = FactionId::from_index(0);
        let mut staff = Staff::new(map.clone(), us);
        let mut engine = Engine::new(world);
        let mut state = engine.initial_state(3);
        staff.observe(&View::build(engine.world(), &state, us));
        let mut list = ProductionList::standard(&map);
        for (_, on) in &mut list.lines {
            *on = true;
        }
        staff.order(&Order::SetProduction(list)).unwrap();
        for (order_id, task) in (1..).zip(tasks.iter().cloned()) {
            let order = Order::Queue {
                army,
                order_id,
                task,
            };
            staff.order(&order).unwrap();
        }
        staff.order(&Order::Start { army }).unwrap();
        while state.tick < 30 || state.sends[0].list.is_empty() {
            assert!(state.tick < 200, "nothing is on its way");
            let orders = staff.commands().into_iter();
            let orders: Vec<_> = orders.map(|order| Command { faction: us, order }).collect();
            engine.step(&mut state, &orders);
            staff.observe(&View::build(engine.world(), &state, us));
        }
        let working = staff.auto_works().first().map(|work| work.id);
        let works = Vec::from([working.unwrap()]);
        let stage = crate::CancelStage::Sent;
        staff.order(&Order::Cancelled { works, stage }).unwrap();
        let whole = staff.plans().write(&map, us);
        for end in 0..whole.len() {
            assert!(read(&map, us, &whole[..end]).is_err(), "{end}");
        }
        let view = View::build(engine.world(), &state, us);
        let mut started = 0;
        for at in 41..whole.len() {
            for (value, width) in [(0, 1), (1, 1), (2, 1), (200, 1), (255, 8)] {
                let mut bytes = whole.clone();
                let end = whole.len().min(at + width);
                bytes[at..end].fill(value);
                let Ok(plans) = read(&map, us, &bytes) else {
                    continue;
                };
                let mut staff = Staff::restart(map.clone(), us, &view, &[], Some(&plans));
                staff.commands();
                let again = staff.plans().write(&map, us);
                assert!(read(&map, us, &again).is_ok(), "{at} {value}");
                started += 1;
            }
        }
        assert!(started > 0);
    }
}
