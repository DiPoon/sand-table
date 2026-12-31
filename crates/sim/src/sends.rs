//! 보내기: 한 칸의 재고를 정해 준 길을 따라 다른 칸으로 옮긴다(economy.md §4).
//!
//! 서버는 길을 찾지도, 누가 먼저 받을지 견주지도 않는다. 걸어 둔 보내기를 받은 차례로 보며, 저마다
//! 가장 좁은 구간이 허락하는 만큼을 옮긴다. 한 틱의 일은 보내기의 수와 길의 길이에 비례하고, 걸어 둔 것이
//! 하나라도 있으면 구간의 남은 용량을 한 번 채운다(유럽에서 구간 1만 개를 덮어쓰는 만큼).
//!
//! **구간**은 이웃한 두 칸 사이다. 이번 틱에 구간마다 남은 용량은 `Roads`가 든다.
//!
//! 바다를 지나는 보내기는 두 걸음이다(rules.md §11). 모든 진영의 보내기가 옮길 양을 먼저 정하고, 그다음에 적 군함이
//! 있는 바다마다 지나는 것을 한꺼번에 깎는다. 그래서 누구의 것을 먼저 보아도 결과가 같다.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec;
use alloc::vec::Vec;

use crate::command::RejectReason as Reject;
use crate::id::{Among, FactionId, ProvinceId, SendId};
use crate::naval;
use crate::state::{FactionState, ProvinceState, State};
use crate::works;
use crate::world::World;

/// 진영 하나가 걸어 둔 보내기.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sends {
    /// 마지막으로 붙인 번호.
    pub last: u32,
    /// 받은 차례이자 번호 순.
    pub list: Vec<Send>,
}

/// 보내기 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Send {
    /// 진영 안의 번호.
    pub id: SendId,
    /// 떠나는 칸에서 받는 칸까지 차례로 지나는 칸.
    pub path: Vec<ProvinceId>,
    /// 아직 보내지 않은 양(1,000분의 1 단위). 0이 되면 다음 틱에 목록에서 빠진다.
    pub left: i64,
    /// 지난 틱에 떠난 양.
    pub moved: i64,
    /// 그 가운데 바다에서 잃은 양.
    pub lost: i64,
}

/// 바다 칸 하나에서 한 틱에 잃은 보급.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Loss {
    /// 바다 칸.
    pub at: ProvinceId,
    /// 잃은 양(1,000분의 1 단위).
    pub amount: i64,
}

impl Send {
    /// 떠나는 칸.
    pub fn from(&self) -> ProvinceId {
        self.path[0]
    }

    /// 받는 칸.
    pub fn to(&self) -> ProvinceId {
        self.path[self.path.len() - 1]
    }
}

/// 지도의 구간마다 이번 틱에 남은 용량. 지도는 바뀌지 않으므로 엔진이 한 번 만들어 두고 다시 쓴다.
pub(crate) struct Roads {
    /// 칸마다, 이웃의 목록(`neighbours`)이 시작하는 자리. 하나 더 있다.
    first: Vec<usize>,
    /// 칸마다의 이웃을 차례로 이어 붙인 것.
    neighbours: Vec<ProvinceId>,
    /// `neighbours`의 자리마다, 그 구간의 번호. 양쪽에서 같은 번호다.
    segments: Vec<usize>,
    /// 구간마다 이번 틱에 남은 용량.
    room: Vec<i64>,
    /// 구간마다 바닷길인가. 바닷길의 용량은 진영마다 따로 센다.
    lanes: Vec<bool>,
}

impl Roads {
    pub(crate) fn new(world: &World) -> Self {
        let mut roads = Self {
            first: Vec::with_capacity(world.provinces.len() + 1),
            neighbours: Vec::new(),
            segments: Vec::new(),
            room: Vec::new(),
            lanes: Vec::new(),
        };
        for (index, province) in world.provinces.iter().enumerate() {
            let here = ProvinceId::from_index(index);
            roads.first.push(roads.neighbours.len());
            let edges = province.edges.iter().map(|edge| (edge.to, false));
            let lanes = province.lanes.iter().map(|lane| (lane.to, true));
            for (to, lane) in edges.chain(lanes) {
                // 번호가 작은 쪽에서 본 구간은 이미 번호를 받았다.
                let known = (to < here).then(|| roads.segment(to, here));
                let segment = known.flatten().unwrap_or_else(|| {
                    roads.room.push(0);
                    roads.lanes.push(lane);
                    roads.room.len() - 1
                });
                roads.neighbours.push(to);
                roads.segments.push(segment);
            }
        }
        roads.first.push(roads.neighbours.len());
        roads
    }

