//! 정규 인코딩, 상태 해시, 데이터 해시(state.md §5, tick.md §7).
//!
//! 상태를 바이트열로 바꾸는 방법은 하나뿐이다.
//! - 정수는 고정 폭 little-endian, `bool`은 1바이트(0 또는 1),
//! - 문자열과 배열은 `u32` 길이 뒤에 원소,
//! - 맨 앞에 형식 버전(`u32`), 이어서 [`State`]의 필드 순서대로.
//!
//! 이 바이트열이 상태 해시의 입력이고, 스냅샷의 본문이다. 명령 기록도 같은 방식으로
//! 쓴다. 인코더가 하나이므로 "스냅샷에 들어가는 것 = 해시가 덮는 것"이 보장된다.
//!
//! **필드를 빠뜨리지 않는 방법.** 인코딩하는 함수는 구조체를 `..` 없이 필드마다 이름을
//! 대어 풀어 쓴다(`let State { tick, seed, .. }`가 아니라 모든 필드를 적는다). 구조체에
//! 필드를 더하면 이 함수들이 컴파일되지 않으므로, 인코딩에 넣는 것을 잊을 수 없다.

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

use sha2::{Digest, Sha256};

use crate::command::{Build, Command, Membership, Order};
use crate::id::{ArmyId, CommanderId, DivisionId, FactionId, ProvinceId, UnitTypeId, WorkId};
use crate::state::{
    Army, Assignment, Division, Entry, FactionState, ProvinceState, Rail, Role, Shortage, State,
    Wait,
};
use crate::verdict::Defeat;
use crate::works::{Claimant, Job, Work};
use crate::world::{
    BuildRules, Commander, EconomyRules, Edge, Faction, InitialArmy, InitialDivision,
    ModeThreshold, OperationRules, Province, River, Rules, Terrain, UnitType, World,
};
use crate::{DestroyKind, Mission, Task};

/// 상태와 데이터의 인코딩 형식 버전. 2에서 군과 작전의 필드가 들어왔다(operations-plan.md §5.11).
/// 3에서 진영의 예비 병력이 들어왔다(m2-plan.md §7). 4에서 군의 단계에 종류가 붙고 구역과
/// 멈춤 표시와 알림이, 프로빈스에 해안 표시가 들어왔다(attack-lines-plan.md §5.10).
/// 5에서 군의 전선과 작업 대기열, 사단의 배정, 규칙의 대기열 한도를 기록한다.
/// 6에서 추적 중인 모든 작전과 야전군의 소속 및 분담을 기록한다.
/// 7에서 조직별 명령 번호, 섬멸 지정 의도, 집결 재공격 대기와 새 공격의 최소 조직력을 기록한다.
/// 8에서 사단의 전투 자리를 하나로 합치고, 적 칸에 떠나온 칸과 들어온 틱을 기록한다.
/// 9에서 예비 병력과 주(州)가 빠지고 시설, 허브의 재고, 철도, 경제의 장부와 상수, 잃은 사단의 수와
/// 진 까닭, 제한 시간이 들어왔다.
/// 10에서 칸 목록으로 내리는 이동과 정지가 들어왔다.
const FORMAT: u32 = 10;

/// SHA-256 해시 값.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Hash(pub [u8; 32]);

impl Hash {
    /// 바이트열의 SHA-256.
    pub fn of(bytes: &[u8]) -> Self {
        Self(Sha256::digest(bytes).into())
    }
}

/// 소문자 16진수 64글자로 쓴다. 기준 자료와 로그가 이 형식이다.
impl fmt::Display for Hash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for byte in self.0 {
            write!(f, "{byte:02x}")?;
        }
        Ok(())
    }
}

/// 인코딩을 읽을 수 없을 때의 오류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodeError {
    /// 값을 다 읽기 전에 입력이 끝났다.
    Truncated,
    /// 값을 다 읽었는데 입력이 남았다.
    TrailingBytes,
    /// 형식 버전이 다르다.
    UnknownFormat(u32),
    /// 값이 그 자리에 올 수 없다. 무엇이 잘못됐는지를 담는다.
    Invalid(&'static str),
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated => f.write_str("sim: corrupt encoding: input ends too early"),
            Self::TrailingBytes => f.write_str("sim: corrupt encoding: trailing bytes"),
            Self::UnknownFormat(v) => write!(f, "sim: corrupt encoding: unknown format {v}"),
            Self::Invalid(what) => write!(f, "sim: corrupt encoding: invalid {what}"),
        }
    }
}

impl core::error::Error for DecodeError {}

/// 정규 인코딩으로 값을 바이트열 끝에 붙인다.
#[derive(Debug, Default)]
pub struct Encoder {
    bytes: Vec<u8>,
}

impl Encoder {
    /// 빈 인코더.
    pub fn new() -> Self {
        Self::default()
    }

    /// 이미 있는 버퍼 끝에 이어 쓴다. 버퍼를 다시 써서 할당을 줄일 때 쓴다.
    pub fn with_buffer(bytes: Vec<u8>) -> Self {
        Self { bytes }
    }

    /// 지금까지 쓴 바이트열.
    pub fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }

    /// `u8`.
    pub fn u8(&mut self, v: u8) {
        self.bytes.push(v);
    }

    /// `u16`.
    pub fn u16(&mut self, v: u16) {
        self.bytes.extend_from_slice(&v.to_le_bytes());
    }

    /// `u32`.
    pub fn u32(&mut self, v: u32) {
        self.bytes.extend_from_slice(&v.to_le_bytes());
    }

    /// `u64`.
    pub fn u64(&mut self, v: u64) {
        self.bytes.extend_from_slice(&v.to_le_bytes());
    }

    /// `i32`. 2의 보수 그대로 쓴다.
    pub fn i32(&mut self, v: i32) {
        self.bytes.extend_from_slice(&v.to_le_bytes());
    }

    /// `i64`. 2의 보수 그대로 쓴다.
    pub fn i64(&mut self, v: i64) {
        self.bytes.extend_from_slice(&v.to_le_bytes());
    }

    /// `bool`: 1바이트, 참이면 1.
    pub fn bool(&mut self, v: bool) {
        self.u8(u8::from(v));
    }

    /// 배열이나 문자열의 길이.
    pub fn write_len(&mut self, len: usize) {
        self.u32(u32::try_from(len).expect("길이는 u32에 들어간다"));
    }

    /// 문자열: 바이트 길이 뒤에 UTF-8 바이트.
    pub fn str(&mut self, s: &str) {
        self.write_len(s.len());
        self.bytes.extend_from_slice(s.as_bytes());
    }

    /// 바이트열: 길이 뒤에 바이트.
    pub fn bytes(&mut self, bytes: &[u8]) {
        self.write_len(bytes.len());
        self.bytes.extend_from_slice(bytes);
    }

    /// 해시: 길이 없이 32바이트 그대로. 해시는 늘 32바이트라 길이를 적지 않는다.
    pub fn hash(&mut self, hash: &Hash) {
        self.bytes.extend_from_slice(&hash.0);
    }
}

