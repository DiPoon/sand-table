//! 한 틱의 뷰(state.md §6).

use alloc::string::String;
use alloc::vec::Vec;

use sim::{
    Army, ArmyId, CommanderId, Division, DivisionId, FactionId, Halt, Mission, ProvinceId, State,
    UnitTypeId, Wait, World,
};

use crate::sight;

/// 진영 하나가 한 틱에 볼 수 있는 모든 것.
///
/// 비교는 `#[derive(PartialEq)]`에 맡긴다. 필드를 더해도 비교에서 빠지지 않는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct View {
    /// 틱.
    pub tick: u64,
    /// 프로빈스마다 하나. 프로빈스 번호 순.
    pub provinces: Vec<ProvinceView>,
    /// 보이는 사단. 사단 번호의 오름차순.
    pub divisions: Vec<DivisionView>,
    /// 자기 진영의 군. 군 번호의 오름차순. 다른 진영의 군은 싣지 않는다(operations-plan.md §5.13).
    pub armies: Vec<ArmyView>,
    /// 자기 진영의 예비 병력. 다른 진영의 것은 싣지 않는다(m2-plan.md §8.1).
    pub faction: FactionView,
}

/// 자기 진영의 것 가운데 사단이나 군에 딸리지 않은 것. 지금은 예비 병력 하나다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FactionView {
    /// 예비 병력: 사단이 잃은 병력을 날마다 채우는 풀.
    pub reserve: i64,
}

/// 자기 진영의 군 하나. 군은 다른 진영에게 보이지 않는다.
///
/// 남은 지연 틱은 싣지 않는다. 틱마다 바뀌어 군 레코드가 틱마다 나가게 되기 때문이다.
/// `ready_tick`을 싣고, 남은 틱은 클라이언트가 센다(operations-plan.md §9).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArmyView {
    /// 번호.
    pub id: ArmyId,
    /// 표시용 이름.
    pub name: String,
    /// 앉은 지휘관.
    pub commander: Option<CommanderId>,
    /// 이 틱부터 배치를 바꾼다.
    pub ready_tick: u64,
    /// 현재 전황에서 추적하는 임무를 실행 순서대로 담는다.
    pub queue: Vec<Mission>,
    /// 이 조직에 마지막으로 발급한 명령 번호. 취소·해체 후에도 재사용하지 않는다.
    pub last_order_id: u64,
    /// 대기열과 같은 순서의 명령 번호. 최초 등록부터 제거될 때까지 유지한다.
    pub order_ids: Vec<u64>,
    /// 이 대기열을 실행 중인가.
    pub running: bool,
    /// 기다리거나 일부만 진행하는 까닭.
    pub wait: Option<Wait>,
    /// 여러 군단을 지휘하는 야전군인가.
    pub field: bool,
    /// 해체된 부대도 델타가 이전 레코드를 갱신하도록 남긴다.
    pub dissolved: bool,
    /// 이 군단이 속한 야전군.
    pub parent: Option<ArmyId>,
    /// 직접 이동 명령의 목적지.
    pub destination: Option<ProvinceId>,
    /// 전선의 아군 칸마다 수동 지정한 군단.
    pub pins: Vec<(ProvinceId, ArmyId)>,
    /// 전선의 아군 칸마다 실제 배정된 군단.
    pub sectors: Vec<(ProvinceId, ArmyId)>,
    /// 소탕하던 영토를 모두 잃었는가.
    pub sweep_lost: bool,
}

/// 프로빈스 하나에서 보이는 것.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProvinceView {
    /// 통제하는 진영. 모두에게 공개다.
    pub controller: Option<FactionId>,
    /// 시야 안인가.
    pub visible: bool,
    /// 전투가 벌어지고 있는가. 시야 밖이면 늘 거짓이다.
    pub in_battle: bool,
}

/// 보이는 사단 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DivisionView {
    /// 번호.
    pub id: DivisionId,
    /// 진영.
    pub faction: FactionId,
    /// 유닛 타입.
    pub unit_type: UnitTypeId,
    /// 표시용 이름.
    pub name: String,
    /// 있는 프로빈스.
    pub province: ProvinceId,
    /// 병력.
    pub strength: i32,
    /// 조직력.
    pub org: i32,
    /// 후퇴 중인가.
    pub retreating: bool,
    /// 자기 사단에게만 보이는 것. 다른 진영의 사단이면 `None`이다.
    ///
    /// 옛 Go 코드는 `Own bool`과 그때만 채우는 필드 셋으로 적었다. 여기서는 "자기 사단일 때만
    /// 있다"를 `Option`으로 적어서, 남의 사단에 경로가 실리는 일이 타입으로 막힌다.
    pub own: Option<OwnDetails>,
}

