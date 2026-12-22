//! 시킨 일을 뷰에서 따라간다: 무엇이 생겼고, 끝났고, 플레이어가 무엇에 손댔는가.
//!
//! 서버는 일을 누가 시켰는지 모른다. 그래서 시킨 것과 새로 생긴 일의 내용을 견줘 목록의 일을 알아본다.
//! 플레이어가 멈추거나, 목표를 올리거나, 멈춰 둔 것을 다시 하게 한 일은 그때부터 플레이어의 것이다.

use alloc::vec;
use alloc::vec::Vec;

use sim::{Build, FactionId, Job, Order, ProvinceId, Structure, Work, WorkId};
use view::{RailView, View};

use super::{
    AutoWork, Cause, Doubt, GivenUp, Held, LATE, Line, Production, Stage, Task, TheirWork,
};
use crate::map::Map;
use crate::order::CancelStage;

pub(super) fn find_work(view: &View, id: WorkId) -> Option<&Work> {
    view.faction.works.iter().find(|w| w.id == id)
}

pub(super) fn find_rail(view: &View, a: ProvinceId, b: ProvinceId) -> Option<&RailView> {
    let index = view.rails.binary_search_by_key(&(a, b), |r| (r.a, r.b));
    index.ok().map(|i| &view.rails[i])
}

impl Production {
    /// `elapsed`는 지난 뷰와의 사이(틱)다.
    pub(super) fn follow(&mut self, map: &Map, faction: FactionId, view: &View, elapsed: u64) {
        self.meet(view);
        self.track_holds(view);
        let told = self.cancelled.clone();
        let gone = Gone {
            map,
            faction,
            view,
            elapsed,
            told: &told,
        };
        let (mut touched, mut given_up) = (Vec::new(), Vec::new());
        let held = &self.held;
        self.own.retain_mut(|own| {
            let Some(work) = find_work(view, own.id) else {
                let why = gone.why(own.id, own.task, own.progress);
                if own.withdrawn.is_none() && why != Why::Done {
                    given_up.push((GivenUp::of(own.task, own.line), why));
                }
                return false;
            };
            own.progress = progress(&work.job);
            own.task = left_by_its_corps(own.task, &work.job);
            // 보지 못한 동안은 세지 않는다.
            own.fed = own.fed.saturating_add(elapsed.saturating_sub(1));
            // 위의 줄을 기다리느라 멈춘 동안은 받지 못한 것으로 센다: 하루가 지나면 자리를 비켜 준다.
            let turn = held
                .iter()
                .any(|h| h.id == own.id && h.cause == Cause::Turn);
            if work.received > 0 || (work.paused() && !turn) {
                own.fed = view.tick;
            }
            // 거두라고 시킨 것이 닿지 않았으면 하던 대로 한다.
            own.withdrawn = own
                .withdrawn
                .filter(|&tick| view.tick < tick.saturating_add(LATE));
            let hold = held.iter().find(|h| h.id == own.id).map(|h| h.stage);
            let by_hand = !own.task.is(&work.job)
                || (work.paused() && hold.is_none())
                || hold == Some(Stage::Freed);
            if by_hand {
                touched.push((own.id, own.line));
            }
            !by_hand
        });
        let before = core::mem::take(&mut self.theirs);
        for their in &before {
            if their.withdrawn || find_work(view, their.id).is_some() {
                continue;
            }
            let why = gone.why(their.id, their.task, their.progress);
            if why != Why::Done {
                let what = match their.from {
                    Some(line) => Vec::from([GivenUp::of(their.task, line)]),
                    None => self.would_replace(map, view, their.task),
                };
                given_up.extend(what.into_iter().map(|what| (what, why)));
            }
        }
        for work in &view.faction.works {
            if let Some(task) = Task::of(&work.job).filter(|_| self.auto(work.id).is_none()) {
                let known = before.iter().find(|t| t.id == work.id);
                let just = touched.iter().find(|t| t.0 == work.id);
                self.theirs.push(TheirWork {
                    id: work.id,
                    task,
                    progress: progress(&work.job),
                    from: known.and_then(|t| t.from).or(just.map(|t| t.1)),
                    withdrawn: known.is_some_and(|t| t.withdrawn),
                });
            }
        }
        let razed = view.faction.works.iter().flat_map(|w| razed(&w.job));
        given_up.extend(razed.map(|what| (what, Why::Cancelled)));
        self.cancelled.retain(|c| find_work(view, c.0).is_some());
        for (what, why) in given_up {
            // 허브 잇기의 변이면 그 길을 통째로 잇지 않는다.
            if let GivenUp::Rail(Line::Connect, a, b) = what
                && self.joining.iter().any(|(edge, _)| *edge == (a, b))
            {
                self.refuse(view, (a, b));
                continue;
            }
            // 막힌 철도를 푸는 변이면 그 길이 더 나르려던 허브로는 더 나르지 않는다.
            if let GivenUp::Rail(Line::Rails, a, b) = what
                && self.refuse_relief((a, b))
            {
                continue;
            }
            if !self.given_up.contains(&what) {
                self.given_up.push(what);
                if let Why::Told(id, false) = why {
                    let gone = view.tick;
                    self.doubts.push(Doubt { id, gone, what });
                }
            }
        }
    }

