//! 두 뷰의 차이(protocol.md §5).

use alloc::vec::Vec;
use core::cmp::Ordering;

use sim::{ArmyId, Death, DivisionId, ProvinceId, Send, SendId};

use crate::view::{ArmyView, DivisionView, FactionView, OwnDetails, ProvinceView, RailView, View};

/// 한 틱의 뷰를 다음 틱의 뷰로 바꾸는 차이.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delta {
    /// 다음 틱.
    pub tick: u64,
    /// 값이 바뀐 프로빈스. 레코드를 통째로 싣는다. 재고만 바뀐 것은 `stocked`에 있다. 프로빈스 번호 순.
    pub provinces: Vec<ProvinceUpdate>,
    /// 재고만 바뀐 자기 프로빈스. 프로빈스 번호 순.
    pub stocked: Vec<Stocked>,
    /// 새로 보이거나 값이 바뀐 철도. `(a, b)` 순. 보이지 않게 된 것은 [`RailView::gone`]이다.
    pub rails: Vec<RailView>,
    /// 새로 보이거나 값이 바뀐 사단. 레코드를 통째로 싣는다. 진행도만 바뀐 것은 `walked`에 있다. 사단 번호 순.
    pub divisions: Vec<DivisionView>,
    /// 진행도만 바뀐 자기 사단. 걷는 사단은 대부분의 틱에 이것이다. 사단 번호 순.
    pub walked: Vec<Walked>,
    /// 뷰에서 사라진 사단. 사단 번호 순.
    pub removed: Vec<Removed>,
    /// 새로 보이거나 값이 바뀐 군. 레코드를 통째로 싣는다. 군 번호 순.
    pub armies: Vec<ArmyView>,
    /// 해체된 군. 번호 순. 같은 틱에 그 번호로 새 군이 생겼으면 여기에 없고 `armies`에 있다.
    pub dissolved: Vec<ArmyId>,
    /// 자기 진영의 경제 장부. 바뀐 틱에만 있고, 있으면 통째로 바꾼다. 없으면 "그대로"다.
    pub faction: Option<FactionView>,
    /// 새로 걸렸거나 값이 바뀐 자기 보내기. 번호 순.
    pub sends: Vec<SendUpdate>,
    /// 목록에서 빠진 자기 보내기: 다 옮겼거나 거뒀다. 번호 순.
    pub finished_sends: Vec<SendId>,
    /// 진영마다 지금 가진 생산 시설의 생산량 합. 바뀐 틱에만 있다.
    pub scores: Option<Vec<i64>>,
}

/// 보내기 하나의 새 값. 길은 바뀌지 않으므로 처음 보일 때만 싣는다: 틱마다 수백 개가 바뀐다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendUpdate {
    /// 보내기.
    pub id: SendId,
    /// 새로 걸린 것이면 그 길.
    pub path: Option<Vec<ProvinceId>>,
    /// 아직 보내지 않은 양.
    pub left: i64,
    /// 지난 틱에 옮긴 양.
    pub moved: i64,
    /// 그 가운데 바다에서 잃은 양.
    pub lost: i64,
}

/// 프로빈스 하나의 새 값.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProvinceUpdate {
    /// 프로빈스.
    pub id: ProvinceId,
    /// 새 값.
    pub view: ProvinceView,
}

/// 재고만 바뀐 자기 프로빈스. 틱마다 수백 개라 레코드 대신 숫자 둘로 싣는다.
///
/// 와이어의 수가 `u32`라 재고도 그렇다. 넘는 값은 [`ProvinceUpdate`]로 싣는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stocked {
    /// 프로빈스.
    pub id: ProvinceId,
    /// 새 재고(1,000분의 1 단위).
    pub stock: u32,
}

/// 진행도만 바뀐 자기 사단. 이름과 길이 그대로이므로 숫자 둘로 싣는다.
///
/// 와이어의 수가 `u32`라 진행도도 그렇다. 넘는 값은 레코드로 싣는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Walked {
    /// 사단.
    pub division: DivisionId,
    /// 새 진행도.
    pub progress: u32,
}

