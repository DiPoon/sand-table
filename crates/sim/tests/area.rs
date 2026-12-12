//! 구역과 검증(attack-lines-plan.md §5.3, §5.4). 계획서 §6의 C2의 확인이다. 판은 계획서 §3의
//! 격자와 §6의 손으로 만든 판이다.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

use sim::area::{self, OpenLine, Pocket};
use sim::testkit::{add_army, edge, grid, province};
use sim::{Command, Engine, Execution, FactionId, Order, ProvinceId, RejectReason, Stage, World};

fn faction(n: u8) -> FactionId {
    FactionId::new(n).unwrap()
}

/// 그림으로 격자를 만든다: `A`는 진영 1, `C`는 진영 3, 그 밖은 진영 2. 둘레의 칸이 해안이다.
/// 좌표는 (열, 줄)이고 0부터 센다.
fn world_of(rows: &[&str]) -> World {
    let height = rows.len();
    let width = rows[0].len();
    let factions = if rows.iter().any(|row| row.contains('C')) {
        3
    } else {
        2
    };
    let mut world = grid(width, height, factions, 0);
    for (y, row) in rows.iter().enumerate() {
        for (x, ch) in row.chars().enumerate() {
            let owner = match ch {
                'A' => 1,
                'C' => 3,
                _ => 2,
            };
            world.initial_control[y * width + x] = Some(faction(owner));
        }
    }
    world
}

/// 격자의 너비. 프로빈스 번호는 `y × 너비 + x`다.
fn width(world: &World) -> usize {
    world
        .provinces
        .iter()
        .filter(|p| p.y == 0 && p.key.starts_with('g'))
        .count()
}

fn at(world: &World, (x, y): (usize, usize)) -> ProvinceId {
    ProvinceId::from_index(y * width(world) + x)
}

/// 칸들을 그은 차례 그대로.
fn walk(world: &World, cells: &[(usize, usize)]) -> Vec<ProvinceId> {
    cells.iter().map(|&c| at(world, c)).collect()
}

/// 칸들을 번호 순으로.
fn set(world: &World, cells: &[(usize, usize)]) -> Vec<ProvinceId> {
    let mut out = walk(world, cells);
    out.sort_unstable();
    out
}

/// 진영 1이 처음 모습에서 이 줄을 그었을 때의 구역.
fn area_of(world: &World, cells: &[ProvinceId]) -> Vec<ProvinceId> {
    area::line_area(world, &world.initial_control, faction(1), cells)
}

fn reversed(cells: &[ProvinceId]) -> Vec<ProvinceId> {
    cells.iter().rev().copied().collect()
}

/// 계획서 §3.1의 판: 전선이 위에서 가운데로 들어왔다가 아래로 나간다.
fn wedge_world() -> World {
    world_of(&[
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
    ])
}

/// (가): 전선의 가운데 (3,4)에서 적 땅을 지나 지도의 위쪽 끝 (9,0)까지.
const WEDGE_LINE: [(usize, usize); 11] = [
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
];

/// 선이 지나는 적의 칸 10개와 그 사이의 칸 3개.
fn wedge_area(world: &World) -> Vec<ProvinceId> {
    let mut cells: Vec<(usize, usize)> = WEDGE_LINE[1..].to_vec();
    cells.extend([(7, 0), (8, 0), (6, 1)]);
    set(world, &cells)
}

