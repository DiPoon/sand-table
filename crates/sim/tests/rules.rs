//! 규칙 테스트(rules.md). 손으로 만든 작은 세계에서 규칙 하나씩을 확인한다.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

use sim::testkit::{edge, empty_world, infantry, province, sample_rules};
use sim::{
    Command, DivisionId, Engine, FactionId, InitialDivision, Order, ProvinceId, RejectReason, Role,
    State, Terrain, UnitTypeId, World,
};

/// 진영 번호(1부터).
fn faction(n: u8) -> FactionId {
    FactionId::new(n).unwrap()
}

/// 프로빈스 0-1-2-…-(n−1)이 한 줄로 40km 간격으로 놓인 세계.
/// 앞의 `split`개는 진영 1, 나머지는 진영 2가 통제한다. 양 끝이 보급 허브다.
fn line(n: usize, split: usize) -> World {
    let mut world = empty_world("line");
    world.factions = ["a", "b"]
        .iter()
        .map(|key| sim::Faction {
            key: key.to_string(),
            name: key.to_uppercase(),
            capital: None,
        })
        .collect();
    for i in 0..n {
        let mut p = province(format!("l{i:02}"));
        if i > 0 {
            p.edges.push(edge(i - 1));
        }
        if i + 1 < n {
            p.edges.push(edge(i + 1));
        }
        world.provinces.push(p);
        world
            .initial_control
            .push(Some(faction(if i < split { 1 } else { 2 })));
    }
    world.provinces[0].hub = true;
    world.provinces[n - 1].hub = true;
    world
}

/// 진영 `f`의 보병을 `at`에 놓는다. 놓은 순서대로 사단 번호 1, 2, …를 받는다.
fn place(world: &mut World, f: u8, at: u32) {
    world.initial_divisions.push(InitialDivision {
        faction: faction(f),
        unit_type: UnitTypeId(0),
        name: "d".to_string(),
        location: ProvinceId(at),
        army: None,
    });
}

fn move_to(f: u8, division: u32, to: u32) -> Command {
    Command {
        faction: faction(f),
        order: Order::Move {
            division: DivisionId(division),
            destination: ProvinceId(to),
        },
    }
}

fn division(state: &State, id: u32) -> Option<&sim::Division> {
    state.division(DivisionId(id))
}

#[test]
fn movement_takes_distance_over_speed() {
    let mut world = line(4, 4);
    place(&mut world, 1, 0);
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    engine.step(&mut state, &[move_to(1, 1, 2)]);
    // 보병은 4km/틱. 평지 40km는 10틱이다.
    while state.tick < 10 {
        assert_eq!(
            state.divisions[0].location,
            ProvinceId(0),
            "tick {}: left too early",
            state.tick
        );
        engine.step(&mut state, &[]);
    }
    assert_eq!(state.divisions[0].location, ProvinceId(1));
    while state.tick < 20 {
        engine.step(&mut state, &[]);
    }
    let d = &state.divisions[0];
    assert_eq!(d.location, ProvinceId(2));
    assert!(d.path.is_empty());
}

#[test]
fn validation_reasons() {
    let mut world = line(4, 2);
    world.terrains.push(Terrain {
        key: "lake".to_string(),
        name: "Lake".to_string(),
        move_cost: 0,
        defense_bonus: 0,
        combat_width: 0,
        passable: false,
    });
    world.provinces[3].terrain = sim::TerrainId(1);
    world.provinces[3].hub = false;
    place(&mut world, 1, 0);
    place(&mut world, 2, 2);
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);

    let cases = [
        (move_to(1, 1, 1), Ok(())),
        (move_to(1, 1, 0), Ok(())), // 지금 위치: 멈춤
        (move_to(1, 2, 1), Err(RejectReason::NotYourDivision)),
        (move_to(1, 99, 1), Err(RejectReason::NotYourDivision)),
        (move_to(1, 1, 4), Err(RejectReason::UnknownProvince)),
        (move_to(1, 1, u32::MAX), Err(RejectReason::UnknownProvince)),
        (move_to(1, 1, 3), Err(RejectReason::NoPath)),
    ];
    let before = state.hash();
    for (i, (command, want)) in cases.iter().enumerate() {
        assert_eq!(engine.validate(&state, command), *want, "case {i}");
    }
    assert_eq!(state.hash(), before, "validate changed the state");

    let commands: Vec<Command> = cases.iter().map(|(c, _)| c.clone()).collect();
    let result = engine.step(&mut state, &commands);
    let rejected: Vec<usize> = result.rejections.iter().map(|r| r.index).collect();
    assert_eq!(rejected, [2, 3, 4, 5, 6]);
}

