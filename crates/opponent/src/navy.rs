//! 바다: 항구를 지키고, 군함을 만들어 세우고, 바다로 물러난 사단을 불러들이고, 바다 건너로 상륙한다.
//!
//! 사람이 화면에서 누르는 것만 쓴다: 사단과 군함의 우클릭, 군단의 집결과 지역 점령, 항구의 "군함 만들기".
//!
//! - **해안 지키기**: 참모의 일이다. 야전군의 전선이 국경과 함께 항구와 해안을 지키고, 앞바다에 적이 보이면 가까운 사단을
//!   부른다. 여기서는 그 전선으로 바꿀 때만 안다([`Navy::watch`]).
//! - **제 땅 사이**: 좁은 바다로 갈라진 제 땅끼리 국경과 항구에 맞춰 사단을 나눈다([`Navy::ferry`]). 지금은 꺼 두었다([`tuning::FERRY`]).
//! - **군함**: 값진 항구의 앞바다와 적의 해안을 마주한 바다에 나눠 세운다. 상륙할 때는 내릴 곳의 앞바다로 먼저 간다.
//! - **쫓기**: 자리를 지키는 함대 하나가, 제 항구 가까이에 보이는 약한 적을 쫓아갔다 돌아온다([`Navy::chase`]). 지키기는 내 땅으로 오는
//!   사단과 내 보급이 위험한 바다에만 나서므로, 그 밖의 적이 여기의 것이다.
//! - **상륙**([`Landing`]): 한 번에 하나다. 군단 하나를 항구에 모으고, 군함이 앞바다에 서면 건너보내고, 내린 다음에는
//!   그 둘레를 지역 점령으로 넓힌다. 정한 때까지 항구를 따내지 못하면 거둔다. 앞바다에 세우고도 군함이 남으면 떠나는 항구에서
//!   군단과 함께 건넌다(호위).

use alloc::collections::VecDeque;
use alloc::vec;
use alloc::vec::Vec;
use core::cmp::Reverse;

use sim::{ArmyId, DivisionId, FactionId, Job, ProvinceId, UnitTypeId};
use staff::{Army, Fleet, Map, Mission, Order, Staff, Task};
use view::{DivisionView, View};

use crate::ground::{Ground, full_power, power};
use crate::organize::{self, Corps, bound_for};
use crate::tuning;

/// 우리 항구 하나와 그 값.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Port {
    at: ProvinceId,
    worth: i64,
}

/// 상륙이 어디까지 갔는가.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// 군단은 떠날 항구에, 군함은 내릴 곳의 앞바다에 모이고 있다.
    Gathering,
    /// 건너고 있다.
    Crossing,
    /// 내려서 항구를 찾아 넓히고 있다.
    Ashore,
    /// 거두고 떠난 항구로 돌아가고 있다.
    Returning,
}

/// 벌이고 있는 상륙.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Landing {
    /// 건너가는 군단.
    pub army: ArmyId,
    /// 떠나는 우리 항구.
    pub from: ProvinceId,
    /// 따내려는 항구.
    pub port: ProvinceId,
    /// 내릴 해안. 건너기 직전에 보이는 수비를 보고 다시 고른다.
    pub shore: ProvinceId,
    /// 군함이 먼저 서는, 내릴 곳의 앞바다.
    pub waters: ProvinceId,
    /// 떠나는 앞바다에서 거기까지의 바다 칸 수.
    way: u32,
    /// 군단이 배를 타는 바다. 남는 군함이 여기서 기다렸다 함께 건넌다. 걸어서 갈 수 있는 해안이면 없다.
    boarding: Option<ProvinceId>,
    /// 군단이 군함과 함께 떠났는가.
    pub escorted: bool,
    /// 건너는 사이에 그 호위가 깨졌는가.
    pub broken: bool,
    /// 어디까지 갔는가.
    pub phase: Phase,
    /// 이 단계를 마쳐야 하는 틱. 지나면 거둔다.
    pub deadline: u64,
    /// 떠날 때 군단의 힘.
    power: i64,
}

/// 한 바다에서 마지막으로 본 적 군함들.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Sighting {
    at: ProvinceId,
    tick: u64,
    ships: usize,
    power: i64,
}

/// 이 바다에서 하루 안에 본 적 군함의 수와 힘. 보이는 바다면 지금 있는 것이다.
fn foes_at(sighted: &[Sighting], sea: ProvinceId) -> (usize, i64) {
    let seen = sighted.iter().find(|s| s.at == sea);
    seen.map_or((0, 0), |s| (s.ships, s.power))
}

/// 바다에 관해 방침이 기억하는 것.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Navy {
    /// 우리 해안의 앞바다에 적의 사단이 한 번이라도 보였는가. 그때부터 전선이 해안도 지킨다([`organize::hold_borders`]).
    pub alarmed: bool,
    /// 남는 병력을 배로 보내는 거리. 처음 값은 [`tuning::FERRY`]다.
    pub ferry: u32,
    /// 고치러 돌아간 군함.
    mending: Vec<DivisionId>,
    /// 하루 안에 적 군함을 본 바다. 바다 칸 번호 순이다. 군함은 옆 바다까지만 보므로, 비켜서 보이지 않게 된 적을 잊으면 배가 도로 그리로
    /// 가고, 가서 다시 보면 또 돌아선다.
    sighted: Vec<Sighting>,
    pub landing: Option<Landing>,
    /// 이때까지는 상륙하지 않는다.
    rest: u64,
    /// 상륙하지 못한 항구와, 다시 고를 수 있는 틱.
    shunned: Vec<(ProvinceId, u64)>,
}

impl Navy {
    pub fn new() -> Self {
        Self {
            ferry: tuning::FERRY,
            ..Self::default()
        }
    }
}

/// 바다로만 퍼지며 닿는 칸까지의 거리(칸).
fn sea_hops(ground: &Ground, seeds: impl IntoIterator<Item = ProvinceId>) -> Vec<Option<u32>> {
    let mut hops = vec![None; ground.view.provinces.len()];
    let mut queue = VecDeque::new();
    for p in seeds {
        if ground.sea(p) && hops[p.index()].is_none() {
            hops[p.index()] = Some(0);
            queue.push_back((p, 0));
        }
    }
    while let Some((p, n)) = queue.pop_front() {
        for q in ground.lanes(p) {
            if ground.sea(q) && hops[q.index()].is_none() {
                hops[q.index()] = Some(n + 1);
                queue.push_back((q, n + 1));
            }
        }
    }
    hops
}

/// 이 바다에 보이는 적 군함의 수.
fn hostile_ships(ground: &Ground, sea: ProvinceId) -> usize {
    let here = ground.view.divisions.iter();
    here.filter(|d| d.province == sea && d.faction != ground.us)
        .filter(|d| !d.retreating && !is_troop(ground, d))
        .count()
}

/// 쫓을 만한 적인가: 바다에 뜬 군함이나 배를 탄 사단이다. 물러나는 것은 칠 수 없다.
fn is_prey(ground: &Ground, d: &DivisionView) -> bool {
    d.faction != ground.us && !d.retreating && ground.sea(d.province)
}

/// 이 바다와 그 이웃 바다에 보이는 적 군함의 힘. 배를 탄 사단은 군함을 치지 못하므로 세지 않는다.
fn naval_foes(ground: &Ground, sea: ProvinceId) -> i64 {
    let near = |p: ProvinceId| p == sea || ground.lanes(sea).any(|q| q == p);
    let foes = ground.view.divisions.iter();
    foes.filter(|d| is_prey(ground, d) && !is_troop(ground, d) && near(d.province))
        .map(|d| power(ground.map, d))
        .sum()
}

/// 이 배가 거기로 가는 길에, 하루 안에 본 적 군함이 모두 `might`로 이길 만한가. `to`에 선 적은 따로 견준다.
fn can_pass(
    ground: &Ground,
    sighted: &[Sighting],
    d: &DivisionView,
    to: ProvinceId,
    might: i64,
) -> bool {
    let calm = |p: ProvinceId| p == to || foes_at(sighted, p).1 <= might;
    d.province == to || is_clear(ground, d, to, calm)
}

/// 이 사단이나 배를 거기로 보내면 지날 바다가 모두 `calm`인가. 우클릭은 적 군함을 피해 돌지 않는다: 막히지 않은 다른 길이 있어도
/// 가장 빠른 길로 간다.
fn is_clear(
    ground: &Ground,
    d: &DivisionView,
    to: ProvinceId,
    calm: impl Fn(ProvinceId) -> bool,
) -> bool {
    let ours = |p| ground.ours(p);
    let way = staff::route(ground.map, d.unit_type, ours, d.province, to);
    way.is_some_and(|way| way.iter().all(|&p| calm(p)))
}

