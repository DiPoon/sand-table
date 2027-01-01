//! 어디에 먼저 보낼지: 필요한 곳을 목록의 차례로 늘어놓고, 저마다 남는 재고가 있는 가장 가까운 칸에서
//! 보낸다(economy.md §8). 남는 칸과 길을 찾는 것은 [`crate::supply`]다.
//!
//! 차례는 이렇다: 적과 맞댄 사단, 플레이어가 "여기에 먼저 모으기"로 가리킨 칸, 나머지 사단, 그리고 목록의
//! 줄마다의 일. 재고를 채우는 줄에서는 전선 뒤의 허브를 목표까지 채운다. 맨 끝에 남는 것을 전선 뒤의 허브로
//! 밀어 준다. 먼저 채울 군단으로 표시한 군단의 칸은 같은 줄의 다른 칸보다 앞이다.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec::Vec;
use core::cell::Cell;
use core::cmp::Reverse;

use sim::{ArmyId, DivisionId, FactionId, Job, Order, ProvinceId, Send, SendId, Work, WorkId};
use view::{DivisionView, View};

use super::books::remaining;
use super::choose::job;
use super::overseas::{Quay, Trial, Water};
use super::{Cause, Held, JUDGE_EVERY, LATE, Line, Production, Stage};
use crate::map::Map;
use crate::supply::{DAY, Homes, LEFT_FOR_URGENT, LOT, Net, Pool, Way, least, sails};

/// 전선의 칸에 쌓아 두는 비축(저장량 대비 ‰).
const KEEP: i64 = 600;
/// 남는 것으로 허브를 채우는 끝(‰). 가득 채우면 공장에서 오던 것이 설 자리가 없다.
const BRIM: i64 = 900;
/// 허브의 재고가 이보다 적어야 다른 허브에서 넘치는 것을 받는다(‰).
const ROOMY: i64 = 750;
/// 먼저 모으는 칸에 직접 시킨 일이 남기는 비축(저장량의 ‰). 0이면 거기 선 사단이 쓸 것까지 다 쓰고, 1000이면 가득 차도 그
/// 일이 시작하지 않는다.
const GATHERED: i64 = 500;
/// 공장의 칸은 저장량의 이만큼(‰)이 모이면 거둔다.
const PILE: i64 = 500;
/// 공장의 칸에서 거두는 것은 서버가 받는 보내기의 수의 이만큼(몇 분의 1)까지는 늘 쥔다.
const GATHERS: usize = 4;
/// 그 위로는 남는 자리만 쓴다: 급한 것의 자리([`URGENT_ONLY`])에 더해 이만큼(몇 분의 1)을 일과 허브에 보낼 자리로
/// 남긴다. [`LEFT_FOR_FACTORIES`]보다 많아야 한다. 아니면 거두는 것이 자리를 다 쥔 동안 [`Shipping::may_send`]가 일에
/// 새로 보내지 못하게 한다.
const LEFT_FOR_WORKS: usize = 10;
/// 공장의 칸에서 가까운 허브로 거둘 때 구간마다 남겨 둘 자리(틱). 다른 덜 급한 것보다 적다: 공장이 서지 않는 것이
/// 먼저다.
const HOME_LEAVES: i64 = DAY / 4;
/// 한 번 따질 때 걸 수 있는 수([`MOST_AT_ONCE`])가 먼저 떨어졌으면, 여섯 틱을 기다리지 않고 이만큼(틱) 뒤에 이어서
/// 따진다. 낸 것이 뷰에 보이기까지의 시간이다.
const SOON: u64 = 2;
/// 이만큼(틱) 내리 하나도 옮기지 못한 보내기는 까닭과 상관없이 거둔다.
const STUCK_FOR: u64 = 24;
/// 한 번 따질 때 새로 거는 보내기의 수. 방이 한 진영의 명령을 쌓아 두는 한도(256) 안에 든다.
const MOST_AT_ONCE: usize = 128;
/// 뷰에서 아직 보지 못한 보내기까지 더한 수. 방이 밀려 이어서 따진 것이 앞의 것과 한 틱에 닿아도, 새로 시키는 일과 더해
/// 256 안이다. 플레이어가 낸 명령이 거부되지 않게 한다.
const MOST_UNSEEN: usize = 176;
/// 그 가운데, 필요한 곳을 다 본 다음 공장의 칸에서 거두고 넘치는 허브에서 넘기는 데 남겨 두는 수. 위에서 다 쓰면
/// 공장 곁의 허브가 가득 차 생산이 멈춘다.
const LEFT_FOR_FACTORIES: usize = 48;
/// 서버가 받는 보내기의 수 가운데 이만큼(몇 분의 1)은 급한 것의 자리로 남긴다.
const URGENT_ONLY: usize = 4;
/// 한 곳을 위해 한 번에 쓰는 길의 수.
const MOST_WAYS: usize = 4;

/// 걸었고 아직 뷰에서 보지 못한 보내기.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AskedSend {
    pub path: Vec<ProvinceId>,
    pub amount: i64,
    /// 건 틱. [`LATE`]틱이 지나도 보이지 않으면 거부된 것이다.
    pub tick: u64,
}

/// 구간이 좁아 다 보내지 못하는 곳.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Narrow {
    pub at: ProvinceId,
    /// 거기로 나르는 줄. 없으면 거기서 허브로 내보내지 못하는 것이다.
    pub line: Option<Line>,
    /// 언제부터 그랬는가.
    pub since: u64,
}

/// 자동 보급의 기억. 플레이어가 정한 것(`rally`, `favored`)만 맡긴다.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Supply {
    /// 플레이어가 "여기에 먼저 모으기"로 가리킨 칸. 번호 순.
    pub rally: Vec<ProvinceId>,
    /// 먼저 채울 군단. 번호 순.
    pub favored: Vec<ArmyId>,
    /// 마지막으로 따진 틱.
    pub judged: Option<u64>,
    /// 지금까지 본 가장 큰 보내기 번호.
    pub last_send: u32,
    pub asked: Vec<AskedSend>,
    /// 칸의 번호 순.
    pub narrow: Vec<Narrow>,
    /// 지난번에 따질 때 움직이지 않던 보내기와, 언제부터 그랬는가. 번호 순.
    pub stuck: Vec<(SendId, u64)>,
    /// 내보낼 것이 있지만, 나라가 걸 수 있는 보내기(걸어 둔 것이나 이번에 새로 거는 것)를 다 써서 기다리는 공장의 칸. 번호 순. 길이 좁은 것이
    /// 아니므로 철도를 넓히는 줄은 보지 않는다.
    pub queued: Vec<ProvinceId>,
    /// 가득 차 멈춘 공장의 칸 가운데, 받을 허브는 있는데 나가는 길이 다 차서 내보내지 못하는 곳. 번호 순. 여기에도 `queued`에도
    /// `saving`에도 없으면 닿는 허브가 모두 찬 것이다.
    pub pent: Vec<ProvinceId>,
    /// 가득 차 멈춘 공장의 칸 가운데, 그 칸의 일과 사단이나 전선이 쓸 몫으로 잡아 두어 내보내지 않는 곳. 번호 순.
    pub saving: Vec<ProvinceId>,
    /// 길이 막은 곳(`pent`) 가운데, 막힌 철도를 푸는 줄이 더 나를 길을 찾지 못한 곳. 번호 순.
    pub walled: Vec<ProvinceId>,
    /// 길이 막은 곳 가운데, 더 나를 길은 찾았지만 값을 댈 재고가 모자라 아직 넓히지 못하는 곳. 번호 순.
    pub unpaid: Vec<ProvinceId>,
    /// 하루 안에 보급을 잃었거나 쉬는 바다 칸. 다시 접속해도 잊지 않게 맡긴다([`super::resume::ShutWater`]).
    pub waters: BTreeMap<ProvinceId, Water>,
    /// 마지막으로 시험 삼아 보낸 것을 잃은 틱.
    pub failed: Option<u64>,
    /// 적 군함이 보이는 바다 칸과, 거기서 한 틱에 가라앉힐 보급의 양. 뷰마다 새로 본다.
    pub raiders: BTreeMap<ProvinceId, i64>,
    /// 바다로 보급을 받아야 하는데 오는 바닷길이 모두 막힌 항구. 번호 순.
    pub shut: Vec<ProvinceId>,
    /// 바다로 보급을 받아야 하는데 플레이어가 막은 바다 때문에 올 길이 없는 항구. 번호 순.
    pub severed: Vec<ProvinceId>,
    /// 적 군함에게 맞는 바다라 한꺼번에 보내려고 모으고 있는 항구와, 거기서 받을 항구. 번호 순.
    pub gathering: Vec<(ProvinceId, ProvinceId)>,
    /// 바다 건너로 보내려고 본 길 위에 적 군함이 보이는 바다. 막혀서 보내지 않은 길의 것도 든다.
    pub barred: BTreeSet<ProvinceId>,
    /// 다 받지 못하는 자기 사단과 그 까닭. 번호 순.
    pub divisions: Vec<(DivisionId, Lack)>,
    /// 다 받지 못하는 일과 그 까닭. 번호 순.
    pub works: Vec<(WorkId, Lack)>,
}

