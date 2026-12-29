//! 대칭 지도 `duel`에서 규칙이 어느 진영도 편들지 않는가(이슈 #37 §22.1).
//!
//! 엔진은 같은 값이면 번호가 작은 쪽을 먼저 하고, 진영도 번호 순으로 돈다. 그것이 결과를 한쪽으로
//! 기울이는지를, 난수를 없앤 판으로 본다. 양쪽이 짝지은 명령을 내리면 틱마다 상태가 자기 자신의
//! 반 바퀴 돌린 모양이어야 한다. 한 번이라도 차례가 결과를 가르면 그 틱에 어긋난다.
//!
//! 여럿이 얽힌 전투에서 누구를 칠지는 사단마다의 난수라 짝이 어긋난다. 그래서 첫 그런 전투까지만
//! 본다. 전투까지 넣은 공정함은 시드를 바꿔 가며 이긴 비율로 잰다(`examples/duel.rs`).
//!
//! 상태의 칸은 `..` 없이 풀어 적어, 새 칸이 생기면 견줄지 정하게 한다. 견주지 않는 것은 사단의 번호(짝은 이름으로
//! 찾는다), 군단의 이름, 틱과 시드, 진 까닭(여기서는 아무도 지지 않는다)이다.
#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::path::Path;

use sim::{
    Army, ArmyId, Build, Command, Division, DivisionId, Engine, Entry, FactionId, FactionState,
    Job, Loss, Order, ProvinceId, ProvinceState, Rail, Role, Send, State, Work, World,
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
            Order::BuildRail { route, level, .. } => Order::BuildRail {
                route: route.iter().map(p).collect(),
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

/// 사단 하나에서 견주는 것: 이름, 종류, 칸, (병력, 조직력, 받은 양), 후퇴, 전투에서의 자리(전선인가), 떠나온 칸과
/// 들어온 틱, 길과 진행도, 군단, 보급을 쳤는가.
type Troop = (
    String,
    u16,
    ProvinceId,
    (i32, i32, i64),
    bool,
    Option<bool>,
    Option<(ProvinceId, u64)>,
    (Vec<ProvinceId>, i64),
    Option<ArmyId>,
    bool,
);

/// 진영 하나의 칸 번호와 군단 번호를 그대로 두거나(진영 0) 맞은편 것으로 바꾼다(진영 1). 그러면 두 진영의 것을 그대로
/// 견줄 수 있다.
struct Eyes<'a> {
    mirror: Option<&'a Mirror>,
}

impl Eyes<'_> {
    fn p(&self, p: ProvinceId) -> ProvinceId {
        self.mirror.map_or(p, |mirror| mirror.p(p))
    }

    fn army(&self, army: ArmyId) -> ArmyId {
        self.mirror.map_or(army, |mirror| mirror.armies[&army])
    }

    /// 두 칸을 잇는 것의 양 끝. 번호가 작은 쪽이 먼저다.
    fn ends(&self, a: ProvinceId, b: ProvinceId) -> [ProvinceId; 2] {
        let mut ends = [self.p(a), self.p(b)];
        ends.sort_unstable();
        ends
    }

    /// 사단들. 종류와 이름으로 줄을 세워, 번호 대신 내용으로 견준다.
    fn troops(&self, state: &State, f: usize) -> Vec<Troop> {
        let own = state.divisions.iter().filter(|d| d.faction == side(f));
        let mut list: Vec<_> = own
            .map(|d| {
                let Division {
                    id: _,
                    faction: _,
                    unit_type,
                    name,
                    location,
                    strength,
                    org,
                    received,
                    retreating,
                    role,
                    entry,
                    path,
                    progress,
                    army,
                    raided,
                } = d;
                (
                    name.clone(),
                    unit_type.0,
                    self.p(*location),
                    (*strength, *org, *received),
                    *retreating,
                    role.map(|role| role == Role::Front),
                    entry.map(|Entry { from, tick }| (self.p(from), tick)),
                    (path.iter().map(|&p| self.p(p)).collect(), *progress),
                    army.map(|army| self.army(army)),
                    *raided,
                )
            })
            .collect();
        list.sort();
        list
    }

    /// 군단들. 번호와 앉은 사람, 빈 자리인가, 만든 틱.
    fn corps(&self, state: &State, f: usize) -> Vec<(ArmyId, Option<sim::CommanderId>, bool, u64)> {
        let own = state.armies.iter().filter(|a| a.faction == side(f));
        let mut list: Vec<_> = own
            .map(|army| {
                let Army {
                    id,
                    faction: _,
                    name: _,
                    commander,
                    vacant,
                    founded,
                } = army;
                (self.army(*id), *commander, *vacant, *founded)
            })
            .collect();
        list.sort_unstable();
        list
    }

    /// 장부와 벌여 둔 일. 일은 번호와 차례까지 같아야 한다: 짝지은 명령을 같은 차례로 받는다.
    fn book(&self, state: &State, f: usize) -> FactionState {
        let FactionState {
            potential,
            made,
            repaired,
            built,
            mustered,
            wasted,
            raised,
            last_work,
            works,
            lost,
            defeat,
            sunk,
        } = state.factions[f].clone();
        assert_eq!(defeat, None);
        let works = works.into_iter().map(|work| self.work(work)).collect();
        let sunk = sunk.into_iter().map(|Loss { at, amount }| Loss {
            at: self.p(at),
            amount,
        });
        let mut sunk: Vec<_> = sunk.collect();
        sunk.sort_unstable_by_key(|loss| loss.at);
        FactionState {
            potential,
            made,
            repaired,
            built,
            mustered,
            wasted,
            raised,
            last_work,
            works,
            lost,
            defeat,
            sunk,
        }
    }

    fn work(&self, mut work: Work) -> Work {
        match &mut work.job {
            Job::Factory { at, .. } | Job::Hub { at, .. } => *at = self.p(*at),
            Job::Rail { a, b, .. } => [*a, *b] = self.ends(*a, *b),
            Job::Raise { at, army, .. } => {
                *at = self.p(*at);
                *army = army.map(|army| self.army(army));
            }
            Job::Demolish { .. } => panic!("짝을 정하지 않은 일이다: {work:?}"),
        }
        work
    }

    /// 보내기들. 번호와 차례까지 같아야 한다.
    fn sends(&self, state: &State, f: usize) -> Vec<Send> {
        let list = state.sends[f].list.iter().map(|send| {
            let Send {
                id,
                path,
                left,
                moved,
                lost,
            } = send;
            Send {
                id: *id,
                path: path.iter().map(|&p| self.p(p)).collect(),
                left: *left,
                moved: *moved,
                lost: *lost,
            }
        });
        list.collect()
    }

    /// 지도의 철도를 양 끝의 순서로.
    fn rails(&self, state: &State) -> Vec<([ProvinceId; 2], u8, i64)> {
        let rails = state.rails.iter().map(|rail| {
            let Rail { a, b, level, work } = rail;
            (self.ends(*a, *b), *level, *work)
        });
        let mut rails: Vec<_> = rails.collect();
        rails.sort_unstable();
        rails
    }
}

