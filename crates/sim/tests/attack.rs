//! 실제 이동과 점령으로 군단의 대기, 재개, 사단 배치와 목표 불변성을 확인한다.

use sim::testkit::{add_army, add_division, grid, sample_commanders};
use sim::{
    Army, ArmyId, Assignment, Command, CommanderId, DivisionId, Engine, FactionId, Front,
    FrontKind, Order, ProvinceId, RejectReason, State, Task, Wait, World, area,
};

const A: ArmyId = ArmyId(1);
const B: ArmyId = ArmyId(2);

fn p(id: u32) -> ProvinceId {
    ProvinceId(id)
}

fn cells(ids: &[u32]) -> Vec<ProvinceId> {
    ids.iter().copied().map(p).collect()
}

fn ours() -> FactionId {
    FactionId::from_index(0)
}

fn enemy() -> FactionId {
    FactionId::from_index(1)
}

fn front(kind: FrontKind, line: &[u32]) -> Task {
    Task::Front {
        kind,
        provinces: cells(line),
    }
}

fn occupy(targets: &[u32]) -> Task {
    Task::Occupy(cells(targets))
}

fn queue(army: ArmyId, task: Task) -> Command {
    Command {
        faction: ours(),
        order: Order::Queue { army, task },
    }
}

fn start(army: ArmyId) -> Command {
    Command {
        faction: ours(),
        order: Order::Start { army },
    }
}

fn direct(faction: FactionId, id: u32, to: u32) -> Command {
    Command {
        faction,
        order: Order::Move {
            division: DivisionId(id),
            destination: p(to),
        },
    }
}

/// 두 진영이 반씩 가진 평지다. 기본은 틱마다 한 칸, 군단 A에 지정한 수의 사단을 둔다.
fn field(width: usize, height: usize, troops: &[usize]) -> World {
    let mut world = grid(width, height, 2, 0);
    world.commanders = sample_commanders();
    world.rules.attrition = 0;
    world.unit_types[0].speed = 40;
    assert_eq!(add_army(&mut world, 0, "A"), A);
    for &at in troops {
        add_division(&mut world, 0, at, Some(A));
    }
    world
}

struct Game {
    engine: Engine,
    state: State,
}

impl Game {
    fn new(world: World) -> Self {
        let mut engine = Engine::new(world);
        let state = engine.initial_state(7);
        Self { engine, state }
    }

    fn step(&mut self, commands: &[Command]) {
        let result = self.engine.step(&mut self.state, commands);
        assert_eq!(result.rejections, [], "tick {}", self.state.tick);
        self.state
            .check(self.engine.world())
            .expect("틱 결과가 세계와 일치해야 한다");
    }

    fn idle(&mut self, n: usize) {
        for _ in 0..n {
            self.step(&[]);
        }
    }

    fn a(&self) -> &Army {
        &self.state.armies[0]
    }

    fn mine(&self, id: u32) -> bool {
        self.state.controller(p(id)) == Some(ours())
    }

    fn launch(&mut self, tasks: &[Task]) {
        let mut commands: Vec<_> = tasks.iter().cloned().map(|t| queue(A, t)).collect();
        commands.push(start(A));
        self.step(&commands);
    }
}

/// 실행 전 대기, 전달 지연, 예약 한도를 함께 검사한다. 뒤에 덧붙여도 앞 명령은
/// 정해진 틱에 출발한다. 전선 등록은 예약 한도를 쓰지 않는다.
#[test]
fn start_and_delay_apply_only_to_the_head() {
    let mut world = field(12, 1, &[5]);
    world.rules.operations.max_queued = 1;
    let mut game = Game::new(world);
    game.step(&[
        queue(A, front(FrontKind::Tracking, &[5])),
        queue(A, occupy(&[6])),
    ]);
    game.idle(80);
    assert_eq!(game.a().wait, Some(Wait::Start));
    assert!(!game.mine(6));
    game.step(&[start(A)]);
    let ready = game.state.tick + 4;
    game.step(&[queue(A, occupy(&[7]))]);
    assert_eq!(game.a().ready_tick, ready);
    let excess = queue(A, Task::Rally(p(0)));
    assert_eq!(
        game.engine.validate(&game.state, &excess),
        Err(RejectReason::PlanFull)
    );
    game.idle(2);
    assert!(!game.mine(6));
    game.idle(1);
    assert_eq!(game.state.tick, ready);
    assert!(game.mine(6) && !game.mine(7));
    assert_eq!(game.a().queue, [occupy(&[7])]);
    assert!(game.a().running);
    game.idle(1);
    assert!(game.mine(7) && !game.mine(8));
    assert!(game.a().queue.is_empty() && !game.a().running);
}

