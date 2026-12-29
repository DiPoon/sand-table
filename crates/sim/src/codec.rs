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
use crate::id::{
    ArmyId, CommanderId, CorpsRef, DivisionId, FactionId, ProvinceId, SendId, UnitTypeId, WorkId,
};
use crate::sends::{Loss, Send, Sends};
use crate::state::{Army, Division, Entry, FactionState, ProvinceState, Rail, Role, State};
use crate::verdict::{Defeat, DefeatCause};
use crate::works::{ByList, Hold, Job, Structure, Work};
use crate::world::{
    BuildRules, Commander, EconomyRules, Edge, Faction, InitialArmy, InitialDivision, Lane,
    ModeThreshold, NavalRules, OperationRules, Province, River, Rules, Stance, Terrain, UnitType,
    World,
};

/// 상태와 데이터의 인코딩 형식 버전. 2에서 군과 작전의 필드가 들어왔다(operations-plan.md §5.11).
/// 3에서 진영의 예비 병력이 들어왔다(m2-plan.md §7). 4에서 군의 단계에 종류가 붙고 구역과
/// 멈춤 표시와 알림이, 프로빈스에 해안 표시가 들어왔다(attack-lines-plan.md §5.10).
/// 5에서 군의 전선과 작업 대기열, 사단의 배정, 규칙의 대기열 한도를 기록한다.
/// 6에서 추적 중인 모든 작전과 야전군의 소속 및 분담을 기록한다.
/// 7에서 조직별 명령 번호, 섬멸 지정 의도, 집결 재공격 대기와 새 공격의 최소 조직력을 기록한다.
/// 8에서 사단의 전투 자리를 하나로 합치고, 적 칸에 떠나온 칸과 들어온 틱을 기록한다.
/// 9에서 예비 병력과 주(州)가 빠지고 시설, 허브의 재고, 철도, 경제의 장부와 상수, 잃은 사단의 수와
/// 진 까닭, 제한 시간이 들어왔다.
/// 10에서 칸 목록으로 내리는 이동과 정지가 들어오고, 작전이 모두 빠졌다: 조직의 작전과 야전군,
/// 사단의 자리와 계획 보너스, 그것을 고치던 명령이 이제 서버에 없다(operations.md).
/// 11에서 수도와 승점이 빠지고, 항복의 기준과, 진 진영의 남은 땅이 어디로 갔는지가 들어왔다.
/// 12에서 집결과 분배의 상수, 허브가 쓴 분배 능력, 철도의 흐름, 사단과 일의 까닭, 받는 차례가 빠지고,
/// 걸어 둔 보내기와 철거하는 일, 보통 칸과 길의 상수가 들어왔다(economy.md).
/// 14에서 일에 누가 시켰고 누가 멈췄는지가, 명령에 목록의 표지와 군단을 만든 틱이 들어왔다.
/// 15에서 바다가 들어왔다: 군함이 보급을 쳤는지, 보내기와 칸마다 잃은 양, 바닷길과 바다의 상수.
///
/// 16에서 군단장에 성향이 들어왔다. 정적 데이터에만 있고 상태의 모양과 규칙은 15와 같다.
const FORMAT: u32 = 16;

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

impl Defeat {
    /// 까닭의 번호(0은 지지 않았을 때다), 남은 땅을 받은 진영, 남은 땅의 칸 수.
    fn encode(defeat: Option<&Self>, e: &mut Encoder) {
        let Some(Defeat { cause, heir, left }) = defeat else {
            return e.u8(0);
        };
        e.u8(match cause {
            DefeatCause::Surrendered => 1,
            DefeatCause::Destroyed => 2,
            DefeatCause::Overrun => 3,
        });
        e.u8(faction_code(*heir));
        e.u32(*left);
    }

