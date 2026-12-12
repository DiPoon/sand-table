//! 단계의 실행(attack-lines-plan.md §5.5, §5.2, §5.4). 계획서 §6의 C3의 확인이다. 판은 계획서
//! §3의 격자다. 끝나는 틱 수는 계획서 부록 A(M2 전의 엔진 사본)와 견주어 [`TICKS`]에 적었다.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

use sim::testkit::{add_army, add_division, grid};
use sim::{
    ArmyId, Command, Engine, Execution, FactionId, Mode, Notice, Order, ProvinceId, Stage, State,
    Stop, Wait, World,
};

fn faction(n: u8) -> FactionId {
    FactionId::new(n).unwrap()
}

/// 그림으로 격자를 만든다: `A`는 진영 1, 그 밖은 진영 2. 둘레의 칸이 해안이다.
fn world_of(rows: &[&str]) -> World {
    let height = rows.len();
    let width = rows[0].len();
    let mut world = grid(width, height, 2, 0);
    for (y, row) in rows.iter().enumerate() {
        for (x, ch) in row.chars().enumerate() {
            let owner = if ch == 'A' { 1 } else { 2 };
            world.initial_control[y * width + x] = Some(faction(owner));
        }
    }
    world
}

/// 모든 칸에 보급 허브를 둔다(계획서 부록 A: §3.1~§3.3의 격자는 보급을 끊지 않았다).
fn hubs_everywhere(world: &mut World) {
    for p in &mut world.provinces {
        p.hub = true;
    }
}

struct Run {
    engine: Engine,
    state: State,
    /// 시험하는 군.
    army: ArmyId,
    /// 그 밖의 우리 군(번호 순).
    others: Vec<ArmyId>,
    width: usize,
}

impl Run {
    /// 진영 1의 군 하나를 만들고, 사단을 `posts`의 칸에 놓고, 전선을 우리 땅의 접촉 프로빈스
    /// 모두로 긋는다(틱 1, 지연 없음).
    fn new(world: World, posts: &[(usize, usize)]) -> Run {
        Run::with_enemies(world, posts, &[])
    }

    /// [`Run::new`]에 군에 들지 않은 적(진영 2)의 사단을 더한다. 사단 번호는 우리 사단 뒤다.
    fn with_enemies(world: World, posts: &[(usize, usize)], enemies: &[(usize, usize)]) -> Run {
        Run::build(world, &[posts], enemies)
    }

    /// 우리 군을 `armies`의 수만큼(번호 순) 만들고 저마다 사단을 놓는다. 시험하는 군은 첫째다.
    /// 모든 군의 전선은 우리 땅의 접촉 프로빈스 모두다(겹친 전선).
    fn build(mut world: World, armies: &[&[(usize, usize)]], enemies: &[(usize, usize)]) -> Run {
        let width = world.provinces.iter().filter(|p| p.y == 0).count();
        let ids: Vec<ArmyId> = (0..armies.len())
            .map(|k| add_army(&mut world, 0, &format!("A{k}")))
            .collect();
        for (&id, posts) in ids.iter().zip(armies) {
            for &(x, y) in *posts {
                add_division(&mut world, 0, y * width + x, Some(id));
            }
        }
        for &(x, y) in enemies {
            add_division(&mut world, 1, y * width + x, None);
        }
        let mut engine = Engine::new(world);
        let mut state = engine.initial_state(5);
        let front = contact(engine.world(), &state);
        let orders: Vec<Command> = ids
            .iter()
            .map(|&army| {
                command(Order::SetFrontLine {
                    army,
                    provinces: front.clone(),
                })
            })
            .collect();
        let result = engine.step(&mut state, &orders);
        assert_eq!(result.rejections, []);
        Run {
            engine,
            state,
            army: ids[0],
            others: ids[1..].to_vec(),
            width,
        }
    }

    fn at(&self, (x, y): (usize, usize)) -> ProvinceId {
        ProvinceId::from_index(y * self.width + x)
    }

    fn walk(&self, cells: &[(usize, usize)]) -> Vec<ProvinceId> {
        cells.iter().map(|&c| self.at(c)).collect()
    }

    fn step(&mut self, orders: Vec<Order>) {
        let commands: Vec<Command> = orders.into_iter().map(command).collect();
        self.step_commands(&commands);
    }

    fn step_commands(&mut self, commands: &[Command]) {
        let result = self.engine.step(&mut self.state, commands);
        assert_eq!(result.rejections, [], "tick {}", self.state.tick);
    }

    /// 사단 하나를 보낸다. `f`는 그 사단의 진영이다.
    fn send(&mut self, f: u8, division: u32, to: (usize, usize)) {
        let order = Order::Move {
            division: sim::DivisionId(division),
            destination: self.at(to),
        };
        self.step_commands(&[Command {
            faction: faction(f),
            order,
        }]);
    }

    fn mine(&self, cell: (usize, usize)) -> bool {
        self.state.controller(self.at(cell)) == Some(faction(1))
    }

    fn idle(&mut self, ticks: usize) {
        for _ in 0..ticks {
            self.step(Vec::new());
        }
    }

    fn army(&self) -> &sim::Army {
        self.state.army(self.army).unwrap()
    }

    fn other(&self, k: usize) -> &sim::Army {
        self.state.army(self.others[k]).unwrap()
    }

    /// 군 `army`에 단계를 거는 명령과 실행하는 명령.
    fn orders_for(army: ArmyId, stages: Vec<Stage>) -> [Order; 2] {
        [
            Order::SetOffensiveLines {
                army,
                lines: stages,
            },
            Order::SetExecution {
                army,
                executing: Execution::Offensive,
                mode: Mode::Balanced,
            },
        ]
    }

    /// 단계를 걸고 실행한다(균형).
    fn attack(&mut self, stages: Vec<Stage>) {
        let army = self.army;
        self.step(vec![
            Order::SetOffensiveLines {
                army,
                lines: stages,
            },
            Order::SetExecution {
                army,
                executing: Execution::Offensive,
                mode: Mode::Balanced,
            },
        ]);
    }

    /// 공격이 끝날 때까지 돌리고 걸린 틱 수를 돌려준다.
    fn until_held(&mut self, limit: usize) -> usize {
        let start = self.state.tick;
        while self.army().executing == Execution::Offensive {
            self.idle(1);
            assert!(
                self.state.tick - start < u64::try_from(limit).unwrap(),
                "still attacking after {limit} ticks"
            );
        }
        usize::try_from(self.state.tick - start).unwrap()
    }

    /// 지금 모습의 그림.
    fn picture(&self) -> Vec<String> {
        let height = self.state.provinces.len() / self.width;
        (0..height)
            .map(|y| {
                (0..self.width)
                    .map(|x| {
                        if self.state.controller(self.at((x, y))) == Some(faction(1)) {
                            'A'
                        } else {
                            '.'
                        }
                    })
                    .collect()
            })
            .collect()
    }

    fn front(&self) -> Vec<(usize, usize)> {
        self.army()
            .front
            .iter()
            .map(|p| (p.index() % self.width, p.index() / self.width))
            .collect()
    }
}

fn command(order: Order) -> Command {
    Command {
        faction: faction(1),
        order,
    }
}

/// 진영 1의 접촉 프로빈스 모두.
fn contact(world: &World, state: &State) -> Vec<ProvinceId> {
    (0..world.provinces.len())
        .map(ProvinceId::from_index)
        .filter(|&p| {
            state.controller(p) == Some(faction(1))
                && world
                    .province(p)
                    .edges
                    .iter()
                    .any(|e| state.controller(e.to) != Some(faction(1)))
        })
        .collect()
}

