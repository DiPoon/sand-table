//! 플레이어가 계획을 고치는 명령의 적용. 받을 수 없으면 아무것도 바꾸지 않는다.

use alloc::collections::VecDeque;
use alloc::vec::Vec;

use sim::{ArmyId, CorpsRef, DivisionId, Membership, ProvinceId};

use crate::army::{self, AfterRally, Army, Wait, find};
use crate::desk::Desk;
use crate::division::{Assignment, Division};
use crate::lifecycle::finish_queue;
use crate::map::Map;
use crate::objectives::{self, Mission, Task};
use crate::order::{MAX_WAYPOINTS, Order, Refusal};
use crate::path::{self, Pathfinder};
use crate::placement::share_border;

impl Desk {
    /// 명령 하나를 지금의 전황에서 검사하고 적용한다.
    pub(crate) fn order(
        &mut self,
        map: &Map,
        pathfinder: &mut Pathfinder,
        order: &Order,
    ) -> Result<(), Refusal> {
        match order {
            &Order::Move {
                division,
                destination,
            } => {
                self.send_division(map, pathfinder, division, destination)?;
                self.fleets.detach(division);
                self.leave_gathering(&[division]);
                Ok(())
            }
            &Order::Recall { division } => {
                // 직접 명령을 거둔 사단은 바다에 모이는 군단도 다시 부른다. 거둘 것이 없는 사단에는 아무 일도 없다.
                let index = self.commandable(division)?;
                if self.divisions[index].assignment == Assignment::Manual {
                    self.call_back(division);
                }
                self.recall_from_escort(map, pathfinder, division)?;
                // 군함을 잃고 기다리던 사단도 여기서 군단으로 돌아간다: `recall_ship`이 기다림을 지운다.
                self.recall_ship(division);
                Ok(())
            }
            &Order::MoveNext {
                division,
                destination,
            } => {
                self.send_division_next(map, pathfinder, division, destination)?;
                self.fleets.detach(division);
                self.leave_gathering(&[division]);
                Ok(())
            }
            Order::Assign { divisions, to } => {
                self.assign(map, divisions, *to)?;
                self.rouse(|_, d| divisions.contains(&d.id));
                Ok(())
            }
            Order::DissolveCorps { army } => self.dissolve(*army),
            Order::AssignShips { ships, fleet } => self.assign_ships(map, ships, *fleet),
            &Order::MoveFleet { fleet, destination } => {
                self.send_fleet(map, pathfinder, fleet, destination, false)
            }
            &Order::MoveFleetNext { fleet, destination } => {
                self.send_fleet(map, pathfinder, fleet, destination, true)
            }
            &Order::RecallFleet { fleet } => self.recall_fleet(map, fleet),
            &Order::WatchFleet { fleet, on } => self.watch_fleet(fleet, on),
            Order::Chase { ships, prey, at } => self.chase(map, pathfinder, ships, prey, *at),
            Order::Escort { ships, troops, to } => {
                self.escort(map, pathfinder, ships, troops, *to)?;
                self.leave_gathering(troops);
                Ok(())
            }
            _ => {
                let mut armies = self.armies.clone();
                self.register(map, &mut armies, order)?;
                self.adopt(map, armies, order);
                if let Order::Start { army }
                | Order::MoveArmy { army, .. }
                | Order::MoveArmyNext { army, .. } = *order
                {
                    self.rouse(|desk, d| {
                        let corps = d.corps.and_then(|id| find(&desk.armies, id));
                        let corps = corps.map(|i| &desk.armies[i]);
                        corps.is_some_and(|a| a.id == army || a.parent == Some(army))
                    });
                }
                Ok(())
            }
        }
    }

    /// 명령을 받을 수 있는 우리 사단의 칸 번호.
    pub(crate) fn commandable(&self, id: DivisionId) -> Result<usize, Refusal> {
        let index = self.find_division(id).ok_or(Refusal::NotYourDivision)?;
        if self.divisions[index].retreating {
            return Err(Refusal::DivisionRetreating);
        }
        Ok(index)
    }

