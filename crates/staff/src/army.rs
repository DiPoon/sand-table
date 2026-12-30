//! 군단과 야전군의 계획: 작전 목록, 편성, 성향(operations.md §1, §5).
//!
//! 군단은 서버에도 있고(사단의 소속과 군단장), 야전군은 참모만 아는 묶음이다.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use sim::{ArmyId, CorpsRef, DivisionId, ProvinceId, Stance};

use crate::division::Division;
use crate::objectives::Mission;

/// 실행을 기다리거나 일부만 진행하는 까닭. 중지와 실패는 플레이어가 해제한다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wait {
    /// 작전 실행 전.
    Start,
    /// 플레이어가 중지했다.
    Paused,
    /// 추적하던 포위가 해제됐다. 예약은 남긴다.
    Failed,
    /// 접근 경로가 없다.
    NoPath,
    /// 가용 사단이 없다.
    NoDivisions,
    /// 일부만 진행한다. 일부 목표만 접근 가능하거나, 집결하는 사단의 일부가 회복 중이다.
    Partial,
    /// 출발할 사단이 준비되기를 기다린다.
    Recovering,
    /// 담당 아군 영토 안에 소탕할 적이 없다.
    NoTargets,
    /// 갈 길 없이 바다에 섰거나 다른 땅덩이에 있어 따라가지 못하는 사단이 있다. 작전은 배를 타지 않고, 바다에서는 조직력이 돌아오지
    /// 않는다. 플레이어가 데려올 때까지 기다린다. 나머지 사단은 하던 일을 한다.
    Apart,
}

/// 작전이 저절로 끝난 까닭. 화면이 알린다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ending {
    /// 맡은 국경이 남지 않아 전선이 끝났다. 다른 땅의 국경으로 옮겨 가지 않는다.
    Front,
    /// 섬멸하던 땅이 남지 않아 섬멸이 끝났다. 우리가 다 차지했거나 다른 나라가 가져갔다. 그 나라의 다른
    /// 땅으로 옮겨 가지 않는다.
    Destroy,
}

/// 집결이 끝나면 멈춰 둔 작전을 어떻게 하는가(operations.md §5.6).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum AfterRally {
    /// 실행 중이던 작전이다. 뜻대로 다 모이면 그대로 잇는다.
    Resume,
    /// 아직 실행한 적이 없는 작전이다. 작전 실행을 기다린다.
    #[default]
    Start,
    /// 플레이어가 중지했거나 실패한 작전이다. 중지된 채로 둔다.
    Stopped,
}

