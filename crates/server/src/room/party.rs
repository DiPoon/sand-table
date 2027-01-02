//! 한 나라를 여럿이 맡은 방의 일(party-plan.md §4~§7): 함께 앉기를 청하고 받기, 맡은 것 넘기기, 같은 나라의 사람에게만 가는 소식.
//!
//! 누가 무엇을 맡았는지의 표와 그 규칙은 [`crate::crew`]에 있다. 여기는 누가 앉아 있는지를 알고 그 표를 고치는 때와, 고친 것을
//! 누구에게 보내는지를 정한다.

use std::collections::BTreeMap;
use std::sync::Arc;

use sim::{FactionId, Order};

use super::{ClientId, Room};
use crate::crew::{Crew, Handed, NotYours, Place, SeatId};
use crate::message::{
    Charges, ErrorCode, ErrorMessage, HandedOver, JoinRequest, Outgoing, Phase, SeatInfo,
};
use crate::nation::{Asking, Caller, Nation, Seat, Turn, Unread};
use crate::shelf::File;

/// 한 나라를 함께 맡을 수 있는 사람의 수. 군단 단위로 나눠 맡으므로 그보다 많으면 맡을 것이 모자란다. 자료의 꼴은 이 수를 모른다.
const MOST_SEATS: usize = 5;
/// 사람이 이만큼인 나라는 한 사람이 끊겨도 판을 멈추지 않는다.
const ENOUGH_TO_CARRY_ON: usize = 3;
/// 한 나라에서 답을 기다릴 수 있는 청의 수. 주소를 아는 사람이 쏟아부어도 화면을 채우지 못한다.
const MOST_ASKING: usize = 4;

impl Room {
    // ---- 누가 나라의 일을 하는가 ----

    /// 이 자리의 사람이 있는 것으로 치는가: 앉아 있거나, 막 끊겨 돌아오기를 기다리는 중이다. 호스트를 정할 때와 같다.
    fn is_here(&self, seat: &Seat) -> bool {
        seat.player.is_some() || (self.phase == Phase::Running && seat.is_soon_back())
    }

