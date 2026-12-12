//! 전선(operations-plan.md §5.2): 접촉 프로빈스, 줄 세우기, 따라가기와 거르기.
//!
//! 전선은 군이 맡은 접촉 프로빈스의 집합이다. 접촉 프로빈스는 자기가 통제하고, 자기가
//! 통제하지 않는 들어갈 수 있는 프로빈스와 맞닿은 프로빈스다. 통제자는 공개 정보라
//! (state.md §6) 전선을 정하는 데 안개 뒤의 정보가 쓰이지 않는다.
//!
//! 통제자가 바뀐 틱에, 이동 단계가 끝난 다음 전선이 접촉선을 따라간다(틱의 단계 2.3a).
//! 밀면 따라 나아가고, 밀리면 빼앗긴 칸의 바로 이웃으로 물러난다. 그 너머로 국경을 따라
//! 번지지는 않는다. 쉬고 있는 군(전선이 없고 공세 중도 아닌 군)에는 전선이 저절로 생기지 않는다.

use alloc::vec;
use alloc::vec::Vec;

use crate::id::{ArmyId, FactionId, ProvinceId};
use crate::state::{Army, Execution, ProvinceState, State};
use crate::world::World;

/// 이동 단계에서 통제자가 바뀐 프로빈스 하나.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Capture {
    /// 프로빈스. 이 값으로 정렬해 번호 순으로 본다.
    pub province: ProvinceId,
    /// 그 전의 통제자.
    pub previous: Option<FactionId>,
    /// 점령한 사단의 군. 군에 들지 않은 사단이 점령했으면 `None`이다.
    pub army: Option<ArmyId>,
}

/// `faction`에게 `province`가 접촉 프로빈스인가: `faction`이 통제하고, `faction`이 통제하지
/// 않는 들어갈 수 있는 이웃이 있다.
pub(crate) fn is_contact(
    world: &World,
    provinces: &[ProvinceState],
    faction: FactionId,
    province: ProvinceId,
) -> bool {
    provinces[province.index()].controller == Some(faction)
        && world.province(province).edges.iter().any(|edge| {
            world.passable(edge.to) && provinces[edge.to.index()].controller != Some(faction)
        })
}

/// 전선에서 접촉 프로빈스가 아닌 것을 뺀다. 뺀 것이 있으면 참이다.
pub(crate) fn filter(world: &World, provinces: &[ProvinceState], army: &mut Army) -> bool {
    let before = army.front.len();
    let faction = army.faction;
    army.front
        .retain(|&p| is_contact(world, provinces, faction, p));
    army.front.len() != before
}

/// 번호 순으로 정렬된 목록에 `p`를 넣는다. 이미 있으면 아무것도 하지 않고 거짓이다.
fn insert_sorted(list: &mut Vec<ProvinceId>, p: ProvinceId) -> bool {
    match list.binary_search(&p) {
        Ok(_) => false,
        Err(at) => {
            list.insert(at, p);
            true
        }
    }
}

/// 전선의 따라가기와 거르기에 쓰는 임시 버퍼. 엔진이 들고 다시 쓴다.
pub(crate) struct FrontScratch {
    factions: usize,
    /// `[프로빈스 × 진영 수 + 진영의 칸 번호]`: 이 단계를 시작할 때 그 진영의 어느 전선에
    /// 들어 있었는가.
    in_front: Vec<bool>,
    /// 군마다 이번 단계에서 전선이 바뀌었는가.
    changed: Vec<bool>,
    /// 군마다 점령한 곳을 전선에 넣는가: 이 단계를 시작할 때 전선이 있었거나 공세 중이었다.
    takes_captures: Vec<bool>,
}

impl FrontScratch {
    /// 프로빈스와 진영의 수에 맞춰 버퍼를 만든다.
    pub(crate) fn new(provinces: usize, factions: usize) -> Self {
        Self {
            factions,
            in_front: vec![false; provinces * factions],
            changed: Vec::new(),
            takes_captures: Vec::new(),
        }
    }

    fn slot(&self, province: ProvinceId, faction: FactionId) -> usize {
        province.index() * self.factions + faction.index()
    }
}

