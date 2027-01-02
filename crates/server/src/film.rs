//! 끝난 판을 다시 돌려 아무 때나 보여 주는 스레드(protocol.md §9).
//!
//! 방은 끝난 판에서 누가 처음 청할 때 `Film`을 하나 띄우고, 청(`Ask`)을 건네기만 한다. 다시 돌리는 일은 모두 이
//! 스레드에서 하므로 방의 다른 일도 다른 방도 기다리지 않는다. 버리면 멈추고 끝난다.
//!
//! 스레드는 두 가지를 차례로 한다.
//!
//! 1. **대조한다.** 기록을 틱 0부터 끝까지 돌리며 해시를 모두 견주고, 마지막 상태가 방이 쥔 끝난 상태와 같은지 본다. 그동안
//!    들어온 청에는 어디까지 왔는지만 답한다. 하나라도 다르면 이 판은 보여 주지 않는다.
//! 2. **보여 준다.** 대조하며 띄엄띄엄 잡아 둔 상태에서 청한 틱까지 앞으로 돌려 뷰를 만든다. 뒤로 가는 것도 같은 길이다.
//!
//! 기록은 읽기만 한다. 파일은 처음에 한 번 다 읽고 닫는다.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Instant;

use persist::{PersistError, Tape};
use sim::{Engine, Hash, State, World};
use tokio::sync::oneshot;
use view::View;

use crate::crew::Place;

/// 판을 돌리는 동안 몇 틱마다 멈추라는 말이 있는지 보는가. 대조할 때는 들어온 청에도 이때 답한다.
const BREATH: u64 = 24;
/// 잡아 두는 상태의 최대 수. 이보다 많아지면 하나 걸러 버리고 간격을 두 배로 한다. 그래서 판이 아무리 길어도 메모리가
/// 정해진 만큼을 넘지 않는다.
const MOST_STILLS: usize = 128;

/// 다시 볼 기록이 어디 있는가.
#[derive(Debug)]
pub(crate) enum Source {
    /// 이 로그 파일에.
    File(PathBuf),
    /// 기록을 남기지 않는 판이 메모리에 모은 것.
    Memory(Tape),
}

/// 다시 볼 판.
#[derive(Debug)]
pub(crate) struct Reel {
    /// 세계. 이 판의 제한 시간이 들어 있다.
    pub(crate) world: World,
    /// 기록.
    pub(crate) source: Source,
    /// 판의 시드.
    pub(crate) seed: u64,
    /// 판이 끝난 틱.
    pub(crate) end: u64,
    /// 그 틱의 상태의 해시. 방이 쥔 상태에서 센 것이다.
    pub(crate) hash: Hash,
}

/// 어느 때를 보여 달라는 청.
#[derive(Debug)]
pub(crate) struct Ask {
    /// 볼 틱. 끝난 틱보다 뒤면 끝난 틱으로 본다.
    pub(crate) tick: u64,
    /// 답할 곳. 같은 사람이 새로 청하면 앞의 것은 답 없이 버린다.
    pub(crate) reply: oneshot::Sender<Watched>,
}

/// 다시 보기의 답.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Watched {
    /// 볼 수 없다: 끝나지 않은 판이거나, 이 판에 앉은 사람이 아니다. 어느 쪽인지는 가리지 않는다.
    Refused,
    /// 아직 대조하고 있다.
    Checking {
        /// 여기까지 왔다.
        checked: u64,
        /// 판이 끝난 틱.
        end: u64,
    },
    /// 다시 돌린 것이 기록과 맞지 않는다. 보여 줄 것이 없다.
    Broken {
        /// 판이 끝난 틱.
        end: u64,
    },
    /// 그때의 전체 지도.
    Shown {
        /// 모두가 보이는 뷰([`View::whole`]).
        view: Box<View>,
        /// 판이 끝난 틱.
        end: u64,
    },
}

/// 다시 돌리는 스레드와 그리로 가는 통로. 버리면 스레드가 끝나기를 기다린다.
#[derive(Debug)]
pub(crate) struct Film {
    end: u64,
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
}

#[derive(Debug, Default)]
struct Shared {
    desk: Mutex<Desk>,
    changed: Condvar,
}