#[test]
fn retreating_division_takes_no_orders() {
    let mut world = line(5, 2);
    for _ in 0..3 {
        place(&mut world, 1, 1);
    }
    place(&mut world, 2, 2);
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    engine.step(
        &mut state,
        &[move_to(1, 1, 2), move_to(1, 2, 2), move_to(1, 3, 2)],
    );
    for _ in 0..400 {
        if division(&state, 4).is_some_and(|d| d.retreating) {
            let order = move_to(2, 4, 4);
            assert_eq!(
                engine.validate(&state, &order),
                Err(RejectReason::DivisionRetreating)
            );
            return;
        }
        engine.step(&mut state, &[]);
    }
    panic!("defender never retreated");
}

/// 공격 측은 싸우는 동안 제자리에 있고, 방어 측은 조직력이 바닥나면 물러나며,
/// 그 뒤 공격 측이 들어가 점령한다.
#[test]
fn attack_retreat_capture() {
    let mut world = line(5, 2);
    for _ in 0..3 {
        place(&mut world, 1, 1); // 공격: 사단 1~3
    }
    place(&mut world, 2, 2); // 방어: 사단 4
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    engine.step(
        &mut state,
        &[move_to(1, 1, 2), move_to(1, 2, 2), move_to(1, 3, 2)],
    );
    assert!(
        state.provinces[2].in_battle,
        "no battle after the attack order"
    );

    let mut saw_retreat = false;
    for _ in 0..400 {
        if state.controller(ProvinceId(2)) == Some(faction(1)) {
            break;
        }
        for d in &state.divisions {
            let entered = d.faction == faction(1) && d.location != ProvinceId(1);
            assert!(
                !(entered && state.provinces[2].in_battle),
                "attacker entered a defended province"
            );
        }
        if let Some(d) = division(&state, 4).filter(|d| d.retreating) {
            saw_retreat = true;
            assert_eq!(d.path.iter().copied().collect::<Vec<_>>(), [ProvinceId(3)]);
        }
        engine.step(&mut state, &[]);
    }
    assert!(saw_retreat, "defender never retreated");
    assert_eq!(
        state.controller(ProvinceId(2)),
        Some(faction(1)),
        "never captured"
    );
    assert!(
        !state.provinces[2].in_battle,
        "battle flag still set after capture"
    );
}

/// 물러날 아군 프로빈스가 없는 방어 측은 소멸한다(포위 섬멸).
#[test]
fn surrounded_defender_is_destroyed() {
    let mut world = line(3, 2);
    world.provinces[2].hub = false;
    for _ in 0..3 {
        place(&mut world, 1, 1);
    }
    place(&mut world, 2, 2);
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    engine.step(
        &mut state,
        &[move_to(1, 1, 2), move_to(1, 2, 2), move_to(1, 3, 2)],
    );
    let mut died_at = None;
    for _ in 0..400 {
        let result = engine.step(&mut state, &[]);
        if let Some(death) = result.deaths.iter().find(|d| d.division == DivisionId(4)) {
            died_at = Some(death.location);
            break;
        }
    }
    assert_eq!(died_at, Some(ProvinceId(2)), "surrounded defender survived");
}

/// 조직력이 바닥난 공격 측은 공격을 멈추고 명령 없이 제자리에 남는다.
#[test]
fn broken_attack_stops() {
    let mut world = line(5, 2);
    place(&mut world, 1, 1);
    for _ in 0..3 {
        place(&mut world, 2, 2);
    }
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    engine.step(&mut state, &[move_to(1, 1, 2)]);
    for _ in 0..400 {
        if !state.provinces[2].in_battle {
            break;
        }
        engine.step(&mut state, &[]);
    }
    let d = division(&state, 1).expect("attacker survives");
    assert_eq!(d.location, ProvinceId(1));
    assert!(d.path.is_empty() && !d.retreating && d.attack_role.is_none());
}

