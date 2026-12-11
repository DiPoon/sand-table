//! 뷰의 약속: 스냅샷 + 델타 = 뷰, 시야 밖은 보이지 않는다, 볼 수 없던 죽음은 드러나지 않는다.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

use std::path::Path;

use sim::testkit::{Script, grid};
use sim::{
    ArmyId, Command, Death, DivisionId, Engine, Execution, FactionId, Mode, Order, ProvinceId,
    State, UnitTypeId, World,
};
use view::{
    Delta, DivisionView, FactionView, OwnDetails, ProvinceView, RemoveReason, View, sight, whole,
};

fn sample() -> World {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    data::load(&dir, "sample").unwrap()
}

fn factions(world: &World) -> Vec<FactionId> {
    (0..world.factions.len())
        .map(FactionId::from_index)
        .collect()
}

/// 처음 뷰에 델타를 차례로 적용하면, 모든 진영에서 모든 틱의 뷰와 같다.
#[test]
fn snapshot_plus_deltas_equals_the_view() {
    for world in [sample(), grid(12, 8, 3, 20)] {
        let name = world.scenario.clone();
        let ids = factions(&world);
        let mut script = Script::new(&world, 7);
        let mut engine = Engine::new(world);
        let mut state = engine.initial_state(42);
        let mut client: Vec<View> = ids
            .iter()
            .map(|&f| View::build(engine.world(), &state, f))
            .collect();
        let mut last = client.clone();
        let (mut saw_destroyed, mut saw_out_of_sight) = (false, false);
        let mut saw_reserves_change = false;
        for _ in 0..1500 {
            let commands = script.commands(&state, 30);
            let result = engine.step(&mut state, &commands);
            for (i, &faction) in ids.iter().enumerate() {
                let current = View::build(engine.world(), &state, faction);
                let delta = Delta::between(&last[i], &current, &result.deaths);
                for removed in &delta.removed {
                    match removed.reason {
                        RemoveReason::Destroyed => saw_destroyed = true,
                        RemoveReason::OutOfSight => saw_out_of_sight = true,
                    }
                }
                saw_reserves_change |= delta.faction.is_some();
                client[i].apply(&delta);
                assert_eq!(
                    client[i],
                    current,
                    "{name}: faction {} at tick {}",
                    faction.get(),
                    state.tick
                );
                last[i] = current;
            }
        }
        assert!(
            saw_destroyed && saw_out_of_sight,
            "{name}: the run did not show both reasons (destroyed {saw_destroyed}, \
             out of sight {saw_out_of_sight})"
        );
        // 샘플의 진영에는 풀과 비축이 있어 증원으로 준다. 격자의 진영에는 없다.
        assert_eq!(saw_reserves_change, name == "sample", "{name}");
    }
}

/// 인력과 장비의 수는 자기 사단에만, 풀과 비축은 자기 진영의 것만 실린다(m2-plan.md §8.1).
/// 수는 낱개다(포인트를 1000으로 나누어 내림).
#[test]
fn manpower_and_reserves_are_only_for_the_owner() {
    let world = sample();
    let ids = factions(&world);
    let mut script = Script::new(&world, 7);
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(42);
    let mut foreign_seen = 0;
    for _ in 0..300 {
        let commands = script.commands(&state, 30);
        engine.step(&mut state, &commands);
        for &faction in &ids {
            let view = View::build(engine.world(), &state, faction);
            let reserves = &state.factions[faction.index()];
            assert_eq!(view.faction.manpower, whole(reserves.manpower));
            let stockpile: Vec<i64> = reserves.stockpile.iter().map(|&n| whole(n)).collect();
            assert_eq!(view.faction.stockpile, stockpile);
            for d in &view.divisions {
                let real = state.division(d.id).unwrap();
                assert_eq!(d.strength, real.strength(engine.world()));
                match &d.own {
                    Some(own) => {
                        assert_eq!(d.faction, faction);
                        assert_eq!(own.manpower, whole(real.manpower));
                        let equipment: Vec<i64> =
                            real.equipment.iter().map(|&n| whole(n)).collect();
                        assert_eq!(own.equipment, equipment);
                    }
                    None => {
                        assert_ne!(d.faction, faction);
                        foreign_seen += 1;
                    }
                }
            }
        }
    }
    assert!(foreign_seen > 0, "no enemy was ever in sight");
}

