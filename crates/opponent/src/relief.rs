//! 끊긴 제 사단 구하기: 보급이 끊긴 땅까지 짧은 길을 하나 골라 그 길만 친다(docs/opponents.md §3).
//!
//! 끊긴 사단은 조직력을 되찾지 못한다(economy.md §6). 그대로 두면 지친 채 남으므로 풀 수 있으면 푼다. 밖의
//! 군단으로 먼저 따지고, 밖에서 할 만하지 않으면 안의 군단이 뚫고 나온다. 작전은 공세와 같은 지역 점령이다.

use alloc::vec::Vec;

use sim::ProvinceId;
use staff::Task;

use crate::ground::{Ground, full_power, power};
use crate::offensive::{self, Budget, Goal, Plan};
use crate::organize::Corps;
use crate::tuning;

/// 이어진 땅 `piece`가 보급에서 끊긴 땅인가: 우리 사단이 섰는데 보급의 근원이 하나도 없다. 근원이 싸우고 있어
/// 잠시 끊긴 땅은 넣지 않는다: 길을 열 일이 아니라 그 싸움을 이길 일이다.
fn is_cut(ground: &Ground, piece: usize) -> bool {
    !has_source(ground, piece) && trapped(ground, piece) > 0
}

fn has_source(ground: &Ground, piece: usize) -> bool {
    let mut cells = ground.pieces[piece].cells.iter();
    cells.any(|&p| ground.is_source(p))
}

/// 그 땅에 선 우리 사단의 수.
fn trapped(ground: &Ground, piece: usize) -> usize {
    let here = |p: ProvinceId| ground.piece_of[p.index()] == Some(piece);
    let troops = ground.troops();
    troops.filter(|d| !d.retreating && here(d.province)).count()
}

/// `area`를 차지하면 이어질, 끊긴 땅이 아직 있는가.
pub(crate) fn is_needed(ground: &Ground, area: &[ProvinceId]) -> bool {
    let around = area.iter().flat_map(|&p| ground.neighbors(p).chain([p]));
    let mut pieces: Vec<_> = around.filter_map(|p| ground.piece_of[p.index()]).collect();
    pieces.sort_unstable();
    pieces.dedup();
    pieces.into_iter().any(|piece| is_cut(ground, piece))
}

/// `area`가 아직 보급이 닿는 우리 땅에 닿아 있는가. 아니면 길목을 잃은 것이다.
pub(crate) fn has_way(ground: &Ground, area: &[ProvinceId]) -> bool {
    let mut around = area.iter().flat_map(|&p| ground.neighbors(p));
    around.any(|p| ground.piece_of[p.index()].is_some_and(|piece| has_source(ground, piece)))
}

/// 끊긴 땅 하나를 풀 계획. 할 만한 것 가운데 사단이 많이 갇히고 크게 앞서는 것을 고른다. 없으면 `None`이다.
pub(crate) fn plan(ground: &Ground, corps: &[Corps]) -> Option<Plan> {
    let cut = (0..ground.pieces.len()).filter(|&piece| is_cut(ground, piece));
    offensive::best(cut.flat_map(|piece| {
        let ways = ways_in(ground, piece).into_iter();
        ways.filter_map(move |(from, area)| open(ground, corps, piece, from, area))
    }))
}

/// 보급이 닿는 땅마다, 거기서 끊긴 땅 `piece`까지 가장 싼 길의 남의 칸들. 멀면 없다.
fn ways_in(ground: &Ground, piece: usize) -> Vec<(usize, Vec<ProvinceId>)> {
    let foreign = |p: ProvinceId| ground.open(p) && ground.hostile(p);
    let around = ground.pieces[piece].border.iter();
    let around: Vec<_> = around.flat_map(|&p| ground.neighbors(p)).collect();
    let near = ground.spread_within(around.iter().copied(), tuning::RELIEF_REACH - 1, foreign);
    let mut close = alloc::vec![false; ground.view.provinces.len()];
    for &(p, _) in &near {
        close[p.index()] = true;
    }
    let mut gates: Vec<(usize, ProvinceId)> = near
        .iter()
        .flat_map(|&(p, _)| ground.neighbors(p).map(move |q| (q, p)))
        .filter_map(|(q, p)| Some((ground.piece_of[q.index()]?, p)))
        .filter(|&(from, _)| from != piece)
        .collect();
    gates.sort_unstable();
    gates.dedup();
    gates
        .chunk_by(|a, b| a.0 == b.0)
        .filter(|gates| has_source(ground, gates[0].0))
        .filter_map(|gates| {
            let entries: Vec<_> = gates.iter().map(|g| g.1).collect();
            let ways = ground.ways(&entries, |p| close[p.index()]);
            let ends = around.iter();
            let ends = ends.filter_map(|&p| Some((ways.cost[p.index()]?, p)));
            let mut area = ways.path(ends.min()?.1);
            area.sort_unstable();
            Some((gates[0].0, area))
        })
        .collect()
}

/// 땅 `from`과 끊긴 땅 `piece` 사이의 `area`를 여는 계획.
fn open(
    ground: &Ground,
    corps: &[Corps],
    piece: usize,
    from: usize,
    area: Vec<ProvinceId>,
) -> Option<Plan> {
    let foes = ground.foes_at(&area);
    let enough = |force: i64| offensive::ratio(force, foes) >= tuning::HOME_RATIO;
    let outside = offensive::muster(ground, corps, from, &area, Budget::home());
    let plan = match outside.filter(|force| enough(force.striking())) {
        Some(force) => Plan {
            goal: Goal::Relief,
            task: offensive::with_border(ground, corps, from, &area),
            power: force.power,
            lone: force.lone,
            walk: force.walk,
            worth: offensive::ratio(force.striking(), foes),
            corps: force.corps,
            area,
        },
        None => {
            // 끊긴 땅에는 지킬 것이 없다. 거기 군단이 모두 나온다. 지친 군단은 남긴다.
            let (mut out, mut force) = (Vec::new(), 0);
            for c in corps.iter().filter(|c| c.piece == Some(piece) && !c.moving) {
                let troops = c.divisions.iter();
                let troops = troops.filter_map(|&id| ground.view.division(id));
                let (now, full) = troops.fold((0, 0), |(now, full), d| {
                    let ready = if d.retreating {
                        0
                    } else {
                        power(ground.map, d)
                    };
                    (now + ready, full + full_power(ground.map, d))
                });
                if now * 1000 >= full * tuning::READY {
                    out.push(c.id);
                    force += now;
                }
            }
            if out.is_empty() || !enough(force) {
                return None;
            }
            Plan {
                goal: Goal::Relief,
                corps: out,
                task: Task::Occupy(area.clone()),
                power: force,
                lone: false,
                walk: 0,
                worth: offensive::ratio(force, foes),
                area,
            }
        }
    };
    let trapped = i64::try_from(trapped(ground, piece)).unwrap_or(i64::MAX);
    Some(Plan {
        worth: trapped.saturating_mul(plan.worth.min(tuning::OVERWHELM_RATIO)),
        ..plan
    })
}
