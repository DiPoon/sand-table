//! 무엇을 어디에 시킬지: 목록의 위에서부터 재고를 떼어 가며 고른다.
//!
//! 줄마다 이미 벌인 일을 끝낼 몫을 먼저 떼고, 남은 재고와 그 일을 하는 동안 들어올 것으로 끝까지 댈 수
//! 있는 만큼만 새로 시킨다. 다 대지 못해 남은 목표가 있으면 아래의 줄에는 남는 것이 없다. 그래야 줄의
//! 목표가 차야 남는 것이 다음 줄로 간다. 벌인 일들에 실제로 보내는 차례는 `supply.rs`가 정한다.
//!
//! 구간이 좁아 다 받지 못하는 일은 생산품이 모자란 것이 아니다. 그런 일은 하루에 받는 만큼만 떼고, 그
//! 허브의 둘레에는 더 벌이지 않는다. 남는 것은 모아 두지 않고 아래의 줄로 보낸다: 거기에 좁은 구간을
//! 푸는 줄이 있다.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec;
use alloc::vec::Vec;
use core::cmp::Reverse;

use sim::{
    ArmyId, Build, ByList, FactionId, Job, Order, ProvinceId, Structure, UnitTypeId, Work, WorkId,
};
use view::View;

use super::books::{Books, remaining};
use super::supply::{half_full, pace};
use super::{
    Asked, AutoWork, Avoided, Cause, FULL_FOR, GivenUp, Held, Lack, Line, MOST_IN_ALL, Production,
    Progress, STARVED_FOR, Stage, Standing, Task,
};
use crate::army;
use crate::desk::Desk;
use crate::map::Map;
use crate::supply::{Homes, Net, Pool};

/// 한 번에 새로 시키는 일의 수. 방이 한 진영의 명령을 쌓아 두는 한도(256) 안에 든다.
const MOST_AT_ONCE: usize = 32;

/// 만든 것이 갈 허브가 이만큼(저장량 대비 ‰) 찼으면 그 둘레에는 공장을 짓지 않는다. 전선 뒤의 허브를 채우는 끝(90%)보다
/// 높다. 아니면 그 둘레에는 늘 짓지 않게 된다. 처음 정한 값이다.
const CROWDED: i64 = 970;

/// 사단은 들어올 것을 믿고 시작하거나 이을 때, 만들고 있는 사단이 모두 이만큼(틱) 받을 것이 재고의 목표 위에 쌓여
/// 있어야 한다. 목표를 넘자마자 하면 몇 틱 만에 다시 목표 아래로 내려가, 멈추고 잇기를 되풀이한다. 길게 두면 그만큼 덜 만든다.
///
/// 유럽의 열 나라로 4,800틱을 재서 정했다(economy.md §12): 0이면 한 창설이 열일곱 번까지, 여섯이면 세 번까지 멈추고, 스물넷이면
/// 사단이 덜 나온다.
const HEADROOM: i64 = 12;

/// 막힌 일의 몫으로 떼어 두는 기간(틱). 그사이에 여러 번 다시 따진다.
const JAMMED_FOR: i64 = 24;

/// 목록을 한 번 따지는 동안의 셈.
pub(super) struct Judgement<'a> {
    pub map: &'a Map,
    desk: &'a Desk,
    pub view: &'a View,
    pub books: Books,
    /// 칸마다 가장 가까운 허브.
    homes: Homes,
    /// 무리마다, 위의 줄들이 쓰고 남은 재고. 모자라면 음수다.
    pub left: Vec<i64>,
    /// 무리마다, 위의 줄이 목표를 다 대지 못해 남는 것이 없는가.
    dry: Vec<bool>,
    /// 재고를 채우는 줄을 지났는가. 그 아래는 남는 재고가 값을 다 댈 때만 시킨다.
    guarded: bool,
    /// 무리마다, 재고가 아직 목표에 차지 않았는가.
    short: Vec<bool>,
    /// 무리마다, 목표를 넘어 더 쌓을 수 있는 재고.
    above: Vec<i64>,
    /// 무리마다, 그 자리가 절반 찼다고 볼 재고([`half_full`]).
    enough: Vec<i64>,
    /// 무리마다, 들어올 것까지 세고 벌인 일(만들고 있는 사단, 사단을 만들지 못하는 땅의 공장 짓기)이 모두 틱당 받을 수 있는 양.
    pace: Vec<i64>,
    /// 무리마다, 지금 줄에 아직 잇지 못한 창설이 있는가. 아래의 줄을 기다리게 할지 정한다.
    waiting: Vec<bool>,
    /// 무리마다, 지금까지 본 줄 어디에든 그런 창설이 있는가. 그러면 새 사단을 시작하지 않는다.
    behind: Vec<bool>,
    /// 무리마다, 지금 줄의 일이 이미 벌여져 있는가.
    busy: Vec<bool>,
    /// 둘레의 일이 좁은 구간에 막혀 있는 허브.
    jammed: BTreeSet<ProvinceId>,
    /// 줄마다, 생산품이 닿지 않아 창설을 거둔 허브.
    avoided: Vec<(Line, ProvinceId)>,
    /// 플레이어가 먼저 모으는 칸. 번호 순이다. 목록은 거기서 사단을 만들지도 공장을 짓지도 않는다.
    rally: Vec<ProvinceId>,
    /// 무리마다, 지금 줄의 일 가운데 그렇게 막힌 것이 있는가.
    choked: Vec<bool>,
    /// 무리마다, 지금 따지는 줄이 남는 것을 다 쓰는 줄이어서 들어올 것도 세는가. 사단 창설이고, 사단을 만들지 못하는 땅에서는 생산
    /// 시설이다.
    endless: Vec<bool>,
    /// 무리마다, 끝없는 줄이 남는 것을 다 쓰는가. 그 아래의 줄은 거기서 새로 시키지 않는다.
    taken: Vec<bool>,
    /// 이 줄의 조금씩만 받는 일의 몫으로 떼어 뒀지만, 하루 안에 쓰지 못하는 것. 다음 줄로 넘어갈 때 돌려준다.
    later: Vec<i64>,
    /// 새로 시킨 것.
    tasks: Vec<(Line, Task)>,
    /// 더 시킬 수 있는 수.
    pub room: usize,
    /// 지금 줄이 더 벌일 수 있는 수.
    pub line_room: usize,
    /// 일하는 칸과 변. 같은 시설을 두 번 시키지 않는다.
    pub sites: BTreeSet<(ProvinceId, Option<ProvinceId>)>,
    /// 만드는 중인 사단: 허브와 들어갈 군단.
    raising: Vec<(ProvinceId, Option<ArmyId>)>,
}

/// 하나를 시켜 보려 한 결과.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Try {
    Started,
    /// 재고가 모자란다. 차례가 와서 모으는 중이면 참이다.
    Short(bool),
    /// 이어진 땅에 있는 것으로는 다 대지 못하고 만들지도 않는다.
    Barren,
}