/// 계획서 §3.1의 판.
fn wedge() -> World {
    let mut world = world_of(&[
        "AAAAAAA.....",
        "AAAAAA......",
        "AAAAA.......",
        "AAAA........",
        "AAAA........",
        "AAAAA.......",
        "AAAAAA......",
        "AAAAAAA.....",
        "AAAAAAA.....",
        "AAAAAAAA....",
    ]);
    hubs_everywhere(&mut world);
    world
}

/// 줄마다 하나씩, 그 줄의 가장 오른쪽 우리 칸(전선)에 선 사단 10개.
const WEDGE_POSTS: [(usize, usize); 10] = [
    (6, 0),
    (5, 1),
    (4, 2),
    (3, 3),
    (3, 4),
    (4, 5),
    (5, 6),
    (6, 7),
    (6, 8),
    (7, 9),
];

/// 끝나는 틱 수: (판, 이 구현, 계획서 부록 A).
///
/// 이 구현의 수는 명령을 넣은 틱부터 센다. 명령 전달 지연(4틱) 가운데 3틱이 더해진다. 계획서의
/// 수는 지연 없이 선과 구역을 상태에 직접 넣은 엔진 사본(M2 전)으로 쟀다. 지연을 빼면 §3.1,
/// §3.2, §3.3, §3.4의 사단 6개, §3.5의 길이 같다. §3.4의 사단 4개·3개와 §3.5의 지역 점령은
/// 다르다: 끝난 모습은 같지만, 사본에서 사단이 어디서 출발했는지가 계획서에 남아 있지 않고
/// 사본도 지워져 견줄 수 없었다(PR 본문에 적었다). 이 구현에서는 공격 전에 30틱 동안 전선에
/// 서고, 지역 점령은 길을 마친 자리에서 저절로 이어서 시작한다.
const TICKS: [(&str, usize, usize); 9] = [
    ("3.1", 43, 40),
    ("3.2", 83, 80),
    ("3.3 back", 33, 30),
    ("3.3 wide", 43, 40),
    ("3.4 six", 33, 30),
    ("3.4 four", 63, 100),
    ("3.4 three", 63, 70),
    ("3.5 road", 53, 50),
    ("3.5 pocket", 30, 40),
];

fn ticks(name: &str) -> usize {
    TICKS.iter().find(|t| t.0 == name).unwrap().1
}

#[test]
fn the_wedge_is_taken_and_the_front_moves_to_the_line() {
    let mut run = Run::new(wedge(), &WEDGE_POSTS);
    run.idle(30);
    let line = run.walk(&[
        (3, 4),
        (4, 4),
        (4, 3),
        (5, 3),
        (5, 2),
        (6, 2),
        (7, 2),
        (7, 1),
        (8, 1),
        (9, 1),
        (9, 0),
    ]);
    run.attack(vec![Stage::line(line)]);
    let took = run.until_held(400);
    assert_eq!(
        run.picture(),
        [
            "AAAAAAAAAA..",
            "AAAAAAAAAA..",
            "AAAAAAAA....",
            "AAAAAA......",
            "AAAAA.......",
            "AAAAA.......",
            "AAAAAA......",
            "AAAAAAA.....",
            "AAAAAAA.....",
            "AAAAAAAA....",
        ]
    );
    eprintln!("3.1: {took} ticks");
    assert_eq!(took, ticks("3.1"));
    // 끝났을 때 그 군의 전선은 선의 칸들과 아래쪽 전선이다.
    let front = run.front();
    for cell in [(9, 0), (9, 1), (7, 2), (4, 4), (4, 5), (7, 9)] {
        assert!(front.contains(&cell), "{cell:?} in {front:?}");
    }
}

#[test]
fn a_road_out_and_back_is_held_on_both_sides() {
    let mut run = Run::new(wedge(), &WEDGE_POSTS);
    run.idle(30);
    let up = [
        (2, 4),
        (3, 4),
        (4, 4),
        (4, 3),
        (5, 3),
        (5, 2),
        (6, 2),
        (7, 2),
        (7, 1),
        (8, 1),
        (8, 0),
    ];
    let down = [
        (9, 0),
        (9, 1),
        (9, 2),
        (8, 2),
        (8, 3),
        (7, 3),
        (6, 3),
        (6, 4),
        (5, 4),
        (5, 5),
        (4, 5),
    ];
    let cells: Vec<(usize, usize)> = up.iter().chain(&down).copied().collect();
    let line = run.walk(&cells);
    run.attack(vec![Stage::line(line)]);
    let took = run.until_held(600);
    let picture = run.picture();
    assert_eq!(
        picture[..7],
        [
            "AAAAAAA.AA..",
            "AAAAAA.AAA..",
            "AAAAAAAAAA..",
            "AAAAAAAAA...",
            "AAAAAAA.....",
            "AAAAAA......",
            "AAAAAA......",
        ]
    );
    eprintln!("3.2: {took} ticks");
    assert_eq!(took, ticks("3.2"));
    // 길의 양옆과 끝, 옛 전선 가운데 아직 적과 맞닿은 칸을 그 군이 지킨다. 길의 바닥은 빠졌다.
    let front = run.front();
    for cell in [(8, 0), (9, 1), (6, 0), (7, 1), (5, 1), (5, 6)] {
        assert!(front.contains(&cell), "{cell:?} in {front:?}");
    }
    assert!(
        !front.contains(&(3, 4)),
        "the bottom of the road is inside now"
    );
}

#[test]
fn the_narrowest_road() {
    for (name, cells, expected) in [
        (
            "3.3 back",
            vec![(3, 4), (4, 4), (5, 4), (6, 4), (5, 4), (4, 4), (3, 4)],
            ["AAAAAAA.....", "AAAAA......."],
        ),
        (
            "3.3 wide",
            vec![(3, 4), (4, 4), (5, 4), (6, 4), (6, 5), (5, 5), (4, 5)],
            ["AAAAAAA.....", "AAAAAAA....."],
        ),
    ] {
        let mut run = Run::new(wedge(), &WEDGE_POSTS);
        run.idle(30);
        let line = run.walk(&cells);
        run.attack(vec![Stage::line(line)]);
        let took = run.until_held(400);
        assert_eq!(run.picture()[4..6], expected, "{name}");
        eprintln!("{name}: {took} ticks");
        assert_eq!(took, ticks(name), "{name}");
    }
}

/// 계획서 §3.4·§3.5의 판: 왼쪽 다섯 열이 우리 땅, 보급 허브는 격자의 기본(띠의 7칸에 하나).
fn halves() -> World {
    world_of(&[
        "AAAAA.....",
        "AAAAA.....",
        "AAAAA.....",
        "AAAAA.....",
        "AAAAA.....",
        "AAAAA.....",
    ])
}

#[test]
fn the_band_up_to_a_line_from_edge_to_edge() {
    for (name, posts) in [
        (
            "3.4 six",
            &[(4, 0), (4, 1), (4, 2), (4, 3), (4, 4), (4, 5)][..],
        ),
        ("3.4 four", &[(4, 0), (4, 2), (4, 3), (4, 5)][..]),
        ("3.4 three", &[(4, 0), (4, 2), (4, 4)][..]),
    ] {
        let mut run = Run::new(halves(), posts);
        run.idle(30);
        let column: Vec<(usize, usize)> = (0..6).map(|y| (7, y)).collect();
        let line = run.walk(&column);
        run.attack(vec![Stage::line(line)]);
        let took = run.until_held(800);
        // 여섯째부터 여덟째 열까지 18칸을 모두 차지하고, 그 너머는 차지하지 않는다.
        assert!(
            run.picture().iter().all(|row| row == "AAAAAAAA.."),
            "{name}"
        );
        assert_eq!(took, ticks(name), "{name}");
    }
}