#[test]
fn a_line_from_the_front_to_the_edge_takes_the_wedge() {
    let world = wedge_world();
    let line = walk(&world, &WEDGE_LINE);
    let area = area_of(&world, &line);
    assert_eq!(area.len(), 13);
    assert_eq!(area, wedge_area(&world));
    // 거꾸로 그어도 같다.
    assert_eq!(area_of(&world, &reversed(&line)), area);
    // 닫는 길은 위쪽 끝을 따라 왼쪽으로 가서 우리 땅으로 내려온다. 적의 본토 쪽(오른쪽)을 돌지 않는다.
    let close = area::closing_path(&world, &world.initial_control, faction(1), &line).unwrap();
    assert_eq!(close[0], at(&world, (9, 0)));
    assert_eq!(*close.last().unwrap(), at(&world, (3, 4)));
    assert!(close.iter().all(|p| world.province(*p).x <= 900));
    let foreign: Vec<ProvinceId> = close
        .iter()
        .copied()
        .filter(|&p| world.initial_control[p.index()] != Some(faction(1)))
        .collect();
    assert_eq!(foreign, walk(&world, &[(9, 0), (8, 0), (7, 0)]));
}

#[test]
fn a_line_out_and_back_takes_a_narrow_road() {
    // (나): 우리 땅 안쪽 (2,4)에서 지도의 위쪽 끝까지 갔다가 옆에서 되돌아와 (4,5)에서 끝난다.
    let world = wedge_world();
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
    let line = walk(&world, &cells);
    let area = area_of(&world, &line);
    let expected: Vec<(usize, usize)> = cells
        .iter()
        .copied()
        .filter(|&c| world.initial_control[at(&world, c).index()] != Some(faction(1)))
        .collect();
    assert_eq!(area.len(), 19);
    assert_eq!(area, set(&world, &expected));
    // 길 옆의 쐐기는 남는다.
    assert!(!area.contains(&at(&world, (7, 0))));
    assert!(!area.contains(&at(&world, (6, 1))));
    assert_eq!(area_of(&world, &reversed(&line)), area);
}

#[test]
fn the_narrowest_road_and_a_broken_line() {
    let world = wedge_world();
    // 같은 칸을 되짚은 선: 지나는 세 칸만.
    let back = walk(
        &world,
        &[(3, 4), (4, 4), (5, 4), (6, 4), (5, 4), (4, 4), (3, 4)],
    );
    assert_eq!(
        area_of(&world, &back),
        set(&world, &[(4, 4), (5, 4), (6, 4)])
    );
    // 두 칸 너비로 돌아온 선: 다섯 칸.
    let wide = walk(
        &world,
        &[(3, 4), (4, 4), (5, 4), (6, 4), (6, 5), (5, 5), (4, 5)],
    );
    assert_eq!(
        area_of(&world, &wide),
        set(&world, &[(4, 4), (5, 4), (6, 4), (5, 5), (6, 5)])
    );
    assert_eq!(area_of(&world, &reversed(&wide)), area_of(&world, &wide));
    // 적 땅 안에서 끝나는 선은 받지 않는다.
    let open = walk(&world, &[(3, 4), (4, 4), (5, 4), (6, 4)]);
    assert_eq!(
        area::check_line(&world, &world.initial_control, faction(1), &open),
        Err(OpenLine::End)
    );
}

/// 계획서 §3.4·§3.5의 판: 왼쪽 다섯 열이 우리 땅이다.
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

fn column(world: &World, x: usize) -> Vec<ProvinceId> {
    (0..6).map(|y| at(world, (x, y))).collect()
}

#[test]
fn a_line_from_edge_to_edge_takes_the_band() {
    let world = halves();
    let control = &world.initial_control;
    // 여덟째 열: 여섯째부터 여덟째 열까지 18칸.
    let eighth = column(&world, 7);
    assert_eq!(
        area::check_line(&world, control, faction(1), &eighth),
        Ok(())
    );
    let band: Vec<(usize, usize)> = (5..8).flat_map(|x| (0..6).map(move |y| (x, y))).collect();
    assert_eq!(area_of(&world, &eighth), set(&world, &band));
    // 아홉째 열: 24칸. 닫는 길이 오른쪽 끝을 도는 길(남의 칸 여섯)과 왼쪽의 우리 땅을 지나는
    // 길의 무게가 같다. 우리 땅을 지나야 하므로 왼쪽을 고른다.
    let ninth = column(&world, 8);
    let wide: Vec<(usize, usize)> = (5..9).flat_map(|x| (0..6).map(move |y| (x, y))).collect();
    assert_eq!(area_of(&world, &ninth), set(&world, &wide));
    assert_eq!(area_of(&world, &reversed(&ninth)), set(&world, &wide));
}

