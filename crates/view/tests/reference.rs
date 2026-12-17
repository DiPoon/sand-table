//! 뷰의 기준 자료(`testdata/reference/views/*.txt`)가 지금의 러스트 뷰가 쓰는 것과 바이트까지
//! 같은가(docs/rust-plan.md §6의 "뷰").
//!
//! 엔진의 기준 자료와 같은 12판(세계 넷 × 판 셋, 1,500틱)을 돌리며, 진영마다 틱마다의 델타와
//! 100틱마다의 뷰 전체를 정해진 글로 적고, 그 글을 해시한 값을 파일에 적는다. 처음에는 Go
//! 엔진으로 뽑았고(R2), Go를 지운 뒤로는 러스트가 같은 바이트로 다시 쓴다. 다시 쓰는 것은
//! `#[ignore]`가 붙은 `write_reference_views`이고, 규칙을 일부러 바꾸는 날에만 부른다
//! (`make reference`, `sim::testkit::reference::REGENERATE`).
//!
//! 파일의 형식. 한 줄에 한 항목이고, 칸은 공백 하나로 나뉜다.
//!
//! ```text
//! world <세계>                  엔진의 기준 자료와 같다
//! data <데이터 해시>
//! run <시드> <스크립트 시드> <명령 비율> <틱 수>
//! factions <진영 수>
//! view <틱> <h1> … <hn>         진영마다 뷰 전체의 글의 해시(틱 0, 그다음 100틱마다)
//! delta <틱> <h1> … <hn>        진영마다 그 틱으로 오는 델타의 글의 해시
//! ```
//!
//! 해시는 글의 SHA-256 앞 8바이트를 16진수로 쓴 것이다. 글의 형식은 아래 `view_text`와
//! `delta_text`가 정한다. 끝에는 철도의 줄(`t`)과 자기 진영의 장부의 줄(`f`)이
//! 있다(델타에서는 바뀐 것만).

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use sim::codec::{Encoder, shortage_code, wait_code};
use sim::testkit::Script;
use sim::testkit::reference::{
    REGENERATE, SETUPS, Setup, TICKS, WORLDS, built_in_world, first_difference,
};
use sim::{Engine, FactionId, World};
use view::{
    ArmyView, Delta, DivisionView, FactionView, ProvinceView, RailView, RemoveReason, View,
};

fn reference_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/reference/views")
}

fn world_named(name: &str) -> World {
    built_in_world(name).unwrap_or_else(|| {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
        data::load(&dir, name).unwrap()
    })
}

fn province_line(text: &mut String, id: usize, p: &ProvinceView) {
    let controller = p.controller.map_or(0, FactionId::get);
    let (visible, in_battle) = (u8::from(p.visible), u8::from(p.in_battle));
    write!(
        text,
        "p {id} {controller} {visible} {in_battle} f{} h{}",
        p.factory, p.hub
    )
    .unwrap();
    if let Some(own) = &p.own {
        write!(
            text,
            " own s{} l{} z{} g{} d{}",
            own.stock,
            own.load,
            own.zone.map_or(-1, |p| i64::from(p.0)),
            own.gathering,
            own.delivery
        )
        .unwrap();
    }
    writeln!(text).unwrap();
}

fn rail_line(text: &mut String, r: &RailView) {
    write!(text, "t {}-{} l{}", r.a.0, r.b.0, r.level).unwrap();
    if let Some(flow) = r.flow {
        write!(text, " {flow}").unwrap();
    }
    writeln!(text).unwrap();
}

fn faction_line(text: &mut String, f: &FactionView) {
    let FactionView {
        potential,
        gathered,
        repaired,
        built,
        mustered,
        wasted,
        works,
        order,
    } = f;
    write!(
        text,
        "f p{potential} g{gathered} r{repaired} b{built} m{mustered} w{wasted}"
    )
    .unwrap();
    // 기준 자료의 스크립트는 이동만 시키므로 일과 차례는 늘 비어 있다.
    assert!(works.is_empty() && order.is_empty());
    writeln!(text).unwrap();
}

fn division_line(text: &mut String, d: &DivisionView) {
    write!(
        text,
        "d {} f{} t{} @{} s{} o{} r{}",
        d.id.0,
        d.faction.get(),
        d.unit_type.0,
        d.province.0,
        d.strength,
        d.org,
        u8::from(d.retreating)
    )
    .unwrap();
    if let Some(own) = &d.own {
        let path: Vec<String> = own.path.iter().map(|p| p.0.to_string()).collect();
        write!(
            text,
            " own g{} u{} short{} got{} path{} army{} post{} plan{} halt{} from{}",
            own.progress,
            own.supply,
            shortage_code(own.shortage),
            own.received,
            path.join(","),
            own.army.map_or(0, |a| a.0),
            own.post.map_or(-1, |p| i64::from(p.0)),
            own.planning,
            match own.halt {
                None => 0,
                Some(sim::Halt::Organization) => 1,
                Some(sim::Halt::Opposed) => 2,
            },
            own.entered_from.map_or(-1, |p| i64::from(p.0))
        )
        .unwrap();
    }
    writeln!(text, " name={}", d.name).unwrap();
}

