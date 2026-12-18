//! 동적 상태: 틱마다 바뀌는 것(state.md §4).
//!
//! [`State`]를 바꾸는 곳은 [`crate::Engine::step`] 하나뿐이다. 나머지 코드는 빌려서(`&State`)
//! 읽기만 한다. 필드의 순서는 정규 인코딩의 순서와 같다(state.md §5, [`crate::codec`]).

use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::vec::Vec;

use crate::id::{ArmyId, CommanderId, DivisionId, FactionId, ProvinceId, UnitTypeId};
use crate::movement;
use crate::precedence::Claims;
use crate::verdict::Defeat;
use crate::works::{Claimant, Work};
use crate::world::World;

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
    /// 다음 프로빈스까지 쌓은 진행도. 간선 비용과 같은 단위(km × ‰)다.
    pub progress: i64,
    /// 속한 군단. 군단에 들지 않았으면 `None`이다.
    pub army: Option<ArmyId>,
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

    /// 새 길을 준다. 새 길의 첫 구간이 지금과 같으면 진행도를 그대로 두고, 다르거나(멈춤 포함)
    /// `afresh`면 진행도를 0으로 되돌린다(rules.md §1). 싸우는 사단은 떠날 때까지 그 칸에 있으므로 전투의
    /// 자리는 그대로다.
    pub(crate) fn walk(&mut self, path: VecDeque<ProvinceId>, afresh: bool) {
        if afresh || path.is_empty() || self.next_province() != path.front().copied() {
            self.progress = 0;
        }
        self.path = path;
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

/// 경로를 두고도 나서지 못하는 까닭(rules.md §1, §2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Halt {
    /// 적지를 앞에 두고 들어갈 조직력이 차기를 기다린다.
    Organization,
    /// 적이 같은 변을 먼저 건너오고 있거나 건너와 싸우고 있다. 길이 열리면 나선다.
    Opposed,
}

/// 군단. 사단의 묶음이고, 군단장이 한 사람 앉는다(rules.md §9).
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
    /// 아직 쓰지 않은 자리인가. 뒤 번호의 군단이 먼저 생기면 앞의 자리가 빈 채로 남는다. 뷰에서는
    /// 숨긴다.
    pub vacant: bool,
}

impl Army {
    /// 한 진영이 둘 수 있는 군단의 수. 화면의 숫자키 1~9와 맞춘 값이다.
    pub const MAX_CORPS: usize = 9;

    /// 판 중에 만드는 군단의 칸 번호. 시나리오의 군단들 뒤로 진영마다 자리가 정해져 있다: 진영을
    /// 차례로 돌며 첫 새 군단의 자리, 둘째 새 군단의 자리, …다.
    ///
    /// 만든 순서대로 번호를 주면 자기 군단의 번호에서 상대가 몇 개를 만들었는지 드러난다.
    pub(crate) fn slot(world: &World, faction: FactionId, nth: usize) -> usize {
        world.armies.len() + nth * world.factions.len() + faction.index()
    }

    /// 칸 번호에 올 군단의 진영. [`Army::slot`]의 반대다.
    pub(crate) fn slot_owner(world: &World, index: usize) -> FactionId {
        match index.checked_sub(world.armies.len()) {
            None => world.armies[index].faction,
            Some(slot) => FactionId::from_index(slot % world.factions.len()),
        }
    }

    /// 아직 쓰지 않은 자리.
    pub(crate) fn empty_slot(world: &World, index: usize) -> Self {
        Self {
            id: ArmyId::from_index(index),
            faction: Self::slot_owner(world, index),
            name: String::new(),
            commander: None,
            vacant: true,
        }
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
    /// 졌으면 그 까닭과 남은 땅이 간 곳. 진 진영은 명령하지 못하고 사단도 땅도 없다(rules.md §10).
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
    /// 군단. 번호의 오름차순이고, 칸 번호는 번호 − 1이다. 사단이 모두 소멸해도 남는다.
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

    /// 번호로 군단을 찾는다. 없으면 `None`이다.
    pub fn army(&self, id: ArmyId) -> Option<&Army> {
        self.armies.get(id.index()?)
    }

    /// 프로빈스를 통제하는 진영.
    pub fn controller(&self, province: ProvinceId) -> Option<FactionId> {
        self.provinces[province.index()].controller
    }
}
