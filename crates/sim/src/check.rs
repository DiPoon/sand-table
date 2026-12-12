//! 밖에서 읽어 들인 상태가 세계에 맞는지 본다.
//!
//! [`State::decode`](crate::State::decode)는 바이트열의 모양만 본다. 모양은 맞지만 값이
//! 세계와 맞지 않는 상태(없는 프로빈스에 선 사단, 없는 진영, 이웃이 아닌 곳으로 가는
//! 경로)를 이어 돌리면 [`Engine::step`](crate::Engine::step)이 범위 밖을 읽다가 멈춘다.
//! 스냅샷처럼 파일에서 온 상태는 엔진에 넘기기 전에 [`State::check`]를 거친다.

use core::fmt;

use crate::id::{ArmyId, ProvinceId};
use crate::orders::MAX_LINE;
use crate::state::{Army, FrontKind, State, Task, Wait};
use crate::world::World;

/// 상태가 세계와 맞지 않는 곳. 무엇이 틀렸는지를 담는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidState(pub &'static str);

impl fmt::Display for InvalidState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "sim: the state does not fit the world: {}", self.0)
    }
}

impl core::error::Error for InvalidState {}

/// 등록 당시의 소유권이나 도달 가능성을 다시 요구하지 않는다. 전선이 끊기거나 집결지를
/// 잃으면 그 상태로 기다리며, 저장하고 불러와도 명령과 순서가 남아야 한다.
fn check_plan(world: &World, army: &Army) -> Result<(), InvalidState> {
    let passable = |p: ProvinceId| p.index() < world.provinces.len() && world.passable(p);
    let valid_set = |cells: &[ProvinceId]| {
        cells.is_sorted_by(|a, b| a < b) && cells.iter().copied().all(passable)
    };
    // 추적 전선은 전진하면서 늘거나, 자리를 모두 잃고 비어 있을 수 있다.
    if let Some(front) = &army.front
        && (front.original.is_empty()
            || front.original.len() > MAX_LINE
            || !valid_set(&front.original)
            || !valid_set(&front.current)
            || (front.kind == FrontKind::Fixed && front.current != front.original))
    {
        return Err(InvalidState("army front"));
    }

    let limit = usize::try_from(world.rules.operations.max_queued).expect("예약 한도는 16 이하다");
    if army.queue.len().saturating_sub(1) > limit || (army.queue.is_empty() && army.running) {
        return Err(InvalidState("army queue"));
    }
    for task in &army.queue {
        let valid = match task {
            // 아직 등록하지 않은 전선은 그은 순서대로 남아 있다.
            Task::Front { provinces, .. } => {
                provinces.iter().all(|p| p.index() < world.provinces.len())
                    && crate::area::valid_front_shape(world, provinces)
            }
            Task::Occupy(targets) => !targets.is_empty() && valid_set(targets),
            Task::Rally(point) => passable(*point),
        };
        if !valid {
            return Err(InvalidState("army task"));
        }
    }

    let head = army.queue.first();
    let wait_fits = match army.wait {
        None => true,
        Some(Wait::Start) => !army.running && matches!(head, Some(Task::Occupy(_))),
        Some(Wait::FrontLost) => matches!(head, Some(Task::Front { .. })),
        Some(Wait::CutOff) => matches!(head, Some(Task::Occupy(_))),
        Some(Wait::NoPath | Wait::NoDivisions | Wait::Partial | Wait::Recovering) => {
            head.is_some() || army.front.is_some()
        }
    };
    if !wait_fits {
        return Err(InvalidState("army wait"));
    }
    Ok(())
}

impl State {
    /// 외부에서 읽은 상태를 `world`에서 이어 돌려도 되는지 본다.
    ///
    /// 세계의 번호 범위, 사단의 정렬과 경로, 예비 병력, 군의 편성과 작전 형식을 확인한다.
    /// 규칙대로 돌린 상태라면 늘 통과한다.
    pub fn check(&self, world: &World) -> Result<(), InvalidState> {
        let fail = |what| Err(InvalidState(what));
        if self.provinces.len() != world.provinces.len() {
            return fail("province count");
        }
        let known_faction = |index: usize| index < world.factions.len();
        for province in &self.provinces {
            if province
                .controller
                .is_some_and(|f| !known_faction(f.index()))
            {
                return fail("province controller");
            }
        }

        if self.armies.len() != world.armies.len() {
            return fail("army count");
        }
        let known_province = |p: ProvinceId| p.index() < world.provinces.len();
        for (index, (army, init)) in self.armies.iter().zip(&world.armies).enumerate() {
            if army.id != ArmyId::from_index(index) || army.faction != init.faction {
                return fail("army number or faction");
            }
            if army
                .commander
                .is_some_and(|c| c.index() >= world.commanders.len())
            {
                return fail("army commander");
            }
            check_plan(world, army)?;
        }

        if self.factions.len() != world.factions.len() {
            return fail("faction count");
        }
        if self.factions.iter().any(|f| f.reserve < 0) {
            return fail("faction reserve");
        }

        let mut previous_id = 0;
        for division in &self.divisions {
            // 사단 번호는 1부터, 오름차순이고, 다음에 붙일 번호보다 작다.
            if division.id.0 <= previous_id || division.id.0 >= self.next_division_id {
                return fail("division numbers");
            }
            previous_id = division.id.0;
            if !known_faction(division.faction.index()) {
                return fail("division faction");
            }
            if division.unit_type.index() >= world.unit_types.len() {
                return fail("division unit type");
            }
            if division.location.index() >= world.provinces.len() {
                return fail("division location");
            }
            let max = world.unit_type(division.unit_type).max_strength;
            if !division.is_alive() || division.strength > max {
                return fail("division strength");
            }
            if let Some(army) = division.army {
                let fits = self
                    .army(army)
                    .is_some_and(|a| a.faction == division.faction);
                if !fits {
                    return fail("division army");
                }
            }
            if division.post.is_some_and(|p| !known_province(p)) || division.planning < 0 {
                return fail("division post or planning");
            }
            // 경로의 한 걸음마다 앞 칸에서 이웃으로 들어갈 수 있어야 한다. 이동 단계가
            // 이것을 믿고 간선 비용을 찾는다.
            let mut from = division.location;
            for &to in &division.path {
                if to.index() >= world.provinces.len() || world.edge_cost(from, to).is_none() {
                    return fail("division path");
                }
                from = to;
            }
        }
        Ok(())
    }
}
