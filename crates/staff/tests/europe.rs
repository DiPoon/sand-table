//! 유럽 지도의 전선(이슈 #66의 "기대 동작 및 검증"). 북유럽과 소련의 국경은 호수 때문에 네 구간으로 끊겨
//! 있다.
#![allow(clippy::unwrap_used)]
mod common;

use std::collections::{BTreeMap, BTreeSet};

use common::table::{Command, Engine, State};
use common::worlds::scenario;
use sim::{ArmyId, FactionId, ProvinceId, World};
use staff::objectives::{self, Sites};
use staff::{Against, Army, Map, Mission, Order, Task};

type Edges = Vec<(ProvinceId, ProvinceId)>;

fn nation(world: &World, key: &str) -> FactionId {
    let index = world.factions.iter().position(|f| f.key == key);
    FactionId::from_index(index.unwrap())
}

/// 그 나라의 칸 모두.
fn land(world: &World, of: FactionId) -> Vec<ProvinceId> {
    let all = (0..world.provinces.len()).map(ProvinceId::from_index);
    all.filter(|p| world.initial_control[p.index()] == Some(of))
        .collect()
}

fn named(world: &World, name: &str) -> ProvinceId {
    let index = world.provinces.iter().position(|p| p.name == name);
    ProvinceId::from_index(index.unwrap())
}

/// `us`로 `point`를 눌러 정한 전선.
fn front(world: &World, us: FactionId, point: ProvinceId) -> (Mission, Edges) {
    let factories: Vec<_> = world.provinces.iter().map(|p| p.factory).collect();
    let hubs: Vec<_> = world.provinces.iter().map(|p| p.hub).collect();
    let sites = Sites {
        factories: &factories,
        hubs: &hubs,
    };
    let (map, control) = (Map::of(world), &world.initial_control);
    let mission = objectives::designate(&map, control, sites, us, &Task::Front(point));
    let Some(Mission::Front { edges, .. }) = &mission else {
        panic!("{mission:?}")
    };
    let edges = edges.clone();
    (mission.unwrap(), edges)
}

/// 이웃끼리 이은 구간마다의 칸.
fn sections(world: &World, edges: &Edges) -> Vec<BTreeSet<ProvinceId>> {
    let mut left: BTreeSet<_> = edges.iter().map(|&(p, _)| p).collect();
    let mut out = Vec::new();
    while let Some(first) = left.pop_first() {
        let mut section = BTreeSet::from([first]);
        let mut queue = vec![first];
        while let Some(p) = queue.pop() {
            for road in &world.province(p).edges {
                if left.remove(&road.to) {
                    section.insert(road.to);
                    queue.push(road.to);
                }
            }
        }
        out.push(section);
    }
    out
}

#[test]
fn a_soviet_cell_gives_the_nordic_side_all_four_sections_and_no_german_border() {
    let world = scenario("europe");
    let (us, soviet) = (nation(&world, "nordic"), nation(&world, "soviet"));
    let (mission, edges) = front(&world, us, named(&world, "모스크바"));
    assert_eq!(mission.nations(), [soviet]);
    assert_eq!(edges.len(), 26);
    let mut sizes: Vec<_> = sections(&world, &edges).iter().map(BTreeSet::len).collect();
    sizes.sort_unstable();
    assert_eq!(sizes, [1, 1, 2, 10]);
    let owner = |p: ProvinceId| world.initial_control[p.index()];
    assert!(
        edges
            .iter()
            .all(|&(p, q)| owner(p) == Some(us) && owner(q) == Some(soviet))
    );
    // 접경 칸을 눌러도 같다.
    for &(_, q) in &edges {
        assert_eq!(front(&world, us, q).0, mission);
    }
}

