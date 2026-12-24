//! 화면의 미리보기가 묻는 [`Designator`]: 바이트로 물은 답이 참모가 실제로 맡는 임무와 같은가.
#![allow(clippy::unwrap_used)]

use std::path::Path;

use prost::Message;
use proto::convert::static_data;
use proto::{pb, staff as wire};
use sim::{FactionId, ProvinceId, State, World};
use staff::{Map, Order, Staff, Task};
use staff_client::Designator;
use view::View;

fn world(name: &str) -> World {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    data::load(&data, name).unwrap()
}

/// 물을 때 넣는 바이트.
fn question(view: &View, us: FactionId, task: &Task) -> Vec<u8> {
    let control = view.provinces.iter();
    let control = control.map(|p| p.controller.map_or(0, FactionId::get));
    let factories = view.provinces.iter().map(|p| p.factory);
    let hubs = view.provinces.iter().map(|p| p.hub);
    let mut bytes = vec![us.get()];
    bytes.extend(control.chain(factories).chain(hubs));
    bytes.extend(wire::task_message(task).encode_to_vec());
    bytes
}

/// 유럽의 전황 셋: 시작할 때, 한 나라가 항복해 그 땅이 이웃에게 넘어간 뒤, 싸움으로 땅과 공장이 뒤섞인 뒤.
fn grounds(world: &World) -> Vec<State> {
    let start = sim::Engine::new(world.clone()).initial_state(1);
    let key = |key: &str| {
        let at = world.factions.iter().position(|f| f.key == key).unwrap();
        FactionId::from_index(at)
    };
    let mut surrendered = start.clone();
    for p in &mut surrendered.provinces {
        if p.controller == Some(key("poland")) {
            p.controller = Some(key("germany"));
        }
    }
    let mut torn = start.clone();
    for (i, p) in torn.provinces.iter_mut().enumerate() {
        let Some(owner) = p.controller else { continue };
        let next = FactionId::from_index((owner.index() + i / 40) % world.factions.len());
        p.controller = match i % 11 {
            0 => Some(next),
            5 => None,
            _ => Some(owner),
        };
        if i % 3 == 0 {
            p.factory = 0;
        }
    }
    vec![start, surrendered, torn]
}

