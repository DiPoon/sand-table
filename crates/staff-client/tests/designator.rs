//! 화면의 미리보기가 묻는 [`Designator`]: 바이트로 물은 답이 참모가 실제로 맡는 임무와 같은가.
#![allow(clippy::unwrap_used)]

use std::path::Path;

use prost::Message;
use proto::convert::static_data;
use proto::{pb, staff as wire};
use sim::{FactionId, ProvinceId, World};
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
    let mut bytes = vec![us.get()];
    bytes.extend(control.chain(factories));
    bytes.extend(wire::task_message(task).encode_to_vec());
    bytes
}

/// 유럽의 칸들에서 전선, 섬멸, 점령을 물은 답이, 같은 것을 명령받은 참모의 첫 임무와 같다. 참모가 거부하는
/// 곳에서는 답이 비어 있다.
#[test]
fn the_answer_is_what_the_staff_takes_on() {
    let world = world("europe");
    let map = Map::of(&world);
    let designator = Designator::new(&static_data(&world).encode_to_vec()).unwrap();
    let mut engine = sim::Engine::new(world.clone());
    let state = engine.initial_state(1);
    let (mut taken, mut refused, mut nations) = (0, 0, 0);
    for us in (0..world.factions.len()).map(FactionId::from_index) {
        let view = View::build(&world, &state, us);
        let army = view.armies[0].id;
        for (nth, p) in (0..world.provinces.len()).step_by(97).enumerate() {
            let p = ProvinceId::from_index(p);
            let task = match nth % 3 {
                0 => Task::Front(p),
                1 => Task::Destroy(p),
                _ => Task::Occupy(vec![ProvinceId(p.0.saturating_sub(1)), p, p]),
            };
            let answer = designator.designate(&question(&view, us, &task)).unwrap();
            // 앞의 명령이 남지 않게 물을 때마다 새 참모다.
            let mut staff = Staff::new(map.clone(), us);
            staff.observe(&view);
            let order = Order::Queue {
                army,
                order_id: 1,
                task,
            };
            if staff.order(&order).is_err() {
                assert!(answer.is_empty(), "{us:?} {order:?}");
                refused += 1;
                continue;
            }
            let plan = wire::plan_message(&mut staff);
            let army = plan.armies.iter().find(|a| a.id == army.0).unwrap();
            let mission = pb::Mission::decode(&answer[..]).unwrap();
            assert_eq!(Some(&mission), army.queue.first(), "{us:?} {order:?}");
            taken += 1;
            nations += mission.nations.len();
        }
    }
    assert!(
        taken > 150 && refused > 30 && nations > 30,
        "{taken} {refused} {nations}"
    );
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
        bytes.extend(vec![0; cells]);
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