    /// 이웃한 칸들. 바닷길로 이은 칸도 든다.
    pub(crate) fn neighbours(&self, of: ProvinceId) -> &[ProvinceId] {
        &self.neighbours[self.first[of.index()]..self.first[of.index() + 1]]
    }

    /// 이웃한 두 칸 사이의 구간. 이웃이 아니면 없다.
    fn segment(&self, from: ProvinceId, to: ProvinceId) -> Option<usize> {
        let at = self.neighbours(from).iter().position(|&p| p == to)?;
        Some(self.segments[self.first[from.index()] + at])
    }

    /// 모든 구간을 이번 틱의 용량으로 되돌린다.
    fn refill(&mut self, world: &World, state: &State) {
        let rules = &world.rules.economy;
        let (road, sea) = (rules.capacity(0), world.rules.naval.lane_capacity);
        for (room, &lane) in self.room.iter_mut().zip(&self.lanes) {
            *room = if lane { sea } else { road };
        }
        for rail in state.rails.iter().filter(|r| r.level > 0) {
            if let Some(segment) = self.segment(rail.a, rail.b) {
                self.room[segment] = rules.capacity(rail.level);
            }
        }
    }
}

/// 경제 단계의 끝: 모든 진영의 보내기를 받은 차례로 옮긴다.
///
/// 땅의 구간은 양쪽 칸을 함께 가진 진영만 쓰고 바닷길의 용량은 진영마다 따로 세므로, 진영을 보는 차례가 결과에
/// 닿지 않는다.
pub(crate) fn run(world: &World, state: &mut State, embattled: &[bool], roads: &mut Roads) {
    for sends in &mut state.sends {
        sends.list.retain(|s| s.left > 0); // 지난 틱에 다 옮긴 것
    }
    for d in &mut state.divisions {
        d.raided = false;
    }
    if state.sends.iter().all(|s| s.list.is_empty()) {
        return;
    }
    let rules = &world.rules.economy;
    roads.refill(world, state);
    let mut crossed = Vec::new();
    // 바다를 지나는 것은 맞고 남은 만큼만 닿는다. 모두 정해질 때까지 받는 칸에 넣지 않고 자리만 잡아 둔다.
    let mut afloat = Vec::new();
    // 짓고 있는 항구로는 배로 온 것이 공사에 바로 들어가고, 땅으로 온 것은 재고가 된다. 같은 칸으로 와도 따로 센다: 하나가 다른
    // 하나의 자리를 줄이지 않는다.
    let mut expected: BTreeMap<(ProvinceId, bool), i64> = BTreeMap::new();
    for (index, sends) in state.sends.iter_mut().enumerate() {
        let owner = Some(FactionId::from_index(index));
        let mut sailed: Vec<usize> = Vec::new(); // 이 진영이 쓴 바닷길
        for (nth, send) in sends.list.iter_mut().enumerate() {
            send.moved = 0;
            send.lost = 0;
            let (from, to) = (send.from().index(), send.to().index());
            let provinces = &state.provinces;
            // 교전 중인 칸에는 들어갈 수 있지만, 지나가거나 거기서 떠나지는 못한다.
            let open = |p: ProvinceId| {
                let ours = provinces[p.index()].controller == owner;
                (ours && (!embattled[p.index()] || p == send.to())) || world.is_sea(p)
            };
            // 배는 내 항구에서 떠나 내 항구에 내린다. 누구의 칸인지는 `open`이 본다.
            let port = |p: ProvinceId| provinces[p.index()].hub > 0 && world.is_harbor(p);
            // 짓고 있는 항구에는 그 공사의 몫만 내린다. 싸우는 동안에는 공사가 멈추므로 내리지 않는다.
            let books = &state.factions[index];
            let quay = quay(world, provinces, books, &send.path).filter(|_| !embattled[to]);
            let bound = (send.to(), quay.is_some());
            let coming = expected.get(&bound).copied().unwrap_or(0);
            let landing = |pair: &[ProvinceId]| match (world.is_sea(pair[0]), world.is_sea(pair[1]))
            {
                (true, false) => port(pair[1]) || (quay.is_some() && pair[1] == send.to()),
                (false, true) => port(pair[0]),
                _ => true,
            };
            let space = quay.unwrap_or(rules.storage(provinces[to].hub) - provinces[to].stock);
            let free = space - coming;
            let mut amount = send.left.min(provinces[from].stock).min(free);
            if amount <= 0 || !open(send.from()) {
                continue;
            }
            // 길은 한 번만, 막힌 데까지만 걷는다. 긴 보내기가 한도까지 쌓이면 거의 모두 앞의 것이 다 쓴 구간에 막혀
            // 있으므로, 끝까지 걸으면 하나도 옮기지 않는 데 틱의 시간을 다 쓴다.
            crossed.clear();
            let clear = send.path.windows(2).all(|pair| {
                if !open(pair[1]) || !landing(pair) {
                    return false;
                }
                let segment = roads.segment(pair[0], pair[1]);
                let segment = segment.expect("받을 때 이웃인지 봤다");
                amount = amount.min(roads.room[segment]);
                crossed.push(segment);
                amount > 0
            });
            // 막혔으면 이번 틱에는 떠나지 않는다. 바다를 지나는 것으로도 세지 않는다.
            if !clear {
                continue;
            }
            for &segment in &crossed {
                roads.room[segment] -= amount;
            }
            state.provinces[from].stock -= amount;
            send.left -= amount;
            send.moved = amount;
            let lanes = crossed.iter().filter(|&&segment| roads.lanes[segment]);
            let before = sailed.len();
            sailed.extend(lanes);
            if sailed.len() > before {
                *expected.entry(bound).or_default() += amount;
                afloat.push((index, nth));
            } else {
                state.provinces[to].stock += amount;
            }
        }
        // 다음 진영은 바닷길을 온전히 쓴다.
        for segment in sailed {
            roads.room[segment] = world.rules.naval.lane_capacity;
        }
    }
    raid(world, state, &afloat);
    for (faction, nth) in afloat {
        let send = &state.sends[faction].list[nth];
        let (to, landed) = (send.to(), send.moved - send.lost);
        if quay(
            world,
            &state.provinces,
            &state.factions[faction],
            &send.path,
        )
        .is_some()
        {
            works::land(world, state, FactionId::from_index(faction), to, landed);
        } else {
            state.provinces[to.index()].stock += landed;
        }
    }
}

