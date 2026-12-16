//! 전투(rules.md §2, §3), 틱의 단계 2.5.
//!
//! 전투는 프로빈스 단위다. 프로빈스 `P`의 전투에는 `P`에 **함께 있는** 사단이 참가한다.
//! - 방어 측: `P`를 통제하는 진영의, 후퇴 중이 아닌 사단,
//! - 공격 측: `P`에 들어온 다른 진영의, 후퇴 중이 아닌 사단.
//!
//! 그래서 사단은 한 번에 한 전투에만 든다. 한 라운드는 네 걸음이다.
//!
//! 1. 전투마다 전선과 예비대를 정한다(전투 폭).
//! 2. 모든 전투의 피해를 **먼저 계산해 모아 둔다.** 아직 아무도 피해를 입지 않은 상태를
//!    읽으므로 전투를 처리하는 순서가 결과에 닿지 않는다.
//! 3. 모은 피해를 한꺼번에 적용하고 소멸을 판정한다.
//! 4. 조직력이 바닥난 사단을 어느 쪽이든 후퇴시키고, 이어지는 전투를 표시한다. 방어 측이
//!    사라진 칸의 주인을 바꾸는 일은 그다음에 [`crate::occupation`]이 한다.
//!
//! 이 파일 안에서 사단은 `state.divisions`의 칸 번호(`usize`)로 가리킨다. 소멸한 사단을
//! 목록에서 빼는 일은 틱이 끝날 때 하므로, 틱 안에서는 칸 번호가 바뀌지 않는다.
//! 참조(`&Division`)를 모아 두지 않는 이유는, 나중에 같은 사단을 고쳐야(`&mut`) 하는데
//! 러스트는 읽는 참조가 살아 있는 동안 고치는 것을 허락하지 않기 때문이다.

use alloc::vec;
use alloc::vec::Vec;

use crate::id::{ArmyId, ProvinceId};
use crate::occupancy::Occupancy;
use crate::operations::{self, OperationsScratch};
use crate::retreat;
use crate::rng::{Purpose, Rng};
use crate::state::{Army, Assignment, Division, ProvinceState, Role, State};
use crate::world::World;

/// 전투 단계의 임시 버퍼. 틱마다 새로 할당하지 않도록 엔진이 들고 다시 쓴다.
pub(crate) struct CombatScratch {
    /// 프로빈스마다 거기 들어와 공격하는 사단(칸 번호, 사단 번호 순).
    attackers: Vec<Vec<usize>>,
    /// 프로빈스마다 그 프로빈스를 지키는 사단. 공격받는 프로빈스만 채운다.
    defenders: Vec<Vec<usize>>,
    /// 이번 틱에 전투가 벌어지는 프로빈스. 번호 순.
    sites: Vec<ProvinceId>,
    /// 사단마다 이번 라운드에 받을 피해.
    damage: Vec<Damage>,
    /// 한 전투의 공격 측 전선.
    attack_front: Vec<usize>,
    /// 한 전투의 방어 측 전선.
    defense_front: Vec<usize>,
    /// 한 전투에 공격해 온 방향(공격자가 떠나온 프로빈스). 겹치지 않게 모은다.
    directions: Vec<Option<ProvinceId>>,
}

impl CombatScratch {
    /// 프로빈스 수에 맞춰 버퍼를 만든다.
    pub(crate) fn new(provinces: usize) -> Self {
        Self {
            attackers: vec![Vec::new(); provinces],
            defenders: vec![Vec::new(); provinces],
            sites: Vec::new(),
            damage: Vec::new(),
            attack_front: Vec::new(),
            defense_front: Vec::new(),
            directions: Vec::new(),
        }
    }
}

/// 사단 하나가 이번 라운드에 받을 피해.
#[derive(Clone, Copy, Default)]
struct Damage {
    org: i64,
    strength: i64,
}

/// 공격 한 번의 결과: 누구에게 조직력과 병력 피해를 얼마나 주는가.
struct Hit {
    target: usize,
    org: i64,
    strength: i64,
}

