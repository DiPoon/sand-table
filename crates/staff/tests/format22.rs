//! 형식 22로 맡긴 계획도 읽는다. 23이 나오기 전의 참모가 실제로 낸 것으로 본다.
//!
//! `testdata/staff-22`의 둘은 유럽 지도(시드 7)에서 프랑스가 103틱까지 둔 판의 상태와 그때 맡긴 계획이고, 형식이 22이던 main
//! `f37bfd3c`의 참모가 썼다. 다시 만들 수 없는 자료라 `make reference`로 쓰지 않는다. `SIM_VERSION`을 올리면 서버가 그 판들의
//! 기록을 열지 않으므로, 22를 읽는 길(`codec.rs`의 `ALONE`)과 이 파일과 그 자료를 함께 지운다.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

mod common;

use common::{latest, worlds};
use sim::{ArmyId, Command, DivisionId, Engine, FactionId, State};
use staff::{Map, Mission, Plans, Staff};
use view::View;

const PLAN: &[u8] = include_bytes!("../../../testdata/staff-22/plan.bin");
const STATE: &[u8] = include_bytes!("../../../testdata/staff-22/state.bin");

#[test]
fn what_was_kept_in_format_22_goes_on() {
    assert_eq!(PLAN[4..8], 22_u32.to_le_bytes());
    let world = worlds::scenario("europe");
    let map = Map::of(&world);
    let france = world.factions.iter().position(|f| f.key == "france");
    let france = FactionId::from_index(france.unwrap());
    let mut state = State::decode(STATE).unwrap();
    let view = View::build(&world, &state, france);
    let plans = Plans::read(&map, france, PLAN).unwrap();
    let mut staff = Staff::restart(map, france, &view, &[], Some(&plans));

    // 야전군 하나가 군단 둘을 이끌고 섬멸하고, 다른 군단 하나가 전선을 맡는다.
    let field = staff.armies().find(|a| a.field).unwrap();
    assert!(field.running && matches!(field.queue[..], [Mission::Mainland { .. }]));
    let field = field.id;
    let children = staff.armies().filter(|a| a.parent == Some(field));
    assert!(children.map(|a| a.id).eq([8, 9].map(ArmyId)));
    let front = staff.armies().find(|a| a.id == ArmyId(10)).unwrap();
    assert!(front.running && matches!(front.queue[..], [Mission::Front { .. }]));

    // 함대는 넷이고 첫째가 바닷길을 지킨다. 넷째의 군함은 사단 여덟과 함께 건너려고 모이고 있다.
    let watches = staff.fleets().iter().map(|f| f.watch.is_some());
    assert!(watches.eq([true, false, false, false]));
    let [escort] = staff.escorts() else {
        panic!("{:?}", staff.escorts())
    };
    assert_eq!(escort.ships, [DivisionId(310)]);
    assert!(escort.troops.iter().copied().eq((81..=88).map(DivisionId)));
    assert!(!escort.sailing);
    assert!(staff.unguarded().is_empty());

    // 이어서 두면 모두 모여 떠난다.
    let mut engine = Engine::new(world.clone());
    let sails = (0..300).any(|_| {
        let command = |order| Command {
            faction: france,
            order,
        };
        let commands: Vec<_> = latest(staff.commands()).into_iter().map(command).collect();
        engine.step(&mut state, &commands);
        staff.observe(&View::build(&world, &state, france));
        staff.escorts().iter().any(|escort| escort.sailing)
    });
    assert!(sails);
    assert!(staff.armies().filter(|a| a.running).count() == 2);
}
