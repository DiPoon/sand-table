//! 참모 하나: 뷰를 보고, 계획을 고치고, 명령을 낸다.

use alloc::borrow::Cow;
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec::Vec;

use sim::{ArmyId, DivisionId, FactionId, MAX_PATH, Membership, ProvinceId, WorkId};
use view::View;

use crate::army::{self, Army};
use crate::charge::{Bundle, Charge, Parted, Parting, Partner, Share};
use crate::chase::Chase;
use crate::costs::HomeCosts;
use crate::desk::Desk;
use crate::division::{Assignment, Division};
use crate::escort::{Broken, Escort, Landed};
use crate::fleets::Fleet;
use crate::map::Map;
use crate::order::{Order, Refusal};
use crate::path::Pathfinder;
use crate::placement::Pairs;
use crate::plans::{Change, Deferred, Plans, Waiting};
use crate::production::{AutoWork, Lack, Line, Production, ProductionList, Receiver, Standing};
use crate::restart::{self, Resumed};
use crate::supply::Segments;

/// 이동을 미루는 참모([`Staff::defer_far_turns`])가 견주는 걸음의 수. 두 길이 여기까지 같으면 내지 않는다.
///
/// 이동이 늦게 닿는 동안 사단이 갈라지는 칸을 지나가 버리지 않을 만큼이어야 한다. 긴 판의 기록에서 세 걸음이면 열 틱 늦을 때까지, 모두 낼 때보다
/// 틀린 쪽으로 나서는 사단이 늘지 않는다. 땅의 한 칸은 아홉 틱쯤 걸린다.
const NEAR: usize = 3;
/// 바다에 있거나 [`NEAR`] 안에 바다로 나서는 사단의 것. 바다의 한 칸은 세 틱쯤이라 더 멀리 본다.
const NEAR_AT_SEA: usize = 6;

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
    /// 그 뒤에 사단마다 마지막으로 낸 것.
    sent: BTreeMap<DivisionId, Sent>,
    /// 자동 생산 목록과 그것으로 시킨 일.
    production: Production,
    /// 사단의 소속을 바꾸는 명령과 목록이 낸 명령. 다음 [`Staff::commands`]가 맨 앞에 낸다.
    postings: Vec<sim::Order>,
    /// 탐색과 배치의 임시 버퍼. 결과에 닿지 않는다.
    pathfinder: Pathfinder,
    pairs: Pairs,
    /// 틱을 넘어 기억하는 이동 비용. 결과에 닿지 않는다.
    costs: HomeCosts,
    /// 지도의 구간마다의 번호. 지도에서 나온다.
    segments: Segments,
    /// 새로 시작할 때 직접 보낸 곳까지 잇지 못한 사단.
    cut_short: Vec<DivisionId>,
    /// 이동과 편입과 해체마다 서버의 답을 듣기로 했는가([`Staff::expect_answers`]).
    answers: bool,
    /// 가까운 걸음이 같은 이동을 미루는가([`Staff::defer_far_turns`]).
    defers: bool,
    /// 답이 아직 오지 않은 편입의 번호와 사단들. 답은 편입을 적용한 뷰보다 먼저 오므로, 그때까지 보는 뷰에는 옛 소속이 적혀 있다.
    joining: BTreeMap<u32, Vec<DivisionId>>,
    /// 답이 아직 오지 않은 해체의 번호와 군단. 그때까지 보는 뷰에는 군단이 남아 있지만, 거부된 것은 아니다.
    dissolving: BTreeMap<u32, ArmyId>,
    /// 지금까지 낸 이동과 정지와 편입과 해체의 수. 마지막 것의 번호이기도 하다.
    given: u32,
    /// 여럿이 맡은 나라에서 이 참모가 맡은 것. 혼자 맡은 나라면 없고, 모두 이 참모의 것이다.
    charge: Option<Charge>,
    /// 같은 나라를 맡은 다른 사람들. 자리의 번호 순이다.
    partners: Vec<Partner>,
    /// 요즘 넘어가며 끝난 것([`Staff::partings`]).
    partings: Vec<Parting>,
    /// 지금까지 그런 것의 수.
    parted: u32,
}

/// 새 뷰를 따라가고 나서, 그 틱을 마저 볼 때 쓰는 것.
struct Followed {
    /// 해체된 군단.
    gone: Vec<ArmyId>,
    /// 서버에 있는 길을 그대로 따르기로 한 사단.
    kept: Vec<DivisionId>,
}

/// 나라 전체의 책상: 내 것에 친구들의 것을 더했다. 혼자 맡은 나라면 내 것 그대로다.
fn joined<'a>(own: &'a Desk, partners: &[Partner], pick: fn(&Staff) -> &Desk) -> Cow<'a, Desk> {
    let mut whole = Cow::Borrowed(own);
    for partner in partners {
        whole.to_mut().take_in(pick(&partner.staff));
    }
    whole
}

/// 이 사람들의 사단이 지키러 간 칸.
fn held<'a>(partners: impl IntoIterator<Item = &'a Partner>) -> Vec<ProvinceId> {
    let partners = partners.into_iter();
    partners
        .flat_map(|p| p.staff.latest_desk().held())
        .collect()
}

/// 사단에게 낸 이동이나 정지.
#[derive(Clone)]
struct Sent {
    /// 길. 비어 있으면 정지다.
    path: Vec<ProvinceId>,
    /// 첫 걸음을 처음부터 걷게 했는가.
    afresh: bool,
    /// 뷰가 지났는데 적용된 것이 보이지 않아, 아직 서버에서 틱을 기다리는지 모른다. 그런 사단에게는 바라는 것을 한 번 더 낸다.
    late: bool,
    /// 몇 번째로 낸 것인가.
    number: u32,
    /// 이것을 낼 때 마지막으로 본 뷰의 틱.
    tick: u64,
    /// 서버의 답을 듣기로 했는데 아직 오지 않았다. 답은 이 이동을 적용한 뷰보다 먼저 오므로, 지금 보는 뷰는 이것이 닿기 전의 것이다.
    awaited: bool,
    /// 낸 뒤에 새 뷰를 봤는데, 그것도 이 이동이 닿기 전의 것이었다.
    carried: bool,
    /// 앞에 낸 것이 아직 보이지 않을 때, 그것과 다른 쪽으로 돌려 낸 것인가.
    turned: bool,
}

