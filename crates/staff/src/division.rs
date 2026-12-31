//! 참모가 아는 우리 사단 하나: 뷰에 보이는 것과, 참모가 정해 준 일.

use alloc::collections::VecDeque;
use alloc::vec::Vec;

use sim::{ArmyId, DivisionId, ProvinceId, UnitTypeId};
use view::{DivisionView, OwnDetails};

use crate::map::Map;

/// 사단이 지금 하는 일. 전술적 후퇴는 이 값보다 앞선다.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Assignment {
    /// 맡은 일이 없다.
    #[default]
    Idle,
    /// 플레이어의 직접 명령.
    Manual,
    /// 전선 배치.
    Hold,
    /// 조직의 집결.
    Rally,
    /// 플레이어가 지정한 적지 점령.
    Occupy,
    /// 집결 중 공격이 중단되어 군단의 출발 문턱까지 회복하기를 기다린다. 물러나는 동안에도 남는다.
    Recovering,
    /// 적 칸에서 싸우다가 맡은 작전이 없어져 스스로 걸어 나온다(operations.md §4).
    Withdraw,
}

/// 우리 사단 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Division {
    /// 번호.
    pub id: DivisionId,
    /// 유닛 타입.
    pub unit_type: UnitTypeId,
    /// 있는 칸.
    pub location: ProvinceId,
    /// 병력. 잃은 사단은 정리하기 전까지 0이다.
    pub strength: i32,
    /// 조직력.
    pub org: i32,
    /// 후퇴 중인가. 후퇴하는 사단은 명령을 받지 않는다.
    pub retreating: bool,
    /// 다음 칸까지 쌓은 진행도.
    pub progress: i64,
    /// 적 칸에 들어가 싸우고 있으면 떠나온 칸.
    pub entered_from: Option<ProvinceId>,
    /// 속한 군단. 방금 만들게 한 군단이면 다음 뷰까지 쓰지 않는 번호다.
    pub corps: Option<ArmyId>,
    /// 참모가 걷게 하려는 길. 서버에 보낸 길은 이보다 짧을 수 있다([`crate::Staff::commands`]).
    pub path: VecDeque<ProvinceId>,
    /// 그다음에 차례로 갈 곳. 직접 받은 명령에만 쌓인다.
    pub waypoints: Vec<ProvinceId>,
    /// 맡은 자리: 지킬 곳이거나 향할 곳.
    pub post: Option<ProvinceId>,
    /// 자리와 길의 까닭.
    pub assignment: Assignment,
    /// 직접 받은 명령이 아니라, 거둬진 명령의 배를 타고 내릴 데까지만 가는 중인가([`Division::finish_crossing`]).
    /// 처음 닿는 땅에서 멈추고, 그 전에 군단이 새로 집결하면 바다에서 바로 따른다.
    pub(crate) landing: bool,
    /// 조직을 따라 모이러 갈 때, 조직이 가던 곳과 그다음에 들를 곳들. 바다의 한 칸을 거쳐 해안으로 가던 사단은 그 해안을 여기서 안다.
    ///
    /// 자리를 정할 때마다 적는다([`Desk::note_ways`]). 조직에 묻지 않고 사단이 지니는 것은, 거두는 명령이 조직의 것을 먼저 지우기
    /// 때문이다: 한 틱에 여러 명령이 이어지면 어느 차례로 와도 같은 해안에 내려야 한다.
    ///
    /// [`Desk::note_ways`]: crate::desk::Desk::note_ways
    pub(crate) onward: Vec<ProvinceId>,
}

impl Division {
    /// 처음 보는 사단. 이미 걷거나 싸우고 있으면 그 일을 직접 받은 명령처럼 마친다.
    pub(crate) fn seen(view: &DivisionView, own: &OwnDetails) -> Self {
        let busy = !view.retreating && (!own.path.is_empty() || own.entered_from.is_some());
        Self {
            id: view.id,
            unit_type: view.unit_type,
            location: view.province,
            strength: view.strength,
            org: view.org,
            retreating: view.retreating,
            progress: own.progress,
            entered_from: own.entered_from,
            corps: own.army,
            path: own.path.iter().copied().collect(),
            waypoints: Vec::new(),
            post: None,
            assignment: if busy {
                Assignment::Manual
            } else {
                Assignment::Idle
            },
            landing: false,
            onward: Vec::new(),
        }
    }

    pub(crate) fn is_alive(&self) -> bool {
        self.strength > 0
    }

    /// 길의 다음 칸. 멈춰 있으면 `None`이다.
    pub fn next_province(&self) -> Option<ProvinceId> {
        self.path.front().copied()
    }

    /// 군단의 배치를 받을 수 있는가. 후퇴와 직접 명령이 먼저다.
    pub(crate) fn available(&self) -> bool {
        !self.retreating && self.assignment != Assignment::Manual
    }

