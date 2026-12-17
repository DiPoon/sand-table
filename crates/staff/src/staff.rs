//! 참모 하나: 뷰를 보고, 계획을 고치고, 명령을 낸다.

use alloc::collections::BTreeMap;
use alloc::vec::Vec;

use sim::{DecodeError, DivisionId, FactionId, ProvinceId};
use view::View;

use crate::army::Army;
use crate::desk::Desk;
use crate::division::{Assignment, Division};
use crate::map::Map;
use crate::order::{Order, Refusal};
use crate::path::Pathfinder;
use crate::placement::Pairs;

/// 진영 하나의 참모.
///
/// 틱마다 [`Staff::observe`]로 새 뷰를 보이고 [`Staff::commands`]가 돌려주는 명령을 서버로 보낸다.
/// 플레이어가 계획을 고치면 [`Staff::order`]를 부르고 다시 [`Staff::commands`]를 부른다. 시계도 난수도
/// 쓰지 않으므로, 같은 뷰와 같은 명령을 같은 차례로 주면 늘 같은 명령을 낸다.
#[derive(Clone)]
pub struct Staff {
    map: Map,
    /// 마지막 뷰와 그 뒤에 고친 계획. 다음 틱에 할 일은 아직 정하지 않았다.
    desk: Desk,
    /// `desk`에서 다음 틱에 할 일까지 정한 것. 계획을 고치면 지우고 `desk`에서 다시 정한다: 한 틱에
    /// 여러 번 고쳐도 마지막 계획으로 한 번 정한 것과 같다.
    decided: Option<Desk>,
    /// 사단마다 서버가 알고 있을 길과 진행도: 마지막 뷰에, 그 뒤에 보낸 명령을 더한 것.
    marching: BTreeMap<DivisionId, (Vec<ProvinceId>, i64)>,
    /// 사단의 소속을 바꾸는 명령. 다음 [`Staff::commands`]가 맨 앞에 낸다.
    postings: Vec<sim::Order>,
    /// 탐색과 배치의 임시 버퍼. 결과에 닿지 않는다.
    pathfinder: Pathfinder,
    pairs: Pairs,
}

impl Staff {
    /// 빈 계획으로 시작한다.
    pub fn new(map: Map, faction: FactionId) -> Self {
        Self::with(map, Desk::new(faction), None)
    }

    fn with(map: Map, desk: Desk, decided: Option<Desk>) -> Self {
        Self {
            pathfinder: Pathfinder::new(map.provinces.len()),
            pairs: Pairs::default(),
            map,
            desk,
            decided,
            marching: BTreeMap::new(),
            postings: Vec::new(),
        }
    }

    /// 새 뷰를 본다. 뷰의 프로빈스는 지도와 수가 같아야 한다.
    ///
    /// 접속해 있는 동안에는 틱마다 빠짐없이 보인다. 끊겼다가 이어지면 건너뛰어도 되지만, 그사이에 있었던
    /// 일은 앞뒤의 뷰에서 알아낼 수 있는 만큼만 따라가고, 서버에 닿지 않은 직접 명령은 사라진다.
    /// 같은 틱의 뷰를 다시 보이면(다시 접속한 때) 계획은 그대로이고, 서버가 아는 길만 새로 적는다.
    pub fn observe(&mut self, view: &View) {
        if self.desk.tick != Some(view.tick) {
            if let Some(decided) = self.decided.take() {
                self.desk = decided;
            }
            self.desk.observe(&self.map, &mut self.pathfinder, view);
        }
        self.marching = view
            .divisions
            .iter()
            .filter_map(|d| Some((d.id, d.own.as_ref()?)))
            .map(|(id, own)| (id, (own.path.clone(), own.progress)))
            .collect();
    }

    /// 계획을 고친다. 받을 수 없으면 까닭을 돌려주고 계획은 그대로다.
    pub fn order(&mut self, order: &Order) -> Result<(), Refusal> {
        self.desk.order(&self.map, &mut self.pathfinder, order)?;
        if let Order::Assign { divisions, to } = order {
            self.postings.push(sim::Order::Assign {
                divisions: divisions.clone(),
                to: *to,
            });
        }
        self.decided = None;
        Ok(())
    }

