//! 메모리에 둔 기록([`Tape`]). 끝난 판을 다시 볼 때, 기록을 남긴 판과 남기지 않은 판이 여기서 같은 모양이 된다.
//!
//! 레코드는 로그 파일에 적는 본문의 바이트 그대로 둔다. 풀어 둔 명령([`Command`])의 절반 남짓이라 긴 판에서 메모리가
//! 적게 든다.

use std::path::Path;

use sim::{Command, Engine, State};

use crate::error::PersistError;
use crate::log::{COMMANDS, Record, commands_payload, read_log};
use crate::replay::{advance, check_order, replay};

/// 한 판의 기록. 틱의 차례로 있다.
#[derive(Debug, Default)]
pub struct Tape {
    /// (틱, 레코드의 본문).
    records: Vec<(u64, Box<[u8]>)>,
}

impl Tape {
    /// 로그 파일을 읽어 온다. 파일에는 아무것도 쓰지 않는다.
    pub fn read(path: &Path) -> Result<Tape, PersistError> {
        let records = read_log(path)?.records;
        for pair in records.windows(2) {
            check_order(&pair[0], &pair[1])?;
        }
        let packed = |r: Record| (r.tick(), r.encode().into_boxed_slice());
        Ok(Tape {
            records: records.into_iter().map(packed).collect(),
        })
    }

    /// 한 틱의 명령을 더한다. 틱의 차례로 부른다. 명령이 없으면 남기지 않는다.
    pub fn push_commands(&mut self, tick: u64, commands: &[Command]) {
        if !commands.is_empty() {
            let payload = commands_payload(tick, commands).into_boxed_slice();
            self.records.push((tick, payload));
        }
    }

    /// 레코드의 수.
    pub fn len(&self) -> usize {
        self.records.len()
    }

    /// 레코드가 하나도 없는가.
    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// 명령만 남긴다. 해시를 다 대조한 다음에 부르면, 그 뒤로는 해시를 다시 세지 않고 돌린다.
    pub fn keep_commands(&mut self) {
        self.records
            .retain(|(_, payload)| payload.first() == Some(&COMMANDS)); // 본문은 종류로 시작한다
    }

    /// `state`의 틱보다 뒤인 첫 레코드의 자리.
    pub fn after(&self, state: &State) -> usize {
        self.records
            .partition_point(|&(tick, _)| tick <= state.tick)
    }

    /// `next`번째 레코드부터 적용해 `state`를 틱 `to`까지 돌린다. 지나는 해시와 제한 시간은 대조한다. `next`는 다음에
    /// 적용할 레코드로 옮긴다.
    ///
    /// 처음부터 돌리면 `next`는 0에서, 도중의 상태에서 이어 돌리면 [`Tape::after`]에서 시작한다.
    pub fn play(
        &self,
        next: &mut usize,
        engine: &mut Engine,
        state: &mut State,
        to: u64,
    ) -> Result<(), PersistError> {
        while let Some((tick, payload)) = self.records.get(*next) {
            if *tick > to {
                break;
            }
            replay(engine, state, std::slice::from_ref(&decode(payload)))?;
            *next += 1;
        }
        while state.tick < to {
            advance(engine, state, &[], to)?;
        }
        Ok(())
    }
}

fn decode(payload: &[u8]) -> Record {
    Record::decode(payload).expect("우리가 방금 적은 바이트다")
}
