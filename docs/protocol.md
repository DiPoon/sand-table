# 명령 프로토콜

## 1. 전송

- WebSocket, 엔드포인트 `GET /ws`. **바이너리 프레임 1개 = Protobuf 메시지 1개**다. 메시지는 `ClientMessage` 또는 `ServerMessage`이고 둘 다 `oneof` 봉투다.
- 스키마는 `proto/sandtable/v1/sandtable.proto` (proto3, 패키지 `sandtable.v1`). 와이어 형식의 기준은 그 파일이고, 이 문서는 의미를 설명한다.
- 개체는 서버가 부여한 정수 ID로 가리킨다. 문자열 키(`p03`, `infantry`)와의 대응은 `Welcome.static`에 들어 있다.
- 현재 `protocol_version`은 5다. 버전이 다르면 접속을 거부한다. 수신 메시지와 프레임의 상한은 64 KiB와 `5 × 서버에서 가장 큰 방의 프로빈스 수 + 64`바이트 중 큰 값이다. 전체 지도 채우기도 한 번에 전송할 수 있다.

## 2. 접속 흐름

```
C → S   Hello{protocol_version, match_id, faction, player_name, session_token?}
S → C   Welcome{faction_id, session_token, static, status, pending_army_commands}      실패하면 Error 후 연결 종료
S → C   Snapshot{tick = T, ...}                                 이 플레이어에게 보이는 상태 전체
S → C   Delta{tick = T+1, ...}, Delta{tick = T+2, ...}, ...     틱마다 1개
```

진영 키는 `Welcome`보다 먼저 알아야 하므로, 클라이언트는 접속 전에 `GET /api/match`로 진영 목록을 받는다 (§8).

진영 배정:

- 진영 슬롯에 살아 있는 연결이 없으면 배정하고 새 `session_token`을 발급한다.
- 살아 있는 연결이 있으면 `session_token`이 일치할 때만 교체한다 (기존 연결은 끊는다). 아니면 `FACTION_TAKEN`. 교체한 연결은 기존 연결의 접속 순서를 이어받으므로 호스트는 그대로 호스트다.
- 계정·인증은 없다. 토큰은 서버 메모리에만 있어서 서버를 재시작하면 모든 슬롯이 다시 빈다.

재접속도 `Welcome` 뒤에 `Snapshot`을 받는다. `pending_army_commands`는 자기 진영에서 접수하고 아직 틱에 적용하지 않은 군단 입력이다. 서버는 접수 순서를 보존하고 이전 연결의 `client_seq`는 0으로 보낸다. 화면은 이 목록을 스냅샷의 사본에만 적용하고 다음 틱의 델타를 받으면 비운다. 그래서 일시정지 중 새로고침해도 실행 전 목록이 보인다.

방이 `LOBBY` 단계면 접속한 사람들이 진영을 잡고 기다리다가 호스트가 `StartMatch`를 보내면 시작한다. `RUNNING` 단계의 방에도 같은 흐름으로 빈 진영에 들어갈 수 있다 (중간 참여). 서버만 시뮬레이션하므로 중간 참여에 필요한 것은 `Snapshot` 한 번뿐이다.

## 3. 메시지

클라이언트 → 서버:

| 메시지 | 필드 | 설명 |
|---|---|---|
| `Hello` | `protocol_version`, `match_id`, `faction`(키), `player_name`, `session_token`(선택) | 접속 후 첫 메시지여야 한다 |
| `Command` | `client_seq`, `oneof { MoveDivision, QueueOrder, StartOperations, SetCommander, CancelOrders }` | 명령 결과는 같은 `client_seq`로 회신한다. |
| `StartMatch` | | `LOBBY` → `RUNNING`. 호스트만 |
| `SetPause` | `paused` | 일시정지/재개. 누구나 |
| `SetSpeed` | `speed` (1~5) | 배속 변경. 호스트만 |

서버 → 클라이언트:

| 메시지 | 필드 | 언제 |
|---|---|---|
| `Welcome` | `faction_id`, `session_token`, `static`, `status`, `pending_army_commands` | 접속 승인. `static`은 지도, 지형, 유닛 타입, 진영, 군단장, 예약 한도 `max_queued`와 데이터 해시를 담는다. |
| `Snapshot` | `tick`, `provinces[]`, `divisions[]`, `armies[]`, `faction` | 접속 직후 1회. `faction`은 늘 있다 |
| `Delta` | `tick`, `provinces[]`, `divisions[]`, `removed[]`, `armies[]`, `faction` | 틱마다 1개. 변화가 없어도 `tick`만 담아 보낸다. `faction`은 바뀐 틱에만 있다 |
| `CommandResult` | `client_seq`, `status`, `reason`, `apply_tick` | 명령 접수 직후. 드물게 적용 시점에 한 번 더 (거부) |
| `MatchStatus` | `phase`, `paused`, `speed`, `tick`, `host_faction`, `players[]` | 단계·일시정지·배속·호스트·참가자가 바뀔 때 전원에게 |
| `Error` | `code`, `message`, `fatal` | 프로토콜 오류. `fatal`이면 서버가 연결을 닫는다 |

## 4. 명령과 검증

사단 직접 이동과 군단 명령 네 종류를 지원한다.

**`MoveDivision{division_id, destination}`** : 사단을 목적지 프로빈스로 보낸다. 경로는 서버가 계산한다 ([rules.md §1](rules.md)).

| 검사 | 거부 사유 |
|---|---|
| 메시지를 해석할 수 없음 | `MALFORMED` |
| 사단이 없거나 내 진영 소유가 아님 | `NOT_YOUR_DIVISION` |
| 사단이 후퇴 중 | `DIVISION_RETREATING` |
| 목적지 프로빈스 ID가 없음 | `UNKNOWN_PROVINCE` |
| 경로가 없음 (통행 불가 지형, 단절) | `NO_PATH` |
| 진영의 대기 명령이 상한 초과 | `QUEUE_FULL` |
| 방이 아직 시작하지 않음 | `MATCH_NOT_STARTED` |

- `NOT_YOUR_DIVISION`은 "없음"과 "남의 것"을 일부러 구분하지 않는다. 구분하면 보이지 않는 적 사단의 생존 여부가 새어 나간다.
- 목적지가 현재 위치면 이동 취소(정지)로 처리한다.
- 전투 중인 사단에도 명령을 내릴 수 있다. 공격 취소와 방어 측의 이탈이 이것으로 이루어진다.
- `LOBBY` 단계에서는 명령을 받지 않는다 (`MATCH_NOT_STARTED`).
- 접수와 적용의 흐름은 [tick.md §4](tick.md).

### 군단 명령

| 명령 | 필드 | 동작 |
|---|---|---|
| `QueueOrder` | `army_id`, `task` | 일회성 명령을 끝에 붙인다. 선행 명령이 없는 전선은 즉시 등록한다. |
| `StartOperations` | `army_id` | 목록의 점령을 승인한다. 목록이 비면 승인이 끝난다. |
| `SetCommander` | `army_id`, `commander` | 군단장을 배정한다. 0은 해임이다. 같은 진영의 다른 군단에 배정되어 있으면 옮긴다. |
| `CancelOrders` | `army_id` | 전술적 후퇴를 보존하고 전선과 명령, 소속 사단의 자동 배치와 직접 이동을 초기화한다. |

`Task`는 종류와 프로빈스 ID 배열을 가진다. `TRACKING`과 `FIXED`는 그린 순서, `OCCUPY`는 브러시 또는 채우기로 확정한 모든 목표, `RALLY`는 목적지 한 칸을 보낸다. 점령 입력은 저장할 때 정렬하고 중복을 제거한다.

| 검사 | 거부 사유 |
|---|---|
| 명령 본문 또는 종류 오류, 목적지 수 오류 | `MALFORMED` |
| 자기 군단이 아님 | `NOT_YOUR_ARMY` |
| 알 수 없는 프로빈스 또는 군단장 | `UNKNOWN_PROVINCE`, `UNKNOWN_COMMANDER` |
| 빈 전선, 256칸 초과, 단절, 중복, 통행 불가 | `INVALID_LINE` |
| 전선에 적지가 있거나 집결지가 통행 가능한 아군 영토가 아님 | `NOT_FRIENDLY` |
| 점령 목표가 비었거나 아군 또는 통행 불가 칸 포함 | `INVALID_TARGET` |
| 목표 중 담당 전선에 닿지 않는 성분이 있음 | `OUT_OF_REACH` |
| 군단별 후속 예약 한도 초과 또는 고정 전선에서 추가 점령 예약 | `PLAN_FULL` |
| 점령에 필요한 전선 또는 실행할 점령 명령이 없음 | `NO_OBJECTIVE` |