    /// 조직에서 받은 자리와 무관한 일을 하는가(직접 명령, 물러나기) 또는 하는 일이 없는가.
    pub(crate) fn off_duty(&self) -> bool {
        matches!(
            self.assignment,
            Assignment::Manual | Assignment::Idle | Assignment::Withdraw
        )
    }

    /// 새 길을 준다. 첫 구간이 지금과 같으면 진행도를 그대로 두고, 다르면(멈춤 포함) 0으로
    /// 되돌린다. 서버가 이동 명령을 받을 때와 같은 규칙이다(rules.md §1).
    pub(crate) fn walk(&mut self, path: VecDeque<ProvinceId>) {
        if path.is_empty() || self.next_province() != path.front().copied() {
            self.progress = 0;
        }
        self.path = path;
    }

    /// 명령이 거둬져, 내린 데서 멈추러 가는 중인가. 갈 길 없이 그 칸에서 싸우고 있으면 아니다.
    pub fn landing(&self) -> bool {
        self.landing && !(self.path.is_empty() && self.entered_from.is_some())
    }

    /// 배를 타고 가던 길을 직접 받은 명령처럼 내릴 때까지 간다. 내리면 군단의 배치를 받는다. 바다를 거쳐 가라고 쌓아 둔
    /// 목적지는 처음 내리는 곳까지 남긴다. 내릴 곳 없이 바다까지만 가던 길이면 그 자리에 선다.
    pub(crate) fn finish_crossing(&mut self, map: &Map) {
        let ashore = |&p: &ProvinceId| !map.is_sea(p);
        let beyond = self.beyond().to_vec();
        self.waypoints.extend(beyond);
        if !self.path.iter().chain(&self.waypoints).any(ashore) {
            self.waypoints.clear();
            self.stop();
            return;
        }
        self.post = None;
        self.assignment = Assignment::Manual;
        self.landing = true;
        if let Some(landing) = self.path.iter().position(ashore) {
            self.path.truncate(landing + 1);
            self.waypoints.clear();
        } else if let Some(landing) = self.waypoints.iter().position(ashore) {
            self.waypoints.truncate(landing + 1);
        }
    }

    /// 바다에서 바로 군단의 집결을 따른다. 길은 이번 배치가 새로 준다. 그 전에 그 집결마저 거둬지면 가던 해안에 내려야 하므로, 가던
    /// 길과 그다음에 갈 곳은 남겨 둔다.
    pub(crate) fn join_gathering(&mut self) {
        if !self.waypoints.is_empty() {
            self.onward = core::mem::take(&mut self.waypoints);
        }
        self.landing = false;
        self.post = None;
        self.assignment = Assignment::Rally;
    }

    /// 조직이 가려던 곳들([`Division::onward`]) 가운데 이 사단의 길이 끝난 다음에 갈 곳들. 첫째가 지금 가는 곳이면 뺀다.
    pub(crate) fn beyond(&self) -> &[ProvinceId] {
        let end = self.path.back().unwrap_or(&self.location);
        let onward = self.onward.as_slice();
        onward.strip_prefix(&[*end]).unwrap_or(onward)
    }

    /// 다시 접속해 보니 내릴 데까지만 가던 사단이다. 서버에 더 먼 길이 남아 있어도(거둔 명령이 닿지 않았다) 처음 닿는 땅까지만 간다.
    /// 그사이 내렸으면 거기서 멈춘다.
    pub(crate) fn land_first(&mut self, map: &Map) {
        self.landing = true;
        let sea = |&p: &ProvinceId| map.is_sea(p);
        let boards = match sea(&self.location) {
            true => Some(0),
            false => self.path.iter().position(sea),
        };
        let Some(boards) = boards else {
            self.waypoints.clear();
            if !self.path.is_empty() {
                self.stop();
            }
            return;
        };
        let lands = self.path.iter().skip(boards).position(|p| !sea(p));
        if let Some(lands) = lands {
            self.path.truncate(boards + lands + 1);
            self.waypoints.clear();
        }
    }

    /// 조직에서 받은 자리를 지운다. 길은 그대로라 후퇴 중인 사단에도 쓴다.
    pub(crate) fn forget(&mut self) {
        self.landing = false;
        self.post = None;
        self.assignment = Assignment::Idle;
    }

    /// 자리와 길을 함께 거둔다.
    ///
    /// 적 칸에 들어가 있는 사단은 서 있을 수 없으므로 스스로 물러난다. 이미 걸어 나오고 있으면
    /// (적 칸에서는 아군 칸으로만 나설 수 있다) 그 걸음을 잇고, 아니면 명령을 내기 전에 길을
    /// 정한다(`Desk::withdraw`).
    pub(crate) fn stop(&mut self) {
        self.forget();
        self.onward.clear();
        if self.entered_from.is_none() {
            self.walk(VecDeque::new());
            return;
        }
        self.assignment = Assignment::Withdraw;
        self.path.truncate(usize::from(self.progress > 0));
    }
}
