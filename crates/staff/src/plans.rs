//! 서버에 맡겨 두는 계획: 플레이어가 정한 것과, 걸어 둔 명령의 지금 상태(operations.md §8).
//!
//! 사단마다의 길과 자리, 야전군이 나눈 구간, 보급의 형편처럼 참모가 계산한 것은 넣지 않는다. 다시 접속하면 뷰에서 되만든다
//! ([`Staff::restart`](crate::Staff::restart)). 뷰에 있는 것도 넣지 않는다.

use alloc::vec::Vec;

use sim::{ArmyId, DecodeError, DivisionId, FactionId, Hash, ProvinceId};

use crate::army::{Army, Wait};
use crate::desk::Desk;
use crate::division::{Assignment, Division};
use crate::fleets::Fleets;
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
    /// 함대.
    pub(crate) fleets: Fleets,
    /// 지역 점령이 지금의 작전인 조직마다, 아직 우리 것이 아닌 칸. 점령할 칸은 땅을 얻고 잃어도 그대로라, 그사이에 달라진 것이
    /// 있는지를 이것으로 안다.
    pub(crate) left: Vec<(ArmyId, Vec<ProvinceId>)>,
    /// 소탕을 맡겼으면, 칸마다의 주인을 한데 줄인 값([`owners`]). 소탕은 어느 땅이 상대의 본토인지에 달렸고, 참모는 그것을 땅의
    /// 주인이 바뀔 때만 다시 가린다. 그사이에 공장만 늘거나 줄었으면 대상이 그대로여야 하므로, 주인이 바뀌었는지를 이것으로 안다.
    pub(crate) owners: Option<Hash>,
    /// 멈춰 둔 야전군 가운데 구간이 나뉘어 있는 것. 멈춘 동안에는 다시 나누지 않으므로, 군단이 따로 움직이다 나중에 합류한
    /// 야전군에는 구간이 없다. 구간 자체는 맡기지 않는다.
    pub(crate) divided: Vec<ArmyId>,
    /// 직접 보낸 사단. 번호 순이다.
    pub(crate) marches: Vec<March>,
    /// 이동이나 정지를 내고 적용된 것을 아직 보지 못한 사단. 번호 순이다.
    pub(crate) waiting: Vec<Waiting>,
    /// 마지막으로 본 우리 사단 가운데 가장 큰 번호. 바다에 모이는 조직이 있을 때만 적는다. 돌아왔을 때 그보다 큰 것은 끊긴 사이에
    /// 나온 사단이라 그 집결이 부르지 않는다.
    pub(crate) newest: Option<DivisionId>,
    /// 갈 곳은 달라졌는데 가까운 걸음이 같아 아직 이동을 내지 않은 사단. 번호 순이다.
    pub(crate) deferred: Vec<Deferred>,
    /// 자동 생산과 보급에 정해 둔 것.
    pub(crate) wishes: Wishes,
}

/// 맡겨 둔 것과 지금의 계획이 얼마나 다른가([`Plans::since`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// 다시 맡길 것이 없다.
    Nothing,
    /// 전황을 따라 저절로 달라진 것뿐이다: 작전이 맡은 땅, 적용된 명령. 잃어도 돌아온 뷰로 고쳐지므로 늦게 맡겨도 된다.
    Ground,
    /// 정한 것이나, 작전이 끝나고 멈춘 것이나, 끝난 직접 이동이 달라졌다.
    Decisions,
}