/// 군단이나 야전군 하나의 계획. 둘은 같은 작전 목록을 가지며 사단은 항상 군단에만 속한다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Army {
    /// 번호. 군단은 서버의 번호 그대로이고, 야전군은 참모가 붙인다([`Army::field_id`]).
    pub id: ArmyId,
    /// 표시용 이름.
    pub name: String,
    /// 야전군인가.
    pub field: bool,
    /// 해체됐다. 야전군이면 다음에 만드는 야전군이 이 자리를 쓴다. 군단이면 서버에 해체하라고 한 것이고, 뷰에서 없어지면
    /// 목록에서 뺀다. 서버가 거부할 수 있으므로 그때까지 걸어 둔 것을 지우지 않는다(`Desk::leaving`).
    pub dissolved: bool,
    /// 군단을 만든 틱. 서버는 해체한 군단의 번호를 다시 쓰므로, 같은 군단인지는 이것으로 안다. 야전군이거나 아직 뷰에서 보지
    /// 못했으면 없다.
    pub(crate) founded: Option<u64>,
    /// 군단의 상위 야전군.
    pub parent: Option<ArmyId>,
    /// 마지막 뷰에서 앉아 있던 군단장의 성향. 군단장이 없으면 균형이다. 야전군은 쓰지 않는다.
    pub stance: Stance,
    /// 배치를 다시 계산해야 하는가.
    pub(crate) redeploy: bool,
    /// 이 조직에 마지막으로 붙인 명령 번호. 취소·해체 후에도 재사용하지 않는다.
    pub last_order_id: u64,
    /// 대기열과 같은 순서의 명령 번호. 최초 등록부터 제거될 때까지 유지한다.
    pub order_ids: Vec<u64>,
    /// 맨 앞부터 순서대로 실제 전황을 추적한 작전.
    pub queue: Vec<Mission>,
    /// 실행 중인가. 집결은 별도다.
    pub running: bool,
    /// 실제 대기 사유.
    pub wait: Option<Wait>,
    /// 우클릭 집결지. 있는 동안 작전은 멈춰 있고(`running`이 거짓) 목록은 그대로 남는다.
    pub destination: Option<ProvinceId>,
    /// 집결이 끝난 뒤에 작전을 어떻게 하는가. 집결하는 동안에만 뜻이 있다.
    pub after_rally: AfterRally,
    /// 집결지에 다 모인 다음에 차례로 갈 곳.
    pub waypoints: Vec<ProvinceId>,
    /// 바다의 집결이 부르지 않는 사단. 집결하는 중에 직접 명령으로 떠났거나, 집결을 시작한 뒤에 새로 나왔다. 번호 순이다.
    ///
    /// 집결지가 바다 칸이 될 때 빈 목록으로 생기고, 그 집결이 끝날 때까지 간다(그다음에 들를 곳이 해안이어도 그렇다). 땅의 집결에는 없다:
    /// 거기서는 떠났던 사단도 새로 나온 사단도 모이러 온다.
    pub(crate) uncalled: Option<Vec<DivisionId>>,
    /// 다 모여 다음 명령을 기다리는 바다 칸. 집결은 끝났지만, 그 바다에 선 사단이 남아 있고 다른 일이 없는 동안은 `uncalled`를 이어
    /// 적는다. 화면이 따로 기다리는 사단을 알리는 데에만 쓴다: 사단이 무엇을 따르는지는 바꾸지 않는다.
    pub lies_at: Option<ProvinceId>,
    /// 야전군 전선의 수동 분담 요청. 아군 칸과 군단 번호 쌍.
    pub pins: Vec<(ProvinceId, ArmyId)>,
    /// 야전군이 현재 분배한 칸과 군단 번호 쌍. 칸의 번호 순이다.
    pub sectors: Vec<(ProvinceId, ArmyId)>,
    /// 마지막으로 나눈 구간을, 나눌 때 칸을 세운 줄의 차례로 적은 것. 다음에 나눌 때 군단이 맡던 차례를 잇는다([`crate::lineup`]).
    /// `sectors`와 달리 그 뒤에 잃은 칸도 남아 있다: 군단이 맡던 칸을 모두 잃어도 어디에 있었는지를 안다.
    pub(crate) line: Vec<(ProvinceId, ArmyId)>,
    /// 담당 아군 땅이 사라져 소탕 임무가 취소됐다.
    pub sweep_lost: bool,
    /// 집결지에 다 모였다. 하던 작전이 있었으면 이미 그것을 잇고 있다(`running`). 다음 명령을 받으면 지운다.
    pub gathered: bool,
    /// 마지막으로 저절로 끝난 작전의 번호와 까닭. 플레이어가 이 조직에 작전을 주거나 집결시키면 지운다.
    pub ended: Option<(u64, Ending)>,
}

impl Army {
    /// 모이러 가는 곳과 그다음에 들를 곳들.
    pub(crate) fn bound_for(&self) -> Vec<ProvinceId> {
        let bound = self.destination.iter().chain(&self.waypoints);
        bound.copied().collect()
    }

    /// 한 진영이 둘 수 있는 군단의 수. 야전군의 수도 같다. 화면의 숫자키 1~9와 맞춘 값이다.
    pub const MAX_CORPS: usize = 9;

