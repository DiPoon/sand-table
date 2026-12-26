//! 플레이어가 계획을 고치는 명령과, 받지 못하는 까닭.

use alloc::vec::Vec;

use sim::{ArmyId, CorpsRef, DivisionId, Membership, ProvinceId, WorkId};

use crate::army::Stance;
use crate::objectives::Task;
use crate::production::ProductionList;

/// 쌓아 둘 수 있는 다음 목적지의 수. 지금 가는 곳은 세지 않는다.
pub const MAX_WAYPOINTS: usize = 8;

/// 계획을 고치는 명령 하나. 화면의 조작 하나가 이것 하나가 된다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Order {
    /// 사단을 목적지로 보낸다. 목적지가 지금 위치면 멈춘다.
    Move {
        /// 보낼 사단.
        division: DivisionId,
        /// 목적지.
        destination: ProvinceId,
    },
    /// 사단에 직접 내린 명령과 쌓아 둔 목적지를 거두고 군단의 지휘로 돌려보낸다. 적 칸에서 싸우던
    /// 사단은 물러나되, 군단의 작전이 그 칸을 치고 있으면 계속 싸운다. 직접 받은 명령이 없으면 아무것도
    /// 바꾸지 않는다.
    Recall {
        /// 사단.
        division: DivisionId,
    },
    /// 지금 가는 곳 다음에 들를 곳을 더한다. 직접 받은 명령이 없는 사단이면 [`Order::Move`]와 같다.
    MoveNext {
        /// 보낼 사단.
        division: DivisionId,
        /// 다음 목적지.
        destination: ProvinceId,
    },
    /// 작전 하나를 목록 끝에 등록한다.
    Queue {
        /// 지휘 조직.
        army: ArmyId,
        /// 다음에 붙을 것으로 기대하는 조직별 번호. 1부터다.
        order_id: u64,
        /// 등록할 작전.
        task: Task,
    },
    /// 등록한 작전의 대상을 고친다. 빈 점령으로 마지막 칸을 지울 수 있다.
    Replace {
        /// 지휘 조직.
        army: ArmyId,
        /// 조직 안에서 등록 이후 바뀌지 않는 번호.
        order_id: u64,
        /// 고친 작전.
        task: Task,
    },
    /// 현재 목록의 작전을 개시하거나 재개한다.
    Start {
        /// 지휘 조직.
        army: ArmyId,
    },
    /// 작전 목록을 보존하고 이동과 공격을 중지한다.
    Stop {
        /// 지휘 조직.
        army: ArmyId,
    },
    /// 이 조직의 명령만 지운다. 하위 부대에 직접 내린 명령은 보존한다.
    Cancel {
        /// 지휘 조직.
        army: ArmyId,
    },
    /// 조직의 직접 이동·공격과 집결.
    MoveArmy {
        /// 지휘 조직.
        army: ArmyId,
        /// 목적지.
        destination: ProvinceId,
    },
    /// 집결지에 다 모인 다음에 갈 곳을 더한다. 집결 중이 아니면 [`Order::MoveArmy`]와 같다.
    MoveArmyNext {
        /// 지휘 조직.
        army: ArmyId,
        /// 다음 집결지.
        destination: ProvinceId,
    },
    /// 군단 하나로 야전군을 만든다.
    CreateField {
        /// 첫 군단.
        army: ArmyId,
    },
    /// 야전군을 해체한다.
    DisbandField {
        /// 해체할 야전군.
        army: ArmyId,
    },
    /// 군단의 편입 또는 이탈.
    AttachCorps {
        /// 군단.
        army: ArmyId,
        /// 들어갈 야전군. 이탈은 `None`이다.
        field: Option<ArmyId>,
    },
    /// 야전군 전선의 담당 군단 변경.
    AssignSector {
        /// 야전군.
        army: ArmyId,
        /// 접경한 아군 칸.
        province: ProvinceId,
        /// 자동 배분으로 되돌리면 `None`이다.
        corps: Option<ArmyId>,
    },
    /// 사단들의 소속을 바꾼다. 우리의 살아 있는 사단이 아닌 번호는 건너뛴다. 서버에도 보낸다.
    Assign {
        /// 옮길 사단.
        divisions: Vec<DivisionId>,
        /// 갈 곳.
        to: Membership,
    },
    /// 군함들의 함대를 바꾼다. 우리의 살아 있는 군함이 아닌 번호는 건너뛴다. 하던 이동은 그대로다.
    AssignShips {
        /// 옮길 군함.
        ships: Vec<DivisionId>,
        /// 갈 함대의 번호. 없던 함대면 새로 만든다. `None`이면 어느 함대에도 두지 않는다.
        fleet: Option<u32>,
    },
    /// 함대의 군함을 모두 목적지로 보낸다. 군함마다의 [`Order::Move`]와 같다.
    MoveFleet {
        /// 함대의 번호.
        fleet: u32,
        /// 목적지.
        destination: ProvinceId,
    },
    /// 함대가 지금 가는 곳 다음에 들를 곳을 더한다. 군함마다의 [`Order::MoveNext`]와 같다.
    MoveFleetNext {
        /// 함대의 번호.
        fleet: u32,
        /// 다음 목적지.
        destination: ProvinceId,
    },
    /// 함대의 군함마다 직접 내린 명령을 거둔다. 군함마다의 [`Order::Recall`]과 같고, 지키기도 그만둔다.
    RecallFleet {
        /// 함대의 번호.
        fleet: u32,
    },
    /// 함대에 바닷길 지키기를 걸거나 그만두게 한다. 지금 있는 바다가 제자리가 된다.
    WatchFleet {
        /// 함대의 번호.
        fleet: u32,
        /// 거는가.
        on: bool,
    },
    /// 군함들이 바다에 있는 적을 쫓는다. 우리의 살아 있는 군함이 아닌 번호는 건너뛴다. 적이 보이는 동안 따라가고, 놓치면 마지막으로 본 바다에
    /// 선다. 이 군함들에 다른 명령을 내리면 끝난다.
    Chase {
        /// 쫓을 우리 군함.
        ships: Vec<DivisionId>,
        /// 쫓기는 적의 군함과 사단. 지금 한 바다에 보이는 것들이다.
        prey: Vec<DivisionId>,
        /// 그 바다.
        at: ProvinceId,
    },
    /// 군함과 사단이 함께 바다를 건넌다. 사단은 배를 탈 해안에 모이고, 군함이 그 앞바다에 서면 함께 떠난다. 우리의 살아 있는 군함과
    /// 사단이 아닌 번호는 건너뛴다. 걸어서 갈 수 있는 사단은 그냥 걸어가고, 모두 그러면 군함은 그대로 있다.
    Escort {
        /// 지킬 군함.
        ships: Vec<DivisionId>,
        /// 건널 사단.
        troops: Vec<DivisionId>,
        /// 가려는 땅.
        to: ProvinceId,
    },
    /// 군단의 성향을 고른다.
    SetStance {
        /// 군단.
        army: ArmyId,
        /// 성향.
        stance: Stance,
    },
    /// 자동 생산 목록을 통째로 바꾼다. 다음 뷰부터 그대로 시킨다.
    SetProduction(ProductionList),
    /// 목록이 시킨 일을 직접 시킨 일로 한다. 목록의 일이 아니거나 이미 끝난 것은 건너뛴다.
    TakeWorks {
        /// 일의 번호.
        works: Vec<WorkId>,
    },
    /// 이 칸에 먼저 모은다. 거둘 때까지, 또는 칸을 잃을 때까지 채워 둔다(economy.md §8).
    Rally {
        /// 우리 칸.
        province: ProvinceId,
        /// 거짓이면 거둔다.
        on: bool,
    },
    /// 이 바다들로 보급을 보내지 않거나, 다시 보낸다. 보급은 돌아가고, 돌아갈 길이 없으면 가지 않는다. 사단과 군함은 그대로 지난다.
    ForbidWaters {
        /// 바다 칸들.
        waters: Vec<ProvinceId>,
        /// 거짓이면 다시 보낸다.
        on: bool,
    },
    /// 이 군단의 사단이 선 칸에 다른 군단보다 먼저 보낸다.
    Favor {
        /// 군단.
        army: ArmyId,
        /// 거짓이면 거둔다.
        on: bool,
    },
    /// 군단을 해체한다. 서버에도 간다. 그 군단의 사단은 군단 없이 남아 하던 이동과 전투를 마치고, 걸어 둔 작전과 야전군의 소속은
    /// 없어진다.
    DissolveCorps {
        /// 군단.
        army: CorpsRef,
    },
    /// 사단 창설의 줄이 만든 사단을 이 군단에 넣는다. 그런 군단이 하나도 없으면 만든 허브에 군단 없이 둔다.
    Receive {
        /// 군단.
        army: ArmyId,
        /// 거짓이면 더 넣지 않는다.
        on: bool,
    },
    /// 참모가 낸 짓기나 만들기, 보내기를 보내지 않았거나 서버가 거부했다. 플레이어의 군단 해체를 서버가 거부한 것도 이것이다. 플레이어가 아니라 부르는 쪽이 알린다.
    Dropped(sim::Order),
    /// 플레이어가 일을 취소하라고 서버에 냈거나, 그 답이 왔다. 뷰에서는 마지막 한 틱에 취소한 것과 다 만든 것이 똑같아
    /// 보인다. [`Order::Dropped`]처럼 부르는 쪽이 알린다.
    Cancelled {
        /// 일의 번호.
        works: Vec<WorkId>,
        /// 어디까지 왔는가.
        stage: CancelStage,
    },
}

