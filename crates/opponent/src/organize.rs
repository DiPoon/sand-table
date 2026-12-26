//! 편성과 국경: 사단을 군단에 넣고, 군단을 야전군으로 묶어 국경 전체를 맡기고, 자동 생산 목록을 정한다.
//!
//! **이어진 우리 땅마다 야전군 하나**가 그 땅의 국경 전체를 전선으로 맡는다. 군단 여럿에 저마다 전체
//! 국경을 맡기면 같은 국경에 겹쳐 서지만, 야전군은 국경을 군단마다 나눈다(operations.md §5.2). 전선은
//! 땅이 넓어지거나 줄어드는 것을 스스로 따라가므로, 여기서는 야전군이 없는 땅에 새로 세우고, 땅이 갈라지면
//! 나누고, 이어져 한 땅에 둘이 되면 합친다.
//!
//! 치러 나가는 군단도 야전군에서 빼지 않는다. 군단이 받은 작전이 야전군의 것보다 먼저이고, 거두면
//! 저절로 국경으로 돌아온다.

use alloc::vec;
use alloc::vec::Vec;
use core::cmp::Reverse;

use sim::{ArmyId, CorpsRef, DivisionId, FactionId, Job, Membership, ProvinceId, UnitTypeId};
use staff::{Against, Army, Line, Map, Mission, Order, ProductionList, Staff, Task};
use view::{DivisionView, View};

use crate::ground::Ground;
use crate::tuning;

/// 군단 하나와, 그 사단이 있는 땅.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Corps {
    pub id: ArmyId,
    /// 만든 틱.
    pub founded: u64,
    pub divisions: Vec<DivisionId>,
    /// 사단이 가장 많이 있는 이어진 우리 땅. 우리 땅에 있는 사단이 없으면 없다.
    pub piece: Option<usize>,
    /// 이번에 사단을 옮기라고 했다. 크기와 힘이 곧 달라지므로 다음에 따질 때까지 새로 치러 보내지 않는다.
    pub moving: bool,
    /// 바다 건너의 다른 우리 땅으로 가고 있는 사단의 수. 아직 여기 있어도 이 땅에 남는 군이 아니다.
    pub crossing: usize,
}

impl Corps {
    /// 이 땅에 남는 사단의 수.
    pub fn staying(&self) -> usize {
        self.divisions.len() - self.crossing
    }

    /// 명령이 이 군단을 가리키는 법.
    fn named(&self) -> CorpsRef {
        self.id.since(self.founded)
    }
}

/// 서버에 있는 군단마다 하나씩. 번호 순이다.
pub(crate) fn corps(ground: &Ground) -> Vec<Corps> {
    let mut all: Vec<_> = ground
        .view
        .armies
        .iter()
        .map(|a| Corps {
            id: a.id,
            founded: a.founded,
            divisions: Vec::new(),
            piece: None,
            moving: false,
            crossing: 0,
        })
        .collect();
    let mut on = vec![vec![0; ground.pieces.len()]; all.len()];
    for d in ground.troops() {
        let army = d.own.as_ref().and_then(|own| own.army);
        let Some(i) = army.and_then(|id| all.binary_search_by_key(&id, |c| c.id).ok()) else {
            continue;
        };
        all[i].divisions.push(d.id);
        if let Some(piece) = ground.piece_of[d.province.index()] {
            on[i][piece] += 1;
        }
    }
    for (corps, on) in all.iter_mut().zip(on) {
        let most = on.iter().copied().max().unwrap_or(0);
        corps.piece = on.iter().position(|&n| n == most && n > 0);
        let Some(home) = corps.piece else { continue };
        let ids = corps.divisions.iter();
        // 우리 땅이 끊겨 떨어진 데에 선 사단은 건너가는 것이 아니다. 배에 있거나 배를 탈 사단만 센다.
        let away = ids
            .filter_map(|&id| ground.view.division(id))
            .filter(|d| {
                let path = d.own.iter().flat_map(|own| &own.path);
                path.copied().chain([d.province]).any(|p| ground.sea(p))
            })
            .filter(|d| {
                let to = ground.piece_of[bound_for(d).index()];
                to.is_some_and(|to| to != home)
            });
        corps.crossing = away.count();
        // 건너간 사단은 거기 군단에 든다. 그때까지는 사단을 옮기는 중인 군단이다.
        corps.moving = corps.crossing > 0;
    }
    all
}