/// 유럽의 칸들에서 전선, 섬멸, 점령을 물은 답이, 같은 것을 명령받은 참모의 임무와 같다: 새 명령, 뒤에 붙인
/// 예약, 있던 명령의 수정. 참모가 거부하는 곳에서는 답이 비어 있다.
#[test]
fn the_answer_is_what_the_staff_takes_on() {
    let world = world("europe");
    let map = Map::of(&world);
    let designator = Designator::new(&static_data(&world).encode_to_vec()).unwrap();
    // 전황마다 [맡은 것, 거부한 것].
    let mut counts = [[0; 2]; 3];
    let mut kinds = std::collections::BTreeSet::new();
    for (ground, state) in grounds(&world).iter().enumerate() {
        // 나라는 전황마다 셋에 하나씩, 어긋나게 본다.
        let nations = (ground..world.factions.len()).step_by(3);
        for us in nations.map(FactionId::from_index) {
            let view = View::build(&world, state, us);
            let Some(army) = view.armies.first().map(|a| a.id) else {
                continue;
            };
            // 앞에 둘 전선. 섬에는 국경이 없으므로 참모가 맡는 칸을 찾는다.
            let own = (view.provinces.iter().enumerate())
                .filter(|(_, p)| p.controller == Some(us))
                .map(|(p, _)| ProvinceId::from_index(p));
            let ours = own.into_iter().find(|&p| {
                !(designator.designate(&question(&view, us, &Task::Front(p))))
                    .unwrap()
                    .is_empty()
            });
            let Some(own) = ours else {
                continue; // 국경이 없거나 땅을 모두 잃은 나라
            };
            for (nth, p) in (ground..world.provinces.len()).step_by(241).enumerate() {
                let p = ProvinceId::from_index(p);
                let task = match nth % 3 {
                    0 => Task::Front(p),
                    1 => Task::Destroy(p),
                    _ => Task::Occupy(vec![ProvinceId(p.0.saturating_sub(1)), p, p]),
                };
                let answer = designator.designate(&question(&view, us, &task)).unwrap();
                let first = Order::Queue {
                    army,
                    order_id: 1,
                    task: Task::Front(own),
                };
                let queue = |order_id| Order::Queue {
                    army,
                    order_id,
                    task: task.clone(),
                };
                let edit = Order::Replace {
                    army,
                    order_id: 1,
                    task: task.clone(),
                };
                // 있던 명령, 견줄 명령, 그 명령이 놓이는 자리.
                for (before, order, slot) in [
                    (None, queue(1), 0),
                    (Some(&first), queue(2), 1),
                    (Some(&first), edit, 0),
                ] {
                    // 앞의 명령이 남지 않게 물을 때마다 새 참모다.
                    let mut staff = Staff::new(map.clone(), us);
                    staff.observe(&view);
                    if let Some(before) = before {
                        staff.order(before).unwrap();
                    }
                    if staff.order(&order).is_err() {
                        assert!(answer.is_empty(), "{ground} {us:?} {order:?}");
                        counts[ground][1] += 1;
                        continue;
                    }
                    let plan = wire::plan_message(&mut staff);
                    let army = plan.armies.iter().find(|a| a.id == army.0).unwrap();
                    let mission = pb::Mission::decode(&answer[..]).unwrap();
                    assert_eq!(
                        Some(&mission),
                        army.queue.get(slot),
                        "{ground} {us:?} {order:?}"
                    );
                    counts[ground][0] += 1;
                    kinds.insert(mission.kind);
                }
            }
        }
    }
    assert!(
        counts
            .iter()
            .all(|[taken, refused]| *taken > 60 && *refused > 30),
        "{counts:?}"
    );
    // 전선, 점령, 소탕, 포위 지역, 본토가 모두 나왔다.
    assert_eq!(kinds.len(), 5, "{kinds:?}");
}

/// 길을 물을 때 넣는 바이트.
fn way(control: &[u8], us: u8, unit: u16, from: ProvinceId, to: ProvinceId) -> Vec<u8> {
    let mut bytes = vec![us, u8::try_from(unit).unwrap()];
    bytes.extend(from.0.to_le_bytes());
    bytes.extend(to.0.to_le_bytes());
    bytes.extend(control);
    bytes
}

fn cells(answer: &[u8]) -> Vec<ProvinceId> {
    let (cells, rest) = answer.as_chunks();
    assert!(rest.is_empty());
    cells
        .iter()
        .map(|&cell| ProvinceId(u32::from_le_bytes(cell)))
        .collect()
}

/// 유럽의 사단과 군함을 여기저기로 보낼 때, 미리 물은 길이 명령을 받은 참모가 정한 길과 같다. 거부하는 곳에서는 비어 있다.
#[test]
fn the_way_is_the_one_the_staff_takes() {
    let world = world("europe");
    let map = Map::of(&world);
    let designator = Designator::new(&static_data(&world).encode_to_vec()).unwrap();
    let state = sim::Engine::new(world.clone()).initial_state(1);
    // 걷기만 하는 길, 배를 타는 길, 군함의 길, 갈 수 없는 곳.
    let mut kinds = [0; 4];
    for us in (0..world.factions.len()).map(FactionId::from_index) {
        let view = View::build(&world, &state, us);
        let control = view.provinces.iter();
        let control: Vec<u8> = control
            .map(|p| p.controller.map_or(0, FactionId::get))
            .collect();
        for ship in [false, true] {
            let mut own = view.divisions.iter().filter(|d| d.faction == us);
            let d = own.find(|d| world.unit_type(d.unit_type).naval == ship);
            let Some(d) = d else { continue };
            for to in (us.index()..world.provinces.len()).step_by(149) {
                let to = ProvinceId::from_index(to);
                let bytes = way(&control, us.get(), d.unit_type.0, d.province, to);
                let answer = cells(&designator.route(&bytes).unwrap());
                let mut staff = Staff::new(map.clone(), us);
                staff.observe(&view);
                let order = Order::Move {
                    division: d.id,
                    destination: to,
                };
                let taken = staff.order(&order).is_ok();
                let known = staff.divisions().iter().find(|known| known.id == d.id);
                let path = known.unwrap().path.iter().copied();
                let path: Vec<_> = path.filter(|_| taken).collect();
                assert_eq!(answer, path, "{us:?} {:?} -> {to:?}", d.name);
                let sails = answer.iter().any(|&p| world.is_sea(p));
                kinds[match (ship, answer.is_empty(), sails) {
                    (_, true, _) => 3,
                    (true, ..) => 2,
                    (false, _, true) => 1,
                    _ => 0,
                }] += 1;
            }
        }
    }
    assert!(kinds.iter().all(|&n| n > 10), "{kinds:?}");
}

