//! 참모 하나: 뷰를 보고, 계획을 고치고, 명령을 낸다.

use alloc::collections::BTreeMap;
use alloc::vec::Vec;

use sim::{ArmyId, DecodeError, DivisionId, FactionId, ProvinceId, WorkId};
use view::View;

use crate::army::Army;
use crate::costs::HomeCosts;
use crate::desk::Desk;
use crate::division::{Assignment, Division};
use crate::map::Map;
use crate::order::{Order, Refusal};
use crate::path::Pathfinder;
use crate::placement::Pairs;
use crate::production::{AutoWork, Lack, Line, Production, ProductionList, Receiver, Standing};
use crate::supply::Segments;

/// 진영 하나의 참모.
///
/// 틱마다 [`Staff::observe`]로 새 뷰를 보이고 [`Staff::commands`]가 돌려주는 명령을 서버로 보낸다.
/// 플레이어가 계획을 고치면 [`Staff::order`]를 부르고 다시 [`Staff::commands`]를 부른다. 시계도 난수도
/// 쓰지 않으므로, 같은 뷰와 같은 명령을 같은 차례로 주면 늘 같은 명령을 낸다.
#[derive(Clone)]
pub struct Staff {
    map: Map,
    /// 마지막 뷰와 그 뒤에 고친 계획. 다음 틱에 할 일은 아직 정하지 않았다.
    desk: Desk,
    /// `desk`에서 다음 틱에 할 일까지 정한 것. 계획을 고치면 지우고 `desk`에서 다시 정한다: 한 틱에
    /// 여러 번 고쳐도 마지막 계획으로 한 번 정한 것과 같다.
    decided: Option<Desk>,
    /// 마지막 뷰에서 본, 사단마다의 길과 진행도.
    marching: BTreeMap<DivisionId, (Vec<ProvinceId>, i64)>,
    /// 그 뒤에 사단마다 마지막으로 낸 길과, 첫 걸음을 처음부터 걷게 했는가. `None`이면 낸 것이 아직
    /// 서버에서 틱을 기다리는지 모른다: 그런 사단에게는 바라는 것을 한 번 더 낸다.
    sent: BTreeMap<DivisionId, Option<(Vec<ProvinceId>, bool)>>,
    /// 마지막으로 본 뷰의 틱. 되읽은 참모는 저장할 때의 것이다.
    seen: Option<u64>,
    /// 자동 생산 목록과 그것으로 시킨 일.
    production: Production,
    /// 사단의 소속을 바꾸는 명령과 목록이 낸 명령. 다음 [`Staff::commands`]가 맨 앞에 낸다.
    postings: Vec<sim::Order>,
    /// 탐색과 배치의 임시 버퍼. 결과에 닿지 않는다.
    pathfinder: Pathfinder,
    pairs: Pairs,
    /// 틱을 넘어 기억하는 이동 비용. 결과에 닿지 않고, 저장하지 않는다.
    costs: HomeCosts,
    /// 지도의 구간마다의 번호. 지도에서 나오므로 저장하지 않는다.
    segments: Segments,
}

impl Staff {
    /// 빈 계획으로 시작한다.
    pub fn new(map: Map, faction: FactionId) -> Self {
        Self::with(map, Desk::new(faction), None)
    }

    fn with(map: Map, desk: Desk, decided: Option<Desk>) -> Self {
        Self {
            pathfinder: Pathfinder::new(map.provinces.len()),
            pairs: Pairs::default(),
            costs: HomeCosts::new(&map),
            production: Production::new(&map),
            segments: Segments::new(&map),
            map,
            desk,
            decided,
            marching: BTreeMap::new(),
            sent: BTreeMap::new(),
            seen: None,
            postings: Vec::new(),
        }
    }

    /// 새 뷰를 본다. 뷰의 프로빈스는 지도와 수가 같아야 한다.
    ///
    /// 접속해 있는 동안에는 틱마다 빠짐없이 보인다. 끊겼다가 이어지면 건너뛰어도 되지만, 그사이에 있었던
    /// 일은 앞뒤의 뷰에서 알아낼 수 있는 만큼만 따라가고, 서버에 닿지 않은 직접 명령은 사라진다.
    /// 다시 접속한 뒤의 첫 뷰는 [`Staff::rejoin`]으로 보인다.
    pub fn observe(&mut self, view: &View) {
        self.see(view, None);
    }

