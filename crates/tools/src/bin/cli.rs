//! `sandtable-cli`: 종단 점검용 글자 클라이언트.
//!
//! 표준 입력에서 한 줄에 명령 하나를 읽는다.
//!
//! ```text
//! start | pause | resume | speed N | move DIVISION PROVINCE | state | wait MS | quit
//! ```
//!
//! 받은 것은 표준 출력에 찍는다. 델타는 뷰에 적용하며 사건(통제 변화, 전투, 발견, 소멸)만
//! 찍는다.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Context;
use clap::Parser;
use futures_util::{SinkExt, StreamExt};
use prost::Message as _;
use proto::convert::{delta_from_message, view_from_message};
use proto::pb;
use proto::staff::{commands_message, map_from_message, refusal_message};
use sim::{DivisionId, FactionId, PRODUCT, ProvinceId};
use staff::{Order, Staff};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio_tungstenite::tungstenite::Message;
use view::{DivisionView, RemoveReason, View};

/// 명령줄 옵션.
#[derive(Debug, Parser)]
#[command(name = "sandtable-cli", about = "A text client for end-to-end checks")]
struct Options {
    /// Server URL
    #[arg(long, default_value = "ws://127.0.0.1:8080/ws")]
    url: String,
    /// Match ID
    #[arg(long = "match", default_value = "default")]
    match_id: String,
    /// Faction key
    #[arg(long, default_value = "azure")]
    faction: String,
    /// Player name
    #[arg(long, default_value = "cli")]
    name: String,
    /// Session token for reconnecting
    #[arg(long, default_value = "")]
    token: String,
    /// Do not print per-tick events
    #[arg(long)]
    quiet: bool,
}

/// 받은 것으로 아는 판의 모습.
#[derive(Default)]
struct Client {
    match_key: String,
    static_data: pb::StaticData,
    faction: Option<FactionId>,
    view: Option<View>,
    quiet: bool,
}

impl Client {
    fn province(&self, id: ProvinceId) -> String {
        self.static_data
            .provinces
            .get(id.index())
            .map_or_else(|| format!("#{}", id.0), |p| p.key.clone())
    }

    fn faction(&self, id: Option<FactionId>) -> String {
        id.and_then(|f| self.static_data.factions.get(f.index()))
            .map_or_else(|| "-".to_string(), |f| f.key.clone())
    }

    fn division_line(&self, d: &DivisionView) -> String {
        let mut line = format!(
            "div {:<2} {:<8} {:<14} at {}  str {:>5}  org {:>4}",
            d.id.0,
            self.faction(Some(d.faction)),
            d.name,
            self.province(d.province),
            d.strength,
            d.org
        );
        if d.retreating {
            line.push_str("  RETREATING");
        }
        if let Some(own) = &d.own {
            line.push_str(&format!("  got {}", own.received / PRODUCT));
            if let Some(from) = own.entered_from {
                line.push_str(&format!("  ATTACKING from {}", self.province(from)));
            }
            if let Some(last) = own.path.last() {
                line.push_str(&format!("  -> {}", self.province(*last)));
            }
        }
        line
    }

    fn print_state(&self) {
        let Some(view) = &self.view else { return };
        println!(
            "== tick {}, you are {} ==",
            view.tick,
            self.faction(self.faction)
        );
        let stock: i64 = view
            .provinces
            .iter()
            .filter_map(|p| p.own)
            .map(|own| own.stock)
            .sum();
        println!(
            "  products {}, {} made of {} a tick, spent {} on recovery, {} on facilities, {} on new divisions, {} not made for want of room",
            stock / PRODUCT,
            view.faction.made / PRODUCT,
            view.faction.potential / PRODUCT,
            view.faction.repaired / PRODUCT,
            view.faction.built / PRODUCT,
            view.faction.mustered / PRODUCT,
            view.faction.wasted / PRODUCT
        );
        for (i, p) in view.provinces.iter().enumerate() {
            let id = ProvinceId::from_index(i);
            let mut mark = String::new();
            if !p.visible {
                mark.push_str(" (fog)");
            }
            if p.in_battle {
                mark.push_str(" BATTLE");
            }
            let name = self
                .static_data
                .provinces
                .get(i)
                .map_or("", |p| p.name.as_str());
            println!(
                "  {} {:<12} {:<8}{mark}",
                self.province(id),
                name,
                self.faction(p.controller)
            );
        }
        for d in &view.divisions {
            println!("  {}", self.division_line(d));
        }
    }

