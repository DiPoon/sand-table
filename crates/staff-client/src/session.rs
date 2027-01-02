//! 접속 하나: 바이트를 받아 참모에게 보이고, 참모가 낸 것을 바이트로 돌려준다.

use std::collections::BTreeMap;

use prost::Message;
use proto::convert::{WireError, delta_from_message, order_from_message, view_from_message};
use proto::{pb, staff as wire};
use sim::{ArmyId, DivisionId, FactionId};
use staff::{Change, Charge, Map, Plans, Refusal, Share, Staff};
use view::View;

/// 받은 바이트를 쓰지 못한 까닭.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// 메시지로 읽히지 않는다.
    #[error("not a message: {0}")]
    Decode(#[from] prost::DecodeError),
    /// 메시지의 값이 맞지 않는다.
    #[error("bad message: {0}")]
    Wire(#[from] WireError),
    /// 차례가 맞지 않는다.
    #[error("{0}")]
    Order(&'static str),
}

/// 접속 하나의 참모.
///
/// 서버가 보내는 메시지를 받은 차례대로 [`Session::receive`]에 넣는다. `Welcome`에는 서버가 맡아 둔 계획이 있고, `Snapshot`이
/// 오면 그 둘에서 참모가 새로 시작한다. 앞의 접속에서 알던 것은 쓰지 않는다.
#[derive(Default)]
pub struct Session {
    game: Option<Game>,
    /// 이동마다 서버의 답을 들려주기로 했는가.
    answers: bool,
    /// 가까운 걸음이 같은 이동을 미루기로 했는가.
    defers: bool,
}

/// 판 하나.
struct Game {
    faction: FactionId,
    /// 이 사람의 자리.
    seat: u32,
    /// 나라를 여럿이 맡았으면, 마지막으로 받은 표. 혼자면 `None`이고 모두 이 사람의 것이다.
    charges: Option<pb::Charges>,
    /// 같은 나라를 맡은 사람마다 마지막으로 맡긴 계획. 읽지 못한 것은 없는 것으로 둔다.
    partners: BTreeMap<u32, Plans>,
    map: Map,
    /// 스냅샷이 와야 생긴다.
    staff: Option<Staff>,
    view: Option<View>,
    /// 우리 진영의 명령 가운데 서버가 접수했고 아직 적용하지 않은 것. `Welcome`에 온다.
    pending: Vec<sim::Order>,
    /// 서버가 맡아 둔 계획. 스냅샷이 온 다음에는, 거기에 이 참모가 마지막으로 맡긴 것까지.
    kept: Option<Plans>,
    /// 맡아 둔 것을 읽지 못한 까닭.
    forgotten: Option<String>,
    /// 직접 보낸 곳까지 잇지 못한 사단의 수.
    short: usize,
    /// 마지막으로 온 `HandedOver`의 번호와, 읽었다고 알린 마지막 번호.
    handed: u32,
    read: u32,
}

impl Session {
    /// 아직 접속하지 않은 것.
    pub fn new() -> Self {
        Self::default()
    }

    /// 다음 스냅샷부터, 참모가 낸 이동과 편입과 해체마다 서버의 답을 [`Session::hear`]로 들려주겠다고 한다([`Staff::expect_answers`]).
    pub fn expect_answers(&mut self) {
        self.answers = true;
    }

    /// 다음 스냅샷부터, 참모가 가까운 걸음이 같은 이동을 미룬다([`Staff::defer_far_turns`]).
    pub fn defer_far_turns(&mut self) {
        self.defers = true;
    }

    /// 마지막 `Welcome` 뒤로 참모가 낸 것 가운데 `number`번째 이동이나 정지나 편입에 서버의 답이 왔다([`Staff::hear`]). 그것을 적용한 뷰보다 먼저
    /// 넣는다.
    pub fn hear(&mut self, number: u32) {
        if let Some(staff) = self.staff() {
            staff.hear(number);
        }
    }

    /// 서버가 보낸 `ServerMessage` 하나. 새 뷰가 되었거나, 누가 무엇을 맡았는지나 함께 맡은 사람의 계획이 지금 바뀌었으면 참이다.
    /// 그러면 [`Session::commands`]와 [`Session::plan`], [`Session::keep`]을 부를 때다. 참모가 쓰지 않는 메시지는 거짓이다.
    pub fn receive(&mut self, bytes: &[u8]) -> Result<bool, Error> {
        use pb::server_message::Msg;
        match pb::ServerMessage::decode(bytes)?.msg {
            Some(Msg::Welcome(welcome)) => {
                self.welcome(&welcome)?;
                Ok(false)
            }
            Some(Msg::Snapshot(snapshot)) => {
                let view = view_from_message(&snapshot)?;
                let (answers, defers) = (self.answers, self.defers);
                let game = self.game()?;
                game.see(view)?;
                if let Some(staff) = game.staff.as_mut().filter(|_| answers) {
                    staff.expect_answers();
                }
                if let Some(staff) = game.staff.as_mut().filter(|_| defers) {
                    staff.defer_far_turns();
                }
                Ok(true)
            }
            Some(Msg::Delta(delta)) => {
                let delta = delta_from_message(&delta)?;
                let game = self.game()?;
                let view = game.view.as_ref().ok_or(Error::Order("no snapshot yet"))?;
                if !delta.fits(view) {
                    return Err(Error::Order("the delta is of another map"));
                }
                // 건너뛴 델타 위에 얹으면 오류 없이 뷰만 틀어진다. 부르는 쪽이 스냅샷부터 다시 받는다.
                if delta.tick != view.tick + 1 {
                    return Err(Error::Order("the delta does not follow the view"));
                }
                let mut view = game.view.take().ok_or(Error::Order("no snapshot yet"))?;
                view.apply(&delta);
                game.see(view)?;
                Ok(true)
            }
            Some(Msg::Charges(charges)) => Ok(self.game()?.share(charges)),
            Some(Msg::PartnerPlans(pb::PartnerPlans { seat, plans })) => {
                Ok(self.game()?.hear_plans(seat, &plans))
            }
            Some(Msg::HandedOver(handed)) => {
                self.game()?.handed = handed.number;
                Ok(false)
            }
            _ => Ok(false),
        }
    }

    fn welcome(&mut self, welcome: &pb::Welcome) -> Result<(), Error> {
        let data = welcome.r#static.as_ref();
        let map = wire::map_from_message(data.ok_or(Error::Order("no static data"))?)?;
        let faction = u8::try_from(welcome.faction_id)
            .ok()
            .and_then(FactionId::new)
            .filter(|f| f.index() < map.factions)
            .ok_or(Error::Order("unknown faction"))?;
        let pending = welcome.pending_commands.iter();
        let pending = pending.filter_map(order_from_message).collect();
        let kept = welcome.kept_plans.as_ref().map(|kept| &kept.plans[..]);
        let kept = kept.filter(|plans| !plans.is_empty()); // 비어 있으면 비우라고 맡긴 것이다
        let (kept, forgotten) = match kept.map(|plans| Plans::read(&map, faction, plans)) {
            Some(Ok(plans)) => (Some(plans), None),
            Some(Err(error)) => (None, Some(error.to_string())),
            None => (None, None),
        };
        self.game = Some(Game {
            faction,
            seat: welcome.seat,
            charges: None,
            partners: BTreeMap::new(),
            map,
            staff: None,
            view: None,
            pending,
            kept,
            forgotten,
            short: 0,
            handed: 0,
            read: 0,
        });
        Ok(())
    }

    fn game(&mut self) -> Result<&mut Game, Error> {
        self.game.as_mut().ok_or(Error::Order("no welcome yet"))
    }

    fn staff(&mut self) -> Option<&mut Staff> {
        self.game.as_mut()?.staff.as_mut()
    }

    /// 계획을 고치는 명령(`StaffOrder`) 하나. 받을 수 없으면 까닭을 돌려주고 계획은 그대로다.
    pub fn order(&mut self, bytes: &[u8]) -> Result<(), pb::RejectReason> {
        let order = pb::StaffOrder::decode(bytes).ok();
        let order = order.and_then(|message| wire::order_from_message(&message));
        let order = order.ok_or(pb::RejectReason::Malformed)?;
        let staff = self.staff().ok_or(pb::RejectReason::MatchNotStarted)?;
        let refused = |refusal: Refusal| wire::refusal_message(refusal);
        staff.order(&order).map_err(refused)
    }

    /// 지금 서버로 보낼 명령(`StaffCommands`). 이미 낸 것은 다시 내지 않는다.
    pub fn commands(&mut self) -> Vec<u8> {
        let orders = self.staff().map(Staff::commands);
        wire::commands_message(&orders.unwrap_or_default()).encode_to_vec()
    }

    /// 미뤄 둔 이동까지 모두 낸 명령(`StaffCommands`). 판을 떠날 때 부른다([`Staff::send_deferred`]).
    pub fn send_deferred(&mut self) -> Vec<u8> {
        let orders = self.staff().map(Staff::send_deferred);
        wire::commands_message(&orders.unwrap_or_default()).encode_to_vec()
    }

    /// 화면이 그릴 계획(`StaffPlan`).
    pub fn plan(&mut self) -> Vec<u8> {
        let plan = self.staff().map(wire::plan_message);
        plan.unwrap_or_default().encode_to_vec()
    }

    /// 서버에 맡길 계획과, 마지막으로 맡긴 것에서 얼마나 달라졌는가. 달라지지 않았으면 비어 있다.
    pub fn keep(&mut self) -> (Change, Vec<u8>) {
        let nothing = (Change::Nothing, Vec::new());
        let Some(game) = &mut self.game else {
            return nothing;
        };
        let (Some(staff), Some(kept)) = (&mut game.staff, &mut game.kept) else {
            return nothing;
        };
        let plans = staff.plans();
        match plans.since(kept) {
            Change::Nothing => nothing,
            change => {
                let bytes = plans.write(&game.map, game.faction);
                *kept = plans;
                (change, bytes)
            }
        }
    }

    /// 마지막 `Welcome`에 온 계획을 읽지 못했으면 그 까닭. 한 번만 알린다. 그때는 빈 계획에서 시작한다.
    pub fn forgotten(&mut self) -> Option<String> {
        self.game.as_mut()?.forgotten.take()
    }

    /// 여기까지의 `HandedOver`를 읽었다고 서버에 알릴 번호. 한 번만 알린다. [`Session::keep`]이 준 계획을 맡긴 다음에 보낸다.
    ///
    /// 넘어간 것이 적힌 표는 늘 소식보다 먼저 오고, 작전은 그 표를 볼 때 옮겨 온다.
    pub fn read_handed_over(&mut self) -> Option<u32> {
        let game = self.game.as_mut()?;
        if game.staff.is_none() || game.handed <= game.read {
            return None;
        }
        game.read = game.handed;
        Some(game.read)
    }

    /// 마지막 `Snapshot`에서 시작할 때, 직접 보낸 곳까지 가지 못하고 서버에 남은 길까지만 가게 된 사단의 수. 한 번만 알린다.
    pub fn short(&mut self) -> usize {
        let game = self.game.as_mut();
        game.map_or(0, |game| core::mem::take(&mut game.short))
    }
}

impl Game {
    /// 누가 무엇을 맡았는지가 바뀌었다. 이 참모의 계획이 달라졌을 수 있으면 참이다.
    ///
    /// 그때는 다음 뷰를 기다리지 않고 계획을 내보이고 맡겨야 한다. 멈춘 판에는 다음 뷰가 오지 않고, 그 전에 끊기면 넘겨받은 군단이
    /// 하던 일을 아는 곳이 없다.
    fn share(&mut self, charges: pb::Charges) -> bool {
        let tick = charges.tick;
        let pending = charges.pending_commands.iter();
        let pending: Vec<_> = pending.filter_map(order_from_message).collect();
        // 자리가 하나로 줄면 다시 혼자다.
        self.charges = (charges.seats.len() > 1).then_some(charges);
        let charge = self.charge_of(self.seat);
        let others = self.others();
        let (Some(staff), Some(view)) = (&mut self.staff, &self.view) else {
            return false; // 곧 올 스냅샷에서 이 표로 시작한다
        };
        if tick > view.tick {
            let others = others.into_iter().map(|share| (share.seat, share.charge));
            staff.assume(charge, &others.collect::<Vec<_>>());
            return false; // 곧 올 델타를 보며 따라간다
        }
        staff.share(view, &pending, charge, others);
        true
    }

    /// 같은 나라를 맡은 사람이 계획을 맡겼다. 읽을 수 없으면(버전이 다른 화면) 그 사람의 계획을 모르는 것이다.
    /// 그 자리의 사람이 바뀌어 서버가 비우라고 보낸 빈 것도 그렇다.
    /// 읽었으면 참이다: 화면에 보이는 그 사람의 작전이 달라졌을 수 있다.
    fn hear_plans(&mut self, seat: u32, bytes: &[u8]) -> bool {
        let Ok(plans) = Plans::read(&self.map, self.faction, bytes) else {
            self.partners.remove(&seat);
            return false;
        };
        let started = if let (Some(staff), Some(view)) = (&mut self.staff, &self.view) {
            staff.hear_plans(seat, plans.clone(), view);
            true
        } else {
            false
        };
        self.partners.insert(seat, plans);
        started
    }

    /// 이 자리의 사람이 맡은 것. 혼자 맡은 나라면 `None`이다.
    fn charge_of(&self, seat: u32) -> Option<Charge> {
        let charges = self.charges.as_ref()?;
        let corps = charges.corps.iter().filter(|c| c.seat == seat);
        let corps = corps.filter_map(|c| c.corps.as_ref());
        let (mine, theirs): (Vec<_>, Vec<_>) =
            charges.divisions.iter().partition(|d| d.seat == seat);
        let ids = |list: Vec<&pb::DivisionCharge>| {
            let ids = list.into_iter().map(|d| DivisionId(d.division_id));
            ids.collect()
        };
        Some(Charge {
            corps: corps.map(|c| (ArmyId(c.army_id), c.founded)).collect(),
            divisions: ids(mine),
            lent: ids(theirs),
            works: charges.works == seat,
        })
    }

    /// 같은 나라를 맡은 다른 사람들.
    fn others(&self) -> Vec<Share> {
        let seats = self.charges.iter().flat_map(|charges| &charges.seats);
        let others = seats.map(|s| s.seat).filter(|&seat| seat != self.seat);
        let share = |seat| {
            Some(Share {
                seat,
                charge: self.charge_of(seat)?,
                plans: self.partners.get(&seat).cloned(),
            })
        };
        others.filter_map(share).collect()
    }

    fn see(&mut self, view: View) -> Result<(), Error> {
        if !wire::fits(&self.map, &view) {
            return Err(Error::Order("the view is of another map"));
        }
        match &mut self.staff {
            Some(staff) => staff.observe(&view),
            None => {
                let pending = core::mem::take(&mut self.pending);
                let (map, plans) = (self.map.clone(), self.kept.as_ref());
                let faction = self.faction;
                let mut staff = match self.charge_of(self.seat) {
                    Some(charge) => {
                        let others = self.others();
                        Staff::restart_sharing(map, faction, &view, &pending, plans, charge, others)
                    }
                    None => Staff::restart(map, faction, &view, &pending, plans),
                };
                self.short = staff.cut_short().len();
                // 이 판에서 아직 아무것도 맡기지 않았으면, 처음의 계획은 맡길 것이 아니다.
                self.kept.get_or_insert_with(|| staff.plans());
                self.staff = Some(staff);
            }
        }
        self.view = Some(view);
        Ok(())
    }
}
