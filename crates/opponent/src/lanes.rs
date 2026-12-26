//! 보급을 많이 잃는 바다를 막는다. 사람이 "바닷길 막기"로 하는 것과 같다.
//!
//! 참모는 막힌 바다를 하루 쉬었다 다시 보내 볼 뿐이라, 적 군함이 며칠을 머물면 같은 길에서 되풀이해 잃는다. 그래서 며칠 동안 한
//! 뱃길에서 실은 것의 큰 몫을 잃으면 잃은 바다를 막아 돌아가게 한다. **돌아갈 길이 없으면 막지 않는다.** 며칠 뒤에는 풀어 본다.

use alloc::collections::BTreeSet;
use alloc::vec;
use alloc::vec::Vec;

use sim::ProvinceId;
use staff::{Map, Order, Staff};
use view::View;

use crate::ground::Ground;
use crate::{organize, tuning};

/// 항구 하나에서 다른 항구로 가는 뱃길에서, 처음 잃은 뒤로 싣고 잃은 것.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Lane {
    from: ProvinceId,
    to: ProvinceId,
    /// 처음 잃은 틱.
    since: u64,
    moved: i64,
    lost: i64,
    /// 잃은 바다.
    waters: BTreeSet<ProvinceId>,
}

/// 상대가 뱃길에 관해 기억하는 것.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Lanes {
    lanes: Vec<Lane>,
    /// 막은 틱. 막은 바다가 없으면 `None`이다.
    closed: Option<u64>,
}

impl Lanes {
    /// 지난 틱에 뱃길마다 싣고 잃은 것을 적는다.
    pub fn watch(&mut self, map: &Map, view: &View) {
        let old = |lane: &Lane| view.tick >= lane.since + tuning::LANE_WINDOW;
        self.lanes.retain(|lane| !old(lane));
        for send in view.sends.iter().filter(|s| s.moved > 0) {
            let sea = |p: &ProvinceId| map.provinces[p.index()].sea;
            let first = send.path.iter().position(sea);
            let last = send.path.iter().rposition(sea);
            let (Some(first), Some(last)) = (first, last) else {
                continue;
            };
            let from = first.checked_sub(1).map(|i| send.path[i]);
            let (Some(from), Some(&to)) = (from, send.path.get(last + 1)) else {
                continue;
            };
            let known = |lane: &Lane| (lane.from, lane.to) == (from, to);
            let at = match self.lanes.iter().position(known) {
                Some(at) => at,
                None if send.lost == 0 => continue,
                None => {
                    self.lanes.push(Lane {
                        from,
                        to,
                        since: view.tick,
                        moved: 0,
                        lost: 0,
                        waters: BTreeSet::new(),
                    });
                    self.lanes.len() - 1
                }
            };
            let lane = &mut self.lanes[at];
            lane.moved += send.moved;
            lane.lost += send.lost;
            if send.lost > 0 {
                let sunk = view.faction.sunk.iter().map(|loss| loss.at);
                lane.waters.extend(sunk.filter(|at| send.path.contains(at)));
            }
        }
    }

    /// 많이 잃은 뱃길의 바다를 막거나, 막아 둔 지 오래면 푼다.
    pub fn judge(&mut self, ground: &Ground, staff: &mut Staff) {
        let tick = ground.view.tick;
        let closed = staff.forbidden_waters().to_vec();
        if let Some(since) = self.closed {
            // 막은 뒤에 얻은 항구가 막은 바다 너머에 있을 수 있다. 제 땅을 끊어 두느니 푼다. 다시 막을 때는 그 항구도 세고, 우리의
            // 어느 항구에서 떠나는 길도 끊지 않으므로([`leaves_a_way`]) 바로 도로 막지 않는다.
            let severed = !staff.severed_ports().is_empty();
            if severed || tick >= since + tuning::LANE_CLOSED {
                organize::press(staff, forbid(closed, false));
                *self = Self::default();
                return;
            }
        }
        let bad = |lane: &&Lane| {
            lane.lost >= tuning::LANE_LOST && lane.lost * 1000 >= lane.moved * tuning::LANE_SHARE
        };
        let bad: Vec<_> = self.lanes.iter().filter(bad).cloned().collect();
        for lane in bad {
            // 적 군함은 둘레를 오간다. 될 수 있으면 한 칸 더 넓게 피한다.
            let beside = lane.waters.iter().flat_map(|&at| ground.lanes(at));
            let mut wide: BTreeSet<_> = beside.filter(|&at| ground.sea(at)).collect();
            wide.extend(&lane.waters);
            let now = staff.forbidden_waters().to_vec();
            for waters in [wide, lane.waters.clone()] {
                if leaves_a_way(ground, &now, &waters) {
                    organize::press(staff, forbid(waters.into_iter().collect(), true));
                    self.closed.get_or_insert(tick);
                    break;
                }
            }
            self.lanes
                .retain(|l| (l.from, l.to) != (lane.from, lane.to));
        }
    }
}

fn forbid(waters: Vec<ProvinceId>, on: bool) -> Order {
    Order::ForbidWaters { waters, on }
}

/// 이 바다들을 더 막아도, 우리 항구마다 거기서 배로 가던 우리 항구에 모두 갈 수 있는가. 지금 보내고 있는 항구만 보면 안 된다: 그 재고가
/// 떨어져 다른 항구에서 보낼 때가 되면 길이 없다.
///
/// 항구마다 바다를 두 번 훑으므로 비싸다: 유럽에서 항구가 여덟이면 한 번에 4~9ms이고, 상대 하나의 가장 긴 틱은 대개 이것이다. 바다를
/// 막을지 정하는 틱에만 부른다.
fn leaves_a_way(ground: &Ground, closed: &[ProvinceId], more: &BTreeSet<ProvinceId>) -> bool {
    let provinces = (0..ground.view.provinces.len()).map(ProvinceId::from_index);
    let mut ports = provinces.filter(|&at| is_harbour(ground, at));
    ports.all(|from| {
        let now = harbours(ground, from, |p| closed.contains(&p));
        now == harbours(ground, from, |p| closed.contains(&p) || more.contains(&p))
    })
}

fn is_harbour(ground: &Ground, at: ProvinceId) -> bool {
    let hub = ground.view.provinces[at.index()].hub > 0;
    hub && ground.ours(at) && ground.lanes(at).next().is_some()
}

/// 막은 바다를 지나지 않고 `from`에서 배로 갈 수 있는 우리 항구.
fn harbours(
    ground: &Ground,
    from: ProvinceId,
    closed: impl Fn(ProvinceId) -> bool,
) -> BTreeSet<ProvinceId> {
    let mut seen = BTreeSet::from([from]);
    let mut found = BTreeSet::new();
    let mut here = vec![from];
    // 길에는 양 끝도 든다. 그보다 긴 길은 서버가 받지 않는다.
    for _ in 1..ground.map.economy.max_route {
        let next = here.iter().flat_map(|&at| ground.lanes(at));
        let next: Vec<_> = next.filter(|&at| !closed(at) && seen.insert(at)).collect();
        let (seas, shores): (Vec<_>, Vec<_>) = next.into_iter().partition(|&at| ground.sea(at));
        found.extend(shores.into_iter().filter(|&at| is_harbour(ground, at)));
        here = seas;
    }
    found
}