/// 정규 인코딩을 앞에서부터 읽는다. 잘못된 입력은 `Err`로 알린다.
#[derive(Debug)]
pub struct Decoder<'a> {
    // 읽을 바이트열을 빌려 둔다. 읽은 만큼 앞을 잘라 낸다. 수명 `'a`는 "빌린 바이트열이
    // 살아 있는 동안만 이 Decoder도 쓸 수 있다"는 표시다.
    rest: &'a [u8],
}

impl<'a> Decoder<'a> {
    /// 바이트열을 읽기 시작한다.
    pub fn new(bytes: &'a [u8]) -> Self {
        Self { rest: bytes }
    }

    /// 모두 읽었는지 확인한다.
    pub fn finish(self) -> Result<(), DecodeError> {
        if self.rest.is_empty() {
            Ok(())
        } else {
            Err(DecodeError::TrailingBytes)
        }
    }

    /// 앞에서 `N`바이트를 떼어 낸다.
    fn take<const N: usize>(&mut self) -> Result<[u8; N], DecodeError> {
        let (head, tail) = self
            .rest
            .split_first_chunk::<N>()
            .ok_or(DecodeError::Truncated)?;
        self.rest = tail;
        Ok(*head)
    }

    /// `u8`.
    pub fn u8(&mut self) -> Result<u8, DecodeError> {
        Ok(u8::from_le_bytes(self.take()?))
    }

    /// `u16`.
    pub fn u16(&mut self) -> Result<u16, DecodeError> {
        Ok(u16::from_le_bytes(self.take()?))
    }

    /// `u32`.
    pub fn u32(&mut self) -> Result<u32, DecodeError> {
        Ok(u32::from_le_bytes(self.take()?))
    }

    /// `u64`.
    pub fn u64(&mut self) -> Result<u64, DecodeError> {
        Ok(u64::from_le_bytes(self.take()?))
    }

    /// `i32`.
    pub fn i32(&mut self) -> Result<i32, DecodeError> {
        Ok(i32::from_le_bytes(self.take()?))
    }

    /// `i64`.
    pub fn i64(&mut self) -> Result<i64, DecodeError> {
        Ok(i64::from_le_bytes(self.take()?))
    }

    /// `bool`. 0과 1 밖의 값은 오류다.
    pub fn bool(&mut self) -> Result<bool, DecodeError> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(DecodeError::Invalid("bool")),
        }
    }

    /// 배열의 길이. 원소마다 적어도 `min_element_size`바이트가 남아 있어야 한다.
    ///
    /// 망가진 입력이 큰 길이를 적어 큰 할당을 일으키지 못하게 미리 확인한다.
    pub fn read_len(&mut self, min_element_size: usize) -> Result<usize, DecodeError> {
        let len = usize::try_from(self.u32()?).map_err(|_| DecodeError::Truncated)?;
        let needed = len
            .checked_mul(min_element_size)
            .ok_or(DecodeError::Truncated)?;
        if needed > self.rest.len() {
            return Err(DecodeError::Truncated);
        }
        Ok(len)
    }

    /// 바이트열(길이 뒤에 바이트). 복사하지 않고 입력의 그 부분을 빌려준다.
    pub fn bytes(&mut self) -> Result<&'a [u8], DecodeError> {
        let len = self.read_len(1)?;
        let (head, tail) = self.rest.split_at(len);
        self.rest = tail;
        Ok(head)
    }

    /// 해시(길이 없는 32바이트).
    pub fn hash(&mut self) -> Result<Hash, DecodeError> {
        Ok(Hash(self.take()?))
    }

    /// 문자열.
    pub fn str(&mut self) -> Result<String, DecodeError> {
        let len = self.read_len(1)?;
        let (head, tail) = self.rest.split_at(len);
        self.rest = tail;
        let s = core::str::from_utf8(head).map_err(|_| DecodeError::Invalid("UTF-8 string"))?;
        Ok(String::from(s))
    }
}

/// 자리를 인코딩의 번호로: 0 = 참가 안 함, 1 = 예비대, 2 = 전선.
fn role_code(role: Option<Role>) -> u8 {
    match role {
        None => 0,
        Some(Role::Reserve) => 1,
        Some(Role::Front) => 2,
    }
}

fn decode_role(code: u8) -> Result<Option<Role>, DecodeError> {
    match code {
        0 => Ok(None),
        1 => Ok(Some(Role::Reserve)),
        2 => Ok(Some(Role::Front)),
        _ => Err(DecodeError::Invalid("combat role")),
    }
}

/// 모자란 까닭을 정규 인코딩의 번호로 바꾼다. 0은 모자라지 않을 때다.
pub fn shortage_code(shortage: Option<Shortage>) -> u8 {
    match shortage {
        None => 0,
        Some(Shortage::NoHub) => 1,
        Some(Shortage::Severed) => 2,
        Some(Shortage::Stock) => 3,
        Some(Shortage::Throughput) => 4,
        Some(Shortage::Rail) => 5,
        Some(Shortage::Retreating) => 6,
    }
}

fn decode_shortage(code: u8) -> Result<Option<Shortage>, DecodeError> {
    Ok(match code {
        0 => None,
        1 => Some(Shortage::NoHub),
        2 => Some(Shortage::Severed),
        3 => Some(Shortage::Stock),
        4 => Some(Shortage::Throughput),
        5 => Some(Shortage::Rail),
        6 => Some(Shortage::Retreating),
        _ => return Err(DecodeError::Invalid("division shortage")),
    })
}