    /// 플레이어가 취소한 제 일을, 켜 둔 줄이 똑같이 시킬 수 있으면 그 줄이 건너뛸 것.
    fn would_replace(&self, map: &Map, view: &View, task: Task) -> Vec<GivenUp> {
        let lines: &[Line] = match task {
            Task::Factory { .. } => &[Line::Factories],
            Task::Rail { a, b, .. } if find_rail(view, a, b).is_none_or(|r| r.level == 0) => {
                &[Line::Connect, Line::Rails]
            }
            Task::Rail { .. } => &[Line::Rails],
            Task::Raise { .. } => &[Line::Front, Line::Raise],
        };
        let same = |line: &&Line| match task {
            Task::Raise { unit_type, .. } if **line == Line::Front => unit_type == map.garrison(),
            Task::Raise { unit_type, .. } => unit_type == self.list.raise,
            _ => true,
        };
        let on = lines.iter().filter(|&&line| self.list.on(line));
        on.filter(same)
            .map(|&line| GivenUp::of(task, line))
            .collect()
    }

    /// 새로 생긴 일에서 시킨 것을 찾는다.
    fn meet(&mut self, view: &View) {
        // 시킨 뒤에 해체된 군단: 그 군단에 넣으라고 시킨 창설은 군단 없이 접수된다. 같은 번호로 새로 생긴 군단은 시킨 틱보다 뒤에
        // 생겼다.
        let gone = |asked: &super::Asked| match asked.task {
            Task::Raise {
                corps: Some(army), ..
            } => !view
                .armies
                .iter()
                .any(|a| a.id == army && a.founded <= asked.tick),
            _ => false,
        };
        // 기한이 지난 것은 거부됐다. 그 뒤에 보이는 똑같은 일은 플레이어의 것이다.
        self.asked
            .retain(|a| view.tick < a.tick.saturating_add(LATE));
        for work in view.faction.works.iter().filter(|w| w.id > self.last_work) {
            // 해체된 군단의 것은 군단 없이 남은 일하고만 잇는다. 같은 번호의 군단에 넣는 일은 새 군단의 것이다.
            let fits = |a: &super::Asked| {
                let left = left_by_its_corps(a.task, &work.job);
                left.is(&work.job) && (left != a.task) == gone(a)
            };
            let asked = self.asked.iter().position(fits);
            if let Some(index) = asked {
                let asked = self.asked.remove(index);
                self.own.push(AutoWork {
                    id: work.id,
                    line: asked.line,
                    task: asked.task,
                    progress: 0,
                    fed: view.tick,
                    ahead: None,
                    withdrawn: None,
                });
            }
        }
        let newest = view.faction.works.last().map(|w| w.id);
        self.last_work = self.last_work.max(newest.unwrap_or(WorkId(0)));
    }

