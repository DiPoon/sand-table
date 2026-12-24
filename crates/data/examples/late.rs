//! 한 나라가 지도의 대부분을 가진 "후반"의 시나리오를 만든다. 후반의 시간을 잴 때 쓴다(docs/late-game.md).
//!
//! `cargo run --release -p data --example late <나올 디렉토리> <이름> <땅 ‰> <사단> [나라] [시나리오]`
//! (레포의 루트에서. 나라는 `iberia`, 시나리오는 `europe`이 기본값)
//!
//! 나올 디렉토리는 데이터 디렉토리의 모양이다. 규칙과 지도는 그대로 옮기고 시나리오 하나를 더 쓴다. 서버는
//! `--data <나올 디렉토리> --scenario <이름>`으로 그 판을 연다. 이름을 바꿔 부르면 크기가 다른 판이 나란히 놓인다.
//!
//! 나라는 제 땅에서 걸어서 가까운 칸부터 차지해, 여러 나라와 긴 국경을 맞댄다. 차지한 땅에 있던 상대의
//! 사단은 남은 제 땅으로 물러서고, 땅이 하나도 남지 않은 나라는 사라진다.
//! 난수를 쓰지 않으므로 같은 인자면 같은 파일이 나온다. 땅이 0이면 시나리오를 그대로 옮긴다: 처음의 판이다.

// 재는 도구다. 실패하면 그 자리에서 멈추는 것이 맞다.
#![allow(clippy::unwrap_used)]

use std::collections::VecDeque;
use std::fmt::Write;
use std::fs;
use std::path::Path;

use data::Policy;
use sim::{Army, FactionId, ProvinceId, World};

/// 군단에 들지 않은 사단의 몫(‰). 막 만들어져 아직 넣지 않은 것들이다.
const LOOSE: usize = 30;
/// 국경이 아니라 뒤쪽 허브에 선 사단의 몫(‰).
const BEHIND: usize = 250;
/// 사단 여덟의 유닛 타입. 처음의 군단과 같은 비율이다.
const KINDS: [(&str, &str); 8] = [
    ("infantry", "보병"),
    ("infantry", "보병"),
    ("infantry", "보병"),
    ("breakthrough", "돌파"),
    ("infantry", "보병"),
    ("infantry", "보병"),
    ("infantry", "보병"),
    ("armor", "기갑"),
];

/// 시나리오에 적을 사단 하나.
struct Placed {
    faction: FactionId,
    unit: String,
    name: String,
    at: ProvinceId,
    army: Option<String>,
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [out, name, share, divisions, rest @ ..] = &args[..] else {
        eprintln!("late <out dir> <name> <land permille> <divisions> [nation] [scenario]");
        std::process::exit(2);
    };
    let share: usize = share.parse().unwrap();
    let divisions: usize = divisions.parse().unwrap();
    let nation = rest.first().map_or("iberia", String::as_str);
    let scenario = rest.get(1).map_or("europe", String::as_str);

    let from = Path::new("data");
    let (world, policies) = data::load_with_policies(from, scenario).unwrap();
    let us = world.factions.iter().position(|f| f.key == nation);
    let us = FactionId::from_index(us.expect("시나리오에 있는 나라"));
    let land = world.initial_control.iter().flatten().count();

    let mut control = world.initial_control.clone();
    conquer(&world, &mut control, us, land * share / 1000);
    let border = border(&world, &control, us);
    assert!(!border.is_empty(), "맞닿은 적이 남아 있어야 한다");

    // 시나리오의 머리(지도, 재고, 항복의 기준)는 적힌 그대로 옮긴다.
    let text = fs::read_to_string(from.join(format!("scenarios/{scenario}.yaml"))).unwrap();
    let (head, _) = text.split_once("\nfactions:").unwrap();
    let head: Vec<&str> = head.lines().filter(|l| !l.starts_with('#')).collect();
    let map = head.iter().find_map(|l| l.strip_prefix("map: ")).unwrap();
    let map = map.trim_matches('"').to_string();
    let written = if share == 0 {
        text
    } else {
        let ours = place(&world, &control, us, &border, divisions);
        write(&world, &policies, &control, us, &ours, &head.join("\n"))
    };

    let out = Path::new(out);
    for dir in ["maps", "scenarios"] {
        fs::create_dir_all(out.join(dir)).unwrap();
    }
    let map = format!("maps/{map}.yaml");
    for file in ["rules.yaml", "units.yaml", "commanders.yaml", &map] {
        fs::write(out.join(file), fs::read(from.join(file)).unwrap()).unwrap();
    }
    fs::write(out.join(format!("scenarios/{name}.yaml")), written).unwrap();