/// 배로 가는 이 길의 끝이 짓고 있는 항구면, 그 공사가 이번 틱에 더 받을 수 있는 양.
///
/// 내린 것은 칸의 재고가 되지 않고 바로 공사에 들어간다: 재고가 되면
/// 거기 선 사단이 먼저 써서, 짓지 않고 보급만 받는 길이 된다.
fn quay(
    world: &World,
    provinces: &[ProvinceState],
    books: &FactionState,
    path: &[ProvinceId],
) -> Option<i64> {
    let [.., sea, to] = *path else {
        return None;
    };
    let province = &provinces[to.index()];
    let bare = province.hub == 0 && world.is_harbor(to);
    if !world.is_sea(sea) || !bare {
        return None;
    }
    works::hub_share(world, province, books, to)
}

/// 바다를 지나는 보내기(`afloat`: 진영과 그 목록의 칸 번호)를, 칠 부대가 없는 적 군함들이 깎는다.
///
/// 칸마다 군함들이 칠 수 있는 양의 합과 지나는 적 보급의 합 가운데 작은 쪽이 사라지고, 지나는 양에 비례해 나눈다.
/// 지나는 양은 떠날 때의 것으로 센다. 앞의 바다에서 깎인 만큼을 빼고 세면, 길이 서로 거꾸로 지나는 두 보내기 가운데
/// 어느 것을 먼저 볼지가 결과를 바꾼다.
fn raid(world: &World, state: &mut State, afloat: &[(usize, usize)]) {
    if afloat.is_empty() {
        return;
    }
    let raiders = naval::raiders(world, state);
    // 칸마다, 거기 있는 군함의 적인 진영들이 지나보내는 양.
    let mut passing: BTreeMap<ProvinceId, i64> = BTreeMap::new();
    for &(faction, nth) in afloat {
        let send = &state.sends[faction].list[nth];
        for at in &send.path {
            if raiders
                .get(at)
                .is_some_and(|r| r.faction.index() != faction)
            {
                *passing.entry(*at).or_default() += send.moved;
            }
        }
    }
    let mut hit = BTreeSet::new();
    for &(faction, nth) in afloat {
        let send = &mut state.sends[faction].list[nth];
        let sunk = &mut state.factions[faction].sunk;
        for &at in &send.path {
            let (Some(raiders), Some(&passing)) = (raiders.get(&at), passing.get(&at)) else {
                continue;
            };
            if raiders.faction.index() == faction {
                continue;
            }
            // 곱은 i64를 넘을 수 있다. 몫은 떠난 양보다 크지 않다.
            let share = i128::from(send.moved) * i128::from(raiders.power.min(passing));
            let share = i64::try_from(share / i128::from(passing)).expect("떠난 양을 넘지 않는다");
            let amount = share.min(send.moved - send.lost);
            if amount == 0 {
                continue;
            }
            send.lost += amount;
            match sunk.binary_search_by_key(&at, |loss| loss.at) {
                Ok(known) => sunk[known].amount += amount,
                Err(place) => sunk.insert(place, Loss { at, amount }),
            }
            hit.insert(at);
        }
    }
    for at in hit {
        for &ship in &raiders[&at].ships {
            state.divisions[ship].raided = true;
        }
    }
}