    /// 총사령관의 일을 지금 하는 사람: 총사령관이 없는 동안에는 남은 사람 가운데 먼저 앉은 사람이다.
    pub(super) fn acting_commander(&self, faction: FactionId) -> SeatId {
        let nation = &self.nations[faction.index()];
        let commander = nation.crew.commander;
        let seat = nation.seats.get(commander.index());
        if seat.is_some_and(|seat| self.is_here(seat)) {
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
        let here = named.filter(|seat| {
            let seat = nation.seats.get(seat.index());
            seat.is_some_and(|seat| self.is_here(seat))
        });
        here.unwrap_or_else(|| self.acting_commander(faction))
    }

    /// 한 사람이 끊겨도 멈추지 않고 이어 가는 나라인가: 끊긴 사람까지 셋 이상이고, 그 가운데 누가 앉아서 듣고 있다.
    ///
    /// 스스로 나갔거나 내보낸 사람은 세지 않는다. 그래서 셋이던 나라가 둘이 되면 둘의 규칙으로 돌아간다.
    pub(super) fn carries_on(&self, faction: FactionId) -> bool {
        let seats = &self.nations[faction.index()].seats;
        let stays = |seat: &&Seat| {
            let lost = seat.departed.as_ref().is_some_and(|gone| !gone.quit);
            seat.player.is_some() || lost
        };
        let hears = |seat: &Seat| seat.player.as_ref().is_some_and(|player| !player.quiet);
        seats.iter().filter(stays).count() >= ENOUGH_TO_CARRY_ON && seats.iter().any(hears)
    }

    /// 여럿이 맡은 나라에서 막 한 사람이 스스로 나갔다. 남은 사람이 모두 끊긴 사람이면, 끊겼을 때 멈추지 않은 판을 이제 멈춘다.
    pub(super) fn lose_the_last(&mut self, faction: FactionId) {
        let hears = |place: &Place| {
            let player = self.seat_at(*place).player.as_ref();
            player.is_some_and(|player| !player.quiet)
        };
        let back_soon = self.nations[faction.index()]
            .seats
            .iter()
            .any(Seat::is_soon_back);
        if self.seated(faction).iter().any(hears) || back_soon {
            return; // 막 끊긴 사람은 돌아오지 않으면 그때 멈춘다
        }
        let missing = self.seats().find(|(place, seat)| {
            let lost = seat.departed.as_ref().is_some_and(|gone| !gone.quit);
            place.faction == faction && (seat.player.is_some() || lost)
        });
        if let Some((place, _)) = missing {
            self.lose(place);
        }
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
        let Nation {
            asking, declined, ..
        } = &mut self.nations[faction.index()];
        // 지휘하는 사람을 거듭 부르지 못하게 한다. 이름을 바꾸면 지나가므로, 막는 것이 아니라 줄이는 것이다.
        if declined.iter().any(|(_, name)| *name == caller.name) {
            let why = "the request was turned down a moment ago";
            caller.refuse(ErrorCode::JoinRefused, why);
            return;
        }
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
        // 기다린다던 사람이 이 사람일 수 있다. 다른 사람이면 곧 다시 말한다.
        self.set_newcomer(false);
    }

    /// `name`이 함께 앉으면 어느 자리인가. 줄 자리가 없으면 `None`이다.
    ///
    /// 이름이 같은 빈자리가 있으면 돌아온 사람이라 언제나 그 자리다. 새로 오는 사람의 것은 [`Room::free_seat`]이다.
    fn seat_to_give(&self, faction: FactionId, name: &str) -> Option<SeatId> {
        let seats = self.nations[faction.index()].seats.iter();
        let own = seats.enumerate().find(|(_, s)| s.was_left_by(name));
        own.map(|(i, _)| SeatId::from_index(i))
            .or_else(|| self.free_seat(faction))
    }

    /// 이 나라에 앉던 적이 없는 사람에게 줄 자리. 없으면 `None`이고, 그때는 청할 수도 없다.
    ///
    /// 아무의 것도 아닌 자리와 스스로 나간 사람의 자리가 먼저다. 자리가 다 찼을 때만 끊긴 사람의 것을 준다. 흐르는 판에서는 누구의
    /// 것이든 맡은 것이 없는 자리만 준다: 맡은 것이 있으면 그 사람의 군단과 계획이 거기 남아 있다. 막 끊긴 사람은 새로고침한 것일 수 있어, 기다리는 동안([`Room::awaited`])에는 그 자리도 주지 않는다. 끝난
    /// 판과 진 나라에는 새로 앉을 까닭이 없고, 대전은 나라마다 한 사람이다.
    pub(super) fn free_seat(&self, faction: FactionId) -> Option<SeatId> {
        let nation = &self.nations[faction.index()];
        let defeated = self.state.factions[faction.index()].defeat.is_some();
        if self.phase == Phase::Ended || defeated || self.versus {
            return None;
        }
        let left = |(i, seat): &(usize, &Seat)| {
            let holds = || !nation.crew.all_of(SeatId::from_index(*i)).is_empty();
            let given_up = self.phase == Phase::Lobby || (!seat.is_soon_back() && !holds());
            seat.player.is_none() && given_up
        };
        let left: Vec<_> = nation.seats.iter().enumerate().filter(left).collect();
        let nobodys = left.iter().find(|(_, seat)| !seat.used || seat.quit);
        let fresh = (nation.seats.len() < MOST_SEATS).then_some(nation.seats.len());
        let old = nobodys.map(|&(i, _)| i).or(fresh);
        old.or_else(|| left.first().map(|&(i, _)| i))
            .map(SeatId::from_index)
    }

    /// 거절당한 청의 번호. 그 사람은 한동안 다시 청하지 못한다. 얼마나인지는 루프가 정하고, 다 지났으면 [`Room::forgive`]를 부른다.
    pub fn declined(&self) -> Vec<u32> {
        let declined = self.nations.iter().flat_map(|nation| &nation.declined);
        declined.map(|&(request, _)| request).collect()
    }

    /// 이 청을 거절당한 사람이 다시 청할 수 있다.
    pub fn forgive(&mut self, request: u32) {
        for nation in &mut self.nations {
            nation.declined.retain(|&(declined, _)| declined != request);
        }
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
        let Some(nation) = self.nations.get_mut(faction.index()) else {
            return; // 그사이에 지도가 바뀌었다
        };
        if !nation.is_deserted() {
            return;
        }
        nation.turn_everyone_away();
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
            if self.phase == Phase::Running {
                let declined = &mut self.nations[faction.index()].declined;
                declined.push((request, caller.name.clone()));
            }
            caller.refuse(ErrorCode::JoinRefused, "the request was turned down");
            return;
        }
        let Some(seat) = self.seat_to_give(faction, &caller.name) else {
            caller.refuse(ErrorCode::FactionTaken, "nobody else can join the faction");
            return;
        };
        let mut forgotten = false;
        let nation = &mut self.nations[faction.index()];
        if seat.index() == nation.seats.len() {
            if nation.seats.len() == 1 {
                // 이제부터 표를 쓴다. 지금까지는 모두 첫 사람의 것이었다.
                let commander = nation.crew.commander;
                nation.crew.claim_all(&self.state, faction, commander);
            }
            nation.seats.push(Seat::default());
            // 서버가 대기실에서 꺼졌으면 그때 둘째였던 사람의 것이 디스크에 남아 있다.
            self.forget_plans(Place { faction, seat });
        } else if nation.seats[seat.index()].name != caller.name {
            // 떠난 사람의 자리다. 그 사람이 맡았던 것까지 주지는 않는다.
            self.resign(Place { faction, seat }, place.seat);
            forgotten = self.forget_plans(Place { faction, seat });
        }
        self.sit(Place { faction, seat }, caller);
        if forgotten {
            self.tell_forgotten(Place { faction, seat });
        }
    }

