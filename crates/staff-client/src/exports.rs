//! 브라우저의 자바스크립트가 부르는 함수들.
//!
//! 바이트는 wasm의 메모리에 있는 버퍼 둘로 주고받는다. 넣을 때는 [`input`]이 돌려준 자리에 쓰고 함수를
//! 부른다. 나온 것은 [`output`]의 자리에서 함수가 돌려준 길이만큼 읽는다. 다음 함수를 부르면 두 자리가
//! 바뀔 수 있으므로 그 전에 읽는다. 그래서 이 파일에도 포인터를 따라가는 코드는 없다.
//!
//! 정수 하나를 돌려주는 함수는 0 이상이면 성공이고, −1이면 실패다. 실패하면 까닭(영어)이 `output`에
//! 있고 길이는 [`output_len`]이다.

// `#[unsafe(no_mangle)]`은 같은 이름이 둘이면 위험하다는 뜻의 unsafe다. 이름은 모두 이 파일에 있다.
#![allow(unsafe_code)]

use std::cell::RefCell;
use std::fmt::Display;

use staff::Change;

use crate::{Designator, Session};

/// 인스턴스 하나의 상태.
#[derive(Default)]
struct Instance {
    session: Session,
    /// 화면의 미리보기를 위한 인스턴스에만 있다.
    designator: Option<Designator>,
    input: Vec<u8>,
    output: Vec<u8>,
}

thread_local! {
    static INSTANCE: RefCell<Instance> = RefCell::default();
}

fn with<T>(work: impl FnOnce(&mut Instance) -> T) -> T {
    INSTANCE.with_borrow_mut(work)
}

impl Instance {
    fn answer(&mut self, bytes: Vec<u8>) -> usize {
        self.output = bytes;
        self.output.len()
    }

    fn fail(&mut self, error: impl Display) -> i32 {
        self.output = error.to_string().into_bytes();
        -1
    }
}

/// 다음 함수에 넣을 `len`바이트의 자리.
#[unsafe(no_mangle)]
pub extern "C" fn input(len: usize) -> *mut u8 {
    with(|i| {
        i.input.clear();
        i.input.resize(len, 0);
        i.input.as_mut_ptr()
    })
}

/// 마지막 함수가 낸 바이트의 자리.
#[unsafe(no_mangle)]
pub extern "C" fn output() -> *const u8 {
    with(|i| i.output.as_ptr())
}

/// 마지막 함수가 낸 바이트의 수.
#[unsafe(no_mangle)]
pub extern "C" fn output_len() -> usize {
    with(|i| i.output.len())
}

/// 서버가 보낸 메시지 하나를 넣는다. 새 뷰가 되었으면 1, 아니면 0이다.
#[unsafe(no_mangle)]
pub extern "C" fn receive() -> i32 {
    with(|i| match i.session.receive(&i.input) {
        Ok(new_view) => i32::from(new_view),
        Err(error) => i.fail(error),
    })
}

/// 다음 스냅샷부터 이동과 편입마다 서버의 답을 [`hear`]로 알려 주겠다고 한다.
#[unsafe(no_mangle)]
pub extern "C" fn expect_answers() {
    with(|i| i.session.expect_answers());
}

/// 다음 스냅샷부터, 가까운 걸음이 같은 이동을 미룬다.
#[unsafe(no_mangle)]
pub extern "C" fn defer_far_turns() {
    with(|i| i.session.defer_far_turns());
}

/// 마지막 `Welcome` 뒤로 [`commands`]가 낸 것 가운데 `number`번째(1부터) 이동이나 정지나 편입에 서버의 답이 왔다. 그것을 적용한 뷰를 넣기 전에
/// 부른다.
#[unsafe(no_mangle)]
pub extern "C" fn hear(number: u32) {
    with(|i| i.session.hear(number));
}

/// 계획을 고치는 명령 하나(`StaffOrder`). 받았으면 0, 아니면 `RejectReason`의 번호다.
#[unsafe(no_mangle)]
pub extern "C" fn order() -> i32 {
    with(|i| match i.session.order(&i.input) {
        Ok(()) => 0,
        Err(reason) => i32::from(reason),
    })
}

