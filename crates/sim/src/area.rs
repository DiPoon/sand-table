//! 차지할 땅(구역)을 정하는 규칙(attack-lines-plan.md §5.3, §5.4, §5.12).
//!
//! 공세선과 지역 점령은 "차지할 칸의 집합"을 정하는 법만 다르고, 실행은 같다. 이 모듈은 그
//! 집합을 정한다. 쓰는 것은 모두 공개 정보다: 통제자, 지도(이웃, 해안 표시, 칸의 좌표),
//! 진영의 수도. 적 사단이 어디 있는지는 보지 않는다.
//!
//! 함수들은 통제자를 `&[Option<FactionId>]`(프로빈스 번호 순)로 받는다. 지금의 상태뿐 아니라
//! "걸어 둔 공세선이 끝난 모습"(예상 모습, [`projection`])에서도 같은 함수로 계산하기 때문이다.
//!
//! 말:
//! - **우리 땅**: `faction`이 통제하는 칸.
//! - **남의 칸**: 들어갈 수 있고 우리 땅이 아닌 칸(적의 칸과 아무도 통제하지 않는 칸).
//! - **해안 칸**: 바다나 지도의 끝과 맞닿은 육지([`crate::Province::coast`]).
//! - **다리 칸**: 해안 칸이 아닌 육지 가운데 해안 칸과 맞닿은 것. 생성 맵의 해안은 끊기는
//!   곳이 있어, 닫는 길이 그 틈을 건너는 데 쓴다.
//!
//! 결과가 하나로 정해지도록 해시 집합을 쓰지 않고, 프로빈스 번호로 찾는 `Vec`과 번호 순의
//! 탐색만 쓴다(tick.md §5).

use alloc::collections::{BinaryHeap, VecDeque};
use alloc::vec;
use alloc::vec::Vec;
use core::cmp::Reverse;

use crate::id::{FactionId, ProvinceId};
use crate::state::{Execution, Stage, StageKind, State};
use crate::world::World;

/// 칸 하나의 통제자. 프로빈스 번호 순의 목록이다.
pub type Control = [Option<FactionId>];

/// 지금 상태의 통제자를 목록으로 뽑는다.
pub fn control_of(state: &State) -> Vec<Option<FactionId>> {
    state.provinces.iter().map(|p| p.controller).collect()
}

/// 칸 하나를 보는 데 필요한 것을 묶었다: 지도, 통제자, 우리 진영.
#[derive(Clone, Copy)]
struct Ground<'a> {
    world: &'a World,
    control: &'a Control,
    faction: FactionId,
}

impl Ground<'_> {
    fn ours(&self, p: ProvinceId) -> bool {
        self.control[p.index()] == Some(self.faction)
    }

    /// 남의 칸: 들어갈 수 있고 우리 땅이 아니다.
    fn foreign(&self, p: ProvinceId) -> bool {
        self.world.passable(p) && !self.ours(p)
    }

    fn coast(&self, p: ProvinceId) -> bool {
        self.world.province(p).coast
    }

    /// 들어갈 수 있는 이웃들. 번호 순이다(간선이 번호 순으로 정렬되어 있다).
    fn neighbours(&self, p: ProvinceId) -> impl Iterator<Item = ProvinceId> + '_ {
        self.world
            .province(p)
            .edges
            .iter()
            .map(|edge| edge.to)
            .filter(|&q| self.world.passable(q))
    }

    /// 다리 칸: 해안 칸이 아닌 육지 가운데 해안 칸과 맞닿은 것.
    fn bridge(&self, p: ProvinceId) -> bool {
        self.world.passable(p) && !self.coast(p) && self.neighbours(p).any(|q| self.coast(q))
    }

    /// 우리 땅과 맞닿았는가.
    fn touches_ours(&self, p: ProvinceId) -> bool {
        self.neighbours(p).any(|q| self.ours(q))
    }
}

// ---- 공세선 ----

