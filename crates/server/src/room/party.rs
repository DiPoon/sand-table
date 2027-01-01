//! 한 나라를 여럿이 맡은 방의 일(party-plan.md §4~§7): 함께 앉기를 청하고 받기, 맡은 것 넘기기, 같은 나라의 사람에게만 가는 소식.
//!
//! 누가 무엇을 맡았는지의 표와 그 규칙은 [`crate::crew`]에 있다. 여기는 누가 앉아 있는지를 알고 그 표를 고치는 때와, 고친 것을
//! 누구에게 보내는지를 정한다.

use std::collections::BTreeMap;

use sim::{FactionId, Order};

use super::{ClientId, Room};
use crate::crew::{Handed, NotYours, Place, SeatId};
use crate::message::{
    Charges, ErrorCode, ErrorMessage, HandedOver, JoinRequest, Outgoing, Phase, SeatInfo,
};
use crate::nation::{Asking, Caller, Seat};

/// 한 나라를 함께 맡을 수 있는 사람의 수. 자료의 꼴은 이 수를 모른다.
const MOST_SEATS: usize = 2;
/// 한 나라에서 답을 기다릴 수 있는 청의 수. 주소를 아는 사람이 쏟아부어도 화면을 채우지 못한다.
const MOST_ASKING: usize = 4;

impl Room {
    // ---- 누가 나라의 일을 하는가 ----

    /// 이 자리의 사람이 있는 것으로 치는가: 앉아 있거나, 막 끊겨 돌아오기를 기다리는 중이다. 호스트를 정할 때와 같다.
    fn is_here(&self, seat: &Seat) -> bool {
        let gone = seat.departed.as_ref();
        let soon_back = gone.is_some_and(|d| d.awaited && !d.quit);
        seat.player.is_some() || (self.phase == Phase::Running && soon_back)
    }

    /// 총사령관의 일을 지금 하는 사람: 총사령관이 없는 동안에는 남은 사람 가운데 먼저 앉은 사람이다.
    pub(super) fn acting_commander(&self, faction: FactionId) -> SeatId {
        let nation = &self.nations[faction.index()];
        let commander = nation.crew.commander;
        if self.is_here(&nation.seats[commander.index()]) {
            return commander;
        }
        let seats = nation.seats.iter().enumerate();
        let seated = seats.filter_map(|(i, seat)| Some((seat.player.as_ref()?.order, i)));
        let first = seated.min().map(|(_, i)| SeatId::from_index(i));
        first.unwrap_or(commander)
    }

    /// 누가 무엇을 맡을지 정하고 청에 답하는 일을 지금 하는 사람: 인사참모, 없으면 총사령관의 일을 하는 사람이다.
    pub(super) fn acting_personnel(&self, faction: FactionId) -> SeatId {
        let nation = &self.nations[faction.index()];
        let named = nation.crew.personnel;
        let here = named.filter(|seat| self.is_here(&nation.seats[seat.index()]));
        here.unwrap_or_else(|| self.acting_commander(faction))
    }

    /// 같은 나라의 다른 사람이 맡은 것에 내린 명령인가.
    pub(super) fn is_out_of_charge(&self, place: Place, order: &Order) -> bool {
        let nation = &self.nations[place.faction.index()];
        if nation.seats.len() == 1 {
            return false; // 혼자면 모두 제 것이다
        }
        let head = self.acting_commander(place.faction);
        !nation.crew.allows(place.seat, head, order, &self.state)
    }

    // ---- 함께 앉기 ----

    /// 누가 맡고 있는 나라에 함께 앉기를 청한다. 답이 올 때까지 접속을 열어 둔다.
    pub(super) fn ask(&mut self, faction: FactionId, caller: Caller) {
        let full = self.seat_to_give(faction, &caller.name).is_none();
        let asking = &mut self.nations[faction.index()].asking;
        if full || asking.len() >= MOST_ASKING {
            caller.refuse(ErrorCode::FactionTaken, "nobody else can join the faction");
            return;
        }
        self.requests += 1;
        tracing::info!(name = %caller.name, faction = faction.get(), "asks to lead a faction together");
        asking.push(Asking {
            request: self.requests,
            caller,
        });
    }

