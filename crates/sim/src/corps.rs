//! 군단(rules.md §9): 사단의 소속, 판 중의 창설, 군단장.
//!
//! 서버가 아는 군단은 사단의 묶음과 군단장뿐이다. 군단에 걸어 둔 작전과 야전군은 보내는 쪽의 참모가
//! 안다(operations.md).

use alloc::string::String;
use alloc::{format, vec::Vec};

use crate::command::{Membership, Order, RejectReason as Reject};
use crate::id::{ArmyId, DivisionId, FactionId};
use crate::state::{Army, Division, State};
use crate::world::World;

/// 편성 명령([`Order::organizes`])을 검증하고, 적용한 뒤의 군단 목록을 돌려준다. `pending`은 같은
/// 진영이 이 틱에 먼저 접수한 명령이다. 사단의 소속은 [`apply`]가 바꾼다.
pub(crate) fn check<'a>(
    world: &World,
    state: &State,
    faction: FactionId,
    order: &'a Order,
    pending: impl Iterator<Item = &'a Order>,
) -> Result<Vec<Army>, Reject> {
    if let Order::Assign { divisions, .. } = order {
        // 진영의 사단이 지금까지 받은 가장 큰 번호보다 길면 같은 사단을 되풀이해 적은 것이다.
        let raised = state.factions[faction.index()].total_raised();
        let DivisionId(most) = Division::raised_id(world, faction, raised);
        if divisions.len() > usize::try_from(most).expect("u32는 usize에 들어간다") {
            return Err(Reject::Malformed);
        }
        if !divisions
            .iter()
            .any(|&id| owned(state, id, faction).is_some())
        {
            return Err(Reject::NotYourDivision);
        }
    }
    let mut armies = state.armies.clone();
    for earlier in pending.filter(|o| o.organizes()) {
        register(world, &mut armies, &state.armies, faction, earlier)?;
    }
    register(world, &mut armies, &state.armies, faction, order)?;
    Ok(armies)
}

/// 진영이 가진, 살아 있는 사단의 칸 번호.
fn owned(state: &State, id: DivisionId, faction: FactionId) -> Option<usize> {
    state.division_index(id).filter(|&i| {
        let d = &state.divisions[i];
        d.faction == faction && d.is_alive()
    })
}

/// 진영의 군단의 칸 번호. "없음"과 "남의 것"을 구분하지 않는다.
pub(crate) fn own(armies: &[Army], id: ArmyId, faction: FactionId) -> Result<usize, Reject> {
    id.index()
        .filter(|&i| {
            armies
                .get(i)
                .is_some_and(|a| !a.vacant && a.faction == faction)
        })
        .ok_or(Reject::NotYourArmy)
}

/// 명령 하나를 군단 목록에 적용한다. `now`는 지금 상태의 군단들이다: 같은 틱에 먼저 접수한 명령이
/// 만들 군단은 아직 번호를 알린 적이 없으므로 가리킬 수 없다.
fn register(
    world: &World,
    armies: &mut Vec<Army>,
    now: &[Army],
    faction: FactionId,
    order: &Order,
) -> Result<(), Reject> {
    match order {
        Order::Assign { to, .. } => match to {
            Membership::Independent => {}
            Membership::New => found(world, armies, faction).ok_or(Reject::CorpsFull)?,
            Membership::Corps(id) => {
                own(now, *id, faction)?;
            }
        },
        Order::SetCommander { army, commander } => {
            let index = own(now, *army, faction)?;
            if let Some(c) = commander {
                if c.index() >= world.commanders.len() {
                    return Err(Reject::UnknownCommander);
                }
                // 군단장 한 사람은 한 군단에만 앉는다.
                for other in armies.iter_mut().filter(|a| a.faction == faction) {
                    other.commander = other.commander.filter(|now| now != c);
                }
            }
            armies[index].commander = *commander;
        }
        // 나머지 명령은 여기로 오지 않는다(`Order::organizes`).
        _ => return Err(Reject::Malformed),
    }
    Ok(())
}

