//! 참모의 기억을 바이트로 쓰고 되읽는다.
//!
//! 브라우저가 판과 진영마다 저장해 두었다가 새로고침한 다음에 되읽는다. 방식은 코어의 정규 인코딩과
//! 같다([`sim::codec`]). 저장소의 내용은 믿을 수 없으므로, 되읽은 번호가 지도 안의 것인지까지 본다.
//!
//! 옛 형식 다섯도 읽는다. 다른 뜻이 되는 작전은 말없이 바꾸지 않고 끝내고, 남은 명령을 중지해 둔다.
//!
//! - 취소하라고 낸 일을 적기 전의 형식([`BEFORE_CANCELS`]): 뜻이 같다. 그대로 잇는다. 그때 내고 아직 적용되지 않은 취소는
//!   서버가 다시 알려 준다.
//! - 집결이 작전을 지우던 형식([`BEFORE_RALLY`]): 뜻이 같다. 그대로 잇는다.
//! - 전선이 접경 칸을 따라 이어진 구간만 맡던 형식([`BEFORE_LAND`]): 지금의 규칙으로 맡을 경계가 저장한
//!   것과 똑같은 전선만 잇는다([`objectives::adopt_front`]). 자동 생산 목록은 그대로 잇는다.
//! - 자동 생산 목록을 적기 전의 형식([`BEFORE_PRODUCTION`]): 전선은 위와 같이 보고, 목록은 모두 꺼 둔다.
//! - 작전이 맡은 나라를 적기 전의 형식([`BEFORE_NATIONS`]): 나라가 둘인 판이면 상대 나라를 맡은 것으로
//!   읽고(전선은 위와 같이 본다), 나라가 여럿인 판이면 무엇을 칠지 모르므로 전선과 섬멸을 끝낸다.

use alloc::collections::VecDeque;
use alloc::vec;
use alloc::vec::Vec;

use sim::{
    ArmyId, Command, DecodeError, Decoder, DivisionId, Encoder, FactionId, ProvinceId, UnitTypeId,
    WorkId,
};

use crate::army::{AfterRally, Army, Ending, Stance, Wait};
use crate::desk::Desk;
use crate::division::{Assignment, Division};
use crate::map::Map;
use crate::objectives::{self, Against, Enemy, Mission};
use crate::production::{
    Asked, AutoWork, Avoided, FullRail, GivenUp, Held, Line, Production, ProductionList, Progress,
    RefusedLink, RefusedRelief, Stage, Standing, Task as Job, TheirWork,
};

/// 맨 앞의 네 글자.
const MAGIC: [u8; 4] = *b"STAF";
/// 저장 형식의 번호. 모양이 바뀌면 올린다. 다른 번호로 쓴 것은 읽지 않는다.
const FORMAT: u32 = 7;
/// 플레이어가 취소하라고 낸 일을 적기 전의 형식. 읽기만 한다. 그 목록이 끝에 없을 뿐이다.
const BEFORE_CANCELS: u32 = 6;
/// 집결이 작전을 지우던 때의 형식. 읽기만 한다. 다 모였다는 표시와 집결 뒤에 할 일이 없고, 집결하는 조직에
/// 작전이 없다.
const BEFORE_RALLY: u32 = 5;
/// 전선이 접경 칸을 따라 이어진 구간만 맡던 때의 형식. 읽기만 한다.
const BEFORE_LAND: u32 = 4;
/// 자동 생산 목록을 적기 전의 형식. 읽기만 한다. 목록은 처음 차례로, 모두 꺼 둔 채로 시작하고, 전선은
/// [`BEFORE_LAND`]와 같다.
const BEFORE_PRODUCTION: u32 = 3;
/// 작전이 맡은 나라와 공장 레벨, 저절로 끝난 작전을 적기 전의 형식. 읽기만 한다.
const BEFORE_NATIONS: u32 = 2;

type Result<T> = core::result::Result<T, DecodeError>;