    /// 사단의 우클릭. 하던 일과 쌓아 둔 목적지를 바꾼다.
    pub(crate) fn send_division(
        &mut self,
        map: &Map,
        pathfinder: &mut Pathfinder,
        id: DivisionId,
        to: ProvinceId,
    ) -> Result<(), Refusal> {
        let index = self.commandable(id)?;
        let from = self.divisions[index].location;
        if to.index() >= map.provinces.len() {
            return Err(Refusal::UnknownProvince);
        }
        let path = if to == from {
            // 목적지가 지금 위치면 멈추라는 명령이다.
            VecDeque::new()
        } else {
            let unit = map.unit_type(self.divisions[index].unit_type);
            pathfinder
                .find_direct(map, unit, |p| self.ours(p), from, to)
                .ok_or(Refusal::NoPath)?
        };
        self.set_out(map, index, path);
        Ok(())
    }

    /// 직접 받은 명령으로 이 길을 가게 한다. 하던 일과 쌓아 둔 목적지를 바꾼다.
    pub(crate) fn set_out(&mut self, map: &Map, index: usize, path: VecDeque<ProvinceId>) {
        self.take_out(map, index);
        let d = &mut self.divisions[index];
        if let Some(corps) = d.corps.and_then(|id| find(&self.armies, id)) {
            self.armies[corps].redeploy = true;
        }
        d.post = None;
        d.waypoints.clear();
        d.onward.clear();
        // 적 칸에서 싸우는 사단에게 멈추라는 명령은 그 칸을 계속 치라는 명령이다.
        d.assignment = if path.is_empty() && d.entered_from.is_none() {
            Assignment::Idle
        } else {
            Assignment::Manual
        };
        d.landing = false;
        d.walk(path);
    }

    /// 사단의 `X`: 직접 내린 명령과 쌓아 둔 목적지를 거두고 군단의 지휘로 돌려보낸다. 적 칸에서 싸우던
    /// 사단은 스스로 물러나는데, 군단의 작전이 그 칸을 치고 있으면 다음 배치가 그 싸움을 맡긴다.
    ///
    /// 바다에 떠 있는 사단은 내릴 때까지 가던 길을 간다. 군단이 있어도 작전은 바다의 사단을 배치하지 않아, 거두면 바다 한가운데에
    /// 남는다. 바다에서는 조직력이 돌아오지 않는다. 내릴 곳을 찍지 않았으면 거기 선다. 모으고 있는 군단은 바다에 있는 사단도 부르므로 바로 거둔다. 아직 땅에 있는
    /// 사단은 배를 타지 않고 군단으로 돌아간다.
    pub(crate) fn recall(&mut self, map: &Map, id: DivisionId) -> Result<(), Refusal> {
        let index = self.commandable(id)?;
        self.take_out(map, index);
        let d = &self.divisions[index];
        let owner = army::followed(&self.armies, d);
        let called = owner.is_some_and(|i| self.armies[i].destination.is_some());
        // 바다 칸에 막 닿아 쌓아 둔 다음 길을 받기 직전에는 갈 길이 비어 있다.
        let goes_on = self.is_sailing(map, d) || !d.waypoints.is_empty();
        let crossing = map.is_sea(d.location) && goes_on;
        let d = &mut self.divisions[index];
        // 다시 나누라고 따로 적지 않는다: 직접 명령을 거둔 사단은 자리를 지키는 사단이 아니므로
        // 다음 배치가 그 군단을 늘 다시 나눈다.
        if d.assignment == Assignment::Manual {
            if crossing && called {
                d.join_gathering();
            } else if crossing {
                d.finish_crossing(map);
            } else {
                d.waypoints.clear();
                d.stop();
            }
        }
        Ok(())
    }

    /// 사단의 `Shift`+우클릭. 길은 떠날 때 찾는다.
    pub(crate) fn send_division_next(
        &mut self,
        map: &Map,
        pathfinder: &mut Pathfinder,
        id: DivisionId,
        to: ProvinceId,
    ) -> Result<(), Refusal> {
        let index = self.commandable(id)?;
        let before = self.divisions[index].clone();
        self.take_out(map, index);
        let sent = self.add_waypoint(map, pathfinder, index, to);
        if sent.is_err() {
            self.divisions[index] = before; // 받지 않은 명령은 아무것도 바꾸지 않는다
        }
        sent
    }

