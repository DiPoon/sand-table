//! 시킨 일을 뷰에서 따라간다: 무엇이 생겼고, 끝났고, 플레이어가 무엇에 손댔는가.
//!
//! 서버는 일을 누가 시켰는지 모른다. 그래서 시킨 것과 새로 생긴 일의 내용을 견줘 목록의 일을 알아본다.
//! 플레이어가 멈추거나, 목표를 올리거나, 멈춰 둔 것을 다시 하게 한 일은 그때부터 플레이어의 것이다.

use alloc::vec::Vec;

use sim::{Claimant, FactionId, Job, Order, ProvinceId, Work, WorkId};
use view::{RailView, View};

use super::{AutoWork, FullRail, GivenUp, Held, JUDGE_EVERY, Production, Stage, Task};
use crate::map::Map;

pub(super) fn find_work(view: &View, id: WorkId) -> Option<&Work> {
    view.faction.works.iter().find(|w| w.id == id)
}

pub(super) fn find_rail(view: &View, a: ProvinceId, b: ProvinceId) -> Option<&RailView> {
    let index = view.rails.binary_search_by_key(&(a, b), |r| (r.a, r.b));
    index.ok().map(|i| &view.rails[i])
}

impl Production {
    /// `elapsed`는 지난 뷰와의 사이(틱)다.
    pub(super) fn follow(
        &mut self,
        map: &Map,
        faction: FactionId,
        view: &View,
        elapsed: u64,
        out: &mut Vec<Order>,
    ) {
        self.meet(view);
        self.track_holds(view);
        let mut touched = Vec::new();
        let (held, given_up) = (&self.held, &mut self.given_up);
        self.own.retain_mut(|own| {
            let Some(work) = find_work(view, own.id) else {
                if let Some(what) = cancelled(map, faction, view, own, elapsed)
                    && !given_up.contains(&what)
                {
                    given_up.push(what);
                }
                return false;
            };
            if let Job::Raise { progress, .. } = work.job {
                own.progress = progress;
            }
            let hold = held.iter().find(|h| h.id == own.id).map(|h| h.stage);
            let by_hand = !own.task.is(&work.job)
                || (work.paused && hold.is_none())
                || hold == Some(Stage::Freed);
            if by_hand {
                touched.push(own.id);
            }
            !by_hand
        });
        for id in touched {
            self.release(id, view.tick, out);
        }
        // 거두라고 시킨 자리가 없어졌거나, 거부된 것이다.
        let placed = |id| view.faction.order.contains(&Claimant::Work(id));
        self.released
            .retain(|&(id, tick)| placed(id) && view.tick < tick + JUDGE_EVERY);
    }

    /// 새로 생긴 일에서 시킨 것을 찾는다.
    fn meet(&mut self, view: &View) {
        for work in view.faction.works.iter().filter(|w| w.id > self.last_work) {
            let asked = self.asked.iter().position(|a| a.task.is(&work.job));
            if let Some(index) = asked {
                let asked = self.asked.remove(index);
                self.own.push(AutoWork {
                    id: work.id,
                    line: asked.line,
                    task: asked.task,
                    progress: 0,
                });
            }
        }
        let newest = view.faction.works.last().map(|w| w.id);
        self.last_work = self.last_work.max(newest.unwrap_or(WorkId(0)));
        self.asked.retain(|a| view.tick < a.tick + JUDGE_EVERY);
    }

    /// 멈추고 다시 하게 한 것이 서버에 닿았는지 본다.
    fn track_holds(&mut self, view: &View) {
        let late = |tick: u64| view.tick >= tick + JUDGE_EVERY;
        self.held.retain_mut(|held| {
            let Some(work) = find_work(view, held.id) else {
                return false;
            };
            match held.stage {
                Stage::Pausing(_) if work.paused => held.stage = Stage::Paused,
                Stage::Pausing(tick) => return !late(tick),
                Stage::Paused if !work.paused => held.stage = Stage::Freed,
                Stage::Resuming(_) if !work.paused => return false,
                Stage::Resuming(tick) if late(tick) => held.stage = Stage::Paused,
                // 플레이어가 다시 멈췄다. 이제 재고와 상관없이 멈춰 있다.
                Stage::Freed if work.paused => return false,
                Stage::Paused | Stage::Resuming(_) | Stage::Freed => {}
            }
            true
        });
    }