/// 가려는 곳. 멈춰 있으면 선 칸이다.
pub(crate) fn bound_for(d: &DivisionView) -> ProvinceId {
    let own = d.own.as_ref();
    own.and_then(|own| own.path.last())
        .copied()
        .unwrap_or(d.province)
}

/// 한 번 누른다. 참모가 받지 않으면 거짓이고, 다음에 따질 때 그때의 형편에서 다시 정한다.
pub(crate) fn press(staff: &mut Staff, order: Order) -> bool {
    staff.order(&order).is_ok()
}

/// 지금의 조직. 해체한 야전군은 뺀다.
pub(crate) fn army(staff: &Staff, id: ArmyId) -> Option<&Army> {
    let armies = staff.observed().0;
    armies.iter().find(|a| a.id == id && !a.dissolved)
}

/// 군단에 첫 작전을 맡긴다. 이미 맡은 것이 있으면 그것을 고쳐 하던 움직임을 잇는다. 받았으면 작전의 번호다.
pub(crate) fn assign(staff: &mut Staff, id: ArmyId, task: Task) -> Option<u64> {
    let a = army(staff, id)?;
    if let (&[order_id], true) = (&a.order_ids[..], a.running) {
        let order = Order::Replace {
            army: id,
            order_id,
            task: task.clone(),
        };
        if press(staff, order) {
            return Some(order_id);
        }
    }
    press(staff, Order::Cancel { army: id });
    let order_id = army(staff, id)?.last_order_id + 1;
    let queue = Order::Queue {
        army: id,
        order_id,
        task,
    };
    (press(staff, queue) && press(staff, Order::Start { army: id })).then_some(order_id)
}

/// 사단을 새로 넣을 수 있는 자리: 비어 있는 군단을 먼저 쓰고, 없으면 새 군단을 만든다. 군단은 사단을 다 잃어도
/// 남고 아홉까지라, 빈 것을 두고 새로 만들면 자리가 떨어진다.
struct Slots {
    empty: Vec<CorpsRef>,
    new: usize,
}

impl Slots {
    fn take(&mut self) -> Option<Membership> {
        if !self.empty.is_empty() {
            return Some(Membership::Corps(self.empty.remove(0)));
        }
        self.new = self.new.checked_sub(1)?;
        Some(Membership::New)
    }
}

/// 사단을 쓸 만한 크기의 군단으로 묶는다. 새 군단의 번호는 다음 뷰에 있다. `busy`는 치러 나가 있는
/// 군단인가다: 그런 군단에서는 빼지 않고, 달리 넣을 군단이 없을 때만 거기 넣는다.
///
/// - 군단이 없는 사단과, 제 군단의 나머지와 이어지지 않은 땅에 선 사단을 그 땅의 군단에 넣는다. 군단 하나가
///   두 땅에 걸쳐 있으면 한쪽의 사단은 맡을 자리가 없다.
/// - 너무 큰 군단은 둘로 나누고, 한 땅의 군단끼리 크기가 많이 다르면 고르게 한다. 군단 하나가 공세의
///   단위라, 군이 한 군단에 몰려 있으면 보낼 수 있는 만큼을 보낼 수 없다.
///
/// 사단을 옮긴 군단에는 표시([`Corps::moving`])를 남긴다.
pub(crate) fn enlist(
    ground: &Ground,
    corps: &mut [Corps],
    staff: &mut Staff,
    busy: impl Fn(ArmyId) -> bool,
) {
    let moved = transfer(ground, corps, staff, busy);
    for c in corps.iter_mut().filter(|c| moved.contains(&c.id)) {
        c.moving = true;
    }
}

