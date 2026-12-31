//! 공세 하나: 어디를 어느 군단으로 칠지 고르고, 잘되는지 따진다.
//!
//! 공세는 플레이어가 쓰는 작전 둘로 한다(operations.md §5).
//!
//! - **길 뚫기**(지역 점령): 그 나라의 공장 도시 하나를 골라, 국경에서 거기로 가는 길의 앞부분을 칠한다.
//!   차지하면 이어서 칠한다. 화면에는 한 도시로 뻗는 쐐기로 보인다.
//! - **본토 섬멸**: 그 나라와의 국경에 보이는 적보다 크게 앞서면 땅 전체를 한꺼번에 친다.
//!
//! 빼앗긴 제 땅을 되찾는 것도 공세 하나다. 빼앗긴 칸을 칠한다. 끊긴 제 사단을 구하는 것과 끊긴 적을
//! 치는 것은 따로 벌이는 작은 공세이고, 그 계획은 `relief.rs`와 `pocket.rs`가 세운다.

use alloc::vec::Vec;

use sim::{ArmyId, FactionId, ProvinceId};
use staff::{Staff, Task, Wait};

use crate::commanders::Duty;
use crate::ground::{Ground, full_power, power};
use crate::organize::{self, Corps};
use crate::tuning;

/// 공세의 목표.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Goal {
    /// 이 나라를 친다.
    Nation(FactionId),
    /// 빼앗긴 제 땅을 되찾는다.
    Home,
    /// 보급이 끊긴 제 사단에게 길을 연다. 다른 공세와 함께 벌일 수 있다.
    Relief,
    /// 보급이 끊긴 적의 땅을 친다. 이것도 다른 공세와 함께 벌일 수 있다.
    Pocket,
}

/// 벌이고 있는 공세.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offensive {
    /// 목표.
    pub goal: Goal,
    /// 맡은 군단과 그 작전의 번호.
    pub corps: Vec<(ArmyId, u64)>,
    /// 차지하려는 칸. 번호 순이다. 본토 섬멸이면 그때의 그 나라 땅이다.
    pub area: Vec<ProvinceId>,
    /// 시작한 틱. 이어서 칠해도 처음 시작한 때 그대로다.
    pub since: u64,
    /// 지금의 칸과 군단을 정한 틱.
    pub planned: u64,
    /// 마지막으로 한 칸을 얻은 틱. 처음에는 치는 곳에 닿을 것으로 보는 틱이라 지금보다 뒤일 수 있다.
    pub gained: u64,
    /// 시작할 때 맡은 군단의 힘.
    pub(crate) power: i64,
    /// 그 땅의 하나뿐인 군단이 국경까지 지키며 치는가. 절반만 치는 데 쓴다.
    lone: bool,
    /// 맡은 군단이 모두 아무 일도 하지 못한 것을 내리 본 횟수.
    stuck: u32,
}

/// 공세의 계획. 아직 아무것도 누르지 않았다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Plan {
    pub goal: Goal,
    pub corps: Vec<ArmyId>,
    pub area: Vec<ProvinceId>,
    pub task: Task,
    /// 맡은 군단의 힘.
    pub power: i64,
    /// 그 땅의 군단이 하나뿐인가.
    pub lone: bool,
    /// 부른 군단이 걸어갈 거리(칸). 군단마다의 평균 가운데 가장 먼 것이다.
    pub walk: u32,
    /// 얼마나 값진가. 목표가 여럿이면 큰 것을 고른다.
    pub worth: i64,
}

/// 공세가 지금 어떤가.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Course {
    /// 계속한다.
    Going,
    /// 맡은 칸을 차지했거나, 칠 땅이 없어졌다.
    Done,
    /// 꺾였다.
    Beaten,
}

/// 군단을 얼마나 부르는가. 모두 ‰이다.
#[derive(Clone, Copy)]
pub(crate) struct Budget {
    /// 그 땅에 있는 군의 이만큼까지만 쓴다.
    pub share: usize,
    /// 보이는 적의 이만큼이 모이면 그만 부른다.
    pub enough: i64,
    /// 남는 군은 다른 국경에 보이는 적의 이만큼은 되어야 한다. 0이면 따지지 않는다.
    pub guard: i64,
}

