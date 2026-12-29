# 명령 프로토콜

## 1. 전송

- WebSocket, 엔드포인트 `GET /ws`. **바이너리 프레임 1개 = Protobuf 메시지 1개**다. 메시지는 `ClientMessage` 또는 `ServerMessage`이고 둘 다 `oneof` 봉투다.
- 스키마는 `proto/sandtable/v1/sandtable.proto` (proto3, 패키지 `sandtable.v1`). 같은 폴더의 `staff.proto`는 화면과 참모가 주고받는 것이고 서버로 오지 않는다([operations.md §8](operations.md#8-화면과-저장)). 와이어 형식의 기준은 그 파일이고, 이 문서는 의미를 설명한다.
- 개체는 서버가 부여한 정수 ID로 가리킨다. 문자열 키(`p03`, `infantry`)와의 대응은 `Welcome.static`에 들어 있다.
- 현재 `protocol_version`은 17이다. 버전이 다르면 접속을 거부한다. 수신 메시지와 프레임의 상한은 맡아 두는 계획의 상한(256 KiB)에 봉투의 몫을 더한 것과 `5 × 서버에서 가장 큰 방의 프로빈스 수 + 64`바이트 중 큰 값이다. 전체 지도를 덮는 건설 명령도 한 번에 전송할 수 있다.

## 2. 접속 흐름

```
C → S   Hello{protocol_version, match_id, faction, player_name, session_token?}
S → C   Welcome{faction_id, session_token, static, status, pending_commands, match_key, kept_plans?}      실패하면 Error 후 연결 종료
S → C   Snapshot{tick = T, ...}                                 이 플레이어에게 보이는 상태 전체
S → C   Delta{tick = T+1, ...}, Delta{tick = T+2, ...}, ...     틱마다 1개
```

진영 키는 `Welcome`보다 먼저 알아야 하므로, 클라이언트는 접속 전에 `GET /api/match`로 진영 목록을 받는다 (§8).

진영 배정:

- 진영 슬롯에 살아 있는 연결이 없으면 배정하고 새 `session_token`을 발급한다.
- 살아 있는 연결이 있으면 `session_token`이 그 자리의 것일 때만 교체한다. 기존 연결에는 `FACTION_TAKEN`을 보내고 끊는다: 그것이 다른 창이면 토큰을 버리고 다시 접속한다. 그래서 도로 밀어내지 못하고, 자리가 비어 있을 때만 돌아온다. 아니면 `FACTION_TAKEN`. 교체한 연결은 기존 연결의 접속 순서를 이어받으므로 호스트는 그대로 호스트다.
- **그 자리의 토큰은 가장 새것 하나다. 다만 `Welcome`이 닿은 것을 서버가 알기 전에는 그 연결이 `Hello`에 낸 토큰도 받는다.** 새 토큰을 싣고 가던 `Welcome`을 잃으면 클라이언트가 가진 것은 낸 토큰뿐이다. 그래서 `Welcome`을 잇달아 잃어도 돌아올 수 있다. 앞의 연결이 받지 못한 토큰은 듣지 않으므로 한 자리에 듣는 토큰은 많아야 둘이다.
  - 닿은 것은 pong으로 안다. 서버는 `Welcome` 바로 뒤와 그 뒤의 ping에 표시(`welcomed`)를 싣고, 그것이 돌아오면 낸 토큰을 버린다. 클라이언트가 할 일은 없다. 살아 있는 연결이면 왕복 한 번이 걸린다.
  - 끝내 돌아오지 않는 연결은 소식이 없는 연결이라 50초 뒤에 끊기고(§7), 그때 자리가 비면서 두 토큰 모두 사라진다. 5초가 아닌 까닭도 §7에 있다: 느린 망에서 큰 스냅샷을 받는 연결은 pong도 늦다.
  - 처음 들어가다 `Welcome`을 잃은 클라이언트에는 토큰이 없다. 서버는 누구인지 알 수 없으므로 받지 않고, 클라이언트가 `FACTION_TAKEN`을 1분 동안 다시 해 본다. `Hello`에 아무 답도 받지 못한 적이 있을 때만이다. 그 밖에는 거부를 바로 알린다.
- 다시 보기(§9)는 늘 가장 새것만 받는다.
- 계정·인증은 없다. 토큰은 서버 메모리에만 있어서 서버를 재시작하면 모든 슬롯이 다시 빈다.

재접속도 `Welcome` 뒤에 `Snapshot`을 받는다. `pending_commands`는 자기 진영에서 접수하고 아직 틱에 적용하지 않은 명령 전부다. 서버는 접수 순서를 보존하고 이전 연결의 `client_seq`는 0으로 보낸다. 화면은 그 가운데 군단의 편성과 군단장, 건설과 창설과 철거를 스냅샷의 사본에만 적용하고 다음 틱의 델타를 받으면 비운다. 그래서 일시정지 중 새로고침해도 적용 전의 편성과 건설이 보인다. 사단의 이동과 정지, 보내기는 참모가 읽는다.

`kept_plans`는 이 판에서 이 진영이 마지막으로 맡긴 것(`KeepPlans`)이다. 아직 맡긴 것이 없으면 없다. 참모는 이것과 기다리는 명령과 스냅샷에서 새로 시작한다([operations.md §8](operations.md#8-화면과-저장)). **나라의 자리를 보고 주므로**, 나간 사람의 나라에 다른 사람이 앉으면 군단과 함께 이어받는다.

방이 `LOBBY` 단계면 접속한 사람들이 진영을 잡고 기다리다가 호스트가 `StartMatch`를 보내면 시작한다. 시작할 때 비어 있던 진영은 상대가 맡고([opponents.md](opponents.md#4-방에-앉는-법)), 그 진영에는 들어갈 수 없다(`FACTION_TAKEN`). 호스트가 상대를 껐거나 시작할 때 사람이 잡았다가 나간 진영에는 `RUNNING` 단계에도 같은 흐름으로 들어갈 수 있다 (중간 참여). 서버만 시뮬레이션하므로 중간 참여에 필요한 것은 `Snapshot` 한 번뿐이다.

## 3. 메시지

클라이언트 → 서버:

| 메시지 | 필드 | 설명 |
|---|---|---|
| `Hello` | `protocol_version`, `match_id`, `faction`(키), `player_name`, `session_token`(선택) | 접속 후 첫 메시지여야 한다 |
| `Command` | `client_seq`, [명령 본문](#4-명령과-검증) 하나 | 명령 결과는 같은 `client_seq`로 회신한다. |
| `StartMatch` | | `LOBBY` → `RUNNING`. 호스트만 |
| `SetPause` | `paused` | 일시정지/재개. 누구나 |
| `SetSpeed` | `speed` (1~5) | 배속 변경. 호스트만 |
| `SetOpponents` | `fill` | 시작할 때 빈 진영을 [상대](opponents.md)가 맡을지 고른다. 호스트만, `LOBBY`에서만 |
| `SetTimeLimit` | `ticks` | 이 판의 제한 시간(틱, 0은 없음, 1,000,000까지). 호스트만, `LOBBY`에서만. 다음에 여는 새 판도 이 값으로 시작한다. 모두가 새 `Snapshot`을 받는다: 제한 시간이 있는 판에서만 `scores`가 있기 때문이다 |
| `KeepPlans` | `serial`, `plans` | 플레이어가 정한 것을 맡긴다. 서버는 읽지 않고, 진영마다 마지막 것 하나를 두었다가 다음 `Welcome`에 그대로 싣는다. 256 KiB까지이고, 넘으면 해석할 수 없는 메시지처럼 접속을 끊는다(기본 클라이언트는 보내지 않고 플레이어에게 알린다). `plans`가 비면 비운다. 답은 없다: 닿지 않은 것은 다음 `Welcome`의 `serial`이 작은 것으로 안다([operations.md §8](operations.md#8-화면과-저장)) |
| `EndMatch` | | 상대만 남은 판을 지금 틱에서 끝낸다([rules.md §10.3](rules.md#103-판이-끝나는-때)). 호스트만, 전체가 보이는(`Snapshot.whole`) `RUNNING`에서만. 멈춘 판에서도 된다. 그 밖의 때에는 버린다 |
| `Rematch` | | 끝난 판 다음에 같은 시나리오의 새 판을 연다. 호스트만, `ENDED`에서만. 모두가 같은 연결로 새 `Welcome`과 `Snapshot`을 받는다 |

**`Hello`를 뺀 모든 메시지에 `match_key`를 싣는다**(봉투 `ClientMessage`의 필드. `Welcome.match_key`의 값). 새 판은 같은 접속에서 열리므로, 늦게 닿은 앞 판의 말이 새 판에 적용되지 않게 한다. 지금의 판이 아니거나 비어 있으면 명령은 `STALE`로 거부하고, 다른 것은 버린다.

서버 → 클라이언트:

| 메시지 | 필드 | 언제 |
|---|---|---|
| `Welcome` | `faction_id`, `session_token`, `static`, `status`, `pending_commands`, `match_key`, `kept_plans`(없을 수 있다) | 접속 승인, 그리고 새 판이 열렸을 때. `static`은 지도, 바닷길 `lanes`(두 칸과 거리), 바다의 상수 `naval`(건너는 빠르기, 바닷길의 한도, 군함이 가라앉히는 양, 해안에서 쫓겨날 때의 손실), 지형, 유닛 타입, 진영, 군단장(성향과 공격, 방어), 참모가 쓰는 예약 한도 `max_queued`, 시나리오의 제한 시간 `time_limit`(틱, 0은 없음. 이 판의 것은 `MatchStatus`에 있다), 항복의 기준 `surrender_below`(‰, 0은 없음), 시작할 때 칸마다의 주인과 진영마다의 칸·생산 시설 레벨의 합·사단의 수(`start_…`. 지금의 것이 아니다), 시설의 레벨마다의 값 `economy`, 참모가 쓰는 규칙의 상수 `operations`(나아갈 최소 조직력, 시야, 성향마다의 출발 문턱)와 데이터 해시를 담는다. `match_key`는 새 판이 열리면 바뀐다. 틱이 되감겨도 이 값이 같으면 복구한 같은 판이다. |
| `Snapshot` | `tick`, `provinces[]`, `rails[]`, `divisions[]`, `armies[]`, `faction`, `sends[]`, `scores[]`, `whole` | `Welcome` 직후 1회, 대기실에서 제한 시간이 바뀌었을 때, 그리고 상대만 남았을 때. `whole`이 참이면 안개 없는 전체 지도이고([state.md §6](state.md#6-뷰-플레이어에게-보이는-상태)), 다음 `Snapshot`까지의 `Delta`도 그렇다. `faction`은 늘 있다. `sends`는 자기 진영의 보내기다. `scores`는 진영마다 지금 가진 생산 시설의 생산량 합(진영 번호 순)이고, 제한 시간이 없는 판에서는 비어 있다 |
| `Delta` | `tick`, `provinces[]`, `rails[]`, `divisions[]`, `removed[]`, `armies[]`, `dissolved_armies[]`, `faction`, `sends[]`, `finished_sends[]`, `scores[]` | 틱마다 1개. 변화가 없어도 `tick`만 담아 보낸다. `sends`에는 새것과 바뀐 것이 있고, 길은 처음 한 번만 싣는다. `faction`과 `scores`는 바뀐 틱에만 있다 |
| `CommandResult` | `client_seq`, `status`, `reason`, `apply_tick` | 명령 접수 직후. 드물게 적용 시점에 한 번 더 (거부) |
| `MatchStatus` | `phase`, `paused`, `speed`, `tick`, `host_faction`, `players[]`, `defeats[]`, `result`, `fill_with_opponents`, `opponents[]`, `time_limit`, `unattended` | 단계·일시정지·배속·호스트·참가자·제한 시간·진 진영이 바뀔 때 전원에게. `fill_with_opponents`는 빈 진영을 상대가 맡기로 했는가, `opponents`는 시작한 판에서 상대가 맡은 진영이다(`players`에는 없다). `defeats`는 진 진영마다 까닭과, 남은 땅을 받은 진영(`heir`, 0은 주인 없는 땅이 됐거나 남은 땅이 없음)과 그 칸의 수(`left`)이고, `unattended`는 사람이 모두 나갔거나 조용해서 서버가 멈춘 판인가(껐다 켠 판도 그렇다. 재개하면 풀린다), `result`는 `ENDED`에서만 있다: 이긴 진영(0은 무승부), 진영마다의 생산량과 잃은 사단의 수, 호스트가 끝냈는가(`stopped`). 호스트가 끝낸 판에서도 `time_limit`은 대기실에서 고른 값이다 |
| `Alive` | | 1초마다. 줄은 5초 동안 아무것도 오지 않으면 다시 접속한다 |
| `Error` | `code`, `message`, `fatal` | 프로토콜 오류. `fatal`이면 서버가 연결을 닫는다 |

## 4. 명령과 검증

명령은 모두 한 번 하고 끝나는 **기본 명령**이다. 서버는 계획을 모르고 길을 찾지 않으므로, 명령 하나를 집행하는 비용이 작고 일정하다. 전선이나 섬멸 같은 작전과 우클릭은 보내는 쪽의 참모가 이것으로 바꿔 낸다([operations.md §7](operations.md)). 버전 9까지 있던 목적지로 보내는 이동(`MoveDivision`)과 작전·야전군의 명령은 버전 10에서 화면과 참모 사이의 메시지(`staff.proto`)가 됐다.

`MarchDivision{division_id, path[], afresh}`은 사단이 걸을 칸을 차례로 준다. 첫 칸은 사단이 있는 칸의 이웃이고, 길이는 1~128이다. 서버는 이웃한 칸인지와 길이만 본다. 걸어서 가는 이웃과 바닷길로 가는 이웃을 섞어도 된다. 군함의 길에 땅이 있으면 `INVALID_ROUTE`다. 첫 칸이 지금 향하던 칸과 같으면 걸어온 만큼을 잇고, `afresh`면 처음부터 걷는다. `HaltDivision{division_id}`는 사단을 세운다. 적 칸에서 싸우는 사단이면 그 칸을 계속 치라는 뜻이다.

같은 사단에게 한 틱에 여러 번 내리면 **마지막 것만 남는다**([tick.md §4](tick.md#4-명령-큐)). 새것이 대신한 명령은 접수할 때 이미 `ACCEPTED`를 알렸고, 그 뒤로는 알리는 것이 없다. 접수하며 거부한 것은 앞선 것을 바꾸지 않는다. 이 둘은 대기 명령의 상한에 세지 않는다.

| 검사 | 거부 사유 |
|---|---|
| 메시지를 해석할 수 없음. 칸 목록이 비었거나 128칸보다 김 | `MALFORMED` |
| 사단이 없거나 내 진영 소유가 아님 | `NOT_YOUR_DIVISION` |
| 사단이 후퇴 중 | `DIVISION_RETREATING` |
| 길의 프로빈스 ID가 없음 | `UNKNOWN_PROVINCE` |
| 길의 칸이 바로 앞 칸에서 들어갈 수 있는 이웃이 아님 | `INVALID_ROUTE` |
| 이 판이 아닌 판에 대고 한 말이거나(모든 명령), 그 번호의 군단을 만든 틱이 다름(군단을 가리키는 명령) | `STALE` |
| 진영의 대기 명령이 상한 초과. 사단의 이동과 정지는 여기에 걸리지 않는다 | `QUEUE_FULL` |
| 방이 아직 시작하지 않음 | `MATCH_NOT_STARTED` |
| 판이 끝났거나 자기 진영이 이미 졌음. 모든 명령에 공통이다 | `MATCH_OVER` |

- 군단의 번호는 해체한 뒤 다시 쓰인다. 그래서 군단을 가리키는 명령에는 `ArmyView.founded`를 `army_founded`로 함께 싣고, 접수할 때와 틱에 적용할 때 모두 견준다.
- `NOT_YOUR_DIVISION`은 "없음"과 "남의 것"을 일부러 구분하지 않는다. 구분하면 보이지 않는 적 사단의 생존 여부가 새어 나간다.
- 전투 중인 사단에도 명령을 내릴 수 있다. 공격 측과 방어 측의 이탈이 이것으로 이루어진다.
- `LOBBY` 단계에서는 명령을 받지 않는다 (`MATCH_NOT_STARTED`).
- 접수와 적용의 흐름은 [tick.md §4](tick.md).

### 항복

`Surrender{}`는 적용된 틱에 자기 진영을 판에서 뺀다([rules.md §10](rules.md#10-승패)). 다른 명령처럼 로그에 남고, 일시정지 중이면 재개한 뒤의 첫 틱에 적용된다. 그때까지는 다시 접속한 화면도 `Welcome`의 `pending_commands`를 보고 항복을 기다리는 중이라고 알린다. 한 번 더 묻는 것은 화면이 한다.

생산 시설을 거의 다 잃어 항복하는 것은 명령이 아니라 규칙이라 로그에 남지 않는다. `defeats`의 `cause`로 가린다: 명령은 `SURRENDERED`, 규칙은 `OVERRUN`이다.

### 군단

| 명령 | 필드 | 동작 |
|---|---|---|
| `AssignDivisions` | `division_ids`, `army_id`, `army_founded`, `new_corps` | 사단들을 군단에 넣는다. `army_id`가 0이면 군단에서 빼고, `new_corps`면 새 군단을 만들어 넣는다. 자기의 살아 있는 사단이 아닌 번호와 군함의 번호는 건너뛰고, 하나도 남지 않으면 `NOT_YOUR_DIVISION`으로 거부한다. 사단이 하던 이동과 전투는 그대로다. |
| `SetCommander` | `army_id`, `army_founded`, `commander` | 군단장을 옮기거나 배정한다. 0은 해임이다. |
| `DissolveCorps` | `army_id`, `army_founded` | 군단을 해체한다. 남은 사단과, 그 군단에 넣으려고 만들던 사단은 군단 없이 남는다. 없는 군단이나 남의 군단이면 `NOT_YOUR_ARMY`, 이 틱에 먼저 접수한 명령으로 생길 군단이면 `STALE`이다. |

| 검사 | 거부 사유 |
|---|---|
| 명령 본문 오류. 사단의 목록이 있을 수 있는 수보다 김 | `MALFORMED` |
| 없는 군단, 남의 군단 | `NOT_YOUR_ARMY` |
| 그 번호의 군단을 만든 틱이 다름, 이 틱에 생길 군단 | `STALE` |
| 없는 군단장 | `UNKNOWN_COMMANDER` |
| 군단이 이미 9개 | `CORPS_FULL` |

같은 진영이 먼저 보낸, 아직 적용되지 않은 편성 명령까지 반영해 접수하고, 틱에 적용할 때 다시 검증한다.

거부 사유의 번호표(`RejectReason`)는 참모와 함께 쓴다. `NO_PATH`, `INVALID_LINE`, `INVALID_TARGET`, `PLAN_FULL`, `NO_OBJECTIVE`, `PERSISTENT`, `INVALID_FORMATION`, `STALE_ORDER`는 참모가 계획을 고치지 못한 까닭이고 서버는 보내지 않는다.

### 건설, 창설, 철거

| 명령 | 필드 | 동작 |
|---|---|---|
| `Build` | `facility`, `provinces[]`, `level` | 칸마다 생산 시설이나 허브를 `level`까지 짓는다. 자기가 통제하지 않는 칸은 건너뛴다. 이미 짓고 있으면 목표만 바꾼다. |
| `BuildRail` | `route[]`, `level` | 이웃한 칸을 차례로 잇는 철도를 `level`까지 짓는다. 이미 그 레벨인 변은 건너뛴다. |
| `Raise` | `province`, `unit_type`, `army_id`, `army_founded`, `count` | 교전이 없는 자기 허브가 있는 칸에서 사단을 1~20개 만든다. `army_id`가 0이면 독립 사단이다. 군함이면 항구([rules.md §11.1](rules.md#111-바닷길))여야 하고 `army_id`는 0이어야 한다. |
| `Demolish` | `facility`, `provinces[]` | 칸마다 생산 시설이나 허브를 철거한다. 자기 칸이 아니거나 그 시설이 없는 칸은 건너뛴다. |
| `DemolishRail` | `route[]` | 이웃한 칸을 차례로 잇는 길의 철도를 철거한다. 철도가 없는 변은 건너뛴다. |
| `PauseWorks` | `work_ids[]`, `paused` | 일을 멈추거나 잇는다. 번호는 오름차순으로, 겹치지 않게 적는다. 없는 번호는 건너뛴다. |
| `CancelWorks` | `work_ids[]` | 일을 거둔다. 번호를 적는 법은 같다. 시설의 진행량은 남고, 창설과 철거의 진행량은 사라진다. |

규칙은 [economy.md §2](economy.md#2-시설)에 있다.

`Build`, `BuildRail`, `Raise`, `PauseWorks`, `CancelWorks`에는 `by_list`를 붙일 수 있다. 플레이어가 아니라 자동 생산 목록이 냈다는 표지다: 어느 줄인가나 왜 멈추는가(`mark`)와, 철도면 무엇을 이으려는가(`aim`, 칸 둘까지). 서버는 뜻을 모르고 일에 적어 그 진영의 뷰에 싣는다. 표지가 있는 명령은 플레이어가 손댄 것을 바꾸지 못한다([누가 시켰는가](economy.md#누가-시켰는가)).

| 검사 | 거부 사유 |
|---|---|
| 명령 본문, 유닛 타입, 사단의 수 오류. 레벨 0, 칸이나 변의 목록이 400보다 길거나, 일의 목록이 400보다 길거나 오름차순이 아님. 군함에 군단을 적음 | `MALFORMED` |
| 짓거나 철거할 수 있는 칸이 하나도 없음, 철도의 길에 자기가 통제하지 않는 칸이 있음 | `INVALID_SITE` |
| 모든 칸이나 변이 이미 그 레벨이고 철거하고 있지도 않거나, 목표가 최고 레벨을 넘음 | `MAX_LEVEL` |
| 철도의 길이 이웃한 칸으로 이어지지 않음 | `INVALID_ROUTE` |
| 칸에 가동 중인 자기 허브가 없음 | `NO_HUB` |
| 군함인데 칸이 바다에 닿아 있지 않거나, 다른 바다로 나갈 수 없는 막힌 바다에만 닿아 있음 | `NO_PORT` |
| 없는 군단 | `NOT_YOUR_ARMY` |
| 없는 일 | `UNKNOWN_WORK` |
| 벌여 둔 일이 400개를 넘게 됨 | `WORKS_FULL` |

### 보내기

| 명령 | 필드 | 동작 |
|---|---|---|
| `Send` | `path[]`, `amount` | `path`의 첫 칸의 재고에서 마지막 칸의 재고로 `amount`(1,000분의 1 단위)를 옮긴다. 받은 차례로, 틱마다 가장 좁은 구간만큼이다. 바다를 지날 수 있지만 양 끝은 땅이어야 한다(아니면 `INVALID_ROUTE`). |
| `CancelSends` | `send_ids[]` | 걸어 둔 보내기를 거둔다. 이미 옮긴 것은 돌아오지 않는다. |

규칙은 [economy.md §4](economy.md#4-보내기)에 있다. 서버는 길을 찾지 않고, 어디로 보낼지 정하지 않는다. 기본 클라이언트에서는 참모가 낸다.

| 검사 | 거부 사유 |
|---|---|
| 걸어 둔 보내기가 `max_sends`개(같은 틱에 먼저 건 것은 더하고 거둔 것은 뺀다). 이것을 먼저 본다 | `SENDS_FULL` |
| 길이 두 칸보다 짧거나 `max_route`칸보다 김, 양이 0 이하거나 `max_send`보다 많음, 번호의 목록이 `max_sends`보다 길거나 오름차순이 아님(겹쳐도 같다) | `MALFORMED` |
| 길에 없는 프로빈스 | `UNKNOWN_PROVINCE` |
| 길이 이웃한 칸으로 이어지지 않거나 같은 칸을 두 번 지남 | `INVALID_ROUTE` |
| 거둘 보내기가 하나도 없음 | `UNKNOWN_SEND` |

**한도 안의 명령으로 틱을 늘리지 못한다.** 막을 것은 명령의 수이고, 명령 하나의 비용은 적힌 길이에만 비례한다.

- 번호의 목록(`PauseWorks`, `CancelWorks`, `CancelSends`)은 오름차순으로만 받는다. 걸린 것과 적힌 것을 나란히 한 번 훑는다.
- 짓거나 철거하는 명령 하나에는 칸을 400개까지, 철도는 변을 400개까지 적는다. 그보다 많이 벌일 수는 없다(`MAX_WORKS`). 한 진영이 한 틱에 적는 곳의 합은 1,000까지다.
- 한 진영이 한 틱에 소속을 바꾸는 명령들에 적는 사단의 합은 10,000까지, 새 보내기의 길에 적는 칸의 합은 32,768(가장 긴 길 256개)까지다.
- 명령은 한 틱에 256개까지 쌓고, 거부된 것까지 세어 512개를 넘으면 검사하지 않고 거부한다. 사단의 이동과 정지는 세지 않는다: 한 사단의 것은 마지막 하나만 남으므로 틱은 늘지 않는다. 받는 데 하나에 0.002ms쯤이 들어, 한 틱에 수천 개를 보내면 그만큼 는다.

이 합들은 거부된 명령의 것도 세고, 넘으면 `QUEUE_FULL`이다. 유럽만 한 지도(5,200칸)에서 일과 보내기를 한도까지 건 나라가 종류마다 가장 나쁘게 낸 묶음의 접수와 틱이 저마다 1.2ms 안이다(가장 긴 것은 칸 넷씩 짓는 틱 1.10ms)(`cargo bench -p sim --bench step -- flood`, 2026-12-23).

길의 칸이 누구의 것인지는 거부 사유가 되지 않는다. 열리지 않은 길의 보내기는 열릴 때까지 기다린다.

같은 진영이 먼저 보낸, 아직 적용되지 않은 건설·창설·철거·보내기까지 적용한 뒤를 보고 접수하고, 틱에 적용할 때 다시 검증한다. 상대의 일이나 보내기, 재고는 어떤 거부 사유로도 드러나지 않는다.

버전 11까지 있던 받는 차례의 명령(`Prioritize`, `ResetPriority`)은 없어졌다. 칸 안의 차례는 규칙이고([economy.md §5](economy.md#5-쓰는-차례)), 어디로 먼저 보낼지는 참모의 목록이 정한다.

## 5. 스냅샷과 델타

서버는 세션마다 "마지막으로 보낸 뷰"를 기억하고, 틱마다 새 뷰를 계산해 **달라진 레코드만** 보낸다. 뷰의 정의는 [state.md §6](state.md).

| 레코드 | 필드 |
|---|---|
| `ProvinceView` | `id`, `controller`, `visible`, `in_battle` (`visible`일 때만 의미 있음), `factory`와 `hub`(레벨, 공개) |
| `ProvinceView.own` (자기가 통제하는 칸만) | `stock`(칸의 재고), `factory_work`와 `hub_work`(건설 진행량) |
| `RailView` | `a`, `b`(`a < b`), `level`(공개. 0은 첫 레벨을 짓는 중), `work`(건설 진행량. 양 끝을 모두 통제할 때만) |
| `SendView` (자기 것만) | 걸어 둔 보내기의 `id`, `path[]`, `left`(아직 보내지 않은 양), `moved`(지난 틱에 옮긴 양), `lost`(그 가운데 바다에서 잃은 양). 구간마다 지나는 양은 화면이 이것에서 센다 |
| `DivisionView` | `id`, `faction`, `type`, `name`, `province`, `strength`, `org`, `retreating` |
| `DivisionView` (자기 사단만 추가) | `path[]`, `progress`, `received`(지난 틱에 회복에 쓴 생산품), `army`(0 = 없음), `halt`(경로를 두고도 나서지 못하는 까닭), `entered_from`(적 칸에서 싸울 때 떠나온 칸), `raided`(군함이 지난 틱에 적의 보급을 쳤는가) |
| `FactionView` (자기 진영만) | 지난 틱의 `potential`(모두 돌 때의 생산량), `made`(만든 양), `repaired`·`built`·`mustered`(회복, 건설, 창설에 쓴 양), `wasted`(칸이 가득 차 만들지 못한 양), `sunk[]`(바다 칸마다 잃은 보급. 시야 밖의 칸도), 그리고 `works[]`(짓고 만들고 철거하는 일. 처음 시킨 목록의 표지 `by_list`, 그 뒤 손을 댔는가 `touched`, 누가 멈췄거나 잇게 했는가 `hold`가 있다) |
| `ArmyView` (자기 진영만) | 군단의 `id`, `name`, `commander`, `founded`(만든 틱), `place`(진영 안에서 몇째 자리인가, 1부터). 빈 자리는 보내지 않는다. 해체한 군단의 번호를 새 군단이 다시 쓰므로, 같은 군단인지는 `founded`까지 보아야 안다 |

- 공격 측은 따로 싣지 않는다. 후퇴 중이 아닌데 `province`의 `controller`가 자기 `faction`이 아닌 사단이 그 칸의 공격 측이다.
- `halt`는 `HALT_ORGANIZATION`(적지 앞에서 나아갈 조직력이 차기를 기다림)이나 `HALT_OPPOSED`([우선권](rules.md#우선권)을 가진 적이 같은 변을 반대로 차지함)다. `HALT_OPPOSED`는 시야 안의 적이 이쪽으로 걷기 시작했다는 것을 뜻하지만, 자기 사단이 나서지 못하는 것으로 이미 드러나는 사실이다. 어느 사단이 얼마나 왔는지는 싣지 않는다.
- `entered_from`은 선택 필드라서 프로빈스 0과 없음이 구분된다. 다른 진영의 사단에는 싣지 않으므로, 화면은 들어온 적이 어디서 왔는지 표시하지 못한다.
- `Welcome.static.geometry`가 있으면 `vertices`는 1/1024 km 단위의 정수 좌표, 각 `polygon`은 꼭짓점 번호의 순환 목록이다. 생성 지도의 표시와 클릭은 이 형상을 사용한다. 실제 인접은 `edges`를 따른다.
- `Snapshot` = 뷰 전체. `Delta` = 직전 틱 뷰와의 차이.
- `Delta.provinces[]`, `Delta.divisions[]`, `Delta.armies[]`에는 새로 보이거나 값이 바뀐 레코드가 통째로 들어간다 (필드 단위 델타는 나중에). 소속 사단이 모두 소멸해도 군단은 남는다. 해체한 군단은 `Delta.dissolved_armies[]`에 번호로 온다. 같은 틱에 그 번호로 새 군단이 생겼으면 여기에는 없고 `Delta.armies[]`에 새 레코드가 온다.
- `Delta.faction`은 자기 진영의 장부가 바뀐 틱에만 있고, 있으면 통째로 바꾼다. 없으면 "그대로"다. 모두 0이 된 것은 빈 메시지로 온다.
- 생산품의 양은 모두 1,000분의 1 단위다.
- `Delta.sends[]`에는 새로 걸렸거나 값이 바뀐 보내기가 들어간다. 길은 처음 보일 때만 싣고, 그 뒤로는 비어 있다(길은 바뀌지 않는다). 다 옮겼거나 거둔 것은 `Delta.finished_sends[]`에 번호로 온다.
- `Delta.rails[]`에는 새로 놓였거나 값이 바뀐 철도가 통째로 들어간다. 완공된 철도는 사라지지 않는다. 짓다 만 철도는 레벨 0으로 양 끝을 통제하는 진영에게만 보이고, 더 볼 수 없게 되면 `work` 없이 레벨 0으로 한 번 더 와서 지우라는 뜻이 된다.
- `Delta`의 프로빈스 레코드에는 재고가 들어 있어, 재고가 움직이는 동안에는 그 칸이 틱마다 온다.
- `Delta.removed[]`는 뷰에서 사라진 사단이다: `{id, reason}`.
  - `DESTROYED` : 소멸했고, 그 순간을 볼 수 있었음 (자기 사단은 항상). 마지막으로 본 위치가 아니라 소멸한 프로빈스가 시야 안인지로 판단한다. 같은 틱에 시야 밖으로 이동한 뒤 소멸할 수 있기 때문이다
  - `OUT_OF_SIGHT` : 시야에서 벗어남 (그 뒤의 생사는 알 수 없음)
- 불변식: `Snapshot`에 `Delta`를 순서대로 적용한 결과는 그 틱의 서버 측 뷰와 정확히 같다. 테스트로 보장한다.

## 6. 방 제어

- `StartMatch`, `SetPause`, `SetSpeed`, `SetOpponents`, `SetTimeLimit`, `Rematch`는 시뮬레이션 명령이 아니다. 즉시 적용되고 로그에 남지 않는다. `LOBBY` 단계에서 `SetPause`는 무시한다.
- `EndMatch`도 즉시 적용되지만 로그에 남는다: `LIMIT` 레코드 하나다([persistence.md §3](persistence.md#3-명령-로그)).
- 적용되면 `MatchStatus`를 방 전체에 보낸다. 범위 밖 배속은 `Error{INVALID_SPEED}`, 범위 밖 제한 시간은 `Error{INVALID_TIME_LIMIT}`, 호스트가 아닌 사람의 시작/배속/상대 채우기/제한 시간/끝내기/새 판 요청은 `Error{NOT_HOST}` (모두 연결 유지).

## 7. 오류와 연결 관리

- `Error.code`마다 보내는 때:

  | 코드 | 언제 | 연결 |
  |---|---|---|
  | `BAD_MESSAGE` | 해석할 수 없는 메시지(`Hello` 앞이든 뒤든) | 끊는다 |
  | `NOT_JOINED` | 첫 메시지가 `Hello`가 아니다 | 끊는다 |
  | `UNSUPPORTED_VERSION` | `Hello`의 버전이 서버와 다르다 | 끊는다 |
  | `UNKNOWN_MATCH`, `UNKNOWN_FACTION` | 없는 방, 없는 진영 | 끊는다 |
  | `FACTION_TAKEN` | 상대가 맡았거나 다른 사람이 앉은 진영이다. 앉아 있던 자리를 다른 연결이 이어받았을 때도 앞의 연결에 보낸다(§2) | 끊는다 |
  | `SLOW_CONSUMER` | 밀린 메시지가 상한을 넘었다(아래) | 끊는다 |
  | `SERVER_SHUTDOWN` | 서버가 꺼진다 | 끊는다 |
  | `NOT_HOST`, `INVALID_SPEED`, `INVALID_TIME_LIMIT` | §6 | 유지한다 |

- `Hello`는 연결한 뒤 10초 안에 와야 한다. 오지 않으면 오류를 보내지 않고 닫는다. 들어온 뒤에 또 온 `Hello`는 무시한다.
- 세션마다 상한이 있는 송신 큐를 둔다. 느린 클라이언트 때문에 틱 루프가 멈추지 않는다. 뷰와 방의 소식이 256개 넘게 밀리면(가장 빠른 배속에서도 열 초가 넘는다) `SLOW_CONSUMER`로 끊고 (큐에 남은 메시지를 다 보낸 뒤 이 오류를 보낸다), 클라이언트는 재접속해 새 스냅샷을 받는다. 명령의 결과(`CommandResult`)는 이 수에 세지 않는다: 명령마다 하나라, 큰 군에 작전을 걸면 잘 읽고 있는 세션에도 한순간에 수백 개가 쌓인다. 결과까지 더해 16,384개가 밀려도 끊는다.
- `Hello` 이후에도 해석할 수 없는 메시지(디코딩 실패, 텍스트 프레임, 빈 `oneof`)를 받으면 `BAD_MESSAGE`(fatal)를 보내고 끊는다.
- `MatchStatus`는 이벤트(메시지 하나 또는 틱 하나)를 다 처리한 뒤에 한 번 보낸다. 그 사이에 느린 클라이언트가 끊겨도 남은 참가자는 최종 상태를 마지막으로 받는다.
- `Delta.tick`은 항상 직전 값 + 1이다. 건너뛰었다면 클라이언트는 재접속한다.
- 일시정지 중에는 `Delta`가 오지 않는다. 연결이 살아 있는지는 따로 본다.
- **소식 없는 끊김**: 서버는 1초마다 WebSocket ping과 `Alive`를 보낸다. 한 접속에서 5초 동안 아무것도 오지 않으면 그 사람을 조용한 것으로 보고, **앉은 사람이 모두 조용하면** 흐르는 판을 멈추고 `MatchStatus.unattended`를 참으로 한다. 한 사람이라도 소식이 있으면 멈추지 않는다. 소식이 다시 와도 저절로 흐르지 않는다: 재개는 사람이 누른다. 접속을 끊는 것은 50초 동안 조용할 때다. 느린 망에서 큰 스냅샷에 밀려 몇 초 조용한 접속을 끊으면, 스냅샷을 처음부터 다시 받다가 또 끊긴다.
- **나간 사람을 기다리기**: 접속이 닫혀 소식을 듣던 마지막 사람이 나가면, 서버는 3초 동안 판을 멈추지 않고 기다린다(`room_loop.rs`의 `RETURN_WAIT`). 새로고침한 사람과, 화면이 뒤처져 스스로 다시 접속하는 사람([operations.md §8](operations.md#8-화면과-저장))은 그 안에 돌아오고, 판은 멈춘 적이 없다. 돌아오지 않으면 위와 똑같이 멈춘다. 자리는 나간 순간 빈다. 기다리는 동안에도 자리를 맡아 두지는 않는다.

## 8. HTTP

같은 서버가 WebSocket 외에 HTTP로 네 가지를 제공한다.

**`GET /api/match?id=<match>`** : 접속 전에 보여 줄 방 정보. JSON이고 캐시하지 않는다 (`Cache-Control: no-store`).

```json
{"id":"default","phase":"LOBBY","tick":0,
 "factions":[{"key":"azure","name":"Azure League","taken":true,"player":"alice"},
             {"key":"crimson","name":"Crimson Pact","taken":false}]}
```

| 필드 | 의미 |
|---|---|
| `phase` | `LOBBY`, `RUNNING`, `ENDED` |
| `tick` | 현재 틱 |
| `factions[]` | 진영 ID 순 (`factions[i]`의 ID는 `i + 1`). `taken`이면 들어갈 수 없다: 살아 있는 연결이 그 진영을 잡고 있거나(`player`는 그 이름) 상대가 맡았다(`opponent`가 참. 아니면 싣지 않는다) |

- 없는 방이면 `404`.
- 나간 사람의 진영은 서버가 그 접속을 닫기 **전에** 빈 것으로 바뀐다. 요청은 접속과 다른 연결로 가서 닫으라는 말을 앞지를 수 있으므로, 화면은 나갈 때 닫으라고 한 때가 아니라 접속이 닫힌 것을 확인한 때에 묻는다(답이 없으면 5초까지 기다린다).
- 방은 일(메시지 하나나 틱 하나)을 마칠 때마다 이 요약을 새로 올려 두고, HTTP 처리기는 올라온 마지막 값을 읽는다(러스트 서버의 `Room::info`, watch 채널). 방이 멈춘 뒤에도 마지막 값을 답한다. 응답은 읽은 순간의 값이라, 그 사이에 누가 진영을 잡으면 `Hello`가 `FACTION_TAKEN`으로 거부될 수 있다.

**`GET /api/map?id=<match>`** : 접속 전에 보여 줄 지도. 본문은 `Welcome.static`과 같은 `StaticData`이고 JSON이 아니라 protobuf다(`application/x-protobuf`, `no-store`). 나라를 고르는 화면이 나라의 자리(`provinces[].polygon`과 `start_controller`)와 크기(`factions[]`의 `start_provinces`, `start_factory_levels`, `start_divisions`)를 그린다.

- 참가하지 않은 사람도 받으므로 시나리오와 지도에 적힌 것만 있다. 판이 흐르는 중에 물어도 **시작할 때의 값**이고, 지금의 사단과 재고는 들어 있지 않다. 방을 열 때 한 번 만들어 두므로 판이 무엇을 했든 바이트까지 같다.
- 없는 방이면 `404`. 유럽(4,555칸)에서 약 520KB다.

**`POST /api/replay`** : 끝난 판의 한때를 안개 없이 본다 (§9).

**정적 파일** : `sandtable-server --web <dir>`(기본 `client/dist`, 레포의 루트에서 띄울 때) 디렉토리가 서버 시작 시점에 있으면 `/`에서 제공한다. `/`(페이지)에는 `Cache-Control: no-cache`를 붙여 새 빌드가 새로고침으로 반영되게 하고, 해시가 붙은 `assets/`는 기본 캐시를 그대로 둔다.

## 9. 끝난 판 다시 보기

판이 끝나면 앉아 있는 사람은 누구나 그 판의 아무 때나 전체 지도로 볼 수 있다. 청하고 받는 것은 WebSocket이 아니라 `POST /api/replay`다: 뷰 하나가 커서(유럽의 긴 판에서 약 130KB) 방의 송신 큐에 쌓지 않으려는 것이다. 본문은 `ReplayRequest`(1KB까지), 답은 `ReplayFrame`이고 둘 다 protobuf다(`application/x-protobuf`, `no-store`).

| 청 | |
|---|---|
| `match_id`, `match_key` | 어느 방의 어느 판인가. `match_key`는 `Welcome`에서 받은 것 |
| `session_token` | `Welcome`에서 받은 토큰. 주소에 싣지 않는다: 주소는 여러 곳의 기록에 남는다 |
| `tick` | 보고 싶은 때. 끝난 틱보다 크면 끝난 틱으로 본다 |

| 답 | |
|---|---|
| `end` | 판이 끝난 틱 |
| `view` | 그 틱에 모두가 보이는 뷰([state.md §6](state.md#6-뷰-플레이어에게-보이는-상태)). 메시지는 `Snapshot`이다 |
| `broken` | 다시 돌린 판이 기록과 맞지 않는다. `view`는 없고, 다시 물어도 같다 |
| `checked` | 둘 다 없으면 아직 대조하는 중이고, 여기까지 했다. 조금 뒤에 다시 묻는다 |

| 상태 | 뜻 |
|---|---|
| `200` | `ReplayFrame` |
| `400`, `413` | 해석할 수 없는 본문, 너무 큰 본문 |
| `403` | 볼 수 없다. 판이 끝나지 않았는지, 토큰이 틀렸는지, 다른 판의 이름인지 가리지 않는다 |
| `404` | 없는 방 |
| `409` | 답하기 전에 같은 사람이 새로 청했거나 새 판이 열렸다 |
| `503` | 방이 멈췄다 |

- **끝난 판에서만 보인다.** 볼 수 있는지는 방의 태스크가 정한다(`Room::watch`): 판이 `ENDED`이고, `match_key`가 지금 판의 것이고, 토큰이 지금 앉은 사람의 것이어야 한다. 먼저 진 사람도 판이 끝나야 본다. 끝난 뒤에 들어온 사람은 볼 수 있다.
- **대조한 다음에만 보인다.** 처음 청이 오면 방마다 하나인 스레드(`crates/server/src/film.rs`)가 판을 틱 0부터 다시 돌리며 로그의 `HASH`와, 그리고 끝난 상태의 해시와 견준다. 하나라도 다르면 `broken`이고 까닭은 서버의 로그에 남는다.
- **방의 일을 막지 않는다.** 방은 청을 스레드에 넘기고 기다리지 않는다. 한 사람의 청은 마지막 것만 남는다. 다시 보기는 상태, 로그, 맡아 둔 계획을 바꾸지 않는다.
- 스레드는 돌리면서 상태를 24틱마다 잡아 두고, 128개가 넘으면 하나 걸러 버리고 간격을 두 배로 한다. 어느 때로 가든 가장 가까운 앞의 상태에서 돌린다. 이 메모리는 새 판을 열거나 서버를 끌 때까지 남는다.
