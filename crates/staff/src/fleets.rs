//! 함대: 함께 부리려고 묶어 둔 군함들(operations.md §5.8).
//!
//! 야전군처럼 참모만 아는 묶음이다. 서버는 군함 한 척마다의 이동만 받는다. 군함은 함대 하나에만 들고, 한 척도 남지 않은 함대는
//! 없어진다. 함대에 낸 명령은 그때 든 군함마다 직접 내린 명령이라, 군함을 따로 골라 낸 것과 규칙이 같다.

use alloc::vec::Vec;

use sim::{DivisionId, ProvinceId};

use crate::chase::Chase;
use crate::desk::Desk;
use crate::escort::{Broken, Escort, Landed};
use crate::map::Map;
use crate::order::Refusal;
use crate::path::Pathfinder;
use crate::watch::Watch;

/// 함대 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fleet {
    /// 1부터 [`Fleet::MAX`]까지의 번호. 화면에서 부르는 숫자이기도 하다. 없어진 함대의 번호는 다시 쓴다.
    pub number: u32,
    /// 든 군함. 번호 순이고 비어 있지 않다.
    pub ships: Vec<DivisionId>,
    /// 걸어 둔 지키기.
    pub watch: Option<Watch>,
}

impl Fleet {
    /// 가장 많이 둘 수 있는 함대의 수.
    pub const MAX: u32 = 9;

    /// 적을 본 바다를 지운다. 틱마다 저절로 달라지는 것이라, 정한 것이 바뀌었는지 견줄 때 뺀다.
    pub(crate) fn forget_sighted(&mut self) {
        if let Some(watch) = &mut self.watch {
            watch.sighted.clear();
        }
    }
}

/// 우리 함대들.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Fleets {
    /// 번호 순이다.
    pub list: Vec<Fleet>,
    /// 적 군함을 쫓는 군함들. 함대에 들지 않은 군함도 쫓는다. 첫 군함의 번호 순이다.
    pub chases: Vec<Chase>,
    /// 함께 건너는 군함과 사단들. 첫 사단의 번호 순이다.
    pub escorts: Vec<Escort>,
    /// 이번 뷰에 깨진 호위.
    pub broken: Vec<Broken>,
    /// 적의 칸에서 싸우다가, 군함과 함께 건너라는 우클릭으로 불려 나오는 사단. 스스로 들어간 사단은 불러내지 않으므로 가려 둔다. 맡겨 두는
    /// 계획에는 넣지 않는다: 나오기까지는 몇 틱이고, 그사이에 다시 접속하면 싸움을 잇는다.
    pub called_out: Vec<DivisionId>,
    /// 이번 뷰에 모두 내려 끝난 호위.
    pub landed: Vec<Landed>,
    /// 지난 뷰에 보인, 쫓기는 적과 있던 칸.
    pub sighted: Vec<(DivisionId, ProvinceId)>,
    /// 지금까지 본 군함 가운데 가장 큰 번호. 그보다 큰 것은 새로 만든 군함이다. 함대에 없는 군함이 새것인지, 플레이어가 뺀 것인지를
    /// 다시 접속한 뒤에도 이것으로 가린다.
    pub newest: Option<DivisionId>,
}

impl Fleets {
    /// 다시 접속할 때 이을 것. 뷰 하나에만 쓰는 것은 뺀다.
    pub(crate) fn to_keep(&self) -> Self {
        Self {
            broken: Vec::new(),
            called_out: Vec::new(),
            landed: Vec::new(),
            sighted: Vec::new(),
            ..self.clone()
        }
    }

    pub(crate) fn get(&self, number: u32) -> Option<&Fleet> {
        self.list.iter().find(|fleet| fleet.number == number)
    }

    pub(crate) fn get_mut(&mut self, number: u32) -> Option<&mut Fleet> {
        self.list.iter_mut().find(|fleet| fleet.number == number)
    }

    /// 군함들을 이 함대로 옮긴다. 없던 함대면 새로 만들고, `None`이면 어느 함대에도 두지 않는다.
    fn put(&mut self, ships: &[DivisionId], number: Option<u32>) {
        let had = number.and_then(|number| self.get(number));
        let grows = !had.is_some_and(|fleet| ships.iter().all(|ship| fleet.ships.contains(ship)));
        for fleet in &mut self.list {
            fleet.ships.retain(|ship| !ships.contains(ship));
        }
        if let Some(number) = number {
            let at = self.list.binary_search_by_key(&number, |f| f.number);
            let at = at.unwrap_or_else(|at| {
                let fleet = Fleet {
                    number,
                    ships: Vec::new(),
                    watch: None,
                };
                self.list.insert(at, fleet);
                at
            });
            let fleet = &mut self.list[at];
            if let Some(watch) = &mut fleet.watch
                && grows
            {
                watch.reconsider();
            }
            fleet.ships.extend_from_slice(ships);
            fleet.ships.sort_unstable();
            fleet.ships.dedup();
        }
        self.list.retain(|fleet| !fleet.ships.is_empty());
    }

