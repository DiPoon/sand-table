//! 구역의 기준 자료(`testdata/reference/area/`): 클라이언트의 미리보기(`client/src/area.ts`)가
//! 서버(`sim::area`)와 같은 땅을 칠하는지 Vitest가 견주는 판들(attack-lines-plan.md §6의 C5).
//!
//! 판 하나가 파일 둘이다.
//!
//! - `<이름>.static.bin`: 세계의 정적 자료(`StaticData` 메시지의 바이트). 클라이언트는 이것을
//!   접속할 때와 같은 길로 읽는다.
//! - `<이름>.json`: 처음 통제자와, 공세선마다 끝의 판정·닫는 길·구역, 지목한 칸마다 갇힘과 구역.
//!
//! 파일을 다시 쓰는 것은 `#[ignore]`가 붙은 `write_reference_area`다(`make reference`).

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

use std::collections::VecDeque;
use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;

use prost::Message;
use sim::area::{self, OpenLine, Pocket};
use sim::testkit::reference::REGENERATE;
use sim::testkit::{add_army, edge, grid, province};
use sim::{Engine, FactionId, ProvinceId, Stage, State, World};

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn area_dir() -> PathBuf {
    repo().join("testdata/reference/area")
}

fn faction(n: u8) -> FactionId {
    FactionId::new(n).unwrap()
}

/// 그림으로 격자를 만든다: `A`는 진영 1, 그 밖은 진영 2. 둘레의 칸이 해안이다.
fn world_of(name: &str, rows: &[&str]) -> World {
    let (height, width) = (rows.len(), rows[0].len());
    let mut world = grid(width, height, 2, 0);
    world.scenario = name.to_string();
    for (y, row) in rows.iter().enumerate() {
        for (x, ch) in row.chars().enumerate() {
            let owner = if ch == 'A' { 1 } else { 2 };
            world.initial_control[y * width + x] = Some(faction(owner));
        }
    }
    world
}

/// 격자의 (열, 줄)들을 프로빈스 번호로.
fn cells(width: usize, list: &[(usize, usize)]) -> Vec<ProvinceId> {
    list.iter()
        .map(|&(x, y)| ProvinceId::from_index(y * width + x))
        .collect()
}

const WEDGE: [&str; 10] = [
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
];

const HALVES: [&str; 6] = [
    "AAAAA.....",
    "AAAAA.....",
    "AAAAA.....",
    "AAAAA.....",
    "AAAAA.....",
    "AAAAA.....",
];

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

/// 판 하나: 세계, 진영 1이 그은 공세선들(진영, 줄), 지목한 칸들(진영, 칸).
struct Board {
    world: World,
    lines: Vec<(FactionId, Vec<ProvinceId>)>,
    pockets: Vec<(FactionId, ProvinceId)>,
    /// 예상 모습을 견줄 판: 진영 1의 군들의 상태와, 볼 (군의 칸 번호, k). 없으면 `None`.
    projections: Option<(State, Vec<(usize, usize)>)>,
}

fn ours(world: World, lines: Vec<Vec<ProvinceId>>) -> Board {
    Board {
        world,
        lines: lines.into_iter().map(|l| (faction(1), l)).collect(),
        pockets: Vec::new(),
        projections: None,
    }
}

fn reversed(line: &[ProvinceId]) -> Vec<ProvinceId> {
    line.iter().rev().copied().collect()
}

/// 진영 `us`의 접촉 프로빈스 `from`에서 적의 칸만 지나 가장 가까운 적의 해안 칸까지의 줄.
fn to_the_sea(world: &World, us: FactionId, from: ProvinceId) -> Option<Vec<ProvinceId>> {
    let n = world.provinces.len();
    let enemy = |p: ProvinceId| world.passable(p) && world.initial_control[p.index()] != Some(us);
    let mut previous: Vec<Option<ProvinceId>> = vec![None; n];
    let mut seen = vec![false; n];
    seen[from.index()] = true;
    let mut queue = VecDeque::from([from]);
    while let Some(here) = queue.pop_front() {
        if here != from && world.province(here).coast {
            let mut line = vec![here];
            while let Some(back) = previous[line.last().unwrap().index()] {
                line.push(back);
            }
            line.reverse();
            return Some(line);
        }
        for e in &world.province(here).edges {
            if !seen[e.to.index()] && enemy(e.to) {
                seen[e.to.index()] = true;
                previous[e.to.index()] = Some(here);
                queue.push_back(e.to);
            }
        }
    }
    None
}