impl Damage {
    fn add(&mut self, hit: &Hit) {
        self.org += hit.org;
        self.strength += hit.strength;
    }
}

/// 한 라운드의 열쇠. 이 라운드의 난수는 모두 `(시드, 틱, 용도, 사단 번호)`에서 나온다.
#[derive(Clone, Copy)]
struct Round {
    seed: u64,
    tick: u64,
}

impl Round {
    fn rng(self, purpose: Purpose, division: &Division) -> Rng {
        Rng::new(self.seed, self.tick, purpose, division.id.0)
    }
}

/// 한 전투의 전투 폭 한도와, 이번 틱에 시작한 전투인가.
#[derive(Clone, Copy)]
struct Width {
    limit: i64,
    new_battle: bool,
}

/// 적 칸에 들어와 공격하고 있는가: 살아 있고, 후퇴 중이 아니고, 있는 칸이 남의 것이다.
fn is_attacker(provinces: &[ProvinceState], division: &Division) -> bool {
    division.is_alive()
        && !division.retreating
        && provinces[division.location.index()].controller != Some(division.faction)
}

/// 조직력이 최대 조직력의 몇 ‰인가(버림).
pub(crate) fn org_permille(world: &World, division: &Division) -> i64 {
    i64::from(division.org) * 1000 / i64::from(world.unit_type(division.unit_type).max_org)
}

/// 적지로 나설 수 있는가(rules.md §2 "나아갈 조직력").
///
/// 어느 명령이든 최소 조직력이 있어야 한다. 집결 중에 공격이 끊긴 사단은 군단장의 문턱까지
/// 회복해 `Recovering`이 풀려야 다시 나선다.
pub(crate) fn is_fit(world: &World, division: &Division) -> bool {
    division.assignment != Assignment::Recovering
        && org_permille(world, division) >= world.rules.min_advance_org
}

/// 단계 2.5를 진행한다.
pub(crate) fn run(
    world: &World,
    state: &mut State,
    scratch: &mut CombatScratch,
    occupancy: &mut Occupancy,
    operations: &OperationsScratch,
) {
    let round = Round {
        seed: state.seed,
        tick: state.tick,
    };
    // 프로빈스 목록과 사단 목록을 따로 빌린다(movement.rs의 설명).
    let State {
        provinces,
        divisions,
        armies,
        ..
    } = state;

    find_battles(scratch, provinces, divisions);
    choose_fronts(world, round, scratch, provinces, divisions);
    compute_damage(world, round, scratch, divisions, operations);
    apply_damage(scratch, occupancy, divisions);
    break_and_retreat(world, occupancy, provinces, divisions, armies);
    mark_ongoing_battles(scratch, provinces, divisions);
}

/// 어느 프로빈스에서 누가 공격하고 지키는지 모은다. 전투에 들지 않은 사단의 자리는 지운다.
fn find_battles(
    scratch: &mut CombatScratch,
    provinces: &[ProvinceState],
    divisions: &mut [Division],
) {
    // 지난 틱에 채운 칸만 비운다. 프로빈스 전체를 훑지 않아도 된다.
    for site in scratch.sites.drain(..) {
        scratch.attackers[site.index()].clear();
        scratch.defenders[site.index()].clear();
    }
    for (index, d) in divisions.iter().enumerate() {
        if is_attacker(provinces, d) {
            let attackers = &mut scratch.attackers[d.location.index()];
            if attackers.is_empty() {
                scratch.sites.push(d.location);
            }
            attackers.push(index);
        }
    }
    for (index, d) in divisions.iter().enumerate() {
        let at = d.location.index();
        let attacked = !scratch.attackers[at].is_empty();
        if attacked && d.is_alive() && !d.retreating && !is_attacker(provinces, d) {
            scratch.defenders[at].push(index);
        }
    }
    // 이번 틱에 보급이 끊겨 방어 측이 모두 소멸한 칸에는 전투가 없다.
    for &site in &scratch.sites {
        if scratch.defenders[site.index()].is_empty() {
            scratch.attackers[site.index()].clear();
        }
    }
    scratch
        .sites
        .retain(|site| !scratch.attackers[site.index()].is_empty());
    scratch.sites.sort_unstable();

    for d in divisions.iter_mut() {
        if scratch.attackers[d.location.index()].is_empty() || d.retreating {
            d.role = None;
        }
    }
}

