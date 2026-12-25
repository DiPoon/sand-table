//! 자동 생산 목록: 남는 생산품으로 무엇을 어디까지 할지(economy.md §12).
//!
//! 플레이어는 아홉 줄([`Line`])의 차례와 목표만 정한다([`ProductionList`]). 참모는 뷰를 보고 그 줄들이
//! 할 일을 만들어 서버에 짓기와 만들기로 시키고, 필요한 칸으로 생산품을 목록의 차례대로 보낸다. 서버는
//! 목록을 모른다.
//!
//! 두 가지를 나눠 두었다.
//!
//! - **무엇을 어디에 시킬지**: `choose.rs`. 위의 줄부터 재고를 떼어 가며 고른다. 재고를 세는 것은
//!   `books.rs`고, 떨어진 허브를 이을 길을 고르는 것은 `connect.rs`, 좁은
//!   구간을 풀 길을 고르는 것은 `jams.rs`다.
//! - **어디에 먼저 보낼지**: `supply.rs`. 목록을 켜지 않아도 돈다.
//!
//! 시킨 일을 따라가는 것은 `follow.rs`다. 플레이어가 손댄 일은 그때부터 플레이어의 것이고, 취소한 일은
//! 다시 시키지 않는다. 다시 접속했을 때 되살리는 것은 `resume.rs`다.

use alloc::collections::BTreeSet;
use alloc::vec::Vec;

use sim::{ArmyId, ByList, Job, ProvinceId, UnitTypeId, WorkId};
use view::View;

use crate::desk::Desk;
use crate::map::Map;
use crate::supply::{Net, Segments};

mod books;
mod choose;
mod connect;
mod follow;
mod jams;
mod resume;
mod supply;

use books::Books;

pub(crate) use resume::{Cancelled, Wishes};
pub use supply::Lack;
pub(crate) use supply::{AskedSend, Supply};

/// 목록을 다시 따지는 간격(틱). 목록을 고치면 다음 뷰에서 바로 따진다.
pub const JUDGE_EVERY: u64 = 6;
/// 시킨 것이 이만큼(틱) 지나도 뷰에 나타나지 않고 거부됐다는 말도 없으면 잃은 것으로 본다. 가장 빠른 배속에서 1초 남짓이다.
/// 그보다 짧게 잡으면, 늦게 닿는 명령을 잊고 같은 것을 또 시킨다.
pub(crate) const LATE: u64 = 24;
/// 한 곳으로 가는 길이 이만큼(틱) 내리 좁아야 넓힌다. 한꺼번에 크게 다쳤을 때 잠깐 모자란 것은 넓힐 까닭이
/// 아니다.
pub const FULL_FOR: u64 = 24;
/// 줄 하나가 함께 벌여 두는 일의 수의 바탕([`ProductionList::works`]). 재고를 여러 일이 조금씩 나눠 쓰면 아무것도
/// 끝나지 않으므로 묶어 둔다. 줄마다 따로 세는 까닭은, 위의 줄이 좁은 구간에 막힌 일로 자리를 다 채워도 그 구간을
/// 넓히는 줄에는 자리가 있어야 하기 때문이다.
///
/// 여기에 만드는 양으로 사단을 몇이나 한꺼번에 만들 수 있는지를 더한다(`Production::at_once`). 정해 둔 수만이면, 그보다
/// 많이 만드는 나라는 남는 것을 다 쓰지 못해 공장이 선다.
pub const MOST_WORKS: usize = 12;
/// 이만큼(틱) 내리 하나도 받지 못한 일은 줄의 자리를 비켜 준다. 생산품이 닿지 않는 것이라, 자리를 쥐고 있으면
/// 닿는 곳에도 시키지 못한다.
pub const STARVED_FOR: u64 = 24;
/// 직접 시킨 일까지 모두 이만큼이면 더 시키지 않는다. 서버의 한도([`sim::MAX_WORKS`])까지 남은 것은 플레이어의
/// 몫이다.
const MOST_IN_ALL: usize = 250;

