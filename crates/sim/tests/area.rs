//! 다음 틱의 미적용 입력과 권한, 예약 및 수정의 일관성.
#![allow(clippy::unwrap_used)]
use sim::testkit::{add_army, grid};
use sim::{
    ArmyId, Command, Engine, FactionId, Mission, Order, ProvinceId, RejectReason, State, Task, Wait,
};

fn p(index: usize) -> ProvinceId {
    ProvinceId::from_index(index)
}
fn cells(indices: &[usize]) -> Vec<ProvinceId> {
    indices.iter().copied().map(p).collect()
}
fn occupy(indices: &[usize]) -> Task {
    Task::Occupy(cells(indices))
}
fn cmd(order: Order) -> Command {
    Command {
        faction: FactionId::from_index(0),
        order,
    }
}
fn queue(id: u32, task: Task) -> Command {
    cmd(Order::Queue {
        army: ArmyId(id),
        task,
    })
}

// 같은 진영의 빈 군단 둘. 사단이 없어도 전선과 예약을 작성하고 보존할 수 있다.
fn fixture() -> (Engine, State) {
    let mut w = grid(10, 6, 2, 0);
    add_army(&mut w, 0, "A");
    add_army(&mut w, 0, "B");
    let mut e = Engine::new(w);
    let s = e.initial_state(1);
    (e, s)
}

fn accept(e: &mut Engine, s: &mut State, commands: &[Command]) {
    let out = e.step(s, commands);
    assert!(out.rejections.is_empty(), "{:?}", out.rejections);
    s.check(e.world()).unwrap();
}

#[test]
fn orders_use_only_current_control_and_fully_connected_fronts() {
    let (mut e, mut s) = fixture();
    let army = ArmyId(1);
    for cell in [0, 5, 60] {
        assert_eq!(
            e.validate(&s, &queue(1, Task::Front(p(cell)))),
            Err(RejectReason::InvalidLine)
        );
    }
    assert_eq!(
        e.validate(&s, &queue(1, occupy(&[60]))),
        Err(RejectReason::InvalidTarget)
    );
    accept(
        &mut e,
        &mut s,
        &[
            queue(1, Task::Front(p(34))),
            queue(1, Task::Destroy(p(5))),
            queue(1, occupy(&[59, 0, 59])),
            cmd(Order::Start { army }),
        ],
    );
    let a = &s.armies[0];
    assert_eq!(a.wait, Some(Wait::NoDivisions));
    assert_eq!(
        a.queue[0],
        Mission::Front((0..6).map(|i| (p(i * 10 + 4), p(i * 10 + 5))).collect())
    );
    assert!(matches!(&a.queue[1],Mission::Pocket(v) if v.len()==30));
    assert_eq!(a.queue[2], Mission::Occupy(cells(&[0, 59])));
    assert!(s.armies[1].queue.is_empty());
}

#[test]
fn persistent_tail_and_replacement_are_validated_before_mutation() {
    for last in [occupy(&[1, 5]), Task::Destroy(p(3))] {
        let (mut e, mut s) = fixture();
        let initial = [queue(1, Task::Destroy(p(9))), queue(1, last.clone())];
        let more = queue(1, Task::Front(p(4)));
        let edit = cmd(Order::Replace {
            army: ArmyId(1),
            index: 0,
            task: last,
        });
        for c in [&more, &edit] {
            assert_eq!(
                e.validate_pending(&s, c, initial.iter()),
                Err(RejectReason::Persistent)
            );
        }
        accept(&mut e, &mut s, &initial);
        let previous = s.armies.clone();
        let rejected = e.step(&mut s, &[edit, more]);
        assert_eq!(rejected.rejections.len(), 2);
        assert!(
            rejected
                .rejections
                .iter()
                .all(|r| r.reason == RejectReason::Persistent)
        );
        assert_eq!(s.armies, previous);
    }
}

