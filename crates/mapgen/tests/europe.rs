//! 커밋된 유럽 지도가 실제 유럽인가: 아는 도시가 제 나라의 땅에 제 방향으로 있고, 정해 둔 해협으로만
//! 바다를 건너고, 나라마다 군단이 설 국경과 스스로 도는 경제가 있다.
//!
//! 지도가 생성기와 같은지는 `committed.rs`가 본다.

#![allow(clippy::unwrap_used)]

mod common;

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use mapgen::earth::Geography;
use sim::{Command, Engine, FactionId, Order, ProvinceId, River, State, World};

fn europe() -> World {
    data::load(&common::data_dir(), "europe").unwrap()
}

/// 이름이 `name`인 칸.
fn at(world: &World, name: &str) -> ProvinceId {
    let i = world.provinces.iter().position(|p| p.name == name);
    ProvinceId::from_index(i.unwrap_or_else(|| panic!("no province is called {name}")))
}

fn holder(world: &World, p: ProvinceId) -> Option<&str> {
    let faction = world.initial_control[p.index()]?;
    Some(&world.factions[faction.index()].key)
}

#[test]
fn known_cities_are_where_they_should_be() {
    let world = europe();
    for (city, country) in [
        ("런던", "britain"),
        ("파리", "france"),
        ("베를린", "germany"),
        ("빈", "germany"),
        ("로마", "italy"),
        ("마드리드", "iberia"),
        ("바르샤바", "poland"),
        ("스톡홀름", "nordic"),
        ("모스크바", "soviet"),
        ("키이우", "soviet"),
        ("이스탄불", "turkey"),
        ("앙카라", "turkey"),
        ("카이로", "britain"),
        ("알제", "france"),
    ] {
        assert_eq!(holder(&world, at(&world, city)), Some(country), "{city}");
    }
    let place = |name| {
        let p = world.province(at(&world, name));
        (p.x, p.y)
    };
    // 서쪽에서 동쪽으로, 북쪽에서 남쪽으로.
    let east = ["마드리드", "파리", "베를린", "바르샤바", "모스크바"].map(|c| place(c).0);
    assert!(east.is_sorted(), "{east:?}");
    let south = ["스톡홀름", "베를린", "빈", "로마", "카이로"].map(|c| place(c).1);
    assert!(south.is_sorted(), "{south:?}");
    // 파리에서 베를린은 실제로 878km이고, 60km가 지도의 40km다.
    let ((x, y), (u, v)) = (place("파리"), place("베를린"));
    let km = f2(x - u, y - v).isqrt();
    assert!((570..600).contains(&km), "{km}");
}

fn f2(dx: i32, dy: i32) -> i64 {
    i64::from(dx).pow(2) + i64::from(dy).pow(2)
}

/// 알프스, 피레네, 카르파티아, 캅카스의 칸들.
const HIGH: [&str; 11] = [
    "시옹",
    "볼차노",
    "그르노블",
    "안도라라베야 북서",
    "페르피냥 서쪽",
    "트르구지우",
    "트르구무레슈 남쪽",
    "피아트라네암츠",
    "쿠타이시",
    "날치크",
    "블라디캅카스",
];

/// 육지의 칸마다 이름이 하나씩이고, 섬의 도시가 본토의 칸에 붙지 않는다.
#[test]
fn names_are_told_apart() {
    let world = europe();
    let mut seen = BTreeSet::new();
    for (i, p) in world.provinces.iter().enumerate() {
        if world.passable(ProvinceId::from_index(i)) {
            assert!(!p.name.is_empty() && seen.insert(&p.name), "{:?}", p.name);
        }
    }
    for island in ["로도스", "이라클리오"] {
        assert_eq!(holder(&world, at(&world, island)), None, "{island}");
    }
}

/// 큰 산맥은 산이고, 평원은 아니다.
#[test]
fn mountains_are_mountains() {
    let world = europe();
    let terrain = |name| {
        let p = world.province(at(&world, name));
        world.terrains[usize::from(p.terrain.0)].key.as_str()
    };
    for high in HIGH {
        assert_eq!(terrain(high), "mountain", "{high}");
    }
    for flat in ["오를레앙", "폴타바", "마그데부르크"] {
        assert_eq!(terrain(flat), "plains", "{flat}");
    }
}

