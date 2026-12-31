//! # opponent: 사람이 없는 나라를 맡는 상대
//!
//! 상대는 플레이어의 자리에 앉은 프로그램이다. 사람이 화면에서 누르는 것(군단에 작전 맡기기, 야전군으로
//! 묶기, 자동 생산 목록, 사단을 군단에 넣기)을 방침([`Policy`])에 따라 대신 누른다. 그 아래의 길 찾기와
//! 배치는 플레이어가 쓰는 참모(`staff` 크레이트)가 그대로 하고, 서버의 규칙도 같다. 보너스는 없다.
//! 규칙은 docs/opponents.md에 있다.
//!
//! ## 보이는 것만 본다
//!
//! 받는 것은 사람이 받는 것뿐이다: 공개된 지도와 규칙([`staff::Map`]), 시작할 때 칸마다의 주인(모두에게
//! 공개다), 틱마다의 자기 나라의 뷰([`view::View`]). 판의 상태를 받는 함수가 없다.
//!
//! ## 쓰는 법
//!
//! ```text
//! 틱마다    for order in opponent.turn(&view) { 서버로 보낸다 }
//! ```
//!
//! ## 읽는 순서
//!
//! 1. [`Opponent`](이 파일): 방침과 참모를 묶은 것. 밖에서 부르는 함수 모두.
//! 2. `tuning.rs`: 방침의 수치 모두.
//! 3. `general.rs`: 방침이 기억하는 것과, 언제 무엇을 따지는가.
//! 4. `organize.rs`: 군단을 묶어 국경에 세우고 자동 생산 목록을 정한다. 두 방침이 함께 쓴다.
//! 5. `offensive.rs`: 어디를 무엇으로 칠지, 언제 거둘지.
//! 6. `relief.rs`: 보급이 끊긴 제 사단에게 길을 연다.
//! 7. `pocket.rs`: 보급이 끊긴 적을 친다.
//! 8. `navy.rs`: 항구를 지키고, 군함을 세우고, 상륙한다.
//! 9. `lanes.rs`: 보급을 많이 잃는 바다를 막고, 며칠 뒤에 풀어 본다.
//! 10. `commanders.rs`: 군단이 맡은 일에 맞는 군단장을 앉힌다.
//! 11. `ground.rs`: 뷰에서 읽은 땅. 이어진 땅, 국경, 보이는 적의 힘.
//! 12. `written.rs`: 시나리오가 방침을 "자유"로 둔 나라의 방침을 판의 시드로 정한다.
//!
//! 시계도 난수도 없고 `no_std`다: 같은 뷰를 같은 차례로 주면 어느 기계에서나 같은 명령을 낸다.

#![no_std]

extern crate alloc;

use alloc::vec::Vec;

use sim::{FactionId, World};
use staff::{Map, Order, Staff};
use view::View;

mod commanders;
mod general;
mod ground;
mod lanes;
mod navy;
mod offensive;
mod organize;
mod pocket;
mod relief;
pub mod tuning;
mod written;

pub use general::General;
pub use navy::{Landing, Phase};
pub use offensive::{Goal, Offensive};
pub use written::{Written, settle};

/// 나라의 방침. 시나리오가 정해 두거나, 판의 시드로 정한다([`settle`]).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Policy {
    /// 지키는 나라: 국경 전체에 군을 세우고, 빼앗긴 제 땅을 되찾는 데만 나선다.
    Defend,
    /// 치는 나라: 국경을 지키면서 한 번에 한 나라를 골라 군의 일부로 친다.
    #[default]
    Attack,
    /// 이 틱 전에는 지키는 나라이고, 이 틱부터 치는 나라다.
    AttackFrom(u64),
}

impl Policy {
    /// 이 틱에 다른 나라를 치러 나서는 나라인가.
    pub fn strikes(self, tick: u64) -> bool {
        match self {
            Self::Defend => false,
            Self::Attack => true,
            Self::AttackFrom(from) => tick >= from,
        }
    }
}

/// 판을 시작할 때의 땅. 모두에게 공개인 것만 있다. 판의 도중에 앉아도 제 땅이 어디였는지 안다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Start {
    /// 칸마다의 주인.
    pub owners: Vec<Option<FactionId>>,
    /// 칸마다의 생산 시설 레벨.
    pub factories: Vec<u8>,
}

impl Start {
    /// 세계에서 옮긴다.
    pub fn of(world: &World) -> Self {
        Self {
            owners: world.initial_control.clone(),
            factories: world.provinces.iter().map(|p| p.factory).collect(),
        }
    }
}

/// 나라 하나를 맡은 상대: 방침에 따라 지시하는 [`General`]과, 그 지시를 받는 [`Staff`].
#[derive(Clone)]
pub struct Opponent {
    us: FactionId,
    map: Map,
    general: General,
    staff: Staff,
}

impl Opponent {
    /// 자리에 앉는다. 판의 도중이어도 된다.
    pub fn new(map: Map, us: FactionId, policy: Policy, start: &Start) -> Self {
        let mut staff = Staff::new(map.clone(), us);
        staff.receive_everywhere();
        Self {
            us,
            general: General::new(us, policy, start),
            staff,
            map,
        }
    }

    /// 세계에서 공개된 것만 옮겨 앉힌다.
    pub fn of(world: &World, us: FactionId, policy: Policy) -> Self {
        Self::new(Map::of(world), us, policy, &Start::of(world))
    }

    /// 바다로 갈라진 제 땅끼리, 배로 `most`칸 안이면 남는 사단을 나눈다. 처음에는 꺼져 있다: 재 볼 때 켠다(docs/opponents.md §6).
    #[must_use]
    pub fn sharing_over_sea(mut self, most: u32) -> Self {
        self.general.share_over_sea(most);
        self
    }

    /// 새 뷰를 보고 참모에게 지시한 다음, 이번 틱에 서버로 보낼 기본 명령을 낸다. 늦었으면 틱을 건너뛰어도
    /// 된다.
    pub fn turn(&mut self, view: &View) -> Vec<sim::Order> {
        self.staff.observe(view);
        self.general.watch(&self.map, view);
        let due = self.general.is_due(view);
        let ground = due.then(|| ground::Ground::new(&self.map, view, self.us));
        match &ground {
            Some(ground) => self.general.judge(ground, &mut self.staff),
            None => self.general.halt(view, &mut self.staff),
        }
        let mut orders = self.staff.commands();
        if let Some(ground) = &ground {
            orders.extend(organize::first_division(
                &self.map,
                view,
                self.us,
                self.staff.production().raise,
            ));
            orders.extend(navy::Navy::build(ground));
            orders.extend(commanders::seat(ground, |id| self.general.duty(id)));
        }
        orders
    }

    /// 낸 명령을 서버가 거부했다. 짓기와 만들기와 보내기만 참모에게 알린다: 나머지는 참모가 다음 뷰에서
    /// 안다.
    pub fn refused(&mut self, order: sim::Order) {
        if order.plans_works() || order.ships() {
            // 시킨 일이나 건 보내기를 잊게 할 뿐이라 거부되지 않는다.
            let _ = self.staff.order(&Order::Dropped(order));
        }
    }

    /// 방침이 지금 하고 있는 것.
    pub fn general(&self) -> &General {
        &self.general
    }

    /// 지시를 받는 참모. 검사와 표를 찍는 예제가 계획을 본다.
    pub fn staff(&self) -> &Staff {
        &self.staff
    }
}
