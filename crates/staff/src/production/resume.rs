//! 다시 접속했을 때: 맡겨 둘 것을 꺼내고([`Production::wishes`]), 맡아 둔 것과 뷰와 기다리는 명령에서 되살린다
//! ([`Production::resume`]).
//!
//! 플레이어가 정한 것만 맡긴다. 무엇을 시켰고 무엇을 멈춰 뒀는지는 일과 명령의 표지에서 읽는다([`sim::ByList`]).

use alloc::vec::Vec;

use sim::{ArmyId, Order, ProvinceId, WorkId};
use view::View;

use super::follow::{find_work, tasks};
use super::overseas::{Phase, Water};
use super::{
    Asked, AskedSend, Cause, GivenUp, Held, Line, Production, ProductionList, Progress, Receiver,
    RefusedLink, RefusedRelief, Stage, Task, TheirWork,
};
use crate::charge::Charge;
use crate::desk::Desk;
use crate::map::Map;
use crate::plans::Plans;
use crate::supply::Segments;

/// 자동 생산과 보급에 플레이어가 정한 것.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Wishes {
    pub list: ProductionList,
    pub engaged: bool,
    /// 새 사단을 받게 한 군단. 번호 순이다.
    pub receivers: Vec<ArmyId>,
    pub given_up: Vec<GivenUp>,
    pub refused: Vec<RefusedLink>,
    pub unrelieved: Vec<RefusedRelief>,
    /// 취소하라고 냈고 아직 뷰에서 없어지지 않은 일.
    pub cancelled: Vec<Cancelled>,
    pub rally: Vec<ProvinceId>,
    pub favored: Vec<ArmyId>,
    /// 보급을 막은 바다. 번호 순이다.
    pub forbidden: Vec<ProvinceId>,
    /// 보급을 많이 잃어 쉬고 있는 곳. 번호 순이다.
    pub shut: Vec<ShutWater>,
    /// 보내려던 길에 적 군함이 보여 보내지 못한 바다([`Supply::barred`](super::supply::Supply::barred)). 번호 순이다. 보내지 않은 길은
    /// 뷰에 없다: 맡기지 않으면 보급을 다시 따질 때까지, 거기를 지키러 나가던 함대가 돌아선다.
    pub barred: Vec<ProvinceId>,
    /// 마지막으로 시험 삼아 보낸 것을 잃은 틱.
    pub failed: Option<u64>,
}

/// 지난 하루에 보급을 잃었거나, 많이 잃어 쉬고 있는 바다 칸([`Water`]). 정한 것은 아니지만 뷰에 없다: 맡기지 않으면 다시 접속할 때마다 막힌
/// 바다에 처음부터 다시 잃는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ShutWater {
    pub at: ProvinceId,
    pub phase: Phase,
    pub since: u64,
}

/// 플레이어가 취소하라고 낸 일. 돌아왔을 때 일이 없어졌으면, 무엇을 취소한 것인지 여기서 안다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Cancelled {
    pub id: WorkId,
    pub task: Task,
    /// 목록이 시킨 것이면 시킨 줄.
    pub from: Option<Line>,
    /// 목록이 시킨 철도면 무엇을 이으려던 것인가. 표지([`sim::ByList::aim`])와 같다.
    pub aim: [Option<ProvinceId>; 2],
    /// 마지막으로 본 창설의 진행량.
    pub progress: i64,
}

impl Wishes {
    /// 여럿이 맡은 나라에서 이 사람이 맡길 것만 남긴다: 제 군단에 정해 둔 것과, 생산을 맡았으면 생산의 것.
    pub(crate) fn keep_to(&mut self, charge: &Charge, map: &Map) {
        let mine = |army: &ArmyId| charge.corps.contains_key(army);
        self.receivers.retain(mine);
        self.favored.retain(mine);
        if !charge.works {
            *self = Self {
                receivers: core::mem::take(&mut self.receivers),
                favored: core::mem::take(&mut self.favored),
                ..Production::new(map).wishes()
            };
        }
    }
}

impl Production {
    /// 이 군단들에 정해 둔 것을 `wishes`에 적힌 대로 고친다. 다른 군단의 것은 그대로다.
    pub(crate) fn follow_marks(&mut self, corps: &[ArmyId], wishes: &Wishes) {
        for &army in corps {
            let receives = wishes.receivers.contains(&army);
            if receives != self.receivers.iter().any(|r| r.army == army) {
                self.receive(army, receives);
            }
            let favored = wishes.favored.contains(&army);
            if favored != self.supply.favored.contains(&army) {
                self.supply.favor(army, favored);
            }
        }
    }

    /// `wishes`에 적힌 군단의 표시를 더한다.
    pub(crate) fn mark(&mut self, wishes: &Wishes) {
        let marked = wishes.receivers.iter().chain(&wishes.favored);
        let marked: Vec<_> = marked.copied().collect();
        self.follow_marks(&marked, wishes);
    }

