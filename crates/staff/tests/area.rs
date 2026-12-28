//! 다음 틱의 미적용 입력과 권한, 예약 및 수정의 일관성.
#![allow(clippy::unwrap_used)]
mod common;

use common::table::{Command, Engine, State};
use sim::testkit::{add_army, grid};
use sim::{ArmyId, FactionId, ProvinceId};
use staff::objectives::Coast;
use staff::{Against, Mission, Order, Refusal, Task, Wait};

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
fn queue(id: u32, order_id: u64, task: Task) -> Command {
    cmd(Order::Queue {
        army: ArmyId(id),
        order_id,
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

fn destroy(i: usize) -> Task {
    Task::Destroy(p(i))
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
    // 바다와 지도 밖. 후방이나 적의 칸도 이어진 땅에 국경이 있으면 받는다.
    for cell in [60, usize::try_from(u32::MAX).unwrap()] {
        assert_eq!(
            e.validate(&s, &queue(1, 1, Task::Front(p(cell)))),
            Err(Refusal::InvalidLine)
        );
    }
    assert_eq!(
        e.validate(&s, &queue(1, 1, occupy(&[60]))),
        Err(Refusal::InvalidTarget)
    );
    let pocket = destroy(5);
    accept(
        &mut e,
        &mut s,
        &[
            queue(1, 1, Task::Front(p(30))),
            queue(1, 2, pocket),
            queue(1, 3, occupy(&[59, 0, 59])),
            cmd(Order::Start { army }),
        ],
    );
    let a = &s.armies[0];
    assert_eq!(a.wait, Some(Wait::NoDivisions));
    assert_eq!(
        a.queue[0],
        Mission::Front {
            against: Against::Everyone,
            edges: (0..6).map(|i| (p(i * 10 + 4), p(i * 10 + 5))).collect(),
            coast: Coast::default(),
        }
    );
    assert!(matches!(&a.queue[1],Mission::Mainland { area, .. } if area.len()==30));
    assert_eq!(a.queue[2], Mission::Occupy(cells(&[0, 59])));
    assert!(s.armies[1].queue.is_empty());
}

#[test]
fn persistent_tail_and_replacement_are_validated_before_mutation() {
    for sweep in [false, true] {
        let (mut e, mut s) = fixture();
        let last = if sweep { destroy(3) } else { occupy(&[1, 5]) };
        let initial = [queue(1, 1, destroy(9)), queue(1, 2, last.clone())];
        let more = queue(1, 3, Task::Front(p(4)));
        let edit = cmd(Order::Replace {
            army: ArmyId(1),
            order_id: 1,
            task: last,
        });
        for c in [&more, &edit] {
            assert_eq!(
                e.validate_pending(&s, c, initial.iter()),
                Err(Refusal::Persistent)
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
                .all(|r| r.reason == Refusal::Persistent)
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
            order_id: 2,
            task: occupy(v),
        })
    };
    accept(
        &mut e,
        &mut s,
        &[
            queue(1, 1, Task::Front(p(4))),
            queue(1, 2, occupy(&[1])),
            edit(&[2, 3]),
        ],
    );
    assert_eq!(s.armies[0].queue[1], Mission::Occupy(cells(&[2, 3])));
    accept(&mut e, &mut s, &[edit(&[])]);
    assert!(matches!(
        s.armies[0].queue.as_slice(),
        [Mission::Front { .. }]
    ));
    assert_eq!(s.armies[0].wait, Some(Wait::Start));
}

#[test]
fn pause_shadow_observes_fifo_capacity_and_reset() {
    let (mut e, mut s) = fixture();
    let army = ArmyId(1);
    let mut commands: Vec<_> = (1..)
        .zip(5..9)
        .map(|(order_id, i)| queue(1, order_id, destroy(i)))
        .collect();
    for (i, c) in commands.iter().enumerate() {
        assert_eq!(e.validate_pending(&s, c, commands[..i].iter()), Ok(()));
    }
    assert_eq!(
        e.validate_pending(&s, &queue(1, 5, occupy(&[9])), commands.iter()),
        Err(Refusal::PlanFull)
    );
    let start = cmd(Order::Start { army });
    assert_eq!(e.validate_pending(&s, &start, commands.iter()), Ok(()));
    commands.push(cmd(Order::Cancel { army }));
    assert_eq!(
        e.validate_pending(&s, &start, commands.iter()),
        Err(Refusal::NoObjective)
    );
    commands.push(queue(1, 5, occupy(&[4, 5])));
    assert!(s.armies[0].queue.is_empty());
    accept(&mut e, &mut s, &commands);
    assert_eq!(s.armies[0].queue, [Mission::Occupy(cells(&[4, 5]))]);
}

#[test]
fn field_ids_are_authoritative_and_membership_cannot_form_cycles() {
    let (mut e, mut s) = fixture();
    let army = ArmyId(1);
    let field = ArmyId(21);
    let create = cmd(Order::CreateField { army });
    let attach = cmd(Order::AttachCorps {
        army: ArmyId(2),
        field: Some(field),
    });
    assert_eq!(e.validate(&s, &attach), Err(Refusal::InvalidFormation));
    // 야전군의 번호는 참모가 붙이므로, 만든 틱에 바로 지시할 수 있다.
    assert_eq!(
        e.validate_pending(&s, &attach, [&create].into_iter()),
        Ok(())
    );
    accept(&mut e, &mut s, std::slice::from_ref(&create));
    accept(
        &mut e,
        &mut s,
        &[
            attach.clone(),
            queue(21, 1, Task::Front(p(14))),
            cmd(Order::AssignSector {
                army: field,
                province: p(14),
                corps: Some(army),
            }),
        ],
    );
    assert_eq!(s.armies[20].pins, [(p(14), army)]);
    assert_eq!(
        e.validate(
            &s,
            &cmd(Order::AttachCorps {
                army: field,
                field: Some(field)
            })
        ),
        Err(Refusal::InvalidFormation)
    );
    assert_eq!(
        e.validate(
            &s,
            &cmd(Order::AttachCorps {
                army,
                field: Some(ArmyId(2))
            })
        ),
        Err(Refusal::InvalidFormation)
    );
    let other = Command {
        faction: FactionId::from_index(1),
        order: Order::Cancel { army: field },
    };
    assert_eq!(e.validate(&s, &other), Err(Refusal::NotYourArmy));
    accept(
        &mut e,
        &mut s,
        &[cmd(Order::AttachCorps { army, field: None })],
    );
    assert!(s.armies[20].pins.is_empty());
    accept(&mut e, &mut s, &[cmd(Order::DisbandField { army: field })]);
    assert!(s.armies[1].parent.is_none() && s.armies[20].dissolved);
    assert!(e.validate(&s, &attach).is_err());
    accept(&mut e, &mut s, &[create]);
    assert_eq!(s.armies.iter().filter(|a| !a.dissolved).count(), 3);
    assert!(s.armies[20].queue.is_empty());
    assert_eq!(s.armies[0].parent, Some(field));
    // 재편성된 야전군이 이전 야전군의 늦은 편집을 받지 않아야 한다.
    assert_eq!(s.armies[20].last_order_id, 1);
    accept(&mut e, &mut s, &[queue(21, 2, Task::Front(p(14)))]);
    let stale = cmd(Order::Replace {
        army: field,
        order_id: 1,
        task: occupy(&[1]),
    });
    assert_eq!(e.validate(&s, &stale), Err(Refusal::StaleOrder));
}

#[test]
fn neither_clear_nor_a_rejected_append_retargets_a_pending_edit() {
    let (mut engine, mut state) = fixture();
    let army = ArmyId(1);
    let edit = |order_id| {
        cmd(Order::Replace {
            army,
            order_id,
            task: occupy(&[2]),
        })
    };
    let first = queue(1, 1, occupy(&[1]));
    let cancel = cmd(Order::Cancel { army });
    let other = queue(1, 2, occupy(&[1]));
    let pending = [first, cancel, other];
    assert_eq!(
        engine.validate_pending(&state, &edit(1), pending.iter()),
        Err(Refusal::StaleOrder)
    );
    assert_eq!(
        engine.validate_pending(&state, &edit(2), pending.iter()),
        Ok(())
    );
    accept(&mut engine, &mut state, &pending);
    state = state.reloaded();
    assert_eq!(state.armies[0].order_ids, [2]);
    let before = state.armies.clone();
    let result = engine.step(&mut state, &[edit(1), edit(0)]);
    assert_eq!(result.rejections.len(), 2);
    assert!(
        result
            .rejections
            .iter()
            .all(|r| r.reason == Refusal::StaleOrder)
    );
    assert_eq!(state.armies, before);

    // 같은 틱에 앞선 등록이 거부되면 후속의 낙관적 번호를 당겨서 다른 명령에 붙이지 않는다.
    let result = engine.step(
        &mut state,
        &[
            cmd(Order::Cancel { army }),
            queue(1, 3, Task::Front(p(60))),
            queue(1, 4, Task::Front(p(4))),
            edit(4),
        ],
    );
    let reasons: Vec<_> = result.rejections.iter().map(|r| r.reason).collect();
    assert_eq!(
        reasons,
        [
            Refusal::InvalidLine,
            Refusal::StaleOrder,
            Refusal::StaleOrder
        ]
    );
    assert_eq!(state.armies[0].last_order_id, 2);
    assert!(state.armies[0].queue.is_empty());
    accept(
        &mut engine,
        &mut state,
        &[queue(1, 3, occupy(&[3])), edit(3)],
    );
    assert_eq!(state.armies[0].queue, [Mission::Occupy(cells(&[2]))]);
}