    // 쓴 것을 로더로 되읽어, 서버가 여는 판의 크기를 찍는다.
    let world = data::load(out, name).unwrap();
    let us = world.factions.iter().position(|f| f.key == nation).unwrap();
    let us = FactionId::from_index(us);
    let own = |held: &Option<FactionId>| *held == Some(us);
    println!(
        "{name}: {nation} holds {} of {land} provinces ({} on the border) with {} divisions in {} corps; {} other nations with {} divisions",
        world.initial_control.iter().filter(|c| own(c)).count(),
        border.len(),
        (world.initial_divisions.iter().filter(|d| d.faction == us)).count(),
        world.armies.iter().filter(|a| a.faction == us).count(),
        world.factions.len() - 1,
        (world.initial_divisions.iter().filter(|d| d.faction != us)).count(),
    );
}

/// 걸어서 갈 수 있는 이웃.
fn roads(world: &World, p: ProvinceId) -> impl Iterator<Item = ProvinceId> {
    let edges = world.province(p).edges.iter().map(|e| e.to);
    edges.filter(|&q| world.passable(q))
}

fn all(world: &World) -> impl Iterator<Item = ProvinceId> + use<> {
    (0..world.provinces.len()).map(ProvinceId::from_index)
}

/// `us`의 땅이 `goal`칸이 될 때까지, 걸어서 가까운 남의 칸부터 차지한다. 걸어서 갈 수 없는 땅은 남는다.
fn conquer(world: &World, control: &mut [Option<FactionId>], us: FactionId, goal: usize) {
    let mut held: Vec<ProvinceId> = all(world)
        .filter(|p| control[p.index()] == Some(us))
        .collect();
    // `held`가 자라는 동안 뒤에 붙은 칸도 이어서 본다. 그래서 땅이 사방으로 고르게 퍼진다.
    let mut index = 0;
    while index < held.len() && held.len() < goal {
        for q in roads(world, held[index]) {
            let owner = control[q.index()];
            if owner.is_some() && owner != Some(us) && held.len() < goal {
                control[q.index()] = Some(us);
                held.push(q);
            }
        }
        index += 1;
    }
}

/// 땅을 빼앗긴 사단이 물러설 칸: 걸어서 가장 가까운 제 나라의 칸. 없으면 그 사단은 없어진다.
fn retreat(
    world: &World,
    control: &[Option<FactionId>],
    owner: FactionId,
    from: ProvinceId,
) -> Option<ProvinceId> {
    let mut seen = vec![false; world.provinces.len()];
    seen[from.index()] = true;
    let mut queue = VecDeque::from([from]);
    while let Some(p) = queue.pop_front() {
        if control[p.index()] == Some(owner) {
            return Some(p);
        }
        for q in roads(world, p) {
            if !seen[q.index()] {
                seen[q.index()] = true;
                queue.push_back(q);
            }
        }
    }
    None
}

/// 남의 땅과 맞닿은 우리 칸. 이웃한 칸끼리 이어지는 차례라, 앞에서부터 자르면 한 덩어리씩 나뉜다.
fn border(world: &World, control: &[Option<FactionId>], us: FactionId) -> Vec<ProvinceId> {
    let ours = |p: ProvinceId| control[p.index()] == Some(us);
    let hostile = |p: ProvinceId| roads(world, p).any(|q| control[q.index()].is_some() && !ours(q));
    let mut left: Vec<_> = all(world).filter(|&p| ours(p) && hostile(p)).collect();
    let mut out: Vec<ProvinceId> = Vec::new();
    while !left.is_empty() {
        // 마지막에 넣은 칸에서 가장 가까운 칸. 거리가 같으면 번호가 작은 칸이다.
        let at = world.province(*out.last().unwrap_or(&left[0]));
        let distance = |p: ProvinceId| {
            let there = world.province(p);
            let (dx, dy) = (i64::from(there.x - at.x), i64::from(there.y - at.y));
            dx * dx + dy * dy
        };
        let nearest = (0..left.len()).min_by_key(|&i| distance(left[i])).unwrap();
        out.push(left.remove(nearest));
    }
    out
}