    /// 서버가 아직 번호를 붙이지 않은 새 군단. 다음 뷰에서 진짜 번호로 바뀐다.
    pub(crate) const FOUNDING: ArmyId = ArmyId(u32::MAX);

    /// 야전군 번호의 시작. 서버가 군단에 붙이는 번호와 겹치지 않는다.
    const FIRST_FIELD: usize = 1 << 30;

    /// `nth`번째(0부터) 야전군의 번호.
    pub fn field_id(nth: usize) -> ArmyId {
        ArmyId::from_index(Self::FIRST_FIELD + nth)
    }

    /// 이 번호가 야전군의 것이면 몇 번째(0부터)인가. 군단의 번호면 `None`이다.
    pub(crate) fn nth_field(id: ArmyId) -> Option<usize> {
        id.index()?.checked_sub(Self::FIRST_FIELD)
    }

    /// 명령이 이 군단을 가리키는 법. 뷰에서 본 군단이면 만든 틱을 안다.
    pub fn named(&self) -> CorpsRef {
        self.id.since(self.founded.unwrap_or(0))
    }

    pub(crate) fn corps(id: ArmyId, name: String) -> Self {
        Self::new(id, name, false)
    }

    pub(crate) fn field_army(nth: usize) -> Self {
        let name = format!("제{}야전군", nth + 1);
        Self::new(Self::field_id(nth), name, true)
    }

    fn new(id: ArmyId, name: String, field: bool) -> Self {
        Self {
            id,
            name,
            field,
            dissolved: false,
            founded: None,
            parent: None,
            stance: Stance::default(),
            redeploy: false,
            last_order_id: 0,
            order_ids: Vec::new(),
            queue: Vec::new(),
            running: false,
            wait: None,
            destination: None,
            after_rally: AfterRally::default(),
            waypoints: Vec::new(),
            uncalled: None,
            lies_at: None,
            pins: Vec::new(),
            sectors: Vec::new(),
            line: Vec::new(),
            sweep_lost: false,
            gathered: false,
            ended: None,
        }
    }

    /// 자동 복귀나 자동 실행을 막는 플레이어 중지 또는 임무 실패.
    pub fn blocked(&self) -> bool {
        matches!(self.wait, Some(Wait::Failed | Wait::Paused))
    }

    /// 상위에서 차출할 수 없는가.
    pub fn independent(&self) -> bool {
        !self.queue.is_empty() || self.destination.is_some() || self.blocked()
    }

    /// 집결하는 중이고, 다 모이면 하던 작전이나 야전군의 작전으로 돌아가는가.
    pub fn resumes(&self) -> bool {
        let follows = self.queue.is_empty() && self.parent.is_some();
        self.destination.is_some()
            && match self.after_rally {
                AfterRally::Resume => true,
                AfterRally::Start => follows,
                AfterRally::Stopped => false,
            }
    }

    /// 능동적으로 병력을 운용하는가.
    pub fn active(&self) -> bool {
        self.destination.is_some() || self.running
    }

    pub(crate) fn push_order(&mut self, id: u64, mission: Mission) {
        self.last_order_id = id;
        self.order_ids.push(id);
        self.queue.push(mission);
    }

    pub(crate) fn remove_order(&mut self, index: usize) {
        self.order_ids.remove(index);
        self.queue.remove(index);
    }

    /// 집결을 시작한다. 작전과 예약은 모으는 동안만 멈춰 둔다. 앞의 집결이 부르지 않던 사단도 이제 부른다. `at_sea`는 집결지가
    /// 바다 칸인가다.
    pub(crate) fn rally(&mut self, to: ProvinceId, at_sea: bool) {
        // 모으던 중에 갈 곳만 바꾸면 그 앞에 하던 것을 그대로 기억한다.
        if self.destination.is_none() {
            self.after_rally = match self.wait {
                _ if self.running => AfterRally::Resume,
                Some(Wait::Paused) => AfterRally::Stopped,
                Some(Wait::Failed) if !self.queue.is_empty() => AfterRally::Stopped,
                _ => AfterRally::Start,
            };
        }
        self.destination = Some(to);
        self.waypoints.clear();
        self.uncalled = at_sea.then(Vec::new);
        self.lies_at = None;
        self.running = false;
        self.wait = None;
        self.redeploy = true;
        self.forget_sectors();
        self.tell_nothing();
    }

