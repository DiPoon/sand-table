//! 대칭 지도 `duel`에서 규칙이 어느 진영도 편들지 않는가(이슈 #37 §22.1).
//!
//! 엔진은 같은 값이면 번호가 작은 쪽을 먼저 하고, 진영도 번호 순으로 돈다. 그것이 결과를 한쪽으로
//! 기울이는지를, 난수를 없앤 판으로 본다. 양쪽이 짝지은 명령을 내리면 틱마다 상태가 자기 자신의
//! 반 바퀴 돌린 모양이어야 한다. 한 번이라도 차례가 결과를 가르면 그 틱에 어긋난다.
//!
//! 여럿이 얽힌 전투에서 누구를 칠지는 사단마다의 난수라 짝이 어긋난다. 그래서 첫 그런 전투까지만
//! 본다. 전투까지 넣은 공정함은 시드를 바꿔 가며 이긴 비율로 잰다(`examples/duel.rs`).
#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::path::Path;

use sim::{
    ArmyId, Build, Command, Division, DivisionId, Engine, FactionId, Order, ProvinceId, State,
    World,
};
use staff::{Map, Staff, Task};
use view::View;

fn duel() -> World {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    data::load(&dir, "duel").unwrap()
}

fn side(index: usize) -> FactionId {
    FactionId::from_index(index)
}

/// 생산 시설이 가장 큰 칸. 진영마다 하나뿐이다.
fn largest_factory(world: &World, f: usize) -> ProvinceId {
    let ids = (0..world.provinces.len()).map(ProvinceId::from_index);
    let own = ids.filter(|p| world.initial_control[p.index()] == Some(side(f)));
    own.max_by_key(|&p| world.province(p).factory).unwrap()
}

/// 프로빈스, 군단, 사단마다의 짝. 가장 큰 생산 시설끼리 이은 선의 가운데가 맵의 가운데다.
struct Mirror {
    provinces: Vec<ProvinceId>,
    armies: BTreeMap<ArmyId, ArmyId>,
}

impl Mirror {
    fn of(world: &World) -> Self {
        let place = |p: ProvinceId| (world.province(p).x, world.province(p).y);
        let [a, b] = [0, 1].map(|f: usize| place(largest_factory(world, f)));
        let twice = (a.0 + b.0, a.1 + b.1);
        let ids = || (0..world.provinces.len()).map(ProvinceId::from_index);
        let at: BTreeMap<_, _> = ids().map(|p| (place(p), p)).collect();
        let corps = |f: usize| {
            let armies = world.armies.iter().enumerate();
            let own = armies.filter(move |(_, a)| a.faction == side(f));
            own.map(|(i, _)| ArmyId::from_index(i))
        };
        Self {
            provinces: ids()
                .map(|p| at[&(twice.0 - place(p).0, twice.1 - place(p).1)])
                .collect(),
            armies: corps(0)
                .zip(corps(1))
                .flat_map(|(a, b)| [(a, b), (b, a)])
                .collect(),
        }
    }

    fn p(&self, p: ProvinceId) -> ProvinceId {
        self.provinces[p.index()]
    }

    /// 진영 0의 명령에 짝지은 진영 1의 명령.
    fn order(&self, state: &State, order: &Order) -> Order {
        let p = |p: &ProvinceId| self.p(*p);
        // 짝은 이름이 같고, 맞은편 칸에 있다.
        let twin = |id: DivisionId| {
            let d = state.division(id).unwrap();
            let mut theirs = state.divisions.iter().filter(|t| t.faction == side(1));
            let twin = theirs.find(|t| t.name == d.name && t.location == self.p(d.location));
            twin.expect("짝이 있다").id
        };
        match order {
            Order::March {
                division,
                path,
                afresh,
            } => Order::March {
                division: twin(*division),
                path: path.iter().map(p).collect(),
                afresh: *afresh,
            },
            Order::Halt { division } => Order::Halt {
                division: twin(*division),
            },
            Order::Build {
                facility,
                provinces,
                level,
                ..
            } => Order::Build {
                facility: *facility,
                provinces: provinces.iter().map(p).collect(),
                level: *level,
                by: None,
            },
            Order::Raise {
                at,
                unit_type,
                army,
                count,
                ..
            } => Order::Raise {
                at: p(at),
                unit_type: *unit_type,
                army: army.map(|a| self.armies[&a.id].since(a.founded)),
                count: *count,
                by: None,
            },
            Order::Send { path, amount } => Order::Send {
                path: path.iter().map(p).collect(),
                amount: *amount,
            },
            // 보내기와 일의 번호는 진영마다 따로 세므로, 짝지은 명령이 만든 것은 번호도 같다.
            Order::CancelSends { .. } | Order::PauseWorks { .. } => order.clone(),
            other => panic!("짝을 정하지 않은 명령이다: {other:?}"),
        }
    }
}

