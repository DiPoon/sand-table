//! 편성과 국경: 사단을 군단에 넣고, 군단을 야전군으로 묶어 국경 전체를 맡기고, 자동 생산 목록을 정한다.
//!
//! **이어진 우리 땅마다 야전군 하나**가 그 땅의 국경 전체를 전선으로 맡는다. 군단 여럿에 저마다 전체
//! 국경을 맡기면 같은 국경에 겹쳐 서지만, 야전군은 국경을 군단마다 나눈다(operations.md §5.2). 전선은
//! 땅이 넓어지거나 줄거나 갈라지는 것을 스스로 따라가므로, 여기서는 야전군이 없는 땅에 새로 세우고 한
//! 땅에 둘이 된 것을 합치기만 한다.
//!
//! 치러 나가는 군단도 야전군에서 빼지 않는다. 군단이 받은 작전이 야전군의 것보다 먼저이고, 거두면
//! 저절로 국경으로 돌아온다.

use alloc::vec;
use alloc::vec::Vec;

use sim::{ArmyId, DivisionId, Membership, ProvinceId};
use staff::{Army, Line, Mission, Order, ProductionList, Staff, Task};

use crate::ground::Ground;
use crate::tuning;

/// 군단 하나와, 그 사단이 있는 땅.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Corps {
    pub id: ArmyId,
    pub divisions: Vec<DivisionId>,
    /// 사단이 가장 많이 있는 이어진 우리 땅. 우리 땅에 있는 사단이 없으면 없다.
    pub piece: Option<usize>,
}

/// 서버에 있는 군단마다 하나씩. 번호 순이다.
pub(crate) fn corps(ground: &Ground) -> Vec<Corps> {
    let mut all: Vec<_> = ground
        .view
        .armies
        .iter()
        .map(|a| Corps {
            id: a.id,
            divisions: Vec::new(),
            piece: None,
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
    }
    all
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

/// 군단이 없는 사단을 군단에 넣고, 너무 큰 군단을 나눈다. 새 군단의 번호는 다음 뷰에 있다. `busy`는 치러
/// 나가 있는 군단인가다.
pub(crate) fn enlist(
    ground: &Ground,
    corps: &[Corps],
    staff: &mut Staff,
    busy: impl Fn(ArmyId) -> bool,
) {
    let mut count = corps.len();
    let mut loose: Vec<Vec<DivisionId>> = vec![Vec::new(); ground.pieces.len()];
    for d in ground.troops() {
        let free = d.own.as_ref().is_some_and(|own| own.army.is_none());
        if let (true, Some(piece)) = (free, ground.piece_of[d.province.index()]) {
            loose[piece].push(d.id);
        }
    }
    for (piece, loose) in loose.into_iter().enumerate() {
        let here = corps.iter().filter(|c| c.piece == Some(piece));
        let smallest = here.min_by_key(|c| (c.divisions.len(), c.id));
        for divisions in loose.chunks(tuning::CORPS_SIZE) {
            let to = match smallest {
                Some(c) if c.divisions.len() < tuning::CORPS_MOST => Membership::Corps(c.id),
                _ if count < Army::MAX_CORPS => {
                    count += 1;
                    Membership::New
                }
                // 군단의 자리가 다 찼다. 가장 작은 군단에 넣는다.
                _ => match smallest.or(corps.iter().min_by_key(|c| (c.divisions.len(), c.id))) {
                    Some(c) => Membership::Corps(c.id),
                    None => continue,
                },
            };
            let divisions = divisions.to_vec();
            press(staff, Order::Assign { divisions, to });
        }
    }
    let large = corps
        .iter()
        .filter(|c| c.divisions.len() > tuning::CORPS_MOST && !busy(c.id))
        .max_by_key(|c| c.divisions.len());
    if let (Some(large), true) = (large, count < Army::MAX_CORPS) {
        // 종류가 한쪽에 몰리지 않게 하나 걸러 하나씩 옮긴다.
        let divisions = large.divisions.iter().copied().skip(1).step_by(2).collect();
        let to = Membership::New;
        press(staff, Order::Assign { divisions, to });
    }
}

/// 전선이 맡은 이어진 땅들의 번호.
fn covered(ground: &Ground, army: &Army) -> Vec<usize> {
    let Some(Mission::Front { edges, .. }) = army.queue.first() else {
        return Vec::new();
    };
    let mut pieces: Vec<_> = edges
        .iter()
        .filter_map(|(p, _)| ground.piece_of[p.index()])
        .collect();
    pieces.sort_unstable();
    pieces.dedup();
    pieces
}

/// 이어진 우리 땅마다 야전군 하나가 국경 전체를 맡게 한다.
pub(crate) fn hold_borders(ground: &Ground, corps: &[Corps], staff: &mut Staff) {
    for (piece, land) in ground.pieces.iter().enumerate() {
        let here: Vec<_> = corps.iter().filter(|c| c.piece == Some(piece)).collect();
        let (Some(&at), Some(first)) = (land.border.first(), here.first()) else {
            continue;
        };
        let field = match fields_at(ground, staff, piece)[..] {
            // 이 땅을 맡은 야전군이 없다. 이 땅의 군단이 할 일 없는 야전군에 묶여 있으면 그것을 쓴다.
            [] => idle_field(staff, first.id).or_else(|| {
                press(staff, Order::CreateField { army: first.id });
                army(staff, first.id)?.parent
            }),
            // 떨어져 있던 땅이 이어졌다. 군단이 많은 쪽으로 합친다.
            [keep, ref rest @ ..] => {
                for &army in rest {
                    press(staff, Order::DisbandField { army });
                }
                Some(keep)
            }
        };
        let Some(field) = field else { continue };
        for c in here {
            if army(staff, c.id).is_some_and(|a| a.parent != Some(field)) {
                let field = Some(field);
                press(staff, Order::AttachCorps { army: c.id, field });
            }
        }
        if army(staff, field).is_some_and(|a| a.queue.is_empty()) {
            assign(staff, field, Task::Front(at));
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
    fields.sort_by_key(|&id| (core::cmp::Reverse(size(id)), id));
    fields
}

/// 군단이 들어 있는, 맡은 전선이 없는 야전군.
fn idle_field(staff: &Staff, corps: ArmyId) -> Option<ArmyId> {
    let field = army(staff, army(staff, corps)?.parent?)?;
    field.queue.is_empty().then_some(field.id)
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