/// 필요한 생산품이 그 칸에 없는 까닭.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Lack {
    /// 이어진 땅 어디에도 쓸 재고가 남지 않았다.
    Empty,
    /// 이어진 땅에 허브도 공장도 없다: 길이 끊겼다. 거기서 쉬는 사단은 조직력도 되찾지 못한다.
    Cut,
    /// 재고는 있는데 거기로 가는 구간이 하루 치까지 찼다.
    Narrow,
    /// 싸우느라 받지 못한다: 일하는 칸이 교전 중이거나, 적의 칸을 치는 사단이 떠나온 칸에서도 싸우고 있다.
    Fighting,
    /// 보내는 중이다.
    Coming,
    /// 바다 건너에서 와야 하는데, 오는 길에 적 군함에게 많이 잃어 쉬고 있다.
    Raided,
    /// 바다 건너에서 와야 하는데, 플레이어가 막은 바다를 지나지 않고는 올 길이 없다.
    Forbidden,
    /// 아직 따지지 못했다. 이번에 걸 수 있는 보내기가 찼고, 다음에 따질 때 건다.
    Waiting,
}

/// 한 칸에 선 우리 사단들이 필요로 하는 것.
#[derive(Default)]
struct Troops {
    /// 잃은 병력을 채우는 값.
    missing: i64,
    /// 적과 맞댄 칸인가.
    front: bool,
    /// 먼저 채울 군단의 사단이 있는가.
    favored: bool,
}

impl Troops {
    /// 칸에 있어야 할 양: 채울 만큼과, 전선이면 비축.
    fn want(&self, map: &Map) -> i64 {
        let keep = if self.front {
            map.economy.cell_storage * KEEP / 1000
        } else {
            0
        };
        self.missing.saturating_add(keep)
    }
}

/// 한 칸의 필요 하나.
struct Need {
    at: ProvinceId,
    line: Line,
    /// 칸에 있어야 할 양.
    want: i64,
    /// 있는 것과 오는 것이 이만큼이면 더 보내지 않는다. 조금 줄 때마다 보내면 명령이 잦다.
    enough: i64,
}

/// 필요 하나를 따진 결과.
struct Served {
    /// 그 칸에 있는 것과 오고 있는 것, 새로 보내는 것을 더한 양.
    got: i64,
    lack: Option<Lack>,
}

/// 보낼 것을 정하는 동안의 셈.
pub(super) struct Shipping<'a, 'n> {
    pub(super) map: &'a Map,
    pub(super) view: &'a View,
    pub(super) net: &'n mut Net<'a>,
    homes: Homes,
    /// 새로 걸 것.
    pub(super) sends: Vec<(Vec<ProvinceId>, i64)>,
    /// 서버의 한도까지 더 걸 수 있는 수. 덜 급한 것은 [`URGENT_ONLY`]분의 1을 남긴다.
    slots: usize,
    /// 이번에 따질 때 더 걸 수 있는 수.
    turns: usize,
    /// 공장의 칸에서 거두는 차례까지 남겨 두는 수.
    for_factories: usize,
    /// 걸 수 있는 수를 다 써서 이번에 내보내지 못한 공장의 칸.
    queued: Vec<ProvinceId>,
    /// 가득 차 멈춘 공장이 있지만, 거기서 쓸 몫을 빼면 내보낼 것이 없는 칸.
    saving: Vec<ProvinceId>,
    /// 걸 수 있는 수가 다해 이번에 길을 보지 못한 곳.
    pub(super) passed: Vec<ProvinceId>,
    /// 이어진 땅마다, 그 땅에 남는 재고가 없어 채우지 못한 양. 바다 건너에서 보낼 것이다.
    pub(super) unmet: BTreeMap<Pool, i64>,
    /// 항구가 하나도 없는 땅의 해안에 짓는 허브들. 바다 건너에서 바로 공사로 보낸다.
    pub(super) quays: Vec<Quay>,
    /// 첫 항구를 짓고 있는 해안마다, 배가 올 수 있는가([`Shipping::landings`]).
    pub(super) landings: BTreeMap<ProvinceId, bool>,
    /// 이번에 바다 건너에서 이어진 땅마다 보내기로 한 양.
    pub(super) crossed: BTreeMap<Pool, i64>,
    /// 오는 바닷길이 모두 막힌 항구들. 짓고 있는 첫 항구도 든다.
    pub(super) shut: BTreeSet<ProvinceId>,
    /// 막은 바다 때문에 올 길이 없는 항구들([`Supply::severed`]).
    pub(super) severed: BTreeSet<ProvinceId>,
    /// 받을 땅마다, 모았다가 한꺼번에 보내는 항구와 받을 항구([`Supply::gathering`]).
    pub(super) gathering: BTreeMap<Pool, (ProvinceId, ProvinceId)>,
    /// 보내려고 본 길 위의 적 군함([`Supply::barred`]).
    pub(super) barred: BTreeSet<ProvinceId>,
    /// 이번에 시험해 볼 바닷길.
    pub(super) trials: Vec<Trial>,
    /// 걸 것이 남았는데 이번에 걸 수 있는 수가 먼저 떨어졌는가.
    cut_short: Cell<bool>,
    narrow: Vec<(ProvinceId, Option<Line>)>,
    /// 다 얻지 못한 일이 있는 칸과, 그런 일 가운데 가장 앞선 줄. 그 칸에 오는 것은 모두 그 줄의 몫이다.
    /// 사단은 적지 않는다: 한 칸에서 사단이 먼저 받는 것은 서버의 규칙이다.
    short: BTreeMap<ProvinceId, Line>,
    /// 채우는 칸마다 비축으로 이미 잡은 양. 목표까지 채우고 나서 끝까지 채울 때 같은 재고를 두 번 잡지 않는다.
    kept: BTreeMap<ProvinceId, i64>,
    /// 먼저 모으는 칸마다, 거기 직접 시킨 일이 더 쓸 수 있는 양([`Production::draw_on_gathered`]).
    over: BTreeMap<ProvinceId, i64>,
}

impl Supply {
    /// 새 뷰에서, 걸어 둔 것이 보이는지 본다. 잃은 칸의 "먼저 모으기"는 거둔다.
    pub(super) fn follow(&mut self, map: &Map, us: FactionId, view: &View) {
        self.follow_waters(map, us, view);
        for send in view.sends.iter().filter(|s| s.id.0 > self.last_send) {
            let same = |a: &AskedSend| a.path == send.path;
            if let Some(at) = self.asked.iter().position(same) {
                self.asked.remove(at);
            }
        }
        let newest = view.sends.last().map_or(0, |s| s.id.0);
        self.last_send = self.last_send.max(newest);
        self.asked
            .retain(|a| view.tick < a.tick.saturating_add(LATE));
        self.rally
            .retain(|p| view.provinces[p.index()].own.is_some());
        let ours = |id: DivisionId| view.division(id).is_some_and(|d| d.own.is_some());
        self.divisions.retain(|&(id, _)| ours(id));
        let works = &view.faction.works;
        self.works
            .retain(|&(id, _)| works.iter().any(|w| w.id == id));
    }

    /// 걸었고 아직 보이지 않는 것을 보내기의 모양으로. 번호는 아직 없다.
    pub(super) fn pending(&self) -> Vec<Send> {
        let send = |a: &AskedSend| Send {
            id: SendId(0),
            path: a.path.clone(),
            left: a.amount,
            moved: 0,
            lost: 0,
        };
        self.asked.iter().map(send).collect()
    }

    pub(super) fn due(&self, tick: u64) -> bool {
        self.judged
            .is_none_or(|last| tick >= last.saturating_add(JUDGE_EVERY))
    }

    /// 칸을 "먼저 모으기"로 가리키거나 거둔다.
    pub(crate) fn rally_at(&mut self, at: ProvinceId, on: bool) {
        set(&mut self.rally, at, on);
        self.judged = None;
    }

    /// 군단을 먼저 채우게 하거나 거둔다.
    pub(crate) fn favor(&mut self, army: ArmyId, on: bool) {
        set(&mut self.favored, army, on);
        self.judged = None;
    }

    pub(crate) fn lack_of(&self, work: WorkId) -> Option<Lack> {
        let at = self.works.binary_search_by_key(&work, |w| w.0).ok()?;
        Some(self.works[at].1)
    }
}

/// 번호 순의 목록에 하나를 넣거나 뺀다.
fn set<T: Ord>(list: &mut Vec<T>, item: T, on: bool) {
    match (list.binary_search(&item), on) {
        (Err(at), true) => list.insert(at, item),
        (Ok(at), false) => drop(list.remove(at)),
        _ => {}
    }
}