/// 계획서 §3.5: 한 칸 너비의 길을 낸 뒤 위에 갇힌 땅을 지목한다. 적의 수도는 아래에 있다.
#[test]
fn a_road_then_the_pocket_beside_it() {
    let mut world = halves();
    let width = 10;
    world.factions[1].capital = Some(ProvinceId::from_index(5 * width + 9));
    let posts = [(4, 0), (4, 1), (4, 2), (4, 3), (4, 4), (4, 5)];
    let mut run = Run::new(world, &posts);
    run.idle(30);
    let road: Vec<(usize, usize)> = (4..10).chain((4..9).rev()).map(|x| (x, 2)).collect();
    let road = run.walk(&road);
    let pocket = run.at((7, 0));
    // 걸어 둔 지목은 길이 끝나면 저절로 이어서 실행된다(제안 11의 대안).
    run.attack(vec![Stage::line(road), Stage::pocket(pocket)]);
    let start = run.state.tick;
    while run.army().stages.len() == 2 {
        run.idle(1);
        assert!(run.state.tick - start < 400);
    }
    let road_ticks = usize::try_from(run.state.tick - start).unwrap();
    assert_eq!(
        run.picture(),
        [
            "AAAAA.....",
            "AAAAA.....",
            "AAAAAAAAAA",
            "AAAAA.....",
            "AAAAA.....",
            "AAAAA.....",
        ]
    );
    assert_eq!(run.army().executing, Execution::Offensive);
    let pocket_ticks = run.until_held(400);
    assert_eq!(
        run.picture(),
        [
            "AAAAAAAAAA",
            "AAAAAAAAAA",
            "AAAAAAAAAA",
            "AAAAA.....",
            "AAAAA.....",
            "AAAAA.....",
        ]
    );
    eprintln!("3.5: road {road_ticks}, pocket {pocket_ticks} ticks");
    assert_eq!(road_ticks, ticks("3.5 road"));
    assert_eq!(pocket_ticks, ticks("3.5 pocket"));
    // 둘러쌌던 전선은 없어지고, 길의 아래쪽 칸들과 옛 전선의 아래쪽 칸이 남는다.
    let front = run.front();
    assert!(front.iter().all(|&(_, y)| y >= 2), "{front:?}");
    assert!(
        front.contains(&(9, 2)) && front.contains(&(4, 4)),
        "{front:?}"
    );
}

/// 계획서 §3.4의 판에 사단 여섯.
fn six() -> Run {
    let mut run = Run::new(halves(), &[(4, 0), (4, 1), (4, 2), (4, 3), (4, 4), (4, 5)]);
    run.idle(30);
    run
}

fn column(run: &Run, x: usize) -> Vec<ProvinceId> {
    (0..6).map(|y| run.at((x, y))).collect()
}

fn band(run: &Run, xs: std::ops::RangeInclusive<usize>) -> Vec<ProvinceId> {
    let mut out: Vec<ProvinceId> = xs.flat_map(|x| column(run, x)).collect();
    out.sort_unstable();
    out
}

/// 구역은 지연이 끝난 뒤에 정한다. 그 전(구역이 `None`)에는 끝났는지 보지 않는다(§8).
#[test]
fn nothing_ends_during_the_delay() {
    let mut run = six();
    let line = column(&run, 7);
    run.attack(vec![Stage::line(line)]);
    for _ in 0..3 {
        assert_eq!(run.army().executing, Execution::Offensive);
        assert_eq!(run.army().stages.len(), 1);
        assert_eq!(run.army().area, None);
        run.idle(1);
    }
    // 지연이 끝난 틱(명령을 넣은 틱 + 4)에 정한다. 정해 두는 땅에는 닫는 길이 지나는 우리 칸
    // (열 4)도 든다.
    run.idle(1);
    assert_eq!(run.army().area.as_deref(), Some(&band(&run, 4..=7)[..]));
}

/// 공격 중에 단계를 뒤에 붙여도 공격이 이어지고 구역이 그대로다(§5.2).
#[test]
fn a_stage_added_during_the_attack_keeps_the_area() {
    let mut run = six();
    let first = Stage::line(column(&run, 7));
    run.attack(vec![first.clone()]);
    run.idle(10);
    let area = run.army().area.clone().unwrap();
    let army = run.army;
    let second = Stage::line(column(&run, 8));
    run.step(vec![Order::SetOffensiveLines {
        army,
        lines: vec![first, second],
    }]);
    for _ in 0..8 {
        assert_eq!(run.army().executing, Execution::Offensive);
        assert_eq!(run.army().area.as_ref(), Some(&area));
        run.idle(1);
    }
    run.until_held(800);
    assert!(run.picture().iter().all(|row| row == "AAAAAAAAA."));
}

/// 구역이 빈 단계(우리 땅에 그은 선, 이미 우리 땅인 칸의 지목)는 실행을 멈추지 않고 건너뛴다.
#[test]
fn empty_stages_are_skipped_without_stopping() {
    let mut run = six();
    let ours = Stage::line(column(&run, 1));
    let taken = Stage::pocket(run.at((2, 2)));
    let real = Stage::line(column(&run, 7));
    run.attack(vec![ours, taken, real.clone()]);
    run.idle(4);
    assert_eq!(run.army().stages, [real]);
    assert_eq!(run.army().executing, Execution::Offensive);
    assert_eq!(run.army().area.as_deref(), Some(&band(&run, 4..=7)[..]));
}

/// 단계 없이 공격하면 곧바로 끝난다.
#[test]
fn an_attack_without_stages_ends_at_once() {
    let mut run = six();
    let army = run.army;
    run.step(vec![Order::SetExecution {
        army,
        executing: Execution::Offensive,
        mode: Mode::Balanced,
    }]);
    assert_eq!(run.army().executing, Execution::Hold);
}

/// 적이 구역의 칸을 되찾으면 다시 친다. 끝났을 때 구역에 남의 칸이 없다.
#[test]
fn a_cell_taken_back_is_taken_again() {
    let mut run = six();
    let line = column(&run, 7);
    run.attack(vec![Stage::line(line)]);
    let start = run.state.tick;
    while !(run.mine((5, 1)) && run.mine((6, 1))) {
        run.idle(1);
        assert!(run.state.tick - start < 200);
    }
    // (5,1)에 사단이 없을 때 적이 되찾았다고 둔다(이 판에는 적 사단이 없다).
    let cell = run.at((5, 1));
    while run.state.divisions.iter().any(|d| d.location == cell) {
        run.idle(1);
    }
    run.state.provinces[cell.index()].controller = Some(faction(2));
    run.until_held(800);
    assert!(run.mine((5, 1)), "taken again");
    assert!(run.picture().iter().all(|row| row == "AAAAAAAA.."));
}