impl Budget {
    /// 남의 나라를 칠 때. 넉넉한 만큼만 부른다.
    pub fn abroad() -> Self {
        Self {
            share: tuning::SHARE,
            enough: tuning::ENOUGH_RATIO,
            guard: tuning::GUARD_RATIO,
        }
    }

    /// 하나뿐인 전선에서 서로 오래 서 있었을 때. 이길 만한 만큼을 다 부른다.
    pub fn standoff() -> Self {
        Self {
            share: 1000,
            enough: tuning::START_RATIO,
            guard: 0,
        }
    }

    /// 빼앗긴 제 땅을 되찾거나 끊긴 제 사단을 구할 때.
    pub fn home() -> Self {
        Self {
            share: tuning::HOME_SHARE,
            ..Self::abroad()
        }
    }
}

/// 치는 데 쓸 군단들.
pub(crate) struct Force {
    pub corps: Vec<ArmyId>,
    /// 군단의 힘을 더한 것.
    pub power: i64,
    /// 그 땅의 군단이 하나뿐이라 절반은 국경에 남는가.
    pub lone: bool,
    pub walk: u32,
    /// 사단의 수.
    divisions: usize,
}

impl Force {
    /// 치는 데 쓰는 힘.
    pub fn striking(&self) -> i64 {
        striking(self.power, self.lone)
    }
}

fn striking(power: i64, lone: bool) -> i64 {
    if lone { power / 2 } else { power }
}

/// 보이는 적의 힘의 몇 ‰인가. 적이 보이지 않으면 아주 크다.
pub(crate) fn ratio(power: i64, foes: i64) -> i64 {
    power * 1000 / foes.max(1)
}

/// `foes`가 지키는 `area`를 칠 군단을 고른다. 가까운 군단부터, 넉넉해질 때까지 부른다. 얼마까지
/// 쓰는지는 `budget`이 정한다. 군단은 나누지 않으므로 첫 군단만은 그것을 넘어도 되지만, 그래도 [`tuning::KEEP`]은
/// 남아야 한다. 모자라면 `None`이다.
pub(crate) fn muster(
    ground: &Ground,
    corps: &[Corps],
    piece: usize,
    area: &[ProvinceId],
    budget: Budget,
) -> Option<Force> {
    let foes = ground.foes_at(area);
    let here = |p: ProvinceId| ground.piece_of[p.index()] == Some(piece);
    let gates = area.iter().flat_map(|&p| ground.neighbors(p));
    let mut hops = alloc::vec![None; ground.view.provinces.len()];
    for (p, n) in ground.spread(gates, here) {
        hops[p.index()] = Some(n);
    }
    let mut near: Vec<_> = corps
        .iter()
        .filter(|c| c.piece == Some(piece))
        .map(|c| {
            let (mut now, mut full, mut walk, mut count) = (0, 0, 0, 0u32);
            for d in c
                .divisions
                .iter()
                .filter_map(|&id| ground.view.division(id))
            {
                full += full_power(ground.map, d);
                if d.retreating {
                    continue;
                }
                now += power(ground.map, d);
                // 이 땅에 있지 않은 사단은 부를 수 없다.
                if let Some(n) = hops[d.province.index()] {
                    walk += n;
                    count += 1;
                }
            }
            // 사단을 옮기는 중인 군단은 지친 군단처럼 남긴다.
            let now = if c.moving { 0 } else { now };
            (walk / count.max(1), c.id, c.staying(), now, full)
        })
        .collect();
    near.sort_unstable();
    let total: usize = near.iter().map(|c| c.2).sum();
    let lone = near.len() == 1;
    let mut force = Force {
        corps: Vec::new(),
        power: 0,
        lone,
        walk: 0,
        divisions: 0,
    };
    let mut guard = 0;
    for &(walk, id, count, now, full) in &near {
        let within = (force.divisions + count) * 1000 <= total * budget.share;
        let kept = (total - count) * 1000 >= total * tuning::KEEP;
        let room = lone || within || (force.corps.is_empty() && kept);
        let rested = now * 1000 >= full * tuning::READY;
        if rested && room && ratio(force.power, foes) < budget.enough {
            force.corps.push(id);
            force.power += now;
            force.walk = force.walk.max(walk);
            force.divisions += count;
        } else {
            guard += now;
        }
    }
    if lone {
        // 절반은 국경에 남아 지킨다(`with_border`).
        guard = force.striking();
    }
    // 남은 군이 다른 국경에 보이는 적을 견뎌야 한다.
    let others = ground.foes_at(&ground.pieces[piece].border) - foes;
    let safe = guard * 1000 >= others * budget.guard;
    (!force.corps.is_empty() && safe).then_some(force)
}