/// 전투 폭이 허락하는 만큼만 전선에 서고, 예비대는 피해를 받지 않는다.
#[test]
fn combat_width_limits_the_front() {
    let mut world = line(5, 2);
    for _ in 0..6 {
        place(&mut world, 1, 1); // 폭 20씩, 한도 80: 넷은 전선, 둘은 예비대
    }
    place(&mut world, 2, 2);
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    let orders: Vec<Command> = (1..=6).map(|id| move_to(1, id, 2)).collect();
    engine.step(&mut state, &orders);
    let count = |role| {
        state
            .divisions
            .iter()
            .filter(|d| d.attack_role == Some(role))
            .count()
    };
    assert_eq!((count(Role::Front), count(Role::Reserve)), (4, 2));

    engine.step(&mut state, &[]);
    for d in state
        .divisions
        .iter()
        .filter(|d| d.attack_role == Some(Role::Reserve))
    {
        assert_eq!(
            d.org,
            infantry().max_org,
            "reserve {:?} lost organization",
            d.id
        );
    }
}

/// 공격 방향이 늘면 전투 폭이 넓어진다: 평지(80)를 두 방향에서 치면 120.
#[test]
fn second_direction_widens_the_front() {
    // 0 - 1 - 2 이고 2에 방어 측. 1과 3(2의 다른 이웃)에서 공격한다.
    let mut world = line(3, 2);
    world.provinces.push(province("l03".to_string()));
    world.provinces[2].edges.push(edge(3));
    world.provinces[3].edges.push(edge(2));
    world.initial_control.push(Some(faction(1)));
    for _ in 0..3 {
        place(&mut world, 1, 1);
    }
    for _ in 0..3 {
        place(&mut world, 1, 3);
    }
    place(&mut world, 2, 2);
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    let orders: Vec<Command> = (1..=6).map(|id| move_to(1, id, 2)).collect();
    engine.step(&mut state, &orders);
    let front = state
        .divisions
        .iter()
        .filter(|d| d.attack_role == Some(Role::Front))
        .count();
    assert_eq!(
        front, 6,
        "two directions: limit 120 = six divisions of width 20"
    );
}

/// 보급은 자기 진영이 통제하는 프로빈스로만 이어진다.
#[test]
fn supply_is_cut_by_enemy_control() {
    let mut world = line(7, 6);
    place(&mut world, 1, 4);
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    // 허브에서 160km: 100%(80)와 0(240)의 가운데.
    assert_eq!(state.divisions[0].supply, 500);
    state.provinces[2].controller = Some(faction(2)); // 사단 뒤의 길을 끊는다
    engine.step(&mut state, &[]);
    let d = &state.divisions[0];
    assert_eq!(d.supply, 0);
    let attrition = i32::try_from(sample_rules().attrition).unwrap();
    assert_eq!(
        d.strength,
        infantry().max_strength - attrition,
        "attrition not applied"
    );
}

/// 조직력은 전투가 없을 때 보급에 비례해 회복한다.
#[test]
fn organization_recovers_with_supply() {
    let mut world = line(7, 6);
    place(&mut world, 1, 4); // 보급 500
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    state.divisions[0].org = 100;
    engine.step(&mut state, &[]);
    // org_recovery 10 × 500 / 1000 = 5
    assert_eq!(state.divisions[0].org, 105);
}

/// 새 명령의 첫 구간이 지금과 같으면 진행도를 지키고, 다르면 0으로 되돌린다.
#[test]
fn new_order_keeps_progress_only_on_the_same_first_leg() {
    let mut world = line(5, 5);
    place(&mut world, 1, 2);
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    engine.step(&mut state, &[move_to(1, 1, 3)]);
    engine.step(&mut state, &[]);
    let progress = state.divisions[0].progress;
    assert!(progress > 0);
    engine.step(&mut state, &[move_to(1, 1, 4)]); // 같은 첫 구간 2→3
    assert!(state.divisions[0].progress > progress);
    engine.step(&mut state, &[move_to(1, 1, 0)]); // 반대쪽
    assert_eq!(state.divisions[0].progress, 4000);
}

/// 보급 수준은 세계에 없는 번호나 다른 세계의 상태에는 값을 내지 않는다. 범위 밖의
/// 프로빈스가 다음 진영의 값을 읽는 일도 없다.
#[test]
fn supply_level_out_of_range_is_none() {
    let mut world = line(7, 6);
    place(&mut world, 1, 4);
    let mut engine = Engine::new(world);
    let state = engine.initial_state(1);
    assert_eq!(
        engine.supply_level(&state, faction(1), ProvinceId(4)),
        Some(500)
    );
    // 프로빈스 7(범위 밖)을 진영 1로 찾으면 표에서는 진영 2의 프로빈스 0 자리다.
    assert_eq!(engine.supply_level(&state, faction(1), ProvinceId(7)), None);
    assert_eq!(engine.supply_level(&state, faction(3), ProvinceId(4)), None);
    let mut other = state.clone();
    other.provinces.pop();
    assert_eq!(engine.supply_level(&other, faction(1), ProvinceId(4)), None);
}

