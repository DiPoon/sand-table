//! 야전군의 구간을 다시 나눌 때, 군단이 맡던 차례가 그대로 이어지는 줄을 고른다(operations.md §5.2).
//!
//! 구간은 전선의 칸을 줄 세우고 군단의 번호 순으로 끊어 나눈다. 줄은 끝 칸 가운데 번호가 가장 작은 것에서 시작하므로
//! ([`sim::line_up`]), 한 칸을 파고들어 번호가 더 작은 끝이 생기면 줄이 거기서 시작한다. 그러면 병력도 전선도 거의 그대로인데 모든
//! 군단의 구간이 통째로 옮겨 가, 사단들이 엇갈려 걷고 그사이 전선이 빈다(이슈 #77).
//!
//! 그래서 지난 구간과 견줘, 군단의 차례가 뒤집힌 줄이면 시작과 방향이 다른 줄로 바꾼다. 뒤집히지 않았으면 줄을 건드리지 않는다.
//! 지난 구간은 계획에 함께 적어 두므로([`crate::Plans`]), 다시 접속한 참모도 같은 줄을 고른다.

use alloc::vec;
use alloc::vec::Vec;

use sim::{ArmyId, ProvinceId};

use crate::map::Map;

/// 맡던 칸이 전선에서 빠졌으면 이만큼 안에서 가장 가까운 칸으로 옮겨 견준다.
const NEAR: usize = 5;

/// 줄 `line`을, 지난 구간 `before`(지난 줄의 차례대로, 칸과 그 군단)의 군단이 번호 순으로 늘어서게 고친 것. 이미 그러면 그대로다. 칸이
/// 지난번과 같으면 지난 줄을 그대로 쓴다.
pub(crate) fn in_order(
    map: &Map,
    line: Vec<ProvinceId>,
    before: &[(ProvinceId, ArmyId)],
    pins: &[(ProvinceId, ArmyId)],
) -> Vec<ProvinceId> {
    let mut same: Vec<_> = before.iter().map(|s| s.0).collect();
    same.dedup();
    let sorted = |cells: &[ProvinceId]| {
        let mut cells = cells.to_vec();
        cells.sort_unstable();
        cells
    };
    if sorted(&same) == sorted(&line) {
        return same;
    }
    // 손으로 맡긴 칸은 줄의 차례와 상관없이 그 군단의 것이다.
    let held: Vec<_> = before
        .iter()
        .copied()
        .filter(|s| !pins.contains(s))
        .collect();
    let held = &held[..];
    let mut corps: Vec<_> = held.iter().map(|h| h.1).collect();
    corps.sort_unstable();
    corps.dedup();
    if corps.len() < 2 {
        return line;
    }
    let marks = Marks::new(map, &line, held, &corps);
    let now = marks.crossed(&line);
    if now == 0 {
        return line;
    }
    let mut pieces = pieces(map, &line);
    for piece in &mut pieces {
        *piece = marks.best_way(map, core::mem::take(piece));
    }
    // 이어지지 않은 토막끼리도 맡은 군단의 차례로 늘어선다. 아무도 맡지 않은 토막은 앞의 토막을 따라간다.
    let mut last = (0, 1);
    let mut keyed: Vec<_> = pieces
        .into_iter()
        .map(|piece| {
            last = marks.mean(&piece).unwrap_or(last);
            (last, piece)
        })
        .collect();
    keyed.sort_by(|((a, n), _), ((b, m), _)| (a * m).cmp(&(b * n)));
    let better: Vec<_> = keyed.into_iter().flat_map(|(_, piece)| piece).collect();
    if marks.crossed(&better) < now {
        better
    } else {
        line
    }
}

/// 칸마다, 거기를 맡던 군단들. 군단은 번호 순으로 0부터 센 것이다.
struct Marks {
    at: Vec<Vec<usize>>,
    corps: usize,
}

