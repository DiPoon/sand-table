//! 작전 계획과 실제 실행이 공유하는 프로빈스 그래프 규칙.
//!
//! 예상 전황은 공개된 통제권과 한 군단의 계획만으로 만든다. 다른 군단의 미래 명령이나
//! 시야 밖의 사단은 읽지 않는다. 실행 중에는 확정된 집합의 연결성만 다시 확인한다.

use alloc::vec;
use alloc::vec::Vec;

use crate::front;
use crate::{Army, FactionId, Front, MAX_LINE, ProvinceId, RejectReason, State, Task, World};

/// 프로빈스 번호 순의 통제권.
pub type Control = [Option<FactionId>];

/// 실제 통제권의 사본을 만든다.
pub fn control_of(state: &State) -> Vec<Option<FactionId>> {
    state.provinces.iter().map(|p| p.controller).collect()
}

/// 작성 중인 명령의 기준 전황. 저장하거나 실제 상태에 덮어쓰지 않는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Projection {
    /// 현재 실제 통제권에 선행 점령 결과를 반영한 값.
    pub control: Vec<Option<FactionId>>,
    /// 선행 전선 설정과 점령에 따라 달라진 임무.
    pub front: Option<Front>,
}

/// 군단의 현재 명령과 후속 예약이 순서대로 성공했다고 가정한다. 집결은 영토를
/// 바꾸지 않고 도착 후 기존 전선을 재개하므로, 전황에 미치는 영향이 없다.
pub fn projection(world: &World, state: &State, army: &Army) -> Projection {
    let mut picture = Projection {
        control: control_of(state),
        front: army.front.clone(),
    };
    for task in &army.queue {
        match task {
            Task::Front { kind, provinces } => picture.front = Some(Front::new(*kind, provinces)),
            Task::Rally(_) => {}
            Task::Occupy(targets) => {
                let mut after = picture.control.clone();
                for p in targets {
                    after[p.index()] = Some(army.faction);
                }
                if let Some(front) = &mut picture.front {
                    front::advance(
                        world,
                        &picture.control,
                        &after,
                        army.faction,
                        front,
                        targets,
                    );
                }
                picture.control = after;
            }
        }
    }
    picture
}

/// 범위 검사 후의 전선 입력. 명령 접수와 스냅샷 검사에서 같은 조건을 적용한다.
pub(crate) fn valid_front_shape(world: &World, cells: &[ProvinceId]) -> bool {
    if cells.is_empty()
        || cells.len() > MAX_LINE
        || cells.iter().any(|&p| !world.passable(p))
        || cells
            .windows(2)
            .any(|pair| world.edge(pair[0], pair[1]).is_none())
    {
        return false;
    }
    let mut sorted = cells.to_vec();
    sorted.sort_unstable();
    sorted.windows(2).all(|w| w[0] != w[1])
}

impl Projection {
    /// 입력의 유효성은 새 명령을 등록할 때만 검사한다. 불가능해진 기존 명령은 보존한다.
    pub fn validate(
        &self,
        world: &World,
        faction: FactionId,
        task: &Task,
    ) -> Result<(), RejectReason> {
        let cells = match task {
            Task::Rally(p) => core::slice::from_ref(p),
            Task::Front { provinces, .. } | Task::Occupy(provinces) => provinces.as_slice(),
        };
        if cells.iter().any(|p| p.index() >= world.provinces.len()) {
            return Err(RejectReason::UnknownProvince);
        }
        let ours = |p: ProvinceId| self.control[p.index()] == Some(faction);
        match task {
            Task::Front { .. } => {
                // 입력이 직접 지정한 이웃 관계만 인정한다. 빈 구간을 임의로 잇지 않는다.
                if !valid_front_shape(world, cells) {
                    return Err(RejectReason::InvalidLine);
                }
                if cells.iter().any(|&p| !ours(p)) {
                    return Err(RejectReason::NotFriendly);
                }
            }
            Task::Rally(p) => {
                if !world.passable(*p) || !ours(*p) {
                    return Err(RejectReason::NotFriendly);
                }
            }
            Task::Occupy(_) => {
                if cells.is_empty() || cells.iter().any(|&p| !world.passable(p) || ours(p)) {
                    return Err(RejectReason::InvalidTarget);
                }
                let front = self.front.as_ref().ok_or(RejectReason::NoObjective)?;
                let (_, disconnected) =
                    fringe(world, &self.control, faction, &front.current, cells);
                if disconnected {
                    return Err(RejectReason::OutOfReach);
                }
            }
        }
        Ok(())
    }
}

