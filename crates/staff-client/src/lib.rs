//! # staff-client: 접속하는 쪽의 참모
//!
//! 참모([`staff::Staff`])는 러스트의 값으로 말한다. 이 크레이트는 그것을 서버가 보낸 메시지의 바이트와
//! 이어, 뷰를 따로 해석하지 않고도 쓸 수 있게 한다(operations.md §8).
//!
//! - [`Session`]: 접속 하나. 서버의 메시지를 넣으면 뷰를 따라가고, 보낼 명령의 바이트를 낸다. 전역
//!   상태가 없으므로 프로그램 하나가 여러 진영의 것을 함께 들 수 있다.
//! - `exports`(wasm에만 있다): 브라우저의 자바스크립트가 부르는 함수들. 인스턴스 하나에 접속이 하나다.

mod session;

#[cfg(target_arch = "wasm32")]
mod exports;

pub use session::{Error, Session};
