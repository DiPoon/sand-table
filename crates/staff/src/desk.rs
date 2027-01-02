//! 참모의 책상: 지난 뷰까지에서 아는 판과 계획 전부. 다시 접속하면 뷰에서 되만든다([`crate::restart`]).
//!
//! 참모는 틱과 틱 사이만 본다. 한 틱 안에서 무슨 일이 있었는지는 앞뒤의 뷰를 견줘 알아내고
//! ([`Desk::observe`]), 다음 틱에 사단이 할 일은 그 틱이 시작되기 전에 정한다([`Desk::deploy`]).

use alloc::collections::{BTreeMap, VecDeque};
use alloc::vec;
use alloc::vec::Vec;

use sim::{ArmyId, CorpsRef, DivisionId, FactionId, MAX_PATH, ProvinceId};
use view::View;

use crate::army::{self, Army, Wait};
use crate::coast::{self, Landings};
use crate::costs::HomeCosts;
use crate::division::{Assignment, Division};
use crate::fleets::Fleets;
use crate::lifecycle::{finish_orders, redeploy_corps, rejoin};
use crate::map::Map;
use crate::objectives::{Enemy, Mission, Sites};
use crate::orders::attach;
use crate::path::Pathfinder;
use crate::placement::{self, Deployment, Pairs, front_cells, share_border};

/// 지난 뷰까지에서 아는 판과 계획.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Desk {
    /// 우리 진영.
    pub faction: FactionId,
    /// 마지막으로 본 틱. 아직 뷰를 보지 않았으면 `None`이다.
    pub tick: Option<u64>,
    /// 프로빈스마다 통제하는 진영.
    pub control: Vec<Option<FactionId>>,
    /// 프로빈스마다의 공장 레벨. 모두에게 공개다. 나라의 본토를 가른다.
    pub factories: Vec<u8>,
    /// 칸마다의 보급 허브 레벨.
    pub hubs: Vec<u8>,
    /// 우리 해안에 온 적의 사단.
    pub(crate) landings: Landings,
    /// 같은 나라의 다른 사람이 맡은 사단들이 지키러 간 칸. 바다로 온 적이 어디로 올지는 나라가 어디를 지키는지에 달렸다: 이것이 없으면
    /// 두 사람이 같은 배를 다른 해안으로 본다. 혼자 맡은 나라면 비어 있다.
    pub beside: Vec<ProvinceId>,
    /// 시야 안의 적 사단.
    pub enemies: Vec<Enemy>,
    /// 우리 사단. 번호 순이다.
    pub divisions: Vec<Division>,
    /// 우리 조직. 번호 순이고 야전군이 군단 뒤에 온다.
    pub armies: Vec<Army>,
    /// 우리 함대.
    pub fleets: Fleets,
    /// 마지막 뷰 뒤에 만들게 한 군단의 수. 번호는 서버가 붙이므로 아직 목록에 없다.
    pub founding: u32,
    /// 서버에 해체하라고 했고, 아직 해체되지 않은 군단. 서버가 거부할 수 있으므로 여기서는 걸어 둔 작전도 사단의 일도 그대로
    /// 둔다. 해체된 모습은 다음 틱의 일을 정하는 사본에서 만든다([`Desk::disband`]). 거부되면 표시만 지운다([`Desk::keep`]).
    pub leaving: Vec<ArmyId>,
    /// 새로 시작하며 이동을 다음 뷰로 미룬 조직. 달라진 것이 없어도 한 번 더 정한다.
    pub put_off: Vec<ArmyId>,
    /// 이 뷰에서 다 모였는지를 이미 본 조직. 다시 접속했을 때만 있고, 다음 뷰까지 또 보지 않는다.
    pub gathering: Vec<ArmyId>,
    /// 낸 이동이 다음 틱보다 몇 틱 늦게 적용되는가. 낸 것이 뷰에 보일 때 안다. 뷰가 늦지 않으면 0이다.
    pub lag: u64,
    /// 떠나온 해안으로 되돌려 보냈거나([`Desk::put_ashore`]) 호위가 끝나 가까운 해안으로 보낸 사단과 그 해안.
    pub returning: Vec<(DivisionId, ProvinceId)>,
}

/// 정할 때 쓰는 탐색과 배치의 버퍼, 그리고 기억해 둔 비용. 참모가 들고 있다.
type Buffers<'a> = (&'a mut Pathfinder, &'a mut Pairs, &'a mut HomeCosts);

/// 새 뷰의 사단들에게서 알아낸 것. 사단의 칸 번호로 적는다.
struct Followed {
    /// 이번 틱에 싸우다가 무너져 후퇴하기 시작했다.
    broken: Vec<usize>,
    /// 참모가 준 길에 없는 칸으로 걸었다. 가려던 곳과 함께 적는다. 적 칸에서 계속 싸우게 한 사단이면
    /// 그 칸이다.
    strayed: Vec<(usize, Option<ProvinceId>)>,
    /// 보지 못한 사이에 서버에 남은 길이 준 길과 달라졌다. 서버에 남은 길과 함께 적는다.
    diverged: Vec<(usize, Vec<ProvinceId>)>,
    /// 뭍에 두려던 사단이 배를 탔다. 떠나온 칸과 함께 적는다.
    adrift: Vec<(usize, ProvinceId)>,
    /// 이 뷰에 서버에 있는 길을 그대로 따르기로 한 사단.
    kept: Vec<DivisionId>,
}

/// 조직력이 최대 조직력의 몇 ‰인가(버림).
pub(crate) fn org_permille(map: &Map, division: &Division) -> i64 {
    i64::from(division.org) * 1000 / i64::from(map.unit_type(division.unit_type).max_org)
}

/// 아군 칸이나 바다에서 적지를 앞에 두고, 들어갈 조직력이 차기를 기다리는가. 바다에서는 조직력이 차지 않는다.
pub(crate) fn held_back(
    map: &Map,
    control: &[Option<FactionId>],
    faction: FactionId,
    d: &Division,
) -> bool {
    let ours = |p: ProvinceId| control[p.index()] == Some(faction);
    !d.retreating
        && d.progress == 0
        && (ours(d.location) || map.is_sea(d.location))
        && d.next_province().is_some_and(|next| {
            // 배를 타는 데는 조직력이 들지 않는다. 군단의 문턱을 기다리는 사단만 해안에서 쉰다.
            let landing = d.path.iter().find(|&&p| !map.is_sea(p));
            let resting =
                d.assignment == Assignment::Recovering && landing.is_some_and(|&p| !ours(p));
            let short = !map.is_sea(next) && org_permille(map, d) < map.rules.min_advance_org;
            !ours(next) && (resting || short)
        })
}