    fn add_waypoint(
        &mut self,
        map: &Map,
        pathfinder: &mut Pathfinder,
        index: usize,
        to: ProvinceId,
    ) -> Result<(), Refusal> {
        let d = &self.divisions[index];
        // 거둬진 길에 잇는 것이 아니다. 새 명령이다.
        if d.assignment != Assignment::Manual || d.landing() {
            return self.send_division(map, pathfinder, d.id, to);
        }
        let last = d.waypoints.last().or(d.path.back()).copied();
        let last = last.unwrap_or(d.location);
        let naval = map.unit_type(d.unit_type).naval;
        check_waypoint(map, naval, last, to, d.waypoints.len())?;
        if last != to {
            let d = &mut self.divisions[index];
            d.waypoints.push(to);
            d.landing = false; // 그 칸에서 멈추지 않고 이어 간다
        }
        Ok(())
    }

    /// 사단들을 군단에 넣거나 뺀다. 새 군단의 번호는 서버가 붙이므로, 다음 뷰까지는 명령이 없는
    /// 군단([`Army::FOUNDING`])에 있는 것으로 둔다.
    pub(crate) fn assign(
        &mut self,
        map: &Map,
        divisions: &[DivisionId],
        to: Membership,
    ) -> Result<(), Refusal> {
        let corps = match to {
            Membership::Independent => None,
            Membership::New => {
                let corps = self
                    .armies
                    .iter()
                    .filter(|a| !a.field && !a.dissolved)
                    .count();
                let founding = usize::try_from(self.founding).unwrap_or(usize::MAX);
                if corps.saturating_add(founding) >= Army::MAX_CORPS {
                    return Err(Refusal::CorpsFull);
                }
                Some(Army::FOUNDING)
            }
            Membership::Corps(CorpsRef { id, founded }) => {
                let army = &self.armies[self.own(id)?];
                if army.field {
                    return Err(Refusal::InvalidFormation);
                }
                if army.founded != Some(founded) {
                    return Err(Refusal::Stale);
                }
                Some(id)
            }
        };
        let own: Vec<_> = divisions
            .iter()
            .filter_map(|&id| self.find_division(id))
            // 군함은 군단에 들지 않는다. 서버도 건너뛴다.
            .filter(|&i| !map.unit_type(self.divisions[i].unit_type).naval)
            .collect();
        if own.is_empty() {
            return Err(Refusal::NotYourDivision);
        }
        self.founding += u32::from(to == Membership::New);
        for index in own {
            let owner = self.owner(&self.divisions[index]);
            self.take_out(map, index);
            self.transfer(map, index, corps);
            self.call_back(self.divisions[index].id);
            if let Some(before) = owner {
                self.end_left_rally(before);
            }
        }
        Ok(())
    }

    /// 군단을 해체하기로 한다. 서버가 해체할 때까지 걸어 둔 것은 남겨 둔다([`Desk::leaving`]).
    pub(crate) fn dissolve(&mut self, corps: CorpsRef) -> Result<(), Refusal> {
        let CorpsRef { id, founded } = corps;
        let i = self.own(id)?;
        if self.armies[i].field {
            return Err(Refusal::InvalidFormation);
        }
        if self.armies[i].founded != Some(founded) {
            return Err(Refusal::Stale);
        }
        self.leave(id);
        Ok(())
    }

    /// 해체를 기다리는 군단으로 적는다.
    pub(crate) fn leave(&mut self, corps: ArmyId) {
        if let Some(i) = find(&self.armies, corps) {
            self.armies[i].dissolved = true;
            self.leaving.push(corps);
        }
    }

    /// 해체하라고 한 군단을 해체하지 않는다. 서버가 거부했거나, 아직 뷰에 있다. 해체하라고 한 군단이 아니면 거짓이다.
    pub(crate) fn keep(&mut self, corps: ArmyId) -> bool {
        let Some(at) = self.leaving.iter().position(|&id| id == corps) else {
            return false;
        };
        self.leaving.remove(at);
        if let Some(i) = find(&self.armies, corps) {
            self.armies[i].dissolved = false;
        }
        true
    }

    /// 해체하라고 한 군단들이 해체된 모습으로 바꾼다. 사단들은 군단 없이 남아 하던 일을 마친다([`Desk::release`]). 걸어 둔 작전과
    /// 야전군의 소속은 없어진다. 야전군에는 군단이 하나도 남지 않아도 된다: 마지막 군단을 떼어 냈을 때와 같다.
    pub(crate) fn disband(&mut self, map: &Map) {
        for id in core::mem::take(&mut self.leaving) {
            let Some(i) = find(&self.armies, id) else {
                continue;
            };
            for index in 0..self.divisions.len() {
                if self.divisions[index].corps == Some(id) {
                    self.release(map, index);
                }
            }
            // 야전군의 국경을 따로 맡던 군단이면 먼저 뺀다. 작전을 비운 다음에는 그랬는지 알 수 없어, 야전군이 자리를 다시 나눈다.
            let parent = self.armies[i].parent;
            let parent = parent.and_then(|field| find(&self.armies, field));
            if parent.is_some_and(|field| share_border(&self.armies[i], &self.armies[field])) {
                attach(&mut self.armies, i, None);
            }
            self.armies[i].clear();
            self.armies[i].dissolved = true;
        }
    }