/// 진영이 진 까닭을 정규 인코딩의 번호로 바꾼다. 0은 지지 않았을 때다.
fn defeat_code(defeat: Option<Defeat>) -> u8 {
    match defeat {
        None => 0,
        Some(Defeat::Surrendered) => 1,
        Some(Defeat::NoLand) => 2,
    }
}

fn decode_defeat(code: u8) -> Result<Option<Defeat>, DecodeError> {
    Ok(match code {
        0 => None,
        1 => Some(Defeat::Surrendered),
        2 => Some(Defeat::NoLand),
        _ => return Err(DecodeError::Invalid("faction defeat")),
    })
}

/// 진영을 인코딩의 번호로: 0 = 없음.
fn faction_code(faction: Option<FactionId>) -> u8 {
    faction.map_or(0, FactionId::get)
}

/// 군을 인코딩의 번호로: 0 = 없음.
fn army_code(army: Option<ArmyId>) -> u32 {
    army.map_or(0, |a| a.0)
}

fn decode_army(code: u32) -> Option<ArmyId> {
    (code != 0).then_some(ArmyId(code))
}

/// 지휘관을 인코딩의 번호로: 0 = 없음.
fn commander_code(commander: Option<CommanderId>) -> u16 {
    commander.map_or(0, CommanderId::get)
}

fn assignment_code(assignment: Assignment) -> u8 {
    match assignment {
        Assignment::Idle => 0,
        Assignment::Manual => 1,
        Assignment::Hold => 2,
        Assignment::Rally => 3,
        Assignment::Occupy => 4,
        Assignment::Recovering => 5,
        Assignment::Withdraw => 6,
    }
}

fn decode_assignment(code: u8) -> Result<Assignment, DecodeError> {
    match code {
        0 => Ok(Assignment::Idle),
        1 => Ok(Assignment::Manual),
        2 => Ok(Assignment::Hold),
        3 => Ok(Assignment::Rally),
        4 => Ok(Assignment::Occupy),
        5 => Ok(Assignment::Recovering),
        6 => Ok(Assignment::Withdraw),
        _ => Err(DecodeError::Invalid("division assignment")),
    }
}

/// 프로빈스의 줄: 길이 뒤에 번호들.
fn encode_line(encoder: &mut Encoder, line: &[ProvinceId]) {
    encoder.write_len(line.len());
    for p in line {
        encoder.u32(p.0);
    }
}

fn decode_line(d: &mut Decoder<'_>) -> Result<Vec<ProvinceId>, DecodeError> {
    let len = d.read_len(4)?;
    let mut line = Vec::with_capacity(len);
    for _ in 0..len {
        line.push(ProvinceId(d.u32()?));
    }
    Ok(line)
}

/// 대기 사유를 정규 인코딩의 번호로 바꾼다. 0은 대기 사유가 없을 때다.
pub fn wait_code(wait: Option<Wait>) -> u8 {
    match wait {
        None => 0,
        Some(Wait::Start) => 1,
        Some(Wait::Paused) => 2,
        Some(Wait::Failed) => 3,
        Some(Wait::NoPath) => 4,
        Some(Wait::NoDivisions) => 5,
        Some(Wait::Partial) => 6,
        Some(Wait::Recovering) => 7,
        Some(Wait::NoTargets) => 8,
    }
}

fn decode_wait(code: u8) -> Result<Option<Wait>, DecodeError> {
    Ok(match code {
        0 => None,
        1 => Some(Wait::Start),
        2 => Some(Wait::Paused),
        3 => Some(Wait::Failed),
        4 => Some(Wait::NoPath),
        5 => Some(Wait::NoDivisions),
        6 => Some(Wait::Partial),
        7 => Some(Wait::Recovering),
        8 => Some(Wait::NoTargets),
        _ => return Err(DecodeError::Invalid("army wait")),
    })
}

impl Task {
    fn encode(&self, e: &mut Encoder) {
        match self {
            Self::Front(p) => {
                e.u8(1);
                e.u32(p.0);
            }
            Self::Destroy {
                point,
                kind,
                area_hash,
            } => {
                e.u8(2);
                e.u32(point.0);
                e.u8(match kind {
                    DestroyKind::Sweep => 3,
                    DestroyKind::Pocket => 4,
                    DestroyKind::Mainland => 5,
                });
                e.u64(*area_hash);
            }
            Self::Occupy(v) => {
                e.u8(3);
                encode_line(e, v);
            }
        }
    }
    fn decode(d: &mut Decoder<'_>) -> Result<Self, DecodeError> {
        Ok(match d.u8()? {
            1 => Self::Front(ProvinceId(d.u32()?)),
            2 => Self::Destroy {
                point: ProvinceId(d.u32()?),
                kind: match d.u8()? {
                    3 => DestroyKind::Sweep,
                    4 => DestroyKind::Pocket,
                    5 => DestroyKind::Mainland,
                    _ => return Err(DecodeError::Invalid("destroy kind")),
                },
                area_hash: d.u64()?,
            },
            3 => Self::Occupy(decode_line(d)?),
            _ => return Err(DecodeError::Invalid("task")),
        })
    }
}

impl Mission {
    /// 지정 시점에 확정한 명령 유형과 지금까지 추적한 전체 집합을 기록한다.
    pub fn encode(&self, e: &mut Encoder) {
        match self {
            Self::Front(edges) => {
                e.u8(1);
                e.write_len(edges.len());
                for &(a, b) in edges {
                    e.u32(a.0);
                    e.u32(b.0);
                }
            }
            Self::Occupy(v) => {
                e.u8(2);
                encode_line(e, v);
            }
            Self::Sweep { territory, targets } => {
                e.u8(3);
                encode_line(e, territory);
                encode_line(e, targets);
            }
            Self::Pocket(v) => {
                e.u8(4);
                encode_line(e, v);
            }
            Self::Mainland(v) => {
                e.u8(5);
                encode_line(e, v);
            }
            Self::Breached => e.u8(6),
        }
    }
    fn decode(d: &mut Decoder<'_>) -> Result<Self, DecodeError> {
        Ok(match d.u8()? {
            1 => Self::Front(
                (0..d.read_len(8)?)
                    .map(|_| Ok((ProvinceId(d.u32()?), ProvinceId(d.u32()?))))
                    .collect::<Result<_, DecodeError>>()?,
            ),
            2 => Self::Occupy(decode_line(d)?),
            3 => Self::Sweep {
                territory: decode_line(d)?,
                targets: decode_line(d)?,
            },
            4 => Self::Pocket(decode_line(d)?),
            5 => Self::Mainland(decode_line(d)?),
            6 => Self::Breached,
            _ => return Err(DecodeError::Invalid("mission")),
        })
    }
}