    /// 새로 시작한 생산에, 앞의 것이 알던 군단의 표시를 모두 옮긴다.
    pub(crate) fn keep_marks(&mut self, before: &Self) {
        self.receivers.clone_from(&before.receivers);
        self.supply.favored.clone_from(&before.supply.favored);
    }

    /// 생산을 맡은 친구가 정한 것이 이미 여기 있는 것과 같은가. 군단의 표시와, 저절로 달라지는 것은 견주지 않는다.
    pub(crate) fn agrees(&self, wishes: &Wishes) -> bool {
        let own = self.wishes();
        let ids = |wishes: &Wishes| -> Vec<_> { wishes.cancelled.iter().map(|c| c.id).collect() };
        let decided = |w: &Wishes| {
            let given_up = (w.given_up.clone(), w.refused.clone(), w.unrelieved.clone());
            let places = (w.rally.clone(), w.forbidden.clone());
            (w.list.clone(), w.engaged, given_up, places, ids(w))
        };
        decided(&own) == decided(wishes)
    }

    /// 맡겨 둘 것. 해체하라고 한 군단에 정해 둔 것도 든다.
    pub(crate) fn wishes(&self) -> Wishes {
        if let Some(aside) = self.aside.first() {
            let mut whole = self.clone();
            whole.give_back(aside.army);
            return whole.wishes();
        }
        let cancelled = self.cancelled.iter().filter_map(|&(id, _)| {
            let own = self.auto(id).map(|index| &self.own[index]);
            let own = own.map(|own| (own.task, Some(own.line), own.progress));
            let their = self.theirs.iter().find(|t| t.id == id);
            let their = || their.map(|t| (t.task, t.from, t.progress));
            let (task, from, progress) = own.or_else(their)?;
            Some(Cancelled {
                id,
                task,
                from,
                aim: from.map_or([None; 2], |line| self.aim(line, task)),
                progress,
            })
        });
        let waters = self.supply.waters.iter();
        let shut = waters.map(|(&at, water)| ShutWater {
            at,
            phase: water.phase,
            since: water.since,
        });
        Wishes {
            list: self.list.clone(),
            engaged: self.engaged,
            receivers: self.receivers.iter().map(|r| r.army).collect(),
            given_up: self.given_up.clone(),
            refused: self.refused.clone(),
            unrelieved: self.unrelieved.clone(),
            cancelled: cancelled.collect(),
            rally: self.supply.rally.clone(),
            favored: self.supply.favored.clone(),
            forbidden: self.seaways.forbidden().to_vec(),
            shut: shut.collect(),
            barred: self.supply.barred.iter().copied().collect(),
            failed: self.supply.failed,
        }
    }

    /// 다시 접속했다. 돌아온 뷰와 `pending`(접수됐고 아직 적용되지 않은 명령)에서 이어 간다. `gone`은 그사이에 해체된 군단들이다.
    ///
    /// 이 뷰로는 아무것도 시키지 않는다. `pending`이 적용되면 어떻게 될지 모르므로, 이미 시킨 것을 또 시킬 수 있다. 다음 틱의
    /// 뷰에서 바로 따진다. 멈춘 판에서는 그 틱이 오래 오지 않으므로, 줄과 칸이 어떤 형편인지만 미리 따져 보인다.
    pub(crate) fn resume(
        (map, segments): (&Map, &Segments),
        desk: &Desk,
        view: &View,
        pending: &[Order],
        plans: Option<&Plans>,
        gone: &[ArmyId],
    ) -> Self {
        let mut production = Self::new(map);
        if let Some(plans) = plans {
            production.take(&plans.wishes);
            // 판이 계획보다 앞으로 되돌아갔으면 그때부터 쉰 것으로 친다.
            for &ShutWater { at, phase, since } in &plans.wishes.shut {
                let water = Water::new(phase, since.min(view.tick));
                production.supply.waters.insert(at, water);
            }
            production.supply.failed = plans.wishes.failed.map(|t| t.min(view.tick));
        }
        production.follow(map, desk.faction, view, 0);
        production.supply.follow(map, desk.faction, view);
        production.seen = Some(view.tick);
        // 서버가 죽었다 살아나 판이 계획보다 앞으로 되돌아갔으면, 보이지 않는 일은 없어진 것이 아니라 아직 시키지 않은 것이다.
        if let Some(plans) = plans
            && let Some(elapsed) = view.tick.checked_sub(plans.tick)
        {
            for work in &plans.wishes.cancelled {
                production.settle_cancel(map, desk, view, work, elapsed);
            }
        }
        for order in pending {
            production.expect(view, order);
        }
        for &army in gone {
            production.forget_corps(army);
        }
        production.preview(map, segments, desk, view);
        production.measure(view);
        production
    }