    /// 다시 접속해 받은 스냅샷을 본다. `pending`은 서버가 접수했고 아직 적용하지 않은 명령으로, 접수한 차례다.
    ///
    /// 군단의 편성은 참모가 뷰보다 먼저 적어 두는데, 낸 것이 서버에 닿지 않았을 수 있다. 그래서 지난번과 같은 틱의 뷰라도
    /// 편성은 뷰와 `pending`에서 다시 읽는다. 목록과 보급이 낸 것도 뷰와 `pending`에 없으면 잊고, 다음에 따질 때 다시 정한다. 작전의 계획은 그대로다. 같은 틱에 할 일을 정해 두었으면, 편성이 달라졌을 때만
    /// 다시 정한다.
    pub fn rejoin(&mut self, view: &View, pending: &[sim::Order]) {
        self.see(view, Some(pending));
        // 뷰에 없는 일의 까닭은 그때까지 알던 것으로 정했다. 거기 있는 일은 서버의 말이 맞다: 낸 취소가 닿지 않았을 수 있다.
        let works = pending.iter().filter_map(|order| match order {
            sim::Order::CancelWorks { works, .. } => Some(works),
            _ => None,
        });
        self.production.cancelled = works.flatten().map(|&id| (id, true)).collect();
        self.production.doubts.clear(); // 답은 이제 오지 않는다
    }

    fn see(&mut self, view: &View, rejoined: Option<&[sim::Order]>) {
        // 해체된 군단에 정해 둔 것은 잊는다. 일을 따라가며 그 군단의 것으로 다시 적는 것(취소한 창설)까지, 다 따라간 뒤에도 한 번
        // 더 지운다.
        let mut gone = Vec::new();
        if self.desk.tick != Some(view.tick) {
            if let Some(decided) = self.decided.take() {
                self.desk = decided;
            }
            gone = self.desk.dissolved(view);
            for &army in &gone {
                self.production.forget_corps(army);
            }
            self.desk.observe(&self.map, &mut self.pathfinder, view);
        }
        let accepted = rejoined.map(|pending| {
            // 내지 않은 편성은 버린다. 다시 접속하면 화면도 보내지 못한 것을 버린다(operations.md §8).
            self.postings.retain(|order| !order.organizes());
            let before = self.desk.clone();
            for army in self.desk.realign(view, pending) {
                self.production.forget_corps(army);
            }
            if self.desk != before {
                self.decided = None;
            }
            // 정해 두고 아직 내지 않은 것도 이제 나간다.
            [pending, &self.postings].concat()
        });
        self.production.observe(
            &self.map,
            &self.segments,
            &self.desk,
            view,
            accepted.as_deref(),
            &mut self.postings,
        );
        for army in gone {
            self.production.forget_given_up(army);
        }
        self.recall(view);
        self.marching = view
            .divisions
            .iter()
            .filter_map(|d| Some((d.id, d.own.as_ref()?)))
            .map(|(id, own)| (id, (own.path.clone(), own.progress)))
            .collect();
    }

    /// 앞서 낸 명령이 새 뷰에 닿았는지 본다.
    ///
    /// 같은 틱의 뷰를 다시 보는 것은 다시 접속한 때다. 낸 것이 서버에 남아 있을 수도, 닿지 않았을
    /// 수도 있다. 새 틱인데 사단이 그 길에 있지 않으면 틱에 늦어 다음 틱을 기다리고 있을 수 있다.
    fn recall(&mut self, view: &View) {
        let again = self.seen == Some(view.tick);
        self.seen = Some(view.tick);
        self.sent.retain(|&id, sent| {
            let applied = sent.as_ref().is_none_or(|(path, _)| {
                view.division(id).is_none_or(|d| {
                    let left = d.own.as_ref().map_or(&[][..], |own| &own.path);
                    let arrived = path.last().is_none_or(|&to| to == d.province);
                    path.ends_with(left) && (!left.is_empty() || arrived)
                })
            });
            *sent = None;
            again || !applied
        });
    }

    /// 계획을 고친다. 받을 수 없으면 까닭을 돌려주고 계획은 그대로다.
    pub fn order(&mut self, order: &Order) -> Result<(), Refusal> {
        // 목록은 사단의 일과 상관이 없다. 다음 틱에 할 일을 다시 정하지 않는다.
        match order {
            Order::SetProduction(list) if !list.sound(&self.map) => {
                return Err(Refusal::InvalidProduction);
            }
            Order::SetProduction(list) => {
                self.production.set(list);
                return Ok(());
            }
            Order::TakeWorks { works } => {
                self.production.take_over(works, &mut self.postings);
                return Ok(());
            }
            &Order::Rally { province, on } => {
                if province.index() >= self.map.provinces.len() {
                    return Err(Refusal::UnknownProvince);
                }
                if on && !self.desk.ours(province) {
                    return Err(Refusal::InvalidTarget);
                }
                self.production.supply.rally_at(province, on);
                return Ok(());
            }
            &Order::Favor { army, on } => {
                let known = |a: &&Army| a.id == army && !a.field && !a.dissolved;
                if !self.desk.armies.iter().any(|a| known(&a)) {
                    return Err(Refusal::NotYourArmy);
                }
                self.production.supply.favor(army, on);
                return Ok(());
            }
            &Order::Receive { army, on } => {
                let known = |a: &&Army| a.id == army && !a.field && !a.dissolved;
                if !self.desk.armies.iter().any(|a| known(&a)) {
                    return Err(Refusal::NotYourArmy);
                }
                self.production.receive(army, on);
                return Ok(());
            }
            Order::Dropped(order) => {
                self.production.forget(order);
                return Ok(());
            }
            Order::Cancelled { works, stage } => {
                self.production.hear_cancel(works, *stage);
                return Ok(());
            }
            _ => {}
        }
        self.desk.order(&self.map, &mut self.pathfinder, order)?;
        if let Order::Assign { divisions, to } = order {
            self.postings.push(sim::Order::Assign {
                divisions: divisions.clone(),
                to: *to,
            });
        }
        if let &Order::DissolveCorps { army } = order {
            self.production.forget_corps(army.id);
            self.postings.push(sim::Order::DissolveCorps { army });
        }
        self.decided = None;
        Ok(())
    }