/// 아직 답하지 않은 청.
#[derive(Debug, Default)]
struct Desk {
    /// 사람마다 마지막 것 하나. 막대를 빨리 끌어도, 쏟아부어도 쌓이지 않는다.
    asks: BTreeMap<Place, Ask>,
    closing: bool,
    /// 스레드가 끝났다. 닫는 중이 아닌데 그렇다면 패닉이다.
    gone: bool,
}

impl Shared {
    fn desk(&self) -> MutexGuard<'_, Desk> {
        // 잠근 채 멈추는 코드가 없지만, 멈췄더라도 담긴 것은 온전하다.
        self.desk.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// 스레드가 어떻게 끝나든 그것을 적는다. 적지 않으면 그 뒤의 청이 끝없이 기다린다.
struct Leaving<'a>(&'a Shared);

impl Drop for Leaving<'_> {
    fn drop(&mut self) {
        let mut desk = self.0.desk();
        desk.gone = true;
        desk.asks.clear();
    }
}

impl Film {
    /// 스레드를 띄운다. 곧 돌아온다.
    pub(crate) fn start(reel: Reel) -> Film {
        let shared = Arc::new(Shared::default());
        let given = Arc::clone(&shared);
        let end = reel.end;
        let worker = std::thread::spawn(move || {
            let _leaving = Leaving(&given);
            run(reel, &given);
        });
        Film {
            end,
            shared,
            worker: Some(worker),
        }
    }

    /// `viewer`의 청을 넘긴다. 기다리지 않는다.
    pub(crate) fn ask(&self, viewer: Place, ask: Ask) {
        let mut desk = self.shared.desk();
        if desk.gone {
            // 받는 쪽이 이미 끊었으면 알릴 곳이 없을 뿐이다.
            let _ = ask.reply.send(Watched::Broken { end: self.end });
            return;
        }
        desk.asks.insert(viewer, ask);
        self.shared.changed.notify_one();
    }
}

impl Drop for Film {
    fn drop(&mut self) {
        self.shared.desk().closing = true;
        self.shared.changed.notify_one();
        if self.worker.take().is_some_and(|w| w.join().is_err()) {
            tracing::error!("the thread that replays a finished match panicked");
        }
    }
}

/// 스레드가 하는 일.
fn run(reel: Reel, shared: &Shared) {
    let end = reel.end;
    let started = Instant::now();
    let mut stage = match check(reel, shared) {
        Ok(Some(stage)) => stage,
        Ok(None) => return, // 닫는 중이다
        Err(reason) => {
            tracing::error!(end, %reason, "a finished match cannot be watched again");
            while let Some((_, ask)) = wait(shared, None) {
                let _ = ask.reply.send(Watched::Broken { end });
            }
            return;
        }
    };
    tracing::info!(
        end,
        took = ?started.elapsed(),
        stills = stage.stills.len(),
        every = stage.every,
        "a finished match was replayed, and matches its record"
    );
    let mut last = None;
    while let Some((viewer, ask)) = wait(shared, last) {
        last = Some(viewer);
        if ask.reply.is_closed() {
            continue; // 청한 쪽이 끊었다
        }
        let watched = match stage.show(viewer, ask.tick.min(end), shared) {
            Ok(Some(view)) => Watched::Shown {
                view: Box::new(view),
                end,
            },
            Ok(None) => return, // 닫는 중이다
            Err(reason) => {
                tracing::error!(tick = ask.tick, %reason, "a finished match cannot be shown");
                Watched::Broken { end }
            }
        };
        let _ = ask.reply.send(watched);
    }
}

/// 다음 청을 기다린다. 닫는 중이면 `None`이다. `last` 다음 사람부터 차례로 꺼내므로, 한 사람이 쉴 새 없이 청해도 다른
/// 사람이 밀리지 않는다.
fn wait(shared: &Shared, last: Option<Place>) -> Option<(Place, Ask)> {
    let idle = |desk: &mut Desk| desk.asks.is_empty() && !desk.closing;
    let desk = shared.changed.wait_while(shared.desk(), idle);
    let mut desk = desk.unwrap_or_else(PoisonError::into_inner);
    if desk.closing {
        return None;
    }
    let after = desk.asks.keys().find(|&&viewer| Some(viewer) > last);
    let next = *after.or(desk.asks.keys().next())?;
    desk.asks.remove_entry(&next)
}