/// 강가의 도시에는 큰 강이 지난다: 라인, 도나우, 비스와, 드네프르, 볼가.
#[test]
fn rivers_pass_their_cities() {
    let world = europe();
    for city in [
        "쾰른",
        "스트라스부르",
        "빈",
        "부다페스트",
        "베오그라드",
        "바르샤바",
        "키이우",
        "볼고그라드",
        "아스트라한",
    ] {
        let edges = &world.province(at(&world, city)).edges;
        assert!(
            edges.iter().any(|e| e.river == Some(River::Large)),
            "no large river at {city}"
        );
    }
}

/// 육지의 덩어리마다 그 칸들. `cut`의 짝 사이는 지나지 않는다.
fn pieces(world: &World, cut: &BTreeSet<(usize, usize)>) -> Vec<BTreeSet<usize>> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for start in 0..world.provinces.len() {
        if !world.passable(ProvinceId::from_index(start)) || !seen.insert(start) {
            continue;
        }
        let mut piece = BTreeSet::from([start]);
        let mut stack = vec![start];
        while let Some(p) = stack.pop() {
            for e in &world.province(ProvinceId::from_index(p)).edges {
                let q = e.to.index();
                if !cut.contains(&(p.min(q), p.max(q))) && seen.insert(q) {
                    piece.insert(q);
                    stack.push(q);
                }
            }
        }
        out.push(piece);
    }
    out
}

/// `from`에서 칸마다 걸음의 수. `cut`의 짝 사이는 지나지 않는다.
fn steps(world: &World, cut: &BTreeSet<(usize, usize)>, from: usize) -> Vec<Option<u32>> {
    let mut steps = vec![None; world.provinces.len()];
    steps[from] = Some(0);
    let mut queue = VecDeque::from([from]);
    while let Some(p) = queue.pop_front() {
        for e in &world.province(ProvinceId::from_index(p)).edges {
            let q = e.to.index();
            if steps[q].is_none() && !cut.contains(&(p.min(q), p.max(q))) {
                steps[q] = steps[p].map(|n| n + 1);
                queue.push_back(q);
            }
        }
    }
    steps
}

/// 걸어서 건너는 해협의 양쪽 칸.
const STRAITS: [[&str; 2]; 9] = [
    ["도버", "칼레"],
    ["지브롤터", "탕헤르"],
    ["이스탄불", "이즈미트"],
    ["겔리볼루", "차나칼레"],
    ["콜링", "오덴세"],
    ["오덴세", "코펜하겐"],
    ["코펜하겐", "말뫼"],
    ["레조칼라브리아", "메시나"],
    ["케르치", "타만"],
];

/// 해협마다 사단 하나가 한쪽에서 다른 쪽으로 걸어 건넌다. 배가 있어야 갈 곳으로는 가지 못한다.
#[test]
fn divisions_walk_across_every_strait() {
    let mut world = europe();
    let template = world.initial_divisions[0].clone();
    world.initial_divisions = STRAITS
        .iter()
        .map(|&[from, _]| {
            let location = at(&world, from);
            sim::InitialDivision {
                location,
                faction: world.initial_control[location.index()].unwrap(),
                army: None,
                ..template.clone()
            }
        })
        .collect();
    let mut engine = Engine::new(world.clone());
    let mut state = engine.initial_state(1);
    let go = |state: &State, n: usize, to: &str| Command {
        faction: state.divisions[n].faction,
        order: Order::Move {
            division: state.divisions[n].id,
            destination: at(&world, to),
        },
    };
    let overseas = [go(&state, 0, "더블린"), go(&state, 1, "칼리아리")];
    let refused = engine.step(&mut state, &overseas).rejections;
    assert_eq!(refused.len(), 2, "{refused:?}");
    let orders: Vec<Command> = STRAITS
        .iter()
        .enumerate()
        .map(|(n, [_, to])| go(&state, n, to))
        .collect();
    let refused = engine.step(&mut state, &orders).rejections;
    assert!(refused.is_empty(), "{refused:?}");
    for _ in 0..60 {
        engine.step(&mut state, &[]);
    }
    for (d, [from, to]) in state.divisions.iter().zip(STRAITS) {
        assert_eq!(d.location, at(&world, to), "{from} → {to}");
    }
}