#[test]
fn a_deep_u_on_one_coast_takes_a_road_along_the_coast() {
    let world = halves();
    // 위쪽 끝에서 내려가 옆으로 갔다가 다시 위쪽 끝으로. 두 끝이 모두 해안으로만 이어졌다.
    let u = walk(
        &world,
        &[
            (6, 0),
            (6, 1),
            (6, 2),
            (6, 3),
            (7, 3),
            (8, 3),
            (8, 2),
            (8, 1),
            (8, 0),
        ],
    );
    assert_eq!(
        area::check_line(&world, &world.initial_control, faction(1), &u),
        Ok(())
    );
    let area = area_of(&world, &u);
    // U가 둘러싼 땅과, 해안을 따라 우리 땅까지 가는 한 칸 너비의 길.
    let mut expected: Vec<(usize, usize)> = [
        (6, 0),
        (6, 1),
        (6, 2),
        (6, 3),
        (7, 3),
        (8, 3),
        (8, 2),
        (8, 1),
        (8, 0),
    ]
    .to_vec();
    expected.extend([(7, 0), (7, 1), (7, 2), (5, 0)]);
    assert_eq!(area, set(&world, &expected));
    assert_eq!(area_of(&world, &reversed(&u)), area);
}

#[test]
fn equal_closing_paths_give_one_area_whichever_end_is_drawn_first() {
    // 우리 땅 안에 적의 칸 하나((2,3)). 선은 (1,2)에서 그 왼쪽과 아래를 돌아 (3,4)까지 우리 땅만
    // 지난다. 닫는 길은 오른쪽 위로 도는 길과 선과 같은 길의 칸 수가 같다. 탐색을 번호가 작은
    // 끝에서 시작하므로 어느 쪽에서 그어도 같은 길을 고르고, 그 길은 적의 칸을 둘러싼다.
    let world = world_of(&[
        "AAAAA.....",
        "AAAAA.....",
        "AAAAA.....",
        "AA.AA.....",
        "AAAAA.....",
        "AAAAA.....",
        "AAAAA.....",
    ]);
    let around = walk(&world, &[(1, 2), (1, 3), (1, 4), (2, 4), (3, 4)]);
    let one = area_of(&world, &around);
    assert_eq!(one, set(&world, &[(2, 3)]));
    assert_eq!(area_of(&world, &reversed(&around)), one);
}

#[test]
fn a_tail_takes_one_of_two_equal_ways_only() {
    // 첫 칸과 마지막 칸이 같은 적의 해안 칸 (7,0). 우리 땅은 왼쪽(열 0~4)과 오른쪽(열 10~11)이라
    // (7,0)에서 우리 땅까지 왼쪽으로 두 칸, 오른쪽으로 두 칸이다. 동률 규칙은 번호가 작은 왼쪽을 고른다.
    let world = world_of(&[
        "AAAAA.....AA",
        "AAAAA.....AA",
        "AAAAA.....AA",
        "AAAAA.....AA",
    ]);
    let loop_line = walk(&world, &[(7, 0), (7, 1), (7, 0)]);
    assert_eq!(
        area::check_line(&world, &world.initial_control, faction(1), &loop_line),
        Ok(())
    );
    let area = area_of(&world, &loop_line);
    assert_eq!(area, set(&world, &[(5, 0), (6, 0), (7, 0), (7, 1)]));
    assert!(!area.contains(&at(&world, (8, 0))));
    assert!(!area.contains(&at(&world, (9, 0))));
}