/// 공세선이 받아지지 않는 까닭(§5.3). 서버에서는 둘 다 `OPEN_LINE`이고, 클라이언트는 알림의
/// 문구를 고르는 데 쓴다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenLine {
    /// 두 끝 가운데 하나가 우리 땅도, 우리 땅과 맞닿은 칸도, 해안 칸도 아니다.
    End,
    /// 두 끝이 모두 해안으로만 이어졌는데, 해안을 따라 우리 땅까지 닿는 닫는 길이 없다.
    Closing,
}

/// 공세선의 끝이 이어졌는지 본다(§5.1의 "이어진 끝", §5.3). 줄은 비어 있지 않아야 한다.
///
/// 한 끝이라도 우리 땅이나 우리 땅과 맞닿은 칸이면 닫는 길이 없어도 받는다(구역은 선이
/// 지나는 남의 칸이 된다). 두 끝이 모두 해안으로만 이어졌으면 닫는 길이 있어야 한다.
pub fn check_line(
    world: &World,
    control: &Control,
    faction: FactionId,
    line: &[ProvinceId],
) -> Result<(), OpenLine> {
    let ground = Ground {
        world,
        control,
        faction,
    };
    let ends = [line[0], line[line.len() - 1]];
    // 끝마다 (이어졌는가, 우리 땅 쪽으로 이어졌는가).
    let joined = ends.map(|e| {
        let inland = ground.ours(e) || ground.touches_ours(e);
        (inland || ground.coast(e), inland)
    });
    if joined.iter().any(|&(ok, _)| !ok) {
        return Err(OpenLine::End);
    }
    let coast_only = joined.iter().all(|&(_, inland)| !inland);
    if coast_only && closing(&ground, line).is_none() {
        return Err(OpenLine::Closing);
    }
    Ok(())
}

/// 닫는 길의 값: (남의 칸의 무게, 남의 다리 칸 수, 칸 수). 사전식으로 견준다.
type Cost = (i64, i64, i64);

/// 닫는 길(§5.4): 공세선의 마지막 칸에서 첫 칸으로, 우리 땅과 해안 칸과 다리 칸만 지나고
/// 우리 땅을 한 칸 이상 지나는 가장 싼 길. 두 끝을 넣은 칸의 목록이다(마지막 칸이 맨 앞,
/// 첫 칸이 맨 뒤). 없으면 `None`이다.
///
/// 첫 칸과 마지막 칸이 같으면: 그 칸이 우리 땅이면 그 한 칸이고, 아니면 그 칸에서 가장 가까운
/// 우리 땅까지 갔다가 같은 길로 되돌아오는 꼬리다.
pub fn closing_path(
    world: &World,
    control: &Control,
    faction: FactionId,
    line: &[ProvinceId],
) -> Option<Vec<ProvinceId>> {
    closing(
        &Ground {
            world,
            control,
            faction,
        },
        line,
    )
}

fn closing(ground: &Ground<'_>, line: &[ProvinceId]) -> Option<Vec<ProvinceId>> {
    let first = line[0];
    let last = line[line.len() - 1];
    if first == last {
        if ground.ours(first) {
            return Some(vec![first]);
        }
        // 꼬리: 가장 가까운 우리 땅까지의 길을 되짚어 돌아온다(넓이가 0이다).
        let mut path = search(ground, first, None)?;
        let back: Vec<ProvinceId> = path.iter().rev().skip(1).copied().collect();
        path.extend(back);
        return Some(path);
    }
    // 긋는 방향과 상관없이 같은 길을 고르도록, 번호가 작은 끝에서 출발한다.
    let (start, goal) = if first < last {
        (first, last)
    } else {
        (last, first)
    };
    let mut path = search(ground, start, Some(goal))?;
    // 마지막 칸에서 첫 칸으로 가는 차례로 맞춘다.
    if path[0] != last {
        path.reverse();
    }
    Some(path)
}