    fn decode(d: &mut Decoder<'_>) -> Result<Option<Self>, DecodeError> {
        let cause = match d.u8()? {
            0 => return Ok(None),
            1 => DefeatCause::Surrendered,
            2 => DefeatCause::Destroyed,
            3 => DefeatCause::Overrun,
            _ => return Err(DecodeError::Invalid("faction defeat")),
        };
        Ok(Some(Self {
            cause,
            heir: FactionId::new(d.u8()?),
            left: d.u32()?,
        }))
    }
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
            sends,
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
            } = province;
            encoder.u8(faction_code(*controller));
            encoder.bool(*in_battle);
            encoder.u8(*factory);
            encoder.u8(*hub);
            encoder.i64(*factory_work);
            encoder.i64(*hub_work);
            encoder.i64(*stock);
        }
        encoder.write_len(rails.len());
        for rail in rails {
            let Rail { a, b, level, work } = rail;
            encoder.u32(a.0);
            encoder.u32(b.0);
            encoder.u8(*level);
            encoder.i64(*work);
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
                made,
                repaired,
                built,
                mustered,
                wasted,
                raised,
                last_work,
                works,
                lost,
                defeat,
                sunk,
            } = faction;
            for v in [potential, made, repaired, built, mustered, wasted] {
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
            encoder.u32(*lost);
            Defeat::encode(defeat.as_ref(), encoder);
            encoder.write_len(sunk.len());
            for Loss { at, amount } in sunk {
                encoder.u32(at.0);
                encoder.i64(*amount);
            }
        }
        encoder.write_len(sends.len());
        for Sends { last, list } in sends {
            encoder.u32(*last);
            encoder.write_len(list.len());
            for send in list {
                send.encode(encoder);
            }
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
        // 프로빈스 하나는 28바이트, 철도 하나는 17바이트다.
        let province_count = d.read_len(28)?;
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
            });
        }
        let rail_count = d.read_len(17)?;
        let mut rails = Vec::with_capacity(rail_count);
        for _ in 0..rail_count {
            rails.push(Rail {
                a: ProvinceId(d.u32()?),
                b: ProvinceId(d.u32()?),
                level: d.u8()?,
                work: d.i64()?,
            });
        }
        // 사단 하나는 적어도 63바이트다: 이름과 경로가 비어 있을 때의 고정 폭 필드의 합
        // (4 + 1 + 2 + 4 + 4 + 4 + 4 + 8 + 1 + 1 + 1 + 4 + 8 + 4 + 8 + 4 + 1).
        let division_count = d.read_len(63)?;
        let mut divisions = Vec::with_capacity(division_count);
        for _ in 0..division_count {
            divisions.push(Division::decode(&mut d)?);
        }
        // 군단 하나는 이름이 비어 있을 때 20바이트다(4 + 1 + 4 + 2 + 1 + 8).
        let army_count = d.read_len(20)?;
        let mut armies = Vec::with_capacity(army_count);
        for _ in 0..army_count {
            armies.push(Army::decode(&mut d)?);
        }
        // 진영 하나는 목록이 비어 있을 때 69바이트다(장부의 수 여섯, 길이 셋, 일의 번호, 잃은
        // 사단의 수, 진 까닭).
        let faction_count = d.read_len(69)?;
        let mut factions = Vec::with_capacity(faction_count);
        for _ in 0..faction_count {
            factions.push(FactionState {
                potential: d.i64()?,
                made: d.i64()?,
                repaired: d.i64()?,
                built: d.i64()?,
                mustered: d.i64()?,
                wasted: d.i64()?,
                raised: (0..d.read_len(4)?)
                    .map(|_| d.u32())
                    .collect::<Result<_, _>>()?,
                last_work: d.u32()?,
                works: (0..d.read_len(19)?)
                    .map(|_| Work::decode(&mut d))
                    .collect::<Result<_, _>>()?,
                lost: d.u32()?,
                defeat: Defeat::decode(&mut d)?,
                sunk: (0..d.read_len(12)?)
                    .map(|_| {
                        Ok(Loss {
                            at: ProvinceId(d.u32()?),
                            amount: d.i64()?,
                        })
                    })
                    .collect::<Result<_, DecodeError>>()?,
            });
        }
        // 진영마다 번호와 길이 8바이트, 보내기 하나는 길이 비어 있을 때 32바이트다.
        let sends = (0..d.read_len(8)?)
            .map(|_| {
                Ok(Sends {
                    last: d.u32()?,
                    list: (0..d.read_len(32)?)
                        .map(|_| Send::decode(&mut d))
                        .collect::<Result<_, _>>()?,
                })
            })
            .collect::<Result<_, DecodeError>>()?;
        d.finish()?;
        Ok(State {
            tick,
            seed,
            provinces,
            rails,
            divisions,
            armies,
            factions,
            sends,
        })
    }
}

