//! 번호의 타입.
//!
//! 프로빈스 번호와 사단 번호가 모두 그냥 정수면 둘을 바꿔 넣어도 컴파일된다. 그래서 정수
//! 하나를 감싼 구조체, 곧 새 타입(newtype)을 따로 둔다. `ProvinceId`가 들어갈 자리에
//! `DivisionId`를 넣으면 컴파일되지 않는다. 감싼 값은 실행 중에 아무 비용이 없다.
//!
//! 번호를 붙이는 방법은 state.md §2: 프로빈스·지형·유닛 타입·주는 데이터 파일의 키를
//! 사전순으로 정렬한 순서, 진영은 같은 방식으로 1부터, 사단은 시나리오에 적힌 순서로 1부터.
//!
//! `Vec`의 칸을 번호로 찾을 때는 `as usize` 대신 각 타입의 [`ProvinceId::index`] 같은
//! 메서드를 쓴다. `as`는 값이 넘쳐도 조용히 잘라 내기 때문이다(docs/rust-plan.md §10).

use core::num::{NonZeroU8, NonZeroU16};

/// `usize` 칸 번호를 `u32` 번호로 바꾼다. 로더가 개수를 제한하므로 넘치지 않는다.
fn u32_from_index(index: usize) -> u32 {
    u32::try_from(index).expect("칸 번호는 u32에 들어간다: 로더가 개수를 제한한다")
}

/// `u32` 번호를 `usize` 칸 번호로 바꾼다. 32비트 이상의 기계에서는 늘 된다.
fn index_from_u32(value: u32) -> usize {
    usize::try_from(value).expect("u32는 usize에 들어간다: 32비트 이상의 기계만 지원한다")
}

/// 프로빈스 번호. `World::provinces`와 `State::provinces`의 칸 번호와 같다.
///
/// 와이어에서 온 명령에는 없는 번호가 들어 있을 수 있다. 그런 값도 담을 수 있어야
/// 검증에서 `UNKNOWN_PROVINCE`로 거부할 수 있으므로, 범위를 제한하지 않는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct ProvinceId(pub u32);

impl ProvinceId {
    /// `Vec`의 칸 번호에서 만든다.
    pub fn from_index(index: usize) -> Self {
        Self(u32_from_index(index))
    }

    /// `Vec`의 칸 번호로 쓴다.
    pub fn index(self) -> usize {
        index_from_u32(self.0)
    }
}

/// 사단 번호. 1부터 차례로 붙이고 다시 쓰지 않는다.
///
/// 와이어에서 온 명령에는 0이나 없는 번호가 들어 있을 수 있어서 0도 담을 수 있게 둔다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct DivisionId(pub u32);

/// 진영 번호. 1부터 붙인다.
///
/// 0은 "없음"이었다(state.md §2). 러스트에서는 "없음"을 `Option<FactionId>`의 `None`으로
/// 적는다. 안에 0이 될 수 없는 정수 [`NonZeroU8`]을 쓰므로, 컴파일러가 0을 `None`의 표시로
/// 쓸 수 있어 `Option<FactionId>`도 1바이트다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct FactionId(NonZeroU8);

impl FactionId {
    /// 번호에서 만든다. 0이면 `None`이다.
    pub fn new(value: u8) -> Option<Self> {
        NonZeroU8::new(value).map(Self)
    }

    /// `World::factions`의 칸 번호(0부터)에서 만든다. 진영 번호는 칸 번호 + 1이다.
    ///
    /// # Panics
    ///
    /// 칸 번호가 254를 넘으면 멈춘다. 로더가 진영을 200개까지만 받는다.
    pub fn from_index(index: usize) -> Self {
        let value = u8::try_from(index + 1).expect("진영은 200개까지: 로더가 제한한다");
        Self(NonZeroU8::new(value).expect("칸 번호 + 1은 0이 아니다"))
    }

    /// 번호 그대로(1부터).
    pub fn get(self) -> u8 {
        self.0.get()
    }

    /// `World::factions`의 칸 번호(0부터).
    pub fn index(self) -> usize {
        usize::from(self.0.get()) - 1
    }
}

/// 유닛 타입 번호. `World::unit_types`의 칸 번호와 같다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct UnitTypeId(pub u16);

impl UnitTypeId {
    /// `Vec`의 칸 번호로 쓴다.
    pub fn index(self) -> usize {
        usize::from(self.0)
    }
}

