//! 승패(rules.md §10): 누가 판에서 졌고 그 땅이 어디로 가는가, 판이 끝났는가, 누가 이겼는가.
//!
//! 저장하는 것은 진영마다의 [`Defeat`] 하나다. 판이 끝났는지와 이긴 쪽은 상태와 세계에서 늘
//! 다시 나온다([`State::outcome`]). 끝난 판은 더 나아가지 않으므로 답이 바뀌지도 않는다.

use alloc::vec;
use alloc::vec::Vec;

use crate::command::Death;
use crate::economy;
use crate::id::{FactionId, ProvinceId};
use crate::state::{Division, State};
use crate::world::World;

/// 진영이 시간이 다 되기 전에 진 까닭.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DefeatCause {
    /// 항복 명령을 냈다.
    Surrendered,
    /// 땅에 선 사단과 생산 시설이 함께 하나도 없다. 바다 위의 사단은 세지 않는다.
    Destroyed,
    /// 생산 시설이 시나리오의 기준([`World::surrender_below`]) 아래로 줄어 항복했다.
    Overrun,
}

/// 진영이 진 까닭과, 그때 남은 땅이 간 곳.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Defeat {
    /// 진 까닭.
    pub cause: DefeatCause,
    /// 남은 땅을 넘겨받은 진영. 처음의 땅을 빼앗은 진영이 없어 주인 없는 땅이 됐거나 남은 땅이
    /// 없었으면 `None`이다.
    pub heir: Option<FactionId>,
    /// 넘어가거나 주인 없이 남은 칸의 수.
    pub left: u32,
}

/// 끝난 판의 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    /// 이긴 진영. 무승부면 `None`이다.
    pub winner: Option<FactionId>,
    /// 진영마다 끝난 순간에 가진 생산 시설의 생산량 합(틱당, 1,000분의 1 단위). 진영 번호 순이다.
    pub output: Vec<i64>,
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
    /// 하나만 남았으면 그 진영이 이긴다. 시간이 다 됐으면 남은 진영 가운데 가진 생산 시설의 생산량이
    /// 가장 큰 쪽이 이기고, 그런 쪽이 여럿이면 무승부다. 한 틱에 모두 졌으면 이긴 쪽이 없다.
    pub fn outcome(&self, world: &World) -> Option<Outcome> {
        if !self.is_over(world) {
            return None;
        }
        let output = self.output(world);
        let best = self.standing().map(|f| output[f.index()]).max();
        let mut leaders = self.standing().filter(|f| Some(output[f.index()]) == best);
        let winner = leaders.next().filter(|_| leaders.next().is_none());
        Some(Outcome { winner, output })
    }

    /// 진영마다 지금 가진 생산 시설의 생산량 합(틱당, 1,000분의 1 단위). 시간이 다 되면 이것을 견준다.
    ///
    /// 멈춘 시설도 센다. 끝나는 틱에 재고를 조금 내보내거나 상대의 공장 칸에 들어가 있는 것만으로 점수가
    /// 바뀌지 않게 하려는 것이다. 경제 단계(2.4)의 장부를 쓰지 않는 까닭은, 그 뒤의 점령이 거기 들어 있지
    /// 않기 때문이다.
    pub fn output(&self, world: &World) -> Vec<i64> {
        economy::output(world, self)
    }

    /// 칸마다 적이 들어와 싸우고 있는가. 화면과 명령의 접수가 이것을 본다. 점령이 끝난
    /// 뒤에 부르므로, 남의 칸에 사단이 있으면 지키는 사단도 있다. 후퇴하며 지나는 사단은 교전이
    /// 아니다. 주인 없는 칸, 곧 바다에서는 다른 나라의 부대가 함께 있을 때다.
    ///
    /// [`in_battle`](crate::ProvinceState::in_battle)과 다르다. 그것은 다음 틱의 싸움이 새 전투인지를
    /// 가르는 표시라서, 공격하던 둘이 남아 편이 바뀐 칸에서는 꺼져 있다.
    pub fn embattled(&self) -> Vec<bool> {
        let mut embattled = vec![false; self.provinces.len()];
        // 칸마다 거기 있어도 되는 나라: 주인이거나, 주인이 없으면 처음 본 부대의 나라다.
        let mut holders: Vec<_> = self.provinces.iter().map(|p| p.controller).collect();
        for d in self.divisions.iter().filter(|d| !d.retreating) {
            let holder = holders[d.location.index()].get_or_insert(d.faction);
            embattled[d.location.index()] |= *holder != d.faction;
        }
        embattled
    }

    /// 이 칸에 적이 들어와 싸우고 있는가. 칸 하나만 볼 때 쓰는 [`State::embattled`]다.
    pub fn is_embattled(&self, at: ProvinceId) -> bool {
        let here = |d: &&Division| d.location == at && !d.retreating;
        let mut here = self.divisions.iter().filter(here).map(|d| d.faction);
        let holder = self.controller(at).or_else(|| here.next());
        here.any(|faction| Some(faction) != holder)
    }
}