impl Sent {
    /// 이것을 냈으면 또 내지 않아도 되는가. `same`은 이것의 길이 지금 바라는 길과 같은가다.
    fn covers(&self, same: bool, afresh: bool) -> bool {
        // 처음부터 걷게 한 것도 닿기 전의 뷰에는 걸어온 만큼이 남아 있다. 그 뷰를 보고, 이어 걸으라고 다시 내지 않는다.
        let same_start = self.afresh == afresh || (self.carried && self.afresh);
        !self.late && same && same_start
    }
}

impl Staff {
    /// 빈 계획으로 시작한다.
    pub fn new(map: Map, faction: FactionId) -> Self {
        Self::with(map, Desk::new(faction))
    }

    fn with(map: Map, desk: Desk) -> Self {
        Self {
            pathfinder: Pathfinder::new(map.provinces.len()),
            pairs: Pairs::default(),
            costs: HomeCosts::new(&map),
            production: Production::new(&map),
            segments: Segments::new(&map),
            map,
            desk,
            decided: None,
            marching: BTreeMap::new(),
            sent: BTreeMap::new(),
            postings: Vec::new(),
            cut_short: Vec::new(),
            answers: false,
            defers: false,
            joining: BTreeMap::new(),
            dissolving: BTreeMap::new(),
            given: 0,
            charge: None,
            partners: Vec::new(),
            partings: Vec::new(),
            parted: 0,
        }
    }

    /// 앞으로 낼 이동과 정지와 편입과 해체마다 서버의 답을 [`Staff::hear`]로 들려주겠다고 한다.
    ///
    /// 뷰가 늦게 읽히는 접속에서는 방금 낸 것이 다음 뷰에 보이지 않아도 잃은 것이 아니다. 답을 들으면 그 둘을 가릴 수 있어, 가는
    /// 중인 것을 틱마다 다시 내지 않는다. 듣지 않으면 뷰에 한 번 보이지 않은 것을 다시 낸다.
    ///
    /// 답은 반드시 온다. 오기 전에 접속이 끊겼으면 이 참모를 버리고 [`Staff::restart`]로 새로 시작한다.
    pub fn expect_answers(&mut self) {
        self.answers = true;
    }

    /// 앞으로, 사단이 갈 곳이 달라져도 가까운 걸음(땅은 셋, 바다는 여섯)이 서버의 길과 같으면 이동을 내지 않고 미룬다. 갈라지는 칸이 가까워지면 낸다.
    ///
    /// 서버는 걸을 때 길의 첫 칸만 보므로 사단의 움직임은 그대로다. 후반에는 멀리서 자리만 바뀌는 사단이 많아, 보내고 답을 듣는 값이 준다. 서버에
    /// 남은 길의 끝은 옛 자리일 수 있다: 미룬 것은 맡기는 계획에 적고, 판을 떠날 때는 [`Staff::send_deferred`]로 낸다.
    pub fn defer_far_turns(&mut self) {
        self.defers = true;
    }

    /// 낸 것 가운데 `number`번째 이동이나 정지나 편입이나 해체([`Staff::commands`]가 낸 차례로 1부터)에 서버의 답이 왔다. 그것을 적용한 뷰를
    /// 보기 전에 들려준다. 접수했는지 거부했는지는 다음 뷰에서 드러나므로 묻지 않는다: 보이지 않으면 잃은 것이다.
    pub fn hear(&mut self, number: u32) {
        self.joining.remove(&number);
        self.dissolving.remove(&number);
        // 그 뒤에 같은 사단에 새로 냈으면 앞의 것이 어떻게 됐든 상관없다.
        let mut sent = self.sent.values_mut();
        if let Some(sent) = sent.find(|sent| sent.number == number) {
            sent.awaited = false;
        }
    }

    /// 접속했다. 서버가 돌려준 것만으로 시작한다: 스냅샷(`view`), 접수했고 아직 적용하지 않은 명령(`pending`, 접수한 차례),
    /// 맡아 둔 계획(`plans`). 이 판에서 아직 아무것도 맡기지 않았으면 `plans`는 `None`이다.
    ///
    /// 정한 것이 모두 서버에 닿았고 그 뒤로 틱이 지나지 않았으면, 끊기지 않은 참모와 같은 계획이고 새로 낼 이동도 없다. 틱이 지났으면
    /// 지금의 전황에서 이어 간다. 생산과 보급은 다음 틱의 뷰에서 따진다.
    pub fn restart(
        map: Map,
        faction: FactionId,
        view: &View,
        pending: &[sim::Order],
        plans: Option<&Plans>,
    ) -> Self {
        let (mut staff, gone) = Self::begin(map, faction, view, pending, plans, Vec::new());
        let (ground, desk) = ((&staff.map, &staff.segments), &staff.desk);
        staff.production = Production::resume(ground, desk, view, pending, plans, &gone);
        staff
    }

    /// 여럿이 맡은 나라에 접속했다. [`Staff::restart`]와 같고, 맡은 것만 다룬다. `view`와 `pending`은 나라 전체의 것이다.
    pub fn restart_sharing(
        map: Map,
        faction: FactionId,
        view: &View,
        pending: &[sim::Order],
        plans: Option<&Plans>,
        charge: Charge,
        others: Vec<Share>,
    ) -> Self {
        // 친구를 먼저 되만든다. 바다로 온 적이 어디로 올지는 친구가 어디를 지키는지에도 달렸다.
        let (mut partners, mut lost) = (Vec::new(), Vec::new());
        for share in others {
            let beside = held(&partners);
            let (partner, gone) = Self::partner(&map, faction, share, view, pending, beside);
            partners.push(partner);
            lost.extend(gone);
        }
        partners.sort_unstable_by_key(|p| p.seat);
        let beside = held(&partners);
        let (mut staff, mut gone) =
            Self::begin_sharing(map, faction, &charge, view, pending, plans, beside);
        gone.extend(lost);
        staff.partners = partners;
        let works = charge.works;
        staff.charge = Some(charge);
        let others = staff.partners.iter();
        let mut others = others.filter(|p| p.staff.runs_works());
        let wishes = if works {
            plans
        } else {
            others.next().and_then(|p| p.plans.as_ref())
        };
        let ground = (&staff.map, &staff.segments);
        let production = Production::resume(ground, &staff.nation(), view, pending, wishes, &gone);
        staff.production = production;
        if !works && let Some(plans) = plans {
            staff.production.mark(&plans.wishes);
        }
        for i in 0..staff.partners.len() {
            staff.heed(i);
        }
        staff
    }