/// 서버로 보낼 명령(`StaffCommands`)을 내고 길이를 돌려준다.
#[unsafe(no_mangle)]
pub extern "C" fn commands() -> usize {
    with(|i| {
        let bytes = i.session.commands();
        i.answer(bytes)
    })
}

/// 미뤄 둔 이동까지 모두 낸 명령(`StaffCommands`)을 내고 길이를 돌려준다. 판을 떠날 때 부른다.
#[unsafe(no_mangle)]
pub extern "C" fn send_deferred() -> usize {
    with(|i| {
        let bytes = i.session.send_deferred();
        i.answer(bytes)
    })
}

/// 화면이 그릴 계획(`StaffPlan`)을 내고 길이를 돌려준다.
#[unsafe(no_mangle)]
pub extern "C" fn plan() -> usize {
    with(|i| {
        let bytes = i.session.plan();
        i.answer(bytes)
    })
}

/// 서버에 맡길 계획을 낸다. 길이는 [`output_len`]이다. 달라진 것이 없으면 0, 작전이 맡은 땅처럼 저절로 달라진 것뿐이면 1, 정한 것이
/// 달라졌거나 직접 이동이 끝났으면 2다.
#[unsafe(no_mangle)]
pub extern "C" fn keep() -> i32 {
    with(|i| {
        let (change, bytes) = i.session.keep();
        i.answer(bytes);
        match change {
            Change::Nothing => 0,
            Change::Ground => 1,
            Change::Decisions => 2,
        }
    })
}

/// 마지막 `Welcome`에 온 계획을 읽지 못한 까닭을 내고 길이를 돌려준다. 읽었거나 이미 알렸으면 0이다.
#[unsafe(no_mangle)]
pub extern "C" fn forgotten() -> usize {
    with(|i| {
        let why = i.session.forgotten().unwrap_or_default();
        i.answer(why.into_bytes())
    })
}

/// 읽었다고 알릴 `HandedOver`의 번호([`Session::read_handed_over`]). 알릴 것이 없으면 0이다.
#[unsafe(no_mangle)]
pub extern "C" fn read_handed_over() -> u32 {
    with(|i| i.session.read_handed_over().unwrap_or(0))
}

/// 직접 보낸 곳까지 가지 못하게 된 사단의 수([`Session::short`]).
#[unsafe(no_mangle)]
pub extern "C" fn short() -> usize {
    with(|i| i.session.short())
}

/// 대상을 정할 지도(`StaticData`)를 넣는다. 성공하면 0이다. 접속과 상관없다.
#[unsafe(no_mangle)]
pub extern "C" fn chart() -> i32 {
    with(|i| match Designator::new(&i.input) {
        Ok(designator) => {
            i.designator = Some(designator);
            0
        }
        Err(error) => i.fail(error),
    })
}

/// 지금의 전황에서 작전의 대상을 정한다([`Designator::designate`]). `Mission`을 내고 길이를 돌려준다.
/// 맡길 수 없는 곳이면 0이다.
#[unsafe(no_mangle)]
pub extern "C" fn designate() -> i32 {
    with(|i| {
        let Some(designator) = &i.designator else {
            return i.fail("no map yet");
        };
        match designator.designate(&i.input) {
            // 지도의 칸과 변의 수에 묶인 크기라 넘지 않는다.
            Ok(mission) => i32::try_from(i.answer(mission)).unwrap_or(i32::MAX),
            Err(error) => i.fail(error),
        }
    })
}

/// 지금의 전황에서 직접 이동의 길을 찾는다([`Designator::route`]). 칸 번호들을 내고 길이(바이트)를 돌려준다. 갈 수 없으면
/// 0이다.
#[unsafe(no_mangle)]
pub extern "C" fn route() -> i32 {
    with(|i| {
        let Some(designator) = &i.designator else {
            return i.fail("no map yet");
        };
        match designator.route(&i.input) {
            Ok(path) => i32::try_from(i.answer(path)).unwrap_or(i32::MAX),
            Err(error) => i.fail(error),
        }
    })
}