impl Production {
    /// 목록을 위에서부터 따져 새 일을 시키고, 재고를 채울 동안 아래의 일을 멈춘다.
    pub(super) fn judge(
        &mut self,
        map: &Map,
        desk: &Desk,
        view: &View,
        net: &Net<'_>,
        due: bool,
        out: &mut Vec<Order>,
    ) {
        self.withdraw(view, out);
        let books = Books::of(map, view);
        let homes = net.homes(view);
        let pools = books.pools();
        let works = &view.faction.works;
        // 이으라고 냈으면 아직 멈춰 보여도 도는 것으로 친다.
        let resuming = |h: &Held| matches!(h.stage, Stage::Resuming(_));
        let goes = |w: &&Work| {
            let mut held = self.held.iter();
            !w.paused() || held.any(|h| h.id == w.id && resuming(h))
        };
        let mut pace = vec![0; pools];
        for work in works.iter().filter(goes) {
            if let (Job::Raise { unit_type, .. }, Some(pool)) =
                (&work.job, books.pool_of(&work.job))
            {
                pace[pool] += map.unit_type(*unit_type).raise_pace;
            }
        }
        for asked in &self.asked {
            if let Task::Raise { at, unit_type, .. } = asked.task
                && let Some(pool) = books.pool(at)
            {
                pace[pool] += map.unit_type(unit_type).raise_pace;
            }
        }
        let mut judgement = Judgement {
            map,
            desk,
            view,
            left: books.stock.clone(),
            dry: vec![false; pools],
            guarded: false,
            short: vec![false; pools],
            above: vec![0; pools],
            enough: vec![1; pools],
            pace,
            waiting: vec![false; pools],
            behind: vec![false; pools],
            busy: vec![false; pools],
            jammed: works
                .iter()
                .filter(|w| self.jammed(w.id) || self.is_starved(view, w.id))
                .filter_map(|w| homes.hub[w.job.sites().0.index()])
                .collect(),
            avoided: self.avoided.iter().map(|a| (a.line, a.hub)).collect(),
            rally: self.supply.rally.clone(),
            choked: vec![false; pools],
            endless: vec![false; pools],
            taken: vec![false; pools],
            later: vec![0; pools],
            tasks: Vec::new(),
            room: MOST_IN_ALL
                .saturating_sub(works.len() + self.asked.len())
                .min(MOST_AT_ONCE),
            line_room: 0,
            sites: works
                .iter()
                .filter(|w| !matches!(w.job, Job::Raise { .. }))
                .map(|w| w.job.sites())
                .collect(),
            raising: works
                .iter()
                .filter(|w| !self.is_withdrawn(w.id) && !self.is_parked(w.id))
                .filter_map(|w| match w.job {
                    Job::Raise { at, army, .. } => Some((at, army)),
                    _ => None,
                })
                .collect(),
            homes,
            books,
        };
        for asked in &self.asked {
            judgement.note(asked.task);
        }
        let mustering = self.mustering(&judgement);
        if due {
            // 재고가 목표 아래로 내려가 때 없이 따질 때는 섞지 않는다. 아니면 평균의 길이가 달라진다.
            let (potential, wasted) = judgement.idle(&mustering);
            self.idle.note(potential, wasted);
        }
        for receiver in &mut self.receivers {
            receiver.progress = Progress::Off; // 사단 창설의 줄을 따지면 다시 적는다
        }
        // 막힌 철도를 푸는 줄이 이번에 따지면 다시 적는다.
        self.supply.walled.clear();
        self.supply.unpaid.clear();
        for (line, on) in self.list.lines.clone() {
            // 끝없는 줄이 쓰지 못하는 땅이 없으면, 그 아래로는 차례가 오지 않는다.
            let below = judgement.taken.contains(&true);
            let unreached = below && !judgement.leaves_some();
            let mut standing = Standing {
                unreached,
                ..Standing::default()
            };
            if line == Line::Stock {
                if on {
                    judgement.guard(self.list.stock, &mut standing);
                }
            } else {
                judgement.endless = match line {
                    Line::Raise => vec![true; mustering.len()],
                    Line::Factories => mustering.iter().map(|raises| !raises).collect(),
                    _ => vec![false; mustering.len()],
                };
                let running = self.keep_going(line, &mut judgement, view, out);
                if on && !unreached {
                    match line {
                        Line::Fighting | Line::Resting | Line::Manual => {}
                        Line::Front => self.front(&mut judgement, &mut standing),
                        Line::Connect => self.connect(&mut judgement, &mut standing),
                        Line::Rails => self.rails(&mut judgement, net, &mut standing),
                        Line::Factories => {
                            self.factories(&mut judgement, &mustering, &mut standing);
                        }
                        Line::Raise => self.raise(&mut judgement, &mut standing),
                        Line::Stock => {}
                    }
                    // 끝없는 줄이 쓰지 못하는 땅에서도 할 것이 없으면, 차례가 오지 않는 것과 같다.
                    let does = matches!(standing.progress, Progress::Working | Progress::Saving);
                    if below && !does && !running {
                        standing = Standing {
                            unreached: true,
                            ..Standing::default()
                        };
                    }
                    // 짓던 것은 마저 짓는다. 그래도 더 짓지 않는다는 말을 앞세운다.
                    if !standing.unreached
                        && running
                        && line.switchable()
                        && standing.progress != Progress::Idle
                    {
                        standing.progress = Progress::Working;
                    }
                }
            }
            // 군단 없이 만드는 데에는 군단마다의 수가 없다.
            let bounded = self.list.per_corps.is_some() && !self.raises_loose();
            let endless = line == Line::Raise && on && !bounded;
            let able = !matches!(
                standing.progress,
                Progress::NoHub | Progress::Gathering | Progress::NoCorps | Progress::GivenUp
            );
            if endless && able && !unreached {
                judgement.take_the_rest(&mustering);
            }
            self.standings[line.index()] = standing;
        }
        let tick = view.tick;
        let tasks = judgement.tasks;
        self.put_ahead();
        let given = tasks.iter();
        out.extend(given.map(|&(line, task)| order(desk, line, task, self.aim(line, task))));
        let asked = tasks.into_iter();
        self.asked
            .extend(asked.map(|(line, task)| Asked { line, task, tick }));
    }

    /// 이 철도로 무엇을 이으려는가. 일의 표지에 남아, 플레이어가 취소하면 무엇을 그만둘지 안다. 허브 잇기면 두 허브, 막힌
    /// 철도 풀기면 더 나르게 될 칸이다. 막힌 칸 여럿이 한 변을 함께 쓰면 둘까지 적는다.
    pub(super) fn aim(&self, line: Line, task: Task) -> [Option<ProvinceId>; 2] {
        let Task::Rail { a, b, .. } = task else {
            return [None; 2];
        };
        if line == Line::Connect {
            let link = self.joining.iter().find(|(edge, _)| *edge == (a, b));
            return link.map_or([None; 2], |&(_, (from, to))| [Some(from), Some(to)]);
        }
        let mut ends = self.relieving.iter().filter(|r| r.0 == (a, b)).map(|r| r.1);
        [ends.next(), ends.next()]
    }

    /// 줄 하나가 함께 벌일 수 있는 일의 수.
    fn at_once(&self, j: &Judgement<'_>) -> usize {
        let pace = j.map.unit_type(self.list.raise).raise_pace;
        let fed = j.view.faction.potential / pace.max(1);
        self.list.works + usize::try_from(fed).unwrap_or(0)
    }

    /// 줄이 이미 벌인 일의 몫을 뗀다. 재고를 채우는 줄의 아래면, 재고가 목표에 차지 않은 동안 멈추고 찬
    /// 다음에 다시 하게 한다. 벌인 일이 있는지 돌려준다.
    fn keep_going(
        &mut self,
        line: Line,
        judgement: &mut Judgement<'_>,
        view: &View,
        out: &mut Vec<Order>,
    ) -> bool {
        // 위의 줄에 아직 잇지 못한 창설이 있으면 아래의 줄은 그것이 이어질 때까지 기다린다.
        for pool in 0..judgement.waiting.len() {
            if core::mem::take(&mut judgement.waiting[pool]) {
                judgement.save_up(pool);
            }
        }
        judgement.busy.fill(false);
        judgement.choked.fill(false);
        for (left, later) in judgement.left.iter_mut().zip(&mut judgement.later) {
            *left += core::mem::take(later);
        }
        // 허브도 공장도 없는 땅에 남은 일은 자리를 세지 않는다.
        let idle = |id| self.supply.lack_of(id) == Some(Lack::Cut);
        let mine = self.own.iter().filter(|o| o.line == line);
        let mine = mine.filter(|o| o.withdrawn.is_none() && !idle(o.id) && !self.parks(o));
        let (starved, fed): (Vec<&AutoWork>, Vec<_>) = mine.partition(|o| o.starved(view));
        // 하루 넘게 받지 못한 일은 자리를 비켜 준다. 끝없이 쌓이지 않게, 비켜 주는 것도 같은 수까지다.
        let most = self.at_once(judgement);
        let open = fed.len() + starved.len().saturating_sub(most);
        let asked = self.asked.iter().filter(|a| a.line == line).count();
        judgement.line_room = most.saturating_sub(open + asked);
        let (mut pause, mut resume) = (Vec::new(), Vec::new());
        let mut any = self.asked.iter().any(|a| a.line == line);
        for asked in self.asked.iter().filter(|a| a.line == line) {
            let cost = judgement.cost(asked.task);
            if let Some(pool) = judgement.books.pool_of(&job(asked.task)) {
                judgement.left[pool] -= cost;
                judgement.busy[pool] = true;
                if matches!(asked.task, Task::Factory { .. }) {
                    judgement.builds(pool);
                }
            }
        }
        for work in &view.faction.works {
            let id = work.id;
            if self.line_of(id) != line || self.is_withdrawn(id) || self.is_parked(id) {
                continue;
            }
            any = true;
            let cost = remaining(judgement.map, view, &work.job);
            let pool = judgement.books.pool_of(&work.job);
            let held = self.held.iter().find(|h| h.id == id);
            let turn = held.is_some_and(|h| h.cause == Cause::Turn);
            let stage = held.filter(|_| !turn).map(|h| h.stage);
            let guarded = judgement.guarded;
            let short = guarded && pool.is_some_and(|p| judgement.short[p]);
            let running = match stage {
                None if turn => true,           // 위의 줄을 기다린다. 곧 이어 한다
                None if work.paused() => false, // 플레이어가 멈췄다
                None if short => {
                    pause.push(id);
                    false
                }
                None | Some(Stage::Resuming(_) | Stage::Freed) => true,
                Some(Stage::Pausing(_)) => false,
                Some(Stage::Paused) => {
                    let go = !guarded || pool.is_none_or(|p| judgement.resumes(p, &work.job, cost));
                    if go {
                        resume.push(id);
                    }
                    go
                }
            };
            if let (true, Some(pool)) = (running, pool) {
                let jammed = self.jammed(id);
                let soon = cost.min(work.received * JAMMED_FOR);
                judgement.left[pool] -= if jammed { soon } else { cost };
                judgement.busy[pool] = true;
                if matches!(work.job, Job::Factory { .. }) {
                    judgement.builds(pool);
                }
                let trickles = !jammed && self.trickles(judgement.map, work, view.tick);
                judgement.choked[pool] |= jammed || trickles;
                if trickles {
                    // 이 줄은 값을 다 떼고 본다. 아니면 좁은 곳을 두고 새 일을 자꾸 벌여 모두 느려진다.
                    judgement.later[pool] += cost - soon;
                }
            }
        }
        let tick = view.tick;
        for &id in &pause {
            let stage = Stage::Pausing(tick);
            let cause = Cause::Stock;
            self.held.push(Held { id, stage, cause });
        }
        for held in self.held.iter_mut().filter(|h| resume.contains(&h.id)) {
            held.stage = Stage::Resuming(tick);
        }
        for (mut works, paused) in [(pause, true), (resume, false)] {
            if !works.is_empty() {
                works.sort_unstable(); // 서버는 번호를 오름차순으로 받는다
                let by = Some(Cause::Stock.mark());
                out.push(Order::PauseWorks { works, paused, by });
            }
        }
        any
    }