/// 부대가 재고를 받는 칸. 사단은 선 땅이고, 군함은 맞닿은 항구다: 서버의 규칙대로 싸움이 없는 자기 허브 가운데 재고가
/// 가장 많은 곳이다(rules.md §11). 배를 탄 사단, 항구 앞이 아닌 군함, 적 군함과 같은 칸에 있는 군함은 받지 못한다.
fn station(map: &Map, view: &View, d: &DivisionView) -> Option<ProvinceId> {
    if !map.unit_type(d.unit_type).naval {
        return (!map.is_sea(d.province)).then_some(d.province);
    }
    let foe = |o: &DivisionView| {
        let ship = map.unit_type(o.unit_type).naval && !o.retreating;
        ship && o.province == d.province && o.faction != d.faction
    };
    if view.divisions.iter().any(foe) {
        return None;
    }
    let stock = |p: ProvinceId| {
        let port = &view.provinces[p.index()];
        let own = port.own.filter(|_| port.hub > 0 && !port.in_battle)?;
        Some((own.stock, Reverse(p)))
    };
    let shores = map.lanes(d.province).iter().map(|lane| lane.to);
    shores
        .filter(|&p| stock(p).is_some())
        .max_by_key(|&p| stock(p))
}

/// 적의 칸에서 싸우는 사단이 재고를 받는 칸: 떠나온 우리 칸이고, 거기서도 싸우고 있지 않을 때다(rules.md §5).
fn base(view: &View, d: &DivisionView) -> Option<ProvinceId> {
    let from = d.own.as_ref()?.entered_from?;
    let province = &view.provinces[from.index()];
    (province.own.is_some() && !province.in_battle).then_some(from)
}

/// 재고를 받는 칸마다의 우리 부대들. 걸어서 지나가는 사단과 후퇴하는 사단은 뺀다. 적의 칸에서 싸우는 사단은 떠나온 칸에
/// 든다.
fn troops(
    map: &Map,
    faction: FactionId,
    view: &View,
    favored: &[ArmyId],
) -> BTreeMap<ProvinceId, Troops> {
    let ours = |p: ProvinceId| view.provinces[p.index()].controller == Some(faction);
    let hostile = |p: ProvinceId| {
        let owner = view.provinces[p.index()].controller;
        owner.is_some_and(|c| c != faction) && map.passable(p)
    };
    let mut troops: BTreeMap<ProvinceId, Troops> = BTreeMap::new();
    for d in &view.divisions {
        let Some(own) = d.own.as_ref().filter(|_| !d.retreating) else {
            continue;
        };
        let leaves = |&next: &ProvinceId| ours(next) || map.is_sea(next);
        let leaving = own.halt.is_none() && own.path.first().is_some_and(leaves);
        let stands = station(map, view, d).filter(|&at| ours(at));
        let at = match stands {
            Some(at) if !leaving => Some(at),
            Some(_) => None,
            None => base(view, d),
        };
        let Some(at) = at else {
            continue;
        };
        let here = troops.entry(at).or_insert_with(|| Troops {
            front: map.roads(at).iter().any(|road| hostile(road.to)),
            ..Troops::default()
        });
        here.missing = here.missing.saturating_add(missing(map, d));
        here.favored |= own.army.is_some_and(|a| favored.contains(&a));
    }
    troops
}

/// 사단 하나의 잃은 병력을 다 채우는 데 드는 양. 조직력에는 들지 않는다.
pub(super) fn missing(map: &Map, d: &DivisionView) -> i64 {
    let unit = map.unit_type(d.unit_type);
    let strength = i64::from(unit.max_strength) - i64::from(d.strength);
    strength * map.economy.repair_cost
}

/// 일이 틱마다 받을 수 있는 양.
pub(super) fn pace(map: &Map, work: &Job) -> i64 {
    match work {
        Job::Factory { .. } => map.economy.factory_pace,
        Job::Hub { .. } => map.economy.hub_pace,
        Job::Rail { .. } => map.economy.rail_pace,
        Job::Raise { unit_type, .. } => map.unit_type(*unit_type).raise_pace,
        Job::Demolish { .. } => 0,
    }
}

/// 허브 `hubs`개에 비축을 빼고 남은 자리(`above`)가 절반 찼다고 볼 재고.
///
/// 자리가 좁으면 절반보다 적을 수 있다: 공장의 칸은 [`least`]보다 좁은 자리에는 보내지 않으므로, 허브마다 그만큼은 끝내 차지
/// 않을 수 있다. 하나도 없는데 찼다고 하지는 않는다.
pub(super) fn half_full(map: &Map, above: i64, hubs: i64) -> i64 {
    (above / 2).min(above - least(map) * hubs).max(1)
}

/// 이 허브가 넘치는 것을 더 받을 수 있는 양. 오고 있는 것은 온 것으로 친다.
fn room(map: &Map, view: &View, net: &Net<'_>, at: ProvinceId) -> i64 {
    let province = &view.provinces[at.index()];
    let stock = province.own.map_or(0, |own| own.stock);
    map.economy.storage(province.hub) * ROOMY / 1000 - stock - net.bound[at.index()]
}

/// 넘치는 것을 받을 자리가 있는 허브인가.
pub(super) fn has_room(map: &Map, view: &View, net: &Net<'_>, at: ProvinceId) -> bool {
    let open = view.provinces[at.index()].hub > 0 && net.open[at.index()];
    open && room(map, view, net, at) >= least(map) // 그보다 적으면 보내는 쪽이 건너뛴다
}

/// 이 레벨의 공장이 반나절 동안 만들 양.
pub(super) fn soon(map: &Map, factory: u8) -> i64 {
    Map::at_level(&map.economy.factory_output, factory) * DAY / 2
}

/// 일하는 칸에 있어야 할 양. 이틀 치만 잡는다: 값을 모두 잡아 두면, 한참 뒤에 쓸 것 때문에 아래의 줄이 서 있게 된다.
fn work_want(map: &Map, work: &Job, cost: i64) -> i64 {
    cost.min(2 * pace(map, work) * DAY)
}

impl Production {
    /// 더 쓸모가 없거나 길이 막힌 보내기를 가려, 거둘 번호를 돌려준다.
    pub(super) fn stale_sends(
        &self,
        map: &Map,
        faction: FactionId,
        view: &View,
    ) -> BTreeSet<SendId> {
        let troops = troops(map, faction, view, &[]);
        let mut sites: BTreeSet<ProvinceId> = self.supply.rally.iter().copied().collect();
        let works = view.faction.works.iter().map(|w| w.job.sites());
        let asked = self.asked.iter().map(|a| job(a.task).sites());
        for (a, b) in works.chain(asked) {
            sites.insert(a);
            sites.extend(b);
        }
        let province = |p: ProvinceId| &view.provinces[p.index()];
        // 쓸 곳이 있는 칸에서 허브로 거두기로 한 것이, 그 칸의 몫을 빼고 남는 것보다 많은가.
        let reserves = self.reserves(map, view, &troops);
        let gathers = |s: &Send| province(s.from()).hub == 0 && province(s.to()).hub > 0;
        let mut leaving: BTreeMap<ProvinceId, i64> = BTreeMap::new();
        for send in view.sends.iter().filter(|s| gathers(s)) {
            *leaving.entry(send.from()).or_default() += send.left;
        }
        let needed = |from: ProvinceId| {
            let reserve = match self.supply.rally.binary_search(&from) {
                Ok(_) => Some(map.economy.storage(0)),
                Err(_) => reserves.get(&from).copied(),
            };
            let stock = province(from).own.map_or(0, |own| own.stock);
            let stock = stock + soon(map, province(from).factory);
            reserve.is_some_and(|r| leaving.get(&from).is_some_and(|&l| l > (stock - r).max(0)))
        };
        let stale = |send: &&Send| {
            let (from, to) = (send.from(), send.to());
            let gone = |&p: &ProvinceId| province(p).own.is_none() && !map.is_sea(p);
            // 막은 바다로 가던 것도 거둔다. 아직 싣지 않은 것은 떠나는 칸에 그대로 있어, 돌아가는 길로 다시 보낸다.
            let lost = send.path.iter().any(gone)
                || self.supply.is_hopeless(map, send)
                || self.seaways.is_forbidden(&send.path);
            // 받는 칸에서만 싸우고 있으면 그대로 들어간다.
            let blocked = send.path.iter().any(|&p| p != to && province(p).in_battle);
            let unwanted =
                province(to).hub == 0 && !sites.contains(&to) && !troops.contains_key(&to);
            let stock = province(from).own.map_or(0, |own| own.stock);
            // 항구로 오고 있는 것을 기다리는 배는 마른 것이 아니다.
            let mut others = view.sends.iter();
            let fed = sails(map, &send.path) && others.any(|s| s.left > 0 && s.to() == from);
            let dry = send.moved == 0 && stock == 0 && province(from).factory == 0 && !fed;
            // 받는 칸이 다른 데서 온 것으로 이미 찼다. 기다리게 두면 움직이지 않으면서 걸 수 있는 수를 차지한다.
            let hub = province(to).hub;
            let full = province(to)
                .own
                .is_some_and(|o| o.stock >= map.economy.storage(hub));
            let full = send.moved == 0 && full;
            let needed = gathers(send) && needed(from);
            // 앞의 것이 구간을 다 쓰는 동안 기다리는 것이다. 하루 치까지만 걸므로 보통은 그 안에 움직인다.
            let stuck = self.supply.stuck.binary_search_by_key(&send.id, |s| s.0);
            let stuck = stuck
                .is_ok_and(|at| view.tick >= self.supply.stuck[at].1.saturating_add(STUCK_FOR));
            let stuck = stuck && send.moved == 0;
            send.left > 0 && (lost || blocked || unwanted || dry || full || stuck || needed)
        };
        view.sends.iter().filter(stale).map(|s| s.id).collect()
    }

