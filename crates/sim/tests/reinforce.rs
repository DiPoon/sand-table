//! 증원(m2-plan.md §6.7): 날이 바뀔 때 사단이 잃은 병력을 진영의 예비 병력에서 채운다.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

use sim::testkit::{edge, empty_world, faction, province};
use sim::{
    Command, DivisionId, Engine, FactionId, InitialDivision, Order, ProvinceId, State, UnitTypeId,
    World,
};

/// 넉넉한 예비 병력. 보병 몇 개를 여러 번 채우고도 남는다.
const PLENTY: i64 = 1_000_000;

/// 프로빈스 0-1-…-(n−1)이 한 줄로 40km 간격으로 놓인 세계. 앞의 `split`개는 진영 1, 나머지는
/// 진영 2다. 양 끝이 보급 허브이고, 진영 1의 보병이 `at`마다 하나씩 선다(사단 번호 1, 2, …).
fn line(n: usize, split: usize, at: &[u32]) -> World {
    let mut world = empty_world("line");
    world.factions = Vec::from([
        faction("a".to_string(), "A".to_string()),
        faction("b".to_string(), "B".to_string()),
    ]);
    for i in 0..n {
        let mut p = province(format!("l{i:02}"));
        if i > 0 {
            p.edges.push(edge(i - 1));
        }
        if i + 1 < n {
            p.edges.push(edge(i + 1));
        }
        world.provinces.push(p);
        let f = if i < split { 0 } else { 1 };
        world.initial_control.push(Some(FactionId::from_index(f)));
    }
    world.provinces[0].hub = true;
    world.provinces[n - 1].hub = true;
    for &p in at {
        world.initial_divisions.push(InitialDivision {
            faction: FactionId::from_index(0),
            unit_type: UnitTypeId(0),
            name: "d".to_string(),
            location: ProvinceId(p),
            army: None,
        });
    }
    world
}

fn steps(engine: &mut Engine, state: &mut State, n: usize) {
    for _ in 0..n {
        engine.step(state, &[]);
    }
}

/// 날이 바뀌는 틱(24의 배수)에만 증원한다. 틱 0과 틱 1~23에는 없다. 보급 100%면 하루에 최대
/// 병력의 10%(보병은 1,000)를 받는다.
#[test]
fn reinforcement_comes_once_a_day() {
    let mut engine = Engine::new(line(3, 3, &[0]));
    let mut state = engine.initial_state(1);
    state.divisions[0].strength = 5000;
    state.factions[0].reserve = PLENTY;
    for tick in 1..=72 {
        engine.step(&mut state, &[]);
        let days = tick / 24;
        assert_eq!(
            state.divisions[0].strength,
            5000 + days * 1000,
            "tick {tick}"
        );
    }
    assert_eq!(state.factions[0].reserve, PLENTY - 3000);
}

/// §6.7의 예: 병력 피해 5,000을 받은 보병은 보급 100%에서 5,000 → 6,000 → … → 10,000으로
/// 5일 만에 다 차고, 그 뒤로는 받지 않는다.
#[test]
fn the_worked_example_fills_in_five_days() {
    let mut engine = Engine::new(line(3, 3, &[0]));
    let mut state = engine.initial_state(1);
    state.divisions[0].strength = 5000;
    state.factions[0].reserve = PLENTY;
    let mut by_day = Vec::from([state.divisions[0].strength]);
    for _ in 0..6 {
        steps(&mut engine, &mut state, 24);
        by_day.push(state.divisions[0].strength);
    }
    assert_eq!(by_day, [5000, 6000, 7000, 8000, 9000, 10_000, 10_000]);
    assert_eq!(state.factions[0].reserve, PLENTY - 5000);
}