/// 뷰에서 사라진 사단.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Removed {
    /// 사단.
    pub division: DivisionId,
    /// 왜 사라졌는가.
    pub reason: RemoveReason,
}

/// 사단이 뷰에서 사라진 이유. 와이어의 `RemoveReason`과 같다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoveReason {
    /// 소멸했고, 보는 쪽이 그 순간을 볼 수 있었다. 자기 사단은 늘 이것이다.
    Destroyed,
    /// 시야에서 벗어났다. 그 뒤의 생사는 알 수 없다.
    OutOfSight,
}

impl Delta {
    /// `previous`에서 `current`로 가는 차이. `deaths`는 그 사이의 틱에 소멸한 사단이다
    /// ([`sim::StepResult::deaths`], 사단 번호 순).
    ///
    /// 두 뷰의 사단 목록은 모두 번호 순이므로, 두 목록을 앞에서부터 함께 훑어 한 번에
    /// 비교한다(병합 정렬의 병합과 같은 방식).
    pub fn between(previous: &View, current: &View, deaths: &[Death]) -> Delta {
        let mut provinces = Vec::new();
        let mut stocked = Vec::new();
        for (index, (now, before)) in current
            .provinces
            .iter()
            .zip(&previous.provinces)
            .enumerate()
        {
            if now == before {
                continue;
            }
            let id = ProvinceId::from_index(index);
            match only_stock(before, now) {
                Some(stock) => stocked.push(Stocked { id, stock }),
                None => provinces.push(ProvinceUpdate { id, view: *now }),
            }
        }

        let rails = current
            .rails
            .iter()
            .filter(|rail| {
                previous
                    .rails
                    .binary_search_by_key(&(rail.a, rail.b), |r| (r.a, r.b))
                    .map_or(true, |i| previous.rails[i] != **rail)
            })
            .copied();
        // 보이던 것이 사라졌다: 짓다 만 철도의 한쪽 끝을 잃었다.
        let hidden = previous.rails.iter().filter(|rail| {
            let key = (rail.a, rail.b);
            let found = current.rails.binary_search_by_key(&key, |r| (r.a, r.b));
            found.is_err()
        });
        let mut rails: Vec<RailView> = rails
            .chain(hidden.map(|rail| RailView::gone(rail.a, rail.b)))
            .collect();
        rails.sort_unstable_by_key(|rail| (rail.a, rail.b));

        let mut divisions = Vec::new();
        let mut walked = Vec::new();
        let mut removed = Vec::new();
        let (old, new) = (&previous.divisions, &current.divisions);
        // i는 앞 뷰, j는 뒤 뷰에서 다음에 볼 칸이다. 둘 중 번호가 작은 쪽을 먼저 다룬다.
        let (mut i, mut j) = (0, 0);
        while i < old.len() || j < new.len() {
            let order = match (old.get(i), new.get(j)) {
                (Some(a), Some(b)) => a.id.cmp(&b.id),
                (Some(_), None) => Ordering::Less,
                (None, _) => Ordering::Greater,
            };
            match order {
                // 앞 뷰에만 있다: 사라졌다.
                Ordering::Less => {
                    removed.push(Removed {
                        division: old[i].id,
                        reason: removal_reason(&old[i], current, deaths),
                    });
                    i += 1;
                }
                // 뒤 뷰에만 있다: 새로 보인다.
                Ordering::Greater => {
                    divisions.push(new[j].clone());
                    j += 1;
                }
                // 둘 다 있다: 바뀌었으면 싣는다.
                Ordering::Equal => {
                    if old[i] != new[j] {
                        match only_progress(&old[i], &new[j]) {
                            Some(progress) => walked.push(Walked {
                                division: new[j].id,
                                progress,
                            }),
                            None => divisions.push(new[j].clone()),
                        }
                    }
                    i += 1;
                    j += 1;
                }
            }
        }
        let armies = current
            .armies
            .iter()
            .filter(|army| {
                previous
                    .armies
                    .binary_search_by_key(&army.id, |a| a.id)
                    .map_or(true, |i| previous.armies[i] != **army)
            })
            .cloned()
            .collect();
        let find = |id| current.armies.binary_search_by_key(&id, |a| a.id);
        let dissolved = previous.armies.iter().map(|a| a.id);
        let dissolved = dissolved.filter(|&id| find(id).is_err()).collect();
        let (sends, finished_sends) = sends_between(&previous.sends, &current.sends);
        let faction = (current.faction != previous.faction).then(|| current.faction.clone());
        let scores = (current.scores != previous.scores).then(|| current.scores.clone());
        Delta {
            scores,
            tick: current.tick,
            provinces,
            stocked,
            rails,
            divisions,
            walked,
            removed,
            armies,
            dissolved,
            faction,
            sends,
            finished_sends,
        }
    }
}