    /// 해체를 기다리는 군단의 사단이면 먼저 군단에서 뺀다. 따로 명령을 받는 사단이고, 해체가 거부돼도 그 명령은 남는다. 거부되면
    /// 다음 뷰에서 군단으로 돌아온다.
    fn take_out(&mut self, map: &Map, index: usize) {
        let corps = self.divisions[index].corps;
        if corps.is_some_and(|id| self.leaving.contains(&id)) {
            self.release(map, index);
        }
    }

    /// 해체한 군단의 사단을 군단에서 뺀다. 걷고 있던 길은 직접 받은 명령처럼 끝까지 걷는다. 다음 일을 줄 군단이 없으므로,
    /// 거두면 길 한가운데에 흩어져 선다.
    ///
    /// 무너진 뒤 회복을 기다리는 사단은 적지 앞까지만 간다. 다시 공격하게 하는 것은 군단의 일이었다. 배를 탄 사단은 내린 데서 선다.
    pub(crate) fn release(&mut self, map: &Map, index: usize) {
        let d = &self.divisions[index];
        let path = match d.assignment {
            Assignment::Recovering => self.route(map, d).into(),
            _ => d.path.clone(),
        };
        let (progress, ends) = (d.progress, d.off_duty() || d.retreating || path.is_empty());
        // 배를 탄 사단은 처음 닿는 땅까지만 간다. `transfer`가 정한 길을 그대로 둔다.
        let ends = ends || self.is_crossing(map, d);
        let mut onward = d.beyond().to_vec();
        self.transfer(map, index, None);
        if !ends {
            let d = &mut self.divisions[index];
            d.post = None;
            d.assignment = Assignment::Manual;
            (d.path, d.progress) = (path, progress);
            // 걷던 길이 거쳐 갈 바다 칸에서 끝나면, 거기 서지 않고 다음 해안까지 간다.
            let ashore = onward.iter().position(|&p| !map.is_sea(p));
            if let Some(ashore) = ashore
                && d.path.back().is_some_and(|&p| map.is_sea(p))
            {
                onward.truncate(ashore + 1);
                d.waypoints = onward;
                d.landing = true;
            }
        }
    }

    /// 사단을 군단으로 옮긴다. 옛 군단에서 받은 자리는 버리고, 다음 배치가 새 군단의 자리를 준다.
    /// 적 칸으로 걷고 있거나 거기서 싸우던 사단은 그 일을 직접 받은 명령처럼 마친 다음에 새 군단을
    /// 따른다. 배를 타고 있던 사단도 내릴 때까지는 가던 길을 간다: 거두면 바다 한가운데에 선다.
    pub(crate) fn transfer(&mut self, map: &Map, index: usize, corps: Option<ArmyId>) {
        let invading = {
            let d = &self.divisions[index];
            d.progress > 0
                && d.next_province()
                    .is_some_and(|p| !self.ours(p) && !map.is_sea(p))
        };
        let d = &self.divisions[index];
        let waits = self.awaits_at_sea(map, d);
        let sailing = self.is_sailing(map, d) || waits;
        let d = &mut self.divisions[index];
        if d.corps == corps {
            return;
        }
        for id in [d.corps, corps].into_iter().flatten() {
            if let Some(i) = find(&self.armies, id) {
                self.armies[i].redeploy = true;
            }
        }
        d.corps = corps;
        if d.off_duty() && !waits {
            return;
        }
        if d.retreating {
            d.forget();
        } else if d.entered_from.is_some() || invading {
            d.post = None;
            d.assignment = Assignment::Manual;
            d.path.truncate(usize::from(d.progress > 0));
        } else if sailing {
            d.finish_crossing(map);
        } else if corps.is_none() {
            d.stop();
        } else {
            // 걷던 길은 남긴다. 새 자리로 가는 첫 걸음이 같으면 진행도가 이어진다.
            d.post = None;
            if d.assignment == Assignment::Recovering {
                d.assignment = Assignment::Rally;
            }
        }
    }