/// 목록의 줄. 줄마다 남는 생산품으로 하는 일이 하나씩 있다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Line {
    /// 싸우는 사단의 회복.
    Fighting,
    /// 나머지 사단의 회복.
    Resting,
    /// 플레이어가 직접 시킨 일.
    Manual,
    /// 전선 채우기: 지킬 칸보다 사단이 적은 군단에 지키는 사단을 만들어 넣는다.
    Front,
    /// 허브 잇기: 철도망에서 떨어진 우리 허브를 새 철도로 잇는다.
    Connect,
    /// 막힌 철도 풀기: 넓히거나 지름길을 놓는다.
    Rails,
    /// 재고 채우기. 찰 때까지 아래의 줄은 생산품을 쓰지 않는다.
    Stock,
    /// 생산 시설 짓기.
    Factories,
    /// 사단 창설. 군단마다의 수를 정하지 않으면 끝이 없다.
    Raise,
}

impl Line {
    /// 처음 차례.
    pub const STANDARD: [Self; 9] = [
        Self::Fighting,
        Self::Resting,
        Self::Manual,
        Self::Front,
        Self::Connect,
        Self::Rails,
        Self::Stock,
        Self::Factories,
        Self::Raise,
    ];

    /// [`Line::STANDARD`]에서의 칸 번호.
    pub(crate) fn index(self) -> usize {
        match self {
            Self::Fighting => 0,
            Self::Resting => 1,
            Self::Manual => 2,
            Self::Front => 3,
            Self::Connect => 4,
            Self::Rails => 5,
            Self::Stock => 6,
            Self::Factories => 7,
            Self::Raise => 8,
        }
    }

    /// 이 줄이 낸 명령에 붙는 표지([`ByList::mark`]). 0은 어느 줄의 것도 아니다.
    pub(crate) fn mark(self) -> u32 {
        u32::try_from(self.index() + 1).expect("줄은 아홉이다")
    }

    fn of_mark(mark: u32) -> Option<Self> {
        Self::STANDARD.into_iter().find(|line| line.mark() == mark)
    }

    /// 켜고 끌 수 있는가. 사단의 회복에는 늘 보내고, 직접 시킨 일은 하나씩 거둔다: 셋은 차례만 정한다.
    pub fn switchable(self) -> bool {
        !matches!(self, Self::Fighting | Self::Resting | Self::Manual)
    }
}

/// 플레이어가 정한 목록.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProductionList {
    /// 위에서부터의 줄과, 켜 두었는가. [`Line::switchable`]이 아닌 줄은 늘 켜져 있다.
    pub lines: Vec<(Line, bool)>,
    /// 재고를 채울 목표(최대 저장량 대비 ‰).
    pub stock: i64,
    /// 사단 창설의 줄이 만드는 종류.
    pub raise: UnitTypeId,
    /// 사단 창설의 줄이 군단마다 채울 수. 없으면 끝없이 만든다.
    pub per_corps: Option<u32>,
    /// 줄 하나가 함께 벌여 두는 일의 수의 바탕. 처음은 [`MOST_WORKS`]다. 화면에는 고치는 곳이 없다.
    pub works: usize,
}

impl ProductionList {
    /// 재고 목표의 한도(‰). 가득은 목표가 되지 못한다: 닿지 않는 허브가 하나만 있어도 다 차지 않는다.
    pub const STOCK: core::ops::RangeInclusive<i64> = 50..=900;

    /// 처음의 목록: 차례는 [`Line::STANDARD`]이고, 켜고 끄는 줄은 모두 꺼져 있다.
    pub fn standard(map: &Map) -> Self {
        Self {
            lines: Line::STANDARD.map(|l| (l, !l.switchable())).to_vec(),
            stock: 500,
            raise: map.garrison(),
            per_corps: None,
            works: MOST_WORKS,
        }
    }

    /// 줄이 하나씩 다 있고 값이 한도 안인가.
    pub(crate) fn sound(&self, map: &Map) -> bool {
        let mut lines: Vec<_> = self.lines.iter().map(|&(line, _)| line).collect();
        lines.sort_unstable();
        lines == Line::STANDARD
            && self.lines.iter().all(|&(line, on)| on || line.switchable())
            && Self::STOCK.contains(&self.stock)
            && self.raise.index() < map.unit_types.len()
            && self.per_corps != Some(0)
            && (1..=MOST_IN_ALL).contains(&self.works)
    }

    pub(crate) fn on(&self, line: Line) -> bool {
        self.lines.contains(&(line, true))
    }
}