    /// 쫓기나 호위가 이 군함을 부리는가. 그동안 지키기는 부리지 않는다.
    pub(crate) fn is_led(&self, ship: DivisionId) -> bool {
        self.is_chasing(ship) || self.is_escorting(ship)
    }

    /// 플레이어가 이 군함이나 사단을 따로 보냈다. 쫓기와 호위에서 빠지고, 쉬러 가던 바다도 잊는다. 함대가 전에 나섰던 바다로 보냈더라도 지키기가 돌려세우지 않는다.
    pub(crate) fn detach(&mut self, ship: DivisionId) {
        self.end_chase(&[ship]);
        self.leave_escort(&[ship]);
        let mut fleets = self.list.iter_mut();
        let fleet = fleets.find(|fleet| fleet.ships.contains(&ship));
        if let Some(watch) = fleet.and_then(|fleet| fleet.watch.as_mut()) {
            watch.berths.retain(|&(id, _)| id != ship);
            if watch.out.is_none() {
                watch.bound = None;
            }
        }
    }
}

impl Desk {
    /// 살아 있는 우리 군함인가.
    pub(crate) fn is_ship(&self, map: &Map, id: DivisionId) -> bool {
        let at = self.find_division(id);
        at.is_some_and(|i| map.unit_type(self.divisions[i].unit_type).naval)
    }

    /// 잃은 군함을 함대에서 빼고, 새로 나온 군함은 그 자리에 서 있는 함대에 넣는다. 거기 선 함대가 없으면 함대 없이 둔다.
    pub(crate) fn keep_fleets(&mut self, map: &Map) {
        let mut fleets = core::mem::take(&mut self.fleets);
        for fleet in &mut fleets.list {
            fleet.ships.retain(|&ship| self.is_ship(map, ship));
        }
        fleets.list.retain(|fleet| !fleet.ships.is_empty());
        let known = fleets.newest;
        let ships = self.divisions.iter();
        let ships = ships.filter(|d| map.unit_type(d.unit_type).naval);
        for new in ships.filter(|d| Some(d.id) > known) {
            let stands = |&ship: &DivisionId| {
                let at = self.find_division(ship);
                at.map(|i| &self.divisions[i])
                    .filter(|d| d.location == new.location && !d.retreating)
                    .is_some_and(|d| d.path.is_empty() && d.waypoints.is_empty())
            };
            let mut there = fleets.list.iter();
            let there = there.find(|fleet| {
                let home = fleet.watch.as_ref().map(|watch| watch.home);
                home == Some(new.location) || fleet.ships.iter().any(stands)
            });
            if let Some(number) = there.map(|fleet| fleet.number) {
                fleets.put(&[new.id], Some(number));
            }
            fleets.newest = Some(new.id); // 사단은 번호 순이다
        }
        self.fleets = fleets;
    }

    /// 판이 시작됐다. 같은 칸이나 이웃한 칸에 있는 군함끼리 함대 하나로 묶는다. 번호가 가장 작은 군함이 든 묶음이 1번이고,
    /// 함대가 모자라면 남은 군함은 함대 없이 둔다.
    pub(crate) fn form_fleets(&mut self, map: &Map) {
        let ships = self.divisions.iter();
        let ships = ships.filter(|d| map.unit_type(d.unit_type).naval);
        let mut left: Vec<_> = ships.map(|d| (d.id, d.location)).collect();
        self.fleets = Fleets {
            list: Vec::new(),
            chases: Vec::new(),
            escorts: Vec::new(),
            broken: Vec::new(),
            called_out: Vec::new(),
            landed: Vec::new(),
            sighted: Vec::new(),
            newest: left.last().map(|&(id, _)| id),
        };
        for number in 1..=Fleet::MAX {
            if left.is_empty() {
                return;
            }
            let mut group = Vec::from([left.remove(0)]);
            let mut next = 0;
            while next < group.len() {
                let (_, from) = group[next];
                let beside =
                    |to: ProvinceId| from == to || map.lanes(from).iter().any(|lane| lane.to == to);
                let (near, rest) = left.into_iter().partition(|&(_, at)| beside(at));
                left = rest;
                group.extend::<Vec<_>>(near);
                next += 1;
            }
            let ships: Vec<_> = group.into_iter().map(|(id, _)| id).collect();
            self.fleets.put(&ships, Some(number));
        }
    }

