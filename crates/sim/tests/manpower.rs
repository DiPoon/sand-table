//! 인력과 장비(m2-plan.md §6.3, §6.4)와 증원(§6.7). 병력은 인력과 장비에서 계산하고, 병력
//! 피해는 인력과 장비를 줄이고, 날이 바뀔 때 진영의 풀과 비축에서 채운다.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

use sim::testkit::{Script, edge, empty_world, faction, grid, province};
use sim::{DivisionId, Engine, FactionId, InitialDivision, ProvinceId, State, UnitTypeId, World};

/// 보병의 인력 정원(포인트)과 장비 정원(포인트, 번호 순: 포, 보병 화기, 전차).
const FULL_MANPOWER: i64 = 12_000_000;
const FULL_EQUIPMENT: [i64; 3] = [36_000, 1_200_000, 0];

/// 프로빈스 0-1-…-(n−1)이 한 줄로 놓인 세계. 앞의 `split`개는 진영 1, 나머지는 진영 2다.
/// 양 끝이 보급 허브이고, 진영 1의 보병 하나가 `at`에 선다.
fn line(n: usize, split: usize, at: u32) -> World {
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
    world.initial_divisions.push(InitialDivision {
        faction: FactionId::from_index(0),
        unit_type: UnitTypeId(0),
        name: "d".to_string(),
        location: ProvinceId(at),
        army: None,
    });
    world
}

/// 보급이 끊긴 사단 하나: 허브에서 160km 떨어진 곳에 서고, 뒤의 길이 적에게 끊긴다.
/// 한 틱을 돌리면 보급 0의 소모(병력 피해 20)를 받는다.
fn cut_off() -> (Engine, State) {
    let mut engine = Engine::new(line(7, 6, 4));
    let mut state = engine.initial_state(1);
    state.provinces[2].controller = FactionId::new(2);
    (engine, state)
}

/// 처음 사단은 정원대로 가득 차 있고, 병력은 최대 병력이다.
#[test]
fn divisions_start_full() {
    let mut engine = Engine::new(line(3, 3, 0));
    let state = engine.initial_state(1);
    let d = &state.divisions[0];
    assert_eq!(d.manpower, FULL_MANPOWER);
    assert_eq!(d.equipment, FULL_EQUIPMENT);
    assert_eq!(d.strength(engine.world()), 10_000);
}

/// 병력 피해 D는 인력을 `정원 × D / 최대 병력`, 장비를 그 750‰만큼 줄인다(§6.4의 식).
#[test]
fn damage_takes_manpower_and_equipment_by_the_formula() {
    let (mut engine, mut state) = cut_off();
    engine.step(&mut state, &[]);
    let d = &state.divisions[0];
    assert_eq!(d.supply, 0);
    // 인력: 12,000,000 × 20 / 10,000 = 24,000.
    assert_eq!(d.manpower, FULL_MANPOWER - 24_000);
    // 포: 36,000 × 20 × 750 / (10,000 × 1000) = 54. 보병 화기: 1,200,000 × 20 × 750 / 10^7 = 1,800.
    assert_eq!(d.equipment, [36_000 - 54, 1_200_000 - 1_800, 0]);
    assert_eq!(d.strength(engine.world()), 10_000 - 20);
}

/// 증원이 없으면 병력은 늘 "최대 병력 − 받은 피해"이고, 인력이 정한다: 격자의 판 내내 모든
/// 사단의 인력이 병력에 정확히 비례하고(병력 1 = 인력 1,200포인트), 장비가 정하는 병력은
/// 인력이 정하는 병력보다 작아지지 않는다.
#[test]
fn without_reinforcement_strength_follows_manpower_exactly() {
    let world = grid(12, 8, 3, 20);
    let mut script = Script::new(&world, 7);
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(42);
    let mut damaged = 0;
    for _ in 0..600 {
        let commands = script.commands(&state, 30);
        engine.step(&mut state, &commands);
        for d in &state.divisions {
            let strength = d.strength(engine.world());
            assert_eq!(d.manpower, i64::from(strength) * 1200, "{:?}", d.id);
            let have: i64 = [10, 1, 25]
                .iter()
                .zip(&d.equipment)
                .map(|(w, n)| w * n)
                .sum();
            let need = 10 * 36_000 + 1_200_000;
            assert!(10_000 * have / need >= i64::from(strength), "{:?}", d.id);
            damaged += usize::from(strength < 10_000);
        }
    }
    assert!(damaged > 0, "the run never hurt anybody");
}