/// 걸음 1: 전투마다 전투 폭을 구하고 양쪽의 전선과 예비대를 정한다.
fn choose_fronts(
    world: &World,
    round: Round,
    scratch: &mut CombatScratch,
    provinces: &[ProvinceState],
    divisions: &mut [Division],
) {
    for &site in &scratch.sites {
        let attackers = &scratch.attackers[site.index()];

        scratch.directions.clear();
        for &a in attackers {
            let from = divisions[a].entry.map(|entry| entry.from);
            if !scratch.directions.contains(&from) {
                scratch.directions.push(from);
            }
        }
        // 한도 = 지형의 전투 폭 + (방향 수 − 1) × 전투 폭 × extra_direction_width / 1000
        let base = world.terrain_of(site).combat_width;
        let extra_directions =
            i64::try_from(scratch.directions.len() - 1).expect("방향 수는 이웃의 수보다 적다");
        let width = Width {
            limit: base + extra_directions * base * world.rules.extra_direction_width / 1000,
            new_battle: !provinces[site.index()].in_battle,
        };

        let defenders = &scratch.defenders[site.index()];
        assign_roles(world, round, width, divisions, attackers);
        assign_roles(world, round, width, divisions, defenders);
    }
}

/// 한쪽(`members`, 사단 번호 순)의 자리를 정한다.
///
/// - 새 전투: 번호 순으로 폭이 한도를 넘지 않는 사단을 전선에, 나머지를 예비대에 둔다.
///   들어가지 않는 사단은 건너뛰고 다음 사단을 본다. 전선이 비어 있으면 한도보다 넓은
///   사단이라도 선다(각 쪽 최소 하나).
/// - 이어지는 전투: 새로 온 사단은 예비대가 된다. 예비대는 번호 순으로, 전선에 자리가
///   있으면 `reinforce_chance` 확률로 합류한다. 전선이 비어 있으면 확률 없이 바로 선다.
fn assign_roles(
    world: &World,
    round: Round,
    width: Width,
    divisions: &mut [Division],
    members: &[usize],
) {
    let width_of = |d: &Division| world.unit_type(d.unit_type).width;

    if width.new_battle {
        let mut used = 0;
        for &i in members {
            let division = &mut divisions[i];
            let w = width_of(division);
            let role = if used == 0 || used + w <= width.limit {
                used += w;
                Role::Front
            } else {
                Role::Reserve
            };
            division.role = Some(role);
        }
        return;
    }

    let mut used = 0;
    for &i in members {
        let division = &mut divisions[i];
        // 자리가 없으면(새로 온 사단) 예비대로 넣고, 넣었거나 원래 있던 자리를 읽는다.
        let role = *division.role.get_or_insert(Role::Reserve);
        if role == Role::Front {
            used += width_of(division);
        }
    }
    for &i in members {
        let division = &mut divisions[i];
        if division.role != Some(Role::Reserve) {
            continue;
        }
        let unit = world.unit_type(division.unit_type);
        if used != 0 {
            if used + unit.width > width.limit {
                continue;
            }
            let mut rng = round.rng(Purpose::Reinforce, division);
            if rng.below(1000) >= unit.reinforce_chance {
                continue;
            }
        }
        division.role = Some(Role::Front);
        used += unit.width;
    }
}