#[test]
fn editing_a_reserved_area_and_erasing_it_preserves_the_head() {
    let (mut e, mut s) = fixture();
    let army = ArmyId(1);
    let edit = |v: &[usize]| {
        cmd(Order::Replace {
            army,
            index: 1,
            task: occupy(v),
        })
    };
    accept(
        &mut e,
        &mut s,
        &[
            queue(1, Task::Front(p(4))),
            queue(1, occupy(&[1])),
            edit(&[2, 3]),
        ],
    );
    assert_eq!(s.armies[0].queue[1], Mission::Occupy(cells(&[2, 3])));
    accept(&mut e, &mut s, &[edit(&[])]);
    assert!(matches!(s.armies[0].queue.as_slice(), [Mission::Front(_)]));
    assert_eq!(s.armies[0].wait, Some(Wait::Start));
}

#[test]
fn pause_shadow_observes_fifo_capacity_and_reset() {
    let (mut e, mut s) = fixture();
    let army = ArmyId(1);
    let mut commands: Vec<_> = (5..9).map(|i| queue(1, Task::Destroy(p(i)))).collect();
    for (i, c) in commands.iter().enumerate() {
        assert_eq!(e.validate_pending(&s, c, commands[..i].iter()), Ok(()));
    }
    assert_eq!(
        e.validate_pending(&s, &queue(1, occupy(&[9])), commands.iter()),
        Err(RejectReason::PlanFull)
    );
    let start = cmd(Order::Start { army });
    assert_eq!(e.validate_pending(&s, &start, commands.iter()), Ok(()));
    commands.push(cmd(Order::CancelOrders { army }));
    assert_eq!(
        e.validate_pending(&s, &start, commands.iter()),
        Err(RejectReason::NoObjective)
    );
    commands.push(queue(1, occupy(&[4, 5])));
    assert!(s.armies[0].queue.is_empty());
    accept(&mut e, &mut s, &commands);
    assert_eq!(s.armies[0].queue, [Mission::Occupy(cells(&[4, 5]))]);
}

#[test]
fn field_ids_are_authoritative_and_membership_cannot_form_cycles() {
    let (mut e, mut s) = fixture();
    let army = ArmyId(1);
    let field = ArmyId(3);
    let create = cmd(Order::CreateField { army });
    let attach = cmd(Order::AttachCorps {
        army: ArmyId(2),
        field: Some(field),
    });
    assert_eq!(
        e.validate_pending(&s, &attach, [&create].into_iter()),
        Err(RejectReason::InvalidFormation)
    );
    accept(&mut e, &mut s, std::slice::from_ref(&create));
    accept(
        &mut e,
        &mut s,
        &[
            attach.clone(),
            queue(3, Task::Front(p(14))),
            cmd(Order::AssignSector {
                army: field,
                province: p(14),
                corps: Some(army),
            }),
        ],
    );
    assert_eq!(s.armies[2].pins, [(p(14), army)]);
    assert_eq!(
        e.validate(
            &s,
            &cmd(Order::AttachCorps {
                army: field,
                field: Some(field)
            })
        ),
        Err(RejectReason::InvalidFormation)
    );
    assert_eq!(
        e.validate(
            &s,
            &cmd(Order::AttachCorps {
                army,
                field: Some(ArmyId(2))
            })
        ),
        Err(RejectReason::InvalidFormation)
    );
    let other = Command {
        faction: FactionId::from_index(1),
        order: Order::CancelOrders { army: field },
    };
    assert_eq!(e.validate(&s, &other), Err(RejectReason::NotYourArmy));
    accept(
        &mut e,
        &mut s,
        &[cmd(Order::AttachCorps { army, field: None })],
    );
    assert!(s.armies[2].pins.is_empty());
    accept(&mut e, &mut s, &[cmd(Order::DisbandField { army: field })]);
    assert!(s.armies[1].parent.is_none() && s.armies[2].dissolved);
    assert!(e.validate(&s, &attach).is_err());
    accept(&mut e, &mut s, &[create]);
    assert_eq!(s.armies.len(), 3);
    assert!(s.armies[2].queue.is_empty());
    assert_eq!(s.armies[0].parent, Some(field));
}
