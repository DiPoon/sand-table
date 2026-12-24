//! 방침의 수치. 모두 여기에 있다. 비율은 ‰이고 시간은 틱이다(24틱이 하루다).

/// 방침이 다시 따지는 간격. 나라마다 따지는 틱을 어긋나게 해 여러 나라의 계산이 한 틱에 몰리지 않는다.
pub const JUDGE_EVERY: u64 = 6;

/// 방침이 자유인 나라 가운데 처음부터 치는 나라는 적어도 이만큼이다(올림). 나라가 열이면 넷이다.
pub const STRIKERS_LEAST: usize = 400;
/// 많아야 이만큼이다(내림). 나라가 열이면 일곱이다.
pub const STRIKERS_MOST: usize = 700;
/// 나머지는 지키다가 이 틱부터 [`WAKE_LAST`]까지의 어느 틱에 치는 나라가 된다. 열흘이다.
pub const WAKE_FIRST: u64 = 240;
/// 가장 늦게 깨어나는 틱. 쉰 날이다.
pub const WAKE_LAST: u64 = 1200;

/// 자리에 앉고 이만큼은 치지 않고 국경부터 세운다.
pub const SETTLE: u64 = 48;

/// 군단 하나의 사단이 이보다 많으면 둘로 나눈다. 군단 하나가 공세 하나의 단위라, 너무 크면 일부만 보낼 수
/// 없다.
pub const CORPS_MOST: usize = 14;
/// 군단이 없는 사단을 새 군단에 넣을 때 한 군단의 사단 수.
pub const CORPS_SIZE: usize = 8;

/// 치는 데 쓰는 사단은 이어진 땅에 있는 군의 이만큼까지다. 나머지는 국경에 남는다.
pub const SHARE: usize = 500;
/// 빼앗긴 제 땅을 되찾을 때는 이만큼까지 쓴다.
pub const HOME_SHARE: usize = 700;

/// 군단은 나누지 않으므로 첫 군단은 위의 몫을 넘어도 보낸다. 그래도 이만큼은 남아야 한다.
pub const KEEP: usize = 333;

/// 보이는 적의 힘의 이만큼이 되어야 친다.
pub const START_RATIO: i64 = 1500;
/// 빼앗긴 제 땅을 되찾을 때의 문턱.
pub const HOME_RATIO: i64 = 1200;
/// 보이는 적의 힘의 이만큼이 모이면 군단을 더 부르지 않는다.
pub const ENOUGH_RATIO: i64 = 2500;
/// 그 나라와의 국경 전체에서 이만큼 앞서면 길을 뚫는 대신 본토 전체를 친다.
pub const OVERWHELM_RATIO: i64 = 3000;
/// 다만 그 땅이 보내는 사단 하나에 이 칸 수를 넘으면 너무 넓다. 길을 뚫는다: 넓은 땅의 국경에 적이 하나
/// 보인다고 몇 군단이 흩어지면 어디를 치는지 읽히지 않는다.
pub const BREADTH: usize = 12;
/// 치는 군단이 빠진 국경에 남는 힘은 거기 보이는 적의 힘의 이만큼은 되어야 한다.
pub const GUARD_RATIO: i64 = 500;
/// 치는 군단의 힘이 다 찬 힘의 이만큼은 되어야 나선다.
pub const READY: i64 = 700;

/// 한 번에 뚫는 길의 깊이(칸).
pub const DEPTH: usize = 6;
/// 한 번에 되찾는 제 땅의 칸 수.
pub const HOME_AREA: usize = 24;
/// 맡은 칸의 이만큼을 차지하면 다음으로 넘어간다.
pub const DONE: usize = 800;

/// 이만큼 한 칸도 얻지 못하면 공세가 꺾인 것이다.
pub const STALL: u64 = 96;
/// 치는 곳까지 한 칸을 걷는 데 드는 것으로 보는 시간. 그만큼은 위의 시간에 넣지 않는다.
pub const WALK: u64 = 12;
/// 치는 힘이 시작할 때의 이만큼 아래로 떨어지면 꺾인 것이다.
pub const WORN: i64 = 450;
/// 치는 힘이 앞에 보이는 적의 이만큼 아래면 꺾인 것이다.
pub const OUTMATCHED: i64 = 600;
/// 맡은 군단이 모두 갈 길이 없거나 사단이 없는 것을 이만큼 내리 보면 꺾인 것이다.
pub const STUCK: u32 = 2;
/// 꺾인 뒤 이만큼은 다시 치지 않는다.
pub const REST: u64 = 72;
/// 꺾인 나라는 이만큼 다시 고르지 않는다.
pub const SHUN: u64 = 240;

/// 치던 나라를 다시 칠 힘이 모이기를 이만큼 기다린다. 그동안 다른 나라로 옮겨 가지 않는다.
pub const PATIENCE: u64 = 120;

/// 침공을 받는지 볼 때 돌아보는 시간.
pub const ALARM_WINDOW: u64 = 48;
/// 그동안 제 땅을 이만큼 잃었으면 침공을 받는 것이다.
pub const ALARM_LOSSES: usize = 3;
/// 그동안 이만큼 잃었으면 다른 나라를 치러 나서지 않는다. 위와 같으면, 조금씩 밀리는 나라가 문턱 바로 아래에서
/// 공세를 걸고 한 칸을 더 잃자마자 거두기를 되풀이한다.
pub const CALM: usize = 2;

/// 자동 생산 목록을 다시 정하는 간격.
pub const LIST_EVERY: u64 = 240;
/// 재고를 채울 목표.
pub const STOCK: i64 = 300;
/// 줄 하나가 함께 벌이는 일의 수. 사람의 것과 같다.
pub const WORKS: usize = 12;
/// 생산 시설이 시작할 때의 이만큼이 될 때까지는 사단보다 먼저 짓는다.
pub const GROWTH: i64 = 1250;