/// 진영의 접촉 프로빈스(자기 것이고, 자기 것이 아닌 들어갈 수 있는 이웃이 있다)와 그 너머.
fn contact_and_beyond(
    world: &World,
    state: &State,
    faction: FactionId,
) -> (Vec<ProvinceId>, Vec<ProvinceId>) {
    let (mut contact, mut beyond) = (Vec::new(), Vec::new());
    for (i, province) in world.provinces.iter().enumerate() {
        let p = ProvinceId::from_index(i);
        if state.controller(p) != Some(faction) {
            continue;
        }
        let across: Vec<ProvinceId> = province
            .edges
            .iter()
            .map(|e| e.to)
            .filter(|&q| world.passable(q) && state.controller(q) != Some(faction))
            .collect();
        if !across.is_empty() {
            contact.push(p);
            beyond.extend(across);
        }
    }
    beyond.sort_unstable();
    beyond.dedup();
    (contact, beyond)
}

/// 군마다 전선과 공세선을 긋고 공세를 실행하는 명령. 군이 많은 세계에서도 짝이 맞게, 군 번호가
/// 홀수면 공세, 짝수면 전선 지키기다.
fn operations(world: &World, state: &State) -> Vec<Command> {
    let mut commands = Vec::new();
    for army in &state.armies {
        let (front, beyond) = contact_and_beyond(world, state, army.faction);
        let faction = army.faction;
        let order = |order| Command { faction, order };
        commands.push(order(Order::SetFrontLine {
            army: army.id,
            provinces: front,
        }));
        if !beyond.is_empty() {
            commands.push(order(Order::SetOffensiveLines {
                army: army.id,
                lines: vec![beyond.into_iter().take(3).collect()],
            }));
        }
        let executing = if army.id.0 % 2 == 1 {
            Execution::Offensive
        } else {
            Execution::Hold
        };
        commands.push(order(Order::SetExecution {
            army: army.id,
            executing,
            mode: Mode::Aggressive,
        }));
    }
    commands
}

/// 작전을 쓰는 판에서도 스냅샷 + 델타 = 뷰가 군까지 성립한다. 다른 진영의 군은 어떤 뷰에도
/// 없고, 바뀌지 않은 군은 델타에 실리지 않는다.
#[test]
fn armies_follow_snapshot_plus_deltas_and_stay_hidden() {
    for name in ["sample", "generated"] {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
        let world = data::load(&dir, name).unwrap();
        let ids = factions(&world);
        let mut engine = Engine::new(world);
        let mut state = engine.initial_state(42);
        let mut client: Vec<View> = ids
            .iter()
            .map(|&f| View::build(engine.world(), &state, f))
            .collect();
        let mut last = client.clone();
        let (mut sent, mut quiet) = (0, 0);
        for tick in 0..600 {
            let commands = if tick % 150 == 0 {
                operations(engine.world(), &state)
            } else {
                Vec::new()
            };
            let result = engine.step(&mut state, &commands);
            for (i, &faction) in ids.iter().enumerate() {
                let current = View::build(engine.world(), &state, faction);
                let own: Vec<ArmyId> = state
                    .armies
                    .iter()
                    .filter(|a| a.faction == faction)
                    .map(|a| a.id)
                    .collect();
                let seen: Vec<ArmyId> = current.armies.iter().map(|a| a.id).collect();
                assert_eq!(seen, own, "{name}: only its own armies");
                for d in current.divisions.iter().filter(|d| d.faction != faction) {
                    assert!(d.own.is_none());
                }
                let delta = Delta::between(&last[i], &current, &result.deaths);
                if delta.armies.is_empty() {
                    quiet += 1;
                } else {
                    sent += 1;
                }
                client[i].apply(&delta);
                assert_eq!(
                    client[i],
                    current,
                    "{name}: faction {} at tick {}",
                    faction.get(),
                    state.tick
                );
                last[i] = current;
            }
        }
        assert!(
            sent > 0 && quiet > sent,
            "{name}: army records sent {sent}, quiet {quiet}"
        );
        assert!(
            state
                .divisions
                .iter()
                .any(|d| d.planning > 0 || d.post.is_some()),
            "{name}: the run used no operations"
        );
    }
}