/// 점령 이후의 예상 전선, 그 다음 점령과 집결이 한 번의 실행으로 차례대로 이어진다.
#[test]
fn projected_front_registers_after_capture_and_persists_after_rally() {
    let mut game = Game::new(field(10, 1, &[4]));
    game.launch(&[
        front(FrontKind::Tracking, &[4]),
        occupy(&[6, 5, 5]),
        front(FrontKind::Tracking, &[6]),
        occupy(&[7]),
        Task::Rally(p(5)),
    ]);
    assert_eq!(game.a().queue[0], occupy(&[5, 6]));
    assert_eq!(game.a().front.as_ref().unwrap().kind, FrontKind::Tracking);
    assert!(game.mine(5) && !game.mine(6));
    game.idle(1);
    assert!(game.mine(6) && !game.mine(7));
    game.idle(1);
    let mut tracked = Front::new(FrontKind::Tracking, &[p(6)]);
    tracked.current = vec![p(7)];
    assert_eq!(game.a().front.as_ref(), Some(&tracked));
    assert!(game.mine(7) && !game.mine(8));
    game.idle(1);
    assert_eq!(game.state.divisions[0].assignment, Assignment::Rally);
    game.idle(1);
    assert_eq!(game.state.divisions[0].location, p(5));
    assert!(game.a().queue.is_empty() && !game.a().running);
    game.idle(2);
    assert_eq!(game.state.divisions[0].assignment, Assignment::Hold);
    assert_eq!(game.state.divisions[0].location, p(7));
    assert_eq!(game.a().front.as_ref(), Some(&tracked));
}

/// 도중에 예약 전선을 잃으면 원래 전선을 유지한다. 원래 전선과 후속 집결은
/// 그대로 두고, 다른 아군이 수복한 뒤에만 새 전선을 등록한다.
#[test]
fn lost_queued_front_waits_for_friendly_control() {
    let mut world = field(10, 1, &[4]);
    add_division(&mut world, 1, 5, None);
    add_division(&mut world, 0, 2, None);
    let mut game = Game::new(world);
    game.step(&[
        queue(A, front(FrontKind::Tracking, &[1])),
        queue(A, Task::Rally(p(0))),
        queue(A, front(FrontKind::Fixed, &[4])),
        queue(A, Task::Rally(p(3))),
        direct(enemy(), 2, 4),
    ]);
    game.idle(100);
    assert_eq!(game.a().wait, Some(Wait::FrontLost));
    assert_eq!(
        game.a().queue,
        [front(FrontKind::Fixed, &[4]), Task::Rally(p(3))]
    );
    assert_eq!(game.state.divisions[0].location, p(1));
    assert!(!game.mine(4));
    game.step(&[direct(enemy(), 2, 5), direct(ours(), 3, 4)]);
    game.idle(5);
    assert!(game.a().queue.is_empty());
    assert_eq!(game.a().front.as_ref().unwrap().kind, FrontKind::Fixed);
    assert_eq!(game.state.divisions[0].location, p(4));
}

