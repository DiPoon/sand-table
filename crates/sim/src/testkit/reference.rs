//! Go 엔진으로 뽑은 기준 자료(`testdata/reference/*.txt`)를 읽고, 러스트 엔진으로 같은
//! 명령을 넣어 틱마다 같은 결과가 나오는지 대조한다(docs/rust-plan.md §6).
//!
//! 파일 형식은 Go 쪽 `server/internal/sim/reference_test.go`의 주석에 있다. 한 줄에
//! 한 항목이고, 칸은 공백 하나로 나뉜다.
//!
//! ```text
//! world sample
//! data <데이터 해시>
//! run <시드> <스크립트 시드> <명령 비율> <틱 수>
//! initial <처음 상태의 해시>
//! tick 1 <해시> c=<진영>:<종류>:<사단>:<목적지> … r=<명령 칸>:<사유> … d=<사단>@<프로빈스> …
//! ```

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use crate::command::{Command, Death, Order, Rejection};
use crate::engine::Engine;
use crate::id::{DivisionId, FactionId, ProvinceId};
use crate::world::World;

/// 기준 자료를 다시 뽑는 명령. 레포의 루트에서 돈다(docs/rust-guide.md §4).
pub const REGENERATE: &str = "cd server && SANDTABLE_REFERENCE_DIR=$PWD/../testdata/reference \
                              go test -count=1 ./internal/sim -run TestWriteReference";

/// 기준 자료 파일 하나: 한 세계에서 한 번 돌린 판.
#[derive(Debug)]
pub struct Run {
    /// 세계의 이름: `data/scenarios/` 아래의 시나리오, 또는 `grid-12x8-3-20`.
    pub world: String,
    /// 세계의 데이터 해시(16진수).
    pub data_hash: String,
    /// 방의 시드.
    pub seed: u64,
    /// 처음 상태의 해시(16진수).
    pub initial: String,
    /// 틱마다 하나.
    pub ticks: Vec<Tick>,
}

/// 한 틱의 입력과 기대하는 결과.
#[derive(Debug)]
pub struct Tick {
    /// 틱 번호.
    pub number: u64,
    /// 이 틱의 `step` 뒤 상태 해시(16진수).
    pub hash: String,
    /// `step`에 넣은 명령.
    pub commands: Vec<Command>,
    /// 거부된 명령: (명령의 칸 번호, 거부 사유의 번호).
    pub rejections: Vec<(usize, u8)>,
    /// 소멸한 사단: (사단 번호, 프로빈스 번호).
    pub deaths: Vec<(u32, u32)>,
}

/// 파일을 읽는다. 형식이 틀리면 몇째 줄이 왜 틀렸는지 알린다.
pub fn parse(text: &str) -> Result<Run, String> {
    let mut lines = text.lines().enumerate();
    let mut header = |word: &str| -> Result<Vec<String>, String> {
        let (n, line) = lines
            .next()
            .ok_or_else(|| format!("missing `{word}` line"))?;
        let mut fields = line.split(' ');
        if fields.next() != Some(word) {
            return Err(format!("line {}: expected `{word}`", n + 1));
        }
        Ok(fields.map(ToString::to_string).collect())
    };
    let world = header("world")?.concat();
    let data_hash = header("data")?.concat();
    let run = header("run")?;
    let seed = run
        .first()
        .and_then(|s| s.parse().ok())
        .ok_or("bad `run` line")?;
    let initial = header("initial")?.concat();

    let mut ticks = Vec::new();
    for (n, line) in lines {
        ticks.push(parse_tick(line).map_err(|e| format!("line {}: {e}", n + 1))?);
    }
    Ok(Run {
        world,
        data_hash,
        seed,
        initial,
        ticks,
    })
}