    /// 재고를 채우는 줄의 아래에서 돌고 있는 일의 재고가 목표 아래로 내려갔는가. 그러면 때를 기다리지
    /// 않고 바로 따져 멈춘다.
    pub(super) fn overdrawn(&self, map: &Map, view: &View) -> bool {
        let lines = self.list.lines.iter();
        let mut below = lines
            .skip_while(|&&l| l != (Line::Stock, true))
            .map(|l| l.0)
            .peekable();
        if below.peek().is_none() {
            return false;
        }
        let below: Vec<Line> = below.collect();
        let loose = |w: &&Work| {
            !w.paused()
                && below.contains(&self.line_of(w.id))
                && !self.held.iter().any(|h| h.id == w.id)
        };
        let mut running = view.faction.works.iter().filter(loose).peekable();
        if running.peek().is_none() {
            return false;
        }
        let books = Books::of(map, view);
        let low = |p: Pool| books.stock[p] < part(books.storage[p], self.list.stock);
        running.any(|w| books.pool_of(&w.job).is_some_and(low))
    }

    /// 생산품이 있는데도 구간이 좁아 하나도 오지 않는가.
    pub(super) fn jammed(&self, id: WorkId) -> bool {
        self.supply.lack_of(id) == Some(Lack::Narrow)
    }

    /// 오기는 하지만, 그 칸으로 가는 길이 하루 내내 좁아 받을 수 있는 만큼을 다 받지 못하는가.
    fn trickles(&self, map: &Map, work: &Work, tick: u64) -> bool {
        let (a, b) = work.job.sites();
        let here = |at: ProvinceId| at == a || b == Some(at);
        let mut narrow = self.supply.narrow.iter().filter(|n| n.line.is_some());
        let long = narrow.any(|n| here(n.at) && tick >= n.since.saturating_add(FULL_FOR));
        long && work.received < pace(map, &work.job)
    }

    fn is_starved(&self, view: &View, id: WorkId) -> bool {
        self.auto(id).is_some_and(|i| self.own[i].starved(view))
    }

    /// 플레이어가 먼저 모으는 칸에서 목록이 만들던 사단이거나 짓던 공장인가. 모으기를 거둘 때까지 멈춰 두고, 그 몫을 떼지 않고, 군단에 올
    /// 사단으로도 세지 않는다: 다른 허브에서 새로 만든다. 플레이어가 다시 하게 한 것은 이미 플레이어의 일이라 들지 않는다.
    pub(super) fn parks(&self, own: &AutoWork) -> bool {
        own.stands_at(&self.supply.rally)
    }

    pub(super) fn is_parked(&self, id: WorkId) -> bool {
        self.auto(id).is_some_and(|i| self.parks(&self.own[i]))
    }

    pub(super) fn is_withdrawn(&self, id: WorkId) -> bool {
        self.auto(id)
            .is_some_and(|i| self.own[i].withdrawn.is_some())
    }

    /// 구간이 좁아 하루 내내 하나도 받지 못한 창설을 거둔다. 생산품이 모자랄 뿐이면 어디서 만들어도
    /// 같으므로 두고 기다린다. 아직 들어간 것이 없을 때만이다: 만들던 사단을 취소하면 들어간 것이 사라진다.
    /// 그 허브에서는 하루 동안 만들지 않으므로, 다음에는 다른 허브를 고른다.
    ///
    /// 먼저 모으는 칸의 것([`Self::parks`])도 아직 들어간 것이 없으면 거둔다. 공장은 들어간 것이 칸에 남으므로 늘 거둔다. 멈춘 것이 뷰에 보인 다음이다: 명령이 가는
    /// 사이에 들어간 것이 사라지지 않는다.
    fn withdraw(&mut self, view: &View, out: &mut Vec<Order>) {
        self.avoided
            .retain(|a| view.tick < a.since.saturating_add(STARVED_FOR));
        let mut works = Vec::new();
        let paused = view.faction.works.iter().filter(|w| w.paused());
        let paused: BTreeSet<WorkId> = paused.map(|w| w.id).collect();
        for index in 0..self.own.len() {
            let parked = paused.contains(&self.own[index].id) && self.parks(&self.own[index]);
            let own = &mut self.own[index];
            if parked && own.progress == 0 && own.withdrawn.is_none() && self.list.on(own.line) {
                own.withdrawn = Some(view.tick);
                works.push(own.id);
                continue;
            }
            let held = self.held.iter().any(|h| h.id == own.id);
            let idle = own.progress == 0 && own.withdrawn.is_none() && !held;
            let Task::Raise { at, .. } = own.task else {
                continue;
            };
            let blocked = self.supply.lack_of(own.id) == Some(Lack::Narrow);
            if idle && own.starved(view) && self.list.on(own.line) && blocked {
                own.withdrawn = Some(view.tick);
                works.push(own.id);
                let (line, hub, since) = (own.line, at, view.tick);
                let known = self.avoided.iter_mut();
                match known.into_iter().find(|a| (a.line, a.hub) == (line, hub)) {
                    Some(known) => known.since = since,
                    None => self.avoided.push(Avoided { line, hub, since }),
                }
            }
        }
        if !works.is_empty() {
            works.sort_unstable(); // 서버는 번호를 오름차순으로 받는다
            let by = Some(ByList {
                mark: 0,
                aim: [None; 2],
            });
            out.push(Order::CancelWorks { works, by });
        }
    }

    pub(super) fn gave_up(&self, what: GivenUp) -> bool {
        self.given_up.contains(&what)
    }

    /// 전선 채우기: 실행 중인 전선들이 맡은 칸 가운데 어느 사단의 자리도 아닌 칸이 있으면, 그만큼 지키는
    /// 사단을 만든다. 여러 전선이 함께 맡은 칸은 한 번만 센다.
    ///
    /// 빈 칸과 그것을 채울 사단은 걸어서 닿는 땅([`Lands`])마다, 그 칸을 맡은 군단([`Front::holds`])끼리 맞춘다. 전선 하나가
    /// 바다나 적지로 갈라진 여러 땅에 걸칠 수 있는데, 닿지 못하는 사단은 아무리 만들어도 빈 칸에 서지 못한다. 그 땅에 허브가
    /// 없으면 만들지 않는다.
    fn front(&self, j: &mut Judgement<'_>, standing: &mut Standing) {
        let mut fronts = fronts(j.map, j.desk);
        if fronts.is_empty() {
            standing.progress = Progress::NoFront;
            return;
        }
        let lands = Lands::of(j.map, j.desk);
        let mut open = unmanned(&fronts);
        let full = open.is_empty();
        for front in &fronts {
            for &(at, corps) in &front.idle {
                fill(&mut open, front, &lands, corps, &lands.around(at));
            }
        }
        standing.goal += count(open.len());
        for front in &fronts {
            for &(hub, corps) in &j.raising {
                if let Some(corps) = corps.filter(|&c| front.corps.iter().any(|f| f.id == c)) {
                    let filled = fill(&mut open, front, &lands, corps, &lands.around(hub));
                    standing.done += i64::from(filled);
                }
            }
        }
        // 제 칸을 다 채우기까지 조금 남은 전선부터 넣는다. 좁은 전선에만 있는 칸이 먼저 채워지게 하려는 차례다. 새 사단은 제
        // 군단의 자리만 보므로 다른 군단이 이미 선 칸에 설 수도 있다(operations.md §4). 그러면 빈 칸이 남아 하나를 더 만든다.
        // 넣은 군단의 사단이 제 칸만큼 되면 그 칸은 모두 차므로, 군단마다의 칸보다 많이 만들지는 않는다.
        fronts.sort_by_key(|f| f.cells.len().saturating_sub(f.divisions()));
        let mut outcome = Outcome::default();
        for front in fronts {
            let empty = front.cells.iter().filter(|p| open.contains(p));
            let mut apart: Vec<Land> = empty.filter_map(|&p| lands.of_cell(p)).collect();
            apart.sort_unstable();
            apart.dedup();
            for land in apart {
                self.fill_land(j, &front, (land, &lands), &mut open, &mut outcome);
            }
        }
        outcome.tell(j, standing);
        // 더 만들 것이 없어도, 자리를 잃은 사단이 돌아오거나 다른 줄이 만드는 사단이 나와 설 때까지는 빈 칸이다.
        if !full && standing.progress == Progress::Met {
            standing.progress = Progress::Working;
        }
    }