fn boards() -> Vec<Board> {
    let mut out = Vec::new();

    // §3.1~§3.3: 쐐기, 좁은 길, 되짚은 선, 두 칸 너비, 끊긴 선.
    let world = world_of("wedge", &WEDGE);
    let w = 12;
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
    let road: Vec<(usize, usize)> = up.iter().chain(&down).copied().collect();
    let wedge = cells(w, &WEDGE_LINE);
    out.push(ours(
        world,
        vec![
            wedge.clone(),
            reversed(&wedge),
            cells(w, &road),
            cells(w, &[(3, 4), (4, 4), (5, 4), (6, 4), (5, 4), (4, 4), (3, 4)]),
            cells(w, &[(3, 4), (4, 4), (5, 4), (6, 4), (6, 5), (5, 5), (4, 5)]),
            cells(w, &[(3, 4), (4, 4), (5, 4), (6, 4)]),
        ],
    ));

    // 다리 칸으로 닫히는 판: §3.1의 둘레에서 (8,0)을 해안에서 뺀다.
    let mut world = world_of("wedge-bridge", &WEDGE);
    world.provinces[8].coast = false;
    out.push(ours(world, vec![wedge]));

    // §3.4: 끝에서 끝까지, 같은 해안 쪽의 U.
    let world = world_of("halves", &HALVES);
    let w = 10;
    let column = |x: usize| cells(w, &(0..6).map(|y| (x, y)).collect::<Vec<_>>());
    let u = cells(
        w,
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
    out.push(ours(
        world,
        vec![
            column(7),
            column(8),
            reversed(&column(8)),
            u.clone(),
            reversed(&u),
        ],
    ));

    // §3.5: 길이 난 뒤의 갇힌 땅과 본토. 적의 수도는 아래에 있다.
    let mut world = world_of("road", &HALVES);
    for x in 5..10 {
        world.initial_control[2 * w + x] = Some(faction(1));
    }
    world.factions[1].capital = Some(ProvinceId::from_index(5 * w + 9));
    out.push(Board {
        world,
        lines: Vec::new(),
        projections: None,
        pockets: [(7, 0), (7, 4), (2, 2), (5, 1)]
            .iter()
            .map(|&(x, y)| (faction(1), ProvinceId::from_index(y * w + x)))
            .collect(),
    });

    // 꼬리: 첫 칸과 마지막 칸이 같은 적의 해안 칸이고, 우리 땅까지 같은 값의 길이 둘이다.
    let world = world_of(
        "tail",
        &[
            "AAAAA.....AA",
            "AAAAA.....AA",
            "AAAAA.....AA",
            "AAAAA.....AA",
        ],
    );
    out.push(ours(world, vec![cells(12, &[(7, 0), (7, 1), (7, 0)])]));

    // 값이 같은 닫는 길이 둘: 우리 땅 안의 적 칸을 양쪽으로 돈다.
    let world = world_of(
        "around",
        &[
            "AAAAA.....",
            "AAAAA.....",
            "AAAAA.....",
            "AA.AA.....",
            "AAAAA.....",
            "AAAAA.....",
            "AAAAA.....",
        ],
    );
    let around = cells(10, &[(1, 2), (1, 3), (1, 4), (2, 4), (3, 4)]);
    out.push(ours(world, vec![around.clone(), reversed(&around)]));

    // 닫는 길이 없는 판: 우리 땅이 해안 칸과 다리 칸 어느 것과도 이어지지 않는다.
    let world = world_of(
        "islands",
        &[
            "..........",
            "..........",
            "..........",
            "...A..A...",
            "...A..A...",
            "..........",
            "..........",
            "..........",
        ],
    );
    out.push(ours(
        world,
        vec![
            cells(10, &(0..8).map(|y| (5, y)).collect::<Vec<_>>()),
            cells(10, &[(3, 3), (4, 3), (5, 3), (6, 3)]),
            cells(10, &[(3, 4), (3, 5), (3, 6), (3, 7)]),
        ],
    ));

    // 바다 쪽에 매달린 칸: 이웃이 선의 끝과 닫는 길의 적 해안 칸뿐인 칸.
    let mut world = world_of("hang", &HALVES);
    let hang = world.provinces.len();
    let mut cell = province("hang".to_string());
    (cell.x, cell.y, cell.coast) = (850, -60, true);
    cell.edges = vec![edge(8), edge(9)];
    world.provinces.push(cell);
    world.initial_control.push(Some(faction(2)));
    world.provinces[8].edges.push(edge(hang));
    world.provinces[9].edges.push(edge(hang));
    out.push(ours(
        world,
        vec![cells(
            w,
            &[
                (4, 2),
                (5, 2),
                (6, 2),
                (7, 2),
                (8, 2),
                (9, 2),
                (9, 1),
                (9, 0),
            ],
        )],
    ));

    // 생성 맵(시드 1): 두 진영의 접촉 프로빈스마다 가장 가까운 적의 바닷가까지 그은 선.
    let world = data::load(&repo().join("data"), "generated").unwrap();
    let mut board = Board {
        lines: Vec::new(),
        pockets: Vec::new(),
        projections: None,
        world,
    };
    let world = &board.world;
    for index in 0..world.factions.len() {
        let us = FactionId::from_index(index);
        for p in 0..world.provinces.len() {
            let from = ProvinceId::from_index(p);
            let contact = world.initial_control[p] == Some(us)
                && world.province(from).edges.iter().any(|e| {
                    world.passable(e.to) && world.initial_control[e.to.index()] != Some(us)
                });
            if let Some(line) = contact.then(|| to_the_sea(world, us, from)).flatten() {
                board.lines.push((us, line));
            }
        }
        // 적의 수도를 지목하면 본토다.
        for (other, f) in world.factions.iter().enumerate() {
            if other != index
                && let Some(capital) = f.capital
            {
                board.pockets.push((us, capital));
            }
        }
    }
    out.push(board);
    out.push(projection_board());
    out.push(lake_board());
    out
}

/// 갇혔지만 우리 땅과 맞닿지 않는 땅: 오른쪽 위의 두 칸이 호수에 둘러싸였다.
fn lake_board() -> Board {
    let mut world = world_of("lake", &HALVES);
    world.factions[1].capital = Some(ProvinceId::from_index(59));
    world.terrains.push(sim::Terrain {
        key: "lake".to_string(),
        name: "Lake".to_string(),
        move_cost: 0,
        defense_bonus: 0,
        combat_width: 0,
        passable: false,
    });
    for p in [7, 17, 18, 19] {
        world.provinces[p].terrain = sim::TerrainId(1);
        world.provinces[p].coast = false;
    }
    Board {
        world,
        lines: Vec::new(),
        pockets: vec![
            (faction(1), ProvinceId::from_index(9)),
            (faction(1), ProvinceId::from_index(25)),
        ],
        projections: None,
    }
}

/// 예상 모습 P(A, k)를 견줄 판: 진영이 셋이고(진영 2의 수도는 위, 진영 3의 수도는 아래), 아무도
/// 통제하지 않는 칸이 하나 있다. 진영 1의 군 넷: 1군은 둘째 줄의 길을 실행 중이고(땅을 정해
/// 두었다), 2군은 다섯째 줄의 길과 가운데의 지목을 걸어 두었고, 3군은 2군의 땅에 기대는 선과 열 7의
/// 공세선을, 4군은 본토의 지목과 혼자 서는 짧은 공세선을 걸어 두었다.
fn projection_board() -> Board {
    let mut world = grid(10, 6, 3, 0);
    world.scenario = "projection".to_string();
    let rows = [
        "AAAAA.....",
        "AAAAA.....",
        "AAAAA.....",
        "AAAAA..-..",
        "AAAAACCCCC",
        "AAAAACCCCC",
    ];
    for (y, row) in rows.iter().enumerate() {
        for (x, ch) in row.chars().enumerate() {
            world.initial_control[y * 10 + x] = match ch {
                'A' => Some(faction(1)),
                'C' => Some(faction(3)),
                '-' => None,
                _ => Some(faction(2)),
            };
        }
    }
    world.factions[1].capital = Some(ProvinceId::from_index(9));
    world.factions[2].capital = Some(ProvinceId::from_index(59));
    let armies: Vec<sim::ArmyId> = (0..4)
        .map(|k| add_army(&mut world, 0, &format!("A{k}")))
        .collect();
    let mut engine = Engine::new(world.clone());
    let mut state = engine.initial_state(1);
    let road = |y: usize| -> Stage {
        let walk: Vec<(usize, usize)> = (4..10).chain((4..9).rev()).map(|x| (x, y)).collect();
        Stage::line(cells(10, &walk))
    };
    let first = road(1);
    let control = world.initial_control.clone();
    let ground = area::line_ground(&world, &control, faction(1), &first.provinces);
    let a = &mut state.armies[armies[0].index().unwrap()];
    a.stages = vec![first];
    a.executing = sim::Execution::Offensive;
    a.area = Some(ground);
    state.armies[armies[1].index().unwrap()].stages =
        vec![road(4), Stage::pocket(ProvinceId::from_index(2 * 10 + 7))];
    // 3군의 첫 공세선은 아무도 통제하지 않는 (7,3)에서 시작해 2군의 길 위를 지나 아래 끝까지 간다.
    // 혼자서는 끝이 이어지지 않아(2군의 땅에 기댄다) 다른 군의 예상 모습에 칠하지 않고, 그 뒤의 열 7도
    // 3군이 기다리지 않고는 닿을 수 없어 칠하지 않는다.
    let column: Vec<(usize, usize)> = (0..6).map(|y| (7, y)).collect();
    let leaning = Stage::line(cells(10, &[(7, 3), (7, 4), (7, 5)]));
    state.armies[armies[2].index().unwrap()].stages =
        vec![leaning, Stage::line(cells(10, &column))];
    // 4군은 본토의 지목을 기다리지 않고 마칠 수 있으므로, 그 뒤의 공세선은 다른 군의 예상 모습에
    // 칠한다. 본토의 지목이 차지할 땅은 칠하지 않는다.
    state.armies[armies[3].index().unwrap()].stages = vec![
        Stage::mainland(ProvinceId::from_index(7)),
        Stage::line(cells(10, &[(4, 0), (5, 0), (6, 0)])),
    ];
    Board {
        world,
        lines: Vec::new(),
        pockets: Vec::new(),
        projections: Some((
            state,
            vec![
                (0, 0),
                (0, 1),
                (1, 0),
                (1, 1),
                (1, 2),
                (2, 0),
                (2, 1),
                (2, 2),
                (3, 1),
                (3, 2),
            ],
        )),
    }
}

fn ids(list: &[ProvinceId]) -> String {
    let parts: Vec<String> = list.iter().map(|p| p.0.to_string()).collect();
    format!("[{}]", parts.join(","))
}

/// 판 하나의 JSON. 키의 순서와 줄바꿈까지 늘 같게 손으로 쓴다.
fn board_json(board: &Board) -> String {
    let world = &board.world;
    let control = &world.initial_control;
    let mut out = String::from("{\n");
    let owners: Vec<String> = control
        .iter()
        .map(|c| c.map_or(0, FactionId::get).to_string())
        .collect();
    writeln!(out, "  \"control\": [{}],", owners.join(",")).unwrap();
    out.push_str("  \"lines\": [");
    for (k, (us, line)) in board.lines.iter().enumerate() {
        let check = match area::check_line(world, control, *us, line) {
            Ok(()) => "ok",
            Err(OpenLine::End) => "end",
            Err(OpenLine::Closing) => "closing",
        };
        let closing =
            area::closing_path(world, control, *us, line).map_or("null".to_string(), |c| ids(&c));
        let taken = area::line_area(world, control, *us, line);
        let sep = if k == 0 { "\n" } else { ",\n" };
        write!(
            out,
            "{sep}    {{\"faction\": {}, \"provinces\": {}, \"check\": \"{check}\", \"closing\": {closing}, \"area\": {}}}",
            us.get(),
            ids(line),
            ids(&taken)
        )
        .unwrap();
    }
    out.push_str("\n  ],\n  \"pockets\": [");
    for (k, &(us, p)) in board.pockets.iter().enumerate() {
        let (kind, taken) = match area::pocket(world, control, us, p) {
            Pocket::Ours => ("ours", Vec::new()),
            Pocket::Mainland(taken) => ("mainland", taken),
            Pocket::OutOfReach => ("outOfReach", Vec::new()),
            Pocket::Trapped(taken) => ("trapped", taken),
        };
        let sep = if k == 0 { "\n" } else { ",\n" };
        write!(
            out,
            "{sep}    {{\"faction\": {}, \"province\": {}, \"kind\": \"{kind}\", \"area\": {}}}",
            us.get(),
            p.0,
            ids(&taken)
        )
        .unwrap();
    }
    out.push_str("\n  ]");
    if let Some((state, cases)) = &board.projections {
        out.push_str(",\n  \"armies\": [");
        for (k, army) in state.armies.iter().enumerate() {
            let stages: Vec<String> = army
                .stages
                .iter()
                .map(|stage| {
                    let kind = match stage.kind {
                        sim::StageKind::Line => "line",
                        sim::StageKind::Pocket => "pocket",
                        sim::StageKind::Mainland => "mainland",
                    };
                    format!(
                        "{{\"kind\": \"{kind}\", \"provinces\": {}}}",
                        ids(&stage.provinces)
                    )
                })
                .collect();
            let area = army.area.as_ref().map_or("null".to_string(), |a| ids(a));
            let executing = i32::from(proto::convert::execution_message(army.executing));
            let sep = if k == 0 { "\n" } else { ",\n" };
            write!(
                out,
                "{sep}    {{\"id\": {}, \"faction\": {}, \"executing\": {executing}, \"stages\": [{}], \"area\": {area}}}",
                army.id.0,
                army.faction.get(),
                stages.join(", ")
            )
            .unwrap();
        }
        out.push_str("\n  ],\n  \"projections\": [");
        for (k, &(index, upto)) in cases.iter().enumerate() {
            let army = &state.armies[index];
            let picture = area::projection(world, state, army.faction, index, &army.stages, upto);
            let owners: Vec<String> = picture
                .iter()
                .map(|c| c.map_or(0, FactionId::get).to_string())
                .collect();
            let sep = if k == 0 { "\n" } else { ",\n" };
            write!(
                out,
                "{sep}    {{\"army\": {}, \"k\": {upto}, \"control\": [{}]}}",
                army.id.0,
                owners.join(",")
            )
            .unwrap();
        }
        out.push_str("\n  ]");
    }
    out.push_str("\n}\n");
    out
}

/// (파일 이름, 바이트) 모두.
fn files() -> Vec<(String, Vec<u8>)> {
    let mut files = Vec::new();
    for board in boards() {
        let name = board.world.scenario.clone();
        let bytes = proto::convert::static_data(&board.world).encode_to_vec();
        files.push((format!("{name}.static.bin"), bytes));
        files.push((format!("{name}.json"), board_json(&board).into_bytes()));
    }
    files
}

#[test]
fn area_reference_is_current() {
    let dir = area_dir();
    let mut expected = Vec::new();
    for (file, bytes) in files() {
        let path = dir.join(&file);
        let committed = fs::read(&path)
            .unwrap_or_else(|e| panic!("{}: {e}. Write it with: {REGENERATE}", path.display()));
        assert!(
            committed == bytes,
            "{} is not what the server writes now. If the rules changed on purpose, write the \
             reference again: {REGENERATE}",
            path.display()
        );
        expected.push(file);
    }
    let mut found: Vec<String> = fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    found.sort();
    expected.sort();
    assert_eq!(found, expected, "testdata/reference/area has stray files");
}

/// 구역의 기준 자료를 다시 쓴다. 규칙을 일부러 바꾸는 날에만 `make reference`로 부른다.
#[test]
#[ignore = "writes testdata/reference/area: run it with `make reference`"]
fn write_reference_area() {
    let dir = area_dir();
    fs::create_dir_all(&dir).unwrap();
    for (file, bytes) in files() {
        fs::write(dir.join(file), bytes).unwrap();
    }
}