    /// 사본에서 따져 보고 화면에 보일 것만 옮긴다. 시키기로 한 것은 버린다.
    fn preview(&mut self, map: &Map, segments: &Segments, desk: &Desk, view: &View) {
        let mut trial = self.clone();
        trial.weigh(map, segments, desk, view, &mut Vec::new());
        self.standings = trial.standings;
        self.receivers = trial.receivers;
        let (mine, theirs) = (&mut self.supply, trial.supply);
        (mine.queued, mine.pent, mine.saving) = (theirs.queued, theirs.pent, theirs.saving);
        (mine.walled, mine.unpaid) = (theirs.walled, theirs.unpaid);
        (mine.shut, mine.severed) = (theirs.shut, theirs.severed);
        mine.gathering = theirs.gathering;
        (mine.divisions, mine.works) = (theirs.divisions, theirs.works);
    }

    fn take(&mut self, wishes: &Wishes) {
        let Wishes {
            list,
            engaged,
            receivers,
            given_up,
            refused,
            unrelieved,
            cancelled: _, // 뷰를 본 다음에 가린다
            rally,
            favored,
            forbidden,
            shut: _, // 틱을 뷰에 맞춰 넣는다
            barred,
            failed: _, // 틱을 뷰에 맞춰 넣는다
        } = wishes;
        self.list.clone_from(list);
        self.engaged = *engaged;
        let receiver = |&army: &ArmyId| Receiver {
            army,
            progress: Progress::Off,
        };
        self.receivers = receivers.iter().map(receiver).collect();
        self.given_up.clone_from(given_up);
        self.refused.clone_from(refused);
        self.unrelieved.clone_from(unrelieved);
        self.supply.rally.clone_from(rally);
        self.supply.favored.clone_from(favored);
        self.supply.barred = barred.iter().copied().collect();
        self.seaways.forbid(forbidden, true);
    }

    /// 취소하라고 냈던 일이 보이지 않으면, 다 된 것인지 취소된 것인지 가려 다시 시키지 않는다. 가릴 수 없으면 취소된 것으로 본다.
    ///
    /// 아직 보이는 일이면 할 것이 없다. 취소가 기다리고 있으면 [`Production::expect`]가 적고, 아니면 닿지 않은 것이다.
    fn settle_cancel(
        &mut self,
        map: &Map,
        desk: &Desk,
        view: &View,
        work: &Cancelled,
        elapsed: u64,
    ) {
        if find_work(view, work.id).is_some() {
            return;
        }
        if let (Some(line), Task::Rail { a, b, .. }) = (work.from, work.task) {
            self.note_aim((a, b), line, work.aim);
        }
        self.theirs.push(TheirWork {
            id: work.id,
            task: work.task,
            progress: work.progress,
            from: work.from,
            withdrawn: false,
        });
        self.cancelled.push((work.id, true));
        self.follow(map, desk.faction, view, elapsed);
    }

    /// 기다리는 명령 하나를, 이 참모가 낸 것처럼 적는다.
    fn expect(&mut self, view: &View, order: &Order) {
        let tick = view.tick;
        match order {
            Order::Build { by: Some(by), .. }
            | Order::BuildRail { by: Some(by), .. }
            | Order::Raise { by: Some(by), .. } => {
                let Some(line) = Line::of_mark(by.mark) else {
                    return;
                };
                let asked = tasks(order).into_iter();
                self.asked
                    .extend(asked.map(|task| Asked { line, task, tick }));
            }
            // 멈춰 둔 것을 이으라는 것이면 적을 것이 없다: 다음 뷰에서는 풀려 있다.
            Order::PauseWorks {
                works,
                paused: true,
                by: Some(by),
            } => {
                let Some(cause) = Cause::of_mark(by.mark) else {
                    return;
                };
                for &id in works {
                    self.expect_pause(id, cause, tick);
                }
            }
            Order::CancelWorks { works, by } => {
                for &id in works.iter().filter(|&&id| find_work(view, id).is_some()) {
                    match by {
                        None => self.cancelled.push((id, true)),
                        Some(_) => {
                            if let Some(index) = self.auto(id) {
                                self.own[index].withdrawn = Some(tick);
                            }
                        }
                    }
                }
            }
            Order::Send { path, amount } => self.supply.asked.push(AskedSend {
                path: path.clone(),
                amount: *amount,
                tick,
            }),
            _ => {}
        }
    }

    /// 목록이 이 일을 멈추라고 냈다.
    fn expect_pause(&mut self, id: WorkId, cause: Cause, tick: u64) {
        if let Err(at) = self.held.binary_search_by_key(&id, |h| h.id) {
            let stage = Stage::Pausing(tick);
            self.held.insert(at, Held { id, stage, cause });
        }
    }
}