/// 사단을 옮기게 하고, 사단이 나가거나 들어온 군단을 돌려준다.
fn transfer(
    ground: &Ground,
    corps: &[Corps],
    staff: &mut Staff,
    busy: impl Fn(ArmyId) -> bool,
) -> Vec<ArmyId> {
    let mut moved = Vec::new();
    let mut send = |divisions: Vec<DivisionId>, to: Membership| {
        let from = corps.iter().filter(|c| {
            let mut own = c.divisions.iter();
            own.any(|d| divisions.contains(d))
        });
        moved.extend(from.map(|c| c.id));
        if let Membership::Corps(corps) = to {
            moved.push(corps.id);
        }
        press(staff, Order::Assign { divisions, to });
    };
    let idle = || corps.iter().filter(|c| !busy(c.id));
    let mut slots = Slots {
        empty: idle()
            .filter(|c| c.divisions.is_empty())
            .map(Corps::named)
            .collect(),
        new: Army::MAX_CORPS.saturating_sub(corps.len()),
    };
    let mut loose: Vec<Vec<DivisionId>> = vec![Vec::new(); ground.pieces.len()];
    for d in ground.troops() {
        let Some(piece) = ground.piece_of[d.province.index()] else {
            continue;
        };
        let own = d.own.as_ref().and_then(|own| own.army);
        let astray = match own {
            None => true,
            Some(id) => corps
                .iter()
                .any(|c| c.id == id && !busy(id) && c.piece != Some(piece)),
        };
        if astray {
            loose[piece].push(d.id);
        }
    }
    let mut placed = false;
    for (piece, loose) in loose.iter().enumerate() {
        let here = corps.iter().filter(|c| c.piece == Some(piece));
        let smallest = here.min_by_key(|c| (busy(c.id), c.divisions.len(), c.id));
        for divisions in loose.chunks(tuning::CORPS_SIZE) {
            let room = smallest.filter(|c| !busy(c.id) && c.divisions.len() < tuning::CORPS_MOST);
            let to = room
                .map(|c| Membership::Corps(c.named()))
                .or_else(|| slots.take())
                // 자리가 다 찼다. 이 땅의 가장 작은 군단에라도 넣는다.
                .or(smallest.map(|c| Membership::Corps(c.named())));
            if let Some(to) = to {
                placed = true;
                send(divisions.to_vec(), to);
            }
        }
    }
    if placed {
        return moved; // 옮긴 것을 다음 뷰에서 보고 나눈다
    }
    // 종류가 한쪽에 몰리지 않게 하나 걸러 하나씩 옮긴다.
    let part = |c: &Corps, count: usize| -> Vec<_> {
        let every_other = c.divisions.iter().copied().skip(1).step_by(2);
        every_other.take(count).collect()
    };
    let largest = idle().max_by_key(|c| c.divisions.len());
    if let Some(large) = largest.filter(|c| c.divisions.len() > tuning::CORPS_MOST)
        && let Some(to) = slots.take()
    {
        send(part(large, large.divisions.len() / 2), to);
        return moved;
    }
    for piece in 0..ground.pieces.len() {
        let here = || idle().filter(|c| c.piece == Some(piece));
        let (Some(large), Some(small)) = (
            here().max_by_key(|c| (c.divisions.len(), Reverse(c.id))),
            here().min_by_key(|c| (c.divisions.len(), c.id)),
        ) else {
            continue;
        };
        let (most, least) = (large.divisions.len(), small.divisions.len());
        if most > 2 * least + 2 {
            let to = Membership::Corps(small.named());
            send(part(large, (most - least) / 2), to);
        }
    }
    moved
}

/// 공세에 쓰지 않는데 제 작전이나 실패를 쥐고 있는 군단을 놓아준다. 그런 군단은 야전군의 전선으로 돌아가지
/// 않는다: 포위한 땅이 다시 이어져 섬멸이 실패하면 참모는 플레이어의 명령을 기다리며 세워 둔다.
pub(crate) fn release(staff: &mut Staff, busy: impl Fn(ArmyId) -> bool) {
    let armies = staff.observed().0.iter();
    let held = armies.filter(|a| !a.field && a.independent() && !busy(a.id));
    let held: Vec<_> = held.map(|a| a.id).collect();
    for army in held {
        press(staff, Order::Cancel { army });
    }
}

/// 전선이 맡은 이어진 땅들의 번호.
fn covered(ground: &Ground, army: &Army) -> Vec<usize> {
    let Some(Mission::Front { edges, coast, .. }) = army.queue.first() else {
        return Vec::new();
    };
    let cells = edges.iter().map(|e| e.0).chain(coast.cells());
    let mut pieces: Vec<_> = cells.filter_map(|p| ground.piece_of[p.index()]).collect();
    pieces.sort_unstable();
    pieces.dedup();
    pieces
}

