//! 철도망을 분배 문제의 모양으로 줄인다(economy.md §5).
//!
//! 철도는 칸과 칸 사이에 하나씩 놓여 있지만, 분배 계산에 뜻이 있는 곳은 허브와 갈림길뿐이다.
//! 그 사이에 외길로 이어진 철도들은 구간([`Line`]) 하나로 묶는다. 구간의 수송 능력은 그
//! 가운데 가장 좁은 철도의 것이다. 허브로 이어지지 않는 막다른 철도는 뺀다.

use alloc::vec;
use alloc::vec::Vec;

use crate::allocation::Line;
use crate::id::ProvinceId;
use crate::state::Rail;
use crate::world::EconomyRules;

/// 한 진영이 쓸 수 있는 철도망.
pub(super) struct Network {
    /// 허브가 없는 갈림길의 수.
    pub junctions: usize,
    /// 구간. 양 끝의 번호는 허브의 칸 번호이거나, 허브 수 + 갈림길의 번호다.
    pub lines: Vec<Line>,
    /// 구간마다 지나는 철도의 칸 번호와, 구간의 `a`에서 `b`로 갈 때 철도의 `a`에서 `b`로
    /// 지나면 +1, 거꾸로면 −1.
    members: Vec<Vec<(usize, i64)>>,
}

/// 철도 하나를 한쪽 끝에서 본 것.
#[derive(Clone, Copy)]
struct End {
    at: ProvinceId,
    rail: usize,
}

impl Network {
    /// `open`인 칸끼리 잇는 철도로 망을 만든다. `hubs`는 칸 번호 순이다.
    pub(super) fn of(
        rules: &EconomyRules,
        rails: &[Rail],
        hubs: &[ProvinceId],
        open: impl Fn(ProvinceId) -> bool,
    ) -> Self {
        let mut usable: Vec<bool> = rails
            .iter()
            .map(|r| r.level > 0 && open(r.a) && open(r.b))
            .collect();
        // 칸마다 닿은 철도를 찾을 수 있게, 철도의 두 끝을 칸 순으로 늘어놓는다.
        let mut ends: Vec<End> = Vec::with_capacity(2 * rails.len());
        for (rail, r) in rails.iter().enumerate() {
            if usable[rail] {
                ends.extend([End { at: r.a, rail }, End { at: r.b, rail }]);
            }
        }
        ends.sort_unstable_by_key(|end| (end.at, end.rail));
        let around = |at: ProvinceId| {
            let start = ends.partition_point(|end| end.at < at);
            ends[start..].iter().take_while(move |end| end.at == at)
        };
        let is_hub = |p: ProvinceId| hubs.binary_search(&p).is_ok();
        let other = |rail: usize, p: ProvinceId| {
            let r = &rails[rail];
            if r.a == p { r.b } else { r.a }
        };
        let degree =
            |usable: &[bool], p: ProvinceId| around(p).filter(|end| usable[end.rail]).count();

        // 막다른 철도를 끝에서부터 걷어 낸다.
        let mut tips: Vec<ProvinceId> = ends.iter().map(|end| end.at).collect();
        while let Some(p) = tips.pop() {
            if is_hub(p) || degree(&usable, p) != 1 {
                continue;
            }
            if let Some(end) = around(p).find(|end| usable[end.rail]) {
                usable[end.rail] = false;
                tips.push(other(end.rail, p));
            }
        }

        // 허브와 갈림길에 번호를 붙인다.
        let mut junctions: Vec<ProvinceId> = ends
            .iter()
            .map(|end| end.at)
            .filter(|&p| !is_hub(p) && degree(&usable, p) > 2)
            .collect();
        junctions.dedup();
        let node = |p: ProvinceId| {
            hubs.binary_search(&p)
                .ok()
                .or_else(|| Some(hubs.len() + junctions.binary_search(&p).ok()?))
        };

        // 마디마다 나가는 철도를 따라 다음 마디까지 간다.
        let mut lines = Vec::new();
        let mut members = Vec::new();
        let mut walked = vec![false; rails.len()];
        for &start in hubs.iter().chain(&junctions) {
            for first in around(start) {
                if !usable[first.rail] || walked[first.rail] {
                    continue;
                }
                let (mut here, mut rail) = (start, first.rail);
                let mut path = Vec::new();
                let mut capacity = i64::MAX;
                let end = loop {
                    walked[rail] = true;
                    path.push((rail, if rails[rail].a == here { 1 } else { -1 }));
                    let level = rails[rail].level;
                    capacity = capacity.min(EconomyRules::at_level(&rules.rail_capacity, level));
                    here = other(rail, here);
                    if let Some(end) = node(here) {
                        break end;
                    }
                    // 마디가 아니면 막다르지도 갈라지지도 않으므로 나갈 철도가 하나 있다.
                    let onward = around(here).find(|e| usable[e.rail] && !walked[e.rail]);
                    rail = onward.expect("외길의 다음 철도").rail;
                };
                let a = node(start).expect("마디에서 시작했다");
                // 제자리로 돌아오는 고리는 아무것도 나르지 못한다.
                if a != end {
                    lines.push(Line {
                        a,
                        b: end,
                        capacity,
                        length: i64::try_from(path.len()).expect("칸 수보다 적다"),
                    });
                    members.push(path);
                }
            }
        }
        Self {
            junctions: junctions.len(),
            lines,
            members,
        }
    }

    /// 구간마다 나른 양을 철도마다의 흐름으로 적는다.
    pub(super) fn record(&self, flows: &[i64], rails: &mut [Rail]) {
        for (path, &flow) in self.members.iter().zip(flows) {
            for &(rail, sign) in path {
                rails[rail].flow = sign * flow;
            }
        }
    }
}