    /// 멈추고 다시 하게 한 것이 서버에 닿았는지 본다.
    fn track_holds(&mut self, view: &View) {
        let late = |tick: u64| view.tick >= tick.saturating_add(LATE);
        self.held.retain_mut(|held| {
            let Some(work) = find_work(view, held.id) else {
                return false;
            };
            match held.stage {
                Stage::Pausing(_) if work.paused() => held.stage = Stage::Paused,
                Stage::Pausing(tick) => return !late(tick),
                Stage::Paused if !work.paused() => held.stage = Stage::Freed,
                Stage::Resuming(_) if !work.paused() => return false,
                Stage::Resuming(tick) if late(tick) => held.stage = Stage::Paused,
                // 플레이어가 다시 멈췄다. 이제 재고와 상관없이 멈춰 있다.
                Stage::Freed if work.paused() => return false,
                Stage::Paused | Stage::Resuming(_) | Stage::Freed => {}
            }
            true
        });
    }

    /// 플레이어의 조작: 이 일들을 플레이어의 것으로 한다. 멈춰 두었으면 다시 하게 한다.
    pub(crate) fn take_over(&mut self, works: &[WorkId], out: &mut Vec<Order>) {
        for &id in works {
            if let Some(index) = self.auto(id) {
                // 다음 뷰가 오기 전에 취소해도 알아보게 바로 옮겨 적는다.
                let own = self.own.remove(index);
                self.theirs.push(TheirWork {
                    id,
                    task: own.task,
                    progress: own.progress,
                    from: Some(own.line),
                    withdrawn: own.withdrawn.is_some(),
                });
            }
            if let Some(held) = self.held.iter_mut().find(|h| h.id == id) {
                held.stage = Stage::Freed;
                out.push(Order::PauseWorks {
                    works: Vec::from([id]),
                    paused: false,
                    by: None,
                });
            }
        }
    }

    /// 플레이어가 일을 취소하라고 냈거나, 그 답이 왔다.
    ///
    /// 답보다 먼저 없어진 일은 일단 취소한 것으로 본다. 접수한 명령을 적용하기 전에 없어졌거나 거부됐으면 그 일은 다 된
    /// 것이었으므로 되돌린다.
    ///
    /// 같은 취소가 거듭 나갈 수 있다. 하나가 접수되면 나머지는 거부되므로, 접수됐다고 들은 것은 무엇이 더 와도 그대로다.
    pub(crate) fn hear_cancel(&mut self, works: &[WorkId], stage: CancelStage) {
        let of = |id: &WorkId| works.contains(id);
        let applied = match stage {
            CancelStage::Sent => {
                self.note_cancel(works, false);
                return;
            }
            CancelStage::Accepted(tick) => {
                self.note_cancel(works, true);
                tick
            }
            CancelStage::Refused => {
                self.cancelled.retain(|&(id, heard)| heard || !of(&id));
                u64::MAX
            }
        };
        let (settled, left) = core::mem::take(&mut self.doubts)
            .into_iter()
            .partition(|d| of(&d.id));
        self.doubts = left;
        let settled: Vec<Doubt> = settled;
        for doubt in settled.iter().filter(|d| d.gone < applied) {
            self.given_up.retain(|what| *what != doubt.what);
        }
    }

    fn note_cancel(&mut self, works: &[WorkId], accepted: bool) {
        for &id in works {
            match self.cancelled.iter_mut().find(|c| c.0 == id) {
                Some((_, heard)) => *heard |= accepted,
                None => self.cancelled.push((id, accepted)),
            }
        }
    }

