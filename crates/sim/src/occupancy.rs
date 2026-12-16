//! 프로빈스마다 진영별로 후퇴 중이 아닌 사단이 몇 있는가.
//!
//! "그 프로빈스에 적이 있는가"는 점령과 후퇴가 묻는다. 매번 사단 전체를 훑지
//! 않도록 틱의 처음에 한 번 세고, 사단이 움직이거나 소멸하거나 후퇴를 시작할 때마다
//! 고친다. 상태에 저장하지 않는 파생 값이다(state.md §4).

use alloc::vec;
use alloc::vec::Vec;

use crate::id::{FactionId, ProvinceId};
use crate::state::{Division, State};

/// 프로빈스 × 진영의 사단 수.
pub(crate) struct Occupancy {
    factions: usize,
    /// `[프로빈스 × 진영 수 + 진영의 칸 번호]`의 사단 수.
    by_faction: Vec<i32>,
    /// 프로빈스마다 모든 진영의 사단 수.
    total: Vec<i32>,
}

impl Occupancy {
    /// 비어 있는 표를 만든다.
    pub(crate) fn new(provinces: usize, factions: usize) -> Self {
        Self {
            factions,
            by_faction: vec![0; provinces * factions],
            total: vec![0; provinces],
        }
    }

    /// 상태에서 처음부터 다시 센다.
    pub(crate) fn recount(&mut self, state: &State) {
        self.by_faction.fill(0);
        self.total.fill(0);
        for d in &state.divisions {
            if d.is_alive() && !d.retreating {
                self.enter(d.location, d.faction);
            }
        }
    }

    /// 사단 하나가 프로빈스에 들어왔다.
    pub(crate) fn enter(&mut self, province: ProvinceId, faction: FactionId) {
        self.add(province, faction, 1);
    }

    /// 사단 하나가 프로빈스를 떠났다(이동, 소멸, 후퇴 시작).
    pub(crate) fn leave(&mut self, province: ProvinceId, faction: FactionId) {
        self.add(province, faction, -1);
    }

    fn add(&mut self, province: ProvinceId, faction: FactionId, delta: i32) {
        let p = province.index();
        self.by_faction[p * self.factions + faction.index()] += delta;
        self.total[p] += delta;
    }

    /// 프로빈스에 `faction`과 적대인 사단(후퇴 중이 아닌)이 있는가.
    ///
    /// 서로 다른 진영은 모두 적대이므로(rules.md), 다른 진영의 사단이 하나라도 있으면 참이다.
    pub(crate) fn hostile_to(&self, province: ProvinceId, faction: FactionId) -> bool {
        let p = province.index();
        self.total[p] - self.by_faction[p * self.factions + faction.index()] > 0
    }

    /// 프로빈스에 `faction`의 사단(후퇴 중이 아닌)이 있는가.
    pub(crate) fn present(&self, province: ProvinceId, faction: FactionId) -> bool {
        self.by_faction[province.index() * self.factions + faction.index()] > 0
    }

    /// 사단을 소멸시킨다: 병력을 0으로 하고, 셈에서 뺀다.
    ///
    /// 후퇴 중인 사단은 처음부터 세지 않았으므로 빼지 않는다. 목록에서 실제로 빼는 일은
    /// 틱이 끝날 때 한꺼번에 한다(사단의 칸 번호가 틱 안에서 바뀌지 않게).
    pub(crate) fn kill(&mut self, division: &mut Division) {
        if !division.retreating {
            self.leave(division.location, division.faction);
        }
        division.strength = 0;
    }
}
