//! # proto: 와이어 메시지
//!
//! 서버와 클라이언트는 WebSocket 프레임 하나에 Protobuf 메시지 하나를 주고받는다
//! (protocol.md §1). 스키마는 `proto/sandtable/v1/sandtable.proto`이고, 이 크레이트의
//! [`pb`] 모듈은 그 스키마에서 prost가 만든 코드다(`make proto`가 다시 만든다).
//!
//! 코어와 뷰의 타입은 와이어의 타입과 다르다. 번호는 새 타입이고, "없음"은 `Option`이다.
//! 둘 사이를 바꾸는 코드가 [`convert`]에 있다.
//!
//! ## 읽는 순서
//!
//! 1. `proto/sandtable/v1/sandtable.proto`: 메시지의 모양.
//! 2. [`pb`]: 그 모양을 러스트 구조체로 옮긴 생성 코드. 고치지 않는다.
//! 3. [`convert`]: 코어·뷰 ↔ 와이어.
//! 4. [`staff`]: 참모 ↔ 와이어. 서버가 아니라 접속하는 쪽이 쓴다.

pub mod convert;
pub mod staff;

/// prost가 스키마에서 만든 메시지들. 손으로 고치지 않는다.
///
/// 생성 코드는 이 레포의 린트(문서 주석, `as` 금지 등)를 따르지 않으므로 이 모듈에서만 끈다.
#[allow(
    missing_docs,
    clippy::all,
    clippy::as_conversions,
    clippy::unwrap_used,
    clippy::float_arithmetic
)]
pub mod pb {
    include!("gen/sandtable/v1/sandtable.v1.rs");
}

/// 이 빌드가 말하는 프로토콜의 번호(protocol.md §1). 다르면 접속을 거부한다.
///
/// 2에서 작전 계층의 명령과 군의 뷰가, 3에서 자기 진영의 예비 병력(`FactionView`)이,
/// 4에서 단계의 종류와 구역, 전부 취소, 해안 표시(attack-lines-plan.md §5.11)가 들어왔다.
/// 5에서 군의 명령과 뷰를 전선, 작업 대기열, 점령 개시로 바꿨다.
/// 6에서 현재 전황에 따른 임무, 야전군과 담당 구간, 생성한 지도의 공유 경계를 보낸다.
/// 7에서 작전 번호와 지정한 섬멸 유형 및 영역의 확인 값, 적지 앞에서 회복을 기다리는 사단의
/// 표시를 추가했다. 8에서 적 칸에서 싸우는 사단이 떠나온 칸을 보낸다.
/// 9에서 예비 병력과 주(州)가 빠지고, 시설의 레벨, 자기 칸의 재고와 스테이트, 철도의 흐름, 사단의
/// 회복이 모자란 까닭, 진영의 경제 장부가 들어왔다.
/// 10에서 칸 목록으로 내리는 이동과 정지, 참모가 쓰는 규칙의 상수가 들어오고, 작전과 야전군의 명령과
/// 뷰가 서버에서 빠져 화면과 참모 사이의 메시지(`staff.proto`)가 됐다.
pub const PROTOCOL_VERSION: u32 = 10;
