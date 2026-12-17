//! 방의 메시지([`Outgoing`])를 와이어 메시지로 바꾼다.
//!
//! 뷰와 정적 데이터의 변환은 `proto` 크레이트에 있다. 여기는 방에만 있는 메시지(상태,
//! 명령 결과, 오류)다. 필드를 빠뜨리지 않는 방법은 `proto::convert`와 같다.

use proto::convert::{delta_message, faction_number, snapshot_message};
use proto::pb;
use sim::{Defeat, FactionId, RejectReason};

use crate::message::{ErrorCode, ErrorMessage, MatchResult, Outgoing, Phase, PlayerInfo, Status};

/// 방의 메시지 하나를 와이어 메시지로. `Welcome`에는 판의 정적 데이터를 붙인다.
pub fn server_message(message: &Outgoing, static_data: &pb::StaticData) -> pb::ServerMessage {
    use pb::server_message::Msg;
    let msg = match message {
        Outgoing::Welcome {
            faction,
            token,
            status,
            match_key,
            pending_army_commands,
        } => Msg::Welcome(pb::Welcome {
            faction_id: u32::from(faction.get()),
            session_token: token.clone(),
            r#static: Some(static_data.clone()),
            status: Some(status_message(status)),
            match_key: match_key.clone(),
            pending_army_commands: pending_army_commands
                .iter()
                .map(|order| pb::Command {
                    client_seq: 0,
                    cmd: Some(proto::convert::order_message(order)),
                })
                .collect(),
        }),
        Outgoing::Snapshot(view) => Msg::Snapshot(snapshot_message(view)),
        Outgoing::Delta(delta) => Msg::Delta(delta_message(delta)),
        Outgoing::CommandResult {
            seq,
            result,
            apply_tick,
        } => Msg::CommandResult(command_result_message(*seq, *result, *apply_tick)),
        Outgoing::Status(status) => Msg::MatchStatus(status_message(status)),
        Outgoing::Error(error) => Msg::Error(error_message(error)),
    };
    pb::ServerMessage { msg: Some(msg) }
}

fn status_message(status: &Status) -> pb::MatchStatus {
    let Status {
        phase,
        paused,
        speed,
        tick,
        host,
        players,
        defeats,
        result,
    } = status;
    pb::MatchStatus {
        phase: i32::from(match phase {
            Phase::Lobby => pb::MatchPhase::Lobby,
            Phase::Running => pb::MatchPhase::Running,
            Phase::Ended => pb::MatchPhase::Ended,
        }),
        paused: *paused,
        speed: *speed,
        tick: *tick,
        host_faction: faction_number(*host),
        players: players
            .iter()
            .map(|PlayerInfo { faction, name }| pb::Player {
                faction_id: u32::from(faction.get()),
                name: name.clone(),
            })
            .collect(),
        defeats: defeats
            .iter()
            .map(|&(faction, defeat)| pb::Defeat {
                faction_id: u32::from(faction.get()),
                cause: i32::from(match defeat {
                    Defeat::Surrendered => pb::DefeatCause::Surrendered,
                    Defeat::NoLand => pb::DefeatCause::NoLand,
                }),
            })
            .collect(),
        result: result.as_ref().map(result_message),
    }
}

fn result_message(result: &MatchResult) -> pb::MatchResult {
    let MatchResult {
        outcome: sim::Outcome { winner, gathered },
        lost,
    } = result;
    pb::MatchResult {
        winner: faction_number(*winner),
        factions: gathered
            .iter()
            .zip(lost)
            .enumerate()
            .map(|(index, (&gathered, &lost))| pb::FactionResult {
                faction_id: u32::from(FactionId::from_index(index).get()),
                gathered,
                lost,
            })
            .collect(),
    }
}

fn command_result_message(
    seq: u32,
    result: Result<(), RejectReason>,
    apply_tick: u64,
) -> pb::CommandResult {
    let (status, reason) = match result {
        Ok(()) => (pb::CommandStatus::Accepted, pb::RejectReason::Unspecified),
        Err(reason) => (pb::CommandStatus::Rejected, reject_reason(reason)),
    };
    pb::CommandResult {
        client_seq: seq,
        status: i32::from(status),
        reason: i32::from(reason),
        apply_tick,
    }
}

fn reject_reason(reason: RejectReason) -> pb::RejectReason {
    match reason {
        RejectReason::Malformed => pb::RejectReason::Malformed,
        RejectReason::NotYourDivision => pb::RejectReason::NotYourDivision,
        RejectReason::DivisionRetreating => pb::RejectReason::DivisionRetreating,
        RejectReason::UnknownProvince => pb::RejectReason::UnknownProvince,
        RejectReason::NoPath => pb::RejectReason::NoPath,
        RejectReason::QueueFull => pb::RejectReason::QueueFull,
        RejectReason::MatchNotStarted => pb::RejectReason::MatchNotStarted,
        RejectReason::NotYourArmy => pb::RejectReason::NotYourArmy,
        RejectReason::InvalidLine => pb::RejectReason::InvalidLine,
        RejectReason::UnknownCommander => pb::RejectReason::UnknownCommander,
        RejectReason::InvalidTarget => pb::RejectReason::InvalidTarget,
        RejectReason::PlanFull => pb::RejectReason::PlanFull,
        RejectReason::NoObjective => pb::RejectReason::NoObjective,
        RejectReason::Persistent => pb::RejectReason::Persistent,
        RejectReason::InvalidFormation => pb::RejectReason::InvalidFormation,
        RejectReason::StaleOrder => pb::RejectReason::StaleOrder,
        RejectReason::TargetChanged => pb::RejectReason::TargetChanged,
        RejectReason::CorpsFull => pb::RejectReason::CorpsFull,
        RejectReason::InvalidSite => pb::RejectReason::InvalidSite,
        RejectReason::MaxLevel => pb::RejectReason::MaxLevel,
        RejectReason::InvalidRoute => pb::RejectReason::InvalidRoute,
        RejectReason::NoHub => pb::RejectReason::NoHub,
        RejectReason::UnknownWork => pb::RejectReason::UnknownWork,
        RejectReason::WorksFull => pb::RejectReason::WorksFull,
        RejectReason::MatchOver => pb::RejectReason::MatchOver,
    }
}

/// 오류 메시지. 방을 거치지 않고 세션이 바로 보내는 오류(잘못된 `Hello`)에도 쓴다.
pub fn error_message(error: &ErrorMessage) -> pb::Error {
    let ErrorMessage {
        code,
        message,
        fatal,
    } = error;
    let code = match code {
        ErrorCode::BadMessage => pb::ErrorCode::BadMessage,
        ErrorCode::UnsupportedVersion => pb::ErrorCode::UnsupportedVersion,
        ErrorCode::UnknownMatch => pb::ErrorCode::UnknownMatch,
        ErrorCode::UnknownFaction => pb::ErrorCode::UnknownFaction,
        ErrorCode::FactionTaken => pb::ErrorCode::FactionTaken,
        ErrorCode::NotJoined => pb::ErrorCode::NotJoined,
        ErrorCode::NotHost => pb::ErrorCode::NotHost,
        ErrorCode::InvalidSpeed => pb::ErrorCode::InvalidSpeed,
        ErrorCode::SlowConsumer => pb::ErrorCode::SlowConsumer,
        ErrorCode::ServerShutdown => pb::ErrorCode::ServerShutdown,
    };
    pb::Error {
        code: i32::from(code),
        message: message.clone(),
        fatal: *fatal,
    }
}