/// 다른 지도의 전황을 물으면 오류이고, 그 뒤로도 쓸 수 있다.
#[test]
fn a_way_on_another_map_is_an_error() {
    let world = world("sample");
    let designator = Designator::new(&static_data(&world).encode_to_vec()).unwrap();
    let control = vec![1; world.provinces.len()];
    let ask = |control: &[u8], us, unit, to| {
        designator.route(&way(control, us, unit, ProvinceId(0), ProvinceId(to)))
    };
    assert!(designator.route(&[]).is_err());
    assert!(designator.route(&[1, 0, 0]).is_err());
    assert!(ask(&control[1..], 1, 0, 1).is_err());
    assert!(ask(&control, 0, 0, 1).is_err(), "진영 없이");
    assert!(ask(&control, 1, 99, 1).is_err(), "없는 유닛 타입");
    assert!(ask(&control, 1, 0, 99).is_err(), "없는 칸");
    assert_eq!(cells(&ask(&control, 1, 0, 1).unwrap()), [ProvinceId(1)]);
}

/// 다른 지도의 전황이나 망가진 바이트는 오류이고, 뜻이 없는 지정은 빈 답이다. 그 뒤로도 쓸 수 있다.
#[test]
fn bytes_that_do_not_fit_are_errors() {
    let world = world("sample");
    let designator = Designator::new(&static_data(&world).encode_to_vec()).unwrap();
    assert!(Designator::new(b"nonsense").is_err());
    let cells = world.provinces.len();
    let ask = |us: u8, cells: usize, task: &[u8]| {
        let mut bytes = vec![us];
        bytes.extend(vec![1; cells]);
        bytes.extend(vec![0; 2 * cells]);
        bytes.extend(task);
        designator.designate(&bytes)
    };
    let sweep = task_bytes(&Task::Destroy(ProvinceId(0)));
    assert!(!ask(1, cells, &sweep).unwrap().is_empty());
    assert!(designator.designate(&[]).is_err());
    assert!(ask(1, cells / 3, &[]).is_err());
    assert!(ask(0, cells, &sweep).is_err(), "진영 없이");
    assert!(ask(1, cells, &[0xff]).is_err());
    assert!(ask(9, cells, &sweep).unwrap().is_empty(), "없는 진영");
    for task in [
        Task::Front(ProvinceId(99)),
        Task::Destroy(ProvinceId(99)),
        Task::Occupy(vec![]),
    ] {
        assert!(ask(1, cells, &task_bytes(&task)).unwrap().is_empty());
    }
    let two = pb::Task {
        kind: i32::from(pb::TaskKind::Front),
        provinces: vec![0, 1],
    };
    assert!(ask(1, cells, &two.encode_to_vec()).unwrap().is_empty());
    assert!(!ask(1, cells, &sweep).unwrap().is_empty());
}

fn task_bytes(task: &Task) -> Vec<u8> {
    wire::task_message(task).encode_to_vec()
}