impl State {
    /// 정규 인코딩을 `encoder`에 쓴다.
    pub fn encode(&self, encoder: &mut Encoder) {
        let State {
            tick,
            seed,
            provinces,
            rails,
            divisions,
            armies,
            factions,
        } = self;
        encoder.u32(FORMAT);
        encoder.u64(*tick);
        encoder.u64(*seed);
        encoder.write_len(provinces.len());
        for province in provinces {
            let ProvinceState {
                controller,
                in_battle,
                factory,
                hub,
                factory_work,
                hub_work,
                stock,
                load,
            } = province;
            encoder.u8(faction_code(*controller));
            encoder.bool(*in_battle);
            encoder.u8(*factory);
            encoder.u8(*hub);
            encoder.i64(*factory_work);
            encoder.i64(*hub_work);
            encoder.i64(*stock);
            encoder.i64(*load);
        }
        encoder.write_len(rails.len());
        for rail in rails {
            let Rail {
                a,
                b,
                level,
                work,
                flow,
            } = rail;
            encoder.u32(a.0);
            encoder.u32(b.0);
            encoder.u8(*level);
            encoder.i64(*work);
            encoder.i64(*flow);
        }
        encoder.write_len(divisions.len());
        for division in divisions {
            division.encode(encoder);
        }
        encoder.write_len(armies.len());
        for army in armies {
            army.encode(encoder);
        }
        encoder.write_len(factions.len());
        for faction in factions {
            let FactionState {
                potential,
                gathered,
                repaired,
                built,
                mustered,
                wasted,
                raised,
                last_work,
                works,
                order,
                lost,
                defeat,
            } = faction;
            for v in [potential, gathered, repaired, built, mustered, wasted] {
                encoder.i64(*v);
            }
            encoder.write_len(raised.len());
            for n in raised {
                encoder.u32(*n);
            }
            encoder.u32(*last_work);
            encoder.write_len(works.len());
            for work in works {
                work.encode(encoder);
            }
            encoder.write_len(order.len());
            for claimant in order {
                claimant.encode(encoder);
            }
            encoder.u32(*lost);
            encoder.u8(defeat_code(*defeat));
        }
    }

    /// 정규 인코딩한 바이트열.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut encoder = Encoder::new();
        self.encode(&mut encoder);
        encoder.into_bytes()
    }

    /// 상태 해시: 정규 인코딩의 SHA-256(tick.md §7).
    pub fn hash(&self) -> Hash {
        Hash::of(&self.to_bytes())
    }

    /// 정규 인코딩을 읽는다. 바이트열 전체가 상태 하나여야 한다.
    pub fn decode(bytes: &[u8]) -> Result<State, DecodeError> {
        let mut d = Decoder::new(bytes);
        let format = d.u32()?;
        if format != FORMAT {
            return Err(DecodeError::UnknownFormat(format));
        }
        let tick = d.u64()?;
        let seed = d.u64()?;
        // 프로빈스 하나는 36바이트, 철도 하나는 25바이트다.
        let province_count = d.read_len(36)?;
        let mut provinces = Vec::with_capacity(province_count);
        for _ in 0..province_count {
            provinces.push(ProvinceState {
                controller: FactionId::new(d.u8()?),
                in_battle: d.bool()?,
                factory: d.u8()?,
                hub: d.u8()?,
                factory_work: d.i64()?,
                hub_work: d.i64()?,
                stock: d.i64()?,
                load: d.i64()?,
            });
        }
        let rail_count = d.read_len(25)?;
        let mut rails = Vec::with_capacity(rail_count);
        for _ in 0..rail_count {
            rails.push(Rail {
                a: ProvinceId(d.u32()?),
                b: ProvinceId(d.u32()?),
                level: d.u8()?,
                work: d.i64()?,
                flow: d.i64()?,
            });
        }
        // 사단 하나는 적어도 81바이트다: 이름과 경로가 비어 있을 때의 고정 폭 필드의 합
        // (4 + 1 + 2 + 4 + 4 + 4 + 4 + 4 + 1 + 8 + 1 + 1 + 1 + 4 + 8 + 4 + 4 + 8 + 4 + 1 + 4 + 1 + 4).
        let division_count = d.read_len(81)?;
        let mut divisions = Vec::with_capacity(division_count);
        for _ in 0..division_count {
            divisions.push(Division::decode(&mut d)?);
        }
        // 조직의 가변 필드를 제외한 최소 크기는 50바이트다.
        let army_count = d.read_len(50)?;
        let mut armies = Vec::with_capacity(army_count);
        for _ in 0..army_count {
            armies.push(Army::decode(&mut d)?);
        }
        // 진영 하나는 일과 차례가 비어 있을 때 69바이트다(장부의 수 여섯, 길이 셋, 일의 번호, 잃은
        // 사단의 수, 진 까닭).
        let faction_count = d.read_len(69)?;
        let mut factions = Vec::with_capacity(faction_count);
        for _ in 0..faction_count {
            factions.push(FactionState {
                potential: d.i64()?,
                gathered: d.i64()?,
                repaired: d.i64()?,
                built: d.i64()?,
                mustered: d.i64()?,
                wasted: d.i64()?,
                raised: (0..d.read_len(4)?)
                    .map(|_| d.u32())
                    .collect::<Result<_, _>>()?,
                last_work: d.u32()?,
                works: (0..d.read_len(20)?)
                    .map(|_| Work::decode(&mut d))
                    .collect::<Result<_, _>>()?,
                order: (0..d.read_len(1)?)
                    .map(|_| Claimant::decode(&mut d))
                    .collect::<Result<_, _>>()?,
                lost: d.u32()?,
                defeat: decode_defeat(d.u8()?)?,
            });
        }
        d.finish()?;
        Ok(State {
            tick,
            seed,
            provinces,
            rails,
            divisions,
            armies,
            factions,
        })
    }
}

