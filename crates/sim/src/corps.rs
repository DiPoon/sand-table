//! 군단(rules.md §9): 사단의 소속, 판 중의 창설, 군단장.
//!
//! 서버가 아는 군단은 사단의 묶음과 군단장뿐이다. 군단에 걸어 둔 작전과 야전군은 보내는 쪽의 참모가
//! 안다(operations.md).

use alloc::string::String;
use alloc::{format, vec::Vec};

use crate::command::{Membership, Order, RejectReason as Reject};
use crate::id::{ArmyId, DivisionId, FactionId};
use crate::state::{Army, Division, State};
use crate::works::Job;
use crate::world::World;

/// 한 진영이 한 틱에 소속을 바꾸는 명령들에 적는 사단의 합. 거부된 명령의 것도 센다. 사단마다 찾아봐야 하므로, 모든
/// 사단을 적은 명령을 한도까지 되풀이해 틱을 늘리지 못하게 한다.
pub const MAX_NAMED_A_TICK: usize = 10_000;

/// 편성 명령([`Order::organizes`])을 검증한다. 아무것도 바꾸지 않는다. `armies`는 같은 진영이 이 틱에 먼저
/// 접수한 것까지 적용한 군단들이다([`enact`]). 먼저 접수한 것이 없으면 지금 상태의 것이다. `now`는 적용될 틱이다.
///
/// 같은 틱에 먼저 접수한 명령이 만든 군단은 가리킬 수 없고, 해체한 군단도 없는 것이다([`known`]).
pub(crate) fn check(
    world: &World,
    state: &State,
    armies: &[Army],
    faction: FactionId,
    order: &Order,
    now: u64,
) -> Result<(), Reject> {
    match order {
        Order::Assign { divisions, to } => {
            // 진영의 사단이 지금까지 받은 가장 큰 번호보다 길면 같은 사단을 되풀이해 적은 것이다.
            let raised = state.factions[faction.index()].total_raised();
            let DivisionId(most) = Division::raised_id(world, faction, raised);
            if divisions.len() > usize::try_from(most).expect("u32는 usize에 들어간다") {
                return Err(Reject::Malformed);
            }
            let ours = |&id: &DivisionId| owned(state, id, faction).is_some();
            if !divisions.iter().any(ours) {
                return Err(Reject::NotYourDivision);
            }
            match to {
                Membership::Independent => Ok(()),
                Membership::New => vacancy(world, armies, faction)
                    .map(|_| ())
                    .ok_or(Reject::CorpsFull),
                Membership::Corps(id) => known(armies, *id, faction, now),
            }
        }
        Order::SetCommander { army, commander } => {
            known(armies, *army, faction, now)?;
            let known = commander.is_none_or(|c| c.index() < world.commanders.len());
            known.then_some(()).ok_or(Reject::UnknownCommander)
        }
        Order::DissolveCorps { army } => known(armies, *army, faction, now),
        // 나머지 명령은 여기로 오지 않는다(`Order::organizes`).
        _ => Err(Reject::Malformed),
    }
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

/// 진영이 `now`틱에 가리킬 수 있는 군단인가. 그 틱에 생긴 군단은 아직 번호를 알린 적이 없다. 해체한 자리를 바로 다시 쓸 수
/// 있으므로, 앞의 군단을 가리킨 명령이 새 군단에 닿지 않게 한다.
pub(crate) fn known(
    armies: &[Army],
    id: ArmyId,
    faction: FactionId,
    now: u64,
) -> Result<(), Reject> {
    let index = own(armies, id, faction)?;
    let told = armies[index].founded < now;
    told.then_some(()).ok_or(Reject::NotYourArmy)
}

/// [`check`]를 통과한 명령을 군단 목록에 적용한다. 새 군단을 만들었으면 그 번호를 돌려준다. 사단의 소속은
/// [`apply`]가 바꾼다.
pub(crate) fn enact(
    world: &World,
    armies: &mut Vec<Army>,
    faction: FactionId,
    order: &Order,
    now: u64,
) -> Option<ArmyId> {
    match order {
        Order::Assign {
            to: Membership::New,
            ..
        } => found(world, armies, faction, now),
        Order::DissolveCorps { army } => {
            let index = own(armies, *army, faction).ok()?;
            armies[index] = Army::empty_slot(world, index);
            None
        }
        &Order::SetCommander { army, commander } => {
            if let Some(c) = commander {
                // 군단장 한 사람은 한 군단에만 앉는다.
                for other in armies.iter_mut().filter(|a| a.faction == faction) {
                    other.commander = other.commander.filter(|&now| now != c);
                }
            }
            let army = army.index().and_then(|index| armies.get_mut(index));
            if let Some(army) = army {
                army.commander = commander;
            }
            None
        }
        _ => None,
    }
}

/// 진영의 첫 빈 자리: 진영 안의 차례(1부터)와 칸 번호. 시나리오가 준 군단의 자리가 앞이고, 그 뒤로 판 중에 만드는
/// 자리가 이어진다. 해체한 자리도 비어 있다.
fn vacancy(world: &World, armies: &[Army], faction: FactionId) -> Option<(usize, usize)> {
    places(world, faction).find(|&(_, index)| armies.get(index).is_none_or(|a| a.vacant))
}

/// 진영의 자리 전부: 진영 안의 차례(1부터)와 칸 번호.
fn places(world: &World, faction: FactionId) -> impl Iterator<Item = (usize, usize)> {
    let given = world.armies.iter().enumerate();
    let given = given
        .filter(move |(_, a)| a.faction == faction)
        .map(|(i, _)| i);
    let made = (0..).map(move |nth| Army::slot(world, faction, nth));
    (1..).zip(given.chain(made).take(Army::MAX_CORPS))
}

/// 군단의 자리가 진영 안에서 몇째인가(1부터). 새 군단은 빈 첫 자리에 선다.
pub fn place(world: &World, army: &Army) -> usize {
    let at = places(world, army.faction).find(|&(_, index)| army.id.index() == Some(index));
    at.map_or(0, |(nth, _)| nth)
}

/// 빈 첫 자리에 새 군단을 만든다. 자리가 없으면 `None`이다.
fn found(world: &World, armies: &mut Vec<Army>, faction: FactionId, now: u64) -> Option<ArmyId> {
    let (nth, index) = vacancy(world, armies, faction)?;
    while armies.len() <= index {
        armies.push(Army::empty_slot(world, armies.len()));
    }
    armies[index].vacant = false;
    armies[index].founded = now;
    armies[index].name = format!("{} Corps", ordinal(nth));
    Some(armies[index].id)
}

/// [`check`]를 통과한 명령을 상태에 적용한다. 사단이 하던 이동과 전투는 그대로다.
pub(crate) fn apply(world: &World, state: &mut State, faction: FactionId, order: &Order) {
    let founded = enact(world, &mut state.armies, faction, order, state.tick);
    if let Order::DissolveCorps { army } = order {
        for division in state.divisions.iter_mut() {
            division.army = division.army.filter(|a| a != army);
        }
        for work in &mut state.factions[faction.index()].works {
            if let Job::Raise { army: into, .. } = &mut work.job {
                *into = into.filter(|a| a != army);
            }
        }
    }
    if let Order::Assign { divisions, to } = order {
        let corps = match to {
            Membership::Independent => None,
            Membership::Corps(id) => Some(*id),
            Membership::New => founded,
        };
        for &id in divisions {
            if let Some(index) = owned(state, id, faction) {
                state.divisions[index].army = corps;
            }
        }
    }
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