    /// 이제 줄 자리가 없는 청을 거절한다. 자리가 찼거나, 판이 시작되거나 끝났거나, 나라가 졌을 때 부른다.
    pub(super) fn turn_away_late(&mut self, faction: FactionId) {
        let index = faction.index();
        let asking = std::mem::take(&mut self.nations[index].asking);
        for asked in asking {
            let full = self.seat_to_give(faction, &asked.caller.name).is_none();
            // 컴퓨터가 맡은 나라에는 거기 앉던 사람도 돌아가지 못한다.
            if full || self.nations[index].led {
                let why = "nobody else can join the faction any more";
                asked.caller.refuse(ErrorCode::FactionTaken, why);
            } else {
                self.nations[index].asking.push(asked);
            }
        }
    }

    /// 이 자리의 사람이 맡긴 계획을 디스크의 것까지 잊는다. 맡긴 것이 있었으면 참이고, 그때는 같은 나라 사람에게
    /// [`Room::tell_forgotten`]으로 알려야 한다.
    fn forget_plans(&mut self, place: Place) -> bool {
        if let Some(shelf) = &self.shelf {
            shelf.remove(File::Plans(place));
        }
        let seat = self.seat_mut(place);
        seat.unread.clear();
        seat.kept.take().is_some()
    }

