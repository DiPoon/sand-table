# sandtable

> 대전략겜 동기화 깨지는 걸 서버 권위로 하면 해결할 수 있지 않을까?

서버 권위형(server-authoritative) 그랜드 스트래티지 시뮬레이션입니다. 시뮬레이션은 서버만 하고, 클라이언트는 명령(의도)을 보내고 서버가 보내 준 상태를 그리기만 합니다. 클라이언트끼리 같은 결과를 따로 계산하지 않으니 서로 어긋날(디싱크) 일이 없습니다.

서버 시뮬레이션은 결정론적입니다. 같은 데이터 + 같은 시드 + 같은 명령이면 CPU가 달라도 같은 상태 해시가 나오므로, 명령 로그만으로 어느 시점이든 재생하고 검증할 수 있습니다.

## 지금 되는 것

- **서버 (러스트)**
  - 프로빈스 그래프 위의 이동과 공격, 전투(병력·조직력, 전투 폭, 예비대), 후퇴, 점령, 보급, 전장의 안개
  - 틱 루프, 배속·일시정지, 로비
  - 명령 로그·해시·스냅샷을 이용한 재시작 복구와 리플레이 검증
  - 맵 생성기: 시드로 가상의 맵과 시나리오를 만듭니다 (지형, 강, 주, 진영, 승점, 보급 허브, 철도). 정수만 써서 같은 시드면 어느 기계에서나 같은 파일입니다
- **웹 클라이언트 (TypeScript, Canvas 2D)**
  - 프로빈스 좌표로 자동 계산한 Voronoi 지도와 사단 카운터
  - 정치·지형·주 지도 모드, 강·철도·승점·보급 허브 표시
  - 마우스로 선택·이동·공격
  - 접속 화면과 로비, 끊기면 자동 재접속
- **프로토콜**: WebSocket 위의 Protobuf. 접속하면 스냅샷을 한 번 받고, 이후 틱마다 달라진 것만 델타로 받습니다.

샘플 맵은 프로빈스 16개, 생성 맵은 프로빈스 1,315개(육지 800개)이고, 진영은 둘 다 2개입니다. 생산·증원, 외교, 해·공군, AI, 승리 조건은 아직 없습니다.

## 실행

필요한 것: rustup(서버는 러스트입니다. 툴체인은 `rust-toolchain.toml`이 정하고 rustup이 처음에 내려받습니다), Node.js 22.12 이상과 npm. 스키마 코드를 만드는 도구도 이 둘로 설치합니다(`make tools`, `make proto`). Go는 필요 없습니다.

모든 명령은 레포의 루트에서 돕니다. 실행 파일은 루트를 기준으로 `data/`, `client/dist/`를 찾고, 방의 기록을 `var/`에 남깁니다.

```sh
make build                 # 웹 클라이언트(client/dist)와 실행 파일(bin/: 서버, 맵 생성기, 도구)
bin/sandtable-server       # http://127.0.0.1:8080
bin/sandtable-server --scenario generated --state-dir var/generated   # 생성 맵으로
bin/sandtable-server --in-memory                                     # 파일에 남기지 않는 판
```

