//! 서버에 맡겨 두는 계획: 플레이어가 정한 것과, 걸어 둔 명령의 지금 상태(operations.md §8).
//!
//! 사단마다의 길과 자리, 야전군이 나눈 구간, 보급의 형편처럼 참모가 계산한 것은 넣지 않는다. 다시 접속하면 뷰에서 되만든다
//! ([`Staff::restart`](crate::Staff::restart)). 뷰에 있는 것도 넣지 않는다.

use alloc::vec::Vec;

use sim::{ArmyId, DecodeError, DivisionId, FactionId, ProvinceId};

use crate::army::{Army, Wait};
use crate::desk::Desk;
use crate::division::{Assignment, Division};
use crate::map::Map;
use crate::objectives::Mission;
use crate::production::Wishes;

/// 진영 하나가 맡겨 둘 계획. 안을 볼 수는 없고, 바이트로 쓰거나 견주거나 [`Staff::restart`](crate::Staff::restart)에 준다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plans {
    /// 마지막으로 본 틱. 돌아온 뷰가 이보다 앞이면 서버가 되살아나며 판이 되돌아간 것이다.
    pub(crate) tick: u64,
    /// 조직마다 걸어 둔 작전, 편성, 성향. 참모가 계산하는 칸(`redeploy`, `sectors`, 몇 가지 `wait`)은 비어 있다.
    pub(crate) armies: Vec<Army>,
    /// 지역 점령이 지금의 작전인 조직마다, 아직 우리 것이 아닌 칸. 점령할 칸은 땅을 얻고 잃어도 그대로라, 그사이에 달라진 것이
    /// 있는지를 이것으로 안다.
    pub(crate) left: Vec<(ArmyId, Vec<ProvinceId>)>,
    /// 직접 보낸 사단. 번호 순이다.
    pub(crate) marches: Vec<March>,
    /// 자동 생산과 보급에 정해 둔 것.
    pub(crate) wishes: Wishes,
}

/// 직접 받은 이동 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct March {
    pub division: DivisionId,
    /// 지금 가는 곳과, 그다음에 차례로 들를 곳. 적 칸에서 싸우고 있으면 첫째가 그 칸이다.
    pub goals: Vec<ProvinceId>,
}

impl Plans {
    pub(crate) fn of(desk: &Desk, wishes: Wishes) -> Self {
        let armies = desk.armies.iter().map(|army| {
            let mut army = army.clone();
            army.redeploy = false;
            if !army.field {
                army.name.clear(); // 군단의 이름은 뷰에 있다
            }
            army.sectors.clear();
            let told = |w: &Wait| matches!(w, Wait::Start | Wait::Paused | Wait::Failed);
            army.wait = army.wait.filter(told);
            army
        });
        let marches = desk.divisions.iter().filter_map(|d| {
            let goals = goals(d).filter(|_| d.assignment == Assignment::Manual)?;
            Some(March {
                division: d.id,
                goals,
            })
        });
        Self {
            tick: desk.tick.unwrap_or(0),
            armies: armies.collect(),
            left: left_to_take(desk),
            marches: marches.collect(),
            wishes,
        }
    }

    /// 이 사단을 직접 보낸 곳들.
    pub(crate) fn goals(&self, id: DivisionId) -> Option<&[ProvinceId]> {
        let at = self.marches.binary_search_by_key(&id, |m| m.division);
        Some(&self.marches[at.ok()?].goals)
    }

    /// 바이트로 쓴다.
    pub fn write(&self, map: &Map, faction: FactionId) -> Vec<u8> {
        crate::codec::write(map, faction, self)
    }

    /// 되읽는다. 다른 지도나 다른 진영의 것이거나, 형식이 다르거나, 망가졌으면 오류다.
    pub fn read(map: &Map, faction: FactionId, bytes: &[u8]) -> Result<Self, DecodeError> {
        crate::codec::read(map, faction, bytes)
    }
}

/// 사단이 지금 가는 곳과 그다음에 들를 곳.
fn goals(d: &Division) -> Option<Vec<ProvinceId>> {
    let fighting = d.entered_from.map(|_| d.location);
    let first = d.path.back().copied().or(fighting);
    let goals: Vec<_> = first
        .into_iter()
        .chain(d.waypoints.iter().copied())
        .collect();
    (!goals.is_empty()).then_some(goals)
}

/// 지역 점령이 지금의 작전인 조직마다, 아직 우리 것이 아닌 칸.
pub(crate) fn left_to_take(desk: &Desk) -> Vec<(ArmyId, Vec<ProvinceId>)> {
    let armies = desk.armies.iter().filter_map(|army| {
        let Some(Mission::Occupy(area)) = army.queue.first() else {
            return None;
        };
        let left = area.iter().copied().filter(|&p| !desk.ours(p));
        Some((army.id, left.collect()))
    });
    armies.collect()
}