impl Marks {
    fn new(
        map: &Map,
        line: &[ProvinceId],
        held: &[(ProvinceId, ArmyId)],
        corps: &[ArmyId],
    ) -> Self {
        let mut inside = vec![false; map.provinces.len()];
        line.iter().for_each(|p| inside[p.index()] = true);
        let mut at = vec![Vec::new(); map.provinces.len()];
        for &(post, id) in held {
            if let Some(p) = nearest(map, &inside, post) {
                let rank = corps.binary_search(&id).expect("이 목록에서 모았다");
                at[p.index()].push(rank);
            }
        }
        Self {
            at,
            corps: corps.len(),
        }
    }

    /// 줄에서 번호가 큰 군단이 맡던 칸이 작은 군단이 맡던 칸보다 앞에 있는 쌍의 수.
    fn crossed<'a>(&self, line: impl IntoIterator<Item = &'a ProvinceId>) -> usize {
        let mut before = vec![0; self.corps];
        let mut crossed = 0;
        for p in line {
            let here = &self.at[p.index()];
            for &rank in here {
                crossed += before[rank + 1..].iter().sum::<usize>();
            }
            here.iter().for_each(|&rank| before[rank] += 1);
        }
        crossed
    }

    /// 이어진 토막 하나를 늘어놓는 여러 길 가운데 가장 덜 엇갈리는 것. 엇갈림이 같으면 이웃한 칸끼리 덜 끊긴 것이고, 그것도 같으면
    /// 지금의 것이다.
    ///
    /// 끊긴 줄은 한 군단에 떨어진 두 칸을 주고, 그 구간이 다음 나누기의 기준이 되어 스스로 돌아오지 않는다.
    fn best_way(&self, map: &Map, piece: Vec<ProvinceId>) -> Vec<ProvinceId> {
        let mut least = (self.crossed(&piece), broken(map, &piece));
        let mut best = piece.clone();
        for &start in &piece {
            let mut way = follow(map, &piece, start);
            let gaps = broken(map, &way);
            for _ in 0..2 {
                let score = (self.crossed(&way), gaps);
                if score < least {
                    least = score;
                    best.clone_from(&way);
                }
                way.reverse();
            }
        }
        best
    }

    /// 토막을 맡은 군단들의 평균 차례: (합, 수). 맡은 군단이 없으면 `None`이다.
    fn mean(&self, piece: &[ProvinceId]) -> Option<(usize, usize)> {
        let ranks = piece.iter().flat_map(|p| &self.at[p.index()]);
        let (sum, n) = ranks.fold((0, 0), |(sum, n), rank| (sum + rank, n + 1));
        (n > 0).then_some((sum, n))
    }
}

/// 줄에서 잇달아 있으면서 서로 이웃하지 않은 칸의 쌍의 수.
fn broken(map: &Map, line: &[ProvinceId]) -> usize {
    let joined = |a: ProvinceId, b| map.roads(a).iter().any(|road| road.to == b);
    line.windows(2).filter(|w| !joined(w[0], w[1])).count()
}

/// 줄에서 `from`에 가장 가까운 칸. 거리가 같으면 번호가 작은 것이다. [`NEAR`] 안에 없으면 `None`이다.
fn nearest(map: &Map, inside: &[bool], from: ProvinceId) -> Option<ProvinceId> {
    let mut seen = vec![from];
    let mut ring = vec![from];
    for _ in 0..=NEAR {
        if let Some(&p) = ring.iter().filter(|p| inside[p.index()]).min() {
            return Some(p);
        }
        let mut next = Vec::new();
        for &here in &ring {
            for road in map.roads(here).iter().filter(|road| road.passable()) {
                if !seen.contains(&road.to) {
                    seen.push(road.to);
                    next.push(road.to);
                }
            }
        }
        ring = next;
    }
    None
}

/// 줄을 이어진 토막으로 가른다. 토막 안의 차례는 줄의 차례 그대로다.
fn pieces(map: &Map, line: &[ProvinceId]) -> Vec<Vec<ProvinceId>> {
    let mut rest = line.to_vec();
    let mut pieces = Vec::new();
    while let Some(&first) = rest.first() {
        let joined = follow(map, &rest, first);
        let (piece, others) = rest.iter().partition(|p| joined.contains(p));
        pieces.push(piece);
        rest = others;
    }
    pieces
}