/// 다른 군단의 일부 또는 전부 점령도 완료에 반영한다. 후발 사단은 이미 끝난 명령의
/// 경로를 버리고, 새로 생긴 경계 바깥을 공격하지 않는다.
#[test]
fn overlapping_objectives_share_actual_results() {
    let mut world = field(10, 1, &[0]);
    assert_eq!(add_army(&mut world, 0, "B"), B);
    add_division(&mut world, 0, 4, Some(B));
    let mut game = Game::new(world);
    let mut commands = Vec::new();
    for army in [A, B] {
        commands.extend([
            queue(army, front(FrontKind::Tracking, &[4])),
            queue(army, occupy(&[5, 6])),
            start(army),
        ]);
    }
    game.step(&commands);
    assert!(game.mine(5) && !game.mine(6));
    assert_eq!(game.a().queue, [occupy(&[5, 6])]);
    game.idle(1);
    assert!(
        game.state
            .armies
            .iter()
            .all(|a| a.queue.is_empty() && !a.running)
    );
    assert!(
        game.state
            .divisions
            .iter()
            .all(|d| d.post.is_none() && d.path.is_empty())
    );
    game.idle(10);
    assert!(game.mine(6) && !game.mine(7));
    for d in &game.state.divisions {
        assert_eq!(d.location, p(6));
        assert_eq!(d.assignment, Assignment::Hold);
    }
}

/// 전선에 잇닿은 좁고 긴 점령 목표만 따른다. 양쪽에 적을 남긴 채 돌파한 뒤의 전선에
/// 돌파로 양옆의 접경과 원래 담당하던 다른 구간이 함께 남는다.
#[test]
fn narrow_salient_keeps_its_flanks_without_widening_the_objective() {
    let mut game = Game::new(field(12, 3, &[17]));
    let targets = occupy(&[18, 19, 20, 21, 22]);
    game.launch(&[front(FrontKind::Tracking, &[5, 17, 29]), targets.clone()]);
    for _ in 0..4 {
        assert_eq!(game.a().queue, std::slice::from_ref(&targets));
        game.idle(1);
    }
    assert!(game.a().queue.is_empty());
    game.idle(50);
    assert_eq!(
        game.a().front.as_ref().unwrap().current,
        cells(&[5, 18, 19, 20, 21, 22, 29])
    );
    for x in 6..12 {
        assert!(!game.mine(x) && !game.mine(24 + x));
        assert_eq!(game.mine(12 + x), x != 11);
    }
}

/// 채우기는 명령을 만들 때 한 번만 한다. 포위가 풀려도 바깥 적지와 잃은 아군 땅을
/// 명령에 넣지 않는다.
#[test]
fn reopening_a_pocket_preserves_the_original_fill() {
    let mut world = field(12, 1, &[5]);
    world.initial_control[8] = Some(ours());
    add_division(&mut world, 1, 9, None);
    let mut game = Game::new(world);
    let targets = area::fill(
        game.engine.world(),
        &area::control_of(&game.state),
        ours(),
        p(6),
    );
    assert_eq!(targets, cells(&[6, 7]));
    game.step(&[
        queue(A, front(FrontKind::Tracking, &[5])),
        queue(A, Task::Occupy(targets.clone())),
        direct(enemy(), 2, 8),
    ]);
    assert!(!game.mine(8));
    assert_eq!(game.a().queue, [Task::Occupy(targets)]);
    game.step(&[start(A)]);
    game.idle(70);
    assert!(game.a().queue.is_empty());
    assert!(game.mine(6) && game.mine(7) && !game.mine(8) && !game.mine(9));
    assert!(game.state.divisions[0].attack_role.is_none());
}

/// 한 구간의 연결만 끊어지면 다른 구간은 계속한다. 그 뒤에는 후속 명령을 보존하며
/// 기다린다. 끊긴 땅을 임의로 수복하지 않고 다른 아군이 되찾으면 자동으로 재개한다.
#[test]
fn detached_component_waits_while_the_connected_subset_continues() {
    let mut world = field(6, 3, &[]);
    add_division(&mut world, 1, 3, None);
    add_division(&mut world, 0, 14, Some(A));
    add_division(&mut world, 0, 1, None);
    let mut game = Game::new(world);
    let targets = occupy(&[3, 15, 16]);
    let next = Task::Rally(p(0));
    game.step(&[
        queue(A, front(FrontKind::Tracking, &[2, 8, 14])),
        queue(A, targets.clone()),
        queue(A, next.clone()),
        start(A),
        direct(enemy(), 1, 2),
    ]);
    game.idle(1);
    assert_eq!(game.a().wait, Some(Wait::Partial));
    assert!(game.mine(16));
    game.idle(300);
    assert!(!game.mine(2) && !game.mine(3));
    assert_eq!(game.a().wait, Some(Wait::CutOff));
    assert_eq!(game.a().queue, [targets, next]);
    assert_eq!(game.state.divisions[1].assignment, Assignment::Hold);
    game.step(&[direct(enemy(), 1, 4), direct(ours(), 3, 2)]);
    game.idle(15);
    assert!(game.a().queue.is_empty());
    assert!(game.mine(2) && game.mine(3) && !game.mine(4));
    assert!(game.a().wait.is_none());
}