/// 장비가 모자라면 장비가 병력을 정한다: 포가 하나도 없는 보병은 인력이 가득 차 있어도
/// 10,000 × 1,200,000 / (1,200,000 + 10 × 36,000) = 7,692다.
#[test]
fn missing_equipment_sets_the_strength() {
    let mut engine = Engine::new(line(3, 3, 0));
    let mut state = engine.initial_state(1);
    let world = engine.world();
    state.divisions[0].equipment[0] = 0;
    assert_eq!(state.divisions[0].strength(world), 7692);
    // 인력이 더 모자라면 인력이 정한다.
    state.divisions[0].manpower = FULL_MANPOWER / 2;
    assert_eq!(state.divisions[0].strength(world), 5000);
}

/// 인력이 0이 되면 소멸하고, 1포인트라도 남으면 병력이 0이어도 남는다(§6.4).
#[test]
fn a_division_dies_when_its_manpower_runs_out() {
    let (mut engine, mut state) = cut_off();
    state.divisions[0].manpower = 24_000; // 이번 틱의 소모와 꼭 같다
    let result = engine.step(&mut state, &[]);
    assert!(state.divisions.is_empty());
    assert_eq!(result.deaths.len(), 1);
    assert_eq!(result.deaths[0].division, DivisionId(1));

    let (mut engine, mut state) = cut_off();
    state.divisions[0].manpower = 24_001;
    let result = engine.step(&mut state, &[]);
    assert!(result.deaths.is_empty());
    let d = &state.divisions[0];
    assert_eq!(d.manpower, 1);
    assert_eq!(d.strength(engine.world()), 0);
}

/// 장비가 하나도 없어도 인력이 있으면 사단은 남는다. 병력은 0이다.
#[test]
fn a_division_without_equipment_stays() {
    let mut engine = Engine::new(line(3, 3, 0));
    let mut state = engine.initial_state(1);
    state.divisions[0].equipment = Vec::from([0, 0, 0]);
    for _ in 0..30 {
        let result = engine.step(&mut state, &[]);
        assert!(result.deaths.is_empty());
    }
    assert_eq!(state.divisions[0].manpower, FULL_MANPOWER);
    assert_eq!(state.divisions[0].strength(engine.world()), 0);
    assert_eq!(state.check(engine.world()), Ok(()));
}

/// 물러날 곳 없이 꺾인 사단은 인력이 남아 있어도 소멸한다(포위 섬멸, `Occupancy::kill`이 인력을
/// 0으로 만든다). 남은 진영의 사단이 그 프로빈스에 들어가 통제가 바뀌면, 점유 수가 맞게 빠진 것이다.
#[test]
fn a_surrounded_division_dies_with_men_left() {
    // 0(진영 1의 보병 둘) - 1(진영 2의 보병, 뒤가 없다).
    let mut world = line(2, 1, 0);
    world.initial_divisions.push(InitialDivision {
        faction: FactionId::from_index(0),
        unit_type: UnitTypeId(0),
        name: "e".to_string(),
        location: ProvinceId(0),
        army: None,
    });
    world.initial_divisions.push(InitialDivision {
        faction: FactionId::from_index(1),
        unit_type: UnitTypeId(0),
        name: "f".to_string(),
        location: ProvinceId(1),
        army: None,
    });
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(3);
    let attack = |id: u32| sim::Command {
        faction: FactionId::new(1).unwrap(),
        order: sim::Order::Move {
            division: DivisionId(id),
            destination: ProvinceId(1),
        },
    };
    engine.step(&mut state, &[attack(1), attack(2)]);
    let mut died_with = None;
    for _ in 0..100 {
        let before = state.division(DivisionId(3)).map(|d| d.manpower);
        let result = engine.step(&mut state, &[]);
        if result.deaths.iter().any(|d| d.division == DivisionId(3)) {
            died_with = before;
            break;
        }
    }
    let manpower = died_with.expect("the defender was not destroyed");
    // 한 틱의 피해로는 반을 넘게 잃지 않는다. 손실이 아니라 포위로 소멸한 것이다.
    assert!(
        manpower > FULL_MANPOWER / 2,
        "it died of losses, not of being surrounded"
    );
    for _ in 0..20 {
        engine.step(&mut state, &[]);
    }
    assert_eq!(state.provinces[1].controller, FactionId::new(1));
}

