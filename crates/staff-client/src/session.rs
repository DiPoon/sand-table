//! 접속 하나: 바이트를 받아 참모에게 보이고, 참모가 낸 것을 바이트로 돌려준다.

use prost::Message;
use proto::convert::{WireError, delta_from_message, order_from_message, view_from_message};
use proto::{pb, staff as wire};
use sim::FactionId;
use staff::{Map, Plans, Refusal, Staff};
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
    /// 맡아 둔 계획을 읽지 못했다.
    #[error("{0}")]
    Plans(sim::DecodeError),
}

/// 접속 하나의 참모.
///
/// 서버가 보내는 메시지를 받은 차례대로 [`Session::receive`]에 넣는다. `Welcome` 다음에 [`Session::restore`]로 맡아 둔 계획을
/// 줄 수 있다. `Snapshot`이 오면 거기서 참모가 새로 시작한다.
#[derive(Default)]
pub struct Session {
    game: Option<Game>,
}

/// 판 하나.
struct Game {
    /// 판의 이름과 진영. 다시 접속했을 때 같은 판이면 그 계획에서 이어 간다.
    key: (String, FactionId),
    map: Map,
    /// 스냅샷이 와야 생긴다.
    staff: Option<Staff>,
    view: Option<View>,
    /// 우리 진영의 명령 가운데 서버가 접수했고 아직 적용하지 않은 것. `Welcome`에 온다.
    pending: Vec<sim::Order>,
    /// 새로 시작할 계획.
    plans: Option<Plans>,
}

impl Session {
    /// 아직 접속하지 않은 것.
    pub fn new() -> Self {
        Self::default()
    }

    /// 서버가 보낸 `ServerMessage` 하나. 새 뷰가 되었으면 참이고, 그러면 [`Session::commands`]를 부를
    /// 때다. 참모가 쓰지 않는 메시지는 거짓이다.
    pub fn receive(&mut self, bytes: &[u8]) -> Result<bool, Error> {
        use pb::server_message::Msg;
        match pb::ServerMessage::decode(bytes)?.msg {
            Some(Msg::Welcome(welcome)) => {
                self.welcome(&welcome)?;
                Ok(false)
            }
            Some(Msg::Snapshot(snapshot)) => {
                let view = view_from_message(&snapshot)?;
                self.game()?.see(view)?;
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
        let key = (welcome.match_key.clone(), faction);
        let pending = welcome.pending_commands.iter();
        let pending = pending.filter_map(order_from_message).collect();
        let before = self.game.take();
        let same = before.filter(|game| game.key == key && game.map == map);
        let plans = same.and_then(|game| match game.staff {
            Some(mut staff) => Some(staff.plans()),
            None => game.plans,
        });
        self.game = Some(Game {
            key,
            map,
            staff: None,
            view: None,
            pending,
            plans,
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

    /// 화면이 그릴 계획(`StaffPlan`).
    pub fn plan(&mut self) -> Vec<u8> {
        let plan = self.staff().map(wire::plan_message);
        plan.unwrap_or_default().encode_to_vec()
    }

    /// 맡겨 둘 계획. 판과 진영마다 따로다. 아직 뷰가 없으면 비어 있다.
    pub fn save(&mut self) -> Vec<u8> {
        let write = |game: &mut Game| {
            let plans = game.staff.as_mut()?.plans();
            Some(plans.write(&game.map, game.key.1))
        };
        self.game.as_mut().and_then(write).unwrap_or_default()
    }

    /// 맡아 둔 계획을 준다. `Welcome` 다음, `Snapshot` 앞에 부른다. 읽지 못하면 빈 계획에서 시작한다.
    pub fn restore(&mut self, bytes: &[u8]) -> Result<(), Error> {
        let game = self.game()?;
        if game.view.is_some() {
            return Err(Error::Order("the match is already in view"));
        }
        game.plans = None;
        game.plans = Some(Plans::read(&game.map, game.key.1, bytes).map_err(Error::Plans)?);
        Ok(())
    }
}

impl Game {
    fn see(&mut self, view: View) -> Result<(), Error> {
        if !wire::fits(&self.map, &view) {
            return Err(Error::Order("the view is of another map"));
        }
        match &mut self.staff {
            Some(staff) => staff.observe(&view),
            None => {
                let (map, faction) = (self.map.clone(), self.key.1);
                let pending = core::mem::take(&mut self.pending);
                let plans = self.plans.take();
                self.staff = Some(Staff::restart(
                    map,
                    faction,
                    &view,
                    &pending,
                    plans.as_ref(),
                ));
            }
        }
        self.view = Some(view);
        Ok(())
    }
}