    /// `name`이 함께 앉으면 어느 자리인가. 줄 자리가 없으면 `None`이다.
    ///
    /// 이름이 같은 빈자리가 있으면 돌아온 사람이라 언제나 그 자리다. 새로 오는 사람은 대기실에서만 받는다.
    fn seat_to_give(&self, faction: FactionId, name: &str) -> Option<SeatId> {
        let seats = &self.nations[faction.index()].seats;
        let free = |seat: &Seat| seat.player.is_none();
        let own = seats.iter().position(|seat| seat.was_left_by(name));
        let other = || {
            if self.phase != Phase::Lobby {
                return None;
            }
            let fresh = (seats.len() < MOST_SEATS).then_some(seats.len());
            seats.iter().position(free).or(fresh)
        };
        own.or_else(other).map(SeatId::from_index)
    }

    /// 이 나라에 앉던 적이 없는 사람도 함께 앉기를 청할 수 있는가.
    pub(super) fn takes_newcomers(&self, index: usize) -> bool {
        let seats = &self.nations[index].seats;
        let free = seats.len() < MOST_SEATS || seats.iter().any(|s| s.player.is_none());
        self.phase == Phase::Lobby && free
    }

    /// 기다리는 청이 있는데 답할 사람이 다 떠난 나라. 번호 순이다.
    ///
    /// 떠난 사람이 새로고침한 것이면 곧 돌아와 답한다. 그래서 바로 돌려보내지 않는다. 얼마나 기다릴지는 루프가 정하고, 다
    /// 기다렸으면 [`Room::turn_away_unanswered`]를 부른다. 시작한 판에서 막 끊긴 사람은 [`Room::awaited`]가 이미 기다린다.
    /// 어떻게 떠났는지는 보지 않으므로(끊김, 쫓겨남, 느려서 끊김) 빠지는 길이 없다.
    pub fn unanswered(&self) -> Vec<FactionId> {
        let nations = self.nations.iter().enumerate();
        let left = nations.filter(|(_, nation)| !nation.asking.is_empty() && nation.is_deserted());
        left.map(|(index, _)| FactionId::from_index(index))
            .collect()
    }

    /// 답할 사람이 다 떠난 나라에서 기다리던 청을 돌려보낸다. 이제 그 나라에는 청하지 않고 앉을 수 있다.
    pub fn turn_away_unanswered(&mut self, faction: FactionId) {
        let nation = &mut self.nations[faction.index()];
        if !nation.is_deserted() {
            return;
        }
        for asked in nation.asking.drain(..) {
            let why = "nobody is left to answer the request";
            asked.caller.refuse(ErrorCode::JoinRefused, why);
        }
    }

    /// 청에 답한다. 나눠 주는 사람이 아니거나 그 청이 이미 없으면 아무 일도 아니다.
    pub(super) fn answer_join(&mut self, client: ClientId, request: u32, accept: bool) {
        let Some(place) = self.find(client) else {
            return;
        };
        let faction = place.faction;
        let asking = &mut self.nations[faction.index()].asking;
        let Some(at) = asking.iter().position(|a| a.request == request) else {
            return;
        };
        if self.acting_personnel(faction) != place.seat {
            return;
        }
        let Asking { caller, .. } = self.nations[faction.index()].asking.remove(at);
        if !accept {
            caller.refuse(ErrorCode::JoinRefused, "the request was turned down");
            return;
        }
        let Some(seat) = self.seat_to_give(faction, &caller.name) else {
            caller.refuse(ErrorCode::FactionTaken, "nobody else can join the faction");
            return;
        };
        let nation = &mut self.nations[faction.index()];
        if seat.index() == nation.seats.len() {
            if nation.seats.len() == 1 {
                // 이제부터 표를 쓴다. 지금까지는 모두 첫 사람의 것이었다.
                let commander = nation.crew.commander;
                nation.crew.claim_all(&self.state, faction, commander);
            }
            nation.seats.push(Seat::default());
        } else if nation.seats[seat.index()].name != caller.name {
            // 대기실에서 떠난 사람의 자리다. 그 사람이 맡았던 것까지 주지는 않는다.
            self.resign(Place { faction, seat }, place.seat);
            let left = &mut self.nations[faction.index()].seats[seat.index()];
            left.kept = None;
            left.missed.clear();
        }
        self.sit(Place { faction, seat }, caller);
    }