/// 우리 땅이 해안 칸과 다리 칸 어느 것과도 이어지지 않는 판: 섬 둘((3,3)-(3,4), (6,3)-(6,4)).
fn islands() -> World {
    world_of(&[
        "..........",
        "..........",
        "..........",
        "...A..A...",
        "...A..A...",
        "..........",
        "..........",
        "..........",
    ])
}

#[test]
fn lines_without_a_closing_path() {
    let world = islands();
    let control = &world.initial_control;
    // 바다에서 바다로: 해안을 따라 우리 땅까지 가는 길이 없다.
    let across = (0..8).map(|y| at(&world, (5, y))).collect::<Vec<_>>();
    assert_eq!(
        area::check_line(&world, control, faction(1), &across),
        Err(OpenLine::Closing)
    );
    // 두 끝이 서로 다른 우리 땅에 닿은 선: 받고, 구역은 선이 지나는 남의 칸.
    let between = walk(&world, &[(3, 3), (4, 3), (5, 3), (6, 3)]);
    assert_eq!(
        area::check_line(&world, control, faction(1), &between),
        Ok(())
    );
    assert_eq!(area_of(&world, &between), set(&world, &[(4, 3), (5, 3)]));
    // 한 끝은 우리 땅, 한 끝은 해안: 받고, 구역은 선이 지나는 남의 칸.
    let out = walk(&world, &[(3, 4), (3, 5), (3, 6), (3, 7)]);
    assert_eq!(area::check_line(&world, control, faction(1), &out), Ok(()));
    assert_eq!(
        area_of(&world, &out),
        set(&world, &[(3, 5), (3, 6), (3, 7)])
    );
}

#[test]
fn a_bridge_closes_a_broken_coast() {
    // §3.1의 판에서 둘레의 (8,0)을 해안에서 빼면 다리 칸이 되어 해안이 끊긴다. 닫는 길은 그 다리
    // 칸을 건너 닫힌다. 다리 칸을 무엇보다 먼저 적게 고르면 오른쪽과 아래 둘레를 돌아 적의 땅
    // 대부분(58칸)을 감싼다. 그 회귀를 막는다.
    let mut world = wedge_world();
    let gap = at(&world, (8, 0));
    world.provinces[gap.index()].coast = false;
    let line = walk(&world, &WEDGE_LINE);
    let area = area_of(&world, &line);
    assert_eq!(area.len(), 13);
    assert_eq!(area, wedge_area(&world));
}

#[test]
fn a_cell_hanging_by_the_sea_is_taken() {
    // 생성 맵의 p0623과 같은 배치: 이웃이 선의 끝 (9,0)과 닫는 길의 적 해안 칸 (8,0)뿐인 적의 칸.
    let mut world = halves();
    let hang = world.provinces.len();
    let mut cell = province("hang".to_string());
    cell.x = 850;
    cell.y = -60;
    cell.coast = true;
    let (eight, nine) = (at(&world, (8, 0)), at(&world, (9, 0)));
    cell.edges = vec![edge(eight.index()), edge(nine.index())];
    world.provinces.push(cell);
    world.initial_control.push(Some(faction(2)));
    world.provinces[eight.index()].edges.push(edge(hang));
    world.provinces[nine.index()].edges.push(edge(hang));
    let cells = [
        (4, 2),
        (5, 2),
        (6, 2),
        (7, 2),
        (8, 2),
        (9, 2),
        (9, 1),
        (9, 0),
    ];
    let line = walk(&world, &cells);
    let area = area_of(&world, &line);
    let hang = ProvinceId::from_index(hang);
    assert!(area.contains(&hang), "{area:?}");
    // 닫는 길은 위쪽 끝을 따라 왼쪽으로 간다. 그 위의 칸이 매달린 칸이다.
    let close = area::closing_path(&world, &world.initial_control, faction(1), &line).unwrap();
    assert!(!close.contains(&hang));
    assert!(close.contains(&eight));
}

// ---- 지역 점령 ----