#[test]
fn a_cell_of_ours_gives_the_borders_with_every_neighbour_of_that_land() {
    let world = scenario("europe");
    let us = nation(&world, "poland");
    let whole = front(&world, us, named(&world, "바르샤바"));
    assert_eq!(whole.1.len(), 64);
    let mut with: BTreeMap<&str, usize> = BTreeMap::new();
    for &(_, q) in &whole.1 {
        let owner = world.initial_control[q.index()].unwrap();
        *with.entry(&world.factions[owner.index()].key).or_default() += 1;
    }
    assert_eq!(
        with,
        BTreeMap::from([("danube", 17), ("germany", 9), ("soviet", 38)])
    );
    // 바다로 끊긴 땅의 국경은 들지 않는다: 스톡홀름에서는 유틀란트의 독일 국경이 빠진다.
    let nordic = nation(&world, "nordic");
    let north = front(&world, nordic, named(&world, "스톡홀름"));
    let soviet = Some(nation(&world, "soviet"));
    let beyond = |&(_, q): &(_, ProvinceId)| world.initial_control[q.index()];
    assert!(north.1.iter().map(beyond).all(|owner| owner == soviet));
}

#[test]
fn a_nordic_cell_gives_the_soviet_side_the_nordic_border_alone() {
    let world = scenario("europe");
    let (us, nordic) = (nation(&world, "soviet"), nation(&world, "nordic"));
    let (mission, edges) = front(&world, us, named(&world, "스톡홀름"));
    assert_eq!(mission.nations(), [nordic]);
    assert_eq!(edges.len(), 26);
    let owner = |p: ProvinceId| world.initial_control[p.index()];
    assert!(
        edges
            .iter()
            .all(|&(p, q)| owner(p) == Some(us) && owner(q) == Some(nordic))
    );
}

/// `from`에서 제 나라의 땅만 걸어 닿는 칸들.
fn joined_land(world: &World, from: ProvinceId) -> BTreeSet<ProvinceId> {
    let mut seen = BTreeSet::from([from]);
    let mut stack = vec![from];
    while let Some(p) = stack.pop() {
        let next = world.province(p).edges.iter().map(|e| e.to);
        let same =
            |q: &ProvinceId| world.initial_control[q.index()] == world.initial_control[p.index()];
        stack.extend(next.filter(same).filter(|&q| seen.insert(q)));
    }
    seen
}

/// 북유럽의 첫 군단, 또는 두 군단을 묶은 야전군에 소련과의 전선을 맡긴 판.
fn held(field: bool) -> (State, BTreeSet<ProvinceId>, Vec<BTreeSet<ProvinceId>>) {
    let mut world = scenario("europe");
    let us = nation(&world, "nordic");
    let (_, edges) = front(&world, us, named(&world, "모스크바"));
    let sections = sections(&world, &edges);
    // 적이 오지 않아야 자리만 본다.
    world.initial_divisions.retain(|d| d.faction == us);
    // 둘째 군단은 바다 건너 유틀란트에 서 있다. 말뫼에서 걸어오게 한다.
    let (malmo, stockholm) = (named(&world, "말뫼"), named(&world, "스톡홀름"));
    let north = joined_land(&world, stockholm);
    for d in &mut world.initial_divisions {
        if d.army.is_some() && !north.contains(&d.location) {
            d.location = malmo;
        }
    }
    let corps: Vec<_> = (0..world.armies.len())
        .filter(|&i| world.armies[i].faction == us)
        .map(ArmyId::from_index)
        .collect();
    let soviet = named(&world, "모스크바");
    let give = |order| Command { faction: us, order };
    let mut engine = Engine::new(world.clone());
    let mut state = engine.initial_state(1);
    let army = match field {
        false => corps[0],
        true => {
            let slot = Army::MAX_CORPS * world.factions.len() + us.index();
            ArmyId::from_index(world.armies.len() + slot)
        }
    };
    if field {
        let create = give(Order::CreateField { army: corps[0] });
        let out = engine.step(&mut state, &[create]);
        assert!(out.rejections.is_empty());
        let attach = give(Order::AttachCorps {
            army: corps[1],
            field: Some(army),
        });
        assert!(engine.step(&mut state, &[attach]).rejections.is_empty());
    }
    let orders = [
        give(Order::Queue {
            army,
            order_id: 1,
            task: Task::Front(soviet),
        }),
        give(Order::Start { army }),
    ];
    assert!(engine.step(&mut state, &orders).rejections.is_empty());
    for _ in 0..300 {
        engine.step(&mut state, &[]);
    }
    let cells = edges.iter().map(|&(p, _)| p).collect();
    (state, cells, sections)
}