impl Work {
    /// 번호, 종류, 본문, 멈춤, 받은 양, 까닭.
    pub fn encode(&self, e: &mut Encoder) {
        let Work {
            id,
            job,
            paused,
            received,
            shortage,
        } = self;
        e.u32(id.0);
        match *job {
            Job::Factory { at, level } => {
                e.u8(1);
                e.u32(at.0);
                e.u8(level);
            }
            Job::Hub { at, level } => {
                e.u8(2);
                e.u32(at.0);
                e.u8(level);
            }
            Job::Rail { a, b, level } => {
                e.u8(3);
                e.u32(a.0);
                e.u32(b.0);
                e.u8(level);
            }
            Job::Raise {
                at,
                unit_type,
                army,
                progress,
            } => {
                e.u8(4);
                e.u32(at.0);
                e.u16(unit_type.0);
                e.u32(army_code(army));
                e.i64(progress);
            }
        }
        e.bool(*paused);
        e.i64(*received);
        e.u8(shortage_code(*shortage));
    }

    fn decode(d: &mut Decoder<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            id: WorkId(d.u32()?),
            job: match d.u8()? {
                1 => Job::Factory {
                    at: ProvinceId(d.u32()?),
                    level: d.u8()?,
                },
                2 => Job::Hub {
                    at: ProvinceId(d.u32()?),
                    level: d.u8()?,
                },
                3 => Job::Rail {
                    a: ProvinceId(d.u32()?),
                    b: ProvinceId(d.u32()?),
                    level: d.u8()?,
                },
                4 => Job::Raise {
                    at: ProvinceId(d.u32()?),
                    unit_type: UnitTypeId(d.u16()?),
                    army: decode_army(d.u32()?),
                    progress: d.i64()?,
                },
                _ => return Err(DecodeError::Invalid("work kind")),
            },
            paused: d.bool()?,
            received: d.i64()?,
            shortage: decode_shortage(d.u8()?)?,
        })
    }
}

impl Claimant {
    /// 종류의 번호, 그리고 하나를 가리키면 그 번호.
    pub fn encode(self, e: &mut Encoder) {
        match self {
            Self::Fighting => e.u8(1),
            Self::Resting => e.u8(2),
            Self::Raising => e.u8(3),
            Self::Hubs => e.u8(4),
            Self::Rails => e.u8(5),
            Self::Factories => e.u8(6),
            Self::Army(id) => {
                e.u8(7);
                e.u32(id.0);
            }
            Self::Division(id) => {
                e.u8(8);
                e.u32(id.0);
            }
            Self::Work(id) => {
                e.u8(9);
                e.u32(id.0);
            }
        }
    }

    fn decode(d: &mut Decoder<'_>) -> Result<Self, DecodeError> {
        Ok(match d.u8()? {
            1 => Self::Fighting,
            2 => Self::Resting,
            3 => Self::Raising,
            4 => Self::Hubs,
            5 => Self::Rails,
            6 => Self::Factories,
            7 => Self::Army(ArmyId(d.u32()?)),
            8 => Self::Division(DivisionId(d.u32()?)),
            9 => Self::Work(WorkId(d.u32()?)),
            _ => return Err(DecodeError::Invalid("claimant")),
        })
    }
}

/// 있을 수도 없을 수도 있는 차례의 자리: 있는가, 그리고 있으면 그 값.
fn encode_claimant(e: &mut Encoder, claimant: Option<Claimant>) {
    e.bool(claimant.is_some());
    if let Some(claimant) = claimant {
        claimant.encode(e);
    }
}

fn decode_claimant(d: &mut Decoder<'_>) -> Result<Option<Claimant>, DecodeError> {
    d.bool()?.then(|| Claimant::decode(d)).transpose()
}

fn encode_works(e: &mut Encoder, works: &[WorkId]) {
    e.write_len(works.len());
    for work in works {
        e.u32(work.0);
    }
}

fn decode_works(d: &mut Decoder<'_>) -> Result<Vec<WorkId>, DecodeError> {
    (0..d.read_len(4)?).map(|_| Ok(WorkId(d.u32()?))).collect()
}

impl Division {
    fn encode(&self, encoder: &mut Encoder) {
        let Division {
            id,
            faction,
            unit_type,
            name,
            location,
            strength,
            org,
            supply,
            shortage,
            received,
            retreating,
            role,
            entry,
            path,
            waypoints,
            progress,
            army,
            post,
            assignment,
            planning,
        } = self;
        encoder.u32(id.0);
        encoder.u8(faction.get());
        encoder.u16(unit_type.0);
        encoder.str(name);
        encoder.u32(location.0);
        encoder.i32(*strength);
        encoder.i32(*org);
        encoder.i32(*supply);
        encoder.u8(shortage_code(*shortage));
        encoder.i64(*received);
        encoder.bool(*retreating);
        encoder.u8(role_code(*role));
        encoder.bool(entry.is_some());
        encoder.u32(entry.map_or(0, |e| e.from.0));
        encoder.u64(entry.map_or(0, |e| e.tick));
        encoder.write_len(path.len());
        for province in path {
            encoder.u32(province.0);
        }
        encode_line(encoder, waypoints);
        encoder.i64(*progress);
        encoder.u32(army_code(*army));
        encoder.bool(post.is_some());
        encoder.u32(post.map_or(0, |p| p.0));
        encoder.u8(assignment_code(*assignment));
        encoder.i32(*planning);
    }

    fn decode(d: &mut Decoder<'_>) -> Result<Division, DecodeError> {
        let id = DivisionId(d.u32()?);
        let faction = FactionId::new(d.u8()?).ok_or(DecodeError::Invalid("division faction"))?;
        let unit_type = UnitTypeId(d.u16()?);
        let name = d.str()?;
        let location = ProvinceId(d.u32()?);
        let strength = d.i32()?;
        let org = d.i32()?;
        let supply = d.i32()?;
        let shortage = decode_shortage(d.u8()?)?;
        let received = d.i64()?;
        let retreating = d.bool()?;
        let role = decode_role(d.u8()?)?;
        let entered = d.bool()?;
        let entry = Entry {
            from: ProvinceId(d.u32()?),
            tick: d.u64()?,
        };
        // 들어간 자취가 없으면 둘 다 0으로 쓴다(아래의 자리와 같다).
        if !entered && (entry.from.0, entry.tick) != (0, 0) {
            return Err(DecodeError::Invalid("division entry"));
        }
        let entry = entered.then_some(entry);
        let path_len = d.read_len(4)?;
        let mut path = alloc::collections::VecDeque::with_capacity(path_len);
        for _ in 0..path_len {
            path.push_back(ProvinceId(d.u32()?));
        }
        let waypoints = decode_line(d)?;
        let progress = d.i64()?;
        let army = decode_army(d.u32()?);
        let has_post = d.bool()?;
        let post = d.u32()?;
        // 자리가 없으면 번호는 0으로 쓴다. 다른 값을 받으면 다시 쓸 때 바이트가 달라진다.
        if !has_post && post != 0 {
            return Err(DecodeError::Invalid("division post"));
        }
        let post = has_post.then_some(ProvinceId(post));
        let assignment = decode_assignment(d.u8()?)?;
        let planning = d.i32()?;
        Ok(Division {
            id,
            faction,
            unit_type,
            name,
            location,
            strength,
            org,
            supply,
            shortage,
            received,
            retreating,
            role,
            entry,
            path,
            waypoints,
            progress,
            army,
            post,
            assignment,
            planning,
        })
    }
}