    /// 전선의 빈 칸 가운데 이 땅에 있는 것만큼 사단을 만든다. 저마다 그 칸을 맡은 군단에 넣는다: 다른 군단에 넣으면 그
    /// 군단이 여러 땅에 걸치게 되어, 야전군이 구간을 다시 나눌 때 뒤집히고 서 있던 사단이 자리를 잃는다.
    fn fill_land(
        &self,
        j: &mut Judgement<'_>,
        front: &Front,
        (land, lands): (Land, &Lands<'_>),
        open: &mut BTreeSet<ProvinceId>,
        outcome: &mut Outcome,
    ) {
        let here = |p: &ProvinceId| lands.of_cell(*p) == Some(land);
        let mut tried: Vec<ArmyId> = Vec::new();
        loop {
            // 이 땅에서 맡은 칸에 견줘 가장 모자란 군단에 넣는다.
            let lacks = |c: &&Corps| {
                let empty = |p: &ProvinceId| here(p) && front.holds(c.id, *p);
                !tried.contains(&c.id) && open.iter().any(empty)
            };
            let spare = |c: &&Corps| {
                let stands = c.troops.iter().copied();
                let raising = j.raising.iter().filter(|r| r.1 == Some(c.id));
                let troops = stands.chain(raising.map(|r| r.0));
                let troops = troops.filter(|&p| lands.around(p).contains(&land)).count();
                let cells = c.cells.iter().filter(|p| here(p)).count();
                (count(troops) - count(cells), c.id)
            };
            let Some(c) = front.corps.iter().filter(lacks).min_by_key(spare) else {
                break;
            };
            if self.gave_up(GivenUp::Corps(Line::Front, Some(c.id))) {
                outcome.given_up = true;
                tried.push(c.id);
                continue;
            }
            let held = front.cells.iter().filter(|&&p| front.holds(c.id, p));
            let from: Vec<_> = held.filter(|p| here(p)).copied().collect();
            let unit = j.map.garrison();
            let hubs = hubs_near(j.map, j.desk.faction, j.view, &from);
            if !outcome.add(j.raise(Line::Front, unit, Some(c.id), hubs)) {
                break;
            }
            if outcome.last_started {
                fill(open, front, lands, c.id, &[land]);
            } else {
                tried.push(c.id); // 지금은 이 군단에 만들 수 없다
            }
        }
    }

    /// 생산 시설 짓기: 다 지으면 생산이 가장 많이 느는 곳부터. 같으면 싼 곳, 그다음은 허브에서 가까운 곳(자재가
    /// 오고 만든 것이 나가는 길이 짧다), 그다음은 전선에서 먼 곳이다.
    fn factories(&self, j: &mut Judgement<'_>, mustering: &[bool], standing: &mut Standing) {
        // 사단 창설이 쓰고 있을 때만이다. 이 줄 말고 쓸 곳이 없으면, 그만두어 봐야 창고가 찬 채로 공장이 선다.
        let raising = self.standings[Line::Raise.index()].progress;
        // 켜 두고 아직 따지지 않았으면 쓸 것으로 본다.
        let untried = raising == Progress::Off && self.list.on(Line::Raise);
        let spends = untried || matches!(raising, Progress::Working | Progress::Saving);
        let mut outcome = Outcome::default();
        let mut brimming = self.idle.holding && spends;
        let economy = &j.map.economy;
        let depth = depth(j.map, j.desk);
        let mut places = Vec::new();
        for (index, province) in j.view.provinces.iter().enumerate() {
            let at = ProvinceId::from_index(index);
            let Some(own) = province.own else { continue };
            let level = province.factory;
            let cost = economy.factory_cost.get(usize::from(level));
            // 교전 중이거나 전선에 붙은 칸은 뺀다.
            if province.in_battle || depth[index] == Some(0) || !j.map.passable(at) {
                continue;
            }
            let (Some(&cost), Some(pool)) = (cost, j.books.pool(at)) else {
                continue;
            };
            let more = Map::at_level(&economy.factory_output, level + 1)
                - Map::at_level(&economy.factory_output, level);
            let Some(hub) = j.homes.hub[index] else {
                continue;
            };
            let haul = j.homes.distance[index];
            if more <= 0 || j.jammed.contains(&hub) || j.sites.contains(&(at, None)) {
                continue;
            }
            // 플레이어가 먼저 모으는 칸에서는 짓지 않는다: 그 재고를 헌다.
            if j.gathers(at) {
                outcome.gathering = true;
                continue;
            }
            // 거기서 만든 것이 갈 허브가 이미 넘치면 그 둘레에는 짓지 않는다. 지어 봐야 그 칸에서 선다. 멈춰 있는 공장이 많을
            // 때도 그렇다.
            if spends && mustering[pool] && (self.idle.holding || j.brims(hub)) {
                brimming = true;
                continue;
            }
            if self.gave_up(GivenUp::Factory(at)) {
                outcome.given_up = true;
                continue;
            }
            let far = depth[index].unwrap_or(usize::MAX);
            let cost = cost - own.factory_work;
            let task = Task::Factory {
                at,
                level: level + 1,
            };
            places.push(((Reverse(more), cost, haul, Reverse(far), at), pool, task));
        }
        places.sort_unstable_by_key(|&(key, _, _)| key);
        let places_left = !places.is_empty();
        // 무리마다 앞에서부터. 하나를 대지 못하면 그 무리는 거기까지다.
        let mut done = vec![false; j.books.pools()];
        for ((_, cost, _, _, _), pool, task) in places {
            if done[pool] {
                continue;
            }
            let ticks = cost / economy.factory_pace;
            if !outcome.add(j.start(Line::Factories, &[task], cost, ticks)) {
                break;
            }
            done[pool] = j.dry[pool];
        }
        if places_left || !brimming || outcome.given_up {
            outcome.tell(j, standing);
        } else {
            standing.progress = Progress::Idle;
        }
    }

    /// 받는 군단이 하나도 없어, 만든 사단을 군단 없이 두는가.
    fn raises_loose(&self) -> bool {
        !self.all_receive && self.receivers.is_empty()
    }

    /// 사단 창설: 새 사단을 받는 군단 가운데 사단이 가장 적은 군단에 넣는다. 군단마다의 수를 정했으면 거기까지다. 받는 군단이
    /// 없으면 만든 허브에 군단 없이 둔다.
    ///
    /// 저마다 제 땅([`Judgement::hubs_for`])에서만 만든다. 거기서 만들 수 없는 군단은 건너뛰고 그 까닭을 적는다.
    fn raise(&mut self, j: &mut Judgement<'_>, standing: &mut Standing) {
        if self.raises_loose() {
            return self.raise_loose(j, standing);
        }
        let mut corps: Vec<(usize, ArmyId)> = Vec::new();
        for army in j.desk.armies.iter().filter(|a| !a.field) {
            if self.all_receive || self.receivers.iter().any(|r| r.army == army.id) {
                let troops = members(j.desk, army.id) + j.coming(army.id);
                corps.push((troops, army.id));
            }
        }
        if corps.is_empty() {
            standing.progress = Progress::NoCorps;
            return;
        }
        let limit = self.list.per_corps;
        let limit = limit.map(|n| usize::try_from(n).unwrap_or(usize::MAX));
        // `None`은 한도 없음이다. 브라우저(32비트)에서는 가장 큰 `u32`가 `usize`의 끝이라, 그 값으로 한도 없음을 적으면 둘을 가리지 못한다.
        let under = |n: usize| limit.is_none_or(|limit| n < limit);
        if let Some(limit) = limit {
            for &(_, id) in &corps {
                let short = limit.saturating_sub(members(j.desk, id));
                standing.goal += count(short);
                standing.done += count(short.min(j.coming(id)));
            }
        }
        let lands = Lands::of(j.map, j.desk);
        let mut each: Vec<(ArmyId, Outcome)> =
            corps.iter().map(|c| (c.1, Outcome::default())).collect();
        let mut outcome = Outcome::default();
        corps.retain(|&(_, id)| {
            let gave_up = self.gave_up(GivenUp::Corps(Line::Raise, Some(id)));
            let missed = gave_up && under(members(j.desk, id));
            outcome.give_up(missed);
            let of = each.iter_mut().find(|e| e.0 == id);
            of.into_iter().for_each(|e| e.1.give_up(missed));
            !gave_up
        });
        while let Some(&(n, id)) = corps.iter().min() {
            if !under(n) {
                break;
            }
            let hubs = j.hubs_for(&lands, id);
            let raised = j.raise(Line::Raise, self.list.raise, Some(id), hubs);
            let of = each.iter_mut().find(|e| e.0 == id);
            of.into_iter().for_each(|e| _ = e.1.add(raised));
            if !outcome.add(raised) {
                break;
            }
            let index = corps.iter().position(|c| c.1 == id).unwrap_or(0);
            if outcome.last_started {
                corps[index].0 += 1;
            } else {
                corps.remove(index); // 이 군단에는 지금 만들 수 없다. 다음으로 적은 군단을 본다
            }
        }
        // 자리가 다 차서 차례가 오지 않은 군단. 자리가 나도 만들지 못할 까닭이 있으면 그것을 적는다.
        for (n, id) in corps {
            let of = each.iter_mut().find(|e| e.0 == id);
            let Some((_, own)) = of.filter(|e| under(n) && e.1.untried()) else {
                continue;
            };
            let hubs = j.hubs_for(&lands, id);
            own.add(j.hopeless(self.list.raise, &hubs));
        }
        for receiver in &mut self.receivers {
            let own = each.iter().find(|e| e.0 == receiver.army);
            receiver.progress = match own {
                Some(_) if j.coming(receiver.army) > 0 => Progress::Working,
                Some((_, outcome)) => outcome.progress(j),
                None => Progress::Off,
            };
        }
        outcome.tell(j, standing);
    }

    /// 무리마다 사단 창설이 쓸 수 있는가: 새 사단을 받는 군단의 땅이고 거기에 허브가 있다. 플레이어가 창설을 취소한 군단은 뺀다.
    /// 지금 만들 것이 있는지는 보지 않는다.
    ///
    /// 땅은 걸어서 이어진 것으로 보고, 교전 중인 허브도 센다. 철거하는 허브와 플레이어가 먼저 모으는 허브는 세지 않는다. 교전이 생산품의 길과 허브를 잠깐 막아도 군단의 땅은 그대로다.
    /// 그런 땅이 하나도 없으면 가르지 않고 모두 그렇다고 본다. 창설의 줄이 꺼져 있을 때도 그렇다.
    fn mustering(&self, j: &Judgement<'_>) -> Vec<bool> {
        if !self.list.on(Line::Raise) {
            return vec![true; j.books.pools()];
        }
        let lands = Lands::of(j.map, j.desk);
        let cells = || (0..j.view.provinces.len()).map(ProvinceId::from_index);
        let razed = razed_hubs(j.view);
        let hubs = cells().filter(|p| j.view.provinces[p.index()].hub > 0 && !razed.contains(p));
        let hubs = hubs.filter(|&p| !j.gathers(p));
        let hubs: BTreeSet<Land> = hubs.filter_map(|p| lands.of_cell(p)).collect();
        let mut there: BTreeSet<Land> = BTreeSet::new();
        for id in j.desk.armies.iter().filter(|a| !a.field).map(|a| a.id) {
            let receives = self.all_receive || self.receivers.iter().any(|r| r.army == id);
            if !receives || self.gave_up(GivenUp::Corps(Line::Raise, Some(id))) {
                continue;
            }
            let (home, from) = j.home_of(&lands, id);
            if let Some(home) = home {
                there.insert(home);
            } else if from.is_empty() {
                there.extend(&hubs); // 어디서 만들어도 된다
            } else {
                there.extend(from.iter().filter_map(|&p| lands.of_cell(p)));
            }
        }
        if self.raises_loose() {
            there.extend(&hubs);
        }
        there.retain(|land| hubs.contains(land));
        let mut mustering = vec![there.is_empty(); j.books.pools()];
        for at in cells() {
            if let (Some(land), Some(pool)) = (lands.of_cell(at), j.books.pool(at)) {
                mustering[pool] |= there.contains(&land);
            }
        }
        mustering
    }

    /// 받는 군단이 없을 때: 큰 허브부터 만들어 거기에 둔다.
    fn raise_loose(&mut self, j: &mut Judgement<'_>, standing: &mut Standing) {
        let mut outcome = Outcome::refused(self.gave_up(GivenUp::Corps(Line::Raise, None)));
        while !outcome.given_up {
            let hubs = hubs_near(j.map, j.desk.faction, j.view, &[]);
            if !outcome.add(j.raise(Line::Raise, self.list.raise, None, hubs))
                || !outcome.last_started
            {
                break;
            }
        }
        outcome.tell(j, standing);
    }
}

impl Judgement<'_> {
    /// 시킨 일의 자리를 적는다.
    fn note(&mut self, task: Task) {
        match task {
            Task::Factory { at, .. } => {
                self.sites.insert((at, None));
            }
            Task::Rail { a, b, .. } => {
                self.sites.insert((a, Some(b)));
            }
            Task::Raise { at, corps, .. } => self.raising.push((at, corps)),
        }
    }

