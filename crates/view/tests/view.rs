//! 뷰의 약속: 스냅샷 + 델타 = 뷰, 시야 밖은 보이지 않는다, 볼 수 없던 죽음은 드러나지 않는다.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

use std::path::Path;

use sim::testkit::{Script, grid};
use sim::{Death, DivisionId, Engine, FactionId, ProvinceId, UnitTypeId, World};
use view::{Delta, DivisionView, OwnDetails, ProvinceView, RemoveReason, View, sight};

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
        }),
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
    };
    let after = View {
        tick: 2,
        provinces,
        divisions: Vec::new(),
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