    /// 배를 타고 있거나 막 타는 중이고, 갈 길이 남았는가. 회복을 기다리는 사단은 배를 타고 있어도 갈 길이 없다.
    fn is_sailing(&self, map: &Map, d: &Division) -> bool {
        let boarding = d.progress > 0 && d.next_province().is_some_and(|p| map.is_sea(p));
        !d.retreating && (map.is_sea(d.location) || boarding) && !self.route(map, d).is_empty()
    }

    /// 거쳐 가는 바다 칸에 닿아 군단의 나머지를 기다리거나, 다음 길을 받기 직전인가. 갈 길은 비어 있지만 아직 건너는 중이다.
    /// 해안에서 져 물러난 사단은 다시 갈 길을 지닌 채 쉬므로 그렇지 않다.
    fn awaits_at_sea(&self, map: &Map, d: &Division) -> bool {
        let stands = d.path.is_empty() && !d.retreating && map.is_sea(d.location);
        stands && !d.beyond().is_empty()
    }

    /// 건너는 중인가. 명령이 거둬져도 내릴 때까지 간다.
    pub(crate) fn is_crossing(&self, map: &Map, d: &Division) -> bool {
        self.is_sailing(map, d) || self.awaits_at_sea(map, d)
    }

    /// 우리 조직의 칸 번호.
    fn own(&self, id: ArmyId) -> Result<usize, Refusal> {
        own(&self.armies, id)
    }

