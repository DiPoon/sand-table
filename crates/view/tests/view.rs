//! 뷰의 약속: 스냅샷 + 델타 = 뷰, 시야 밖은 보이지 않는다, 볼 수 없던 죽음은 드러나지 않는다.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

use std::path::Path;

use sim::testkit::{Script, grid};
use sim::{
    Build, Command, CommanderId, Death, DivisionId, Engine, FactionId, Halt, Membership, Order,
    ProvinceId, State, UnitTypeId, World,
};
use view::{
    Delta, DivisionView, FactionView, OwnDetails, ProvinceView, RemoveReason, Stocked, View,
    Walked, sight,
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
        let (mut kept, mut finished) = (0, 0);
        let (mut walked, mut stocked) = (0, 0);
        for _ in 0..1500 {
            let mut commands = script.commands(engine.world(), &state, 30);
            commands.extend(script.sends(engine.world(), &state, 2));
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
                // 길은 처음 한 번만 보낸다.
                kept += delta.sends.iter().filter(|s| s.path.is_none()).count();
                finished += delta.finished_sends.len();
                walked += delta.walked.len();
                stocked += delta.stocked.len();
                // 숫자만 실리는 것은 자기 사단과 자기 칸뿐이다.
                let of = |id| state.division(id).unwrap().faction;
                assert!(delta.walked.iter().all(|w| of(w.division) == faction));
                let owner = |id| state.controller(id);
                assert!(delta.stocked.iter().all(|s| owner(s.id) == Some(faction)));
                assert!(delta.fits(&client[i]));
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
        assert!(kept > 100 && finished > 100, "{name}: {kept} {finished}");
        assert!(
            walked > 1000 && stocked > 1000,
            "{name}: {walked} {stocked}"
        );
    }
}

/// 칸 넷을 두 진영이 반씩 가진 판의 뷰. 사단 1은 진영 1(보는 쪽)의 것으로 칸 0에서 걷고, 사단 2는
/// 진영 2의 것으로 칸 2에 보인다.
fn walking() -> View {
    let mut world = grid(4, 1, 2, 0);
    sim::testkit::add_division(&mut world, 0, 0, None);
    sim::testkit::add_division(&mut world, 1, 2, None);
    let faction = factions(&world)[0];
    let mut engine = Engine::new(world);
    let state = engine.initial_state(1);
    let mut view = View::build(engine.world(), &state, faction);
    let mut enemy = division(2, 2, 2, false);
    enemy.strength = 9_000;
    view.divisions = vec![division(1, 1, 0, true), enemy];
    let own = view.divisions[0].own.as_mut().unwrap();
    (own.path, own.progress) = (vec![ProvinceId(1)], 4_000);
    view.provinces[0].own.as_mut().unwrap().stock = 5_000;
    view
}

/// `before`의 다음 틱에 `change`만 달라졌을 때의 델타. 얹으면 뒤의 뷰가 되는지도 본다.
fn after(before: &View, change: impl Fn(&mut View)) -> Delta {
    let mut after = before.clone();
    after.tick += 1;
    change(&mut after);
    let delta = Delta::between(before, &after, &[]);
    let mut client = before.clone();
    assert!(delta.fits(&client));
    client.apply(&delta);
    assert_eq!(client, after);
    delta
}

/// 진행도만 바뀐 자기 사단과 재고만 바뀐 자기 칸은 숫자로 싣는다. `u32`에 들지 않는 값은 레코드로 싣는다.
#[test]
fn only_progress_and_only_stock_go_as_numbers() {
    let before = walking();
    let most = i64::from(u32::MAX);
    for (value, fits) in [(0, true), (8_000, true), (most, true), (most + 1, false)] {
        let number = u32::try_from(value).ok();
        assert_eq!(number.is_some(), fits);

        let delta = after(&before, |v| {
            v.divisions[0].own.as_mut().unwrap().progress = value;
        });
        assert_eq!(delta.walked.first().map(|w| w.progress), number);
        assert_eq!(delta.divisions.len(), usize::from(!fits));
        assert!(delta.stocked.is_empty() && delta.provinces.is_empty());

        let delta = after(&before, |v| {
            v.provinces[0].own.as_mut().unwrap().stock = value;
        });
        assert_eq!(delta.stocked.first().map(|s| s.stock), number);
        assert_eq!(delta.provinces.len(), usize::from(!fits));
        assert!(delta.walked.is_empty() && delta.divisions.is_empty());
    }
    let same = after(&before, |_| {});
    assert!(same.walked.is_empty() && same.stocked.is_empty());
    assert!(same.divisions.is_empty() && same.provinces.is_empty());
}

