//! 뷰의 약속: 스냅샷 + 델타 = 뷰, 시야 밖은 보이지 않는다, 볼 수 없던 죽음은 드러나지 않는다.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

use std::path::Path;

use sim::testkit::{Script, grid};
use sim::{
    ArmyId, Build, Claimant, Command, Death, DivisionId, Engine, FactionId, Halt, Membership,
    Mission, Order, ProvinceId, State, Task, UnitTypeId, World,
};
use view::{Delta, DivisionView, FactionView, OwnDetails, ProvinceView, RemoveReason, View, sight};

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
    let mut timed = grid(12, 8, 3, 20);
    timed.time_limit = Some(100_000);
    for world in [sample(), grid(12, 8, 3, 20), timed] {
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
        let mut saw_rail_change = false;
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
                saw_rail_change |= !delta.rails.is_empty();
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
        assert!(saw_rail_change, "{name}: no railway ever carried anything");
    }
}

/// 시설의 레벨은 모두에게 보이고, 재고와 분배와 스테이트와 장부와 철도의 흐름은 자기 것만
/// 보인다(economy.md §10). 시야 안이어도 그렇다.
#[test]
fn stocks_flows_and_books_are_only_for_the_owner() {
    let world = sample();
    let ids = factions(&world);
    let mut script = Script::new(&world, 7);
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(42);
    let (mut own_flow, mut own_stock, mut watched) = (false, false, false);
    for _ in 0..300 {
        let commands = script.commands(&state, 30);
        engine.step(&mut state, &commands);
        for &faction in &ids {
            let view = View::build(engine.world(), &state, faction);
            let book = &state.factions[faction.index()];
            assert_eq!(
                (view.faction.gathered, view.faction.repaired),
                (book.gathered, book.repaired)
            );
            for (seen, province) in view.provinces.iter().zip(&state.provinces) {
                assert_eq!((seen.hub, seen.factory), (province.hub, province.factory));
                let ours = province.controller == Some(faction);
                assert_eq!(
                    seen.own.map(|own| own.stock),
                    ours.then_some(province.stock)
                );
                own_stock |= ours && province.stock > 0;
                watched |= !ours && seen.visible && province.stock > 0;
            }
            for (seen, rail) in view.rails.iter().zip(&state.rails) {
                assert_eq!((seen.a, seen.b, seen.level), (rail.a, rail.b, rail.level));
                let ours = [rail.a, rail.b].map(|p| state.controller(p) == Some(faction));
                assert_eq!(seen.flow, (ours == [true; 2]).then_some(rail.flow));
                own_flow |= seen.flow.is_some_and(|flow| flow != 0);
            }
        }
    }
    assert!(
        own_flow && own_stock && watched,
        "the run showed too little"
    );
}