/// 취소하라는 명령이 어디까지 왔는가.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CancelStage {
    /// 서버에 냈다. 답은 아직이다.
    Sent,
    /// 서버가 접수했다. 이 틱에 적용한다. 그보다 먼저 없어진 일은 취소한 것이 아니라 다 된 것이다.
    Accepted(u64),
    /// 거부됐다: 이미 하나도 없었다.
    Refused,
}

/// 계획을 고치지 못한 까닭. 계획은 그대로다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// 우리의 살아 있는 사단이 아니다.
    NotYourDivision,
    /// 사단이 후퇴 중이다.
    DivisionRetreating,
    /// 지도에 없는 칸이다.
    UnknownProvince,
    /// 땅으로 이어져 있지 않다.
    NoPath,
    /// 우리 조직이 아니거나 해체됐다.
    NotYourArmy,
    /// 가리킨 군단은 이제 없고, 같은 번호의 다른 군단이 있다.
    Stale,
    /// 전선을 세울 국경이 없는 땅이거나 지나갈 수 없는 칸이다.
    InvalidLine,
    /// 유효한 작전 대상을 지정하지 않았다.
    InvalidTarget,
    /// 예약이나 쌓아 둔 목적지가 한도에 닿았다.
    PlanFull,
    /// 수행하거나 수정할 작전이 없다.
    NoObjective,
    /// 지속 임무 뒤에 명령을 둘 수 없다.
    Persistent,
    /// 조직의 종류나 소속이 맞지 않는다.
    InvalidFormation,
    /// 등록할 번호가 달라졌거나 수정할 작전이 사라졌다.
    StaleOrder,
    /// 군단이 이미 [`crate::Army::MAX_CORPS`]개다.
    CorpsFull,
    /// 목록에 빠지거나 겹친 줄이 있거나 값이 한도를 벗어났다.
    InvalidProduction,
}
