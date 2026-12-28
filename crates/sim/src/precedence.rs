//! 마주 선 적대 사단의 우선권(rules.md §1).
//!
//! 적대 사단 둘은 같은 변을 서로 반대 방향으로 지나치지 않는다. 변을 먼저 차지한 쪽이
//! 건너가고 다른 쪽은 경로를 둔 채 기다린다. 변을 차지한 사단은 둘 가운데 하나다.
//!
//! - 그 변을 걷고 있다: 다음 프로빈스로 나서서 진행도가 쌓였다.
//! - 그 변을 건너와 싸우고 있다: 떠나온 칸과 싸우는 칸을 잇는 변이다. 이때 놓아주면 방어
//!   측이 공격 측의 빈 칸으로 들어가 둘이 자리를 맞바꾸게 된다.
//!
//! 바닷길에는 우선권이 없다. 바다에서는 서로 지나친다.
//!
//! 같은 틱에 새로 나서는 사단끼리는 [`rank`]의 순서로 하나씩 차지한다.

use alloc::collections::BTreeSet;
use core::cmp::Reverse;

use crate::id::{DivisionId, FactionId, ProvinceId};
use crate::rng::{Purpose, Rng};
use crate::state::Division;
use crate::world::World;

/// 같은 틱에 나서거나 도착한 사단의 순서. 작은 쪽이 먼저다.
///
/// 빠른 사단, 그것도 같으면 난수다. 번호는 64비트에 가까운 난수가 똑같을 때에만 본다.
pub(crate) type Rank = (Reverse<i64>, i64, DivisionId);

/// 틱 `tick`에 나서거나 도착한 사단의 순서.
pub(crate) fn rank(world: &World, seed: u64, tick: u64, division: &Division) -> Rank {
    let mut rng = Rng::new(seed, tick, Purpose::Precedence, division.id.0);
    (
        Reverse(world.unit_type(division.unit_type).speed),
        rng.below(i64::MAX),
        division.id,
    )
}

/// 사단이 차지한 변: (떠난 칸, 향하는 칸, 진영).
pub(crate) struct Claims(BTreeSet<(ProvinceId, ProvinceId, FactionId)>);

impl Claims {
    /// 지금 걷고 있거나 건너와 싸우고 있는 사단이 차지한 변을 모은다. 후퇴하는 사단은
    /// 길을 막지도, 막히지도 않는다.
    pub(crate) fn of(world: &World, divisions: &[Division]) -> Self {
        let mut claims = BTreeSet::new();
        let on_foot = |a, b| !world.is_sea(a) && !world.is_sea(b);
        for d in divisions.iter().filter(|d| d.is_alive() && !d.retreating) {
            let walking = d.next_province().filter(|_| d.progress > 0);
            if let Some(next) = walking.filter(|&next| on_foot(d.location, next)) {
                claims.insert((d.location, next, d.faction));
            }
            if let Some(entry) = d.entry.filter(|e| on_foot(e.from, d.location)) {
                claims.insert((entry.from, d.location, d.faction));
            }
        }
        Self(claims)
    }

    /// 사단이 다음 프로빈스로 가는 변을 적이 반대 방향으로 차지했는가.
    pub(crate) fn oppose(&self, division: &Division) -> bool {
        let Some(next) = division.next_province() else {
            return false;
        };
        let (first, last) = (FactionId::from_index(0), FactionId::from_index(254));
        self.0
            .range((next, division.location, first)..=(next, division.location, last))
            .any(|&(_, _, faction)| faction != division.faction)
    }

    /// 사단이 다음 프로빈스로 가는 변을 차지한다.
    pub(crate) fn take(&mut self, world: &World, division: &Division) {
        let at_sea = |p| world.is_sea(p);
        let next = division.next_province();
        if let Some(next) = next.filter(|&next| !at_sea(next) && !at_sea(division.location)) {
            self.0.insert((division.location, next, division.faction));
        }
    }
}