/// 이어진 우리 땅마다 야전군 하나가 국경 전체를 맡게 한다.
///
/// 국경이 없는 땅의 전선은 늘 해안을 지킨다. 국경이 있는 땅에서는 `alarmed`일 때부터, 곧 적의 사단이 바다로 온 적이 있을 때부터
/// 해안도 함께 지킨다: 그 전에는 사단을 국경에서 빼지 않는다.
pub(crate) fn hold_borders(ground: &Ground, corps: &[Corps], staff: &mut Staff, alarmed: bool) {
    for (piece, land) in ground.pieces.iter().enumerate() {
        let here: Vec<_> = corps.iter().filter(|c| c.piece == Some(piece)).collect();
        let at = land.border.first().or(land.cells.first());
        let (Some(&at), Some(first)) = (at, here.first()) else {
            continue;
        };
        let guards = alarmed || land.border.is_empty();
        // 떨어져 있던 땅이 이어져 야전군이 둘이면 군단이 많은 쪽으로 합친다. 군단을 잃은 쪽은 아래에서 지운다.
        // 하나도 없으면, 이 땅의 군단이 할 일 없는 야전군에 묶여 있으면 그것을 쓰고, 아니면 새로 만든다.
        let field = fields_at(ground, staff, piece).first().copied();
        let field = field.or_else(|| idle_field(staff, first.id)).or_else(|| {
            press(staff, Order::CreateField { army: first.id });
            army(staff, first.id)?.parent
        });
        let Some(field) = field else { continue };
        for c in here {
            if army(staff, c.id).is_some_and(|a| a.parent != Some(field)) {
                let field = Some(field);
                press(staff, Order::AttachCorps { army: c.id, field });
            }
        }
        // 땅이 갈라졌고 다른 조각에도 군단이 있으면 이 땅만 다시 맡기고, 그 조각은 그 군단이 따로 맡는다. 한
        // 야전군이 둘을 맡으면 한쪽에 처진 사단 하나가 그 땅의 칸을 다 받아 거기 선 군단이 설 자리를 잃기도
        // 한다. 군단이 아직 없는 조각은 생길 때까지 함께 맡아 둔다.
        let manned = |other: &usize| corps.iter().any(|c| c.piece == Some(*other));
        let split = |a: &Army| {
            let land = covered(ground, a);
            !land.contains(&piece) || land.iter().any(|p| *p != piece && manned(p))
        };
        let other = |a: &Army| {
            let border = Against::Border;
            matches!(a.queue.first(), Some(Mission::Front { against, .. }) if (*against == border) == guards)
        };
        if army(staff, field).is_some_and(|a| split(a) || other(a)) {
            let task = match guards {
                true => Task::Front(at),
                false => Task::Border(at),
            };
            assign(staff, field, task);
        }
    }
    // 군단을 모두 다른 곳에 보낸 야전군은 지운다.
    let armies = staff.observed().0;
    let empty =
        |f: &&Army| f.field && !f.dissolved && !armies.iter().any(|a| a.parent == Some(f.id));
    let empty: Vec<_> = armies.iter().filter(empty).map(|f| f.id).collect();
    for army in empty {
        press(staff, Order::DisbandField { army });
    }
}

/// 이 땅의 국경을 맡은 야전군들. 군단이 많은 것부터다.
fn fields_at(ground: &Ground, staff: &Staff, piece: usize) -> Vec<ArmyId> {
    let armies = staff.observed().0;
    let size = |id| armies.iter().filter(|a| a.parent == Some(id)).count();
    let here = |a: &&Army| a.field && !a.dissolved && covered(ground, a).contains(&piece);
    let mut fields: Vec<_> = armies.iter().filter(here).map(|a| a.id).collect();
    fields.sort_by_key(|&id| (Reverse(size(id)), id));
    fields
}

/// 군단이 들어 있는, 맡은 전선이 없는 야전군.
fn idle_field(staff: &Staff, corps: ArmyId) -> Option<ArmyId> {
    let field = army(staff, army(staff, corps)?.parent?)?;
    field.queue.is_empty().then_some(field.id)
}

