//! 동적 상태: 틱마다 바뀌는 것(state.md §4).
//!
//! [`State`]를 바꾸는 곳은 [`crate::Engine::step`] 하나뿐이다. 나머지 코드는 빌려서(`&State`)
//! 읽기만 한다. 필드의 순서는 정규 인코딩의 순서와 같다(state.md §5, [`crate::codec`]).

use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::vec::Vec;

use crate::id::{ArmyId, CommanderId, DivisionId, FactionId, ProvinceId, UnitTypeId};
use crate::movement;
use crate::objectives::Mission;
use crate::precedence::Claims;
use crate::verdict::Defeat;
use crate::works::{Claimant, Work};
use crate::world::World;

/// 우클릭으로 쌓아 둘 수 있는 다음 목적지의 수. 지금 가는 곳은 세지 않는다.
pub const MAX_WAYPOINTS: usize = 8;

/// 한 전투에서 사단이 서 있는 자리(rules.md §2).
///
/// 전투에 참가하지 않으면 `Option<Role>`의 `None`이다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// 예비대. 피해를 주지도 받지도 않고, 틱마다 확률로 전선에 합류한다.
    Reserve,
    /// 전선. 피해를 주고받는다.
    Front,
}

/// 적 칸에 들어간 자취(rules.md §2). 적 칸에서 싸우고 있는 사단, 곧 공격 측에만 있다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    /// 떠나온 칸. 공격해 온 방향이고, 물러날 때 먼저 찾는 곳이다.
    pub from: ProvinceId,
    /// 들어온 틱. 방어 측이 사라지면 먼저 들어온 쪽이 칸을 차지한다(§4).
    pub tick: u64,
}

/// 프로빈스 하나의 동적 상태.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProvinceState {
    /// 통제하는 진영. 아무도 통제하지 않으면 `None`이다.
    pub controller: Option<FactionId>,
    /// 직전 전투 단계에서 전투가 벌어졌고 아직 이어지는가.
    pub in_battle: bool,
    /// 생산 시설의 레벨. 없으면 0이다.
    pub factory: u8,
    /// 보급 허브의 레벨. 없으면 0이다.
    pub hub: u8,
    /// 생산 시설의 다음 레벨까지 쌓인 건설 진행량(1,000분의 1 단위). 취소하거나 주인이 바뀌어도
    /// 남는다.
    pub factory_work: i64,
    /// 허브의 다음 레벨까지 쌓인 건설 진행량(1,000분의 1 단위).
    pub hub_work: i64,
    /// 허브에 쌓인 생산품(1,000분의 1 단위). 칸의 주인이 바뀌어도 그대로 남아 새 주인의 것이 된다.
    pub stock: i64,
    /// 허브가 마지막 경제 단계에서 쓴 분배 능력(1,000분의 1 단위).
    pub load: i64,
}

/// 철도: 이웃한 두 프로빈스 사이의 시설(economy.md §5). 통제하는 진영은 따로 없고, 양쪽
/// 프로빈스를 함께 통제하는 진영이 쓴다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rail {
    /// 번호가 작은 쪽 프로빈스.
    pub a: ProvinceId,
    /// 번호가 큰 쪽 프로빈스.
    pub b: ProvinceId,
    /// 레벨(1부터). 0이면 아직 완공되지 않아 진행량만 있고 쓰지 못한다.
    pub level: u8,
    /// 다음 레벨까지 쌓인 건설 진행량(1,000분의 1 단위).
    pub work: i64,
    /// 마지막 경제 단계에서 `a`에서 `b`로 나른 생산품(1,000분의 1 단위). 거꾸로면 음수다.
    pub flow: i64,
}

