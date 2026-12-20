//! 엔진의 기준 자료(`testdata/reference/*.txt`)를 만들고 읽고, 러스트 엔진으로 같은 명령을
//! 넣어 틱마다 같은 결과가 나오는지 대조한다(docs/rust-plan.md §6).
//!
//! 기준 자료는 처음에 옛 Go 엔진으로 뽑았고(R1), Go를 지운 뒤로는 러스트 엔진이 같은 바이트로
//! 다시 쓴다. `data` 크레이트의 `tests/reference.rs`가 지금의 엔진이 쓰는 글과 커밋된 파일이
//! 바이트까지 같은지 늘 본다. 규칙을 일부러 바꾸는 날에만 [`REGENERATE`]로 다시 쓴다.
//!
//! 파일 하나가 한 세계에서 돌린 한 판이다. 한 줄에 한 항목이고, 칸은 공백 하나로 나뉜다.
//!
//! ```text
//! world <세계>              데이터의 시나리오, grid-12x8-3-20, grid-mixed-12x8-3-20
//! data <데이터 해시>
//! run <시드> <스크립트 시드> <명령 비율> <틱 수>
//! initial <처음 상태의 해시>
//! tick <n> <해시>           n틱의 step 뒤 상태 해시. 같은 줄에 이어서:
//!   c=<진영>:<종류>:<사단>:<길>       그 step에 넣은 명령, 넣은 순서대로. 종류는 Order::kind의 번호
//!                                     (24는 이동, 25는 정지)이고, 길은 칸의 번호를 `-`로 잇는다
//!   c=<진영>:26:<양>:<길>              보내기
//!   c=<진영>:27:<번호>:                보내기 하나를 거두기
//!   r=<명령 칸>:<사유>                거부된 명령(사유는 RejectReason::code)
//!   d=<사단>@<프로빈스>               소멸한 사단
//! ```

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::fmt::Write as _;

use crate::command::{Command, Death, Order, Rejection};
use crate::engine::Engine;
use crate::id::{DivisionId, FactionId, ProvinceId, SendId};
use crate::testkit::{Script, grid, mixed_grid};
use crate::world::World;

/// 기준 자료(엔진, 뷰, 방 디렉토리)를 모두 다시 쓰는 명령(docs/rust-guide.md §4. `make
/// reference`도 같다). 파일을 쓰는 테스트는 `#[ignore]`가 붙어 있어 보통의 `cargo test`에서는
/// 돌지 않고, `--ignored`로 부를 때만 돈다. 이름이 모두 `write_reference_`로 시작한다.
pub const REGENERATE: &str = "cargo test --workspace --locked write_reference_ -- --ignored";

/// 기준 자료의 세계. 시나리오(`sample`, `generated`)는 로더가 `data/`에서 읽고, 격자 둘은
/// [`built_in_world`]가 만든다.
pub const WORLDS: [&str; 4] = [
    "sample",
    "generated",
    "grid-12x8-3-20",
    "grid-mixed-12x8-3-20",
];

/// 기준 자료의 판 하나를 정하는 값.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Setup {
    /// 방의 시드.
    pub seed: u64,
    /// 명령 스크립트([`Script`])의 시드.
    pub script_seed: u64,
    /// 틱마다 사단 하나가 명령을 받을 확률(‰).
    pub rate: u64,
}

impl Setup {
    /// 기준 자료 파일의 이름: `<세계>-<시드>-<스크립트 시드>-<명령 비율>.txt`.
    pub fn file_name(&self, world: &str) -> String {
        format!(
            "{world}-{}-{}-{}.txt",
            self.seed, self.script_seed, self.rate
        )
    }
}

/// 세계마다 돌리는 세 판. 시드만이 아니라 명령 비율도 다르게 했다.
pub const SETUPS: [Setup; 3] = [
    Setup {
        seed: 42,
        script_seed: 7,
        rate: 30,
    },
    Setup {
        seed: 1,
        script_seed: 11,
        rate: 60,
    },
    Setup {
        seed: 9001,
        script_seed: 3,
        rate: 10,
    },
];

/// 판마다 돌리는 틱 수.
pub const TICKS: u64 = 1500;

/// 격자 세계를 이름으로 만든다. 시나리오의 이름이면 `None`이다(로더로 읽는다).
pub fn built_in_world(name: &str) -> Option<World> {
    match name {
        "grid-12x8-3-20" => Some(grid(12, 8, 3, 20)),
        "grid-mixed-12x8-3-20" => Some(mixed_grid()),
        _ => None,
    }
}

