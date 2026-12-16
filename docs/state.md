# 상태 모델

## 1. 세 층

| 층 | 내용 | 변경 | 해시 |
|---|---|---|---|
| 정적 데이터 `World` | 프로빈스 형상과 그래프, 지형, 유닛 타입, 규칙 상수, 지휘관, 시나리오(진영과 그 처음 예비 병력, 군, 처음 사단) | 방 생성 후 불변 | 데이터 해시 |
| 동적 상태 `State` | 틱, 프로빈스 통제, 사단, 군, 진영의 예비 병력 | `Step`만 변경 | 상태 해시 |
| 뷰 `View` | 플레이어 한 명에게 보이는 `State`의 부분 | 매 틱 `State`에서 파생 | 없음 (저장 안 함) |

`Step(World, State, 명령) → State'`가 유일한 상태 전이다.

## 2. ID와 단위

| 대상 | 표현 |
|---|---|
| 프로빈스, 지형, 유닛 타입 | 데이터 파일에서는 문자열 키(`p03`, `hills`, `infantry`). 로드할 때 키 사전순으로 정렬해 0부터 정수 ID를 붙인다(유닛 타입은 `armor` 0, `breakthrough` 1, `infantry` 2) |
| 진영 | 같은 방식으로 1부터. `0`은 "없음" |
| 지휘관 | 키의 사전순으로 1부터. `0`은 "없음" |
| 군단·야전군 | 시나리오에 적힌 군단은 1부터 번호를 매긴다. 군단이 N개이면 야전군은 각 군단과 같은 진영에 N+1부터 2N까지 한 자리씩 배정한다. `0`은 소속 없음 |
| 사단 | 1부터 순차 발급 (시나리오에 적힌 순서). 재사용하지 않는다 |
| 시간 | 틱 (1틱 = 1시간) |
| 거리 / 속도 | km / km÷틱 (정수) |
| 비율 | 천분율 ‰ (1000 = 100%) |
| 병력, 조직력 | 정수 포인트 |

## 3. 정적 데이터 (`data/`)

```
data/
├── rules.yaml                # 전투·보급·시야·작전·증원 상수, 지형 타입
├── units.yaml                # 유닛 타입(보병사단, 돌파사단, 기갑사단)
├── commanders.yaml           # 지휘관 (지금은 시험용 셋)
├── maps/sample.yaml          # 프로빈스 + 간선 (손으로 쓴 16칸)
├── maps/generated.yaml       # sandtable-mapgen이 만든 맵 (주, 강, 철도, 승점 포함)
└── scenarios/*.yaml          # 맵 참조, 진영(수도, 영토), 초기 사단
```

```yaml
# maps/sample.yaml
provinces:
  - {id: p01, name: Ashford, terrain: plains, pos: [120, 80], hub: true, coast: true}
edges:
  - [p01, p02, 40]          # a, b, 거리(km). 양방향

# coast는 바다나 지도 끝에 닿는 육지 표시다. 기본값은 거짓이며 데이터 해시에 들어간다.
# maps/generated.yaml: 위에 더해 (모두 선택)
provinces:
  - {id: p0005, name: "Couzirria", terrain: urban, pos: [1094, 787], state: s19, vp: 4, hub: true}
states:                     # 주. 시뮬레이션 코드에서는 Region (State는 동적 상태 이름이라)
  - {id: s19, name: "Ovouldnand", capital: p0005, manpower: 906150, factories: 4, infrastructure: 4}
rivers:
  - [p0025, p0039, small]   # a와 b의 경계를 따라 흐르는 강: small | large
railways:
  - [p0005, p0011, 1]       # 간선 a-b를 따라 놓인 철도와 등급

# units.yaml
- id: infantry
  max_strength: 10000
  max_org: 1000
  attack: 60
  defense: 200              # 받는 피해 감소 (‰)
  speed: 4                  # km/틱
  org_recovery: 10          # 틱당, 보급 100% 기준
  width: 20                 # 전투 폭
  reinforce_chance: 20      # 예비대에서 전선으로 합류할 틱당 확률 (‰)

# commanders.yaml (모두 ‰)
- id: bold
  name: Test Commander (Bold)
  attack_bonus: 60          # 공격 전선의 공격력
  defense_bonus: 0          # 방어 측으로 받는 피해의 감소
  planning_max_bonus: 0     # 계획 보너스의 상한
  planning_gain_bonus: 200  # 계획 보너스가 쌓이는 속도
  mode_shift: -100          # 군단장 성향과 출발 문턱 보정

# scenarios/sample.yaml
map: sample
factions:
  - {id: azure, name: Azure League, provinces: [p01, p02, p03], reserve: 7200}   # reserve: 예비 병력. 선택, 없으면 0
  # 생성 맵: 수도와 주 단위 영토
  - {id: aldkras, name: Aldkras League, capital: p0961, states: [s02, s04]}
armies:                     # 선택. 적힌 순서대로 군 번호 1, 2, …
  - {id: a1, faction: azure, name: 1st Army, commander: bold}   # commander는 선택
divisions:
  - {faction: azure, type: infantry, name: 1st Infantry, at: p01, army: a1}   # army는 선택
```