/// 사단.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Division {
    /// 번호.
    pub id: DivisionId,
    /// 진영.
    pub faction: FactionId,
    /// 유닛 타입.
    pub unit_type: UnitTypeId,
    /// 표시용 이름.
    pub name: String,
    /// 지금 있는 프로빈스. 다음 프로빈스에 도착하는 순간까지 출발한 프로빈스에 있다.
    /// 싸우는 동안에는 적이 통제하는 칸일 수 있다.
    pub location: ProvinceId,
    /// 병력. 0 이하가 되면 소멸한다.
    pub strength: i32,
    /// 조직력.
    pub org: i32,
    /// 마지막 경제 단계에서 가장 잘 닿는 허브의 분배 효율(‰). 닿는 허브가 없으면 0이고,
    /// 그때는 병력도 조직력도 회복하지 못한다.
    pub supply: i32,
    /// 마지막 경제 단계에서 회복이 막혔거나 모자랐던 까닭. 다 채웠으면 `None`이다.
    pub shortage: Option<Shortage>,
    /// 마지막 경제 단계에서 받은 생산품(1,000분의 1 단위).
    pub received: i64,
    /// 후퇴 중인가(rules.md §3).
    pub retreating: bool,
    /// 지금 있는 프로빈스의 전투에서의 자리. 사단은 한 번에 한 전투에만 든다.
    pub role: Option<Role>,
    /// 적 칸에 들어와 싸우고 있으면 떠나온 칸과 들어온 틱. 그 칸을 차지하거나, 후퇴하거나,
    /// 걸어 나오면 없어진다.
    pub entry: Option<Entry>,
    /// 남은 경유지. 맨 앞이 다음 프로빈스이고, 비어 있으면 멈춰 있다.
    ///
    /// 도착할 때마다 맨 앞을 빼므로 앞에서 빼는 일이 싼 `VecDeque`(양쪽 끝 큐)를 쓴다.
    pub path: VecDeque<ProvinceId>,
    /// 지금 가는 곳 다음에 차례로 갈 곳. 직접 받은 명령에만 쌓이고, 후퇴하면 지워진다. 길은
    /// 그리로 떠날 때 찾는다.
    pub waypoints: Vec<ProvinceId>,
    /// 다음 프로빈스까지 쌓은 진행도. 간선 비용과 같은 단위(km × ‰)다.
    pub progress: i64,
    /// 속한 군. 군에 들지 않았으면 `None`이다.
    pub army: Option<ArmyId>,
    /// 서버가 정해 준 자리: 지킬 곳이거나 향할 곳(operations-plan.md §5.3). 없을 수 있다.
    pub post: Option<ProvinceId>,
    /// 자리와 경로의 출처. 같은 목적지라도 허용되는 이동은 임무마다 다르다.
    pub assignment: Assignment,
    /// 계획 보너스. 단위는 1/24‰다: 하루(24틱)의 수치를 틱마다 그대로 더한다(§5.6).
    pub planning: i32,
}

impl Division {
    /// 판 중에 진영이 `nth`번째(0부터)로 만드는 사단의 번호. 처음 사단들의 번호 뒤로 진영마다
    /// 자리가 정해져 있다. 만든 순서대로 번호를 주면 자기 사단의 번호에서 상대가 몇 개를
    /// 만들었는지 드러난다.
    pub(crate) fn raised_id(world: &World, faction: FactionId, nth: u32) -> DivisionId {
        let count = |n: usize| u32::try_from(n).expect("사단과 진영의 수는 u32에 들어간다");
        let given = count(world.initial_divisions.len());
        DivisionId(given + nth * count(world.factions.len()) + u32::from(faction.get()))
    }

    /// 살아 있는가. 소멸한 사단은 틱이 끝날 때 목록에서 빠지므로, 틱 안에서만 거짓이 된다.
    pub fn is_alive(&self) -> bool {
        self.strength > 0
    }

    /// 경로의 다음 프로빈스. 멈춰 있으면 `None`이다.
    pub fn next_province(&self) -> Option<ProvinceId> {
        self.path.front().copied()
    }
}

/// 생산품을 다 받지 못한 까닭(economy.md §8).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shortage {
    /// 닿는 거리에 가동 중인 아군 허브가 없다.
    NoHub,
    /// 교전만 아니면 허브가 닿는다: 허브나 길목에서 싸우고 있다.
    Severed,
    /// 닿는 허브에 재고가 없고, 철도를 넓혀도 더 받지 못한다: 이어진 허브들의 재고도 바닥났거나
    /// 앞의 순위가 먼저 가져간다.
    Stock,
    /// 닿는 허브들이 분배 능력을 다 썼다.
    Throughput,
    /// 철도가 더 나른다면 다른 허브의 재고를 더 받는다.
    Rail,
    /// 적의 칸을 지나 후퇴하고 있다. 허브가 가까워도 아군 칸에 닿기 전에는 받지 못한다.
    Retreating,
}

