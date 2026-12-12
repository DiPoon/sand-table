//! 작성 중인 전황과 실제 상태의 경계. 격자 번호는 0부터 행 우선이다.
#![allow(clippy::unwrap_used)]

use sim::area::{attack_candidates, control_of, fill, projection};
use sim::testkit::{add_army, grid};
use sim::{
    ArmyId, Command, Engine, FactionId, FrontKind, Order, ProvinceId, RejectReason, State, Task,
    TerrainId,
};

fn p(index: usize) -> ProvinceId {
    ProvinceId::from_index(index)
}
fn cells(indices: &[usize]) -> Vec<ProvinceId> {
    indices.iter().copied().map(p).collect()
}
fn pencil(kind: FrontKind, line: &[usize]) -> Task {
    Task::Front {
        kind,
        provinces: cells(line),
    }
}
fn tracking(line: &[usize]) -> Task {
    pencil(FrontKind::Tracking, line)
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
fn pencil_requires_an_unambiguous_friendly_walk() {
    use RejectReason::{InvalidLine, NotFriendly, UnknownProvince};
    let (mut e, s) = fixture();
    for kind in [FrontKind::Tracking, FrontKind::Fixed] {
        for (line, expected) in [
            (vec![4, 14, 24], Ok(())),
            (vec![22, 12, 2], Ok(())),
            (vec![3], Ok(())),
            (vec![], Err(InvalidLine)),
            (vec![3, 14], Err(InvalidLine)),
            (vec![3, 4, 3], Err(InvalidLine)),
            (vec![6, 7], Err(NotFriendly)),
            (vec![4, 5, 15, 14], Err(NotFriendly)),
            (vec![60], Err(UnknownProvince)),
        ] {
            assert_eq!(
                e.validate(&s, &queue(1, pencil(kind, &line))),
                expected,
                "{line:?}"
            );
        }
    }
}

#[test]
fn every_selected_component_must_reach_its_own_front() {
    let (mut e, mut s) = fixture();
    assert_eq!(
        e.validate(&s, &queue(1, occupy(&[5]))),
        Err(RejectReason::NoObjective)
    );
    accept(
        &mut e,
        &mut s,
        &[queue(1, tracking(&[4, 14, 24])), queue(2, tracking(&[54]))],
    );
    assert!(s.armies[0].queue.is_empty());
    for invalid in [&[6][..], &[5, 7], &[5, 55], &[55]] {
        assert_eq!(
            e.validate(&s, &queue(1, occupy(invalid))),
            Err(RejectReason::OutOfReach)
        );
    }
    for invalid in [&[][..], &[4, 5]] {
        assert_eq!(
            e.validate(&s, &queue(1, occupy(invalid))),
            Err(RejectReason::InvalidTarget)
        );
    }
    accept(&mut e, &mut s, &[queue(1, occupy(&[26, 25, 5, 26]))]);
    assert_eq!(s.armies[0].queue, [occupy(&[5, 25, 26])]);
}

#[test]
fn projection_is_private_pure_and_uses_the_previous_stage_only() {
    let (mut e, mut s) = fixture();
    accept(
        &mut e,
        &mut s,
        &[
            queue(1, tracking(&[4, 14, 24, 34, 44])),
            queue(2, tracking(&[4, 14, 24, 34, 44])),
            queue(1, occupy(&[25, 26, 27])),
            queue(2, occupy(&[25, 26, 27, 28])),
        ],
    );
    let before = s.clone();
    let projected = projection(e.world(), &s, &s.armies[0]);
    assert_eq!(projected.control[27], Some(s.armies[0].faction));
    assert_eq!(projected.control[28], s.provinces[28].controller);
    let line = projected.front.unwrap();
    // 돌파 양쪽을 지키고 위아래의 영향 없는 두 구간도 남긴다.
    assert_eq!(line.current, cells(&[4, 14, 25, 26, 27, 34, 44]));
    assert_eq!(line.original, cells(&[4, 14, 24, 34, 44]));
    assert_eq!(
        e.validate(&s, &queue(1, tracking(&[28]))),
        Err(RejectReason::NotFriendly)
    );
    assert_eq!(e.validate(&s, &queue(1, Task::Rally(p(27)))), Ok(()));
    assert_eq!(s, before);
    accept(
        &mut e,
        &mut s,
        &[queue(1, tracking(&[26, 27])), queue(1, occupy(&[28]))],
    );
    let after = projection(e.world(), &s, &s.armies[0]);
    assert_eq!(after.front.unwrap().original, cells(&[26, 27]));
    assert_eq!(s.provinces, before.provinces);
}

#[test]
fn projected_fill_stays_a_pocket_even_if_the_encirclement_breaks() {
    let (mut e, mut s) = fixture();
    let f = s.armies[0].faction;
    let mut walls: Vec<_> = (25..30).chain(45..50).map(p).collect();
    accept(
        &mut e,
        &mut s,
        &[
            queue(1, tracking(&[24, 34, 44])),
            queue(1, Task::Occupy(walls.clone())),
        ],
    );
    let picture = projection(e.world(), &s, &s.armies[0]);
    let pocket = fill(e.world(), &picture.control, f, p(38));
    assert_eq!(pocket, (35..40).map(p).collect::<Vec<_>>());
    accept(&mut e, &mut s, &[queue(1, Task::Occupy(pocket.clone()))]);
    // 선행 목표를 달성한 뒤 포위망 한 칸이 다시 적지가 된 상태를 만든다.
    walls.remove(2);
    for cell in walls {
        s.provinces[cell.index()].controller = Some(f);
    }
    s.armies[0].queue.remove(0);
    s.armies[0].front = picture.front;
    let actual = control_of(&s);
    assert!(fill(e.world(), &actual, f, p(38)).len() > pocket.len());
    let again = projection(e.world(), &s, &s.armies[0]);
    assert_eq!(again.control[27], actual[27]);
    assert_eq!(s.armies[0].queue, [Task::Occupy(pocket.clone())]);
    assert!(
        attack_candidates(e.world(), &actual, &s.armies[0], &pocket)
            .0
            .iter()
            .all(|p| pocket.contains(p))
    );
}

#[test]
fn fill_crosses_borders_and_uncontrolled_land_but_stops_at_water_and_ours() {
    let mut w = grid(12, 1, 3, 0);
    let f = FactionId::from_index(0);
    w.initial_control[6] = None;
    let mut sea = w.terrains[0].clone();
    sea.passable = false;
    w.terrains.push(sea);
    w.provinces[10].terrain = TerrainId(1);
    for seed in [4, 6, 9] {
        assert_eq!(
            fill(&w, &w.initial_control, f, p(seed)),
            cells(&[4, 5, 6, 7, 8, 9])
        );
    }
    for seed in [0, 10, 12] {
        assert!(fill(&w, &w.initial_control, f, p(seed)).is_empty());
    }
}

#[test]
fn pencil_limit_does_not_truncate_large_targets() {
    let mut w = grid(4, 300, 2, 0);
    add_army(&mut w, 0, "A");
    let mut e = Engine::new(w);
    let mut s = e.initial_state(1);
    let line: Vec<_> = (0..300).map(|i| 4 * i + 1).collect();
    assert_eq!(
        e.validate(&s, &queue(1, tracking(&line))),
        Err(RejectReason::InvalidLine)
    );
    accept(&mut e, &mut s, &[queue(1, tracking(&[1]))]);
    let full = fill(e.world(), &control_of(&s), s.armies[0].faction, p(2));
    assert_eq!(full.len(), 600);
    accept(&mut e, &mut s, &[queue(1, Task::Occupy(full))]);
}

#[test]
fn fixed_front_allows_one_adjacent_action_and_never_projects_a_new_position() {
    let (mut e, mut s) = fixture();
    let fixed = queue(1, pencil(FrontKind::Fixed, &[4, 14, 24]));
    let first = queue(1, occupy(&[5, 6, 7]));
    let next = queue(1, occupy(&[25]));
    let pending = [fixed, first, queue(1, Task::Rally(p(4)))];
    assert_eq!(
        e.validate_pending(&s, &queue(1, occupy(&[6])), pending[..1].iter()),
        Err(RejectReason::OutOfReach)
    );
    assert_eq!(
        e.validate_pending(&s, &next, pending.iter()),
        Err(RejectReason::PlanFull)
    );
    accept(&mut e, &mut s, &pending);
    let picture = projection(e.world(), &s, &s.armies[0]);
    assert_eq!(picture.front, s.armies[0].front);
    assert_eq!(e.validate(&s, &next), Err(RejectReason::PlanFull));
    let rejected = e.step(&mut s, core::slice::from_ref(&next));
    assert_eq!(rejected.rejections.len(), 1);
    accept(&mut e, &mut s, &[queue(1, tracking(&[4, 14, 24])), next]);
}

#[test]
fn pause_shadow_has_the_same_capacity_and_reset_rules_as_the_tick() {
    let (mut e, mut s) = fixture();
    let mut commands = vec![queue(1, tracking(&[4]))];
    for i in 5..=8 {
        commands.push(queue(1, occupy(&[i])));
    }
    for (i, c) in commands.iter().enumerate() {
        assert_eq!(e.validate_pending(&s, c, commands[..i].iter()), Ok(()));
    }
    assert_eq!(
        e.validate_pending(&s, &queue(1, occupy(&[9])), commands.iter()),
        Err(RejectReason::PlanFull)
    );
    let start = cmd(Order::Start { army: ArmyId(1) });
    assert_eq!(e.validate_pending(&s, &start, commands.iter()), Ok(()));
    commands.push(cmd(Order::CancelOrders { army: ArmyId(1) }));
    assert_eq!(
        e.validate_pending(&s, &start, commands.iter()),
        Err(RejectReason::NoObjective)
    );
    assert_eq!(
        e.validate_pending(&s, &queue(1, tracking(&[5])), commands.iter()),
        Err(RejectReason::NotFriendly)
    );
    commands.push(queue(1, tracking(&[4])));
    commands.push(queue(1, occupy(&[5])));
    assert!(s.armies[0].front.is_none());
    accept(&mut e, &mut s, &commands);
    assert_eq!(s.armies[0].queue, [occupy(&[5])]);
    assert!(!s.armies[0].running);
}