// ---- 증원(§6.7) ----

/// 넉넉한 풀과 비축(포인트). 보병 열 개를 몇 번 채우고도 남는다.
const PLENTY: i64 = 1_000_000_000;

/// §6.3의 예처럼 병력 피해 5,000을 받은 보병: 인력 6,000명, 보병 화기 750, 포 22.5.
fn half_strength(state: &mut State, index: usize) {
    let d = &mut state.divisions[index];
    d.manpower = 6_000_000;
    d.equipment = Vec::from([22_500, 750_000, 0]);
}

/// 진영 칸 `f`의 풀과 비축을 채운다.
fn stock(state: &mut State, f: usize, manpower: i64, stockpile: [i64; 3]) {
    state.factions[f].manpower = manpower;
    state.factions[f].stockpile = Vec::from(stockpile);
}

/// 날이 바뀌는 틱(24의 배수)에만 증원한다. 틱 0과 틱 1~23에는 없다.
#[test]
fn reinforcement_comes_once_a_day() {
    let mut engine = Engine::new(line(3, 3, 0));
    let mut state = engine.initial_state(1);
    half_strength(&mut state, 0);
    stock(&mut state, 0, PLENTY, [PLENTY; 3]);
    for tick in 1..=72 {
        engine.step(&mut state, &[]);
        let days = tick / 24;
        assert_eq!(
            state.divisions[0].manpower,
            6_000_000 + days * 1_200_000,
            "tick {tick}"
        );
    }
}

/// §6.7의 예: 반으로 줄어든 보병은 보급 100%에서 하루마다 인력 1,200명, 보병 화기 60, 포
/// 1.8을 받는다. 병력은 5,000 → 6,000 → 7,000 → 7,750 → 8,250 → 8,750 → 9,250 → 9,750 →
/// 10,000으로, 8일 만에 다 찬다. 3일째부터는 장비가 병력을 정한다.
#[test]
fn the_worked_example_fills_in_eight_days() {
    let mut engine = Engine::new(line(3, 3, 0));
    let mut state = engine.initial_state(1);
    half_strength(&mut state, 0);
    stock(&mut state, 0, PLENTY, [PLENTY; 3]);
    let mut by_day = Vec::from([state.divisions[0].strength(engine.world())]);
    for _ in 0..8 {
        for _ in 0..24 {
            engine.step(&mut state, &[]);
        }
        by_day.push(state.divisions[0].strength(engine.world()));
    }
    assert_eq!(
        by_day,
        [5000, 6000, 7000, 7750, 8250, 8750, 9250, 9750, 10_000]
    );
    // 첫날 받은 장비: 보병 화기 60개(60,000포인트), 포 1.8문(1,800포인트).
    let d = &state.divisions[0];
    assert_eq!(d.manpower, FULL_MANPOWER);
    assert_eq!(d.equipment, FULL_EQUIPMENT);
}