impl Army {
    fn encode(&self, e: &mut Encoder) {
        let Self {
            id,
            faction,
            name,
            commander,
            field,
            dissolved,
            parent,
            ready_tick,
            redeploy,
            queue,
            last_order_id,
            order_ids,
            running,
            wait,
            destination,
            waypoints,
            pins,
            sectors,
            sweep_lost,
        } = self;
        e.u32(id.0);
        e.u8(faction.get());
        e.str(name);
        e.u16(commander_code(*commander));
        e.bool(*field);
        e.bool(*dissolved);
        e.u32(army_code(*parent));
        e.u64(*ready_tick);
        e.bool(*redeploy);
        e.u64(*last_order_id);
        e.write_len(order_ids.len());
        for id in order_ids {
            e.u64(*id);
        }
        e.write_len(queue.len());
        for m in queue {
            m.encode(e);
        }
        e.bool(*running);
        e.u8(wait_code(*wait));
        e.bool(destination.is_some());
        e.u32(destination.map_or(0, |p| p.0));
        encode_line(e, waypoints);
        for split in [pins, sectors] {
            e.write_len(split.len());
            for (p, corps) in split {
                e.u32(p.0);
                e.u32(corps.0);
            }
        }
        e.bool(*sweep_lost);
    }
    fn decode(d: &mut Decoder<'_>) -> Result<Self, DecodeError> {
        fn split(d: &mut Decoder<'_>) -> Result<Vec<(ProvinceId, ArmyId)>, DecodeError> {
            (0..d.read_len(8)?)
                .map(|_| Ok((ProvinceId(d.u32()?), ArmyId(d.u32()?))))
                .collect()
        }
        Ok(Self {
            id: ArmyId(d.u32()?),
            faction: FactionId::new(d.u8()?).ok_or(DecodeError::Invalid("army faction"))?,
            name: d.str()?,
            commander: CommanderId::new(d.u16()?),
            field: d.bool()?,
            dissolved: d.bool()?,
            parent: decode_army(d.u32()?),
            ready_tick: d.u64()?,
            redeploy: d.bool()?,
            last_order_id: d.u64()?,
            order_ids: (0..d.read_len(8)?)
                .map(|_| d.u64())
                .collect::<Result<_, _>>()?,
            queue: (0..d.read_len(1)?)
                .map(|_| Mission::decode(d))
                .collect::<Result<_, _>>()?,
            running: d.bool()?,
            wait: decode_wait(d.u8()?)?,
            destination: match (d.bool()?, d.u32()?) {
                (true, p) => Some(ProvinceId(p)),
                (false, 0) => None,
                _ => return Err(DecodeError::Invalid("army destination")),
            },
            waypoints: decode_line(d)?,
            pins: split(d)?,
            sectors: split(d)?,
            sweep_lost: d.bool()?,
        })
    }
}

impl Command {
    /// 가장 짧은 명령의 인코딩: 본문이 없는 명령(항복)의 진영 1, 종류 1.
    pub const MIN_BYTES: usize = 2;

    /// 명령 기록에 쓰는 정규 인코딩(persistence.md §3): 진영, 종류, 본문.
    ///
    /// 종류의 번호는 [`Order::kind`]다. 줄은 길이 뒤에 프로빈스 번호들이다.
    pub fn encode(&self, encoder: &mut Encoder) {
        let Command { faction, order } = self;
        encoder.u8(faction.get());
        encoder.u8(order.kind());
        match order {
            Order::Move {
                division,
                destination,
            }
            | Order::MoveNext {
                division,
                destination,
            } => {
                encoder.u32(division.0);
                encoder.u32(destination.0);
            }
            Order::Queue {
                army,
                order_id,
                task,
            }
            | Order::Replace {
                army,
                order_id,
                task,
            } => {
                encoder.u32(army.0);
                encoder.u64(*order_id);
                task.encode(encoder);
            }
            Order::SetCommander { army, commander } => {
                encoder.u32(army.0);
                encoder.u16(commander_code(*commander));
            }
            Order::Start { army }
            | Order::CancelOrders { army }
            | Order::Stop { army }
            | Order::CreateField { army }
            | Order::DisbandField { army } => encoder.u32(army.0),
            Order::MoveArmy { army, destination } | Order::MoveArmyNext { army, destination } => {
                encoder.u32(army.0);
                encoder.u32(destination.0);
            }
            Order::AttachCorps { army, field } => {
                encoder.u32(army.0);
                encoder.u32(army_code(*field));
            }
            Order::AssignSector {
                army,
                province,
                corps,
            } => {
                encoder.u32(army.0);
                encoder.u32(province.0);
                encoder.u32(army_code(*corps));
            }
            Order::Assign { divisions, to } => {
                encoder.write_len(divisions.len());
                for division in divisions {
                    encoder.u32(division.0);
                }
                let (kind, army) = match to {
                    Membership::Independent => (0, 0),
                    Membership::Corps(army) => (1, army.0),
                    Membership::New => (2, 0),
                };
                encoder.u8(kind);
                encoder.u32(army);
            }
            Order::Build {
                facility,
                provinces,
                level,
            } => {
                encoder.u8(match facility {
                    Build::Factory => 1,
                    Build::Hub => 2,
                });
                encode_line(encoder, provinces);
                encoder.u8(*level);
            }
            Order::BuildRail { route, level } => {
                encode_line(encoder, route);
                encoder.u8(*level);
            }
            Order::Raise {
                at,
                unit_type,
                army,
                count,
            } => {
                encoder.u32(at.0);
                encoder.u16(unit_type.0);
                encoder.u32(army_code(*army));
                encoder.u8(*count);
            }
            Order::PauseWorks { works, paused } => {
                encode_works(encoder, works);
                encoder.bool(*paused);
            }
            Order::CancelWorks { works } => encode_works(encoder, works),
            Order::Prioritize { who, before } => {
                who.encode(encoder);
                encode_claimant(encoder, *before);
            }
            Order::ResetPriority { who } => encode_claimant(encoder, *who),
            Order::Surrender => {}
            Order::March { division, path } => {
                encoder.u32(division.0);
                encode_line(encoder, path);
            }
            Order::Halt { division } => encoder.u32(division.0),
        }
    }