/// 두 목록에서 처음으로 다른 것.
fn differs<T: PartialEq + std::fmt::Debug>(what: &str, a: &[T], b: &[T]) -> Option<String> {
    if let Some((a, b)) = a.iter().zip(b).find(|(a, b)| a != b) {
        return Some(format!("{what}: {a:?} and {b:?}"));
    }
    (a.len() != b.len()).then(|| format!("{what}: {} and {}", a.len(), b.len()))
}

/// 상태가 자기를 반 바퀴 돌린 것과 같은가. 다르면 무엇이 다른지 돌려준다.
fn skew(mirror: &Mirror, state: &State) -> Option<String> {
    let State {
        tick: _,
        seed: _,
        provinces,
        rails: _,
        divisions: _,
        armies: _,
        factions: _,
        sends,
    } = state;
    let other = |f: Option<FactionId>| f.map(|f| side(1 - f.index()));
    for (i, p) in provinces.iter().enumerate() {
        let q = &provinces[mirror.provinces[i].index()];
        let ProvinceState {
            controller,
            in_battle,
            factory,
            hub,
            factory_work,
            hub_work,
            stock,
        } = p.clone();
        let turned = ProvinceState {
            controller: other(controller),
            in_battle,
            factory,
            hub,
            factory_work,
            hub_work,
            stock,
        };
        if turned != *q {
            return Some(format!("province {i}: {p:?} and {q:?}"));
        }
    }
    let ours = Eyes { mirror: None };
    let theirs = Eyes {
        mirror: Some(mirror),
    };
    let books = [ours.book(state, 0), theirs.book(state, 1)];
    differs("rails", &ours.rails(state), &theirs.rails(state))
        .or_else(|| differs("troops", &ours.troops(state, 0), &theirs.troops(state, 1)))
        .or_else(|| differs("corps", &ours.corps(state, 0), &theirs.corps(state, 1)))
        .or_else(|| differs("books", &books[..1], &books[1..]))
        .or_else(|| differs("sends", &ours.sends(state, 0), &theirs.sends(state, 1)))
        .or_else(|| differs("last send", &[sends[0].last], &[sends[1].last]))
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
    // 가장 큰 생산 시설에서 나가는 길 하나. 철도가 있으면 한 레벨 넓힌다.
    let from = largest_factory(world, 0);
    let edges = world.province(from).edges.iter().map(|edge| edge.to);
    let to = edges.filter(|&p| mine(p) && world.passable(p)).min();
    let to = to.unwrap();
    let ends = [from.min(to), from.max(to)];
    let laid = state.rails.iter().find(|rail| [rail.a, rail.b] == ends);
    out.push(Order::BuildRail {
        route: vec![from, to],
        level: laid.map_or(0, |rail| rail.level) + 1,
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
    let (mut duels, mut moved, mut laid) = (0, 0, 0);
    let railways = state.rails.clone();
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
        laid += usize::from(state.rails != railways);
    }
    assert!(duels > 10, "전투가 {duels}번뿐이다");
    assert!(moved > 1000, "보내기가 {moved}번만 옮겼다");
    assert!(laid > 10, "철도를 {laid}틱만 지었다");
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

/// 거점을 짓고, 사단을 다 만들고, 사단을 잃는 것도 그렇다. 위의 판들에서는 이 셋이 한 번도 일어나지 않는다.
///
/// 양쪽의 사단 하나가 상대의 땅에 둘러싸인 칸에 서 있고, 상대의 하나가 그것을 친다. 하나씩 싸우므로 난수가 짝을 어긋나게
/// 하지 않고, 물러날 곳이 없어 밀리면 사라진다.
#[test]
fn building_raising_and_losing_favour_no_side() {
    let mut world = duel();
    let middle = (world.rules.roll_min + world.rules.roll_max) / 2;
    (world.rules.roll_min, world.rules.roll_max) = (middle, middle);
    // 많이 만들게 해, 거점과 사단을 짧은 동안에 마친다.
    for output in &mut world.rules.economy.factory_output {
        *output *= 10;
    }
    world.initial_divisions.clear();
    let mirror = Mirror::of(&world);
    let around = |p: ProvinceId| world.province(p).edges.iter().map(|edge| edge.to);
    let plain = |p: ProvinceId| {
        let mine = world.initial_control[p.index()] == Some(side(0));
        mine && world.passable(p) && world.province(p).factory == 0
    };
    let mut cells = (0..world.provinces.len()).map(ProvinceId::from_index);
    // 이웃이 모두 자기 땅이라, 짝의 이웃과 겹치지 않는다.
    let pocket = cells.find(|&p| plain(p) && around(p).count() > 3 && around(p).all(plain));
    let pocket = pocket.unwrap();
    let ring: Vec<_> = around(pocket).collect();
    for &p in &ring {
        world.initial_control[p.index()] = Some(side(1));
        world.initial_control[mirror.p(p).index()] = Some(side(0));
    }
    for f in [0, 1] {
        let place = |p: ProvinceId| if f == 0 { p } else { mirror.p(p) };
        for (name, unit, at) in [
            ("cut off", 1, place(pocket)),
            // 상대의 고립된 사단 옆에 있다.
            ("hunter", 2, mirror.p(place(ring[0]))),
        ] {
            world.initial_divisions.push(sim::InitialDivision {
                faction: side(f),
                unit_type: sim::UnitTypeId(unit),
                name: name.into(),
                location: at,
                army: None,
            });
        }
    }
    let mut engine = Engine::new(world.clone());
    let mut state = engine.initial_state(1);
    for d in state.divisions.iter_mut().filter(|d| d.name == "cut off") {
        (d.strength, d.org) = (500, 50);
    }
    let home = largest_factory(&world, 0);
    let hub = state.provinces[home.index()].hub;
    let hunter = state.divisions.iter().find(|d| d.name == "hunter").unwrap();
    let ours = [
        Order::March {
            division: hunter.id,
            path: vec![mirror.p(pocket)],
            afresh: false,
        },
        Order::Build {
            facility: Build::Hub,
            provinces: vec![home],
            level: hub + 1,
            by: None,
        },
        Order::Raise {
            at: home,
            unit_type: sim::UnitTypeId(1),
            army: None,
            count: 1,
            by: None,
        },
    ];
    let theirs = ours.each_ref().map(|order| mirror.order(&state, order));
    let mut commands: Vec<_> = (ours.into_iter().map(|order| (0, order)))
        .chain(theirs.into_iter().map(|order| (1, order)))
        .map(|(f, order)| Command {
            faction: side(f),
            order,
        })
        .collect();
    let mut under_way = 0;
    for tick in 1..=600 {
        assert_eq!(engine.step(&mut state, &commands).rejections, []);
        commands.clear();
        assert_eq!(skew(&mirror, &state), None, "tick {tick}");
        under_way += usize::from(state.provinces[home.index()].hub_work > 0);
    }
    assert!(under_way > 10, "거점을 {under_way}틱만 지었다");
    assert_eq!(state.provinces[home.index()].hub, hub + 1);
    let book = &state.factions[0];
    assert_eq!((book.raised.iter().sum::<u32>(), book.lost), (1, 1));
}