/// 우리 사단을 놓는다: 군단마다 국경의 한 구간, 얼마는 뒤쪽의 허브, 얼마는 군단 없이.
fn place(
    world: &World,
    control: &[Option<FactionId>],
    us: FactionId,
    border: &[ProvinceId],
    count: usize,
) -> Vec<Placed> {
    let hub = |p: &ProvinceId| control[p.index()] == Some(us) && world.province(*p).hub > 0;
    let hubs: Vec<_> = all(world).filter(hub).collect();
    let corps = Army::MAX_CORPS;
    let mut numbers = [0; KINDS.len()];
    let mut behind = 0;
    (0..count)
        .map(|n| {
            let (unit, kind) = KINDS[n % KINDS.len()];
            // 같은 종류끼리 1부터 번호를 붙인다.
            let first = KINDS.iter().position(|k| k.0 == unit).unwrap();
            numbers[first] += 1;
            let army = n * corps / count;
            // 군단 안에서 몇 번째인가로 자리를 고른다. 군단의 첫 사단들은 국경에 선다.
            let nth = n - (army * count).div_ceil(corps);
            let size = count / corps;
            let section = border.len() * army / corps..border.len() * (army + 1) / corps;
            let section = if section.is_empty() {
                &border[..1]
            } else {
                &border[section]
            };
            let at = if nth * 1000 >= size * (1000 - BEHIND) && !hubs.is_empty() {
                behind += 1;
                hubs[behind * 7 % hubs.len()]
            } else {
                section[nth % section.len()]
            };
            Placed {
                faction: us,
                unit: unit.into(),
                name: format!("제{}{kind}사단", numbers[first]),
                at,
                army: (nth * 1000 < size * (1000 - LOOSE)).then(|| format!("late{}", army + 1)),
            }
        })
        .collect()
}

/// 시나리오 파일의 글.
fn write(
    world: &World,
    policies: &[Policy],
    control: &[Option<FactionId>],
    us: FactionId,
    ours: &[Placed],
    head: &str,
) -> String {
    let mut out = format!("# Written by crates/data/examples/late.rs\n{head}\nfactions:\n");
    let key = |f: FactionId| &world.factions[f.index()].key;
    let alive = |f: FactionId| control.contains(&Some(f));
    for (index, faction) in world.factions.iter().enumerate() {
        let id = FactionId::from_index(index);
        if !alive(id) {
            continue; // 땅이 없는 나라는 적을 수 없다
        }
        let policy = match policies[index] {
            Policy::Attack => "attack",
            Policy::Defend => "defend",
            Policy::Free => "free",
        };
        let own = all(world).filter(|p| control[p.index()] == Some(id));
        let own: Vec<_> = own.map(|p| world.province(p).key.as_str()).collect();
        writeln!(out, "  - id: {}", faction.key).unwrap();
        writeln!(out, "    name: \"{}\"", faction.name).unwrap();
        writeln!(out, "    policy: {policy}").unwrap();
        writeln!(out, "    provinces: [{}]", own.join(", ")).unwrap();
    }

    out.push_str("armies:\n");
    let others = world
        .armies
        .iter()
        .filter(|a| a.faction != us && alive(a.faction));
    for army in others {
        let faction = key(army.faction);
        let (id, name) = (&army.key, &army.name);
        writeln!(
            out,
            "  - {{id: {id}, faction: {faction}, name: \"{name}\"}}"
        )
        .unwrap();
    }
    for n in 1..=Army::MAX_CORPS {
        let faction = key(us);
        writeln!(
            out,
            "  - {{id: late{n}, faction: {faction}, name: \"제{n}군단\"}}"
        )
        .unwrap();
    }

    out.push_str("divisions:\n");
    let others = world.initial_divisions.iter().filter(|d| d.faction != us);
    let others = others.filter_map(|d| {
        let army = d.army.and_then(|id| id.index());
        Some(Placed {
            faction: d.faction,
            unit: world.unit_type(d.unit_type).key.clone(),
            name: d.name.clone(),
            at: retreat(world, control, d.faction, d.location)?,
            army: army.map(|i| world.armies[i].key.clone()),
        })
    });
    for d in others {
        out.push_str(&line(world, &d));
    }
    for d in ours {
        out.push_str(&line(world, d));
    }
    out
}

/// 사단 하나의 줄.
fn line(world: &World, division: &Placed) -> String {
    let Placed {
        faction,
        unit,
        name,
        at,
        army,
    } = division;
    let faction = &world.factions[faction.index()].key;
    let at = &world.province(*at).key;
    let army = army.as_ref().map(|a| format!(", army: {a}"));
    let army = army.unwrap_or_default();
    format!("  - {{faction: {faction}, type: {unit}, name: \"{name}\", at: {at}{army}}}\n")
}