/// 이 배가 적을 쫓고 있는가.
fn is_chasing(staff: &Staff, ship: DivisionId) -> bool {
    staff.chases().iter().any(|c| c.ships.contains(&ship))
}

/// 건너는 군단을 호위하는 배인가.
fn is_escorting(staff: &Staff, ship: DivisionId) -> bool {
    staff.escorts().iter().any(|e| e.ships.contains(&ship))
}

/// 함대가 제자리를 떠나 있는가: 지키기로 나섰거나 적을 쫓고 있다.
fn is_away(staff: &Staff, fleet: &Fleet) -> bool {
    let out = fleet.watch.as_ref().is_some_and(|w| w.out.is_some());
    out || fleet.ships.iter().any(|&ship| is_chasing(staff, ship))
}

/// 이 해안에서 배로 다른 나라의 해안에 닿는가. 닿는 대로 그친다.
fn is_shared(ground: &Ground, port: ProvinceId) -> bool {
    let mut seen = vec![false; ground.view.provinces.len()];
    let mut queue: VecDeque<_> = ground.lanes(port).collect();
    while let Some(sea) = queue.pop_front() {
        if core::mem::replace(&mut seen[sea.index()], true) {
            continue;
        }
        for q in ground.lanes(sea) {
            if ground.sea(q) {
                queue.push_back(q);
            } else if ground.owner(q).is_some_and(|f| f != ground.us) {
                return true;
            }
        }
    }
    false
}

/// 우리 항구. 다른 나라의 해안이 없는 바다(카스피해처럼 막힌 바다)에만 닿은 항구는 뺀다: 배로 올 적도, 배로 갈 적지도 없다.
/// 값진 것부터다. 공장이 클수록, 그리고 그 땅에 하나뿐인 항구일수록 값지다: 하나뿐인 항구를 잃으면 바다 건너의
/// 보급이 끊긴다.
fn ports(ground: &Ground) -> Vec<Port> {
    let cells = (0..ground.view.provinces.len()).map(ProvinceId::from_index);
    let ours: Vec<_> = cells
        .filter(|&p| ground.ours(p) && ground.is_port(p))
        .filter(|&p| is_shared(ground, p))
        .collect();
    let mut ports: Vec<_> = ours
        .iter()
        .map(|&at| {
            let piece = ground.piece_of[at.index()];
            let alone = ours
                .iter()
                .all(|&p| p == at || ground.piece_of[p.index()] != piece);
            let hub = i64::from(ground.view.provinces[at.index()].hub);
            let worth = ground.factory(at) * 10 + hub * 5 + if alone { 20 } else { 0 };
            Port { at, worth }
        })
        .collect();
    ports.sort_unstable_by_key(|p| (Reverse(p.worth), p.at));
    ports
}

/// 군단에 드는 사단인가. 군함은 아니다.
fn is_troop(ground: &Ground, d: &DivisionView) -> bool {
    !ground.map.unit_types[d.unit_type.index()].naval
}

/// 적의 해안에 내릴 조직력이 없는가. 바다에서는 되찾지 못한다.
fn is_spent(ground: &Ground, d: &DivisionView) -> bool {
    let unit = &ground.map.unit_types[d.unit_type.index()];
    i64::from(d.org) * 1000 < i64::from(unit.max_org) * ground.map.rules.min_advance_org
}

/// 거기로 가고 있거나 거기 서 있지 않으면 보낸다. 쫓거나 호위하는 배는 그 바다에 있어도 하던 일을 그치게 한다.
fn send(staff: &mut Staff, d: &DivisionView, to: ProvinceId) {
    if bound_for(d) != to || is_chasing(staff, d.id) || is_escorting(staff, d.id) {
        let (division, destination) = (d.id, to);
        organize::press(
            staff,
            Order::Move {
                division,
                destination,
            },
        );
    }
}

/// 이 바다를 제자리로 지키는 함대인가.
fn is_watching(fleet: &Fleet, at: ProvinceId) -> bool {
    fleet.watch.as_ref().is_some_and(|watch| watch.home == at)
}

/// 군함들의 함대를 바꾼다. 이미 그런 배는 두고, 바꿀 것이 없으면 내지 않는다.
fn enroll(staff: &mut Staff, ships: &[&DivisionView], fleet: Option<u32>) {
    let of = |id| staff.fleets().iter().find(|f| f.ships.contains(&id));
    let moved = ships.iter().map(|d| d.id);
    let moved = moved.filter(|&id| of(id).map(|f| f.number) != fleet);
    let ships: Vec<_> = moved.collect();
    if !ships.is_empty() {
        organize::press(staff, Order::AssignShips { ships, fleet });
    }
}

/// 이 바다에 `count`척을 세우려면 필요한 척수. 하루 안에 적 군함을 봤으면 그보다 하나는 많아야 한다.
fn needed(sighted: &[Sighting], at: ProvinceId, count: usize) -> usize {
    match foes_at(sighted, at).0 {
        0 => count,
        foes => count.max(foes + 1),
    }
}

/// `free`에서 이 바다에 세울 군함을 가까운 것부터 꺼낸다. 모두 `count`척이 서게 하고, `there`는 이미 거기를 맡고 있는 배다.
/// 맡았어도 거기 있거나 거기로 가고 있지 않으면, 적과 견줄 때는 세지 않는다.
///
/// 적 군함이 서 있는 바다에는 그보다 많고 힘에서도 밀리지 않을 때만 간다. 하나씩 보내면 하나씩 잃고, 다친 배는 수를 채워도 진다. 가는 길에
/// 이기지 못할 적이 있는 배도 보내지 않는다. 적은 하루 안에 본 것까지 센다(`sighted`). 이미 거기 선 배는 남는다: 떠나면 호위하던 사단이 맞는다.
fn pick<'a>(
    ground: &Ground,
    sighted: &[Sighting],
    free: &mut Vec<&'a DivisionView>,
    at: ProvinceId,
    there: &[&DivisionView],
    count: usize,
) -> Vec<&'a DivisionView> {
    let hops = sea_hops(ground, [at]);
    let count = needed(sighted, at, count);
    let mut near: Vec<_> = free
        .iter()
        .filter_map(|&d| Some((hops[d.province.index()]?, d)))
        .collect();
    near.sort_unstable_by_key(|(hops, d)| (*hops, d.id));
    let (hostile, foes) = foes_at(sighted, at);
    // 자리의 함대에 속해도 멀리 나가 있는 배는 이 싸움에 힘이 되지 못한다.
    let here = there.iter().filter(|d| bound_for(d) == at);
    let here: Vec<_> = here.map(|d| power(ground.map, d)).collect();
    let mut might: i64 = here.iter().sum();
    let mut left = near.into_iter();
    let mut near = Vec::new();
    while there.len() + near.len() < count || might < foes {
        let next = left.find(|(_, d)| can_pass(ground, sighted, d, at, power(ground.map, d)));
        let Some((hops, d)) = next else { break };
        might += power(ground.map, d);
        near.push((hops, d));
    }
    let few = here.len() + near.len() < count || might < foes;
    if hostile > 0 && few {
        near.retain(|&(hops, _)| hops == 0);
    }
    let picked: Vec<_> = near.into_iter().map(|(_, d)| d).collect();
    free.retain(|d| picked.iter().all(|p| p.id != d.id));
    picked
}

/// 온전할 때의 몇 천분율의 힘인가.
fn share(ground: &Ground, d: &DivisionView) -> i64 {
    power(ground.map, d) * 1000 / full_power(ground.map, d)
}