/// §3.5의 판을 두 군으로: 둘째 군(B)이 길을 내고, 첫째 군(A)이 위에 갇힐 땅을 지목한다. A의
/// 차례가 왔을 때 아직 갇히지 않았으면, A는 전선을 지키며 기다리다가(계획 보너스가 쌓인다)
/// B의 길이 끝에 닿아 갇히면 시작한다(제안 15).
#[test]
fn a_pocket_waits_until_it_is_cut_off() {
    let mut world = halves();
    world.factions[1].capital = Some(ProvinceId::from_index(5 * 10 + 9));
    let mut run = Run::build(
        world,
        &[&[(4, 0), (4, 1)], &[(4, 2), (4, 3), (4, 4), (4, 5)]],
        &[],
    );
    run.idle(30);
    let (a, b) = (run.army, run.others[0]);
    let road: Vec<(usize, usize)> = (4..10).chain((4..9).rev()).map(|x| (x, 2)).collect();
    let road = Stage::line(run.walk(&road));
    let pocket = Stage::pocket(run.at((7, 0)));
    // B의 명령이 먼저 적용되므로 A의 지목은 B의 길이 끝난 모습에서 갇힌다.
    let mut orders = Run::orders_for(b, vec![road]).to_vec();
    orders.extend(Run::orders_for(a, vec![pocket]));
    run.step(orders);
    run.idle(4);
    assert_eq!(run.army().notice, Some(Notice::Waiting(Wait::NotTrapped)));
    assert_eq!(run.army().executing, Execution::Offensive);
    assert_eq!(run.army().area, None);
    // 기다리는 동안은 전선 지키기와 같다: 자리에 선 사단의 계획 보너스가 쌓인다.
    run.idle(10);
    let planning: Vec<i32> = run
        .state
        .divisions
        .iter()
        .filter(|d| d.army == Some(a))
        .map(|d| d.planning)
        .collect();
    assert!(planning.iter().any(|&p| p > 0), "{planning:?}");
    let start = run.state.tick;
    while run.army().waiting() {
        run.idle(1);
        assert!(
            run.state.tick - start < 400,
            "the road never closed the pocket"
        );
    }
    assert!(run.mine((9, 2)), "B's road reached the edge first");
    assert!(run.army().attacking());
    run.until_held(400);
    assert!(run.picture()[..2].iter().all(|row| row == "AAAAAAAAAA"));
    assert_eq!(run.other(0).executing, Execution::Hold);
}

/// 다른 군이 차지할 땅에 끝을 댄 공세선은 받을 때의 판정(예상 모습)으로는 이어졌다. 그 군이
/// 아직 그 땅을 차지하지 않았을 때 차례가 오면 틀어진 것이 아니라 때가 아직 오지 않은 것이다:
/// 단계를 남긴 채 전선을 지키며 기다리고, 끝이 이어지면 저절로 시작한다(자체 리뷰 1차의 블로커).
///
/// A의 공세선은 B의 공세선이 차지할 땅 안의 (6,2)에서 시작해 지도의 오른쪽 끝 (9,2)까지
/// 간다.
#[test]
fn a_line_ending_on_ground_another_army_will_take_waits_for_it() {
    let posts_b = [(4, 0), (4, 1), (4, 2), (4, 3), (4, 4), (4, 5)];
    let mut run = Run::build(halves(), &[&[(3, 2), (3, 3)], &posts_b], &[]);
    run.idle(30);
    let (a, b) = (run.army, run.others[0]);
    let wide = Stage::line(column(&run, 6));
    let reach = Stage::line(run.walk(&[(6, 2), (7, 2), (8, 2), (9, 2)]));
    let mut orders = Run::orders_for(b, vec![wide]).to_vec();
    orders.extend(Run::orders_for(a, vec![reach]));
    run.step(orders);
    run.idle(4);
    assert_eq!(run.army().notice, Some(Notice::Waiting(Wait::LineNotReady)));
    assert_eq!(run.army().stages.len(), 1, "the stage stays");
    assert_eq!(run.army().executing, Execution::Offensive);
    let start = run.state.tick;
    while run.army().waiting() {
        run.idle(1);
        assert!(run.state.tick - start < 400, "the end never joined");
    }
    assert!(
        run.mine((5, 2)),
        "it went once B took the ground next to its end"
    );
    run.until_held(800);
    assert_eq!(run.army().notice, None);
    assert!(run.mine((9, 2)));
}

/// 공세선을 걸어 두고 기다리는 동안 적이 전선을 밀어 끝이 적 땅 속에 놓이면(예상 모습에서도),
/// 실행해도 군이 나서지 않는다: 그 공세를 하지 않고, 걸어 둔 단계를 모두 지우고, 전선을 지키며
/// 알린다(이슈 #29의 총괄 댓글 "계획이 틀어진 때의 기준"). 저절로 다시 시작하지 않는다.
///
/// 선은 (4,2)와만 맞닿은 적의 칸 (5,2)에서 시작해 오른쪽 끝 (9,2)까지 간다. 걸어 둔 뒤 실행하기
/// 전에 (5,2)의 적 사단이 비어 있던 (4,2)를 차지한다.
#[test]
fn a_line_whose_end_is_cut_before_its_turn_is_called_off() {
    let mut run = Run::with_enemies(halves(), &[(4, 0), (4, 4), (4, 5)], &[(5, 2)]);
    run.idle(30);
    let pushed = run.at((4, 2));
    assert!(run.state.divisions.iter().all(|d| d.location != pushed));
    let army = run.army;
    let line = Stage::line(run.walk(&[(5, 2), (6, 2), (7, 2), (8, 2), (9, 2)]));
    let next = Stage::line(column(&run, 9));
    run.step(vec![Order::SetOffensiveLines {
        army,
        lines: vec![line, next],
    }]);
    run.send(2, 4, (4, 2));
    let start = run.state.tick;
    while run.mine((4, 2)) {
        run.idle(1);
        assert!(run.state.tick - start < 60, "the enemy never got there");
    }
    run.step(vec![Order::SetExecution {
        army,
        executing: Execution::Offensive,
        mode: Mode::Balanced,
    }]);
    run.idle(4);
    let now = run.army();
    assert_eq!(now.notice, Some(Notice::Stopped(Stop::LineCut)));
    assert!(now.stages.is_empty(), "the stages set after it go too");
    assert_eq!((now.executing, now.area.clone()), (Execution::Hold, None));
    assert!(!now.front.is_empty(), "it keeps its front");
    run.idle(60);
    assert_eq!(
        run.army().executing,
        Execution::Hold,
        "it does not start again"
    );
    // A new order clears the notice.
    let line = Stage::line(column(&run, 7));
    run.step(vec![Order::SetOffensiveLines {
        army,
        lines: vec![line],
    }]);
    assert_eq!(run.army().notice, None);
}

/// 갇혔지만 우리 땅과 맞닿은 칸이 없는 땅(오른쪽 위의 두 칸이 호수에 둘러싸였다)은 칠 수 없다.
/// 받을 때 `OUT_OF_REACH`로 거부한다(자체 리뷰 2차). 받은 뒤 차례가 왔을 때 그렇게 되어 있으면 칠
/// 칸이 없어 그대로 서 버리지 않게, 틀어진 것으로 멈추고 알린다.
#[test]
fn a_pocket_out_of_reach_is_refused_or_called_off() {
    let mut world = halves();
    world.factions[1].capital = Some(ProvinceId::from_index(5 * 10 + 9));
    world.terrains.push(sim::Terrain {
        key: "lake".to_string(),
        name: "Lake".to_string(),
        move_cost: 0,
        defense_bonus: 0,
        combat_width: 0,
        passable: false,
    });
    for (x, y) in [(7, 0), (7, 1), (8, 1), (9, 1)] {
        world.provinces[y * 10 + x].terrain = sim::TerrainId(1);
        world.provinces[y * 10 + x].coast = false;
    }
    let mut run = Run::new(world, &[(4, 0), (4, 2), (4, 4)]);
    run.idle(30);
    let army = run.army;
    let pocket = Stage::pocket(run.at((9, 0)));
    for stage in [pocket.clone(), Stage::mainland(run.at((9, 0)))] {
        let order = command(Order::SetOffensiveLines {
            army,
            lines: vec![stage],
        });
        assert_eq!(
            run.engine.validate(&run.state, &order),
            Err(sim::RejectReason::OutOfReach)
        );
    }
    // 받은 뒤에 그렇게 된 판: 상태에 직접 걸어 둔다.
    let index = army.index().unwrap();
    run.state.armies[index].stages = vec![pocket];
    run.state.armies[index].executing = Execution::Offensive;
    run.state.armies[index].redeploy = true;
    run.idle(1);
    let now = run.army();
    assert_eq!(now.notice, Some(Notice::Stopped(Stop::CutOff)));
    assert!(now.stages.is_empty());
    assert_eq!(now.executing, Execution::Hold);
}