    /// 지금 서버로 보낼 기본 명령. 서버가 이미 알고 있는 것은 다시 내지 않으므로, 달라진 것이 없으면
    /// 비어 있다.
    pub fn commands(&mut self) -> Vec<sim::Order> {
        self.decide();
        let desk = self.decided.as_ref().unwrap_or(&self.desk);
        let mut out = core::mem::take(&mut self.postings);
        for d in desk.divisions.iter().filter(|d| !d.retreating) {
            let Some((path, progress)) = self.marching.get_mut(&d.id) else {
                continue;
            };
            let route = desk.route(d);
            // 자리를 잃었다가 같은 쪽으로 다시 나서는 사단은 걸음을 처음부터 걷는다. 서버는 첫 칸이
            // 같으면 진행도를 이으므로 한 번 세운다.
            let afresh = d.progress == 0 && *progress > 0 && route.first() == path.first();
            if route == *path && !afresh {
                continue;
            }
            if afresh || route.is_empty() {
                out.push(sim::Order::Halt { division: d.id });
            }
            if !route.is_empty() {
                out.push(sim::Order::March {
                    division: d.id,
                    path: route.clone(),
                });
            }
            if afresh || route.first() != path.first() {
                *progress = 0;
            }
            *path = route;
        }
        out
    }

    /// 사단의 소속을 바꾸는 명령 가운데 아직 [`Staff::commands`]로 내지 않은 것. 낸 차례대로다. 일시정지한
    /// 동안에는 쌓여 있으므로, 화면이 다시 접속했을 때 무엇이 걸려 있는지 여기서 안다.
    pub fn postings(&self) -> &[sim::Order] {
        &self.postings
    }

    fn decide(&mut self) {
        if self.decided.is_none() && self.desk.tick.is_some() {
            let mut desk = self.desk.clone();
            desk.decide(&self.map, &mut self.pathfinder, &mut self.pairs);
            self.decided = Some(desk);
        }
    }

    fn latest(&mut self) -> &Desk {
        self.decide();
        self.decided.as_ref().unwrap_or(&self.desk)
    }

    /// 화면이 그릴 조직마다의 계획: 작전의 대상, 담당 구간, 대기의 까닭. 번호 순이고, 해체된 야전군의
    /// 빈자리는 뺀다.
    pub fn armies(&mut self) -> impl Iterator<Item = &Army> {
        self.latest().armies.iter().filter(|a| !a.dissolved)
    }

    /// 화면이 그릴 사단마다의 일: 걷게 하려는 길, 쌓아 둔 목적지, 맡은 자리. 번호 순이다.
    pub fn divisions(&mut self) -> &[Division] {
        &self.latest().divisions
    }

    /// 마지막 뷰까지 따라간 계획. 다음 틱에 할 일은 아직 정하지 않은 것이다. 서버가 작전을 돌린 판과
    /// 틱의 끝에서 견주는 검사가 쓴다.
    pub fn observed(&self) -> (&[Army], &[Division]) {
        (&self.desk.armies, &self.desk.divisions)
    }

    /// 공격이 끊긴 뒤 군단의 문턱까지 회복하기를, 적지를 앞에 두고 기다리는 사단. 번호 순이다.
    ///
    /// 서버는 이 사단에게 길이 남은 것을 모르므로 뷰의 `halt`에 나오지 않는다.
    pub fn resting(&mut self) -> Vec<DivisionId> {
        let desk = self.latest();
        desk.divisions
            .iter()
            .filter(|d| {
                d.assignment == Assignment::Recovering
                    && d.progress == 0
                    && d.next_province().is_some_and(|p| !desk.ours(p))
            })
            .map(|d| d.id)
            .collect()
    }

    /// 계획과 기억을 바이트로 쓴다. [`Staff::load`]로 되읽으면 저장하지 않은 참모와 똑같이 이어
    /// 간다. 아직 [`Staff::commands`]로 내지 않은 명령도 들어 있다.
    pub fn save(&self) -> Vec<u8> {
        crate::codec::save(&self.map, &self.desk, self.decided.as_ref(), &self.postings)
    }

    /// 저장한 것을 되읽는다. 다른 지도나 다른 진영의 것이면 오류다. 되읽은 다음에 뷰를 보이고
    /// 명령을 낸다.
    pub fn load(map: Map, faction: FactionId, bytes: &[u8]) -> Result<Self, DecodeError> {
        let saved = crate::codec::load(&map, faction, bytes)?;
        let mut staff = Self::with(map, saved.desk, saved.decided);
        staff.postings = saved.postings;
        Ok(staff)
    }
}
