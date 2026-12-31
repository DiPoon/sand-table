//! # view: 진영 하나에게 보이는 것
//!
//! 서버는 상태([`sim::State`]) 전체를 보내지 않는다. 진영마다 시야 안의 것만 골라
//! 뷰([`View`])를 만들고(state.md §6, rules.md §7), 틱마다 직전에 보낸 뷰와의 차이
//! ([`Delta`])만 보낸다(protocol.md §5). 이 크레이트는 상태를 읽기만 하고, 뷰가
//! 시뮬레이션으로 되돌아가는 일은 없다. 그래서 뷰는 해시에 들어가지 않는다.
//!
//! 지켜야 할 약속은 하나다: **처음 뷰에 델타를 차례로 적용하면 그 틱의 뷰와 정확히 같다.**
//! 클라이언트는 이 약속에 기대어 델타만으로 화면을 따라간다.
//!
//! ## 읽는 순서
//!
//! 1. [`sight`]: 진영에게 보이는 프로빈스(시야).
//! 2. [`View`]와 [`View::build`]: 한 틱의 뷰.
//! 3. [`Delta`]와 [`Delta::between`], [`View::apply`]: 두 뷰의 차이와 그 적용.
//!
//! ## 왜 `no_std`인가
//!
//! 코어(`sim`)와 같은 이유다. 뷰는 상태에서 파생하는 순수한 계산이라 파일, 시계, 스레드,
//! `HashMap`이 필요 없다. 쓰지 않는다는 것을 컴파일러가 보증하게 했다.

#![no_std]

extern crate alloc;

pub mod sight;

mod delta;
mod view;

pub use delta::{Delta, ProvinceUpdate, RemoveReason, Removed, SendUpdate, Stocked, Walked};
pub use view::{
    ArmyView, DivisionView, FactionView, OwnDetails, OwnProvince, ProvinceView, RailView, View,
};