    /// 모든 군단이 새 사단을 받는다. 군단을 고를 사람이 없는 상대 나라의 것이다.
    pub fn receive_everywhere(&mut self) {
        self.production.all_receive = true;
    }

    /// 새 사단을 받게 한 군단과, 저마다 지금 어떤가. 번호 순이다.
    pub fn receivers(&self) -> &[Receiver] {
        &self.production.receivers
    }

    /// 지금 서버로 보낼 기본 명령. 서버가 이미 알고 있는 것은 다시 내지 않으므로, 달라진 것이 없으면
    /// 비어 있다.
    ///
    /// 한 틱에 같은 사단에게 여러 번 내면 서버는 마지막 것만 남긴다. 그래서 사단마다의 명령은 앞서 낸
    /// 것이 아니라 마지막 뷰의 걸음에 대고 정하고, 바꿨다가 되돌렸으면 뷰의 길을 그대로 다시 낸다.
    pub fn commands(&mut self) -> Vec<sim::Order> {
        self.decide();
        let desk = self.decided.as_ref().unwrap_or(&self.desk);
        let mut out = core::mem::take(&mut self.postings);
        for d in desk.divisions.iter().filter(|d| !d.retreating) {
            let Some((seen, progress)) = self.marching.get(&d.id) else {
                continue;
            };
            let route = desk.route(d);
            // 자리를 잃었다가 같은 쪽으로 다시 나서는 사단은 걸음을 처음부터 걷는다. 서버는 첫 칸이
            // 같으면 진행도를 이으므로 그러지 말라고 적는다.
            let afresh = d.progress == 0
                && *progress > 0
                && !route.is_empty()
                && route.first() == seen.first();
            let known = match self.sent.get(&d.id) {
                Some(Some((path, anew))) => *path == route && *anew == afresh,
                Some(None) => false,
                None => *seen == route && !afresh,
            };
            if known {
                continue;
            }
            let division = d.id;
            out.push(if route.is_empty() {
                sim::Order::Halt { division }
            } else {
                let path = route.clone();
                sim::Order::March {
                    division,
                    path,
                    afresh,
                }
            });
            self.sent.insert(division, Some((route, afresh)));
        }
        out
    }

    fn decide(&mut self) {
        if self.decided.is_none() && self.desk.tick.is_some() {
            let mut desk = self.desk.clone();
            let buffers = (&mut self.pathfinder, &mut self.pairs, &mut self.costs);
            desk.decide(&self.map, buffers);
            self.decided = Some(desk);
        }
    }

    fn latest(&mut self) -> &Desk {
        self.decide();
        self.decided.as_ref().unwrap_or(&self.desk)
    }

    /// 화면이 그릴 조직마다의 계획: 작전의 대상, 담당 구간, 대기의 까닭. 번호 순이고, 해체된 야전군의
    /// 빈자리는 뺀다.
    pub fn armies(&mut self) -> impl Iterator<Item = &Army> {
        self.latest().armies.iter().filter(|a| !a.dissolved)
    }

    /// 화면이 그릴 사단마다의 일: 걷게 하려는 길, 쌓아 둔 목적지, 맡은 자리. 번호 순이다.
    pub fn divisions(&mut self) -> &[Division] {
        &self.latest().divisions
    }

    /// 마지막 뷰까지 따라간 계획. 다음 틱에 할 일은 아직 정하지 않은 것이다. 서버가 작전을 돌린 판과
    /// 틱의 끝에서 견주는 검사와, 지시하기 전에 계획을 읽는 상대의 방침이 쓴다. 방금 고친 계획까지 들어 있다.
    pub fn observed(&self) -> (&[Army], &[Division]) {
        (&self.desk.armies, &self.desk.divisions)
    }