    /// 명령 하나를 읽는다.
    pub fn decode(d: &mut Decoder<'_>) -> Result<Command, DecodeError> {
        let faction = FactionId::new(d.u8()?).ok_or(DecodeError::Invalid("command faction"))?;
        let order = match d.u8()? {
            1 => Order::Move {
                division: DivisionId(d.u32()?),
                destination: ProvinceId(d.u32()?),
            },
            2 => Order::Queue {
                army: ArmyId(d.u32()?),
                order_id: d.u64()?,
                task: Task::decode(d)?,
            },
            3 => Order::Start {
                army: ArmyId(d.u32()?),
            },
            4 => Order::SetCommander {
                army: ArmyId(d.u32()?),
                commander: CommanderId::new(d.u16()?),
            },
            5 => Order::CancelOrders {
                army: ArmyId(d.u32()?),
            },
            6 => Order::Stop {
                army: ArmyId(d.u32()?),
            },
            7 => Order::Replace {
                army: ArmyId(d.u32()?),
                order_id: d.u64()?,
                task: Task::decode(d)?,
            },
            8 => Order::MoveArmy {
                army: ArmyId(d.u32()?),
                destination: ProvinceId(d.u32()?),
            },
            9 => Order::CreateField {
                army: ArmyId(d.u32()?),
            },
            10 => Order::DisbandField {
                army: ArmyId(d.u32()?),
            },
            11 => Order::AttachCorps {
                army: ArmyId(d.u32()?),
                field: decode_army(d.u32()?),
            },
            12 => Order::AssignSector {
                army: ArmyId(d.u32()?),
                province: ProvinceId(d.u32()?),
                corps: decode_army(d.u32()?),
            },
            13 => Order::Assign {
                divisions: (0..d.read_len(4)?)
                    .map(|_| Ok(DivisionId(d.u32()?)))
                    .collect::<Result<_, DecodeError>>()?,
                to: match (d.u8()?, d.u32()?) {
                    (0, 0) => Membership::Independent,
                    (1, army) => Membership::Corps(ArmyId(army)),
                    (2, 0) => Membership::New,
                    _ => return Err(DecodeError::Invalid("membership")),
                },
            },
            14 => Order::MoveNext {
                division: DivisionId(d.u32()?),
                destination: ProvinceId(d.u32()?),
            },
            15 => Order::MoveArmyNext {
                army: ArmyId(d.u32()?),
                destination: ProvinceId(d.u32()?),
            },
            16 => Order::Build {
                facility: match d.u8()? {
                    1 => Build::Factory,
                    2 => Build::Hub,
                    _ => return Err(DecodeError::Invalid("facility")),
                },
                provinces: decode_line(d)?,
                level: d.u8()?,
            },
            17 => Order::BuildRail {
                route: decode_line(d)?,
                level: d.u8()?,
            },
            18 => Order::Raise {
                at: ProvinceId(d.u32()?),
                unit_type: UnitTypeId(d.u16()?),
                army: decode_army(d.u32()?),
                count: d.u8()?,
            },
            19 => Order::PauseWorks {
                works: decode_works(d)?,
                paused: d.bool()?,
            },
            20 => Order::CancelWorks {
                works: decode_works(d)?,
            },
            21 => Order::Prioritize {
                who: Claimant::decode(d)?,
                before: decode_claimant(d)?,
            },
            22 => Order::ResetPriority {
                who: decode_claimant(d)?,
            },
            23 => Order::Surrender,
            24 => Order::March {
                division: DivisionId(d.u32()?),
                path: decode_line(d)?,
            },
            25 => Order::Halt {
                division: DivisionId(d.u32()?),
            },
            _ => return Err(DecodeError::Invalid("command kind")),
        };
        Ok(Command { faction, order })
    }
}

impl World {
    /// 데이터 해시: 세계의 정규 인코딩의 SHA-256(state.md §3).
    ///
    /// 파일의 바이트가 아니라 읽어서 검증한 내용을 덮는다. 주석이나 공백을 고쳐도 변하지
    /// 않고, 필드를 더하면 이 함수가 컴파일되지 않아 인코딩에 넣게 된다.
    ///
    /// 진영의 목록 앞에는 "없음"을 뜻하는 빈 항목을 하나 쓴다. 번호 0이 "없음"이던 옛 Go
    /// 엔진의 형식에서 이어진 모양이다.
    pub fn data_hash(&self) -> Hash {
        let World {
            scenario,
            rules,
            terrains,
            unit_types,
            provinces,
            geometry,
            factions,
            initial_control,
            initial_divisions,
            commanders,
            armies,
            initial_stock,
            time_limit,
        } = self;
        let mut e = Encoder::new();
        e.u32(FORMAT);
        e.str(scenario);
        encode_rules(&mut e, rules);
        e.write_len(terrains.len());
        for terrain in terrains {
            encode_terrain(&mut e, terrain);
        }
        e.write_len(unit_types.len());
        for unit in unit_types {
            encode_unit_type(&mut e, unit);
        }
        e.write_len(provinces.len());
        for province in provinces {
            encode_province(&mut e, province);
        }
        // 진영: "없음" 항목 뒤에 진영들.
        e.write_len(factions.len() + 1);
        e.str("");
        e.str("");
        e.bool(false);
        e.i32(0);
        for faction in factions {
            let Faction { key, name, capital } = faction;
            e.str(key);
            e.str(name);
            e.bool(capital.is_some());
            e.i32(capital.map_or(0, province_as_i32));
        }
        e.write_len(initial_control.len());
        for controller in initial_control {
            e.u8(faction_code(*controller));
        }
        e.write_len(initial_divisions.len());
        for division in initial_divisions {
            let InitialDivision {
                faction,
                unit_type,
                name,
                location,
                army,
            } = division;
            e.u8(faction.get());
            e.u16(unit_type.0);
            e.str(name);
            e.u32(location.0);
            e.u32(army_code(*army));
        }
        e.write_len(commanders.len());
        for commander in commanders {
            encode_commander(&mut e, commander);
        }
        e.write_len(armies.len());
        for army in armies {
            let InitialArmy {
                key,
                faction,
                name,
                commander,
            } = army;
            e.str(key);
            e.u8(faction.get());
            e.str(name);
            e.u16(commander_code(*commander));
        }
        e.i64(*initial_stock);
        e.bool(time_limit.is_some());
        e.u64(time_limit.unwrap_or(0));
        if let Some(shape) = geometry {
            e.u32(shape.spacing);
            e.write_len(shape.vertices.len());
            for &[x, y] in &shape.vertices {
                e.i32(x);
                e.i32(y);
            }
            for cell in &shape.polygons {
                e.write_len(cell.len());
                for &v in cell {
                    e.u32(v);
                }
            }
        }
        Hash::of(&e.into_bytes())
    }
}