/// 표의 해협마다 이름이 적힌 두 칸이 큰 강을 사이에 두고 맞닿는다. 그 강들을 막으면 영국, 시칠리아,
/// 핀섬, 셸란섬이 대륙에서 떨어진다. 곧 다른 바다를 건너 그리로 가는 길은 없다.
#[test]
fn the_sea_is_crossed_only_at_the_straits() {
    let world = europe();
    let straits: BTreeSet<(usize, usize)> = STRAITS
        .map(|names| {
            let [a, b] = names.map(|name| at(&world, name));
            let edge = world
                .edge(a, b)
                .unwrap_or_else(|| panic!("{names:?} touch"));
            assert_eq!(edge.river, Some(River::Large), "{names:?}");
            (a.index().min(b.index()), a.index().max(b.index()))
        })
        .into();

    let home = |pieces: &[BTreeSet<usize>], city: &str| {
        let p = at(&world, city).index();
        pieces.iter().position(|piece| piece.contains(&p)).unwrap()
    };
    let open = pieces(&world, &BTreeSet::new());
    let shut = pieces(&world, &straits);
    let mainland = home(&shut, "파리");
    for city in ["런던", "팔레르모", "오덴세", "코펜하겐"] {
        assert_eq!(home(&open, city), home(&open, "파리"), "{city}");
        assert_ne!(home(&shut, city), mainland, "{city}");
    }
    assert_ne!(home(&shut, "런던"), home(&shut, "코펜하겐"));
    // 해협 곁에 다른 건널목이 없다: 해협을 막으면 맞은편까지는 멀리 돌아가야 한다.
    for &(a, b) in &straits {
        let steps = steps(&world, &straits, a)[b];
        assert!(
            steps.is_none_or(|n| n > 10),
            "{steps:?} steps around {} - {}",
            world.provinces[a].name,
            world.provinces[b].name
        );
    }
    // 나머지 해협은 걸어서 돌아갈 수 있는 곳 사이의 지름길이다.
    for city in [
        "스톡홀름",
        "로마",
        "이스탄불",
        "앙카라",
        "카이로",
        "탕헤르",
        "케르치",
    ] {
        assert_eq!(home(&shut, city), mainland, "{city}");
    }
}

/// 걸어서 닿을 수 없는 섬은 누구의 것도 아니고, 나머지는 모두 누군가의 것이다.
#[test]
fn islands_out_of_reach_belong_to_no_one() {
    let world = europe();
    let mut pieces = pieces(&world, &BTreeSet::new());
    let reached = at(&world, "파리").index();
    let mainland = pieces.iter().position(|p| p.contains(&reached)).unwrap();
    let mainland = pieces.swap_remove(mainland);
    for p in mainland {
        assert!(
            world.initial_control[p].is_some(),
            "{}",
            world.provinces[p].name
        );
    }
    assert!(pieces.len() > 10);
    for p in pieces.into_iter().flatten() {
        let province = &world.provinces[p];
        assert_eq!(world.initial_control[p], None, "{}", province.name);
        assert_eq!(
            (province.hub, province.factory),
            (0, 0),
            "{}",
            province.name
        );
    }
}

/// 군단은 국경에 선다. 사단마다 다른 나라의 땅이 두 걸음 안에 있고(해협처럼 짧은 국경에서는 뒤의 칸에도
/// 선다), 한 칸에 넷보다 많이 서지 않는다.
#[test]
fn corps_stand_on_the_borders() {
    let world = europe();
    assert!((200..=300).contains(&world.initial_divisions.len()));
    let mut corps: BTreeMap<FactionId, BTreeSet<_>> = BTreeMap::new();
    let mut standing: BTreeMap<ProvinceId, usize> = BTreeMap::new();
    let mut posts: BTreeMap<_, Vec<ProvinceId>> = BTreeMap::new();
    for d in &world.initial_divisions {
        corps.entry(d.faction).or_default().insert(d.army.unwrap());
        *standing.entry(d.location).or_default() += 1;
        posts.entry(d.army.unwrap()).or_default().push(d.location);
        let next = |p: ProvinceId| world.province(p).edges.iter().map(|e| e.to);
        let foreign = |p: ProvinceId| {
            world.initial_control[p.index()].is_some_and(|holder| holder != d.faction)
        };
        assert!(
            next(d.location).any(|p| foreign(p) || next(p).any(foreign)),
            "{} stands away from the border",
            d.name
        );
    }
    // 한 군단은 이어진 국경에 함께 선다: 국경을 따라 이웃한 두 사단이 여섯 걸음 안이다.
    for (army, posts) in &posts {
        for pair in posts.windows(2) {
            let steps = steps(&world, &BTreeSet::new(), pair[0].index())[pair[1].index()];
            assert!(steps <= Some(6), "{army:?} jumps {steps:?} steps");
        }
    }
    // 바다 건너에도 땅이 있는 나라의 본토가 비지 않는다.
    assert!(standing.contains_key(&at(&world, "도버")));
    assert_eq!(corps.len(), world.factions.len());
    assert!(corps.values().all(|c| c.len() >= 2), "{corps:?}");
    let most = standing.iter().max_by_key(|&(_, n)| n).unwrap();
    assert!(
        *most.1 <= 4,
        "{} in {}",
        most.1,
        world.province(*most.0).name
    );
}

