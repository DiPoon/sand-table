# sandtable 설계 문서

서버 권위형 그랜드 스트래티지 시뮬레이션. 서버만 시뮬레이션하고, 클라이언트는 명령(의도)을 보내고 상태를 받아 그리기만 한다.

> **상태: 1단계(서버)와 2단계(웹 뷰어) 구현 완료.** 문서와 코드가 어긋나면 코드와 테스트가 기준이고, 문서를 고친다.

## 실행

레포의 루트에서 돈다. 실행 파일의 기본 경로(`data`, `client/dist`, `var`)가 루트를 기준으로 한다.

```sh
make test          # 서버 전체 검사 (CI의 rust 작업과 같다: 형식, 린트, 결정론, 규칙, 영속성, 프로토콜, 문서, wasm32 빌드)
make bench         # 틱당 소요 시간 등 벤치마크 (cargo bench)
make build         # 웹 클라이언트(client/dist) + bin/ 에 실행 파일 4개. npm과 rustup이 필요하다

bin/sandtable-server                          # http://127.0.0.1:8080, 상태는 var/default/
bin/sandtable-server --scenario generated --state-dir var/generated   # 생성된 큰 맵으로. 샘플 맵의 방과 상태 디렉토리를 나눈다
bin/sandtable-server --in-memory              # 명령 로그와 스냅샷을 남기지 않는 판 (테스트용)
bin/sandtable-cli --faction azure             # 터미널 클라이언트. crimson도 같은 방식
bin/sandtable-replay --dir var/default        # 명령 로그를 틱 0부터 재생해 해시와 스냅샷 검증
bin/sandtable-mapgen                          # data/maps, data/scenarios에 generated.yaml을 만든다 (기본 맵: 시드 1)
```