    /// 허브가 없는 칸이나 사단이 선 칸마다, 그 칸에서 쓸 몫. 다른 곳의 필요보다 먼저 떼어 두고, 공장의 칸이면 이만큼을
    /// 남기고 내보낸다.
    fn reserves(
        &self,
        map: &Map,
        view: &View,
        troops: &BTreeMap<ProvinceId, Troops>,
    ) -> BTreeMap<ProvinceId, i64> {
        let mut reserves: BTreeMap<ProvinceId, i64> = BTreeMap::new();
        for (&at, troops) in troops.iter().filter(|t| t.1.want(map) > 0) {
            reserves.insert(at, troops.want(map));
        }
        for work in view.faction.works.iter().filter(|w| !w.paused()) {
            let want = work_want(map, &work.job, remaining(map, view, &work.job));
            let (a, b) = work.job.sites();
            let ends = || [Some(a), b].into_iter().flatten();
            let stock = |p: ProvinceId| view.provinces[p.index()].own.map_or(0, |o| o.stock);
            // 싸움이 난 동안은 나아가지 못한다. 철도는 재고가 많은 쪽 끝에서 짓는다.
            let halted = ends().any(|p| view.provinces[p.index()].in_battle);
            let Some(at) = ends().max_by_key(|&p| (stock(p), Reverse(p))) else {
                continue;
            };
            if want > 0 && !halted && view.provinces[at.index()].hub == 0 {
                let kept = reserves.entry(at).or_default();
                *kept = kept.saturating_add(want);
            }
        }
        reserves
    }