/// 줄 하나가 지금 어떤가. 화면이 그대로 보인다.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Standing {
    /// 어디까지 왔는가.
    pub progress: Progress,
    /// 이 줄의 일이 지난 틱에 받은 생산품(1,000분의 1 단위). 회복의 두 줄은 세지 않는다: 사단마다
    /// 뷰에 있다.
    pub received: i64,
    /// 채운 것과 목표. 전선 채우기는 (만드는 중인 사단, 빈 칸), 허브 잇기는 (잇는 중, 이을 곳), 막힌
    /// 철도는 (푸는 중, 막힌 것), 재고는 (재고, 목표 재고), 사단 창설은 (모자라는 군단에 만드는 중인 사단,
    /// 모자라는 사단)이다.
    pub done: i64,
    /// 목표. `done`의 설명을 본다.
    pub goal: i64,
    /// 끝없는 줄의 아래라 차례가 오지 않는가.
    pub unreached: bool,
    /// 하루 넘게 하나도 받지 못한 일의 수. 줄의 자리를 비켜 줬다.
    pub starved: usize,
    /// 생산품이 닿지 않아 창설을 거둔 허브의 수. 하루 뒤에 다시 본다.
    pub withdrawn: usize,
    /// 위의 줄을 막는 철도를 풀고 있어, 그 줄보다 먼저 받는가.
    pub ahead: bool,
    /// 땅이 이어지지 않거나 너무 멀어, 허브가 가장 많은 무리에 잇지 못하는 허브의 수. 허브 잇기만 센다.
    pub apart: i64,
}

/// 줄이 어디까지 왔는가.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Progress {
    /// 꺼져 있거나 아직 따지지 않았다.
    #[default]
    Off,
    /// 목표를 채웠다.
    Met,
    /// 하고 있다.
    Working,
    /// 차례가 왔고, 하나를 시킬 만큼 생산품이 모이기를 기다린다.
    Saving,
    /// 위의 줄이 다 써서 차례가 오지 않는다.
    Waiting,
    /// 허브가 없어 사단을 만들지 못한다: 군단이 있는 곳에(전선 채우기는 남은 빈 칸에) 이어진, 교전 중이 아닌 허브가
    /// 없다.
    NoHub,
    /// 사단을 넣을 군단이 없다.
    NoCorps,
    /// 실행 중인 전선을 맡은 군단이 없다.
    NoFront,
    /// 직접 시킨 일까지 벌여 둔 일이 너무 많아 더 시키지 않는다.
    Crowded,
    /// 남은 것은 플레이어가 취소한 것뿐이다.
    GivenUp,
    /// 이을 허브가 있지만 생산품이 닿지 않는다: 닿는 허브가 비었고 모이지도 않는다. 사단을 만드는 줄이면, 만들 땅에
    /// 하나를 만들 재고도 공장도 없다.
    Barren,
    /// 칸이 가득 차 멈춘 공장이 있어 더 짓지 않는다. 남는 것은 사단 창설이 쓴다.
    Idle,
}

/// 목록이 시킬 일 하나: 서버에 시키면 같은 내용의 [`Job`]이 된다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Task {
    Factory {
        at: ProvinceId,
        level: u8,
    },
    Rail {
        a: ProvinceId,
        b: ProvinceId,
        level: u8,
    },
    Raise {
        at: ProvinceId,
        unit_type: UnitTypeId,
        /// 없으면 만든 허브에 군단 없이 둔다.
        corps: Option<ArmyId>,
    },
}

impl Task {
    /// 서버의 일을 목록의 말로. 목록이 시키지 않는 것(허브, 철거)이면 없다.
    fn of(job: &Job) -> Option<Self> {
        match *job {
            Job::Factory { at, level } => Some(Self::Factory { at, level }),
            Job::Rail { a, b, level } => Some(Self::Rail { a, b, level }),
            Job::Raise {
                at,
                unit_type,
                army,
                ..
            } => Some(Self::Raise {
                at,
                unit_type,
                corps: army,
            }),
            Job::Hub { .. } | Job::Demolish { .. } => None,
        }
    }