/// §3.5의 판: 셋째 줄에 한 칸 너비의 길이 나서 적의 땅이 위(10칸)와 아래로 갈렸다. 적의
/// 수도는 아래에 있다.
fn road_world(with_road: bool) -> World {
    let mut world = halves();
    if with_road {
        let w = width(&world);
        for x in 5..10 {
            world.initial_control[2 * w + x] = Some(faction(1));
        }
    }
    world.factions[1].capital = Some(at(&world, (9, 5)));
    world
}

#[test]
fn a_pocket_is_a_lump_cut_from_the_capital() {
    let world = road_world(true);
    let control = &world.initial_control;
    let top: Vec<(usize, usize)> = (5..10).flat_map(|x| [(x, 0), (x, 1)]).collect();
    let bottom: Vec<(usize, usize)> = (5..10).flat_map(|x| [(x, 3), (x, 4), (x, 5)]).collect();
    assert_eq!(
        area::pocket(&world, control, faction(1), at(&world, (7, 0))),
        Pocket::Trapped(set(&world, &top))
    );
    assert_eq!(
        area::pocket(&world, control, faction(1), at(&world, (7, 4))),
        Pocket::Mainland(set(&world, &bottom))
    );
    assert_eq!(
        area::pocket(&world, control, faction(1), at(&world, (2, 2))),
        Pocket::Ours
    );
    // 수도가 없으면 가장 큰 덩어리가 본토다(아래가 15칸, 위가 10칸).
    let mut world = world.clone();
    world.factions[1].capital = None;
    assert_eq!(
        area::pocket(
            &world,
            &world.initial_control,
            faction(1),
            at(&world, (7, 4))
        ),
        Pocket::Mainland(set(&world, &bottom))
    );
    assert!(matches!(
        area::pocket(
            &world,
            &world.initial_control,
            faction(1),
            at(&world, (7, 0))
        ),
        Pocket::Trapped(_)
    ));
}

// ---- 검증 ----

fn command(order: Order) -> Command {
    Command {
        faction: faction(1),
        order,
    }
}

fn stages(army: sim::ArmyId, stages: Vec<Stage>) -> Command {
    command(Order::SetOffensiveLines {
        army,
        lines: stages,
    })
}

#[test]
fn orders_with_open_lines_or_free_ground_are_refused() {
    let mut world = road_world(false);
    let a = add_army(&mut world, 0, "A");
    let mut engine = Engine::new(world.clone());
    let state = engine.initial_state(1);
    let check = |engine: &mut Engine, order: Command| engine.validate(&state, &order);

    // 끝이 적 땅 안에서 끝난다.
    let open = walk(&world, &[(4, 2), (5, 2), (6, 2)]);
    assert_eq!(
        check(&mut engine, stages(a, vec![Stage::line(open)])),
        Err(RejectReason::OpenLine)
    );
    // 이어지지 않은 줄.
    let gap = walk(&world, &[(4, 2), (6, 2), (9, 2)]);
    assert_eq!(
        check(&mut engine, stages(a, vec![Stage::line(gap)])),
        Err(RejectReason::InvalidLine)
    );
    // 같은 칸을 두 번 지나는 줄은 받는다.
    let road: Vec<(usize, usize)> = (4..10).chain((4..9).rev()).map(|x| (x, 2)).collect();
    let road = walk(&world, &road);
    assert_eq!(
        check(&mut engine, stages(a, vec![Stage::line(road.clone())])),
        Ok(())
    );
    // 갇히지 않을 땅의 지목.
    let top = at(&world, (7, 0));
    assert_eq!(
        check(&mut engine, stages(a, vec![Stage::pocket(top)])),
        Err(RejectReason::NotTrapped)
    );
    // 같은 땅을 본토로 지목하면 받는다(이슈 #29의 다섯째 댓글). 길을 먼저 낸 뒤의 갇힌 땅도,
    // 이미 우리 땅인 칸도 받는다.
    for list in [
        vec![Stage::mainland(top)],
        vec![Stage::line(road.clone()), Stage::mainland(top)],
        vec![Stage::mainland(at(&world, (2, 2)))],
    ] {
        assert_eq!(check(&mut engine, stages(a, list)), Ok(()));
    }
    // 공세선 뒤에 걸어 둔 지목은 받는다(§3.5).
    assert_eq!(
        check(
            &mut engine,
            stages(a, vec![Stage::line(road.clone()), Stage::pocket(top)])
        ),
        Ok(())
    );
    // 지목이 앞에 오면 아직 갇히지 않았다.
    assert_eq!(
        check(
            &mut engine,
            stages(a, vec![Stage::pocket(top), Stage::line(road)])
        ),
        Err(RejectReason::NotTrapped)
    );
    // 끝난 지역 점령(이미 우리 땅)을 다시 실은 명령은 받는다.
    assert_eq!(
        check(
            &mut engine,
            stages(a, vec![Stage::pocket(at(&world, (1, 1)))])
        ),
        Ok(())
    );
}