/// 사단이 자리를 받은 이유. 전술적 후퇴는 이 값보다 앞선다.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Assignment {
    /// 배치 전 또는 정지.
    #[default]
    Idle,
    /// 플레이어의 직접 명령.
    Manual,
    /// 전선 배치.
    Hold,
    /// 군단 집결.
    Rally,
    /// 플레이어가 지정한 적지 점령.
    Occupy,
    /// 집결 중 공격이 중단되어 군단장의 출발 문턱까지 회복하기를 기다린다. 물러나는
    /// 동안에도 남는다.
    Recovering,
    /// 적 칸에서 싸우다가 맡은 작전이 없어져 스스로 걸어 나온다(rules.md §2).
    Withdraw,
}

/// 경로를 두고도 나서지 못하는 까닭(rules.md §1, §2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Halt {
    /// 적지를 앞에 두고 들어갈 조직력이 차기를 기다린다.
    Organization,
    /// 적이 같은 변을 먼저 건너오고 있거나 건너와 싸우고 있다. 길이 열리면 나선다.
    Opposed,
}

/// 실행 대기와 자동 배치의 상황. 중지와 실패는 플레이어가 해제한다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wait {
    /// 작전 실행 전.
    Start,
    /// 플레이어가 중지했다.
    Paused,
    /// 추적하던 포위가 해제됐다. 예약은 남긴다.
    Failed,
    /// 접근 경로가 없다.
    NoPath,
    /// 가용 사단이 없다.
    NoDivisions,
    /// 일부만 진행한다. 일부 목표만 접근 가능하거나, 집결하는 사단의 일부가 회복 중이다.
    Partial,
    /// 출발할 사단이 준비되기를 기다린다.
    Recovering,
    /// 담당 아군 영토 안에 소탕할 적이 없다.
    NoTargets,
}

/// 군단과 야전군은 동일한 작전 목록을 가지며 사단은 항상 군단에만 속한다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Army {
    /// 번호. 1부터.
    pub id: ArmyId,
    /// 진영.
    pub faction: FactionId,
    /// 표시용 이름.
    pub name: String,
    /// 군단장.
    pub commander: Option<CommanderId>,
    /// 야전군인가.
    pub field: bool,
    /// 해체된 야전군이나 아직 쓰지 않은 자리. 같은 진영이 쓸 수 있다.
    pub dissolved: bool,
    /// 군단의 상위 야전군.
    pub parent: Option<ArmyId>,
    /// 작전을 수행할 수 있게 되는 틱.
    pub ready_tick: u64,
    /// 배치를 다시 계산해야 하는가.
    pub redeploy: bool,
    /// 이 조직에 마지막으로 발급한 명령 번호. 취소·해체 후에도 재사용하지 않는다.
    pub last_order_id: u64,
    /// 대기열과 같은 순서의 명령 번호. 최초 등록부터 제거될 때까지 유지한다.
    pub order_ids: Vec<u64>,
    /// 맨 앞부터 순서대로 실제 전황을 추적한 작전.
    pub queue: Vec<Mission>,
    /// 실행 중인가. 집결은 별도다.
    pub running: bool,
    /// 실제 대기 사유.
    pub wait: Option<Wait>,
    /// 우클릭 집결지. 작전과 동시에 갖지 않는다.
    pub destination: Option<ProvinceId>,
    /// 집결지에 다 모인 다음에 차례로 갈 곳.
    pub waypoints: Vec<ProvinceId>,
    /// 야전군 전선의 수동 분담 요청. 아군 칸과 군단 번호 쌍.
    pub pins: Vec<(ProvinceId, ArmyId)>,
    /// 야전군이 현재 분배한 칸과 군단 번호 쌍.
    pub sectors: Vec<(ProvinceId, ArmyId)>,
    /// 담당 아군 땅이 사라져 소탕 임무가 취소됐다.
    pub sweep_lost: bool,
}