    /// 서버의 일과 같은 것인가. 목표 레벨까지 같아야 한다: 플레이어가 목표를 올리면 다른 일이다.
    fn is(&self, job: &Job) -> bool {
        Self::of(job) == Some(*self)
    }
}

/// 서버에 시켰고 아직 뷰에서 보지 못한 일.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Asked {
    pub line: Line,
    pub task: Task,
    /// 시킨 틱. [`LATE`]틱이 지나도 보이지 않으면 거부된 것이다.
    pub tick: u64,
}

/// 목록이 시켜 서버에 있는 일.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoWork {
    /// 서버가 붙인 번호.
    pub id: WorkId,
    /// 시킨 줄.
    pub line: Line,
    pub(crate) task: Task,
    /// 마지막으로 본, 창설의 진행량. 없어진 일이 다 된 것인지 취소된 것인지 가린다.
    pub(crate) progress: i64,
    /// 마지막으로 받은 틱. 플레이어나 재고 채우기가 멈춘 동안은 받은 것으로 치고, 위의 줄을
    /// 기다리느라 멈춘 동안은 치지 않는다.
    pub(crate) fed: u64,
    /// 이 줄을 막는 철도를 푸는 일이라, 그 줄보다 먼저 받는다([`Production::put_ahead`]).
    pub(crate) ahead: Option<Line>,
    /// 목록이 거두라고 시킨 틱. 플레이어가 취소한 것과 가린다.
    pub(crate) withdrawn: Option<u64>,
}

impl AutoWork {
    /// 하루 내내 하나도 받지 못했는가.
    fn starved(&self, view: &View) -> bool {
        view.tick >= self.fed.saturating_add(STARVED_FOR)
    }
}

/// 생산품이 닿지 않아 창설을 거둔 허브. 이 줄은 하루 동안 거기서 만들지 않는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Avoided {
    pub line: Line,
    pub hub: ProvinceId,
    pub since: u64,
}

/// 플레이어의 일. 직접 시켰거나, 목록의 일에 손댄 것이다. 취소하면 목록이 대신 시키지 않게 따라간다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TheirWork {
    pub id: WorkId,
    pub task: Task,
    pub progress: i64,
    /// 목록이 시켰다가 플레이어가 손댄 것이면, 시킨 줄.
    pub from: Option<Line>,
    /// 손대기 직전에 목록이 거두라고 시켰는가. 없어져도 플레이어가 취소한 것이 아니다.
    pub withdrawn: bool,
}

/// 칸이 가득 차 멈춘 공장의 몫. 만든 것을 버리고 있는 동안에는 공장을 더 짓지 않는다.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Idle {
    /// 만들 수 있는 것 가운데 만들지 못한 몫(100만분의 1)의, 요즘 이틀쯤의 평균.
    pub share: i64,
    /// 그래서 짓지 않고 있는가.
    pub holding: bool,
}

impl Idle {
    /// 평균이 이만큼이면 그만 짓는다.
    const STOP: i64 = 50_000;
    /// 이만큼까지 내려가야 다시 짓는다. 사이를 두지 않으면 켰다 껐다 한다.
    const GO_ON: i64 = 20_000;
    /// 따질 때마다 새 값을 이만큼(몇 분의 1) 섞는다.
    const WEIGHT: i64 = 8;

    /// 만들 수 있는 것 가운데 만들지 못한 몫(100만분의 1).
    fn share_of(potential: i64, wasted: i64) -> i64 {
        // 공장이 많으면 백만을 곱한 값이 i64를 넘는다.
        let wasted = i128::from(wasted.clamp(0, potential.max(0)));
        let share = wasted * 1_000_000 / i128::from(potential.max(1));
        i64::try_from(share).unwrap_or(1_000_000) // 백만을 넘지 않는다
    }

    /// 지난 틱에 만들 수 있던 양과 만들지 못한 양으로 고친다.
    fn note(&mut self, potential: i64, wasted: i64) {
        let now = Self::share_of(potential, wasted);
        self.share += (now - self.share) / Self::WEIGHT;
        let line = if self.holding {
            Self::GO_ON
        } else {
            Self::STOP
        };
        self.holding = self.share >= line;
    }
}

/// 목록이 멈춰 둔 일. 뷰의 [`sim::Hold`]에, 냈지만 아직 보이지 않는 것을 얹었다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Held {
    pub id: WorkId,
    pub stage: Stage,
    pub cause: Cause,
}

