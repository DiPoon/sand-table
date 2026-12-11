//! 한 틱의 뷰(state.md §6).

use alloc::string::String;
use alloc::vec::Vec;

use sim::{
    Army, ArmyId, CommanderId, Division, DivisionId, Execution, FactionId, Mode, ProvinceId, State,
    UnitTypeId, World,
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
    /// 자기 진영의 인력 풀과 장비 비축. 다른 진영의 것은 싣지 않는다(m2-plan.md §8.1).
    pub faction: FactionView,
}

/// 자기 진영의 인력 풀과 장비 비축. 낱개(명, 개)다: 상태의 포인트를 [`sim::POINTS`]로 나누고
/// 나머지는 버린다. 그래서 낱개 수가 그대로면 바뀌지 않은 것으로 본다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FactionView {
    /// 인력 풀(명).
    pub manpower: i64,
    /// 장비 비축(개). 장비 종류 번호 순이고 길이는 장비 종류 수다.
    pub stockpile: Vec<i64>,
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
    /// 지금 하는 일.
    pub executing: Execution,
    /// 실행 방식.
    pub mode: Mode,
    /// 이 틱부터 선과 실행을 따른다.
    pub ready_tick: u64,
    /// 전선. 번호의 오름차순.
    pub front: Vec<ProvinceId>,
    /// 공세선들. 맨 앞이 지금 것이다.
    pub offensives: Vec<Vec<ProvinceId>>,
    /// 물러날 선.
    pub fallback: Vec<ProvinceId>,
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
    /// 병력. 서버가 인력과 장비에서 계산한 값이다(m2-plan.md §6.3).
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
    /// 인력(명). 상태의 포인트를 낱개로 내림한 값이다.
    pub manpower: i64,
    /// 장비(개). 장비 종류 번호 순이고 길이는 장비 종류 수다. 낱개로 내림한 값이다.
    pub equipment: Vec<i64>,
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
            .filter(|d| d.faction == faction || seen[d.location.index()])
            .map(|d| DivisionView::of(world, d, d.faction == faction))
            .collect();
        let armies = state
            .armies
            .iter()
            .filter(|a| a.faction == faction)
            .map(ArmyView::of)
            .collect();
        let sim::FactionState {
            manpower,
            stockpile,
        } = &state.factions[faction.index()];
        View {
            tick: state.tick,
            provinces,
            divisions,
            armies,
            faction: FactionView {
                manpower: whole(*manpower),
                stockpile: stockpile.iter().copied().map(whole).collect(),
            },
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
    fn of(world: &World, division: &Division, own: bool) -> DivisionView {
        // 필드를 `..` 없이 모두 풀어 쓴다. 사단에 필드가 생기면 여기가 컴파일되지 않아,
        // 뷰에 넣을지 뺄지를 정하게 된다. 뷰에 넣지 않는 필드는 `_`로 받는다.
        let Division {
            id,
            faction,
            unit_type,
            name,
            location,
            manpower,
            equipment,
            org,
            supply,
            retreating,
            attack_role: _,
            defense_role: _,
            path,
            progress,
            army,
            post,
            planning,
        } = division;
        DivisionView {
            id: *id,
            faction: *faction,
            unit_type: *unit_type,
            name: name.clone(),
            province: *location,
            // 병력은 상태에 없고 인력과 장비에서 계산한다(m2-plan.md §6.3).
            strength: division.strength(world),
            org: *org,
            retreating: *retreating,
            own: own.then(|| OwnDetails {
                path: path.iter().copied().collect(),
                progress: *progress,
                supply: *supply,
                army: *army,
                post: *post,
                planning: planning_percent(*planning),
                manpower: whole(*manpower),
                equipment: equipment.iter().copied().map(whole).collect(),
            }),
        }
    }
}

/// 인력이나 장비의 수를 상태의 단위(포인트)에서 낱개로 내림한다(m2-plan.md §6.1). 포인트에서
/// 낱개로 바꾸는 곳은 뷰의 이 함수 하나다.
pub fn whole(points: i64) -> i64 {
    points / sim::POINTS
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
            executing,
            mode,
            ready_tick,
            redeploy: _, // 엔진의 안쪽 표시다. 화면에 뜻이 없다
            front,
            offensives,
            fallback,
        } = army;
        ArmyView {
            id: *id,
            name: name.clone(),
            commander: *commander,
            executing: *executing,
            mode: *mode,
            ready_tick: *ready_tick,
            front: front.clone(),
            offensives: offensives.clone(),
            fallback: fallback.clone(),
        }
    }
}