impl Army {
    /// 한 진영이 둘 수 있는 군단의 수. 야전군의 수도 같다. 화면의 숫자키 1~9와 맞춘 값이다.
    pub const MAX_CORPS: usize = 9;

    /// 판 중에 만드는 조직의 칸 번호. 시나리오의 군단들 뒤로 진영마다 자리가 정해져 있다:
    /// 진영을 차례로 돌며 첫 야전군의 자리, 첫 새 군단의 자리, 둘째 야전군의 자리, …다.
    ///
    /// 만든 순서대로 번호를 주면 자기 조직의 번호에서 상대가 몇 개를 만들었는지 드러난다.
    pub(crate) fn slot(world: &World, faction: FactionId, field: bool, nth: usize) -> usize {
        let round = 2 * nth + usize::from(!field);
        world.armies.len() + round * world.factions.len() + faction.index()
    }

    /// 칸 번호에 올 조직의 진영과, 야전군인가. [`Army::slot`]의 반대다.
    pub(crate) fn slot_owner(world: &World, index: usize) -> (FactionId, bool) {
        match index.checked_sub(world.armies.len()) {
            None => (world.armies[index].faction, false),
            Some(slot) => {
                let factions = world.factions.len();
                let field = (slot / factions).is_multiple_of(2);
                (FactionId::from_index(slot % factions), field)
            }
        }
    }

    /// 아직 쓰지 않은 자리. 이름이 비어 있어 뷰에서도 숨긴다.
    pub(crate) fn vacant(world: &World, index: usize) -> Self {
        let (faction, field) = Self::slot_owner(world, index);
        let mut army = Self::new(ArmyId::from_index(index), faction, String::new(), field);
        army.dissolved = true;
        army
    }

    pub(crate) fn new(id: ArmyId, faction: FactionId, name: String, field: bool) -> Self {
        Self {
            id,
            faction,
            name,
            field,
            commander: None,
            parent: None,
            dissolved: false,
            ready_tick: 0,
            redeploy: false,
            queue: Vec::new(),
            last_order_id: 0,
            order_ids: Vec::new(),
            running: false,
            wait: None,
            destination: None,
            waypoints: Vec::new(),
            pins: Vec::new(),
            sectors: Vec::new(),
            sweep_lost: false,
        }
    }

    /// 자동 복귀나 자동 실행을 막는 플레이어 중지 또는 임무 실패.
    pub fn blocked(&self) -> bool {
        matches!(self.wait, Some(Wait::Failed | Wait::Paused))
    }
    /// 상위에서 차출할 수 없는가.
    pub fn independent(&self) -> bool {
        !self.queue.is_empty() || self.destination.is_some() || self.blocked()
    }
    /// 능동적으로 병력을 운용하는가.
    pub fn active(&self) -> bool {
        self.destination.is_some() || self.running
    }
    /// 한 군단의 직접 명령 또는 그 군단을 차출한 야전군.
    pub fn effective(armies: &[Army], index: usize) -> Option<&Army> {
        let corps = armies.get(index)?;
        if corps.dissolved {
            return None;
        }
        if corps.independent() {
            return Some(corps);
        }
        armies
            .get(corps.parent?.index()?)
            .filter(|a| !a.dissolved && a.independent())
    }

    pub(crate) fn push_order(&mut self, id: u64, mission: Mission) {
        self.last_order_id = id;
        self.order_ids.push(id);
        self.queue.push(mission);
    }

    pub(crate) fn remove_order(&mut self, index: usize) {
        self.order_ids.remove(index);
        self.queue.remove(index);
    }

    pub(crate) fn clear(&mut self) {
        self.destination = None;
        self.waypoints.clear();
        self.queue.clear();
        self.order_ids.clear();
        self.running = false;
        self.wait = None;
        self.ready_tick = 0;
        self.redeploy = true;
        self.pins.clear();
        self.sectors.clear();
        self.sweep_lost = false;
    }
}