    /// 필요한 곳을 차례로 보며 보낼 것을 정해 `out`에 더한다.
    pub(super) fn ship<'a>(
        &mut self,
        map: &'a Map,
        faction: FactionId,
        view: &'a View,
        net: &mut Net<'a>,
        stale: BTreeSet<SendId>,
        out: &mut Vec<Order>,
    ) {
        let troops = troops(map, faction, view, &self.supply.favored);
        let homes = net.homes(view);
        // 거두는 명령을 먼저 내므로, 서버도 그 자리에 새것을 받는다.
        let known = view.sends.len() - stale.len() + self.supply.asked.len();
        let reserves = self.reserves(map, view, &troops);
        for (&at, &want) in &reserves {
            net.keep(at, want);
        }
        let turns = MOST_AT_ONCE.min(MOST_UNSEEN.saturating_sub(self.supply.asked.len()));
        let mut s = Shipping {
            map,
            view,
            homes,
            sends: Vec::new(),
            slots: map.economy.max_sends.saturating_sub(known),
            turns,
            for_factories: LEFT_FOR_FACTORIES.min(turns / 2),
            queued: Vec::new(),
            saving: Vec::new(),
            passed: Vec::new(),
            unmet: BTreeMap::new(),
            quays: Vec::new(),
            landings: BTreeMap::new(),
            crossed: BTreeMap::new(),
            shut: BTreeSet::new(),
            severed: BTreeSet::new(),
            gathering: BTreeMap::new(),
            barred: BTreeSet::new(),
            trials: Vec::new(),
            cut_short: Cell::new(false),
            narrow: Vec::new(),
            short: BTreeMap::new(),
            kept: BTreeMap::new(),
            over: BTreeMap::new(),
            net,
        };
        s.landings = s.landings(&self.supply, &mut self.seaways);
        let mut cells: BTreeMap<ProvinceId, Option<Lack>> = BTreeMap::new();
        let mut works: Vec<(WorkId, Lack)> = Vec::new();
        let (mut pause, mut resume) = (Vec::new(), Vec::new());
        for (line, on) in self.list.lines.clone() {
            // 이 줄을 막는 좁은 구간을 푸는 일이 먼저다.
            let ahead = self.own.iter().filter(|o| self.ahead_of(o) == Some(line));
            let ahead: Vec<WorkId> = ahead.map(|o| o.id).collect();
            s.net.set_patient(false);
            for work in view.faction.works.iter().filter(|w| ahead.contains(&w.id)) {
                self.feed(&mut s, work, line, &mut works, &mut pause, &mut resume);
            }
            s.net
                .set_patient(!matches!(line, Line::Fighting | Line::Resting));
            match line {
                Line::Fighting | Line::Resting => {
                    let front = line == Line::Fighting;
                    let mut here: Vec<_> = troops.iter().filter(|t| t.1.front == front).collect();
                    here.sort_by_key(|(_, t)| (!t.favored, -t.missing)); // 같으면 번호 순으로 남는다
                    for (&at, troops) in here {
                        cells.insert(at, s.serve(&s.troops(at, troops, line)).lack);
                    }
                    if front {
                        for &at in &self.supply.rally {
                            s.fill(at, Line::Stock);
                        }
                    }
                }
                Line::Stock => {
                    if on {
                        s.fill_front(&troops, self.list.stock);
                    }
                }
                Line::Manual
                | Line::Front
                | Line::Connect
                | Line::Rails
                | Line::Factories
                | Line::Raise => {
                    for work in &view.faction.works {
                        let mine = self.line_of(work.id) == line && !ahead.contains(&work.id);
                        if mine && !self.leads(work.id) {
                            self.feed(&mut s, work, line, &mut works, &mut pause, &mut resume);
                        }
                    }
                    // 방금 시켜 아직 보이지 않는 일에도 미리 보낸다.
                    for asked in self.asked.iter().filter(|a| a.line == line) {
                        let cost = remaining(map, view, &job(asked.task));
                        if let Some(need) = s.work(&job(asked.task), cost, line) {
                            s.serve(&need);
                        }
                    }
                }
            }
        }
        s.net.set_patient(true);
        // 바다 건너의 필요가, 남는 것으로 전선을 가득 채우는 것보다 먼저다.
        let dropped = |send: &Send| stale.contains(&send.id);
        s.cross(
            &self.supply,
            &mut self.seaways,
            dropped,
            &mut cells,
            &mut works,
        );
        s.fill_front(&troops, BRIM);
        s.cross(
            &self.supply,
            &mut self.seaways,
            dropped,
            &mut cells,
            &mut works,
        );
        s.for_factories = 0;
        let to_hub = |to: ProvinceId| view.provinces[to.index()].hub > 0;
        // 다 옮긴 것은 다음 틱까지 0으로 남는다.
        let going = view
            .sends
            .iter()
            .filter(|s| s.left > 0 && !stale.contains(&s.id));
        let going = going.filter(|s| to_hub(s.to())).map(Send::from);
        let asked = self.supply.asked.iter();
        let asked = asked.filter(|a| a.path.last().is_some_and(|&to| to_hub(to)));
        let going = going.chain(asked.map(|a| a.path[0])).collect();
        let mut used: BTreeSet<ProvinceId> = reserves.into_keys().collect();
        used.extend(&self.supply.rally);
        s.offer_room();
        // 찬 허브부터 비운다. 거두는 것이 먼저면 걸 수 있는 수를 다 써, 허브는 찬 채로 남고 거두는 것도 멀리 돌아간다.
        s.spread();
        s.gather(&going, &used);

        let tick = view.tick;
        if !stale.is_empty() {
            let sends = stale.into_iter().collect();
            out.push(Order::CancelSends { sends });
        }
        let cut_short = s.cut_short.get();
        self.supply.pent = s.pent();
        self.supply.shut = core::mem::take(&mut s.shut).into_iter().collect();
        self.supply.severed = core::mem::take(&mut s.severed).into_iter().collect();
        self.supply.gathering = core::mem::take(&mut s.gathering).into_values().collect();
        self.supply.barred = core::mem::take(&mut s.barred);
        self.supply.queued = core::mem::take(&mut s.queued);
        self.supply.queued.sort_unstable();
        self.supply.saving = core::mem::take(&mut s.saving);
        self.supply.saving.sort_unstable();
        let narrow = core::mem::take(&mut s.narrow);
        let passed = core::mem::take(&mut s.passed);
        for (path, amount) in core::mem::take(&mut s.sends) {
            let order = Order::Send {
                path: path.clone(),
                amount,
            };
            out.push(order);
            self.supply.asked.push(AskedSend { path, amount, tick });
        }
        self.note_narrow(narrow, &passed, tick);
        works.sort_unstable();
        works.dedup_by_key(|w| w.0);
        self.supply.works = works;
        self.supply.divisions = lacking(map, view, net, &cells);
        self.hold_back(pause, resume, tick, out);
        let before = core::mem::take(&mut self.supply.stuck);
        let still = view.sends.iter().filter(|s| s.moved == 0);
        let since = |id: SendId| before.binary_search_by_key(&id, |s| s.0);
        let still = still.map(|s| (s.id, since(s.id).map_or(tick, |at| before[at].1)));
        self.supply.stuck = still.collect();
        let wait = if cut_short { JUDGE_EVERY - SOON } else { 0 };
        self.supply.judged = Some(tick.saturating_sub(wait));
    }

    /// 플레이어가 직접 시킨 일이 먼저 모으는 칸의 재고를 쓰면 그 칸. 철도는 두 끝 가운데 재고가 많은 쪽에서 쓴다.
    ///
    /// 목록이 시킨 일은 아니다: 모아 두라고 한 것을 목록이 헐지 않는다.
    fn draws_on_gathered(&self, view: &View, work: &Work) -> Option<ProvinceId> {
        let (a, b) = work.job.sites();
        let stock = |p: ProvinceId| view.provinces[p.index()].own.map_or(0, |own| own.stock);
        let at = b.filter(|&b| stock(b) > stock(a)).unwrap_or(a);
        let gathered = self.supply.rally.binary_search(&at).is_ok();
        (gathered && self.line_of(work.id) == Line::Manual).then_some(at)
    }

    /// 먼저 모으는 칸에 직접 시킨 일을 멈추거나 잇는다. 그 칸의 재고는 모두 비축으로 잡혀 있어([`Shipping::fill`]) 일의 몫이
    /// 늘 0이므로, 얻은 것 대신 [`GATHERED`]를 넘은 재고를 보고 정한다. 여럿이면 먼저 시킨 것부터, 도는 것이든 기다리는
    /// 것이든, 반나절 치씩 떼고 남은 것을 본다. 아니면 모두 한꺼번에 이어져 비축을 다 쓴다.
    ///
    /// 플레이어가 목록을 한 번도 고치지 않은 판에서도 멈춘다: 모으라는 것이 이미 플레이어의 명령이다.
    fn draw_on_gathered(
        &self,
        s: &mut Shipping<'_, '_>,
        work: &Work,
        at: ProvinceId,
        pause: &mut Vec<WorkId>,
        resume: &mut Vec<WorkId>,
    ) {
        let (stock, storage) = (s.stock(at), s.storage(at));
        let kept = storage * GATHERED / 1000;
        let over = s.over.entry(at).or_insert(stock - kept);
        let share = pace(s.map, &work.job) * DAY / 2;
        // 잇자마자 다시 멈추지 않게, 반나절 쓸 것이 더 쌓이면 잇는다. 작은 칸에는 그만큼 쌓이지 않으므로 넘은 자리의 절반까지다.
        let goes = if work.paused() {
            *over >= share.min((storage - kept) / 2)
        } else {
            *over >= 0
        };
        // 기다리는 일도 제 몫을 떼어 둔다. 아니면 적게 쌓여도 이어지는 뒤의 일이 그것을 써서, 앞의 일은 이어질 만큼 쌓이는 것을 보지
        // 못한다.
        *over -= share;
        if goes && work.paused() {
            resume.push(work.id);
        } else if !goes && !work.paused() && self.held.iter().all(|h| h.id != work.id) {
            pause.push(work.id);
        }
    }

    /// 앞세운 일인가. 제 줄에서 한 번 더 보지 않는다.
    fn leads(&self, id: WorkId) -> bool {
        let own = self.auto(id).map(|at| &self.own[at]);
        own.is_some_and(|own| self.ahead_of(own).is_some())
    }

    /// 일 하나에 보낸다. 위의 줄이 그 칸의 재고를 다 쓸 것이면 일을 멈춰 두고, 차례가 오면 잇는다.
    fn feed(
        &self,
        s: &mut Shipping<'_, '_>,
        work: &Work,
        line: Line,
        works: &mut Vec<(WorkId, Lack)>,
        pause: &mut Vec<WorkId>,
        resume: &mut Vec<WorkId>,
    ) {
        let held = self.held.iter().find(|h| h.id == work.id);
        let turn = held.is_some_and(|h| h.cause == Cause::Turn);
        if self.is_withdrawn(work.id) || (work.paused() && !turn) {
            return; // 플레이어가 멈췄거나, 재고를 채우는 동안 멈춰 뒀다
        }
        if self.is_parked(work.id) {
            // 먼저 모으는 칸의 재고는 목록의 창설과 공장 짓기가 쓰지 않는다. 다른 곳에서 올 것이 있어도 도는 동안은 그 재고를 헌다.
            if held.is_none() && !work.paused() {
                pause.push(work.id);
            }
            return;
        }
        let cost = remaining(s.map, s.view, &work.job);
        if cost == 0 {
            return; // 철거에는 들지 않는다
        }
        let (a, b) = work.job.sites();
        let fighting = |p: ProvinceId| s.view.provinces[p.index()].in_battle;
        if fighting(a) || b.is_some_and(fighting) {
            works.push((work.id, Lack::Fighting));
            return;
        }
        let gathered = self.draws_on_gathered(s.view, work);
        if let Some(at) = gathered {
            self.draw_on_gathered(s, work, at, pause, resume);
        }
        let Some(need) = s.work(&work.job, cost, line) else {
            works.push((work.id, Lack::Cut));
            return;
        };
        // 칸에 재고가 있거나 조금씩 오는데 하나도 얻지 못하면 위의 줄의 몫이다. 서버는 한 칸에서 사단
        // 만들기를 짓기보다, 같은 일이면 먼저 시킨 것을 앞세우므로 멈춰 둬야 위의 줄이 받는다.
        let stock = s.view.provinces[need.at.index()].own.map_or(0, |o| o.stock);
        let above = s.short.get(&need.at).is_some_and(|&l| l != line);
        let served = s.serve(&need);
        let quay = s.quay(work, need.want, served.got);
        s.quays.extend(quay);
        if served.got < need.want {
            s.short.entry(need.at).or_insert(line);
        }
        let day = pace(s.map, &work.job) * DAY;
        if work.received < pace(s.map, &work.job).min(cost) {
            works.extend(served.lack.map(|lack| (work.id, lack)));
        }
        if gathered.is_some() {
            return; // 위에서 정했다
        }
        // 반나절 쓸 것이 있으면 잇는다. 작은 허브는 비축을 빼면 그만큼 쌓이지 않으므로, 그때는 저장량의 4분의 1이고, 비축이
        // 많아 그 위의 자리가 더 좁으면 그 자리가 절반 찼을 때다. 먼저 모으는 칸은 모두가 비축이라 그런 자리가 없다: 문턱을
        // 낮추면 목록의 일이 모아 둔 것을 헌다.
        let storage = s.storage(need.at);
        let room = storage - s.kept.get(&need.at).copied().unwrap_or(0);
        let gathers = self.supply.rally.binary_search(&need.at).is_ok();
        let filled = match gathers {
            true => storage / 4,
            false => half_full(s.map, room, 1).min(storage / 4),
        };
        let enough = need.want.min(day / 2).min(filled);
        // 배로 온 것은 칸의 재고를 거치지 않고 공사에 들어가므로, 위의 줄에 밀려도 짓게 둔다. 멈춰 두면 서버가 내려 주지 않는다.
        let ferried = quay.is_some_and(|quay| quay.open);
        // 모자란 것이 적어 더 보내지 않으면([`Shipping::fetch`]) 기다려도 늘지 않는다. 있는 것으로 잇는다: 그것을 다 쓰고도 남은
        // 값이 있으면, 칸에 쓸 것이 없으므로 그때는 적어도 보낸다.
        let missing = need.want - served.got;
        let last = !gathers && served.got > 0 && missing < s.least_sent();
        if turn && (ferried || served.got >= enough || last) {
            resume.push(work.id);
        } else if held.is_none()
            && !work.paused()
            && self.engaged
            && !ferried
            && served.got == 0
            && (above || stock >= LOT)
        {
            pause.push(work.id);
        }
    }

    /// 좁아서 다 보내지 못하는 곳이 언제부터 그랬는지 적는다. 걸 수 있는 수가 다해 이번에 보지 못한 곳(`passed`)은 전에
    /// 적은 대로 둔다. 아니면 밀리는 나라에서는 하루 내내 좁은 곳이 나오지 않아 아무 길도 넓히지 못한다.
    fn note_narrow(
        &mut self,
        narrow: Vec<(ProvinceId, Option<Line>)>,
        passed: &[ProvinceId],
        tick: u64,
    ) {
        let before = core::mem::take(&mut self.supply.narrow);
        let mut now: Vec<Narrow> = Vec::new();
        for (at, line) in narrow {
            if now.iter().any(|n| n.at == at) {
                continue; // 앞의 줄의 것으로 적혀 있다
            }
            let known = before.iter().find(|n| n.at == at);
            now.push(Narrow {
                at,
                line,
                since: known.map_or(tick, |n| n.since),
            });
        }
        for narrow in before {
            if passed.contains(&narrow.at) && now.iter().all(|n| n.at != narrow.at) {
                now.push(narrow);
            }
        }
        now.sort_unstable_by_key(|n| n.at);
        self.supply.narrow = now;
    }

    /// 차례가 오지 않은 일을 멈추고, 온 일을 잇는다.
    fn hold_back(
        &mut self,
        pause: Vec<WorkId>,
        resume: Vec<WorkId>,
        tick: u64,
        out: &mut Vec<Order>,
    ) {
        for &id in &pause {
            self.held.push(Held {
                id,
                stage: Stage::Pausing(tick),
                cause: Cause::Turn,
            });
        }
        let paused = |h: &&mut Held| resume.contains(&h.id) && h.stage == Stage::Paused;
        let mut going = Vec::new();
        for held in self.held.iter_mut().filter(paused) {
            held.stage = Stage::Resuming(tick);
            going.push(held.id);
        }
        for (mut works, paused) in [(pause, true), (going, false)] {
            if !works.is_empty() {
                works.sort_unstable(); // 서버는 번호를 오름차순으로 받는다
                let by = Some(Cause::Turn.mark());
                out.push(Order::PauseWorks { works, paused, by });
            }
        }
    }
}