/// 단계 2.3a의 앞: 통제자가 바뀐 프로빈스를 번호 순으로 보며 전선을 따라가게 하고, 모든
/// 전선을 거른다. 전선이 바뀐 군에는 "다시 나눠야 함" 표시를 세운다. 실행 중인 물러날 선에
/// 든 프로빈스의 통제자가 바뀐 군과, 공격의 후보나 시작 조건이 바뀌었을 수 있는 군
/// ([`offensive_touched`])에도 세운다(§5.3).
///
/// `captures`는 번호 순으로 정렬되어 있어야 한다.
pub(crate) fn follow(
    world: &World,
    state: &mut State,
    captures: &[Capture],
    scratch: &mut FrontScratch,
) {
    if captures.is_empty() || state.armies.is_empty() {
        return;
    }
    let State {
        provinces, armies, ..
    } = state;

    // 이 단계를 시작할 때 진영마다 어느 전선에 들어 있었는가.
    scratch.in_front.fill(false);
    for army in armies.iter() {
        for &p in &army.front {
            let slot = scratch.slot(p, army.faction);
            scratch.in_front[slot] = true;
        }
    }
    scratch.changed.clear();
    scratch.changed.resize(armies.len(), false);
    scratch.takes_captures.clear();
    scratch.takes_captures.extend(
        armies
            .iter()
            .map(|a| !a.front.is_empty() || a.executing == Execution::Offensive),
    );

    for capture in captures {
        let c = capture.province;
        let Some(now) = provinces[c.index()].controller else {
            continue;
        };
        // 1. 점령한 사단의 군: c가 접촉 프로빈스면 그 군의 전선에 넣는다. 전선이 없고 공세 중도
        //    아니던 군에는 넣지 않는다. 넣으면 선을 긋지 않은 군(예비대, 사단에 직접 명령만
        //    내리는 판)이 점령할 때마다 그곳에 전선이 생겨 군 전체가 몰려간다. 공세 중인 군은
        //    전선이 없어도 넣는다: 공세가 끝나면 전선이 거기 있어야 한다(§5.4). 계획서의 규칙을
        //    좁게 읽은 것이다(operations-plan.md 맨 아래 "계획과 달라진 점").
        if let Some(index) = capture.army.and_then(ArmyId::index)
            && scratch.takes_captures[index]
            && is_contact(world, provinces, now, c)
            && insert_sorted(&mut armies[index].front, c)
        {
            scratch.changed[index] = true;
        }
        // 2. c를 빼앗긴 진영의 전선들: c와 맞닿은 자기 프로빈스 가운데, 이 단계를 시작할 때
        //    그 진영의 어느 전선에도 없던 것을 넣는다. 겹친 두 전선은 함께 받는다.
        let Some(lost_by) = capture.previous else {
            continue;
        };
        for (index, army) in armies.iter_mut().enumerate() {
            if army.faction != lost_by || army.front.binary_search(&c).is_err() {
                continue;
            }
            for edge in &world.province(c).edges {
                let n = edge.to;
                let fresh = !scratch.in_front[scratch.slot(n, lost_by)];
                if provinces[n.index()].controller == Some(lost_by)
                    && fresh
                    && insert_sorted(&mut army.front, n)
                {
                    scratch.changed[index] = true;
                }
            }
        }
    }

    // 3. 모든 전선을 거른다. 그리고 후보가 바뀐 군에 표시를 세운다.
    for (index, army) in armies.iter_mut().enumerate() {
        if filter(world, provinces, army) {
            scratch.changed[index] = true;
        }
        let touched = match army.executing {
            Execution::Hold => false,
            Execution::Fallback => captures
                .iter()
                .any(|capture| army.fallback.contains(&capture.province)),
            Execution::Offensive => offensive_touched(world, army, captures),
        };
        if scratch.changed[index] || touched {
            army.redeploy = true;
        }
    }
}

/// 공격 중인 군의 후보나 시작 조건이 이 틱의 점령으로 바뀌었을 수 있는가
/// (attack-lines-plan.md §5.5의 "다시 나누는 때").
///
/// - 단계를 치는 중: 구역의 칸이나 그 이웃의 통제자가 바뀌었을 때(후보가 바뀐다). 계획이
///   틀어졌는지는 2.3a의 `operations::end_stages`가 따로 본다.
/// - 구역을 아직 정하지 않은 공격(지연 뒤 처음, 기다리는 중): 통제자가 바뀐 칸이 맵 어디에든
///   있을 때. 갇혔는지와 끝이 이어졌는지는 땅에서 먼 칸의 점령으로도 바뀐다. 기다리는 군은 이와
///   상관없이 2.2a가 틱마다 다시 본다(`operations::deploy`).
fn offensive_touched(world: &World, army: &Army, captures: &[Capture]) -> bool {
    let line_area = match (&army.area, army.stages.first()) {
        (Some(area), Some(_)) if !army.waiting() => area,
        _ => return !captures.is_empty(),
    };
    let in_area = |p: ProvinceId| line_area.binary_search(&p).is_ok();
    captures.iter().any(|capture| {
        let c = capture.province;
        in_area(c) || world.province(c).edges.iter().any(|e| in_area(e.to))
    })
}