/// 직접 받은 이동 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct March {
    pub division: DivisionId,
    /// 지금 가는 곳과, 그다음에 차례로 들를 곳. 적 칸에서 싸우고 있으면 첫째가 그 칸이다.
    pub goals: Vec<ProvinceId>,
    /// 플레이어가 보낸 것이 아니라, 거둬진 명령의 배를 타고 내릴 데까지만 가는 중인가([`Division::landing`]).
    pub landing: bool,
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
                landing: d.landing,
            })
        });
        let paused = |a: &&Army| a.field && a.wait == Some(Wait::Paused);
        let divided = desk.armies.iter().filter(paused);
        let divided = divided.filter(|a| !a.sectors.is_empty());
        Self {
            tick: desk.tick.unwrap_or(0),
            armies: armies.collect(),
            fleets: desk.fleets.to_keep(),
            left: left_to_take(desk),
            owners: owners(desk),
            divided: divided.map(|a| a.id).collect(),
            marches: marches.collect(),
            waiting: Vec::new(),
            newest: newest(desk),
            deferred: Vec::new(),
            wishes,
        }
    }

    /// 이 사단을 직접 보낸 곳들.
    pub(crate) fn goals(&self, id: DivisionId) -> Option<&[ProvinceId]> {
        let at = self.marches.binary_search_by_key(&id, |m| m.division);
        Some(&self.marches[at.ok()?].goals)
    }

    /// 이 사단은 처음 닿는 땅에서 멈추기로 했는가.
    pub(crate) fn lands(&self, id: DivisionId) -> bool {
        let at = self.marches.binary_search_by_key(&id, |m| m.division);
        at.is_ok_and(|at| self.marches[at].landing)
    }

    /// 이 사단에게 마지막으로 낸 명령을 잃었는가. `end`는 돌아와 보니 가고 있는 곳이다. 기다리는 명령까지 얹은 것이다.
    pub(crate) fn unheard(&self, id: DivisionId, end: ProvinceId) -> bool {
        let at = self.waiting.binary_search_by_key(&id, |w| w.division);
        at.is_ok_and(|at| {
            let Waiting { seen, before, .. } = self.waiting[at];
            [seen, before].contains(&Some(end))
        })
    }

    /// 이 사단에게 내지 않은 이동. `end`는 돌아와 보니 가고 있는 곳이다. 거기가 적어 둔 옛 끝이 아니면, 그 뒤에 냈거나 다른 일이
    /// 생긴 것이므로 없는 것과 같다.
    pub(crate) fn deferred(&self, id: DivisionId, end: ProvinceId) -> Option<&Deferred> {
        let at = self.deferred.binary_search_by_key(&id, |d| d.division);
        Some(&self.deferred[at.ok()?]).filter(|d| d.held == end)
    }

    /// 맡겨 둔 `kept` 뒤로 무엇이 달라졌는가. 틱만 다르면 달라진 것이 없다. 명령을 새로 낸 것도 그렇다: 정한 것이
    /// 달라져 냈으면 그것 때문에 맡긴다. 기다리던 명령이 적용됐으면 지운다. 묵은 것을 두면 사단이 나중에 옛 곳으로 갔을 때 닿지
    /// 않은 것으로 보인다.
    pub fn since(&self, kept: &Self) -> Change {
        let same = |a: &Self, b: &Self| {
            let Self {
                tick: _,
                armies,
                fleets,
                left,
                owners,
                divided,
                marches,
                waiting: _,
                newest,
                deferred,
                wishes,
            } = a;
            (armies, fleets, left, owners) == (&b.armies, &b.fleets, &b.left, &b.owners)
                && (divided, marches, newest, deferred, wishes)
                    == (&b.divided, &b.marches, &b.newest, &b.deferred, &b.wishes)
        };
        let applied = kept.waiting.iter().any(|w| !self.waiting.contains(w));
        if same(self, kept) && !applied {
            Change::Nothing
        } else if same(&self.decisions(), &kept.decisions()) && !self.ended_a_march(kept) {
            Change::Ground
        } else {
            Change::Decisions
        }
    }

    /// `kept`에 적힌 직접 이동 가운데 끝난 것이 있는가. 곧 군단이 그 사단을 다시 부르는데, 계획은 명령보다 먼저 가므로 바로 맡기면
    /// 부른 것만 닿는 일이 없다. 그러지 않으면 돌아왔을 때, 다 갔다가 불려 간 사단이 가다가 끊긴 것으로 보인다.
    fn ended_a_march(&self, kept: &Self) -> bool {
        let mut marches = kept.marches.iter();
        marches.any(|march| self.goals(march.division).is_none())
    }

    /// 저절로 달라지는 것을 비운 것.
    fn decisions(&self) -> Self {
        let mut plans = self.clone();
        for mission in plans.armies.iter_mut().flat_map(|army| &mut army.queue) {
            mission.forget_ground();
        }
        for army in &mut plans.armies {
            army.lies_at = None; // 모인 것은 `gathered`가 말하고, 떠나면 저절로 지워진다
            army.uncalled = army.uncalled.take().filter(|_| army.destination.is_some());
        }
        for uncalled in plans.armies.iter_mut().filter_map(|a| a.uncalled.as_mut()) {
            uncalled.clear(); // 새로 나온 사단은 번호로 다시 알고, 플레이어가 보내거나 부른 것은 부르는 쪽이 안다
        }
        plans.newest = None;
        for chase in &mut plans.fleets.chases {
            chase.at = ProvinceId(0); // 쫓기는 배가 옮긴 것이다
        }
        for fleet in &mut plans.fleets.list {
            fleet.forget_sighted();
        }
        plans.left.clear();
        plans.owners = None;
        plans.divided.clear();
        plans.deferred.clear();
        plans.marches.clear(); // 플레이어가 이동을 새로 정한 것은 부르는 쪽이 안다
        for work in &mut plans.wishes.cancelled {
            work.progress = 0;
        }
        plans.wishes.shut.clear();
        plans.wishes.barred.clear();
        plans.wishes.failed = None;
        plans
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

/// 이동이나 정지를 낸 사단이 그 명령 전에 가던 곳. 계획은 명령보다 먼저 닿고, 서버를 껐다 켜면 기다리던 명령이 사라진다. 돌아왔을
/// 때도 여기로 가고 있으면 명령이 닿지 않은 것이다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Waiting {
    pub(crate) division: DivisionId,
    /// 마지막 뷰에서 본 길의 끝. 서 있었으면 그 칸이다. 새 명령도 그리로 가면 닿았는지 가릴 수 없고, 잃었어도 가던 대로 가므로
    /// 적지 않는다.
    pub(crate) seen: Option<ProvinceId>,
    /// 앞서 낸 것이 아직 서버에서 기다리고 있으면 그 길의 끝. 그것만 닿았을 수 있다. 새 명령도 그리로 가면 적지 않는다.
    pub(crate) before: Option<ProvinceId>,
}