/// 한 진영이 한 틱에 새 보내기의 길에 적는 칸의 합. 거부된 것도 센다. 가장 긴 길(128칸)로 쌓아 둘 수 있는 명령의 수
/// (256)까지다.
pub const MAX_STEPS_A_TICK: usize = 256 * 128;

/// 보내기 명령의 길과 양이 맞는가. 누구의 칸인지도, 항구가 있는지도 보지 않는다: 열리지 않은 길이면 기다린다.
pub(crate) fn check(world: &World, path: &[ProvinceId], amount: i64) -> Result<(), Reject> {
    let rules = &world.rules.economy;
    if !(2..=rules.max_route).contains(&path.len()) || !(1..=rules.max_send).contains(&amount) {
        return Err(Reject::Malformed);
    }
    if path.iter().any(|p| p.index() >= world.provinces.len()) {
        return Err(Reject::UnknownProvince);
    }
    let joined = |pair: &[ProvinceId]| match world.step(pair[0], pair[1]) {
        Some(step) => step.by_ship || world.passable(pair[0]),
        None => false,
    };
    // 배는 항구에서 떠나 항구에 내린다. 바다를 지나는 보내기는 양 끝만 땅이고 그 사이는 모두 바다다. 바다에는 쌓아 둘 곳이
    // 없으므로 끝이 바다일 수도 없다.
    let at_sea = path.iter().filter(|&&p| world.is_sea(p)).count();
    let between = path.len() - 2;
    let ends_ashore = !world.is_sea(path[0]) && !world.is_sea(path[path.len() - 1]);
    let whole = ends_ashore && (at_sea == 0 || at_sea == between);
    // 같은 칸을 두 번 지나면 한 구간의 용량을 두 번 쓰게 된다.
    let mut once = path.to_vec();
    once.sort_unstable();
    once.dedup();
    if !whole || once.len() != path.len() || !path.windows(2).all(joined) {
        return Err(Reject::InvalidRoute);
    }
    Ok(())
}

/// 걸려 있는 번호(`live`)에서 `cancelled`를 뺀다. 하나도 없거나 번호가 오름차순이 아니면 그대로 두고 거부한다.
///
/// 두 목록 모두 오름차순이라 한 번씩만 훑는다([`Among`]).
pub(crate) fn cancel(
    world: &World,
    live: &mut Vec<SendId>,
    cancelled: &[SendId],
) -> Result<(), Reject> {
    if cancelled.len() > world.rules.economy.max_sends {
        return Err(Reject::Malformed);
    }
    let mut named = Among::new(cancelled)?;
    let before = live.len();
    live.retain(|id| !named.has(id));
    (live.len() < before)
        .then_some(())
        .ok_or(Reject::UnknownSend)
}

/// 새 보내기를 건다. [`check`]를 통과한 것이고, `number`는 마지막 번호의 다음이다.
pub(crate) fn add(sends: &mut Sends, number: u32, path: &[ProvinceId], amount: i64) {
    sends.last = number;
    sends.list.push(Send {
        id: SendId(number),
        path: path.to_vec(),
        left: amount,
        moved: 0,
        lost: 0,
    });
}

/// 빈 목록을 진영의 수만큼.
pub(crate) fn none(factions: usize) -> Vec<Sends> {
    vec![Sends::default(); factions]
}