/// 진영 `f`의 눈으로 본 사단들: 종류와 이름으로 줄을 세워, 번호 대신 내용으로 견준다.
type Troop = (
    String,
    ProvinceId,
    i32,
    i32,
    bool,
    bool,
    i64,
    Vec<ProvinceId>,
);

fn troops(state: &State, f: usize, at: impl Fn(ProvinceId) -> ProvinceId) -> Vec<Troop> {
    let own = state.divisions.iter().filter(|d| d.faction == side(f));
    let mut list: Vec<_> = own
        .map(|d: &Division| {
            (
                d.name.clone(),
                at(d.location),
                d.strength,
                d.org,
                d.retreating,
                d.entry.is_some(),
                d.progress,
                d.path.iter().map(|&p| at(p)).collect(),
            )
        })
        .collect();
    list.sort();
    list
}

/// 상태가 자기를 반 바퀴 돌린 것과 같은가. 다르면 무엇이 다른지 돌려준다.
fn skew(mirror: &Mirror, state: &State) -> Option<String> {
    let other = |f: Option<FactionId>| f.map(|f| side(1 - f.index()));
    for (i, p) in state.provinces.iter().enumerate() {
        let q = &state.provinces[mirror.provinces[i].index()];
        let facts = |p: &sim::ProvinceState| {
            let works = (p.factory_work, p.hub_work);
            (p.factory, p.hub, works, p.stock, p.in_battle)
        };
        if other(p.controller) != q.controller || facts(p) != facts(q) {
            return Some(format!("province {i}: {p:?} and {q:?}"));
        }
    }
    let (ours, theirs) = (troops(state, 0, |p| p), troops(state, 1, |p| mirror.p(p)));
    if let Some((a, b)) = ours.iter().zip(&theirs).find(|(a, b)| a != b) {
        return Some(format!("{a:?} and {b:?}"));
    }
    (ours.len() != theirs.len()).then(|| "the number of divisions".into())
}

/// 진영 0이 첫 틱에 시키는 것: 세 군단이 국경 너머를 깊이 네 칸까지 나눠 빼앗고, 그동안 짓고
/// 만든다. 앞의 것은 참모에게 주고, 뒤의 것은 엔진에 바로 준다.
///
/// 가장 큰 생산 시설에서 상대의 것을 볼 때 왼쪽의 적만 친다. 상대도 자기의 왼쪽만 치므로, 같은 변에서 마주 나서는
/// 일이 없다. 그런 둘의 차례는 난수로 가르는 것이 규칙이라(rules.md §1) 짝이 어긋난다.
fn orders(world: &World, state: &State) -> (Vec<staff::Order>, Vec<Order>) {
    let mut plans = Vec::new();
    let mine = |p: ProvinceId| state.controller(p) == Some(side(0));
    let place = |p: ProvinceId| (world.province(p).x, world.province(p).y);
    let [(ax, ay), (bx, by)] = [0, 1].map(|f: usize| place(largest_factory(world, f)));
    let on_the_left = |p: ProvinceId| {
        let (x, y) = place(p);
        let cross = (bx - ax) * (2 * y - ay - by) - (by - ay) * (2 * x - ax - bx);
        // 가운데에서 두 간격은 떨어져 있다.
        i64::from(cross) > 160 * i64::from((bx - ax).abs() + (by - ay).abs())
    };
    let corps: Vec<_> = (0..world.armies.len())
        .filter(|&i| world.armies[i].faction == side(0))
        .map(ArmyId::from_index)
        .collect();
    let mut taken = vec![false; world.provinces.len()];
    for &army in &corps {
        let own = state.divisions.iter().filter(|d| d.army == Some(army));
        let mut ring: Vec<_> = own.map(|d| d.location).collect();
        let mut cells = Vec::new();
        for _ in 0..4 {
            let mut wider = Vec::new();
            for here in ring {
                for to in world.province(here).edges.iter().map(|edge| edge.to) {
                    let enemy = !mine(to) && world.passable(to) && on_the_left(to);
                    if enemy && !taken[to.index()] {
                        taken[to.index()] = true;
                        cells.push(to);
                        wider.push(to);
                    }
                }
            }
            ring = wider;
        }
        if cells.is_empty() {
            continue;
        }
        cells.sort_unstable();
        plans.push(staff::Order::Queue {
            army,
            order_id: 1,
            task: Task::Occupy(cells),
        });
        plans.push(staff::Order::Start { army });
    }
    let mut out = Vec::new();
    let sites = (0..world.provinces.len()).map(ProvinceId::from_index);
    let works: Vec<_> = sites
        .filter(|&p| mine(p) && (1..3).contains(&state.provinces[p.index()].factory))
        .take(5)
        .collect();
    out.push(Order::Build {
        facility: Build::Factory,
        provinces: works.clone(),
        level: 3,
        by: None,
    });
    out.push(Order::Raise {
        at: largest_factory(world, 0),
        unit_type: sim::UnitTypeId(1),
        army: Some(corps[1].since(0)),
        count: 2,
        by: None,
    });
    (plans, out)
}