/// 읽는 형식.
#[derive(Debug, Clone, Copy)]
enum Form {
    Now,
    /// 집결이 끝난 뒤의 일을 적기 전. 그 밖에는 지금과 같다.
    BeforeRally,
    /// 전선에 누른 땅을 적기 전. 전선은 맡은 나라들과 맞댄 구간 하나였다.
    BeforeLand,
    /// 맡은 나라를 적기 전. 옛 전선과 섬멸은 우리 말고 모든 나라와 주인 없는 땅을 맡았으므로, 그런 나라가
    /// 하나뿐이면 그 나라(`other`)를 맡은 것으로 읽는다. 주인 없는 땅이 없으면 뜻이 같다. 여럿이면
    /// `None`이다.
    BeforeNations {
        other: Option<FactionId>,
    },
}

impl Form {
    /// 맡은 나라, 공장 레벨, 저절로 끝난 작전을 적기 전인가.
    fn before_nations(self) -> bool {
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
    write_all(&mut e, &production.cancelled, |e, c| e.u32(c.0.0));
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
    let others: Vec<_> = (0..map.factions)
        .map(FactionId::from_index)
        .filter(|&f| f != faction)
        .collect();
    let form = match (format, &others[..]) {
        (FORMAT | BEFORE_CANCELS, _) => Form::Now,
        (BEFORE_RALLY, _) => Form::BeforeRally,
        (BEFORE_LAND | BEFORE_PRODUCTION, _) => Form::BeforeLand,
        (BEFORE_NATIONS, &[other]) => Form::BeforeNations { other: Some(other) },
        (BEFORE_NATIONS, _) => Form::BeforeNations { other: None },
        _ => return Err(DecodeError::UnknownFormat(format)),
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
    let mut production = match format > BEFORE_PRODUCTION {
        true => Some(read_production(&mut d, map)?),
        false => None,
    };
    let postings = read_all(
        &mut d,
        Command::MIN_BYTES,
        |d| Ok(Command::decode(d)?.order),
    )?;
    let sent = read_all(&mut d, 4, |d| Ok(DivisionId(d.u32()?)))?;
    if let Some(production) = production.as_mut().filter(|_| format > BEFORE_CANCELS) {
        production.cancelled = read_all(&mut d, 4, |d| Ok((WorkId(d.u32()?), false)))?;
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

fn read_desk(d: &mut Decoder<'_>, map: &Map, faction: FactionId, form: Form) -> Result<Desk> {
    let seen = d.bool()?;
    let tick = d.u64()?;
    let control = read_all(d, 1, |d| Ok(FactionId::new(d.u8()?)))?;
    // 옛 형식에는 공장이 없다. 다음에 보는 뷰에서 안다.
    let factories = match form.before_nations() {
        true => vec![0; control.len()],
        false => read_all(d, 1, |d| d.u8())?,
    };
    let provinces = if seen { map.provinces.len() } else { 0 };
    // 옛 전선을 읽을 때 칸마다 본다.
    if control.len() != provinces {
        return Err(DecodeError::Invalid("staff memory"));
    }
    let ground = (map, &control[..], faction);
    let enemies = read_all(d, 5, |d| {
        Ok(Enemy {
            location: read_province(d, map)?,
            retreating: d.bool()?,
        })
    })?;
    let divisions = read_all(d, 1, |d| read_division(d, map))?;
    let armies = read_all(d, 1, |d| read_army(d, ground, form))?;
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
    let sound = desk.factories.len() == provinces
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
            Ending::Unknown => 1,
            Ending::Destroy => 2,
        });
    }
}

/// 작전을 읽을 때 보는 것: 지도, 저장한 때의 통제권, 우리 나라.
type Ground<'a> = (&'a Map, &'a [Option<FactionId>], FactionId);

fn read_army(d: &mut Decoder<'_>, ground: Ground<'_>, form: Form) -> Result<Army> {
    let (map, ..) = ground;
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
    let queue = read_all(d, 1, |d| read_mission(d, ground, form))?;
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
        after_rally: match form {
            Form::Now => match d.u8()? {
                0 => AfterRally::Resume,
                1 => AfterRally::Start,
                2 => AfterRally::Stopped,
                _ => return Err(DecodeError::Invalid("after the rally")),
            },
            _ => AfterRally::default(),
        },
        waypoints: read_line(d, map)?,
        pins: read_shares(d, map)?,
        sectors: read_shares(d, map)?,
        sweep_lost: d.bool()?,
        gathered: match form {
            Form::Now => d.bool()?,
            _ => false,
        },
        ended: match form.before_nations() || !d.bool()? {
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
    // 지금의 규칙으로 이을 수 없는 옛 작전은 끝내고, 남은 것은 플레이어가 다시 실행할 때까지 중지해 둔다.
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

/// 작전 하나. 옛 형식의 전선과 섬멸 가운데 지금의 규칙으로 이을 수 없는 것이면 `None`이다.
fn read_mission(d: &mut Decoder<'_>, ground: Ground<'_>, form: Form) -> Result<Option<Mission>> {
    let (map, control, faction) = ground;
    let (old, other) = match form {
        Form::Now | Form::BeforeRally | Form::BeforeLand => (false, None),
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
        1 if matches!(form, Form::Now | Form::BeforeRally) => {
            let against = match d.bool()? {
                false => Against::Everyone,
                true => Against::Land {
                    nation: read_nation(d, map, faction)?,
                    area: read_line(d, map)?,
                },
            };
            let edges = edges(d)?;
            Some(Mission::Front { against, edges })
        }
        1 => {
            let nations = nations(d)?;
            let edges = edges(d)?;
            // 뷰를 보기 전의 책상에는 통제권도 조직도 없다.
            if control.len() != map.provinces.len() {
                return Err(DecodeError::Invalid("staff memory"));
            }
            nations
                .and_then(|nations| objectives::adopt_front(map, control, faction, &nations, edges))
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
        cancelled: _, // 저장의 끝에 적는다
        doubts: _,    // 다시 들어오면 답이 오지 않는다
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
        cancelled: Vec::new(),
        doubts: Vec::new(),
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
    use crate::{Order, Staff};
    use sim::testkit::{add_army, grid};

    /// 옛 형식으로 쓴다. 그때의 `codec.rs`를 그대로 옮긴 것이다. 전선이 맡은 나라는 그 경계 너머의 나라이고,
    /// 생산 목록은 처음 것이다.
    fn save_old(map: &Map, desk: &Desk, format: u32) -> Vec<u8> {
        let nations = format > BEFORE_NATIONS;
        let mission = |e: &mut Encoder, mission: &Mission| match mission {
            Mission::Front { edges, .. } => {
                e.u8(1);
                if nations {
                    let owner = |q: ProvinceId| desk.control.get(q.index()).copied().flatten();
                    let beyond = |&(_, q): &(ProvinceId, ProvinceId)| owner(q);
                    let mut beyond: Vec<_> = edges.iter().filter_map(beyond).collect();
                    beyond.sort_unstable();
                    beyond.dedup();
                    write_all(e, &beyond, |e, &f| write_nation(e, Some(f)));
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
                if nations {
                    write_nation(e, *nation);
                }
                write_line(e, area);
            }
            Mission::Mainland { nation, area } => {
                e.u8(5);
                if nations {
                    write_nation(e, Some(*nation));
                }
                write_line(e, area);
            }
            Mission::Breached => e.u8(6),
        };
        let mut e = Encoder::new();
        MAGIC.iter().for_each(|&byte| e.u8(byte));
        e.u32(format);
        e.hash(&map.data_hash);
        e.u8(desk.faction.get());
        e.bool(desk.tick.is_some());
        e.u64(desk.tick.unwrap_or(0));
        write_all(&mut e, &desk.control, |e, f| {
            e.u8(f.map_or(0, FactionId::get))
        });
        if nations {
            write_all(&mut e, &desk.factories, |e, level| e.u8(*level));
        }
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
            if nations {
                e.bool(false);
            }
        });
        e.u32(desk.founding);
        e.bool(false); // 정한 것
        if format > BEFORE_PRODUCTION {
            write_production(&mut e, &Production::new(map));
        }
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

    /// 형식 6에는 끝의 취소하라고 낸 일이 없을 뿐이다. 나머지는 바이트까지 같다.
    #[test]
    fn a_plan_from_before_cancels_were_kept_is_read_as_it_is() {
        let (map, desk) = desk(3);
        let mut production = Production::new(&map);
        production.cancelled = vec![(WorkId(7), false), (WorkId(9), true)];
        let bytes = save(&map, &desk, None, &production, &[], &[DivisionId(4)]);
        let now = load(&map, desk.faction, &bytes).unwrap();
        let kept = now.production.unwrap().cancelled;
        assert_eq!(kept, [(WorkId(7), false), (WorkId(9), false)]);

        let mut tail = Encoder::new();
        write_all(&mut tail, &production.cancelled, |e, c| e.u32(c.0.0));
        let mut old = bytes[..bytes.len() - tail.into_bytes().len()].to_vec();
        old.splice(4..8, BEFORE_CANCELS.to_le_bytes());
        let old = load(&map, desk.faction, &old).unwrap();
        assert_eq!((old.desk, old.sent), (desk, vec![DivisionId(4)]));
        assert_eq!(old.production, Some(Production::new(&map)));
    }

    /// 형식 5에는 다 모였다는 표시만 없다.
    #[test]
    fn a_plan_from_before_a_rally_kept_the_operations_is_read_as_it_is() {
        let (map, desk) = desk(3);
        let mut bytes = save(&map, &desk, None, &Production::new(&map), &[], &[]);
        // 둘 다 하나뿐인 군단에 있다: 다 모였다는 표시는 작전이 끝난 까닭의 앞, 집결 뒤의 일은 빈 목록
        // 셋(다음 집결지, 지정, 구간)의 앞이다. 끝에서부터 센다.
        let mut tail = Encoder::new();
        tail.bool(false); // 끝난 작전
        tail.u32(desk.founding);
        tail.bool(false); // 정한 것
        write_production(&mut tail, &Production::new(&map));
        tail.write_len(0);
        tail.write_len(0);
        let mut cancels = Encoder::new();
        cancels.write_len(0);
        bytes.truncate(bytes.len() - cancels.into_bytes().len());
        let at = bytes.len() - tail.into_bytes().len() - 1;
        assert_eq!(bytes.remove(at), 0);
        let mut lists = Encoder::new();
        (0..3).for_each(|_| lists.write_len(0));
        lists.bool(false); // 잃은 소탕
        let at = at - lists.into_bytes().len() - 1;
        assert_eq!(bytes.remove(at), 1);
        bytes.splice(4..8, BEFORE_RALLY.to_le_bytes());
        assert_eq!(load(&map, desk.faction, &bytes).unwrap().desk, desk);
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

    /// 접경 칸을 따라 맡던 때의 전선은 맡을 경계가 그대로일 때만 잇는다.
    #[test]
    fn a_front_from_before_the_land_goes_on_only_with_the_same_borders() {
        for format in [BEFORE_LAND, BEFORE_PRODUCTION] {
            only_the_same_borders(format);
        }
    }

    fn only_the_same_borders(format: u32) {
        let (map, desk) = desk(3);
        let read = |desk: &Desk| {
            let bytes = save_old(&map, desk, format);
            load(&map, desk.faction, &bytes).unwrap().desk.armies[0].clone()
        };
        // 맡던 구간이 그 땅과의 경계 전부다.
        let same = read(&desk);
        assert_eq!(same.queue, desk.armies[0].queue);
        assert!(same.running && same.ended.is_none());
        // 맡던 구간은 일부다: 지금의 규칙으로 이으면 군이 다른 구간까지 퍼진다.
        let mut part = desk.clone();
        let Mission::Front { edges, .. } = &mut part.armies[0].queue[1] else {
            panic!("the second order is a front")
        };
        edges.truncate(2);
        let ended = read(&part);
        assert_eq!(ended.order_ids, [1, 3]);
        assert_eq!(ended.ended, Some((2, Ending::Unknown)));
        assert_eq!((ended.running, ended.wait), (false, Some(Wait::Paused)));
        // 두 나라를 함께 맡던 전선은 경계가 내 땅의 적대 경계 전부여도 잇지 않는다. 나라를 가리지 않는
        // 전선은 뒤에 맞댄 다른 나라까지 맡는다.
        let mut both = desk.clone();
        both.control[3] = Some(FactionId::from_index(2));
        assert_eq!(read(&both).ended, Some((2, Ending::Unknown)));
        // 맡던 나라의 번호가 어긋났거나 우리 나라면 받지 않는다.
        both.control[12] = Some(desk.faction);
        let bytes = save_old(&map, &both, format);
        assert!(load(&map, desk.faction, &bytes).is_err());
    }

    /// 옛 형식은 읽으면서 통제권을 본다. 망가진 바이트여도 멈추지 않고 거부한다.
    #[test]
    fn damaged_old_plans_are_refused_without_a_panic() {
        let (map, desk) = desk(2);
        for format in [BEFORE_LAND, BEFORE_PRODUCTION, BEFORE_NATIONS] {
            let whole = save_old(&map, &desk, format);
            let mut read = 0;
            for at in 41..whole.len() {
                for value in [0, 1, 2, 200] {
                    let mut bytes = whole.clone();
                    bytes[at] = value;
                    read += usize::from(load(&map, desk.faction, &bytes).is_ok());
                }
            }
            assert!(read > 0);
            for end in 0..whole.len() {
                assert!(load(&map, desk.faction, &whole[..end]).is_err(), "{end}");
            }
            // 뷰를 본 적이 없다면서 조직에 전선이 있다.
            let mut unseen = desk.clone();
            unseen.tick = None;
            unseen.control.clear();
            unseen.factories.clear();
            let bytes = save_old(&map, &unseen, format);
            assert!(load(&map, desk.faction, &bytes).is_err());
        }
    }

    /// 벌인 일과 취소한 것이 든 생산 목록. 잘리면 거부하고, 망가졌는데 읽힌 것도 계획을 내고 다시 저장한다.
    #[test]
    fn a_damaged_production_list_at_work_never_brings_the_staff_down() {
        let (map, us, old) = played_in_format_4();
        let now = Staff::load(map.clone(), us, &old).unwrap().save();
        for whole in [old, now] {
            for end in 0..whole.len() {
                assert!(load(&map, us, &whole[..end]).is_err(), "{end}");
            }
            let mut read = 0;
            for at in 41..whole.len() {
                for value in [0, 1, 2, 200] {
                    let mut bytes = whole.clone();
                    bytes[at] = value;
                    if let Ok(mut staff) = Staff::load(map.clone(), us, &bytes) {
                        staff.commands();
                        let again = staff.save();
                        assert!(load(&map, us, &again).is_ok(), "{at} {value}");
                        read += 1;
                    }
                }
            }
            assert!(read > 0);
        }
    }

    /// 자동 생산 목록을 적기 전의 저장은 처음 차례의 목록으로, 모두 꺼진 채로 읽는다. 계획은 그대로다.
    #[test]
    fn a_plan_from_before_the_list_is_read_with_the_list_switched_off() {
        let (map, desk) = desk(3);
        let bytes = save_old(&map, &desk, BEFORE_PRODUCTION);
        let saved = load(&map, desk.faction, &bytes).unwrap();
        assert_eq!(saved.desk, desk);
        assert_eq!(saved.production, None);
        let staff = Staff::load(map.clone(), desk.faction, &bytes).unwrap();
        assert_eq!(*staff.production(), ProductionList::standard(&map));
        let on = |&(line, on): &(Line, bool)| on && line.switchable();
        assert!(!staff.production().lines.iter().any(on));
    }

    /// 형식 4를 쓰던 코드(`d2fc65c`)가 진짜로 저장한 것과, 그 지도와 나라. 그 판은 31틱을 돌린 것이고, 켠
    /// 줄들이 일을 벌이고 있으며, 생산 시설 하나는 플레이어가 취소했다. 지도의 해시만 지금 것으로 바꾼다.
    fn played_in_format_4() -> (Map, FactionId, Vec<u8>) {
        let mut world = grid(8, 4, 2, 0);
        let mut lake = world.terrains[0].clone();
        lake.passable = false;
        world.terrains.push(lake);
        for province in &mut world.provinces[11..16] {
            province.terrain = sim::TerrainId(1);
        }
        let map = Map::of(&world);
        let us = FactionId::from_index(0);
        let mut bytes = include_bytes!("../../../testdata/staff-memory/format-4.bin").to_vec();
        assert_eq!(bytes[4..8], BEFORE_LAND.to_le_bytes());
        let mut head = Encoder::new();
        head.hash(&map.data_hash);
        bytes.splice(8..40, head.into_bytes());
        (map, us, bytes)
    }

    #[test]
    fn a_plan_saved_in_format_4_keeps_its_production_list() {
        let (map, us, bytes) = played_in_format_4();
        // 목록의 설정, 벌인 일, 취소한 것, 줄마다의 형편까지 한 바이트도 다르지 않다.
        let saved = load(&map, us, &bytes).unwrap();
        let mut production = Encoder::new();
        write_production(&mut production, &saved.production.unwrap());
        let production = production.into_bytes();
        assert!(production.len() > 500);
        assert!(bytes.windows(production.len()).any(|w| w == production));

        let mut staff = Staff::load(map.clone(), us, &bytes).unwrap();
        let list = ProductionList {
            lines: vec![
                (Line::Fighting, true),
                (Line::Resting, true),
                (Line::Factories, true),
                (Line::Front, true),
                (Line::Connect, true),
                (Line::Rails, false),
                (Line::Stock, true),
                (Line::Manual, true),
                (Line::Raise, true),
            ],
            stock: 300,
            raise: UnitTypeId(0),
            per_corps: Some(4),
            works: 5,
        };
        assert_eq!(*staff.production(), list);
        assert_eq!(staff.auto_works().len(), 7);
        assert_eq!(staff.given_up(Line::Factories), 1);

        // A의 전선은 호수 위쪽의 땅과 맞댄 경계 전부라 잇는다. B의 것은 아군 땅에 갇힌 칸과 호수 아래쪽의
        // 땅을 함께 맡고 있어 끝낸다.
        let armies: Vec<_> = staff.armies().cloned().collect();
        let edges = |a: &Army| match &a.queue[..] {
            [Mission::Front { edges, .. }] => edges.clone(),
            _ => Vec::new(),
        };
        assert_eq!(edges(&armies[0]), [(ProvinceId(3), ProvinceId(4))]);
        assert!(armies[0].running && armies[0].ended.is_none());
        assert!(armies[1].queue.is_empty() && !armies[1].running);
        assert_eq!(armies[1].ended, Some((1, Ending::Unknown)));

        // 이어서 쓰고, 지금 형식으로 저장해도 그대로다.
        let army = ArmyId(2);
        let task = Task::Front(ProvinceId(19));
        let front = Order::Queue {
            army,
            order_id: 2,
            task,
        };
        staff.order(&front).unwrap();
        let now = staff.save();
        assert_eq!(now[4..8], FORMAT.to_le_bytes());
        let mut again = Staff::load(map, us, &now).unwrap();
        assert_eq!(*again.production(), list);
        assert_eq!(again.auto_works(), staff.auto_works());
        assert!(again.armies().eq(staff.armies()));
    }

    #[test]
    fn an_old_plan_of_two_nations_is_read_as_the_other_nation() {
        let (map, desk) = desk(2);
        let bytes = save_old(&map, &desk, BEFORE_NATIONS);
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
        let bytes = save_old(&map, &desk, BEFORE_NATIONS);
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
        let bytes = save_old(&map, &desk, BEFORE_NATIONS);
        let army = load(&map, desk.faction, &bytes).unwrap().desk.armies[0].clone();
        assert!(army.queue.is_empty() && army.sectors.is_empty());
        assert_eq!(army.ended, Some((2, Ending::Unknown)));
        assert_eq!((army.running, army.wait), (false, None));
    }
}