/// 보급 50%인 사단은 절반 속도로 받고, 보급이 0인 사단은 받지 못한다.
#[test]
fn reinforcement_follows_supply() {
    // 허브(0)에서 160km: 보급 50%. 반대쪽 끝의 허브는 없앤다.
    let mut world = line(7, 7, &[4]);
    world.provinces[6].hub = false;
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    assert_eq!(state.divisions[0].supply, 500);
    state.divisions[0].strength = 5000;
    state.factions[0].reserve = PLENTY;
    steps(&mut engine, &mut state, 24);
    assert_eq!(state.divisions[0].strength, 5500);

    // 뒤의 길이 적에게 끊긴 사단: 보급 0이라 소모(틱마다 20)만 받고 채워지지 않는다.
    let mut engine = Engine::new(line(7, 6, &[4]));
    let mut state = engine.initial_state(1);
    state.provinces[2].controller = FactionId::new(2);
    state.divisions[0].strength = 5000;
    state.factions[0].reserve = PLENTY;
    steps(&mut engine, &mut state, 24);
    assert_eq!(state.divisions[0].supply, 0);
    assert_eq!(state.divisions[0].strength, 5000 - 24 * 20);
    assert_eq!(state.factions[0].reserve, PLENTY);
}

/// 예비 병력이 모자라면 번호가 작은 사단이 먼저 받고, 바닥나면 더는 채워지지 않는다. 증원은
/// 옮기기만 한다: 날이 바뀌는 틱의 앞뒤로 (사단의 병력 합 + 예비 병력)이 같다.
#[test]
fn a_short_reserve_goes_to_the_lower_number_first() {
    let mut engine = Engine::new(line(3, 3, &[0, 1, 2]));
    let mut state = engine.initial_state(1);
    for d in &mut state.divisions {
        d.strength = 5000;
    }
    // 하루치(1,000)의 한 번 반.
    state.factions[0].reserve = 1500;
    let total = |state: &State| {
        state.factions[0].reserve
            + state
                .divisions
                .iter()
                .map(|d| i64::from(d.strength))
                .sum::<i64>()
    };
    steps(&mut engine, &mut state, 23);
    let before = total(&state);
    engine.step(&mut state, &[]);
    assert_eq!(total(&state), before, "reinforcement made or lost strength");
    let strength: Vec<i32> = state.divisions.iter().map(|d| d.strength).collect();
    assert_eq!(strength, [6000, 5500, 5000]);
    assert_eq!(state.factions[0].reserve, 0);
    // 바닥난 뒤의 날에는 아무도 받지 못한다.
    steps(&mut engine, &mut state, 24);
    let strength: Vec<i32> = state.divisions.iter().map(|d| d.strength).collect();
    assert_eq!(strength, [6000, 5500, 5000]);
}

/// 날이 바뀌는 틱에 소멸한 사단은 되살아나지 않는다. 보급이 닿는 사단이 틱 24의 전투로
/// 소멸하게 한다(보급 0의 소모로 죽는 사단은 보급 조건만으로도 받지 못하므로, 그것으로는
/// "살아 있는 사단만 받는다"를 볼 수 없다).
#[test]
fn a_division_that_dies_on_the_day_stays_dead() {
    // 0(진영 1의 보병) - 1(진영 2의 보병, 사단 2) - 2(진영 2).
    let mut world = line(3, 1, &[0]);
    world.initial_divisions.push(InitialDivision {
        faction: FactionId::from_index(1),
        unit_type: UnitTypeId(0),
        name: "e".to_string(),
        location: ProvinceId(1),
        army: None,
    });
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    state.factions[1].reserve = PLENTY;
    steps(&mut engine, &mut state, 11);
    // 틱 12에 나선 사단 1(진영 1)이 틱 21부터 사단 2(진영 2)를 친다.
    let attack = Command {
        faction: FactionId::new(1).unwrap(),
        order: Order::Move {
            division: DivisionId(1),
            destination: ProvinceId(1),
        },
    };
    engine.step(&mut state, &[attack]);
    steps(&mut engine, &mut state, 11);
    let defender = state.division(DivisionId(2)).unwrap();
    assert_eq!(defender.supply, 1000);
    assert!(!defender.retreating && defender.role.is_some());
    // 틱 24의 병력 피해 한 번이면 소멸할 만큼만 남긴다.
    state.divisions[1].strength = 1;
    let result = engine.step(&mut state, &[]);
    assert_eq!(state.tick, 24);
    assert!(result.deaths.iter().any(|d| d.division == DivisionId(2)));
    assert!(state.division(DivisionId(2)).is_none());
    assert_eq!(state.factions[1].reserve, PLENTY, "the dead took strength");
}