    /// 군함들을 함대에 넣거나 뺀다. 하던 이동은 그대로다. 우리 군함이 아닌 것은 건너뛴다.
    pub(crate) fn assign_ships(
        &mut self,
        map: &Map,
        ships: &[DivisionId],
        fleet: Option<u32>,
    ) -> Result<(), Refusal> {
        if fleet.is_some_and(|number| !(1..=Fleet::MAX).contains(&number)) {
            return Err(Refusal::InvalidFormation);
        }
        let ours = ships.iter().copied();
        let ours: Vec<_> = ours.filter(|&ship| self.is_ship(map, ship)).collect();
        if ours.is_empty() {
            return Err(Refusal::NotYourDivision);
        }
        self.fleets.put(&ours, fleet);
        Ok(())
    }

    /// 함대의 우클릭. `append`면 지금 가는 곳 다음에 들른다. 후퇴하는 배와 거기 갈 수 없는 배는 두고 간다. 아무도 가지 못하면 첫 까닭으로
    /// 거부한다.
    pub(crate) fn send_fleet(
        &mut self,
        map: &Map,
        pathfinder: &mut Pathfinder,
        fleet: u32,
        to: ProvinceId,
        append: bool,
    ) -> Result<(), Refusal> {
        self.each_ship(fleet, |desk, ship| match append {
            true => desk.send_division_next(map, pathfinder, ship, to),
            false => desk.send_division(map, pathfinder, ship, to),
        })?;
        self.leave_chase(fleet);
        // 지키던 함대는 거기를 제자리로 삼아 이어서 지킨다.
        let watch = self.fleets.get_mut(fleet).and_then(|f| f.watch.as_mut());
        if let Some(watch) = watch {
            watch.settle(to);
        }
        Ok(())
    }

    /// 함대의 `X`: 군함마다 직접 받은 명령과 쌓아 둔 목적지를 거둔다. 지키기도 그만둔다.
    pub(crate) fn recall_fleet(&mut self, map: &Map, fleet: u32) -> Result<(), Refusal> {
        let ships = self.fleets.get(fleet).map(|fleet| fleet.ships.clone());
        let ordered = ships.is_some_and(|ships| ships.iter().any(|&ship| self.fleets.is_led(ship)));
        self.leave_chase(fleet);
        // 쫓거나 호위하던 함대는 그것만 그만두고 제자리로 돌아간다. 거기서 한 번 더 누르면 지키기도 그만둔다.
        let watch = self.fleets.get_mut(fleet).map(|fleet| &mut fleet.watch);
        let watched = watch.and_then(|w| if ordered { w.clone() } else { w.take() });
        let recalled = self.each_ship(fleet, |desk, ship| desk.recall(map, ship));
        // 모두 물러나는 중이라 거둘 이동이 없어도, 지키기는 그만뒀다.
        if watched.is_some() { Ok(()) } else { recalled }
    }

    /// 함대의 군함을 모두 쫓기와 호위에서 뺀다.
    pub(crate) fn leave_chase(&mut self, fleet: u32) {
        let ships = self.fleets.get(fleet).map(|fleet| fleet.ships.clone());
        let ships = ships.unwrap_or_default();
        self.fleets.end_chase(&ships);
        self.fleets.leave_escort(&ships);
    }

    /// 군함 하나의 `X`: 쫓기나 호위에서 뺀다. 그런 것이 없었으면 함대의 지키기를 그만둔다.
    pub(crate) fn recall_ship(&mut self, ship: DivisionId) {
        let led = self.fleets.is_led(ship);
        self.fleets.end_chase(&[ship]);
        self.fleets.leave_escort(&[ship]);
        if !led {
            self.unwatch(ship);
        }
    }

    /// 이 군함이 든 함대의 지키기를 그만둔다. 지키는 함대의 군함 하나에 `X`를 누르면 그렇게 된다: 그 배만 멈추면 지키기가 다시 부른다.
    fn unwatch(&mut self, ship: DivisionId) {
        let mut fleets = self.fleets.list.iter_mut();
        if let Some(fleet) = fleets.find(|fleet| fleet.ships.contains(&ship)) {
            fleet.watch = None;
        }
    }

    fn each_ship(
        &mut self,
        fleet: u32,
        mut order: impl FnMut(&mut Self, DivisionId) -> Result<(), Refusal>,
    ) -> Result<(), Refusal> {
        let fleet = self.fleets.get(fleet).ok_or(Refusal::NotYourDivision)?;
        let ships = fleet.ships.clone();
        let answers: Vec<_> = ships.iter().map(|&ship| order(self, ship)).collect();
        if answers.contains(&Ok(())) {
            return Ok(());
        }
        answers.into_iter().next().unwrap_or(Ok(()))
    }
}