/// 군단도 사단도 없는 나라의 첫 사단을 무소속으로 만들게 한다.
///
/// 자동 생산 목록은 군단에 넣을 사단만 만들고, 군단은 사단이 있어야 생긴다([`enlist`]). 그래서 둘 다 없으면
/// 생산품이 쌓여도 영영 군이 없다. 하나만 나오면 군단으로 묶이고, 그다음은 목록이 만든다.
///
/// 가장 많이 만드는 땅에서 재고가 가장 많은 허브에 시킨다. 공장이 없는 땅에서는 쌓여 있던 것을 다 쓰면 끝나지 못하고,
/// 바다 건너의 작은 땅에서 시키면 군단이 거기 생겨 그다음 사단도 거기서만 나온다. 이미 만들고 있으면 더 시키지 않는다.
/// 다만 그 일이 공장 없는 땅에서 아무것도 받지 못하고 있으면 거둔다. 다음에 따질 때 공장이 있는 땅에서 다시 시킨다.
pub(crate) fn first_division(
    map: &Map,
    view: &View,
    us: FactionId,
    unit_type: UnitTypeId,
) -> Option<sim::Order> {
    let army = |d: &DivisionView| d.faction == us && !map.unit_types[d.unit_type.index()].naval;
    if !view.armies.is_empty() || view.divisions.iter().any(army) {
        return None;
    }
    let ground = Ground::new(map, view, us);
    let pieces = ground.pieces.iter();
    let made = pieces.map(|piece| piece.cells.iter().map(|&p| ground.factory(p)).sum());
    let made: Vec<i64> = made.collect();
    // 이 칸이 든 땅의 공장 레벨의 합.
    let made = |p: ProvinceId| ground.piece_of[p.index()].map_or(0, |i| made[i]);
    let hubs = view.provinces.iter().enumerate().filter_map(|(i, p)| {
        let at = ProvinceId::from_index(i);
        let ours = p.controller == Some(us) && p.hub > 0 && !p.in_battle;
        let stock = p.own.as_ref()?.stock;
        ours.then_some((made(at), stock, Reverse(at)))
    });
    let best = hubs.max();

    let mut works = view.faction.works.iter();
    let coming = works.find_map(|w| match w.job {
        Job::Raise { at, .. } => Some((w, at)),
        _ => None,
    });
    if let Some((work, at)) = coming {
        let elsewhere = best.is_some_and(|(made, ..)| made > 0);
        let stuck = work.received == 0 && !work.paused() && made(at) == 0 && elsewhere;
        let works = vec![work.id];
        return stuck.then_some(sim::Order::CancelWorks { works, by: None });
    }
    let (_, _, Reverse(at)) = best?;
    Some(sim::Order::Raise {
        at,
        unit_type,
        army: None,
        count: 1,
        by: None,
    })
}

/// 자동 생산 목록. 철도를 잇고 재고를 얼마쯤 채운 다음, 남는 것으로 공장과 사단을 만든다.
///
/// 생산 시설과 사단 가운데 무엇이 먼저인지만 형편에 따라 바꾼다. 둘 다 끝이 없는 일이라 앞의 것이 대개 다
/// 쓴다: 시설이 시작할 때의 [`tuning::GROWTH`]가 될 때까지는 시설이, 그다음에는 사단이 먼저다.
pub(crate) fn production(ground: &Ground, staff: &Staff, home_factories: i64) -> ProductionList {
    let cells = (0..ground.view.provinces.len()).map(ProvinceId::from_index);
    let factories: i64 = cells
        .filter(|&p| ground.ours(p))
        .map(|p| ground.factory(p))
        .sum();
    let grown = factories * 1000 >= home_factories * tuning::GROWTH;
    let [first, second, third] = if grown {
        [Line::Front, Line::Raise, Line::Factories]
    } else {
        [Line::Factories, Line::Front, Line::Raise]
    };
    let order = [
        Line::Fighting,
        Line::Resting,
        Line::Manual,
        Line::Connect,
        Line::Rails,
        Line::Stock,
        first,
        second,
        third,
    ];
    ProductionList {
        lines: order.map(|line| (line, true)).to_vec(),
        stock: tuning::STOCK,
        works: tuning::WORKS,
        ..staff.production().clone()
    }
}