/// 다친 배가 갈 바다: 고칠 수 있는 앞바다(`docks`) 가운데 가장 가까운 곳이다. 하루 안에 적 군함을 본 바다(`sighted`)이거나, 가장
/// 빠른 길이 그런 바다를 지나는 곳은 뺀다. 거기로 가면 고치지 못하고 번번이 도로 진다. 옆 바다의 적은 셈하지 않는다: 고치는 것이 먼저다.
///
/// 그런 곳이 없으면 선 자리에서 기다린다. 다만 여기에 적 군함이 있거나 이웃 바다에 더 센 적 군함이 보이면 맞으며 서 있지 않고, 그렇지
/// 않은 가장 가까운 바다로 비킨다.
fn refuge(
    ground: &Ground,
    d: &DivisionView,
    docks: &[ProvinceId],
    sighted: &[Sighting],
) -> ProvinceId {
    let calm = |p: ProvinceId| sighted.iter().all(|s| s.at != p);
    let safe = |p: ProvinceId| calm(p) && naval_foes(ground, p) <= power(ground.map, d);
    let hops = sea_hops(ground, [d.province]);
    let nearest = |seas: &mut dyn Iterator<Item = ProvinceId>| {
        let mut seas: Vec<_> = seas.filter_map(|p| Some((hops[p.index()]?, p))).collect();
        seas.sort_unstable();
        let mut seas = seas.into_iter().map(|(_, p)| p);
        seas.find(|&p| p == d.province || is_clear(ground, d, p, calm))
    };
    // 가던 앞바다로 가는 길이 비어 있으면 그대로 간다. 적이 보였다 안 보였다 할 때마다 바꾸면 어디에도 닿지 못한다.
    let bound = bound_for(d);
    let mut left = d.own.iter().flat_map(|own| &own.path);
    if docks.contains(&bound) && calm(bound) && left.all(|&p| calm(p)) {
        return bound;
    }
    let mut docks = docks.iter().copied().filter(|&p| calm(p));
    if let Some(dock) = nearest(&mut docks) {
        return dock;
    }
    let cells = (0..ground.view.provinces.len()).map(ProvinceId::from_index);
    let near = |p: &ProvinceId| hops[p.index()].is_some_and(|n| n <= tuning::FLEE);
    nearest(&mut cells.filter(near).filter(|&p| safe(p))).unwrap_or(d.province)
}

/// 이 칸들의 지역 점령을 맡긴다. 이미 그것을 하고 있으면 그대로 둔다. `cells`는 번호 순이다.
fn occupy(staff: &mut Staff, army: ArmyId, cells: Vec<ProvinceId>) {
    let doing = organize::army(staff, army).filter(|a| a.running);
    let doing = doing.and_then(|a| a.queue.first());
    if doing != Some(&Mission::Occupy(cells.clone())) {
        organize::assign(staff, army, Task::Occupy(cells));
    }
}

impl Navy {
    /// 상륙하러 나가 있는 군단인가.
    pub fn uses(&self, id: ArmyId) -> bool {
        self.landing.as_ref().is_some_and(|l| l.army == id)
    }

    /// 한 번 따진다. `strikes`는 지금 남을 치는 나라인가, `busy`는 땅에서 치러 나간 군단인가, `home`은 처음부터 제 땅이었는가다.
    pub fn judge(
        &mut self,
        ground: &Ground,
        corps: &[Corps],
        staff: &mut Staff,
        strikes: bool,
        busy: impl Fn(ArmyId) -> bool,
        home: impl Fn(ProvinceId) -> bool,
    ) {
        if !ground.map.provinces.iter().any(|p| p.sea) {
            return;
        }
        let ports = ports(ground);
        let sent = self.ferry(ground, corps, staff, &ports, &busy);
        // 방금 건너보낸 사단은 이 뷰에서 아직 남아 있는 것으로 보인다. 새 상륙은 다음에 따질 때 고른다.
        if !sent || self.landing.is_some() {
            self.land(ground, corps, staff, &ports, strikes, &busy, &home);
        }
        self.call_home(ground, staff);
        self.station(ground, staff, &ports, strikes);
        self.chase(ground, staff, &ports);
    }

    /// 앞바다에 적의 사단이 뜨는지 틱마다 본다. 한 칸짜리 바다는 따지는 간격보다 빨리 건널 수 있다.
    pub fn watch(&mut self, map: &Map, view: &View, us: FactionId) {
        let at = |p: ProvinceId| &map.provinces[p.index()];
        let ours = |p: ProvinceId| view.provinces[p.index()].controller == Some(us);
        self.alarmed = self.alarmed
            || view.divisions.iter().any(|d| {
                let boat = at(d.province).sea && !map.unit_types[d.unit_type.index()].naval;
                boat && d.faction != us && at(d.province).lanes.iter().any(|lane| ours(lane.to))
            });
        // 다시 보는 바다는 지금 있는 것으로 바꾼다. 비었으면 바로 잊는다.
        self.sighted.retain(|s| {
            !view.provinces[s.at.index()].visible && view.tick < s.tick + tuning::REMEMBER
        });
        let foes = view.divisions.iter().filter(|d| {
            d.faction != us && !d.retreating && map.unit_types[d.unit_type.index()].naval
        });
        for d in foes {
            let here = self.sighted.iter_mut();
            let here = here.filter(|s| s.at == d.province && s.tick == view.tick);
            if let Some(s) = here.last() {
                s.ships += 1;
                s.power += power(map, d);
                continue;
            }
            self.sighted.push(Sighting {
                at: d.province,
                tick: view.tick,
                ships: 1,
                power: power(map, d),
            });
        }
        self.sighted.sort_unstable_by_key(|s| s.at);
    }

    /// 고치러 가는 배 바로 앞에 적 군함이 있으면 그 자리에 세운다. 따지는 여섯 틱 사이에 네 칸까지 지나기도 해서, 그때까지 두면 적에게
    /// 들어간다. 다음 갈 곳은 따질 때 정한다([`refuge`]).
    ///
    /// 앞의 두 칸만 본다. 더 먼 적은 다음 틱에 다시 본다. 먼 길을 스쳐 가는 적에게까지 서면, 설 때마다 건너던 것을 잃어 떠나지 못한다.
    pub fn halt(&self, view: &View, us: FactionId, staff: &mut Staff) {
        let ours = view.divisions.iter().filter(|d| d.faction == us);
        for d in ours.filter(|d| !d.retreating && self.mending.contains(&d.id)) {
            let path = d.own.iter().flat_map(|own| &own.path);
            let mut ahead = path.copied().take(tuning::HALT_AHEAD);
            if ahead.any(|p| self.sighted.iter().any(|s| s.at == p)) {
                send(staff, d, d.province);
            }
        }
    }

    // ---- 떨어진 제 땅 사이 ----

