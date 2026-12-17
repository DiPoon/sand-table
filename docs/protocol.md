# 명령 프로토콜

## 1. 전송

- WebSocket, 엔드포인트 `GET /ws`. **바이너리 프레임 1개 = Protobuf 메시지 1개**다. 메시지는 `ClientMessage` 또는 `ServerMessage`이고 둘 다 `oneof` 봉투다.
- 스키마는 `proto/sandtable/v1/sandtable.proto` (proto3, 패키지 `sandtable.v1`). 같은 폴더의 `staff.proto`는 화면과 참모가 주고받는 것이고 서버로 오지 않는다([operations.md §8](operations.md#8-화면과-저장)). 와이어 형식의 기준은 그 파일이고, 이 문서는 의미를 설명한다.
- 개체는 서버가 부여한 정수 ID로 가리킨다. 문자열 키(`p03`, `infantry`)와의 대응은 `Welcome.static`에 들어 있다.
- 현재 `protocol_version`은 10이다. 버전이 다르면 접속을 거부한다. 수신 메시지와 프레임의 상한은 64 KiB와 `5 × 서버에서 가장 큰 방의 프로빈스 수 + 64`바이트 중 큰 값이다. 전체 지도의 점령 대상도 한 번에 전송할 수 있다.

## 2. 접속 흐름

```
C → S   Hello{protocol_version, match_id, faction, player_name, session_token?}
S → C   Welcome{faction_id, session_token, static, status, pending_army_commands, match_key}      실패하면 Error 후 연결 종료
S → C   Snapshot{tick = T, ...}                                 이 플레이어에게 보이는 상태 전체
S → C   Delta{tick = T+1, ...}, Delta{tick = T+2, ...}, ...     틱마다 1개
```

진영 키는 `Welcome`보다 먼저 알아야 하므로, 클라이언트는 접속 전에 `GET /api/match`로 진영 목록을 받는다 (§8).

진영 배정:

- 진영 슬롯에 살아 있는 연결이 없으면 배정하고 새 `session_token`을 발급한다.
- 살아 있는 연결이 있으면 `session_token`이 일치할 때만 교체한다 (기존 연결은 끊는다). 아니면 `FACTION_TAKEN`. 교체한 연결은 기존 연결의 접속 순서를 이어받으므로 호스트는 그대로 호스트다.
- 계정·인증은 없다. 토큰은 서버 메모리에만 있어서 서버를 재시작하면 모든 슬롯이 다시 빈다.

재접속도 `Welcome` 뒤에 `Snapshot`을 받는다. `pending_army_commands`는 자기 진영에서 접수하고 아직 틱에 적용하지 않은 입력이다. 사단 이동과 항복만 빠지고 군단과 야전군, 건설과 창설, 받는 차례의 명령이 들어 있다. 서버는 접수 순서를 보존하고 이전 연결의 `client_seq`는 0으로 보낸다. 화면은 이 목록을 스냅샷의 사본에만 적용하고 다음 틱의 델타를 받으면 비운다. 그래서 일시정지 중 새로고침해도 실행 전 목록이 보인다.

방이 `LOBBY` 단계면 접속한 사람들이 진영을 잡고 기다리다가 호스트가 `StartMatch`를 보내면 시작한다. `RUNNING` 단계의 방에도 같은 흐름으로 빈 진영에 들어갈 수 있다 (중간 참여). 서버만 시뮬레이션하므로 중간 참여에 필요한 것은 `Snapshot` 한 번뿐이다.

## 3. 메시지

클라이언트 → 서버:

| 메시지 | 필드 | 설명 |
|---|---|---|
| `Hello` | `protocol_version`, `match_id`, `faction`(키), `player_name`, `session_token`(선택) | 접속 후 첫 메시지여야 한다 |
| `Command` | `client_seq`, [명령 본문](#4-명령과-검증) 하나 | 명령 결과는 같은 `client_seq`로 회신한다. |
| `StartMatch` | | `LOBBY` → `RUNNING`. 호스트만 |
| `SetPause` | `paused` | 일시정지/재개. 누구나 |
| `SetSpeed` | `speed` (1~5) | 배속 변경. 호스트만 |
| `Rematch` | | 끝난 판 다음에 같은 시나리오의 새 판을 연다. 호스트만, `ENDED`에서만. 모두가 같은 연결로 새 `Welcome`과 `Snapshot`을 받는다 |

서버 → 클라이언트:

| 메시지 | 필드 | 언제 |
|---|---|---|
| `Welcome` | `faction_id`, `session_token`, `static`, `status`, `pending_army_commands`, `match_key` | 접속 승인, 그리고 새 판이 열렸을 때. `static`은 지도, 지형, 유닛 타입, 진영, 군단장, 예약 한도 `max_queued`, 제한 시간 `time_limit`(틱, 0은 없음), 시설의 레벨마다의 값 `economy`, 참모가 쓰는 규칙의 상수 `operations`(나아갈 최소 조직력, 시야, 성향마다의 출발 문턱)와 데이터 해시를 담는다. `match_key`는 새 판이 열리면 바뀐다. 틱이 되감겨도 이 값이 같으면 복구한 같은 판이다. |
| `Snapshot` | `tick`, `provinces[]`, `rails[]`, `divisions[]`, `armies[]`, `faction`, `scores[]` | `Welcome` 직후 1회. `faction`은 늘 있다. `scores`는 진영마다의 지금 실제 집결량(진영 번호 순)이고, 제한 시간이 없는 판에서는 비어 있다 |
| `Delta` | `tick`, `provinces[]`, `rails[]`, `divisions[]`, `removed[]`, `armies[]`, `faction`, `scores[]` | 틱마다 1개. 변화가 없어도 `tick`만 담아 보낸다. `faction`과 `scores`는 바뀐 틱에만 있다 |
| `CommandResult` | `client_seq`, `status`, `reason`, `apply_tick` | 명령 접수 직후. 드물게 적용 시점에 한 번 더 (거부) |
| `MatchStatus` | `phase`, `paused`, `speed`, `tick`, `host_faction`, `players[]`, `defeats[]`, `result` | 단계·일시정지·배속·호스트·참가자·진 진영이 바뀔 때 전원에게. `defeats`는 진 진영과 까닭이고, `result`는 `ENDED`에서만 있다: 이긴 진영(0은 무승부), 진영마다의 집결량과 잃은 사단의 수 |
| `Error` | `code`, `message`, `fatal` | 프로토콜 오류. `fatal`이면 서버가 연결을 닫는다 |

## 4. 명령과 검증

사단 직접 이동과 군단·야전군 명령을 지원한다.

`MoveDivision{division_id, destination, append}`은 사단을 목적지 프로빈스로 보낸다. 경로는 서버가 계산한다 ([rules.md §1](rules.md)). `append`면 앞의 이동을 지우지 않고 그 뒤에 쌓는다. 접수할 때는 아직 적용하지 않은 같은 사단의 이동 뒤에 쌓는 것으로 보고 검사한다.

`MarchDivision{division_id, path[]}`은 사단이 걸을 칸을 차례로 준다. 길은 보내는 쪽이 찾는다. 첫 칸은 사단이 있는 칸의 이웃이고, 길이는 1~128이다. 서버는 이웃한 칸인지와 길이만 보므로 명령 하나의 비용이 작고 일정하다. `HaltDivision{division_id}`는 사단을 세운다. 적 칸에서 싸우는 사단이면 그 칸을 계속 치라는 뜻이다. 둘 다 쌓아 둔 목적지를 지운다. 같은 틱에 세운 다음 길을 주면 진행도가 처음부터 쌓인다.

| 검사 | 거부 사유 |
|---|---|
| 메시지를 해석할 수 없음. 칸 목록이 비었거나 128칸보다 김 | `MALFORMED` |
| 사단이 없거나 내 진영 소유가 아님 | `NOT_YOUR_DIVISION` |
| 사단이 후퇴 중 | `DIVISION_RETREATING` |
| 목적지나 길의 프로빈스 ID가 없음 | `UNKNOWN_PROVINCE` |
| 길의 칸이 바로 앞 칸에서 들어갈 수 있는 이웃이 아님 | `INVALID_ROUTE` |
| 경로가 없음 (통행 불가 지형, 단절). 쌓을 때는 앞의 목적지에서 땅으로 이어지지 않음 | `NO_PATH` |
| 쌓아 둔 목적지가 이미 8개 | `PLAN_FULL` |
| 진영의 대기 명령이 상한 초과 | `QUEUE_FULL` |
| 방이 아직 시작하지 않음 | `MATCH_NOT_STARTED` |
| 판이 끝났거나 자기 진영이 이미 졌음. 모든 명령에 공통이다 | `MATCH_OVER` |

- `NOT_YOUR_DIVISION`은 "없음"과 "남의 것"을 일부러 구분하지 않는다. 구분하면 보이지 않는 적 사단의 생존 여부가 새어 나간다.
- 목적지가 현재 위치면 이동 취소(정지)로 처리한다. 적 칸에서 싸우는 사단이면 물러나던 걸음을 거두고 그 칸을 계속 치라는 뜻이다.
- 전투 중인 사단에도 명령을 내릴 수 있다. 공격 측과 방어 측의 이탈이 이것으로 이루어진다.
- `LOBBY` 단계에서는 명령을 받지 않는다 (`MATCH_NOT_STARTED`).
- 접수와 적용의 흐름은 [tick.md §4](tick.md).

### 항복

`Surrender{}`는 적용된 틱에 자기 진영을 판에서 뺀다([rules.md §10](rules.md#10-승패)). 다른 명령처럼 로그에 남고, 일시정지 중이면 재개한 뒤의 첫 틱에 적용된다. 한 번 더 묻는 것은 화면이 한다.

### 군단과 야전군

| 명령 | 필드 | 동작 |
|---|---|---|
| `QueueOrder` | `army_id`, `order_id`, `task` | 작전을 목록 끝에 붙인다. `order_id`는 그 조직의 `last_order_id + 1`이어야 한다. 처음에는 실행을 기다린다. |
| `ReplaceOrder` | `army_id`, `order_id`, `task` | 번호로 가리킨 현재 또는 후속 작전의 대상을 다시 지정한다. 번호는 명령이 끝날 때까지 바뀌지 않는다. 빈 점령 집합은 기존 점령만 지운다. |
| `StartOperations` | `army_id` | 작전을 실행하거나 중지·실패 대기에서 재개한다. |
| `StopOperations` | `army_id` | 목록을 보존하고 능동적인 이동과 공격을 중지한다. 적 칸에서 싸우던 사단은 [스스로 물러난다](rules.md#스스로-물러나기). |
| `CancelOrders` | `army_id` | 해당 조직의 직접 이동과 모든 작전을 지운다. 하위에 직접 내린 명령과 강제 후퇴는 유지한다. |
| `MoveArmy` | `army_id`, `destination`, `append` | 해당 조직의 작전과 예약을 지우고 가용 부대를 목적지로 보낸다. `append`면 지금의 집결지 뒤에 쌓는다. 집결 중이 아니면 그냥 보내는 것과 같다. |
| `AssignDivisions` | `division_ids`, `army_id`, `new_corps` | 사단들을 군단에 넣는다. `army_id`가 0이면 군단에서 빼고, `new_corps`면 새 군단을 만들어 넣는다. 자기의 살아 있는 사단이 아닌 번호는 건너뛰고, 하나도 남지 않으면 `NOT_YOUR_DIVISION`으로 거부한다. |
| `SetCommander` | `army_id`, `commander` | 군단장을 옮기거나 배정한다. 0은 해임이다. |
| `CreateField` | `army_id` | 첫 군단을 지정해 야전군을 만든다. 발급된 번호는 델타에서 확인한다. |
| `DisbandField` | `army_id` | 야전군을 해체하고 소속 군단을 독립시킨다. |
| `AttachCorps` | `army_id`, `field` | 군단을 야전군에 편입하거나 0으로 이탈시킨다. |
| `AssignSector` | `army_id`, `province`, `corps` | 야전군 전선의 아군 칸을 소속 군단에 배정한다. 0으로 자동 분담을 복원한다. |

`Task`는 종류와 프로빈스 ID 배열을 담는다. `FRONT`와 `DESTROY`는 클릭한 칸 하나, `OCCUPY`는 브러시·지우개 적용 후의 전체 집합이다. 첫 두 종류는 실제 통제권에서 대상을 산출한다. `DESTROY`는 클릭할 때 화면이 보인 유형 `expected_kind`와 대상 영역의 해시 `area_hash`도 담는다. 서버는 자기가 산출한 것과 대조하는 데에만 쓰고, 다르면 거부한다. 해시는 담당 아군 영토와 목표 집합을 차례로 (길이, 오름차순 ID)의 u32 리틀 엔디언으로 이어 쓴 바이트열의 FNV-1a 64비트 값이다. 점령 목록의 중복을 제거하고 ID 순으로 정렬한다.

| 검사 | 거부 사유 |
|---|---|
| 명령 본문, 종류 또는 클릭 칸 수 오류. 사단의 목록이 있을 수 있는 수보다 김 | `MALFORMED` |
| 소유하지 않거나 해체된 조직 | `NOT_YOUR_ARMY` |
| 없는 직접 이동 목적지 또는 군단장 | `UNKNOWN_PROVINCE`, `UNKNOWN_COMMANDER` |
| 통행 불가능한 직접 이동 목적지 | `NO_PATH` |
| 전선 입력이 아군 접경 칸이 아님 | `INVALID_LINE` |
| 섬멸·점령 입력이 유효하지 않거나 전선 분담 칸이 현재 전선에 없음 | `INVALID_TARGET` |
| 조직별 후속 예약이나 쌓아 둔 집결지의 한도 초과 | `PLAN_FULL` |
| 군단이 이미 9개 | `CORPS_FULL` |
| 수행·수정할 작전이 없거나 포위 해제 확정 후 재지정 시도 | `NO_OBJECTIVE` |
| 지속 임무 뒤에 예약이 남는 추가·수정 | `PERSISTENT` |
| 잘못된 조직 종류, 소속 또는 편성 | `INVALID_FORMATION` |
| 추가할 번호가 다음 번호가 아니거나, 수정할 번호의 작전이 이미 끝났거나 지워짐 | `STALE_ORDER` |
| 섬멸의 유형이나 대상 영역이 지정할 때와 다름 | `TARGET_CHANGED` |

같은 진영의 미적용 조직 입력을 순서대로 반영해 [작전 규칙](rules.md#9-작전-계층)에 따라 접수하고 틱 적용 때 재검증한다. 목표에 당장 닿을 수 없는 경우에는 작전을 유지하며 대기 사유를 표시한다.

### 건설, 창설, 차례

| 명령 | 필드 | 동작 |
|---|---|---|
| `Build` | `facility`, `provinces[]`, `level` | 칸마다 생산 시설이나 허브를 `level`까지 짓는다. 자기가 통제하지 않는 칸은 건너뛴다. 이미 짓고 있으면 목표만 바꾼다. |
| `BuildRail` | `route[]`, `level` | 이웃한 칸을 차례로 잇는 철도를 `level`까지 짓는다. 이미 그 레벨인 변은 건너뛴다. |
| `Raise` | `province`, `unit_type`, `army_id`, `count` | 가동 중인 자기 허브가 있는 칸에서 사단을 1~20개 만든다. `army_id`가 0이면 독립 사단이다. |
| `PauseWorks` | `work_ids[]`, `paused` | 일을 멈추거나 잇는다. |
| `CancelWorks` | `work_ids[]` | 일을 거둔다. 시설의 진행량은 남고, 창설의 진행량은 사라진다. |
| `Prioritize` | `who`, `before` | 받는 차례에서 `who`를 `before` 앞으로 옮긴다. `before`가 없으면 맨 뒤다. |
| `ResetPriority` | `who` | `who`에 따로 준 자리를 거둔다. 없으면 모두 자동으로 되돌린다. |

`Claimant`는 부류 여섯(싸우는 사단, 나머지 사단, 창설, 허브, 철도, 생산 시설)이나 군단, 사단, 일 하나다. 규칙은 [economy.md §2](economy.md#짓기)와 [§7](economy.md#7-수요와-우선순위)에 있다.

| 검사 | 거부 사유 |
|---|---|
| 명령 본문, 유닛 타입, 사단의 수 오류. 칸의 목록이 지도의 칸 수보다 길거나, 일의 목록이 200보다 김 | `MALFORMED` |
| 지을 수 있는 칸이 하나도 없음, 철도의 길에 자기가 통제하지 않는 칸이 있음 | `INVALID_SITE` |
| 모든 칸이나 변이 이미 그 레벨이거나, 목표가 최고 레벨을 넘음 | `MAX_LEVEL` |
| 철도의 길이 이웃한 칸으로 이어지지 않음 | `INVALID_ROUTE` |
| 칸에 가동 중인 자기 허브가 없음 | `NO_HUB` |
| 없는 군단, 야전군 | `NOT_YOUR_ARMY`, `INVALID_FORMATION` |
| 없는 일, 없는 자리 | `UNKNOWN_WORK` |
| 벌여 둔 일이 200개를 넘게 됨 | `WORKS_FULL` |

같은 진영이 먼저 보낸, 아직 적용되지 않은 건설·창설·차례 명령까지 적용한 뒤를 보고 접수한다. 그래서 일시정지 중에도 차례를 거듭 바꿀 수 있다. 틱에 적용할 때 다시 검증한다. 상대의 일이나 차례는 어떤 거부 사유로도 드러나지 않는다.

## 5. 스냅샷과 델타

서버는 세션마다 "마지막으로 보낸 뷰"를 기억하고, 틱마다 새 뷰를 계산해 **달라진 레코드만** 보낸다. 뷰의 정의는 [state.md §6](state.md).

| 레코드 | 필드 |
|---|---|
| `ProvinceView` | `id`, `controller`, `visible`, `in_battle` (`visible`일 때만 의미 있음), `factory`와 `hub`(레벨, 공개) |
| `ProvinceView.own` (자기가 통제하는 칸만) | `stock`, `load`(허브가 쓴 분배 능력), `zone`(생산품이 모이는 허브. 없으면 미소속), `gathering`과 `delivery`(‰), `beyond`(한 칸 더 나간 사단이 받을 효율, 0이면 여기가 끝), `factory_work`와 `hub_work`(건설 진행량) |
| `RailView` | `a`, `b`(`a < b`), `level`(공개. 0은 첫 레벨을 짓는 중), `flow`(`a`에서 `b`로 나른 양. 양 끝을 모두 통제할 때만), `work`(건설 진행량. 같은 조건) |
| `DivisionView` | `id`, `faction`, `type`, `name`, `province`, `strength`, `org`, `retreating` |
| `DivisionView` (자기 사단만 추가) | `path[]`, `waypoints[]`(그 다음에 갈 곳), `progress`, `supply`(가장 잘 닿는 허브의 분배 효율, ‰), `shortage`(회복이 모자란 까닭), `received`(지난 틱에 받은 생산품), `army`(0 = 없음), `has_post`, `post`, `planning`(%, 내림), `halt`(경로를 두고도 나서지 못하는 까닭), `entered_from`(적 칸에서 싸울 때 떠나온 칸) |
| `FactionView` (자기 진영만) | 지난 틱의 `potential`(잠재 생산량), `gathered`(집결량), `repaired`·`built`·`mustered`(회복, 건설, 창설에 쓴 양), `wasted`(버린 양), 그리고 `works[]`(짓고 만드는 일)와 `order[]`(받는 차례. 비어 있으면 자동) |
| `ArmyView` (자기 진영만) | `id`, `name`, `commander`, `field`, `dissolved`, `parent`, `ready_tick`, `last_order_id`, `order_ids`, `queue`, `running`, `wait`, `destination`, `waypoints`, `pins`, `sectors`, `sweep_lost` |

- `queue`는 서버가 추적한 `Mission` 배열이다. 전선은 방향이 있는 `borders`, 점령·포위·본토는 `targets`, 아군 소탕은 `territory`와 `targets`를 전한다. 포위 해제가 확정된 예약은 `BREACHED`다. `order_ids`는 `queue`와 같은 순서의 명령 번호다. `destination`은 선택 필드라서 목적지 0과 목적지 없음이 구분된다.
- `pins`는 수동 분담, `sectors`는 실제 배치 계획이다. 야전군을 해체하면 해당 레코드를 `dissolved`로 갱신한다. 미발급 번호는 보내지 않는다.
- 공격 측은 따로 싣지 않는다. 후퇴 중이 아닌데 `province`의 `controller`가 자기 `faction`이 아닌 사단이 그 칸의 공격 측이다.
- `halt`는 `HALT_ORGANIZATION`(적지 앞에서 나아갈 조직력이 차기를 기다림)이나 `HALT_OPPOSED`([우선권](rules.md#우선권)을 가진 적이 같은 변을 반대로 차지함)다. `HALT_OPPOSED`는 시야 안의 적이 이쪽으로 걷기 시작했다는 것을 뜻하지만, 자기 사단이 나서지 못하는 것으로 이미 드러나는 사실이다. 어느 사단이 얼마나 왔는지는 싣지 않는다.
- `entered_from`은 선택 필드라서 프로빈스 0과 없음이 구분된다. 다른 진영의 사단에는 싣지 않으므로, 화면은 들어온 적이 어디서 왔는지 표시하지 못한다.
- `Welcome.static.geometry`가 있으면 `vertices`는 1/1024 km 단위의 정수 좌표, 각 `polygon`은 꼭짓점 번호의 순환 목록이다. 생성 지도의 표시와 클릭은 이 형상을 사용한다. 실제 인접은 `edges`를 따른다.
- `Snapshot` = 뷰 전체. `Delta` = 직전 틱 뷰와의 차이.
- `Delta.provinces[]`, `Delta.divisions[]`, `Delta.armies[]`에는 새로 보이거나 값이 바뀐 레코드가 통째로 들어간다 (필드 단위 델타는 나중에). 소속 사단이 모두 소멸해도 조직은 유지된다. 남은 지연 틱은 틱마다 바뀌므로 보내지 않고 `ready_tick`을 보낸다. 클라이언트가 센다.
- `Delta.faction`은 자기 진영의 장부가 바뀐 틱에만 있고, 있으면 통째로 바꾼다. 없으면 "그대로"다. 모두 0이 된 것은 빈 메시지로 온다.
- 생산품의 양은 모두 1,000분의 1 단위다. `zone`과 `flow`는 선택 필드라서 0과 없음이 구분된다.
- `Delta.rails[]`에는 새로 놓였거나 값이 바뀐 철도가 통째로 들어간다. 완공된 철도는 사라지지 않는다. 짓다 만 철도는 레벨 0으로 양 끝을 통제하는 진영에게만 보이고, 더 볼 수 없게 되면 `work` 없이 레벨 0으로 한 번 더 와서 지우라는 뜻이 된다.
- `Delta`의 프로빈스 레코드에는 재고가 들어 있어, 허브의 재고가 움직이는 동안에는 그 칸이 틱마다 온다.
- `Delta.removed[]`는 뷰에서 사라진 사단이다: `{id, reason}`.
  - `DESTROYED` : 소멸했고, 그 순간을 볼 수 있었음 (자기 사단은 항상). 마지막으로 본 위치가 아니라 소멸한 프로빈스가 시야 안인지로 판단한다. 같은 틱에 시야 밖으로 이동한 뒤 소멸할 수 있기 때문이다
  - `OUT_OF_SIGHT` : 시야에서 벗어남 (그 뒤의 생사는 알 수 없음)
- 불변식: `Snapshot`에 `Delta`를 순서대로 적용한 결과는 그 틱의 서버 측 뷰와 정확히 같다. 테스트로 보장한다.

## 6. 방 제어

- `StartMatch`, `SetPause`, `SetSpeed`, `Rematch`는 시뮬레이션 명령이 아니다. 즉시 적용되고 로그에 남지 않는다. `LOBBY` 단계에서 `SetPause`는 무시한다.
- 적용되면 `MatchStatus`를 방 전체에 보낸다. 범위 밖 배속은 `Error{INVALID_SPEED}`, 호스트가 아닌 사람의 시작/배속 요청은 `Error{NOT_HOST}` (둘 다 연결 유지).

## 7. 오류와 연결 관리

- `Error.code`: `BAD_MESSAGE`, `UNSUPPORTED_VERSION`, `UNKNOWN_MATCH`, `UNKNOWN_FACTION`, `FACTION_TAKEN`, `NOT_JOINED`, `NOT_HOST`, `INVALID_SPEED`, `SLOW_CONSUMER`, `SERVER_SHUTDOWN`.
- 세션마다 상한이 있는 송신 큐를 둔다. 느린 클라이언트 때문에 틱 루프가 멈추지 않는다. 큐가 넘치면 `SLOW_CONSUMER`로 끊고 (큐에 남은 메시지를 다 보낸 뒤 이 오류를 보낸다), 클라이언트는 재접속해 새 스냅샷을 받는다.
- `Hello` 이후에도 해석할 수 없는 메시지(디코딩 실패, 텍스트 프레임, 빈 `oneof`)를 받으면 `BAD_MESSAGE`(fatal)를 보내고 끊는다.
- `MatchStatus`는 이벤트(메시지 하나 또는 틱 하나)를 다 처리한 뒤에 한 번 보낸다. 그 사이에 느린 클라이언트가 끊겨도 남은 참가자는 최종 상태를 마지막으로 받는다.
- `Delta.tick`은 항상 직전 값 + 1이다. 건너뛰었다면 클라이언트는 재접속한다.
- 일시정지 중에는 `Delta`가 오지 않는다. 연결 생존 확인은 WebSocket ping/pong으로 한다.

## 8. HTTP

같은 서버가 WebSocket 외에 HTTP로 두 가지를 제공한다.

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
| `factions[]` | 진영 ID 순 (`factions[i]`의 ID는 `i + 1`). `taken`이면 살아 있는 연결이 그 진영을 잡고 있고, `player`는 그 이름 |

- 없는 방이면 `404`.
- 방은 일(메시지 하나나 틱 하나)을 마칠 때마다 이 요약을 새로 올려 두고, HTTP 처리기는 올라온 마지막 값을 읽는다(러스트 서버의 `Room::info`, watch 채널). 방이 멈춘 뒤에도 마지막 값을 답한다. 응답은 읽은 순간의 값이라, 그 사이에 누가 진영을 잡으면 `Hello`가 `FACTION_TAKEN`으로 거부될 수 있다.

**정적 파일** : `sandtable-server --web <dir>`(기본 `client/dist`, 레포의 루트에서 띄울 때) 디렉토리가 서버 시작 시점에 있으면 `/`에서 제공한다. `/`(페이지)에는 `Cache-Control: no-cache`를 붙여 새 빌드가 새로고침으로 반영되게 하고, 해시가 붙은 `assets/`는 기본 캐시를 그대로 둔다.