    /// 더 받을 수 없게 된 청을 거절한다. 판이 시작됐을 때 부른다: 돌아온 사람의 것만 남는다.
    pub(super) fn turn_away_late(&mut self) {
        for index in 0..self.nations.len() {
            let faction = FactionId::from_index(index);
            let asking = std::mem::take(&mut self.nations[index].asking);
            for asked in asking {
                if self.nations[index].led
                    || self.seat_to_give(faction, &asked.caller.name).is_none()
                {
                    let why = "the match has started";
                    asked.caller.refuse(ErrorCode::FactionTaken, why);
                } else {
                    self.nations[index].asking.push(asked);
                }
            }
        }
    }

    /// 청하고 기다리던 접속이 끝났다. 청이 있었으면 그 사람을 돌려준다.
    pub(super) fn forget_asking(&mut self, client: ClientId) -> Option<Caller> {
        self.nations.iter_mut().find_map(|nation| {
            let asking = &mut nation.asking;
            let at = asking.iter().position(|a| a.caller.client == client)?;
            Some(asking.remove(at).caller)
        })
    }

    // ---- 넘겨주기 ----

    /// 맡은 것을 같은 나라에 앉아 있는 사람에게 넘긴다. 제 것이거나, 나눠 주는 사람이어야 한다.
    pub(super) fn hand_over(&mut self, client: ClientId, what: &Handed, to: SeatId) {
        let Some(Place { faction, seat: by }) = self.find(client) else {
            return;
        };
        let dealer = self.acting_personnel(faction);
        let nation = &mut self.nations[faction.index()];
        let seated = |seat: &Seat| seat.player.is_some();
        // 혼자면 줄 사람이 없다. 자리를 비운 사람에게 맡기면 그 군단이 선다.
        if self.phase == Phase::Ended || !nation.seats.get(to.index()).is_some_and(seated) {
            return;
        }
        match nation.crew.hand(by, dealer, what, to) {
            Ok(given) => self.tell_given(faction, by, to, given),
            Err(NotYours) => self.send(
                Place { faction, seat: by },
                Outgoing::Error(ErrorMessage {
                    code: ErrorCode::NotYourCharge,
                    message: "only who has it, or who deals it out, can give it".into(),
                    fatal: false,
                }),
            ),
        }
    }

    /// 이 자리가 맡은 것을 모두 `to`에게 옮긴다. `to`가 한 일로 알린다.
    pub(super) fn give_all(&mut self, from: Place, to: SeatId) {
        let Place { faction, seat } = from;
        if seat == to {
            return;
        }
        let crew = &mut self.nations[faction.index()].crew;
        let all = crew.all_of(seat);
        if let Ok(given) = crew.hand(seat, seat, &all, to) {
            self.tell_given(faction, to, to, given);
        }
    }

    /// 넘어간 것을 표에 마저 적고, 그 나라 사람들에게 알린다. 자리를 비운 사람에게는 돌아왔을 때 알린다.
    fn tell_given(
        &mut self,
        faction: FactionId,
        by: SeatId,
        to: SeatId,
        given: BTreeMap<SeatId, Handed>,
    ) {
        if given.is_empty() {
            return;
        }
        let index = faction.index();
        self.nations[index].crew.follow(&self.state, faction);
        self.touch(faction);
        // 표가 먼저 가야 받는 쪽이 누구의 것인지를 안다.
        self.tell_partners();
        for (from, what) in given {
            let news = HandedOver {
                by,
                from,
                to,
                what,
                away: false,
            };
            let giver = &mut self.nations[index].seats[from.index()];
            if giver.player.is_none() {
                giver.missed.push(HandedOver {
                    away: true,
                    ..news.clone()
                });
            }
            for place in self.seated(faction) {
                self.send(place, Outgoing::HandedOver(news.clone()));
            }
        }
    }