접수할 때 같은 군단의 미적용 입력을 순서대로 반영한다. [명령 작성 규칙](rules.md#94-목표-확정과-예상-전황)에 따라 새 명령을 검사하고, 틱 적용 때 재검증한다. 이미 등록된 명령의 조건이 사라지면 실행 상태에 대기 사유를 표시한다.

## 5. 스냅샷과 델타

서버는 세션마다 "마지막으로 보낸 뷰"를 기억하고, 틱마다 새 뷰를 계산해 **달라진 레코드만** 보낸다. 뷰의 정의는 [state.md §6](state.md).

| 레코드 | 필드 |
|---|---|
| `ProvinceView` | `id`, `controller`, `visible`, `in_battle` (`visible`일 때만 의미 있음) |
| `DivisionView` | `id`, `faction`, `type`, `name`, `province`, `strength`, `org`, `retreating` |
| `DivisionView` (자기 사단만 추가) | `path[]`, `progress`, `supply`, `army`(0 = 없음), `has_post`, `post`, `planning`(%, 내림) |
| `FactionView` (자기 진영만) | `reserve`(예비 병력) |
| `ArmyView` (자기 진영만) | `id`, `name`, `commander`, `ready_tick`, `front`(유지 방식·최초·현재 집합), `queue`(현재부터 순서대로), `running`(점령 실행 승인), `wait`(대기 사유) |

- `Snapshot` = 뷰 전체. `Delta` = 직전 틱 뷰와의 차이.
- `Delta.provinces[]`, `Delta.divisions[]`, `Delta.armies[]`에는 새로 보이거나 값이 바뀐 레코드가 통째로 들어간다 (필드 단위 델타는 나중에). 군은 사라지지 않는다. 남은 지연 틱은 틱마다 바뀌므로 보내지 않고 `ready_tick`을 보낸다. 클라이언트가 센다.
- `Delta.faction`은 자기 진영의 예비 병력이 바뀐 틱에만 있고, 있으면 통째로 바꾼다. 없으면 "그대로"다. 0이 된 것은 0이 담긴 메시지로 온다. 정적 데이터(`Welcome.static`)의 진영에는 처음 예비 병력을 싣지 않는다.
- `Delta.removed[]`는 뷰에서 사라진 사단이다: `{id, reason}`.
  - `DESTROYED` : 소멸했고, 그 순간을 볼 수 있었음 (자기 사단은 항상). 마지막으로 본 위치가 아니라 소멸한 프로빈스가 시야 안인지로 판단한다. 같은 틱에 시야 밖으로 이동한 뒤 소멸할 수 있기 때문이다
  - `OUT_OF_SIGHT` : 시야에서 벗어남 (그 뒤의 생사는 알 수 없음)
- 불변식: `Snapshot`에 `Delta`를 순서대로 적용한 결과는 그 틱의 서버 측 뷰와 정확히 같다. 테스트로 보장한다.

## 6. 방 제어

- `StartMatch`, `SetPause`, `SetSpeed`는 시뮬레이션 명령이 아니다. 즉시 적용되고 로그에 남지 않는다. `LOBBY` 단계에서 `SetPause`는 무시한다.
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
| `phase` | `LOBBY` 또는 `RUNNING` |
| `tick` | 현재 틱 |
| `factions[]` | 진영 ID 순 (`factions[i]`의 ID는 `i + 1`). `taken`이면 살아 있는 연결이 그 진영을 잡고 있고, `player`는 그 이름 |

- 없는 방이면 `404`.
- 방은 일(메시지 하나나 틱 하나)을 마칠 때마다 이 요약을 새로 올려 두고, HTTP 처리기는 올라온 마지막 값을 읽는다(러스트 서버의 `Room::info`, watch 채널). 방이 멈춘 뒤에도 마지막 값을 답한다. 응답은 읽은 순간의 값이라, 그 사이에 누가 진영을 잡으면 `Hello`가 `FACTION_TAKEN`으로 거부될 수 있다.

**정적 파일** : `sandtable-server --web <dir>`(기본 `client/dist`, 레포의 루트에서 띄울 때) 디렉토리가 서버 시작 시점에 있으면 `/`에서 제공한다. `/`(페이지)에는 `Cache-Control: no-cache`를 붙여 새 빌드가 새로고침으로 반영되게 하고, 해시가 붙은 `assets/`는 기본 캐시를 그대로 둔다.