#[test]
fn a_second_line_may_end_on_the_ground_the_first_takes() {
    let mut world = wedge_world();
    let a = add_army(&mut world, 0, "A");
    let mut engine = Engine::new(world.clone());
    let state = engine.initial_state(1);
    let first = walk(&world, &WEDGE_LINE);
    // (6,1)은 첫 공세선이 차지할 칸이다. 거기서 오른쪽으로 지도의 끝까지.
    let second = walk(&world, &[(6, 1), (6, 0)]);
    let deeper = walk(&world, &[(7, 3), (8, 3), (9, 3), (10, 3), (11, 3)]);
    assert_eq!(
        engine.validate(&state, &stages(a, vec![Stage::line(deeper.clone())])),
        Err(RejectReason::OpenLine)
    );
    assert_eq!(
        engine.validate(
            &state,
            &stages(a, vec![Stage::line(first.clone()), Stage::line(deeper)])
        ),
        Ok(())
    );
    assert_eq!(
        engine.validate(
            &state,
            &stages(a, vec![Stage::line(first), Stage::line(second)])
        ),
        Ok(())
    );
}

#[test]
fn stages_the_army_holds_are_not_checked_again() {
    let mut world = wedge_world();
    let a = add_army(&mut world, 0, "A");
    let mut engine = Engine::new(world.clone());
    let mut state = engine.initial_state(1);
    // 받은 뒤 전황이 바뀌어 지금은 끝이 떨어진 단계.
    let stale = Stage::line(walk(&world, &[(3, 4), (4, 4), (5, 4), (6, 4)]));
    let fresh = Stage::line(walk(&world, &WEDGE_LINE));
    assert_eq!(
        engine.validate(&state, &stages(a, vec![stale.clone(), fresh.clone()])),
        Err(RejectReason::OpenLine)
    );
    state.armies[0].stages = vec![stale.clone()];
    assert_eq!(
        engine.validate(&state, &stages(a, vec![stale.clone(), fresh.clone()])),
        Ok(())
    );
    // 순번이 달라도 내용이 같으면 다시 보지 않는다.
    assert_eq!(
        engine.validate(&state, &stages(a, vec![fresh, stale])),
        Ok(())
    );
}

/// 진영이 셋인 판: 진영 2의 수도는 위, 진영 3의 수도는 아래에 있다. 가운데 땅(줄 2~3)은 둘째
/// 줄과 다섯째 줄에 길이 모두 나야 갇힌다.
fn two_roads_world() -> (World, [sim::ArmyId; 3]) {
    let mut world = world_of(&[
        "AAAAA.....",
        "AAAAA.....",
        "AAAAA.....",
        "AAAAA.....",
        "AAAAACCCCC",
        "AAAAACCCCC",
    ]);
    world.factions[1].capital = Some(at(&world, (9, 0)));
    world.factions[2].capital = Some(at(&world, (9, 5)));
    let armies = [
        add_army(&mut world, 0, "1"),
        add_army(&mut world, 0, "2"),
        add_army(&mut world, 0, "3"),
    ];
    (world, armies)
}