실행 파일 넷은 모두 러스트다(서버는 `crates/server`, `sandtable-cli`와 `sandtable-replay`는 `crates/tools`, `sandtable-mapgen`은 `crates/mapgen`). 옵션은 줄표가 둘이다(`--addr`). `--help`가 옵션을 모두 보여 준다. 처음 서버는 Go였고(R5에서 지웠다, [rust-plan.md](rust-plan.md#계획과-달라진-점)), 옵션의 이름은 그때와 같다. 그때와 다른 것: Go 서버의 `-state-dir=`(빈 값으로 영속성을 끄던 것)는 `--in-memory`가 대신하고, 경로의 기본값은 `server/`가 아니라 레포의 루트에서 띄우는 것을 기준으로 한다(`--data data`, `--web client/dist`, `--state-dir var`). 파일 형식은 그때와 같다.

**R5(Go 지우기) 이전의 체크아웃에서 올릴 때:** 서버를 `server/`에서 띄웠으므로 방의 기록이 `server/var/` 아래에 있다. Git이 추적하지 않는 디렉토리라 `server/`가 지워져도 남는다. 이어서 쓰려면 루트로 옮기거나(`mv server/var var`), 그 자리를 가리킨다(`bin/sandtable-server --state-dir server/var`). 필요 없으면 지운다. `bin/`의 실행 파일은 `make build`가 새로 덮어쓴다. 예전처럼 `server/`에서 `../bin/sandtable-server`를 띄우면 새 기본 경로를 찾지 못해 `fatal error="loading scenario \"sample\": data/rules.yaml: No such file or directory (os error 2)"`를 찍고 멈춘다. 루트에서 띄운다.

**3단계 M1 이전 빌드에서 올릴 때:** 데이터 해시가 주·승점·강·철도·수도까지 담고, `rules.yaml`에 `marsh`·`sea`가 더해져 지형 ID도 다시 매겨졌다. 그래서 이전 빌드로 기록한 방은 샘플 방이라도 서버가 복구를 거부하고("written with different data ... move the directory away"), `sandtable-replay`도 해시가 맞지 않아 실패한다. 기존 상태 디렉토리를 옮기거나 지운 뒤 띄운다.

맵 생성기 옵션: `--seed`(같은 시드면 어느 기계에서나 바이트까지 같은 파일. 생성기는 정수만 쓴다), `--land`(육지 프로빈스 수, 기본 800. 최대 20,000: 주와 허브를 놓을 때 맵을 거듭 훑는 부분이 육지 수의 제곱으로 늘어서, 800의 25배인 20,000에 시간은 50배쯤(CPU 0.5초쯤)이다. 서버가 읽는 한도보다는 한참 작다), `--factions`(기본 2, 최대 8. 진영마다 육지를 공정한 몫의 0.75~1.3배로 맞추는데, 진영당 육지가 50쯤보다 적으면 주가 너무 굵어 못 맞출 수 있다. 그때도 맵은 쓰고, 진영별 몫과 함께 경고한다), `--spacing`(프로빈스 간격, 정수 km. 상한은 보급 거리가 프로빈스 5칸쯤은 닿게 `rules.yaml`의 `supply.max_range`에서 정해져(`max_range` ÷ 6의 버림) 지금 규칙으로 40. 기본은 40이고, 규칙의 상한이 그보다 작으면 그 상한. 상한이 최소 간격 5km보다 작아지는 보급 거리, 곧 `max_range` 30 미만으로는 맵을 만들 수 없다. 간격이 최소에 가까우면 진영 전체가 수도의 보급 거리 안에 들어 허브가 수도뿐이고 철도가 없을 수 있다. 수도를 잃으면 보급이 끊기므로, 그런 진영이 있으면 경고한다), `--name`(파일 이름: 소문자·숫자·`-`·`_`), `--data`(기본 `data`). 보급 허브는 `--data`의 `rules.yaml`에서 읽은 이동 비용과 보급 거리에 맞춰 놓으므로, 규칙이나 생성기를 바꾸면 맵도 다시 만든다. 커밋된 파일이 첫 줄의 명령으로 지금 만드는 결과와 바이트 단위로 다르면 `crates/mapgen/tests/committed.rs`가 다시 만들 명령과 함께 알린다. 다른 옵션 몇 가지의 결과는 `crates/mapgen/tests/golden.rs`가 해시로 지킨다(CI가 x64, arm64, 윈도우에서 같은 파일인지 본다). 규칙이나 생성기를 일부러 바꿨다면 테스트가 출력하는 값을 붙여 넣는다. 생성기가 쓰지 않은 파일(샘플 맵처럼 손으로 쓴 것)은 덮어쓰지 않는다. 생성 결과는 커밋한다. 이미 그 맵으로 진행 중인 방은 데이터가 달라지면 복구를 거부하므로, 다시 만들었다면 그 방의 상태 디렉토리를 옮긴다. 방의 상태는 `--state-dir` 아래 방 이름의 디렉토리에 있다 (기본 `var/default`, 위 예시의 생성 맵은 `var/generated/default`). 생성 맵에 기대는 기준 자료(`testdata/reference/generated-*`, `views/generated-*`)도 `make reference`로 다시 뽑는다([rust-guide.md §4](rust-guide.md#4-자주-쓰는-명령)).

브라우저로 `http://127.0.0.1:8080`에 접속해 이름과 진영을 고르면 참가한다. 서버는 `--web`(기본 `client/dist`) 디렉토리가 있으면 `/`에서 웹 클라이언트를 제공한다. 탭마다 다른 진영을 잡을 수 있고, 새로고침하면 같은 진영으로 다시 들어온다.

| 조작 | 동작 |
|---|---|
| 왼쪽 클릭 | 자기 사단 선택 (Shift: 추가/해제). 사단이 아닌 곳은 프로빈스 정보. 군에 든 사단을 누르면 그 군도 고른다 |
| 오른쪽 클릭 | 선택한 사단들을 그 프로빈스로 이동/공격 |
| 드래그, 휠 | 지도 이동, 확대/축소. 도구가 켜져 있으면 왼쪽 드래그(한 손가락)는 선 긋기이고, 가운데 버튼 드래그와 휠은 그대로 지도를 옮긴다 |
| 화면 아래의 군 막대 | 군을 고른다. 고른 군의 도구, 공세 시작/멈추기, 물러나기/전선 지키기, 실행 방식, 지휘관 |
| `F`, `G`, `R`, `B`, `X` | 고른 군의 도구: 전선, 공세선, 지역 점령, 물러날 선, 지우기. 같은 키를 다시 누르거나 `Esc`로 끈다 |
| 전선 도구 | 국경을 따라 끈다. 국경 너머를 끌어도 맞닿은 자기 접촉 프로빈스에 달라붙는다. 지금 전선 위에서 시작하거나 Shift를 누르면 더하고, 아니면 새 전선이 대신한다 |
| 공세선 도구 | 전선이 있는 군만. 두 끝을 전선(우리 땅)이나 지도의 끝(바다)에 닿게 끈다. 끄는 동안 차지할 땅이 칠해지고, 끝이 적 땅 안에서 끊긴 선은 그어지지 않고 알림이 뜬다. 갔다가 돌아오게 그으면 두 줄 사이만 차지하는 좁은 길이다. 건너뛴 칸과 바다로 나갔다 들어온 틈은 메운다. 새 선은 마지막 공세선 단계를 대신하고, "잇기"를 켜거나 Shift를 누르면 뒤에 잇는다 |
| 지역 점령 도구 | 전선이 있는 군만. 적의 땅을 누르면 그 칸이 든, 이어진 덩어리 전체를 차지하는 단계를 뒤에 붙인다(갇힌 땅도, 적의 본토도 된다. 걸어 둔 공세가 끝난 모습으로 본다). 포인터를 올리면 그 땅이 칠해지고, 우리 땅과 맞닿은 칸이 없으면 "닿을 수 없는 땅"이, 다른 군에 방금 보낸 명령이 적용되어야 정해지는 땅이면 "다른 군의 명령이 적용된 뒤에"가 보인다 |
| 물러날 선 도구 | 자기 영토에서 끈다 |
| 지우기 도구 | 전선 위를 끌면 그 칸이 빠진다. 공세선, 지역 점령, 물러날 선을 누르면 그것이 지워진다 |
| 전부 취소 (군 막대) | 그 군의 선과 명령을 모두 지운다. 명령 전달 지연이 지나면 그 군의 사단이 모두 멈춘다 |
| `S`, 사단 패널의 "명령 취소" | 고른 사단에 직접 내린 명령을 거둔다. 군에 든 사단은 군의 자리로 돌아간다 |
| `Space`, `1`~`5`, `Esc` | 일시정지/재개, 배속(호스트만), 도구 끄기 또는 선택 해제 |

보낸 선은 서버가 적용할 때까지(일시정지와 대기 중에는 재개해서 첫 틱까지) 흐리게 그린다. 군은 명령 전달 지연(4틱) 뒤에 따른다. 고른 군의 사단에서 나오는 점선은 서버가 정해 준 자리다.

**작전 계층 이전 빌드에서 올릴 때:** 상태의 형식과 `sim_version`이 2가 되고 데이터 해시가 군과 지휘관을 담는다. 그래서 그 전의 빌드로 기록한 방(`var/` 아래)은 서버가 복구를 거부한다. 상태 디렉토리를 옮기거나 지운 뒤 띄운다.

**공세선·지역 점령·전부 취소 이전 빌드에서 올릴 때:** 상태의 형식과 `sim_version`이 4가 되고(군의 단계에 종류가, 땅과 멈춤과 알림이 생겼다), 데이터 해시가 프로빈스의 해안 표시를 담는다. 그래서 그 전의 빌드로 기록한 방은 서버가 복구를 거부한다(예: `mv var var-before-attack-lines`). 프로토콜도 4가 되어 옛 클라이언트는 `UNSUPPORTED_VERSION`으로 거부된다. 브라우저는 새로 고침하면 새 클라이언트를 받는다.

**M2(사단 세 종류와 증원) 이전 빌드에서 올릴 때:** 상태의 형식과 `sim_version`이 3이 되고(진영의 예비 병력이 생겼다), 데이터 해시가 증원의 빠르기와 예비 병력을 담고, 유닛 타입 번호가 바뀌었다(돌파사단이 더해져 `infantry`가 1에서 2로). 그래서 그 전의 빌드로 기록한 방은 서버가 복구를 거부한다(`var` 아래의 상태 디렉토리를 옮기거나 지운다. 예: `mv var var-before-m2`). 프로토콜도 3이 되어 옛 클라이언트는 `UNSUPPORTED_VERSION`으로 거부된다. 브라우저는 새로 고침하면 새 클라이언트를 받는다.

CLI 명령: `start`, `pause`, `resume`, `speed N`, `move 사단ID 프로빈스키`, `state`, `wait MS`, `quit`.

웹 클라이언트 개발 (`client/`):

```sh
make client-dev    # Vite 개발 서버 http://127.0.0.1:5173. /ws와 /api를 8080의 서버로 넘긴다 (서버는 따로 띄운다)
cd client
npm test           # Vitest: 상태 저장소(스냅샷/델타, 빠뜨린 필드), 좌표 계산, 재접속
npm run build      # 타입 검사 + client/dist
npm run e2e        # Playwright: 서버를 8091과 8096(샘플 맵), 8092·8094·8095(생성 맵)에 새로 띄워 플레이, 지도, 작전(선 긋기), 사단 종류와 증원을 확인한다. 다섯 포트가 비어 있어야 한다. make build를 먼저 한다
SANDTABLE_WS=ws://127.0.0.1:8080/ws npm test   # 실행 중인 서버(새 방, 예: --in-memory)와 델타 동기화를 대조
make -C .. client-sync                         # 같은 대조를, 서버를 8093에 새로 띄워서 한다. make build를 먼저 한다
```

`npm run e2e`는 처음 한 번 `npx playwright install chromium`이 필요하다 (시스템 라이브러리가 없으면 `--with-deps`).

### CI

PR과 `main`에 push할 때마다 GitHub Actions가 테스트를 돌린다. PR에 다시 push하면 앞의 실행은 취소하고, `main`에서는 커밋마다 끝까지 돌린다. 설정은 `.github/workflows/ci.yml` 하나이고, 로컬에서 돌리는 것과 같은 명령을 쓴다.

| 작업 | 어디서 | 하는 일 |
|---|---|---|
| `rust` | Linux x64, Linux arm64, Windows x64 | `cargo clippy`(경고를 오류로), `cargo test`(기준 자료와 틱마다 대조하고 바이트까지 같게 다시 쓰는지, 영속성, 프로토콜, 맵 생성기의 골든 파일). Linux x64에서는 `cargo fmt --check`, `cargo doc`, `sim`과 `view`의 wasm32 빌드, `make reference`가 아무것도 바꾸지 않는지도 |
| `client` | Linux x64 | `npm test`, `npm run build`, 커밋된 생성 코드가 스키마와 같은지(`make tools proto`). Go를 설치하지 않는다 |
| `e2e` | Linux x64 | `make build`(러스트 서버), `make client-sync`, `npm run e2e`. `npm run e2e`가 실패하면 화면과 기록을 아티팩트 `e2e-results`로 올린다 |

통과해야 머지할 수 있게 막지는 않는다. 정한 것과 이유는 [ci-plan.md](ci-plan.md)에 있다.

## 원칙

- **클린룸.** 특정 상용 게임의 바이너리·에셋·코드·고유 명칭·맵 데이터를 쓰지 않는다. 규칙은 일반적인 워게임 개념(프로빈스 그래프, 이동, 전투, 보급)으로 직접 설계한다.
- 레포·코드 어디에도 특정 게임명(상표)을 넣지 않는다.
- **결정론.** 같은 데이터 + 같은 시드 + 같은 명령 = 같은 상태 해시. CPU 아키텍처가 달라도 같아야 한다 (CI가 x64와 arm64에서 확인한다).
- **데이터 주도.** 프로빈스·유닛 타입·전투 수치는 코드가 아니라 `data/`의 YAML에서 읽는다.

## 문서

| 문서 | 내용 |
|---|---|
| [tick.md](tick.md) | 틱 구조 — 방 루프, 틱 단계 순서, 배속/일시정지, 명령 큐, 결정론 규칙 |
| [protocol.md](protocol.md) | 명령 프로토콜 — 메시지, 접속 흐름, 명령 검증과 거부 사유, 스냅샷/델타 |
| [state.md](state.md) | 상태 모델 — 정적 데이터 / 동적 상태 / 플레이어 뷰, 단위, 정규 인코딩 |
| [rules.md](rules.md) | 게임 규칙 — 이동, 전투, 후퇴, 점령, 보급, 시야, 작전 계층 |
| [persistence.md](persistence.md) | 영속성 — 명령 로그, 해시, 스냅샷, 복구, 리플레이 |
| [client-plan.md](client-plan.md) | 2단계 — 웹 뷰어 클라이언트 (구현 완료, 계획과 달라진 점은 문서 끝) |
| [product-direction.md](product-direction.md) | 제품 방향 — 지휘관 수집과 네 가지 모드, 만드는 순서 (초안) |
| [land-war-plan.md](land-war-plan.md) | 3단계 계획 — 한 판이 성립하는 지상전 (진행 중) |
| [m2-plan.md](m2-plan.md) | 3단계 M2 상세 계획 — 사단 세 종류, 하루 단위의 증원 (구현 완료) |
| [operations-plan.md](operations-plan.md) | 상세 계획 — 작전 계층(선 긋기, A는 구현 완료)과 작전 전투의 첫 판 (B는 초안) |
| [attack-lines-plan.md](attack-lines-plan.md) | 작전 계층 보강 계획 — 전선을 그 모양으로 만드는 공세선, 지역 점령, 전부 취소 (구현 완료) |
| [rust-plan.md](rust-plan.md) | 작업 계획 — 서버를 러스트로 다시 쓴다 (구현 완료, 계획과 달라진 점은 문서 끝) |
| [rust-guide.md](rust-guide.md) | 러스트 코드 읽기 안내서 — 읽는 순서, 나오는 개념, 레포의 약속, 명령 |
| [ci-plan.md](ci-plan.md) | 작업 계획 — CI와 누락 방지 테스트 (구현 완료, 계획과 달라진 점은 문서 끝) |

## 확정된 결정

| 항목 | 결정 |
|---|---|
| 영속성 범위 | 1단계에 전부 구현: 명령 로그 + 주기적 해시 + 주기적 스냅샷 + 재시작 복구 + 리플레이 검증 |
| 데이터 포맷 | YAML |
| 와이어 포맷 | Protobuf 바이너리 (WebSocket 바이너리 프레임) |
| 설계 방향 | 시스템은 장르 관례를 따르고, 콘텐츠(맵, 수치, 명칭)는 직접 만든다 |
| 전투 모델 | 병력 + 조직력. 인접 프로빈스를 공격하고 이겨야 들어간다. 방어 측은 조직력 0이면 후퇴, 공격 측은 공격 중단. 병력 0이면 소멸 |
| 보급 거리 | 보급 허브에서 아군 통제 프로빈스만 경유한 최단 경로 비용. 끊기면 차단 |

## 레포 구조

```
sandtable/
├── .github/workflows/ci.yml   # CI (GitHub Actions)
├── proto/                     # 와이어 스키마(.proto). 서버와 클라이언트가 공유
├── buf.yaml, buf.gen.yaml     # 스키마 린트와 코드 생성 설정 (make proto: 러스트, TypeScript)
├── Makefile
├── Cargo.toml, rust-toolchain.toml, clippy.toml   # 러스트 워크스페이스, 툴체인, 린트 (docs/rust-guide.md)
├── crates/
│   ├── sim/                   # 결정론 코어 (no_std): 상태, step, 규칙, 해시, 정규 인코딩
│   ├── data/                  # data/ YAML 로드와 검증
│   ├── view/                  # 시야, 진영별 뷰, 델타 (no_std)
│   ├── persist/               # 명령 로그, 스냅샷, 복구, 리플레이 검증
│   ├── proto/                 # 와이어 메시지(prost 생성 코드, 커밋)와 변환
│   ├── server/                # 방(틱 루프, 명령 큐, 세션), WebSocket, /api/match, 정적 파일. sandtable-server
│   ├── tools/                 # sandtable-replay, sandtable-cli
│   └── mapgen/                # 맵·시나리오 생성기(정수만 쓴다). sandtable-mapgen
├── testdata/reference/        # 기준 자료: 엔진의 틱별 판(views/는 뷰, persist/는 방 디렉토리). 처음에 Go로 뽑았고, make reference가 러스트로 같은 바이트를 쓴다
├── client/                    # 웹 뷰어 (TypeScript + Vite, Canvas 2D)
│   ├── src/
│   │   ├── main.ts            # 화면 전환: 접속 화면 → 게임
│   │   ├── strings.ts         # UI 문자열 (한국어)
│   │   ├── gen/               # Protobuf 생성 코드 (커밋)
│   │   ├── net.ts             # WebSocket, 인코딩, 접속·재접속, 세션 토큰
│   │   ├── store.ts           # 정적 데이터 + 현재 뷰. 스냅샷/델타 적용 (DOM 없음)
│   │   ├── geometry.ts        # Voronoi 셀, 프로빈스 찾기, 진행도 → 좌표, 카메라 (DOM 없음)
│   │   ├── render.ts          # Canvas 그리기
│   │   ├── input.ts           # 마우스·키보드
│   │   └── ui/                # 게임 화면, 접속 화면, 상단 바, 대기실, 패널, 알림
│   └── e2e/                   # Playwright 종단 테스트
├── data/                      # 규칙·유닛·맵·시나리오 (YAML)
└── docs/
```

의존 방향은 한쪽으로만 흐른다: `sim` ← `data`·`view`·`persist` ← `proto` ← `server`·`tools`. `mapgen`은 `sim`(난수)과 `data`(규칙 읽기) 위에 있다: 규칙과 유닛을 서버와 같은 코드로 읽어 서버가 거부하는 규칙으로는 맵을 만들지 않고, 맵은 YAML로 쓴다. Cargo가 거꾸로 된 의존을 막는다. `sim`과 `view`는 `no_std`라 시계·스레드·파일·네트워크를 쓸 수 없고, Protobuf와 YAML을 모른다. 읽는 순서는 [rust-guide.md](rust-guide.md).

## 의존성

서버(러스트, 버전은 루트의 `Cargo.toml`과 `Cargo.lock`):

| 용도 | 크레이트 |
|---|---|
| 해시, 체크섬 | `sha2`, `crc32c` |
| YAML | `serde`, `serde-saphyr` |
| Protobuf 런타임 | `prost` |
| 비동기, WebSocket, HTTP, 정적 파일 | `tokio`, `axum`, `tower-http`, `futures-util` |
| 명령줄, 오류, 로그 | `clap`, `thiserror`, `anyhow`, `tracing`, `tracing-subscriber` |
| 세션 토큰의 난수 | `getrandom` |
| 터미널 클라이언트, 테스트의 WebSocket 클라이언트 | `tokio-tungstenite`, `serde_json` |
| 테스트와 벤치에만 | `tempfile`, `criterion` |
| 코드 생성 (개발 시에만) | `buf`(client의 npm 패키지 `@bufbuild/buf`), `protoc-gen-prost`(`make tools`가 `cargo install`로 설치), `protoc-gen-es`(client의 npm 패키지). 생성물을 커밋하므로 빌드에는 필요 없다 |

웹 클라이언트 (`client/package.json`):

| 용도 | 패키지 |
|---|---|
| Protobuf 런타임 | `@bufbuild/protobuf` |
| Voronoi | `d3-delaunay` |
| 개발 도구 | `typescript`, `vite`, `vitest`, `@playwright/test`, `@bufbuild/buf`, `@bufbuild/protoc-gen-es`, `@types/d3-delaunay`, `@types/node` |

런타임 의존성은 위 두 개뿐이다.

## 1단계에서 만들지 않는 것

로비/방 생성 API, 계정·인증, 외교, 생산·증원(증원은 3단계 M2에서 들어왔다), 해·공군, AI, 뷰어 클라이언트(2단계에서 구현), 로그 분할·압축, 필드 단위 델타.

## 확인이 필요한 제안

질문으로 확정하지 않고 정한 것들이다. 현재 구현은 이대로 되어 있다. 번호로 짚어서 바꿔 달라고 하면 된다.

1. **`proto/` 최상위 디렉토리 추가.** 요청한 4개 디렉토리 외에 하나 더 생긴다. 서버와 클라이언트가 같은 스키마를 쓰기 때문이다. (대안: `crates/proto/` 안)
2. **시간 축척.** 1틱 = 게임 1시간. 배속 5단계 = 틱 간격 1000/500/250/100/50ms. → [tick.md §3](tick.md)
3. **방 모델.** 구조는 다중 방이지만 1단계는 서버 시작 시 설정으로 방 1개를 만든다. → [tick.md §1](tick.md)
4. **플레이어 = 진영 1:1, 로비와 중간 참여.** 로비에서 진영을 잡고 호스트가 시작한다. 시작한 뒤에도 빈 진영으로 들어올 수 있고, 연결이 끊긴 진영은 누구나 다시 잡을 수 있다. → [protocol.md §2](protocol.md)
5. **호스트와 권한.** 가장 먼저 들어온 참가자가 호스트. 시작과 배속은 호스트만, 일시정지는 누구나. 접속자가 0명이면 자동 일시정지. → [tick.md §3](tick.md)
6. **진영 관계.** 서로 다른 진영은 전부 적대. → [rules.md](rules.md)
7. **시야.** 프로빈스 통제자는 전원에게 공개하고, 사단과 전투만 안개 대상이다. 시야는 자기 통제 프로빈스 + 자기 사단 위치 + 인접 1칸. → [rules.md §7](rules.md)
8. **전투 세부.** 이동 명령이 곧 공격이고 전투 중에도 진행도가 쌓인다. 전투 폭과 예비대가 있고, 예비대는 틱마다 확률로 전선에 합류한다. 사단은 틱마다 한 번만 공격한다. → [rules.md §1~3](rules.md)
9. **병력 회복 없음.** 1단계에는 증원이 없어 병력은 줄기만 하고, 조직력만 회복했다. (1단계의 기록이다. 3단계 M2부터 잃은 병력을 날이 바뀔 때 진영의 예비 병력에서 채운다. → [rules.md §10](rules.md#10-증원)) → [rules.md §6](rules.md)
10. **보급 허브는 프로빈스 속성.** 점령하면 점령한 쪽의 보급 허브가 된다. → [rules.md §5](rules.md)
11. **난수.** 상태를 가진 PRNG 대신 `(시드, 틱, 용도, 개체)` 키에서 파생하는 PRNG. → [tick.md §6](tick.md)
12. **로그/스냅샷 인코딩.** Protobuf가 아니라 코어의 정규 바이너리 인코딩을 쓴다. Protobuf는 와이어 전용. → [persistence.md §2](persistence.md)
13. **더미 CLI 위치.** `crates/tools`(`sandtable-cli`). 와이어 메시지 크레이트(`crates/proto`)를 서버와 함께 쓰기 위해서다. `client/`는 웹 뷰어용이다.
14. **언어.** 문서와 러스트 코드의 주석은 한국어, 식별자·로그·오류 문구는 영어([rust-plan.md §4.2](rust-plan.md)). 클라이언트(TypeScript)의 주석은 영어 그대로다.