/// 더 싸울 수 없는 진영을 모두 판에서 빼고, 번호 순으로 돌려준다.
///
/// 모두를 같은 상태에서 보고 나서 뺀다. 그래서 한 틱에 여럿이 져도 보는 차례가 결과를 바꾸지 않는다.
pub(crate) fn drop_beaten(
    world: &World,
    state: &mut State,
    deaths: &mut Vec<Death>,
) -> Vec<FactionId> {
    let factions = world.factions.len();
    let mut armed = vec![false; factions];
    for d in &state.divisions {
        // 바다 위의 부대까지 세면, 돌아갈 땅이 없어 떠 있기만 한 사단을 찾아 바다를 뒤져야 판이 끝난다.
        armed[d.faction.index()] |= !world.is_sea(d.location);
    }
    // 진영마다 생산 시설의 레벨을 모두 더한 것: 시작할 때와 지금.
    let (mut first, mut now) = (vec![0; factions], vec![0; factions]);
    let initial = world.provinces.iter().zip(&world.initial_control);
    for ((province, held), current) in initial.zip(&state.provinces) {
        if let Some(faction) = held {
            first[faction.index()] += i64::from(province.factory);
        }
        if let Some(faction) = current.controller {
            now[faction.index()] += i64::from(current.factory);
        }
    }
    let beaten: Vec<(FactionId, DefeatCause)> = state
        .standing()
        .filter_map(|faction| {
            let f = faction.index();
            if !armed[f] && now[f] == 0 {
                return Some((faction, DefeatCause::Destroyed));
            }
            // 처음부터 생산 시설이 없던 진영에는 기준이 없다(0은 0보다 적지 않다).
            let limit = world.surrender_below?;
            (now[f] * 1000 < first[f] * limit).then_some((faction, DefeatCause::Overrun))
        })
        .collect();
    for &(faction, cause) in &beaten {
        drop_out(state, faction, cause, deaths);
    }
    beaten.into_iter().map(|(faction, _)| faction).collect()
}

/// 진영을 판에서 뺀다: 남은 사단과 벌여 둔 일이 사라지고, 경제가 멈춘다. 땅은 틱의 마지막에
/// [`hand_over`]가 넘긴다.
///
/// 사라지는 사단도 `deaths`에 적는다. 뷰가 보이던 사단을 지우는 데 쓴다. 싸우다 잃은 것이
/// 아니므로 잃은 사단의 수([`crate::FactionState::lost`])에는 세지 않는다.
pub(crate) fn drop_out(
    state: &mut State,
    faction: FactionId,
    cause: DefeatCause,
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
    let book = &mut state.factions[faction.index()];
    book.defeat = Some(Defeat {
        cause,
        heir: None,
        left: 0,
    });
    book.works.clear();
    book.clear_ledger();
    state.sends[faction.index()].list.clear();
}

/// 이 틱에 진 진영들의 남은 땅을, 시설과 재고가 있는 그대로 넘긴다.
///
/// 받을 진영을 모두 정하고 나서 넘긴다. 함께 진 진영끼리 어느 쪽을 먼저 보아도 결과가 같다.
pub(crate) fn hand_over(world: &World, state: &mut State, fallen: &[FactionId]) {
    for (faction, heir) in heirs(world, state, fallen) {
        let mut left = 0;
        for province in &mut state.provinces {
            if province.controller == Some(faction) {
                province.controller = heir;
                left += 1;
            }
        }
        if let Some(defeat) = &mut state.factions[faction.index()].defeat {
            defeat.left = left;
            defeat.heir = heir.filter(|_| left > 0);
        }
    }
}

/// 진 진영마다 남은 땅을 받을 진영. 남은 진영 가운데 다음 차례로 가린다.
///
/// 1. 진 진영이 처음 가졌던 생산 시설을, 처음의 레벨로 쳐서 지금 가장 많이 쥔 쪽.
/// 2. 같으면 진 진영이 처음 가졌던 칸을 지금 더 많이 쥔 쪽.
/// 3. 그래도 같으면 그 진영들을 번호 순으로 세워 틱마다 돌아가며 고른다. 늘 앞의 것을 고르면 번호가
///    작은 진영이 유리해진다.
///
/// 처음의 땅을 한 칸이라도 쥔 진영이 없으면 `None`이고, 땅은 주인 없이 남는다.
///
/// 통제권, 처음의 시설, 틱만 본다. 모두에게 보이는 것이라, 누가 받는지에서 새는 정보가 없다.
fn heirs(
    world: &World,
    state: &State,
    fallen: &[FactionId],
) -> Vec<(FactionId, Option<FactionId>)> {
    let heir = |faction: FactionId| {
        // 진영마다 (처음 시설의 레벨의 합, 칸의 수).
        let mut held = vec![(0_i64, 0_u32); world.factions.len()];
        let initial = world.provinces.iter().zip(&world.initial_control);
        for ((province, owner), current) in initial.zip(&state.provinces) {
            if let Some(holder) = current.controller.filter(|_| *owner == Some(faction)) {
                let (levels, cells) = &mut held[holder.index()];
                *levels += i64::from(province.factory);
                *cells += 1;
            }
        }
        let most = state.standing().map(|f| held[f.index()]).max();
        let most = most.filter(|&(_, cells)| cells > 0)?;
        let tied: Vec<FactionId> = state
            .standing()
            .filter(|f| held[f.index()] == most)
            .collect();
        let count = u64::try_from(tied.len()).expect("진영은 200개까지");
        let turn = usize::try_from(state.tick % count).expect("나머지는 진영의 수보다 작다");
        Some(tied[turn])
    };
    fallen.iter().map(|&f| (f, heir(f))).collect()
}