/// 다른 군의 땅을 기다리는 군은, 그 군이 전부 취소되면 점령이 없어도 곧바로 계획이 틀어진 것을
/// 안다(자체 리뷰 2차): 기다리는 군은 틱마다 다시 본다.
#[test]
fn a_wait_on_another_army_ends_when_that_army_is_cancelled() {
    let posts_b = [(4, 0), (4, 1), (4, 2), (4, 3), (4, 4), (4, 5)];
    let mut run = Run::build(halves(), &[&[(3, 2), (3, 3)], &posts_b], &[]);
    run.idle(30);
    let (a, b) = (run.army, run.others[0]);
    let wide = Stage::line(column(&run, 6));
    let reach = Stage::line(run.walk(&[(6, 2), (7, 2), (8, 2), (9, 2)]));
    // B는 걸어 두기만 하고 실행하지 않는다: 아무 데서도 점령이 일어나지 않는다.
    let mut orders = vec![Order::SetOffensiveLines {
        army: b,
        lines: vec![wide],
    }];
    orders.extend(Run::orders_for(a, vec![reach]));
    run.step(orders);
    run.idle(4);
    assert_eq!(run.army().notice, Some(Notice::Waiting(Wait::LineNotReady)));
    run.step(vec![Order::CancelOrders { army: b }]);
    let now = run.army();
    assert_eq!(now.notice, Some(Notice::Stopped(Stop::LineCut)));
    assert!(now.stages.is_empty());
}

/// 두 군이 서로를 기다리는 선은 받지 않는다(이슈 #29의 넷째 댓글 "끝날 수 없는 기다림"). B가
/// 혼자 이어진 열 6의 선을, A가 그 땅의 (6,2)에서 오른쪽 끝까지 가는 선을 걸어 둔 뒤, B가 A의
/// 땅에만 끝이 닿는 선((7,3)에서 아래 끝까지)으로 고쳐 그으면 거부한다: 다른 군의 선은 혼자
/// 서 있을 때만 예상 모습에 칠하므로, B의 예상 모습에는 B의 열 6에 기대는 A의 선이 없다.
#[test]
fn two_armies_cannot_wait_on_each_other() {
    let posts_b = [(4, 0), (4, 1), (4, 2), (4, 3), (4, 4), (4, 5)];
    let mut run = Run::build(halves(), &[&[(3, 2), (3, 3)], &posts_b], &[]);
    run.idle(30);
    let (a, b) = (run.army, run.others[0]);
    let wide = Stage::line(column(&run, 6));
    let reach = Stage::line(run.walk(&[(6, 2), (7, 2), (8, 2), (9, 2)]));
    let mut orders = vec![Order::SetOffensiveLines {
        army: b,
        lines: vec![wide],
    }];
    orders.push(Order::SetOffensiveLines {
        army: a,
        lines: vec![reach],
    });
    run.step(orders);
    assert_eq!(
        run.army().stages.len(),
        1,
        "A's line leaning on B's is taken"
    );
    let leaning = Stage::line(run.walk(&[(7, 3), (7, 4), (7, 5)]));
    let order = command(Order::SetOffensiveLines {
        army: b,
        lines: vec![leaning],
    });
    assert_eq!(
        run.engine.validate(&run.state, &order),
        Err(sim::RejectReason::OpenLine)
    );
    // A의 선이 혼자 서 있으면(우리 땅 (4,2)에서 시작) B는 거기에 기댈 수 있다.
    let standing = Stage::line(run.walk(&[(4, 2), (5, 2), (6, 2), (7, 2), (8, 2), (9, 2)]));
    run.step(vec![Order::SetOffensiveLines {
        army: a,
        lines: vec![standing],
    }]);
    assert_eq!(run.engine.validate(&run.state, &order), Ok(()));
}

/// 뒤의 단계를 거치는 고리도 받지 않는다(자체 리뷰 5차). B가 혼자 이어진 위쪽 선 `lb2`를, A가
/// `lb2`의 땅에 기대는 `la1`과 혼자 이어진 아래쪽 선 `la2`를 걸어 둔 뒤, B가 `la2`의 땅에 기대는
/// `lb1`을 `lb2` 앞에 넣으면 거부한다. 받았다면 A는 `lb2`를, B는 `la2`를 기다리는데 둘 다 맨 앞
/// 단계에서 기다리므로 어느 쪽도 그 뒤 단계에 닿지 못한다. 다른 군의 단계는 그 군이 기다리지 않고
/// 닿을 수 있는 데까지만 예상 모습에 칠한다(A의 `la2`는 기대는 `la1` 뒤라 칠하지 않는다).
#[test]
fn armies_cannot_wait_on_each_other_through_later_stages() {
    let posts_b = [(4, 0), (4, 1), (4, 2), (4, 3), (4, 4), (4, 5)];
    let mut run = Run::build(halves(), &[&[(3, 2), (3, 3)], &posts_b], &[]);
    run.idle(30);
    let (a, b) = (run.army, run.others[0]);
    let lb2 = Stage::line(run.walk(&[(4, 1), (5, 1), (6, 1), (6, 0)]));
    let la1 = Stage::line(run.walk(&[(7, 1), (8, 1), (9, 1)]));
    let la2 = Stage::line(run.walk(&[(4, 4), (5, 4), (6, 4), (6, 5)]));
    let lb1 = Stage::line(run.walk(&[(7, 4), (8, 4), (9, 4)]));
    run.step(vec![Order::SetOffensiveLines {
        army: b,
        lines: vec![lb2.clone()],
    }]);
    run.step(vec![Order::SetOffensiveLines {
        army: a,
        lines: vec![la1, la2.clone()],
    }]);
    assert_eq!(
        run.army().stages.len(),
        2,
        "A leaning on B's standing line is taken"
    );
    let order = command(Order::SetOffensiveLines {
        army: b,
        lines: vec![lb1.clone(), lb2.clone()],
    });
    assert_eq!(
        run.engine.validate(&run.state, &order),
        Err(sim::RejectReason::OpenLine)
    );
    // A가 기대지 않는 `la2`를 맨 앞에 두면 B는 거기에 기댈 수 있다.
    run.step(vec![Order::SetOffensiveLines {
        army: a,
        lines: vec![la2],
    }]);
    assert_eq!(run.engine.validate(&run.state, &order), Ok(()));
}

/// 걸어 둔 지역 점령을 가둘 다른 군의 공세선이 지워지면, 그 땅은 걸어 둔 공세가 다 끝나도
/// 갇히지 않는다. 기다림은 그 일이 일어날 수 있을 때만 기다림이므로 틀어진 것이다: 멈추고, 걸어
/// 둔 단계를 지우고, 알린다(이슈 #29의 넷째 댓글).
#[test]
fn a_waiting_pocket_whose_trapping_line_is_gone_is_called_off() {
    let mut world = halves();
    world.factions[1].capital = Some(ProvinceId::from_index(5 * 10 + 9));
    let mut run = Run::build(
        world,
        &[&[(4, 0), (4, 1)], &[(4, 2), (4, 3), (4, 4), (4, 5)]],
        &[],
    );
    run.idle(30);
    let (a, b) = (run.army, run.others[0]);
    let road: Vec<(usize, usize)> = (4..10).chain((4..9).rev()).map(|x| (x, 2)).collect();
    let road = Stage::line(run.walk(&road));
    let pocket = Stage::pocket(run.at((7, 0)));
    let mut orders = Run::orders_for(b, vec![road]).to_vec();
    orders.extend(Run::orders_for(a, vec![pocket]));
    run.step(orders);
    run.idle(4);
    assert_eq!(run.army().notice, Some(Notice::Waiting(Wait::NotTrapped)));
    run.step(vec![Order::CancelOrders { army: b }]);
    let now = run.army();
    assert_eq!(now.notice, Some(Notice::Stopped(Stop::Untrappable)));
    assert!(now.stages.is_empty());
    assert_eq!((now.executing, now.area.clone()), (Execution::Hold, None));
    let before = run.picture();
    run.idle(60);
    assert_eq!(
        run.army().executing,
        Execution::Hold,
        "it does not start again"
    );
    assert_eq!(run.picture(), before, "it does not push into the mainland");
}

