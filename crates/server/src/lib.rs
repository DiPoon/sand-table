//! # server: 방과 전송
//!
//! `sandtable-server`의 몸통이다. 방(match) 하나는 tokio 태스크 하나이고, 그 태스크만
//! 상태를 고친다. 접속(세션)마다 WebSocket을 읽고 쓰는 태스크가 있고, 방과는 채널로만
//! 말한다(tick.md §1).
//!
//! ```text
//! 브라우저 ──WebSocket──▶ session ──Event──▶ room_loop ─▶ Room ─▶ sim::Engine
//!          ◀─────────── session ◀─Outgoing─ (송신 큐)        └─▶ Storage ─▶ persist
//! ```
//!
//! 비동기(async) 코드는 `session`, `room_loop`, `http`에만 있다. 방의 규칙(`room`)과
//! 영속성(`storage`)은 동기 코드라 런타임 없이 테스트할 수 있다.
//!
//! ## 읽는 순서
//!
//! 1. [`message`]: 방이 세션에 보내는 메시지와 오류 코드.
//!    [`outbox`]: 그것을 담는 송신 큐.
//! 2. [`room`]: 방 하나. 명령 큐, 대기실, 틱, 참가자에게 보내기.
//!    `nation`: 그 방이 나라마다 하나씩 두는 것.
//!    [`crew`]: 한 나라를 여럿이 맡을 때 누가 무엇을 맡았는가.
//!    [`maps`]: 방이 고를 수 있는 지도들.
//! 3. [`storage`]: 방의 명령 로그와 스냅샷, 복구. [`shelf`]: 참가자가 맡겨 둔 계획.
//!    [`film`]: 끝난 판의 다시 보기.
//! 4. [`room_loop`]: 방의 태스크. 언제 틱을 돌리는가, 디스크를 어떻게 기다리는가.
//! 5. [`session`]: WebSocket 접속 하나. [`seat`]: 사람이 없는 나라에 앉는 상대.
//!    [`sight`]: 그 상대에게 보이는 판.
//! 6. [`http`]: 라우터. `/ws`, `/api/match`, `/api/map`, `/api/menu`, `/api/replay`, 정적 파일.
//! 7. [`wire`]: 방의 메시지를 와이어 메시지로.
//! 8. `src/main.rs`: 명령줄 옵션과 서버의 시작과 끝.

pub mod crew;
pub mod film;
pub mod http;
pub mod maps;
pub mod message;
mod nation;
pub mod outbox;
pub mod room;
pub mod room_loop;
pub mod seat;
pub mod session;
pub mod shelf;
pub mod sight;
pub mod storage;
pub mod wire;
