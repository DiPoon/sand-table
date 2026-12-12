//! 전선의 실제 이동과 예상 전진을 같은 규칙으로 계산한다.
//! 추적 전선은 각 칸이 접경이 된 뒤부터 그 주변의 영토 변화를 따라간다.

use alloc::vec;
use alloc::vec::Vec;

use crate::area::{Control, expand};
use crate::id::{FactionId, ProvinceId};
use crate::state::{Front, FrontKind, State, Task};
use crate::world::World;

/// 이동 단계에서 통제자가 바뀐 프로빈스 하나.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Capture {
    /// 통제자가 바뀐 프로빈스.
    pub province: ProvinceId,
    /// 그 전의 통제자.
    pub previous: Option<FactionId>,
}

/// 한 틱 전후의 통제권. 모든 군단은 같은 판 두 개를 읽는다.
#[derive(Default)]
pub(crate) struct FrontScratch {
    before: Vec<Option<FactionId>>,
    after: Vec<Option<FactionId>>,
}

/// 실제 점령 결과를 군단마다 독립적으로 반영한다. 통제권 변경은 멀리 떨어진
/// 집결 경로나 수복 경로도 바꿀 수 있으므로, 작전이 있는 군단은 배치를 다시 본다.
pub(crate) fn follow(
    world: &World,
    state: &mut State,
    captures: &[Capture],
    scratch: &mut FrontScratch,
) {
    if captures.is_empty() || state.armies.is_empty() {
        return;
    }
    scratch.after.clear();
    scratch
        .after
        .extend(state.provinces.iter().map(|p| p.controller));
    scratch.before.clone_from(&scratch.after);
    for capture in captures.iter().rev() {
        scratch.before[capture.province.index()] = capture.previous;
    }
    for army in &mut state.armies {
        if army.front.is_some() || !army.queue.is_empty() {
            army.redeploy = true;
        }
        let Some(front) = &mut army.front else {
            continue;
        };
        if front.kind == FrontKind::Fixed {
            continue;
        }
        // 다른 군단의 점령도 현재 담당 구간에 닿거나 현재 목표에 속하면 반영한다.
        // 멀리 떨어진 직접 이동 한 번으로 새로운 전선이 생겨서는 안 된다.
        let mut relevant = Vec::new();
        let targets = match army.queue.first() {
            Some(Task::Occupy(cells)) => cells.as_slice(),
            _ => &[],
        };
        let gained = |p: ProvinceId| {
            scratch.before[p.index()] != Some(army.faction)
                && scratch.after[p.index()] == Some(army.faction)
        };
        let mut seen = vec![false; scratch.after.len()];
        for c in captures {
            let p = c.province;
            if gained(p)
                && (targets.binary_search(&p).is_ok()
                    || world
                        .province(p)
                        .edges
                        .iter()
                        .any(|e| front.current.binary_search(&e.to).is_ok()))
            {
                relevant.push(p);
                seen[p.index()] = true;
            }
        }
        expand(world, &mut relevant, &mut seen, gained);
        advance(
            world,
            &scratch.before,
            &scratch.after,
            army.faction,
            front,
            &relevant,
        );
    }
}

/// 새로 확보한 땅에서 양쪽 측면을 포함한 접경을 찾는다. 새 접경에 이어지는 구간만
/// 이전 위치에서 빼므로, 후방 구간과 마지막 적이 사라진 곳은 그대로 남는다.
/// 빼앗긴 자리는 그 주변의 아군 칸으로 물러나며 다른 군단과 겹쳐도 된다.
pub(crate) fn advance(
    world: &World,
    before: &Control,
    after: &Control,
    faction: FactionId,
    front: &mut Front,
    targets: &[ProvinceId],
) {
    if front.kind == FrontKind::Fixed {
        return;
    }
    let contact = |control: &Control, p: ProvinceId| {
        world
            .province(p)
            .edges
            .iter()
            .any(|e| world.passable(e.to) && control[e.to.index()] != Some(faction))
    };
    let mut gains = vec![false; after.len()];
    let mut advancing = vec![false; after.len()];
    let mut edge = Vec::new();
    for &p in targets {
        if before[p.index()] != Some(faction) && after[p.index()] == Some(faction) {
            gains[p.index()] = true;
            if contact(after, p) {
                edge.push(p);
                advancing[p.index()] = true;
            }
        }
    }
    let contacts = edge.len();
    expand(world, &mut edge, &mut advancing, |p| gains[p.index()]);
    edge.truncate(contacts);
    for &p in &front.current {
        let neighbours = &world.province(p).edges;
        if after[p.index()] != Some(faction) {
            let start = edge.len();
            edge.extend(
                neighbours
                    .iter()
                    .map(|e| e.to)
                    .filter(|n| after[n.index()] == Some(faction) && world.passable(*n)),
            );
            // 물러날 아군 이웃이 없는 구간도 마지막 위치를 기억한다. 이 칸은
            // 아군이 돌아오기 전까지 배치나 공격의 출발점이 될 수 없다.
            if edge.len() == start {
                edge.push(p);
            }
        } else if !contact(before, p)
            || contact(after, p)
            || !neighbours.iter().any(|e| advancing[e.to.index()])
        {
            edge.push(p);
        }
    }
    edge.sort_unstable();
    edge.dedup();
    front.current = edge;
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