    /// 사단을 프로빈스로 보내는 명령. 서버는 길을 찾지 않으므로 참모에게 한 번 물어 길을 얻는다.
    fn walk(&self, division: u32, province: &str) -> Result<Vec<pb::Command>, String> {
        let (Some(faction), Some(view)) = (self.faction, &self.view) else {
            return Err("no match yet".into());
        };
        let map = map_from_message(&self.static_data).map_err(|e| e.to_string())?;
        let mut places = self.static_data.provinces.iter();
        let destination = places
            .position(|p| p.key == province)
            .ok_or_else(|| format!("unknown province {province:?}"))?;
        let mut staff = Staff::new(map, faction);
        staff.observe(view);
        let order = Order::Move {
            division: DivisionId(division),
            destination: ProvinceId::from_index(destination),
        };
        staff
            .order(&order)
            .map_err(|refusal| refusal_message(refusal).as_str_name().to_string())?;
        Ok(commands_message(&staff.commands()).commands)
    }

    fn handle(&mut self, message: pb::ServerMessage) -> anyhow::Result<()> {
        use pb::server_message::Msg;
        match message.msg {
            Some(Msg::Welcome(welcome)) => {
                self.match_key = welcome.match_key;
                self.static_data = welcome.r#static.unwrap_or_default();
                self.faction = u8::try_from(welcome.faction_id)
                    .ok()
                    .and_then(FactionId::new);
                let short: String = self
                    .static_data
                    .data_hash
                    .iter()
                    .take(4)
                    .map(|b| format!("{b:02x}"))
                    .collect();
                println!(
                    "welcome: you are {}, token {}, data {short}",
                    self.faction(self.faction),
                    welcome.session_token
                );
            }
            Some(Msg::Snapshot(snapshot)) => {
                self.view = Some(view_from_message(&snapshot)?);
                self.print_state();
            }
            Some(Msg::Delta(delta)) => self.handle_delta(&delta)?,
            Some(Msg::CommandResult(result)) => {
                if result.status == i32::from(pb::CommandStatus::Accepted) {
                    println!(
                        "command {} accepted, applies at tick {}",
                        result.client_seq, result.apply_tick
                    );
                } else {
                    let reason = pb::RejectReason::try_from(result.reason)
                        .map_or("UNKNOWN", |r| r.as_str_name());
                    println!("command {} REJECTED: {reason}", result.client_seq);
                }
            }
            Some(Msg::MatchStatus(status)) => {
                let phase =
                    pb::MatchPhase::try_from(status.phase).map_or("UNKNOWN", |p| p.as_str_name());
                let cause = pb::PauseCause::try_from(status.pause_cause)
                    .map_or("UNKNOWN", |c| c.as_str_name());
                let host = u8::try_from(status.host_faction)
                    .ok()
                    .and_then(FactionId::new);
                println!(
                    "status: {phase} paused={} cause={cause} speed={} tick={} host={} players={}",
                    status.paused,
                    status.speed,
                    status.tick,
                    self.faction(host),
                    status.players.len()
                );
            }
            Some(Msg::Error(error)) => {
                let code =
                    pb::ErrorCode::try_from(error.code).map_or("UNKNOWN", |c| c.as_str_name());
                println!("error: {code} {}", error.message);
            }
            // 이 도구는 혼자 앉는다. 나라를 함께 맡는 사람에게만 오는 것은 찍지 않는다.
            Some(
                Msg::Alive(_)
                | Msg::Charges(_)
                | Msg::PartnerPlans(_)
                | Msg::JoinRequests(_)
                | Msg::HandedOver(_),
            )
            | None => {}
        }
        Ok(())
    }

    fn handle_delta(&mut self, message: &pb::Delta) -> anyhow::Result<()> {
        let delta = delta_from_message(message)?;
        let Some(view) = &self.view else {
            return Ok(());
        };
        if delta.tick != view.tick + 1 {
            println!(
                "!! delta for tick {} after tick {}: reconnect needed",
                delta.tick, view.tick
            );
        }
        // 뷰에 없는 것을 가리키는 델타는 적용하지 않는다(적용하면 멈추거나 뷰가 틀어진다).
        if !delta.fits(view) {
            anyhow::bail!(
                "the delta for tick {} names something the view does not have",
                delta.tick
            );
        }
        if !self.quiet {
            let tick = delta.tick;
            for update in &delta.provinces {
                let old = view.provinces[update.id.index()];
                if old.controller != update.view.controller {
                    println!(
                        "[{tick}] {} now controlled by {}",
                        self.province(update.id),
                        self.faction(update.view.controller)
                    );
                }
                if old.in_battle != update.view.in_battle {
                    println!(
                        "[{tick}] {} battle: {}",
                        self.province(update.id),
                        update.view.in_battle
                    );
                }
            }
            for new in &delta.divisions {
                // 진행도, 병력, 조직력은 틱마다 바뀐다. 사건만 찍는다.
                match view.division(new.id) {
                    None => println!("[{tick}] sighted  {}", self.division_line(new)),
                    Some(old) => {
                        let path_len =
                            |d: &DivisionView| d.own.as_ref().map_or(0, |o| o.path.len());
                        if old.province != new.province
                            || old.retreating != new.retreating
                            || path_len(old) != path_len(new)
                        {
                            println!("[{tick}] update   {}", self.division_line(new));
                        }
                    }
                }
            }
            for removed in &delta.removed {
                let what = match removed.reason {
                    RemoveReason::Destroyed => "DESTROYED",
                    RemoveReason::OutOfSight => "lost sight of",
                };
                println!("[{tick}] {what} div {}", removed.division.0);
            }
        }
        if let Some(view) = &mut self.view {
            view.apply(&delta);
        }
        Ok(())
    }
}