/// 작성 시점의 채우기. 국적이나 수도와 관계없이 아군과 통행 불가 지형에서 멈춘다.
/// 실행 시에는 이 함수를 다시 호출하지 않는다.
pub fn fill(
    world: &World,
    control: &Control,
    faction: FactionId,
    seed: ProvinceId,
) -> Vec<ProvinceId> {
    let foreign = |p: ProvinceId| world.passable(p) && control[p.index()] != Some(faction);
    if seed.index() >= control.len() || !foreign(seed) {
        return Vec::new();
    }
    let mut seen = vec![false; control.len()];
    let mut cells = vec![seed];
    seen[seed.index()] = true;
    expand(world, &mut cells, &mut seen, foreign);
    cells.sort_unstable();
    cells
}

/// 실제로 진입할 수 있는 목표의 앞줄과, 아직 연결되지 않은 적지의 유무.
pub fn attack_candidates(
    world: &World,
    control: &Control,
    army: &Army,
    targets: &[ProvinceId],
) -> (Vec<ProvinceId>, bool) {
    let Some(front) = &army.front else {
        return (Vec::new(), true);
    };
    fringe(world, control, army.faction, &front.current, targets)
}

/// 전선에서 목표 집합 안으로만 탐색한다. 먼저 이미 차지한 목표를 통해 갈 수 있는
/// 칸을 찾고, 그 경계의 적지만 공격 후보로 삼는다. 그 다음 적지까지 탐색을 넓혀
/// 뒤에 이어진 목표와 아예 떨어진 덩어리를 구분한다.
fn fringe(
    world: &World,
    control: &Control,
    faction: FactionId,
    front: &[ProvinceId],
    targets: &[ProvinceId],
) -> (Vec<ProvinceId>, bool) {
    let ours = |p: ProvinceId| control[p.index()] == Some(faction);
    let mut selected = vec![false; control.len()];
    for p in targets {
        selected[p.index()] = true;
    }
    let mut reached = vec![false; control.len()];
    let mut queue: Vec<_> = front.iter().copied().filter(|&p| ours(p)).collect();
    for p in &queue {
        reached[p.index()] = true;
    }
    expand(world, &mut queue, &mut reached, |p| {
        selected[p.index()] && ours(p)
    });
    let mut edge = Vec::new();
    for p in queue {
        for e in &world.province(p).edges {
            let q = e.to.index();
            if selected[q] && !reached[q] {
                reached[q] = true;
                edge.push(e.to);
            }
        }
    }
    let candidates = edge.len();
    expand(world, &mut edge, &mut reached, |p| selected[p.index()]);
    let disconnected = targets.iter().any(|&p| !ours(p) && !reached[p.index()]);
    edge.truncate(candidates);
    edge.sort_unstable();
    (edge, disconnected)
}

/// 이미 방문 표시를 한 시작점들에서 조건에 맞는 이웃으로 탐색을 넓힌다.
pub(crate) fn expand(
    world: &World,
    queue: &mut Vec<ProvinceId>,
    seen: &mut [bool],
    allowed: impl Fn(ProvinceId) -> bool,
) {
    let mut head = 0;
    while head < queue.len() {
        for edge in &world.province(queue[head]).edges {
            let p = edge.to;
            if !seen[p.index()] && allowed(p) {
                seen[p.index()] = true;
                queue.push(p);
            }
        }
        head += 1;
    }
}