    /// [`Staff::restart`]에서 작전의 몫: 책상과, 기다리는 이동. 그사이에 해체된 군단들도 돌려준다.
    fn begin(
        map: Map,
        faction: FactionId,
        view: &View,
        pending: &[sim::Order],
        plans: Option<&Plans>,
        beside: Vec<ProvinceId>,
    ) -> (Self, Vec<ArmyId>) {
        let mut staff = Self::new(map, faction);
        let (chart, pathfinder) = (&staff.map, &mut staff.pathfinder);
        let resumed = restart::resume(chart, pathfinder, faction, view, pending, plans, beside);
        let Resumed {
            desk,
            gone,
            cut_short,
            settled,
        } = resumed;
        (staff.desk, staff.cut_short) = (desk, cut_short);
        let buffers = (&mut staff.pathfinder, &mut staff.pairs, &mut staff.costs);
        staff.desk.draw_sectors(&staff.map, buffers);
        // 맡긴 계획이 이 틱의 것이어도 본다. 돌아와서 이동을 다음 뷰로 미룬 채 또 끊겼을 수 있다.
        let buffers = (&mut staff.pathfinder, &mut staff.pairs, &mut staff.costs);
        staff.desk.mark_uneven(&staff.map, buffers);
        // 기다리는 이동을 이 참모가 낸 것처럼 적는다. 같은 것을 또 내지 않고, 바꾸면 새로 낸다.
        let waiting = restart::marches(pending).into_iter();
        let waiting = waiting.map(|(id, (path, afresh))| {
            let sent = Sent {
                turned: false,
                path: path.to_vec(),
                afresh,
                late: false,
                number: 0,
                tick: view.tick,
                awaited: false,
                carried: false,
            };
            (id, sent)
        });
        staff.sent = waiting.collect();
        staff.note_marching(view);
        // 끊기기 전의 참모가 이 틱에 이미 정했을 수 있다. 그 결과에서 한 번 더 정하면 다른 답이 나오기도 한다. 닿지 않은 것도 달라진 땅도
        // 없으면 새로 낼 까닭이 없으므로, 다음 뷰에서 정한다. 이 참모는 아직 이동을 미루지 않으므로, 먼 데서만 달라진 것도 여기서 드러난다.
        if settled && !staff.due().is_empty() {
            staff.put_off();
        }
        (staff, gone)
    }

    /// [`Staff::begin`]과 같되, 나라의 뷰에서 맡은 것만 본다. 끊긴 사이에 군함이나 사단만 남에게 넘어간 호위는, 접속해 있을 때
    /// 넘긴 것처럼 거둔다.
    fn begin_sharing(
        map: Map,
        faction: FactionId,
        charge: &Charge,
        view: &View,
        pending: &[sim::Order],
        plans: Option<&Plans>,
        beside: Vec<ProvinceId>,
    ) -> (Self, Vec<ArmyId>) {
        let seen = charge.narrow(view);
        let (mut staff, gone) = Self::begin(map, faction, &seen, pending, plans, beside);
        let Some(plans) = plans else {
            return (staff, gone);
        };
        let (parted, given) = charge.parted_escorts(view, &plans.fleets.escorts);
        staff.desk.fleets.leave_escort(&given);
        if !parted.is_empty() {
            for escort in &parted {
                staff.desk.fleets.leave_escort(&escort.ships);
                staff.desk.fleets.leave_escort(&escort.troops);
            }
            let (map, pathfinder) = (&staff.map, &mut staff.pathfinder);
            let told = staff.desk.call_off_escorts(map, pathfinder, &parted);
            staff.tell_parted(told);
            staff.decided = None;
        }
        (staff, gone)
    }

    /// 새 뷰를 본다. 뷰의 프로빈스는 지도와 수가 같아야 한다.
    ///
    /// 접속해 있는 동안에는 틱마다 빠짐없이 보인다. 계산이 밀려 틱을 건너뛰어도 되지만, 그사이에 있었던 일은 앞뒤의 뷰에서
    /// 알아낼 수 있는 만큼만 따라가고, 서버에 닿지 않은 직접 명령은 사라진다.
    pub fn observe(&mut self, view: &View) {
        self.look_beside();
        let mut followed = Vec::from([self.follow(view)]);
        for partner in &mut self.partners {
            followed.push(partner.staff.follow(view));
        }
        let gone: Vec<_> = followed.iter().flat_map(|f| &f.gone).copied().collect();
        for &army in &gone {
            self.production.forget_corps(army);
        }
        // 없어진 군단의 칸은 남은 군단이 이번에 나눠 맡는다. 자리를 정한 다음에 따져야 전선 채우기가 곧 찰 칸에 사단을 만들지 않는다.
        if !gone.is_empty() {
            self.decide();
            for partner in &mut self.partners {
                partner.staff.decide();
            }
        }
        let pick = if gone.is_empty() {
            Self::observed_desk
        } else {
            Self::latest_desk
        };
        let own = match &self.decided {
            Some(decided) if !gone.is_empty() => decided,
            _ => &self.desk,
        };
        let mut out = Vec::new();
        self.production.observe(
            &self.map,
            &self.segments,
            &joined(own, &self.partners, pick),
            view,
            &mut out,
        );
        for army in gone {
            self.production.forget_given_up(army);
        }
        // 생산을 맡지 않았으면 맡은 사람의 참모가 무엇을 할지 따라 볼 뿐이고, 시키지는 않는다.
        if self.runs_works() {
            self.postings.append(&mut out);
        }
        let forbidden = self.production.seaways.forbidden();
        let troubled = self.production.supply.troubled(view, forbidden);
        let mut followed = followed.into_iter();
        if let Some(own) = followed.next() {
            self.finish(view, own.kept, &troubled);
        }
        for (partner, theirs) in self.partners.iter_mut().zip(followed) {
            partner.staff.finish(view, theirs.kept, &troubled);
            partner.staff.commands(); // 낸 것으로 치기만 한다. 진짜는 그 사람의 참모가 낸다
        }
    }

    /// 새 뷰의 전황을 책상에 옮긴다. 생산과 함대는 아직 보지 않는다.
    fn follow(&mut self, view: &View) -> Followed {
        self.partings.retain(|p| view.tick < p.tick + Parting::KEPT);
        let seen = self.seen(view);
        let view = &*seen;
        let (mut gone, mut kept) = (Vec::new(), Vec::new());
        // 해체된 군단에 정해 둔 것은 잊는다. 일을 따라가며 그 군단의 것으로 다시 적는 것(취소한 창설)까지, 다 따라간 뒤에도 한 번
        // 더 지운다.
        if self.desk.tick != Some(view.tick) {
            let held = self.held_ways(view);
            gone = self.desk.dissolved(view);
            let waiting = self.keep_those_still_there(&gone);
            if let Some(decided) = self.decided.take() {
                self.desk = decided;
            }
            self.desk.disband(&self.map);
            let joining: Vec<_> = self.joining.values().flatten().copied().collect();
            let pathfinder = &mut self.pathfinder;
            kept = self
                .desk
                .observe(&self.map, pathfinder, view, &joining, &held);
            for army in waiting {
                self.desk.leave(army);
            }
        }
        Followed { gone, kept }
    }

