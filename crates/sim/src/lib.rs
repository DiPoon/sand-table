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
//! 6. 틱의 단계: `movement`(이동) → `occupation`(점령) →
//!    `economy`(생산품의 흐름: 만들고, 병력을 채우고, 짓고, [`sends`]로 옮긴다) → `combat`(전투) → 다시 `occupation` →
//!    `recovery`(조직력 회복).
//!    함께 쓰는 것: `occupancy`(누가 어디 있는가), `precedence`(마주 선 사단의 우선권),
//!    `retreat`(후퇴 목적지), `corps`(군단의 편성과 군단장),
//!    `naval`(바다: 군함의 싸움, 항구, 보급 치기), `rng`(난수. 맵 생성기도 여기의 [`SplitMix64`]를 쓴다). 이 모듈들은 크레이트 밖에 공개하지 않으므로(`mod`, `pub mod`가 아님)
//!    소스 파일을 직접 연다: `crates/sim/src/movement.rs`처럼.
//! 7. [`codec`]: 정규 인코딩, 상태 해시, 데이터 해시.
//! 8. [`check`]: 파일에서 읽은 상태가 세계에 맞는가([`State::check`]).
//! 9. [`works`]: 짓고 만들고 철거하는 일.
//! 10. [`verdict`]: 누가 졌는가, 그 땅은 어디로 가는가, 판이 끝났는가, 누가 이겼는가.
//!
//! 길 찾기와 작전은 여기에 없다. 서버는 판단하지 않고 기본 명령만 집행하며, 전선과 섬멸을 사단마다의
//! 길로 바꾸는 일은 `staff` 크레이트(참모)가 한다(operations.md).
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
pub mod sends;
pub mod state;
pub mod verdict;
pub mod works;
pub mod world;

mod combat;
mod corps;
mod economy;
mod front;
mod movement;
mod naval;
mod occupancy;
mod occupation;
mod precedence;
mod reach;
mod recovery;
mod retreat;
mod rng;

#[cfg(feature = "testkit")]
pub mod testkit;

pub use check::InvalidState;
pub use codec::{DecodeError, Decoder, Encoder, Hash};
pub use command::{
    Build, Command, Death, MAX_PATH, Membership, Order, RejectReason, Rejection, StepResult,
};
pub use corps::place;
pub use engine::{Engine, Planned};
pub use front::line_up;
pub use id::{
    ArmyId, CommanderId, CorpsRef, DivisionId, FactionId, ProvinceId, SendId, TerrainId,
    UnitTypeId, WorkId,
};
pub use reach::is_source;
// 난수 모듈은 감춰 두고, 맵 생성기가 쓰는 난수열 타입만 내보낸다.
pub use rng::SplitMix64;
pub use sends::{Loss, Send, Sends};
pub use state::{Army, Division, Entry, FactionState, Halt, ProvinceState, Rail, Role, State};
pub use verdict::{Defeat, DefeatCause, Outcome};
pub use works::{ByList, Hold, Job, MAX_WORKS, Structure, Work};
pub use world::{
    BuildRules, Commander, EconomyRules, Edge, Faction, InitialArmy, InitialDivision, Lane,
    ModeThreshold, NavalRules, OperationRules, PRODUCT, Province, River, Rules, Stance, Step,
    Terrain, UnitType, World,
};

/// 규칙 코드가 결과를 바꾸는 방식으로 바뀔 때 올리는 번호(persistence.md §3의 `sim_version`).
///
/// 다른 번호로 쓴 명령 로그와 스냅샷은 재생할 수 없다. 1은 옛 Go 엔진과 같은 규칙이고,
/// 2에서 작전 계층(operations-plan.md의 A)이, 3에서 돌파사단과 진영의 예비 병력, 날마다의
/// 증원(m2-plan.md)이, 4에서 전선을 그 모양으로 만드는 공세선과 지역 점령, 전부 취소
/// (attack-lines-plan.md)가 들어왔다.
/// 5에서 군단별 전선 유지와 일회성 명령을 분리했다.
/// 6에서 실제 전황을 추적하는 작전과 야전군을 추가했다.
/// 7에서 작전 번호, 섬멸 지정 검증, 공격하거나 적지로 들어가는 데 필요한
/// 최소 조직력과 집결 중 재공격 대기를 추가하고,
/// 계획 보너스를 어느 명령으로 공격해도 소모하게 했다.
/// 8에서 공격하는 사단이 목표 칸에 들어가 싸우게 했다.
/// 9에서 거리로 정하던 보급과 예비 병력을 없애고, 생산품이 생산 시설에서 허브와 철도를 거쳐
/// 사단의 병력을 채우게 했다(economy.md).
/// 10에서 사단의 이동을 칸 목록으로 받고, 작전과 계획 보너스, 명령의 전달 지연을 뺐다. 길과 계획은
/// 보내는 쪽이 정한다(operations.md).
/// 11에서 진영이 지는 때가 바뀌었다: 사단과 생산 시설이 함께 없어졌을 때와, 시나리오가 정하면 생산
/// 시설을 거의 다 빼앗겼을 때다. 진 진영의 남은 땅은 다른 진영에 넘어간다(rules.md §10).
/// 12에서 집결과 허브의 분배, 받는 차례가 없어졌다: 생산품은 칸에 쌓이고, 걸어 둔 보내기가 정해 준 길로
/// 옮긴다. 조직력은 선 칸에 재고가 있어야 온전히 돌아오고, 시설을 철거할 수 있다(economy.md).
/// 13에서 군단을 해체할 수 있게 됐고(rules.md §9.1), 판 중에 만든 군단과 사단의 이름이 한글이 됐다.
/// 14에서 일에 누가 시켰고 누가 멈췄는지를 적고, 자동 생산 목록의 명령은 손의 일을 건너뛴다(economy.md §2). 군단을
/// 가리키는 명령은 그 군단을 만든 틱도 적는다. 제한 시간의 판정은 멈춘 시설도 센다(rules.md §10.4).
/// 15에서 바다가 열렸다: 사단이 배로 건너고, 군함이 바다를 지키고, 보급이 항구로 드나든다(rules.md §11).
/// 16에서 허브를 짓고 있는 해안에, 항구가 아니어도 그 공사의 몫을 배로 내린다(rules.md §11.4).
/// 17에서 보급이 길로만 끊긴다: 적의 칸에서 싸우는 사단이 떠나온 칸의 재고로 병력을 채우고, 보내기가 교전 중인 칸에
/// 들어가고, 조직력은 재고 대신 보급이 닿는지를 본다(economy.md §6).
/// 18에서 배가 항구에서 떠나 항구에 내린다: 보내기 하나가 바다와 땅을 섞어 지나지 못한다(rules.md §11.4). 이동은
/// 길의 첫 칸이 사단이 이미 선 칸이면 그 칸을 떼고 받는다(rules.md §1).
pub const SIM_VERSION: u32 = 18;