/// 군단이 하나뿐인 땅에서는 그 군단이 치면서 국경도 지킨다: 국경을 함께 칠하면 지역 점령이 절반을 남긴다.
pub(crate) fn with_border(
    ground: &Ground,
    corps: &[Corps],
    piece: usize,
    area: &[ProvinceId],
) -> Task {
    let mut cells = area.to_vec();
    if corps.iter().filter(|c| c.piece == Some(piece)).count() == 1 {
        cells.extend(&ground.pieces[piece].border);
        cells.sort_unstable();
        cells.dedup();
    }
    Task::Occupy(cells)
}

/// 이어진 우리 땅 `piece`에서 걸어 들어갈 수 있는, `wanted`인 칸.
fn entries(ground: &Ground, piece: usize, wanted: impl Fn(ProvinceId) -> bool) -> Vec<ProvinceId> {
    let border = ground.pieces[piece].border.iter();
    let mut cells: Vec<_> = border
        .flat_map(|&p| ground.neighbors(p))
        .filter(|&q| wanted(q))
        .collect();
    cells.sort_unstable();
    cells.dedup();
    cells
}

/// `nation`을 `budget`만큼으로 칠 계획. 힘이 모자라거나 맞닿지 않았으면 `None`이다.
pub(crate) fn against(
    ground: &Ground,
    corps: &[Corps],
    nation: FactionId,
    budget: Budget,
) -> Option<Plan> {
    let theirs = |p: ProvinceId| ground.open(p) && ground.owner(p) == Some(nation);
    let plans = (0..ground.pieces.len()).filter_map(|piece| {
        let gates = entries(ground, piece, theirs);
        if gates.is_empty() {
            return None;
        }
        let ways = ground.ways(&gates, theirs);
        let cells = (0..ground.view.provinces.len()).map(ProvinceId::from_index);
        // 큰 공장이 먼저이되, 먼 곳은 싸게 친다.
        let worth = |&p: &ProvinceId| {
            let cost = ways.cost[p.index()]?;
            Some((
                ground.factory(p) * 100_000 / (100 + cost),
                core::cmp::Reverse(cost),
            ))
        };
        let (value, _, aim) = cells
            .filter_map(|p| worth(&p).map(|(value, cost)| (value, cost, core::cmp::Reverse(p))))
            .max()?;
        let aim = aim.0;
        // 그 도시와 이어진 땅만 친다. 떨어진 조각은 섬멸에도 길에도 들지 않는다.
        let land = ground.spread([aim], theirs);
        let mut land: Vec<_> = land.into_iter().map(|(p, _)| p).collect();
        land.sort_unstable();
        // 보낼 수 있는 것을 다 보냈을 때 얼마나 앞서는가.
        let most = Budget {
            enough: i64::MAX,
            ..budget
        };
        let contact = gates.iter().copied();
        let contact: Vec<_> = contact.filter(|p| land.binary_search(p).is_ok()).collect();
        let contact = ground.foes_at(&contact);
        let (area, task, force) = match muster(ground, corps, piece, &land, most) {
            // 크게 앞서면 땅 전체를 한꺼번에 친다. 군단이 하나뿐이면 국경이 비므로 그러지 않는다.
            Some(force)
                if ratio(force.striking(), contact) >= tuning::OVERWHELM_RATIO
                    && force.corps.len() > 1
                    && land.len() <= force.divisions * tuning::BREADTH =>
            {
                (land, Task::Destroy(aim), force)
            }
            _ => {
                let path = ways.path(aim);
                let head = &path[..path.len().min(tuning::DEPTH)];
                let beside = head.iter().flat_map(|&p| ground.neighbors(p).chain([p]));
                let mut area: Vec<_> = beside.filter(|&p| theirs(p)).collect();
                area.sort_unstable();
                area.dedup();
                let force = muster(ground, corps, piece, &area, budget)?;
                let task = with_border(ground, corps, piece, &area);
                (area, task, force)
            }
        };
        let ahead = ratio(force.striking(), ground.foes_at(&area));
        (ahead >= tuning::START_RATIO).then(|| Plan {
            goal: Goal::Nation(nation),
            corps: force.corps,
            area,
            task,
            power: force.power,
            lone: force.lone,
            walk: force.walk,
            worth: (value + 1) * ahead.min(tuning::OVERWHELM_RATIO),
        })
    });
    best(plans)
}