/// 닫는 길 찾기의 다익스트라. 상태는 (프로빈스, 우리 땅을 지났는가)의 쌍이다.
///
/// - `goal`이 있으면 (goal, 참)에 닿을 때까지 찾는다.
/// - `goal`이 없으면(꼬리) 처음 꺼낸 "참" 상태까지 찾는다. 그 칸은 우리 땅이다.
///
/// 큐는 (값, 프로빈스 번호, 표시)로 꺼낸다(표시는 거짓이 먼저). 더 싼 경우에만 고치므로 값이
/// 같은 길이 여럿이어도 하나로 정해진다(`path.rs`의 규칙과 같다). 돌려주는 길은 `start`에서
/// 시작한다.
fn search(
    ground: &Ground<'_>,
    start: ProvinceId,
    goal: Option<ProvinceId>,
) -> Option<Vec<ProvinceId>> {
    let n = ground.world.provinces.len();
    let slot = |p: ProvinceId, touched: bool| p.index() * 2 + usize::from(touched);
    let mut best: Vec<Option<Cost>> = vec![None; n * 2];
    // 상태마다 가장 싼 길에서 바로 앞의 상태. 출발 상태와 닿지 않은 상태는 `None`이다.
    let mut previous: Vec<Option<usize>> = vec![None; n * 2];
    let mut queue: BinaryHeap<Reverse<(Cost, ProvinceId, bool)>> = BinaryHeap::new();
    let target = goal.unwrap_or(start);

    let begin = (start, ground.ours(start));
    best[slot(begin.0, begin.1)] = Some((0, 0, 0));
    queue.push(Reverse(((0, 0, 0), begin.0, begin.1)));
    let mut arrived = None;
    while let Some(Reverse((cost, here, touched))) = queue.pop() {
        let at = slot(here, touched);
        if best[at] != Some(cost) {
            continue; // 더 싼 값으로 이미 넓힌 낡은 항목
        }
        let done = match goal {
            Some(goal) => here == goal && touched,
            None => touched,
        };
        if done {
            arrived = Some(at);
            break;
        }
        // 출발 상태는 칸의 종류와 상관없이 넓힌다. 다시 닿은 상태는 우리 땅, 해안 칸, 다리
        // 칸일 때만 넓힌다(도착 칸이 그 밖의 칸이면 거기서 멈춘다).
        let is_start = (here, touched) == begin;
        let walkable = |p: ProvinceId| ground.ours(p) || ground.coast(p) || ground.bridge(p);
        if !is_start && !walkable(here) {
            continue;
        }
        for next in ground.neighbours(here) {
            if !walkable(next) && next != target {
                continue;
            }
            let step: Cost = if ground.ours(next) {
                (0, 0, 1)
            } else if ground.bridge(next) {
                (3, 1, 1)
            } else {
                // 남의 해안 칸, 또는 그 밖의 남의 도착 칸.
                (1, 0, 1)
            };
            let flag = touched || ground.ours(next);
            let value = (cost.0 + step.0, cost.1 + step.1, cost.2 + step.2);
            let to = slot(next, flag);
            if best[to].is_none_or(|known| value < known) {
                best[to] = Some(value);
                previous[to] = Some(at);
                queue.push(Reverse((value, next, flag)));
            }
        }
    }
    // 도착 상태에서 출발 상태까지 거슬러 오른다.
    let mut at = arrived?;
    let mut path = vec![ProvinceId::from_index(at / 2)];
    while let Some(back) = previous[at] {
        at = back;
        path.push(ProvinceId::from_index(at / 2));
    }
    path.reverse();
    Some(path)
}

/// 공세선의 구역(§5.4): 선이 지나는 남의 칸, 선과 닫는 길이 둘러싼 남의 칸, 닫는 길과 바다
/// 사이에 매달린 남의 칸. 번호의 오름차순이다. 줄은 비어 있지 않아야 한다.
///
/// 닫는 길이 없으면 선이 지나는 남의 칸뿐이다. 긋는 동안의 미리보기와 예상 모습이 이것을 쓴다.
pub fn line_area(
    world: &World,
    control: &Control,
    faction: FactionId,
    line: &[ProvinceId],
) -> Vec<ProvinceId> {
    shape(world, control, faction, line, Keep::Foreign)
}