// ---- 본토의 지목(이슈 #29의 다섯째 댓글) ----

/// `halves`에 진영 2의 수도를 오른쪽 아래 끝에 둔 판.
fn halves_with_capital() -> World {
    let mut world = halves();
    world.factions[1].capital = Some(ProvinceId::from_index(5 * 10 + 9));
    world
}

/// 줄 2를 따라 오른쪽 끝까지 갔다가 되짚어 오는 좁은 길.
fn road_two(run: &Run) -> Stage {
    let road: Vec<(usize, usize)> = (4..10).chain((4..9).rev()).map(|x| (x, 2)).collect();
    Stage::line(run.walk(&road))
}

/// 적의 본토를 지목하면 받고, 차례가 오면 기다리지 않고 시작한다. 땅은 지목한 칸이 든 덩어리
/// 전체다(여기서는 적의 땅 모두, 수도도 든다).
#[test]
fn the_mainland_is_taken_whole_without_waiting() {
    let mut run = Run::build(halves_with_capital(), &[&[(4, 0), (4, 2), (4, 4)]], &[]);
    run.idle(30);
    let army = run.army;
    run.step(Run::orders_for(army, vec![Stage::mainland(run.at((7, 3)))]).to_vec());
    run.idle(4);
    assert_eq!(run.army().notice, None, "nothing to wait for");
    assert!(run.army().attacking());
    assert_eq!(run.army().area.as_ref().unwrap().len(), 30);
    run.until_held(1500);
    assert!(run.picture().iter().all(|row| row == "AAAAAAAAAA"));
    assert_eq!(run.army().notice, None);
}

/// 사용자의 그림: 길을 낸 뒤 길 너머의 본토를 지목하면 본토가 모두 우리 것이 되고, 길의 반대쪽에
/// 갇힌 땅은 적의 것으로 남는다. 이어서 걸어 둔 그 갇힌 땅의 지목은, 본토(수도)를 다 차지해 남은
/// 덩어리가 그 땅뿐이 되었어도 틀어지지 않고 그 땅을 친다.
#[test]
fn the_mainland_then_the_pocket_left_behind() {
    let mut run = Run::build(halves_with_capital(), &[&[(4, 0), (4, 2), (4, 4)]], &[]);
    run.idle(30);
    let army = run.army;
    let road = road_two(&run);
    let (right, left) = (run.at((7, 4)), run.at((7, 0)));
    run.step(
        Run::orders_for(
            army,
            vec![road, Stage::mainland(right), Stage::pocket(left)],
        )
        .to_vec(),
    );
    let start = run.state.tick;
    while run.army().stages.len() > 1 || run.army().stages.is_empty() {
        run.idle(1);
        assert!(run.state.tick - start < 2000, "the mainland never fell");
    }
    let picture = run.picture();
    assert!(
        picture[..2].iter().all(|row| row == "AAAAA....."),
        "{picture:?}"
    );
    assert!(
        picture[2..].iter().all(|row| row == "AAAAAAAAAA"),
        "{picture:?}"
    );
    run.until_held(800);
    assert!(run.picture().iter().all(|row| row == "AAAAAAAAAA"));
    assert_eq!(run.army().notice, None, "not called off");
}

/// 수도가 없는 맵(본토는 가장 큰 덩어리다)에서도 같다: 본토가 갇힌 땅보다 작아져도 셋째 단계가
/// 남는다.
#[test]
fn the_pocket_left_behind_without_capitals() {
    let mut run = Run::build(halves(), &[&[(4, 0), (4, 2), (4, 4)]], &[]);
    run.idle(30);
    let army = run.army;
    let road = road_two(&run);
    let (right, left) = (run.at((7, 4)), run.at((7, 0)));
    run.step(
        Run::orders_for(
            army,
            vec![road, Stage::mainland(right), Stage::pocket(left)],
        )
        .to_vec(),
    );
    run.until_held(2500);
    assert_eq!(run.army().notice, None, "not called off");
    assert!(run.picture().iter().all(|row| row == "AAAAAAAAAA"));
}

/// 갇힌 땅을 치는 중에 다른 군이 남은 본토(적의 수도)를 차지해도, 치던 땅이 "다시 열린" 것이 아니다.
/// 수도가 있는 맵에서도 없는 맵에서도, 지목한 칸을 이미 차지했어도, 땅이 둘로 갈렸어도 그렇다.
#[test]
fn taking_the_mainland_does_not_call_off_a_running_pocket() {
    type Cell = (usize, usize);
    let cases: [(bool, Cell, &[Cell]); 4] = [
        (true, (7, 0), &[]),
        (false, (7, 0), &[]),
        (true, (5, 0), &[(5, 0)]),
        (true, (9, 0), &[(8, 0), (8, 1)]),
    ];
    for (capital, pointed, taken) in cases {
        let mut world = if capital {
            halves_with_capital()
        } else {
            halves()
        };
        let ours = world.initial_control[0];
        world.initial_control[20..60].fill(ours);
        // 남은 본토: 수도가 있으면 수도 한 칸, 없으면 위의 갇힌 땅(10칸)보다 조금 큰 열한 칸.
        let left = if capital { 59..60 } else { 49..60 };
        world.initial_control[left].fill(Some(faction(2)));
        let posts_b = [(8, 3), (9, 3), (7, 3), (6, 3), (5, 3)];
        let mut run = Run::build(world, &[&[(4, 0)], &posts_b], &[]);
        run.idle(30);
        let (a, b) = (run.army, run.others[0]);
        let mut orders = Run::orders_for(b, vec![Stage::mainland(run.at((9, 5)))]).to_vec();
        orders.extend(Run::orders_for(a, vec![Stage::pocket(run.at(pointed))]));
        run.step(orders);
        run.idle(4);
        assert_eq!(run.army().area.as_ref().map(Vec::len), Some(10));
        // 치는 동안 먼저 차지한 칸들이라고 둔다.
        for &cell in taken {
            let p = run.at(cell);
            run.state.provinces[p.index()].controller = ours;
        }
        let start = run.state.tick;
        while !run.mine((9, 5)) {
            run.idle(1);
            assert!(run.state.tick - start < 400, "the mainland never fell");
        }
        assert!(!run.mine((9, 0)), "the pocket is still being taken");
        run.until_held(800);
        assert_eq!(run.army().notice, None, "{pointed:?} called off");
        assert!(run.picture().iter().all(|row| row == "AAAAAAAAAA"));
    }
}