/// 진행도나 재고와 함께 다른 것이 하나라도 바뀌었으면 레코드를 통째로 싣는다.
#[test]
fn anything_else_that_changed_brings_the_whole_record() {
    let before = walking();
    let of_division: [fn(&mut DivisionView); 6] = [
        |d| d.name.push('x'),
        |d| d.unit_type.0 += 1,
        |d| d.province.0 += 1,
        |d| d.strength -= 1,
        |d| d.org -= 1,
        |d| d.retreating = true,
    ];
    let of_own: [fn(&mut OwnDetails); 6] = [
        |own| own.path.push(ProvinceId(2)),
        |own| own.received += 1,
        |own| own.army = Some(sim::ArmyId(9)),
        |own| own.halt = Some(Halt::Opposed),
        |own| own.entered_from = Some(ProvinceId(3)),
        |own| own.raided = true,
    ];
    let whole = |number: usize, change: &dyn Fn(&mut DivisionView)| {
        let delta = after(&before, |v| {
            v.divisions[0].own.as_mut().unwrap().progress += 1;
            change(&mut v.divisions[0]);
        });
        assert!(delta.walked.is_empty(), "change {number}");
        assert_eq!(delta.divisions.len(), 1, "change {number}");
    };
    for (i, change) in of_division.iter().enumerate() {
        whole(i, change);
    }
    for (i, change) in of_own.iter().enumerate() {
        whole(10 + i, &|d| change(d.own.as_mut().unwrap()));
    }

    let of_province: [fn(&mut ProvinceView); 7] = [
        |p| p.visible = !p.visible,
        |p| p.in_battle = true,
        |p| p.factory += 1,
        |p| p.hub += 1,
        |p| p.controller = None,
        |p| p.own.as_mut().unwrap().factory_work += 1,
        |p| p.own.as_mut().unwrap().hub_work += 1,
    ];
    for (i, change) in of_province.iter().enumerate() {
        let delta = after(&before, |v| {
            v.provinces[0].own.as_mut().unwrap().stock += 1;
            change(&mut v.provinces[0]);
        });
        assert!(delta.stocked.is_empty(), "change {i}");
        assert_eq!(delta.provinces.len(), 1, "change {i}");
    }
}

/// 새로 보이거나 다시 보인 사단, 막 빼앗은 칸은 앞의 값이 없으므로 레코드로 싣는다. 잃은 칸도 그렇다.
#[test]
fn what_was_not_ours_before_comes_whole() {
    let whole = walking();
    let mut without = whole.clone();
    without.divisions.remove(0);
    without.provinces[0].own = None;
    for (before, after, divisions) in [(&without, &whole, 1), (&whole, &without, 0)] {
        let delta = Delta::between(before, after, &[]);
        assert!(delta.walked.is_empty() && delta.stocked.is_empty());
        assert_eq!(
            (delta.divisions.len(), delta.provinces.len()),
            (divisions, 1)
        );
        let mut client = before.clone();
        client.apply(&delta);
        assert_eq!(client, *after);
    }
}

/// 남의 사단이 걷고 남의 재고가 바뀐 것은, 시야 안이어도 델타의 어디에도 없다.
#[test]
fn walking_and_stocks_of_others_are_not_sent() {
    let mut world = grid(4, 1, 2, 0);
    for (faction, at) in [(0, 1), (1, 2)] {
        sim::testkit::add_division(&mut world, faction, at, None);
    }
    let ids = factions(&world);
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    state.divisions[1].path = [ProvinceId(3)].into();
    let views = |state: &State| [0, 1].map(|i| View::build(engine.world(), state, ids[i]));
    let before = views(&state);
    state.divisions[1].progress += 4_000;
    state.provinces[2].stock += 1_000;
    let after = views(&state);
    let [ours, theirs] = [0, 1].map(|i| Delta::between(&before[i], &after[i], &[]));
    assert_eq!(theirs.walked.len(), 1);
    assert_eq!(theirs.stocked.len(), 1);
    // 사단도 칸도 보이는데, 바뀐 것이 없다고 듣는다.
    assert!(before[0].division(DivisionId(2)).is_some() && before[0].provinces[2].visible);
    assert_eq!(before[0], after[0]);
    assert!(ours.walked.is_empty() && ours.stocked.is_empty());
    assert!(ours.divisions.is_empty() && ours.provinces.is_empty());
}