    pub(super) fn cost(&self, task: Task) -> i64 {
        remaining(self.map, self.view, &job(task))
    }

    /// 재고 채우기: 남은 것에서 목표만큼을 떼어 두고, 무리마다 목표에 찼는지 본다.
    fn guard(&mut self, permille: i64, standing: &mut Standing) {
        self.guarded = true;
        let mut filled = true;
        for pool in 0..self.books.pools() {
            let goal = part(self.books.storage[pool], permille);
            self.short[pool] = self.books.stock[pool] < goal;
            self.above[pool] = self.books.storage[pool] - goal;
            self.enough[pool] = half_full(self.map, self.above[pool], self.books.hubs[pool]);
            self.left[pool] -= goal;
            // 생산품이 모이지 않는 무리는 차지 않는다. 그것을 기다리지 않는다.
            if self.books.income[pool] > 0 {
                filled &= !self.short[pool];
                standing.done += self.books.stock[pool].min(goal);
                standing.goal += goal;
            }
        }
        standing.progress = match filled {
            true => Progress::Met,
            false => Progress::Working,
        };
    }

    /// 한 무리의 재고로 이 일들을 시킨다. `ticks`는 가장 빨리 끝낼 때 걸리는 틱이다.
    fn start(&mut self, line: Line, tasks: &[Task], cost: i64, ticks: i64) -> Option<Try> {
        let pool = tasks.first().and_then(|&t| self.books.pool_of(&job(t)));
        let Some(pool) = pool else {
            return Some(Try::Short(false));
        };
        if self.room.min(self.line_room) < tasks.len() {
            return None;
        }
        if !self.affords(pool, cost, ticks) {
            let turn = self.in_turn(pool);
            self.save_up(pool);
            return Some(Try::Short(turn));
        }
        for &task in tasks {
            self.begin(line, task, pool);
        }
        Some(Try::Started)
    }

    /// 이 무리에서 공장 하나를 짓고 있다. 들어올 것을 세는 땅이면 그 몫을 적는다.
    fn builds(&mut self, pool: Pool) {
        if self.endless[pool] {
            self.pace[pool] += self.map.economy.factory_pace;
        }
    }

    /// 시킬 것으로 적고, 값을 대는 무리에서 뗀다.
    pub(super) fn begin(&mut self, line: Line, task: Task, pool: Pool) {
        self.left[pool] -= self.cost(task);
        self.busy[pool] = true;
        match task {
            Task::Raise { unit_type, .. } => {
                self.pace[pool] += self.map.unit_type(unit_type).raise_pace;
            }
            Task::Factory { .. } => self.builds(pool),
            Task::Rail { .. } => {}
        }
        self.room -= 1;
        self.line_room -= 1;
        self.note(task);
        self.tasks.push((line, task));
    }

    /// 지난 틱에 만들 수 있던 양과 만들지 못한 양. 사단 창설이 쓸 수 없는 무리의 것은 뺀다: 거기서 버리는 것을 세면, 본토의
    /// 공장이 모두 돌아도 더 짓지 않는다. 틱이 끝난 재고로 어림한 것이라, 가득 찬 칸에서 막 나간 것이 있으면 조금 어긋난다.
    fn idle(&self, mustering: &[bool]) -> (i64, i64) {
        let (mut potential, mut wasted) = (self.view.faction.potential, self.view.faction.wasted);
        for (index, province) in self.view.provinces.iter().enumerate() {
            let pool = self.books.pool(ProvinceId::from_index(index));
            let (Some(own), Some(pool)) = (province.own, pool) else {
                continue;
            };
            if province.factory == 0 || mustering[pool] {
                continue;
            }
            let economy = &self.map.economy;
            let output = Map::at_level(&economy.factory_output, province.factory);
            potential -= output;
            wasted -= output - output.min(economy.storage(province.hub) - own.stock);
        }
        (potential.max(0), wasted.max(0))
    }

    /// 끝없는 줄이, 사단을 만드는 무리에서 남는 것을 다 쓴다.
    fn take_the_rest(&mut self, mustering: &[bool]) {
        for pool in (0..mustering.len()).filter(|&pool| mustering[pool]) {
            (self.taken[pool], self.dry[pool]) = (true, true);
        }
    }

    /// 끝없는 줄이 쓰지 못하는데 생산품은 모이는 땅이 있는가.
    fn leaves_some(&self) -> bool {
        let mut pools = 0..self.books.pools();
        let gathers = |p: Pool| self.books.income[p] > 0 && self.books.storage[p] > 0;
        pools.any(|p| !self.taken[p] && gathers(p))
    }

    /// 이 무리에서 지금 줄의 차례가 왔는가. 위의 줄이 다 쓰거나, 재고가 아직 목표에 차지 않았으면 아니다.
    pub(super) fn in_turn(&self, pool: Pool) -> bool {
        !self.dry[pool] && !(self.guarded && self.short[pool])
    }

    /// 재고를 채우는 줄의 아래에서, 목표를 넘은 재고로 이 값의 일을 하는가.
    ///
    /// 값을 다 대면 한다. 작은 무리에서는 가득 차도 목표를 넘은 것이 값에 못 미칠 수 있다. 그래서 줄마다
    /// 하나는, 목표 위의 자리가 절반 차면 시작한다. 도중에 재고가 목표 아래로 내려가면 멈췄다가
    /// ([`Production::overdrawn`]), 다시 차면 잇는다([`Self::resumes`]).
    ///
    /// 끝없이 쓰는 줄(사단 창설)은 일을 하는 동안(`ticks`) 들어올 것도 센다. 벌인 일들이 들어오는 만큼만 쓰면 재고는
    /// 줄지 않는다. 이미 쌓인 것만 세면, 들어오는 것이 많은 나라에서도 만드는 사단이 몇뿐이라 남는 것이 쌓여 공장이 선다.
    /// 끝이 있는 줄은 세지 않는다: 들어오는 것을 모두 가져가 아래의 창설에 남는 것이 없다.
    fn spares(&self, pool: Pool, cost: i64, ticks: i64) -> bool {
        let left = self.left[pool];
        let first = !self.busy[pool] && left >= self.enough[pool];
        let pays = left >= cost || first;
        let pace = cost / ticks.max(1);
        !self.short[pool] && (pays || self.endless[pool] && self.comes_in(pool, cost, pace, ticks))
    }

    /// 남은 재고에 `ticks` 동안 들어올 것을 더하면 틱당 `pace`를 받는 사단 하나의 값을 다 대는가. 들어올 것은 목표 위에 반나절
    /// 치([`HEADROOM`])가 쌓여 있을 때만 믿는다.
    fn comes_in(&self, pool: Pool, cost: i64, pace: i64, ticks: i64) -> bool {
        let pace = self.pace[pool] + pace;
        let over = self.books.stock[pool] + self.above[pool] - self.books.storage[pool];
        let coming = wide(self.books.income[pool]) * wide(ticks);
        let piled = wide(over) >= wide(pace) * wide(HEADROOM);
        piled && wide(self.left[pool]) + coming >= wide(cost)
    }