/// 다 차지 않았는데 칸에 쓸 것이 모자란 자기 사단과 그 까닭. 끊긴 칸의 사단은 싸우고 있어도, 온전하고 재고가 남아 있어도 든다:
/// 깎이면 되찾지 못하므로 깎이기 전에 알아야 하고, 포위된 채 맞고 있을 때 가장 그렇다.
///
/// 조직력에는 재고가 들지 않으므로 까닭도 하나뿐이다: 보급이 닿지 않는 칸에 있다.
fn lacking(
    map: &Map,
    view: &View,
    net: &Net<'_>,
    cells: &BTreeMap<ProvinceId, Option<Lack>>,
) -> Vec<(DivisionId, Lack)> {
    let own = || view.divisions.iter().filter(|d| d.own.is_some());
    let ours = |p: ProvinceId| view.provinces[p.index()].own.is_some();
    let place = |d| {
        station(map, view, d)
            .filter(|&at| ours(at))
            .or(base(view, d))
    };
    // 조금씩 오는 것을 오는 대로 다 쓰는 칸에도 재고는 늘 조금 있다. 잃은 병력을 다 채울 만큼인지 본다.
    let mut needed: BTreeMap<ProvinceId, i64> = BTreeMap::new();
    for d in own() {
        if let Some(at) = place(d) {
            *needed.entry(at).or_default() += missing(map, d);
        }
    }
    let mut out = Vec::new();
    for d in own() {
        // 바다에서는 누구도 채우지 못한다. 모자란 것이 아니라 항구로 가야 하는 것이다.
        let Some(stands) = station(map, view, d) else {
            continue;
        };
        let hurt = missing(map, d) > 0;
        let short = |at: ProvinceId| {
            let stock = view.provinces[at.index()].own.map_or(0, |own| own.stock);
            let enough = stock > 0 && stock >= needed[&at];
            cells.get(&at).copied().flatten().filter(|_| !enough)
        };
        let lack = match place(d) {
            // 재고가 있어도 끊긴 것은 끊긴 것이다: 조직력이 돌아오지 않는다. 적의 칸에서 물러나는 사단은 곧 다른 칸에 선다.
            Some(at) if (at == stands || !d.retreating) && !net.is_reached(view, at) => {
                Some(Lack::Cut)
            }
            // 포위된 채 싸우는 제 허브나 공장에는 보낼 길이 없지만, 거기가 근원이라 끊긴 것은 아니다. 재고가 없는 것이다.
            Some(at) if hurt => match short(at) {
                Some(Lack::Cut) if net.is_reached(view, at) => Some(Lack::Empty),
                lack => lack,
            },
            Some(_) => None,
            // 적의 칸에 있고, 떠나온 칸에서도 받지 못한다. 배로 왔거나, 잃었거나, 거기서도 싸우고 있다. 물러나는
            // 사단은 곧 떠나므로 끊긴 것이 아니다: 그렇게 말하면 이어진 칸에 닿은 뒤에도 한동안 남는다.
            None => {
                let from = d.own.as_ref().and_then(|own| own.entered_from);
                let back = d.retreating || from.is_some_and(ours);
                // 떠나온 땅을 잃었으면 온전해도 끊긴 것이다. 배에서 막 내린 사단은 깎이면 말한다.
                let lost = !back && from.is_some_and(|from| !map.is_sea(from));
                let lack = if back { Lack::Fighting } else { Lack::Cut };
                (hurt || lost).then_some(lack)
            }
        };
        out.extend(lack.map(|lack| (d.id, lack)));
    }
    out
}

impl Shipping<'_, '_> {
    fn storage(&self, at: ProvinceId) -> i64 {
        let hub = self.view.provinces[at.index()].hub;
        self.map.economy.storage(hub)
    }

    /// 사단이 선 칸에 있어야 할 것: 채울 만큼과, 전선이면 비축.
    fn troops(&self, at: ProvinceId, troops: &Troops, line: Line) -> Need {
        let want = troops.want(self.map);
        Need {
            at,
            line,
            want,
            enough: (want / 2).max(want - 2 * LOT),
        }
    }

    /// 일하는 칸에 있어야 할 것. 철도는 재고가 있거나 오고 있는 쪽, 없으면 허브에서 가까운 쪽 끝이다.
    /// 열린 칸이 아니면 없다.
    fn work(&self, work: &Job, cost: i64, line: Line) -> Option<Need> {
        let (a, b) = work.sites();
        let ends = [Some(a), b].into_iter().flatten();
        let ends = ends.filter(|p| self.net.open[p.index()]);
        let at = ends.min_by_key(|p| {
            (
                -self.net.near(*p).min(cost),
                self.homes.distance[p.index()],
                *p,
            )
        })?;
        let day = pace(self.map, work) * DAY;
        Some(Need {
            at,
            line,
            want: work_want(self.map, work, cost),
            enough: cost.min(day / 2),
        })
    }

    /// 필요 하나: 그 칸에 있는 것과 오는 것을 먼저 쓰고, 모자라면 남는 칸에서 보낸다.
    fn serve(&mut self, need: &Need) -> Served {
        let Need {
            at,
            line,
            want,
            enough,
        } = *need;
        if !self.net.enterable[at.index()] {
            let lack = Some(Lack::Fighting);
            return Served { got: 0, lack };
        }
        let here = self.net.use_here(at, want);
        let coming = self.net.claim(at, want - here);
        let mut got = here + coming;
        let mut lack = (coming > 0).then_some(Lack::Coming);
        if got >= enough {
            return Served { got, lack };
        }
        let (sent, why) = self.fetch(at, line, want - got, got == 0);
        got += sent;
        lack = match why {
            // 더 보낼 것이 없어도 오고 있는 것은 있다.
            Some(Lack::Empty | Lack::Cut) => lack.or(why),
            // 길이 나르는 만큼은 오고 있다. 급하지 않은 것은 구간마다 열 틱 치만 쓰므로, 더 걸 자리가 없는 것은 늘 있는 일이다.
            Some(Lack::Narrow) if got > 0 && self.net.is_patient() => Some(Lack::Coming),
            _ => why.or(lack),
        };
        Served { got, lack }
    }

