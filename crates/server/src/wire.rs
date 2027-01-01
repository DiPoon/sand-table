//! 방의 메시지([`Outgoing`])를 와이어 메시지로 바꾼다.
//!
//! 뷰와 정적 데이터의 변환은 `proto` 크레이트에 있다. 여기는 방에만 있는 메시지(상태,
//! 명령 결과, 오류)다. 필드를 빠뜨리지 않는 방법은 `proto::convert`와 같다.

use proto::convert::{delta_message, faction_number, snapshot_message};
use proto::pb;
use sim::{Defeat, DefeatCause, FactionId, RejectReason};

use crate::film::Watched;
use crate::message::{
    Absence, ErrorCode, ErrorMessage, MatchResult, Outgoing, Pause, Person, Phase, PlayerInfo,
    Status,
};

/// 방의 메시지 하나를 와이어 메시지로. `Welcome`에는 그 지도의 정적 데이터를 붙인다.
pub fn server_message(message: &Outgoing) -> pb::ServerMessage {
    use pb::server_message::Msg;
    let msg = match message {
        Outgoing::Welcome {
            map,
            faction,
            token,
            status,
            match_key,
            pending_commands,
            kept_plans,
        } => Msg::Welcome(pb::Welcome {
            faction_id: u32::from(faction.get()),
            session_token: token.clone(),
            r#static: Some(map.static_data.clone()),
            status: Some(status_message(status)),
            match_key: match_key.clone(),
            pending_commands: pending_commands
                .iter()
                .map(|order| pb::Command {
                    client_seq: 0,
                    cmd: Some(proto::convert::order_message(order)),
                })
                .collect(),
            kept_plans: kept_plans.as_ref().map(|kept| pb::KeepPlans {
                serial: kept.serial,
                plans: kept.plans.to_vec(),
            }),
        }),
        Outgoing::Snapshot { view, whole } => Msg::Snapshot(pb::Snapshot {
            whole: *whole,
            ..snapshot_message(view)
        }),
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

/// 다시 보기의 답(`POST /api/replay`)을 와이어 메시지로. 볼 수 없다는 답은 메시지가 아니라 HTTP의 상태 코드라 `None`이다.
pub fn replay_frame(watched: &Watched) -> Option<pb::ReplayFrame> {
    let (end, checked, broken, view) = match watched {
        Watched::Refused => return None,
        Watched::Checking { checked, end } => (*end, *checked, false, None),
        Watched::Broken { end } => (*end, 0, true, None),
        Watched::Shown { view, end } => (*end, *end, false, Some(snapshot_message(view))),
    };
    Some(pb::ReplayFrame {
        end,
        checked,
        broken,
        view,
    })
}

fn status_message(status: &Status) -> pb::MatchStatus {
    let Status {
        scenario,
        phase,
        paused,
        resumed_by,
        speed,
        speed_by,
        tick,
        host,
        players,
        defeats,
        result,
        fill,
        opponents,
        time_limit,
        newcomer,
        search_left,
    } = status;
    let (cause, turned_by) = match paused {
        None => (pb::PauseCause::Unspecified, resumed_by.as_ref()),
        Some(Pause::Player(person)) => (pb::PauseCause::Player, Some(person)),
        Some(Pause::Unattended) => (pb::PauseCause::Unattended, None),
        Some(Pause::Reading) => (pb::PauseCause::Reading, None),
        Some(Pause::Lost(person)) => (pb::PauseCause::Lost, Some(person)),
    };
    pb::MatchStatus {
        scenario: scenario.clone(),
        phase: i32::from(match phase {
            Phase::Lobby => pb::MatchPhase::Lobby,
            Phase::Running => pb::MatchPhase::Running,
            Phase::Ended => pb::MatchPhase::Ended,
        }),
        paused: paused.is_some(),
        pause_cause: i32::from(cause),
        turned_by: turned_by.map(person_message),
        speed: *speed,
        speed_by: speed_by.as_ref().map(person_message),
        newcomer: *newcomer,
        search_left_ms: search_left.map(|left| u32::try_from(left.as_millis()).unwrap_or(u32::MAX)),
        tick: *tick,
        host_faction: faction_number(*host),
        players: players.iter().map(player_message).collect(),
        defeats: defeats
            .iter()
            .map(|&(faction, Defeat { cause, heir, left })| pb::Defeat {
                faction_id: u32::from(faction.get()),
                cause: i32::from(match cause {
                    DefeatCause::Surrendered => pb::DefeatCause::Surrendered,
                    DefeatCause::Destroyed => pb::DefeatCause::Destroyed,
                    DefeatCause::Overrun => pb::DefeatCause::Overrun,
                }),
                heir: faction_number(heir),
                left,
            })
            .collect(),
        result: result.as_ref().map(result_message),
        fill_with_opponents: *fill,
        opponents: opponents.iter().map(|f| u32::from(f.get())).collect(),
        time_limit: time_limit.unwrap_or(0),
    }
}

fn player_message(player: &PlayerInfo) -> pb::Player {
    let PlayerInfo {
        faction,
        name,
        absence,
        reading,
    } = player;
    pb::Player {
        faction_id: u32::from(faction.get()),
        name: name.clone(),
        absence: i32::from(match absence {
            None => pb::Absence::Unspecified,
            Some(Absence::Silent) => pb::Absence::Silent,
            Some(Absence::Gone) => pb::Absence::Gone,
        }),
        reading: *reading,
    }
}

fn person_message(person: &Person) -> pb::Person {
    let Person { faction, name } = person;
    pb::Person {
        faction_id: u32::from(faction.get()),
        name: name.clone(),
    }
}

fn result_message(result: &MatchResult) -> pb::MatchResult {
    let MatchResult {
        outcome: sim::Outcome { winner, output },
        lost,
        stopped,
    } = result;
    pb::MatchResult {
        winner: faction_number(*winner),
        stopped: *stopped,
        factions: output
            .iter()
            .zip(lost)
            .enumerate()
            .map(|(index, (&output, &lost))| pb::FactionResult {
                faction_id: u32::from(FactionId::from_index(index).get()),
                output,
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
        RejectReason::QueueFull => pb::RejectReason::QueueFull,
        RejectReason::MatchNotStarted => pb::RejectReason::MatchNotStarted,
        RejectReason::NotYourArmy => pb::RejectReason::NotYourArmy,
        RejectReason::UnknownCommander => pb::RejectReason::UnknownCommander,
        RejectReason::CorpsFull => pb::RejectReason::CorpsFull,
        RejectReason::InvalidSite => pb::RejectReason::InvalidSite,
        RejectReason::MaxLevel => pb::RejectReason::MaxLevel,
        RejectReason::InvalidRoute => pb::RejectReason::InvalidRoute,
        RejectReason::NoHub => pb::RejectReason::NoHub,
        RejectReason::NoPort => pb::RejectReason::NoPort,
        RejectReason::UnknownWork => pb::RejectReason::UnknownWork,
        RejectReason::WorksFull => pb::RejectReason::WorksFull,
        RejectReason::MatchOver => pb::RejectReason::MatchOver,
        RejectReason::SendsFull => pb::RejectReason::SendsFull,
        RejectReason::UnknownSend => pb::RejectReason::UnknownSend,
        RejectReason::Stale => pb::RejectReason::Stale,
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
        ErrorCode::InvalidTimeLimit => pb::ErrorCode::InvalidTimeLimit,
        ErrorCode::WrongScenario => pb::ErrorCode::WrongScenario,
        ErrorCode::TooManyPlayers => pb::ErrorCode::TooManyPlayers,
        ErrorCode::NoVersus => pb::ErrorCode::NoVersus,
        ErrorCode::SlowConsumer => pb::ErrorCode::SlowConsumer,
        ErrorCode::ServerShutdown => pb::ErrorCode::ServerShutdown,
    };
    pb::Error {
        code: i32::from(code),
        message: message.clone(),
        fatal: *fatal,
    }
}