    /// 가까운 바다를 사이에 둔 제 땅끼리, 남는 병력을 모자란 땅으로 보낸다. 한 번에 한 곳에서 한 곳으로 보낸다. 보냈으면 참이다.
    ///
    /// 땅으로 이어져 있으면 야전군의 전선이 국경의 길이대로 사단을 나눈다. 바다로 갈라진 땅은 전선이 따로라 이것이 그
    /// 일을 한다: 땅마다 국경의 칸과 값진 항구를 더한 만큼 사단이 있게 하고, 그보다 많은 것만 보낸다. 건너간 사단은 거기 군단에 든다
    /// ([`organize::enlist`]).
    fn ferry(
        &self,
        ground: &Ground,
        corps: &[Corps],
        staff: &mut Staff,
        ports: &[Port],
        busy: impl Fn(ArmyId) -> bool,
    ) -> bool {
        // 상륙하거나 공세에 나설 군단은 곧 떠난다. 보내는 땅에서 남는 사단으로 세면 떠난 뒤에 땅이 빈다. 받는 땅에서는 그대로
        // 센다: 빼면 거기 군단이 싸우러 나설 때마다 빈 땅으로 보여 더 보낸다.
        let leaving = |d: &DivisionView| {
            let army = d.own.as_ref().and_then(|own| own.army);
            army.is_some_and(|id| busy(id) || self.uses(id))
        };
        let mut lands: Vec<_> = ground
            .pieces
            .iter()
            .map(|piece| Land {
                need: piece.border.len(),
                ..Land::default()
            })
            .collect();
        for port in ports.iter().filter(|p| p.worth >= tuning::PORT_WORTH) {
            if let Some(piece) = ground.piece_of[port.at.index()] {
                lands[piece].need += 1;
            }
        }
        // 가고 있는 사단은 갈 땅의 것으로 센다. 적의 칸을 치러 가면 선 땅의 것이고, 이미 들어가 있으면 떠나온 땅의 것이다.
        // 상륙하러 바다에 떠 있으면 제 군단이 있는 땅의 것이다.
        let land = |p: ProvinceId| ground.piece_of[p.index()];
        let home = |d: &DivisionView| {
            let army = d.own.as_ref().and_then(|own| own.army);
            corps.iter().find(|c| Some(c.id) == army)?.piece
        };
        for d in ground.troops().filter(|d| is_troop(ground, d)) {
            if let Some(piece) = land(bound_for(d))
                .or_else(|| land(d.province))
                .or_else(|| land(d.own.as_ref()?.entered_from?))
                .or_else(|| home(d))
            {
                lands[piece].troops += 1;
                lands[piece].leaving += usize::from(leaving(d));
            }
        }
        // 항구가 없는 땅에는 보급이 바다로 오지 못한다.
        let supplied = |piece: usize| {
            let mut cells = ground.pieces[piece].cells.iter();
            cells.any(|&p| ground.is_port(p))
        };
        // 건너가서 들 군단이 없으면 해안에 서 있기만 한다.
        let new = corps.len() < Army::MAX_CORPS || corps.iter().any(|c| c.divisions.is_empty());
        let joins = |piece: usize| new || corps.iter().any(|c| c.piece == Some(piece));
        let foes = ground.view.divisions.iter();
        let foes = foes.filter(|d| d.faction != ground.us && is_troop(ground, d));
        let boats = foes.filter(|d| ground.sea(d.province));
        let threatened: Vec<_> = boats
            .flat_map(|d| ground.lanes(d.province))
            .map(|p| ground.piece_of[p.index()])
            .collect();
        let mut moves = Vec::new();
        for (a, from) in lands.iter().enumerate() {
            let staying = from.troops - from.leaving;
            for (b, to) in lands.iter().enumerate() {
                // 떠나는 땅에 필요한 수를 채우고 남는 것으로, 받는 땅에 모자란 만큼만 보낸다. 그래서 곧바로 되돌아오지 않는다.
                // 지킬 것이 없는 땅에서도 항구가 있으면 하나는 남아 지킨다.
                let kept = from.need.max(usize::from(supplied(a)));
                let spare = staying.saturating_sub(kept);
                let count = spare.min(to.need.saturating_sub(to.troops));
                let least = if to.troops == 0 {
                    1
                } else {
                    tuning::FERRY_LEAST
                };
                // 앞바다에 적이 보이는 땅에서는 전선이 그 해안으로 사단을 부르고 있다. 거기서는 보내지 않는다.
                let calm = !threatened.contains(&Some(a));
                if a != b && calm && count >= least && supplied(b) && joins(b) {
                    moves.push((Reverse(count), a, b));
                }
            }
        }
        moves.sort_unstable();
        let mut waters = vec![None; lands.len()]; // 한 땅에서 여러 땅을 볼 때 한 번만 센다
        for (Reverse(count), a, b) in moves {
            let cells = |piece: usize| &ground.pieces[piece].cells;
            let hops = waters[a].get_or_insert_with(|| ferry_waters(ground, self.ferry, cells(a)));
            let Some(to) = nearest_shore(ground, cells(b), hops) else {
                continue;
            };
            let back = ferry_waters(ground, self.ferry, &[to]);
            let Some(from) = nearest_shore(ground, cells(a), &back) else {
                continue;
            };
            let near = nearest(ground, from, u32::MAX, |d| {
                let fights = ground.view.provinces[d.province.index()].in_battle;
                let elsewhere = ground.piece_of[bound_for(d).index()] != Some(a);
                let alone = d.own.as_ref().is_none_or(|own| own.army.is_none());
                let taken = alone || leaving(d);
                is_troop(ground, d) && !(fights || elsewhere || taken)
            });
            let near = near.into_iter().take(count.min(tuning::CORPS_SIZE));
            let going: Vec<_> = near
                .filter(|d| is_clear(ground, d, to, |p| hostile_ships(ground, p) == 0))
                .collect();
            for d in &going {
                send(staff, d, to);
            }
            if !going.is_empty() {
                return true;
            }
        }
        false
    }

    // ---- 바다로 물러난 사단 ----

    /// 할 일 없이 바다에 있거나 조직력이 모자라 내리지 못하는 사단을 가까운 제 해안으로 불러들인다. 바다에서는 조직력이
    /// 돌아오지 않으므로 두면 영영 쓰지 못한다. 허브도 생산 시설도 없는 땅에서도 돌아오지 않으므로(rules.md §6), 있는 땅의 해안이 멀어도
    /// 먼저다.
    fn call_home(&self, ground: &Ground, staff: &mut Staff) {
        let source = |&p: &ProvinceId| {
            let p = &ground.view.provinces[p.index()];
            sim::is_source(p.hub, p.factory)
        };
        let pieces = ground.pieces.iter();
        let supplied: Vec<_> = pieces.map(|piece| piece.cells.iter().any(source)).collect();
        let rests = |p: ProvinceId| ground.piece_of[p.index()].is_some_and(|piece| supplied[piece]);
        for d in ground.troops().filter(|d| is_troop(ground, d)) {
            let Some(own) = &d.own else { continue };
            if d.retreating || !ground.sea(d.province) {
                continue;
            }
            let spent = is_spent(ground, d);
            let to = own.path.iter().find(|&&p| !ground.sea(p));
            // 지친 사단이 가던 땅의 허브를 그 사이에 빼앗겼으면 쉴 수 있는 해안을 다시 고른다.
            let homeward = to.is_some_and(|&p| ground.ours(p) && (!spent || rests(p)));
            // 건너는 군단은 앞바다에서 뒤따르는 사단을 기다린다.
            let landing = self.landing.as_ref().filter(|l| own.army == Some(l.army));
            let crossing = landing.is_some_and(|l| l.phase == Phase::Crossing);
            // 상륙하는 군단이 아니면 적의 해안으로 가지 않는다. 가던 제 해안을 그 사이에 빼앗긴 것이다.
            let ashore = landing.is_some() && to.is_some();
            if homeward || (!spent && (crossing || ashore)) {
                continue;
            }
            let hops = sea_hops(ground, [d.province]);
            let cells = (0..ground.view.provinces.len()).map(ProvinceId::from_index);
            let shores = cells.filter(|&p| ground.ours(p)).filter_map(|p| {
                let near = ground.lanes(p).filter_map(|q| hops[q.index()]).min()?;
                Some((!rests(p), near, !ground.is_port(p), p))
            });
            if let Some((_, _, _, shore)) = shores.min() {
                send(staff, d, shore);
            }
        }
    }

    // ---- 군함 ----

    /// 군함을 제자리에 보낸다. 다친 배는 항구로 돌리고, 상륙하는 동안에는 내릴 곳의 앞바다가 먼저다.
    fn station(&mut self, ground: &Ground, staff: &mut Staff, ports: &[Port], strikes: bool) {
        let ships: Vec<_> = ground
            .troops()
            .filter(|d| !is_troop(ground, d) && !d.retreating)
            .collect();
        self.mending.retain(|&id| {
            let ship = ships.iter().find(|d| d.id == id);
            ship.is_some_and(|d| share(ground, d) < tuning::MENDED)
        });
        for d in &ships {
            if share(ground, d) < tuning::DAMAGED && !self.mending.contains(&d.id) {
                self.mending.push(d.id);
            }
        }
        let open = ports
            .iter()
            .filter(|p| !ground.view.provinces[p.at.index()].in_battle);
        let mut docks: Vec<_> = open.flat_map(|p| ground.lanes(p.at)).collect();
        docks.sort_unstable();
        docks.dedup();
        let mut free = Vec::new();
        for &d in &ships {
            // 군단과 함께 건너는 배는 호위가 부린다. 다치면 그 배만 빠져 고치러 간다.
            if is_escorting(staff, d.id) && !self.mending.contains(&d.id) {
                continue;
            }
            if !self.mending.contains(&d.id) {
                free.push(d);
                continue;
            }
            send(staff, d, refuge(ground, d, &docks, &self.sighted));
        }
        let mut stations = self.stations(ground, ports, strikes, free.len());
        let landing = self.muster(free.len()).len();
        for (at, count) in stations.drain(..landing) {
            // 상륙의 호위는 지키던 배도 부른다. 함대에 두면 제자리로 돌아간다.
            let escorts = pick(ground, &self.sighted, &mut free, at, &[], count);
            enroll(staff, &escorts, None);
            escorts.iter().for_each(|d| send(staff, d, at));
        }
        // 자리를 지키던 함대는 그 자리에 둔다. 나서 있는 배를 다른 자리로 뽑지 않는다.
        let mut kept = Vec::new();
        for (at, count) in &stations {
            let usable = |id: &DivisionId| free.iter().any(|d| d.id == *id);
            let is_out = |f: &Fleet| is_away(staff, f);
            let fleets = staff.fleets().iter();
            let fleets = fleets.filter(|f| is_watching(f, *at) && f.ships.iter().any(usable));
            let Some(fleet) = fleets.min_by_key(|f| !is_out(f)) else {
                continue;
            };
            let count = if is_out(fleet) {
                fleet.ships.len()
            } else {
                needed(&self.sighted, *at, *count)
            };
            let ships = fleet.ships.iter().copied();
            let ships: Vec<_> = ships.filter(usable).take(count).collect();
            if !ships.is_empty() {
                free.retain(|d| !ships.contains(&d.id));
                kept.push((*at, fleet.number, ships));
            }
        }
        // 남은 배와 고치러 가는 배는 함대에서 뺀다. 빈 함대의 번호를 다시 쓴다.
        let mending = ships.iter().filter(|d| self.mending.contains(&d.id));
        let loose: Vec<_> = free.iter().chain(mending).copied().collect();
        // 함대가 없으면 쫓기를 거둘 이가 없다([`Navy::chase`]). 멀어지거나 밀려도 이어지므로 여기서 그치게 한다.
        for d in &loose {
            if is_chasing(staff, d.id) {
                send(staff, d, d.province);
            }
        }
        enroll(staff, &loose, None);
        for (at, count) in stations {
            if free.is_empty() {
                break; // 자리는 배보다 훨씬 많다
            }
            let here = kept.iter().find(|(sea, ..)| *sea == at);
            let there = here.iter().flat_map(|(_, _, there)| there);
            let there: Vec<_> = there.filter_map(|&id| ground.view.division(id)).collect();
            let ships = pick(ground, &self.sighted, &mut free, at, &there, count);
            if ships.is_empty() {
                continue;
            }
            let numbers = staff.fleets().iter().map(|f| f.number);
            let taken: Vec<_> = numbers.collect();
            let vacant = (1..=Fleet::MAX).find(|n| !taken.contains(n));
            let fleet = here.map(|(_, number, _)| *number).or(vacant);
            enroll(staff, &ships, fleet);
            ships.iter().for_each(|d| send(staff, d, at));
            if let Some(fleet) = fleet {
                // 가고 있는 바다가 제자리가 된다.
                organize::press(staff, Order::WatchFleet { fleet, on: true });
            }
        }
    }