/// 걸음 2: 모든 전투에서 전선의 사단이 주는 피해를 계산해 `scratch.damage`에 모은다.
/// 전선의 사단은 틱마다 한 번, 상대의 전선을 친다.
fn compute_damage(
    world: &World,
    round: Round,
    scratch: &mut CombatScratch,
    divisions: &[Division],
    operations: &OperationsScratch,
) {
    scratch.damage.clear();
    scratch.damage.resize(divisions.len(), Damage::default());

    for &site in &scratch.sites {
        let (attackers, defenders) = (&mut scratch.attack_front, &mut scratch.defense_front);
        collect_front(divisions, &scratch.attackers[site.index()], attackers);
        collect_front(divisions, &scratch.defenders[site.index()], defenders);

        let attack = Blow::Attack {
            terrain_bonus: world.terrain_of(site).defense_bonus,
        };
        for (strikers, targets, blow) in [
            (&*attackers, &*defenders, attack),
            (&*defenders, &*attackers, Blow::Return),
        ] {
            for &striker in strikers {
                let hit = strike(world, round, divisions, operations, striker, targets, blow);
                scratch.damage[hit.target].add(&hit);
            }
        }
    }
}

/// 한쪽의 사단 가운데 전선에 선 것만 `front`에 모은다.
fn collect_front(divisions: &[Division], members: &[usize], front: &mut Vec<usize>) {
    front.clear();
    front.extend(
        members
            .iter()
            .copied()
            .filter(|&i| divisions[i].role == Some(Role::Front)),
    );
}

/// 공격 한 번이 어느 쪽에서 어느 쪽으로 가는가.
#[derive(Clone, Copy)]
enum Blow {
    /// 공격 전선의 사단이 방어 전선을 친다. 대상이 그 전투의 방어 측이므로 지형의 방어
    /// 보너스(`terrain_bonus`)와 지휘관의 방어 보정을 받고, 치는 쪽은 계획 보너스와 지휘관의
    /// 공격 보정을 쓴다(operations-plan.md §5.7).
    Attack { terrain_bonus: i64 },
    /// 방어 전선의 사단이 공격 전선을 되받아친다. 보정이 없다.
    Return,
}

/// 사단 `attacker`가 `targets` 가운데 하나를 친다(rules.md §2의 식). 각 줄은 곱한 뒤
/// 나누고, 나눗셈은 버림이다. 이 순서가 규칙이다.
fn strike(
    world: &World,
    round: Round,
    divisions: &[Division],
    operations: &OperationsScratch,
    attacker: usize,
    targets: &[usize],
    blow: Blow,
) -> Hit {
    let rules = &world.rules;
    let a = &divisions[attacker];
    let unit = world.unit_type(a.unit_type);

    // 대상을 고르고 나서 굴림을 뽑는다. 같은 생성기에서 이 순서로 뽑아야 한다.
    let mut rng = round.rng(Purpose::Combat, a);
    let count = i64::try_from(targets.len()).expect("대상 수는 i64에 들어간다");
    let pick = usize::try_from(rng.below(count)).expect("뽑은 값은 0 이상이다");
    let target = targets[pick];
    let roll = rules.roll_min + rng.below(rules.roll_max - rules.roll_min + 1);

    let supply_effect =
        rules.min_supply_effect + (1000 - rules.min_supply_effect) * i64::from(a.supply) / 1000;
    let power = unit.attack * 1000 * i64::from(a.strength) / i64::from(unit.max_strength);
    let power = power * supply_effect / 1000;
    let power = power * roll / 1000;
    // 작전 계층의 보정. 작전을 쓰지 않는 판에서는 둘 다 0이라 위의 식 그대로다.
    let (power, defense_bonus, terrain_bonus) = match blow {
        Blow::Attack { terrain_bonus } => {
            let planning = i64::from(a.planning) / 24;
            let attack_bonus = operations.effects_of(a).attack_bonus;
            let power = power * (1000 + planning + attack_bonus) / 1000;
            let defense_bonus = operations.effects_of(&divisions[target]).defense_bonus;
            (power, defense_bonus, terrain_bonus)
        }
        Blow::Return => (power, 0, 0),
    };

    let target_unit = world.unit_type(divisions[target].unit_type);
    let reduction = (target_unit.defense + terrain_bonus + defense_bonus).min(rules.max_reduction);
    let damage = power * (1000 - reduction) / 1000;

    Hit {
        target,
        org: damage * rules.org_damage / 1_000_000,
        strength: damage * rules.strength_damage / 1_000_000,
    }
}