    /// 조직의 명령을 사본 `armies`에 적용해 본다.
    fn register(&self, map: &Map, armies: &mut Vec<Army>, order: &Order) -> Result<(), Refusal> {
        let id = match order {
            // 위에서 따로 다룬다.
            Order::Move { .. }
            | Order::MoveNext { .. }
            | Order::Recall { .. }
            | Order::AssignShips { .. }
            | Order::MoveFleet { .. }
            | Order::MoveFleetNext { .. }
            | Order::RecallFleet { .. }
            | Order::WatchFleet { .. }
            | Order::Chase { .. }
            | Order::Escort { .. }
            | Order::Assign { .. }
            | Order::SetProduction(_)
            | Order::TakeWorks { .. }
            | Order::Rally { .. }
            | Order::ForbidWaters { .. }
            | Order::Favor { .. }
            | Order::Receive { .. }
            | Order::DissolveCorps { .. }
            | Order::Dropped(_)
            | Order::Cancelled { .. } => return Ok(()),
            Order::Queue { army, .. }
            | Order::Replace { army, .. }
            | Order::Start { army }
            | Order::Stop { army }
            | Order::Cancel { army }
            | Order::MoveArmy { army, .. }
            | Order::MoveArmyNext { army, .. }
            | Order::CreateField { army }
            | Order::DisbandField { army }
            | Order::AttachCorps { army, .. }
            | Order::AssignSector { army, .. } => *army,
        };
        let i = own(armies, id)?;
        // 야전군의 국경을 따로 맡은 군단인가. 명령 뒤에도 그대로면 야전군에게는 달라진 것이 없다.
        let apart = |armies: &[Army]| {
            let field = armies[i].parent.and_then(|f| find(armies, f));
            field.is_some_and(|f| share_border(&armies[i], &armies[f]))
        };
        let was_apart = apart(armies);
        let army = &armies[i];
        let designate = |task: &Task| {
            let mission =
                objectives::designate(map, &self.control, self.sites(), self.faction, task);
            mission.ok_or(match task {
                Task::Front(_) | Task::Border(_) => Refusal::InvalidLine,
                Task::Occupy(_) | Task::Destroy(_) => Refusal::InvalidTarget,
            })
        };
        match order {
            Order::Queue { order_id, task, .. } => {
                if army.queue.last().is_some_and(Mission::persistent) {
                    return Err(Refusal::Persistent);
                }
                if army.queue.len()
                    > usize::try_from(map.rules.max_queued).expect("예약 개수는 16 이하")
                {
                    return Err(Refusal::PlanFull);
                }
                // 미접수 입력이 먼저 거부돼도 연속 편집이 다른 임무로 옮겨가지 않게 한다.
                let next = army
                    .last_order_id
                    .checked_add(1)
                    .ok_or(Refusal::StaleOrder)?;
                if next != *order_id {
                    return Err(Refusal::StaleOrder);
                }
                let m = designate(task)?;
                let a = &mut armies[i];
                // 모으던 중이면 목록에만 더한다. 작전은 실행할 때 시작하는 것이지 맡길 때가 아니다.
                if a.queue.is_empty() && a.destination.is_none() {
                    a.redeploy = true;
                    if !a.blocked() {
                        a.wait = Some(Wait::Start);
                    }
                }
                a.tell_nothing();
                a.push_order(next, m);
            }
            Order::Replace { order_id, task, .. } => {
                let at = army
                    .order_ids
                    .binary_search(order_id)
                    .map_err(|_| Refusal::StaleOrder)?;
                let previous = &army.queue[at];
                if matches!(previous, Mission::Breached) {
                    return Err(Refusal::NoObjective);
                }
                if matches!(previous, Mission::Occupy(_))
                    && matches!(task,Task::Occupy(v) if v.is_empty())
                {
                    // 집결하는 중이면 집결은 그대로 간다.
                    if at == 0 && army.destination.is_none() {
                        armies[i].clear();
                    } else {
                        armies[i].remove_order(at);
                        if armies[i].queue.is_empty() {
                            finish_queue(&mut armies[i]);
                        }
                    }
                } else {
                    let m = designate(task)?;
                    if m.persistent() && at + 1 < army.queue.len() {
                        return Err(Refusal::Persistent);
                    }
                    let a = &mut armies[i];
                    if at == 0 {
                        a.redeploy = true;
                        a.pins.clear();
                        a.forget_sectors();
                    }
                    a.queue[at] = m;
                    a.tell_nothing();
                }
            }
            Order::Start { .. } => {
                if army.queue.is_empty() && !army.blocked() {
                    return Err(Refusal::NoObjective);
                }
                let a = &mut armies[i];
                if !a.running {
                    a.running = !a.queue.is_empty();
                    a.wait = None;
                    // 모으던 중이면 그만두고 하던 작전으로 돌아간다.
                    a.stop_gathering();
                    a.redeploy = true;
                    a.tell_nothing();
                }
            }
            Order::Stop { .. } => {
                // 따로 맡긴 작전이 없어도, 모인 다음에 야전군의 작전으로 돌아가지 않게 할 수 있다.
                let follows = army.destination.is_some() && army.parent.is_some();
                if army.queue.is_empty() && !follows || army.wait == Some(Wait::Failed) {
                    return Err(Refusal::NoObjective);
                }
                // 모으던 중이면 모으는 것은 끝까지 가고, 그 뒤에 작전을 잇지 않는다.
                if army.destination.is_some() {
                    armies[i].after_rally = AfterRally::Stopped;
                } else {
                    armies[i].halt();
                }
            }
            Order::Cancel { .. } => armies[i].clear(),
            Order::MoveArmy { destination, .. } => {
                if destination.index() >= map.provinces.len() {
                    return Err(Refusal::UnknownProvince);
                }
                if !map.passable(*destination) && !map.is_sea(*destination) {
                    return Err(Refusal::NoPath);
                }
                armies[i].rally(*destination, map.is_sea(*destination));
            }
            Order::MoveArmyNext { destination, .. } => {
                let Some(current) = army.destination else {
                    let destination = *destination;
                    let start = Order::MoveArmy {
                        army: id,
                        destination,
                    };
                    return self.register(map, armies, &start);
                };
                let last = army.waypoints.last().copied().unwrap_or(current);
                check_waypoint(map, false, last, *destination, army.waypoints.len())?;
                if last != *destination {
                    armies[i].waypoints.push(*destination);
                }
            }
            Order::CreateField { .. } => {
                if army.field {
                    return Err(Refusal::InvalidFormation);
                }
                let field = found_field(armies).ok_or(Refusal::InvalidFormation)?;
                attach(armies, i, Some(field));
            }
            Order::DisbandField { .. } => {
                if !army.field {
                    return Err(Refusal::InvalidFormation);
                }
                for child in armies.iter_mut().filter(|a| a.parent == Some(id)) {
                    child.parent = None;
                    child.redeploy |= !busy(child);
                }
                armies[i].clear();
                armies[i].dissolved = true;
            }
            Order::AttachCorps { field, .. } => {
                if army.field
                    || field.is_some_and(|f| !own(armies, f).is_ok_and(|j| armies[j].field))
                {
                    return Err(Refusal::InvalidFormation);
                }
                if army.parent != *field {
                    attach(armies, i, *field);
                }
            }
            Order::AssignSector {
                province, corps, ..
            } => {
                if !army.field
                    || corps.is_some_and(|c| {
                        !own(armies, c).is_ok_and(|j| armies[j].parent == Some(id))
                    })
                {
                    return Err(Refusal::InvalidFormation);
                }
                if !matches!(army.queue.first(), Some(front @ Mission::Front { .. }) if front.holds(*province))
                {
                    return Err(Refusal::InvalidTarget);
                }
                let a = &mut armies[i];
                a.pins.retain(|&(p, _)| p != *province);
                if let Some(c) = corps {
                    a.pins.push((*province, *c));
                    a.pins.sort_unstable();
                }
                a.redeploy = true;
            }
            Order::Move { .. }
            | Order::MoveNext { .. }
            | Order::Recall { .. }
            | Order::AssignShips { .. }
            | Order::MoveFleet { .. }
            | Order::MoveFleetNext { .. }
            | Order::RecallFleet { .. }
            | Order::WatchFleet { .. }
            | Order::Chase { .. }
            | Order::Escort { .. }
            | Order::Assign { .. }
            | Order::SetProduction(_)
            | Order::TakeWorks { .. }
            | Order::Rally { .. }
            | Order::ForbidWaters { .. }
            | Order::Favor { .. }
            | Order::Receive { .. }
            | Order::DissolveCorps { .. }
            | Order::Dropped(_)
            | Order::Cancelled { .. } => {}
        }
        // 편입과 차출은 `attach`가 따로 정했다.
        let attached = matches!(order, Order::AttachCorps { .. });
        if let Some(j) = armies[i].parent.and_then(|f| find(armies, f))
            && !attached
            && !(was_apart && apart(armies))
        {
            armies[j].redeploy = true;
        }
        Ok(())
    }