/// 이름만 본토가 되어 종류가 바뀐 단계를, 아직 그것을 모르는 클라이언트가 옛 종류로 실어 보내도 가진
/// 단계로 본다: 거부하지 않고, 치던 땅을 비우지 않는다.
#[test]
fn a_renamed_pocket_sent_back_with_its_old_kind_is_the_held_one() {
    let mut run = Run::build(halves_with_capital(), &[&[(4, 0), (4, 2), (4, 4)]], &[]);
    run.idle(30);
    let army = run.army;
    let p = run.at((7, 4));
    run.step(Run::orders_for(army, vec![Stage::mainland(p)]).to_vec());
    run.idle(4);
    let ground = run.army().area.clone();
    assert!(ground.is_some());
    let next = Stage::line(column(&run, 9));
    run.step(vec![Order::SetOffensiveLines {
        army,
        lines: vec![Stage::pocket(p), next.clone()],
    }]);
    assert_eq!(run.army().stages, vec![Stage::mainland(p), next]);
    assert_eq!(run.army().area, ground);
    // 같은 칸의 본토의 지목도 실려 있으면 끊길 땅의 지목은 새로 지목한 것이다: 종류를 바꾸지 않는다.
    let list = vec![
        Stage::mainland(p),
        road_two(&run),
        Stage::pocket(run.at((7, 0))),
    ];
    let again = [list.clone(), vec![Stage::pocket(p)]].concat();
    let order = command(Order::SetOffensiveLines { army, lines: again });
    assert_eq!(
        run.engine.validate(&run.state, &order),
        Err(sim::RejectReason::NotTrapped),
        "not read as the mainland it holds"
    );
    run.step(vec![Order::SetOffensiveLines {
        army,
        lines: list.clone(),
    }]);
    assert_eq!(run.army().stages, list);
}

/// 적의 수도를 이미 차지했어도, 가둘 공세선이 지워진 지목은 남은 땅으로 진격하지 않고 멈춘다: 그 땅은
/// 갇힌 적이 없다(자체 리뷰 7차).
#[test]
fn a_pocket_never_cut_off_is_called_off_after_the_capital_fell() {
    let mut world = halves_with_capital();
    world.initial_control[5 * 10 + 9] = world.initial_control[0];
    let mut run = Run::build(
        world,
        &[&[(4, 0), (4, 1)], &[(4, 2), (4, 3), (4, 4), (4, 5)]],
        &[],
    );
    run.idle(30);
    let (a, b) = (run.army, run.others[0]);
    run.step(vec![
        Order::SetOffensiveLines {
            army: b,
            lines: vec![road_two(&run)],
        },
        Order::SetOffensiveLines {
            army: a,
            lines: vec![Stage::pocket(run.at((7, 0)))],
        },
    ]);
    assert_eq!(run.army().stages.len(), 1);
    run.step(vec![Order::CancelOrders { army: b }]);
    let before = run.picture();
    run.step(vec![Order::SetExecution {
        army: a,
        executing: Execution::Offensive,
        mode: Mode::Balanced,
    }]);
    run.idle(60);
    assert_eq!(run.army().notice, Some(Notice::Stopped(Stop::Untrappable)));
    assert_eq!(run.picture(), before, "it does not push into what is left");
}

/// 본토를 치는 중에 다른 군의 길이 그 땅을 갈라도, 처음 정한 땅을 계속 친다.
#[test]
fn a_road_cutting_the_mainland_does_not_change_its_ground() {
    let mut run = Run::build(
        halves_with_capital(),
        &[&[(4, 4), (4, 5)], &[(4, 0), (4, 1), (4, 2), (4, 3)]],
        &[],
    );
    run.idle(30);
    let (a, b) = (run.army, run.others[0]);
    let mut orders = Run::orders_for(b, vec![road_two(&run)]).to_vec();
    orders.extend(Run::orders_for(a, vec![Stage::mainland(run.at((7, 4)))]));
    run.step(orders);
    run.idle(4);
    // 다른 군의 길이 아직 나지 않았어도 기다리지 않는다: 지금 이어진 땅 전체가 땅이다.
    let ground = run.army().area.clone().expect("it starts at once");
    assert_eq!(ground.len(), 30);
    let start = run.state.tick;
    while !run.mine((9, 2)) {
        run.idle(1);
        assert!(run.state.tick - start < 400, "the road never got there");
        assert_eq!(run.army().area.as_ref(), Some(&ground));
    }
    run.until_held(1500);
    assert!(run.picture().iter().all(|row| row == "AAAAAAAAAA"));
}

/// 치는 중에 공세선과 그 안쪽의 우리 칸을 잃어도 끝이 이어져 있으면 임무 안의 일이다: 그 칸을
/// 되찾으며 계속한다. 열 7의 선의 닫는 길은 열 4의 우리 땅을 지나므로 (4,3)은 정해 둔 땅이다.
#[test]
fn a_cell_of_ours_lost_inside_the_line_is_taken_back() {
    let mut run = six();
    run.attack(vec![Stage::line(column(&run, 7))]);
    run.idle(4);
    let lost = run.at((4, 3));
    assert!(run.army().area.as_ref().unwrap().contains(&lost));
    while run.state.divisions.iter().any(|d| d.location == lost) {
        run.idle(1);
    }
    // 그 칸에 우리 사단이 없을 때 적이 차지했다고 둔다(이 판에는 적 사단이 없다).
    run.state.provinces[lost.index()].controller = Some(faction(2));
    run.until_held(800);
    assert_eq!(run.army().notice, None, "not called off");
    assert!(run.mine((4, 3)), "taken back");
    assert!(run.picture().iter().all(|row| row == "AAAAAAAA.."));
}

/// 치는 중에 적이 선의 끝 너머까지 차지해 끝이 적 땅 속에 놓이면 계획이 틀어진 것이다: 공세를
/// 멈추고, 걸어 둔 다음 단계까지 지우고, 알린다.
///
/// 선은 (4,2)와만 맞닿은 적의 칸 (5,2)에서 시작해 오른쪽 끝 (9,2)까지 간다. 사단 셋은 전선의
/// 줄 1, 3, 5에 서 있어 (4,2)는 비어 있다. 공세를 명령한 틱에 (5,2)의 적 사단이 (4,2)로 들어가,
/// 우리 사단이 (5,2) 둘레에 닿기 전에 (4,2)를 차지한다.
#[test]
fn a_line_whose_end_is_cut_while_it_runs_is_called_off() {
    let mut run = Run::with_enemies(halves(), &[(4, 0), (4, 4), (4, 5)], &[(5, 2)]);
    run.idle(30);
    let pushed = run.at((4, 2));
    assert!(run.state.divisions.iter().all(|d| d.location != pushed));
    let army = run.army;
    let line = Stage::line(run.walk(&[(5, 2), (6, 2), (7, 2), (8, 2), (9, 2)]));
    let next = Stage::line(column(&run, 9));
    let mut commands: Vec<Command> = Run::orders_for(army, vec![line, next])
        .into_iter()
        .map(command)
        .collect();
    commands.push(Command {
        faction: faction(2),
        order: Order::Move {
            division: sim::DivisionId(4),
            destination: pushed,
        },
    });
    run.step_commands(&commands);
    let start = run.state.tick;
    let mut attacked = false;
    while run.army().executing == Execution::Offensive {
        attacked |= run.army().attacking();
        run.idle(1);
        assert!(run.state.tick - start < 60, "never called off");
    }
    assert!(attacked, "it was cut while it ran, not at its turn");
    let now = run.army();
    assert_eq!(now.notice, Some(Notice::Stopped(Stop::LineCut)));
    assert!(now.stages.is_empty() && now.area.is_none());
    assert!(
        !run.mine((4, 2)),
        "the enemy holds the cell next to the end"
    );
}

