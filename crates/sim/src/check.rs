//! 밖에서 읽어 들인 상태가 세계에 맞는지 본다.
//!
//! [`State::decode`](crate::State::decode)는 바이트열의 모양만 본다. 모양은 맞지만 값이
//! 세계와 맞지 않는 상태(없는 프로빈스에 선 사단, 없는 진영, 이웃이 아닌 곳으로 가는
//! 경로)를 이어 돌리면 [`Engine::step`](crate::Engine::step)이 범위 밖을 읽다가 멈춘다.
//! 스냅샷처럼 파일에서 온 상태는 엔진에 넘기기 전에 [`State::check`]를 거친다.

use core::fmt;

use crate::id::{ArmyId, ProvinceId};
use crate::operations::{MAX_LINE, MAX_OFFENSIVE_LINES};
use crate::state::{Execution, Notice, StageKind, State, Wait};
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

impl State {
    /// 이 상태를 `world`의 엔진으로 이어 돌려도 되는지 본다.
    ///
    /// 보는 것: 프로빈스의 수, 통제 진영, 사단 번호의 순서와 다음 번호, 사단의 진영·유닛
    /// 타입·위치·병력(0 초과 최대 병력 이하), 진영의 수와 예비 병력(0 이상), 경로가 이웃한, 들어갈 수 있는 프로빈스로만 이어지는가. 군은 세계의
    /// 군과 번호·진영이 같고, 지휘관과 선의 프로빈스가 세계에 있고, 전선이 번호 순이고, 줄이
    /// 한도 안이며, 사단의 군과 자리가
    /// 세계에 있는가. 구역은 없거나 비어 있지 않은 오름차순이다. 계획 보너스는 음수가 아니다.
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
            let lines = core::iter::once(&army.front)
                .chain(army.stages.iter().map(|stage| &stage.provinces))
                .chain(core::iter::once(&army.fallback))
                .chain(army.area.as_ref());
            if lines.flatten().any(|&p| !known_province(p)) {
                return fail("army line");
            }
            // 전선은 번호의 오름차순이고 겹치지 않는다(따라가기가 이진 탐색에 기댄다). 줄의 길이와
            // 공세선의 수는 명령이 지키는 한도 안이다. 전선은 점령을 따라 늘 수 있어 길이를 보지 않는다.
            if army.front.windows(2).any(|pair| pair[0] >= pair[1]) {
                return fail("army front order");
            }
            let too_long = army.stages.iter().any(|stage| {
                let len = stage.provinces.len();
                match stage.kind {
                    StageKind::Line => len == 0 || len > MAX_LINE,
                    StageKind::Pocket | StageKind::Mainland => len != 1,
                }
            }) || army.stages.len() > MAX_OFFENSIVE_LINES
                || army.fallback.len() > MAX_LINE;
            if too_long {
                return fail("army line length");
            }
            // 구역은 없거나, 비어 있지 않고 번호의 오름차순이다(attack-lines-plan.md §5.4).
            if let Some(area) = &army.area
                && (area.is_empty() || area.windows(2).any(|pair| pair[0] >= pair[1]))
            {
                return fail("army area");
            }
            // 기다림은 공격 중에, 땅을 아직 정하지 않은 맨 앞 단계가 그 까닭의 종류일 때만 선다.
            // 땅은 기다리지 않는 공격에만 있다.
            let first = army.stages.first().map(|s| s.kind);
            let waits_fit = match army.notice {
                Some(Notice::Waiting(Wait::NotTrapped)) => first == Some(StageKind::Pocket),
                Some(Notice::Waiting(Wait::LineNotReady)) => first == Some(StageKind::Line),
                _ => true,
            };
            let offensive = army.executing == Execution::Offensive;
            if !waits_fit || (army.waiting() && (!offensive || army.area.is_some())) {
                return fail("army waiting");
            }
            if army.area.is_some() && (!offensive || army.stages.is_empty()) {
                return fail("army area");
            }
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
