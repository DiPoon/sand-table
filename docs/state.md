# 상태 모델

## 1. 세 층

| 층 | 내용 | 변경 | 해시 |
|---|---|---|---|
| 정적 데이터 `World` | 프로빈스 그래프, 지형, 유닛 타입과 그 정원, 장비 종류, 규칙 상수, 지휘관, 시나리오(진영과 그 처음 풀·비축, 군, 처음 사단) | 방 생성 후 불변 | 데이터 해시 |
| 동적 상태 `State` | 틱, 프로빈스 통제, 사단(인력과 장비), 군, 진영의 인력 풀과 장비 비축 | `Step`만 변경 | 상태 해시 |
| 뷰 `View` | 플레이어 한 명에게 보이는 `State`의 부분 | 매 틱 `State`에서 파생 | 없음 (저장 안 함) |

`Step(World, State, 명령) → State'`가 유일한 상태 전이다.

## 2. ID와 단위

| 대상 | 표현 |
|---|---|
| 프로빈스, 지형, 유닛 타입, 장비 종류 | 데이터 파일에서는 문자열 키(`p03`, `hills`, `infantry`, `tanks`). 로드할 때 키 사전순으로 정렬해 0부터 정수 ID를 붙인다(유닛 타입은 `armor` 0, `breakthrough` 1, `infantry` 2, 장비 종류는 `artillery` 0, `small_arms` 1, `tanks` 2) |
| 진영 | 같은 방식으로 1부터. `0`은 "없음" |
| 지휘관 | 키의 사전순으로 1부터. `0`은 "없음" |
| 군 | 시나리오에 적힌 순서로 1부터. `0`은 "없음"(군에 들지 않은 사단) |
| 사단 | 1부터 순차 발급 (시나리오에 적힌 순서). 재사용하지 않는다 |
| 시간 | 틱 (1틱 = 1시간) |
| 거리 / 속도 | km / km÷틱 (정수) |
| 비율 | 천분율 ‰ (1000 = 100%) |
| 병력, 조직력 | 정수 포인트. 병력은 상태에 없고 인력과 장비에서 계산한다([rules.md §10.2](rules.md#102-병력)) |
| 인력, 장비 | 데이터·정적 데이터·와이어는 낱개(명, 개), 상태는 포인트(낱개의 1/1000, `sim::POINTS`) |

## 3. 정적 데이터 (`data/`)

```
data/
├── rules.yaml                # 전투·보급·시야·작전·증원 상수, 지형 타입, 장비 종류
├── units.yaml                # 유닛 타입(보병사단, 돌파사단, 기갑사단)과 그 정원
├── commanders.yaml           # 지휘관 (지금은 시험용 셋)
├── maps/sample.yaml          # 프로빈스 + 간선 (손으로 쓴 16칸)
├── maps/generated.yaml       # sandtable-mapgen이 만든 맵 (주, 강, 철도, 승점 포함)
└── scenarios/*.yaml          # 맵 참조, 진영(수도, 영토), 초기 사단
```

```yaml
# maps/sample.yaml
provinces:
  - {id: p01, name: Ashford, terrain: plains, pos: [120, 80], hub: true}
edges:
  - [p01, p02, 40]          # a, b, 거리(km). 양방향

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
  manpower: 12000           # 인력 정원 (명). × 1000이 max_strength의 배수여야 한다
  equipment: {small_arms: 1200, artillery: 36}   # 장비 정원 (개). 적지 않은 종류는 0

# commanders.yaml (모두 ‰)
- id: bold
  name: Test Commander (Bold)
  attack_bonus: 60          # 공격 전선의 공격력
  defense_bonus: 0          # 방어 측으로 받는 피해의 감소
  planning_max_bonus: 0     # 계획 보너스의 상한
  planning_gain_bonus: 200  # 계획 보너스가 쌓이는 속도
  mode_shift: -100          # 실행 방식의 문턱

# scenarios/sample.yaml
map: sample
factions:
  - {id: azure, name: Azure League, provinces: [p01, p02, p03],
     manpower: 9360, stockpile: {small_arms: 820, artillery: 26, tanks: 40}}   # 인력 풀과 장비 비축. 선택, 없으면 0
  # 생성 맵: 수도와 주 단위 영토
  - {id: aldkras, name: Aldkras League, capital: p0961, states: [s02, s04]}
armies:                     # 선택. 적힌 순서대로 군 번호 1, 2, …
  - {id: a1, faction: azure, name: 1st Army, commander: bold}   # commander는 선택
divisions:
  - {faction: azure, type: infantry, name: 1st Infantry, at: p01, army: a1}   # army는 선택
```

`rules.yaml`의 인력과 장비([rules.md §10](rules.md#10-인력과-장비-증원)):

```yaml
combat:
  equipment_loss: 750       # ‰: 병력 피해 가운데 장비가 잃는 몫 (인력은 모두 잃는다)
reinforce:
  manpower_rate: 100        # ‰/일: 보급 100%일 때 하루에 채우는 인력 (정원 대비)
  equipment_rate: 50        # ‰/일: 보급 100%일 때 하루에 채우는 장비 (정원 대비)
equipment:                  # 장비 종류. 8종류까지
  - {id: small_arms, name: Small Arms, weight: 1}   # weight: 병력을 셀 때의 가중치 (1~1000)
```

`rules.yaml`의 `operations`(작전 계층의 상수, [rules.md §9](rules.md#9-작전-계층)):

```yaml
operations:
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

- 인접은 `edges`에 한 번만 적는다. 프로빈스마다 인접 목록을 따로 쓰면 한쪽만 적는 비대칭 실수가 생긴다.
- 로더(`crates/data`)가 검증한다: 중복 키, 없는 참조, 중복/자기 간선, 범위 밖 수치, 모르는 필드는 모두 오류. 주는 비어 있지 않고 한 덩어리여야 하며 주도가 그 주 안에 있어야 한다. 강과 철도는 있는 간선 위에만 놓인다. 수도는 그 진영이 통제하는 프로빈스여야 한다. 사단의 군은 같은 진영의 군이어야 하고, 한 진영의 두 군이 같은 지휘관을 둘 수 없다.
- 군과 지휘관은 작전 계층([operations-plan.md](operations-plan.md)의 A)에서 들어왔다. 군이 없는 시나리오도 읽힌다. 맵 생성기는 진영마다 군 셋을 넣는다(국경의 사단은 국경을 줄 세운 순서대로 여덟씩 끊고 그 넷째는 돌파사단이라 군마다 보병 일곱과 돌파 하나, 기갑은 둘씩). 진영의 인력 풀과 장비 비축은 군 정원 합의 20%다.
- 인력, 장비, 증원은 M2([m2-plan.md](m2-plan.md))에서 들어왔다. 로더는 인력 정원 × 1000이 최대 병력의 배수인지, 수치가 [m2-plan.md §5.2](m2-plan.md#52-로더)의 범위 안인지 본다(최대 병력은 1,000,000까지).
- 주, 강, 철도, 승점, 수도는 3단계 M1에서 데이터에 들어왔다. 시뮬레이션은 아직 쓰지 않는다 (보급 허브만 기존 보급 규칙이 쓴다). [land-war-plan.md](land-war-plan.md).
- **데이터 해시** = 로드와 검증을 마친 `World`의 정규 인코딩에 대한 SHA-256. 파일 바이트가 아니라 내용 기준이라 주석이나 공백을 고쳐도 변하지 않는다. 로그와 스냅샷 헤더에 기록한다.

## 4. 동적 상태 (`State`)

| 필드 | 타입 | 설명 |
|---|---|---|
| `tick` | u64 | 진행된 틱 수. 시작은 0 |
| `seed` | u64 | 방의 시드 |
| `next_division_id` | u32 | 다음에 발급할 사단 ID |
| `provinces[]` | | 프로빈스 ID 순 |
| · `controller` | u8 | 통제 진영 (0 = 없음) |
| · `in_battle` | bool | 직전 전투 단계에서 공격받고 있었는가 |
| `divisions[]` | | 사단 ID 오름차순 |
| · `id` / `faction` / `type` | u32 / u8 / u16 | |
| · `name` | string | 표시용 |
| · `location` | u32 | 현재 프로빈스 |
| · `manpower` | i64 | 인력(포인트). 0이 되면 소멸한다 |
| · `equipment[]` | i64[] | 장비(포인트). 장비 종류 번호 순, 길이는 장비 종류 수 |
| · `org` | i32 | 조직력 |
| · `supply` | i32 | 마지막으로 계산한 보급 수준 (‰) |
| · `retreating` | bool | 후퇴 중 |
| · `attack_role`, `defense_role` | u8 | 공격하는 전투 / 자기 프로빈스 방어 전투에서의 위치. 0 = 참가 안 함, 1 = 예비대, 2 = 전선 |
| · `path[]` | u32[] | 남은 경유지. 맨 앞이 다음 프로빈스. 비어 있으면 정지 |
| · `progress` | i64 | 다음 프로빈스까지 누적한 진행도 |
| · `army` | u32 | 속한 군 (0 = 없음) |
| · `has_post`, `post` | bool, u32 | 서버가 정해 준 자리 ([rules.md §9.3](rules.md)) |
| · `planning` | i32 | 계획 보너스 (1/24‰) |
| `armies[]` | | 군 번호 오름차순. 사단이 모두 소멸해도 남는다 |
| · `id` / `faction` | u32 / u8 | |
| · `name` | string | 표시용 |
| · `commander` | u16 | 지휘관 (0 = 없음) |
| · `executing` | u8 | 0 전선 지키기, 1 공세, 2 물러나기 |
| · `mode` | u8 | 0 신중, 1 균형, 2 공격적 |
| · `ready_tick` | u64 | 이 틱부터 선과 실행을 따른다 (명령 전달 지연) |
| · `redeploy` | bool | 자리를 다시 나눠야 한다 |
| · `front[]` | u32[] | 전선. 번호 오름차순 |
| · `offensives[][]` | u32[][] | 공세선들. 맨 앞이 지금 것, 줄 안은 그은 순서 |
| · `fallback[]` | u32[] | 물러날 선. 그은 순서 |
| `factions[]` | | 진영 번호 순(1부터). 길이는 진영 수 |
| · `manpower` | i64 | 인력 풀(포인트) |
| · `stockpile[]` | i64[] | 장비 비축(포인트). 장비 종류 번호 순 |

저장하지 않는 파생 값: 사단의 병력(인력과 장비에서 계산), 프로빈스별 사단 목록, 보급 거리, 시야. 필요할 때 `State`에서 다시 계산한다 (순수 함수이므로 캐시해도 결과가 같다).

## 5. 정규 인코딩

`State`를 바이트열로 바꾸는 방법은 하나뿐이다.

- 정수는 고정 폭 little-endian, `bool`은 1바이트(0/1), 문자열과 배열은 `u32 길이 + 원소`.
- 맨 앞에 형식 버전(u32, 지금은 3), 이어서 §4의 표 순서대로 쓴다. 형식 2에서 사단의 `army`, `post`, `planning`과 `armies[]`가 들어왔고, 형식 3에서 사단의 `strength`가 `manpower`와 `equipment[]`로 바뀌고 `factions[]`가 들어왔다. `sim_version`도 3이다. 그래서 그 전의 빌드로 기록한 방은 복구되지 않는다.
- 같은 상태는 항상 같은 바이트가 된다.

이 바이트열을 세 곳에서 쓴다: **상태 해시의 입력**, **스냅샷 본문**, 그리고 명령 레코드도 같은 방식으로 인코딩한다. 인코더가 하나이므로 "스냅샷에 들어가는 것 = 해시가 덮는 것"이 보장된다.

## 6. 뷰 (플레이어에게 보이는 상태)

시야 규칙(전장의 안개)이 "무엇을 알 수 있는가"를 정하고([rules.md §7](rules.md)), 뷰 필터가 그 결과만 전송한다.

| 대상 | 누구에게 | 보이는 것 |
|---|---|---|
| 정적 데이터 (맵 전체) | 전원 | 전부 |
| 프로빈스 통제자 | 전원 | `controller` |
| 프로빈스의 전투 여부 | 시야 안 | `in_battle` |
| 자기 사단 | 본인 | 전체 필드. 계획 보너스는 %로, 인력과 장비는 낱개로 내림해서 보낸다. 병력은 서버가 계산한 값이다 |
| 타 진영 사단 | 시야 안 | 위치, 타입, 이름, 병력, 조직력, 후퇴 여부. 경로·진행도·보급·군·자리·계획 보너스·인력·장비는 숨김 |
| 진영의 인력 풀과 장비 비축 | 본인 | 낱개로 내림한 수. 다른 진영의 것은 보내지 않는다 |
| 장비 종류, 유닛 타입의 정원 | 전원 | 전부 (정적 데이터). 진영의 처음 풀과 비축은 정적 데이터에 싣지 않는다 |
| 지휘관 목록 | 전원 | 전부 (정적 데이터) |
| 자기 진영의 군 | 본인 | 이름, 지휘관, 실행, 실행 방식, `ready_tick`, 전선, 공세선들, 물러날 선. 다른 진영의 군은 보내지 않는다 |

뷰 계산(`crates/view`)은 `State`를 읽기만 하고, 결과가 시뮬레이션으로 되돌아가지 않는다. 그래서 해시 대상이 아니다.