/// 사단이 사라져도 빈 집합의 '전원 도착'으로 오판하거나 명령을 버리지 않는다.
#[test]
fn an_empty_army_keeps_its_orders() {
    let mut game = Game::new(field(6, 1, &[]));
    game.launch(&[
        front(FrontKind::Tracking, &[2]),
        Task::Rally(p(0)),
        occupy(&[3]),
    ]);
    game.idle(100);
    assert_eq!(game.a().queue, [Task::Rally(p(0)), occupy(&[3])]);
    assert_eq!(game.a().wait, Some(Wait::NoDivisions));
    assert!(game.a().running && !game.mine(3));
}

/// 길이 있는 사단이 먼저 집결하되, 온 군단의 전선 유지가 중단되고 나머지도 도착해야
/// 명령이 끝난다. 연결이 복구되면 군단은 별도의 명령 없이 전선으로 돌아온다.
#[test]
fn partial_rally_suspends_the_whole_front_until_everyone_arrives() {
    let mut world = field(12, 1, &[1, 5]);
    world.initial_control[2] = Some(enemy());
    add_division(&mut world, 0, 1, None);
    let mut game = Game::new(world);
    game.step(&[
        queue(A, front(FrontKind::Fixed, &[4])),
        queue(A, Task::Rally(p(0))),
    ]);
    game.idle(50);
    assert_eq!(game.a().wait, Some(Wait::Partial));
    assert_eq!(game.state.divisions[0].location, p(0));
    assert_eq!(game.state.divisions[1].location, p(5));
    assert_eq!(game.state.divisions[1].assignment, Assignment::Idle);
    assert!(!game.mine(2));
    game.step(&[direct(ours(), 3, 2)]);
    game.idle(5);
    assert!(game.a().queue.is_empty());
    assert!(
        game.state.divisions[..2]
            .iter()
            .all(|d| d.location == p(0) && d.post.is_none())
    );
    game.idle(4);
    assert!(game.state.divisions[..2].iter().all(|d| d.location == p(4)));
}

/// 이동 단계 도중에 아군 땅을 빼앗기면 사단 번호가 앞서든 뒤서든 집결·유지 경로로
/// 그 칸을 공격하지 않는다. 경로가 복구되면 자동으로 다시 이동한다.
#[test]
fn captures_cannot_turn_automatic_travel_into_an_attack() {
    for enemy_first in [true, false] {
        for task in [Task::Rally(p(2)), front(FrontKind::Tracking, &[2])] {
            let mut world = field(4, 2, &[]);
            world.initial_control[2] = Some(ours());
            world.initial_control[5] = Some(enemy());
            if enemy_first {
                add_division(&mut world, 1, 5, None);
            }
            add_division(&mut world, 0, 0, Some(A));
            if !enemy_first {
                add_division(&mut world, 1, 5, None);
            }
            add_division(&mut world, 0, 0, None);
            // 아군은 두 틱마다 한 칸, 적은 한 틱에 한 칸. 적이 중간 칸을 먼저 끊는다.
            let mut fast = world.unit_types[0].clone();
            fast.key = "fast".to_string();
            world.unit_types[0].speed = 20;
            world.unit_types.push(fast);
            let hostile = if enemy_first { 1 } else { 2 };
            world.initial_divisions[usize::try_from(hostile - 1).unwrap()].unit_type =
                sim::UnitTypeId(1);
            let mut game = Game::new(world);
            game.step(&[queue(A, task), direct(enemy(), hostile, 1)]);
            assert!(!game.mine(1));
            assert!(!game.state.provinces[1].in_battle);
            assert!(
                game.state
                    .divisions
                    .iter()
                    .all(|d| d.attack_role.is_none() && d.defense_role.is_none())
            );
            game.idle(30);
            assert_eq!(game.a().wait, Some(Wait::NoPath));
            assert!(!game.mine(1));
            game.step(&[direct(enemy(), hostile, 5), direct(ours(), 3, 1)]);
            game.idle(7);
            let d = game
                .state
                .divisions
                .iter()
                .find(|d| d.army == Some(A))
                .unwrap();
            assert_eq!(d.location, p(2));
            assert!(game.a().queue.is_empty() && game.a().wait.is_none());
        }
    }
}