    /// 고친 계획으로 바꾼다. 따르던 조직이 바뀐 사단은 하던 일을 거둔다. 배를 타고 있던 사단은 내릴 때까지 가던 길을 간
    /// 다음에 배치를 받는다: 작전은 배를 타지 않으므로, 거두면 바다 한가운데에 선 채로 남는다. 플레이어가 명령을 거둘 때
    /// ([`Order::Cancel`])도 바다에 뜬 사단은 내린 다음에 서고, 아직 땅에 있으면 배를 타지 않는다([`Desk::recall`]과 같다).
    /// 사단이 직접 받은 길과 강제 후퇴에는 손대지 않는다.
    fn adopt(&mut self, map: &Map, armies: Vec<Army>, order: &Order) {
        // 이 명령으로 새로 집결하기 시작하는 조직.
        let target = match order {
            Order::MoveArmy { army, .. } => Some(*army),
            // 이미 집결 중이면 뒤에 더할 뿐이고 지금 가는 길은 그대로다.
            Order::MoveArmyNext { army, .. } => find(&self.armies, *army)
                .is_some_and(|i| self.armies[i].destination.is_none())
                .then_some(*army),
            _ => None,
        };
        let cancelled = matches!(order, Order::Cancel { .. });
        let sails = |d: &Division| {
            let sailing = self.is_crossing(map, d);
            sailing && (!cancelled || map.is_sea(d.location))
        };
        let sailing = self
            .divisions
            .iter()
            .map(|d| (sails(d), self.awaits_at_sea(map, d)));
        let sailing: Vec<_> = sailing.collect();
        for (d, (sailing, waits)) in self.divisions.iter_mut().zip(sailing) {
            let Some(corps) = d.corps else {
                continue;
            };
            // 해체를 기다리는 군단의 사단은 이제 이 조직들을 따르지 않는다. 해체가 거부되면 다음에 정할 때 새 계획을 따른다.
            if self.leaving.contains(&corps) {
                continue;
            }
            let new = army::effective(&armies, corps).map(|i| &armies[i]);
            // 이 명령으로 집결하는 사단의 길은 이번 배치가 새로 정한다. 여기서 세우면 같은 적을
            // 계속 치라는 명령에도 하던 공격이 끊긴다.
            let rallied = target.is_some() && new.map(|a| a.id) == target;
            // 앞의 명령이 거둬져 내리러 가던 사단은 바다에서 바로 새 집결을 따른다.
            if rallied && d.landing() {
                d.join_gathering();
            }
            // 후퇴 중인 사단에 남은 것은 집결에 복귀할 때의 회복 대기뿐이다.
            if d.off_duty() && !waits {
                continue;
            }
            let old = army::effective(&self.armies, corps).map(|i| &self.armies[i]);
            if rallied {
                // 새 명령을 받으면 군단의 문턱을 기다리지 않고 공통의 최소 조직력부터 나선다.
                if d.retreating {
                    d.forget();
                } else {
                    if d.assignment == Assignment::Recovering {
                        d.assignment = Assignment::Rally;
                    }
                    // 같은 목적지를 다시 눌러도 지금의 통제권으로 길을 새로 찾는다.
                    d.post = None;
                }
            } else if new.is_none_or(|a| !a.active())
                || old.zip(new).is_none_or(|(a, b)| {
                    // 모으던 것을 그만두고 작전으로 돌아간다.
                    a.id != b.id || (a.destination.is_some() && b.destination.is_none())
                })
            {
                if d.retreating {
                    d.forget();
                } else if sailing {
                    d.finish_crossing(map);
                } else {
                    d.stop();
                }
            }
        }
        self.armies = armies;
    }
}

