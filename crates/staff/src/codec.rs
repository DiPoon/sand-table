//! 참모의 기억을 바이트로 쓰고 되읽는다.
//!
//! 브라우저가 판과 진영마다 저장해 두었다가 새로고침한 다음에 되읽는다. 방식은 코어의 정규 인코딩과
//! 같다([`sim::codec`]). 저장소의 내용은 믿을 수 없으므로, 되읽은 번호가 지도 안의 것인지까지 본다.
//!
//! 작전이 맡은 나라를 적기 전의 형식([`BEFORE_NATIONS`])도 읽는다. 나라가 둘인 판이면 상대 나라를
//! 맡은 것으로 읽고(다닐 수 있는 주인 없는 땅이 없으면 전과 같은 뜻이다), 나라가 여럿인 판이면 전선과 섬멸을 끝내고 남은 명령을 중지해
//! 둔다: 무엇을 칠지 모르는 것을 다른 뜻으로 바꾸지 않는다.

use alloc::collections::VecDeque;
use alloc::vec;
use alloc::vec::Vec;

use sim::{
    ArmyId, Command, DecodeError, Decoder, DivisionId, Encoder, FactionId, ProvinceId, UnitTypeId,
    WorkId,
};

use crate::army::{Army, Ending, Stance, Wait};
use crate::desk::Desk;
use crate::division::{Assignment, Division};
use crate::map::Map;
use crate::objectives::{Enemy, Mission};
use crate::production::{
    Asked, AutoWork, Avoided, FullRail, GivenUp, Held, Line, Production, ProductionList, Progress,
    RefusedLink, RefusedRelief, Stage, Standing, Task as Job, TheirWork,
};

/// 맨 앞의 네 글자.
const MAGIC: [u8; 4] = *b"STAF";
/// 저장 형식의 번호. 모양이 바뀌면 올린다. 다른 번호로 쓴 것은 읽지 않는다.
const FORMAT: u32 = 4;
/// 자동 생산 목록을 적기 전의 형식. 읽기만 한다. 목록은 처음 차례로, 모두 꺼 둔 채로 시작한다.
const BEFORE_PRODUCTION: u32 = 3;
/// 작전이 맡은 나라와 공장 레벨, 저절로 끝난 작전을 적기 전의 형식. 읽기만 한다.
const BEFORE_NATIONS: u32 = 2;

type Result<T> = core::result::Result<T, DecodeError>;

/// 읽는 형식.
#[derive(Debug, Clone, Copy)]
enum Form {
    Now,
    /// 맡은 나라를 적기 전. 옛 전선과 섬멸은 우리 말고 모든 나라와 주인 없는 땅을 맡았으므로, 그런 나라가
    /// 하나뿐이면 그 나라(`other`)를 맡은 것으로 읽는다. 주인 없는 땅이 없으면 뜻이 같다. 여럿이면
    /// `None`이다.
    BeforeNations {
        other: Option<FactionId>,
    },
}

impl Form {
    fn old(self) -> bool {
        matches!(self, Self::BeforeNations { .. })
    }
}