#[test]
fn one_corps_stands_in_every_section_of_the_broken_front() {
    let (state, cells, sections) = held(false);
    let corps = state.armies.iter().find(|a| a.running).unwrap();
    assert_eq!(corps.wait, None);
    let mine = state.divisions.iter().filter(|d| d.army == Some(corps.id));
    let stand: BTreeSet<_> = mine.map(|d| d.location).collect();
    assert_eq!(stand.len(), 8, "사단 여덟이 저마다 다른 칸에 선다");
    assert!(stand.is_subset(&cells));
    for section in &sections {
        assert!(!stand.is_disjoint(section), "{section:?}");
    }
}

#[test]
fn a_field_army_shares_the_broken_front_among_its_corps() {
    let (state, cells, sections) = held(true);
    let field = state.armies.iter().find(|a| a.running).unwrap();
    assert!(field.field && field.wait.is_none());
    // 칸마다 담당 군단이 하나 있고, 두 군단이 절반씩 맡는다.
    let shared: BTreeSet<_> = field.sectors.iter().map(|&(p, _)| p).collect();
    assert_eq!((shared, field.sectors.len()), (cells, 14));
    let mut share: BTreeMap<ArmyId, usize> = BTreeMap::new();
    for &(_, corps) in &field.sectors {
        *share.entry(corps).or_default() += 1;
    }
    assert_eq!(share.into_values().collect::<Vec<_>>(), [7, 7]);
    // 북유럽의 남쪽에서 오는 사단은 아직 걷고 있다. 구간마다 담당 군단의 사단이 자리를 받았는지 본다.
    let posted: BTreeSet<_> = state.divisions.iter().map(|d| (d.post, d.army)).collect();
    for section in &sections {
        let manned = |&(p, corps): &(ProvinceId, ArmyId)| {
            section.contains(&p) && posted.contains(&(Some(p), Some(corps)))
        };
        assert!(field.sectors.iter().any(manned), "{section:?}");
    }
}

/// 소련이 빼앗은 칸, 되찾은 칸을 따라가고, 소련이 북유럽과 맞댄 땅을 모두 잃으면 끝난다.
#[test]
fn the_broken_front_is_followed_until_no_border_with_the_soviets_is_left() {
    let mut world = scenario("europe");
    let [us, soviet, germany] = ["nordic", "soviet", "germany"].map(|key| nation(&world, key));
    let (mut mission, edges) = front(&world, us, named(&world, "모스크바"));
    let map = Map::of(&world);
    let factories: Vec<_> = world.provinces.iter().map(|p| p.factory).collect();
    let hubs: Vec<_> = world.provinces.iter().map(|p| p.hub).collect();
    let sites = Sites {
        factories: &factories,
        hubs: &hubs,
    };
    let mut turn = |mission: &mut Mission, cells: &[ProvinceId], to: FactionId| {
        let before = world.initial_control.clone();
        for p in cells {
            world.initial_control[p.index()] = Some(to);
        }
        let after = &world.initial_control;
        objectives::update(&map, &before, after, sites, us, mission, &[]);
        let Mission::Front { edges, .. } = mission else {
            panic!("{mission:?}")
        };
        let owner = |p: ProvinceId| after[p.index()];
        assert!(
            edges
                .iter()
                .all(|&(p, q)| owner(p) == Some(us) && owner(q) == Some(soviet))
        );
        edges.clone()
    };
    let lost = edges[0].0;
    let after = turn(&mut mission, &[lost], soviet);
    assert!(after.iter().any(|&(_, q)| q == lost));
    assert_eq!(turn(&mut mission, &[lost], us), edges);
    // 국경의 절반을 독일이 가져가면 나머지만 맡는다.
    let beyond: BTreeSet<_> = edges.iter().map(|&(_, q)| q).collect();
    let beyond: Vec<_> = beyond.into_iter().collect();
    let (some, rest) = beyond.split_at(beyond.len() / 2);
    let fewer = turn(&mut mission, some, germany);
    assert!(!fewer.is_empty() && fewer.iter().all(|(_, q)| !some.contains(q)));
    assert_eq!(turn(&mut mission, rest, germany), []);
    assert!(mission.finished());
    assert!(matches!(
        &mission,
        Mission::Front { against: Against::Land { area, .. }, .. } if !area.is_empty()
    ));
    assert!(!land(&world, soviet).is_empty());
}