/// 자기 칸이고 재고 말고는 그대로면 새 재고. 재고가 `u32`를 넘으면 `None`이다.
fn only_stock(before: &ProvinceView, now: &ProvinceView) -> Option<u32> {
    let stock = now.own?.stock;
    // 앞의 값에 새 재고만 넣어 본다. 그래도 다르면 다른 것도 바뀌었다.
    let mut expected = *before;
    expected.own.as_mut()?.stock = stock;
    if expected != *now {
        return None;
    }
    u32::try_from(stock).ok()
}

/// 자기 사단이고 진행도 말고는 그대로면 새 진행도. 진행도가 `u32`를 넘으면 `None`이다.
///
/// `only_stock`처럼 앞의 값을 베껴 견주면 이름과 길까지 틱마다 베끼게 되므로, 필드를 하나씩 견준다.
/// `..` 없이 풀어 써서, 새 필드를 견주지 않고 지나가면 컴파일러가 알려 준다.
fn only_progress(before: &DivisionView, now: &DivisionView) -> Option<u32> {
    let DivisionView {
        id,
        faction,
        unit_type,
        name,
        province,
        strength,
        org,
        retreating,
        own,
    } = now;
    // 남의 사단에는 진행도가 없다.
    let (Some(own), Some(own_before)) = (own, &before.own) else {
        return None;
    };
    let OwnDetails {
        path,
        progress,
        received,
        army,
        halt,
        entered_from,
        raided,
    } = own;
    let same = *id == before.id
        && *faction == before.faction
        && *unit_type == before.unit_type
        && *name == before.name
        && *province == before.province
        && *strength == before.strength
        && *org == before.org
        && *retreating == before.retreating
        && *path == own_before.path
        && *received == own_before.received
        && *army == own_before.army
        && *halt == own_before.halt
        && *entered_from == own_before.entered_from
        && *raided == own_before.raided;
    if !same {
        return None;
    }
    u32::try_from(*progress).ok()
}

/// 보내기의 차이. 두 목록은 번호 순이고, 번호는 다시 쓰지 않으므로 새것은 늘 뒤에 있다.
fn sends_between(old: &[Send], new: &[Send]) -> (Vec<SendUpdate>, Vec<SendId>) {
    let find = |list: &[Send], id| list.binary_search_by_key(&id, |s| s.id).ok();
    let updates = new.iter().filter_map(|send| {
        let known = find(old, send.id).map(|at| &old[at]);
        let changed = known.is_none_or(|k| k != send);
        changed.then(|| SendUpdate {
            id: send.id,
            path: known.is_none().then(|| send.path.clone()),
            left: send.left,
            moved: send.moved,
            lost: send.lost,
        })
    });
    let finished = old.iter().map(|s| s.id);
    let finished = finished.filter(|&id| find(new, id).is_none());
    (updates.collect(), finished.collect())
}

/// 뷰에서 사라진 사단을 어떻게 알릴지 정한다.
///
/// 보는 쪽이 볼 수 없던 죽음은 드러내지 않는다. 마지막으로 본 곳이 아니라 **죽은 곳**이
/// 시야 안인지를 본다. 같은 틱에 시야 밖으로 나간 뒤 죽을 수 있기 때문이다.
fn removal_reason(old: &DivisionView, current: &View, deaths: &[Death]) -> RemoveReason {
    let death = deaths
        .binary_search_by_key(&old.id, |d| d.division)
        .ok()
        .map(|index| deaths[index]);
    match death {
        Some(death) if old.own.is_some() || current.provinces[death.location.index()].visible => {
            RemoveReason::Destroyed
        }
        _ => RemoveReason::OutOfSight,
    }
}