impl Send {
    /// 번호, 길, 남은 양, 옮긴 양, 잃은 양.
    fn encode(&self, e: &mut Encoder) {
        let Send {
            id,
            path,
            left,
            moved,
            lost,
        } = self;
        e.u32(id.0);
        encode_line(e, path);
        e.i64(*left);
        e.i64(*moved);
        e.i64(*lost);
    }

    fn decode(d: &mut Decoder<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            id: SendId(d.u32()?),
            path: decode_line(d)?,
            left: d.i64()?,
            moved: d.i64()?,
            lost: d.i64()?,
        })
    }
}

impl Work {
    /// 번호, 종류, 본문, 시킨 이, 손댔는가, 멈춤, 받은 양.
    pub fn encode(&self, e: &mut Encoder) {
        let Work {
            id,
            job,
            by,
            touched,
            hold,
            received,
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
            Job::Demolish { what, ticks } => {
                let (kind, (a, b)) = match what {
                    Structure::Factory(_) => (5, what.sites()),
                    Structure::Hub(_) => (6, what.sites()),
                    Structure::Rail(..) => (7, what.sites()),
                };
                e.u8(kind);
                e.u32(a.0);
                if let Some(b) = b {
                    e.u32(b.0);
                }
                e.i64(ticks);
            }
        }
        encode_by(e, *by);
        e.bool(*touched);
        let (hold, mark) = match *hold {
            Hold::None => (0, 0),
            Hold::ByHand => (1, 0),
            Hold::ByList(mark) => (2, mark),
            Hold::LetGo => (3, 0),
        };
        e.u8(hold);
        e.u32(mark);
        e.i64(*received);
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
                kind @ 5..=7 => {
                    let at = ProvinceId(d.u32()?);
                    let what = match kind {
                        5 => Structure::Factory(at),
                        6 => Structure::Hub(at),
                        _ => Structure::Rail(at, ProvinceId(d.u32()?)),
                    };
                    Job::Demolish {
                        what,
                        ticks: d.i64()?,
                    }
                }
                _ => return Err(DecodeError::Invalid("work kind")),
            },
            by: decode_by(d)?,
            touched: d.bool()?,
            hold: match (d.u8()?, d.u32()?) {
                (0, 0) => Hold::None,
                (1, 0) => Hold::ByHand,
                (2, mark) => Hold::ByList(mark),
                (3, 0) => Hold::LetGo,
                _ => return Err(DecodeError::Invalid("work hold")),
            },
            received: d.i64()?,
        })
    }
}

/// 목록의 표지: 있는가, 있으면 표지와 칸 둘(있는가, 번호).
fn encode_by(e: &mut Encoder, by: Option<ByList>) {
    e.bool(by.is_some());
    if let Some(ByList { mark, aim }) = by {
        e.u32(mark);
        for at in aim {
            e.bool(at.is_some());
            e.u32(at.map_or(0, |p| p.0));
        }
    }
}

fn decode_by(d: &mut Decoder<'_>) -> Result<Option<ByList>, DecodeError> {
    if !d.bool()? {
        return Ok(None);
    }
    let mark = d.u32()?;
    let mut aim = [None; 2];
    for at in &mut aim {
        *at = match (d.bool()?, d.u32()?) {
            (true, at) => Some(ProvinceId(at)),
            (false, 0) => None,
            (false, _) => return Err(DecodeError::Invalid("aim of a list")),
        };
    }
    Ok(Some(ByList { mark, aim }))
}

fn encode_corps(e: &mut Encoder, corps: CorpsRef) {
    e.u32(corps.id.0);
    e.u64(corps.founded);
}

fn decode_corps(d: &mut Decoder<'_>) -> Result<CorpsRef, DecodeError> {
    Ok(ArmyId(d.u32()?).since(d.u64()?))
}

fn facility_code(facility: Build) -> u8 {
    match facility {
        Build::Factory => 1,
        Build::Hub => 2,
    }
}