/// 빼앗긴 제 땅을 되찾을 계획. `home`은 제 땅인가다. 이어진 덩어리마다 따로 따져 할 만한 것 가운데 가장 값진
/// 것을 고른다: 한 곳에 강한 적이 들어섰다고 약한 적이 든 곳까지 내버려 두지 않는다.
pub(crate) fn recover(
    ground: &Ground,
    corps: &[Corps],
    home: impl Fn(ProvinceId) -> bool,
) -> Option<Plan> {
    let lost = |p: ProvinceId| home(p) && ground.open(p) && ground.hostile(p);
    let groups = (0..ground.pieces.len()).flat_map(|piece| {
        let mut gates = entries(ground, piece, lost);
        let mut groups = Vec::new();
        while let Some(&first) = gates.first() {
            let group = ground.spread([first], lost);
            let (near, rest): (Vec<_>, Vec<_>) = gates
                .iter()
                .partition(|&&p| group.iter().any(|&(q, _)| p == q));
            let near = ground.spread(near, lost).into_iter();
            let mut area: Vec<_> = near.take(tuning::HOME_AREA).map(|(p, _)| p).collect();
            area.sort_unstable();
            groups.push((piece, area));
            gates = rest;
        }
        groups
    });
    let plans = groups.filter_map(|(piece, area)| {
        let force = muster(ground, corps, piece, &area, Budget::home())?;
        let ahead = ratio(force.striking(), ground.foes_at(&area));
        let factories: i64 = area.iter().map(|&p| ground.factory(p)).sum();
        (ahead >= tuning::HOME_RATIO).then(|| Plan {
            goal: Goal::Home,
            corps: force.corps,
            task: with_border(ground, corps, piece, &area),
            power: force.power,
            lone: force.lone,
            walk: force.walk,
            worth: i64::try_from(area.len()).unwrap_or(i64::MAX) + factories * 10,
            area,
        })
    });
    best(plans)
}

/// 가장 값진 것. 같으면 앞의 땅의 것이다(제 땅끼리라 다른 나라와 견주는 것이 아니다).
pub(crate) fn best(plans: impl Iterator<Item = Plan>) -> Option<Plan> {
    plans.reduce(|a, b| if b.worth > a.worth { b } else { a })
}