예전에 `server/`에서 띄우던 체크아웃이라면 방의 기록이 `server/var/`에 남아 있습니다. 이어 쓰려면 `mv server/var var`로 옮기고, 필요 없으면 지웁니다([docs/README.md](docs/README.md#실행)).

브라우저로 <http://127.0.0.1:8080>에 접속해 이름과 진영을 고르면 참가합니다. 탭 두 개로 두 진영을 잡을 수 있고, 먼저 들어온 쪽(호스트)이 대기실에서 시작합니다.

| 조작 | 동작 |
|---|---|
| 왼쪽 클릭 | 자기 사단 선택 (Shift: 추가/해제) |
| 오른쪽 클릭 | 선택한 사단을 그 프로빈스로 이동/공격 |
| 드래그, 휠 | 지도 이동, 확대/축소 |
| `Space`, `1`~`5`, `Esc` | 일시정지/재개, 배속(호스트만), 선택 해제 |

테스트:

```sh
make test                  # 서버: 형식, 린트, 결정론, 규칙, 영속성, 프로토콜, 문서 (CI의 rust 작업과 같은 검사)
cd client && npm test      # 클라이언트: 스냅샷/델타 적용, 빠뜨린 필드, 좌표 계산, 재접속
```

PR과 `main`에서는 GitHub Actions([ci.yml](.github/workflows/ci.yml))가 같은 테스트를 돌립니다. 서버 테스트는 Linux x64, Linux arm64, Windows에서, 클라이언트 테스트와 브라우저 종단 테스트는 Linux에서 돕니다.

터미널 클라이언트, 리플레이 검증, 개발 서버, 브라우저 종단 테스트는 [docs/README.md](docs/README.md#실행)에 있습니다.

## 레포 구조

| 자리 | 내용 |
|---|---|
| `crates/` | 서버(러스트 워크스페이스): 결정론 코어 `sim`, 데이터 로더 `data`, 뷰 `view`, 영속성 `persist`, 와이어 `proto`, 서버 `server`, 도구 `tools`, 맵 생성기 `mapgen`. 읽는 순서는 [rust-guide.md](docs/rust-guide.md) |
| `client/` | 웹 클라이언트 (TypeScript, Vite) |
| `proto/` | 와이어 스키마. 서버와 클라이언트가 같이 쓴다 (`make proto`) |
| `data/` | 규칙, 유닛, 맵, 시나리오 (YAML) |
| `testdata/reference/` | 결정론의 기준 자료. 엔진이 이 판들을 틱마다 같은 해시로 내야 한다 (`make reference`) |
| `docs/` | 설계 문서 |

전체 구조는 [docs/README.md](docs/README.md#레포-구조)에 있습니다.

## 문서

설계 문서는 [`docs/`](docs/README.md)에 있습니다.

| 문서 | 내용 |
|---|---|
| [docs/README.md](docs/README.md) | 원칙, 실행 방법 전체, 레포 구조, 확정된 결정 |
| [tick.md](docs/tick.md) | 틱 구조: 방 루프, 단계 순서, 배속/일시정지, 명령 큐, 결정론 |
| [protocol.md](docs/protocol.md) | 프로토콜: 메시지, 접속 흐름, 명령 검증, 스냅샷/델타, HTTP API |
| [state.md](docs/state.md) | 상태 모델: 정적 데이터, 동적 상태, 플레이어 뷰 |
| [rules.md](docs/rules.md) | 게임 규칙: 이동, 전투, 후퇴, 점령, 보급, 시야 |
| [persistence.md](docs/persistence.md) | 영속성: 명령 로그, 해시, 스냅샷, 복구, 리플레이 |
| [client-plan.md](docs/client-plan.md) | 웹 클라이언트 계획과 구현하면서 달라진 점 |
| [product-direction.md](docs/product-direction.md) | 제품 방향: 지휘관 수집과 네 가지 모드, 만드는 순서 (초안) |
| [land-war-plan.md](docs/land-war-plan.md) | 3단계 계획: 한 판이 성립하는 지상전 (진행 중) |
| [m2-plan.md](docs/m2-plan.md) | 3단계 M2 상세 계획: 편제·장비·인력 (초안) |
| [operations-plan.md](docs/operations-plan.md) | 상세 계획: 작전 계층(선 긋기)과 작전 전투의 첫 판 (초안) |
| [rust-plan.md](docs/rust-plan.md) | 작업 계획: 서버를 러스트로 다시 쓴다 (구현 완료) |
| [rust-guide.md](docs/rust-guide.md) | 러스트 코드 읽기 안내서: 읽는 순서, 나오는 개념, 레포의 약속, 명령 |
| [ci-plan.md](docs/ci-plan.md) | 작업 계획: CI와 누락 방지 테스트 (구현 완료) |

## 원칙

- **클린룸.** 특정 상용 게임의 코드·에셋·고유 명칭·맵 데이터를 쓰지 않습니다. 시스템은 장르 관례를 따르고, 맵·수치·명칭 같은 콘텐츠는 직접 만듭니다.
- **데이터 주도.** 프로빈스, 유닛 타입, 전투 수치는 코드가 아니라 [`data/`](data/)의 YAML에서 읽습니다.
