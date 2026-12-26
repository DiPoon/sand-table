//! 커밋된 유럽 지도가 실제 유럽인가: 아는 도시가 제 나라의 땅에 제 방향으로 있고, 해협마다 막을 수 있는
//! 바다 한 칸이 있고, 나라마다 군단이 설 국경과 스스로 도는 경제가 있다.
//!
//! 지도가 생성기와 같은지는 `committed.rs`가 본다.

#![allow(clippy::unwrap_used)]

mod common;

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use mapgen::earth::Geography;
use sim::testkit::order_to;
use sim::{Command, Engine, FactionId, Order, ProvinceId, River, World};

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
    assert_eq!(world.surrender_below, Some(200), "항복하는 판이다");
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

/// 육지의 덩어리마다 그 칸들.
fn pieces(world: &World) -> Vec<BTreeSet<usize>> {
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
                if seen.insert(q) {
                    piece.insert(q);
                    stack.push(q);
                }
            }
        }
        out.push(piece);
    }
    out
}

/// `from`에서 칸마다 걸음의 수.
fn steps(world: &World, from: usize) -> Vec<Option<u32>> {
    let mut steps = vec![None; world.provinces.len()];
    steps[from] = Some(0);
    let mut queue = VecDeque::from([from]);
    while let Some(p) = queue.pop_front() {
        for e in &world.province(ProvinceId::from_index(p)).edges {
            let q = e.to.index();
            if steps[q].is_none() {
                steps[q] = steps[p].map(|n| n + 1);
                queue.push_back(q);
            }
        }
    }
    steps
}

/// 해협의 양쪽 칸.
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

/// 두 칸 사이의 해협: 둘에 함께 닿는 바다 가운데, 둘의 한가운데에 가장 가까운 칸.
fn strait(world: &World, names: [&str; 2]) -> ProvinceId {
    let [a, b] = names.map(|name| world.province(at(world, name)));
    let off = |p: ProvinceId| {
        let p = world.province(p);
        f2(2 * p.x - a.x - b.x, 2 * p.y - a.y - b.y)
    };
    let shared = a.lanes.iter().map(|lane| lane.to);
    let shared = shared.filter(|sea| b.lanes.iter().any(|lane| lane.to == *sea));
    (shared.min_by_key(|&sea| off(sea))).unwrap_or_else(|| panic!("no sea between {names:?}"))
}

/// `shut`를 지나지 않고 바다로만 갈 때, `from`의 앞바다에서 닿는 바다 칸들.
fn waters(world: &World, shut: &[ProvinceId], from: &str) -> BTreeSet<ProvinceId> {
    let seas = |p: ProvinceId| {
        let lanes = world.province(p).lanes.iter().map(|lane| lane.to);
        lanes.filter(|&q| world.is_sea(q) && !shut.contains(&q))
    };
    let mut stack: Vec<_> = seas(at(world, from)).collect();
    let mut seen: BTreeSet<_> = stack.iter().copied().collect();
    while let Some(p) = stack.pop() {
        stack.extend(seas(p).filter(|&q| seen.insert(q)));
    }
    seen
}

/// `from`의 앞바다에서 `to`의 해안에 배로 닿는가.
fn sails(world: &World, shut: &[ProvinceId], from: &str, to: &str) -> bool {
    let reached = waters(world, shut, from);
    let lanes = &world.province(at(world, to)).lanes;
    lanes.iter().any(|lane| reached.contains(&lane.to))
}

/// 해협의 양쪽은 맞닿지 않는다. 가운데의 바다 한 칸으로 사단이 건너고, 군함이 그 칸 하나를 막으면 바다가 갈라진다.
#[test]
fn every_strait_is_one_sea_that_can_be_shut() {
    let world = europe();
    let mut shut = BTreeMap::new();
    for names in STRAITS {
        let [a, b] = names.map(|name| at(&world, name));
        assert!(world.edge(a, b).is_none(), "{names:?} touch");
        shut.insert(names, strait(&world, names));
    }
    let shut = |names| std::slice::from_ref(&shut[&names]).to_vec();
    for (from, to) in [
        ("리스본", "알제"),
        ("아테네", "오데사"),
        ("오데사", "로스토프나도누"),
        ("런던", "스톡홀름"),
    ] {
        assert!(sails(&world, &[], from, to), "{from} → {to}");
    }
    for (names, from, to) in [
        (["지브롤터", "탕헤르"], "리스본", "알제"),
        (["이스탄불", "이즈미트"], "아테네", "오데사"),
        (["겔리볼루", "차나칼레"], "아테네", "오데사"),
        (["케르치", "타만"], "오데사", "로스토프나도누"),
    ] {
        assert!(!sails(&world, &shut(names), from, to), "{names:?}");
    }
    // 발트해의 입구는 셋이다. 둘만 막으면 나머지 하나로 지난다.
    let belts = [
        ["콜링", "오덴세"],
        ["오덴세", "코펜하겐"],
        ["코펜하겐", "말뫼"],
    ]
    .map(|names| shut(names)[0]);
    assert!(!sails(&world, &belts, "런던", "스톡홀름"));
    for open in 0..3 {
        let two: Vec<_> = (0..3).filter(|&k| k != open).map(|k| belts[k]).collect();
        assert!(sails(&world, &two, "런던", "스톡홀름"), "{open}");
    }
}