    /// 저절로 생긴 일로 남겨 둔 것을 지운다. 플레이어가 다음 명령을 주었다.
    pub(crate) fn tell_nothing(&mut self) {
        self.sweep_lost = false;
        self.gathered = false;
        self.ended = None;
    }

    /// 집결지에 다 모였다. 집결은 뜻대로 끝났으므로 하던 작전을 그대로 잇는다. 실행한 적이 없거나 중지해 둔
    /// 작전은 그대로 기다린다. 남은 작전이 없으면 명령이 없는 조직이 되어 야전군을 따르고, 플레이어가
    /// 중지했으면 야전군을 따르지 않고 그 자리에 머문다.
    pub(crate) fn finish_rally(&mut self) {
        // 모으는 동안, 또는 바로 이 틱에 끝난 작전도 함께 알린다.
        let (sweep_lost, ended) = (self.sweep_lost, self.ended);
        let stays = self.parent.is_some() && self.after_rally == AfterRally::Stopped;
        if self.queue.is_empty() && !stays {
            self.clear();
        } else {
            self.halt();
            (self.running, self.wait) = match self.after_rally {
                AfterRally::Resume => (true, None),
                AfterRally::Start => (false, Some(Wait::Start)),
                AfterRally::Stopped => (false, Some(Wait::Paused)),
            };
        }
        (self.sweep_lost, self.ended, self.gathered) = (sweep_lost, ended, true);
    }

    /// 이제 모으지 않는다. 부르지 않던 사단도 이 조직을 다시 따른다.
    pub(crate) fn stop_gathering(&mut self) {
        self.destination = None;
        self.waypoints.clear();
        self.uncalled = None;
        self.lies_at = None;
    }

    /// 바다 칸 `sea`에 다 모였다([`Army::finish_rally`]). 이을 작전이 없으면 거기서 다음 명령을 기다린다.
    pub(crate) fn finish_rally_at(&mut self, sea: ProvinceId) {
        let uncalled = self.uncalled.take();
        self.finish_rally();
        if !self.running {
            self.uncalled = Some(uncalled.unwrap_or_default());
            self.lies_at = Some(sea);
        }
    }

    /// 바다의 집결이 이제 이 사단을 부르지 않는다. 땅의 집결이면 아무 일도 없다.
    pub(crate) fn leave_out(&mut self, id: DivisionId) {
        if let Some(uncalled) = &mut self.uncalled
            && let Err(at) = uncalled.binary_search(&id)
        {
            uncalled.insert(at, id);
        }
    }

    /// 지금의 집결이 이 사단을 부르지 않는가.
    pub(crate) fn leaves_out(&self, id: DivisionId) -> bool {
        let uncalled = self.uncalled.as_ref();
        uncalled.is_some_and(|ids| ids.binary_search(&id).is_ok())
    }

    /// 작전과 집결을 멈춘다. 작전 목록은 그대로다.
    pub(crate) fn halt(&mut self) {
        self.stop_gathering();
        self.running = false;
        self.wait = Some(Wait::Paused);
        self.gathered = false;
        self.redeploy = true;
    }

    /// 새로 나눈 구간을 적는다. `line`은 나눌 때의 줄의 차례다.
    pub(crate) fn divide_into(&mut self, line: Vec<(ProvinceId, ArmyId)>) {
        self.sectors.clone_from(&line);
        self.sectors.sort_unstable();
        self.line = line;
    }