/// 먼저 움직인 적이 담당 전선의 유일한 출발 칸을 차지하면 다른 아군 땅에서 곧바로
/// 목표를 칠 수 있더라도 진입하지 않는다.
#[test]
fn losing_the_last_contact_before_movement_invalidates_the_attack() {
    let mut world = field(6, 2, &[]);
    world.initial_control[1] = Some(enemy());
    world.initial_control[9] = Some(ours());
    add_division(&mut world, 1, 1, None);
    add_division(&mut world, 0, 9, Some(A));
    let mut game = Game::new(world);
    game.step(&[
        queue(A, front(FrontKind::Tracking, &[2])),
        queue(A, occupy(&[3])),
        start(A),
        direct(enemy(), 1, 2),
    ]);
    assert!(!game.mine(2) && !game.mine(3));
    game.idle(20);
    assert_eq!(game.a().wait, Some(Wait::CutOff));
    assert!(!game.mine(3));
}

/// 전황 변화로 원래 한 줄이 세 구간으로 나뉘었다. 사단 셋은 긴 가운데 구간에
/// 쏠리지 않고 양끝의 짧은 구간에도 하나씩 선다.
#[test]
fn tracking_distributes_guards_to_every_reachable_segment() {
    let mut game = Game::new(field(12, 3, &[5, 17, 29]));
    game.launch(&[
        front(FrontKind::Tracking, &[5, 17, 29]),
        occupy(&[18, 19, 20, 21, 22]),
    ]);
    game.idle(20);
    let posts: Vec<_> = game
        .state
        .divisions
        .iter()
        .map(|d| {
            assert_eq!(d.assignment, Assignment::Hold);
            assert_eq!(d.post, Some(d.location));
            d.location
        })
        .collect();
    assert!(posts.contains(&p(5)) && posts.contains(&p(29)), "{posts:?}");
    assert!(posts.iter().any(|post| (18..=22).contains(&post.0)));
}

/// 실제로 고정 전선을 빼앗긴 뒤 적이 더 전진한다. 아군이 수복할 때 지나게 되는
/// 중간 한 칸은 계속 지킬 자리에 들어가지 않는다.
#[test]
fn fixed_recovery_takes_only_the_needed_intermediate_ground() {
    let mut world = field(10, 1, &[]);
    add_division(&mut world, 1, 5, None);
    add_division(&mut world, 0, 0, Some(A));
    let mut game = Game::new(world);
    game.step(&[
        queue(A, front(FrontKind::Fixed, &[4])),
        direct(enemy(), 1, 3),
    ]);
    assert!(!game.mine(4));
    game.idle(1);
    assert!(!game.mine(3));
    let fixed = Front::new(FrontKind::Fixed, &[p(4)]);
    assert_eq!(game.a().front.as_ref(), Some(&fixed));
    game.step(&[direct(enemy(), 1, 5)]);
    assert_eq!(game.state.divisions[1].assignment, Assignment::Recover);
    assert_eq!(game.state.divisions[1].post, Some(p(3)));
    game.idle(2);
    assert!(game.mine(3) && !game.mine(4));
    game.idle(1);
    assert!(game.mine(4) && !game.mine(5));
    game.idle(30);
    assert_eq!(game.a().front.as_ref(), Some(&fixed));
    assert_eq!(game.state.divisions[1].post, Some(p(4)));
    assert_eq!(game.state.divisions[1].assignment, Assignment::Hold);
}