/// 공세선을 실행할 때 서버가 정해 두는 땅: [`line_area`]에 그 안의 우리 칸(선이 지나는 칸,
/// 닫는 길, 다각형 안의 칸)까지 넣은 것. 번호의 오름차순이다.
///
/// 실행하는 중에 그 안의 우리 칸을 적이 차지하면 되찾으며 계속하고, 이 칸이 모두 우리 땅이
/// 되면 끝난다(이슈 #29의 총괄 댓글 "계획이 틀어진 때의 기준": 공세선과 그 안쪽에서 잃은 칸은
/// 임무 안의 일이다).
pub fn line_ground(
    world: &World,
    control: &Control,
    faction: FactionId,
    line: &[ProvinceId],
) -> Vec<ProvinceId> {
    shape(world, control, faction, line, Keep::All)
}

/// [`shape`]가 선, 닫는 길, 다각형 안에서 어떤 칸을 넣는가.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Keep {
    /// 남의 칸만([`line_area`]).
    Foreign,
    /// 통행할 수 있는 칸 모두, 우리 칸도([`line_ground`]).
    All,
}

/// [`line_area`]와 [`line_ground`]의 몸통. 매달린 칸은 어느 쪽이든 남의 칸만이다.
fn shape(
    world: &World,
    control: &Control,
    faction: FactionId,
    line: &[ProvinceId],
    which: Keep,
) -> Vec<ProvinceId> {
    let ground = Ground {
        world,
        control,
        faction,
    };
    let keep = |p: ProvinceId| match which {
        Keep::All => world.passable(p),
        Keep::Foreign => ground.foreign(p),
    };
    let n = world.provinces.len();
    let mut taken = vec![false; n];
    for &p in line {
        if keep(p) {
            taken[p.index()] = true;
        }
    }
    if let Some(close) = closing(&ground, line) {
        // W: 선의 칸들, 이어서 닫는 길의 칸들(두 끝은 선의 끝과 같으므로 뺀다).
        let inner = if close.len() >= 2 {
            &close[1..close.len() - 1]
        } else {
            &close[..0]
        };
        let mut on_walk = vec![false; n];
        let walk: Vec<ProvinceId> = line.iter().chain(inner).copied().collect();
        for &p in &walk {
            on_walk[p.index()] = true;
            if keep(p) {
                taken[p.index()] = true;
            }
        }
        let polygon: Vec<(i64, i64)> = walk
            .iter()
            .map(|&p| {
                let province = world.province(p);
                (i64::from(province.x), i64::from(province.y))
            })
            .collect();
        for index in 0..n {
            let p = ProvinceId::from_index(index);
            if !on_walk[index] && keep(p) {
                let province = world.province(p);
                if inside(&polygon, (i64::from(province.x), i64::from(province.y))) {
                    taken[index] = true;
                }
            }
        }
        // 바다 쪽에 매달린 칸: 닫는 길의 안쪽 칸 가운데 남의 칸과 맞닿았고, 들어갈 수 있는
        // 이웃이 모두 앞의 구역이거나 우리 땅인 남의 칸. 앞의 구역만 보고 한 번만 센다.
        let mut hanging = Vec::new();
        for &c in inner.iter().filter(|&&c| ground.foreign(c)) {
            for q in ground.neighbours(c) {
                let free = ground.foreign(q) && !on_walk[q.index()] && !taken[q.index()];
                if free
                    && ground
                        .neighbours(q)
                        .all(|r| taken[r.index()] || ground.ours(r))
                {
                    hanging.push(q);
                }
            }
        }
        for q in hanging {
            taken[q.index()] = true;
        }
    }
    (0..n)
        .filter(|&index| taken[index])
        .map(ProvinceId::from_index)
        .collect()
}