    /// 다시 접속했다. 시켰고 아직 뷰에서 보지 못한 것 가운데 `accepted`에 똑같은 명령이 있는 것만 남긴다. 나머지는 접수됐다는
    /// 근거가 없다. 남겨 두면 플레이어가 똑같이 시킨 것을 목록의 것으로 알아보고, 그 뒤로 멈추거나 거둔다.
    ///
    /// 명령은 통째로 견준다. 목록은 명령 하나에 일을 하나만 적으므로([`super::choose`]), 여럿을 한꺼번에 시킨 명령은 다른 브라우저의
    /// 것이다.
    ///
    /// 보내기는 접수됐어도 `Welcome`에 오지 않으므로(protocol.md) 모두 잊는다.
    ///
    /// 이 뷰로 따지면 안 되는가를 돌려준다. 잊은 보내기가 있거나, 접수된 일의 명령이 있으면 그렇다: 다른 브라우저가 시킨
    /// 창설과 짓기, 멈춤과 취소까지 모두 다음 뷰에 적용되어 보인다. 이 뷰로 따지면 그것이 없는 줄 알고 군단마다의 수를 넘겨
    /// 만들거나, 같은 자리에 낮은 레벨을 또 시킨다.
    pub(super) fn keep_accepted(&mut self, view: &View, accepted: &[Order]) -> bool {
        let single = |order: &Order| <[Task; 1]>::try_from(tasks(order)).ok();
        let mut alike: Vec<[Task; 1]> = accepted.iter().filter_map(single).collect();
        let mut lost = Vec::new();
        self.asked.retain(|a| {
            let at = alike.iter().position(|task| *task == [a.task]);
            if at.map(|at| alike.swap_remove(at)).is_none() {
                lost.push(a.task);
            }
            at.is_some()
        });
        // 시킨 변마다 무엇을 이으려던 것인지 적어 둔 것도.
        let lost = |edge| {
            let same = |task: &Task| matches!(*task, Task::Rail { a, b, .. } if (a, b) == edge);
            lost.iter().any(same)
        };
        self.joining.retain(|&(edge, _)| !lost(edge));
        self.relieving.retain(|&(edge, _)| !lost(edge));
        let sends = self.supply.asked.len();
        self.supply.asked.retain(|a| {
            let same = |o: &Order| matches!(o, Order::Send { path, amount } if (path, *amount) == (&a.path, a.amount));
            accepted.iter().any(same)
        });
        // 접수된 것까지 적용하면 멈춰 있을 일인가.
        let will_pause = |id: WorkId| {
            let last = accepted.iter().rev().find_map(|o| match o {
                Order::PauseWorks { works, paused, .. } if works.contains(&id) => Some(*paused),
                _ => None,
            });
            last.or(find_work(view, id).map(Work::paused))
        };
        self.held.retain_mut(|held| match held.stage {
            Stage::Pausing(_) => will_pause(held.id) == Some(true),
            Stage::Resuming(_) if will_pause(held.id) == Some(true) => {
                held.stage = Stage::Paused;
                true
            }
            _ => true,
        });
        let cancels = |id: WorkId| {
            let of =
                |o: &Order| matches!(o, Order::CancelWorks { works, .. } if works.contains(&id));
            accepted.iter().any(of)
        };
        for own in &mut self.own {
            if let Some(tick) = own.withdrawn.filter(|_| !cancels(own.id)) {
                own.withdrawn = None;
                // 거두면서 그 허브를 피하기로 한 것도 없던 일이다.
                if let Task::Raise { at, .. } = own.task {
                    self.avoided
                        .retain(|a| (a.line, a.hub, a.since) != (own.line, at, tick));
                }
            }
        }
        self.supply.asked.len() < sends || accepted.iter().any(Order::plans_works)
    }

    /// 시킨 것이 서버에 닿지 않았거나 거부됐다. 잊지 않으면, 나중에 플레이어가 똑같이 시킨 것을 목록의
    /// 것으로 알아본다.
    pub(crate) fn forget(&mut self, dropped: &Order) {
        if let Order::Send { path, amount } = dropped {
            let asked = &mut self.supply.asked;
            let same = |a: &super::AskedSend| (&a.path, a.amount) == (path, *amount);
            if let Some(at) = asked.iter().position(same) {
                asked.remove(at);
            }
        }
        for job in tasks(dropped) {
            if let Some(index) = self.asked.iter().position(|a| a.task == job) {
                self.asked.remove(index);
            }
        }
    }

    /// 목록이 멈춰 둔 일.
    pub(crate) fn held(&self) -> impl Iterator<Item = &Held> {
        self.held.iter().filter(|h| h.stage != Stage::Freed)
    }
}

