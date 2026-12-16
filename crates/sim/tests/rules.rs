//! 규칙 테스트(rules.md). 손으로 만든 작은 세계에서 규칙 하나씩을 확인한다.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

use sim::testkit::{edge, empty_world, infantry, province, sample_rules};
use sim::{
    Command, DivisionId, Engine, Entry, FactionId, InitialDivision, Order, ProvinceId,
    RejectReason, Role, State, Terrain, UnitTypeId, World,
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
        .map(|key| sim::testkit::faction(key.to_string(), key.to_uppercase()))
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

/// 명령을 내리고 첫 전투가 벌어질 때까지 돌린다.
fn march(engine: &mut Engine, state: &mut State, orders: &[Command]) {
    engine.step(state, orders);
    while !state.provinces.iter().any(|p| p.in_battle) {
        assert!(state.tick < 30, "no battle after the attack order");
        engine.step(state, &[]);
    }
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

/// 공격 측은 목표 칸까지 걸어 들어가 거기서 싸우고, 방어 측은 조직력이 바닥나면 물러나며,
/// 그 틱에 공격 측이 칸을 차지한다.
#[test]
fn attack_retreat_capture() {
    let mut world = line(5, 2);
    for _ in 0..3 {
        place(&mut world, 1, 1); // 공격: 사단 1~3
    }
    place(&mut world, 2, 2); // 방어: 사단 4
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    march(
        &mut engine,
        &mut state,
        &[move_to(1, 1, 2), move_to(1, 2, 2), move_to(1, 3, 2)],
    );
    // 평지 40km를 10틱에 걷고, 닿은 틱부터 싸운다.
    assert_eq!(state.tick, 10);
    let entry = Entry {
        from: ProvinceId(1),
        tick: 10,
    };
    while state.provinces[2].in_battle {
        assert!(state.tick < 400, "never captured");
        assert_eq!(state.controller(ProvinceId(2)), Some(faction(2)));
        for d in &state.divisions {
            assert_eq!(d.location, ProvinceId(2));
            assert_eq!(d.entry, (d.faction == faction(1)).then_some(entry));
        }
        engine.step(&mut state, &[]);
    }
    let loser = division(&state, 4).expect("defender survives");
    assert!(loser.retreating, "defender never retreated");
    assert_eq!(loser.path, [ProvinceId(3)]);
    assert_eq!(state.controller(ProvinceId(2)), Some(faction(1)));
    assert!(state.divisions[..3].iter().all(|d| d.entry.is_none()));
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

/// 조직력이 바닥난 공격 측도 떠나온 칸으로 후퇴한다.
#[test]
fn broken_attack_retreats_to_where_it_came_from() {
    let mut world = line(5, 2);
    place(&mut world, 1, 1);
    for _ in 0..3 {
        place(&mut world, 2, 2);
    }
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    march(&mut engine, &mut state, &[move_to(1, 1, 2)]);
    while state.provinces[2].in_battle {
        engine.step(&mut state, &[]);
    }
    let d = division(&state, 1).expect("attacker survives");
    assert_eq!((d.location, d.org), (ProvinceId(2), 0));
    assert!(d.retreating && d.role.is_none() && d.entry.is_none());
    assert_eq!(d.path, [ProvinceId(1)]);
    assert_eq!(state.controller(ProvinceId(2)), Some(faction(2)));
    while division(&state, 1).unwrap().retreating {
        engine.step(&mut state, &[]);
    }
    let d = division(&state, 1).unwrap();
    assert!(d.location == ProvinceId(1) && d.path.is_empty());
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
    march(&mut engine, &mut state, &orders);
    let count = |role| {
        state.divisions[..6]
            .iter()
            .filter(|d| d.role == Some(role))
            .count()
    };
    assert_eq!((count(Role::Front), count(Role::Reserve)), (4, 2));

    engine.step(&mut state, &[]);
    for d in state
        .divisions
        .iter()
        .filter(|d| d.role == Some(Role::Reserve))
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
    march(&mut engine, &mut state, &orders);
    let front = state.divisions[..6]
        .iter()
        .filter(|d| d.role == Some(Role::Front))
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
    march(
        &mut engine,
        &mut state,
        &[move_to(1, 1, 2), move_to(1, 2, 2), move_to(1, 3, 2)],
    );
    let role = |id| division(&state, id).unwrap().role;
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
    engine.step(&mut state, &[move_to(1, 1, 2)]);
    march(
        &mut engine,
        &mut state,
        &[move_to(1, 2, 2), move_to(1, 3, 2)],
    );
    assert_eq!(division(&state, 2).unwrap().role, None); // 폭 50 혼자 전투를 연다
    engine.step(&mut state, &[]); // 이어지는 전투에 합류
    let role = |id| division(&state, id).unwrap().role;
    assert_eq!(
        [role(1), role(2), role(3)],
        [Some(Role::Front), Some(Role::Reserve), Some(Role::Front)]
    );
}

// ---- 돌파사단(m2-plan.md §6.2, 부록 B의 2번) ----

/// 사단의 종류. 세계의 유닛 타입 번호다.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Infantry,
    Armor,
    Breakthrough,
}

impl Kind {
    fn id(self) -> UnitTypeId {
        UnitTypeId(match self {
            Kind::Infantry => 0,
            Kind::Armor => 1,
            Kind::Breakthrough => 2,
        })
    }
}

/// 부록 B의 세계: p0-p1-p2가 40km 간격으로 한 줄. p0과 p2는 평지이고 보급 허브, p1은
/// 평지거나 언덕이다. 1번 진영이 p0을, 2번 진영이 p1과 p2를 통제한다. 사단 1(2번 진영,
/// `defender`)이 p1을 지키고, 사단 2부터(1번 진영, `attackers`)가 p0에 선다.
fn battle_world(hills: bool, defender: Kind, attackers: &[Kind]) -> World {
    let mut world = empty_world("battle");
    world.unit_types = Vec::from([
        sim::testkit::infantry(),
        sim::testkit::armor(),
        sim::testkit::breakthrough(),
    ]);
    // rules.yaml의 hills.
    world.terrains.push(sim::Terrain {
        key: "hills".to_string(),
        name: "Hills".to_string(),
        move_cost: 1500,
        defense_bonus: 250,
        combat_width: 70,
        passable: true,
    });
    world.factions = Vec::from([
        sim::testkit::faction("a".to_string(), "A".to_string()),
        sim::testkit::faction("b".to_string(), "B".to_string()),
    ]);
    for i in 0..3 {
        let mut p = province(format!("p{i}"));
        if i > 0 {
            p.edges.push(edge(i - 1));
        }
        if i < 2 {
            p.edges.push(edge(i + 1));
        }
        world.provinces.push(p);
        let f = if i == 0 { 0 } else { 1 };
        world.initial_control.push(Some(FactionId::from_index(f)));
    }
    world.provinces[0].hub = true;
    world.provinces[2].hub = true;
    if hills {
        world.provinces[1].terrain = sim::TerrainId(1);
    }
    let mut place = |f: usize, kind: Kind, at: u32| {
        world.initial_divisions.push(InitialDivision {
            faction: FactionId::from_index(f),
            unit_type: kind.id(),
            name: format!("{kind:?}"),
            location: ProvinceId(at),
            army: None,
        });
    };
    place(1, defender, 1);
    for &kind in attackers {
        place(0, kind, 0);
    }
    world
}

/// 시드 1~40으로 한 판씩 친다. 공격 측 사단이 모두 p1에 막 닿은 상태에서 시작해 명령 없이
/// 돌린다. 사단 1이 후퇴하거나 없어지면 꺾인 것이고, 공격 측 사단이 모두 후퇴하면 끝이다.
/// (꺾인 판 수, 끝난 틱의 합)을 돌려준다.
fn fight(hills: bool, defender: Kind, attackers: &[Kind]) -> (u32, u64) {
    let (mut broken, mut ticks) = (0, 0);
    for seed in 1..=40 {
        let mut engine = Engine::new(battle_world(hills, defender, attackers));
        let mut state = engine.initial_state(seed);
        for d in &mut state.divisions[1..] {
            d.location = ProvinceId(1);
            d.entry = Some(Entry {
                from: ProvinceId(0),
                tick: 0,
            });
        }
        loop {
            assert!(state.tick < 1000, "the battle does not end");
            engine.step(&mut state, &[]);
            let defender_broke = state.division(DivisionId(1)).is_none_or(|d| d.retreating);
            if defender_broke {
                broken += 1;
                break;
            }
            let attacking = state
                .divisions
                .iter()
                .any(|d| d.faction == faction(1) && !d.retreating);
            if !attacking {
                break;
            }
        }
        ticks += state.tick;
    }
    (broken, ticks)
}

/// 돌파사단은 공격받으면 약하다: 평지에서 보병이나 기갑에게 공격받으면 40판 모두 꺾인다(보병끼리는
/// 26판). 혼자 칠 때는 평지의 보병도 보병사단보다 덜 깬다(13판 대 26판). 부록 B의 표와 같은
/// 수가 나와야 한다. 전투 공식이 그대로이기 때문이다.
#[test]
fn breakthrough_holds_badly_and_does_not_break_alone() {
    use Kind::{Armor, Breakthrough, Infantry};
    assert_eq!(fight(false, Breakthrough, &[Infantry]), (40, 384));
    assert_eq!(fight(false, Breakthrough, &[Armor]).0, 40);
    assert_eq!(fight(false, Infantry, &[Infantry]).0, 26);
    assert_eq!(fight(false, Infantry, &[Breakthrough]).0, 13);
}

/// 다른 사단과 짝지어 칠 때 빠르다: 언덕의 보병을 보병+돌파는 40판 모두 깨고, 평균 틱이 보병
/// 둘보다 적다(부록 B: 10.2틱 대 16.0틱).
#[test]
fn breakthrough_breaks_a_line_faster_in_a_pair() {
    use Kind::{Breakthrough, Infantry};
    let (pair_broken, pair_ticks) = fight(true, Infantry, &[Infantry, Breakthrough]);
    let (two_broken, two_ticks) = fight(true, Infantry, &[Infantry, Infantry]);
    assert_eq!((pair_broken, two_broken), (40, 40));
    assert!(pair_ticks < two_ticks, "{pair_ticks} vs {two_ticks}");
    assert_eq!((pair_ticks, two_ticks), (407, 640));
}

/// 돌파사단은 평지 40km를 14틱에 간다(속도 3km/틱, 보병은 10틱).
#[test]
fn breakthrough_is_slow() {
    let mut world = line(2, 2);
    world.unit_types.push(sim::testkit::breakthrough());
    place(&mut world, 1, 0);
    world.initial_divisions[0].unit_type = UnitTypeId(1);
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    engine.step(&mut state, &[move_to(1, 1, 1)]);
    while state.divisions[0].location == ProvinceId(0) {
        engine.step(&mut state, &[]);
    }
    assert_eq!(state.tick, 14);
}