/// 접경에서 전선을 정하고, 그 너머의 적지 섬멸과 한 칸의 점령을 예약한다.
/// 홀수 군단만 개시해 실행 중과 대기 중을 모두 확인한다.
fn operations(world: &World, state: &State) -> Vec<Command> {
    let control: Vec<_> = state.provinces.iter().map(|p| p.controller).collect();
    let mut commands = Vec::new();
    for army in state.armies.iter().filter(|a| !a.dissolved) {
        let faction = army.faction;
        let edge = world
            .provinces
            .iter()
            .enumerate()
            .find_map(|(i, province)| {
                let p = ProvinceId::from_index(i);
                if state.controller(p) != Some(faction) {
                    return None;
                }
                province
                    .edges
                    .iter()
                    .map(|e| e.to)
                    .find(|&q| world.passable(q) && state.controller(q) != Some(faction))
                    .map(|q| (p, q))
            });
        let Some((front, target)) = edge else {
            continue;
        };
        let id = army.id;
        let start = id.0 % 2 == 1;
        let mut push = |order| commands.push(Command { faction, order });
        push(Order::CancelOrders { army: id });
        for (order_id, task) in (army.last_order_id + 1..).zip([
            Task::Front(front),
            Task::destroy(world, &control, faction, target).unwrap(),
            Task::Occupy(vec![target]),
        ]) {
            push(Order::Queue {
                army: id,
                order_id,
                task,
            });
        }
        if start {
            push(Order::Start { army: id });
        }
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
        let (mut saw_running, mut saw_waiting) = (false, false);
        for tick in 0..600 {
            let commands = if tick % 150 == 0 {
                operations(engine.world(), &state)
            } else {
                Vec::new()
            };
            let result = engine.step(&mut state, &commands);
            if tick % 150 == 0 {
                assert_eq!(result.rejections, [], "{name}: operations are accepted");
            }
            assert_eq!(state.check(engine.world()), Ok(()), "{name}: tick {tick}");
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
                for view in &current.armies {
                    let army = state.army(view.id).unwrap();
                    assert_eq!(view.field, army.field);
                    assert_eq!(view.dissolved, army.dissolved);
                    assert_eq!(view.parent, army.parent);
                    assert_eq!(view.destination, army.destination);
                    assert_eq!(view.pins, army.pins);
                    assert_eq!(view.sectors, army.sectors);
                    assert_eq!(view.sweep_lost, army.sweep_lost);
                    assert_eq!(view.queue, army.queue);
                    assert_eq!(view.running, army.running);
                    assert_eq!(view.wait, army.wait);
                    saw_running |= view.running && view.queue.len() > 1;
                    saw_waiting |= view.wait == Some(sim::Wait::Start);
                }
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
            saw_running && saw_waiting,
            "{name}: expected running and pending plans"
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

/// 야전군의 편성, 수동 지정과 실제 배정, 병력 소진과 해체를 소유 진영만 따라간다.
#[test]
fn field_sectors_and_orders_survive_losing_every_division() {
    let mut engine = Engine::new(sample());
    let mut state = engine.initial_state(1);
    let corps = state.armies[0].id;
    let us = state.armies[0].faction;
    let them = state.armies[1].faction;
    let mut client = View::build(engine.world(), &state, us);
    let enemy = View::build(engine.world(), &state, them);
    let command = |order| Command { faction: us, order };
    let result = engine.step(&mut state, &[command(Order::CreateField { army: corps })]);
    assert!(result.rejections.is_empty());
    let army = state.armies[0].parent.unwrap();
    let province = ProvinceId(4); // p05
    let orders = [
        Order::Queue {
            army,
            order_id: 1,
            task: Task::Front(province),
        },
        Order::AssignSector {
            army,
            province,
            corps: Some(corps),
        },
        Order::Start { army },
    ]
    .map(command);
    let result = engine.step(&mut state, &orders);
    assert!(result.rejections.is_empty());
    while state.tick < state.army(army).unwrap().ready_tick {
        engine.step(&mut state, &[]);
    }
    let update = |client: &mut View, engine: &Engine, state: &State| {
        let current = View::build(engine.world(), state, us);
        client.apply(&Delta::between(client, &current, &[]));
        assert_eq!(*client, current);
        let other = View::build(engine.world(), state, them);
        assert!(Delta::between(&enemy, &other, &[]).armies.is_empty());
        current.armies.into_iter().find(|a| a.id == army).unwrap()
    };
    let field = update(&mut client, &engine, &state);
    assert!(field.field && !field.dissolved && field.running);
    assert_eq!(field.pins, [(province, corps)]);
    assert!(field.sectors.contains(&(province, corps)));
    assert!(matches!(field.queue.as_slice(), [Mission::Front(_)]));
    assert_eq!(client.armies[0].parent, Some(army));

    state.divisions.retain(|d| d.faction != us);
    engine.step(&mut state, &[]);
    let empty = update(&mut client, &engine, &state);
    assert_eq!(empty.wait, Some(sim::Wait::NoDivisions));
    assert_eq!(empty.queue, field.queue);
    assert_eq!(empty.pins, field.pins);
    assert!(empty.sectors.is_empty());
    let result = engine.step(&mut state, &[command(Order::DisbandField { army })]);
    assert!(result.rejections.is_empty());
    let dissolved = update(&mut client, &engine, &state);
    assert!(dissolved.dissolved && dissolved.queue.is_empty());
    assert_eq!(client.armies[0].parent, None);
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
            waypoints: Vec::new(),
            progress: 0,
            supply: 0,
            shortage: None,
            received: 0,
            army: None,
            post: None,
            planning: 0,
            halt: None,
            entered_from: None,
        }),
    }
}