/// 한 세계에서 한 판을 러스트 엔진으로 돌려 기준 자료 파일의 글을 만든다. 형식은 이 모듈의
/// 맨 위에 있다. 명령은 [`Script`]가 만든다.
pub fn run_text(world_name: &str, world: World, setup: Setup) -> String {
    let mut text = String::new();
    // String에 쓰는 write!는 실패하지 않는다. 그래서 결과를 버린다(`let _ =`).
    let _ = writeln!(text, "world {world_name}");
    let _ = writeln!(text, "data {}", world.data_hash());
    let _ = writeln!(
        text,
        "run {} {} {} {TICKS}",
        setup.seed, setup.script_seed, setup.rate
    );
    let mut script = Script::new(&world, setup.script_seed);
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(setup.seed);
    let _ = writeln!(text, "initial {}", state.hash());
    for _ in 0..TICKS {
        let mut commands = script.commands(engine.world(), &state, setup.rate);
        commands.extend(script.sends(engine.world(), &state, 1));
        let result = engine.step(&mut state, &commands);
        let _ = write!(text, "tick {} {}", state.tick, state.hash());
        for command in &commands {
            let (number, path) = match &command.order {
                Order::March {
                    division,
                    path,
                    afresh: false,
                } => (i64::from(division.0), path.as_slice()),
                Order::Halt { division } => (i64::from(division.0), &[][..]),
                Order::Send { path, amount } => (*amount, path.as_slice()),
                Order::CancelSends { sends } => (i64::from(sends[0].0), &[][..]),
                _ => panic!("the script only moves divisions and products"),
            };
            let path: Vec<_> = path.iter().map(|p| p.0.to_string()).collect();
            let _ = write!(
                text,
                " c={}:{}:{}:{}",
                command.faction.get(),
                command.order.kind(),
                number,
                path.join("-")
            );
        }
        for &Rejection { index, reason } in &result.rejections {
            let _ = write!(text, " r={index}:{}", reason.code());
        }
        for &Death { division, location } in &result.deaths {
            let _ = write!(text, " d={}@{}", division.0, location.0);
        }
        text.push('\n');
    }
    text
}

/// 두 글이 처음 어긋나는 줄을 알린다. 같으면 `None`이다. 기준 자료의 테스트가 실패할 때
/// 어디가 달라졌는지 보여 주려고 쓴다.
pub fn first_difference(got: &str, want: &str) -> Option<String> {
    if got == want {
        return None;
    }
    let mut got_lines = got.lines();
    let mut want_lines = want.lines();
    let mut number = 1;
    loop {
        match (got_lines.next(), want_lines.next()) {
            (Some(g), Some(w)) if g == w => number += 1,
            (Some(g), Some(w)) => return Some(format!("line {number}: got `{g}`, want `{w}`")),
            (Some(g), None) => return Some(format!("line {number}: got `{g}`, want the end")),
            (None, Some(w)) => return Some(format!("line {number}: got the end, want `{w}`")),
            // 줄은 모두 같고 줄 끝만 다르다(예: CRLF).
            (None, None) => return Some("the lines are the same but the line ends differ".into()),
        }
    }
}

/// 기준 자료 파일 하나: 한 세계에서 한 번 돌린 판.
#[derive(Debug)]
pub struct Run {
    /// 세계의 이름: [`WORLDS`]의 하나.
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
            let subject = parts.next();
            let path = parts.next().ok_or("missing path")?;
            let provinces = || -> Result<Vec<ProvinceId>, String> {
                let cells = path.split('-');
                cells.map(|p| Ok(ProvinceId(number(Some(p))?))).collect()
            };
            let order = match kind {
                24 => Order::March {
                    division: DivisionId(number(subject)?),
                    path: provinces()?,
                    afresh: false,
                },
                25 => Order::Halt {
                    division: DivisionId(number(subject)?),
                },
                26 => Order::Send {
                    path: provinces()?,
                    amount: number(subject)?,
                },
                27 => Order::CancelSends {
                    sends: Vec::from([SendId(number(subject)?)]),
                },
                _ => return Err(format!("unknown command kind {kind}")),
            };
            tick.commands.push(Command { faction, order });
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
                 the reference again, from the repository root: {REGENERATE}",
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