    /// 쫓기를 잇거나 그만두거나, 새로 하나 벌인다. 한 번에 한 함대만 나선다.
    ///
    /// 놓치거나 가라앉힌 쫓기는 참모가 끝내고, 다친 배는 [`Navy::station`]이 고치러 보낸다. 여기서는 제자리에서 멀어졌거나 힘에서 밀리게
    /// 됐을 때 거둔다. 거두면 지키기가 함대를 제자리로 부른다. 적이 서 있지 않은 자리에는 한 척만 세우므로 쫓는 배도 한 척이다.
    fn chase(&self, ground: &Ground, staff: &mut Staff, ports: &[Port]) {
        let might = |ships: &[DivisionId]| -> i64 {
            let ships = ships.iter().filter_map(|&id| ground.view.division(id));
            ships.map(|d| power(ground.map, d)).sum()
        };
        if !staff.chases().is_empty() {
            let mut given_up = Vec::new();
            for chase in staff.chases() {
                let mut fleets = staff.fleets().iter();
                let of = fleets.find(|f| f.ships.iter().any(|ship| chase.ships.contains(ship)));
                let Some((fleet, watch)) = of.and_then(|f| Some((f, f.watch.as_ref()?))) else {
                    continue; // 자리가 없어진 함대다. 다음에 따질 때 새 자리로 간다.
                };
                let far = sea_hops(ground, [watch.home])[chase.at.index()];
                let far = far.is_none_or(|n| n > tuning::CHASE_FAR);
                let outmatched = naval_foes(ground, chase.at) > might(&chase.ships);
                if far || outmatched {
                    given_up.push(fleet.number);
                }
            }
            for fleet in given_up {
                organize::press(staff, Order::RecallFleet { fleet });
            }
            return;
        }
        let docks = ports.iter().flat_map(|p| ground.waters(p.at));
        let docks = sea_hops(ground, docks);
        let seen = ground.view.divisions.iter();
        let mut seas: Vec<_> = seen
            .filter(|d| is_prey(ground, d))
            .map(|d| d.province)
            .filter(|p| docks[p.index()].is_some_and(|n| n <= tuning::CHASE_NEAR))
            .collect();
        seas.sort_unstable();
        seas.dedup();
        if seas.is_empty() {
            return;
        }
        // 우리 군함이 이미 있거나 지키기가 나선 바다에는 따로 갈 것이 없다.
        let sorties = staff.fleets().iter();
        let sorties = sorties.filter_map(|f| f.watch.as_ref()?.out.map(|out| out.at));
        let sorties: Vec<_> = sorties.collect();
        let ours = |sea: ProvinceId| {
            let mut ships = ground.troops().filter(|d| !is_troop(ground, d));
            ships.any(|d| d.province == sea)
        };
        seas.retain(|&sea| !sorties.contains(&sea) && !ours(sea));
        let mut best = None;
        for fleet in staff.fleets() {
            let Some(watch) = &fleet.watch else { continue };
            // 제자리에 서 있는, 지치지 않은 함대만 나선다. 제자리에도 적이 있으면 두고 가지 않는다.
            let ready = |&id: &DivisionId| {
                let d = ground.view.division(id);
                d.is_some_and(|d| d.province == watch.home && bound_for(d) == watch.home)
            };
            let rested = watch.resting.is_empty();
            let calm = hostile_ships(ground, watch.home) == 0;
            let stands = !is_away(staff, fleet) && fleet.ships.iter().all(ready);
            if !(calm && rested && stands) {
                continue;
            }
            let hops = sea_hops(ground, [watch.home]);
            for &sea in &seas {
                let near = hops[sea.index()].filter(|&n| n <= tuning::CHASE_NEAR);
                let foes = naval_foes(ground, sea);
                let ours = might(&fleet.ships);
                let passes = |&id: &DivisionId| {
                    let d = ground.view.division(id);
                    d.is_some_and(|d| can_pass(ground, &self.sighted, d, sea, ours))
                };
                if let Some(near) = near
                    && ours * 1000 >= foes * tuning::CHASE_RATIO
                    && fleet.ships.iter().all(passes)
                {
                    let choice = (near, fleet.number, sea);
                    best = Some(best.map_or(choice, |b| choice.min(b)));
                }
            }
        }
        let Some((_, number, at)) = best else { return };
        let fleet = staff.fleets().iter().find(|f| f.number == number);
        let ships = fleet.map(|f| f.ships.clone()).unwrap_or_default();
        let prey = ground.view.divisions.iter();
        let prey = prey.filter(|d| is_prey(ground, d) && d.province == at);
        let prey = prey.map(|d| d.id).collect();
        organize::press(staff, Order::Chase { ships, prey, at });
    }

    /// 상륙하는 동안 군함이 설 바다와 척수. 모이는 동안에는 내릴 곳의 앞바다를 채우고 남는 배가 떠나는 항구로 온다.
    fn muster(&self, ships: usize) -> Vec<(ProvinceId, usize)> {
        let Some(l) = &self.landing else {
            return Vec::new();
        };
        // 호위를 채우고도 남으면 한 척은 제 항구에 남긴다.
        let count = ships.saturating_sub(1).max(tuning::ESCORT);
        let boarding = l.boarding.filter(|&sea| sea != l.waters);
        match boarding.filter(|_| l.phase == Phase::Gathering && count > tuning::ESCORT) {
            Some(sea) => vec![(l.waters, tuning::ESCORT), (sea, count - tuning::ESCORT)],
            None => vec![(l.waters, count)],
        }
    }

    /// 군함을 세울 바다와 척수. 앞의 것부터 채운다.
    fn stations(
        &self,
        ground: &Ground,
        ports: &[Port],
        strikes: bool,
        ships: usize,
    ) -> Vec<(ProvinceId, usize)> {
        let mut at = Vec::new();
        at.extend(self.muster(ships));
        let mut alone = |p: Option<ProvinceId>| {
            if let Some(p) = p
                && !at.iter().any(|&(q, _)| q == p)
            {
                at.push((p, 1));
            }
        };
        for port in ports.iter().filter(|p| p.worth >= tuning::PORT_WORTH) {
            // 바다를 가장 많이 마주한 앞바다. 거기를 지나야 항구에 닿는다.
            let open = |&p: &ProvinceId| ground.lanes(p).filter(|&q| ground.sea(q)).count();
            alone(ground.lanes(port.at).max_by_key(|p| (open(p), Reverse(*p))));
        }
        // 우리 땅과 적의 땅을 함께 마주한 바다: 해협이다.
        let cells = (0..ground.view.provinces.len()).map(ProvinceId::from_index);
        for sea in cells.clone().filter(|&p| ground.sea(p)) {
            let ours = ground.lanes(sea).any(|p| ground.ours(p));
            let theirs = ground
                .lanes(sea)
                .any(|p| ground.owner(p).is_some_and(|f| f != ground.us));
            alone((ours && theirs).then_some(sea));
        }
        // 치는 나라의 남는 배는 가까운 적 항구의 앞바다로 가서 드나드는 보급을 친다.
        if strikes {
            let hops = sea_hops(ground, ports.iter().flat_map(|p| ground.waters(p.at)));
            let foes = cells
                .filter(|&p| ground.is_port(p) && ground.hostile(p) && ground.owner(p).is_some());
            let mut foes: Vec<_> = foes
                .filter_map(|p| {
                    let near = ground
                        .lanes(p)
                        .filter_map(|q| Some((hops[q.index()]?, q)))
                        .min();
                    near.filter(|&(n, _)| n <= tuning::REACH)
                })
                .collect();
            foes.sort_unstable();
            foes.into_iter().for_each(|(_, sea)| alone(Some(sea)));
        }
        at
    }