/// 두 경로가 있을 때는 중간 적지가 적은 쪽이 우선이다. 직선 0-1-2-3에는 두 칸,
/// 우회로 0-8-9-10-11-3에는 한 칸이 있으므로 긴 길을 택한다.
#[test]
fn recovery_prefers_fewer_foreign_steps_to_a_shorter_path() {
    let mut game = Game::new(field(8, 2, &[0]));
    game.step(&[
        queue(A, front(FrontKind::Fixed, &[3])),
        direct(ours(), 1, 8),
    ]);
    // 0으로 돌아온 직후 위쪽 길과 고정 전선을 잃었다고 둔다.
    game.step(&[direct(ours(), 1, 0)]);
    for id in [1, 2, 3, 10] {
        game.state.provinces[id].controller = Some(enemy());
    }
    game.idle(1);
    assert_eq!(game.state.divisions[0].assignment, Assignment::Recover);
    assert_eq!(game.state.divisions[0].post, Some(p(10)));
    game.idle(10);
    assert!(game.mine(3) && game.mine(10));
    assert!(!game.mine(1) && !game.mine(2));
    assert_eq!(game.a().front.as_ref().unwrap().current, [p(3)]);
}

/// 수복 도중 다른 군단이 목표를 먼저 확보하면 원래 길의 적지를 더는 공격하지 않는다.
#[test]
fn friendly_recovery_prevents_a_redundant_intermediate_attack_in_the_same_tick() {
    let mut world = field(10, 1, &[]);
    assert_eq!(add_army(&mut world, 0, "B"), B);
    add_division(&mut world, 0, 4, Some(B));
    add_division(&mut world, 0, 0, Some(A));
    let mut game = Game::new(world);
    game.step(&[queue(A, front(FrontKind::Fixed, &[3]))]);
    game.state.provinces[2].controller = Some(enemy());
    game.state.provinces[3].controller = Some(enemy());
    game.state.armies[0].redeploy = true;
    game.step(&[direct(ours(), 1, 3)]);
    assert!(game.mine(3) && !game.mine(2));
    game.idle(20);
    assert!(!game.mine(2));
    assert_eq!(game.a().wait, Some(Wait::NoPath));
    assert_eq!(game.a().front.as_ref().unwrap().original, [p(3)]);
}

/// 병력이 부족할 때 신중한 군단장은 전선 배치를 먼저 끝내고 공격적이면 전원을
/// 보낸다. 균형은 절반을 남긴다. 어느 경우에도 명령에 없는 땅은 차지하지 않는다.
#[test]
fn temperament_changes_commitment_and_never_changes_the_targets() {
    for (leader, expected) in [(Some(3), 0), (None, 2), (Some(1), 4)] {
        let mut world = field(6, 4, &[0, 6, 12, 18]);
        world.armies[0].commander = leader.and_then(CommanderId::new);
        let mut game = Game::new(world);
        let target = occupy(&[3, 9, 15, 21]);
        game.launch(&[front(FrontKind::Tracking, &[2, 8, 14, 20]), target.clone()]);
        assert_eq!(game.a().queue, [target]);
        assert_eq!(
            game.state
                .divisions
                .iter()
                .filter(|d| d.assignment == Assignment::Occupy)
                .count(),
            expected
        );
        assert_eq!(
            game.state
                .divisions
                .iter()
                .filter(|d| d.assignment == Assignment::Hold)
                .count(),
            4 - expected
        );
        game.idle(80);
        assert!(game.a().queue.is_empty(), "{leader:?}");
        for row in 0..4 {
            assert!(game.mine(row * 6 + 3) && !game.mine(row * 6 + 4));
        }
    }
}