/// 왜 멈춰 뒀는가.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cause {
    /// 재고가 목표에 찰 때까지.
    Stock,
    /// 그 칸의 재고가 위의 줄의 몫이라, 차례가 올 때까지.
    Turn,
}

impl Cause {
    /// 멈추고 잇는 명령에 붙는 표지. 일에 남아([`sim::Hold::ByList`]), 왜 멈췄는지를 뷰에서 다시 안다.
    pub(crate) fn mark(self) -> ByList {
        let mark = match self {
            Self::Stock => 1,
            Self::Turn => 2,
        };
        ByList {
            mark,
            aim: [None; 2],
        }
    }

    fn of_mark(mark: u32) -> Option<Self> {
        let all = [Self::Stock, Self::Turn];
        all.into_iter().find(|cause| cause.mark().mark == mark)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stage {
    /// 멈추라고 시켰다(시킨 틱).
    Pausing(u64),
    /// 멈춰 있다.
    Paused,
    /// 다시 하라고 시켰다(시킨 틱).
    Resuming(u64),
    /// 멈춰 둔 것을 플레이어가 다시 하게 했다. 끝날 때까지 멈추지 않는다.
    Freed,
}

/// 플레이어가 취소해 다시 시키지 않는 것. 줄을 껐다 켜면 잊는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GivenUp {
    Factory(ProvinceId),
    /// 이 줄이 이 변을 짓거나 넓히지 않는다.
    Rail(Line, ProvinceId, ProvinceId),
    /// 이 군단에 이 줄이 사단을 만들지 않는다. 군단이 없으면 군단 없이 만들지 않는다.
    Corps(Line, Option<ArmyId>),
}

/// 취소한 것으로 본 일 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Doubt {
    pub id: WorkId,
    /// 뷰에서 없어진 틱.
    pub gone: u64,
    /// 그래서 다시 시키지 않기로 한 것.
    pub what: GivenUp,
}

impl GivenUp {
    fn of(task: Task, line: Line) -> Self {
        match task {
            Task::Factory { at, .. } => Self::Factory(at),
            Task::Rail { a, b, .. } => Self::Rail(line, a, b),
            Task::Raise { corps, .. } => Self::Corps(line, corps),
        }
    }

    fn of_corps(self, army: ArmyId) -> bool {
        matches!(self, Self::Corps(_, Some(corps)) if corps == army)
    }

    fn line(self) -> Line {
        match self {
            Self::Factory(_) => Line::Factories,
            Self::Rail(line, ..) | Self::Corps(line, _) => line,
        }
    }
}

/// 새 사단을 받게 한 군단.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Receiver {
    /// 군단.
    pub army: ArmyId,
    /// 마지막으로 따졌을 때 어땠는가. 받지 못하고 있으면 그 까닭이다. 사단 창설의 줄이 꺼져 있으면 [`Progress::Off`]다.
    pub progress: Progress,
}

/// 군단 하나에 정해 둔 것. 서버가 그 군단을 해체하기를 기다리는 동안 치워 둔다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Aside {
    army: ArmyId,
    receiver: Option<Receiver>,
    favored: bool,
    given_up: Vec<GivenUp>,
}

/// 플레이어가 취소한 허브 잇기의 길. 양쪽은 어디로도 다시 잇지 않는다. 줄을 껐다 켜면 잊는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RefusedLink {
    /// 양쪽의 허브. 취소할 때 철도로 이어져 있던 것 모두다.
    pub sides: (Vec<ProvinceId>, Vec<ProvinceId>),
    /// 취소한 변.
    pub edges: Vec<(ProvinceId, ProvinceId)>,
}

/// 플레이어가 취소한, 좁은 구간을 푸는 길. 이 칸으로는 길을 더 내지 않는다. 줄을 껐다 켜면 잊는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RefusedRelief {
    /// 더 받으려던 칸.
    pub at: ProvinceId,
    /// 취소한 변.
    pub edges: Vec<(ProvinceId, ProvinceId)>,
}