/// 보고 있는 판(`match_key`)을 두고 하는 말. `Hello`에는 판의 이름이 없다.
fn client_message(msg: pb::client_message::Msg, match_key: &str) -> Message {
    let bytes = pb::ClientMessage {
        msg: Some(msg),
        match_key: match_key.into(),
    }
    .encode_to_vec();
    Message::Binary(bytes.into())
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    use pb::client_message::Msg;
    let options = Options::parse();
    let (socket, _) = tokio_tungstenite::connect_async(options.url.as_str())
        .await
        .with_context(|| format!("connecting to {}", options.url))?;
    let (mut sender, mut receiver) = socket.split();
    sender
        .send(client_message(
            Msg::Hello(pb::Hello {
                protocol_version: proto::PROTOCOL_VERSION,
                match_id: options.match_id,
                faction: options.faction,
                player_name: options.name,
                session_token: options.token,
                beside: false,
                scenario: String::new(),
                versus: false,
            }),
            "",
        ))
        .await?;

    // 받기는 따로 돈다. 입력을 기다리는 동안에도 받은 것을 찍는다. 두 쪽이 같은 `Client`를
    // 보므로 `Arc<Mutex<…>>`로 나눠 쥔다.
    let client = Arc::new(Mutex::new(Client {
        quiet: options.quiet,
        ..Client::default()
    }));
    let receiving = {
        let client = Arc::clone(&client);
        tokio::spawn(async move {
            while let Some(frame) = receiver.next().await {
                let bytes = match frame {
                    Ok(Message::Binary(bytes)) => bytes,
                    Ok(Message::Close(_)) | Err(_) => break,
                    Ok(_) => continue,
                };
                let handled = pb::ServerMessage::decode(bytes)
                    .map_err(anyhow::Error::from)
                    .and_then(|m| client.lock().expect("찍는 도중에 멈춘 적이 없다").handle(m));
                if let Err(e) = handled {
                    println!("bad message: {e:#}");
                }
            }
            println!("connection closed");
        })
    };

    let mut seq = 0;
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    while let Some(line) = lines.next_line().await? {
        let words: Vec<&str> = line.split_whitespace().collect();
        let arg = |i: usize| words.get(i).copied().unwrap_or("");
        let messages = match arg(0) {
            "" => continue,
            "start" => vec![Msg::StartMatch(pb::StartMatch {})],
            "pause" | "resume" => vec![Msg::SetPause(pb::SetPause {
                paused: arg(0) == "pause",
            })],
            "speed" => vec![Msg::SetSpeed(pb::SetSpeed {
                speed: arg(1).parse().unwrap_or(0),
            })],
            "move" => {
                let commands = client
                    .lock()
                    .expect("찍는 도중에 멈춘 적이 없다")
                    .walk(arg(1).parse().unwrap_or(0), arg(2));
                match commands {
                    Err(reason) => {
                        println!("move REJECTED: {reason}");
                        continue;
                    }
                    Ok(commands) => commands
                        .into_iter()
                        .map(|command| {
                            seq += 1;
                            Msg::Command(pb::Command {
                                client_seq: seq,
                                ..command
                            })
                        })
                        .collect(),
                }
            }
            "state" => {
                client
                    .lock()
                    .expect("찍는 도중에 멈춘 적이 없다")
                    .print_state();
                continue;
            }
            "wait" => {
                let ms = arg(1).parse().unwrap_or(0);
                tokio::time::sleep(Duration::from_millis(ms)).await;
                continue;
            }
            "quit" => break,
            _ => {
                println!(
                    "commands: start | pause | resume | speed N | move DIVISION PROVINCE | state | wait MS | quit"
                );
                continue;
            }
        };
        let match_key = {
            let client = client.lock().expect("찍는 도중에 멈춘 적이 없다");
            client.match_key.clone()
        };
        for message in messages {
            if let Err(e) = sender.send(client_message(message, &match_key)).await {
                println!("send failed: {e}");
            }
        }
    }
    let _ = sender.send(Message::Close(None)).await;
    receiving.abort();
    Ok(())
}
