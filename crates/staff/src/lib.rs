//! # staff: 참모
//!
//! 플레이어의 계획(전선, 지역 점령, 섬멸, 집결, 야전군)을 사단마다의 이동과 정지로, 생산의 목록을
//! 짓기와 만들기로 바꾼다. 서버는 판단하지 않고 그 기본 명령만 집행한다(operations.md). 실시간 대전에서는 플레이어의 브라우저에서
//! 돌고, 서버가 대신 지휘하는 모드에서는 서버에서 돈다.
//!
//! ## 보이는 것만 본다
//!
//! 참모가 받는 것은 셋뿐이다: 공개된 지도와 규칙([`Map`]), 자기 진영의 뷰([`view::View`]), 플레이어가
//! 계획을 고치는 명령([`Order`]). 판의 상태([`sim::State`])를 받는 함수가 하나도 없으므로, 안개 뒤의
//! 것을 쓰려고 해도 쓸 수 없다. 소스에 그런 이름이 없다는 것은 `crates/sim/tests/source_rules.rs`가, 안개 뒤를
//! 바꿔도 내는 명령이 같다는 것은 `tests/sight.rs`가 본다.
//!
//! ## 쓰는 법
//!
//! ```text
//! 틱마다      staff.observe(&view)
//! 조작마다    staff.order(&order)?
//! 그 뒤에     for order in staff.commands() { 서버로 보낸다 }
//! 화면은      staff.armies(), staff.divisions(), staff.resting(), staff.production()
//! 맡기기      staff.plans()  →  Staff::restart(map, faction, &view, &pending, Some(&plans))
//! ```
//!
//! ## 읽는 순서
//!
//! 1. [`Staff`](`staff.rs`): 밖에서 부르는 함수 모두.
//! 2. `map.rs`, `division.rs`, `army.rs`, `order.rs`: 지도, 사단, 조직, 계획을 고치는 명령.
//! 3. `desk.rs`: 참모가 아는 판. 뷰를 따라가고(`observe`) 할 일을 정한다(`decide`).
//! 4. [`objectives`]: 전선과 섬멸의 대상을 지정하고 추적한다. 누른 칸에서 이어진 땅을 맡고, 본토는 공장으로 가른다. `lifecycle.rs`: 작전의 완료와 실패.
//! 5. `placement.rs`: 사단에게 자리를 나눈다. 조직마다 따로 나누고, 다른 조직의 사단은 보지 않는다. `coast.rs`: 전선이 해안을 지키는 법. `path.rs`: 길 찾기. `costs.rs`: 기억해 두는 이동 비용.
//! 6. `orders.rs`: 명령의 검사와 적용. `fleets.rs`: 함대. `watch.rs`: 함대가 바닷길을 지키기. `chase.rs`: 군함이 적 군함을 쫓기. `escort.rs`: 군함과 사단이 함께 건너기. `plans.rs`: 서버에 맡겨 둘 계획. `codec.rs`: 그것의 인코딩. `restart.rs`: 거기서 새로 시작하기.
//! 7. `production.rs`: 자동 생산 목록(economy.md §12). 무엇을 어디에 시킬지(`production/choose.rs`)와 어디에
//!    먼저 보낼지(`production/supply.rs`)가 나뉘어 있다.
//! 8. `charge.rs`: 한 나라를 여럿이 맡았을 때 참모마다 맡은 것과, 넘겨주기.
//! 9. `supply.rs`: 자동 보급의 장부(economy.md §8). `nearest.rs`: 남는 칸과 자리가 있는 허브로 가는 길.
//!
//! 코어와 같은 이유로 `no_std`이고 정수만 쓴다: 같은 뷰와 같은 명령이면 어느 기계에서나 같은 명령이
//! 나온다.

#![no_std]

extern crate alloc;

mod nearest;
pub mod objectives;

mod army;
mod charge;
mod chase;
mod coast;
mod codec;
mod costs;
mod desk;
mod division;
mod escort;
mod fleets;
mod lifecycle;
mod lineup;
mod map;
mod order;
mod orders;
mod path;
mod placement;
mod plans;
mod production;
mod restart;
mod staff;
mod supply;
mod watch;

pub use army::{AfterRally, Army, Ending, Wait};
pub use charge::{Charge, Parted, Parting, Share};
pub use chase::{Chase, Waits};
pub use division::{Assignment, Division};
pub use escort::{Broken, Escort, Landed, Unguarded};
pub use fleets::Fleet;
pub use map::{Economy, Map, Place, Road, Rules, UnitType, landmasses, waters};
pub use objectives::{Against, Mission, Task};
pub use order::{CancelStage, MAX_WAYPOINTS, Order, Refusal};
pub use path::route;
pub use plans::{Change, Plans};
pub use production::{
    AutoWork, FULL_FOR, JUDGE_EVERY, Lack, Line, MOST_WORKS, ProductionList, Progress, Receiver,
    Standing,
};
pub use staff::Staff;
pub use watch::{Outmatched, Sortie, WATCH_REACH, Watch};