/// 점 `p`가 닫힌 꺾은선 `polygon` 안에 있는가(§5.4): 짝홀 규칙의 광선 판정을 정수로 한다.
/// 변 위에 정확히 놓인 점은 세지 않는다. 꼭짓점이 셋보다 적으면 안쪽이 없다.
///
/// 클라이언트(`client/src/area.ts`)가 같은 식을 글자 그대로 쓴다.
pub fn inside(polygon: &[(i64, i64)], p: (i64, i64)) -> bool {
    if polygon.len() < 3 {
        return false;
    }
    let mut crossings = 0;
    for (k, &a) in polygon.iter().enumerate() {
        let b = polygon[(k + 1) % polygon.len()];
        if (a.1 > p.1) != (b.1 > p.1) {
            let dy = b.1 - a.1;
            let dx = b.0 - a.0;
            let l = (p.0 - a.0) * dy;
            let r = (p.1 - a.1) * dx;
            if (dy > 0 && l < r) || (dy < 0 && l > r) {
                crossings += 1;
            }
        }
    }
    crossings % 2 == 1
}

// ---- 지역 점령 ----

/// 지목한 칸이 그 모습에서 어떤 땅인가(§5.12).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pocket {
    /// 우리 땅이다(지목할 땅이 없다).
    Ours,
    /// 갇힌 땅이다. 그 땅의 칸들, 번호의 오름차순.
    Trapped(Vec<ProvinceId>),
    /// 적의 본토다. 그 땅의 칸들, 번호의 오름차순.
    Mainland(Vec<ProvinceId>),
    /// 갇힌 땅이든 본토든, 그 어느 칸도 우리 땅과 맞닿지 않아(호수나 다른 땅에 막혔다) 칠 수 없다.
    /// 우리 땅은 맞닿은 칸으로만 늘어나므로, 우리 공세가 더 나아가도 닿게 되지 않는다.
    OutOfReach,
}

/// 남의 칸을 이웃끼리 묶은 덩어리와, 덩어리마다 본토인가(§5.12).
pub struct Lumps {
    /// 프로빈스마다 든 덩어리의 번호. 남의 칸이 아니면 `None`이다.
    lump: Vec<Option<usize>>,
    /// 덩어리마다 본토인가.
    mainland: Vec<bool>,
}

impl Lumps {
    /// 남의 칸을 덩어리로 묶고 본토를 고른다.
    ///
    /// 본토는 다른 진영의 수도가 든 덩어리다(여럿일 수 있다). 그런 덩어리가 없으면 가장 큰
    /// 덩어리이고, 크기가 같으면 번호가 가장 작은 칸이 든 것이다.
    pub fn new(world: &World, control: &Control, faction: FactionId) -> Lumps {
        let ground = Ground {
            world,
            control,
            faction,
        };
        let n = world.provinces.len();
        let mut lump = vec![None; n];
        let mut sizes: Vec<usize> = Vec::new();
        let mut queue = VecDeque::new();
        for index in 0..n {
            let p = ProvinceId::from_index(index);
            if lump[index].is_some() || !ground.foreign(p) {
                continue;
            }
            let id = sizes.len();
            sizes.push(0);
            lump[index] = Some(id);
            queue.push_back(p);
            while let Some(here) = queue.pop_front() {
                sizes[id] += 1;
                for next in ground.neighbours(here) {
                    if lump[next.index()].is_none() && ground.foreign(next) {
                        lump[next.index()] = Some(id);
                        queue.push_back(next);
                    }
                }
            }
        }
        let mut mainland = vec![false; sizes.len()];
        for (index, other) in world.factions.iter().enumerate() {
            if FactionId::from_index(index) == faction {
                continue;
            }
            if let Some(id) = other.capital.and_then(|c| lump[c.index()]) {
                mainland[id] = true;
            }
        }
        if !mainland.contains(&true) {
            // 덩어리는 가장 작은 칸의 번호 순으로 생겼다. 크기가 같으면 앞의 것.
            let biggest = sizes
                .iter()
                .enumerate()
                .max_by_key(|&(id, &size)| (size, Reverse(id)))
                .map(|(id, _)| id);
            if let Some(id) = biggest {
                mainland[id] = true;
            }
        }
        Lumps { lump, mainland }
    }