fn road_on(world: &World, y: usize) -> Stage {
    let cells: Vec<(usize, usize)> = (4..10).chain((4..9).rev()).map(|x| (x, y)).collect();
    Stage::line(walk(world, &cells))
}

#[test]
fn a_pocket_two_armies_close_from_both_sides() {
    let (world, [first, second, third]) = two_roads_world();
    let mut engine = Engine::new(world.clone());
    let middle = Stage::pocket(at(&world, (7, 2)));
    let (top, bottom) = (road_on(&world, 1), road_on(&world, 4));
    let state = engine.initial_state(1);
    // 길이 하나뿐이면 가운데는 갇히지 않는다.
    let mut one = state.clone();
    one.armies[1].stages = vec![top.clone()];
    assert_eq!(
        engine.validate(&one, &stages(first, vec![middle.clone()])),
        Err(RejectReason::NotTrapped)
    );
    // 두 군이 길을 걸어 두었으면, 지목하는 군의 번호가 작아도 커도 받는다.
    let mut both = state.clone();
    both.armies[1].stages = vec![top.clone()];
    both.armies[2].stages = vec![bottom.clone()];
    assert_eq!(
        engine.validate(&both, &stages(first, vec![middle.clone()])),
        Ok(())
    );
    let mut around = state.clone();
    around.armies[0].stages = vec![top];
    around.armies[1].stages = vec![bottom];
    assert_eq!(
        engine.validate(&around, &stages(third, vec![middle.clone()])),
        Ok(())
    );
    // 다른 군의 단계가 아직 상태에 없으면(명령이 적용되기 전) 갇히지 않았다.
    assert_eq!(
        engine.validate(&state, &stages(second, vec![middle])),
        Err(RejectReason::NotTrapped)
    );
}

#[test]
fn the_projection_uses_the_area_of_the_running_stage() {
    let mut world = wedge_world();
    let a = add_army(&mut world, 0, "A");
    let mut engine = Engine::new(world.clone());
    let mut state = engine.initial_state(1);
    let first = Stage::line(walk(&world, &WEDGE_LINE));
    // 공격 중이고 구역을 정해 두었다. 일부러 계산과 다른 구역(한 칸)을 둔다.
    let odd = vec![at(&world, (11, 9))];
    state.armies[0].stages = vec![first.clone()];
    state.armies[0].executing = Execution::Offensive;
    state.armies[0].area = Some(odd.clone());
    let index = a.index().unwrap();
    let painted =
        |control: &[Option<FactionId>], p: ProvinceId| control[p.index()] == Some(faction(1));
    let next = Stage::line(walk(&world, &[(10, 9), (11, 9)]));
    let control = area::projection(
        &world,
        &state,
        faction(1),
        index,
        &[first.clone(), next.clone()],
        1,
    );
    assert!(painted(&control, odd[0]));
    assert!(!painted(&control, at(&world, (6, 1))));
    // 맨 앞 단계를 고치는 명령에서는 정해 둔 구역을 쓰지 않는다.
    let changed = Stage::line(
        walk(&world, &WEDGE_LINE[..10])
            .into_iter()
            .chain([at(&world, (10, 1)), at(&world, (10, 0))])
            .collect(),
    );
    let control = area::projection(&world, &state, faction(1), index, &[changed, next], 1);
    assert!(!painted(&control, odd[0]));
    assert!(painted(&control, at(&world, (6, 1))));
    // 같은 입력이면 같은 모습이다.
    assert_eq!(
        area::projection(
            &world,
            &state,
            faction(1),
            index,
            std::slice::from_ref(&first),
            1
        ),
        area::projection(&world, &state, faction(1), index, &[first], 1)
    );
}