    /// 재고를 채우느라 멈춰 둔 일을 이제 잇는가. `cost`는 남은 값이다.
    ///
    /// 창설이면 어느 줄의 것이든 새로 시작하는 사단과 같은 자로 잰다. 이을 때만 쌓인 것으로 재면 새것이 늘 먼저 문턱을 넘어,
    /// 반쯤 만든 사단이 쌓인다. 벌인 일이 먼저이므로 위의 줄이 모으는 중이어도 잇는다. 잇지 못하면 이 무리에서는 새 사단을
    /// 시작하지 않는다.
    fn resumes(&mut self, pool: Pool, job: &Job, cost: i64) -> bool {
        let Job::Raise { unit_type, .. } = *job else {
            // 생산 시설은 다른 줄의 것이면 들어올 것을 세지 않는다([`Self::spares`]).
            let factory = matches!(job, Job::Factory { .. });
            let ticks = if factory {
                cost / self.map.economy.factory_pace
            } else {
                0
            };
            return self.spares(pool, cost, ticks);
        };
        let unit = self.map.unit_type(unit_type);
        let (pace, ticks) = (unit.raise_pace, unit.raise_cost / unit.raise_pace);
        let pays = self.spares(pool, cost, 0) || self.comes_in(pool, cost, pace, ticks);
        let go = !self.short[pool] && pays;
        match go {
            true => self.pace[pool] += pace,
            // 들어오는 것이 없으면 기다려도 더 쌓이지 않는다.
            false if self.books.income[pool] == 0 => {}
            false => {
                self.waiting[pool] = true;
                self.behind[pool] = true;
            }
        }
        go
    }

    /// 모자란 생산품이 모일 동안 아래의 줄은 기다린다. 이 줄의 일이 철도에 막혀 있으면 그러지 않는다:
    /// 모아도 닿지 않고, 막힌 철도는 아래의 줄이 푼다.
    pub(super) fn save_up(&mut self, pool: Pool) {
        self.dry[pool] |= !self.choked[pool];
    }

    /// 남은 재고와, 일을 하는 동안 들어올 것이 값을 다 대는가. 그래야 벌인 일들이 서로 굶지 않는다.
    ///
    /// 들어오는 것이 적은 무리에서는 그 줄에 벌인 일이 하나도 없으면 하나를 먼저 시킨다: 들어오는
    /// 것을 받을 곳이 있어야 한다. 재고를 채우는 줄의 아래는 [`Self::spares`]가 정한다.
    pub(super) fn affords(&self, pool: Pool, cost: i64, ticks: i64) -> bool {
        if self.dry[pool] {
            return false;
        }
        if self.guarded {
            return self.spares(pool, cost, ticks);
        }
        let income = self.books.income[pool];
        let funds = wide(self.left[pool]) + wide(income) * wide(ticks);
        funds >= wide(cost) || (funds > 0 && income > 0 && !self.busy[pool])
    }

    /// 이 군단의 새 사단을 만들 허브. 앞의 것부터 본다.
    ///
    /// 새 사단이 군단까지 걸어갈 수 있는 곳만이다. 군단의 땅은 그 사단이 가장 많이 선 땅이다. 선 수가 같거나 선 사단이 아직
    /// 없으면 만들고 있는 것이 많은 땅이고, 그것도 같으면 번호가 가장 작은 칸이 든 땅이다. 선 것과 만들고 있는 것을 함께 세면,
    /// 전선 채우기가 건너편의 빈 칸을 채우려고 시킨 것 때문에 아무도 없는 땅이 군단의 땅이 된다.
    ///
    /// 전선을 맡았으면 그 전선이 걸친 땅 가운데서 고르고 전선의 칸에서 가까운 순으로, 아니면 사단에서 가까운 순으로 본다.
    /// 그런 땅에 선 사단도 만들고 있는 것도 없으면 어디든 그 군단의 땅이 될 수 있다. 전선의 어느 칸에서든 이어진 허브를, 전선도
    /// 없으면 큰 허브부터 본다.
    fn hubs_for(&self, lands: &Lands<'_>, corps: ArmyId) -> Vec<ProvinceId> {
        let (home, from) = self.home_of(lands, corps);
        let mut hubs = hubs_near(self.map, self.desk.faction, self.view, &from);
        hubs.retain(|&hub| home.is_none_or(|home| lands.of_cell(hub) == Some(home)));
        hubs
    }

    /// 군단의 땅과, 허브를 가까운 순으로 볼 때 떠나는 칸들([`Self::hubs_for`]). 땅이 `None`이면 아직 정해지지 않았다.
    fn home_of(&self, lands: &Lands<'_>, corps: ArmyId) -> (Option<Land>, Vec<ProvinceId>) {
        let members = self.desk.divisions.iter();
        let members = members.filter(|d| d.corps == Some(corps));
        let stands: Vec<_> = members.map(|d| d.location).collect();
        let raising = self.raising.iter().filter(|r| r.1 == Some(corps));
        let raising: Vec<_> = raising.map(|r| r.0).collect();
        let front = front_of(self.map, self.desk, corps);
        let fronts: Option<BTreeSet<Land>> = front
            .as_ref()
            .map(|cells| cells.iter().filter_map(|&p| lands.of_cell(p)).collect());
        // 땅마다 (선 사단, 만들고 있는 사단).
        let mut troops: BTreeMap<Land, (usize, usize)> = BTreeMap::new();
        let stood = stands.iter().map(|&p| (p, (1, 0)));
        for (p, (here, coming)) in stood.chain(raising.iter().map(|&p| (p, (0, 1)))) {
            for land in lands.around(p) {
                if fronts.as_ref().is_none_or(|fronts| fronts.contains(&land)) {
                    let count = troops.entry(land).or_default();
                    *count = (count.0 + here, count.1 + coming);
                }
            }
        }
        let home = troops.iter().max_by_key(|&(&land, &n)| (n, Reverse(land)));
        let home = home.map(|(&land, _)| land);
        (home, front.unwrap_or_else(|| [stands, raising].concat()))
    }

    /// 군단에 넣을 사단을 `hubs`의 앞에서부터 만든다. 허브가 한꺼번에 만들 수 있는 만큼을 다
    /// 쓰고 있거나 재고가 모자라면 그다음 허브를 본다.
    fn raise(
        &mut self,
        line: Line,
        unit_type: UnitTypeId,
        corps: Option<ArmyId>,
        hubs: Vec<ProvinceId>,
    ) -> Option<Raised> {
        if hubs.is_empty() {
            return Some(Raised::NoHub);
        }
        if hubs.iter().all(|&at| self.gathers(at)) {
            return Some(Raised::Gathering);
        }
        let hubs: Vec<_> = hubs.into_iter().filter(|&at| !self.gathers(at)).collect();
        let unit = self.map.unit_type(unit_type);
        let (cost, pace) = (unit.raise_cost, unit.raise_pace);
        let ticks = cost / pace;
        let (mut short, mut barren) = (None, false);
        for at in hubs {
            let level = self.view.provinces[at.index()].hub;
            let most = usize::from(level).max(1);
            let here = self.raising.iter().filter(|&&(p, _)| p == at).count();
            let open = here < most
                && !self.jammed.contains(&at)
                && !self.avoided.contains(&(line, at))
                && self.stocked(at);
            let Some(pool) = self.books.pool(at).filter(|_| open) else {
                continue;
            };
            if self.behind[pool] {
                // 멈춰 둔 사단이 먼저다. 그 줄이 철도에 막혀 있으면 아래의 줄은 기다리지 않으므로 여기서 세우지 않는다.
                short = Some(short.unwrap_or(false) || self.in_turn(pool));
                continue;
            }
            if !self.affords(pool, cost, ticks) {
                // 어느 허브의 재고로든 모이면 만든다. 그동안 아래의 줄은 기다린다. 만드는 것이 없는 땅에 하나를 만들
                // 재고도 없으면 기다려도 모이지 않는다.
                let turn = self.in_turn(pool);
                if self.books.income[pool] == 0 && self.books.stock[pool] < cost {
                    barren = true;
                } else {
                    short = Some(short.unwrap_or(false) || turn);
                }
                self.save_up(pool);
                continue;
            }
            let task = Task::Raise {
                at,
                unit_type,
                corps,
            };
            return self.start(line, &[task], cost, ticks).map(Raised::Tried);
        }
        Some(match short {
            Some(turn) => Raised::Tried(Try::Short(turn)),
            None if barren => Raised::Tried(Try::Barren),
            None => Raised::Busy,
        })
    }

    /// 자리가 있어도 이 허브들에서는 사단을 만들 수 없는가. 그 까닭을 돌려준다. 아무것도 시키지 않고 재고도 떼지 않는다.
    fn hopeless(&self, unit_type: UnitTypeId, hubs: &[ProvinceId]) -> Option<Raised> {
        let cost = self.map.unit_type(unit_type).raise_cost;
        let barren = |pool: Pool| self.books.income[pool] == 0 && self.books.stock[pool] < cost;
        if hubs.is_empty() {
            Some(Raised::NoHub)
        } else if hubs.iter().all(|&at| self.gathers(at)) {
            Some(Raised::Gathering)
        } else if hubs
            .iter()
            .filter(|&&at| !self.gathers(at))
            .all(|&at| self.books.pool(at).is_some_and(barren))
        {
            Some(Raised::Tried(Try::Barren))
        } else {
            None
        }
    }