    /// 공격이 끊긴 뒤 군단의 문턱까지 회복하기를, 적지를 앞에 두고 기다리는 사단. 번호 순이다.
    ///
    /// 서버는 이 사단에게 길이 남은 것을 모르므로 뷰의 `halt`에 나오지 않는다.
    pub fn resting(&mut self) -> Vec<DivisionId> {
        let desk = self.latest();
        desk.divisions
            .iter()
            .filter(|d| {
                d.assignment == Assignment::Recovering
                    && d.progress == 0
                    && d.next_province().is_some_and(|p| !desk.ours(p))
            })
            .map(|d| d.id)
            .collect()
    }

    /// 자동 생산 목록.
    pub fn production(&self) -> &ProductionList {
        &self.production.list
    }

    /// 목록의 줄이 지금 어떤가.
    pub fn standing(&self, line: Line) -> Standing {
        self.production.standings[line.index()]
    }

    /// 목록이 시켜 서버에 있는 일. 번호 순이다.
    pub fn auto_works(&self) -> &[AutoWork] {
        &self.production.own
    }

    /// 참모가 멈춰 둔 일: 위의 줄이 그 칸의 재고를 다 쓰거나, 재고를 채우는 동안이다.
    pub fn held_works(&self) -> impl Iterator<Item = WorkId> {
        self.production.held().map(|held| held.id)
    }

    /// "여기에 먼저 모으기"로 가리킨 칸. 번호 순이다.
    pub fn rally(&self) -> &[ProvinceId] {
        &self.production.supply.rally
    }

    /// 먼저 채울 군단. 번호 순이다.
    pub fn favored(&self) -> &[ArmyId] {
        &self.production.supply.favored
    }

    /// 다 차지 않았는데 선 칸에 쓸 것이 없는 자기 사단과 그 까닭. 번호 순이다.
    pub fn lacking_divisions(&self) -> &[(DivisionId, Lack)] {
        &self.production.supply.divisions
    }

    /// 나라가 걸 수 있는 보내기를 다 써서, 쌓인 것을 내보내지 못하고 차례를 기다리는 공장의 칸. 번호 순이다.
    pub fn queued(&self) -> &[ProvinceId] {
        &self.production.supply.queued
    }

    /// 가득 차 멈춘 공장의 칸 가운데, 나가는 길이 다 차서 내보내지 못하는 곳. 번호 순이다.
    pub fn pent(&self) -> &[ProvinceId] {
        &self.production.supply.pent
    }

    /// 가득 차 멈춘 공장의 칸 가운데, 거기나 전선에서 쓸 몫으로 잡아 두어 내보내지 않는 곳. 번호 순이다.
    pub fn saving(&self) -> &[ProvinceId] {
        &self.production.supply.saving
    }

    /// 길이 막은 곳 가운데, 막힌 철도를 푸는 줄이 더 나를 길을 찾지 못한 곳. 번호 순이다.
    pub fn walled(&self) -> &[ProvinceId] {
        &self.production.supply.walled
    }

    /// 길이 막은 곳 가운데, 더 나를 길은 있지만 값을 댈 재고가 모자란 곳. 번호 순이다.
    pub fn unpaid(&self) -> &[ProvinceId] {
        &self.production.supply.unpaid
    }

    /// 받을 수 있는 만큼 받지 못하는 일과 그 까닭. 번호 순이다.
    pub fn lacking_works(&self) -> &[(WorkId, Lack)] {
        &self.production.supply.works
    }

    /// 플레이어가 취소해 이 줄이 다시 시키지 않는 것의 수.
    pub fn given_up(&self, line: Line) -> usize {
        self.production.given_up(line)
    }

    /// 계획과 기억을 바이트로 쓴다. [`Staff::load`]로 되읽으면 저장하지 않은 참모와 똑같이 이어
    /// 간다. 아직 [`Staff::commands`]로 내지 않은 명령도 들어 있다.
    pub fn save(&self) -> Vec<u8> {
        let sent: Vec<_> = self.sent.keys().copied().collect();
        crate::codec::save(
            &self.map,
            &self.desk,
            self.decided.as_ref(),
            &self.production,
            &self.postings,
            &sent,
        )
    }

    /// 저장한 것을 되읽는다. 다른 지도나 다른 진영의 것이면 오류다. 되읽은 다음에 뷰를 보이고
    /// 명령을 낸다.
    pub fn load(map: Map, faction: FactionId, bytes: &[u8]) -> Result<Self, DecodeError> {
        let saved = crate::codec::load(&map, faction, bytes)?;
        let mut staff = Self::with(map, saved.desk, saved.decided);
        staff.production = saved.production;
        staff.postings = saved.postings;
        staff.sent = saved.sent.into_iter().map(|id| (id, None)).collect();
        staff.seen = staff.desk.tick;
        Ok(staff)
    }
}