/// 보급이 0인 사단은 받지 못하고, 보급 50%인 사단은 절반 속도로 받는다.
#[test]
fn reinforcement_follows_supply() {
    // 허브(0)에서 160km: 보급 50%. 반대쪽 끝의 허브는 없앤다.
    let mut world = line(7, 7, 4);
    world.provinces[6].hub = false;
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    assert_eq!(state.divisions[0].supply, 500);
    half_strength(&mut state, 0);
    stock(&mut state, 0, PLENTY, [PLENTY; 3]);
    for _ in 0..24 {
        engine.step(&mut state, &[]);
    }
    let d = &state.divisions[0];
    assert_eq!(d.manpower, 6_000_000 + 600_000);
    assert_eq!(d.equipment, [22_500 + 900, 750_000 + 30_000, 0]);

    // 뒤의 길이 끊긴 사단: 보급 0이라 소모만 받고 채워지지 않는다.
    let (mut engine, mut state) = cut_off();
    half_strength(&mut state, 0);
    stock(&mut state, 0, PLENTY, [PLENTY; 3]);
    for _ in 0..24 {
        engine.step(&mut state, &[]);
    }
    let d = &state.divisions[0];
    assert_eq!(d.supply, 0);
    assert_eq!(d.manpower, 6_000_000 - 24 * 24_000);
    assert_eq!(state.factions[0].manpower, PLENTY);
}

/// 풀이나 비축이 모자라면 번호가 작은 사단이 먼저 받는다. 비축이 0인 장비는 채워지지 않는다.
/// 증원은 옮기기만 한다: 날이 바뀌는 틱의 앞뒤로 (사단의 인력 합 + 풀)과 장비 종류마다
/// (사단의 장비 합 + 비축)이 같다.
#[test]
fn a_short_pool_goes_to_the_lower_number_first() {
    let mut world = line(3, 3, 0);
    for at in [1, 2] {
        world.initial_divisions.push(InitialDivision {
            faction: FactionId::from_index(0),
            unit_type: UnitTypeId(0),
            name: "e".to_string(),
            location: ProvinceId(at),
            army: None,
        });
    }
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    for i in 0..3 {
        half_strength(&mut state, i);
    }
    // 하루치(1,200명)의 한 번 반만큼의 인력, 보병 화기는 넉넉히, 포는 없다.
    stock(&mut state, 0, 1_800_000, [0, PLENTY, 0]);
    let totals = |state: &State| {
        let mut sum = [state.factions[0].manpower, 0, 0, 0];
        for (k, n) in state.factions[0].stockpile.iter().enumerate() {
            sum[k + 1] += n;
        }
        for d in &state.divisions {
            sum[0] += d.manpower;
            for (k, n) in d.equipment.iter().enumerate() {
                sum[k + 1] += n;
            }
        }
        sum
    };
    for _ in 0..23 {
        engine.step(&mut state, &[]);
    }
    let before = totals(&state);
    engine.step(&mut state, &[]);
    assert_eq!(
        totals(&state),
        before,
        "reinforcement made or lost something"
    );

    let manpower: Vec<i64> = state.divisions.iter().map(|d| d.manpower).collect();
    assert_eq!(manpower, [7_200_000, 6_600_000, 6_000_000]);
    assert_eq!(state.factions[0].manpower, 0);
    for d in &state.divisions {
        assert_eq!(d.equipment[0], 22_500, "no artillery in store");
        assert_eq!(d.equipment[1], 810_000);
    }
}

/// 날이 바뀌는 틱에 인력이 0이 된 사단은 되살아나지 않는다.
#[test]
fn a_division_that_dies_on_the_day_stays_dead() {
    let (mut engine, mut state) = cut_off();
    stock(&mut state, 0, PLENTY, [PLENTY; 3]);
    for _ in 0..23 {
        engine.step(&mut state, &[]);
    }
    state.divisions[0].manpower = 24_000; // 틱 24의 소모와 꼭 같다
    let result = engine.step(&mut state, &[]);
    assert_eq!(state.tick, 24);
    assert_eq!(result.deaths.len(), 1);
    assert!(state.divisions.is_empty());
    assert_eq!(state.factions[0].manpower, PLENTY);
}