impl Offensive {
    /// 계획대로 누른다. `before`는 이어 가는 앞의 공세다: 그 군단은 하던 움직임을 잇고, 이번에 쓰지 않는
    /// 군단은 국경으로 돌려보낸다.
    pub(crate) fn launch(
        plan: Plan,
        before: Option<Self>,
        tick: u64,
        staff: &mut Staff,
    ) -> Option<Self> {
        let since = before.as_ref().map_or(tick, |b| b.since);
        if let Some(before) = before {
            let kept = |id: ArmyId| plan.corps.contains(&id);
            before.call_off(staff, |id| !kept(id));
        }
        let corps: Vec<_> = plan
            .corps
            .iter()
            .filter_map(|&id| Some((id, organize::assign(staff, id, plan.task.clone())?)))
            .collect();
        (!corps.is_empty()).then_some(Self {
            goal: plan.goal,
            corps,
            area: plan.area,
            since,
            planned: tick,
            // 닿기 전에는 한 칸도 얻을 수 없다.
            gained: tick + u64::from(plan.walk) * tuning::WALK,
            power: plan.power,
            lone: plan.lone,
            stuck: 0,
        })
    }

    /// 군단의 작전을 거둔다. 군단은 야전군의 전선으로 돌아간다.
    pub(crate) fn call_off(&self, staff: &mut Staff, which: impl Fn(ArmyId) -> bool) {
        for &(army, _) in self.corps.iter().filter(|&&(id, _)| which(id)) {
            organize::press(staff, staff::Order::Cancel { army });
        }
    }

    pub(crate) fn uses(&self, id: ArmyId) -> bool {
        self.corps.iter().any(|&(corps, _)| corps == id)
    }

    /// 맡은 군단이 하는 일. 따로 벌이는 작은 공세(구하기, 끊긴 적 치기)는 며칠이면 끝나므로 묻지 않는다.
    pub(crate) fn duty(&self) -> Duty {
        match self.goal {
            Goal::Nation(_) if !self.lone => Duty::Strike,
            _ => Duty::Both,
        }
    }

    /// 잘되고 있는가. `taken`은 지난번에 따진 뒤에 우리 것이 된 칸인가다.
    pub(crate) fn course(
        &mut self,
        ground: &Ground,
        staff: &Staff,
        taken: impl Fn(ProvinceId) -> bool,
    ) -> Course {
        let tick = ground.view.tick;
        if self.area.iter().any(|&p| taken(p)) {
            self.gained = self.gained.max(tick);
        }
        // 참모가 작전을 끝냈거나(그 나라의 땅이 없어졌다) 멈췄으면(가둔 땅이 다시 열렸다) 거기까지다.
        let on = |&(id, order): &(ArmyId, u64)| {
            organize::army(staff, id).is_some_and(|a| a.running && a.order_ids.contains(&order))
        };
        self.corps.retain(on);
        let left = |&p: &ProvinceId| match self.goal {
            Goal::Nation(nation) => ground.owner(p) == Some(nation),
            _ => ground.hostile(p),
        };
        let left = self.area.iter().copied().filter(|p| left(p)).count();
        let done = (self.area.len() - left) * 1000 >= self.area.len() * tuning::DONE;
        if self.corps.is_empty() || left == 0 || (done && matches!(self.goal, Goal::Nation(_))) {
            return Course::Done;
        }
        let ours = ground.troops().filter(|d| !d.retreating).filter(|d| {
            d.own
                .as_ref()
                .and_then(|o| o.army)
                .is_some_and(|id| self.uses(id))
        });
        let now: i64 = ours.map(|d| power(ground.map, d)).sum();
        let worn = now * 1000 < self.power * tuning::WORN;
        let ahead = ratio(striking(now, self.lone), ground.foes_at(&self.area));
        let outmatched = ahead < tuning::OUTMATCHED;
        // 갈 길이나 보낼 사단이 없다고 참모가 알린다. 막 맡긴 것일 수 있으므로 두 번 이어 볼 때까지 기다린다.
        let idle = |&(id, _): &(ArmyId, u64)| {
            let wait = organize::army(staff, id).and_then(|a| a.wait);
            matches!(
                wait,
                Some(Wait::NoPath | Wait::NoDivisions | Wait::NoTargets)
            )
        };
        self.stuck = if self.corps.iter().all(idle) {
            self.stuck + 1
        } else {
            0
        };
        if worn || outmatched || self.stuck >= tuning::STUCK || tick >= self.gained + tuning::STALL
        {
            return Course::Beaten;
        }
        Course::Going
    }
}