    /// 새 뷰를 마저 본다: 함대가 할 일을 정하고, 낸 명령이 닿았는지 본다. `troubled`는 나라의 보급이 위험한 바다다.
    fn finish(&mut self, view: &View, kept: Vec<DivisionId>, troubled: &BTreeSet<ProvinceId>) {
        let seen = self.seen(view);
        let view = &*seen;
        let (map, pathfinder) = (&self.map, &mut self.pathfinder);
        // 쫓기를 먼저 본다. 놓쳤으면 이번에 바로 제자리로 돌려보낸다.
        let pursued = self.desk.pursue(map, pathfinder, view);
        let escorted = self.desk.accompany(map, pathfinder);
        if self.desk.patrol(map, pathfinder, view, troubled) || pursued || escorted {
            self.decided = None;
        }
        self.recall(view);
        for id in kept {
            self.sent.remove(&id); // 앞에 낸 것 대신 뷰의 길이 서버의 길이다
        }
        self.note_marching(view);
    }

    // ---- 함께 맡은 나라 ----

    /// 이 참모가 보는 뷰. 여럿이 맡았으면 맡은 것만 남긴다.
    fn seen<'a>(&self, view: &'a View) -> Cow<'a, View> {
        match &self.charge {
            Some(charge) => Cow::Owned(charge.narrow(view)),
            None => Cow::Borrowed(view),
        }
    }

    /// 생산과 보급을 맡았는가.
    fn runs_works(&self) -> bool {
        self.charge.as_ref().is_none_or(|charge| charge.works)
    }

    fn observed_desk(&self) -> &Desk {
        &self.desk
    }

    /// 다음 틱에 할 일까지 정했으면 그것이다.
    fn latest_desk(&self) -> &Desk {
        self.decided.as_ref().unwrap_or(&self.desk)
    }

    /// 나라 전체의 책상.
    fn nation(&self) -> Cow<'_, Desk> {
        joined(&self.desk, &self.partners, Self::observed_desk)
    }

    /// 같은 나라를 맡은 다른 사람의 자리와, 그 사람의 계획에서 되만든 참모. 자리의 번호 순이고, 혼자면 비어 있다.
    ///
    /// 화면에 보이는 데만 쓴다. 여기에 명령을 주어도 그 사람의 참모는 모른다.
    pub fn friends(&mut self) -> impl Iterator<Item = (u32, &mut Self)> {
        let partners = self.partners.iter_mut();
        partners.map(|partner| (partner.seat, &mut partner.staff))
    }

    /// 저마다에게 나머지 사람들이 지키는 칸을 일러 준다. 혼자면 아무 일도 없다.
    fn look_beside(&mut self) {
        if self.partners.is_empty() {
            self.desk.beside.clear();
            return;
        }
        let all = self.partners.iter().map(|p| &p.staff).chain([&*self]);
        let all: Vec<Vec<_>> = all
            .map(|staff| staff.latest_desk().held().collect())
            .collect();
        let mine = self.partners.len();
        for i in 0..all.len() {
            let others = all.iter().enumerate().filter(|&(other, _)| other != i);
            let beside = others.flat_map(|(_, held)| held).copied().collect();
            let staff = if i == mine {
                &mut *self
            } else {
                &mut self.partners[i].staff
            };
            for desk in [Some(&mut staff.desk), staff.decided.as_mut()]
                .into_iter()
                .flatten()
            {
                desk.beside.clone_from(&beside);
            }
        }
    }

    /// 그 사람의 계획에서 그 사람의 참모를 되만든다. 그사이에 해체된 군단들도 돌려준다.
    fn partner(
        map: &Map,
        faction: FactionId,
        share: Share,
        view: &View,
        pending: &[sim::Order],
        beside: Vec<ProvinceId>,
    ) -> (Partner, Vec<ArmyId>) {
        let Share {
            seat,
            charge,
            plans,
        } = share;
        let (map, kept) = (map.clone(), plans.as_ref());
        let (mut staff, gone) =
            Self::begin_sharing(map, faction, &charge, view, pending, kept, beside);
        staff.charge = Some(charge);
        let partner = Partner { seat, staff, plans };
        (partner, gone)
    }

    /// 누가 무엇을 맡았는지가 지금 바뀌었다: 누가 넘겨줬거나, 이어받았거나, 새로 앉았다. `view`는 마지막으로 본 나라의 뷰이고
    /// `pending`은 접수했고 아직 적용하지 않은 나라의 명령이다.
    ///
    /// 넘어간 것은 맡던 사람의 계획에서 떼어 맡은 사람의 책상에 더한다. 전부터 맡던 것과 계속 맡는 것은 건드리지 않는다.
    /// `others`에는 같은 나라의 다른 사람이 빠짐없이 있다. 아무도 없으면 `charge`는 `None`이고 모두 이 참모의 것이다.
    pub fn share(
        &mut self,
        view: &View,
        pending: &[sim::Order],
        charge: Option<Charge>,
        others: Vec<Share>,
    ) {
        // 혼자이던 동안에는 모두 내 것이었다.
        let all = Charge {
            corps: view.armies.iter().map(|a| (a.id, a.founded)).collect(),
            works: true,
            ..Charge::default()
        };
        let before = self.charge.clone().unwrap_or_else(|| all.clone());
        let after = charge.clone().unwrap_or(all);
        let old = core::mem::take(&mut self.partners);
        let mut old: BTreeMap<u32, Partner> = old.into_iter().map(|p| (p.seat, p)).collect();
        for share in &others {
            // 처음 보는 사람이거나, 계획을 새로 받았다.
            let known = old.get(&share.seat).and_then(|p| p.staff.charge.clone());
            let charge = known.unwrap_or_default();
            let share = Share {
                charge,
                ..share.clone()
            };
            let beside = held(old.values().filter(|p| p.seat != share.seat));
            let beside = beside
                .into_iter()
                .chain(self.latest_desk().held())
                .collect();
            let (map, faction) = (&self.map, self.desk.faction);
            let (partner, _) = Self::partner(map, faction, share, view, pending, beside);
            old.insert(partner.seat, partner);
        }
        let now = |seat| others.iter().find(|s| s.seat == seat).map(|s| &s.charge);

        // 내가 넘긴 것.
        for share in &others {
            let bundle = Bundle::between(view, &before, &share.charge);
            if let Some(to) = old.get_mut(&share.seat).filter(|_| !bundle.is_empty()) {
                self.hand(&mut to.staff, &bundle);
            }
        }
        // 내가 받은 것과, 저희끼리 주고받은 것.
        let seats: Vec<_> = old.keys().copied().collect();
        for from in seats {
            let Some(mut giver) = old.remove(&from) else {
                continue;
            };
            let had = giver.staff.charge.clone().unwrap_or_default();
            let bundle = Bundle::between(view, &had, &after);
            if !bundle.is_empty() {
                giver.staff.hand(self, &bundle);
            }
            if had.works && after.works {
                let ground = (&self.map, &self.segments);
                let plans = giver.plans.as_ref();
                let marks = self.production.clone();
                self.production =
                    Production::resume(ground, &self.nation(), view, pending, plans, &[]);
                self.production.keep_marks(&marks);
            }
            for share in others.iter().filter(|s| s.seat != from) {
                let bundle = Bundle::between(view, &had, &share.charge);
                if let Some(to) = old.get_mut(&share.seat).filter(|_| !bundle.is_empty()) {
                    giver.staff.hand(&mut to.staff, &bundle);
                }
            }
            old.insert(from, giver);
        }
        old.retain(|&seat, _| now(seat).is_some());
        for partner in old.values_mut() {
            partner.staff.charge = now(partner.seat).cloned();
        }
        self.partners = old.into_values().collect();
        self.charge = charge;
    }

    /// 누가 무엇을 맡았는지의 표만 바꾼다. 다음에 볼 뷰의 것이다: 새로 생긴 군단과 사단, 소속이 바뀐 사단이 누구 것인지가 적혀 있다.
    /// 책상은 그 뷰를 보며 따라간다.
    pub fn assume(&mut self, charge: Option<Charge>, others: &[(u32, Charge)]) {
        self.charge = charge;
        for partner in &mut self.partners {
            if let Some((_, charge)) = others.iter().find(|(seat, _)| *seat == partner.seat) {
                partner.staff.charge = Some(charge.clone());
            }
        }
    }

    /// 친구가 계획을 새로 맡겼다. `view`는 마지막으로 본 나라의 뷰다.
    pub fn hear_plans(&mut self, seat: u32, plans: Plans, view: &View) {
        let Some(i) = self.partners.iter().position(|p| p.seat == seat) else {
            return;
        };
        let partner = &mut self.partners[i];
        let mut known = partner.staff.plans();
        known.wishes.clone_from(&plans.wishes);
        known.waiting.clone_from(&plans.waiting);
        known.deferred.clone_from(&plans.deferred); // 되만든 참모는 미루지 않는다
        let same = plans.since(&known) == Change::Nothing;
        if same {
            partner.plans = Some(plans);
        } else {
            let share = Share {
                seat,
                charge: partner.staff.charge.clone().unwrap_or_default(),
                plans: Some(plans),
            };
            let beside = held(self.partners.iter().filter(|p| p.seat != seat));
            let beside = beside
                .into_iter()
                .chain(self.latest_desk().held())
                .collect();
            let (map, faction) = (&self.map, self.desk.faction);
            let (partner, _) = Self::partner(map, faction, share, view, &[], beside);
            self.partners[i] = partner;
        }
        // 생산을 맡은 친구가 정한 것을 따라 본다.
        let theirs = &self.partners[i];
        if theirs.staff.runs_works()
            && let Some(plans) = &theirs.plans
            && !self.production.agrees(&plans.wishes)
        {
            let ground = (&self.map, &self.segments);
            let marks = self.production.clone();
            self.production =
                Production::resume(ground, &self.nation(), view, &[], Some(plans), &[]);
            self.production.keep_marks(&marks);
        }
        self.heed(i);
    }

    /// 친구가 제 군단에 정해 둔 것(먼저 채우기, 새 사단 받기)을 생산이 따르게 한다.
    fn heed(&mut self, partner: usize) {
        let Partner { staff, plans, .. } = &self.partners[partner];
        let corps = staff.charge.iter().flat_map(|charge| charge.corps.keys());
        let corps: Vec<_> = corps.copied().collect();
        if let Some(plans) = plans {
            self.production.follow_marks(&corps, &plans.wishes);
        }
    }

    /// 이 참모가 맡던 것을 다른 참모에게 넘긴다.
    fn hand(&mut self, to: &mut Self, bundle: &Bundle) {
        let (map, pathfinder) = (&self.map, &mut self.pathfinder);
        let (left, gone) = self.desk.hand(&mut to.desk, bundle, map, pathfinder);
        self.tell_parted(left);
        to.tell_parted(gone);
        for &id in &bundle.divisions {
            if let Some(way) = self.marching.remove(&id) {
                to.marching.insert(id, way);
            }
            if let Some(sent) = self.sent.remove(&id) {
                // 번호는 낸 참모의 것이다. 받은 쪽은 답을 듣지 못하므로 다음 뷰에서 닿았는지 본다.
                let sent = Sent {
                    number: 0,
                    awaited: false,
                    ..sent
                };
                to.sent.insert(id, sent);
            }
        }
        (self.decided, to.decided) = (None, None);
    }

    fn tell_parted(&mut self, parted: Vec<Parted>) {
        for what in parted {
            self.parted += 1;
            self.partings.push(Parting {
                number: self.parted,
                tick: self.desk.tick.unwrap_or(0),
                what,
            });
        }
    }

    /// 요즘 군단이나 사단이 다른 사람에게 넘어가며 끝난 것. 오래된 것부터다. 한동안 들어 있으므로 번호로 가려 한 번만 알린다.
    pub fn partings(&self) -> &[Parting] {
        &self.partings
    }

    /// 해체하라고 했는데 아직 뷰에 있는 군단은 걸어 둔 것을 그대로 잇는다. 서버가 거부했거나 명령이 아직 닿지 않은 것이다. 닿으면
    /// 그때의 뷰에서 없어진다. `gone`은 이 뷰에서 없어진 군단들이다.
    ///
    /// 답을 기다리는 군단들을 돌려준다. 거부되면 돌아올 것이 이 뷰를 따라가도록 잇지만, 뷰를 본 다음에는 도로 해체하기로 한
    /// 군단이다([`Desk::leave`]). 화면에는 돌아온 적이 없다.
    fn keep_those_still_there(&mut self, gone: &[ArmyId]) -> Vec<ArmyId> {
        let still = self.desk.leaving.iter().filter(|id| !gone.contains(id));
        let still: Vec<_> = still.copied().collect();
        if still.is_empty() {
            return still;
        }
        let awaited = |army: &ArmyId| self.dissolving.values().any(|a| a == army);
        let (waiting, kept): (Vec<_>, Vec<_>) = still.into_iter().partition(awaited);
        for army in kept {
            self.keep_corps(army);
        }
        for &army in &waiting {
            self.desk.keep(army);
            self.decided = None;
        }
        self.decide(); // 이 틱에 하기로 한 일도 그 군단이 있는 것으로 다시 정한다
        waiting
    }

    /// 해체하라고 한 군단을 해체하지 않는다. 걸어 둔 것이 모두 돌아온다.
    fn keep_corps(&mut self, army: ArmyId) {
        if self.desk.keep(army) {
            self.production.give_back(army);
            self.decided = None;
        }
    }

    /// 이동을 미룬 사단마다 서버에 있을 길. 틱을 건너뛴 뷰를 볼 때만 구한다: 한 틱씩 따라갈 때는 견주지 않는다.
    fn held_ways(&mut self, view: &View) -> BTreeMap<DivisionId, Vec<ProvinceId>> {
        let next = self.desk.tick.map(|tick| tick.saturating_add(1));
        if !self.defers || next.is_none_or(|next| next == view.tick) {
            return BTreeMap::new();
        }
        let deferred = self.deferred().into_iter();
        let ways = deferred.filter_map(|d| Some((d.division, self.held_way(d.division)?.to_vec())));
        ways.collect()
    }

    /// 서버가 알고 있을 길: 마지막으로 낸 것이고, 그 뒤에 낸 것이 없으면 마지막 뷰의 것이다.
    fn held_way(&self, id: DivisionId) -> Option<&[ProvinceId]> {
        let sent = self.sent.get(&id).map(|sent| &sent.path);
        let seen = || self.marching.get(&id).map(|(path, _)| path);
        Some(sent.or_else(seen)?)
    }

    fn note_marching(&mut self, view: &View) {
        let own = view
            .divisions
            .iter()
            .filter_map(|d| Some((d.id, d.own.as_ref()?)));
        self.marching = own
            .map(|(id, own)| (id, (own.path.clone(), own.progress)))
            .collect();
    }

    /// 앞서 낸 명령이 새 뷰에 닿았는지 본다. 사단이 그 길에 있지 않으면 틱에 늦어 다음 틱을 기다리고 있을 수 있다.
    ///
    /// 처음 보인 뷰에서, 내고 나서 서버가 적용하기까지 놓친 틱도 안다. 늦지 않은 접속이면 바로 다음 뷰에 보여 0이다.
    fn recall(&mut self, view: &View) {
        let mut lag = None;
        self.sent.retain(|&id, sent| {
            if sent.awaited && view.division(id).is_some() {
                sent.carried = true;
                return true;
            }
            sent.carried = false;
            let path = &sent.path;
            let applied = view.division(id).is_none_or(|d| {
                let left = d.own.as_ref().map_or(&[][..], |own| &own.path);
                let arrived = path.last().is_none_or(|&to| to == d.province);
                path.ends_with(left) && (!left.is_empty() || arrived)
            });
            if applied && !sent.late {
                let missed = view.tick.saturating_sub(sent.tick.saturating_add(1));
                lag = lag.max(Some(missed));
            }
            let forget = applied || sent.late; // 두 번 기다리지 않는다
            sent.late = true;
            !forget
        });
        // 늦어지면 바로 따르고, 빨라지면 천천히 따른다.
        if let Some(lag) = lag {
            self.desk.lag = lag.max(self.desk.lag.saturating_sub(1));
        }
    }

    /// 계획을 고친다. 받을 수 없으면 까닭을 돌려주고 계획은 그대로다.
    pub fn order(&mut self, order: &Order) -> Result<(), Refusal> {
        let for_works = matches!(
            order,
            Order::SetProduction(_)
                | Order::TakeWorks { .. }
                | Order::Rally { .. }
                | Order::ForbidWaters { .. }
        );
        if for_works && !self.runs_works() {
            return Err(Refusal::NotYourCharge);
        }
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
            Order::ForbidWaters { waters, on } => {
                if waters.iter().any(|p| p.index() >= self.map.provinces.len()) {
                    return Err(Refusal::UnknownProvince);
                }
                if waters.iter().any(|&p| !self.map.is_sea(p)) {
                    return Err(Refusal::InvalidTarget);
                }
                self.production.seaways.forbid(waters, *on);
                self.production.supply.judged = None;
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
            // 서버가 해체를 거부했다. 그사이 번호를 이어받은 다른 군단의 것이면 상관이 없다.
            &Order::Dropped(sim::Order::DissolveCorps { army }) => {
                if self.desk.named(army.id) == army {
                    self.keep_corps(army.id);
                }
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
        if let Order::Assign { divisions, to } = order {
            return self.assign(divisions, *to);
        }
        self.desk.order(&self.map, &mut self.pathfinder, order)?;
        if let &Order::DissolveCorps { army } = order {
            self.production.set_aside(army.id);
            self.postings.push(sim::Order::DissolveCorps { army });
        }
        self.decided = None;
        Ok(())
    }

    /// 사단의 소속을 바꾼다. 맡지 않은 사단은 건너뛴다. 친구의 군단에 넣은 사단은 다음 뷰부터 친구의 것이다.
    fn assign(&mut self, divisions: &[DivisionId], to: Membership) -> Result<(), Refusal> {
        let joins = |staff: &Self| match to {
            // 책상에 없는 군단은 `Desk::named`가 처음부터 있던 군단으로 여긴다. 있는 것만 견준다.
            Membership::Corps(corps) => staff.desk.armies.iter().any(|a| a.named() == corps),
            _ => false,
        };
        let given = self.partners.iter().any(|p| joins(&p.staff));
        // 군단은 나라에 아홉까지다. 책상은 제 군단만 세므로 친구의 것을 더해 본다.
        let corps = |staff: &Self| {
            let corps = staff.desk.armies.iter();
            corps.filter(|a| !a.field && !a.dissolved).count()
        };
        let all = corps(self) + self.partners.iter().map(|p| corps(&p.staff)).sum::<usize>();
        let founding = usize::try_from(self.desk.founding).unwrap_or(usize::MAX);
        if to == Membership::New && all.saturating_add(founding) >= Army::MAX_CORPS {
            return Err(Refusal::CorpsFull);
        }
        let order = Order::Assign {
            divisions: divisions.to_vec(),
            to: if given { Membership::Independent } else { to },
        };
        self.desk.order(&self.map, &mut self.pathfinder, &order)?;
        let mut divisions = divisions.to_vec();
        if self.charge.is_some() {
            divisions.retain(|&id| self.desk.find_division(id).is_some());
        }
        self.postings.push(sim::Order::Assign { divisions, to });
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
        let due = self.due();
        let mut out = core::mem::take(&mut self.postings);
        for order in &out {
            match order {
                sim::Order::Assign { divisions, .. } => {
                    self.given += 1;
                    if self.answers {
                        self.joining.insert(self.given, divisions.clone());
                    }
                }
                sim::Order::DissolveCorps { army } => {
                    self.given += 1;
                    if self.answers {
                        self.dissolving.insert(self.given, army.id);
                    }
                }
                _ => {}
            }
        }
        for (division, route, afresh) in due {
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
            self.given += 1;
            let before = self.sent.get(&division);
            let turned = before.is_some_and(|b| b.turned || b.path.first() != route.first());
            let sent = Sent {
                turned,
                path: route,
                afresh,
                late: false,
                number: self.given,
                tick: self.desk.tick.unwrap_or(0),
                awaited: self.answers,
                carried: false,
            };
            self.sent.insert(division, sent);
        }
        out
    }

    /// 미뤄 둔 이동까지 지금 모두 낸다. 판을 떠나기 전에 부르면, 없는 동안 사단들이 옛 자리가 아니라 지금의 자리로 간다.
    pub fn send_deferred(&mut self) -> Vec<sim::Order> {
        let defers = core::mem::replace(&mut self.defers, false);
        let orders = self.commands();
        self.defers = defers;
        orders
    }

    /// 미룬 이동들. 번호 순이다.
    fn deferred(&mut self) -> Vec<Deferred> {
        if !self.defers {
            return Vec::new();
        }
        let due: BTreeSet<_> = self.due().into_iter().map(|(id, ..)| id).collect();
        let desk = self.decided.as_ref().unwrap_or(&self.desk);
        let own = desk.divisions.iter();
        let own = own.filter(|d| !d.retreating && !due.contains(&d.id));
        let deferred = own.filter_map(|d| {
            let (held, route) = (self.held_way(d.id)?, desk.route(&self.map, d));
            let shared = held.iter().zip(&route).take_while(|(a, b)| a == b).count();
            // 길이의 상한에 잘린 길이면 그 끝은 맡은 자리가 아니다.
            let cut = route.len() == MAX_PATH;
            let to = if cut { d.path.back() } else { route.last() };
            (held != route).then_some(Deferred {
                division: d.id,
                from: route[..shared].last().copied()?,
                to: to.copied()?,
                held: held.last().copied()?,
            })
        });
        deferred.collect()
    }

    /// 서버의 길(`held`)로 걷게 두어도 되는가: 바라는 길과 같거나, 미루는 참모면 가까운 걸음이 같다. 한쪽이 그보다 짧으면 길이도 같아야
    /// 하므로, 끝에 가까워지면 저절로 거짓이 된다.
    fn goes_along(&self, d: &Division, held: &[ProvinceId], route: &[ProvinceId]) -> bool {
        if !self.defers {
            return held == route;
        }
        let embarks = |p: &ProvinceId| self.map.is_sea(*p);
        let at_sea = embarks(&d.location) || route.iter().take(NEAR).any(embarks);
        let near = if at_sea { NEAR_AT_SEA } else { NEAR };
        held.iter().take(near).eq(route.iter().take(near))
    }

    /// 서버가 아직 모르고 지금 알아야 할 이동과 정지: 사단, 길, 첫 걸음을 처음부터 걷게 하는가. 길이 비어 있으면 정지다. 번호 순이다.
    fn due(&mut self) -> Vec<(DivisionId, Vec<ProvinceId>, bool)> {
        self.decide();
        let desk = self.decided.as_ref().unwrap_or(&self.desk);
        let due = desk
            .divisions
            .iter()
            .filter(|d| !d.retreating)
            .filter_map(|d| {
                let (seen, progress) = self.marching.get(&d.id)?;
                let route = desk.route(&self.map, d);
                // 자리를 잃었다가 같은 쪽으로 다시 나서는 사단은 걸음을 처음부터 걷는다. 서버는 첫 칸이
                // 같으면 진행도를 이으므로 그러지 말라고 적는다.
                let sent = self.sent.get(&d.id);
                // 다른 쪽으로 가라고 낸 것이 아직 보이지 않을 때 마음을 되돌린 것이면 그러지 않는다. 그것이 먼저 닿았으면 서버가 이미 걸음을
                // 되돌렸고, 닿지 않았으면 잃은 걸음이 없다.
                let turned =
                    sent.is_some_and(|sent| sent.turned || sent.path.first() != route.first());
                let afresh = d.progress == 0
                    && *progress > 0
                    && !turned
                    && !route.is_empty()
                    && route.first() == seen.first();
                let known = match sent {
                    Some(sent) => sent.covers(self.goes_along(d, &sent.path, &route), afresh),
                    None => self.goes_along(d, seen, &route) && !afresh,
                };
                (!known).then_some((d.id, route, afresh))
            });
        due.collect()
    }

    fn decide(&mut self) {
        if self.decided.is_none() && self.desk.tick.is_some() {
            let mut desk = self.desk.clone();
            desk.disband(&self.map);
            let buffers = (&mut self.pathfinder, &mut self.pairs, &mut self.costs);
            desk.decide(&self.map, buffers);
            self.decided = Some(desk);
        }
    }

    /// 이번에 정한 이동을 거두고 다음 뷰에서 다시 정하게 한다. 화면에 보일 대기의 까닭과 구간은 그대로 쓴다.
    fn put_off(&mut self) {
        let Some(decided) = &mut self.decided else {
            return;
        };
        let decisions = decided.divisions.iter().zip(&self.desk.divisions);
        let moved = decisions.filter(|(new, old)| new.path != old.path);
        let owners = moved.filter_map(|(new, _)| army::followed(&decided.armies, new));
        decided.put_off = owners.map(|i| decided.armies[i].id).collect();
        decided.divisions.clone_from(&self.desk.divisions);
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

    /// 바다에 모이거나 거기서 기다리는 군단이 부르지 않는 사단. 번호 순이다.
    pub fn uncalled(&mut self) -> Vec<DivisionId> {
        let desk = self.latest();
        let left = desk.divisions.iter().filter(|d| desk.leaves_out(d));
        left.map(|d| d.id).collect()
    }

    /// 넘겨주며 함께 건널 군함을 잃고 다음 명령을 기다리는 사단. 번호 순이다.
    pub fn unguarded(&self) -> &[DivisionId] {
        &self.desk.fleets.unguarded
    }

    /// 화면이 그릴 사단마다의 일: 걷게 하려는 길, 쌓아 둔 목적지, 맡은 자리. 번호 순이다.
    pub fn divisions(&mut self) -> &[Division] {
        &self.latest().divisions
    }

    /// 함대. 번호 순이다.
    pub fn fleets(&self) -> &[Fleet] {
        &self.desk.fleets.list
    }

    /// 함께 건너는 군함과 사단들.
    pub fn escorts(&self) -> &[Escort] {
        &self.desk.fleets.escorts
    }

    /// 이번 뷰에 깨진 호위와 두고 간 사단.
    pub fn broken_escorts(&self) -> &[Broken] {
        &self.desk.fleets.broken
    }

    /// 마지막 뷰에 모두 내려 끝난 호위들.
    pub fn landed_escorts(&self) -> &[Landed] {
        &self.desk.fleets.landed
    }

    /// 적 군함을 쫓는 군함들.
    pub fn chases(&self) -> &[Chase] {
        &self.desk.fleets.chases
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
        self.decide();
        let desk = self.decided.as_ref().unwrap_or(&self.desk);
        // 배를 타는 데는 문턱이 없다.
        let hostile = |p: ProvinceId| !desk.ours(p) && !self.map.is_sea(p);
        desk.divisions
            .iter()
            .filter(|d| {
                d.assignment == Assignment::Recovering
                    && d.progress == 0
                    && d.next_province().is_some_and(hostile)
            })
            .map(|d| d.id)
            .collect()
    }

    /// 전선을 맡은 조직이 지금의 사단으로 꼭 지킬 항구(operations.md §5.2). 조직의 번호 순이고, 없는 조직은 뺀다.
    pub fn due_ports(&mut self) -> Vec<(ArmyId, Vec<ProvinceId>)> {
        self.decide();
        let desk = self.decided.as_ref().unwrap_or(&self.desk);
        let armies = desk.armies.iter().enumerate();
        let due = armies.map(|(i, army)| (army.id, desk.due_ports(&self.map, i)));
        due.filter(|(_, ports)| !ports.is_empty()).collect()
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

    /// 다 차지 않았는데 선 칸에 쓸 것이 없는 자기 사단과 그 까닭. 끊긴 칸에서 쉬는 사단은 온전해도 든다. 번호 순이다.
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

    /// 바다로 보급을 받아야 하는데 오는 바닷길이 모두 막힌 항구. 번호 순이다.
    pub fn shut_ports(&self) -> &[ProvinceId] {
        &self.production.supply.shut
    }

    /// 플레이어가 보급을 막은 바다. 번호 순이다.
    pub fn forbidden_waters(&self) -> &[ProvinceId] {
        self.production.seaways.forbidden()
    }

    /// 바다로 보급을 받아야 하는데 막은 바다 때문에 올 길이 없는 항구. 번호 순이다.
    pub fn severed_ports(&self) -> &[ProvinceId] {
        &self.production.supply.severed
    }

    /// 적 군함에게 맞는 바다로 한꺼번에 보내려고 모으고 있는 항구와, 거기서 받을 항구. 번호 순이다.
    pub fn gathering_ports(&self) -> &[(ProvinceId, ProvinceId)] {
        &self.production.supply.gathering
    }

    /// 받을 수 있는 만큼 받지 못하는 일과 그 까닭. 번호 순이다.
    pub fn lacking_works(&self) -> &[(WorkId, Lack)] {
        &self.production.supply.works
    }

    /// 플레이어가 취소해 이 줄이 다시 시키지 않는 것의 수.
    pub fn given_up(&self, line: Line) -> usize {
        self.production.given_up(line)
    }

    /// 서버에 맡겨 둘 계획. 다시 접속하면 [`Staff::restart`]가 여기서 이어 간다. 이번에 정한 것까지 들어 있으므로
    /// [`Staff::commands`]보다 먼저 불러도 된다.
    pub fn plans(&mut self) -> Plans {
        let due = self.due().into_iter().map(|(id, route, _)| (id, route));
        let due: BTreeMap<_, _> = due.collect();
        let mut wishes = self.production.wishes();
        if let Some(charge) = &self.charge {
            wishes.keep_to(charge, &self.map);
        }
        // 해체하라고 한 군단에 걸어 둔 것은 서버가 해체할 때까지 맡겨 둔다. 거부된 것을 듣기 전에 끊겨도 돌아온다.
        let mut desk = Cow::Borrowed(self.decided.as_ref().unwrap_or(&self.desk));
        for &id in &self.desk.leaving {
            let kept = army::find(&self.desk.armies, id).map(|i| &self.desk.armies[i]);
            let at = army::find(&desk.armies, id);
            if let (Some(at), Some(kept)) = (at, kept) {
                desk.to_mut().armies[at].clone_from(kept);
            }
        }
        let mut plans = Plans::of(&desk, wishes);
        // 이 틱에 이미 낸 것과 곧 낼 것.
        let waiting = self.desk.divisions.iter().filter_map(|d| {
            let end = |path: &Vec<ProvinceId>| path.last().copied().unwrap_or(d.location);
            let last = self.sent.get(&d.id);
            let sent = last.map(|sent| end(&sent.path));
            // 곧 낼 것이 없으면 앞서 낸 것이 마지막이다. 그 앞의 것은 적지 않는다. 대개 이미 닿았거나 덮였지만, 뷰를 늦게 읽는
            // 동안 둘을 이어 내고 뒤의 것만 잃었으면 앞의 것이 닿은 것을 알아보지 못한다.
            let (to, before) = match due.get(&d.id) {
                Some(route) => (end(route), sent),
                None => (sent.filter(|_| last.is_some_and(|sent| !sent.late))?, None),
            };
            let seen = end(&self.marching.get(&d.id)?.0);
            let elsewhere = |at: &ProvinceId| *at != to;
            let (seen, before) = (Some(seen).filter(elsewhere), before.filter(elsewhere));
            (seen.is_some() || before.is_some()).then_some(Waiting {
                division: d.id,
                seen,
                before,
            })
        });
        plans.waiting = waiting.collect();
        plans.deferred = self.deferred();
        plans
    }

    /// 새로 시작할 때, 직접 보낸 곳까지 잇지 못한 사단. 명령이 닿지 않았거나 그사이에 공격이 깨진 것이고, 서버에 남은 길까지만
    /// 간다. 번호 순이다.
    pub fn cut_short(&self) -> &[DivisionId] {
        &self.cut_short
    }
}
