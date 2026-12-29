//! 군단장 앉히기: 군단이 맡은 일에 맞는 유형의 군단장을 고른다(docs/opponents.md §2).
//!
//! 사람이 군단 카드의 목록에서 고르는 것과 같은 명령을 낸다. 앉힌 사람의 성향대로 싸우게 하는 것은 참모가 한다.

use alloc::vec;
use alloc::vec::Vec;

use sim::{ArmyId, CommanderId, CorpsRef, Order, Stance};

use crate::ground::Ground;

/// 군단이 맡은 일. 앞의 것부터 군단장을 고른다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Duty {
    /// 남의 나라를 치러 나갔거나 상륙한다.
    Strike,
    /// 치면서 지킨다: 빼앗긴 제 땅을 되찾거나, 그 땅에 하나뿐이라 국경까지 맡았다. 하나뿐인 군단의 계획은 절반이 국경에 남는 것에 기댄다
    /// (`offensive.rs`의 `with_border`).
    Both,
    /// 국경을 지킨다.
    Guard,
}

impl Duty {
    /// 앉히고 싶은 성향부터 차례로. 그 유형이 모두 앉아 있으면 다음 것을 앉힌다.
    fn wants(self) -> [Stance; 3] {
        let (cautious, balanced, aggressive) =
            (Stance::Cautious, Stance::Balanced, Stance::Aggressive);
        match self {
            Self::Strike => [aggressive, balanced, cautious],
            Self::Both => [balanced, cautious, aggressive],
            Self::Guard => [cautious, balanced, aggressive],
        }
    }
}

/// 군단 하나와 거기 앉은 사람.
struct Seat {
    corps: CorpsRef,
    duty: Duty,
    now: Option<CommanderId>,
    next: Option<CommanderId>,
}

/// 사단이 있는 군단마다 맡은 일에 맞는 사람을 앉힌다. 이미 맞는 사람이 앉아 있으면 그대로 둔다. 비어 있는 군단에 앉은 사람은 데려온다.
pub(crate) fn seat(ground: &Ground, duty: impl Fn(ArmyId) -> Duty) -> Vec<Order> {
    let manned = |id: ArmyId| {
        let mut troops = ground.troops();
        troops.any(|d| d.own.as_ref().and_then(|own| own.army) == Some(id))
    };
    let armies = ground.view.armies.iter().filter(|a| manned(a.id));
    let mut seats: Vec<_> = armies
        .map(|a| Seat {
            corps: a.id.since(a.founded),
            duty: duty(a.id),
            now: a.commander,
            next: None,
        })
        .collect();
    assign(&ground.map.rules.commanders, &mut seats);
    let changed = seats.iter().filter(|seat| seat.next != seat.now);
    changed
        .filter_map(|seat| {
            // 사람이 모자라면 앉아 있던 사람을 물리지 않는다. 다른 군단이 데려가면 서버가 비운다.
            let commander = Some(seat.next?);
            Some(Order::SetCommander {
                army: seat.corps,
                commander,
            })
        })
        .collect()
}

/// 군단마다 다음에 앉을 사람을 정한다. `people`은 사람마다의 성향이고 번호 순이다.
fn assign(people: &[Stance], seats: &mut [Seat]) {
    let mut taken = vec![false; people.len()];
    let held: Vec<_> = seats.iter().filter_map(|seat| seat.now).collect();
    for duty in [Duty::Strike, Duty::Both, Duty::Guard] {
        for stance in duty.wants() {
            let fits = |id: CommanderId| people.get(id.index()) == Some(&stance);
            let open = |seat: &&mut Seat| seat.duty == duty && seat.next.is_none();
            // 앉아 있는 사람이 맞으면 먼저 지킨다. 그러지 않으면 같은 일을 하는 군단끼리 사람을 주고받는다.
            for seat in seats.iter_mut().filter(open) {
                if let Some(now) = seat.now.filter(|&id| fits(id) && !taken[id.index()]) {
                    taken[now.index()] = true;
                    seat.next = Some(now);
                }
            }
            for seat in seats.iter_mut().filter(open) {
                let ids = (0..people.len()).map(CommanderId::from_index);
                let free = ids.filter(|&id| fits(id) && !taken[id.index()]);
                // 쉬는 사람이 먼저다. 없으면 덜 급한 군단에서 데려온다.
                let Some(next) = free.min_by_key(|id| (held.contains(id), *id)) else {
                    break;
                };
                taken[next.index()] = true;
                seat.next = Some(next);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PEOPLE: [Stance; 6] = [
        Stance::Aggressive,
        Stance::Aggressive,
        Stance::Balanced,
        Stance::Balanced,
        Stance::Cautious,
        Stance::Cautious,
    ];

    /// 군단마다 (맡은 일, 앉은 사람)을 주면 다음에 앉을 사람들.
    fn next(corps: &[(Duty, u16)]) -> Vec<u16> {
        let seats = corps.iter().enumerate();
        let mut seats: Vec<_> = seats
            .map(|(index, &(duty, now))| Seat {
                corps: ArmyId::from_index(index).since(0),
                duty,
                now: CommanderId::new(now),
                next: None,
            })
            .collect();
        assign(&PEOPLE, &mut seats);
        let next = seats.iter();
        next.map(|s| s.next.map_or(0, CommanderId::get)).collect()
    }

    #[test]
    fn each_duty_gets_its_type_and_then_the_nearest() {
        use Duty::{Both, Guard, Strike};
        assert_eq!(next(&[(Guard, 0), (Strike, 0), (Both, 0)]), [5, 1, 3]);
        // 신중한 사람이 다 앉으면 균형, 그다음은 공격적인 사람이다.
        assert_eq!(next(&[(Guard, 0); 6]), [5, 6, 3, 4, 1, 2]);
        assert_eq!(next(&[(Strike, 0); 5]), [1, 2, 3, 4, 5]);
        // 사람이 모자라면 비워 둔다.
        assert_eq!(next(&[(Guard, 0); 7])[6], 0);
    }

    #[test]
    fn nobody_moves_without_a_reason() {
        use Duty::{Guard, Strike};
        let settled = [(Guard, 6), (Guard, 3), (Strike, 2), (Guard, 5)];
        assert_eq!(next(&settled), [6, 3, 2, 5]);
        // 치러 나서면 쉬는 사람부터 앉히고, 없으면 국경의 군단에서 데려온다.
        assert_eq!(next(&[(Strike, 5), (Guard, 2)]), [1, 6]);
        assert_eq!(next(&[(Strike, 0), (Guard, 1), (Guard, 2)]), [1, 5, 6]);
    }
}