    /// 남는 칸에서 `missing`만큼을 이 칸으로 보낸다. 보낸 양과, 다 보내지 못했거나 오는 중인 까닭을 돌려준다.
    /// `bare`면 그 칸에 쓸 것이 하나도 없으므로 조금이라도 보낸다.
    fn fetch(
        &mut self,
        at: ProvinceId,
        line: Line,
        missing: i64,
        bare: bool,
    ) -> (i64, Option<Lack>) {
        let (mut sent, mut lack) = (0, None);
        for _ in 0..MOST_WAYS {
            let missing = missing - sent;
            if missing <= 0 || (missing < self.least_sent() && !(bare && sent == 0)) {
                break;
            }
            if !self.may_send() {
                lack = lack.or(Some(Lack::Waiting));
                self.passed.push(at);
                break;
            }
            match self.net.nearest_spare(at, bare && sent == 0) {
                Way::Found(path) => {
                    let amount = self.send(path, missing);
                    sent += amount;
                    lack = Some(Lack::Coming);
                    if amount == 0 {
                        break;
                    }
                }
                Way::Narrow => {
                    if missing >= 4 * LOT && self.net.plenty(at) {
                        self.narrow.push((at, Some(line)));
                    }
                    lack = Some(Lack::Narrow);
                    break;
                }
                Way::Empty => {
                    let joined = self.net.is_joined(at);
                    let empty = if joined { Lack::Empty } else { Lack::Cut };
                    let spare = self.net.source(at).is_some_and(|p| self.net.has_spare(p));
                    if let Some(pool) = self.net.shore(at).filter(|_| !spare) {
                        *self.unmet.entry(pool).or_default() += missing;
                    }
                    lack = lack.or(Some(empty));
                    break;
                }
            }
        }
        (sent, lack)
    }

    /// 이보다 적게 모자란 칸에는, 쓸 것이 조금이라도 있으면 보내지 않는다.
    fn least_sent(&self) -> i64 {
        match self.net.is_patient() {
            true => least(self.map),
            false => LOT,
        }
    }

    /// 하나 더 걸어도 되는가.
    pub(super) fn may_send(&self) -> bool {
        let most = self.map.economy.max_sends;
        let kept = match self.net.is_patient() {
            true => most / URGENT_ONLY + self.for_factories.min(most / 10),
            false => 0,
        };
        if self.turns <= self.for_factories {
            self.cut_short.set(true);
        }
        self.turns > self.for_factories && self.slots > kept
    }

    fn book(&mut self, path: Vec<ProvinceId>, amount: i64) {
        self.sends.push((path, amount));
        self.slots -= 1;
        self.turns -= 1;
    }

    /// 안쪽의 것을 항구로 보내면서, 거기서 떠날 배도 같은 양으로 함께 건다. 배는 항구에 닿는 대로 싣는다.
    ///
    /// 배의 몫이 걸린 명령으로 보이므로, 항구에 닿은 것을 그 땅의 다른 곳이 도로 가져가지 않는다. 항구에 다른 곳의 몫이 쌓여
    /// 있으면 배가 그것부터 싣고 뒤따라 들어오는 것이 메운다. 길마다 열 틱 치까지만 걸므로 그 사이에 비는 것도 거기까지다.
    pub(super) fn relay(&mut self, land: Vec<ProvinceId>, sea: Vec<ProvinceId>, most: i64) -> i64 {
        // 명령이 둘이다.
        if self.slots < 2 || self.turns < 2 {
            self.cut_short.set(true);
            return 0;
        }
        let amount = self.net.relay(&land, &sea, most);
        if amount > 0 {
            self.book(land, amount);
            self.book(sea, amount);
        }
        amount
    }

    pub(super) fn send(&mut self, path: Vec<ProvinceId>, most: i64) -> i64 {
        let amount = self.net.dispatch(&path, most);
        if amount > 0 {
            self.book(path, amount);
        }
        amount
    }

    pub(super) fn stock(&self, at: ProvinceId) -> i64 {
        self.view.provinces[at.index()].own.map_or(0, |o| o.stock)
    }

    /// 이 칸의 재고를 `goal`까지 비축으로 잡는다: 다른 곳에서 남는 것으로 보지 않는다. 오고 있는 것까지 더해도
    /// 모자라는 양을 돌려준다.
    ///
    /// 앞의 줄이 이 칸에서 쓰기로 한 것도 지금은 칸에 있거나 오고 있으므로 자리를 차지한다. 그것을 빼고 세면 이미 찬
    /// 칸으로 거듭 보내게 된다.
    fn set_aside(&mut self, at: ProvinceId, goal: i64) -> i64 {
        let kept = self.kept.get(&at).copied().unwrap_or(0);
        let here = self.net.use_here(at, goal - kept);
        let coming = self.net.claim(at, goal - kept - here);
        self.kept.insert(at, kept + here + coming);
        goal - self.stock(at) - self.net.bound[at.index()]
    }

    /// 칸 하나를 저장량까지 채운다.
    fn fill(&mut self, at: ProvinceId, line: Line) {
        let goal = self.storage(at);
        let missing = self.set_aside(at, goal);
        if self.net.enterable[at.index()] && missing > (goal / 10).max(2 * LOT) {
            self.fetch(at, line, missing, false);
        }
    }

    /// 전선 뒤의 허브를 가장 빈 것부터 채운다. 저마다 제 재고부터 잡아 두어, 서로의 것을 가져가지 않는다.
    fn fill_front(&mut self, troops: &BTreeMap<ProvinceId, Troops>, permille: i64) {
        let front = troops.iter().filter(|t| t.1.front);
        // 싸우는 칸은 지나가지 못하므로 그 이웃에서 본다.
        let near = front.flat_map(|(&p, _)| {
            let roads = self.map.roads(p).iter().map(|road| road.to);
            let homes = [p].into_iter().chain(roads.filter(move |_| true));
            let open = self.net.open[p.index()];
            homes
                .take(if open { 1 } else { usize::MAX })
                .filter_map(|p| self.homes.hub[p.index()])
        });
        let hubs: BTreeSet<ProvinceId> = near.collect();
        let mut wants = Vec::new();
        for at in hubs {
            let goal = self.storage(at) * permille / 1000;
            let missing = self.set_aside(at, goal);
            wants.push((-missing * 1000 / goal.max(1), at, missing));
        }
        wants.sort_unstable();
        for (_, at, missing) in wants {
            if missing > (self.storage(at) * permille / 10_000).max(2 * LOT) {
                self.fetch(at, Line::Stock, missing, false);
            }
        }
    }

    /// 허브마다 [`ROOMY`]까지 자리가 있는지 보고, 그리로 가는 길을 만든다.
    fn offer_room(&mut self) {
        let roomy = (0..self.view.provinces.len())
            .map(|index| has_room(self.map, self.view, self.net, ProvinceId::from_index(index)));
        let roomy = roomy.collect();
        self.net.offer_room(roomy, LEFT_FOR_URGENT);
    }

    /// 이 허브에 자리가 얼마 남지 않았으면, 자리가 있는 허브에서 뺀다.
    fn close_room(&mut self, at: ProvinceId) {
        if !has_room(self.map, self.view, self.net, at) {
            self.net.fill_up(at);
        }
    }

    /// 허브가 없는 칸에 쌓인 것을 허브로 거둔다. 거두기로 한 것이 이미 있는 칸(`going`)은 그것이 끝난 다음에 본다.
    ///
    /// **공장의 칸이 보내기를 늘 쥐고 있지 않게 한다.** 공장마다 하나를 걸어 두면 걸 수 있는 수를 공장이 다 차지하고,
    /// 그러면 일에 보낼 것을 걸지 못해 허브도 비지 않는다. 그래서 칸이 반쯤 찼을 때 쌓인 것을 한 번에 보내고 놓는다.
    /// 길에 [`least`]만큼의 자리가 없으면 걸지 않고, 그 칸은 이번에 건너뛴다: 막힌 칸은 비지 않아 늘 가장 차 있으므로,
    /// 그것이 차례를 쥐면 뒤의 것이 나가지 못한다. 그래도 한꺼번에 쥐는 것은 [`GATHERS`]까지이고, 그 위로는 아무도 쓰지
    /// 않는 자리만 쓴다([`LEFT_FOR_WORKS`]).
    ///
    /// 그 칸에 쓸 곳이 있거나(`used`) 공장이 없으면 남는 것을 모이는 대로 거둔다.
    fn gather(&mut self, going: &BTreeSet<ProvinceId>, used: &BTreeSet<ProvinceId>) {
        let economy = &self.map.economy;
        let cells = self.view.provinces.iter().enumerate();
        let cells = cells.map(|(index, p)| (ProvinceId::from_index(index), p));
        let cells = cells.filter(|(_, p)| p.hub == 0);
        let held = cells.clone().filter(|(at, _)| going.contains(at)).count();
        let share = (economy.max_sends / GATHERS).saturating_sub(held);
        let left = economy.max_sends / URGENT_ONLY + economy.max_sends / LEFT_FOR_WORKS;
        let pile = economy.storage(0) * PILE / 1000;
        let mut waiting: Vec<(i64, ProvinceId, bool)> = Vec::new();
        for (at, province) in cells.filter(|(at, _)| !going.contains(at)) {
            let free = self.net.free[at.index()];
            let makes = province.factory > 0 && !used.contains(&at);
            let least = if makes { pile } else { 2 * LOT };
            if self.homes.hub[at.index()].is_some() && free >= least {
                waiting.push((free, at, makes));
            } else if free < least && used.contains(&at) && self.stands_still(at) {
                self.saving.push(at);
            }
        }
        waiting.sort_by_key(|&(free, _, _)| Reverse(free)); // 같으면 번호 순으로 남는다
        let mut booked = 0;
        for (free, at, makes) in waiting {
            let spare = booked < share || self.slots > left;
            if !spare || !self.may_send() {
                self.passed.push(at);
                if makes {
                    self.queued.push(at);
                }
                continue;
            }
            let least = if makes { least(self.map) } else { LOT };
            let Some((path, leaves)) = self.way_out(at, least) else {
                continue;
            };
            // 나르는 동안 만들 것까지 거둔다. 아니면 다음에 따질 때까지 칸이 차 생산이 멈춘다.
            let soon = soon(self.map, self.view.provinces[at.index()].factory);
            let to = path[path.len() - 1];
            let space = self.space(to);
            let now = free.min(space);
            let soon = soon.min(space - now);
            let amount = self.net.dispatch_with(&path, now, soon, leaves);
            self.book(path, amount);
            if amount < now {
                self.narrow.push((at, None)); // 길이 좁아 쌓인 것도 다 보내지 못한다
            }
            booked += 1;
            self.close_room(to);
        }
    }