/// 와이어에서 받은 델타가 모르는 것이나 남의 것의 숫자를 실었으면 얹기 전에 걸러진다.
#[test]
fn numbers_of_what_is_not_ours_do_not_fit() {
    let view = walking();
    let nothing = Delta::between(&view, &view, &[]);
    let walked = |id| Delta {
        walked: vec![Walked {
            division: DivisionId(id),
            progress: 1,
        }],
        ..nothing.clone()
    };
    let stocked = |id| Delta {
        stocked: vec![Stocked {
            id: ProvinceId(id),
            stock: 1,
        }],
        ..nothing.clone()
    };
    assert!(nothing.fits(&view) && walked(1).fits(&view) && stocked(0).fits(&view));
    assert!(!walked(2).fits(&view), "남의 사단");
    assert!(!walked(3).fits(&view), "없는 사단");
    assert!(!stocked(2).fits(&view), "남의 칸");
    assert!(!stocked(4).fits(&view), "지도 밖의 칸");
}

/// 시설의 레벨은 모두에게 보이고, 재고와 보내기와 장부는 자기 것만 보인다(economy.md §10). 시야 안이어도
/// 그렇다.
#[test]
fn stocks_sends_and_books_are_only_for_the_owner() {
    let world = sample();
    let ids = factions(&world);
    let mut script = Script::new(&world, 7);
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(42);
    let (mut own_send, mut own_stock, mut watched) = (false, false, false);
    for _ in 0..300 {
        let mut commands = script.commands(engine.world(), &state, 30);
        commands.extend(script.sends(engine.world(), &state, 2));
        engine.step(&mut state, &commands);
        for &faction in &ids {
            let view = View::build(engine.world(), &state, faction);
            let book = &state.factions[faction.index()];
            assert_eq!(
                (view.faction.made, view.faction.repaired),
                (book.made, book.repaired)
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
            }
            assert_eq!(view.sends, state.sends[faction.index()].list);
            own_send |= view.sends.iter().any(|s| s.moved > 0);
        }
    }
    assert!(
        own_send && own_stock && watched,
        "the run showed too little"
    );
}

