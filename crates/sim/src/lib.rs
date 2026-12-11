//! # sim: 결정론 시뮬레이션 코어
//!
//! 판의 규칙을 구현한다. 같은 데이터([`World`]), 같은 시드, 같은 명령이면 어느 기계에서
//! 돌려도 틱마다 같은 상태([`State`])와 같은 해시가 나온다. 명세는 `docs/` 아래의
//! rules.md(규칙), tick.md(한 틱의 순서와 결정론 규칙), state.md(상태와 정규 인코딩)다.
//!
//! ## 왜 `no_std`인가
//!
//! 이 크레이트는 표준 라이브러리(std) 가운데 운영체제에 기대는 부분, 곧 파일, 네트워크,
//! 스레드, 시계, `HashMap`을 쓰지 못한다. 모두 "데이터, 시드, 명령"에 들어 있지 않은
//! 입력이라 결과를 흔들 수 있기 때문이다. 쓰지 않겠다고 약속하는 대신 컴파일러가 막게 했다.
//! `Vec`, `String`, `BTreeMap` 같은 것은 `alloc`에서 가져온다.
//!
//! ## 읽는 순서
//!
//! 1. [`id`]: 프로빈스, 진영, 사단 같은 것을 가리키는 번호의 타입(새 타입, newtype).
//! 2. [`world`]: 판이 만들어진 뒤로 바뀌지 않는 데이터.
//! 3. [`state`]: 틱마다 바뀌는 상태.
//! 4. [`command`]: 플레이어의 명령과 거부 사유, 한 틱의 결과.
//! 5. [`engine`]: 한 틱을 진행하는 [`Engine::step`]. 여기서 아래 단계를 차례로 부른다.
//! 6. 틱의 단계: `operations`(작전: 자리 나누기와 경로) → `movement`(이동과 점령) →
//!    `front`(전선의 따라가기) → `supply`(보급) → `combat`(전투) → `recovery`(회복) →
//!    `operations`(계획 보너스) → `reinforce`(날이 바뀔 때의 증원).
//!    함께 쓰는 것: `occupancy`(누가 어디 있는가), `retreat`(후퇴 목적지), `path`(경로),
//!    `losses`(병력 피해가 인력과 장비를 줄인다),
//!    `rng`(난수. 맵 생성기도 여기의 [`SplitMix64`]를 쓴다). 이 모듈들은 크레이트 밖에 공개하지 않으므로(`mod`, `pub mod`가 아님)
//!    소스 파일을 직접 연다: `crates/sim/src/movement.rs`처럼.
//! 7. [`codec`]: 정규 인코딩, 상태 해시, 데이터 해시.
//! 8. [`check`]: 파일에서 읽은 상태가 세계에 맞는가([`State::check`]).
//!
//! 테스트와 벤치가 쓰는 격자 세계와 명령 스크립트는 `testkit` 기능을 켜면 생기는
//! `testkit` 모듈에 있다.

#![no_std]

// `no_std`에서도 힙을 쓰는 타입(Vec, String, VecDeque)은 alloc 크레이트에 있다.
extern crate alloc;

pub mod check;
pub mod codec;
pub mod command;
pub mod engine;
pub mod id;
pub mod state;
pub mod world;

mod combat;
mod front;
mod losses;
mod movement;
mod occupancy;
mod operations;
mod path;
mod recovery;
mod reinforce;
mod retreat;
mod rng;
mod supply;

#[cfg(feature = "testkit")]
pub mod testkit;

pub use check::InvalidState;
pub use codec::{DecodeError, Decoder, Encoder, Hash};
pub use command::{Command, Death, Order, RejectReason, Rejection, StepResult};
pub use engine::Engine;
pub use front::line_up;
pub use id::{
    ArmyId, CommanderId, DivisionId, FactionId, ProvinceId, RegionId, TerrainId, UnitTypeId,
};
pub use operations::{MAX_LINE, MAX_OFFENSIVE_LINES};
// 난수 모듈은 감춰 두고, 맵 생성기가 쓰는 난수열 타입만 내보낸다.
pub use rng::SplitMix64;
pub use state::{Army, Division, Execution, FactionState, Mode, ProvinceState, Role, State};
pub use world::{
    Commander, Edge, EquipmentKind, Faction, InitialArmy, InitialDivision, ModeThreshold,
    OperationRules, Province, Region, River, Rules, Terrain, UnitType, World,
};

/// 규칙 코드가 결과를 바꾸는 방식으로 바뀔 때 올리는 번호(persistence.md §3의 `sim_version`).
///
/// 다른 번호로 쓴 명령 로그와 스냅샷은 재생할 수 없다. 1은 옛 Go 엔진과 같은 규칙이고,
/// 2에서 작전 계층(operations-plan.md의 A)이, 3에서 인력과 장비, 증원(m2-plan.md)이 들어왔다.
pub const SIM_VERSION: u32 = 3;

/// 낱개 하나(사람 1명, 장비 1개)의 포인트. 상태의 인력과 장비는 포인트로 센다.
///
/// 한 틱의 손실이 1명이나 1개에 못 미쳐도 버림으로 사라지지 않게 하려는 것이다
/// (m2-plan.md §6.1). 데이터 파일, [`World`], 와이어는 낱개를 쓴다. 낱개에서 포인트로 바꾸는
/// 곳은 엔진의 처음 상태와 정원 계산([`UnitType::manpower_points`])이고, 포인트에서 낱개로
/// 바꾸는 곳은 뷰다.
pub const POINTS: i64 = 1000;
