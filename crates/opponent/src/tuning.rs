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
/// 보급이 끊긴 제 사단과의 사이가 남의 칸 이만큼까지일 때 구하러 간다.
pub const RELIEF_REACH: u32 = 3;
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

/// 맞닿은 나라가 하나뿐인데 이만큼 치지도 않고 땅도 바뀌지 않았으면, 보내는 몫과 남길 군을 따지지 않고 친다.
/// 힘의 비([`START_RATIO`])는 그대로 본다. 균형을 맞추는 수가 아니라 양쪽이 함께 서 있지 않게 하는 수다. 꺾인 뒤의
/// 휴식([`REST`])보다는 길다.
pub const STANDOFF: u64 = 120;

/// 침공을 받는지 볼 때 돌아보는 시간.
pub const ALARM_WINDOW: u64 = 48;
/// 그동안 제 땅을 이만큼 잃었으면 침공을 받는 것이다.
pub const ALARM_LOSSES: usize = 3;
/// 그동안 이만큼 잃었으면 다른 나라를 치러 나서지 않는다. 위와 같으면, 조금씩 밀리는 나라가 문턱 바로 아래에서
/// 공세를 걸고 한 칸을 더 잃자마자 거두기를 되풀이한다.
pub const CALM: usize = 2;

/// 항구의 값(공장 레벨마다 10, 허브 레벨마다 5, 그 땅에 하나뿐이면 20)이 이만큼은 되어야 군함을 세운다. 참모가 사단을 세우는 값([`staff::objectives::WORTHY`])과 같다.
pub const PORT_WORTH: i64 = 25;

/// 배로 남는 병력을 보내는 제 땅 사이의 거리(바다 칸). 해협은 한 칸이다. 0이면 보내지 않는다.
///
/// 3으로 재 보고 껐다: 긴 판에서 이탈리아와 북유럽이 더 자주 없어진다(docs/opponents.md §6).
pub const FERRY: u32 = 0;
/// 이보다 적은 사단은 옮기지 않는다. 사단 하나를 두고 두 땅이 주고받지 않게 한다. 아무도 없는 땅에는 하나라도 보낸다.
pub const FERRY_LEAST: usize = 2;

/// 군함은 값진 항구마다 하나에, 가진 공장 레벨 이만큼마다 하나를 더한 만큼 둔다.
pub const SHIP_FACTORIES: i64 = 12;
/// 그래도 이보다 많이 두지 않는다.
pub const SHIPS_MOST: usize = 12;
/// 군함 값의 이만큼이 쌓인 항구에서만 만든다.
pub const SHIP_STOCK: i64 = 300;
/// 군함의 힘이 다 찬 힘의 이만큼 아래면 항구로 돌아가 고친다.
pub const DAMAGED: i64 = 400;
/// 이만큼 차면 다시 나선다. 상륙에 데려갈 배도 이만큼은 되어야 한다.
pub const MENDED: i64 = 850;
/// 다친 배는 적 군함을 본 바다를 이만큼의 틱(하루) 동안 피한다. 그 바다가 비어 있는 것이 보이면 그때까지만이다.
pub const REMEMBER: u64 = 24;
/// 고치러 가는 배는 갈 길의 앞쪽 이만큼(칸) 안에 적 군함이 있으면 따질 때를 기다리지 않고 선다.
/// 틱마다 보고, 배는 한 틱에 한 칸을 넘지 못하므로, 두 칸이면 닿기 전에 선다.
pub const HALT_AHEAD: usize = 2;
/// 고치러 갈 데가 없는 배는 바다 이만큼 안에서 적 군함에게서 떨어진 곳을 찾아 비킨다.
pub const FLEE: u32 = 4;

/// 제자리와 제 항구에서 바다로 이만큼 안에 보이는 적을 쫓기 시작한다(칸).
pub const CHASE_NEAR: u32 = 3;
/// 제자리에서 이보다 멀어지면 쫓기를 그만둔다(칸). 시작하는 거리보다 넉넉해야 나섰다 말았다 하지 않는다.
pub const CHASE_FAR: u32 = 6;
/// 함대의 힘이 거기 보이는 적 군함의 이만큼은 되어야 쫓는다. 힘에서 밀리게 되면 그만둔다.
pub const CHASE_RATIO: i64 = 1500;

/// 뱃길마다 싣고 잃은 것을, 처음 잃은 뒤로 이만큼 센다.
pub const LANE_WINDOW: u64 = 72;
/// 그동안 실은 것의 이만큼을 잃었으면 잃은 바다를 막는다. 군함 하나가 길에 서 있으면 4분의 1쯤을 잃는다.
pub const LANE_SHARE: i64 = 200;
/// 그동안 잃은 것이 이보다 적으면 그대로 둔다. 군함 둘이 막은 길은 참모가 쉬게 하므로, 한 틱 어치와 하루에 한 번 시험하는 것만 잃는다.
pub const LANE_LOST: i64 = 150 * sim::PRODUCT;
/// 막은 바다는 이만큼 뒤에 풀어 본다.
pub const LANE_CLOSED: u64 = 120;

/// 상륙할 항구를 우리 항구의 앞바다에서 바다로 이만큼까지 찾는다(칸).
pub const REACH: u32 = 12;
/// 이보다 작은 군단은 건너보내지 않는다.
pub const LANDING_SIZE: usize = 6;
/// 내릴 곳의 앞바다에 먼저 서는 군함의 수.
pub const ESCORT: usize = 2;
/// 군단의 이만큼이 떠날 항구에 모이면 떠난다.
pub const GATHERED: usize = 800;
/// 군단의 그만큼이 떠날 항구까지 이만큼 안에 있어야 고른다(칸). 때맞춰 모이지 못할 군단을 부르지 않는다.
pub const MARCH: u32 = 12;
/// 떠날 항구에 모이고 군함이 앞바다에 서기를 이만큼 기다린다.
pub const GATHER: u64 = 240;
/// 건너서 해안을 따기를 이만큼 기다린다.
pub const CROSS: u64 = 96;
/// 거기에 건널 바다 한 칸마다 이만큼을 더한다.
pub const CROSS_CELL: u64 = 24;
/// 내린 뒤 항구를 따기를 이만큼 기다린다.
pub const WIDEN: u64 = 120;

/// 자동 생산 목록을 다시 정하는 간격.
pub const LIST_EVERY: u64 = 240;
/// 재고를 채울 목표.
pub const STOCK: i64 = 300;
/// 줄 하나가 함께 벌이는 일의 수. 사람의 것과 같다.
pub const WORKS: usize = 12;
/// 생산 시설이 시작할 때의 이만큼이 될 때까지는 사단보다 먼저 짓는다.
pub const GROWTH: i64 = 1250;
