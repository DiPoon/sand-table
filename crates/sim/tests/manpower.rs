//! 인력과 장비(m2-plan.md §6.3, §6.4), 증원(§6.7), 돌파사단(§6.2). 병력은 인력과 장비에서 계산하고, 병력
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

/// 날이 바뀌는 틱에 인력이 0이 된 사단은 되살아나지 않는다. 보급이 닿는 사단이 틱 24의
/// 전투로 소멸하게 한다(보급 0의 소모로 죽는 사단은 보급 조건만으로도 받지 못하므로, 그것으로는
/// "살아 있는 사단만 받는다"를 볼 수 없다).
#[test]
fn a_division_that_dies_on_the_day_stays_dead() {
    use Kind::Infantry;
    let mut engine = Engine::new(battle_world(false, Infantry, &[Infantry]));
    let mut state = engine.initial_state(1);
    stock(&mut state, 1, PLENTY, [PLENTY; 3]);
    for _ in 0..20 {
        engine.step(&mut state, &[]);
    }
    // 틱 21부터 사단 2(1번 진영)가 사단 1(2번 진영)을 친다.
    let attack = sim::Command {
        faction: FactionId::new(1).unwrap(),
        order: sim::Order::Move {
            division: DivisionId(2),
            destination: ProvinceId(1),
        },
    };
    engine.step(&mut state, &[attack]);
    engine.step(&mut state, &[]);
    engine.step(&mut state, &[]);
    let defender = state.division(DivisionId(1)).unwrap();
    assert_eq!(defender.supply, 1000);
    assert!(!defender.retreating && defender.defense_role.is_some());
    // 틱 24의 병력 피해 한 번이면 소멸할 만큼만 남긴다.
    state.divisions[0].manpower = 1;
    let result = engine.step(&mut state, &[]);
    assert_eq!(state.tick, 24);
    assert!(result.deaths.iter().any(|d| d.division == DivisionId(1)));
    assert!(state.division(DivisionId(1)).is_none());
    assert_eq!(state.factions[1].manpower, PLENTY, "the dead took men");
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
        faction("a".to_string(), "A".to_string()),
        faction("b".to_string(), "B".to_string()),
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

/// 시드 1~40으로 한 판씩 친다. 첫 틱에 공격 측 사단마다 p1으로 가는 이동 명령을 내고, 그 뒤로는
/// 명령 없이 돌린다. 사단 1이 후퇴하거나 없어지면 꺾인 것이고, 공격 측 사단 가운데 경로가
/// 남은 사단이 없으면(조직력이 바닥나 멈추면) 끝이다. (꺾인 판 수, 끝난 틱의 합)을 돌려준다.
fn fight(hills: bool, defender: Kind, attackers: &[Kind]) -> (u32, u64) {
    let (mut broken, mut ticks) = (0, 0);
    for seed in 1..=40 {
        let mut engine = Engine::new(battle_world(hills, defender, attackers));
        let mut state = engine.initial_state(seed);
        let orders: Vec<sim::Command> = (2..2 + attackers.len())
            .map(|id| sim::Command {
                faction: FactionId::new(1).unwrap(),
                order: sim::Order::Move {
                    division: DivisionId(u32::try_from(id).unwrap()),
                    destination: ProvinceId(1),
                },
            })
            .collect();
        engine.step(&mut state, &orders);
        loop {
            let defender_broke = state.division(DivisionId(1)).is_none_or(|d| d.retreating);
            if defender_broke {
                broken += 1;
                break;
            }
            let attacking = state
                .divisions
                .iter()
                .any(|d| d.faction == FactionId::new(1).unwrap() && !d.path.is_empty());
            if !attacking {
                break;
            }
            assert!(state.tick < 1000, "the battle does not end");
            engine.step(&mut state, &[]);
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
    let mut world = line(2, 2, 0);
    world.unit_types.push(sim::testkit::breakthrough());
    world.initial_divisions[0].unit_type = UnitTypeId(1);
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    let order = sim::Command {
        faction: FactionId::new(1).unwrap(),
        order: sim::Order::Move {
            division: DivisionId(1),
            destination: ProvinceId(1),
        },
    };
    engine.step(&mut state, &[order]);
    while state.divisions[0].location == ProvinceId(0) {
        engine.step(&mut state, &[]);
    }
    assert_eq!(state.tick, 14);
}