fn decode_facility(code: u8) -> Result<Build, DecodeError> {
    match code {
        1 => Ok(Build::Factory),
        2 => Ok(Build::Hub),
        _ => Err(DecodeError::Invalid("facility")),
    }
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
            received,
            retreating,
            role,
            entry,
            path,
            progress,
            army,
            raided,
        } = self;
        encoder.u32(id.0);
        encoder.u8(faction.get());
        encoder.u16(unit_type.0);
        encoder.str(name);
        encoder.u32(location.0);
        encoder.i32(*strength);
        encoder.i32(*org);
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
        encoder.i64(*progress);
        encoder.u32(army_code(*army));
        encoder.bool(*raided);
    }

    fn decode(d: &mut Decoder<'_>) -> Result<Division, DecodeError> {
        let id = DivisionId(d.u32()?);
        let faction = FactionId::new(d.u8()?).ok_or(DecodeError::Invalid("division faction"))?;
        let unit_type = UnitTypeId(d.u16()?);
        let name = d.str()?;
        let location = ProvinceId(d.u32()?);
        let strength = d.i32()?;
        let org = d.i32()?;
        let received = d.i64()?;
        let retreating = d.bool()?;
        let role = decode_role(d.u8()?)?;
        let entered = d.bool()?;
        let entry = Entry {
            from: ProvinceId(d.u32()?),
            tick: d.u64()?,
        };
        // 들어간 자취가 없으면 둘 다 0으로 쓴다. 다른 값을 받으면 다시 쓸 때 바이트가 달라진다.
        if !entered && (entry.from.0, entry.tick) != (0, 0) {
            return Err(DecodeError::Invalid("division entry"));
        }
        let entry = entered.then_some(entry);
        let path_len = d.read_len(4)?;
        let mut path = alloc::collections::VecDeque::with_capacity(path_len);
        for _ in 0..path_len {
            path.push_back(ProvinceId(d.u32()?));
        }
        let progress = d.i64()?;
        let army = decode_army(d.u32()?);
        let raided = d.bool()?;
        Ok(Division {
            id,
            faction,
            unit_type,
            name,
            location,
            strength,
            org,
            received,
            retreating,
            role,
            entry,
            path,
            progress,
            army,
            raided,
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
            vacant,
            founded,
        } = self;
        e.u32(id.0);
        e.u8(faction.get());
        e.str(name);
        e.u16(commander_code(*commander));
        e.bool(*vacant);
        e.u64(*founded);
    }

    fn decode(d: &mut Decoder<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            id: ArmyId(d.u32()?),
            faction: FactionId::new(d.u8()?).ok_or(DecodeError::Invalid("army faction"))?,
            name: d.str()?,
            commander: CommanderId::new(d.u16()?),
            vacant: d.bool()?,
            founded: d.u64()?,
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
            Order::DissolveCorps { army } => encode_corps(encoder, *army),
            Order::SetCommander { army, commander } => {
                encode_corps(encoder, *army);
                encoder.u16(commander_code(*commander));
            }
            Order::Assign { divisions, to } => {
                encoder.write_len(divisions.len());
                for division in divisions {
                    encoder.u32(division.0);
                }
                let (kind, army) = match to {
                    Membership::Independent => (0, ArmyId(0).since(0)),
                    Membership::Corps(corps) => (1, *corps),
                    Membership::New => (2, ArmyId(0).since(0)),
                };
                encoder.u8(kind);
                encode_corps(encoder, army);
            }
            Order::Build {
                facility,
                provinces,
                level,
                by,
            } => {
                encoder.u8(facility_code(*facility));
                encode_line(encoder, provinces);
                encoder.u8(*level);
                encode_by(encoder, *by);
            }
            Order::BuildRail { route, level, by } => {
                encode_line(encoder, route);
                encoder.u8(*level);
                encode_by(encoder, *by);
            }
            Order::Raise {
                at,
                unit_type,
                army,
                count,
                by,
            } => {
                encoder.u32(at.0);
                encoder.u16(unit_type.0);
                encode_corps(encoder, army.unwrap_or(ArmyId(0).since(0)));
                encoder.u8(*count);
                encode_by(encoder, *by);
            }
            Order::PauseWorks { works, paused, by } => {
                encode_works(encoder, works);
                encoder.bool(*paused);
                encode_by(encoder, *by);
            }
            Order::CancelWorks { works, by } => {
                encode_works(encoder, works);
                encode_by(encoder, *by);
            }
            Order::Demolish {
                facility,
                provinces,
            } => {
                encoder.u8(facility_code(*facility));
                encode_line(encoder, provinces);
            }
            Order::DemolishRail { route } => encode_line(encoder, route),
            Order::Send { path, amount } => {
                encode_line(encoder, path);
                encoder.i64(*amount);
            }
            Order::CancelSends { sends } => {
                encoder.write_len(sends.len());
                for send in sends {
                    encoder.u32(send.0);
                }
            }
            Order::Surrender => {}
            Order::March {
                division,
                path,
                afresh,
            } => {
                encoder.u32(division.0);
                encode_line(encoder, path);
                encoder.bool(*afresh);
            }
            Order::Halt { division } => encoder.u32(division.0),
        }
    }

    /// 명령 하나를 읽는다.
    pub fn decode(d: &mut Decoder<'_>) -> Result<Command, DecodeError> {
        let faction = FactionId::new(d.u8()?).ok_or(DecodeError::Invalid("command faction"))?;
        let order = match d.u8()? {
            4 => Order::SetCommander {
                army: decode_corps(d)?,
                commander: CommanderId::new(d.u16()?),
            },
            13 => Order::Assign {
                divisions: (0..d.read_len(4)?)
                    .map(|_| Ok(DivisionId(d.u32()?)))
                    .collect::<Result<_, DecodeError>>()?,
                to: match (d.u8()?, decode_corps(d)?) {
                    (0, none) if none == ArmyId(0).since(0) => Membership::Independent,
                    (1, corps) => Membership::Corps(corps),
                    (2, none) if none == ArmyId(0).since(0) => Membership::New,
                    _ => return Err(DecodeError::Invalid("membership")),
                },
            },
            16 => Order::Build {
                facility: decode_facility(d.u8()?)?,
                provinces: decode_line(d)?,
                level: d.u8()?,
                by: decode_by(d)?,
            },
            17 => Order::BuildRail {
                route: decode_line(d)?,
                level: d.u8()?,
                by: decode_by(d)?,
            },
            30 => Order::DissolveCorps {
                army: decode_corps(d)?,
            },
            18 => Order::Raise {
                at: ProvinceId(d.u32()?),
                unit_type: UnitTypeId(d.u16()?),
                army: match decode_corps(d)? {
                    CorpsRef {
                        id: ArmyId(0),
                        founded: 0,
                    } => None,
                    corps => Some(corps),
                },
                count: d.u8()?,
                by: decode_by(d)?,
            },
            19 => Order::PauseWorks {
                works: decode_works(d)?,
                paused: d.bool()?,
                by: decode_by(d)?,
            },
            20 => Order::CancelWorks {
                works: decode_works(d)?,
                by: decode_by(d)?,
            },
            23 => Order::Surrender,
            24 => Order::March {
                division: DivisionId(d.u32()?),
                path: decode_line(d)?,
                afresh: d.bool()?,
            },
            25 => Order::Halt {
                division: DivisionId(d.u32()?),
            },
            26 => Order::Send {
                path: decode_line(d)?,
                amount: d.i64()?,
            },
            27 => Order::CancelSends {
                sends: (0..d.read_len(4)?)
                    .map(|_| Ok(SendId(d.u32()?)))
                    .collect::<Result<_, DecodeError>>()?,
            },
            28 => Order::Demolish {
                facility: decode_facility(d.u8()?)?,
                provinces: decode_line(d)?,
            },
            29 => Order::DemolishRail {
                route: decode_line(d)?,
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
            surrender_below,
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
        for faction in factions {
            let Faction { key, name } = faction;
            e.str(key);
            e.str(name);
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
        e.bool(surrender_below.is_some());
        e.i64(surrender_below.unwrap_or(0));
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
        naval,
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
        modes,
    } = operations;
    e.u32(*max_queued);
    e.i64(*army_size);
    for mode in modes {
        let ModeThreshold {
            min_org,
            min_strength,
        } = mode;
        e.i64(*min_org);
        e.i64(*min_strength);
    }
    let EconomyRules {
        factory_output,
        hub_storage,
        cell_storage,
        rail_capacity,
        road_capacity,
        repair_cost,
        org_cost,
        unsupplied_recovery,
        factory_build,
        hub_build,
        rail_build,
        demolish_ticks,
        max_sends,
        max_send,
        max_route,
    } = economy;
    for table in [factory_output, hub_storage, rail_capacity] {
        e.write_len(table.len());
        for v in table {
            e.i64(*v);
        }
    }
    for v in [
        cell_storage,
        road_capacity,
        repair_cost,
        org_cost,
        unsupplied_recovery,
        demolish_ticks,
        max_send,
    ] {
        e.i64(*v);
    }
    for BuildRules { cost, pace } in [factory_build, hub_build, rail_build] {
        e.write_len(cost.len());
        for v in cost {
            e.i64(*v);
        }
        e.i64(*pace);
    }
    e.write_len(*max_sends);
    e.write_len(*max_route);
    let NavalRules {
        transport_speed,
        lane_capacity,
        raid,
        rout_loss,
    } = naval;
    for v in [transport_speed, lane_capacity, raid, rout_loss] {
        e.i64(*v);
    }
}

fn encode_commander(e: &mut Encoder, commander: &Commander) {
    let Commander {
        key,
        name,
        stance,
        attack_bonus,
        defense_bonus,
    } = commander;
    e.str(key);
    e.str(name);
    e.u8(match stance {
        Stance::Cautious => 0,
        Stance::Balanced => 1,
        Stance::Aggressive => 2,
    });
    e.i64(*attack_bonus);
    e.i64(*defense_bonus);
}

fn encode_terrain(e: &mut Encoder, terrain: &Terrain) {
    let Terrain {
        key,
        name,
        move_cost,
        defense_bonus,
        combat_width,
        passable,
        sea,
    } = terrain;
    e.str(key);
    e.str(name);
    e.i64(*move_cost);
    e.i64(*defense_bonus);
    e.i64(*combat_width);
    e.bool(*passable);
    e.bool(*sea);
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
        naval,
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
    e.bool(*naval);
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
        edges,
        lanes,
    } = province;
    e.str(key);
    e.str(name);
    e.u16(terrain.0);
    e.i32(*x);
    e.i32(*y);
    e.u8(*hub);
    e.u8(*factory);
    e.bool(*coast);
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
    e.write_len(lanes.len());
    for Lane { to, distance } in lanes {
        e.u32(to.0);
        e.i64(*distance);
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

    /// 가장 작은 군단(이름이 비어 있는 것) `count`개라고 적고, 그 뒤에 `rest`가 오는 상태.
    fn state_with_armies(count: usize, rest: &[u8]) -> Result<State, DecodeError> {
        let mut e = Encoder::new();
        e.u32(FORMAT);
        e.u64(0);
        e.u64(0);
        for _ in ["provinces", "rails", "divisions"] {
            e.write_len(0);
        }
        e.write_len(count);
        let mut bytes = e.into_bytes();
        bytes.extend(rest);
        State::decode(&bytes)
    }

    /// 남은 바이트가 적힌 수의 군단을 담지 못하면, 군단을 하나도 읽기 전에 거부한다. 딱 맞으면 읽는다.
    #[test]
    fn a_list_of_armies_longer_than_the_input_is_refused() {
        let army = Army {
            id: ArmyId(1),
            faction: FactionId::from_index(0),
            name: String::new(),
            commander: None,
            vacant: false,
            founded: 0,
        };
        let mut e = Encoder::new();
        for _ in 0..100 {
            army.encode(&mut e);
        }
        for _ in ["factions", "sends"] {
            e.write_len(0);
        }
        let state = state_with_armies(100, &e.into_bytes()).unwrap();
        assert_eq!(state.armies, alloc::vec![army; 100]);

        // 둘에 한 바이트 모자란다. 읽기 시작했으면 첫 군단의 진영(0)이 틀렸다고 한다.
        assert_eq!(state_with_armies(2, &[0; 39]), Err(DecodeError::Truncated));
    }
}