/// `from`에 서서 길 `way`를 받은 사단이 그 길을 걸어 `now`에 있고 `rest`가 남았는가.
fn has_walked(way: &[ProvinceId], from: ProvinceId, now: ProvinceId, rest: &[ProvinceId]) -> bool {
    let walked = way.strip_suffix(rest);
    walked.is_some_and(|walked| walked.last().copied().unwrap_or(from) == now)
}

impl Desk {
    pub(crate) fn new(faction: FactionId) -> Self {
        Self {
            faction,
            tick: None,
            control: Vec::new(),
            factories: Vec::new(),
            hubs: Vec::new(),
            landings: Landings::new(),
            beside: Vec::new(),
            enemies: Vec::new(),
            divisions: Vec::new(),
            armies: Vec::new(),
            fleets: Fleets::default(),
            founding: 0,
            leaving: Vec::new(),
            put_off: Vec::new(),
            gathering: Vec::new(),
            lag: 0,
            returning: Vec::new(),
        }
    }

    pub(crate) fn ours(&self, p: ProvinceId) -> bool {
        self.control[p.index()] == Some(self.faction)
    }

    /// 명령이 이 군단을 가리키는 법.
    pub(crate) fn named(&self, id: ArmyId) -> CorpsRef {
        army::find(&self.armies, id).map_or(id.since(0), |i| self.armies[i].named())
    }

    pub(crate) fn find_division(&self, id: DivisionId) -> Option<usize> {
        self.divisions.binary_search_by_key(&id, |d| d.id).ok()
    }

    // ---- 본 것 ----

    /// 새 뷰를 본다. 지난 뷰와 견줘 움직임, 점령, 후퇴, 손실을 알아내고, 작전의 대상과 사단의 일을
    /// 그에 맞게 고친다.
    ///
    /// 참모는 틱이 끝난 전황만 본다. 한 틱 안에서 칸의 주인이 바뀐 차례는 뷰에 없으므로 되짚지 않고,
    /// 지난 뷰의 통제권에서 이번 뷰의 통제권으로 한 번에 바뀐 것으로 본다.
    ///
    /// `joining`은 편입을 냈고 그것이 닿기 전의 뷰를 보고 있는 사단이다. `held`는 이동을 내지 않은 사단마다 서버에 있을
    /// 길이다. 틱을 건너뛰었을 때만 있다.
    ///
    /// 서버에 있는 길을 그대로 따르기로 한 사단들을 돌려준다. 그 길은 다시 내지 않아도 된다.
    pub(crate) fn observe(
        &mut self,
        map: &Map,
        pathfinder: &mut Pathfinder,
        view: &View,
        joining: &[DivisionId],
        held: &BTreeMap<DivisionId, Vec<ProvinceId>>,
    ) -> Vec<DivisionId> {
        let first = self.tick.is_none();
        let missed = self
            .tick
            .is_some_and(|tick| view.tick != tick.saturating_add(1));
        self.tick = Some(view.tick);
        self.founding = 0;
        self.gathering.clear();
        let rebuilt = self.see_sites(view);
        let gone = self.meet_corps(map, view);
        self.enemies.clear();
        let enemies = view.divisions.iter().filter(|d| d.own.is_none());
        self.enemies.extend(enemies.map(Enemy::seen));
        let control: Vec<_> = view.provinces.iter().map(|p| p.controller).collect();
        if self.control.len() != control.len() {
            self.control.clone_from(&control);
        }
        let Followed {
            broken,
            strayed,
            diverged,
            adrift,
            kept,
        } = self.follow_divisions(map, view, missed, &gone, joining, held);
        let before = core::mem::replace(&mut self.control, control);
        self.redirect(map, pathfinder, strayed);
        self.put_ashore(map, pathfinder, adrift);
        self.call_off(map, diverged);
        self.take_ground(&before);
        self.break_off(&broken);
        if before != self.control {
            self.retarget(map, &before);
        } else if rebuilt {
            self.appraise_coasts(map);
        }
        self.see_landings(map, view);
        self.advance_orders();
        self.arrivals(map);
        self.settle();
        self.mark_losses(map);
        self.divisions.retain(Division::is_alive);
        self.meet_divisions(view);
        if first {
            self.form_fleets(map);
        } else {
            self.keep_fleets(map);
        }
        kept
    }

    /// 뷰의 공장과 허브 레벨을 옮겨 적는다. 짓거나 부서질 때만 바뀌므로 대개 그대로다. 달라졌으면 참이다.
    pub(crate) fn see_sites(&mut self, view: &View) -> bool {
        let known = self.factories.iter().zip(&self.hubs);
        let same = self.factories.len() == view.provinces.len()
            && known
                .zip(&view.provinces)
                .all(|((&factory, &hub), p)| (factory, hub) == (p.factory, p.hub));
        if !same {
            self.factories = view.provinces.iter().map(|p| p.factory).collect();
            self.hubs = view.provinces.iter().map(|p| p.hub).collect();
        }
        !same
    }