    /// 군함이 모자라면 재고가 있는 항구에 하나 시킨다. 이미 만들고 있으면 더 시키지 않는다.
    pub fn build(ground: &Ground) -> Option<sim::Order> {
        let naval = ground.map.unit_types.iter().position(|u| u.naval)?;
        let naval = UnitTypeId(u16::try_from(naval).ok()?);
        let making =
            |w: &sim::Work| matches!(w.job, Job::Raise { unit_type, .. } if unit_type == naval);
        if ground.view.faction.works.iter().any(making) {
            return None;
        }
        let ports = ports(ground);
        let cells = (0..ground.view.provinces.len()).map(ProvinceId::from_index);
        let factories: i64 = cells
            .filter(|&p| ground.ours(p))
            .map(|p| ground.factory(p))
            .sum();
        let worthy = ports
            .iter()
            .filter(|p| p.worth >= tuning::PORT_WORTH)
            .count();
        let wanted = worthy + usize::try_from(factories / tuning::SHIP_FACTORIES).unwrap_or(0);
        let ships = ground.troops().filter(|d| !is_troop(ground, d)).count();
        if worthy == 0 || ships >= wanted.min(tuning::SHIPS_MOST) {
            return None;
        }
        let cost = ground.map.unit_types[naval.index()].raise_cost;
        let stock = |p: &Port| {
            let view = &ground.view.provinces[p.at.index()];
            let own = view.own.filter(|_| !view.in_battle)?;
            // 새 군함은 조직력 없이 나온다. 앞바다가 모두 막혔으면 나오자마자 쫓겨난다.
            if ground
                .waters(p.at)
                .all(|sea| hostile_ships(ground, sea) > 0)
            {
                return None;
            }
            (own.stock * 1000 >= cost * tuning::SHIP_STOCK).then_some((own.stock, Reverse(p.at)))
        };
        let (_, Reverse(at)) = ports.iter().filter_map(stock).max()?;
        Some(sim::Order::Raise {
            at,
            unit_type: naval,
            army: None,
            count: 1,
            by: None,
        })
    }

    // ---- 상륙 ----

    #[allow(clippy::too_many_arguments)] // 한 곳에서만 부르고, 묶을 까닭이 없는 것들이다
    fn land(
        &mut self,
        ground: &Ground,
        corps: &[Corps],
        staff: &mut Staff,
        ports: &[Port],
        strikes: bool,
        busy: impl Fn(ArmyId) -> bool,
        home: impl Fn(ProvinceId) -> bool,
    ) {
        let tick = ground.view.tick;
        if let Some(mut landing) = self.landing.take() {
            if landing.phase == Phase::Returning {
                if !landing.is_back(ground, corps, tick) {
                    self.landing = Some(landing);
                }
                return;
            }
            match landing.go_on(ground, corps, staff, &self.mending) {
                Course::Going => self.landing = Some(landing),
                Course::Won => {
                    organize::press(staff, Order::Cancel { army: landing.army });
                    self.rest = tick + tuning::REST;
                }
                Course::Lost => {
                    let deadline = tick + tuning::CROSS;
                    if landing.withdraw(ground, staff) {
                        (landing.phase, landing.deadline) = (Phase::Returning, deadline);
                        self.landing = Some(landing.clone());
                    }
                    self.rest = tick + tuning::REST;
                    self.shunned.push((landing.port, tick + tuning::SHUN));
                }
            }
            return;
        }
        self.shunned.retain(|&(_, until)| tick < until);
        if self.rest == 0 {
            self.rest = tick + tuning::SETTLE;
        }
        if tick < self.rest {
            return;
        }
        let wanted = |p: ProvinceId| {
            let shunned = self.shunned.iter().any(|&(port, _)| port == p);
            !shunned && (strikes || home(p))
        };
        let Some(landing) = plan(ground, corps, ports, wanted, busy) else {
            return;
        };
        let (army, destination) = (landing.army, landing.from);
        organize::press(staff, Order::Cancel { army });
        if organize::press(staff, Order::MoveArmy { army, destination }) {
            self.landing = Some(landing);
        }
    }
}

/// 병력을 나눌 땅 하나의 사정.
#[derive(Clone, Copy, Default)]
struct Land {
    /// 지킬 것: 국경의 칸과 값진 항구.
    need: usize,
    /// 거기 있거나 가고 있는 사단.
    troops: usize,
    /// 그 가운데 상륙이나 공세로 곧 떠날 군단의 사단.
    leaving: usize,
}

/// `from`의 해안에서 배로 `most`칸 안에 있는 바다와 거리. 적 군함이 보이는 바다는 지나지 않는다.
fn ferry_waters(ground: &Ground, most: u32, from: &[ProvinceId]) -> Vec<Option<u32>> {
    let mut hops = vec![None; ground.view.provinces.len()];
    let mut edge: Vec<_> = from.iter().flat_map(|&p| ground.lanes(p)).collect();
    for n in 1..=most {
        let mut next = Vec::new();
        for sea in edge {
            let new = ground.sea(sea) && hops[sea.index()].is_none();
            if new && hostile_ships(ground, sea) == 0 {
                hops[sea.index()] = Some(n);
                next.extend(ground.lanes(sea));
            }
        }
        edge = next;
    }
    hops
}

/// `cells` 가운데 그 바다에 가장 가까운 해안. 싸우고 있는 칸은 뺀다. 가까운 것이 여럿이면 항구다.
fn nearest_shore(
    ground: &Ground,
    cells: &[ProvinceId],
    hops: &[Option<u32>],
) -> Option<ProvinceId> {
    let quiet = |p: &&ProvinceId| !ground.view.provinces[p.index()].in_battle;
    let shores = cells.iter().filter(quiet).filter_map(|&p| {
        let n = ground.lanes(p).filter_map(|sea| hops[sea.index()]).min()?;
        Some((n, !ground.is_port(p), p))
    });
    shores.min().map(|(.., p)| p)
}

/// 우리 땅으로 걸어 `to`에 닿는 데 `most`칸이 넘지 않는 사단. 가까운 것부터다.
fn nearest<'a>(
    ground: &Ground<'a>,
    to: ProvinceId,
    most: u32,
    fit: impl Fn(&DivisionView) -> bool,
) -> Vec<&'a DivisionView> {
    let mut hops = vec![None; ground.view.provinces.len()];
    for (p, n) in ground.spread_within([to], most, |p| ground.ours(p)) {
        hops[p.index()] = Some(n);
    }
    let troops = ground.troops().filter(|d| !d.retreating && fit(d));
    let mut near: Vec<_> = troops
        .filter_map(|d| Some((hops[d.province.index()]?, d.id, d)))
        .collect();
    near.sort_unstable_by_key(|&(n, id, _)| (n, id));
    near.into_iter().map(|(_, _, d)| d).collect()
}

/// 상륙이 지금 어떤가.
enum Course {
    Going,
    Won,
    Lost,
}