/// 진영의 군단 가운데 아직 쓰지 않은 첫 자리에 새 군단을 만든다. 자리가 없으면 `None`이다.
fn found(world: &World, armies: &mut Vec<Army>, faction: FactionId) -> Option<()> {
    // 시나리오가 준 군단도 진영의 군단 수에 든다.
    let given = world.armies.iter().filter(|a| a.faction == faction).count();
    let (nth, index) = (0..Army::MAX_CORPS.saturating_sub(given))
        .map(|nth| (nth, Army::slot(world, faction, nth)))
        .find(|&(_, index)| armies.get(index).is_none_or(|a| a.vacant))?;
    while armies.len() <= index {
        armies.push(Army::empty_slot(world, armies.len()));
    }
    armies[index].vacant = false;
    armies[index].name = format!("{} Corps", ordinal(given + nth + 1));
    Some(())
}

/// [`check`]를 통과한 명령을 상태에 적용한다. 사단이 하던 이동과 전투는 그대로다.
pub(crate) fn apply(state: &mut State, armies: Vec<Army>, faction: FactionId, order: &Order) {
    if let Order::Assign { divisions, to } = order {
        let corps = match to {
            Membership::Independent => None,
            Membership::Corps(id) => Some(*id),
            // 방금 만든 군단: 전에는 없거나 빈 자리였다.
            Membership::New => armies
                .iter()
                .enumerate()
                .find(|(i, a)| !a.vacant && state.armies.get(*i).is_none_or(|old| old.vacant))
                .map(|(_, a)| a.id),
        };
        for &id in divisions {
            if let Some(index) = owned(state, id, faction) {
                state.divisions[index].army = corps;
            }
        }
    }
    state.armies = armies;
}

/// 영어 서수: 1st, 2nd, 3rd, 4th, 11th, 21st. 사단과 군단의 이름에 쓴다.
pub fn ordinal(n: usize) -> String {
    let suffix = match (n % 10, n % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    format!("{n}{suffix}")
}

/// 군단장이 군단의 사단에 주는 두 수치. 군단의 사단이 `army_size`보다 많으면 비율만큼 줄인 값이다.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Bonus {
    /// 공격 전선에 선 사단의 공격력(‰).
    pub attack: i64,
    /// 방어 측으로 받는 피해의 감소(‰).
    pub defense: i64,
}

/// 군단마다 군단장의 보정. 틱마다 다시 세는 파생 값이라 엔진이 들고 다시 쓴다.
#[derive(Default)]
pub(crate) struct Leadership {
    bonus: Vec<Bonus>,
}

impl Leadership {
    /// 아무도 움직이기 전의 사단 수로 군단마다 센다. 후퇴하는 사단도 든다.
    pub(crate) fn recount(&mut self, world: &World, state: &State) {
        let mut strength = alloc::vec![0_i64; state.armies.len()];
        for d in state.divisions.iter().filter(|d| d.is_alive()) {
            if let Some(index) = d.army.and_then(ArmyId::index) {
                strength[index] += 1;
            }
        }
        let size = world.rules.operations.army_size;
        let bonuses = state.armies.iter().zip(strength).map(|(army, count)| {
            let Some(id) = army.commander else {
                return Bonus::default();
            };
            let commander = world.commander(id);
            let scale = |value: i64| {
                if count > size {
                    value * size / count
                } else {
                    value
                }
            };
            Bonus {
                attack: scale(commander.attack_bonus),
                defense: scale(commander.defense_bonus),
            }
        });
        self.bonus.clear();
        self.bonus.extend(bonuses);
    }

    /// 사단 하나가 받는 보정. 군단에 들지 않았거나 군단장이 없으면 모두 0이다.
    pub(crate) fn of(&self, division: &Division) -> Bonus {
        let index = division.army.and_then(ArmyId::index);
        let bonus = index.and_then(|index| self.bonus.get(index));
        bonus.copied().unwrap_or_default()
    }
}
