//! 승패(rules.md §10): 누가 판에서 졌는가, 판이 끝났는가, 누가 이겼는가.
//!
//! 저장하는 것은 진영마다의 [`Defeat`] 하나다. 판이 끝났는지와 이긴 쪽은 상태와 세계에서 늘
//! 다시 나온다([`State::outcome`]). 끝난 판은 더 나아가지 않으므로 답이 바뀌지도 않는다.

use alloc::vec;
use alloc::vec::Vec;

use crate::command::Death;
use crate::economy::{self, Reach};
use crate::id::FactionId;
use crate::state::State;
use crate::world::World;

/// 진영이 시간이 다 되기 전에 진 까닭.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Defeat {
    /// 항복했다.
    Surrendered,
    /// 통제하는 프로빈스가 하나도 없다.
    NoLand,
}

/// 끝난 판의 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    /// 이긴 진영. 무승부면 `None`이다.
    pub winner: Option<FactionId>,
    /// 진영마다 끝난 순간의 실제 집결량(틱당, 1,000분의 1 단위). 진영 번호 순이다.
    pub gathered: Vec<i64>,
}

impl State {
    /// 아직 지지 않은 진영들.
    fn standing(&self) -> impl Iterator<Item = FactionId> {
        let books = self.factions.iter().enumerate();
        books
            .filter(|(_, book)| book.defeat.is_none())
            .map(|(index, _)| FactionId::from_index(index))
    }

    /// 판이 끝났는가: 남은 진영이 하나 이하이거나, 제한 시간이 다 됐다.
    pub fn is_over(&self, world: &World) -> bool {
        self.standing().count() <= 1 || world.time_limit.is_some_and(|limit| self.tick >= limit)
    }

    /// 끝난 판의 결과. 아직 끝나지 않았으면 `None`이다.
    ///
    /// 하나만 남았으면 그 진영이 이긴다. 시간이 다 됐으면 남은 진영 가운데 실제 집결량이 가장 큰
    /// 쪽이 이기고, 그런 쪽이 여럿이면 무승부다. 한 틱에 모두 졌으면 이긴 쪽이 없다.
    pub fn outcome(&self, world: &World) -> Option<Outcome> {
        if !self.is_over(world) {
            return None;
        }
        let gathered = self.gatherings(world);
        let best = self.standing().map(|f| gathered[f.index()]).max();
        let mut leaders = self
            .standing()
            .filter(|f| Some(gathered[f.index()]) == best);
        let winner = leaders.next().filter(|_| leaders.next().is_none());
        Some(Outcome { winner, gathered })
    }

    /// 지금의 통제권, 시설의 레벨, 교전으로 다시 센 진영마다의 실제 집결량(1,000분의 1 단위).
    /// 시간이 다 되면 이것을 견준다. 상태는 바꾸지 않는다: 생산품이 생기지도 쌓이지도 않는다.
    ///
    /// 경제 단계(2.4)의 장부를 쓰지 않는 까닭은, 그 뒤의 전투와 점령과 완공이 거기 들어 있지
    /// 않기 때문이다.
    pub fn gatherings(&self, world: &World) -> Vec<i64> {
        let embattled = self.embattled();
        (0..world.factions.len())
            .map(FactionId::from_index)
            .map(|faction| {
                let reach = Reach::of(world, &self.provinces, &embattled, faction);
                economy::gathered(&world.rules.economy, &self.provinces, &reach, faction)
            })
            .collect()
    }

    /// 칸마다 적이 들어와 싸우고 있는가. 화면, 명령의 접수, 점수가 모두 이것을 본다. 점령이 끝난
    /// 뒤에 부르므로, 남의 칸에 사단이 있으면 지키는 사단도 있다. 후퇴하며 지나는 사단은 교전이
    /// 아니다.
    ///
    /// [`in_battle`](crate::ProvinceState::in_battle)과 다르다. 그것은 다음 틱의 싸움이 새 전투인지를
    /// 가르는 표시라서, 공격하던 둘이 남아 편이 바뀐 칸에서는 꺼져 있다.
    pub fn embattled(&self) -> Vec<bool> {
        let mut embattled = vec![false; self.provinces.len()];
        for d in self.divisions.iter().filter(|d| !d.retreating) {
            if self.controller(d.location) != Some(d.faction) {
                embattled[d.location.index()] = true;
            }
        }
        embattled
    }
}

/// 땅을 모두 잃은 진영을 판에서 뺀다. 틱의 마지막에, 점령이 모두 끝난 뒤에 한 번 본다.
pub(crate) fn drop_landless(state: &mut State, deaths: &mut Vec<Death>) {
    let mut holds_land = vec![false; state.factions.len()];
    for faction in state.provinces.iter().filter_map(|p| p.controller) {
        holds_land[faction.index()] = true;
    }
    let landless: Vec<FactionId> = state
        .standing()
        .filter(|f| !holds_land[f.index()])
        .collect();
    for faction in landless {
        drop_out(state, faction, Defeat::NoLand, deaths);
    }
}

/// 진영을 판에서 뺀다: 남은 사단이 사라지고, 명령과 벌여 둔 일이 없어지고, 경제가 멈춘다. 땅과
/// 거기 있는 시설과 재고는 그대로라, 다른 진영이 들어가 차지할 수 있다.
///
/// 사라지는 사단도 `deaths`에 적는다. 뷰가 보이던 사단을 지우는 데 쓴다. 싸우다 잃은 것이
/// 아니므로 잃은 사단의 수([`crate::FactionState::lost`])에는 세지 않는다.
pub(crate) fn drop_out(
    state: &mut State,
    faction: FactionId,
    defeat: Defeat,
    deaths: &mut Vec<Death>,
) {
    let gone = state.divisions.extract_if(.., |d| d.faction == faction);
    deaths.extend(gone.map(|d| Death {
        division: d.id,
        location: d.location,
    }));
    // 그 사단들만 싸우던 칸의 교전도 끝난다.
    let embattled = state.embattled();
    for (province, embattled) in state.provinces.iter_mut().zip(embattled) {
        province.in_battle &= embattled;
    }
    for d in &mut state.divisions {
        if !state.provinces[d.location.index()].in_battle {
            d.role = None;
        }
    }
    for army in state.armies.iter_mut().filter(|a| a.faction == faction) {
        army.clear();
    }
    let book = &mut state.factions[faction.index()];
    book.defeat = Some(defeat);
    book.works.clear();
    book.order.clear();
    book.clear_ledger();
}