/// 나라마다 수도가 가장 큰 승점이고, 따로 떨어진 땅덩어리도 생산 시설과 허브가 있으면 허브마다
/// 철도로 시설에 이어진다.
#[test]
fn railways_join_the_hubs() {
    let world = europe();
    for (f, faction) in world.factions.iter().enumerate() {
        let id = FactionId::from_index(f);
        let own = |p: ProvinceId| world.initial_control[p.index()] == Some(id);
        let all = (0..world.provinces.len()).map(ProvinceId::from_index);
        let all: Vec<_> = all.filter(|&p| own(p)).collect();
        let capital = faction.capital.unwrap();
        let points = |p: ProvinceId| world.province(p).victory_points;
        assert!(all.iter().all(|&p| points(p) <= points(capital)));

        for &hub in all.iter().filter(|&&p| world.province(p).hub > 0) {
            let mut seen = BTreeSet::from([hub]);
            let mut stack = vec![hub];
            while let Some(p) = stack.pop() {
                for e in world.province(p).edges.iter().filter(|e| e.rail.is_some()) {
                    if own(e.to) && seen.insert(e.to) {
                        stack.push(e.to);
                    }
                }
            }
            assert!(
                seen.iter().any(|&p| world.province(p).factory > 0),
                "{}: no railway joins {} to a factory",
                faction.key,
                world.province(hub).name
            );
        }
    }
}

/// 표가 자료와 맞지 않으면 까닭을 알리고 만들지 않는다.
#[test]
fn a_wrong_table_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let table = common::copy_europe(dir.path());
    let to = dir.path().join("geo/europe");
    for (old, new, why) in [
        (
            "capital: Berlin",
            "capital: Atlantis",
            "the capital needs a factory",
        ),
        (
            "{Berlin: 10",
            "{Berlin: 10, Atlantis: 1",
            "no city \"Atlantis\"",
        ),
        ("land: [DEU", "land: [FRA, DEU", "\"FRA\" is given to both"),
        ("land: [DEU", "land: [XXX, DEU", "no land \"XXX\""),
        ("{facing: danube", "{facing: atlantis", "corps face unknown"),
        ("{Berlin: 10", "{Berlin: 11", "a factory is level 1 to 10"),
        ("{map: 40,", "{map: 1,", "map must be 5 to 40"),
        ("name: 독일", "name: \"독\\n일\"", "no control characters"),
        ("near: Cairo", "near: Paris", "a city without a factory"),
        // 독일의 군단은 프랑스 쪽 셋, 폴란드 쪽 둘, 도나우 쪽 하나다.
        (
            "{facing: france, count: 3}",
            "{facing: france, count: 7}",
            "germany: 10 corps, more than 9",
        ),
        (
            "{facing: france, count: 3}",
            "{facing: france, count: 18446744073709551615}",
            "more than 9",
        ),
        ("at: 52.1N 27.3E", "at: 52.1N 170E", "is off the map"),
        ("at: 52.1N 27.3E", "at: 52.1 27.3", "write a place as"),
    ] {
        assert!(table.contains(old), "{old}");
        std::fs::write(to.join("setup.yaml"), table.replacen(old, new, 1)).unwrap();
        let read = Geography::read(dir.path(), "europe").map(|_| ()); // 자료는 찍기에 길다
        let error = read.expect_err(why).to_string();
        assert!(error.contains(why), "{error}");
    }
    // 나라의 ID는 시나리오가 따옴표 없이 적는 열쇠다. 가리키는 곳까지 모두 바꿔도 거부한다.
    for bad in ["iberia: west", "Iberia", "", "-iberia", "ib\\neria"] {
        let mut renamed = table.replace("id: iberia", &format!("id: \"{bad}\""));
        renamed = renamed.replace("facing: iberia", &format!("facing: \"{bad}\""));
        std::fs::write(to.join("setup.yaml"), renamed).unwrap();
        let read = Geography::read(dir.path(), "europe").map(|_| ());
        let error = read.expect_err(bad).to_string();
        let why = format!("country id \"{bad}\": use lower case letters");
        assert!(error.contains(&why), "{error}");
    }
    let twice = table.replacen("id: iberia", "id: danube", 1);
    std::fs::write(to.join("setup.yaml"), twice).unwrap();
    let read = Geography::read(dir.path(), "europe").map(|_| ());
    let error = read.expect_err("two countries of one id").to_string();
    assert!(
        error.contains("two countries have the id \"danube\""),
        "{error}"
    );
    // 군단이 꼭 한도만큼이면 된다.
    let most = table.replacen(
        "{facing: france, count: 3}",
        "{facing: france, count: 6}",
        1,
    );
    for good in [&most, &table] {
        std::fs::write(to.join("setup.yaml"), good).unwrap();
        assert!(Geography::read(dir.path(), "europe").is_ok());
    }
    std::fs::write(to.join("land.pgm"), "P5\n1 1\n200\n\0").unwrap();
    let error = Geography::read(dir.path(), "europe")
        .unwrap_err()
        .to_string();
    assert!(error.contains("not a binary PGM"), "{error}");
}