/// 이 명령으로 서버에 생기는 일. 목록이 시키지 않는 것은 뺀다.
fn tasks(order: &Order) -> Vec<Task> {
    match order {
        &Order::Raise {
            at,
            unit_type,
            army,
            count,
            ..
        } => {
            let task = Task::Raise {
                at,
                unit_type,
                corps: army.map(|corps| corps.id),
            };
            vec![task; usize::from(count)]
        }
        Order::Build {
            facility: Build::Factory,
            provinces,
            level,
            ..
        } => {
            let task = |&at: &ProvinceId| Task::Factory { at, level: *level };
            provinces.iter().map(task).collect()
        }
        Order::BuildRail { route, level, .. } => {
            let task = |pair: &[ProvinceId]| Task::Rail {
                a: pair[0].min(pair[1]),
                b: pair[0].max(pair[1]),
                level: *level,
            };
            route.windows(2).map(task).collect()
        }
        _ => Vec::new(),
    }
}

/// 넣을 군단이 해체되면 만들던 사단은 군단 없이 남는다. 같은 일이므로 시킨 것도 그렇게 고쳐 적는다.
fn left_by_its_corps(task: Task, job: &Job) -> Task {
    match (task, job) {
        (Task::Raise { at, unit_type, .. }, Job::Raise { army: None, .. }) => Task::Raise {
            at,
            unit_type,
            corps: None,
        },
        _ => task,
    }
}

/// 플레이어가 철거하는 시설. 목록이 그 자리에 다시 짓지 않는다.
fn razed(job: &Job) -> Vec<GivenUp> {
    match *job {
        Job::Demolish {
            what: Structure::Factory(at),
            ..
        } => Vec::from([GivenUp::Factory(at)]),
        Job::Demolish {
            what: Structure::Rail(a, b),
            ..
        } => {
            let rail = |line| GivenUp::Rail(line, a, b);
            Vec::from([rail(Line::Connect), rail(Line::Rails)])
        }
        _ => Vec::new(),
    }
}

fn progress(job: &Job) -> i64 {
    match *job {
        Job::Raise { progress, .. } => progress,
        _ => 0,
    }
}

/// 뷰에서 없어진 일이 왜 없어졌는지 가리는 데 보는 것.
struct Gone<'a> {
    map: &'a Map,
    faction: FactionId,
    view: &'a View,
    elapsed: u64,
    /// 플레이어가 취소하라고 낸 일과, 접수됐다고 들었는가.
    told: &'a [(WorkId, bool)],
}

/// 일이 왜 없어졌는가.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Why {
    /// 다 됐거나 땅을 잃었다.
    Done,
    /// 취소했다. 뷰만 봐도 안다.
    Cancelled,
    /// 다 됐을 수도 있지만, 플레이어가 취소하라고 낸 이 일이다. 접수됐다고 들었으면 참이다.
    Told(WorkId, bool),
}

impl Gone<'_> {
    /// 왜 없어졌는가. `progress`는 마지막으로 본 창설의 진행량이다.
    ///
    /// 시설은 레벨을 보면 안다. 사단은 마지막 한 틱에 취소한 것과 다 만든 것이 똑같아 보이므로 플레이어가 취소하라고 냈는지
    /// 본다. 그것도 듣지 못했으면(다른 브라우저에서 취소한 것) 다 만든 것으로 본다.
    fn why(&self, id: WorkId, task: Task, progress: i64) -> Why {
        let province = |p: ProvinceId| &self.view.provinces[p.index()];
        let ours = |p| province(p).controller == Some(self.faction);
        let cancelled = match task {
            Task::Factory { at, level } => ours(at) && province(at).factory < level,
            Task::Rail { a, b, level } => {
                let now = find_rail(self.view, a, b).map_or(0, |r| r.level);
                ours(a) && ours(b) && now < level
            }
            Task::Raise { at, unit_type, .. } => {
                // 그사이에 다 받을 수 있었으면 어느 쪽인지 알 수 없다. 사단은 나온 뒤에 어디로든 간다.
                let unit = self.map.unit_type(unit_type);
                let ticks = i64::try_from(self.elapsed).unwrap_or(i64::MAX);
                let most = unit.raise_pace.saturating_mul(ticks);
                let told = self.told.iter().find(|t| t.0 == id);
                if let Some(&(id, heard)) = told
                    && unit.raise_cost - progress <= most
                {
                    return Why::Told(id, heard);
                }
                ours(at) && unit.raise_cost - progress > most
            }
        };
        if cancelled { Why::Cancelled } else { Why::Done }
    }
}