    /// 칸이 갇힌 땅에 들었는가. 남의 칸이 아니면 거짓이다.
    pub fn trapped(&self, p: ProvinceId) -> bool {
        self.lump[p.index()].is_some_and(|id| !self.mainland[id])
    }

    /// 칸이 든 덩어리의 칸들(번호 순). 남의 칸이 아니면 빈 목록이다.
    pub fn members(&self, p: ProvinceId) -> Vec<ProvinceId> {
        let Some(id) = self.lump[p.index()] else {
            return Vec::new();
        };
        self.lump
            .iter()
            .enumerate()
            .filter(|&(_, l)| *l == Some(id))
            .map(|(index, _)| ProvinceId::from_index(index))
            .collect()
    }
}

/// 지목한 칸 `p`가 그 모습에서 어떤 땅인가.
pub fn pocket(world: &World, control: &Control, faction: FactionId, p: ProvinceId) -> Pocket {
    if control[p.index()] == Some(faction) || !world.passable(p) {
        return Pocket::Ours;
    }
    let lumps = Lumps::new(world, control, faction);
    let members = lumps.members(p);
    let ground = Ground {
        world,
        control,
        faction,
    };
    if !members.iter().any(|&q| ground.touches_ours(q)) {
        Pocket::OutOfReach
    } else if lumps.trapped(p) {
        Pocket::Trapped(members)
    } else {
        Pocket::Mainland(members)
    }
}

/// 다른 진영의 수도가 모두 `faction`의 땅이 되었는가. 수도가 있는 다른 진영이 없으면 거짓이다.
///
/// 그때는 본토라고 부를 땅이 남지 않았는데 [`Lumps`]는 남은 덩어리 가운데 가장 큰 것을 본토로
/// 고른다. 그래서 갇혀 있던 땅이 그대로인 채 본토로 바뀔 수 있다. 이미 걸어 둔 지역 점령을 볼 때는
/// 그것을 "갇힌 땅이 다시 열렸다"로 읽지 않는다.
pub fn capitals_taken(world: &World, control: &Control, faction: FactionId) -> bool {
    let mut capitals = world
        .factions
        .iter()
        .enumerate()
        .filter(|&(index, _)| FactionId::from_index(index) != faction)
        .filter_map(|(_, other)| other.capital)
        .peekable();
    capitals.peek().is_some() && capitals.all(|c| control[c.index()] == Some(faction))
}

// ---- 예상 모습 ----

/// 단계 하나의 구역이 예상 모습에 칠해지는가: 공세선만 칠한다. 지역 점령은 칠하지 않는다
/// (칠하면 결과가 군 번호의 순서에 기대게 된다, §5.3).
fn paints(stage: &Stage) -> bool {
    stage.kind == StageKind::Line
}