/// 표의 두 도시가 한 칸에 들면, 하나가 수도여도 두 이름을 적고 거부한다. 그대로 만들면 뒤의 도시가
/// 앞의 도시의 시설을 덮어쓴다.
#[test]
fn two_cities_in_one_province_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let table = common::copy_europe(dir.path());
    for (old, new, why) in [
        (
            "{Berlin: 10",
            "{Berlin: 10, Potsdam: 1",
            "germany: Berlin and Potsdam are in the same province",
        ),
        (
            "Rotterdam: 4",
            "Rotterdam: 4, The Hague: 1",
            "france: Rotterdam and The Hague are in the same province",
        ),
    ] {
        assert!(table.contains(old), "{old}");
        let setup = dir.path().join("geo/europe/setup.yaml");
        std::fs::write(setup, table.replacen(old, new, 1)).unwrap();
        let geo = Geography::read(dir.path(), "europe").unwrap();
        match mapgen::earth::generate(&geo, "europe", 1, &common::rules()) {
            Ok(_) => panic!("{new}: a map was made"),
            Err(error) => assert!(error.to_string().contains(why), "{error}"),
        }
    }
}

/// 지리 자료의 이름은 경로가 아니라 `geo/` 아래의 이름이고, 첫 줄의 명령에 그대로 적힌다. 그래서
/// 지도의 이름과 같은 글자만 받는다. 그 자리에 자료가 있어도 거부한다.
#[test]
fn bad_geo_names_are_refused() {
    let root = tempfile::tempdir().unwrap();
    let data = root.path().join("data");
    common::copy_rules(&data);
    common::copy_europe(&data);
    let mut bad = vec!["../../outside", "west europe", "Europe", "./europe", "-x"];
    if cfg!(unix) {
        bad.push("west\neurope"); // 윈도우는 파일 이름에 줄바꿈을 받지 않는다
    }
    for name in bad {
        let there = data.join("geo").join(name);
        if !there.exists() {
            std::fs::create_dir_all(&there).unwrap();
            for file in std::fs::read_dir(data.join("geo/europe")).unwrap() {
                let file = file.unwrap();
                std::fs::copy(file.path(), there.join(file.file_name())).unwrap();
            }
        }
        let read = Geography::read(&data, name).map(|_| ());
        let error = read.expect_err(name).to_string();
        let why = format!("--geo {name:?}: use lower case letters");
        assert!(error.contains(&why), "{error}");
    }
    assert!(Geography::read(&data, "europe").is_ok());
}