fn own(armies: &[Army], id: ArmyId) -> Result<usize, Refusal> {
    find(armies, id)
        .filter(|&i| !armies[i].dissolved)
        .ok_or(Refusal::NotYourArmy)
}

/// 군단이 직접 받은 일을 하고 있는가. 그러면 어느 야전군에 들든 사단이 할 일은 그대로이므로, 자리를 다시 나누지 않는다: 다시 나누면
/// 걷던 사단끼리 자리를 바꾸기도 한다.
fn busy(corps: &Army) -> bool {
    corps.independent() && corps.active()
}

/// 군단을 야전군에 넣거나(`None`이면) 뺀다. 그 야전군의 국경을 따로 맡은 군단이면, 야전군은 자리를 다시 나누지 않는다.
pub(crate) fn attach(armies: &mut [Army], i: usize, field: Option<ArmyId>) {
    let id = armies[i].id;
    if let Some(old) = armies[i].parent.and_then(|f| find(armies, f)) {
        let apart = share_border(&armies[i], &armies[old]);
        let previous = &mut armies[old];
        previous.pins.retain(|&(_, c)| c != id);
        previous.sectors.retain(|&(_, c)| c != id);
        previous.line.retain(|&(_, c)| c != id);
        previous.redeploy |= !apart;
    }
    armies[i].parent = field;
    armies[i].redeploy |= !busy(&armies[i]);
    if let Some(new) = field.and_then(|f| find(armies, f)) {
        armies[new].redeploy |= !share_border(&armies[i], &armies[new]);
    }
}

/// 아직 쓰지 않은 첫 자리에 새 야전군을 만들고 번호를 돌려준다. 자리가 없으면 `None`이다. 해체한
/// 자리는 다시 쓰고, 명령 번호는 이어진다.
fn found_field(armies: &mut Vec<Army>) -> Option<ArmyId> {
    for nth in 0..Army::MAX_CORPS {
        let id = Army::field_id(nth);
        match armies.binary_search_by_key(&id, |a| a.id) {
            Ok(i) if armies[i].dissolved => {
                let last_order_id = armies[i].last_order_id;
                armies[i] = Army::field_army(nth);
                armies[i].last_order_id = last_order_id;
                return Some(id);
            }
            Ok(_) => {}
            Err(i) => {
                armies.insert(i, Army::field_army(nth));
                return Some(id);
            }
        }
    }
    None
}

/// `last` 다음에 들를 곳으로 `to`를 더할 수 있는가. `queued`는 이미 쌓인 수다.
///
/// 걸어서나 배로 이어진 곳만 받는다. 떠날 때가 되어 배를 탈 제 해안이 없으면 거기서 멈춘다(`Desk::start_next`).
fn check_waypoint(
    map: &Map,
    naval: bool,
    last: ProvinceId,
    to: ProvinceId,
    queued: usize,
) -> Result<(), Refusal> {
    if to.index() >= map.provinces.len() {
        return Err(Refusal::UnknownProvince);
    }
    if !path::connected(map, naval, last, to) {
        return Err(Refusal::NoPath);
    }
    if last != to && queued >= MAX_WAYPOINTS {
        return Err(Refusal::PlanFull);
    }
    Ok(())
}