    /// 이 자리의 계획을 잊었다고 같은 나라 사람에게 알린다. 빈 계획을 보내는 것이 비우라는 뜻이다.
    ///
    /// 새 표가 먼저 가야 한다. 넘어간 군단의 작전은 받은 사람의 참모가 그 표를 볼 때 이 계획에서 옮겨 간다.
    fn tell_forgotten(&mut self, place: Place) {
        self.tell_partners();
        for partner in self.seated(place.faction) {
            if partner != place {
                let (seat, plans) = (place.seat, Arc::new([]));
                self.send(partner, Outgoing::PartnerPlans { seat, plans });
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
        let mut all = Vec::new();
        for (from, what) in given {
            let news = HandedOver {
                by,
                from,
                to,
                what,
                away: false,
            };
            let giver = self.nations[index].seats.get_mut(from.index());
            if let Some(giver) = giver.filter(|giver| giver.player.is_none()) {
                giver.missed.push(HandedOver {
                    away: true,
                    ..news.clone()
                });
            }
            self.set_aside(faction, &news);
            all.push(news);
        }
        // 표가 먼저 가야 받는 쪽이 누구의 것인지를 안다.
        self.tell_unread(Place { faction, seat: to });
        self.tell_partners();
        for news in all {
            for place in self.seated(faction) {
                if place.seat != to {
                    self.send_handed(place, news.clone());
                }
            }
        }
    }

    // ---- 인사참모와 내보내기 ----

    /// 인사참모를 임명한다. `seat`이 없거나 제 자리면 해임하는 것이고, 그 일을 총사령관이 겸한다. 총사령관의 일을 하는 사람이
    /// 아니거나, 그 자리에 아무도 앉아 있지 않으면 아무 일도 아니다.
    pub(super) fn appoint(&mut self, client: ClientId, seat: Option<SeatId>) {
        let Some(place) = self.find(client) else {
            return;
        };
        let faction = place.faction;
        if self.phase == Phase::Ended || self.acting_commander(faction) != place.seat {
            return;
        }
        let named = seat.filter(|&seat| seat != place.seat);
        let nation = &mut self.nations[faction.index()];
        let seated = |seat: SeatId| {
            let seat = nation.seats.get(seat.index());
            seat.is_some_and(|seat| seat.player.is_some())
        };
        if named.is_some_and(|seat| !seated(seat)) || nation.crew.personnel == named {
            return;
        }
        nation.crew.personnel = named;
        self.touch(faction);
    }

    /// 자리를 비운 사람을 내보낸다. 맡은 것은 내보낸 사람의 것이 되고, 다시 오려면 새로 청해야 한다. 나눠 주는 사람이 아니거나,
    /// 앉아 있는 사람이거나 총사령관이면 아무 일도 아니다: 총사령관의 일은 나눠 주는 사람이 정하지 않는다.
    pub(super) fn remove_partner(&mut self, client: ClientId, seat: SeatId) {
        let Some(Place { faction, seat: by }) = self.find(client) else {
            return;
        };
        let nation = &self.nations[faction.index()];
        let away = |seat: &Seat| seat.used && seat.player.is_none();
        if self.phase == Phase::Ended
            || self.acting_personnel(faction) != by
            || nation.crew.commander == seat
            || !nation.seats.get(seat.index()).is_some_and(away)
        {
            return;
        }
        let place = Place { faction, seat };
        tracing::info!(name = %self.seat_at(place).name, "removed from the faction");
        self.clear_seat(place, by);
        self.status_dirty = true;
    }

    // ---- 넘겨받고 아직 읽지 않은 것 ----

    /// 넘어간 것을 받은 사람이 읽을 때까지 곁에 둔다([`Unread`]). 넘긴 사람도 아직 읽지 못한 것이면 그 사람의 계획에도 없으므로,
    /// 그 앞 사람의 계획째로 옮긴다.
    fn set_aside(&mut self, faction: FactionId, news: &HandedOver) {
        let seats = &mut self.nations[faction.index()].seats;
        let Some(giver) = seats.get_mut(news.from.index()) else {
            return;
        };
        let mut rest = news.what.clone();
        let mut moved = Vec::new();
        for unread in &mut giver.unread {
            let what = unread.news.what.take(&rest);
            if !what.is_empty() {
                rest.take(&what);
                moved.push((what, Arc::clone(&unread.plans)));
            }
        }
        giver.unread.retain(|unread| !unread.news.what.is_empty());
        if !rest.is_empty() {
            moved.push((rest, giver.plans()));
        }
        let moved = moved.into_iter().map(|(what, plans)| Unread {
            news: HandedOver {
                what,
                ..news.clone()
            },
            plans,
            number: None,
        });
        // 주는 사람의 것에서 떼어 왔으므로, 거듭 주고받아도 하나는 한 사람의 곁에만 있다.
        if let Some(taker) = seats.get_mut(news.to.index()) {
            taker.unread.extend(moved);
        }
        let seat = news.to;
        self.forget_gone(Place { faction, seat });
    }

    /// 곁에 둔 것 가운데 이 사람이 이제 맡고 있지 않은 것을 잊는다: 군단이 해체됐거나, 사단이 전멸했거나 군단에 들었다. 다시
    /// 들려줘도 표에서 옮겨 올 것이 없다([`Crew::before`]). 읽었다고 하지 않는 접속에 끝없이 쌓이지 않게 한다: 남는 것은
    /// 아무리 많아도 지금 맡은 것의 수만큼이다.
    fn forget_gone(&mut self, place: Place) {
        let nation = &mut self.nations[place.faction.index()];
        let Some(seat) = nation.seats.get_mut(place.seat.index()) else {
            return;
        };
        for unread in &mut seat.unread {
            unread.news.what = nation.crew.held_of(&unread.news.what, place.seat);
        }
        seat.unread.retain(|unread| !unread.news.what.is_empty());
    }

    /// 넘겨받은 것 가운데 이 접속에 아직 말하지 않은 것을 하나씩 들려준다: 넘긴 사람의 그때 계획, 그것까지 넘어간 표, 넘어갔다는
    /// 소식. 받는 쪽의 참모는 표가 바뀔 때 그 계획에서 작전을 옮겨 온다. 자리를 비운 사람이면 돌아왔을 때 부른다.
    pub(super) fn tell_unread(&mut self, place: Place) {
        let Place { faction, seat } = place;
        let unread = &self.seat_at(place).unread;
        let Some(first) = unread.iter().position(|unread| unread.number.is_none()) else {
            return;
        };
        let unread = unread[first..].to_vec();
        let tables = self.tables_before(place, &unread);
        if let Some(player) = self.player_mut(place) {
            player.outbox.hold_order();
        }
        for (i, Unread { news, plans, .. }) in unread.into_iter().enumerate() {
            let from = news.from;
            // 넘긴 사람이 그사이에 나가 자리가 없어졌을 수 있다. 그러면 지금의 계획은 없다.
            let giver = self.nations[faction.index()].seats.get(from.index());
            let now = giver.map_or_else(|| Arc::from([]), Seat::plans);
            let old = now != plans;
            if old {
                self.send(place, Outgoing::PartnerPlans { seat: from, plans });
            }
            let table = match tables.get(i + 1) {
                Some(next) => self.charges_by(faction, next),
                None => self.charges(faction),
            };
            self.send(place, Outgoing::Charges(table));
            self.send_handed(place, news);
            if old {
                let (seat, plans) = (from, now);
                self.send(place, Outgoing::PartnerPlans { seat, plans });
            }
            if let Some(player) = self.player_mut(place) {
                let number = player.news;
                self.seat_mut(place).unread[first + i].number = Some(number);
            }
        }
        let version = self.nations[faction.index()].version;
        if let Some(player) = self.player_mut(Place { faction, seat }) {
            player.told = version;
        }
    }

    /// `unread`가 하나씩 넘어오기 바로 전의 표. 첫째 것은 하나도 넘어오지 않은 표다. 나라의 군단과 사단은 지금의 것이다.
    fn tables_before(&self, place: Place, unread: &[Unread]) -> Vec<Crew> {
        let mut tables: Vec<Crew> = Vec::new();
        for Unread { news, .. } in unread.iter().rev() {
            let now = tables.last();
            let now = now.unwrap_or(&self.nations[place.faction.index()].crew);
            let before = now.before(
                &news.what,
                news.from,
                place.seat,
                &self.state,
                place.faction,
            );
            tables.push(before);
        }
        tables.reverse();
        tables
    }

    /// 넘어갔다는 소식을 보내고, 이 접속에 몇 개째인지 센다.
    fn send_handed(&mut self, place: Place, news: HandedOver) {
        if let Some(player) = self.player_mut(place) {
            player.news += 1;
            let number = player.news;
            self.send(place, Outgoing::HandedOver { news, number });
        }
    }

    // ---- 대기실에서 나가기와 시작 ----

    /// 대기실에서 스스로 나갔다. 판이 아직 없으므로 자리를 남겨 두지 않는다: 맡은 것은 남은 사람의 것이 되고, 총사령관이었으면 그
    /// 일도 넘어간다.
    pub(super) fn give_up_seat(&mut self, place: Place) {
        let faction = place.faction;
        let index = faction.index();
        if self.phase != Phase::Lobby || self.nations[index].seats.len() == 1 {
            return;
        }
        if self.nations[index].is_empty() {
            for i in 0..self.nations[index].seats.len() {
                let seat = SeatId::from_index(i);
                self.forget_plans(Place { faction, seat });
            }
            self.nations[index].start_over();
            self.crews_unsaved = true;
            return;
        }
        let next = self.acting_commander(faction);
        self.clear_seat(place, next);
    }

    /// 아무도 앉아 있지 않은 자리를 처음으로 되돌린다. 맡은 것은 `next`의 것이 된다.
    fn clear_seat(&mut self, place: Place, next: SeatId) {
        self.resign(place, next);
        let forgotten = self.forget_plans(place);
        let nation = &mut self.nations[place.faction.index()];
        nation.seats[place.seat.index()] = Seat::default();
        nation.drop_unused();
        self.touch(place.faction);
        if forgotten {
            self.tell_forgotten(place);
        }
    }

    /// 대기실에서 아무도 없는 다른 나라로 옮겨 앉는다. 들어온 차례와 토큰은 그대로다.
    ///
    /// 앞 나라에는 스스로 나간 것과 같다([`Room::give_up_seat`]): 함께 맡던 사람이 있으면 맡은 것은 그 사람의 것이 된다. 누가 맡고
    /// 있는 나라로는 옮기지 못한다. 거기 함께 앉으려면 나갔다가 청한다.
    pub(super) fn take_faction(&mut self, client: ClientId, key: &str) {
        let Some(from) = self.find(client) else {
            return;
        };
        if !self.in_open_lobby() {
            return;
        }
        let Some(to) = self.map.faction(key) else {
            let message = format!("unknown faction {key:?}");
            self.warn(from, ErrorCode::UnknownFaction, message);
            return;
        };
        if to == from.faction.index() {
            return;
        }
        if !self.nations[to].is_empty() {
            let message = format!("faction {key:?} is taken");
            self.warn(from, ErrorCode::FactionTaken, message);
            return;
        }
        let Some(mut player) = self.seat_mut(from).player.take() else {
            return;
        };
        // 이 자리에서 전에 나간 사람의 차례는 이름으로만 찾는다. 지금 떠나는 사람이 총사령관이던 것이 그 사람의 것으로 적히지
        // 않게 한다.
        for turn in self.turns.iter_mut().filter(|t| t.place == Some(from)) {
            turn.place = None;
        }
        // 혼자 맡던 나라의 계획은 그 나라에 남는다. 마음을 바꿔 돌아오면 그대로다.
        self.give_up_seat(from);
        self.turn_away_unanswered(from.faction);

        let faction = FactionId::from_index(to);
        let seat = self.seat_in_empty(faction, &player.name, "");
        let place = Place { faction, seat };
        player.place = place;
        let seat = self.seat_mut(place);
        seat.used = true;
        seat.quit = false;
        seat.departed = None;
        if seat.name != player.name {
            seat.missed.clear(); // 다른 사람이 겪은 일이다
        }
        seat.name.clone_from(&player.name);
        seat.player = Some(player);
        self.touch(faction);
        self.welcome_again(place);
        self.tell_missed(place);
        self.status_dirty = true;
    }

    /// 아무도 앉아 있지 않은 나라에 앉을 사람의 자리: `token`이나 이름으로 알아본 제자리, 없으면 총사령관의 자리다.
    ///
    /// 토큰으로 돌아온 사람이 아니면 그 나라에 남은 토큰을 모두 잊는다. 이제 그 사람이 나라의 주인이라, 남은 토큰으로 묻지 않고
    /// 들어오지 못한다. 회선이 끊기면 둘이 함께 끊기고 차례로 돌아오므로, 토큰으로 돌아온 사람이면 그대로 둔다. 이름만 맞는
    /// 것으로는 모자라다: 그사이에 남이 앉았다 나갔을 수 있고, 그 사람의 토큰도 잊어야 한다.
    pub(super) fn seat_in_empty(&mut self, faction: FactionId, name: &str, token: &str) -> SeatId {
        let nation = &mut self.nations[faction.index()];
        if let Some(own) = nation.seats.iter().position(|s| s.was_held_by(token)) {
            return SeatId::from_index(own);
        }
        for seat in &mut nation.seats {
            seat.tokens.clear();
        }
        let named = nation.seats.iter().position(|s| s.was_left_by(name));
        named.map_or(nation.crew.commander, SeatId::from_index)
    }

    /// 자리를 내놓는 사람의 일과 맡은 것이 모두 `next`의 것이 된다.
    fn resign(&mut self, from: Place, next: SeatId) {
        self.give_all(from, next);
        if self.nations[from.faction.index()].crew.commander == from.seat {
            self.pass_command(from, next);
        }
        let crew = &mut self.nations[from.faction.index()].crew;
        if crew.personnel == Some(from.seat) {
            crew.personnel = None;
        }
    }

    /// 자리를 비운 총사령관의 일이 `next`에게 넘어간다. 돌아오면 되찾도록, 나간 사람의 차례에 적어 둔다.
    pub(super) fn pass_command(&mut self, from: Place, next: SeatId) {
        let turn = self.turns.iter_mut().find(|turn| turn.place == Some(from));
        if let Some(turn) = turn {
            turn.commanded = true;
        }
        self.nations[from.faction.index()].crew.commander = next;
    }

    /// 돌아와 `place`에 앉는 사람이 그 나라의 총사령관이었으면 그 일을 되찾는다. 호스트와 같다: 나간 사람의 차례를 이어받고,
    /// 지금의 총사령관이 더 먼저 온 사람이면 그대로 둔다. 맡은 것은 옮기지 않는다.
    pub(super) fn take_command_back(&mut self, place: Place, turn: &Turn) {
        let crew = &self.nations[place.faction.index()].crew;
        let seat = crew.commander;
        let now = self.order_of(Place { seat, ..place });
        let first = now.is_none_or(|order| turn.order < order);
        if turn.commanded && turn.place.is_some_and(|p| p.faction == place.faction) && first {
            self.nations[place.faction.index()].crew.commander = place.seat;
        }
    }

    /// 이 자리의 사람이나 이 자리를 비운 사람이 들어온 순서.
    fn order_of(&self, place: Place) -> Option<u64> {
        let left = || self.turns.iter().find(|turn| turn.place == Some(place));
        let player = self.seat_at(place).player.as_ref();
        player.map(|p| p.order).or_else(|| left().map(|t| t.order))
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
                    asking.map(|asked| self.request(faction, asked)).collect()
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
    ///
    /// 끊기기 전에 넘겨받고 읽지 못한 것이 있으면 그것이 넘어오기 전의 표를 준다. 첫 스냅샷 뒤에 [`Room::tell_unread`]가 차례대로
    /// 이어 들려준다.
    pub(super) fn introduce_partners(&mut self, place: Place) {
        self.forget_gone(place);
        for unread in &mut self.seat_mut(place).unread {
            unread.number = None; // 앞의 접속에 말한 것이다
        }
        let before = self.tables_before(place, &self.seat_at(place).unread);
        let nation = &self.nations[place.faction.index()];
        let version = nation.version;
        // 혼자 남았어도, 떠난 사람에게서 받고 읽지 못한 것이 있으면 그 앞의 표부터 말한다.
        if nation.seats.len() > 1 || !before.is_empty() {
            let others = nation.seats.iter().enumerate();
            let others = others.map(|(i, seat)| (SeatId::from_index(i), seat));
            let others = others.filter(|&(seat, _)| seat != place.seat);
            let plans = others.filter_map(|(seat, other)| {
                let plans = other.kept.as_ref()?.plans.clone();
                Some(Outgoing::PartnerPlans { seat, plans })
            });
            let plans: Vec<_> = plans.collect();
            let table = match before.first() {
                Some(before) => self.charges_by(place.faction, before),
                None => self.charges(place.faction),
            };
            self.send(place, Outgoing::Charges(table));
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
            self.send_handed(place, news);
        }
    }

    fn request(&self, faction: FactionId, asked: &Asking) -> JoinRequest {
        let seats = &self.nations[faction.index()].seats;
        let used = |seat: &SeatId| seats.get(seat.index()).is_some_and(|seat| seat.used);
        JoinRequest {
            request: asked.request,
            name: asked.caller.name.clone(),
            seat_of: self.seat_to_give(faction, &asked.caller.name).filter(used),
        }
    }

    fn charges(&self, faction: FactionId) -> Charges {
        self.charges_by(faction, &self.nations[faction.index()].crew)
    }

    /// 이 나라의 표가 `crew`일 때 보낼 것.
    fn charges_by(&self, faction: FactionId, crew: &Crew) -> Charges {
        let nation = &self.nations[faction.index()];
        debug_assert!(crew.fits(&self.state, faction), "{crew:?}");
        let seats = nation.seats.iter().enumerate();
        let info = |(i, seat): (usize, &Seat)| SeatInfo {
            seat: SeatId::from_index(i),
            name: seat.name.clone(),
            present: seat.player.is_some(),
        };
        let mut seats: Vec<_> = seats.filter(|(_, seat)| seat.used).map(info).collect();
        // 넘어오기 전의 표에는 이제 없는 자리가 있을 수 있다. 받는 쪽의 참모는 적힌 자리의 계획만 본다.
        for seat in crew.holders() {
            if seats.iter().all(|info| info.seat != seat) {
                seats.push(SeatInfo {
                    seat,
                    name: String::new(),
                    present: false,
                });
            }
        }
        Charges {
            tick: self.state.tick,
            seats,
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
            let record = |nation: &Nation| {
                let names = nation.seats.iter().map(|seat| seat.name.clone());
                nation.crew.record(names.collect())
            };
            shelf.put_crews(&self.nations.iter().map(record).collect::<Vec<_>>());
        }
    }
}
