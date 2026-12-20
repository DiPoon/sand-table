//! 참모의 기억을 바이트로 쓰고 되읽는다.
//!
//! 브라우저가 판과 진영마다 저장해 두었다가 새로고침한 다음에 되읽는다. 방식은 코어의 정규 인코딩과
//! 같다([`sim::codec`]). 저장소의 내용은 믿을 수 없으므로, 되읽은 번호가 지도 안의 것인지까지 본다.
//!
//! 바로 앞의 형식([`BEFORE_RECEIVERS`])까지 읽고, 그보다 앞의 것은 읽지 않는다. 게임의 규칙이나 데이터가 바뀌면 데이터 해시가 달라져, 옛 저장은 어차피
//! 지금 하는 판의 것일 수 없다. 7까지는 생산품을 서버가 나눠 주던 때(버전 11까지)의 것이다.

use alloc::collections::VecDeque;
use alloc::vec::Vec;

use sim::{
    ArmyId, Command, DecodeError, Decoder, DivisionId, Encoder, FactionId, ProvinceId, SendId,
    UnitTypeId, WorkId,
};

use crate::army::{AfterRally, Army, Ending, Stance, Wait};
use crate::desk::Desk;
use crate::division::{Assignment, Division};
use crate::map::Map;
use crate::objectives::{Against, Enemy, Mission};
use crate::production::{
    Asked, AskedSend, AutoWork, Avoided, Cause, GivenUp, Held, Idle, Lack, Line, Narrow,
    Production, ProductionList, Progress, Receiver, RefusedLink, RefusedRelief, Stage, Standing,
    Supply, Task as Job, TheirWork,
};

/// 맨 앞의 네 글자.
const MAGIC: [u8; 4] = *b"STAF";
/// 저장 형식의 번호. 모양이 바뀌면 올린다. 아래의 것 말고 다른 번호로 쓴 것은 읽지 않는다.
const FORMAT: u32 = 9;
/// 새 사단을 받을 군단을 고르기 전의 형식. 읽기만 한다. 그 목록이 끝에 없을 뿐이고, 받는 군단이 없는 것으로 읽는다.
const BEFORE_RECEIVERS: u32 = 8;

type Result<T> = core::result::Result<T, DecodeError>;

/// 저장했던 것.
pub(crate) struct Saved {
    pub desk: Desk,
    pub decided: Option<Desk>,
    pub production: Production,
    pub postings: Vec<sim::Order>,
    pub sent: Vec<DivisionId>,
}