/// 프로빈스 번호를 `i32` 자리에 쓴다. 로더가 프로빈스를 2^24개까지만 받으므로 들어간다.
fn province_as_i32(p: ProvinceId) -> i32 {
    i32::try_from(p.0).expect("프로빈스 번호는 i32에 들어간다")
}

fn encode_rules(e: &mut Encoder, rules: &Rules) {
    let Rules {
        roll_min,
        roll_max,
        org_damage,
        strength_damage,
        max_reduction,
        extra_direction_width,
        min_advance_org,
        vision_range,
        operations,
        economy,
    } = rules;
    for v in [
        roll_min,
        roll_max,
        org_damage,
        strength_damage,
        max_reduction,
        extra_direction_width,
        min_advance_org,
    ] {
        e.i64(*v);
    }
    e.i64(i64::from(*vision_range));
    let OperationRules {
        max_queued,
        army_size,
        order_delay,
        planning_max,
        planning_gain,
        planning_decay,
        modes,
    } = operations;
    e.u32(*max_queued);
    e.i64(*army_size);
    e.u64(*order_delay);
    e.i64(*planning_max);
    e.i64(*planning_gain);
    e.i64(*planning_decay);
    for mode in modes {
        let ModeThreshold {
            min_org,
            min_strength,
        } = mode;
        e.i64(*min_org);
        e.i64(*min_strength);
    }
    let EconomyRules {
        gathering,
        delivery,
        factory_output,
        hub_storage,
        hub_throughput,
        rail_capacity,
        repair_cost,
        factory_build,
        hub_build,
        rail_build,
    } = economy;
    for table in [
        gathering,
        delivery,
        factory_output,
        hub_storage,
        hub_throughput,
        rail_capacity,
    ] {
        e.write_len(table.len());
        for v in table {
            e.i64(*v);
        }
    }
    e.i64(*repair_cost);
    for BuildRules { cost, pace } in [factory_build, hub_build, rail_build] {
        e.write_len(cost.len());
        for v in cost {
            e.i64(*v);
        }
        e.i64(*pace);
    }
}

fn encode_commander(e: &mut Encoder, commander: &Commander) {
    let Commander {
        key,
        name,
        attack_bonus,
        defense_bonus,
        planning_max_bonus,
        planning_gain_bonus,
        mode_shift,
    } = commander;
    e.str(key);
    e.str(name);
    for v in [
        attack_bonus,
        defense_bonus,
        planning_max_bonus,
        planning_gain_bonus,
        mode_shift,
    ] {
        e.i64(*v);
    }
}

fn encode_terrain(e: &mut Encoder, terrain: &Terrain) {
    let Terrain {
        key,
        name,
        move_cost,
        defense_bonus,
        combat_width,
        passable,
    } = terrain;
    e.str(key);
    e.str(name);
    e.i64(*move_cost);
    e.i64(*defense_bonus);
    e.i64(*combat_width);
    e.bool(*passable);
}

fn encode_unit_type(e: &mut Encoder, unit: &UnitType) {
    let UnitType {
        key,
        name,
        max_strength,
        max_org,
        attack,
        defense,
        speed,
        org_recovery,
        width,
        reinforce_chance,
        raise_cost,
        raise_pace,
    } = unit;
    e.str(key);
    e.str(name);
    e.i32(*max_strength);
    e.i32(*max_org);
    for v in [
        attack,
        defense,
        speed,
        org_recovery,
        width,
        reinforce_chance,
        raise_cost,
        raise_pace,
    ] {
        e.i64(*v);
    }
}

fn encode_province(e: &mut Encoder, province: &Province) {
    let Province {
        key,
        name,
        terrain,
        x,
        y,
        hub,
        factory,
        coast,
        victory_points,
        edges,
    } = province;
    e.str(key);
    e.str(name);
    e.u16(terrain.0);
    e.i32(*x);
    e.i32(*y);
    e.u8(*hub);
    e.u8(*factory);
    e.bool(*coast);
    e.i32(*victory_points);
    e.write_len(edges.len());
    for edge in edges {
        let Edge {
            to,
            distance,
            river,
            rail,
        } = edge;
        e.u32(to.0);
        e.i64(*distance);
        e.u8(match river {
            None => 0,
            Some(River::Small) => 1,
            Some(River::Large) => 2,
        });
        e.u8(rail.unwrap_or(0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_prints_as_lowercase_hex() {
        let mut bytes = [0u8; 32];
        bytes[0] = 0xab;
        bytes[31] = 0x01;
        let text = alloc::format!("{}", Hash(bytes));
        assert_eq!(text.len(), 64);
        assert!(text.starts_with("ab00"));
        assert!(text.ends_with("01"));
    }

    #[test]
    fn decoder_reports_truncation() {
        let mut d = Decoder::new(&[1, 2, 3]);
        assert_eq!(d.u32(), Err(DecodeError::Truncated));
    }

    #[test]
    fn huge_length_is_refused_before_allocating() {
        let mut e = Encoder::new();
        e.u32(u32::MAX);
        let bytes = e.into_bytes();
        let mut d = Decoder::new(&bytes);
        assert_eq!(d.read_len(42), Err(DecodeError::Truncated));
    }
}