    /// 이 칸에서 허브로 `least`는 내보낼 수 있는 길: 가장 가까운 허브까지, 거기가 찼으면 자리가 있는 가장 가까운
    /// 허브까지. 받을 곳은 있는데 길이 좁으면 그렇다고 적어 둔다. 막힌 철도를 푸는 줄이 본다.
    ///
    /// 길과, 구간마다 남겨 둘 자리를 돌려준다.
    fn way_out(&mut self, at: ProvinceId, least: i64) -> Option<(Vec<ProvinceId>, i64)> {
        let home = self.homes.hub[at.index()].filter(|&home| home != at);
        let home = home.filter(|&home| self.space(home) >= least);
        let (way, leaves) = match home {
            Some(_) => (Way::Found(self.homes.way(at)), HOME_LEAVES),
            None => (self.net.way_to_room(at), LEFT_FOR_URGENT),
        };
        match way {
            Way::Found(path) if path.len() > self.map.economy.max_route => None,
            Way::Found(path) if self.net.room_along(&path, leaves) >= least => Some((path, leaves)),
            Way::Found(_) | Way::Narrow => {
                self.narrow.push((at, None));
                None
            }
            Way::Empty => None,
        }
    }

    /// 칸이 가득 차 공장이 멈췄는가.
    fn stands_still(&self, at: ProvinceId) -> bool {
        let province = &self.view.provinces[at.index()];
        let works = province.factory > 0 && province.own.is_some() && !province.in_battle;
        works && self.stock(at) >= self.storage(at)
    }

    /// 가득 차 멈춘 공장의 칸 가운데 길이 막고 있는 곳. 이번에 내보내려다 길이 좁아 못 한 곳과, 걸어 둔 것이 있는데도
    /// 가득 차 있고 그것을 받을 칸에는 자리가 있는 곳이다. 허브에서는 일과 사단에게 가는 것이 늘 있으므로, 다른 허브로
    /// 넘기던 것이 서 있을 때만이다.
    fn pent(&self) -> Vec<ProvinceId> {
        let full = |at: ProvinceId| self.stock(at) >= self.storage(at);
        let cells = self.view.provinces.iter().enumerate();
        let cells = cells.map(|(index, p)| (ProvinceId::from_index(index), p.hub > 0));
        let cells = cells.filter(|&(at, _)| self.stands_still(at));
        let held_up = |&(at, is_hub): &(ProvinceId, bool)| {
            let mut sends = self.view.sends.iter();
            self.narrow.contains(&(at, None))
                || sends.any(|s| {
                    let passes_on = s.moved == 0 && self.view.provinces[s.to().index()].hub > 0;
                    s.from() == at && s.left > 0 && !full(s.to()) && (!is_hub || passes_on)
                })
        };
        cells.filter(held_up).map(|(at, _)| at).collect()
    }

    /// 이 허브에 더 들어갈 수 있는 양. 오고 있는 것은 온 것으로, 떠나기로 한 것은 떠난 것으로 친다. 거기에 비축으로 잡아
    /// 둔 것은 떠나지 않으므로 자리를 차지한다. 여러 칸이 남은
    /// 자리 하나를 보고 함께 걸면, 먼저 온 것이 채우고 나머지는 거둬야 한다.
    pub(super) fn space(&self, at: ProvinceId) -> i64 {
        let stays = self.stock(at) - self.net.leaving[at.index()];
        self.storage(at) - stays - self.net.bound[at.index()]
    }

    /// 이 허브가 넘치는 것을 더 받을 수 있는 양.
    fn room(&self, at: ProvinceId) -> i64 {
        room(self.map, self.view, self.net, at)
    }

    /// 공장의 생산품이 모이는 허브가 넘치려 하면, 자리가 있는 가장 가까운 허브로 넘긴다. 그래야 다음 것이 설 자리가
    /// 있다. 공장과 상관없는 허브는 가득 차 있어도 멈추는 것이 없으므로 둔다. 걸 수 있는 수가 모자랄 때 번호가 큰 허브가
    /// 늘 밀리지 않도록 가장 찬 곳부터 본다.
    fn spread(&mut self) {
        let hubs = self.view.provinces.iter().enumerate();
        let hubs = hubs.filter(|(index, p)| p.hub > 0 && self.net.open[*index]);
        let hubs: Vec<_> = hubs
            .map(|(index, _)| ProvinceId::from_index(index))
            .collect();
        let factories = self.view.provinces.iter().enumerate();
        let factories = factories.filter(|(_, p)| p.factory > 0 && p.own.is_some());
        let fed: BTreeSet<_> = factories
            .filter_map(|(index, _)| self.homes.hub[index])
            .collect();
        let filled = |at: ProvinceId| self.stock(at) * 1000 / self.storage(at).max(1);
        let mut brimming = hubs.clone();
        brimming.retain(|&at| fed.contains(&at) && filled(at) >= BRIM);
        brimming.sort_by_key(|&at| Reverse(filled(at))); // 같으면 번호 순으로 남는다
        if brimming.is_empty() {
            return;
        }
        for at in brimming {
            if !self.may_send() {
                if self.view.provinces[at.index()].factory > 0 {
                    self.queued.push(at);
                }
                continue;
            }
            let Some((path, leaves)) = self.way_out(at, least(self.map)) else {
                continue;
            };
            let to = path[path.len() - 1];
            let most = self.room(to).min(self.storage(at) * (1000 - ROOMY) / 1000);
            let most = most.min(self.net.free[at.index()]);
            if most < least(self.map) {
                if self.stands_still(at) {
                    self.saving.push(at); // 받을 곳에는 이만큼의 자리가 있다
                }
                continue;
            }
            let amount = self.net.dispatch_with(&path, most, 0, leaves);
            self.book(path, amount);
            if amount < most {
                self.narrow.push((at, None));
            }
            self.close_room(to);
        }
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use super::*;

    /// 걸 수 있는 수가 다해 이번에 보지 못한 곳은 언제부터 좁았는지를 잊지 않는다. 보고도 좁지 않았던 곳은 잊는다.
    #[test]
    fn a_place_that_was_passed_over_is_still_narrow() {
        let world = sim::testkit::grid(3, 1, 1, 0);
        let mut production = Production::new(&Map::of(&world));
        let [a, b] = [ProvinceId(0), ProvinceId(1)];
        production.note_narrow(vec![(a, None), (b, None)], &[], 10);
        production.note_narrow(vec![], &[a], 12);
        let left = |p: &Production| -> Vec<_> {
            let narrow = p.supply.narrow.iter();
            narrow.map(|n| (n.at, n.since)).collect()
        };
        assert_eq!(left(&production), [(a, 10)]);
        production.note_narrow(vec![(a, None)], &[a], 14);
        assert_eq!(left(&production), [(a, 10)]);
    }

    /// 자리가 좁으면 허브마다 끝내 차지 않을 만큼을 뺀다. 그래도 하나도 없는데 찼다고 하지는 않는다.
    #[test]
    fn what_no_hub_fills_does_not_count_as_room() {
        let map = Map::of(&sim::testkit::grid(3, 1, 1, 0));
        let least = least(&map);
        assert_eq!(half_full(&map, 10 * least, 1), 5 * least);
        assert_eq!(half_full(&map, 3 * least / 2, 1), least / 2);
        // 허브가 둘이면 둘 다 덜 찬 채 멎을 수 있다.
        assert_eq!(half_full(&map, 3 * least, 1), 3 * least / 2);
        assert_eq!(half_full(&map, 3 * least, 2), least);
        for above in [least, least / 2, 0] {
            assert_eq!(half_full(&map, above, 1), 1);
        }
    }
}