    /// 칸마다의 시설.
    pub(crate) fn sites(&self) -> Sites<'_> {
        Sites {
            factories: &self.factories,
            hubs: &self.hubs,
        }
    }

    /// 아는 군단 가운데 이 뷰에는 없는 것. 그 번호로 다른 군단이 생겼을 수 있다. 보지 못한 사이에 그랬을 수도 있다.
    pub(crate) fn dissolved(&self, view: &View) -> Vec<ArmyId> {
        let still = |army: &Army| {
            let at = view.armies.binary_search_by_key(&army.id, |a| a.id);
            let same = |founded: u64| army.founded.is_none_or(|known| known == founded);
            at.is_ok_and(|at| same(view.armies[at].founded))
        };
        let corps = self.armies.iter().filter(|a| !a.field);
        corps.filter(|a| !still(a)).map(|a| a.id).collect()
    }

    /// 서버에 있는 군단을 조직의 목록에 넣고, 없어진 것은 뺀다. 야전군은 서버가 모르는 참모의 것이다.
    ///
    /// 해체한 군단의 번호로 새 군단이 생겼으면 걸어 둔 것을 잇지 않는다. 성향이 다른 군단장이 앉았으면(비었거나) 자리를 다시
    /// 나눈다. 해체한 군단들을 돌려준다.
    pub(crate) fn meet_corps(&mut self, map: &Map, view: &View) -> Vec<ArmyId> {
        let gone = self.dissolved(view);
        for &id in &gone {
            if let Some(i) = army::find(&self.armies, id) {
                attach(&mut self.armies, i, None);
                self.armies.remove(i);
            }
        }
        for seen in &view.armies {
            let known = self.armies.binary_search_by_key(&seen.id, |a| a.id);
            let stance = map.rules.stance(seen.commander);
            let i = known.unwrap_or_else(|i| {
                let mut new = Army::corps(seen.id, seen.name.clone());
                new.stance = stance;
                self.armies.insert(i, new);
                i
            });
            let army = &mut self.armies[i];
            if army.stance != stance {
                army.stance = stance;
                army.redeploy = true;
            }
            if army.name != seen.name {
                army.name.clone_from(&seen.name);
            }
            army.founded = Some(seen.founded);
            // 끊기기 전에 해체하라고 했는데 아직 있으면, 접수된 명령이 기다리고 있거나 거부된 것이다.
            army.dissolved = false;
        }
        gone
    }

    /// 사단의 소속을 서버의 것으로 고친다. `gone`은 해체된 군단들이다. 그 번호로 새로 생긴 군단의 사단일 수 있다.
    fn follow_corps(&mut self, map: &Map, index: usize, corps: Option<ArmyId>, gone: &[ArmyId]) {
        if self.divisions[index]
            .corps
            .is_some_and(|id| gone.contains(&id))
        {
            self.release(map, index);
        }
        if self.divisions[index].corps != corps {
            self.transfer(map, index, corps);
        }
    }

    /// 다시 접속했다. 사단의 소속, 군단의 목록, 만들고 있는 군단의 수를 뷰의 것으로 되돌리고, 그 위에 `pending`의 편성을
    /// 차례대로 적용한다. `pending`은 서버가 접수했고 아직 적용하지 않은 명령이다.
    ///
    /// 해체된 군단들을 돌려준다.
    pub(crate) fn realign(
        &mut self,
        map: &Map,
        view: &View,
        pending: &[sim::Order],
    ) -> Vec<ArmyId> {
        let mut gone = self.meet_corps(map, view);
        self.founding = 0;
        for index in 0..self.divisions.len() {
            let seen = view.division(self.divisions[index].id);
            if let Some(own) = seen.and_then(|d| d.own.as_ref()) {
                self.follow_corps(map, index, own.army, &gone);
            }
        }
        for order in pending {
            // 서버가 접수한 것이므로 거부될 일이 없다. 거부되면 다음 뷰가 맞춘다.
            match order {
                sim::Order::Assign { divisions, to } => drop(self.assign(map, divisions, *to)),
                &sim::Order::DissolveCorps { army } if self.dissolve(army).is_ok() => {
                    self.disband(map);
                    gone.push(army.id);
                }
                _ => {}
            }
        }
        gone
    }

    /// 아는 사단마다 새 모습을 옮겨 적는다. 무너진 사단은 [`Desk::break_off`]까지 아직 싸우는 것으로
    /// 둔다. 보이지 않는 사단은 잃은 것이고, 병력을 0으로 적는다. `missed`는 지난 뷰와 이번 뷰 사이에
    /// 보지 못한 틱이 있는가다. `gone`은 그사이에 해체된 군단들이다.
    /// `joining`의 사단은 소속을 고치지 않는다: 되돌리면 새 군단의 일로 걷던 길을 거뒀다가 또 낸다.
    fn follow_divisions(
        &mut self,
        map: &Map,
        view: &View,
        missed: bool,
        gone: &[ArmyId],
        joining: &[DivisionId],
        held: &BTreeMap<DivisionId, Vec<ProvinceId>>,
    ) -> Followed {
        let (mut broken, mut strayed, mut diverged) = (Vec::new(), Vec::new(), Vec::new());
        let (mut adrift, mut kept) = (Vec::new(), Vec::new());
        let escorted = self.fleets.escorted();
        for i in 0..self.divisions.len() {
            let seen = view.division(self.divisions[i].id);
            let Some((seen, own)) = seen.and_then(|seen| Some((seen, seen.own.as_ref()?))) else {
                self.divisions[i].strength = 0;
                continue;
            };
            let waits = joining.contains(&self.divisions[i].id);
            let corps = self.divisions[i].corps;
            if !waits {
                self.follow_corps(map, i, own.army, gone);
            } else if corps.is_some_and(|id| gone.contains(&id)) {
                // 옮겨 갈 군단이 먼저 없어졌다. 거기 든 적이 없으므로, 해체된 군단의 사단처럼 걷던 길을 마저 걷지 않고 제 군단의 일을 한다.
                self.follow_corps(map, i, own.army, &[]);
            }
            // 직접 받은 명령이나 바다의 집결을 따르는 사단은 갈 데가 있다.
            let d = &self.divisions[i];
            let called = army::followed(&self.armies, d)
                .is_some_and(|owner| self.armies[owner].destination.is_some());
            let bound = called || matches!(d.assignment, Assignment::Manual | Assignment::Withdraw);
            let boarded = !map.is_sea(d.location) && map.is_sea(seen.province);
            let d = &mut self.divisions[i];
            let was_retreating = d.retreating;
            let left = d.location;
            let goal = d.path.back().copied();
            // 그 칸을 치라는 명령이 늦게 닿아 그사이에 밀려난 사단은 돌아가 친다. 호위에서 빠져 싸움만 잇던 사단은 아니다: 앞에 낸 길로 나온 것이고,
            // 그 칸을 다시 치라고 한 적이 없다.
            let fights = d.entered_from.is_some() && !d.landing;
            let goal = goal.or(fights.then_some(left));
            let moved = seen.province != left;
            // 이동을 내지 않은 사단은 서버에 남은 길이 바라는 길과 다른 것이 당연하다. 옛 길을 제대로 걸었는지를 본다.
            let walked = |way: &Vec<ProvinceId>| has_walked(way, left, seen.province, &own.path);
            let on_course = held.get(&d.id).map(walked);
            d.location = seen.province;
            d.strength = seen.strength;
            d.org = seen.org;
            let breaks = seen.retreating && (!was_retreating || moved);
            if breaks {
                // 적 칸에서 싸우고 있었는가는 틱이 시작할 때의 주인으로 안다.
                let at_home = self.control[d.location.index()] == Some(self.faction);
                let from = if moved { Some(left) } else { d.entered_from };
                d.entered_from = from.filter(|_| !at_home);
                broken.push(i);
            } else {
                d.entered_from = own.entered_from;
                d.progress = own.progress;
            }
            if moved {
                // 지나온 칸까지 길에서 지운다.
                if let Some(passed) = d.path.iter().position(|&p| p == d.location) {
                    d.path.drain(..=passed);
                } else if was_retreating {
                    d.path.clear();
                } else if !breaks && boarded && !bound {
                    adrift.push((i, left));
                    continue;
                } else if !breaks && d.entered_from.is_some() && escorted.contains(&d.id) {
                    // 함께 건너려고 모이다가, 돌아가거나 멈추라는 명령이 닿기 전에 빼앗긴 칸에 들어갔다. 싸우는 사단에 새 길을 주지 않는다. 돌아가라고
                    // 낸 길이 이 칸에서도 통하면 곧 닿아 그 길로 나오므로 더 내지 않고 기다린다. 아니면 서버에 남은 길을 따른다.
                    let comes_out = d.path.front().is_some_and(|&next| {
                        let free =
                            map.is_sea(next) || self.control[next.index()] == Some(self.faction);
                        free && map.step_cost(d.location, next).is_some()
                    });
                    if missed || !comes_out {
                        diverged.push((i, own.path.clone()));
                        // 서버가 이미 가진 길이라 다시 내지 않는다: 뷰가 늦으면 그 길을 다 걸은 사단을 도로 불러들인다.
                        if !own.path.is_empty() {
                            kept.push(d.id);
                        }
                    }
                    continue;
                } else if !breaks && missed && on_course != Some(true) {
                    diverged.push((i, own.path.clone()));
                    continue;
                } else if !breaks {
                    strayed.push((i, goal));
                    continue;
                }
                d.retreating = false;
                if breaks {
                    d.progress = 0;
                }
                if was_retreating {
                    rejoin(&mut self.armies, d);
                } else {
                    finish_orders(&mut self.armies, d);
                }
            } else if was_retreating {
                // 물러날 곳을 도중에 바꿀 수 있다.
                d.retreating = seen.retreating;
                d.path = own.path.iter().copied().collect();
            }
            let keeps = |d| on_course.unwrap_or_else(|| self.keeps_to(map, d, &own.path));
            if missed && !seen.retreating && !keeps(&self.divisions[i]) {
                diverged.push((i, own.path.clone()));
            }
        }
        Followed {
            broken,
            strayed,
            diverged,
            adrift,
            kept,
        }
    }

    /// 뭍에 세웠거나 뭍의 자리를 준 사단이 바다에 있다. 뷰에는 아직 부두에 있었지만 서버에서는 그 명령이 닿기 전에 배를 탔다. 바다에서는
    /// 조직력이 돌아오지 않고 작전도 바다의 사단을 배치하지 않으므로, 떠나온 칸으로 돌려보내 거기서 멈추게 한다([`Desk::recall`]).
    /// 거기로 돌아갈 길이 없으면 바다에 선다. 그 해안을 그사이에 빼앗겼어도, 돌아가는 도중에 빼앗겨도 그렇다: 거두라고 한 사단이 시키지 않은
    /// 상륙을 하지 않는다.
    fn put_ashore(
        &mut self,
        map: &Map,
        pathfinder: &mut Pathfinder,
        adrift: Vec<(usize, ProvinceId)>,
    ) {
        for (i, left) in adrift {
            let d = &self.divisions[i];
            let unit = map.unit_type(d.unit_type);
            let back = pathfinder.find_direct(map, unit, |p| self.ours(p), d.location, left);
            let back = back.filter(|_| self.ours(left));
            let d = &mut self.divisions[i];
            d.stop();
            if let Some(back) = back {
                d.walk(back);
                d.assignment = Assignment::Manual;
                d.landing = true;
                self.returning.push((d.id, left));
            }
        }
        let mut returning = core::mem::take(&mut self.returning);
        returning.retain(|&(id, shore)| {
            let Some(i) = self.find_division(id) else {
                return false;
            };
            let lost = !self.ours(shore);
            let d = &mut self.divisions[i];
            // 그 뒤에 다른 명령을 받았거나 이미 내렸으면 돌아가는 중이 아니다.
            let on_the_way = d.landing && map.is_sea(d.location) && d.path.back() == Some(&shore);
            if on_the_way && lost {
                d.stop();
                d.landing = false;
            }
            on_the_way && !lost
        });
        self.returning = returning;
    }

    /// 서버에 남은 길(`given`)이 참모가 준 길의 앞부분인가. 다 걸었으면 둘 다 비어 있다.
    fn keeps_to(&self, map: &Map, d: &Division, given: &[ProvinceId]) -> bool {
        let route = self.route(map, d);
        route.starts_with(given) && (route.is_empty() || !given.is_empty())
    }

    /// 보지 못한 사이에 일이 계획과 달라진 사단. 공격이 깨져 물러났거나, 기억을 저장한 뒤에 새 명령을
    /// 받은 것이다. 아는 대로 이어 가지 않는다.
    ///
    /// 직접 받은 명령은 서버에 남은 길까지만 간다. 남은 길이 없으면 세운다. 집결하던 사단은 군단의
    /// 문턱까지 회복한 것을 보고 나서게 한다. 군단의 자리는 거두고 다시 나눈다.
    fn call_off(&mut self, map: &Map, diverged: Vec<(usize, Vec<ProvinceId>)>) {
        for (i, given) in diverged {
            let d = &mut self.divisions[i];
            d.path.clear();
            match d.assignment {
                Assignment::Manual | Assignment::Idle => {
                    d.waypoints.clear();
                    d.path = given.into();
                    d.assignment = Assignment::Manual;
                    if d.landing {
                        d.land_first(map);
                    }
                    finish_orders(&mut self.armies, d);
                }
                Assignment::Withdraw => finish_orders(&mut self.armies, d),
                Assignment::Rally => d.assignment = Assignment::Recovering,
                Assignment::Recovering => {}
                Assignment::Hold | Assignment::Occupy => {
                    d.post = None;
                    redeploy_corps(&mut self.armies, d);
                }
            }
        }
    }

    /// 참모가 준 길을 벗어난 사단에게 일을 다시 맡긴다. 새 길이 서버에 늦게 닿아 그사이에 옛 길로
    /// 걸은 것이다. 늦은 것은 바로 다음 뷰에서 드러난다.
    ///
    /// 직접 받은 명령은 지금 있는 곳에서 같은 목적지로 길을 다시 찾는다. 바다에 있고 내리려던 우리 해안에서
    /// 목적지까지 우리 땅으로 걸어갈 수 있으면 그 해안에 내린다. 군단의 자리는 거두고 다시 나눈다.
    fn redirect(
        &mut self,
        map: &Map,
        pathfinder: &mut Pathfinder,
        strayed: Vec<(usize, Option<ProvinceId>)>,
    ) {
        let (control, faction) = (&self.control, Some(self.faction));
        for (i, goal) in strayed {
            let d = &mut self.divisions[i];
            let way = core::mem::take(&mut d.path);
            match d.assignment {
                // 되돌리는 길이 닿기 전에 건너편에 내렸다. 뭍이면 어디든 거기서 멈춘다.
                Assignment::Manual if d.landing && !map.is_sea(d.location) => {
                    d.waypoints.clear();
                    finish_orders(&mut self.armies, d);
                }
                Assignment::Manual => {
                    let ours = |p: ProvinceId| control[p.index()] == faction;
                    let unit = map.unit_type(d.unit_type);
                    // 우리 해안에 내려 우리 땅으로 걸어가던 사단은 그 해안에 내린다. 다시 찾으면 거기를 지나쳐 배로 더 갈 수 있다. 해안이나
                    // 거기서의 뭍길을 잃었으면 새로 찾는다.
                    let shore = way.iter().copied().find(|&p| !map.is_sea(p));
                    let shore = shore.filter(|&p| map.is_sea(d.location) && ours(p));
                    let same = shore.zip(goal).and_then(|(shore, to)| {
                        let walk = match shore == to {
                            true => VecDeque::new(),
                            false => pathfinder.find_within(map, shore, to, ours)?,
                        };
                        let mut path =
                            pathfinder.find_direct(map, unit, ours, d.location, shore)?;
                        path.extend(walk);
                        Some(path)
                    });
                    let path = same.or_else(|| {
                        goal.and_then(|to| pathfinder.find_direct(map, unit, ours, d.location, to))
                    });
                    d.path = path.unwrap_or_default();
                    finish_orders(&mut self.armies, d);
                }
                Assignment::Withdraw => finish_orders(&mut self.armies, d),
                // 집결은 배치할 때마다 길을 다시 본다. 나머지는 자리를 지워 다시 받게 한다.
                Assignment::Idle | Assignment::Rally | Assignment::Recovering => {}
                Assignment::Hold | Assignment::Occupy => {
                    d.post = None;
                    redeploy_corps(&mut self.armies, d);
                }
            }
        }
    }

    /// 새로 차지한 칸에 있는 사단은 그 칸을 치라는 명령을 마쳤다.
    fn take_ground(&mut self, before: &[Option<FactionId>]) {
        let (control, ours) = (&self.control, Some(self.faction));
        for d in self.divisions.iter_mut().filter(|d| !d.retreating) {
            let at = d.location.index();
            if control[at] != ours || before[at] == ours {
                continue;
            }
            // 스스로 물러나던 사단은 더 나갈 까닭이 없다.
            if d.assignment == Assignment::Withdraw {
                d.walk(VecDeque::new());
            }
            finish_orders(&mut self.armies, d);
        }
    }

    /// 싸우다가 조직력이 바닥나 후퇴하기 시작한 사단. 하던 일을 거두고, 공격하다가 무너졌고 조직이
    /// 집결 중이면 회복한 뒤에 다시 나서게 표시한다.
    fn break_off(&mut self, broken: &[usize]) {
        for &i in broken {
            let d = &mut self.divisions[i];
            redeploy_corps(&mut self.armies, d);
            let attacking =
                d.entered_from.take().is_some() || d.assignment == Assignment::Recovering;
            d.stop();
            // 계획의 전제가 깨졌다. 쌓아 둔 목적지로 혼자 이어 가지 않는다.
            d.waypoints.clear();
            d.retreating = true;
            let owner = army::followed(&self.armies, d);
            let to = owner.and_then(|owner| self.armies[owner].destination);
            if attacking && let Some(to) = to {
                d.assignment = Assignment::Recovering;
                d.post = Some(to);
            }
        }
    }

    /// 가용 병력과 집결 대기를 조직에 적는다. 전멸해도 편성과 명령은 유지한다.
    pub(crate) fn mark_losses(&mut self, map: &Map) {
        // 공격이 끊긴 틱에는 길이 없고, 다음 배치가 다시 길을 준다.
        let waiting: Vec<bool> = self
            .divisions
            .iter()
            .map(|d| {
                held_back(map, &self.control, self.faction, d)
                    || (d.assignment == Assignment::Recovering
                        && d.path.is_empty()
                        && d.post != Some(d.location))
            })
            .collect();
        if !waiting.contains(&true) && self.divisions.iter().all(Division::is_alive) {
            return;
        }
        #[derive(Clone, Default)]
        struct Status {
            lost: bool,
            available: bool,
            moving: bool,
            waiting: bool,
        }
        let mut status = vec![Status::default(); self.armies.len()];
        for (d, waits) in self.divisions.iter().zip(waiting) {
            let Some(owner) = army::followed(&self.armies, d) else {
                continue;
            };
            if !d.is_alive() {
                status[owner].lost = true;
                self.armies[owner].redeploy = true;
            } else if d.available() {
                let group = &mut status[owner];
                group.available = true;
                // 적 칸에서 싸우는 사단은 길이 없어도 하던 일을 하고 있다.
                group.moving |= !waits && (!d.path.is_empty() || d.entered_from.is_some());
                group.waiting |= waits;
            }
        }
        for (army, group) in self.armies.iter_mut().zip(status) {
            // 다른 조직의 손실·회복 때문에 이 조직의 대기 사유나 분담이 바뀌면 안 된다.
            if group.lost && !group.available && army.active() {
                army.wait = Some(Wait::NoDivisions);
                army.forget_sectors();
            } else if group.waiting && (army.destination.is_some() || !group.moving) {
                army.wait = Some(if group.moving {
                    Wait::Partial
                } else {
                    Wait::Recovering
                });
            }
        }
    }

    /// 처음 보는 사단을 목록에 넣는다. 군단이 바다에 모이는 중이면 부르지 않는다: 막 나온 사단은 조직력이 없고, 바다에서는 돌아오지
    /// 않는다. 군단은 이미 떠났을 수도 있다.
    fn meet_divisions(&mut self, view: &View) {
        for seen in &view.divisions {
            let Some(own) = &seen.own else {
                continue;
            };
            if let Err(i) = self.divisions.binary_search_by_key(&seen.id, |d| d.id) {
                let d = Division::seen(seen, own);
                redeploy_corps(&mut self.armies, &d);
                self.leave_out(&d);
                self.divisions.insert(i, d);
            }
        }
    }

    // ---- 정하는 것 ----

    /// 다음 틱에 사단마다 할 일을 정한다.
    pub(crate) fn decide(&mut self, map: &Map, buffers: Buffers<'_>) {
        self.start_next(map, buffers.0);
        self.advance_orders();
        self.arrivals(map);
        self.deploy(map, buffers);
        self.put_off.clear();
        self.withdraw(map);
    }

    /// 직접 받은 명령을 마친 사단을 쌓아 둔 다음 목적지로 보낸다. 길은 지금의 통제권으로 찾는다. 배를 탈 해안을 잃어
    /// 길이 없으면 거기서 멈춘다. 다음 목적지는 앞의 곳에 간 다음의 일이라 건너뛰지 않는다.
    fn start_next(&mut self, map: &Map, pathfinder: &mut Pathfinder) {
        let (control, faction) = (&self.control, Some(self.faction));
        let ours = |p: ProvinceId| control[p.index()] == faction;
        for d in &mut self.divisions {
            while !d.waypoints.is_empty() && d.path.is_empty() && d.entered_from.is_none() {
                let to = d.waypoints.remove(0);
                let unit = map.unit_type(d.unit_type);
                if let Some(mut path) = pathfinder.find_direct(map, unit, ours, d.location, to) {
                    if d.landing {
                        // 안쪽을 찍어 두었어도 내린 데서 멈춘다.
                        let shore = path.iter().position(|&p| !map.is_sea(p));
                        path.truncate(shore.map_or(path.len(), |i| i + 1));
                    }
                    d.walk(path);
                } else if to != d.location {
                    d.waypoints.clear();
                }
                // 이미 와 있는 곳이면 건너뛴다. 남은 곳이 없으면 명령을 마친 것이다.
                finish_orders(&mut self.armies, d);
            }
        }
    }

    /// 실행 중인 첫 작전이나 집결지를 조직마다 가용 사단에 배분한다.
    fn deploy(&mut self, map: &Map, (pathfinder, pairs, costs): Buffers<'_>) {
        let ours: Vec<bool> = self
            .control
            .iter()
            .map(|&c| c == Some(self.faction))
            .collect();
        costs.follow(map, &ours);
        let mut members = self.members(map);
        self.note_ways(&members);
        // 직접 이동을 마치거나 전투에서 이탈한 사단의 군단에 표시된 변경을 야전군도 반영한다. 야전군의 국경을 따로 맡은 군단의
        // 변화는 야전군의 것이 아니다: 그 군단이 멈추거나 사단을 잃어도 야전군의 사단은 제자리에 있다.
        for i in 0..self.armies.len() {
            let parent = self.armies[i]
                .parent
                .and_then(|id| army::find(&self.armies, id));
            if self.armies[i].redeploy
                && let Some(parent) = parent
                && !share_border(&self.armies[i], &self.armies[parent])
            {
                self.armies[parent].redeploy = true;
                if !self.armies[i].independent() {
                    self.armies[i].redeploy = false;
                }
            }
        }
        let adrift = self.leave_out_adrift(map, &mut members);
        for (index, members) in members.iter_mut().enumerate() {
            let army = &self.armies[index];
            if army.dissolved || !army.active() {
                continue;
            }
            if members.is_empty() {
                self.armies[index].wait = Some(Wait::NoDivisions);
                self.armies[index].forget_sectors();
                continue;
            }
            if self.settled(army, members) {
                continue;
            }
            members.sort_unstable_by_key(|&i| (self.divisions[i].corps, self.divisions[i].id));
            let mut deployment = Deployment {
                map,
                faction: self.faction,
                control: &self.control,
                enemies: &self.enemies,
                armies: &self.armies,
                landings: &self.landings,
                pathfinder,
                pairs,
                costs,
            };
            let (wait, sectors) = deployment.assign(army, members, &mut self.divisions);
            let army = &mut self.armies[index];
            army.wait = wait;
            army.divide_into(sectors);
            army.redeploy = false;
        }
        self.tell_apart(map, &members, &adrift);
    }

    /// 바다에 선 사단을 작전의 배치에서 뺀다. 작전은 배를 타지 않으므로 줄 자리가 없다. 조직마다 뺀 사단이 있는가를 돌려준다.
    fn leave_out_adrift(&self, map: &Map, members: &mut [Vec<usize>]) -> Vec<bool> {
        let left_out = self.armies.iter().zip(members).map(|(army, members)| {
            let all = members.len();
            if army.destination.is_none() {
                members.retain(|&i| !map.is_sea(self.divisions[i].location));
            }
            members.len() < all
        });
        left_out.collect()
    }

    /// 따라가지 못하는 사단이 있는 조직에 그 까닭([`Wait::Apart`])을 적는다. 더 급한 까닭은 그대로 둔다. 데려오거나 잃으면
    /// 배치를 다시 정하면서 지워진다.
    ///
    /// 작전에서는 바다에 선 사단(`adrift`)과, 자리를 받은 사단들과 땅으로 이어지지 않은 곳에 하는 일 없이 있는 사단이다. 누구의
    /// 땅인지는 보지 않는다: 같은 땅덩이에서 적에게 막힌 것은 싸워서 풀 일이다. 집결에서는 바다에서 조직력을 기다리는
    /// 사단이다. 거기서는 돌아오지 않는다.
    fn tell_apart(&mut self, map: &Map, members: &[Vec<usize>], adrift: &[bool]) {
        for (index, troops) in members.iter().enumerate() {
            let army = &self.armies[index];
            if army.dissolved || !army.active() {
                continue;
            }
            let apart = if army.destination.is_some() {
                troops
                    .iter()
                    .any(|&i| self.stuck_at_sea(map, &self.divisions[i]))
            } else {
                adrift[index] || self.is_split(map, troops)
            };
            let wait = &mut self.armies[index].wait;
            match (apart, *wait) {
                (true, None | Some(Wait::Partial | Wait::Recovering)) => *wait = Some(Wait::Apart),
                (true, Some(Wait::NoDivisions)) if adrift[index] => *wait = Some(Wait::Apart),
                _ => {}
            }
        }
    }

    /// 바다에서, 돌아오지 않을 조직력을 기다리는가.
    fn stuck_at_sea(&self, map: &Map, d: &Division) -> bool {
        map.is_sea(d.location)
            && (held_back(map, &self.control, self.faction, d)
                || (d.assignment == Assignment::Recovering && d.post != Some(d.location)))
    }

    /// 일하는 사단이 하나도 없는 땅덩이에 하는 일 없는 사단이 있는가. 아무도 일하지 않으면 다른 까닭이 있다.
    fn is_split(&self, map: &Map, troops: &[usize]) -> bool {
        let idle = |i: usize| self.divisions[i].assignment == Assignment::Idle;
        if !troops.iter().any(|&i| idle(i)) || troops.iter().all(|&i| idle(i)) {
            return false;
        }
        let land = |p: ProvinceId| map.passable(p);
        let Some(lands) = placement::lands(map, land, troops, &self.divisions) else {
            return false;
        };
        let at_work: Vec<_> = troops
            .iter()
            .zip(&lands)
            .filter(|(i, _)| !idle(**i))
            .collect();
        let deserted = |land: &usize| at_work.iter().all(|(_, busy)| *busy != land);
        troops
            .iter()
            .zip(&lands)
            .any(|(&i, land)| idle(i) && deserted(land))
    }

    /// 통제권·편성·명령이 그대로면 전선과 확보한 지역을 지키던 사단은 계속 그 자리로 간다. 출발 대기
    /// 중이거나 섬멸할 적의 배치가 달라질 수 있으면 다시 판단한다.
    fn settled(&self, army: &Army, members: &[usize]) -> bool {
        if self.put_off.contains(&army.id) {
            return false;
        }
        let keeps = matches!(
            army.queue.first(),
            Some(Mission::Front { .. } | Mission::Occupy(_))
        );
        let holding = |&i: &usize| self.divisions[i].assignment == Assignment::Hold;
        // 따라가지 못하는 사단이 있다는 것은 나머지의 자리와 상관이 없다.
        let waits = army.wait.is_some_and(|wait| wait != Wait::Apart);
        let still = !army.redeploy && !waits && army.destination.is_none();
        still && keeps && members.iter().all(holding)
    }

    /// 이 조직을 따르는 가용 사단의 칸 번호.
    pub(crate) fn troops(&self, index: usize) -> impl Iterator<Item = usize> + '_ {
        let follows =
            move |d: &Division| d.available() && army::followed(&self.armies, d) == Some(index);
        (0..self.divisions.len()).filter(move |&i| follows(&self.divisions[i]))
    }

    /// 야전군이 나눈 구간을 지금 선 사단들로 다시 그린다. 사단의 자리는 그대로다. 다시 접속했을 때 쓴다. 맡겨 둔 구간의 차례를
    /// 잇는다. 멈춰 둔 야전군의 구간은 맡겨 둔 그대로다.
    pub(crate) fn draw_sectors(&mut self, map: &Map, (pathfinder, pairs, costs): Buffers<'_>) {
        // 다시 접속한 참모의 비용은 아직 아무 땅도 우리 것으로 보지 않는다.
        let ours: Vec<bool> = self
            .control
            .iter()
            .map(|&c| c == Some(self.faction))
            .collect();
        costs.follow(map, &ours);
        for index in 0..self.armies.len() {
            let army = &self.armies[index];
            if !army.running && army.wait == Some(Wait::Paused) {
                continue;
            }
            if !army.field || !army.running || army.destination.is_some() {
                self.armies[index].forget_sectors();
                continue;
            }
            // 바다에 선 사단은 구간을 나눌 때 세지 않는다([`Desk::leave_out_adrift`]).
            let ashore = |&i: &usize| !map.is_sea(self.divisions[i].location);
            let mut troops: Vec<_> = self.troops(index).filter(ashore).collect();
            if troops.is_empty() {
                self.armies[index].forget_sectors();
                continue;
            }
            troops.sort_unstable_by_key(|&i| (self.divisions[i].corps, self.divisions[i].id));
            let mut deployment = Deployment {
                map,
                faction: self.faction,
                control: &self.control,
                enemies: &self.enemies,
                armies: &self.armies,
                landings: &self.landings,
                pathfinder,
                pairs,
                costs,
            };
            let mission = army.queue.first();
            let guards = coast::guarded(mission).is_some_and(|coast| !coast.is_empty());
            if let Some(front) = mission.filter(|_| guards) {
                // 어느 군단이 어느 칸에 몇을 세우는지는 [`Desk::mark_uneven`]이 견준다. 한 칸에 두 군단이 설 수도 있다.
                let guard = deployment.deal(army, front, &troops, &self.divisions);
                self.armies[index].divide_into(guard.sectors);
                continue;
            }
            let area = match mission {
                Some(Mission::Occupy(area)) => area.clone(),
                front => front_cells(front).unwrap_or_default(),
            };
            if area.is_empty() {
                self.armies[index].forget_sectors();
                continue;
            }
            let (_, sectors) = deployment.parties(army, &troops, &area, &self.divisions);
            // 제 군단의 구간이 아닌 칸에 선 사단은 맡은 칸이 없다. 전선의 칸에 서 있어도 그 칸을 맡은 것으로 읽지 않는다.
            for &i in troops.iter() {
                let d = &mut self.divisions[i];
                let posted = sectors
                    .iter()
                    .any(|s| (Some(s.0), Some(s.1)) == (d.post, d.corps));
                if !posted && d.assignment == Assignment::Hold && d.path.is_empty() {
                    d.stop();
                }
            }
            self.armies[index].divide_into(sectors);
        }
    }

    /// 보지 못한 사이에 사단들이 고르지 않게 선 조직은 자리를 다시 나누게 한다. 직접 보낸 이동이 끝났거나 새 사단이 나와 맡은 땅의
    /// 칸에 섰으면, 돌아온 참모에게는 그 칸을 지키던 사단으로 보인다. 끊기지 않은 참모는 그때 자리를 다시 나눴다.
    ///
    /// 새로 나눠 봐서 칸마다의 사단 수가 같으면 그대로 둔다. 값이 같은 자리끼리 짝만 달라져 사단들이 자리를 바꾸지 않게 한다.
    pub(crate) fn mark_uneven(&mut self, map: &Map, (pathfinder, pairs, costs): Buffers<'_>) {
        let ours: Vec<bool> = self
            .control
            .iter()
            .map(|&c| c == Some(self.faction))
            .collect();
        costs.follow(map, &ours);
        for index in 0..self.armies.len() {
            let army = &self.armies[index];
            let mut troops: Vec<_> = self.troops(index).collect();
            // 여기에 들지 않는 조직은 표시가 없어도 다음에 정할 때 자리를 나눈다.
            if !army.active() || troops.is_empty() || !self.settled(army, &troops) {
                continue;
            }
            troops.sort_unstable_by_key(|&i| (self.divisions[i].corps, self.divisions[i].id));
            let mut deployment = Deployment {
                map,
                faction: self.faction,
                control: &self.control,
                enemies: &self.enemies,
                armies: &self.armies,
                landings: &self.landings,
                pathfinder,
                pairs,
                costs,
            };
            let mut anew = self.divisions.clone();
            deployment.assign(army, &troops, &mut anew);
            let posts = |divisions: &[Division]| {
                let posts = troops.iter().map(|&i| &divisions[i]);
                let mut posts: Vec<_> = posts.map(|d| (d.corps, d.post)).collect();
                posts.sort_unstable();
                posts
            };
            if posts(&anew) != posts(&self.divisions) {
                self.armies[index].redeploy = true;
            }
        }
    }

    /// 조직마다 실제로 명령을 내릴 가용 사단의 칸 번호. 따를 명령이 없는 사단은 하던 자동 이동을
    /// 거둔다: 중지된 군단은 야전군으로 복귀하지 않는다. 바다를 건너는 중이면 내린 다음에 멈춘다.
    fn members(&mut self, map: &Map) -> Vec<Vec<usize>> {
        let mut members = vec![Vec::new(); self.armies.len()];
        for i in 0..self.divisions.len() {
            let crossing = self.is_crossing(map, &self.divisions[i]);
            let d = &mut self.divisions[i];
            if d.corps.is_none() || !d.available() {
                continue;
            }
            let owner = army::followed(&self.armies, d);
            if let Some(owner) = owner.filter(|&owner| self.armies[owner].active()) {
                members[owner].push(i);
            } else if crossing {
                d.finish_crossing(map);
            } else if d.assignment != Assignment::Idle {
                d.stop();
            }
        }
        members
    }

    /// 사단마다 따르는 조직이 어디로 가는지 적는다([`Division::onward`]). 모으는 조직이 아니면 지운다.
    fn note_ways(&mut self, members: &[Vec<usize>]) {
        for (army, members) in self.armies.iter().zip(members) {
            let bound = army.bound_for();
            for &i in members {
                self.divisions[i].onward.clone_from(&bound);
            }
        }
    }

    /// 적 칸에서 스스로 물러나는 사단의 길. 떠나온 칸이 아직 아군 땅이거나 바다면 그리로 가고, 빼앗겼으면
    /// 후퇴와 같은 규칙으로 고른다(rules.md §3). 갈 곳이 없으면 생길 때까지 그 자리에서 싸운다.
    /// 떠나온 곳이 아닌 바다로는 스스로 나가지 않는다: 항구가 아니면 병력의 절반을 잃는다.
    fn withdraw(&mut self, map: &Map) {
        for i in 0..self.divisions.len() {
            let d = &self.divisions[i];
            if d.assignment != Assignment::Withdraw
                || d.next_province()
                    .is_some_and(|p| self.ours(p) || map.is_sea(p))
            {
                continue;
            }
            let home = d
                .entered_from
                .filter(|&p| self.ours(p) || map.is_sea(p))
                .or_else(|| self.refuge(map, d));
            self.divisions[i].walk(home.into_iter().collect());
        }
    }

    /// 물러날 이웃 칸: 들어갈 수 있고, 우리가 통제하고, 후퇴 중이 아닌 적이 없는 곳 가운데 가장
    /// 싼 곳. 비용이 같으면 번호가 작은 곳이다.
    fn refuge(&self, map: &Map, d: &Division) -> Option<ProvinceId> {
        let contested = |p| {
            self.enemies
                .iter()
                .any(|enemy| enemy.location == p && !enemy.retreating)
        };
        map.roads(d.location)
            .iter()
            .filter(|road| self.ours(road.to) && !contested(road.to))
            .filter_map(|road| Some((road.cost?, road.to)))
            .min()
            .map(|(_, to)| to)
    }

    // ---- 서버에 보내는 것 ----

    /// 사단에게 실제로 걷게 할 길.
    ///
    /// 서버는 군단의 문턱을 모르므로, 공격이 끊겨 문턱까지 회복하기를 기다리는 사단에게는 적지 앞
    /// 칸까지의 길만 준다. 바다 건너의 적지로 가던 사단이면 배를 타기 전의 해안까지이고, 이미 바다에 있으면 그 자리다:
    /// 바다에서는 조직력이 돌아오지 않으므로 새 명령을 기다린다. 이미 걷고 있는 걸음은 잇는다. 길이의 상한을 넘는 길은
    /// 앞부분만 주고, 걷는 동안 나머지를 잇는다.
    pub(crate) fn route(&self, map: &Map, d: &Division) -> Vec<ProvinceId> {
        let resting = d.assignment == Assignment::Recovering;
        let walking = usize::from(d.progress > 0);
        let hostile = |&p: &ProvinceId| !self.ours(p) && !map.is_sea(p);
        let mut length = d.path.len();
        if resting && let Some(first) = d.path.iter().skip(walking).position(hostile) {
            // 그 앞의 바다로도 나서지 않는다.
            let before = d.path.iter().skip(walking).take(first);
            let shore = before
                .enumerate()
                .filter(|(_, p)| !map.is_sea(**p))
                .max_by_key(|(at, _)| *at);
            length = walking + shore.map_or(0, |(at, _)| at + 1);
        }
        d.path.iter().copied().take(length.min(MAX_PATH)).collect()
    }
}
