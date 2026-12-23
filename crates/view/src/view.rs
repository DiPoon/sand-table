//! 한 틱의 뷰(state.md §6).

use alloc::string::String;
use alloc::vec::Vec;

use sim::{
    Army, ArmyId, CommanderId, Division, DivisionId, FactionId, Halt, Loss, ProvinceId, Rail, Send,
    State, UnitTypeId, Work, World,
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
    /// 완공된 철도 모두와, 자기 땅 안에 짓다 만 철도. `(a, b)`의 오름차순.
    pub rails: Vec<RailView>,
    /// 보이는 사단. 사단 번호의 오름차순.
    pub divisions: Vec<DivisionView>,
    /// 자기 진영의 군단. 번호의 오름차순. 다른 진영의 군단은 싣지 않는다.
    pub armies: Vec<ArmyView>,
    /// 자기 진영의 경제 장부. 다른 진영의 것은 싣지 않는다(economy.md §10).
    pub faction: FactionView,
    /// 자기 진영이 걸어 둔 보내기. 번호 순. 다른 진영의 것은 싣지 않는다. 구간마다 지나는 양도 여기서
    /// 나온다(economy.md §4).
    pub sends: Vec<Send>,
    /// 진영마다 지금 가진 생산 시설의 생산량 합(1,000분의 1 단위, 진영 번호 순). 시간이 다 되면 이것으로
    /// 이긴다. 칸의 주인과 시설의 레벨에서 나오는 수라 새로 드러나는 것이 없다(economy.md §10). 제한
    /// 시간이 없는 판에서는 견줄 일이 없어 비어 있다.
    pub scores: Vec<i64>,
}

/// 자기 진영의 지난 틱의 장부(한 틱의 양, 생산품의 1,000분의 1 단위)와 벌여 둔 일.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FactionView {
    /// 가진 생산 시설이 모두 돌았으면 만들었을 양.
    pub potential: i64,
    /// 만든 양.
    pub made: i64,
    /// 사단의 병력과 조직력을 되찾는 데 쓴 양.
    pub repaired: i64,
    /// 시설을 짓는 데 쓴 양.
    pub built: i64,
    /// 사단을 만드는 데 쓴 양.
    pub mustered: i64,
    /// 칸이 가득 차 만들지 못한 양.
    pub wasted: i64,
    /// 짓고 만들고 철거하는 일. 번호 순.
    pub works: Vec<Work>,
    /// 지난 틱에 보급을 잃은 바다 칸과 거기서 잃은 양. 칸 번호 순. **시야 안의 칸만 싣는다**: 보이지 않는 칸을 알리면
    /// 거기 적의 군함이 있다는 것이 새어 나간다. 잃은 양 모두는 보내기의 `lost`에 있다.
    pub sunk: Vec<Loss>,
}

/// 자기 진영의 군단 하나. 다른 진영에게는 보이지 않는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArmyView {
    /// 번호.
    pub id: ArmyId,
    /// 표시용 이름.
    pub name: String,
    /// 군단장.
    pub commander: Option<CommanderId>,
    /// 만든 틱. 해체한 군단의 번호를 새 군단이 다시 쓰므로, 같은 군단인지는 이것까지 보아야 안다.
    pub founded: u64,
    /// 진영 안에서 몇째 자리인가(1부터). 해체한 자리는 비고, 새 군단은 빈 첫 자리에 선다.
    pub place: u8,
}

/// 프로빈스 하나에서 보이는 것.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProvinceView {
    /// 통제하는 진영. 모두에게 공개다.
    pub controller: Option<FactionId>,
    /// 시야 안인가.
    pub visible: bool,
    /// 적이 들어와 싸우고 있는가([`State::embattled`]). 시야 밖이면 늘 거짓이다.
    pub in_battle: bool,
    /// 생산 시설의 레벨. 없으면 0이다. 모두에게 공개다.
    pub factory: u8,
    /// 보급 허브의 레벨. 없으면 0이다. 모두에게 공개다.
    pub hub: u8,
    /// 자기 진영이 통제하는 칸에서만 보이는 것.
    pub own: Option<OwnProvince>,
}