/// 지형 번호. `World::terrains`의 칸 번호와 같다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct TerrainId(pub u16);

impl TerrainId {
    /// `Vec`의 칸 번호로 쓴다.
    pub fn index(self) -> usize {
        usize::from(self.0)
    }
}

/// 주(state) 번호. 1부터 붙인다. 주에 속하지 않은 프로빈스는 `Option<RegionId>`의 `None`이다.
///
/// 데이터 파일과 문서는 주를 state라고 부르지만, 코드에서는 [`crate::State`]가 이미 동적
/// 상태의 이름이라 region이라고 부른다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct RegionId(NonZeroU16);

impl RegionId {
    /// 번호에서 만든다. 0이면 `None`이다.
    pub fn new(value: u16) -> Option<Self> {
        NonZeroU16::new(value).map(Self)
    }

    /// `World::regions`의 칸 번호(0부터)에서 만든다. 주 번호는 칸 번호 + 1이다.
    ///
    /// # Panics
    ///
    /// 칸 번호가 65,534를 넘으면 멈춘다. 로더가 주의 수를 제한한다.
    pub fn from_index(index: usize) -> Self {
        let value = u16::try_from(index + 1).expect("주는 65,535개까지: 로더가 제한한다");
        Self(NonZeroU16::new(value).expect("칸 번호 + 1은 0이 아니다"))
    }

    /// 번호 그대로(1부터).
    pub fn get(self) -> u16 {
        self.0.get()
    }

    /// `World::regions`의 칸 번호(0부터).
    pub fn index(self) -> usize {
        usize::from(self.0.get()) - 1
    }
}

/// 군 번호. 시나리오에 적힌 순서로 1부터 붙인다(operations-plan.md §5.1).
///
/// 사단 번호처럼 와이어에서 온 명령에는 0이나 없는 번호가 들어 있을 수 있어서, 범위를
/// 제한하지 않는 정수로 둔다. 사단이 군에 들지 않은 것은 `Option<ArmyId>`의 `None`이다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct ArmyId(pub u32);

impl ArmyId {
    /// `World::armies`와 `State::armies`의 칸 번호(0부터)에서 만든다. 군 번호는 칸 번호 + 1이다.
    pub fn from_index(index: usize) -> Self {
        Self(u32_from_index(index + 1))
    }

    /// 칸 번호(0부터). 0번 군은 없으므로 `None`이다.
    pub fn index(self) -> Option<usize> {
        index_from_u32(self.0).checked_sub(1)
    }
}

/// 지휘관 번호. `World::commanders`의 키의 사전순으로 1부터 붙인다.
///
/// 군에 지휘관이 없는 것은 `Option<CommanderId>`의 `None`이다(인코딩에서는 0).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct CommanderId(NonZeroU16);

impl CommanderId {
    /// 번호에서 만든다. 0이면 `None`이다.
    pub fn new(value: u16) -> Option<Self> {
        NonZeroU16::new(value).map(Self)
    }

    /// `World::commanders`의 칸 번호(0부터)에서 만든다.
    ///
    /// # Panics
    ///
    /// 칸 번호가 65,534를 넘으면 멈춘다. 로더가 지휘관의 수를 제한한다.
    pub fn from_index(index: usize) -> Self {
        let value = u16::try_from(index + 1).expect("지휘관은 65,535명까지: 로더가 제한한다");
        Self(NonZeroU16::new(value).expect("칸 번호 + 1은 0이 아니다"))
    }

    /// 번호 그대로(1부터).
    pub fn get(self) -> u16 {
        self.0.get()
    }

    /// `World::commanders`의 칸 번호(0부터).
    pub fn index(self) -> usize {
        usize::from(self.0.get()) - 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::mem::size_of;

    #[test]
    fn none_takes_no_extra_byte() {
        assert_eq!(size_of::<Option<FactionId>>(), 1);
        assert_eq!(size_of::<Option<RegionId>>(), 2);
        assert_eq!(size_of::<Option<CommanderId>>(), 2);
    }

    #[test]
    fn army_zero_has_no_index() {
        assert_eq!(ArmyId(0).index(), None);
        assert_eq!(ArmyId(3).index(), Some(2));
        assert_eq!(ArmyId::from_index(2), ArmyId(3));
    }

    #[test]
    fn faction_index_is_one_less_than_its_number() {
        let f = FactionId::from_index(0);
        assert_eq!((f.get(), f.index()), (1, 0));
        assert_eq!(FactionId::new(0), None);
    }
}