/// 목록과, 그것으로 시킨 일의 기억. 플레이어가 정한 것만 맡긴다([`Wishes`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Production {
    pub list: ProductionList,
    /// 플레이어가 이 판에서 목록을 한 번이라도 고쳤는가. 아니면 서버에 일을 시키지도 멈추지도 않는다.
    /// 보급은 그래도 돈다.
    pub engaged: bool,
    /// 마지막으로 본 틱.
    pub seen: Option<u64>,
    /// 마지막으로 따진 틱. 없으면 다음 뷰에서 따진다.
    pub judged: Option<u64>,
    /// 지금까지 본 가장 큰 일 번호.
    pub last_work: WorkId,
    pub asked: Vec<Asked>,
    /// 번호 순이다.
    pub own: Vec<AutoWork>,
    pub avoided: Vec<Avoided>,
    pub theirs: Vec<TheirWork>,
    pub held: Vec<Held>,
    /// 플레이어가 취소하라고 낸 일 가운데 아직 뷰에 있는 것. 뷰에서 없어지면 그 까닭을 이것으로 안다. 답을 듣기 전에
    /// 새로고침할 수 있으므로 낼 때부터 적고, 함께 맡긴다. 서버가 접수했다고 들었으면 참이다.
    pub cancelled: Vec<(WorkId, bool)>,
    /// 답을 듣기 전에 없어져, 취소한 것으로 본 일. 답을 들으면 정한다. 다시 들어오면 답은 오지 않으므로 맡기지 않는다.
    pub doubts: Vec<Doubt>,
    pub given_up: Vec<GivenUp>,
    /// 허브 잇기가 놓고 있는 변마다, 이으려던 두 허브.
    pub joining: Vec<((ProvinceId, ProvinceId), (ProvinceId, ProvinceId))>,
    pub refused: Vec<RefusedLink>,
    /// 좁은 구간을 푸느라 짓고 있는 변마다, 더 받게 될 칸.
    pub relieving: Vec<((ProvinceId, ProvinceId), ProvinceId)>,
    pub unrelieved: Vec<RefusedRelief>,
    /// 새 사단을 받게 한 군단. 번호 순이다.
    pub receivers: Vec<Receiver>,
    /// 서버에 해체하라고 한 군단에 정해 둔 것. 거부되면 되돌린다([`Production::give_back`]).
    pub aside: Vec<Aside>,
    /// 모든 군단이 받는가. 상대 나라의 참모만 그렇다.
    pub all_receive: bool,
    /// 자동 보급.
    pub supply: Supply,
    /// 공장이 얼마나 멈춰 있는가.
    pub idle: Idle,
    /// 사단 창설의 줄이 마지막으로 따질 때 쓸 수 있던 허브. 이 허브가 든 땅에서만 그 줄이 남는 것을 쓴다.
    pub musters: BTreeSet<ProvinceId>,
    /// 줄마다 지금 어떤가. 칸 번호는 [`Line::index`]다.
    pub standings: [Standing; 9],
}

impl Production {
    pub(crate) fn new(map: &Map) -> Self {
        Self {
            list: ProductionList::standard(map),
            engaged: false,
            seen: None,
            judged: None,
            last_work: WorkId(0),
            asked: Vec::new(),
            own: Vec::new(),
            avoided: Vec::new(),
            theirs: Vec::new(),
            held: Vec::new(),
            cancelled: Vec::new(),
            doubts: Vec::new(),
            given_up: Vec::new(),
            joining: Vec::new(),
            refused: Vec::new(),
            relieving: Vec::new(),
            unrelieved: Vec::new(),
            receivers: Vec::new(),
            aside: Vec::new(),
            all_receive: false,
            supply: Supply::default(),
            idle: Idle::default(),
            musters: BTreeSet::new(),
            standings: Default::default(),
        }
    }

    /// 목록을 바꾼다. 끈 줄이 이미 시킨 일은 그대로 간다. 다시 켠 줄은 취소된 것을 잊는다.
    pub(crate) fn set(&mut self, list: &ProductionList) {
        let before = core::mem::replace(&mut self.list, list.clone());
        let list = &self.list;
        let turned_on = |line| list.on(line) && !before.on(line);
        self.given_up.retain(|g| !turned_on(g.line()));
        if turned_on(Line::Connect) {
            self.refused.clear();
        }
        if turned_on(Line::Rails) {
            self.unrelieved.clear();
        }
        self.engaged = true;
        self.judged = None;
    }