/// 한 칸에서 어느 쪽이든 둘 이상이 싸우는가.
fn is_a_melee(state: &State) -> bool {
    let mut seen = BTreeMap::new();
    let fighting = state.divisions.iter().filter(|d| d.role.is_some());
    for d in fighting {
        *seen.entry((d.location, d.faction)).or_insert(0) += 1;
    }
    seen.values().any(|&n| n > 1)
}

#[test]
fn nothing_in_the_engine_favours_a_side() {
    let mut world = duel();
    let middle = (world.rules.roll_min + world.rules.roll_max) / 2;
    (world.rules.roll_min, world.rules.roll_max) = (middle, middle);
    for unit in &mut world.unit_types {
        unit.reinforce_chance = 1000;
    }
    let mirror = Mirror::of(&world);
    let mut engine = Engine::new(world.clone());
    let mut state = engine.initial_state(1);
    assert_eq!(skew(&mirror, &state), None);
    // 길은 진영 0의 참모가 정하고, 진영 1에는 그것을 돌려 준다. 여기서 보는 것은 엔진이 받은
    // 명령을 치우침 없이 집행하는가다.
    let mut staff = Staff::new(Map::of(&world), side(0));
    let (mut duels, mut moved) = (0, 0);
    let mut tick = 0;
    while !is_a_melee(&state) {
        tick += 1;
        assert!(tick < 1000, "전투가 벌어지지 않는다");
        staff.observe(&View::build(&world, &state, side(0)));
        let mut ours = Vec::new();
        if tick == 1 {
            let (plans, works) = orders(&world, &state);
            for plan in &plans {
                staff.order(plan).unwrap();
            }
            ours = works;
        }
        ours.extend(staff.commands());
        let commands: Vec<_> = ours
            .iter()
            .map(|order| (0, order.clone()))
            .chain(ours.iter().map(|order| (1, mirror.order(&state, order))))
            .map(|(f, order)| Command {
                faction: side(f),
                order,
            })
            .collect();
        let result = engine.step(&mut state, &commands);
        assert_eq!(result.rejections, []);
        if !is_a_melee(&state) {
            assert_eq!(skew(&mirror, &state), None, "tick {tick}");
        }
        let sends = state.sends.iter().flat_map(|s| &s.list);
        moved += sends.filter(|s| s.moved > 0).count();
        duels += state.provinces.iter().filter(|p| p.in_battle).count();
    }
    assert!(duels > 10, "전투가 {duels}번뿐이다");
    assert!(moved > 1000, "보내기가 {moved}번만 옮겼다");
}