/// 진영 하나의 경제: 마지막 경제 단계의 장부(한 틱의 양, 1,000분의 1 단위)와 벌여 둔 일.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FactionState {
    /// 잠재 생산량: 가진 생산 시설이 모두 온전히 돌 때의 양.
    pub potential: i64,
    /// 실제 집결량: 허브에 모인 양.
    pub gathered: i64,
    /// 사단의 병력을 채우는 데 쓴 양.
    pub repaired: i64,
    /// 시설을 짓는 데 쓴 양.
    pub built: i64,
    /// 사단을 만드는 데 쓴 양.
    pub mustered: i64,
    /// 쌓을 곳이 없어 사라진 양.
    pub wasted: i64,
    /// 유닛 타입마다 판 중에 만든 사단의 수.
    pub raised: Vec<u32>,
    /// 마지막으로 붙인 일의 번호.
    pub last_work: u32,
    /// 짓고 만드는 일. 번호 순.
    pub works: Vec<Work>,
    /// 플레이어가 정한, 생산품을 받는 차례. 비어 있으면 자동([`Claimant::AUTOMATIC`])이다.
    pub order: Vec<Claimant>,
    /// 싸우다 소멸한 사단의 수. 결과 화면에 쓴다.
    pub lost: u32,
    /// 졌으면 그 까닭. 진 진영은 명령하지 못하고 사단도 없다(rules.md §10).
    pub defeat: Option<Defeat>,
}

impl FactionState {
    /// 판 중에 만든 사단의 수.
    pub(crate) fn total_raised(&self) -> u32 {
        self.raised.iter().sum()
    }

    /// 한 틱의 장부를 비운다. 경제가 더 돌지 않는 진영에 쓴다.
    pub(crate) fn clear_ledger(&mut self) {
        self.potential = 0;
        self.gathered = 0;
        self.repaired = 0;
        self.built = 0;
        self.mustered = 0;
        self.wasted = 0;
    }
}

/// 판의 동적 상태 전부. 이것의 정규 인코딩이 상태 해시와 스냅샷이 된다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct State {
    /// 진행된 틱 수. 처음은 0이다.
    pub tick: u64,
    /// 방의 시드. 난수는 모두 이 값에서 나온다(tick.md §6).
    pub seed: u64,
    /// 프로빈스마다 하나. 프로빈스 번호 순.
    pub provinces: Vec<ProvinceState>,
    /// 놓인 철도. `(a, b)`의 오름차순이고 겹치지 않는다.
    pub rails: Vec<Rail>,
    /// 살아 있는 사단. 사단 번호의 오름차순.
    pub divisions: Vec<Division>,
    /// 군. 군 번호의 오름차순이고, 칸 번호는 군 번호 − 1이다. 사단이 모두 소멸해도 남는다.
    pub armies: Vec<Army>,
    /// 진영마다 하나. 진영 번호 순이고, 칸 번호는 진영 번호 − 1이다.
    pub factions: Vec<FactionState>,
}

impl State {
    /// 번호로 사단을 찾는다. 없으면 `None`이다.
    ///
    /// 사단이 번호 순으로 정렬되어 있으므로 이진 탐색을 한다.
    pub fn division(&self, id: DivisionId) -> Option<&Division> {
        let index = self.division_index(id)?;
        Some(&self.divisions[index])
    }

    /// 번호로 사단의 칸 번호를 찾는다.
    pub fn division_index(&self, id: DivisionId) -> Option<usize> {
        self.divisions.binary_search_by_key(&id, |d| d.id).ok()
    }

    /// 사단마다(칸 번호 순) 나서지 못하고 기다리는 까닭. 틱이 끝난 상태에서 나오는 파생
    /// 값이라 저장하지 않는다.
    pub fn halts(&self, world: &World) -> Vec<Option<Halt>> {
        let claims = Claims::of(&self.divisions);
        self.divisions
            .iter()
            .map(|d| {
                if movement::is_held_back(world, &self.provinces, d) {
                    Some(Halt::Organization)
                } else if d.progress == 0 && !d.retreating && claims.oppose(d) {
                    Some(Halt::Opposed)
                } else {
                    None
                }
            })
            .collect()
    }

    /// 번호로 군을 찾는다. 없으면 `None`이다.
    pub fn army(&self, id: ArmyId) -> Option<&Army> {
        self.armies.get(id.index()?)
    }

    /// 프로빈스를 통제하는 진영.
    pub fn controller(&self, province: ProvinceId) -> Option<FactionId> {
        self.provinces[province.index()].controller
    }
}