/// 경로 찾기는 세계에 없는 번호를 받아도 멈추지 않고 "경로 없음"이다.
#[test]
fn find_path_with_an_unknown_province_is_none() {
    let mut engine = Engine::new(line(4, 4));
    assert_eq!(engine.find_path(ProvinceId(0), ProvinceId(999_999)), None);
    assert_eq!(engine.find_path(ProvinceId(u32::MAX), ProvinceId(1)), None);
    assert_eq!(
        engine.find_path(ProvinceId(0), ProvinceId(2)),
        Some([ProvinceId(1), ProvinceId(2)].into())
    );
}

/// 폭 `width`, 합류 확률 `reinforce_chance`‰인 보병을 유닛 타입으로 더하고 그 번호를 준다.
fn add_unit(world: &mut World, width: i64, reinforce_chance: i64) -> u16 {
    let mut unit = infantry();
    unit.key = format!("w{width}");
    unit.width = width;
    unit.reinforce_chance = reinforce_chance;
    world.unit_types.push(unit);
    u16::try_from(world.unit_types.len() - 1).unwrap()
}

/// 진영 `f`의 사단을 유닛 타입 `unit`으로 `at`에 놓는다.
fn place_unit(world: &mut World, f: u8, unit: u16, at: u32) {
    place(world, f, at);
    world.initial_divisions.last_mut().unwrap().unit_type = UnitTypeId(unit);
}

/// 새 전투의 전선은 번호 순으로 채우되, 들어가지 않는 사단은 건너뛰고 다음 사단을 본다.
/// 한도 60에 폭 50·20·10이면 50은 전선, 20은 들어가지 않아 예비대, 10은 전선이다.
#[test]
fn new_front_skips_a_division_that_does_not_fit() {
    let mut world = line(5, 2);
    world.terrains[0].combat_width = 60;
    let wide = add_unit(&mut world, 50, 0);
    let middle = add_unit(&mut world, 20, 0);
    let narrow = add_unit(&mut world, 10, 0);
    place_unit(&mut world, 1, wide, 1); // 사단 1
    place_unit(&mut world, 1, middle, 1); // 사단 2
    place_unit(&mut world, 1, narrow, 1); // 사단 3
    place(&mut world, 2, 2); // 방어: 사단 4
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    engine.step(
        &mut state,
        &[move_to(1, 1, 2), move_to(1, 2, 2), move_to(1, 3, 2)],
    );
    let role = |id| division(&state, id).unwrap().attack_role;
    assert_eq!(
        [role(1), role(2), role(3)],
        [Some(Role::Front), Some(Role::Reserve), Some(Role::Front)]
    );
}

/// 이어지는 전투의 예비대도 번호 순으로 보되, 자리가 모자란 예비대는 건너뛰고 다음
/// 예비대가 합류한다. 전선에 폭 50이 서 있고 한도 60일 때, 새로 온 폭 20(번호가 앞)과
/// 폭 10 가운데 10만 합류한다. 합류 확률은 1000‰로 두어 난수와 무관하게 한다.
#[test]
fn reserves_skip_one_that_does_not_fit() {
    let mut world = line(5, 2);
    world.terrains[0].combat_width = 60;
    let wide = add_unit(&mut world, 50, 1000);
    let middle = add_unit(&mut world, 20, 1000);
    let narrow = add_unit(&mut world, 10, 1000);
    place_unit(&mut world, 1, wide, 1); // 사단 1
    place_unit(&mut world, 1, middle, 1); // 사단 2
    place_unit(&mut world, 1, narrow, 1); // 사단 3
    place(&mut world, 2, 2); // 방어: 사단 4
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    engine.step(&mut state, &[move_to(1, 1, 2)]); // 폭 50 혼자 전투를 연다
    assert!(state.provinces[2].in_battle);
    engine.step(&mut state, &[move_to(1, 2, 2), move_to(1, 3, 2)]); // 이어지는 전투에 합류
    let role = |id| division(&state, id).unwrap().attack_role;
    assert_eq!(
        [role(1), role(2), role(3)],
        [Some(Role::Front), Some(Role::Reserve), Some(Role::Front)]
    );
}