/// 군단을 새로 만들고, 소속과 군단장을 바꾸는 판에서도 스냅샷 + 델타 = 뷰가 군단까지 성립한다. 다른
/// 진영의 군단은 어떤 뷰에도 없고, 바뀌지 않은 군단은 델타에 실리지 않는다.
#[test]
fn corps_follow_snapshot_plus_deltas_and_stay_hidden() {
    for mut world in [sample(), grid(12, 8, 3, 20)] {
        world.commanders = sim::testkit::sample_commanders();
        let name = world.scenario.clone();
        let ids = factions(&world);
        let mut engine = Engine::new(world);
        let mut state = engine.initial_state(42);
        let mut client: Vec<View> = ids
            .iter()
            .map(|&f| View::build(engine.world(), &state, f))
            .collect();
        let mut last = client.clone();
        let (mut sent, mut quiet, mut dissolved) = (0, 0, 0);
        for tick in 0..200 {
            // 진영마다 다른 때에, 첫 사단으로 새 군단을 만들고 거기에 군단장을 앉힌다.
            let (f, step) = (tick / 5 % ids.len(), tick % 5);
            let own = |d: &&sim::Division| d.faction == ids[f];
            let first = state.divisions.iter().find(own).unwrap();
            let army = first
                .army
                .map(|id| id.since(state.army(id).unwrap().founded));
            let orders = match (step, army) {
                (0, _) if tick < 60 => vec![Order::Assign {
                    divisions: vec![first.id],
                    to: Membership::New,
                }],
                (2, Some(army)) => vec![Order::SetCommander {
                    army,
                    commander: CommanderId::new(1 + u16::try_from(tick % 2).unwrap()),
                }],
                // 해체하고, 어떤 때에는 같은 틱에 그 번호로 새 군단을 만든다.
                (3, Some(army)) if tick % 2 == 0 => vec![Order::DissolveCorps { army }],
                (4, Some(army)) if tick % 3 == 0 => {
                    let divisions = vec![first.id];
                    let to = Membership::New;
                    let again = Order::Assign { divisions, to };
                    vec![Order::DissolveCorps { army }, again]
                }
                _ => vec![],
            };
            let left = orders.iter().find_map(|o| match o {
                Order::DissolveCorps { army } => {
                    let known = last[f].armies.iter().find(|a| a.id == army.id);
                    known.map(|a| a.place)
                }
                _ => None,
            });
            let ours = orders.last().cloned().unwrap_or(Order::Surrender);
            let commands: Vec<_> = orders
                .into_iter()
                .map(|order| Command {
                    faction: ids[f],
                    order,
                })
                .collect();
            let result = engine.step(&mut state, &commands);
            assert_eq!(result.rejections, [], "{name}");
            assert_eq!(state.check(engine.world()), Ok(()), "{name}: tick {tick}");
            for (i, &faction) in ids.iter().enumerate() {
                let current = View::build(engine.world(), &state, faction);
                let own = state.armies.iter();
                let own = own.filter(|a| a.faction == faction && !a.vacant);
                let want: Vec<_> = own.map(|a| (a.id, a.name.clone(), a.commander)).collect();
                let seen = current.armies.iter();
                let seen: Vec<_> = seen.map(|a| (a.id, a.name.clone(), a.commander)).collect();
                assert_eq!(seen, want, "{name}: only its own corps");
                let places: Vec<_> = current.armies.iter().map(|a| a.place).collect();
                assert!(
                    places.first().is_none_or(|&p| p >= 1) && places.is_sorted_by(|a, b| a < b)
                );
                if let Order::Assign {
                    to: Membership::New,
                    ..
                } = &ours
                    && i == f
                {
                    let born = current
                        .armies
                        .iter()
                        .find(|a| a.founded == state.tick)
                        .unwrap();
                    let before = last[i].armies.iter().map(|a| a.place);
                    let before: Vec<_> = before.filter(|&p| Some(p) != left).collect();
                    let free = (1..).find(|p| !before.contains(p));
                    assert_eq!(Some(born.place), free, "{name}: the first that is free");
                }
                for d in current.divisions.iter().filter(|d| d.faction != faction) {
                    assert!(d.own.is_none());
                }
                let delta = Delta::between(&last[i], &current, &result.deaths);
                dissolved += delta.dissolved.len();
                if delta.armies.is_empty() && delta.dissolved.is_empty() {
                    quiet += 1;
                } else {
                    assert_eq!(i, f, "{name}: the others are not told");
                    sent += 1;
                }
                client[i].apply(&delta);
                assert_eq!(client[i], current, "{name}: tick {tick}");
                last[i] = current;
            }
        }
        assert!(sent > 20 && quiet > sent, "{name}: {sent}, {quiet}");
        assert!(dissolved > 2, "{name}: {dissolved}");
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
        let commands = script.commands(engine.world(), &state, 30);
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
            received: 0,
            army: None,
            halt: None,
            entered_from: None,
            raided: false,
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
        order: Order::March {
            division: DivisionId(id),
            path: vec![ProvinceId(2)],
            afresh: false,
        },
    });
    let back = Command {
        faction: ids[1],
        order: Order::March {
            division: DivisionId(3),
            path: vec![ProvinceId(1)],
            afresh: false,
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

/// 좁은 바다. 0과 1이 진영 0의 땅, 2~4가 바다, 5가 진영 1의 땅이다. 군함은 유닛 타입 1이다.
fn channel() -> World {
    let mut world = grid(6, 1, 2, 0);
    for province in &mut world.provinces {
        province.edges.clear();
        province.hub = 0;
        province.factory = 0;
    }
    world.provinces[0].edges.push(sim::testkit::edge(1));
    world.provinces[1].edges.push(sim::testkit::edge(0));
    for at in 2..5 {
        sim::testkit::flood(&mut world, at, &[at - 1, at + 1]);
    }
    sim::testkit::idle_factories(&mut world, &[0, 5]);
    world.unit_types.push(sim::testkit::warship());
    world
}

/// 바다도 한 칸까지만 보인다: 해안에서 앞바다가, 배에서 이웃한 바다와 해안이 보인다.
#[test]
fn the_sea_is_seen_one_cell_from_a_shore_or_a_ship() {
    let mut world = channel();
    for (faction, at) in [(0, 1), (0, 2), (1, 4)] {
        sim::testkit::add_division(&mut world, faction, at, None);
        world.initial_divisions.last_mut().unwrap().unit_type = UnitTypeId(u16::from(at != 1));
    }
    let ids = factions(&world);
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    let seen = |state: &State, f: usize| -> Vec<usize> {
        let view = View::build(engine.world(), state, ids[f]);
        (0..6).filter(|&i| view.provinces[i].visible).collect()
    };
    assert_eq!(seen(&state, 0), [0, 1, 2, 3]);
    assert_eq!(seen(&state, 1), [3, 4, 5]);
    state.divisions.remove(1);
    assert_eq!(seen(&state, 0), [0, 1, 2]);
}

/// 시야 밖의 군함과 배를 탄 사단은 있든 없든, 무엇을 하든 뷰와 델타와 거부 사유가 같다.
#[test]
fn what_sails_out_of_sight_leaves_no_trace() {
    let mut world = channel();
    sim::testkit::add_division(&mut world, 0, 1, None);
    world.provinces[1].hub = 1;
    let quiet = Engine::new(world.clone());
    // 앞바다(2)는 보이고 그 너머(3, 4)는 보이지 않는다.
    for (unit, at) in [(1, 3), (1, 4), (0, 3)] {
        sim::testkit::add_division(&mut world, 1, at, None);
        world.initial_divisions.last_mut().unwrap().unit_type = UnitTypeId(unit);
    }
    let ids = factions(&world);
    let mut engines = [quiet, Engine::new(world)];
    let mut states = [0, 1].map(|i| engines[i].initial_state(1));
    let order = |faction, order| Command { faction, order };
    let raise = Order::Raise {
        at: ProvinceId(1),
        unit_type: UnitTypeId(1),
        army: None,
        count: 1,
        by: None,
    };
    let across = Order::March {
        division: DivisionId(1),
        path: [2, 3, 4, 5].map(ProvinceId).to_vec(),
        afresh: false,
    };
    let patrol = |id, to| Order::March {
        division: DivisionId(id),
        path: vec![ProvinceId(to)],
        afresh: false,
    };
    let mut last: [Option<View>; 2] = [None, None];
    for tick in 0..12 {
        let mut reports = Vec::new();
        for i in 0..2 {
            let mut commands = Vec::new();
            if tick == 5 {
                commands.push(order(ids[0], raise.clone()));
                commands.push(order(ids[0], across.clone()));
            }
            if i == 1 && tick == 1 {
                commands.push(order(ids[1], patrol(2, 4)));
                commands.push(order(ids[1], patrol(3, 3)));
            }
            let state = &mut states[i];
            let result = engines[i].step(state, &commands);
            let view = View::build(engines[i].world(), state, ids[0]);
            let delta = last[i]
                .as_ref()
                .map(|before| Delta::between(before, &view, &result.deaths));
            let refused: Vec<_> = result.rejections.iter().map(|r| r.reason).collect();
            reports.push((delta, refused));
            last[i] = Some(view);
        }
        // 사단이 앞바다에 닿으면(틱 11) 그 너머가 보인다.
        if states[0].divisions[0].location == ProvinceId(1) {
            assert!(reports[0] == reports[1], "tick {tick}");
            assert!(last[0] == last[1], "tick {tick}");
        } else {
            assert!(last[0] != last[1], "바다 위에서도 보이지 않는다");
            return;
        }
    }
    panic!("바다로 나가지 않았다");
}

/// 바다에서 잃은 보급은 어디서 얼마나 잃었는지를 보이지 않는 칸이라도 안다. 누가, 몇 척이 쳤는지는 모르고, 그 칸이 보이게 되지도
/// 않는다. 친 쪽은 쳤다는 것만 안다.
#[test]
fn where_supplies_were_lost_is_known_and_not_to_whom() {
    let mut world = channel();
    // 5도 진영 0의 항구다. 진영 1은 땅이 없어도 군함은 있다.
    world.initial_control[5] = Some(FactionId::from_index(0));
    world.provinces.push(sim::testkit::province("home".into()));
    world.provinces[6].factory = 1;
    world.initial_control.push(Some(FactionId::from_index(1)));
    (world.provinces[1].hub, world.provinces[5].hub) = (1, 1);
    sim::testkit::add_division(&mut world, 1, 2, None);
    sim::testkit::add_division(&mut world, 1, 3, None);
    for ship in &mut world.initial_divisions {
        ship.unit_type = UnitTypeId(1);
    }
    let ids = factions(&world);
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(1);
    state.provinces[1].stock = 1000 * sim::PRODUCT;
    let send = Command {
        faction: ids[0],
        order: Order::Send {
            path: [1, 2, 3, 4, 5].map(ProvinceId).to_vec(),
            amount: 200 * sim::PRODUCT,
        },
    };
    let result = engine.step(&mut state, &[send]);
    assert_eq!(result.rejections, []);
    let sunk = &state.factions[0].sunk;
    let at: Vec<_> = sunk.iter().map(|loss| loss.at.0).collect();
    assert_eq!(at, [2, 3]);
    let ours = View::build(engine.world(), &state, ids[0]);
    // 2는 앞바다라 보이고 3은 보이지 않는다.
    assert!(ours.provinces[2].visible && !ours.provinces[3].visible);
    assert_eq!(ours.faction.sunk, *sunk);
    let shown: Vec<_> = ours.divisions.iter().map(|d| d.province).collect();
    assert_eq!(
        shown,
        [ProvinceId(2)],
        "보이지 않는 칸의 군함은 싣지 않는다"
    );
    // 보이지 않는 칸을 친 것이 몇 척이든, 누구든, 잃은 양이 같으면 뷰가 같다.
    let mut other = state.clone();
    let unseen = other.divisions.iter().position(|d| d.location.0 == 3);
    let mut more = other.divisions[unseen.unwrap()].clone();
    more.id = sim::DivisionId(77);
    (more.strength, more.org) = (1, 1);
    other.divisions[unseen.unwrap()].strength -= 100;
    other.divisions.push(more);
    assert!(View::build(engine.world(), &other, ids[0]) == ours);
    assert_eq!(ours.sends[0].lost, sunk[0].amount + sunk[1].amount);
    assert!(ours.divisions.iter().all(|d| d.own.is_none()));
    let theirs = View::build(engine.world(), &state, ids[1]);
    let raided = |d: &DivisionView| d.own.as_ref().map(|own| own.raided);
    let raided: Vec<_> = theirs.divisions.iter().map(raided).collect();
    assert_eq!(raided, [Some(true), Some(true)]);
    assert!(theirs.sends.is_empty() && theirs.faction.sunk.is_empty());
}

/// 보이지 않는 바다에서 내 보급을 친 것이 어느 나라인지는 새지 않는다: 친 나라만 다른 두 판에서 내 뷰가 내내 같다.
#[test]
fn who_sank_the_supplies_does_not_show() {
    let play = |raider: usize| {
        let mut world = channel();
        let (key, name) = ("third".to_owned(), "Third".to_owned());
        world.factions.push(sim::testkit::faction(key, name));
        world.initial_control[5] = Some(FactionId::from_index(0));
        // 6과 7은 진영 1과 2의 땅이고, 3에 선 군함만 임자가 다르다.
        for (home, owner) in [(6, 1), (7, 2)] {
            world
                .provinces
                .push(sim::testkit::province(format!("home{owner}")));
            world.provinces[home].factory = 1;
            world
                .initial_control
                .push(Some(FactionId::from_index(owner)));
        }
        (world.provinces[1].hub, world.provinces[5].hub) = (1, 1);
        sim::testkit::add_division(&mut world, raider, 3, None);
        world.initial_divisions.last_mut().unwrap().unit_type = UnitTypeId(1);
        let us = FactionId::from_index(0);
        let mut engine = Engine::new(world);
        let mut state = engine.initial_state(1);
        state.provinces[1].stock = 1000 * sim::PRODUCT;
        let send = Command {
            faction: us,
            order: Order::Send {
                path: [1, 2, 3, 4, 5].map(ProvinceId).to_vec(),
                amount: 900 * sim::PRODUCT,
            },
        };
        let mut views = Vec::new();
        for tick in 0..6 {
            let commands = if tick == 0 {
                vec![send.clone()]
            } else {
                vec![]
            };
            assert_eq!(engine.step(&mut state, &commands).rejections, []);
            views.push(View::build(engine.world(), &state, us));
        }
        views
    };
    let [first, second] = [play(1), play(2)];
    let lost = |view: &View| view.faction.sunk.iter().any(|l| l.at == ProvinceId(3));
    assert!(first.iter().any(lost));
    assert!(first.iter().all(|view| !view.provinces[3].visible));
    assert!(first == second);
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
    let march = [(ids[0], 2), (ids[2], 3)].map(|(faction, id)| {
        let to = ProvinceId(1);
        let order = sim::testkit::order_to(engine.world(), &state, DivisionId(id), to);
        Command {
            faction,
            order: order.expect("길이 있다"),
        }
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
        made: 0,
        repaired: 0,
        built: 0,
        mustered: 0,
        wasted: 0,
        works: Vec::new(),
        sunk: Vec::new(),
    };
    let before = View {
        tick: 1,
        rails: Vec::new(),
        provinces: provinces.clone(),
        divisions: vec![division(3, 1, 0, true), division(7, 2, 0, false)],
        armies: Vec::new(),
        sends: Vec::new(),
        faction: faction.clone(),
        scores: Vec::new(),
    };
    let after = View {
        tick: 2,
        rails: Vec::new(),
        provinces,
        divisions: Vec::new(),
        armies: Vec::new(),
        sends: Vec::new(),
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
    state.provinces[1].stock = 400 * sim::PRODUCT;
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
            by: None,
        },
        Order::BuildRail {
            route: vec![p(0), p(1)],
            level: 1,
            by: None,
        },
        Order::Raise {
            at: p(0),
            unit_type: UnitTypeId(0),
            army: None,
            count: 1,
            by: None,
        },
    ]
    .map(order);
    let quiet = View::build(engine.world(), &state, ids[1]);
    assert!(engine.step(&mut state, &orders).rejections.is_empty());
    let ours = View::build(engine.world(), &state, ids[0]);
    assert_eq!(ours.faction.works.len(), 3);
    assert_eq!(ours.provinces[1].own.unwrap().factory_work, 30_000);
    assert_eq!((ours.rails[0].level, ours.rails[0].work), (0, Some(20_000)));
    let theirs = View::build(engine.world(), &state, ids[1]);
    let delta = Delta::between(&quiet, &theirs, &[]);
    assert!(delta.provinces.is_empty() && delta.rails.is_empty() && delta.armies.is_empty());
    assert!(delta.divisions.is_empty() && delta.faction.is_none());
    assert!(delta.walked.is_empty() && delta.stocked.is_empty());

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

/// 상대가 군단을 만들었는지는 내 뷰의 어디에서도, 내가 만든 군단의 번호에서도 드러나지 않는다.
#[test]
fn the_corps_the_other_faction_founds_cannot_be_inferred_from_our_view() {
    let mut world = grid(8, 2, 2, 0);
    let found = [0, 1].map(|index: usize| {
        sim::testkit::add_army(&mut world, index, "corps");
        sim::testkit::add_division(&mut world, index, 7 * index, None);
        Command {
            faction: FactionId::from_index(index),
            order: Order::Assign {
                divisions: vec![DivisionId(u32::try_from(index).unwrap() + 1)],
                to: Membership::New,
            },
        }
    });
    let mut engine = Engine::new(world);
    for (ours, other) in [(0, 1), (1, 0)] {
        let player = found[ours].faction;
        let mut private = engine.initial_state(7);
        let mut control = private.clone();
        for command in [&found[other], &found[other], &found[ours]] {
            let out = engine.step(&mut private, std::slice::from_ref(command));
            assert!(out.rejections.is_empty());
            let own = if command.faction == player {
                std::slice::from_ref(command)
            } else {
                &[]
            };
            engine.step(&mut control, own);
            private.check(engine.world()).unwrap();
            let view = View::build(engine.world(), &private, player);
            assert_eq!(view, View::build(engine.world(), &control, player));
        }
        let view = View::build(engine.world(), &private, player);
        assert_eq!(view.armies[1].name, "제2군단");
        let own = view.divisions[0].own.as_ref().unwrap();
        assert_eq!(own.army, Some(view.armies[1].id));
    }
}

/// 제한 시간이 있는 판에서는 진영마다 가진 생산 시설의 생산량 합계가 모두에게 보인다. 그 밖의 것, 곧 상대의 재고와
/// 보내기와 장부와 벌인 일은 무엇으로 바꿔도 내 뷰가 그대로다. 제한 시간이 없으면 합계도 없다.
#[test]
fn only_the_total_output_of_the_others_is_public() {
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
        assert_eq!(view.scores, state.output(&world));
        assert_eq!(view.scores, View::build(&world, &state, ids[1]).scores);

        // 상대의 시설은 레벨이 공개다. 합계 말고는 아무것도 더 드러나지 않는다.
        let mut other = state.clone();
        let raise = Command {
            faction: ids[1],
            order: Order::Build {
                facility: Build::Factory,
                provinces: vec![ProvinceId(3)],
                level: 5,
                by: None,
            },
        };
        assert!(engine.step(&mut state, &[]).rejections.is_empty());
        assert!(engine.step(&mut other, &[raise]).rejections.is_empty());
        for province in &mut other.provinces {
            if province.controller == Some(ids[1]) {
                province.stock /= 3;
                province.factory_work += 11;
                province.hub_work += 13;
            }
        }
        let book = &mut other.factions[ids[1].index()];
        assert_eq!(book.works.len(), 1);
        for amount in [
            &mut book.potential,
            &mut book.made,
            &mut book.repaired,
            &mut book.built,
            &mut book.mustered,
            &mut book.wasted,
        ] {
            *amount += 17;
        }
        book.lost += 1;
        other.sends[ids[1].index()] = sim::Sends {
            last: 9,
            list: vec![sim::Send {
                id: sim::SendId(9),
                path: vec![ProvinceId(2), ProvinceId(3)],
                left: 500,
                moved: 20,
                lost: 0,
            }],
        };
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

/// 전체의 뷰에는 모든 나라의 사단과 모든 전투가 있고, 어느 나라의 것이든 속사정은 없다.
#[test]
fn the_whole_view_shows_every_division_and_nobodys_own() {
    let world = sample();
    let mut script = Script::new(&world, 7);
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(42);
    let (mut battles, mut hidden) = (0, false);
    for _ in 0..300 {
        let mut commands = script.commands(engine.world(), &state, 30);
        commands.extend(script.sends(engine.world(), &state, 2));
        engine.step(&mut state, &commands);
        // 바다에서 보급을 잃은 나라가 있어도 싣지 않는다.
        let mut raided = state.clone();
        for faction in &mut raided.factions {
            faction.sunk = vec![sim::Loss {
                at: ProvinceId(0),
                amount: 60,
            }];
        }
        assert_eq!(View::whole(&raided).faction.sunk, []);
        let whole = View::whole(&state);
        assert_eq!(whole.tick, state.tick);
        let seen: Vec<_> = whole
            .divisions
            .iter()
            .map(|d| (d.id, d.faction, d.province, d.strength, d.org))
            .collect();
        let there: Vec<_> = state
            .divisions
            .iter()
            .map(|d| (d.id, d.faction, d.location, d.strength, d.org))
            .collect();
        assert_eq!(seen, there);
        assert!(whole.divisions.iter().all(|d| d.own.is_none()));
        assert!(whole.provinces.iter().all(|p| p.visible && p.own.is_none()));
        let fights: Vec<bool> = whole.provinces.iter().map(|p| p.in_battle).collect();
        assert_eq!(fights, state.embattled());
        battles += fights.iter().filter(|&&f| f).count();
        assert!(whole.rails.iter().all(|r| r.work.is_none() && r.level > 0));
        assert!(whole.armies.is_empty() && whole.sends.is_empty() && whole.scores.is_empty());
        assert!(whole.faction.works.is_empty() && whole.faction.made == 0);
        // 한 나라의 눈으로는 다 보이지 않는 판에서 견줬다.
        for faction in factions(engine.world()) {
            let view = View::build(engine.world(), &state, faction);
            hidden |= view.divisions.len() < whole.divisions.len();
        }
    }
    assert!(battles > 0 && hidden);
}