/// 저장했던 것.
pub(crate) struct Saved {
    pub desk: Desk,
    pub decided: Option<Desk>,
    /// 옛 형식에는 없다.
    pub production: Option<Production>,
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
    if ![FORMAT, BEFORE_PRODUCTION, BEFORE_NATIONS].contains(&format) {
        return Err(DecodeError::UnknownFormat(format));
    }
    let others: Vec<_> = (0..map.factions)
        .map(FactionId::from_index)
        .filter(|&f| f != faction)
        .collect();
    let form = match (format == BEFORE_NATIONS, &others[..]) {
        (false, _) => Form::Now,
        (true, &[other]) => Form::BeforeNations { other: Some(other) },
        (true, _) => Form::BeforeNations { other: None },
    };
    if d.hash()? != map.data_hash {
        return Err(DecodeError::Invalid("map of the staff memory"));
    }
    if FactionId::new(d.u8()?) != Some(faction) || faction.index() >= map.factions {
        return Err(DecodeError::Invalid("faction of the staff memory"));
    }
    let desk = read_desk(&mut d, map, faction, form)?;
    let decided = match d.bool()? {
        true => Some(read_desk(&mut d, map, faction, form)?),
        false => None,
    };
    let production = match format == FORMAT {
        true => Some(read_production(&mut d, map)?),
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

fn read_desk(d: &mut Decoder<'_>, map: &Map, faction: FactionId, form: Form) -> Result<Desk> {
    let seen = d.bool()?;
    let tick = d.u64()?;
    let control = read_all(d, 1, |d| Ok(FactionId::new(d.u8()?)))?;
    // 옛 형식에는 공장이 없다. 다음에 보는 뷰에서 안다.
    let factories = match form.old() {
        true => vec![0; control.len()],
        false => read_all(d, 1, |d| d.u8())?,
    };
    let desk = Desk {
        faction,
        tick: seen.then_some(tick),
        control,
        factories,
        enemies: read_all(d, 5, |d| {
            Ok(Enemy {
                location: read_province(d, map)?,
                retreating: d.bool()?,
            })
        })?,
        divisions: read_all(d, 1, |d| read_division(d, map))?,
        armies: read_all(d, 1, |d| read_army(d, map, faction, form))?,
        founding: d.u32()?,
    };
    let provinces = if seen { map.provinces.len() } else { 0 };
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
        waypoints,
        pins,
        sectors,
        sweep_lost,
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
    write_line(e, waypoints);
    write_shares(e, pins);
    write_shares(e, sectors);
    e.bool(*sweep_lost);
    e.bool(ended.is_some());
    if let Some((order_id, why)) = ended {
        e.u64(*order_id);
        e.u8(match why {
            Ending::Front => 0,
            Ending::Unknown => 1,
            Ending::Destroy => 2,
        });
    }
}

fn read_army(d: &mut Decoder<'_>, map: &Map, faction: FactionId, form: Form) -> Result<Army> {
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
    let queue = read_all(d, 1, |d| read_mission(d, map, faction, form))?;
    let mut army = Army {
        id,
        name,
        field,
        dissolved,
        parent,
        stance,
        redeploy,
        last_order_id,
        order_ids,
        queue: Vec::new(),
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
        ended: match form.old() || !d.bool()? {
            true => None,
            false => Some((
                d.u64()?,
                match d.u8()? {
                    0 => Ending::Front,
                    1 => Ending::Unknown,
                    2 => Ending::Destroy,
                    _ => return Err(DecodeError::Invalid("end of an operation")),
                },
            )),
        },
    };
    if army.order_ids.len() != queue.len() {
        return Err(DecodeError::Invalid("orders of the staff memory"));
    }
    // 무엇을 칠지 모르는 옛 작전은 끝내고, 남은 것은 플레이어가 다시 실행할 때까지 중지해 둔다.
    if let Some(first) = queue.iter().position(Option::is_none) {
        army.ended = Some((army.order_ids[first], Ending::Unknown));
        if first == 0 {
            army.pins.clear();
            army.sectors.clear();
        }
        let kept = army
            .order_ids
            .iter()
            .zip(&queue)
            .filter(|(_, m)| m.is_some());
        army.order_ids = kept.map(|(&id, _)| id).collect();
        army.running = false;
        army.redeploy = true;
        if !army.blocked() {
            army.wait = queue.iter().flatten().next().map(|_| Wait::Paused);
        }
    }
    army.queue = queue.into_iter().flatten().collect();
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
        Mission::Front { nations, edges } => {
            e.u8(1);
            write_all(e, nations, |e, &f| write_nation(e, Some(f)));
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

/// 작전 하나. 옛 형식에서 맡은 나라를 알 수 없는 전선과 섬멸이면 `None`이다.
fn read_mission(
    d: &mut Decoder<'_>,
    map: &Map,
    faction: FactionId,
    form: Form,
) -> Result<Option<Mission>> {
    let (old, other) = match form {
        Form::Now => (false, None),
        Form::BeforeNations { other } => (true, other),
    };
    let nations = |d: &mut Decoder<'_>| -> Result<Option<Vec<FactionId>>> {
        if old {
            return Ok(other.map(|other| vec![other]));
        }
        let nations = read_all(d, 1, |d| {
            read_nation(d, map, faction)?.ok_or(DecodeError::Invalid("nation of the staff memory"))
        })?;
        if !nations.is_sorted_by(|a, b| a < b) {
            return Err(DecodeError::Invalid("nations of the staff memory"));
        }
        Ok(Some(nations))
    };
    let edges = |d: &mut Decoder<'_>| {
        read_all(d, 8, |d| {
            Ok((read_province(d, map)?, read_province(d, map)?))
        })
    };
    Ok(match d.u8()? {
        1 => {
            let nations = nations(d)?;
            let edges = edges(d)?;
            nations.map(|nations| Mission::Front { nations, edges })
        }
        2 => Some(Mission::Occupy(read_line(d, map)?)),
        3 => Some(Mission::Sweep {
            territory: read_line(d, map)?,
            targets: read_line(d, map)?,
        }),
        4 => {
            let nation = match old {
                true => other.map(Some),
                false => Some(read_nation(d, map, faction)?),
            };
            let area = read_line(d, map)?;
            nation.map(|nation| Mission::Pocket { nation, area })
        }
        5 => {
            let nation = match old {
                true => other,
                false => Some(
                    read_nation(d, map, faction)?
                        .ok_or(DecodeError::Invalid("nation of the staff memory"))?,
                ),
            };
            let area = read_line(d, map)?;
            nation.map(|nation| Mission::Mainland { nation, area })
        }
        6 => Some(Mission::Breached),
        _ => return Err(DecodeError::Invalid("mission")),
    })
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
        steps,
        released,
        full,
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
    write_all(e, held, |e, Held { id, stage }| {
        e.u32(id.0);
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
            e.u32(corps.0);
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
    write_all(e, unrelieved, |e, RefusedRelief { hubs, edges, jams }| {
        write_all(e, hubs, |e, p| e.u32(p.0));
        for edges in [edges, jams] {
            write_all(e, edges, |e, (a, b)| {
                e.u32(a.0);
                e.u32(b.0);
            });
        }
    });
    e.u32(u32::try_from(*steps).unwrap_or(u32::MAX));
    write_all(e, released, |e, (id, tick)| {
        e.u32(id.0);
        e.u64(*tick);
    });
    write_all(e, full, |e, FullRail { a, b, since }| {
        e.u32(a.0);
        e.u32(b.0);
        e.u64(*since);
    });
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
        });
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
        held: read_all(d, 13, |d| {
            let id = WorkId(d.u32()?);
            let (kind, tick) = (d.u8()?, d.u64()?);
            let stage = match kind {
                1 => Stage::Pausing(tick),
                2 => Stage::Paused,
                3 => Stage::Resuming(tick),
                4 => Stage::Freed,
                _ => return Err(DecodeError::Invalid("held work")),
            };
            Ok(Held { id, stage })
        })?,
        given_up: read_all(d, 5, |d| {
            Ok(match d.u8()? {
                1 => GivenUp::Factory(read_province(d, map)?),
                2 => GivenUp::Rail(
                    read_line_of(d)?,
                    read_province(d, map)?,
                    read_province(d, map)?,
                ),
                3 => GivenUp::Corps(read_line_of(d)?, ArmyId(d.u32()?)),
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
        unrelieved: read_all(d, 12, |d| {
            let edge = |d: &mut Decoder<'_>| Ok((read_province(d, map)?, read_province(d, map)?));
            Ok(RefusedRelief {
                hubs: read_all(d, 4, |d| read_province(d, map))?,
                edges: read_all(d, 8, edge)?,
                jams: read_all(d, 8, edge)?,
            })
        })?,
        steps: read_count(d)?,
        released: read_all(d, 12, |d| Ok((WorkId(d.u32()?), d.u64()?)))?,
        full: read_all(d, 16, |d| {
            Ok(FullRail {
                a: read_province(d, map)?,
                b: read_province(d, map)?,
                since: d.u64()?,
            })
        })?,
        standings: {
            let mut standings = [Standing::default(); 9];
            for standing in &mut standings {
                *standing = Standing {
                    progress: match d.u8()? {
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
                        _ => return Err(DecodeError::Invalid("production line")),
                    },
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
            e.u32(corps.0);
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
            corps: ArmyId(d.u32()?),
        },
        _ => return Err(DecodeError::Invalid("work of the staff memory")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::objectives::Task;
    use sim::testkit::{add_army, grid};

    /// 맡은 나라를 적기 전의 형식으로 쓴다. 그때의 `codec.rs`를 그대로 옮긴 것이다.
    fn save_before_nations(map: &Map, desk: &Desk) -> Vec<u8> {
        fn mission(e: &mut Encoder, mission: &Mission) {
            match mission {
                Mission::Front { edges, .. } => {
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
                Mission::Pocket { area, .. } => {
                    e.u8(4);
                    write_line(e, area);
                }
                Mission::Mainland { area, .. } => {
                    e.u8(5);
                    write_line(e, area);
                }
                Mission::Breached => e.u8(6),
            }
        }
        let mut e = Encoder::new();
        MAGIC.iter().for_each(|&byte| e.u8(byte));
        e.u32(BEFORE_NATIONS);
        e.hash(&map.data_hash);
        e.u8(desk.faction.get());
        e.bool(desk.tick.is_some());
        e.u64(desk.tick.unwrap_or(0));
        write_all(&mut e, &desk.control, |e, f| {
            e.u8(f.map_or(0, FactionId::get))
        });
        write_all(&mut e, &desk.enemies, |e, enemy| {
            e.u32(enemy.location.0);
            e.bool(enemy.retreating);
        });
        write_all(&mut e, &desk.divisions, write_division);
        write_all(&mut e, &desk.armies, |e, a| {
            e.u32(a.id.0);
            e.str(&a.name);
            e.bool(a.field);
            e.bool(a.dissolved);
            write_army_id(e, a.parent);
            e.u8(1);
            e.bool(a.redeploy);
            e.u64(a.last_order_id);
            write_all(e, &a.order_ids, |e, id| e.u64(*id));
            write_all(e, &a.queue, mission);
            e.bool(a.running);
            e.u8(0);
            write_place(e, a.destination);
            write_line(e, &a.waypoints);
            write_shares(e, &a.pins);
            write_shares(e, &a.sectors);
            e.bool(a.sweep_lost);
        });
        e.u32(desk.founding);
        e.bool(false); // 정한 것
        e.write_len(0); // 소속을 바꾸는 명령
        e.write_len(0); // 낸 사단
        e.into_bytes()
    }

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
            Task::Occupy(vec![ProvinceId(0)]),
            Task::Front(ProvinceId(2)),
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

    #[test]
    fn a_plan_whose_nation_is_ours_unknown_or_out_of_order_is_refused() {
        let (map, desk) = desk(3);
        let [us, b, c] = [0, 1, 2].map(FactionId::from_index);
        for nations in [vec![us], vec![FactionId::from_index(5)], vec![c, b]] {
            let mut bad = desk.clone();
            let Mission::Front { nations: kept, .. } = &mut bad.armies[0].queue[1] else {
                panic!("the second order is a front")
            };
            *kept = nations;
            let bytes = save(&map, &bad, None, &Production::new(&map), &[], &[]);
            assert!(load(&map, desk.faction, &bytes).is_err());
        }
        let mut bad = desk.clone();
        bad.armies[0].queue[2] = Mission::Mainland {
            nation: us,
            area: Vec::new(),
        };
        assert!(
            load(
                &map,
                desk.faction,
                &save(&map, &bad, None, &Production::new(&map), &[], &[])
            )
            .is_err()
        );
    }

    /// 자동 생산 목록을 적기 전의 저장은 처음 차례의 목록으로, 모두 꺼진 채로 읽는다. 계획은 그대로다.
    #[test]
    fn a_plan_from_before_the_list_is_read_with_the_list_switched_off() {
        let (map, desk) = desk(3);
        let mut e = Encoder::new();
        MAGIC.iter().for_each(|&byte| e.u8(byte));
        e.u32(BEFORE_PRODUCTION);
        e.hash(&map.data_hash);
        e.u8(desk.faction.get());
        write_desk(&mut e, &desk);
        e.bool(false); // 정한 것
        e.write_len(0); // 소속을 바꾸는 명령
        e.write_len(0); // 낸 사단
        let bytes = e.into_bytes();
        let saved = load(&map, desk.faction, &bytes).unwrap();
        assert_eq!(saved.desk, desk);
        assert_eq!(saved.production, None);
        let staff = crate::Staff::load(map.clone(), desk.faction, &bytes).unwrap();
        assert_eq!(*staff.production(), ProductionList::standard(&map));
        let on = |&(line, on): &(Line, bool)| on && line.switchable();
        assert!(!staff.production().lines.iter().any(on));
    }

    #[test]
    fn an_old_plan_of_two_nations_is_read_as_the_other_nation() {
        let (map, desk) = desk(2);
        let bytes = save_before_nations(&map, &desk);
        let saved = load(&map, desk.faction, &bytes).unwrap().desk;
        let army = &saved.armies[0];
        assert_eq!(army.queue, desk.armies[0].queue);
        assert!(army.running);
        assert_eq!(army.ended, None);
        // 공장은 다음에 보는 뷰에서 안다.
        assert!(saved.factories.iter().all(|&level| level == 0));
    }

    #[test]
    fn an_old_plan_of_many_nations_ends_what_has_no_nation_and_stops() {
        let (map, desk) = desk(3);
        let bytes = save_before_nations(&map, &desk);
        let army = load(&map, desk.faction, &bytes).unwrap().desk.armies[0].clone();
        // 지역 점령만 남는다. 전선과 섬멸을 다른 뜻으로 바꾸지 않는다.
        assert_eq!(army.queue, desk.armies[0].queue[..1]);
        assert_eq!(army.order_ids, [1]);
        assert_eq!(army.ended, Some((2, Ending::Unknown)));
        assert!(!army.running);
        assert_eq!(army.wait, Some(Wait::Paused));
    }

    #[test]
    fn an_old_plan_that_loses_its_current_operation_forgets_its_sectors() {
        let (map, mut desk) = desk(3);
        desk.armies[0].remove_order(0);
        desk.armies[0].sectors = vec![(ProvinceId(2), ArmyId(1))];
        let bytes = save_before_nations(&map, &desk);
        let army = load(&map, desk.faction, &bytes).unwrap().desk.armies[0].clone();
        assert!(army.queue.is_empty() && army.sectors.is_empty());
        assert_eq!(army.ended, Some((2, Ending::Unknown)));
        assert_eq!((army.running, army.wait), (false, None));
    }
}