    /// 전선에서 빠진 칸(`present`가 아닌 것)을 구간과 지정에서 지운다. 구간의 차례에는 남긴다([`Army::line`]). 다만 손으로 맡긴 칸은
    /// 줄의 차례와 상관없으므로 차례에서도 뺀다.
    pub(crate) fn keep_cells(&mut self, present: impl Fn(ProvinceId) -> bool) {
        let pins = &self.pins;
        self.line.retain(|s| present(s.0) || !pins.contains(s));
        self.pins.retain(|s| present(s.0));
        self.sectors.retain(|s| present(s.0));
    }

    /// 구간과 그 차례를 잊는다. 다음에는 처음부터 나눈다.
    pub(crate) fn forget_sectors(&mut self) {
        self.sectors.clear();
        self.line.clear();
    }

    pub(crate) fn clear(&mut self) {
        self.stop_gathering();
        self.queue.clear();
        self.order_ids.clear();
        self.running = false;
        self.wait = None;
        self.redeploy = true;
        self.pins.clear();
        self.forget_sectors();
        self.tell_nothing();
    }
}

/// 번호로 조직을 찾는다. 조직은 번호 순으로 늘어서 있고, 야전군은 군단 뒤에 온다.
pub(crate) fn find(armies: &[Army], id: ArmyId) -> Option<usize> {
    armies.binary_search_by_key(&id, |a| a.id).ok()
}

/// 군단에 속한 사단이 따를 조직: 군단이 직접 받은 명령이 있으면 그 군단, 아니면 그 군단을 차출한
/// 야전군.
pub(crate) fn effective(armies: &[Army], corps: ArmyId) -> Option<usize> {
    let index = find(armies, corps)?;
    if armies[index].dissolved {
        return None;
    }
    if armies[index].independent() {
        return Some(index);
    }
    find(armies, armies[index].parent?).filter(|&i| !armies[i].dissolved && armies[i].independent())
}

/// 이 사단이 지금 따를 조직([`effective`]). 그 조직이 바다에 모이는 중이고 이 사단을 부르지 않으면 없다.
pub(crate) fn followed(armies: &[Army], d: &Division) -> Option<usize> {
    let leaves_out = |army: &Army| army.destination.is_some() && army.leaves_out(d.id);
    effective(armies, d.corps?).filter(|&i| !leaves_out(&armies[i]))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use sim::Engine;
    use sim::testkit::{add_army, add_division, grid};
    use view::View;

    /// 바다에 모이는 군단은 부르지 않는 사단을 놓아주지만, 다 모인 다음 기다리는 동안에는 그 사단도 군단의 명령을 따른다.
    /// 그 명단은 그동안 화면에 알리는 데에만 쓴다.
    #[test]
    fn a_corps_that_lies_at_sea_still_leads_whom_it_did_not_call() {
        let mut world = grid(3, 1, 1, 0);
        let corps = add_army(&mut world, 0, "A");
        add_division(&mut world, 0, 0, Some(corps));
        let state = Engine::new(world.clone()).initial_state(1);
        let view = View::build(&world, &state, sim::FactionId::from_index(0));
        let own = view.divisions[0].own.as_ref().unwrap();
        let mut division = Division::seen(&view.divisions[0], own);
        division.corps = Some(corps);

        let sea = ProvinceId(1); // 어디가 바다인지는 부르는 쪽이 안다
        let mut armies = [Army::corps(corps, "A".into())];
        armies[0].push_order(1, Mission::Occupy(Vec::from([ProvinceId(0)])));
        armies[0].rally(sea, true);
        armies[0].leave_out(division.id);
        assert_eq!(followed(&armies, &division), None);
        armies[0].finish_rally_at(sea);
        assert!(armies[0].leaves_out(division.id));
        assert_eq!(followed(&armies, &division), Some(0));
    }
}