/// 자기 사단에게만 보이는 필드(rules.md §7).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnDetails {
    /// 남은 경유지. 맨 앞이 다음 프로빈스다.
    pub path: Vec<ProvinceId>,
    /// 다음 프로빈스까지 쌓은 진행도.
    pub progress: i64,
    /// 보급 수준(‰).
    pub supply: i32,
    /// 속한 군.
    pub army: Option<ArmyId>,
    /// 서버가 정해 준 자리.
    pub post: Option<ProvinceId>,
    /// 계획 보너스(%). 내림한 값이다. 쌓이는 동안 사단 레코드가 틱마다 바뀌지 않게
    /// 상태의 단위(1/24‰)가 아니라 %로 싣는다(operations-plan.md §5.13).
    pub planning: i32,
    /// 경로를 두고도 나서지 못하는 까닭(rules.md §1, §2).
    pub halt: Option<Halt>,
    /// 적 칸에 들어가 싸우고 있으면 떠나온 칸. 다른 진영에는 어디서 왔는지 알리지 않는다.
    pub entered_from: Option<ProvinceId>,
}

impl View {
    /// 진영 `faction`의 뷰를 만든다.
    pub fn build(world: &World, state: &State, faction: FactionId) -> View {
        let seen = sight::visible(world, state, faction);
        let provinces = state
            .provinces
            .iter()
            .zip(&seen)
            .map(|(province, &visible)| ProvinceView {
                controller: province.controller,
                visible,
                in_battle: visible && province.in_battle,
            })
            .collect();
        let divisions = state
            .divisions
            .iter()
            .zip(state.halts(world))
            .filter(|(d, _)| d.faction == faction || seen[d.location.index()])
            .map(|(d, halt)| DivisionView::of(d, halt, d.faction == faction))
            .collect();
        let armies = state
            .armies
            .iter()
            // 아직 쓰지 않은 야전군 번호는 감춘다. 실제로 해체한 조직은 이름과
            // 해체 상태를 전송해야 직전 뷰에 있던 카드를 제거할 수 있다.
            .filter(|a| a.faction == faction && !(a.dissolved && a.name.is_empty()))
            .map(ArmyView::of)
            .collect();
        let sim::FactionState { reserve } = state.factions[faction.index()];
        View {
            tick: state.tick,
            provinces,
            divisions,
            armies,
            faction: FactionView { reserve },
        }
    }

    /// 번호로 사단을 찾는다. 없으면 `None`이다.
    pub fn division(&self, id: DivisionId) -> Option<&DivisionView> {
        let index = self.divisions.binary_search_by_key(&id, |d| d.id).ok()?;
        Some(&self.divisions[index])
    }
}

impl DivisionView {
    /// 사단 하나를 보이는 모양으로 바꾼다. `own`이면 자기 사단만 보는 필드를 채운다.
    fn of(division: &Division, halt: Option<Halt>, own: bool) -> DivisionView {
        // 필드를 `..` 없이 모두 풀어 쓴다. 사단에 필드가 생기면 여기가 컴파일되지 않아,
        // 뷰에 넣을지 뺄지를 정하게 된다. 뷰에 넣지 않는 필드는 `_`로 받는다.
        let Division {
            id,
            faction,
            unit_type,
            name,
            location,
            strength,
            org,
            supply,
            retreating,
            role: _, // 전선과 예비대의 구분은 아직 화면에 쓰지 않는다
            entry,
            path,
            progress,
            army,
            post,
            assignment: _, // 자리와 경로의 출처는 엔진만 쓴다
            planning,
        } = division;
        DivisionView {
            id: *id,
            faction: *faction,
            unit_type: *unit_type,
            name: name.clone(),
            province: *location,
            strength: *strength,
            org: *org,
            retreating: *retreating,
            own: own.then(|| OwnDetails {
                path: path.iter().copied().collect(),
                progress: *progress,
                supply: *supply,
                army: *army,
                post: *post,
                planning: planning_percent(*planning),
                halt,
                entered_from: entry.map(|e| e.from),
            }),
        }
    }
}

/// 계획 보너스를 상태의 단위(1/24‰)에서 %로 내림한다.
pub fn planning_percent(planning: i32) -> i32 {
    planning / 240
}

impl ArmyView {
    fn of(army: &Army) -> ArmyView {
        let Army {
            id,
            faction: _, // 자기 진영의 군만 실으므로 쓸 필요가 없다
            name,
            commander,
            ready_tick,
            redeploy: _, // 엔진의 안쪽 표시다. 화면에 뜻이 없다
            field,
            dissolved,
            parent,
            destination,
            pins,
            sectors,
            sweep_lost,
            queue,
            last_order_id,
            order_ids,
            running,
            wait,
        } = army;
        ArmyView {
            id: *id,
            name: name.clone(),
            commander: *commander,
            ready_tick: *ready_tick,
            field: *field,
            dissolved: *dissolved,
            parent: *parent,
            destination: *destination,
            pins: pins.clone(),
            sectors: sectors.clone(),
            sweep_lost: *sweep_lost,
            queue: queue.clone(),
            last_order_id: *last_order_id,
            order_ids: order_ids.clone(),
            running: *running,
            wait: *wait,
        }
    }
}
