//! 군단별 담당 구간과 초기 배치에 쓰는 결정론적 순서.
use crate::{ProvinceId, World};
use alloc::{vec, vec::Vec};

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