/// 자기 칸에서만 보이는 물류와 건설.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OwnProvince {
    /// 생산 시설의 다음 레벨까지 쌓인 건설 진행량(1,000분의 1 단위).
    pub factory_work: i64,
    /// 허브의 다음 레벨까지 쌓인 건설 진행량(1,000분의 1 단위).
    pub hub_work: i64,
    /// 칸에 쌓인 생산품(1,000분의 1 단위).
    pub stock: i64,
}

/// 철도 하나에서 보이는 것.
///
/// 아직 완공되지 않은 철도(레벨 0)는 양 끝을 모두 통제하는 진영에게만 보인다. 보이던 것이
/// 보이지 않게 되면 델타가 레벨도 진행량도 없는 레코드([`RailView::gone`])를 싣는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RailView {
    /// 번호가 작은 쪽 프로빈스.
    pub a: ProvinceId,
    /// 번호가 큰 쪽 프로빈스.
    pub b: ProvinceId,
    /// 레벨. 모두에게 공개다.
    pub level: u8,
    /// 다음 레벨까지 쌓인 건설 진행량(1,000분의 1 단위). 양 끝을 모두 자기 진영이 통제할 때만 보인다.
    pub work: Option<i64>,
}

impl RailView {
    /// 이 변에는 이제 아무것도 보이지 않는다.
    pub fn gone(a: ProvinceId, b: ProvinceId) -> Self {
        Self {
            a,
            b,
            level: 0,
            work: None,
        }
    }

    /// 보일 것이 없는 레코드인가.
    pub fn is_gone(&self) -> bool {
        self.level == 0 && self.work.is_none()
    }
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
    /// 지난 틱에 병력과 조직력을 되찾느라 쓴 생산품(1,000분의 1 단위).
    pub received: i64,
    /// 속한 군단.
    pub army: Option<ArmyId>,
    /// 경로를 두고도 나서지 못하는 까닭(rules.md §1, §2).
    pub halt: Option<Halt>,
    /// 적 칸에 들어가 싸우고 있으면 떠나온 칸. 다른 진영에는 어디서 왔는지 알리지 않는다.
    pub entered_from: Option<ProvinceId>,
    /// 지난 틱에 적의 보급을 가라앉혔는가. 누구의 것을 얼마나인지는 알리지 않는다.
    pub raided: bool,
}

impl View {
    /// 진영 `faction`의 뷰를 만든다.
    pub fn build(world: &World, state: &State, faction: FactionId) -> View {
        let seen = sight::visible(world, state, faction);
        let embattled = state.embattled();
        let provinces = state
            .provinces
            .iter()
            .enumerate()
            .map(|(index, province)| {
                let sim::ProvinceState {
                    controller,
                    in_battle: _, // 전투 단계가 쓰는 표시. 화면은 `embattled`를 본다
                    factory,
                    hub,
                    factory_work,
                    hub_work,
                    stock,
                } = *province;
                ProvinceView {
                    controller,
                    visible: seen[index],
                    in_battle: seen[index] && embattled[index],
                    factory,
                    hub,
                    own: (controller == Some(faction)).then_some(OwnProvince {
                        factory_work,
                        hub_work,
                        stock,
                    }),
                }
            })
            .collect();
        let ours = |p| state.controller(p) == Some(faction);
        let rails = state
            .rails
            .iter()
            .map(|rail| {
                let &Rail { a, b, level, work } = rail;
                let own = ours(a) && ours(b);
                RailView {
                    a,
                    b,
                    level,
                    work: own.then_some(work),
                }
            })
            .filter(|rail| !rail.is_gone())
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
            // 아직 쓰지 않은 자리는 감춘다. 보이면 다른 진영이 군단을 만들었다는 것이 드러난다.
            .filter(|a| a.faction == faction && !a.vacant)
            .map(|a| ArmyView::of(world, a))
            .collect();
        let sim::FactionState {
            potential,
            made,
            repaired,
            built,
            mustered,
            wasted,
            raised: _, // 번호와 이름을 붙이는 데만 쓴다
            lost: _,   // 끝난 판의 결과에만 싣는다
            defeat: _, // 공개라서 방의 상태에 싣는다
            last_work: _,
            works,
            sunk,
        } = &state.factions[faction.index()];
        View {
            tick: state.tick,
            provinces,
            rails,
            divisions,
            armies,
            faction: FactionView {
                potential: *potential,
                made: *made,
                repaired: *repaired,
                built: *built,
                mustered: *mustered,
                wasted: *wasted,
                works: works.clone(),
                sunk: sunk
                    .iter()
                    .filter(|l| seen[l.at.index()])
                    .copied()
                    .collect(),
            },
            sends: state.sends[faction.index()].list.clone(),
            scores: match world.time_limit {
                Some(_) => state.output(world),
                None => Vec::new(),
            },
        }
    }