impl Delta {
    /// 이 델타를 `view`에 적용할 수 있는가: 프로빈스 번호가 모두 뷰 안에 있고, 숫자만 실린 사단과
    /// 프로빈스는 이미 자기 것으로 보이던 것이다.
    ///
    /// 서버가 만든 델타는 늘 그렇다. 와이어에서 받은 델타는 [`View::apply`] 전에 이것으로
    /// 확인한다. 범위 밖의 번호로 적용하면 멈추고, 모르는 것의 숫자는 얹을 곳이 없기 때문이다.
    pub fn fits(&self, view: &View) -> bool {
        let known = |id: ProvinceId| view.provinces.get(id.index());
        self.provinces.iter().all(|p| known(p.id).is_some())
            && self
                .stocked
                .iter()
                .all(|s| known(s.id).is_some_and(|p| p.own.is_some()))
            && self
                .walked
                .iter()
                .all(|w| view.division(w.division).is_some_and(|d| d.own.is_some()))
    }
}

impl View {
    /// 델타를 적용해 다음 틱의 뷰로 바꾼다. 클라이언트가 서버를 따라가는 방법이다.
    ///
    /// 프로빈스 번호가 뷰 밖이면 멈춘다. 와이어에서 받은 델타는 먼저 [`Delta::fits`]로 본다.
    pub fn apply(&mut self, delta: &Delta) {
        self.tick = delta.tick;
        for update in &delta.provinces {
            self.provinces[update.id.index()] = update.view;
        }
        for new in &delta.stocked {
            if let Some(own) = &mut self.provinces[new.id.index()].own {
                own.stock = i64::from(new.stock);
            }
        }
        for new in &delta.rails {
            let at = self
                .rails
                .binary_search_by_key(&(new.a, new.b), |r| (r.a, r.b));
            match at {
                Ok(index) if new.is_gone() => drop(self.rails.remove(index)),
                Ok(index) => self.rails[index] = *new,
                Err(_) if new.is_gone() => {}
                Err(index) => self.rails.insert(index, *new),
            }
        }
        self.divisions
            .retain(|d| !delta.removed.iter().any(|r| r.division == d.id));
        for new in &delta.divisions {
            // 번호 순을 지키며 넣는다. 이미 있으면 바꾸고, 없으면 그 자리에 끼운다.
            match self.divisions.binary_search_by_key(&new.id, |d| d.id) {
                Ok(index) => self.divisions[index] = new.clone(),
                Err(index) => self.divisions.insert(index, new.clone()),
            }
        }
        for new in &delta.walked {
            let found = self
                .divisions
                .binary_search_by_key(&new.division, |d| d.id)
                .ok();
            if let Some(own) = found.and_then(|index| self.divisions[index].own.as_mut()) {
                own.progress = i64::from(new.progress);
            }
        }
        self.armies
            .retain(|a| delta.dissolved.binary_search(&a.id).is_err());
        for new in &delta.armies {
            match self.armies.binary_search_by_key(&new.id, |a| a.id) {
                Ok(index) => self.armies[index] = new.clone(),
                Err(index) => self.armies.insert(index, new.clone()),
            }
        }
        if let Some(faction) = &delta.faction {
            self.faction = faction.clone();
        }
        self.sends
            .retain(|s| delta.finished_sends.binary_search(&s.id).is_err());
        for new in &delta.sends {
            match self.sends.binary_search_by_key(&new.id, |s| s.id) {
                Ok(index) => {
                    let send = &mut self.sends[index];
                    (send.left, send.moved, send.lost) = (new.left, new.moved, new.lost);
                }
                // 길이 없으면 처음 보는 것이 아닌데 모르는 번호다. 서버가 만든 델타에는 없다.
                Err(index) => {
                    if let Some(path) = &new.path {
                        self.sends.insert(
                            index,
                            Send {
                                id: new.id,
                                path: path.clone(),
                                left: new.left,
                                moved: new.moved,
                                lost: new.lost,
                            },
                        );
                    }
                }
            }
        }
        if let Some(scores) = &delta.scores {
            self.scores.clone_from(scores);
        }
    }
}
