//! 이동과 점령(rules.md §1, §4), 틱의 단계 2.3.
//!
//! 사단은 틱마다 진행도를 쌓고, 진행도가 간선 비용에 닿으면 다음 프로빈스로 옮긴다.
//! 다음 프로빈스에 적이 있으면 들어가지 않고 제자리에 남는다. 그 사단을 공격자로 묶는
//! 일은 전투 단계가 한다. 이동 명령이 곧 공격인 셈이다.
//!
//! 사단은 번호 순으로 처리하고, 옮길 때마다 점유를 바로 고친다. 그래서 빈 프로빈스에
//! 적대 사단 둘이 같은 틱에 도착하려 하면 번호가 작은 쪽이 들어가고, 다른 쪽은 그 틱부터
//! 공격자가 된다.

use crate::id::ArmyId;
use crate::occupancy::Occupancy;
use crate::operations;
use crate::retreat;
use crate::state::{Assignment, State};
use crate::world::World;
use crate::{Army, combat, lifecycle};

/// 단계 2.3을 진행한다. 전선 갱신에 필요한 통제권 변경을 이동 순서대로 기록한다.
pub(crate) fn run(world: &World, state: &mut State, occupancy: &mut Occupancy) {
    // `state`를 필드별로 나눠 빌린다. 사단 하나를 고치는(`&mut`) 동안 프로빈스 목록을
    // 읽어야(`&`) 하는데, `state` 전체를 두 번 빌릴 수는 없지만 서로 다른 필드는 된다.
    let State {
        provinces,
        divisions,
        armies,
        ..
    } = state;

    for i in 0..divisions.len() {
        let division = &mut divisions[i];
        if !division.is_alive() {
            continue;
        }
        let Some(mut next) = division.next_province() else {
            continue;
        };
        let army = division.army.and_then(ArmyId::index);
        if !division.retreating
            && division.assignment != Assignment::Manual
            && let Some(index) = army
            && !Army::effective(armies, index)
                .is_some_and(|a| lifecycle::permits(a, provinces, division))
        {
            operations::stop(division);
            armies[index].redeploy = true;
            continue;
        }

        // 후퇴하는 사단은 가는 도중에 목적지가 조건을 잃으면 다시 고르고, 없으면 소멸한다.
        if division.retreating && !retreat::is_safe(provinces, occupancy, division, next) {
            let Some(target) = retreat::target(world, provinces, occupancy, division) else {
                occupancy.kill(division);
                continue;
            };
            division.path.clear();
            division.path.push_back(target);
            division.progress = 0;
            next = target;
        }

        // 지친 사단은 적지에 새로 들어가지 않고 그 앞에서 기다린다. 적이 있는지는 전투 단계가
        // 이동이 모두 끝난 뒤에 본다.
        if combat::is_held_back(world, provinces, division) {
            continue;
        }

        let need = world
            .edge_cost(division.location, next)
            .expect("경로는 이웃한, 들어갈 수 있는 프로빈스로만 이어진다");
        let speed = world.unit_type(division.unit_type).speed;
        division.progress = (division.progress + speed * 1000).min(need);
        if division.progress < need || occupancy.hostile_to(next, division.faction) {
            continue;
        }

        // 도착. 후퇴 중인 사단은 점유에 세지 않으므로 떠날 때도 빼지 않는다.
        if !division.retreating {
            occupancy.leave(division.location, division.faction);
        }
        division.location = next;
        division.path.pop_front();
        if division.path.is_empty() {
            // 후퇴와 직접 이동이 끝난 다음 틱부터 군단의 배치 대상에 다시 들어간다.
            if division.retreating || division.assignment == Assignment::Manual {
                if division.assignment != Assignment::Recovering {
                    division.assignment = Assignment::Idle;
                    division.post = None;
                }
                if let Some(index) = army {
                    armies[index].redeploy = true;
                }
            }
            division.retreating = false;
        }
        division.progress = 0;
        division.attack_role = None;
        division.defense_role = None;
        if !division.retreating {
            let faction = division.faction;
            occupancy.enter(next, faction);
            // 점령: 후퇴 중이 아닌 사단이 들어간 프로빈스는 그 진영의 것이 된다.
            let province = &mut provinces[next.index()];
            if province.controller != Some(faction) {
                let previous = province.controller.replace(faction);
                lifecycle::capture(world, armies, provinces, divisions, next, previous);
            }
            combat::enemy_entered(world, divisions, next, faction);
        }
    }
}