    /// 플레이어가 먼저 모으는 칸인가.
    fn gathers(&self, at: ProvinceId) -> bool {
        self.rally.binary_search(&at).is_ok()
    }

    /// 이 허브가 거의 찼는가([`CROWDED`]).
    fn brims(&self, hub: ProvinceId) -> bool {
        let province = &self.view.provinces[hub.index()];
        let storage = Map::at_level(&self.map.economy.hub_storage, province.hub);
        province
            .own
            .is_some_and(|own| own.stock * 1000 >= storage * CROWDED)
    }

    /// 이 허브의 재고가 이어진 땅의 평균(저장량에 견준 비율)의 절반은 되는가. 사단 하나의 값은 크고 구간은
    /// 좁으므로, 있는 곳에서 만드는 것이 빠르다.
    fn stocked(&self, hub: ProvinceId) -> bool {
        let province = &self.view.provinces[hub.index()];
        let storage = Map::at_level(&self.map.economy.hub_storage, province.hub);
        let (Some(own), Some(pool)) = (province.own, self.books.pool(hub)) else {
            return false;
        };
        // 먼저 모으는 칸은 뺀다. 가득 찬 채로 있어, 함께 세면 쓸 수 있는 허브가 모두 빈 것으로 보인다.
        let (mut stock, mut room) = (self.books.stock[pool], self.books.storage[pool]);
        for &at in &self.rally {
            let province = &self.view.provinces[at.index()];
            // 허브가 없는 공장의 칸은 처음부터 세지 않았다([`Books::stock`]).
            let counted = province.hub > 0 && self.books.pool(at) == Some(pool);
            if let Some(own) = province.own.filter(|_| counted) {
                stock -= own.stock;
                room -= self.map.economy.storage(province.hub);
            }
        }
        2 * wide(own.stock) * wide(room) >= wide(stock) * wide(storage)
    }

    /// 이 군단에 들어갈, 만드는 중인 사단의 수. 직접 시킨 것도 센다.
    fn coming(&self, corps: ArmyId) -> usize {
        let into = |&&(_, army): &&(ProvinceId, Option<ArmyId>)| army == Some(corps);
        self.raising.iter().filter(into).count()
    }
}

/// 사단 하나를 만들어 보려 한 결과.
#[derive(Clone, Copy)]
pub(super) enum Raised {
    Tried(Try),
    /// 이어진 허브가 없다.
    NoHub,
    /// 이어진 허브가 모두 플레이어가 먼저 모으는 곳이다.
    Gathering,
    /// 허브마다 한꺼번에 만들 수 있는 만큼 만들고 있거나, 생산품이 거기까지 닿지 못하고 있다.
    Busy,
}

/// 줄 하나를 따진 결과를 모은다.
#[derive(Default)]
pub(super) struct Outcome {
    started: bool,
    /// 재고가 모자랐는가. 차례가 온 무리가 하나라도 있으면 참이 든다.
    short: Option<bool>,
    no_hub: bool,
    /// 이어진 허브가 모두 먼저 모으는 곳이었는가.
    gathering: bool,
    /// 허브마다 만들 수 있는 만큼 만들고 있는가.
    busy: bool,
    /// 더 시킬 수 없었는가.
    full: bool,
    given_up: bool,
    barren: bool,
    last_started: bool,
}

impl Outcome {
    /// 플레이어가 취소해 건너뛰는 것이 있으면 적는다.
    pub(super) fn give_up(&mut self, given_up: bool) {
        self.given_up |= given_up;
    }

    /// 처음 상태. `given_up`이면 플레이어가 취소해 건너뛰는 것이 있다.
    pub(super) fn refused(given_up: bool) -> Self {
        Self {
            given_up,
            ..Self::default()
        }
    }

    /// 아직 하나도 시켜 보지 않았는가.
    fn untried(&self) -> bool {
        let Self {
            started,
            short,
            no_hub,
            gathering,
            busy,
            full,
            given_up: _, // 시켜 보기 전에 적는다
            barren,
            last_started: _,
        } = *self;
        !(started || short.is_some() || no_hub || gathering || busy || full || barren)
    }

    /// 결과 하나를 더한다. 더 시켜 볼 자리가 있으면 참이다. `None`은 벌인 일이 한도에 닿은 것이다.
    pub(super) fn add(&mut self, tried: Option<impl Into<Raised>>) -> bool {
        self.last_started = false;
        let Some(tried) = tried.map(Into::into) else {
            self.full = true;
            return false;
        };
        match tried {
            Raised::Tried(Try::Started) => {
                self.started = true;
                self.last_started = true;
            }
            Raised::Tried(Try::Short(turn)) => {
                self.short = Some(self.short.unwrap_or(false) || turn);
            }
            Raised::Tried(Try::Barren) => self.barren = true,
            Raised::NoHub => self.no_hub = true,
            Raised::Gathering => self.gathering = true,
            Raised::Busy => self.busy = true,
        }
        true
    }

    pub(super) fn tell(self, j: &Judgement<'_>, standing: &mut Standing) {
        standing.progress = self.progress(j);
    }

    fn progress(&self, j: &Judgement<'_>) -> Progress {
        if self.started || self.busy {
            Progress::Working
        } else if self.full {
            // 한 번에 시키는 수를 위의 줄이 다 썼으면 다음에 따질 때 차례가 온다.
            match j.tasks.len() == MOST_AT_ONCE {
                true => Progress::Waiting,
                false => Progress::Crowded,
            }
        } else if let Some(turn) = self.short {
            match turn {
                true => Progress::Saving,
                false => Progress::Waiting,
            }
        } else if self.gathering {
            Progress::Gathering // 플레이어가 풀 수 있는 것을 앞세운다
        } else if self.no_hub {
            Progress::NoHub
        } else if self.barren {
            Progress::Barren
        } else if self.given_up {
            Progress::GivenUp
        } else {
            Progress::Met
        }
    }
}

impl From<Try> for Raised {
    fn from(tried: Try) -> Self {
        Self::Tried(tried)
    }
}

/// 실행 중인 전선 하나.
struct Front {
    /// 지킬 칸. 번호 순이다.
    cells: Vec<ProvinceId>,
    corps: Vec<Corps>,
    /// 지킬 칸 가운데 이 전선의 사단이 자리로 맡은 것.
    posts: BTreeSet<ProvinceId>,
    /// 지킬 칸에 자리가 없는 사단이 선 칸과 그 군단: 아직 받지 못했거나, 후퇴하며 잃었거나, 직접 명령을 받고 있다. 곧
    /// 돌아와, 거기서 걸어갈 수 있는 빈 칸을 채울 것으로 본다.
    idle: Vec<(ProvinceId, ArmyId)>,
}

struct Corps {
    id: ArmyId,
    /// 사단마다 선 칸.
    troops: Vec<ProvinceId>,
    /// 야전군이 나눠 준 칸. 혼자 맡은 군단이면 전선의 칸 모두다.
    cells: Vec<ProvinceId>,
}

impl Front {
    fn divisions(&self) -> usize {
        self.corps.iter().map(|c| c.troops.len()).sum()
    }

    /// 이 전선의 칸 가운데 이 군단의 사단이 맡는 것인가. 야전군의 전선이면 제 구간의 칸과, 아직 아무에게도 나누지 않은
    /// 칸이다.
    fn holds(&self, corps: ArmyId, p: ProvinceId) -> bool {
        let mut holders = self
            .corps
            .iter()
            .filter(|c| c.cells.contains(&p))
            .peekable();
        let free = holders.peek().is_none();
        self.cells.binary_search(&p).is_ok() && (free || holders.any(|c| c.id == corps))
    }
}

pub(super) fn count(n: usize) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

/// 군단에 든 사단의 수. 후퇴 중이거나 직접 명령을 받은 사단도 그 군단의 것이다.
fn members(desk: &Desk, corps: ArmyId) -> usize {
    let of = |d: &&crate::Division| d.corps == Some(corps);
    desk.divisions.iter().filter(of).count()
}

/// 실행 중인 전선과 그것을 맡은 군단들. 야전군의 전선이면 따로 명령을 받지 않은 소속 군단이 맡는다.
fn fronts(map: &Map, desk: &Desk) -> Vec<Front> {
    let mut fronts = Vec::new();
    for (index, army) in desk.armies.iter().enumerate() {
        if army.dissolved || !army.running {
            continue;
        }
        let Some(cells) = desk.wanted(map, index) else {
            continue;
        };
        let followers = desk.armies.iter().filter(|a| !a.field);
        let followers = followers.filter(|a| army::effective(&desk.armies, a.id) == Some(index));
        let corps: Vec<Corps> = followers
            .map(|c| Corps {
                id: c.id,
                troops: {
                    let of = desk.divisions.iter().filter(|d| d.corps == Some(c.id));
                    of.map(|d| d.location).collect()
                },
                cells: match army.field {
                    false => cells.clone(),
                    true => {
                        let shares = army.sectors.iter().filter(|s| s.1 == c.id);
                        shares.map(|s| s.0).collect()
                    }
                },
            })
            .collect();
        if corps.is_empty() {
            continue;
        }
        let (mut posts, mut idle) = (BTreeSet::new(), Vec::new());
        for d in &desk.divisions {
            let Some(of) = d.corps.filter(|&id| corps.iter().any(|c| c.id == id)) else {
                continue;
            };
            match d.post.filter(|p| cells.binary_search(p).is_ok()) {
                Some(post) => _ = posts.insert(post),
                None => idle.push((d.location, of)),
            }
        }
        fronts.push(Front {
            idle,
            posts,
            cells,
            corps,
        });
    }
    fronts
}

