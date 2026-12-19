//! 접속 하나: 바이트를 받아 참모에게 보이고, 참모가 낸 것을 바이트로 돌려준다.

use prost::Message;
use proto::convert::{WireError, delta_from_message, view_from_message};
use proto::pb::command::Cmd;
use proto::{pb, staff as wire};
use sim::{FactionId, WorkId};
use staff::{Map, Order, Refusal, Staff};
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
    /// 저장한 기억을 읽지 못했다.
    #[error("{0}")]
    Memory(sim::DecodeError),
}

/// 접속 하나의 참모.
///
/// 서버가 보내는 메시지를 받은 차례대로 [`Session::receive`]에 넣는다. `Welcome`이 오면 참모가
/// 생기고, 그 다음에 [`Session::restore`]로 저장해 둔 기억을 되돌릴 수 있다. `Snapshot`이 오면 일을
/// 시작한다.
#[derive(Default)]
pub struct Session {
    game: Option<Game>,
}

/// 판 하나.
struct Game {
    /// 판의 이름과 진영. 다시 접속했을 때 같은 판이면 참모를 이어 쓴다.
    key: (String, FactionId),
    map: Map,
    staff: Staff,
    view: Option<View>,
    /// 플레이어의 취소 가운데 서버가 접수했고 아직 적용하지 않은 것. `Welcome`에 와서, 스냅샷 다음에 참모에게 알린다.
    cancelled: Vec<WorkId>,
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
        let pending = welcome.pending_army_commands.iter();
        let pending = pending.filter_map(|c| match c.cmd.as_ref()? {
            Cmd::CancelWorks(pb::CancelWorks { work_ids }) => Some(work_ids),
            _ => None,
        });
        let cancelled: Vec<_> = pending.flatten().copied().map(WorkId).collect();
        match &mut self.game {
            Some(game) if game.key == key && game.map == map => {
                game.view = None;
                game.cancelled = cancelled;
            }
            game => {
                *game = Some(Game {
                    key,
                    staff: Staff::new(map.clone(), faction),
                    map,
                    view: None,
                    cancelled,
                });
            }
        }
        Ok(())
    }

    fn game(&mut self) -> Result<&mut Game, Error> {
        self.game.as_mut().ok_or(Error::Order("no welcome yet"))
    }

    /// 계획을 고치는 명령(`StaffOrder`) 하나. 받을 수 없으면 까닭을 돌려주고 계획은 그대로다.
    pub fn order(&mut self, bytes: &[u8]) -> Result<(), pb::RejectReason> {
        let order = pb::StaffOrder::decode(bytes).ok();
        let order = order.and_then(|message| wire::order_from_message(&message));
        let order = order.ok_or(pb::RejectReason::Malformed)?;
        let game = self.game().map_err(|_| pb::RejectReason::MatchNotStarted)?;
        let refused = |refusal: Refusal| wire::refusal_message(refusal);
        game.staff.order(&order).map_err(refused)
    }

    /// 지금 서버로 보낼 명령(`StaffCommands`). 이미 낸 것은 다시 내지 않는다.
    pub fn commands(&mut self) -> Vec<u8> {
        let orders = self.game.as_mut().map(|game| game.staff.commands());
        wire::commands_message(&orders.unwrap_or_default()).encode_to_vec()
    }

    /// 화면이 그릴 계획(`StaffPlan`).
    pub fn plan(&mut self) -> Vec<u8> {
        let plan = self.game.as_mut();
        let plan = plan.map(|game| wire::plan_message(&mut game.staff));
        plan.unwrap_or_default().encode_to_vec()
    }

    /// 계획과 참모의 기억. 판과 진영마다 따로 저장한다. 아직 접속하지 않았으면 비어 있다.
    pub fn save(&self) -> Vec<u8> {
        self.game
            .as_ref()
            .map_or_else(Vec::new, |game| game.staff.save())
    }

    /// 저장해 둔 기억을 되돌린다. `Welcome` 다음, `Snapshot` 앞에 부른다. 읽지 못하면 빈 계획
    /// 그대로다.
    pub fn restore(&mut self, bytes: &[u8]) -> Result<(), Error> {
        let game = self.game()?;
        if game.view.is_some() {
            return Err(Error::Order("the match is already in view"));
        }
        game.staff = Staff::load(game.map.clone(), game.key.1, bytes).map_err(Error::Memory)?;
        Ok(())
    }
}

impl Game {
    fn see(&mut self, view: View) -> Result<(), Error> {
        if !wire::fits(&self.map, &view) {
            return Err(Error::Order("the view is of another map"));
        }
        self.staff.observe(&view);
        self.view = Some(view);
        let works = core::mem::take(&mut self.cancelled);
        if !works.is_empty() {
            let told = self.staff.order(&Order::Cancelled { works });
            told.map_err(|_| Error::Order("the staff did not take what was cancelled"))?;
        }
        Ok(())
    }
}