/// 줄 세우기(operations-plan.md §5.2): 프로빈스의 집합에 순서를 매긴다. 사단을 고르게 놓는
/// 데 쓰고, 맵 생성기가 국경을 군마다 나눌 때도 쓴다(§5.1).
///
/// - `members`: 번호의 오름차순이고 겹치지 않는다.
/// - `neighbours(p)`: `p`의 이웃. 집합 밖의 이웃은 이 함수가 걸러 낸다.
///
/// 집합 안의 이웃만 본다. 집합 안의 이웃이 하나 이하인 것 가운데 번호가 가장 작은 것에서
/// 시작해(없으면 번호가 가장 작은 것), 깊이 우선으로 번호가 작은 이웃부터 따라가며 센다.
/// 세지 못한 것이 남으면 남은 것으로 되풀이한다. 돌려주는 값은 `members`의 원소들이다.
pub fn line_up<I>(members: &[usize], neighbours: impl Fn(usize) -> I) -> Vec<usize>
where
    I: IntoIterator<Item = usize>,
{
    let n = members.len();
    // 집합 안의 이웃을 `members`의 칸 번호로. 번호가 작은 이웃이 먼저 오도록 정렬한다.
    let adjacent: Vec<Vec<usize>> = members
        .iter()
        .map(|&p| {
            let mut inside: Vec<usize> = neighbours(p)
                .into_iter()
                .filter_map(|q| members.binary_search(&q).ok())
                .collect();
            inside.sort_unstable();
            inside.dedup();
            inside
        })
        .collect();

    let mut seen = vec![false; n];
    let mut order = Vec::with_capacity(n);
    // 깊이 우선 탐색을 재귀 대신 스택으로 한다: (칸 번호, 다음에 볼 이웃의 순번).
    let mut stack: Vec<(usize, usize)> = Vec::new();
    while order.len() < n {
        let start = (0..n)
            .find(|&i| !seen[i] && adjacent[i].len() <= 1)
            .or_else(|| (0..n).find(|&i| !seen[i]))
            .expect("세지 못한 것이 남아 있다");
        seen[start] = true;
        order.push(members[start]);
        stack.push((start, 0));
        while let Some(top) = stack.last_mut() {
            let (at, next) = *top;
            let Some(&neighbour) = adjacent[at].get(next) else {
                stack.pop();
                continue;
            };
            top.1 += 1;
            if !seen[neighbour] {
                seen[neighbour] = true;
                order.push(members[neighbour]);
                stack.push((neighbour, 0));
            }
        }
    }
    order
}

/// 세계의 프로빈스 집합을 줄 세운다([`line_up`]).
pub(crate) fn line_up_provinces(world: &World, members: &[ProvinceId]) -> Vec<ProvinceId> {
    let indices: Vec<usize> = members.iter().map(|p| p.index()).collect();
    line_up(&indices, |p| {
        world
            .province(ProvinceId::from_index(p))
            .edges
            .iter()
            .map(|edge| edge.to.index())
    })
    .into_iter()
    .map(ProvinceId::from_index)
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 0-1-2-3 한 줄과, 떨어진 5-6.
    fn neighbours(p: usize) -> Vec<usize> {
        match p {
            0 => vec![1],
            1 => vec![0, 2],
            2 => vec![1, 3],
            3 => vec![2],
            5 => vec![6],
            6 => vec![5],
            _ => vec![],
        }
    }

    #[test]
    fn a_line_starts_at_an_end() {
        assert_eq!(line_up(&[1, 2, 3], neighbours), [1, 2, 3]);
        assert_eq!(line_up(&[0, 1, 2, 3, 5, 6], neighbours), [0, 1, 2, 3, 5, 6]);
    }

    #[test]
    fn a_gap_splits_the_line() {
        // 2가 빠지면 0-1과 3이 따로 센다.
        assert_eq!(line_up(&[0, 1, 3], neighbours), [0, 1, 3]);
    }

    #[test]
    fn a_ring_starts_at_the_smallest() {
        let ring = |p: usize| [(p + 3) % 4, (p + 1) % 4];
        assert_eq!(line_up(&[0, 1, 2, 3], ring), [0, 1, 2, 3]);
    }

    #[test]
    fn depth_first_takes_the_smaller_neighbour_first() {
        // 0에서 1과 2로 갈라진다. 1의 가지를 끝까지 간 뒤에 2로 간다.
        let tree = |p: usize| -> Vec<usize> {
            match p {
                0 => vec![1, 2],
                1 => vec![0, 3],
                2 => vec![0],
                3 => vec![1],
                _ => vec![],
            }
        };
        // 이웃이 하나 이하인 것 가운데 가장 작은 2에서 시작한다.
        assert_eq!(line_up(&[0, 1, 2, 3], tree), [2, 0, 1, 3]);
    }
}