    // ---- 대기실에서 나가기와 시작 ----

    /// 대기실에서 스스로 나갔다. 판이 아직 없으므로 자리를 남겨 두지 않는다: 맡은 것은 남은 사람의 것이 되고, 총사령관이었으면 그
    /// 일도 넘어간다.
    pub(super) fn give_up_seat(&mut self, place: Place) {
        let Place { faction, seat } = place;
        let index = faction.index();
        if self.phase != Phase::Lobby || self.nations[index].seats.len() == 1 {
            return;
        }
        if self.nations[index].is_empty() {
            self.nations[index].start_over();
            self.crews_unsaved = true;
            return;
        }
        let next = self.acting_commander(faction);
        self.resign(place, next);
        let nation = &mut self.nations[index];
        nation.seats[seat.index()] = Seat::default();
        while nation.seats.len() > 1 && nation.seats.last().is_some_and(|seat| !seat.used) {
            nation.seats.pop();
        }
        self.touch(faction);
    }

    /// 대기실에서 떠난 사람의 일과 맡은 것이 모두 `next`의 것이 된다.
    fn resign(&mut self, from: Place, next: SeatId) {
        self.give_all(from, next);
        let crew = &mut self.nations[from.faction.index()].crew;
        if crew.commander == from.seat {
            crew.commander = next;
        }
        if crew.personnel == Some(from.seat) {
            crew.personnel = None;
        }
    }

    /// 판을 시작한다. 지금 자리에 없는 사람이 맡았던 것은 나눠 주는 사람의 것이 된다. 시작하자마자 움직일 사람이 없는 군단이 있지
    /// 않게 한다.
    pub(super) fn gather_charges(&mut self) {
        for index in 0..self.nations.len() {
            let faction = FactionId::from_index(index);
            if self.nations[index].seats.len() == 1 || self.nations[index].is_empty() {
                continue;
            }
            let dealer = self.acting_personnel(faction);
            for i in 0..self.nations[index].seats.len() {
                if self.nations[index].seats[i].player.is_none() {
                    let seat = SeatId::from_index(i);
                    self.give_all(Place { faction, seat }, dealer);
                }
            }
        }
    }

    // ---- 같은 나라의 사람에게만 가는 소식 ----

    /// 이 나라에 앉아 있는 사람들의 자리. 번호 순이다.
    pub(super) fn seated(&self, faction: FactionId) -> Vec<Place> {
        let seats = self.nations[faction.index()].seats.iter().enumerate();
        let seated = seats.filter(|(_, seat)| seat.player.is_some());
        let place = |(i, _)| Place {
            faction,
            seat: SeatId::from_index(i),
        };
        seated.map(place).collect()
    }

    /// 이 나라의 표나 자리가 달라졌다. 다음 [`Room::tell_partners`]가 알린다.
    pub(super) fn touch(&mut self, faction: FactionId) {
        let nation = &mut self.nations[faction.index()];
        // 혼자 맡은 나라에는 표가 없다. 둘이던 나라가 혼자가 된 것은 한 번 알린다.
        if nation.seats.len() > 1 || nation.version > 0 {
            nation.version += 1;
            self.crews_unsaved = true;
        }
    }

    /// 표를 이번 틱의 상태에 맞춘다. 혼자 맡은 나라에는 표가 없다.
    pub(super) fn follow_crews(&mut self) {
        for index in 0..self.nations.len() {
            let faction = FactionId::from_index(index);
            let nation = &mut self.nations[index];
            if nation.seats.len() > 1 && nation.crew.follow(&self.state, faction) {
                self.touch(faction);
            }
        }
    }