/// 진영 0의 해안에서 바다를 돌아 맞은편 해안까지 가는 가장 짧은 바닷길. 양 끝은 땅이고 그 사이는 모두 바다다.
/// 짝지은 길은 이것을 돌려 놓은 것이다.
fn round_trip(world: &World, mirror: &Mirror) -> Vec<ProvinceId> {
    let ids = (0..world.provinces.len()).map(ProvinceId::from_index);
    let shores =
        ids.filter(|&p| world.is_harbor(p) && world.initial_control[p.index()] == Some(side(0)));
    let route = |shore: ProvinceId| {
        let goal = mirror.p(shore);
        let mut came = BTreeMap::from([(shore, shore)]);
        let mut ring = vec![shore];
        while !came.contains_key(&goal) && !ring.is_empty() {
            let mut wider = Vec::new();
            for here in ring {
                for to in world.province(here).lanes.iter().map(|lane| lane.to) {
                    if (world.is_sea(to) || to == goal) && !came.contains_key(&to) {
                        came.insert(to, here);
                        wider.push(to);
                    }
                }
            }
            ring = wider;
        }
        let mut route = vec![goal];
        while route[route.len() - 1] != shore {
            route.push(*came.get(&route[route.len() - 1])?);
        }
        route.reverse();
        Some(route)
    };
    let routes = shores.filter_map(route);
    routes.min_by_key(|r| (r.len(), r[0])).unwrap()
}

/// 군함을 누구의 길목에 세우는가.
#[derive(Clone, Copy)]
enum Whose {
    /// 자기 사단이 건너는 길. 호위다.
    Ours,
    /// 상대의 사단이 건너는 길.
    Theirs,
}

/// 적대하는 두 군함이 한 칸에서 함께 물러나고 있는가.
fn broke_off_together(state: &State) -> bool {
    let fleeing: Vec<_> = state.divisions.iter().filter(|d| d.retreating).collect();
    fleeing.iter().any(|a| {
        let met = |b: &&sim::Division| b.location == a.location && b.faction != a.faction;
        fleeing.iter().any(met)
    })
}

/// 양쪽이 맞은편 해안으로 함께 건너간다. `posts`마다 양쪽이 군함을 하나씩, 그 길의 몇째 바다에 둔다. 상태가 돌려 놓은 것과
/// 끝까지 같아야 한다. 다만 적대하는 군함이 한 칸에서 함께 무너지면 거기까지다: 누가 먼저 물러날 곳을 고르는지는 뽑는다.
///
/// 돌려주는 값은 (군함끼리 싸운 칸의 수, 바다에서 맞은 사단의 수)를 틱마다 더한 것이다.
fn cross(posts: &[(Whose, usize)]) -> (usize, usize) {
    let mut world = duel();
    let middle = (world.rules.roll_min + world.rules.roll_max) / 2;
    (world.rules.roll_min, world.rules.roll_max) = (middle, middle);
    // 땅의 부대는 두지 않는다. 시설이 있어 아무도 지지 않는다.
    world.initial_divisions.clear();
    let mirror = Mirror::of(&world);
    let route = round_trip(&world, &mirror);
    let sea = &route[1..route.len() - 1];
    let post = |&(whose, n): &(Whose, usize)| match whose {
        Whose::Ours => sea[n],
        Whose::Theirs => mirror.p(sea[n]),
    };
    let warship = world.unit_types.iter().position(|u| u.naval).unwrap();
    let mut add = |f: usize, unit: usize, name: String, at: ProvinceId| {
        world.initial_divisions.push(sim::InitialDivision {
            faction: side(f),
            unit_type: sim::UnitTypeId(u16::try_from(unit).unwrap()),
            name,
            location: at,
            army: None,
        });
    };
    for f in [0, 1] {
        let place = |p: ProvinceId| if f == 0 { p } else { mirror.p(p) };
        add(f, 1, "troops".into(), place(route[0]));
        for (i, n) in posts.iter().enumerate() {
            add(f, warship, format!("ship {i}"), place(post(n)));
        }
    }
    let mut engine = Engine::new(world.clone());
    let mut state = engine.initial_state(1);
    let march = Order::March {
        division: state.divisions[0].id,
        path: route[1..].to_vec(),
        afresh: false,
    };
    let orders = [march.clone(), mirror.order(&state, &march)];
    let mut commands: Vec<_> = (0..2)
        .zip(orders)
        .map(|(f, order)| Command {
            faction: side(f),
            order,
        })
        .collect();
    let (mut fights, mut hit) = (0, 0);
    for tick in 1..=600 {
        let result = engine.step(&mut state, &commands);
        assert_eq!(result.rejections, []);
        commands.clear();
        if broke_off_together(&state) {
            break;
        }
        assert_eq!(skew(&mirror, &state), None, "tick {tick}");
        let ids = (0..world.provinces.len()).map(ProvinceId::from_index);
        let embattled = state.embattled();
        fights += ids
            .filter(|&p| world.is_sea(p) && embattled[p.index()])
            .count();
        let troops = state.divisions.iter().filter(|d| d.name == "troops");
        hit += troops.filter(|d| d.org < 500).count();
    }
    (fights, hit)
}