/// 다른 진영의 사단은 시야 안에서만 보이고, 보여도 경로·진행도·보급은 없다.
#[test]
fn fog_of_war() {
    let world = grid(12, 8, 3, 20);
    let ids = factions(&world);
    let mut script = Script::new(&world, 7);
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(42);
    let mut hidden = 0;
    for _ in 0..600 {
        let commands = script.commands(&state, 30);
        engine.step(&mut state, &commands);
        for &faction in &ids {
            let seen = sight::visible(engine.world(), &state, faction);
            let view = View::build(engine.world(), &state, faction);
            let mut foreign_seen = 0;
            for d in view.divisions.iter().filter(|d| d.faction != faction) {
                foreign_seen += 1;
                assert!(seen[d.province.index()], "tick {}", state.tick);
                assert_eq!(d.own, None, "tick {}", state.tick);
            }
            for d in view.divisions.iter().filter(|d| d.faction == faction) {
                assert!(d.own.is_some());
            }
            let foreign = state
                .divisions
                .iter()
                .filter(|d| d.faction != faction)
                .count();
            hidden += foreign - foreign_seen;
        }
    }
    assert!(
        hidden > 0,
        "nothing was ever hidden: the test does not reach the fog"
    );
}

fn division(id: u32, faction: u8, province: u32, own: bool) -> DivisionView {
    DivisionView {
        id: DivisionId(id),
        faction: FactionId::new(faction).unwrap(),
        unit_type: UnitTypeId(0),
        name: String::new(),
        province: ProvinceId(province),
        strength: 1,
        org: 1,
        retreating: false,
        own: own.then(|| OwnDetails {
            path: Vec::new(),
            progress: 0,
            supply: 0,
            army: None,
            post: None,
            planning: 0,
            manpower: 1,
            equipment: vec![1, 1, 1],
        }),
    }
}

fn no_reserves() -> FactionView {
    FactionView {
        manpower: 0,
        stockpile: vec![0, 0, 0],
    }
}

/// 같은 틱에 시야 밖으로 나가 죽은 적은 "시야에서 벗어남"으로 알린다. 죽은 곳만 본다.
#[test]
fn a_death_out_of_sight_is_not_revealed() {
    let (seen, hidden) = (ProvinceId(0), ProvinceId(1));
    let provinces = vec![
        ProvinceView {
            controller: FactionId::new(1),
            visible: true,
            in_battle: false,
        },
        ProvinceView {
            controller: FactionId::new(2),
            visible: false,
            in_battle: false,
        },
    ];
    let before = View {
        tick: 1,
        provinces: provinces.clone(),
        divisions: vec![division(3, 1, 0, true), division(7, 2, 0, false)],
        armies: Vec::new(),
        faction: no_reserves(),
    };
    let after = View {
        tick: 2,
        provinces,
        divisions: Vec::new(),
        armies: Vec::new(),
        faction: no_reserves(),
    };
    let death = |id, location| Death {
        division: DivisionId(id),
        location,
    };
    use RemoveReason::{Destroyed, OutOfSight};
    let cases = [
        ("both alive, out of sight", vec![], [OutOfSight, OutOfSight]),
        (
            "enemy died where it was seen",
            vec![death(7, seen)],
            [OutOfSight, Destroyed],
        ),
        (
            "enemy left sight and died there",
            vec![death(7, hidden)],
            [OutOfSight, OutOfSight],
        ),
        (
            "own division died out of sight",
            vec![death(3, hidden)],
            [Destroyed, OutOfSight],
        ),
    ];
    for (name, deaths, want) in cases {
        let delta = Delta::between(&before, &after, &deaths);
        let got: Vec<RemoveReason> = delta.removed.iter().map(|r| r.reason).collect();
        assert_eq!(got, want, "{name}");
    }
}