    /// 지금의 표를 아직 듣지 못한 사람에게 보내고, 나눠 주는 사람에게는 기다리는 청을 보낸다. 달라지지 않았으면 아무것도 보내지
    /// 않는다.
    pub(super) fn tell_partners(&mut self) {
        for index in 0..self.nations.len() {
            let faction = FactionId::from_index(index);
            let version = self.nations[index].version;
            let dealer = self.acting_personnel(faction);
            for place in self.seated(faction) {
                let asking: Vec<_> = if place.seat == dealer {
                    let asking = self.nations[index].asking.iter();
                    asking.map(Asking::message).collect()
                } else {
                    Vec::new()
                };
                let Some(player) = self.player_mut(place) else {
                    continue; // 앞의 것을 보내다가 끊겼다
                };
                let news = std::mem::replace(&mut player.told, version) != version;
                let asked = player.asked != asking;
                player.asked.clone_from(&asking);
                if news {
                    self.send(place, Outgoing::Charges(self.charges(faction)));
                }
                if asked {
                    self.send(place, Outgoing::JoinRequests(asking));
                }
            }
        }
    }

    /// 새로 앉은 사람이 그 나라를 함께 맡은 사람들에 대해 알아야 하는 것. 첫 스냅샷보다 먼저 보낸다.
    pub(super) fn introduce_partners(&mut self, place: Place) {
        let nation = &self.nations[place.faction.index()];
        let version = nation.version;
        if nation.seats.len() > 1 {
            let others = nation.seats.iter().enumerate();
            let others = others.map(|(i, seat)| (SeatId::from_index(i), seat));
            let others = others.filter(|&(seat, _)| seat != place.seat);
            let plans = others.filter_map(|(seat, other)| {
                let plans = other.kept.as_ref()?.plans.clone();
                Some(Outgoing::PartnerPlans { seat, plans })
            });
            let plans: Vec<_> = plans.collect();
            self.send(place, Outgoing::Charges(self.charges(place.faction)));
            for plans in plans {
                self.send(place, plans);
            }
        }
        if let Some(player) = self.player_mut(place) {
            player.told = version;
            player.asked.clear(); // 새 `Welcome`을 받은 화면은 앞에 들은 것을 잊는다
        }
    }

    /// 자리를 비운 동안 넘어간 것을 알린다.
    pub(super) fn tell_missed(&mut self, place: Place) {
        let seat = &mut self.nations[place.faction.index()].seats[place.seat.index()];
        for news in std::mem::take(&mut seat.missed) {
            self.send(place, Outgoing::HandedOver(news));
        }
    }

    fn charges(&self, faction: FactionId) -> Charges {
        let nation = &self.nations[faction.index()];
        let crew = &nation.crew;
        debug_assert!(crew.fits(&self.state, faction), "{crew:?}");
        let seats = nation.seats.iter().enumerate();
        let info = |(i, seat): (usize, &Seat)| SeatInfo {
            seat: SeatId::from_index(i),
            name: seat.name.clone(),
            present: seat.player.is_some(),
        };
        Charges {
            tick: self.state.tick,
            seats: seats.filter(|(_, seat)| seat.used).map(info).collect(),
            commander: crew.commander,
            personnel: crew.personnel,
            acting_commander: self.acting_commander(faction),
            acting_personnel: self.acting_personnel(faction),
            works: crew.works,
            corps: crew.corps().collect(),
            divisions: crew.divisions().collect(),
            pending_commands: self.pending(faction),
        }
    }

    /// 누가 무엇을 맡았는지를 판의 디렉토리에 적는다. 기다리지 않는다.
    pub(super) fn save_crews(&mut self) {
        if !std::mem::take(&mut self.crews_unsaved) {
            return;
        }
        if let Some(shelf) = &self.shelf {
            let record = |nation: &crate::nation::Nation| {
                let names = nation.seats.iter().map(|seat| seat.name.clone());
                nation.crew.record(names.collect())
            };
            shelf.put_crews(&self.nations.iter().map(record).collect::<Vec<_>>());
        }
    }
}

impl Asking {
    fn message(&self) -> JoinRequest {
        JoinRequest {
            request: self.request,
            name: self.caller.name.clone(),
        }
    }
}