/// 상륙할 곳과 군단을 고른다. 우리 항구에서 바다로 [`tuning::REACH`]칸 안에 있는, 우리 것이 아닌 항구 가운데 값지고 가깝고
/// 보이는 수비가 적은 것이다. 걸어서 칠 수 있는 이웃 땅의 항구는 절반으로 친다.
fn plan(
    ground: &Ground,
    corps: &[Corps],
    ports: &[Port],
    wanted: impl Fn(ProvinceId) -> bool,
    busy: impl Fn(ArmyId) -> bool,
) -> Option<Landing> {
    let healthy = |d: &&DivisionView| {
        power(ground.map, d) * 1000 >= full_power(ground.map, d) * tuning::MENDED
    };
    let ships = ground.troops().filter(|d| !is_troop(ground, d));
    let ships: Vec<_> = ships.filter(healthy).collect();
    if ships.len() < tuning::ESCORT {
        return None;
    }
    // 보낼 수 있는 군단: 힘이 차 있고, 빠져도 그 땅에 군의 대부분이 남는다.
    let total = |piece| -> usize {
        let here = corps.iter().filter(|c| c.piece == Some(piece));
        here.map(Corps::staying).sum()
    };
    let force = |c: &Corps| -> Option<(usize, i64)> {
        let piece = c.piece?;
        let all = c
            .divisions
            .iter()
            .filter_map(|&id| ground.view.division(id));
        let (now, full) = all.fold((0, 0), |(now, full), d| {
            (now + power(ground.map, d), full + full_power(ground.map, d))
        });
        let left = total(piece) - c.staying();
        let ready = !c.moving
            && !busy(c.id)
            && c.divisions.len() >= tuning::LANDING_SIZE
            && now * 1000 >= full * tuning::READY
            && left * 1000 >= total(piece) * tuning::KEEP;
        ready.then_some((piece, now))
    };
    let ready: Vec<_> = corps
        .iter()
        .filter_map(|c| force(c).map(|(piece, power)| (piece, power, c.id)))
        .collect();
    if ready.is_empty() {
        return None;
    }
    let mut best: Option<(i64, Landing)> = None;
    for &from in ports {
        let piece = ground.piece_of[from.at.index()];
        // 때맞춰 모일 수 있는 군단 가운데 가장 센 것.
        let mut roads = vec![u32::MAX; ground.view.provinces.len()];
        for (p, n) in ground.spread_within([from.at], tuning::MARCH, |p| ground.ours(p)) {
            roads[p.index()] = n;
        }
        let close = |id: ArmyId| {
            let of = corps.iter().find(|c| c.id == id);
            let divisions = of.iter().flat_map(|c| &c.divisions);
            let divisions: Vec<_> = divisions.filter_map(|&d| ground.view.division(d)).collect();
            let near = divisions
                .iter()
                .filter(|d| roads[d.province.index()] <= tuning::MARCH);
            near.count() * 1000 >= divisions.len() * tuning::GATHERED
        };
        let here = ready
            .iter()
            .filter(|&&(at, _, id)| Some(at) == piece && close(id));
        let Some(&(_, power, army)) = here.max_by_key(|&&(_, power, id)| (power, Reverse(id)))
        else {
            continue;
        };
        let hops = sea_hops(ground, ground.waters(from.at));
        // 다른 바다에 있는 배는 호위하지 못한다.
        let escorts = ships.iter().filter(|d| hops[d.province.index()].is_some());
        if escorts.count() < tuning::ESCORT {
            continue;
        }
        let cells = (0..ground.view.provinces.len()).map(ProvinceId::from_index);
        let targets = cells.filter(|&p| ground.is_port(p) && ground.hostile(p) && wanted(p));
        for port in targets {
            let Some((shore, waters, n)) = beach(ground, port, &hops) else {
                continue;
            };
            let foes = ground.foes_at(&[shore, port]);
            if power * 1000 < foes * tuning::START_RATIO {
                continue;
            }
            let hub = i64::from(ground.view.provinces[port.index()].hub);
            let near = ground
                .owner(port)
                .is_some_and(|nation| ground.borders(nation));
            let worth = (ground.factory(port) * 10 + hub * 5) * 10_000
                / (10 + i64::from(n))
                / (10 + foes / 1000)
                / if near { 2 } else { 1 };
            if best.as_ref().is_none_or(|(most, _)| worth > *most) {
                let landing = Landing {
                    army,
                    from: from.at,
                    port,
                    shore,
                    waters,
                    way: n,
                    boarding: None,
                    escorted: false,
                    broken: false,
                    phase: Phase::Gathering,
                    deadline: ground.view.tick + tuning::GATHER,
                    power,
                };
                best = Some((worth, landing));
            }
        }
    }
    let (_, mut landing) = best?;
    let of = corps.iter().find(|c| c.id == landing.army);
    let troops = of.iter().flat_map(|c| &c.divisions);
    let mut troops = troops.filter_map(|&id| ground.view.division(id));
    landing.boarding = troops.find_map(|d| boards(ground, d, landing.from, landing.shore));
    Some(landing)
}

/// 이 사단이 `from`에서 `to`로 우클릭으로 갈 때 처음 들어서는 바다. 땅으로 이어져 있으면 걸어가므로 없다.
fn boards(
    ground: &Ground,
    d: &DivisionView,
    from: ProvinceId,
    to: ProvinceId,
) -> Option<ProvinceId> {
    let way = staff::route(ground.map, d.unit_type, |p| ground.ours(p), from, to)?;
    way.into_iter().find(|&p| ground.sea(p))
}

/// `port`를 따러 내릴 해안과 그 앞바다, 거기까지의 바다 칸 수. 항구 둘레 두 칸 가운데 보이는 수비가 가장 적은 곳이고, 같으면 보이는 곳,
/// 항구에 가깝고 바다로 가까운 곳이다. `hops`는 떠나는 앞바다부터 잰 것이다.
fn beach(
    ground: &Ground,
    port: ProvinceId,
    hops: &[Option<u32>],
) -> Option<(ProvinceId, ProvinceId, u32)> {
    let owner = ground.owner(port);
    let theirs = |p| ground.open(p) && ground.owner(p) == owner;
    let around = ground.spread_within([port], 2, theirs).into_iter();
    let landable = around.filter_map(|(shore, inland)| {
        let sea = ground
            .lanes(shore)
            .filter_map(|q| Some((hops[q.index()]?, q)));
        let (n, waters) = sea.min()?;
        let near = n <= tuning::REACH;
        // 보이지 않는 칸은 적이 없는 것이 아니라 모르는 것이다.
        let hidden = !ground.view.provinces[shore.index()].visible;
        near.then_some((ground.foes[shore.index()], hidden, inland, n, shore, waters))
    });
    landable
        .min()
        .map(|(.., n, shore, waters)| (shore, waters, n))
}

impl Landing {
    /// 한 걸음 나아간다.
    fn go_on(
        &mut self,
        ground: &Ground,
        corps: &[Corps],
        staff: &mut Staff,
        mending: &[DivisionId],
    ) -> Course {
        let tick = ground.view.tick;
        let of = corps.iter().find(|c| c.id == self.army);
        let troops: Vec<_> = of
            .iter()
            .flat_map(|c| &c.divisions)
            .filter_map(|&id| ground.view.division(id))
            .collect();
        let now: i64 = troops.iter().map(|d| power(ground.map, d)).sum();
        if ground.ours(self.port) {
            return Course::Won;
        }
        if now * 1000 < self.power * tuning::WORN || tick >= self.deadline {
            return Course::Lost;
        }
        match self.phase {
            Phase::Gathering => {
                let here = |d: &&&DivisionView| d.province == self.from && !d.retreating;
                let gathered =
                    troops.iter().filter(here).count() * 1000 >= troops.len() * tuning::GATHERED;
                let hops = sea_hops(ground, [self.waters]);
                let fit = |d: &&DivisionView| !is_troop(ground, d) && !mending.contains(&d.id);
                let ships = ground.troops().filter(fit);
                let ways: Vec<_> = ships.filter_map(|d| hops[d.province.index()]).collect();
                if ways.len() < tuning::ESCORT {
                    return Course::Lost; // 거기서 호위할 배가 이제 없다
                }
                let escorts = ways.iter().filter(|&&n| n == 0).count();
                if !gathered || escorts < tuning::ESCORT {
                    return Course::Going;
                }
                // 군함이 앞바다에서 본 것으로 내릴 곳을 다시 고른다.
                let near: Vec<_> = hops.iter().map(|n| n.filter(|&n| n <= 1)).collect();
                let Some((shore, ..)) = beach(ground, self.port, &near) else {
                    return Course::Lost;
                };
                if now * 1000 < ground.foes_at(&[shore]) * tuning::START_RATIO {
                    return Course::Lost;
                }
                self.shore = shore;
                self.phase = Phase::Crossing;
                self.deadline = tick + tuning::CROSS + tuning::CROSS_CELL * u64::from(self.way);
                if self.set_out_together(ground, staff, &troops, mending) {
                    self.escorted = true;
                    return Course::Going;
                }
                self.cross(staff);
            }
            Phase::Crossing => {
                let guarded = |d: &&DivisionView| {
                    let mut escorts = staff.escorts().iter();
                    escorts.any(|e| e.troops.contains(&d.id))
                };
                let whole = !self.escorted || self.broken || troops.iter().any(guarded);
                if !whole && !ground.ours(self.shore) {
                    // 호위가 깨졌다. 바다에 뜬 사단은 가던 해안에 내리고 땅에 남은 사단은 멈춰 있다. 아무도 떠나지 않았으면
                    // 상륙을 거두고, 이미 떠났으면 남은 사단만 뒤따라 보낸다.
                    self.broken = true;
                    let home = ground.piece_of[self.from.index()];
                    let left = |d: &&DivisionView| ground.piece_of[d.province.index()] != home;
                    if !troops.iter().any(left) {
                        return Course::Lost;
                    }
                }
                if self.escorted {
                    self.follow(ground, staff, &troops);
                }
                // 첫 사단이 해안을 땄고 뒤따르는 사단이 바다에 없으면 넓힌다.
                let afloat = troops
                    .iter()
                    .any(|d| ground.sea(d.province) && !d.retreating);
                if ground.ours(self.shore) && !afloat {
                    self.phase = Phase::Ashore;
                    self.deadline = tick + tuning::WIDEN;
                    self.widen(ground, staff);
                }
            }
            Phase::Ashore => {
                if self.escorted {
                    self.follow(ground, staff, &troops); // 되찾느라 남았던 사단
                }
                self.widen(ground, staff);
            }
            Phase::Returning => {} // `Navy::land`가 먼저 가른다
        }
        Course::Going
    }