/// 걸음 3: 모은 피해를 적용한다. 병력이 0 이하가 되면 소멸한다.
fn apply_damage(scratch: &CombatScratch, occupancy: &mut Occupancy, divisions: &mut [Division]) {
    for (division, damage) in divisions.iter_mut().zip(&scratch.damage) {
        if !division.is_alive() || (damage.org == 0 && damage.strength == 0) {
            continue;
        }
        let org = (i64::from(division.org) - damage.org).max(0);
        division.org = i32::try_from(org).expect("줄어든 조직력은 i32에 들어간다");
        if i64::from(division.strength) <= damage.strength {
            occupancy.kill(division);
        } else {
            let loss = i32::try_from(damage.strength).expect("병력보다 작으므로 i32에 들어간다");
            division.strength -= loss;
        }
    }
}

/// 걸음 4의 앞: 전선에서 조직력이 바닥난 사단은 공격 측이든 방어 측이든 후퇴한다. 물러날
/// 곳이 없으면 소멸한다(포위 섬멸).
///
/// 같은 틱에 바닥난 사단을 모두 전투에서 뺀 다음에 물러날 곳을 고른다. 그래서 함께 무너진
/// 이웃 칸의 적이 길을 막지 않고, 사단 번호가 결과에 닿지 않는다.
///
/// 공격이 끊겼고 상위 조직이 집결 중이면, 군단장의 문턱까지 회복한 뒤에 다시 나서도록
/// 표시한다. 물러나는 동안 공격받아 다시 후퇴해도 남는다.
fn break_and_retreat(
    world: &World,
    occupancy: &mut Occupancy,
    provinces: &[ProvinceState],
    divisions: &mut [Division],
    armies: &mut [Army],
) {
    let broken: Vec<usize> = (0..divisions.len())
        .filter(|&i| {
            let d = &divisions[i];
            d.is_alive() && d.org <= 0 && d.role == Some(Role::Front)
        })
        .collect();
    for &i in &broken {
        let d = &mut divisions[i];
        occupancy.leave(d.location, d.faction);
        d.retreating = true;
        d.role = None;
    }
    for &i in &broken {
        let division = &mut divisions[i];
        let army = division.army.and_then(ArmyId::index);
        if let Some(index) = army {
            armies[index].redeploy = true;
        }
        let Some(target) = retreat::target(world, provinces, occupancy, division) else {
            occupancy.kill(division);
            continue;
        };
        let attacking =
            division.entry.take().is_some() || division.assignment == Assignment::Recovering;
        operations::stop(division);
        division.path.push_back(target);
        // 직접 공격하던 사단도 끊기면 상위 집결에 복귀한다. 이때도 같은 회복 조건을
        // 적용하고 상위 조직의 목적지가 없으면 후퇴로 끝낸다.
        if attacking
            && let Some(to) = army
                .and_then(|i| Army::effective(armies, i))
                .and_then(|army| army.destination)
        {
            division.assignment = Assignment::Recovering;
            division.post = Some(to);
        }
    }
}

/// 걸음 4의 뒤: 라운드가 끝난 뒤에도 양쪽이 남아 이어지는 전투를 프로빈스에 표시하고, 끝난
/// 전투의 자리를 지운다. 다음 틱의 전투가 새 전투인지는 이 표시로 정한다.
fn mark_ongoing_battles(
    scratch: &CombatScratch,
    provinces: &mut [ProvinceState],
    divisions: &mut [Division],
) {
    for province in provinces.iter_mut() {
        province.in_battle = false;
    }
    let fighting = |i: &usize| divisions[*i].is_alive() && !divisions[*i].retreating;
    for site in &scratch.sites {
        provinces[site.index()].in_battle = scratch.attackers[site.index()].iter().any(fighting)
            && scratch.defenders[site.index()].iter().any(fighting);
    }
    for d in divisions.iter_mut() {
        if !provinces[d.location.index()].in_battle {
            d.role = None;
        }
    }
}