/// 지휘관의 조직력 문턱은 신중 900, 균형 650, 공격적 300이다. 충분히 회복하면
/// 대기했던 사단도 새 명령 없이 출발한다.
#[test]
fn readiness_is_checked_again_after_rest() {
    for (leader, threshold) in [(Some(3), 900), (None, 650), (Some(1), 300)] {
        let mut world = field(4, 1, &[1, 1]);
        world.armies[0].commander = leader.and_then(CommanderId::new);
        let mut game = Game::new(world);
        for d in &mut game.state.divisions {
            d.org = threshold - 20;
        }
        game.launch(&[front(FrontKind::Tracking, &[1]), occupy(&[2])]);
        assert_eq!(game.a().wait, Some(Wait::Recovering));
        game.idle(1);
        assert!(!game.mine(2));
        game.idle(1);
        assert!(game.mine(2) && !game.mine(3));
        assert!(game.a().queue.is_empty());
    }
}

/// 고정 전선 수복도 전선 유지다. 점령 명령의 실행 버튼을 누르지 않아도 수복은
/// 조직력 회복 이후 자동으로 재개해야 한다.
#[test]
fn pending_start_does_not_prevent_fixed_front_recovery() {
    let mut world = field(8, 1, &[2]);
    add_division(&mut world, 1, 4, None);
    let mut game = Game::new(world);
    game.state.divisions[0].org = 500;
    game.step(&[
        queue(A, front(FrontKind::Fixed, &[3])),
        queue(A, occupy(&[4])),
        direct(enemy(), 2, 3),
        direct(ours(), 1, 1),
    ]);
    game.step(&[direct(enemy(), 2, 4)]);
    assert_eq!(game.a().wait, Some(Wait::Start));
    assert!(!game.mine(3));
    game.idle(30);
    assert!(game.mine(3) && !game.mine(4));
    assert_eq!(game.a().queue, [occupy(&[4])]);
    assert_eq!(game.a().wait, Some(Wait::Start));
}

/// 수복 경로의 적지 수가 같으면 이동 비용, 이마저 같으면 번호 순으로 정한다.
/// 0-1-3과 0-2-3 모두 잃은 전선 3으로 닿는다.
#[test]
fn recovery_breaks_ties_by_movement_cost_then_id() {
    for (distance, first) in [(40, 1), (80, 2)] {
        let mut world = field(2, 2, &[0]);
        world.unit_types[0].speed = 4;
        world.initial_control[3] = Some(ours());
        for (from, to) in [(0, 1), (1, 0)] {
            world.provinces[from]
                .edges
                .iter_mut()
                .find(|e| e.to == p(to))
                .unwrap()
                .distance = distance;
        }
        let mut game = Game::new(world);
        game.step(&[queue(A, front(FrontKind::Fixed, &[3]))]);
        for id in [2, 3] {
            game.state.provinces[id].controller = Some(enemy());
        }
        game.state.armies[0].redeploy = true;
        game.idle(1);
        assert_eq!(game.state.divisions[0].next_province(), Some(p(first)));
        game.idle(30);
        assert!(game.mine(3) && game.mine(first) && !game.mine(3 - first));
    }
}

/// 고정 전선에서도 전술적인 후퇴는 가능하다. 후퇴 도중의 저장본을 새 엔진에서
/// 재개해도 명령과 회복, 이후의 수복까지 틱마다 같은 상태가 나온다.
#[test]
fn fixed_front_survives_tactical_retreat_and_snapshot_resume() {
    let mut world = field(6, 1, &[2]);
    add_division(&mut world, 1, 3, None);
    let mut game = Game::new(world.clone());
    game.state.divisions[0].org = 1;
    game.step(&[
        queue(A, front(FrontKind::Fixed, &[2])),
        direct(enemy(), 2, 2),
    ]);
    let d = &game.state.divisions[0];
    assert!(d.retreating && d.post.is_none());
    assert_eq!(d.next_province(), Some(p(1)));
    let mut resumed = Game::new(world);
    resumed.state = State::decode(&game.state.to_bytes()).unwrap();
    for t in 0..80 {
        let commands = if t == 1 {
            vec![direct(enemy(), 2, 3)]
        } else {
            vec![]
        };
        game.step(&commands);
        resumed.step(&commands);
        assert_eq!(game.state.hash(), resumed.state.hash(), "tick {t}");
        if t == 1 {
            assert_eq!(game.state.divisions[0].location, p(1));
            assert!(!game.mine(2));
            assert_eq!(game.a().wait, Some(Wait::Recovering));
        }
    }
    assert!(game.mine(2) && !game.mine(3));
    assert_eq!(game.state.divisions[0].location, p(2));
    assert_eq!(game.state.divisions[0].assignment, Assignment::Hold);
}