/// 해협마다 사단 하나가 한쪽에서 다른 쪽으로 배를 타고 건넌다. 걸어서는 섬으로 가지 못한다.
#[test]
fn divisions_sail_across_every_strait() {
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
    for (n, island) in [(0, "칼레"), (4, "오덴세"), (7, "메시나")] {
        let on_foot = order_to(&world, &state, state.divisions[n].id, at(&world, island));
        assert!(on_foot.is_none(), "{island}");
    }
    let orders: Vec<Command> = (state.divisions.iter().zip(STRAITS))
        .map(|(d, names)| Command {
            faction: d.faction,
            order: Order::March {
                division: d.id,
                path: vec![strait(&world, names), at(&world, names[1])],
                afresh: true,
            },
        })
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

/// 대륙과, 거기서 해협으로 이어지는 섬에만 나라가 있다. 나머지 섬은 주인도 시설도 없다.
#[test]
fn only_islands_beyond_the_straits_belong_to_a_country() {
    let world = europe();
    let mut size = BTreeMap::new();
    let mut unowned = 0;
    for piece in pieces(&world) {
        let named = ["파리", "런던", "메시나", "코펜하겐", "오덴세"];
        let name = (named.into_iter()).find(|name| piece.contains(&at(&world, name).index()));
        if let Some(name) = name {
            size.insert(name, piece.len());
        } else {
            unowned += 1;
        }
        for p in piece {
            let province = &world.provinces[p];
            let held = world.initial_control[p].is_some();
            assert_eq!(held, name.is_some(), "{}", province.name);
            let works = province.hub > 0 || province.factory > 0;
            assert!(held || !works, "{}", province.name);
        }
    }
    assert!(size["파리"] > 3000 && unowned > 10);
    size.remove("파리");
    let islands = [("런던", 63), ("메시나", 6), ("코펜하겐", 4), ("오덴세", 1)];
    assert_eq!(size, BTreeMap::from(islands));
}

/// 나라마다 제 항구의 앞바다에 군함이 있고, 영국의 것이 가장 많다.
#[test]
fn every_country_has_a_fleet_off_its_ports() {
    let world = europe();
    let mut fleets: BTreeMap<&str, usize> = BTreeMap::new();
    for d in &world.initial_divisions {
        let naval = world.unit_type(d.unit_type).naval;
        assert_eq!(naval, world.is_sea(d.location), "{}", d.name);
        if naval {
            assert_eq!(d.army, None);
            let key = &world.factions[d.faction.index()].key;
            *fleets.entry(key).or_default() += 1;
        }
    }
    assert_eq!(fleets.len(), world.factions.len(), "{fleets:?}");
    let most = fleets.remove("britain").unwrap();
    assert!(fleets.values().all(|&n| n < most), "{most} {fleets:?}");
}

/// 군단은 국경에 선다. 사단마다 다른 나라의 땅이 두 걸음 안에 있고(짧은 국경에서는 뒤의 칸에도 선다), 바다 건너의
/// 나라를 마주 보는 군단은 그 나라에 닿은 바다의 해안에서 두 걸음 안에 선다. 한 칸에 넷보다 많이 서지 않는다.
#[test]
fn corps_stand_on_the_borders() {
    let world = europe();
    let troops: Vec<_> = (world.initial_divisions.iter())
        .filter(|d| !world.unit_type(d.unit_type).naval)
        .collect();
    assert!((200..=300).contains(&troops.len()));
    let [home, jutland] = ["런던", "콜링"].map(|name| {
        let p = at(&world, name).index();
        // 콜링은 대륙에 붙어 있으므로 제 나라의 땅만 따라간다.
        let same = |q: &usize| world.initial_control[*q] == world.initial_control[p];
        let piece = (pieces(&world).into_iter()).find(|piece| piece.contains(&p));
        let steps = steps(&world, p);
        let piece = piece.unwrap().into_iter().filter(same);
        piece
            .filter(|&q| steps[q] <= Some(9))
            .collect::<BTreeSet<_>>()
    });
    let mut corps: BTreeMap<FactionId, BTreeSet<_>> = BTreeMap::new();
    let mut standing: BTreeMap<ProvinceId, usize> = BTreeMap::new();
    let mut posts: BTreeMap<_, Vec<ProvinceId>> = BTreeMap::new();
    for d in troops {
        corps.entry(d.faction).or_default().insert(d.army.unwrap());
        *standing.entry(d.location).or_default() += 1;
        posts.entry(d.army.unwrap()).or_default().push(d.location);
        let next = |p: ProvinceId| world.province(p).edges.iter().map(|e| e.to);
        let foreign = |p: ProvinceId| {
            world.initial_control[p.index()].is_some_and(|holder| holder != d.faction)
        };
        // 영국 본섬의 군단은 프랑스와 바다를 사이에 둔다.
        let shore = |p: ProvinceId| world.province(p).lanes.iter().map(|lane| lane.to);
        let across = |p: ProvinceId| shore(p).any(|sea| shore(sea).any(foreign));
        let faces = |p: ProvinceId| match home.contains(&d.location.index()) {
            true => across(p),
            false => next(p).any(foreign),
        };
        // 유틀란트의 국경은 콜링 한 칸이라, 군단이 그 뒤로 두 줄까지 선다.
        let behind = |p: ProvinceId| next(p).any(faces);
        let near = match jutland.contains(&d.location.index()) {
            true => next(d.location).any(behind),
            false => faces(d.location) || behind(d.location),
        };
        assert!(near, "{} stands away from the border", d.name);
    }
    // 한 군단은 이어진 국경에 함께 선다: 국경을 따라 이웃한 두 사단이 여섯 걸음 안이다.
    for (army, posts) in &posts {
        for pair in posts.windows(2) {
            let steps = steps(&world, pair[0].index())[pair[1].index()];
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

/// 따로 떨어진 땅덩어리도 생산 시설과 허브가 있으면 허브마다 철도로 시설에 이어진다. 시설이 없는 땅덩어리의 허브는
/// 항구다. 바다로만 실어 올 수 있기 때문이다.
#[test]
fn railways_join_the_hubs() {
    let world = europe();
    for (f, faction) in world.factions.iter().enumerate() {
        let id = FactionId::from_index(f);
        let own = |p: ProvinceId| world.initial_control[p.index()] == Some(id);
        let all = (0..world.provinces.len()).map(ProvinceId::from_index);
        let all: Vec<_> = all.filter(|&p| own(p)).collect();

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
            let mut land = BTreeSet::from([hub]);
            let mut stack = vec![hub];
            while let Some(p) = stack.pop() {
                let edges = world.province(p).edges.iter().map(|e| e.to);
                stack.extend(edges.filter(|&q| own(q) && land.insert(q)));
            }
            let works = |p: &ProvinceId| world.province(*p).factory > 0;
            if !land.iter().any(works) {
                let coast = |p: &&ProvinceId| world.province(**p).coast;
                assert!(
                    seen.iter().any(|p| coast(&p)),
                    "{}",
                    world.province(hub).name
                );
                continue;
            }
            assert!(
                seen.iter().any(works),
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
            "center: Berlin",
            "center: Atlantis",
            "the center needs a factory",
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
        ("near: Cairo", "near: Atlantis", "no city \"Atlantis\""),
        ("{Hamburg: 3}", "{Atlantis: 3}", "no city \"Atlantis\""),
        ("{Hamburg: 3}", "{Kiel: 0}", "a fleet has 1 to 50 warships"),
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

/// 표가 땅과 맞지 않아도 까닭을 알린다. 두 도시가 한 칸에 들면, 하나가 중심 도시여도 두 이름을 적고 거부한다. 그대로
/// 만들면 뒤의 도시가 앞의 도시의 시설을 덮어쓴다.
#[test]
fn a_table_that_does_not_fit_the_land_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let table = common::copy_europe(dir.path());
    let mut tried = Vec::new();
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
        // 표만 보아서는 알 수 없는 것: 도시가 어느 나라의 땅이고 바다에 닿는가, 어느 해안이 마주 보는가.
        (
            "near: Cairo",
            "near: Paris",
            "Paris is not on the land of britain",
        ),
        (
            "{Hamburg: 3}",
            "{Berlin: 3}",
            "germany: Berlin does not touch the sea",
        ),
        (
            "{Hamburg: 3}",
            "{Gdansk: 3}",
            "germany: Gdansk is not on its land",
        ),
        (
            "{facing: france, count: 1, overseas: true}",
            "{facing: france, count: 1}",
            "britain and france share no border",
        ),
        (
            "{facing: france, count: 1, overseas: true}",
            "{facing: soviet, count: 1, overseas: true}",
            "britain and soviet share no narrow sea",
        ),
    ] {
        assert!(table.contains(old), "{old}");
        let setup = dir.path().join("geo/europe/setup.yaml");
        std::fs::write(setup, table.replacen(old, new, 1)).unwrap();
        tried.push((new, why, Geography::read(dir.path(), "europe").unwrap()));
    }
    // 지도 하나를 만드는 데 몇 초씩 걸려서 함께 만든다.
    std::thread::scope(|scope| {
        for (new, why, geo) in &tried {
            scope.spawn(move || {
                match mapgen::earth::generate(geo, "europe", 1, &common::rules()) {
                    Ok(_) => panic!("{new}: a map was made"),
                    Err(error) => assert!(error.to_string().contains(why), "{error}"),
                }
            });
        }
    });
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