/// 나서지 못하는 까닭과 떠나온 칸은 자기 진영에만 보인다. 상대는 들어온 사단이 그 칸에 있다는
/// 것만 본다.
#[test]
fn only_the_owner_sees_who_waits_and_where_an_attacker_came_from() {
    let mut world = grid(4, 1, 2, 0);
    for (faction, at) in [(0, 1), (0, 1), (1, 2)] {
        sim::testkit::add_division(&mut world, faction, at, None);
    }
    let ids = factions(&world);
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    state.divisions[1].org = 0;
    let orders = [1, 2].map(|id| Command {
        faction: ids[0],
        order: Order::Move {
            division: DivisionId(id),
            destination: ProvinceId(2),
        },
    });
    let back = Command {
        faction: ids[1],
        order: Order::Move {
            division: DivisionId(3),
            destination: ProvinceId(1),
        },
    };
    engine.step(&mut state, &orders);
    engine.step(&mut state, &[back]);
    let halts = |view: &View| -> Vec<_> {
        let halt = |d: &DivisionView| d.own.as_ref().map(|o| o.halt);
        view.divisions.iter().map(halt).collect()
    };
    let own = View::build(engine.world(), &state, ids[0]);
    assert_eq!(
        halts(&own),
        [Some(None), Some(Some(Halt::Organization)), None]
    );
    let theirs = View::build(engine.world(), &state, ids[1]);
    assert_eq!(halts(&theirs), [None, None, Some(Some(Halt::Opposed))]);

    while !state.provinces[2].in_battle {
        assert!(state.tick < 20);
        engine.step(&mut state, &[]);
    }
    let attacker = |faction| {
        let view = View::build(engine.world(), &state, faction);
        assert!(view.provinces[2].in_battle && view.provinces[2].controller == Some(ids[1]));
        view.divisions[0].clone()
    };
    let seen = attacker(ids[0]);
    assert_eq!(seen.province, ProvinceId(2));
    assert_eq!(seen.own.unwrap().entered_from, Some(ProvinceId(1)));
    let seen = attacker(ids[1]);
    assert_eq!((seen.province, seen.own), (ProvinceId(2), None));
}