/// 예상 모습 `P(A, k)`(§5.3): 지금의 통제자에서 시작해, `faction`의 군을 번호 순으로 보며 군마다
/// 공세선 단계를 순서대로 그 구역으로 칠한 모습. 군 `army`(칸 번호)는 `stages`의 `k`번째 앞의
/// 것만, 다른 군은 상태의 단계를 칠한다. 각 단계의 구역은 그 단계를 칠하기 바로 전의 모습으로
/// 계산한다.
///
/// 칠할 단계가 그 군의 지금 맨 앞 단계와 같고(종류와 줄), 그 군이 공격 중이고 구역을 정해
/// 두었으면 정해 둔 구역을 쓴다.
///
/// **다른 군의 단계는 그 군이 다른 군을 기다리지 않고 닿을 수 있는 것만 칠한다**(이슈 #29의 넷째
/// 댓글 "끝날 수 없는 기다림"): 앞에서부터 보며, 실행 중이거나 혼자 서 있는(`stands_alone`) 단계는
/// 칠하고, 처음으로 그렇지 않은 단계에서 그 군의 나머지를 모두 버린다. 그래서 칠한 땅은 어느 것도
/// 다른 군에 기대지 않고, 두 군이 서로의 땅에 끝을 대어(뒤의 단계를 거치더라도) 어느 쪽도 시작할
/// 수 없는 선이 받아지지 않는다. 그 대신 세 군이 차례로 기대는 선(C가 B에, B가 A에)도 받지 않는다.
pub fn projection(
    world: &World,
    state: &State,
    faction: FactionId,
    army: usize,
    stages: &[Stage],
    k: usize,
) -> Vec<Option<FactionId>> {
    let now = control_of(state);
    let mut control = now.clone();
    for (index, other) in state.armies.iter().enumerate() {
        if other.faction != faction {
            continue;
        }
        let mine = index == army;
        let list: &[Stage] = if mine { &stages[..k] } else { &other.stages };
        // 그 군 자신의 앞 단계만 칠한 모습(혼자 서 있는가를 보는 데 쓴다).
        let mut alone = now.clone();
        for (i, stage) in list.iter().enumerate() {
            let running = i == 0
                && other.executing == Execution::Offensive
                && other.stages.first() == Some(stage)
                && other.area.is_some();
            if !mine && !running && !stands_alone(world, &alone, faction, stage) {
                // 그 군이 이 단계에 닿으려면 다른 군을 기다려야 한다. 이 단계도, 이 단계를 거쳐야
                // 닿는 뒤의 단계도 칠하지 않는다(기다림의 고리를 막는다).
                break;
            }
            if !paints(stage) {
                continue;
            }
            let area = match &other.area {
                Some(area) if running => area.clone(),
                _ => line_area(world, &control, faction, &stage.provinces),
            };
            if !mine && i + 1 < list.len() {
                let own = if running {
                    area.clone()
                } else {
                    line_area(world, &alone, faction, &stage.provinces)
                };
                for p in own {
                    alone[p.index()] = Some(faction);
                }
            }
            for p in area {
                control[p.index()] = Some(faction);
            }
        }
    }
    control
}

/// 그 단계가 혼자 서 있는가: `alone`(지금의 통제자에 그 군 자신의 앞 단계만 칠한 모습)에서, 공세선은
/// 끝이 이어졌고, 지역 점령은 그 칸이 칠 수 있는 갇힌 땅(본토의 지목이면 본토도)이거나 이미 우리
/// 땅이다.
fn stands_alone(world: &World, alone: &Control, faction: FactionId, stage: &Stage) -> bool {
    match stage.kind {
        StageKind::Line => check_line(world, alone, faction, &stage.provinces).is_ok(),
        StageKind::Pocket => matches!(
            pocket(world, alone, faction, stage.provinces[0]),
            Pocket::Ours | Pocket::Trapped(_)
        ),
        StageKind::Mainland => {
            pocket(world, alone, faction, stage.provinces[0]) != Pocket::OutOfReach
        }
    }
}

#[cfg(test)]
mod tests {
    use super::inside;

    #[test]
    fn a_square_holds_its_middle_only() {
        let square = [(0, 0), (10, 0), (10, 10), (0, 10)];
        assert!(inside(&square, (5, 5)));
        assert!(!inside(&square, (15, 5)));
        assert!(!inside(&square, (5, -1)));
    }

    #[test]
    fn a_line_back_and_forth_has_no_inside() {
        let there_and_back = [(0, 0), (10, 0), (20, 0), (10, 0)];
        assert!(!inside(&there_and_back, (10, 0)));
        assert!(!inside(&there_and_back, (10, 5)));
        assert!(!inside(&[(0, 0), (10, 10)], (5, 5)));
    }
}
