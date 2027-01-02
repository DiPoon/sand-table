# 작업 계획: CI와 누락 방지 테스트

> **상태: 구현 완료(2026-12-08).** 구현하면서 달라진 점은 [§11](#11-계획과-달라진-점)에 있다. 아래는 구현을 맡은 세션에게 준 작업 지시서 그대로다. 바꿔 달라고 할 것은 [§10](#10-확인이-필요한-제안)의 번호로 짚으면 된다.
>
> **그때의 기록이다.** 이 계획은 Go 서버를 위해 썼다. 서버를 러스트로 다시 쓰면서(2026-12-11, [rust-plan.md](rust-plan.md)) Go를 쓰던 `server` 작업, `setup-go`, `gofmt`, `go mod tidy`, `GOTOOLCHAIN`은 없어졌고, 반사(reflection)로 빠뜨린 필드를 찾던 테스트(`fieldtest`)는 컴파일러가 대신한다([tick.md §8](tick.md#8-테스트와-측정)). 막으려던 것(세 플랫폼의 같은 해시, 빠뜨린 필드, 낡은 생성 코드)은 그대로 막는다. 지금의 CI는 [README.md의 CI](README.md#ci)에 있다.

## 0. 먼저 읽을 것

1. [README.md](README.md): 원칙(클린룸, 게임명 금지, 결정론)과 실행 방법.
2. [tick.md](tick.md) §5·§7·§8, [state.md](state.md) §5, [persistence.md](persistence.md) §3·§5: 결정론 규칙, 정규 인코딩, 데이터 해시가 복구를 막는 방식.
3. `server/internal/sim/codec.go`, `server/internal/view/view.go`, `server/internal/transport/convert.go`: 이 작업이 지키려는 "손으로 쓴 필드 목록"이 모두 여기 있다.
4. `Makefile`, `client/package.json`, `client/playwright.config.ts`: CI가 돌릴 명령.

시작 전에 `make test`가 통과하는지 확인하고, 끝날 때도 통과해야 한다.

## 1. 목표

1. **누락 방지 테스트(A).** 상태·데이터·뷰에 필드를 더하고 인코딩이나 비교에 넣는 것을 잊으면 테스트가 그 필드 이름을 대며 실패한다.
2. **CI(B).** push와 PR마다 Linux x64, Linux arm64, Windows x64에서 테스트가 돈다. "CPU 아키텍처가 달라도 같은 해시"([README.md](README.md) 원칙)를 처음으로 실제 arm64에서 확인한다.

**완료 기준**: PR의 CI가 세 플랫폼에서 모두 통과한다. §5의 목록마다 필드 하나를 임시로 빼면 새 테스트가 그 필드를 짚어 실패한다(결과를 PR 설명에 적는다).

## 2. 왜 지금인가

M2부터 `State`와 `World`가 크게 늘어난다(장비, 대대, 편제, 진영별 인력과 비축). 지금은 필드를 더할 때마다 아래 목록에 손으로 넣는다.

2026-12-08에 `main`(250d377)에서 확인한 것:

- **지금 빠진 필드는 없다.** `State`, `World`, `Command`, `view.Division`의 모든 필드가 인코딩·해시·비교에 들어 있다(반사로 값을 채우고 하나씩 바꿔 보는 임시 테스트로 확인).
- **빠뜨려도 지금은 아무 테스트도 실패하지 않는다.** `HashWorld`에서 `Region.Infrastructure` 한 줄을 지우고 `view.Division.equal`에서 `Supply` 비교를 지운 채 `go test ./...`를 돌리면 8개 패키지가 모두 통과한다. 같은 임시 테스트는 두 필드를 이름까지 짚어 냈다.
  - 데이터 해시에서 `Rules.Attrition`을 빼면 `TestEndToEnd`가 실패하는데, 그 테스트가 "데이터가 바뀐 방"을 만들 때 마침 그 값을 바꾸기 때문이다. 다른 필드는 지켜 주지 않는다.
- **arm64에서 돌려 본 적이 없다.** PR #2의 28번째 리뷰는 맵 생성기가 arm64에서 다른 맵을 내는 경우를 에뮬레이터로 찾았고(`math.Hypot` 안의 곱셈과 덧셈이 FMA로 합쳐짐), 5d5d733에서 고쳤다. 고친 뒤에는 arm64로 다시 돌리지 못했다. 시뮬레이션 코어의 골든 해시도 amd64에서만 확인됐다.
- **Windows에서만 도는 코드가 있다.** 맵 생성기의 PowerShell 인용과 UNC 경로 처리, 그 테스트가 그렇다.
- **CI에 넣을 검사는 오늘 모두 통과한다.** linux/arm64와 windows/amd64 교차 컴파일의 `go vet`, Windows용으로 빌드한 테스트 바이너리 8개 패키지(이 머신의 Windows에서 실행), `buf generate` 뒤 변경 없음, `gofmt -l`, `go mod tidy -diff`, `npm ci`, e2e 13개(이 머신에서 약 20초). 확인하지 못한 것은 arm64에서의 실행과 GitHub 러너에서의 실행뿐이다.

## 3. 구성

| 항목 | 내용 |
|---|---|
| 범위 | 테스트 추가(A)와 워크플로 하나(B). 한 PR, 커밋은 A와 B를 나눈다 |
| CI | GitHub Actions. 이 레포는 공개라 표준 러너가 무료다 |
| 러너 | `ubuntu-24.04`, `ubuntu-24.04-arm`, `windows-2025`. `-latest`는 쓰지 않는다 |
| 액션 | `actions/*`만 쓴다. 2026-12-08 기준 최신은 `checkout@v7`, `setup-go@v7`, `setup-node@v7`, `upload-artifact@v7`. 구현할 때 릴리스 페이지에서 다시 확인한다 |
| 도구 버전 | Go는 `server/go.mod`에서 읽는다(`go-version-file`). Node 24. buf와 `protoc-gen-go`는 `make tools`의 버전 |
| 트리거 | `main`에 push, 그리고 `pull_request` |
| 권한 | `permissions: contents: read` |

`-latest`를 피하는 이유: `ubuntu-latest`가 가리키는 이미지가 24.04에서 26.04로 바뀌는 시기이고, 고정된 Playwright 버전이 새 이미지를 지원하지 않을 수 있다. 러너를 올리는 것은 따로 하는 일로 둔다.

## 4. 원칙

- **규칙을 바꾸지 않는다.** `sim.Version`과 골든 해시는 그대로다. `sim` 패키지에는 테스트 파일만 더한다.
- **필드 목록을 테스트에 다시 쓰지 않는다.** 반사(`reflect`)로 구조체를 훑는다. 그래야 필드를 더한 사람이 테스트를 고치지 않아도 테스트가 실패한다. 테스트 안에 손으로 쓴 목록이 필요한 곳은 "일부러 뺀 것"뿐이고, 항목마다 이유를 적는다.
- **조용히 건너뛰지 않는다.** 도우미가 다룰 줄 모르는 것(비공개 필드, `map`, 포인터, 인터페이스, 배열, 부동소수점)을 만나면 실패한다.
- **CI는 로컬과 같은 명령을 돌린다.** CI에만 있는 검사 로직을 만들지 않는다.
- **느리거나 흔들리는 검사는 넣지 않는다.** 전체가 10분 안에 끝나는 것이 목표다.

## 5. A. 누락 방지 테스트

### 5.1 방법

도우미 셋을 테스트 지원 패키지 하나에 둔다(제안: `server/internal/fieldtest`, `reflect`와 `fmt`만 import).

| 도우미 | 하는 일 |
|---|---|
| `Fill(v)` | 닿을 수 있는 모든 필드를 0이 아닌 서로 다른 값으로 채운다. 슬라이스는 원소 2개, `bool`은 `true`, 정수는 1~100(가장 좁은 `uint8`에도 들어가는 값) |
| `Leaves(v, f)` | 모든 잎(스칼라)과 모든 슬라이스를 경로 이름(`World.Regions[1].Infrastructure`)과 함께 방문한다 |
| `Perturb(leaf)` | 잎의 값을 바꾸고(정수 +1, `bool` 반전, 문자열에 한 글자 추가, 슬라이스는 원소 하나 추가) 되돌리는 함수를 돌려준다 |

도우미 자체의 테스트를 둔다: 필드 하나를 빠뜨린 가짜 인코더를 주면 정확히 그 필드만 보고해야 한다.

### 5.2 검사할 목록

| # | 대상 | 빠뜨리면 생기는 일 | 검사 |
|---|---|---|---|
| A1 | `sim.AppendState`, `DecodeState` | 상태 해시와 스냅샷에서 빠진다. 복구하면 그 값이 0으로 돌아오는데 해시는 맞아서 아무도 모른다 | 채운 `State`를 인코딩하고 디코딩해 `reflect.DeepEqual`. 그리고 잎마다 값을 바꿔 바이트가 달라지는지 |
| A2 | `sim.HashWorld` | 데이터가 바뀌어도 데이터 해시가 같다. 다른 데이터로 쓴 로그를 복구가 받아들인다 | 채운 `World`의 잎과 슬라이스 길이를 하나씩 바꿔 해시가 달라지는지 |
| A3 | `sim.AppendCommand`, `ReadCommand` | 명령 로그에서 빠진다. 리플레이가 라이브와 달라진다 | 채운 `Command`의 왕복 |
| A4 | `view.Diff`, `Apply`, `Equal` | 값이 바뀌어도 델타가 나가지 않아 클라이언트가 옛 값을 본다. 기존의 "스냅샷 + 델타 = 서버 뷰" 테스트는 같은 `equal`로 비교하므로 잡지 못한다 | 채운 `View`를 `prev`로, 잎 하나를 바꾼 것을 `cur`로 두고, `Apply(prev의 복사본, Diff(prev, cur))`가 `cur`와 `reflect.DeepEqual`인지. `Equal(prev, cur)`은 거짓이어야 한다 |
| A5 | `transport`의 뷰 ↔ Protobuf 변환(`toPB`, `ViewFromPB`, `DeltaFromPB`) | 와이어에 실리지 않는다 | 채운 `View`와 `Delta`를 Protobuf로 바꿨다가 되돌려 `reflect.DeepEqual` |
| A6 (선택) | `transport.staticToPB` | 클라이언트가 정적 데이터를 받지 못한다 | 잎을 하나씩 바꿔 결과가 달라지는지. 보내지 않는 필드는 명시적 목록으로 |
| A7 (선택) | 클라이언트 `store.ts`의 `divisionFrom`, `provinceFrom`, `StaticInfo` 생성자 | 받은 값을 버린다 | 생성된 스키마의 필드를 하나씩 바꿔 변환 결과가 달라지는지 (Vitest) |

A1~A5는 필수다. A6와 A7은 빠뜨렸을 때 화면에서 바로 드러나는 쪽이라 선택으로 둔다.

세부:

- **A4**에서 길이를 바꾸는 것은 뜻이 있는 곳만 한다: `Divisions`(끝에 더 큰 ID로 하나 추가)와 `Path`. `Provinces`의 길이는 판 동안 변하지 않는다.
- **A4**의 뷰는 사단이 ID 오름차순이라고 전제한다. `Fill` 뒤에 사단 ID를 10, 20처럼 띄워서 다시 매긴다. 그래야 ID를 1 올려도 순서가 유지되고 다른 사단과 겹치지 않는다. `Diff`의 세 번째 인자(`deaths`)는 비워 둔다.
- **A6**에서 `staticToPB`는 `DataHash`에 `HashWorld`를 담으므로, 그대로 비교하면 어떤 필드를 바꿔도 결과가 달라져 검사가 무의미해진다. `DataHash`를 비우고 비교한다. 또 `Regions[0]`과 `Factions[0]`("없음" 항목), 간선의 반대 방향 절반은 원래 보내지 않는다.
- 이 검사들은 **값의 뜻**은 보지 않는다. 채운 값은 유효한 게임 상태가 아니다. 나중에 `DecodeState`가 값의 범위를 검사하게 되면 `Fill`이 그 범위를 지키게 고친다.

### 5.3 아키텍처 대조용 골든 값

- **시뮬레이션**: `TestGoldenHash`가 이미 있다. arm64 러너에서 돌기만 하면 된다. **여기서 실패하면 결정론 원칙이 깨진 것이므로 작업을 멈추고 보고한다.**
- **맵 생성기**: `TestCommittedFilesAreCurrent`가 기본 옵션(시드 1)을 지킨다. 여기에 옵션 조합 5~8개의 결과 해시(맵 YAML과 시나리오 YAML의 SHA-256)를 상수로 박은 테스트를 더한다.
  - 리뷰에서 arm64와 달랐던 조합을 반드시 넣는다: `-seed 11 -land 800 -factions 3 -spacing 13.7`.
  - 나머지는 진영 수(2, 3, 8), 육지 수(200, 800, 2000), 정수가 아닌 간격을 섞는다.
  - 헤더에 데이터 경로가 들어가므로, 해시는 경로가 고정된 호출로 만든다.
  - 값이 다르면 새 값을 그대로 붙여 넣을 수 있게 출력한다. `rules.yaml`이나 생성기를 일부러 바꾸면 이 값도 다시 만든다.
- arm64에서 생성기 골든이 다르면 [§10의 4번](#10-확인이-필요한-제안)을 따른다.

## 6. B. CI

`.github/workflows/ci.yml` 하나에 작업 셋을 둔다.

| 작업 | 러너 | 하는 일 |
|---|---|---|
| `server` | 세 러너(행렬, `fail-fast: false`) | `go vet ./...`, `go test ./...`. Linux x64에서만 추가로 `go test -race ./...`, `gofmt -l`이 비어 있는지, `go mod tidy -diff` |
| `client` | `ubuntu-24.04` | `npm ci`, `npm test`, `npm run build`(타입 검사 포함), `make tools proto` 뒤 `git diff --exit-code`(커밋된 생성 코드가 스키마와 같은지) |
| `e2e` | `ubuntu-24.04` | `make build`, `npx playwright install --with-deps chromium`, `npm run e2e`. 실패하면 `client/test-results`를 아티팩트로 올린다 |

뼈대는 아래와 같다. 그대로 복사하지 말고 버전과 입력 이름을 확인한다.

```yaml
name: ci
on:
  push:
    branches: [main]
  pull_request:
permissions:
  contents: read
concurrency:
  group: ci-${{ github.ref }}
  cancel-in-progress: true

jobs:
  server:
    strategy:
      fail-fast: false
      matrix:
        os: [ubuntu-24.04, ubuntu-24.04-arm, windows-2025]
    runs-on: ${{ matrix.os }}
    timeout-minutes: 15
    steps:
      - if: runner.os == 'Windows'
        run: git config --global core.autocrlf false   # checkout 전에
      - uses: actions/checkout@v7
      - uses: actions/setup-go@v7
        with:
          go-version-file: server/go.mod
          cache-dependency-path: server/go.sum
      - run: go vet ./...
        working-directory: server
      - run: go test ./...
        working-directory: server
      - if: matrix.os == 'ubuntu-24.04'
        run: go test -race ./...
        working-directory: server
```

`client`와 `e2e`는 여기에 `actions/setup-node`(`node-version: 24`, `cache: npm`, `cache-dependency-path: client/package-lock.json`)를 더하고 위 표의 명령을 돌린다.

## 7. 함정

- **Windows 러너의 줄바꿈.** Git for Windows의 기본값이 `core.autocrlf=true`라서 `.gitattributes`가 덮지 않는 파일은 CRLF로 체크아웃된다. 지금 `.gitattributes`는 `data/**/*.yaml`만 LF로 고정한다. 그래서 checkout 전에 `core.autocrlf`를 끈다.
- **`defaults.run.working-directory`를 쓰지 않는다.** checkout 전 단계에서는 `server` 디렉토리가 아직 없어 실패한다. 단계마다 적는다.
- **Windows 러너에 `make`가 있다고 가정하지 않는다.** `server` 작업은 `go` 명령을 직접 부른다(`make test`가 하는 일과 같다).
- **arm64 러너는 공개 레포에서만 무료다.** 레포를 비공개로 바꾸면 과금된다.
- **`setup-go`의 캐시 키는 기본이 루트의 `go.mod`다.** 이 레포는 `server/go.sum`을 가리켜야 한다.
- **e2e는 `make build`가 먼저다.** 서버를 8091과 8092에 직접 띄운다. Playwright 브라우저는 캐시하지 않는다(복원이 내려받기만큼 걸리고 OS 의존성은 캐시되지 않는다).
- **러너의 글꼴은 이 머신과 다르다.** 한글이 다른 글꼴로 그려져 글자 폭이 달라진다. e2e가 글자 폭에 기대는 곳에서 실패하면 워크플로에서 `fonts-noto-cjk`를 설치한다. 재시도로 덮지 않는다.
- **`pull_request_target`은 쓰지 않는다.** 이 작업에는 필요 없고, 공개 레포에서는 기본으로 막는다고 공지됐다.
- **워크플로 파일을 푸시하려면 토큰에 `workflow` 권한이 있어야 한다.** 이 머신의 `gh` 토큰에는 있다.
- **액션은 Node 24에서 돈다.** 옛 메이저 버전의 액션은 동작하지 않을 수 있다.

## 8. 하지 않는 것

배포와 릴리스 빌드, 커버리지 서비스, 새 린터(golangci-lint, eslint), 벤치 회귀 검사(러너 성능이 흔들려 판단할 수 없다), macOS 러너, 브랜치 보호 설정, 서드파티 액션, 시뮬레이션 규칙 변경.

## 9. 끝낼 때

- 로컬에서 `make test`, `make race`, `client`의 `npm test`·`npm run build`·`npm run e2e`가 통과한다.
- PR을 올려 CI의 첫 실행 결과를 확인하고, 세 플랫폼의 결과와 걸린 시간을 PR 설명에 적는다. arm64 결과(시뮬레이션 골든, 생성기 골든)는 따로 적는다.
- §1의 완료 기준대로, 목록마다 필드 하나를 임시로 뺐을 때의 실패 출력을 PR 설명에 적는다.
- 문서: 루트 `README.md`와 [README.md](README.md)에 CI와 새 테스트를 적는다. 의존 방향 설명에 `fieldtest`를 더한다. [tick.md](tick.md) §8의 테스트 목록에 누락 방지 테스트를 더한다. 이 문서의 상태 줄을 "구현 완료"로 바꾸고 계획과 달라진 점을 맨 아래에 적는다.
- 커밋, 푸시, PR은 사용자가 그 세션에 지시한 방식대로 한다(M1은 브랜치와 PR #2로 했다). 머지는 사용자가 한다.
- 확인하지 못한 것은 확인하지 못했다고 보고한다.

## 10. 확인이 필요한 제안

질문으로 확정하지 않고 정한 것들이다.

1. **A와 B를 한 PR로.** 새 테스트가 세 플랫폼에서 도는 것까지 한 번에 확인하기 위해서다.
2. **러너는 셋.** macOS는 넣지 않는다. arm64는 Linux 러너로 확인한다.
3. **e2e를 CI에 넣는다.** 이 머신에서 13개가 약 20초다. 러너에서 10분을 넘거나 자주 흔들리면 뺄지 다시 정한다.
4. **arm64에서 맵 생성기 결과가 다를 때.** 먼저 고친다(곱의 결과를 `float64()`로 명시해 합쳐지지 않게 한다). 고칠 곳이 넓어 감당이 안 되면 고치지 말고 차이의 크기와 함께 보고한다. 그때의 대안은 약속을 "같은 아키텍처에서는 같은 파일"로 좁히고 골든 테스트를 amd64 기준으로 두는 것이다. [land-war-plan.md §4](land-war-plan.md)는 "같은 시드와 같은 빌드"까지만 요구하므로 어긋나지 않는다. 판의 결정론은 커밋된 YAML이 보장한다.
5. **브랜치 보호는 켜지 않는다.** CI는 참고 정보다. "CI가 통과해야 머지" 규칙이 필요하면 레포 설정에서 켠다.
6. **A6와 A7은 선택.** 시간이 되면 넣고, 넣지 않았으면 그렇게 적는다.

## 11. 계획과 달라진 점

**A. 누락 방지 테스트**

- **도우미가 셋에서 여섯이 됐다.** `Fill`, `Leaves`, `Perturb`만으로는 여러 검사가 같은 코드를 되풀이하고, `reflect.DeepEqual`이 다르다고만 할 뿐 어느 필드인지 말해 주지 않는다. 그래서 `Unnoticed`(하나씩 바꿔 보고 눈치채지 못한 잎을 모은다), `Diff`(다른 잎의 경로와 값), `RoundTrip`(왕복에서 잃은 것)을 더했다.
- **왕복 검사(A1, A3, A5)를 잎을 하나씩 바꿔 가며 되풀이한다.** 채운 `bool`은 모두 `true`라서, 한 번만 왕복하면 서로 뒤바뀐 두 필드를 구별하지 못한다.
- **A1에서 필드 이름을 대지 못하는 경우가 하나 있다.** `AppendState`에는 넣고 `DecodeState`에만 빠뜨리면 뒤의 바이트가 모두 밀려서, "읽는 필드가 쓰는 필드와 다르다"까지만 알린다.
- **A6의 `notSent` 목록은 양쪽으로 검사한다.** 목록에 있는 필드를 실제로 보내고 있어도 실패한다. 그러지 않으면 나중에 보내기 시작한 필드가 다시 빠져도 모른다.
- **A6와 A7(선택)도 넣었다.** A7은 `divisionFrom` 같은 함수를 따로 부르지 않고, `Welcome`·`Snapshot`·`Delta`를 `Store`에 넣어 검사한다. 계획보다 넓어서 `delta()`와 `statusFrom`도 지킨다.
- **A4에 `view.Build`를 더했다.** 상태를 뷰로 옮기는 필드도 손으로 나열하는데 계획의 목록에는 없었다. 거기서 빠지면 나머지가 모두 맞아도 클라이언트는 늘 0을 받는다(PR #3 리뷰).
- **데이터 로더와 나머지 서버 메시지도 검사한다.** `gamedata`의 로더는 커밋된 두 시나리오를 읽어 늘 0인 필드가 없는지 보고, `transport`는 `Welcome`·`Status`·`CommandResult`·`Error`까지 본다. 계획의 목록에 없던, 손으로 쓴 필드 목록이다(PR #3 리뷰).

**B. CI**

- `gofmt -l`이 비었는지 보는 대신 `gofmt -d`를 쓴다. 지금의 Go에서는 차이가 있으면 실패로 끝나고 차이를 보여 준다.
- 생성 코드를 비교하기 전에 `git add --intent-to-add .`를 한다. `git diff`는 새로 생긴 파일을 보지 않기 때문이다.
- **`go test`에 `-count=1`을 붙였다.** CI와 `make test`, `make race` 모두다. Go는 한 번 통과한 테스트의 결과를 캐시에서 꺼내는데, 모듈 밖의 파일이 바뀐 것은 모른다. 그래서 `data/rules.yaml`의 보급 거리를 고쳐 일곱 테스트가 실패해야 할 때도 "통과(cached)"가 나왔다. CI에서도 `setup-go`가 복원한 캐시로 같은 일이 생긴다.
- **`playwright install`에서 `--with-deps`를 뺐다.** 첫 두 실행에서 apt가 글꼴 21.5MB를 받는 데만 7~8분을 써서 `e2e`가 10분을 넘었다(테스트 자체는 18초). Chromium에 필요한 라이브러리는 러너에 이미 있다. 대신 러너에 한글 글꼴이 없어서, 실패했을 때 올라오는 화면의 한글이 네모로 보일 수 있다. 필요해지면 §7대로 글꼴만 설치한다.
- **`make tools`만 `GOTOOLCHAIN=auto`로 돌린다.** 고정한 `buf` 버전이 `server/go.mod`보다 새 Go를 요구하는데, `setup-go`가 Go를 자동으로 올리지 못하게 막아서 실패했다. 로컬의 기본값과 같다.
- **`make client-sync`를 더했다.** `sync.integration.test.ts`는 서버 주소를 주지 않으면 건너뛰어서 CI에서 한 번도 돌지 않았다. 서버를 띄우고 이 테스트를 돌리는 명령이고, `e2e` 작업이 쓴다(PR #3 리뷰).
- **`main`의 실행은 취소하지 않는다.** §6의 뼈대대로면 잇달아 머지할 때 앞 커밋의 결과가 남지 않는다. push는 커밋마다 `concurrency` 그룹을 따로 둔다(PR #3 리뷰).
- **이름이 `ci/`로 시작하는 브랜치에 푸시해도 같은 검사가 모두 돈다.** PR에 올리기 전에 윈도우와 ARM의 결과를 보는 데 쓴다. PR처럼 새로 푸시하면 앞의 실행을 취소한다. 캐시는 읽기만 하고 저장하지 않는다. 저장소의 캐시 한도를 넘으면 오래 안 쓴 것부터 지워져 `main`의 것이 밀려나기 때문이다.
- **브라우저 검사를 셋으로 나눠 나란히 돌린다**(2026-12-24). 72개가 되어 10분 38초가 걸렸고 단계의 제한(15분)이 가까웠다. 빌드는 한 번만 하고 조각들이 받아 쓴다. 나누는 단위는 파일이다: 파일마다 제 서버를 쓰므로 어느 파일끼리 함께 돌아도 된다. 마지막 작업이 조각들이 돌린 것을 전체 목록과 견준다. 처음에는 이름 순서로 개수를 맞춰 나눴는데 조각 하나가 9분, 하나가 2분 반이 되어, 같은 날 걸리는 시간에 맞춰 나누게 했다(`client/e2e/split.ts`). 2027-01-02에 셋이 모두 11분에 가까워져 하나가 제한(12분)에 걸렸고, 넷으로 늘렸다.
- `npm run e2e` 단계의 제한을 10분으로 둔다. 작업이 제한(15분)에 걸리면 실패가 아니라 취소라서 화면을 올리지 않는다(PR #3 리뷰).
- `playwright.config.ts`의 `forbidOnly`와 `buf.gen.yaml`의 `clean`을 켰다. 각각 남겨진 `test.only`와, 스키마에서 없어진 옛 생성 코드를 잡는다(PR #3 리뷰).
- `client` 작업의 Go 캐시 키에 `Makefile`을 더했다. 다른 작업과 캐시를 나눠야, 오래 걸리는 `buf` 빌드가 캐시에 남는다.

**arm64 결과**

- 시뮬레이션 골든 해시와 생성기 골든 값(기본 옵션 + §5.3의 조합 일곱 가지)이 모두 x64와 같았다. §10의 4번은 쓸 일이 없었다.
- 생성기가 모든 옵션에서 같다는 뜻은 아니다. 컴파일된 arm64 코드에는 곱셈과 덧셈을 합친 명령이 아직 여러 곳에 있다(`mapgen.go`, `noise.go`). 확인한 조합에서는 결과를 바꾸지 않았을 뿐이다.

**계획에 없던 것**

- **클라이언트의 버그 하나를 고쳤다.** 로컬에서 e2e를 돌리다 "두 탭" 테스트가 시간 초과로 실패했다. 호스트가 시작 버튼을 누른 뒤 약 20ms 동안 Space(일시정지)가 사라지는 버그였고, 머신이 바쁠 때 드러났다. 로비를 숨길 때 버튼의 포커스를 바로 빼게 했다(`client/src/ui/lobby.ts`). 흔들리는 검사를 CI에 넣지 않기 위해서다(§4).