/// 지키던 쪽이 물러나고 공격하던 둘이 남은 틱에도, 그 둘에게 교전 중인 칸으로 보인다.
#[test]
fn a_province_taken_with_another_enemy_inside_is_in_battle() {
    let mut world = grid(3, 1, 3, 0);
    for (faction, at) in [(1, 1), (0, 0), (2, 2)] {
        sim::testkit::add_division(&mut world, faction, at, None);
    }
    let ids = factions(&world);
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    let march = [(ids[0], 2), (ids[2], 3)].map(|(faction, id)| Command {
        faction,
        order: Order::Move {
            division: DivisionId(id),
            destination: ProvinceId(1),
        },
    });
    engine.step(&mut state, &march);
    while state.divisions.iter().any(|d| d.location != ProvinceId(1)) {
        assert!(state.tick < 20);
        engine.step(&mut state, &[]);
    }
    state.divisions[0].org = 1;
    engine.step(&mut state, &[]);
    assert_ne!(state.controller(ProvinceId(1)), Some(ids[1]));
    for faction in [ids[0], ids[2]] {
        let view = View::build(engine.world(), &state, faction);
        assert!(view.provinces[1].in_battle, "{faction:?}");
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
            factory: 0,
            hub: 0,
            own: None,
        },
        ProvinceView {
            controller: FactionId::new(2),
            visible: false,
            in_battle: false,
            factory: 0,
            hub: 0,
            own: None,
        },
    ];
    let faction = FactionView {
        potential: 0,
        gathered: 0,
        repaired: 0,
        built: 0,
        mustered: 0,
        wasted: 0,
        works: Vec::new(),
        order: Vec::new(),
    };
    let before = View {
        tick: 1,
        rails: Vec::new(),
        provinces: provinces.clone(),
        divisions: vec![division(3, 1, 0, true), division(7, 2, 0, false)],
        armies: Vec::new(),
        faction: faction.clone(),
        scores: Vec::new(),
    };
    let after = View {
        tick: 2,
        rails: Vec::new(),
        provinces,
        divisions: Vec::new(),
        armies: Vec::new(),
        faction,
        scores: Vec::new(),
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

/// 짓고 만드는 일, 진행량, 차례는 자기 것만 보인다. 완공된 레벨은 모두에게 보인다. 짓다 만 철도는
/// 양 끝을 모두 가진 동안에만 보이고, 잃으면 뷰에서 사라진다.
#[test]
fn construction_is_private_until_it_is_done() {
    let mut world = grid(4, 1, 2, 0);
    for province in &mut world.provinces {
        (province.hub, province.factory) = (0, 0);
        for edge in &mut province.edges {
            edge.rail = None;
        }
    }
    world.provinces[0].hub = 1;
    let ids = factions(&world);
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    let order = |order| Command {
        faction: ids[0],
        order,
    };
    let p = ProvinceId;
    let orders = [
        Order::Build {
            facility: Build::Factory,
            provinces: vec![p(1)],
            level: 1,
        },
        Order::BuildRail {
            route: vec![p(0), p(1)],
            level: 1,
        },
        Order::Raise {
            at: p(0),
            unit_type: UnitTypeId(0),
            army: None,
            count: 1,
        },
        Order::Prioritize {
            who: Claimant::Rails,
            before: Some(Claimant::Fighting),
        },
    ]
    .map(order);
    let quiet = View::build(engine.world(), &state, ids[1]);
    assert!(engine.step(&mut state, &orders).rejections.is_empty());
    let ours = View::build(engine.world(), &state, ids[0]);
    assert_eq!((ours.faction.works.len(), ours.faction.order.len()), (3, 6));
    assert_eq!(ours.provinces[1].own.unwrap().factory_work, 30_000);
    assert_eq!((ours.rails[0].level, ours.rails[0].work), (0, Some(20_000)));
    let theirs = View::build(engine.world(), &state, ids[1]);
    let delta = Delta::between(&quiet, &theirs, &[]);
    assert!(delta.provinces.is_empty() && delta.rails.is_empty() && delta.armies.is_empty());
    assert!(delta.divisions.is_empty() && delta.faction.is_none());

    // 칸 1을 빼앗긴다.
    state.provinces[1].controller = Some(ids[1]);
    let mut client = ours.clone();
    let lost = View::build(engine.world(), &state, ids[0]);
    assert!(lost.rails.is_empty());
    client.apply(&Delta::between(&ours, &lost, &[]));
    assert_eq!(client, lost);
    // 상대가 양 끝을 다 가지면 이어 지을 수 있는 진행량이 보인다.
    state.provinces[0].controller = Some(ids[1]);
    let taken = View::build(engine.world(), &state, ids[1]);
    assert_eq!(taken.rails[0].work, Some(20_000));
    assert_eq!(taken.provinces[1].own.unwrap().factory_work, 30_000);
    // 완공된 레벨은 시야 밖에서도 보인다.
    state.rails[0].level = 1;
    state.provinces[1].factory = 2;
    let seen = View::build(engine.world(), &state, ids[0]);
    assert_eq!((seen.rails[0].level, seen.rails[0].work), (1, None));
    assert_eq!(seen.provinces[1].factory, 2);
}

/// 칸마다 거기서 받는 효율과, 한 칸 더 나가면 받을 효율이 함께 보인다. 뒤의 것이 0이면 회복이 닿는
/// 끝이다.
#[test]
fn the_edge_of_supply_is_in_the_view() {
    let mut world = grid(8, 1, 2, 0);
    for province in &mut world.provinces {
        province.hub = 0;
    }
    world.provinces[0].hub = 1;
    world.rules.economy.delivery = vec![1000, 600, 300];
    let first = factions(&world)[0];
    let mut engine = Engine::new(world);
    let state = engine.initial_state(1);
    let view = View::build(engine.world(), &state, first);
    let seen: Vec<_> = view.provinces[..4]
        .iter()
        .map(|p| p.own.map(|own| (own.delivery, own.beyond)).unwrap())
        .collect();
    assert_eq!(seen, [(1000, 600), (600, 300), (300, 0), (0, 0)]);
}

/// 상대는 사단의 소속이 바뀐 것도, 군단이 늘어난 것도 모른다.
#[test]
fn a_transfer_is_not_sent_to_the_other_faction() {
    let mut world = grid(2, 1, 2, 0);
    for (faction, at) in [(0, 0), (1, 1)] {
        sim::testkit::add_division(&mut world, faction, at, None);
    }
    let ids = factions(&world);
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    let views = |engine: &Engine, state: &State| {
        [ids[0], ids[1]].map(|f| View::build(engine.world(), state, f))
    };
    let before = views(&engine, &state);
    let transfer = Command {
        faction: ids[0],
        order: Order::Assign {
            divisions: vec![DivisionId(1)],
            to: Membership::New,
        },
    };
    assert!(engine.step(&mut state, &[transfer]).rejections.is_empty());
    let after = views(&engine, &state);
    let [ours, theirs] = [0, 1].map(|i| Delta::between(&before[i], &after[i], &[]));
    assert_eq!(ours.divisions.len(), 1);
    assert_eq!(
        ours.divisions[0].own.as_ref().unwrap().army,
        Some(ours.armies[0].id)
    );
    assert!(before[1].divisions.iter().any(|d| d.id == DivisionId(1)));
    assert!(theirs.divisions.is_empty() && theirs.armies.is_empty());
}

#[test]
fn the_other_factions_field_creation_cannot_be_inferred_from_our_view() {
    let mut world = grid(8, 2, 2, 0);
    let create = [0, 1].map(|index| Command {
        faction: FactionId::from_index(index),
        order: Order::CreateField {
            army: sim::testkit::add_army(&mut world, index, "corps"),
        },
    });
    let mut engine = Engine::new(world);
    for (ours, other) in [(0, 1), (1, 0)] {
        let player = create[ours].faction;
        let mut private = engine.initial_state(7);
        let mut control = private.clone();
        for commands in [&create[other], &create[ours]] {
            let out = engine.step(&mut private, std::slice::from_ref(commands));
            assert!(out.rejections.is_empty());
            let own = if commands.faction == player {
                std::slice::from_ref(commands)
            } else {
                &[]
            };
            engine.step(&mut control, own);
            private.check(engine.world()).unwrap();
            let view = View::build(engine.world(), &private, player);
            assert_eq!(view, View::build(engine.world(), &control, player));
        }
        let view = View::build(engine.world(), &private, player);
        assert_eq!(view.armies[1].name, "제1야전군");
        assert_eq!(view.armies[0].parent, Some(view.armies[1].id));
    }
}

/// 제한 시간이 있는 판에서는 진영마다의 집결량 합계가 모두에게 보인다. 그 밖의 것, 곧 상대의 재고와
/// 장부와 벌인 일은 무엇으로 바꿔도 내 뷰가 그대로다. 제한 시간이 없으면 합계도 없다.
#[test]
fn only_the_total_gathering_of_the_others_is_public() {
    let mut world = grid(4, 1, 2, 0);
    for (at, province) in world.provinces.iter_mut().enumerate() {
        (province.hub, province.factory) = (1, 1 + u8::try_from(at).unwrap());
    }
    let ids = factions(&world);
    for time_limit in [None, Some(100)] {
        world.time_limit = time_limit;
        let mut engine = Engine::new(world.clone());
        let mut state = engine.initial_state(1);
        engine.step(&mut state, &[]);
        let view = View::build(&world, &state, ids[0]);
        if time_limit.is_none() {
            assert!(view.scores.is_empty());
            continue;
        }
        assert_eq!(view.scores, state.gatherings(&world));
        assert_eq!(view.scores, View::build(&world, &state, ids[1]).scores);

        // 상대의 시설은 레벨이 공개다. 합계 말고는 아무것도 더 드러나지 않는다.
        let mut other = state.clone();
        let raise = Command {
            faction: ids[1],
            order: Order::Build {
                facility: Build::Factory,
                provinces: vec![ProvinceId(3)],
                level: 5,
            },
        };
        assert!(engine.step(&mut state, &[]).rejections.is_empty());
        assert!(engine.step(&mut other, &[raise]).rejections.is_empty());
        for province in &mut other.provinces {
            if province.controller == Some(ids[1]) {
                province.stock /= 3;
                province.load += 7;
                province.factory_work += 11;
                province.hub_work += 13;
            }
        }
        let book = &mut other.factions[ids[1].index()];
        assert_eq!(book.works.len(), 1);
        for amount in [
            &mut book.potential,
            &mut book.gathered,
            &mut book.repaired,
            &mut book.built,
            &mut book.mustered,
            &mut book.wasted,
        ] {
            *amount += 17;
        }
        book.lost += 1;
        assert_eq!(
            View::build(&world, &state, ids[0]),
            View::build(&world, &other, ids[0])
        );

        // 합계가 바뀐 틱에만 델타에 실린다.
        let before = View::build(&world, &state, ids[0]);
        assert_eq!(Delta::between(&before, &before, &[]).scores, None);
        state.provinces[3].factory -= 1;
        let after = View::build(&world, &state, ids[0]);
        let delta = Delta::between(&before, &after, &[]);
        assert_eq!(delta.scores.as_ref(), Some(&after.scores));
        assert!(before.scores[1] > after.scores[1] && before.scores[0] == after.scores[0]);
    }
}