    /// 새 사단을 이 군단에 넣거나 그만 넣는다. 플레이어가 취소해 건너뛰던 것이면 잊는다.
    pub(crate) fn receive(&mut self, army: ArmyId, on: bool) {
        let skipped = [Some(army), None].map(|corps| GivenUp::Corps(Line::Raise, corps));
        self.given_up.retain(|g| !skipped.contains(g));
        let progress = Progress::Off;
        match (self.receivers.binary_search_by_key(&army, |r| r.army), on) {
            (Err(at), true) => self.receivers.insert(at, Receiver { army, progress }),
            (Ok(at), false) => drop(self.receivers.remove(at)),
            _ => {}
        }
        self.judged = None;
    }

    /// 그 군단에 대해 그만둔 것(플레이어가 취소한 창설)을 잊는다.
    pub(crate) fn forget_given_up(&mut self, army: ArmyId) {
        self.given_up.retain(|g| !g.of_corps(army));
    }

    /// 군단이 해체됐다. 그 군단에 정해 둔 것을 모두 잊는다.
    pub(crate) fn forget_corps(&mut self, army: ArmyId) {
        self.receivers.retain(|r| r.army != army);
        self.supply.favored.retain(|&a| a != army);
        self.forget_given_up(army);
        self.aside.retain(|a| a.army != army);
        self.judged = None;
    }

    /// 서버에 군단을 해체하라고 했다. 정해 둔 것을 치워 둔다.
    pub(crate) fn set_aside(&mut self, army: ArmyId) {
        let given_up = self.given_up.iter().copied();
        let aside = Aside {
            army,
            receiver: self.receivers.iter().find(|r| r.army == army).copied(),
            favored: self.supply.favored.contains(&army),
            given_up: given_up.filter(|g| g.of_corps(army)).collect(),
        };
        self.forget_corps(army);
        self.aside.push(aside);
    }

    /// 군단이 해체되지 않았다. 치워 둔 것을 되돌린다.
    pub(crate) fn give_back(&mut self, army: ArmyId) {
        let Some(at) = self.aside.iter().position(|a| a.army == army) else {
            return;
        };
        let aside = self.aside.remove(at);
        if let Some(receiver) = aside.receiver {
            self.receive(army, true);
            // 다음 뷰까지 앞서 따진 까닭을 그대로 보인다.
            let mut all = self.receivers.iter_mut();
            if let Some(own) = all.find(|r| r.army == army) {
                *own = receiver;
            }
        }
        if aside.favored {
            self.supply.favor(army, true);
        }
        for what in aside.given_up {
            if !self.gave_up(what) {
                self.given_up.push(what);
            }
        }
    }

    /// 새 뷰를 보고, 시킨 일을 따라가고, 때가 되었으면 다시 따져 보낼 것을 정한다. 서버에 시킬 것은 `out`에
    /// 더한다. `desk`는 이 뷰까지 따라간 계획이다: 군단의 전선을 본다.
    pub(crate) fn observe(
        &mut self,
        map: &Map,
        segments: &Segments,
        desk: &Desk,
        view: &View,
        out: &mut Vec<sim::Order>,
    ) {
        if self.seen == Some(view.tick) {
            return; // 이 뷰로는 벌써 따졌다
        }
        let elapsed = self.seen.map_or(0, |tick| view.tick.saturating_sub(tick));
        self.follow(map, desk.faction, view, elapsed);
        self.supply.follow(view);
        self.seen = Some(view.tick);
        self.weigh(map, segments, desk, view, out);
        self.measure(view);
    }