    /// 안개 없는 전체 지도: 모든 나라의 사단과 모든 칸의 전투. **끝난 판의 다시 보기에만 쓴다.** 흐르는 판에서 누구에게든
    /// 보내면 시야가 뜻을 잃는다(state.md §6).
    ///
    /// 어느 나라의 뷰도 아니므로 자기 것에만 실리는 재고, 짓는 일, 길, 군단, 보내기, 장부는 모두 비어 있다.
    pub fn whole(state: &State) -> View {
        let provinces = state
            .provinces
            .iter()
            .zip(state.embattled())
            .map(|(province, embattled)| {
                let sim::ProvinceState {
                    controller,
                    in_battle: _,
                    factory,
                    hub,
                    factory_work: _, // 짓는 일과 재고는 다시 보기에서도 싣지 않는다
                    hub_work: _,
                    stock: _,
                } = *province;
                ProvinceView {
                    controller,
                    visible: true,
                    in_battle: embattled,
                    factory,
                    hub,
                    own: None,
                }
            })
            .collect();
        let rails = state
            .rails
            .iter()
            .map(|rail| {
                let &Rail {
                    a,
                    b,
                    level,
                    work: _,
                } = rail;
                RailView {
                    a,
                    b,
                    level,
                    work: None,
                }
            })
            .filter(|rail| !rail.is_gone())
            .collect();
        let divisions = state.divisions.iter();
        View {
            tick: state.tick,
            provinces,
            rails,
            divisions: divisions
                .map(|d| DivisionView::of(d, None, false))
                .collect(),
            armies: Vec::new(),
            faction: FactionView {
                potential: 0,
                made: 0,
                repaired: 0,
                built: 0,
                mustered: 0,
                wasted: 0,
                works: Vec::new(),
                sunk: Vec::new(),
            },
            sends: Vec::new(),
            scores: Vec::new(),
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
            received,
            retreating,
            role: _, // 전선과 예비대의 구분은 아직 화면에 쓰지 않는다
            entry,
            path,
            progress,
            army,
            raided,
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
                received: *received,
                army: *army,
                halt,
                entered_from: entry.map(|e| e.from),
                raided: *raided,
            }),
        }
    }
}

impl ArmyView {
    fn of(world: &World, army: &Army) -> ArmyView {
        let Army {
            id,
            faction: _, // 자기 진영의 군단만 실으므로 쓸 필요가 없다
            name,
            commander,
            vacant: _, // 빈 자리는 싣지 않는다
            founded,
        } = army;
        ArmyView {
            id: *id,
            name: name.clone(),
            commander: *commander,
            founded: *founded,
            place: u8::try_from(sim::place(world, army)).expect("군단의 자리는 아홉이다"),
        }
    }
}