/// 기록을 처음부터 끝까지 돌려 대조하고, 보여 줄 준비를 마친다. 닫는 중이면 `None`이다.
fn check(reel: Reel, shared: &Shared) -> Result<Option<Stage>, Mismatch> {
    let Reel {
        world,
        source,
        seed,
        end,
        hash,
    } = reel;
    let mut tape = match source {
        Source::File(path) => Tape::read(&path)?,
        Source::Memory(tape) => tape,
    };
    let mut engine = Engine::new(world);
    let mut state = engine.initial_state(seed);
    let mut stills = vec![state.to_bytes()];
    let mut every = BREATH;
    let mut next = 0;
    while state.tick < end {
        let to = (state.tick + BREATH).min(end);
        tape.play(&mut next, &mut engine, &mut state, to)?;
        if state.tick.is_multiple_of(every) {
            stills.push(state.to_bytes());
            if stills.len() > MOST_STILLS {
                let mut index = 0;
                stills.retain(|_| {
                    index += 1;
                    index % 2 == 1
                });
                every *= 2;
            }
        }
        let mut desk = shared.desk();
        if desk.closing {
            return Ok(None);
        }
        let checked = state.tick;
        for (_, ask) in std::mem::take(&mut desk.asks) {
            let _ = ask.reply.send(Watched::Checking { checked, end });
        }
    }
    if next != tape.len() {
        return Err(Mismatch::Longer);
    }
    let got = state.hash();
    if got != hash {
        return Err(Mismatch::End { got, want: hash });
    }
    tape.keep_commands();
    Ok(Some(Stage {
        engine,
        tape,
        every,
        stills,
        seen: BTreeMap::new(),
    }))
}