/// 지역 점령을 치는 중에 적이 길을 다시 열어 그 땅이 더는 갇힌 땅이 아니면, 공세를 멈추고 단계를
/// 지우고 알린다(제안 16의 대안, 이슈 #29의 총괄 댓글). 다시 갇혀도 저절로 다시 시작하지 않는다.
#[test]
fn a_pocket_that_opens_again_is_called_off() {
    let mut world = halves();
    world.factions[1].capital = Some(ProvinceId::from_index(5 * 10 + 9));
    let posts = [(4, 0), (4, 1), (4, 2), (4, 3), (4, 4), (4, 5)];
    let mut run = Run::new(world, &posts);
    run.idle(30);
    let road: Vec<(usize, usize)> = (4..10).chain((4..9).rev()).map(|x| (x, 2)).collect();
    let road = Stage::line(run.walk(&road));
    let pocket = Stage::pocket(run.at((7, 0)));
    run.attack(vec![road, pocket]);
    let start = run.state.tick;
    while run.army().stages.len() == 2 {
        run.idle(1);
        assert!(run.state.tick - start < 400);
    }
    // 다음 단계의 구역은 다음 틱의 2.2a에서 정한다.
    run.idle(1);
    assert!(run.army().attacking());
    // 길의 칸 가운데 우리 사단이 떠났고 위(갇힌 땅)와 아래(본토)가 아직 적의 땅인 칸을 적이
    // 되찾았다고 둔다(이 판에는 적 사단이 없다). 그러면 갇힌 땅이 본토와 다시 이어진다.
    let gap = loop {
        let free = (5..10).find(|&x| {
            let cell = run.at((x, 2));
            run.mine((x, 2))
                && !run.mine((x, 1))
                && !run.mine((x, 3))
                && !run.state.divisions.iter().any(|d| d.location == cell)
        });
        if let Some(x) = free {
            break (x, 2);
        }
        run.idle(1);
        assert!(run.state.tick - start < 600, "no road cell to open");
    };
    let cell = run.at(gap);
    run.state.provinces[cell.index()].controller = Some(faction(2));
    // 다음 점령(어디서든)에 본다.
    let opened = run.state.tick;
    while run.army().executing == Execution::Offensive {
        run.idle(1);
        assert!(run.state.tick - opened < 40, "it never noticed");
    }
    let now = run.army();
    assert_eq!(now.notice, Some(Notice::Stopped(Stop::Reopened)));
    assert!(now.stages.is_empty() && now.area.is_none());
    // 사단 하나가 그 칸을 다시 차지해도 저절로 다시 시작하지 않는다.
    run.send(1, 1, gap);
    run.idle(60);
    assert_eq!(run.army().executing, Execution::Hold);
}

// ---- 전부 취소(§5.8, 계획서 §6의 C4) ----

impl Run {
    fn cancel(&mut self) {
        let army = self.army;
        self.step(vec![Order::CancelOrders { army }]);
    }

    fn members(&self) -> Vec<&sim::Division> {
        self.state
            .divisions
            .iter()
            .filter(|d| d.army == Some(self.army))
            .collect()
    }
}

/// 지연 동안은 하던 일을 계속하고, 지연이 끝난 틱에 직접 이동 명령을 받은 사단까지 모두 멈춘다.
/// 후퇴 중인 사단은 후퇴를 마친다. 실행 방식과 지휘관은 그대로다.
#[test]
fn cancel_stops_the_army_after_the_delay() {
    let mut world = halves();
    world.commanders = sim::testkit::sample_commanders();
    let mut run = Run::new(world, &[(4, 0), (4, 1), (4, 2), (4, 3), (4, 4), (4, 5)]);
    let army = run.army;
    run.step(vec![Order::SetCommander {
        army,
        commander: sim::CommanderId::new(2),
    }]);
    run.idle(30);
    let road: Vec<(usize, usize)> = (4..10).chain((4..9).rev()).map(|x| (x, 2)).collect();
    let road = Stage::line(run.walk(&road));
    let pocket = Stage::pocket(run.at((7, 0)));
    run.attack(vec![road, pocket]);
    run.idle(8);
    // 사단 하나에 직접 이동 명령을 내리고, 다른 하나는 멀리 후퇴하는 중이라고 둔다.
    run.send(1, 1, (0, 5));
    let far = vec![run.at((3, 1)), run.at((2, 1)), run.at((1, 1))];
    let retreating = run
        .state
        .divisions
        .iter()
        .position(|d| d.id.0 == 2)
        .unwrap();
    run.state.divisions[retreating].retreating = true;
    run.state.divisions[retreating].path = far.into();
    run.state.divisions[retreating].location = run.at((4, 1));
    assert!(run.members().iter().any(|d| !d.path.is_empty()));
    run.cancel();
    let cancelled = run.state.tick;
    let now = run.army();
    assert!(now.front.is_empty() && now.stages.is_empty() && now.fallback.is_empty());
    assert_eq!((now.executing, now.area.clone()), (Execution::Hold, None));
    assert_eq!(now.ready_tick, cancelled + 4);
    // 지연 동안은 하던 일을 계속한다.
    run.idle(3);
    assert!(
        run.members()
            .iter()
            .any(|d| d.id.0 == 1 && !d.path.is_empty())
    );
    run.idle(1);
    assert_eq!(run.state.tick, cancelled + 4);
    for d in run.members() {
        if d.id.0 == 2 {
            assert!(!d.path.is_empty(), "the retreat goes on");
        } else {
            assert!(d.path.is_empty(), "{} stopped", d.name);
            assert_eq!(d.post, None);
        }
    }
    assert_eq!(run.army().mode, Mode::Balanced);
    assert_eq!(run.army().commander, sim::CommanderId::new(2));
}

/// 취소한 뒤 지연 안에 새 전선을 그으면, 지연이 끝난 틱에 먼저 멈추고 새 전선으로 간다.
#[test]
fn a_front_drawn_after_cancel_is_followed() {
    let mut run = six();
    run.attack(vec![Stage::line(column(&run, 7))]);
    run.idle(10);
    run.cancel();
    let army = run.army;
    let front = contact(run.engine.world(), &run.state);
    run.step(vec![Order::SetFrontLine {
        army,
        provinces: front,
    }]);
    let ready = run.army().ready_tick;
    while run.state.tick < ready {
        run.idle(1);
    }
    // 지연 동안 하던 공격의 점령으로 전선은 따라 움직였을 수 있다. 지금의 전선에 선다.
    let front = run.army().front.clone();
    assert!(!front.is_empty());
    for d in run.members() {
        let post = d.post.unwrap();
        assert!(front.contains(&post), "{}", d.name);
        assert!(
            d.location == post || d.path.back() == Some(&post),
            "{}",
            d.name
        );
    }
}

/// 바꿀 것이 없는 취소와, 멈춤이 걸린 채 다시 누른 취소는 지연을 걸지 않는다.
#[test]
fn cancel_with_nothing_to_change_changes_nothing() {
    let mut run = six();
    run.cancel();
    let first = run.army().ready_tick;
    assert_eq!(first, run.state.tick + 4);
    // 멈춤이 걸린 채(지연 안에) 다시 누른다.
    run.idle(1);
    run.cancel();
    assert_eq!(run.army().ready_tick, first);
    // 멈춘 뒤에 다시 누른다: 선도 경로도 없다.
    run.idle(10);
    assert!(run.members().iter().all(|d| d.path.is_empty()));
    let before = run.state.clone();
    run.cancel();
    assert_eq!(run.army().ready_tick, first);
    assert_eq!(run.army(), before.army(run.army).unwrap());
}

/// 지역 점령 단계도 지워진다.
#[test]
fn cancel_clears_pockets_too() {
    let mut world = halves();
    world.factions[1].capital = Some(ProvinceId::from_index(5 * 10 + 9));
    let mut run = Run::new(world, &[(4, 0), (4, 1), (4, 2)]);
    run.idle(30);
    let road: Vec<(usize, usize)> = (4..10).chain((4..9).rev()).map(|x| (x, 2)).collect();
    let road = Stage::line(run.walk(&road));
    let pocket = Stage::pocket(run.at((7, 0)));
    let army = run.army;
    run.step(vec![Order::SetOffensiveLines {
        army,
        lines: vec![road, pocket],
    }]);
    assert_eq!(run.army().stages.len(), 2);
    run.cancel();
    assert!(run.army().stages.is_empty());
}
