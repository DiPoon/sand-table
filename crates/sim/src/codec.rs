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

use crate::command::{Command, Order};
use crate::id::{DivisionId, FactionId, ProvinceId, RegionId, UnitTypeId};
use crate::state::{Division, ProvinceState, Role, State};
use crate::world::{
    Edge, Faction, InitialDivision, Province, Region, River, Rules, Terrain, UnitType, World,
};

/// 상태와 데이터의 인코딩 형식 버전.
const FORMAT: u32 = 1;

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

/// 진영을 인코딩의 번호로: 0 = 없음.
fn faction_code(faction: Option<FactionId>) -> u8 {
    faction.map_or(0, FactionId::get)
}

impl State {
    /// 정규 인코딩을 `encoder`에 쓴다.
    pub fn encode(&self, encoder: &mut Encoder) {
        let State {
            tick,
            seed,
            next_division_id,
            provinces,
            divisions,
        } = self;
        encoder.u32(FORMAT);
        encoder.u64(*tick);
        encoder.u64(*seed);
        encoder.u32(*next_division_id);
        encoder.write_len(provinces.len());
        for province in provinces {
            let ProvinceState {
                controller,
                in_battle,
            } = province;
            encoder.u8(faction_code(*controller));
            encoder.bool(*in_battle);
        }
        encoder.write_len(divisions.len());
        for division in divisions {
            division.encode(encoder);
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
        let next_division_id = d.u32()?;
        let province_count = d.read_len(2)?;
        let mut provinces = Vec::with_capacity(province_count);
        for _ in 0..province_count {
            provinces.push(ProvinceState {
                controller: FactionId::new(d.u8()?),
                in_battle: d.bool()?,
            });
        }
        // 사단 하나는 적어도 42바이트다: 이름과 경로가 비어 있을 때의 고정 폭 필드의 합
        // (4 + 1 + 2 + 4 + 4 + 4 + 4 + 4 + 1 + 1 + 1 + 4 + 8).
        let division_count = d.read_len(42)?;
        let mut divisions = Vec::with_capacity(division_count);
        for _ in 0..division_count {
            divisions.push(Division::decode(&mut d)?);
        }
        d.finish()?;
        Ok(State {
            tick,
            seed,
            next_division_id,
            provinces,
            divisions,
        })
    }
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
            retreating,
            attack_role,
            defense_role,
            path,
            progress,
        } = self;
        encoder.u32(id.0);
        encoder.u8(faction.get());
        encoder.u16(unit_type.0);
        encoder.str(name);
        encoder.u32(location.0);
        encoder.i32(*strength);
        encoder.i32(*org);
        encoder.i32(*supply);
        encoder.bool(*retreating);
        encoder.u8(role_code(*attack_role));
        encoder.u8(role_code(*defense_role));
        encoder.write_len(path.len());
        for province in path {
            encoder.u32(province.0);
        }
        encoder.i64(*progress);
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
        let retreating = d.bool()?;
        let attack_role = decode_role(d.u8()?)?;
        let defense_role = decode_role(d.u8()?)?;
        let path_len = d.read_len(4)?;
        let mut path = alloc::collections::VecDeque::with_capacity(path_len);
        for _ in 0..path_len {
            path.push_back(ProvinceId(d.u32()?));
        }
        let progress = d.i64()?;
        Ok(Division {
            id,
            faction,
            unit_type,
            name,
            location,
            strength,
            org,
            supply,
            retreating,
            attack_role,
            defense_role,
            path,
            progress,
        })
    }
}

impl Command {
    /// 명령 기록에 쓰는 정규 인코딩(persistence.md §3): 진영, 종류, 본문.
    pub fn encode(&self, encoder: &mut Encoder) {
        let Command { faction, order } = self;
        encoder.u8(faction.get());
        match order {
            Order::Move {
                division,
                destination,
            } => {
                encoder.u8(1);
                encoder.u32(division.0);
                encoder.u32(destination.0);
            }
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
    /// 주와 진영의 목록 앞에는 "없음"을 뜻하는 빈 항목을 하나 쓴다. 번호 0이 "없음"이던
    /// 형식을 그대로 지켜, 같은 데이터면 옛 Go 엔진과 같은 해시가 나온다.
    pub fn data_hash(&self) -> Hash {
        let World {
            scenario,
            rules,
            terrains,
            unit_types,
            provinces,
            regions,
            factions,
            initial_control,
            initial_divisions,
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
        // 주: "없음" 항목(주도 −1, 나머지 0) 뒤에 주들.
        e.write_len(regions.len() + 1);
        e.str("");
        e.str("");
        e.i32(-1);
        e.write_len(0);
        e.i64(0);
        e.i32(0);
        e.i32(0);
        for region in regions {
            encode_region(&mut e, region);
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
            } = division;
            e.u8(faction.get());
            e.u16(unit_type.0);
            e.str(name);
            e.u32(location.0);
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
        min_supply_effect,
        extra_direction_width,
        supply_full_range,
        supply_max_range,
        attrition,
        vision_range,
    } = rules;
    for v in [
        roll_min,
        roll_max,
        org_damage,
        strength_damage,
        max_reduction,
        min_supply_effect,
        extra_direction_width,
        supply_full_range,
        supply_max_range,
        attrition,
    ] {
        e.i64(*v);
    }
    e.i64(i64::from(*vision_range));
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
        region,
        victory_points,
        edges,
    } = province;
    e.str(key);
    e.str(name);
    e.u16(terrain.0);
    e.i32(*x);
    e.i32(*y);
    e.bool(*hub);
    e.u16(region.map_or(0, RegionId::get));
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

fn encode_region(e: &mut Encoder, region: &Region) {
    let Region {
        key,
        name,
        capital,
        provinces,
        manpower,
        factories,
        infrastructure,
    } = region;
    e.str(key);
    e.str(name);
    e.i32(province_as_i32(*capital));
    e.write_len(provinces.len());
    for p in provinces {
        e.u32(p.0);
    }
    e.i64(*manpower);
    e.i32(*factories);
    e.i32(*infrastructure);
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