`rules.yaml`의 `combat` 가운데 적지로 나아가는 조건([rules.md §2](rules.md#나아갈-조직력)):

```yaml
combat:
  min_advance_org: 250       # ‰: 적을 공격하거나 적지에 들어가기 시작하는 데 필요한 조직력 (최대 조직력 대비). 모든 명령에 공통
```

`rules.yaml`의 `reinforce`(증원, [rules.md §10](rules.md#10-증원)):

```yaml
reinforce:
  rate: 100                 # ‰/일: 보급 100%일 때 사단이 하루에 채우는 병력 (최대 병력 대비)
```

`rules.yaml`의 `operations`(작전 계층의 상수, [rules.md §9](rules.md#9-작전-계층)):

```yaml
operations:
  max_queued: 3            # 현재 명령 다음에 예약할 수 있는 수
  army_size: 20
  order_delay: 4            # 틱
  planning_max: 250         # ‰
  planning_gain: 30         # ‰/일
  planning_decay: 15        # ‰/일
  modes:                    # 새로 출발하는 데 필요한 최소 조직력과 병력 (‰)
    careful:    {min_org: 800, min_strength: 650}
    balanced:   {min_org: 650, min_strength: 450}
    aggressive: {min_org: 400, min_strength: 250}
```

- 생성 지도는 `geometry.spacing`(km), `geometry.vertices`(1/1024 km 단위의 정수 좌표 쌍)와 각 프로빈스의 `polygon`(0부터 시작하는 꼭짓점 번호 배열)을 포함한다. 마지막 꼭짓점과 첫 꼭짓점을 연결한다. 프로빈스 중심 좌표와 이동 거리는 계속 km 단위다.
- 생성기가 반올림을 마친 좌표에서 공유 변의 길이가 `spacing / 40` 이상인지, 공유 변을 갖는 통행 가능 프로빈스 쌍과 이동 간선이 일치하는지 검증한다. 모서리만 닿는 칸은 연결하지 않는다. 로더도 같은 검사를 적용한다. 정적 형상은 데이터 해시와 `Welcome.static`에 포함된다.
- 다각형이 없는 기존 지도는 명시된 이동 간선을 그대로 읽고 화면에서만 중심점으로 보로노이 셀을 구성한다. 형상이 일부만 있거나 검증에 실패한 경우에는 로드를 거부한다.
- 인접은 `edges`에 한 번만 적는다. 프로빈스마다 인접 목록을 따로 쓰면 한쪽만 적는 비대칭 실수가 생긴다.
- 로더(`crates/data`)가 검증한다: 중복 키, 없는 참조, 중복/자기 간선, 범위 밖 수치, 모르는 필드는 모두 오류. 주는 비어 있지 않고 한 덩어리여야 하며 주도가 그 주 안에 있어야 한다. 강과 철도는 있는 간선 위에만 놓인다. 수도는 그 진영이 통제하는 프로빈스여야 한다. 사단의 군은 같은 진영의 군이어야 하고, 한 진영의 두 군이 같은 지휘관을 둘 수 없다.
- 군과 지휘관은 작전 계층([operations-plan.md](operations-plan.md)의 A)에서 들어왔다. 군이 없는 시나리오도 읽힌다. 맵 생성기는 진영마다 군 셋을 넣는다(국경의 사단은 국경을 줄 세운 순서대로 여덟씩 끊고 그 넷째는 돌파사단이라 군마다 보병 일곱과 돌파 하나, 기갑은 둘씩). 진영의 예비 병력은 사단의 최대 병력 합의 20%다.
- 돌파사단, 진영의 예비 병력, 증원은 M2([m2-plan.md](m2-plan.md))에서 들어왔다.
- 주, 강, 철도, 승점, 수도는 3단계 M1에서 데이터에 들어왔다. 섬멸 임무는 해당 진영이 통제하는 원래 수도를 본토 판정에 사용한다. 보급 규칙은 기존 허브를 쓴다. [land-war-plan.md](land-war-plan.md).
- **데이터 해시** = 로드와 검증을 마친 `World`의 정규 인코딩에 대한 SHA-256. 파일 바이트가 아니라 내용 기준이라 주석이나 공백을 고쳐도 변하지 않는다. 로그와 스냅샷 헤더에 기록한다.

## 4. 동적 상태 (`State`)

| 필드 | 타입 | 설명 |
|---|---|---|
| `tick` | u64 | 진행된 틱 수. 시작은 0 |
| `seed` | u64 | 방의 시드 |
| `next_division_id` | u32 | 다음에 발급할 사단 ID |
| `provinces[]` | | 프로빈스 ID 순 |
| · `controller` | u8 | 통제 진영 (0 = 없음) |
| · `in_battle` | bool | 직전 전투 단계에서 전투가 벌어졌고 아직 이어지는가 |
| `divisions[]` | | 사단 ID 오름차순 |
| · `id` / `faction` / `type` | u32 / u8 / u16 | |
| · `name` | string | 표시용 |
| · `location` | u32 | 현재 프로빈스. 적 칸에 들어가 싸우는 동안에는 적이 통제하는 칸이다 |
| · `strength`, `org` | i32 | 병력, 조직력 |
| · `supply` | i32 | 마지막으로 계산한 보급 수준 (‰) |
| · `retreating` | bool | 후퇴 중 |
| · `role` | u8 | 지금 있는 칸의 전투에서의 위치. 0 = 참가 안 함, 1 = 예비대, 2 = 전선. 어느 편인지는 칸의 통제자로 정해진다 |
| · `has_entry`, `entry_from`, `entry_tick` | bool, u32, u64 | 적 칸에 들어가 싸우고 있으면 떠나온 칸과 들어온 틱. 후퇴 중이 아닌 사단은 아군 칸에 있거나 이 값을 가진다. 없을 때는 둘 다 0을 쓴다 |
| · `path[]` | u32[] | 남은 경유지. 맨 앞이 다음 프로빈스. 비어 있으면 정지 |
| · `progress` | i64 | 다음 프로빈스까지 누적한 진행도 |
| · `army` | u32 | 속한 군 (0 = 없음) |
| · `has_post`, `post` | bool, u32 | 서버가 정해 준 자리 ([rules.md §9.3](rules.md)) |
| · `assignment` | u8 | 0 없음, 1 직접 명령, 2 유지, 3 집결, 4 점령·수복·섬멸 공격, 5 집결 중 끊긴 공격의 회복 대기, 6 적 칸에서 스스로 물러나기 |
| · `planning` | i32 | 계획 보너스 (1/24‰) |
| `armies[]` | | 군 번호 오름차순. 사단이 모두 소멸해도 남는다 |
| · `id` / `faction` | u32 / u8 | |
| · `name` | string | 표시용 |
| · `commander` | u16 | 지휘관 (0 = 없음) |
| · `field`, `dissolved` | bool, bool | 야전군 여부, 해체 또는 미발급 여부 |
| · `parent` | u32 | 소속 야전군 ID, 0은 독립 |
| · `ready_tick` | u64 | 작전 전달 지연이 끝나는 틱 |
| · `redeploy` | bool | 배치 재계산 여부 |
| · `last_order_id` | u64 | 이 조직에 마지막으로 발급한 명령 번호. 취소하거나 해체해도 다시 쓰지 않는다 |
| · `order_ids[]` | u64[] | `queue[]`와 같은 순서의 명령 번호 |
| · `queue[]` | Mission[] | 현재 명령과 후속 명령을 접수 순서로 저장 |
| ·· `kind` | u8 | 1 전선, 2 점령, 3 아군 영토 소탕, 4 포위 지역, 5 본토, 6 포위 해제 확정 |
| ·· 본문 | 종류별 | 1은 (아군 ID, 적군 ID) 쌍의 배열, 2·4·5는 목표 ID 배열, 3은 담당 아군 ID 배열과 목표 ID 배열, 6은 본문 없음. ID는 u32이고 집합은 오름차순이다. |
| · `running` | bool | 작전 실행 중 |
| · `wait` | u8 | 0 없음, 1 실행 대기, 2 중지, 3 실패, 4 경로 없음, 5 가용 사단 없음, 6 일부 진행, 7 회복 중, 8 현재 대상 없음 |
| · `has_destination`, `destination` | bool, u32 | 조직 직접 이동 목적지 유무와 ID. 없을 때도 0을 쓴다. |
| · `pins[]`, `sectors[]` | (u32, u32)[] 각각 | 수동 지정과 실제 분담을 각각 (칸 ID, 군단 ID) 순서로 기록 |
| · `sweep_lost` | bool | 담당 아군 영토 소멸로 소탕 명령 취소 |
| `factions[]` | | 진영 번호 순(1부터). 길이는 진영 수 |
| · `reserve` | i64 | 예비 병력 |

프로빈스별 사단 목록, 보급 거리, 시야는 필요할 때 계산한다. 경로를 두고도 나서지 못하는 까닭([rules.md §1](rules.md#나설-때))도 저장하지 않는다. 틱이 끝났을 때 진행도가 0인 사단 가운데, 아군 칸에 서서 다음 프로빈스가 적지인데 나아갈 조직력이 없으면 회복을 기다리는 것이고, 적이 그 변을 반대 방향으로 차지했으면 길이 열리기를 기다리는 것이다(`State::halts`). 누가 공격 측인지도 파생 값이다: 후퇴 중이 아니면서 자기 진영이 통제하지 않는 칸에 있는 사단이다. 임무는 대기 중에도 실제 통제권 변경마다 갱신한다. 섬멸 대상지에서 아직 후퇴 중인 적이 있으면 점령 뒤에도 해당 칸을 완료 판정에만 사용한다.

## 5. 정규 인코딩

`State`를 바이트열로 바꾸는 방법은 하나뿐이다.

- 정수는 고정 폭 little-endian, `bool`은 1바이트(0/1), 문자열과 배열은 `u32 길이 + 원소`.
- 맨 앞에 형식 버전 8(u32)을 쓰고 이어서 §4의 표 순서대로 쓴다. `sim_version`도 8이다. 이전 버전의 저장 파일은 읽기 전에 헤더로 구분한다.
- 같은 상태는 항상 같은 바이트가 된다.

이 바이트열을 세 곳에서 쓴다: **상태 해시의 입력**, **스냅샷 본문**, 그리고 명령 레코드도 같은 방식으로 인코딩한다. 인코더가 하나이므로 "스냅샷에 들어가는 것 = 해시가 덮는 것"이 보장된다.

## 6. 뷰 (플레이어에게 보이는 상태)

시야 규칙(전장의 안개)이 "무엇을 알 수 있는가"를 정하고([rules.md §7](rules.md)), 뷰 필터가 그 결과만 전송한다.

| 대상 | 누구에게 | 보이는 것 |
|---|---|---|
| 정적 데이터 (맵 전체) | 전원 | 전부 |
| 프로빈스 통제자 | 전원 | `controller` |
| 프로빈스의 전투 여부 | 시야 안 | `in_battle` |
| 자기 사단 | 본인 | 공통 필드, 경로, 진행도, 보급, 소속 군단, 자리, 계획 보너스(%로 내림), 나서지 못하는 까닭, 적 칸에서 싸울 때 떠나온 칸. 내부 배정 코드는 서버에 둔다 |
| 타 진영 사단 | 시야 안 | 위치, 타입, 이름, 병력, 조직력, 후퇴 여부. 경로·진행도·보급·군·자리·계획 보너스·나서지 못하는 까닭·떠나온 칸은 숨김 |
| 지휘관 목록 | 전원 | 전부 (정적 데이터) |
| 자기 진영의 군 | 본인 | 이름, 군단장, 소속·해체, 직접 목적지, 전달 시점, 현재 및 후속 임무와 그 번호, 실행 상태, 대기 사유, 전선 분담과 소탕 취소 |
| 진영의 예비 병력 | 본인 | 수. 다른 진영의 것은 보내지 않고, 처음 값도 정적 데이터에 싣지 않는다 |

뷰 계산(`crates/view`)은 `State`를 읽기만 하고, 결과가 시뮬레이션으로 되돌아가지 않는다. 그래서 해시 대상이 아니다.