fn parse_tick(line: &str) -> Result<Tick, String> {
    let mut fields = line.split(' ');
    if fields.next() != Some("tick") {
        return Err("expected `tick`".into());
    }
    let tick_number = number(fields.next())?;
    let hash = fields.next().ok_or("missing hash")?.to_string();
    let mut tick = Tick {
        number: tick_number,
        hash,
        commands: Vec::new(),
        rejections: Vec::new(),
        deaths: Vec::new(),
    };
    for field in fields {
        if let Some(c) = field.strip_prefix("c=") {
            let mut parts = c.split(':');
            let faction = FactionId::new(number(parts.next())?).ok_or("faction 0")?;
            let kind: u8 = number(parts.next())?;
            if kind != 1 {
                return Err(format!("unknown command kind {kind}"));
            }
            tick.commands.push(Command {
                faction,
                order: Order::Move {
                    division: DivisionId(number(parts.next())?),
                    destination: ProvinceId(number(parts.next())?),
                },
            });
        } else if let Some(r) = field.strip_prefix("r=") {
            let (index, reason) = r.split_once(':').ok_or("bad rejection")?;
            tick.rejections
                .push((number(Some(index))?, number(Some(reason))?));
        } else if let Some(d) = field.strip_prefix("d=") {
            let (id, at) = d.split_once('@').ok_or("bad death")?;
            tick.deaths.push((number(Some(id))?, number(Some(at))?));
        } else {
            return Err(format!("unknown field `{field}`"));
        }
    }
    Ok(tick)
}

fn number<T: core::str::FromStr>(field: Option<&str>) -> Result<T, String> {
    let field = field.ok_or("missing number")?;
    field.parse().map_err(|_| format!("bad number `{field}`"))
}

/// 기준 자료와 처음 어긋난 곳.
#[derive(Debug)]
pub struct Mismatch {
    /// 어긋난 틱. 처음 상태나 데이터 해시면 0.
    pub tick: u64,
    /// 무엇이 어떻게 달랐는가.
    pub what: String,
}

/// 기준 자료의 명령을 러스트 엔진에 차례로 넣어, 모든 틱의 해시·거부·소멸이 같은지 본다.
/// 처음 어긋난 틱에서 멈추고 그 틱을 알려 준다.
pub fn replay(world: World, run: &Run) -> Result<(), Mismatch> {
    let data_hash = world.data_hash().to_string();
    // 데이터 해시가 다르면 엔진이 아니라 세계가 바뀐 것이다: 맵을 다시 만들었거나
    // 데이터 파일을 고쳤다. 일부러 바꾼 것이면 기준 자료를 다시 뽑으면 되므로, 그 명령을
    // 실패 메시지에 넣는다.
    if data_hash != run.data_hash {
        return Err(Mismatch {
            tick: 0,
            what: format!(
                "data hash {data_hash}, want {}: the world changed after testdata/reference \
                 was written. If that was on purpose (a regenerated map, edited data), write \
                 the reference again with the Go engine: {REGENERATE}",
                run.data_hash
            ),
        });
    }
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(run.seed);
    let initial = state.hash().to_string();
    if initial != run.initial {
        return Err(Mismatch {
            tick: 0,
            what: format!("initial state hash {initial}, want {}", run.initial),
        });
    }
    for tick in &run.ticks {
        let result = engine.step(&mut state, &tick.commands);
        let fail = |what: String| Mismatch {
            tick: tick.number,
            what,
        };
        if state.tick != tick.number {
            return Err(fail(format!("state is at tick {}", state.tick)));
        }
        let rejections: Vec<(usize, u8)> = result
            .rejections
            .iter()
            .map(|&Rejection { index, reason }| (index, reason.code()))
            .collect();
        if rejections != tick.rejections {
            return Err(fail(format!(
                "rejections {rejections:?}, want {:?}",
                tick.rejections
            )));
        }
        let deaths: Vec<(u32, u32)> = result
            .deaths
            .iter()
            .map(|&Death { division, location }| (division.0, location.0))
            .collect();
        if deaths != tick.deaths {
            return Err(fail(format!("deaths {deaths:?}, want {:?}", tick.deaths)));
        }
        let hash = state.hash().to_string();
        if hash != tick.hash {
            return Err(fail(format!("state hash {hash}, want {}", tick.hash)));
        }
    }
    Ok(())
}