pub(crate) fn save(
    map: &Map,
    desk: &Desk,
    decided: Option<&Desk>,
    production: &Production,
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
    write_production(&mut e, production);
    write_all(&mut e, postings, |e, order| {
        let command = Command {
            faction: desk.faction,
            order: order.clone(),
        };
        command.encode(e);
    });
    write_all(&mut e, sent, |e, id| e.u32(id.0));
    write_all(&mut e, &production.cancelled, |e, c| e.u32(c.0.0));
    e.bool(production.all_receive);
    write_all(&mut e, &production.receivers, |e, r| {
        e.u32(r.army.0);
        write_progress(e, r.progress);
    });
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
    if ![FORMAT, BEFORE_RECEIVERS].contains(&format) {
        return Err(DecodeError::UnknownFormat(format));
    }
    if d.hash()? != map.data_hash {
        return Err(DecodeError::Invalid("map of the staff memory"));
    }
    if FactionId::new(d.u8()?) != Some(faction) || faction.index() >= map.factions {
        return Err(DecodeError::Invalid("faction of the staff memory"));
    }
    let desk = read_desk(&mut d, map, faction)?;
    let decided = match d.bool()? {
        true => Some(read_desk(&mut d, map, faction)?),
        false => None,
    };
    let mut production = read_production(&mut d, map)?;
    let postings = read_all(
        &mut d,
        Command::MIN_BYTES,
        |d| Ok(Command::decode(d)?.order),
    )?;
    let sent = read_all(&mut d, 4, |d| Ok(DivisionId(d.u32()?)))?;
    production.cancelled = read_all(&mut d, 4, |d| Ok((WorkId(d.u32()?), false)))?;
    if format != BEFORE_RECEIVERS {
        production.all_receive = d.bool()?;
        production.receivers = read_all(&mut d, 5, |d| {
            let army = ArmyId(d.u32()?);
            let progress = read_progress(d)?;
            Ok(Receiver { army, progress })
        })?;
    }
    if !production.receivers.is_sorted_by(|a, b| a.army < b.army) {
        return Err(DecodeError::Invalid("corps that receive divisions"));
    }
    d.finish()?;
    Ok(Saved {
        desk,
        decided,
        production,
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
        factories,
        enemies,
        divisions,
        armies,
        founding,
    } = desk;
    e.bool(tick.is_some());
    e.u64(tick.unwrap_or(0));
    write_all(e, control, |e, f| e.u8(f.map_or(0, FactionId::get)));
    write_all(e, factories, |e, level| e.u8(*level));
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
    let control = read_all(d, 1, |d| Ok(FactionId::new(d.u8()?)))?;
    let factories = read_all(d, 1, |d| d.u8())?;
    let provinces = if seen { map.provinces.len() } else { 0 };
    let enemies = read_all(d, 5, |d| {
        Ok(Enemy {
            location: read_province(d, map)?,
            retreating: d.bool()?,
        })
    })?;
    let divisions = read_all(d, 1, |d| read_division(d, map))?;
    let armies = read_all(d, 1, |d| read_army(d, map, faction))?;
    let desk = Desk {
        faction,
        tick: seen.then_some(tick),
        control,
        factories,
        enemies,
        divisions,
        armies,
        founding: d.u32()?,
    };
    let known = |f: &FactionId| f.index() < map.factions;
    let sound = desk.control.len() == provinces
        && desk.factories.len() == provinces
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
        after_rally,
        waypoints,
        pins,
        sectors,
        sweep_lost,
        gathered,
        ended,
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
    e.u8(match after_rally {
        AfterRally::Resume => 0,
        AfterRally::Start => 1,
        AfterRally::Stopped => 2,
    });
    write_line(e, waypoints);
    write_shares(e, pins);
    write_shares(e, sectors);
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
    let name = d.str()?;
    let field = d.bool()?;
    let dissolved = d.bool()?;
    let parent = read_army_id(d)?;
    let stance = match d.u8()? {
        0 => Stance::Cautious,
        1 => Stance::Balanced,
        2 => Stance::Aggressive,
        _ => return Err(DecodeError::Invalid("stance")),
    };
    let redeploy = d.bool()?;
    let last_order_id = d.u64()?;
    let order_ids = read_all(d, 8, |d| d.u64())?;
    let queue = read_all(d, 1, |d| read_mission(d, map, faction))?;
    let army = Army {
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
        after_rally: match d.u8()? {
            0 => AfterRally::Resume,
            1 => AfterRally::Start,
            2 => AfterRally::Stopped,
            _ => return Err(DecodeError::Invalid("after the rally")),
        },
        waypoints: read_line(d, map)?,
        pins: read_shares(d, map)?,
        sectors: read_shares(d, map)?,
        sweep_lost: d.bool()?,
        gathered: d.bool()?,
        ended: match d.bool()? {
            false => None,
            true => Some((
                d.u64()?,
                match d.u8()? {
                    0 => Ending::Front,
                    1 => Ending::Destroy,
                    _ => return Err(DecodeError::Invalid("end of an operation")),
                },
            )),
        },
    };
    if army.order_ids.len() != army.queue.len() {
        return Err(DecodeError::Invalid("orders of the staff memory"));
    }
    // 실행 중인 조직에는 작전이 있다.
    if army.running && army.queue.is_empty() {
        return Err(DecodeError::Invalid("orders of the staff memory"));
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
        return Err(DecodeError::Invalid("nation of the staff memory"));
    }
    Ok(nation)
}

fn write_mission(e: &mut Encoder, mission: &Mission) {
    match mission {
        Mission::Front { against, edges } => {
            e.u8(1);
            e.bool(matches!(against, Against::Land { .. }));
            if let Against::Land { nation, area } = against {
                write_nation(e, *nation);
                write_line(e, area);
            }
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
            against: match d.bool()? {
                false => Against::Everyone,
                true => Against::Land {
                    nation: read_nation(d, map, faction)?,
                    area: read_line(d, map)?,
                },
            },
            edges: read_all(d, 8, |d| read_edge(d, map))?,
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
                .ok_or(DecodeError::Invalid("nation of the staff memory"))?,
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

// ---- 자동 생산 목록 ----

fn write_production(e: &mut Encoder, production: &Production) {
    let Production {
        list:
            ProductionList {
                lines,
                stock,
                raise,
                per_corps,
                works,
            },
        engaged,
        seen,
        judged,
        last_work,
        asked,
        own,
        avoided,
        theirs,
        held,
        given_up,
        joining,
        refused,
        relieving,
        unrelieved,
        supply,
        idle: Idle { share, holding },
        cancelled: _, // 이것과 아래의 둘은 저장의 끝에 적는다
        receivers: _,
        all_receive: _,
        doubts: _, // 다시 들어오면 답이 오지 않는다
        standings,
    } = production;
    write_all(e, lines, |e, &(line, on)| {
        write_line_of(e, line);
        e.bool(on);
    });
    e.i64(*stock);
    e.u16(raise.0);
    e.u32(per_corps.unwrap_or(0)); // 0은 정할 수 없는 값이다
    e.write_len(*works);
    e.bool(*engaged);
    write_tick(e, *seen);
    write_tick(e, *judged);
    e.u32(last_work.0);
    write_all(e, asked, |e, Asked { line, task, tick }| {
        write_line_of(e, *line);
        write_job(e, task);
        e.u64(*tick);
    });
    write_all(e, own, |e, work| {
        let AutoWork {
            id,
            line,
            task,
            progress,
            fed,
            ahead,
            withdrawn,
        } = work;
        e.u32(id.0);
        write_line_of(e, *line);
        write_job(e, task);
        e.i64(*progress);
        e.u64(*fed);
        e.bool(ahead.is_some());
        if let Some(line) = *ahead {
            write_line_of(e, line);
        }
        write_tick(e, *withdrawn);
    });
    write_all(e, avoided, |e, Avoided { line, hub, since }| {
        write_line_of(e, *line);
        e.u32(hub.0);
        e.u64(*since);
    });
    write_all(e, theirs, |e, work| {
        let TheirWork {
            id,
            task,
            progress,
            from,
            withdrawn,
        } = work;
        e.u32(id.0);
        write_job(e, task);
        e.i64(*progress);
        e.bool(*withdrawn);
        e.bool(from.is_some());
        if let Some(line) = *from {
            write_line_of(e, line);
        }
    });
    write_all(e, held, |e, Held { id, stage, cause }| {
        e.u32(id.0);
        e.bool(*cause == Cause::Turn);
        let (kind, tick) = match *stage {
            Stage::Pausing(tick) => (1, tick),
            Stage::Paused => (2, 0),
            Stage::Resuming(tick) => (3, tick),
            Stage::Freed => (4, 0),
        };
        e.u8(kind);
        e.u64(tick);
    });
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
    write_all(e, joining, |e, ((a, b), (from, to))| {
        for p in [a, b, from, to] {
            e.u32(p.0);
        }
    });
    write_all(e, refused, |e, RefusedLink { sides, edges }| {
        write_all(e, &sides.0, |e, p| e.u32(p.0));
        write_all(e, &sides.1, |e, p| e.u32(p.0));
        write_all(e, edges, |e, (a, b)| {
            e.u32(a.0);
            e.u32(b.0);
        });
    });
    write_all(e, relieving, |e, ((a, b), end)| {
        for p in [a, b, end] {
            e.u32(p.0);
        }
    });
    write_all(e, unrelieved, |e, RefusedRelief { at, edges }| {
        e.u32(at.0);
        write_all(e, edges, write_edge);
    });
    write_supply(e, supply);
    e.i64(*share);
    e.bool(*holding);
    for standing in standings {
        let Standing {
            progress,
            received,
            done,
            goal,
            unreached,
            starved,
            withdrawn,
            ahead,
            apart,
        } = standing;
        write_progress(e, *progress);
        e.i64(*received);
        e.i64(*done);
        e.i64(*goal);
        e.bool(*unreached);
        for count in [*starved, *withdrawn] {
            e.u32(u32::try_from(count).unwrap_or(u32::MAX));
        }
        e.bool(*ahead);
        e.i64(*apart);
    }
}

fn write_supply(e: &mut Encoder, supply: &Supply) {
    let Supply {
        rally,
        favored,
        judged,
        last_send,
        asked,
        narrow,
        stuck,
        queued,
        pent,
        saving,
        walled,
        unpaid,
        divisions,
        works,
    } = supply;
    write_all(e, rally, |e, p| e.u32(p.0));
    write_all(e, favored, |e, army| e.u32(army.0));
    write_tick(e, *judged);
    e.u32(*last_send);
    write_all(e, asked, |e, AskedSend { path, amount, tick }| {
        write_line(e, path);
        e.i64(*amount);
        e.u64(*tick);
    });
    write_all(e, narrow, |e, Narrow { at, line, since }| {
        e.u32(at.0);
        e.bool(line.is_some());
        if let Some(line) = line {
            write_line_of(e, *line);
        }
        e.u64(*since);
    });
    write_all(e, stuck, |e, (id, since)| {
        e.u32(id.0);
        e.u64(*since);
    });
    write_all(e, queued, |e, p| e.u32(p.0));
    write_all(e, pent, |e, p| e.u32(p.0));
    for list in [saving, walled, unpaid] {
        write_all(e, list, |e, p| e.u32(p.0));
    }
    write_all(e, divisions, |e, (id, lack)| {
        e.u32(id.0);
        e.u8(lack_code(*lack));
    });
    write_all(e, works, |e, (id, lack)| {
        e.u32(id.0);
        e.u8(lack_code(*lack));
    });
}

fn read_supply(d: &mut Decoder<'_>, map: &Map) -> Result<Supply> {
    let supply = Supply {
        rally: read_all(d, 4, |d| read_province(d, map))?,
        favored: read_all(d, 4, |d| Ok(ArmyId(d.u32()?)))?,
        judged: read_tick(d)?,
        last_send: d.u32()?,
        asked: read_all(d, 20, |d| {
            Ok(AskedSend {
                path: read_line(d, map)?,
                amount: d.i64()?,
                tick: d.u64()?,
            })
        })?,
        narrow: read_all(d, 13, |d| {
            Ok(Narrow {
                at: read_province(d, map)?,
                line: match d.bool()? {
                    true => Some(read_line_of(d)?),
                    false => None,
                },
                since: d.u64()?,
            })
        })?,
        stuck: read_all(d, 12, |d| Ok((SendId(d.u32()?), d.u64()?)))?,
        queued: read_all(d, 4, |d| read_province(d, map))?,
        pent: read_all(d, 4, |d| read_province(d, map))?,
        saving: read_all(d, 4, |d| read_province(d, map))?,
        walled: read_all(d, 4, |d| read_province(d, map))?,
        unpaid: read_all(d, 4, |d| read_province(d, map))?,
        divisions: read_all(d, 5, |d| Ok((DivisionId(d.u32()?), read_lack(d)?)))?,
        works: read_all(d, 5, |d| Ok((WorkId(d.u32()?), read_lack(d)?)))?,
    };
    // 번호로 찾아 쓰는 것은 번호 순이어야 하고, 길에는 양 끝이 있어야 한다.
    let sound = supply.rally.is_sorted_by(|a, b| a < b)
        && supply.favored.is_sorted_by(|a, b| a < b)
        && supply.works.is_sorted_by(|a, b| a.0 < b.0)
        && supply.stuck.is_sorted_by(|a, b| a.0 < b.0)
        && supply.asked.iter().all(|a| a.path.len() > 1);
    sound
        .then_some(supply)
        .ok_or(DecodeError::Invalid("supply of the staff memory"))
}

fn lack_code(lack: Lack) -> u8 {
    match lack {
        Lack::Empty => 0,
        Lack::Cut => 1,
        Lack::Narrow => 2,
        Lack::Fighting => 3,
        Lack::Coming => 4,
        Lack::Waiting => 5,
    }
}

fn read_lack(d: &mut Decoder<'_>) -> Result<Lack> {
    Ok(match d.u8()? {
        0 => Lack::Empty,
        1 => Lack::Cut,
        2 => Lack::Narrow,
        3 => Lack::Fighting,
        4 => Lack::Coming,
        5 => Lack::Waiting,
        _ => return Err(DecodeError::Invalid("supply of the staff memory")),
    })
}

fn read_count(d: &mut Decoder<'_>) -> Result<usize> {
    Ok(usize::try_from(d.u32()?).unwrap_or(usize::MAX))
}

fn read_production(d: &mut Decoder<'_>, map: &Map) -> Result<Production> {
    let wrong = DecodeError::Invalid("production of the staff memory");
    let list = ProductionList {
        lines: read_all(d, 2, |d| Ok((read_line_of(d)?, d.bool()?)))?,
        stock: d.i64()?,
        raise: UnitTypeId(d.u16()?),
        per_corps: Some(d.u32()?).filter(|&n| n > 0),
        works: usize::try_from(d.u32()?).unwrap_or(usize::MAX),
    };
    if !list.sound(map) {
        return Err(wrong);
    }
    let production = Production {
        list,
        engaged: d.bool()?,
        seen: read_tick(d)?,
        judged: read_tick(d)?,
        last_work: WorkId(d.u32()?),
        asked: read_all(d, 10, |d| {
            Ok(Asked {
                line: read_line_of(d)?,
                task: read_job(d, map)?,
                tick: d.u64()?,
            })
        })?,
        own: read_all(d, 32, |d| {
            Ok(AutoWork {
                id: WorkId(d.u32()?),
                line: read_line_of(d)?,
                task: read_job(d, map)?,
                progress: d.i64()?,
                fed: d.u64()?,
                ahead: match d.bool()? {
                    true => Some(read_line_of(d)?),
                    false => None,
                },
                withdrawn: read_tick(d)?,
            })
        })?,
        avoided: read_all(d, 13, |d| {
            Ok(Avoided {
                line: read_line_of(d)?,
                hub: read_province(d, map)?,
                since: d.u64()?,
            })
        })?,
        theirs: read_all(d, 20, |d| {
            Ok(TheirWork {
                id: WorkId(d.u32()?),
                task: read_job(d, map)?,
                progress: d.i64()?,
                withdrawn: d.bool()?,
                from: match d.bool()? {
                    true => Some(read_line_of(d)?),
                    false => None,
                },
            })
        })?,
        held: read_all(d, 14, |d| {
            let id = WorkId(d.u32()?);
            let cause = if d.bool()? { Cause::Turn } else { Cause::Stock };
            let (kind, tick) = (d.u8()?, d.u64()?);
            let stage = match kind {
                1 => Stage::Pausing(tick),
                2 => Stage::Paused,
                3 => Stage::Resuming(tick),
                4 => Stage::Freed,
                _ => return Err(DecodeError::Invalid("held work")),
            };
            Ok(Held { id, stage, cause })
        })?,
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
        joining: read_all(d, 16, |d| {
            let edge = (read_province(d, map)?, read_province(d, map)?);
            Ok((edge, (read_province(d, map)?, read_province(d, map)?)))
        })?,
        refused: read_all(d, 12, |d| {
            Ok(RefusedLink {
                sides: (
                    read_all(d, 4, |d| read_province(d, map))?,
                    read_all(d, 4, |d| read_province(d, map))?,
                ),
                edges: read_all(d, 8, |d| {
                    Ok((read_province(d, map)?, read_province(d, map)?))
                })?,
            })
        })?,
        relieving: read_all(d, 12, |d| {
            let edge = (read_province(d, map)?, read_province(d, map)?);
            Ok((edge, read_province(d, map)?))
        })?,
        unrelieved: read_all(d, 8, |d| {
            Ok(RefusedRelief {
                at: read_province(d, map)?,
                edges: read_all(d, 8, |d| read_edge(d, map))?,
            })
        })?,
        supply: read_supply(d, map)?,
        idle: Idle {
            share: Some(d.i64()?)
                .filter(|share| (0..=1_000_000).contains(share))
                .ok_or(DecodeError::Invalid("idle factories of the staff memory"))?,
            holding: d.bool()?,
        },
        cancelled: Vec::new(),
        receivers: Vec::new(),
        all_receive: false,
        doubts: Vec::new(),
        standings: {
            let mut standings = [Standing::default(); 9];
            for standing in &mut standings {
                *standing = Standing {
                    progress: read_progress(d)?,
                    received: d.i64()?,
                    done: d.i64()?,
                    goal: d.i64()?,
                    unreached: d.bool()?,
                    starved: read_count(d)?,
                    withdrawn: read_count(d)?,
                    ahead: d.bool()?,
                    apart: d.i64()?,
                };
            }
            standings
        },
    };
    if !production.own.is_sorted_by(|a, b| a.id < b.id) {
        return Err(wrong);
    }
    Ok(production)
}

fn write_progress(e: &mut Encoder, progress: Progress) {
    e.u8(match progress {
        Progress::Off => 0,
        Progress::Met => 1,
        Progress::Working => 2,
        Progress::Saving => 3,
        Progress::Waiting => 4,
        Progress::NoHub => 5,
        Progress::NoCorps => 6,
        Progress::NoFront => 7,
        Progress::Crowded => 8,
        Progress::GivenUp => 9,
        Progress::Barren => 10,
        Progress::Idle => 11,
    });
}

fn read_progress(d: &mut Decoder<'_>) -> Result<Progress> {
    Ok(match d.u8()? {
        0 => Progress::Off,
        1 => Progress::Met,
        2 => Progress::Working,
        3 => Progress::Saving,
        4 => Progress::Waiting,
        5 => Progress::NoHub,
        6 => Progress::NoCorps,
        7 => Progress::NoFront,
        8 => Progress::Crowded,
        9 => Progress::GivenUp,
        10 => Progress::Barren,
        11 => Progress::Idle,
        _ => return Err(DecodeError::Invalid("production line")),
    })
}

fn write_tick(e: &mut Encoder, tick: Option<u64>) {
    e.bool(tick.is_some());
    e.u64(tick.unwrap_or(0));
}

fn read_tick(d: &mut Decoder<'_>) -> Result<Option<u64>> {
    let some = d.bool()?;
    let tick = d.u64()?;
    Ok(some.then_some(tick))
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
                    return Err(DecodeError::Invalid("unit type of the staff memory"));
                }
                unit
            },
            corps: read_army_id(d)?,
        },
        _ => return Err(DecodeError::Invalid("work of the staff memory")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::objectives::{self, Task};
    use crate::{Order, Staff};
    use sim::testkit::{add_army, grid};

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
        desk.armies.push(Army::corps(ArmyId(1), "A".into()));
        let tasks = [
            Task::Occupy(Vec::from([ProvinceId(0)])),
            Task::Front(ProvinceId(3)),
            Task::Destroy(ProvinceId(3)),
        ];
        for (id, task) in (1..).zip(tasks) {
            let mission =
                crate::objectives::designate(&map, &desk.control, &desk.factories, us, &task);
            desk.armies[0].push_order(id, mission.unwrap());
        }
        desk.armies[0].running = true;
        (map, desk)
    }

    #[test]
    fn a_plan_keeps_its_nations_factories_and_what_ended() {
        let (map, mut desk) = desk(3);
        desk.armies[0].ended = Some((7, Ending::Destroy));
        let saved = load(
            &map,
            desk.faction,
            &save(&map, &desk, None, &Production::new(&map), &[], &[]),
        )
        .unwrap();
        assert_eq!(saved.desk, desk);
        assert_eq!(
            saved.desk.armies[0].queue[1].nations(),
            [FactionId::from_index(1)]
        );
    }

    /// 집결하는 조직의 작전과, 다 모였다는 표시가 남는다.
    #[test]
    fn a_rally_and_its_end_are_kept() {
        let (map, mut desk) = desk(3);
        desk.armies[0].rally(ProvinceId(1));
        let mut other = Army::corps(ArmyId(2), "B".into());
        other.finish_rally();
        desk.armies.push(other);
        let bytes = save(&map, &desk, None, &Production::new(&map), &[], &[]);
        let read = load(&map, desk.faction, &bytes).unwrap().desk;
        assert_eq!(read, desk);
        assert_eq!(read.armies[0].order_ids, [1, 2, 3]);
        assert_eq!(read.armies[0].after_rally, AfterRally::Resume);
        assert!(read.armies[1].gathered);
    }

    /// 취소하라고 낸 일은 저장의 끝에 적는다. 접수됐는지는 다시 들어올 때 서버가 알려 준다.
    #[test]
    fn the_works_the_player_cancels_are_saved() {
        let (map, desk) = desk(3);
        let mut production = Production::new(&map);
        production.cancelled = Vec::from([(WorkId(7), false), (WorkId(9), true)]);
        let bytes = save(&map, &desk, None, &production, &[], &[DivisionId(4)]);
        let kept = load(&map, desk.faction, &bytes).unwrap().production;
        assert_eq!(kept.cancelled, [(WorkId(7), false), (WorkId(9), false)]);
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
                let bytes = save(&map, &bad, None, &Production::new(&map), &[], &[]);
                assert!(load(&map, desk.faction, &bytes).is_err());
            }
        }
    }

    #[test]
    fn a_front_of_own_land_is_kept_as_one_with_everyone() {
        let (map, mut desk) = desk(3);
        let task = Task::Front(ProvinceId(0));
        let (control, built, us) = (&desk.control, &desk.factories, desk.faction);
        let home = objectives::designate(&map, control, built, us, &task).unwrap();
        assert!(home.nations().is_empty());
        desk.armies[0].queue[1] = home;
        let saved = load(
            &map,
            us,
            &save(&map, &desk, None, &Production::new(&map), &[], &[]),
        )
        .unwrap();
        assert_eq!(saved.desk, desk);
    }

    /// 생산품을 서버가 나눠 주던 때까지의 저장은 읽지 않는다. 말없이 다른 뜻으로 읽지 않고 형식이 다르다고 알린다.
    #[test]
    fn a_plan_of_an_older_format_is_refused() {
        let (map, desk) = desk(2);
        let whole = save(&map, &desk, None, &Production::new(&map), &[], &[]);
        assert_eq!(whole[4..8], FORMAT.to_le_bytes());
        assert!(load(&map, desk.faction, &whole).is_ok());
        for format in (0..FORMAT).filter(|&f| f != BEFORE_RECEIVERS) {
            let mut old = whole.clone();
            old[4..8].copy_from_slice(&format.to_le_bytes());
            let refused = load(&map, desk.faction, &old).err();
            assert_eq!(refused, Some(DecodeError::UnknownFormat(format)));
        }
    }

    /// 형식 8에는 끝의 새 사단을 받는 군단이 없을 뿐이다. 나머지는 바이트까지 같고, 받는 군단이 없는 것으로 읽는다.
    #[test]
    fn a_plan_from_before_corps_received_divisions_is_read_as_it_is() {
        let (map, desk) = desk(3);
        let mut production = Production::new(&map);
        production.cancelled = Vec::from([(WorkId(7), false)]);
        let mut old = save(&map, &desk, None, &production, &[], &[DivisionId(4)]);
        let mut tail = Encoder::new();
        tail.bool(false);
        tail.write_len(0);
        old.truncate(old.len() - tail.into_bytes().len());
        old[4..8].copy_from_slice(&BEFORE_RECEIVERS.to_le_bytes());
        let read = load(&map, desk.faction, &old).unwrap();
        assert_eq!(
            (read.desk, read.sent),
            (desk.clone(), Vec::from([DivisionId(4)]))
        );
        assert_eq!(read.production, production);

        production.receivers =
            Vec::from([(ArmyId(1), Progress::NoHub), (ArmyId(3), Progress::Off)])
                .into_iter()
                .map(|(army, progress)| Receiver { army, progress })
                .collect();
        production.all_receive = true;
        let now = save(&map, &desk, None, &production, &[], &[]);
        let read = load(&map, desk.faction, &now).unwrap();
        assert_eq!(read.production, production);
        production.receivers.reverse();
        let wrong = save(&map, &desk, None, &production, &[], &[]);
        assert!(load(&map, desk.faction, &wrong).is_err());
    }

    /// 망가진 바이트여도 멈추지 않고 읽거나 거부한다.
    #[test]
    fn damaged_plans_do_not_panic() {
        let (map, desk) = desk(2);
        let mut production = Production::new(&map);
        production.supply = Supply {
            rally: Vec::from([ProvinceId(1), ProvinceId(2)]),
            favored: Vec::from([ArmyId(1)]),
            judged: Some(4),
            last_send: 7,
            asked: Vec::from([AskedSend {
                path: Vec::from([ProvinceId(0), ProvinceId(1)]),
                amount: 5000,
                tick: 4,
            }]),
            narrow: Vec::from([Narrow {
                at: ProvinceId(2),
                line: Some(Line::Raise),
                since: 3,
            }]),
            stuck: Vec::from([(SendId(4), 2), (SendId(9), 3)]),
            queued: Vec::from([ProvinceId(1), ProvinceId(3)]),
            pent: Vec::from([ProvinceId(2)]),
            saving: Vec::from([ProvinceId(0)]),
            walled: Vec::from([ProvinceId(2)]),
            unpaid: Vec::from([ProvinceId(4)]),
            divisions: Vec::from([(DivisionId(3), Lack::Cut)]),
            works: Vec::from([(WorkId(1), Lack::Narrow), (WorkId(2), Lack::Coming)]),
        };
        let whole = save(&map, &desk, None, &production, &[], &[]);
        let saved = load(&map, desk.faction, &whole).unwrap();
        assert_eq!((saved.desk, saved.production), (desk.clone(), production));
        for end in 0..whole.len() {
            assert!(load(&map, desk.faction, &whole[..end]).is_err(), "{end}");
        }
        survives(&map, desk.faction, &whole, None);
    }

    /// 41바이트부터 하나씩, 그리고 여덟씩 망가뜨린다. 읽혔으면 뷰를 보고 계획을 내도 멈추지 않고, 다시 저장한
    /// 것도 읽힌다.
    fn survives(map: &Map, us: FactionId, whole: &[u8], view: Option<&view::View>) {
        let mut read = 0;
        for at in 41..whole.len() {
            for (value, width) in [(0, 1), (1, 1), (2, 1), (200, 1), (255, 8)] {
                let mut bytes = whole.to_vec();
                let end = whole.len().min(at + width);
                bytes[at..end].fill(value);
                if let Ok(mut staff) = Staff::load(map.clone(), us, &bytes) {
                    staff.commands();
                    view.inspect(|view| staff.observe(view));
                    staff.commands();
                    let again = staff.save();
                    assert!(load(map, us, &again).is_ok(), "{at} {value}");
                    read += 1;
                }
            }
        }
        assert!(read > 0);
    }

    /// 판을 돌려, 켠 줄들이 일을 벌이고 보내기를 걸어 둔 참모의 저장. 잘리면 거부하고, 망가졌는데 읽힌 것도
    /// 계획을 내고 다시 저장한다.
    #[test]
    fn a_damaged_production_list_at_work_never_brings_the_staff_down() {
        let mut world = grid(8, 4, 2, 1);
        world.initial_stock = 900;
        add_army(&mut world, 0, "A");
        world.initial_divisions[0].army = Some(ArmyId(1));
        let map = Map::of(&world);
        let us = FactionId::from_index(0);
        let mut staff = Staff::new(map.clone(), us);
        let mut engine = sim::Engine::new(world);
        let mut state = engine.initial_state(3);
        staff.observe(&view::View::build(engine.world(), &state, us));
        let mut list = ProductionList::standard(&map);
        for (_, on) in &mut list.lines {
            *on = true;
        }
        staff.order(&Order::SetProduction(list)).unwrap();
        while state.tick < 30 || state.sends[0].list.is_empty() {
            assert!(state.tick < 200, "nothing is on its way");
            let orders = staff.commands().into_iter();
            let orders: Vec<_> = orders.map(|order| Command { faction: us, order }).collect();
            engine.step(&mut state, &orders);
            staff.observe(&view::View::build(engine.world(), &state, us));
        }
        assert!(!staff.auto_works().is_empty());
        let whole = staff.save();
        for end in 0..whole.len() {
            assert!(load(&map, us, &whole[..end]).is_err(), "{end}");
        }
        let after = view::View::build(engine.world(), &state, us);
        survives(&map, us, &whole, Some(&after));
    }
}