fn army_line(text: &mut String, a: &ArmyView) {
    let assignments = |list: &[(sim::ProvinceId, sim::ArmyId)]| {
        list.iter()
            .map(|(p, c)| format!("{}:{}", p.0, c.0))
            .collect::<Vec<_>>()
            .join(",")
    };
    // 임무는 엔진과 같은 순서로 기록해 소탕 중인 영토와 양쪽 접경 칸까지 대조한다.
    let mut queue = Encoder::new();
    for mission in &a.queue {
        mission.encode(&mut queue);
    }
    writeln!(
        text,
        "a {} c{} r{} field{} dissolved{} parent{} dest{} pins{} sectors{} lost{} q{:02x?} x{} w{} name={}",
        a.id.0,
        a.commander.map_or(0, sim::CommanderId::get),
        a.ready_tick,
        u8::from(a.field),
        u8::from(a.dissolved),
        a.parent.map_or(0,|p|p.0),
        a.destination.map_or(-1, |p|i64::from(p.0)),
        assignments(&a.pins),
        assignments(&a.sectors),
        u8::from(a.sweep_lost),
        queue.into_bytes(),
        u8::from(a.running),
        wait_code(a.wait),
        a.name
    )
    .unwrap();
}

fn view_text(view: &View) -> String {
    let mut text = format!("tick {}\n", view.tick);
    for (id, p) in view.provinces.iter().enumerate() {
        province_line(&mut text, id, p);
    }
    for d in &view.divisions {
        division_line(&mut text, d);
    }
    for a in &view.armies {
        army_line(&mut text, a);
    }
    for r in &view.rails {
        rail_line(&mut text, r);
    }
    faction_line(&mut text, &view.faction);
    // 기준 자료의 판에는 제한 시간이 없다.
    assert!(view.scores.is_empty());
    text
}

fn delta_text(delta: &Delta) -> String {
    let mut text = format!("tick {}\n", delta.tick);
    for update in &delta.provinces {
        province_line(&mut text, update.id.index(), &update.view);
    }
    for r in &delta.rails {
        rail_line(&mut text, r);
    }
    for d in &delta.divisions {
        division_line(&mut text, d);
    }
    for r in &delta.removed {
        let reason = match r.reason {
            RemoveReason::Destroyed => "destroyed",
            RemoveReason::OutOfSight => "out_of_sight",
        };
        writeln!(text, "x {} {reason}", r.division.0).unwrap();
    }
    for a in &delta.armies {
        army_line(&mut text, a);
    }
    if let Some(f) = &delta.faction {
        faction_line(&mut text, f);
    }
    assert!(delta.scores.is_none());
    text
}

/// SHA-256의 앞 8바이트를 16진수로.
fn short_hash(text: &str) -> String {
    Sha256::digest(text.as_bytes())[..8]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// 판 하나를 돌려 뷰의 기준 자료 파일의 글을 만든다. 형식은 이 파일의 맨 위에 있다.
fn run_text(world_name: &str, world: World, setup: Setup) -> String {
    let factions = world.factions.len();
    let ids: Vec<FactionId> = (0..factions).map(FactionId::from_index).collect();
    let mut text = format!(
        "world {world_name}\ndata {}\nrun {} {} {} {TICKS}\nfactions {factions}\n",
        world.data_hash(),
        setup.seed,
        setup.script_seed,
        setup.rate
    );
    let views_line = |tick: u64, views: &[View]| {
        let hashes: Vec<String> = views.iter().map(|v| short_hash(&view_text(v))).collect();
        format!("view {tick} {}\n", hashes.join(" "))
    };

    let mut script = Script::new(&world, setup.script_seed);
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(setup.seed);
    let mut last: Vec<View> = ids
        .iter()
        .map(|&f| View::build(engine.world(), &state, f))
        .collect();
    text.push_str(&views_line(0, &last));
    for _ in 0..TICKS {
        let commands = script.commands(&state, setup.rate);
        let result = engine.step(&mut state, &commands);
        let mut hashes = Vec::new();
        for (faction, last) in ids.iter().zip(&mut last) {
            let current = View::build(engine.world(), &state, *faction);
            hashes.push(short_hash(&delta_text(&Delta::between(
                last,
                &current,
                &result.deaths,
            ))));
            *last = current;
        }
        writeln!(text, "delta {} {}", state.tick, hashes.join(" ")).unwrap();
        if state.tick.is_multiple_of(100) {
            text.push_str(&views_line(state.tick, &last));
        }
    }
    text
}

/// 뷰의 기준 자료 파일들: (파일 이름, 지금의 뷰가 쓰는 글). 세계와 판의 순서다.
fn view_files() -> Vec<(String, String)> {
    let mut files = Vec::new();
    for name in WORLDS {
        for setup in SETUPS {
            files.push((
                setup.file_name(name),
                run_text(name, world_named(name), setup),
            ));
        }
    }
    files
}

#[test]
fn view_reference_is_current() {
    let dir = reference_dir();
    let mut expected = Vec::new();
    for (file, text) in view_files() {
        let path = dir.join(&file);
        let committed = fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("{}: {e}. Write it with: {REGENERATE}", path.display()));
        if let Some(difference) = first_difference(&text, &committed) {
            panic!(
                "{} is not what the views give now ({difference}). If the rules changed on \
                 purpose, write the reference again: {REGENERATE}",
                path.display()
            );
        }
        expected.push(file);
    }
    let mut found: Vec<String> = fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    found.sort();
    expected.sort();
    assert_eq!(
        found, expected,
        "testdata/reference/views has files that no world writes: remove them"
    );
}

/// 뷰의 기준 자료를 다시 쓴다. 규칙을 일부러 바꾸는 날에만 `make reference`로 부른다.
#[test]
#[ignore = "writes testdata/reference/views: run it with `make reference`"]
fn write_reference_views() {
    let dir = reference_dir();
    fs::create_dir_all(&dir).unwrap();
    for (file, text) in view_files() {
        fs::write(dir.join(file), text).unwrap();
    }
}