/// 건너기, 바다에서 맞기, 군함끼리의 싸움도 어느 진영을 편들지 않는다.
#[test]
fn nothing_at_sea_favours_a_side() {
    // 군함 없이 건너간다. 바다에서 스쳐 지나갈 뿐이다.
    assert_eq!(cross(&[]).1, 0);
    // 상대가 건너는 길을 지킨다.
    let (_, hit) = cross(&[(Whose::Theirs, 2)]);
    assert!(hit > 0, "아무도 맞지 않았다");
    // 호위도 붙인다. 군함끼리 싸운다.
    let (fights, _) = cross(&[(Whose::Theirs, 2), (Whose::Ours, 2)]);
    assert!(fights > 5, "{fights}");
}

/// 서로의 바다 보급을 치는 것도 그렇다.
#[test]
fn raiding_supplies_favours_no_side() {
    let mut world = duel();
    let middle = (world.rules.roll_min + world.rules.roll_max) / 2;
    (world.rules.roll_min, world.rules.roll_max) = (middle, middle);
    world.initial_divisions.clear();
    let mirror = Mirror::of(&world);
    // 진영 0의 이웃하지 않은 두 해안과, 둘에 함께 닿은 바다 하나를 지나는 길.
    let ours =
        |p: ProvinceId| world.is_harbor(p) && world.initial_control[p.index()] == Some(side(0));
    let mut paths = (0..world.provinces.len())
        .map(ProvinceId::from_index)
        .filter(|&p| world.is_sea(p) && mirror.p(p) != p)
        .filter_map(|sea| {
            let mut shores = world.province(sea).lanes.iter().map(|l| l.to);
            let from = shores.find(|&p| ours(p))?;
            let to = shores.find(|&p| ours(p) && world.edge(from, p).is_none())?;
            Some([from, sea, to])
        });
    let path = paths.next().unwrap();
    for port in [path[0], path[2]] {
        for at in [port, mirror.p(port)] {
            world.provinces[at.index()].hub = 2;
        }
    }
    let warship = world.unit_types.iter().position(|u| u.naval).unwrap();
    for f in [0, 1] {
        world.initial_divisions.push(sim::InitialDivision {
            faction: side(f),
            unit_type: sim::UnitTypeId(u16::try_from(warship).unwrap()),
            name: "raider".into(),
            // 상대의 길에 있다.
            location: if f == 0 { mirror.p(path[1]) } else { path[1] },
            army: None,
        });
    }
    let mut engine = Engine::new(world.clone());
    let mut state = engine.initial_state(1);
    let send = Order::Send {
        path: path.to_vec(),
        amount: 5000 * sim::PRODUCT,
    };
    let commands: Vec<_> = (0..2)
        .zip([send.clone(), mirror.order(&state, &send)])
        .map(|(f, order)| Command {
            faction: side(f),
            order,
        })
        .collect();
    assert_eq!(engine.step(&mut state, &commands).rejections, []);
    let mut lost = [0, 0];
    for tick in 2..60 {
        assert_eq!(skew(&mirror, &state), None, "tick {tick}");
        for (sum, book) in lost.iter_mut().zip(&state.factions) {
            *sum += book.sunk.iter().map(|loss| loss.amount).sum::<i64>();
        }
        engine.step(&mut state, &[]);
    }
    assert!(lost[0] > 0 && lost[0] == lost[1], "{lost:?}");
}