/// 다시 돌린 판이 끝난 판과 다르다.
#[derive(Debug, thiserror::Error)]
enum Mismatch {
    /// 기록을 읽지 못했거나 기록의 해시와 다르다.
    #[error(transparent)]
    Record(#[from] PersistError),
    /// 끝난 틱 뒤에도 기록이 있다.
    #[error("the record goes on after the end of the match")]
    Longer,
    /// 마지막 상태가 다르다.
    #[error("the last state hashes to {got}, but the match ended with {want}")]
    End {
        /// 다시 돌린 것.
        got: Hash,
        /// 방이 쥔 것.
        want: Hash,
    },
    /// 잡아 둔 상태를 되살리지 못했다.
    #[error(transparent)]
    Still(#[from] sim::DecodeError),
}

/// 대조를 마친 판.
struct Stage {
    engine: Engine,
    /// 명령만 남은 기록.
    tape: Tape,
    /// `stills`의 간격(틱).
    every: u64,
    /// 잡아 둔 상태. `n`번째가 `n * every`틱이다.
    stills: Vec<Vec<u8>>,
    /// 사람마다 마지막으로 본 상태. 재생하면 여기서 이어 돌린다.
    seen: BTreeMap<Place, State>,
}

impl Stage {
    /// `tick`의 모습. 끝난 틱을 넘지 않는 틱이어야 한다. 닫는 중이면 `None`이다: 아주 긴 판에서는 잡아 둔 상태의 간격도 넓다.
    fn show(
        &mut self,
        viewer: Place,
        tick: u64,
        shared: &Shared,
    ) -> Result<Option<View>, Mismatch> {
        let still = (tick / self.every).min(count(self.stills.len()) - 1);
        let from = still * self.every;
        // 이 사람이 보던 데서 가는 것이 가까우면 거기서부터 돌린다.
        let near = |state: &State| (from..=tick).contains(&state.tick);
        let mut state = match self.seen.remove(&viewer).filter(near) {
            Some(state) => state,
            None => {
                let index = usize::try_from(still).expect("잡아 둔 상태는 많지 않다");
                State::decode(&self.stills[index])?
            }
        };
        let mut next = self.tape.after(&state);
        while state.tick < tick {
            if shared.desk().closing {
                return Ok(None);
            }
            let to = (state.tick + BREATH).min(tick);
            self.tape
                .play(&mut next, &mut self.engine, &mut state, to)?;
        }
        let view = View::whole(&state);
        self.seen.insert(viewer, state);
        Ok(Some(view))
    }
}

fn count(len: usize) -> u64 {
    u64::try_from(len).expect("길이는 u64에 들어간다")
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use sim::{Command, FactionId};

    use super::*;

    fn sample() -> World {
        let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
        data::load(&data, "sample").unwrap()
    }

    fn answer(film: &Film) -> Watched {
        let (reply, answer) = oneshot::channel();
        film.ask(
            Place::first(FactionId::from_index(0)),
            Ask { tick: 10, reply },
        );
        answer.blocking_recv().unwrap()
    }

    /// 메모리의 기록에는 해시가 없다. 끝난 상태가 다르면 그것으로 안다.
    #[test]
    fn a_match_kept_in_memory_is_checked_against_its_last_state() {
        let mut engine = Engine::new(sample());
        let mut state = engine.initial_state(1);
        let surrender = Command {
            faction: FactionId::from_index(0),
            order: sim::Order::Surrender,
        };
        for _ in 0..50 {
            engine.step(&mut state, &[]);
        }
        let mut tape = Tape::default();
        engine.step(&mut state, std::slice::from_ref(&surrender));
        tape.push_commands(51, std::slice::from_ref(&surrender));
        let reel = |tape, hash| Reel {
            world: sample(),
            source: Source::Memory(tape),
            seed: 1,
            end: 51,
            hash,
        };
        let settled = |film: &Film| loop {
            match answer(film) {
                Watched::Checking { .. } => std::thread::yield_now(),
                other => return other,
            }
        };
        let film = Film::start(reel(tape, state.hash()));
        assert!(matches!(settled(&film), Watched::Shown { end: 51, .. }));
        let film = Film::start(reel(Tape::default(), state.hash()));
        assert_eq!(settled(&film), Watched::Broken { end: 51 });
    }

    /// 닫으라고 하면 대조하던 것도 보여 주던 것도 거기서 멈춘다. 방은 스레드가 끝나기를 기다리므로, 끝까지 돌리면 새 판이
    /// 그만큼 늦게 열린다.
    #[test]
    fn closing_stops_the_check_and_the_showing_midway() {
        let reel = || {
            let mut engine = Engine::new(sample());
            let mut state = engine.initial_state(1);
            for _ in 0..50 {
                engine.step(&mut state, &[]);
            }
            Reel {
                world: sample(),
                source: Source::Memory(Tape::default()),
                seed: 1,
                end: 50,
                hash: state.hash(),
            }
        };
        let viewer = Place::first(FactionId::from_index(0));
        let shared = Shared::default();
        let mut stage = check(reel(), &shared).unwrap().unwrap();
        assert_eq!(stage.show(viewer, 10, &shared).unwrap().unwrap().tick, 10);
        shared.desk().closing = true;
        assert!(stage.show(viewer, 20, &shared).unwrap().is_none());
        assert!(check(reel(), &shared).unwrap().is_none());
    }

    /// 한 사람이 쉴 새 없이 청해도 다음 사람의 차례가 온다.
    #[test]
    fn viewers_take_turns() {
        let shared = Shared::default();
        let viewers = [0, 1, 2].map(|i| Place::first(FactionId::from_index(i)));
        let mut last = None;
        let mut order = Vec::new();
        for _ in 0..6 {
            for viewer in viewers {
                let (reply, _) = oneshot::channel();
                shared.desk().asks.insert(viewer, Ask { tick: 0, reply });
            }
            let (viewer, _) = wait(&shared, last).unwrap();
            order.push(viewer);
            last = Some(viewer);
        }
        assert_eq!(order, [viewers, viewers].concat());
    }

    /// 스레드가 뜻밖에 끝나도 청이 끝없이 기다리지 않는다.
    #[test]
    fn a_film_whose_thread_is_gone_still_answers() {
        let film = Film {
            end: 7,
            shared: Arc::default(),
            worker: None,
        };
        drop(Leaving(&film.shared));
        assert_eq!(answer(&film), Watched::Broken { end: 7 });
    }
}
