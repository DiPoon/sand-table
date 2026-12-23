//! 보내기: 한 칸의 재고를 정해 준 길을 따라 다른 칸으로 옮긴다(economy.md §4).
//!
//! 서버는 길을 찾지도, 누가 먼저 받을지 견주지도 않는다. 걸어 둔 보내기를 받은 차례로 보며, 저마다
//! 가장 좁은 구간이 허락하는 만큼을 옮긴다. 한 틱의 일은 보내기의 수와 길의 길이에 비례하고, 걸어 둔 것이
//! 하나라도 있으면 구간의 남은 용량을 한 번 채운다(유럽에서 구간 1만 개를 덮어쓰는 만큼).
//!
//! **구간**은 이웃한 두 칸 사이다. 이번 틱에 구간마다 남은 용량은 `Roads`가 든다.

use alloc::vec;
use alloc::vec::Vec;

use crate::command::RejectReason as Reject;
use crate::id::{Among, FactionId, ProvinceId, SendId};
use crate::state::State;
use crate::world::{EconomyRules, World};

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
}

impl Roads {
    pub(crate) fn new(world: &World) -> Self {
        let mut roads = Self {
            first: Vec::with_capacity(world.provinces.len() + 1),
            neighbours: Vec::new(),
            segments: Vec::new(),
            room: Vec::new(),
        };
        for (index, province) in world.provinces.iter().enumerate() {
            let here = ProvinceId::from_index(index);
            roads.first.push(roads.neighbours.len());
            for edge in &province.edges {
                // 번호가 작은 쪽에서 본 구간은 이미 번호를 받았다.
                let known = (edge.to < here).then(|| roads.segment(edge.to, here));
                let segment = known.flatten().unwrap_or_else(|| {
                    roads.room.push(0);
                    roads.room.len() - 1
                });
                roads.neighbours.push(edge.to);
                roads.segments.push(segment);
            }
        }
        roads.first.push(roads.neighbours.len());
        roads
    }

    /// 이웃한 두 칸 사이의 구간. 이웃이 아니면 없다.
    fn segment(&self, from: ProvinceId, to: ProvinceId) -> Option<usize> {
        let (start, end) = (self.first[from.index()], self.first[from.index() + 1]);
        let at = self.neighbours[start..end].iter().position(|&p| p == to)?;
        Some(self.segments[start + at])
    }

    /// 모든 구간을 이번 틱의 용량으로 되돌린다.
    fn refill(&mut self, rules: &EconomyRules, state: &State) {
        self.room.fill(rules.capacity(0));
        for rail in state.rails.iter().filter(|r| r.level > 0) {
            if let Some(segment) = self.segment(rail.a, rail.b) {
                self.room[segment] = rules.capacity(rail.level);
            }
        }
    }
}

/// 경제 단계의 끝: 모든 진영의 보내기를 받은 차례로 옮긴다.
///
/// 구간은 양쪽 칸을 함께 가진 진영만 쓰므로, 진영을 보는 차례가 결과에 닿지 않는다.
pub(crate) fn run(world: &World, state: &mut State, embattled: &[bool], roads: &mut Roads) {
    for sends in &mut state.sends {
        sends.list.retain(|s| s.left > 0); // 지난 틱에 다 옮긴 것
    }
    if state.sends.iter().all(|s| s.list.is_empty()) {
        return;
    }
    let rules = &world.rules.economy;
    roads.refill(rules, state);
    let mut crossed = Vec::new();
    for (index, sends) in state.sends.iter_mut().enumerate() {
        let owner = Some(FactionId::from_index(index));
        for send in &mut sends.list {
            send.moved = 0;
            let (from, to) = (send.from().index(), send.to().index());
            let provinces = &state.provinces;
            let open =
                |p: ProvinceId| provinces[p.index()].controller == owner && !embattled[p.index()];
            let free = rules.storage(provinces[to].hub) - provinces[to].stock;
            let mut amount = send.left.min(provinces[from].stock).min(free);
            if amount <= 0 || !send.path.iter().all(|&p| open(p)) {
                continue;
            }
            crossed.clear();
            for pair in send.path.windows(2) {
                let segment = roads.segment(pair[0], pair[1]);
                let segment = segment.expect("받을 때 이웃인지 봤다");
                amount = amount.min(roads.room[segment]);
                crossed.push(segment);
            }
            for &segment in &crossed {
                roads.room[segment] -= amount;
            }
            state.provinces[from].stock -= amount;
            state.provinces[to].stock += amount;
            send.left -= amount;
            send.moved = amount;
        }
    }
}

/// 한 진영이 한 틱에 새 보내기의 길에 적는 칸의 합. 거부된 것도 센다. 가장 긴 길(128칸)로 쌓아 둘 수 있는 명령의 수
/// (256)까지다.
pub const MAX_STEPS_A_TICK: usize = 256 * 128;

/// 보내기 명령의 길과 양이 맞는가. 누구의 칸인지는 보지 않는다: 열리지 않은 길이면 기다린다.
pub(crate) fn check(world: &World, path: &[ProvinceId], amount: i64) -> Result<(), Reject> {
    let rules = &world.rules.economy;
    if !(2..=rules.max_route).contains(&path.len()) || !(1..=rules.max_send).contains(&amount) {
        return Err(Reject::Malformed);
    }
    if path.iter().any(|p| p.index() >= world.provinces.len()) {
        return Err(Reject::UnknownProvince);
    }
    let joined = |pair: &[ProvinceId]| {
        world.edge_cost(pair[0], pair[1]).is_some() && world.passable(pair[0])
    };
    // 같은 칸을 두 번 지나면 한 구간의 용량을 두 번 쓰게 된다.
    let mut once = path.to_vec();
    once.sort_unstable();
    once.dedup();
    if once.len() != path.len() || !path.windows(2).all(joined) {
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

/// 새 보내기를 건다. [`check`]를 통과한 것이다.
pub(crate) fn add(sends: &mut Sends, path: &[ProvinceId], amount: i64) {
    sends.last += 1;
    sends.list.push(Send {
        id: SendId(sends.last),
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