/// 내지 않은 이동 하나. 서버에는 옛 끝(`held`)으로 가는 길이 있고, 참모가 바라는 길은 `from`까지 그것과 같다가 갈라져 `to`에서 끝난다.
///
/// 돌아온 참모는 사단이 맡은 자리를 서버에 남은 길의 끝에서 읽는다. 이것이 없으면 옛 자리를 맡은 줄 안다. 길을 통째로 적지 않는 것은
/// 후반에 이런 사단이 수백이기 때문이다. 갈라진 뒤는 다시 찾는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Deferred {
    pub(crate) division: DivisionId,
    /// 두 길이 같은 마지막 칸.
    pub(crate) from: ProvinceId,
    /// 참모가 바라는 끝.
    pub(crate) to: ProvinceId,
    /// 서버에 있을 길의 끝.
    pub(crate) held: ProvinceId,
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

/// 바다에 모이거나 모여서 기다리는 조직이 있으면, 가장 나중에 나온 우리 사단.
pub(crate) fn newest(desk: &Desk) -> Option<DivisionId> {
    desk.armies.iter().find(|army| army.uncalled.is_some())?;
    desk.divisions.last().map(|d| d.id) // 번호 순이다
}

/// 예약까지 어디든 소탕이 있으면, 칸마다의 주인을 한데 줄인 값. 주인이 하나라도 바뀌면 달라진다.
pub(crate) fn owners(desk: &Desk) -> Option<Hash> {
    let mut missions = desk.armies.iter().flat_map(|army| &army.queue);
    missions.find(|mission| matches!(mission, Mission::Sweep { .. }))?;
    let owners = desk.control.iter().map(|c| c.map_or(0, FactionId::get));
    Some(Hash::of(&owners.collect::<Vec<u8>>()))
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