/// `start`에서 시작해 `cells` 안의 이웃을 깊이 우선으로, 번호가 작은 쪽부터 따라간 차례. [`sim::line_up`]이 한 토막을 세는 법과 같다.
fn follow(map: &Map, cells: &[ProvinceId], start: ProvinceId) -> Vec<ProvinceId> {
    let mut left = vec![false; map.provinces.len()];
    cells.iter().for_each(|p| left[p.index()] = true);
    let mut way = Vec::new();
    let mut stack = vec![start];
    while let Some(here) = stack.pop() {
        if !core::mem::replace(&mut left[here.index()], false) {
            continue;
        }
        way.push(here);
        let roads = map.roads(here).iter().map(|road| road.to);
        let mut beside: Vec<_> = roads.filter(|p| left[p.index()]).collect();
        // 뒤에 넣은 것을 먼저 꺼낸다.
        beside.sort_unstable_by(|a, b| b.cmp(a));
        stack.extend(beside);
    }
    way
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::army::Army;
    use sim::testkit::grid;

    fn cells(ids: &[u32]) -> Vec<ProvinceId> {
        ids.iter().map(|&p| ProvinceId(p)).collect()
    }

    /// 군단마다 맡은 칸을 줄의 차례로.
    fn sectors(shares: &[(u32, &[u32])]) -> Vec<(ProvinceId, ArmyId)> {
        let of = |&(corps, ids): &(u32, &[u32])| -> Vec<_> {
            ids.iter()
                .map(|&p| (ProvinceId(p), ArmyId(corps)))
                .collect()
        };
        shares.iter().flat_map(of).collect()
    }

    /// 군단의 차례를 지키는 줄이 여럿이면 덜 끊긴 것을 고른다. 12에서 시작하는 줄도 차례는 지키지만 10 다음에 13으로 건너뛰므로,
    /// 다음에 몫이 달라지면 한 군단이 떨어진 두 칸을 받는다.
    #[test]
    fn of_the_lines_that_keep_the_order_the_least_broken_is_taken() {
        let map = Map::of(&grid(10, 2, 2, 0));
        let before = sectors(&[(1, &[10, 11, 12]), (2, &[13, 14, 15]), (3, &[16, 17, 18])]);
        // 가운데에 번호가 가장 작은 끝(4)이 생겼다.
        let line = cells(&[4, 14, 13, 12, 11, 10, 15, 16, 17, 18]);
        let want = cells(&[10, 11, 12, 13, 14, 4, 15, 16, 17, 18]);
        assert_eq!(in_order(&map, line, &before, &[]), want);
    }

    /// 맡던 칸을 모두 잃은 군단도 어디에 있었는지로 견준다. 잊으면 나머지 군단끼리는 차례대로라, 가운데에서 시작하는 줄을 그대로
    /// 써서 군단들이 자리를 옮긴다.
    #[test]
    fn a_corps_that_lost_its_only_province_keeps_its_place() {
        let map = Map::of(&grid(10, 3, 2, 0));
        let mut army = Army::field_army(0);
        let before = [
            (1, &[20, 21, 22, 23][..]),
            (2, &[24]),
            (3, &[25, 26, 27, 28]),
        ];
        army.divide_into(sectors(&before));
        // 24를 잃고 그 둘레(13, 14, 15)와 끝 하나(4)가 새 전선이 됐다.
        army.keep_cells(|p| p != ProvinceId(24));
        let line = cells(&[4, 14, 13, 23, 22, 21, 20, 15, 25, 26, 27, 28]);
        let want = cells(&[20, 21, 22, 23, 13, 14, 4, 15, 25, 26, 27, 28]);
        assert_eq!(in_order(&map, line, &army.line, &army.pins), want);
    }
}