    /// 군단을 건너보낸다. 바다 칸을 먼저 찍는다. 해안만 찍으면 땅으로 이어진 곳에는 걸어서 간다. 앞바다에 다 모인 다음 함께 내린다.
    fn cross(&self, staff: &mut Staff) {
        let army = self.army;
        let destination = self.waters;
        organize::press(staff, Order::MoveArmy { army, destination });
        let destination = self.shore;
        organize::press(staff, Order::MoveArmyNext { army, destination });
    }

    /// 군함과 함께 가지 못하고 떠난 땅에 남은 사단을 저마다 뒤따라 보낸다. 바다에 떴거나 해안에서 싸우는 사단은 건드리지 않는다:
    /// 군단을 통째로 다시 보내면 막 딴 해안을 비우고 앞바다로 도로 나간다. 지친 사단은 되찾은 다음에 보낸다.
    fn follow(&self, ground: &Ground, staff: &mut Staff, troops: &[&DivisionView]) {
        let home = ground.piece_of[self.from.index()];
        let sails = |id| staff.escorts().iter().any(|e| e.troops.contains(&id));
        let stays = |d: &&&DivisionView| {
            let at_home = ground.piece_of[d.province.index()] == home;
            at_home && !d.retreating && !is_spent(ground, d) && !sails(d.id)
        };
        let left: Vec<_> = troops.iter().filter(stays).map(|d| d.id).collect();
        for division in left {
            self.send_after(ground, staff, division);
        }
    }

    /// 사단 하나를 앞바다를 거쳐 내릴 해안으로 보낸다. 해안을 이미 땄으면 바로 거기로 보낸다: 앞바다까지만 가는 사단은 그사이 상륙이
    /// 끝나면 집으로 불려 온다([`Navy::call_home`]).
    fn send_after(&self, ground: &Ground, staff: &mut Staff, division: DivisionId) {
        if ground.ours(self.shore) {
            let destination = self.shore;
            let order = Order::Move {
                division,
                destination,
            };
            organize::press(staff, order);
            return;
        }
        let destination = self.waters;
        organize::press(
            staff,
            Order::Move {
                division,
                destination,
            },
        );
        let destination = self.shore;
        organize::press(
            staff,
            Order::MoveNext {
                division,
                destination,
            },
        );
    }

    /// 배를 타는 바다에 남는 군함이 와 있으면, 떠날 항구에 모인 사단들과 함께 건너게 한다. 아직 오지 못한 사단은 저마다 뒤따른다.
    /// 그럴 군함이 없거나 걸어서 갈 수 있으면 거짓이고 아무것도 바꾸지 않는다.
    fn set_out_together(
        &self,
        ground: &Ground,
        staff: &mut Staff,
        troops: &[&DivisionView],
        mending: &[DivisionId],
    ) -> bool {
        let (ready, late): (Vec<_>, Vec<_>) = troops
            .iter()
            .copied()
            .filter(|d| !d.retreating && !is_spent(ground, d))
            .partition(|d| d.province == self.from);
        // 병종마다 다른 바다로 가면 참모가 가장 많은 쪽에 모은다.
        let mut seas = ready.iter();
        let sea = seas.find_map(|d| boards(ground, d, self.from, self.shore));
        // 바로 앞바다로 건너면 거기 선 군함이 이미 지킨다.
        let Some(sea) = sea.filter(|&sea| sea != self.waters) else {
            return false;
        };
        let ships = ground.troops().filter(|d| !is_troop(ground, d));
        let ships = ships.filter(|d| !d.retreating && !mending.contains(&d.id));
        let ships: Vec<_> = ships.collect();
        // 앞바다에 선 배와 제 항구에 남길 한 척([`Navy::muster`])은 데려가지 않는다.
        let spare = ships.len().saturating_sub(tuning::ESCORT + 1);
        let here = ships.iter().filter(|d| d.province == sea);
        let ships: Vec<_> = here.copied().take(spare).collect();
        if ships.is_empty() {
            return false;
        }
        // 지키던 함대의 배도 데려간다. 함대에 두면 그 함대가 쫓으러 나서거나 제자리로 돌아간다.
        enroll(staff, &ships, None);
        // 집결을 거둔다. 두면 오지 못한 사단이 있을 때, 해안을 딴 사단을 떠난 항구로 도로 부른다.
        organize::press(staff, Order::Cancel { army: self.army });
        let escort = Order::Escort {
            ships: ships.iter().map(|d| d.id).collect(),
            troops: ready.iter().map(|d| d.id).collect(),
            to: self.shore,
        };
        if !organize::press(staff, escort) {
            return false;
        }
        for d in late {
            self.send_after(ground, staff, d.id);
        }
        true
    }

    /// 내린 곳에서 항구까지와 그 둘레를 지역 점령으로 맡긴다.
    fn widen(&self, ground: &Ground, staff: &mut Staff) {
        let owner = ground.owner(self.port);
        let land = |p: ProvinceId| ground.open(p) && (ground.owner(p) == owner || ground.ours(p));
        let around = ground.spread_within([self.port], 2, land);
        let mut cells: Vec<_> = around
            .into_iter()
            .map(|(p, _)| p)
            .chain([self.shore])
            .collect();
        cells.sort_unstable();
        cells.dedup();
        occupy(staff, self.army, cells);
    }

    /// 거둔다. 건너간 사단은 떠난 항구로 돌아온다. 그 항구를 잃었거나 아직 떠나지 않았으면 그 자리에서 군단의 일로 돌아간다.
    /// 돌아오는 길에 나섰는가를 돌려준다.
    fn withdraw(&self, ground: &Ground, staff: &mut Staff) -> bool {
        let army = self.army;
        let destination = self.from;
        let home = self.phase != Phase::Gathering && ground.ours(destination);
        // 건너는 중이면 거두지 않고 바로 돌린다. 거두면 아직 땅을 걷던 사단이 한 번 서서, 가던 칸을 처음부터 다시 걷는다.
        if !(home && self.phase == Phase::Crossing) {
            organize::press(staff, Order::Cancel { army });
        }
        if !(home && organize::press(staff, Order::MoveArmy { army, destination })) {
            return false;
        }
        // 군함과 함께 건너던 사단은 직접 받은 명령을 하고 있어 군단의 집결을 따르지 않는다. 저마다 불러들인다.
        if self.phase == Phase::Crossing && self.escorted {
            let crossing = ground.troops().filter(|d| {
                let army = d.own.as_ref().and_then(|own| own.army);
                is_troop(ground, d) && army == Some(self.army)
            });
            for d in crossing.filter(|d| !d.retreating) {
                // 떠날 항구에 서 있어도 명령을 낸다. 그래야 호위에서 빠져, 군함이 와도 떠나지 않는다.
                let division = d.id;
                let order = Order::Move {
                    division,
                    destination,
                };
                organize::press(staff, order);
            }
        }
        true
    }

    /// 돌아오기를 마쳤는가: 모두 떠난 땅에 있거나, 더 기다리지 않을 때가 됐다.
    fn is_back(&self, ground: &Ground, corps: &[Corps], tick: u64) -> bool {
        let home = ground.piece_of[self.from.index()];
        let of = corps.iter().find(|c| c.id == self.army);
        let mut troops = of.iter().flat_map(|c| &c.divisions);
        let back = troops.all(|&id| {
            let d = ground.view.division(id);
            d.is_none_or(|d| ground.piece_of[d.province.index()] == home)
        });
        home.is_none() || back || tick >= self.deadline
    }
}