/// 전선들이 맡은 칸 가운데 어느 전선의 사단도 지키지 않는 칸.
fn unmanned(fronts: &[Front]) -> BTreeSet<ProvinceId> {
    let all = fronts.iter().flat_map(|f| f.cells.iter().copied());
    let kept = |p: &ProvinceId| fronts.iter().any(|f| f.posts.contains(p));
    all.filter(|p| !kept(p)).collect()
}

/// 이 땅들(`reach`)로 걸어갈 수 있는 이 군단의 사단 하나가 설, 전선의 빈 칸을 하나 뺀다. 그런 칸이 없으면 거짓이다.
fn fill(
    open: &mut BTreeSet<ProvinceId>,
    front: &Front,
    lands: &Lands<'_>,
    corps: ArmyId,
    reach: &[Land],
) -> bool {
    let fits = |p: &&ProvinceId| {
        let land = lands.of_cell(**p);
        open.contains(p) && land.is_some_and(|l| reach.contains(&l)) && front.holds(corps, **p)
    };
    let cell = front.cells.iter().find(fits).copied();
    cell.is_some_and(|p| open.remove(&p))
}

/// 우리 칸만 밟고 서로 걸어갈 수 있는 땅 하나의 번호.
type Land = usize;

/// 우리 칸을 걸어서 이어지는 것끼리 나눈 것. 전선의 사단은 자리까지 우리 칸으로만 걸으므로([`crate::placement`]),
/// 다른 땅의 빈 칸에는 서지 못한다.
struct Lands<'a> {
    map: &'a Map,
    /// 칸마다의 땅. 우리 칸이 아니면 `None`이다.
    of: Vec<Option<Land>>,
}

impl<'a> Lands<'a> {
    fn of(map: &'a Map, desk: &Desk) -> Self {
        let mut of = vec![None; desk.control.len()];
        let mut lands = 0;
        for start in (0..of.len()).map(ProvinceId::from_index) {
            if !desk.ours(start) || of[start.index()].is_some() {
                continue;
            }
            of[start.index()] = Some(lands);
            let mut queue = vec![start];
            while let Some(here) = queue.pop() {
                for road in map.roads(here) {
                    let to = road.to;
                    if road.passable() && desk.ours(to) && of[to.index()].is_none() {
                        of[to.index()] = Some(lands);
                        queue.push(to);
                    }
                }
            }
            lands += 1;
        }
        Self { map, of }
    }

    fn of_cell(&self, p: ProvinceId) -> Option<Land> {
        self.of[p.index()]
    }

    /// 여기 선 사단이 걸어갈 수 있는 땅. 적의 칸에서 싸우는 중이면 그 이웃의 땅 모두이고, 같은 땅은 한 번이다.
    fn around(&self, p: ProvinceId) -> Vec<Land> {
        match self.of_cell(p) {
            Some(land) => vec![land],
            None => {
                let beside = self.map.roads(p).iter().filter(|r| r.passable());
                let mut lands: Vec<_> = beside.filter_map(|r| self.of_cell(r.to)).collect();
                lands.sort_unstable();
                lands.dedup();
                lands
            }
        }
    }
}

/// 군단이 맡은 전선의 칸. 야전군이 나눠 줬으면 그 군단의 구간이다.
fn front_of(map: &Map, desk: &Desk, corps: ArmyId) -> Option<Vec<ProvinceId>> {
    let index = army::effective(&desk.armies, corps)?;
    let army = &desk.armies[index];
    let cells = desk.wanted(map, index)?;
    let mine = army.sectors.iter().filter(|s| s.1 == corps);
    let mine: Vec<_> = mine.map(|s| s.0).collect();
    Some(if mine.is_empty() { cells } else { mine })
}

/// 플레이어가 철거하는 허브.
fn razed_hubs(view: &View) -> Vec<ProvinceId> {
    let works = view.faction.works.iter();
    let razed = works.filter_map(|w| match w.job {
        Job::Demolish {
            what: Structure::Hub(at),
            ..
        } => Some(at),
        _ => None,
    });
    razed.collect()
}

/// `from`에서 우리 땅으로 이어진 허브를 가까운 순으로. 거리가 같으면 번호 순이다. `from`이 비어 있으면
/// 어디서 만들어도 되므로 큰 허브부터다. 교전 중인 허브와 플레이어가 철거하는 허브는 뺀다: 허브가 없어지면 거기서 만들던
/// 사단도 사라진다.
fn hubs_near(map: &Map, faction: FactionId, view: &View, from: &[ProvinceId]) -> Vec<ProvinceId> {
    let province = |p: ProvinceId| &view.provinces[p.index()];
    let ours = |p: ProvinceId| province(p).controller == Some(faction);
    let razed = razed_hubs(view);
    let stays = |p: ProvinceId| province(p).hub > 0 && !razed.contains(&p);
    let hub = |p: ProvinceId| ours(p) && stays(p) && !province(p).in_battle;
    if from.is_empty() {
        let all = (0..view.provinces.len()).map(ProvinceId::from_index);
        let mut hubs: Vec<_> = all.filter(|&p| hub(p)).collect();
        hubs.sort_by_key(|&p| Reverse(province(p).hub));
        return hubs;
    }
    let mut seen = vec![false; view.provinces.len()];
    let mut ring: Vec<ProvinceId> = Vec::new();
    // 적 칸에서 싸우는 사단이면 그 칸의 이웃부터다.
    for &p in from {
        if !seen[p.index()] {
            seen[p.index()] = true;
            ring.push(p);
        }
    }
    let mut found = Vec::new();
    // 한 걸음씩 넓힌다. 고리마다 번호 순으로 세워 같은 거리의 차례를 정한다.
    while !ring.is_empty() {
        ring.sort_unstable();
        found.extend(ring.iter().copied().filter(|&p| hub(p)));
        let mut wider = Vec::new();
        for road in ring.iter().flat_map(|&p| map.roads(p)) {
            let to = road.to;
            if road.passable() && ours(to) && !seen[to.index()] {
                seen[to.index()] = true;
                wider.push(to);
            }
        }
        ring = wider;
    }
    found
}

/// 우리 칸마다 전선까지의 걸음 수. 남의 땅이나 주인 없는 땅과 맞댄 칸이 0이다. 맞댄 칸이 없는 땅이면
/// `None`이다.
fn depth(map: &Map, desk: &Desk) -> Vec<Option<usize>> {
    let mut depth = vec![None; desk.control.len()];
    let mut queue = Vec::new();
    let border = |road: &crate::Road| road.passable() && !desk.ours(road.to);
    for p in (0..desk.control.len()).map(ProvinceId::from_index) {
        if desk.ours(p) && map.roads(p).iter().any(border) {
            depth[p.index()] = Some(0);
            queue.push((p, 0));
        }
    }
    let mut next = 0;
    while let Some(&(p, steps)) = queue.get(next) {
        next += 1;
        for road in map.roads(p) {
            if road.passable() && desk.ours(road.to) && depth[road.to.index()].is_none() {
                depth[road.to.index()] = Some(steps + 1);
                queue.push((road.to, steps + 1));
            }
        }
    }
    depth
}

/// 곱하기 전의 양. 로더는 허브 하나의 저장량을 100만(안에서는 10억)까지, 사단 하나가 걸리는 틱을 1억까지 받는다. 무리의
/// 재고와 저장량을 곱하거나 들어오는 것에 틱을 곱하면 i64를 넘는다.
pub(super) fn wide(amount: i64) -> i128 {
    i128::from(amount)
}

/// 양의 `permille`‰.
pub(super) fn part(amount: i64, permille: i64) -> i64 {
    let part = wide(amount) * wide(permille) / 1000;
    i64::try_from(part).unwrap_or(i64::MAX)
}

pub(super) fn job(task: Task) -> Job {
    match task {
        Task::Factory { at, level } => Job::Factory { at, level },
        Task::Rail { a, b, level } => Job::Rail { a, b, level },
        Task::Raise {
            at,
            unit_type,
            corps,
        } => Job::Raise {
            at,
            unit_type,
            army: corps,
            progress: 0,
        },
    }
}

/// 시킬 일 하나를 서버의 명령으로. 어느 줄이 시켰는지 표지를 붙인다.
fn order(desk: &Desk, line: Line, task: Task, aim: [Option<ProvinceId>; 2]) -> Order {
    let by = Some(ByList {
        mark: line.mark(),
        aim,
    });
    match task {
        Task::Factory { at, level } => Order::Build {
            facility: Build::Factory,
            provinces: vec![at],
            level,
            by,
        },
        Task::Rail { a, b, level } => Order::BuildRail {
            route: vec![a, b],
            level,
            by,
        },
        Task::Raise {
            at,
            unit_type,
            corps,
        } => Order::Raise {
            at,
            unit_type,
            army: corps.map(|id| desk.named(id)),
            count: 1,
            by,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::part;

    /// 로더가 받는 칸(1677만)마다 가장 큰 허브가 있는 무리의 저장량으로도 넘치지 않는다.
    #[test]
    fn a_part_of_the_largest_storage_does_not_overflow() {
        let storage = (1 << 24) * 1_000_000 * sim::PRODUCT;
        assert_eq!(part(storage, 900), storage / 10 * 9);
        assert_eq!(part(1999, 500), 999);
    }
}