    /// 플레이어의 조작: 이 일들을 플레이어의 것으로 한다. 멈춰 두었으면 다시 하게 한다.
    pub(crate) fn take_over(&mut self, works: &[WorkId], out: &mut Vec<Order>) {
        let tick = self.seen.unwrap_or(0);
        for &id in works {
            if let Some(index) = self.auto(id) {
                self.own.remove(index);
                self.release(id, tick, out);
            }
            if let Some(held) = self.held.iter_mut().find(|h| h.id == id) {
                held.stage = Stage::Freed;
                out.push(Order::PauseWorks {
                    works: Vec::from([id]),
                    paused: false,
                });
            }
        }
    }

    /// 줄이 준 자리를 거둬, 직접 시킨 일의 자리에서 받게 한다.
    fn release(&mut self, id: WorkId, tick: u64, out: &mut Vec<Order>) {
        self.released.push((id, tick));
        out.push(Order::ResetPriority {
            who: Some(Claimant::Work(id)),
        });
    }

    /// 한도까지 찬 철도가 언제부터 차 있었는지 적는다. 우리가 양 끝을 쥔 것만 보인다.
    pub(super) fn time_rails(&mut self, map: &Map, view: &View) {
        let mut before = core::mem::take(&mut self.full).into_iter().peekable();
        for rail in &view.rails {
            let Some(flow) = rail.flow.filter(|_| rail.level > 0) else {
                continue;
            };
            // 서버는 흐름을 정수로 옮기며 몇 단위를 내린다.
            if flow.abs() < Map::at_level(&map.economy.rail_capacity, rail.level) - 50 {
                continue;
            }
            let key = (rail.a, rail.b);
            while before.next_if(|f| (f.a, f.b) < key).is_some() {}
            let known = before.next_if(|f| (f.a, f.b) == key);
            self.full.push(known.unwrap_or(FullRail {
                a: rail.a,
                b: rail.b,
                since: view.tick,
            }));
        }
    }

    /// 목록이 멈춰 둔 일.
    pub(crate) fn held(&self) -> impl Iterator<Item = &Held> {
        self.held.iter().filter(|h| h.stage != Stage::Freed)
    }
}

/// 뷰에서 없어진 일이 플레이어가 취소한 것이면, 다시 시키지 않을 것. 다 됐거나 땅을 잃은 것이면 없다.
fn cancelled(
    map: &Map,
    faction: FactionId,
    view: &View,
    own: &AutoWork,
    elapsed: u64,
) -> Option<GivenUp> {
    let province = |p: ProvinceId| &view.provinces[p.index()];
    let ours = |p| province(p).controller == Some(faction);
    match own.task {
        Task::Factory { at, level } => {
            (ours(at) && province(at).factory < level).then_some(GivenUp::Factory(at))
        }
        Task::Rail { a, b, level } => {
            let now = find_rail(view, a, b).map_or(0, |r| r.level);
            (ours(a) && ours(b) && now < level).then_some(GivenUp::Rail(a, b))
        }
        Task::Raise {
            at,
            unit_type,
            corps,
        } => {
            // 그사이에 다 받을 수 있었으면 다 만든 것으로 본다. 사단은 나온 뒤에 어디로든 간다.
            let unit = map.unit_type(unit_type);
            let most = unit
                .raise_pace
                .saturating_mul(i64::try_from(elapsed).unwrap_or(i64::MAX));
            let left = unit.raise_cost - own.progress;
            (ours(at) && left > most).then_some(GivenUp::Corps(own.line, corps))
        }
    }
}