/// 마지막 사단을 잃은 틱부터 전멸 대기를 표시하고 대기열은 그대로 둔다.
#[test]
fn elimination_preserves_the_plan_and_reports_no_divisions() {
    let mut world = field(2, 1, &[0]);
    add_division(&mut world, 1, 1, None);
    let mut game = Game::new(world);
    game.state.divisions[0].org = 1;
    game.step(&[
        queue(A, front(FrontKind::Fixed, &[0])),
        queue(A, occupy(&[1])),
        direct(enemy(), 2, 0),
    ]);
    assert!(game.state.divisions.iter().all(|d| d.army != Some(A)));
    assert_eq!(game.a().wait, Some(Wait::NoDivisions));
    game.idle(20);
    assert_eq!(game.a().wait, Some(Wait::NoDivisions));
    assert_eq!(game.a().queue, [occupy(&[1])]);
    assert!(game.a().front.is_some());
}

/// 고립된 한 칸을 잃어도 임무를 잊거나 그 자리를 스스로 수복하지 않는다.
/// 같은 진영의 직접 이동으로 다시 접경이 열리면 원래 목표만 공격한다.
#[test]
fn isolated_tracking_section_waits_for_contact_and_resumes() {
    let mut world = field(4, 1, &[]);
    world.initial_control[1] = Some(enemy());
    world.initial_control[2] = Some(ours());
    add_division(&mut world, 1, 3, None);
    add_division(&mut world, 0, 0, Some(A));
    add_division(&mut world, 0, 0, None);
    let mut game = Game::new(world);
    game.step(&[
        queue(A, front(FrontKind::Tracking, &[2])),
        queue(A, occupy(&[3])),
        start(A),
        direct(enemy(), 1, 2),
    ]);
    game.step(&[direct(enemy(), 1, 3)]);
    game.idle(10);
    assert_eq!(game.a().wait, Some(Wait::CutOff));
    assert!(!game.mine(1) && !game.mine(2));
    assert_eq!(game.a().front.as_ref().unwrap().current, [p(2)]);
    // 적 사단은 다른 전투로 사라졌다.
    game.state.divisions.remove(0);
    game.step(&[direct(ours(), 3, 1)]);
    game.step(&[direct(ours(), 3, 2)]);
    game.idle(6);
    assert!(game.mine(3) && game.a().queue.is_empty());
}

#[test]
fn a_depleted_division_cannot_block_another_sections_recovery() {
    let mut world = field(4, 1, &[0, 3]);
    world.initial_control[3] = Some(ours());
    let mut game = Game::new(world);
    game.state.armies[0].front = Some(Front::new(FrontKind::Fixed, &cells(&[1, 2])));
    game.state.armies[0].redeploy = true;
    game.state.provinces[1].controller = Some(enemy());
    game.state.divisions[0].strength = 1;
    game.step(&[]);
    assert!(game.mine(2));
    assert!(!game.mine(1));
    game.idle(3);
    assert!(game.mine(1));
}

#[test]
fn newly_opened_friendly_path_prevents_a_redundant_recovery_attack() {
    let mut world = field(3, 2, &[]);
    world.initial_control = vec![
        Some(ours()),
        Some(enemy()),
        Some(enemy()),
        Some(enemy()),
        Some(ours()),
        Some(ours()),
    ];
    add_division(&mut world, 0, 4, None);
    add_division(&mut world, 0, 0, Some(A));
    let mut game = Game::new(world);
    game.state.armies[0].front = Some(Front::new(FrontKind::Fixed, &[p(2)]));
    game.state.armies[0].redeploy = true;
    game.step(&[direct(ours(), 1, 3)]);
    assert!(game.mine(3) && !game.mine(1));
    game.idle(8);
    assert!(game.mine(2) && !game.mine(1));
}