    /// 때가 되었으면 보낼 것과 시킬 일을 따진다.
    fn weigh(
        &mut self,
        map: &Map,
        segments: &Segments,
        desk: &Desk,
        view: &View,
        out: &mut Vec<sim::Order>,
    ) {
        let due = self
            .judged
            .is_none_or(|tick| view.tick >= tick.saturating_add(JUDGE_EVERY));
        let judging = self.engaged && (due || self.overdrawn(map, view));
        if judging || self.supply.due(view.tick) {
            let stale = self.stale_sends(map, desk.faction, view);
            let kept = view.sends.iter().filter(|s| !stale.contains(&s.id));
            let asked = self.supply.pending();
            let mut net = Net::of(map, segments, view, kept.chain(&asked));
            self.ship(map, desk.faction, view, &mut net, stale, out);
            // 보낼 것을 다 정한 장부로 따진다. 그래야 어느 구간이 찼는지 보인다.
            if judging {
                let books = Books::of(map, view);
                if due {
                    // 재고가 목표 아래로 내려가 때 없이 따질 때는 섞지 않는다. 아니면 평균의 길이가 달라진다.
                    let (potential, wasted) = self.idle_of(map, view, &books);
                    self.idle.note(potential, wasted);
                }
                self.judge(map, desk, view, &net, books, out);
                self.judged = Some(view.tick);
            }
        }
    }

    /// 지난 틱에 만들 수 있던 양과 만들지 못한 양. 사단 창설이 쓸 수 없는 땅([`Self::musters`])의 것은 뺀다: 거기서 버리는
    /// 것을 세면, 본토의 공장이 모두 돌아도 더 짓지 않는다.
    fn idle_of(&self, map: &Map, view: &View, books: &Books) -> (i64, i64) {
        let (mut potential, mut wasted) = (view.faction.potential, view.faction.wasted);
        if self.musters.is_empty() {
            return (potential, wasted); // 아직 모른다
        }
        let spends: BTreeSet<_> = self.musters.iter().map(|&hub| books.pool(hub)).collect();
        for (index, province) in view.provinces.iter().enumerate() {
            let pool = books.pool(ProvinceId::from_index(index));
            let (Some(own), Some(_)) = (province.own, pool) else {
                continue;
            };
            if province.factory == 0 || spends.contains(&pool) {
                continue;
            }
            let output = Map::at_level(&map.economy.factory_output, province.factory);
            let room = map.economy.storage(province.hub) - own.stock;
            potential -= output;
            wasted -= output - output.min(room);
        }
        // 뷰의 재고로 어림한 것이라 조금 어긋날 수 있다.
        (potential.max(0), wasted.max(0))
    }

    /// 줄마다 지난 틱에 받은 것을 센다.
    fn measure(&mut self, view: &View) {
        for standing in &mut self.standings {
            standing.received = 0;
        }
        for work in &view.faction.works {
            let line = self.line_of(work.id);
            self.standings[line.index()].received += work.received;
        }
        for standing in &mut self.standings {
            (standing.starved, standing.withdrawn, standing.ahead) = (0, 0, false);
        }
        for own in self.own.iter().filter(|o| o.withdrawn.is_none()) {
            let standing = &mut self.standings[own.line.index()];
            standing.starved += usize::from(own.starved(view));
            standing.ahead |= own.ahead.is_some();
        }
        for avoided in &self.avoided {
            self.standings[avoided.line.index()].withdrawn += 1;
        }
    }

    /// 플레이어가 취소해 이 줄이 다시 시키지 않는 것의 수.
    pub(crate) fn given_up(&self, line: Line) -> usize {
        let links = match line {
            Line::Connect => self.refused.len(),
            Line::Rails => self.unrelieved.len(),
            _ => 0,
        };
        links + self.given_up.iter().filter(|g| g.line() == line).count()
    }

    /// 일이 드는 줄. 목록이 시키지 않은 것은 직접 시킨 일이다.
    fn line_of(&self, id: WorkId) -> Line {
        self.auto(id)
            .map_or(Line::Manual, |index| self.own[index].line)
    }

    fn auto(&self, id: WorkId) -> Option<usize> {
        self.own.binary_search_by_key(&id, |o| o.id).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::Idle;

    /// 생산량이 가장 큰 공장이 로더가 받는 칸마다 있어도, 만들지 못한 몫을 재다 넘치지 않는다.
    #[test]
    fn the_share_of_idle_factories_does_not_overflow() {
        let potential = (1 << 24) * 1_000_000 * sim::PRODUCT;
        for (wasted, holding) in [(potential, true), (potential / 2, true), (0, false)] {
            let mut idle = Idle::default();
            for _ in 0..100 {
                idle.note(potential, wasted);
            }
            assert_eq!(idle.holding, holding, "{wasted}");
            assert!((0..=1_000_000).contains(&idle.share));
        }
    }
}
