//! 한 나라의 눈으로 본 판: 방이 상대의 스레드에 건네는 것.
//!
//! 러스트의 비공개는 모듈 단위다. 그래서 이 파일에는 [`Sight`]와 그것을 만드는 함수만 둔다: 받는 쪽
//! (`seat` 모듈)에서는 안의 상태를 읽는 코드가 컴파일되지 않는다.

use std::sync::Arc;

use sim::{FactionId, State, World};
use view::View;

/// 한 틱의 판을 한 나라의 눈으로 본 것. 꺼낼 수 있는 것은 그 나라의 뷰뿐이고, 사람에게 보내는 것과 같은
/// 함수([`View::build`])로 만든다.
///
/// 뷰 대신 이것을 보내는 까닭은 시간이다. 큰 지도에서 나라 아홉의 뷰를 방이 만들면 틱이 몇 ms 길어진다.
/// 상태를 한 번 복제하는 것은 0.1ms가 안 되고, 뷰는 자리마다 제 스레드에서 만든다. 상태는 밖에서 꺼낼 수
/// 없다.
pub struct Sight {
    world: Arc<World>,
    state: Arc<State>,
    faction: FactionId,
}

impl Sight {
    pub(crate) fn new(world: Arc<World>, state: Arc<State>, faction: FactionId) -> Self {
        Self {
            world,
            state,
            faction,
        }
    }

    /// 그 나라에게 보이는 것.
    pub fn view(&self) -> View {
        View::build(&self.world, &self.state, self.faction)
    }
}

impl std::fmt::Debug for Sight {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self { state, faction, .. } = self;
        write!(f, "Sight({faction:?}, tick {})", state.tick)
    }
}
