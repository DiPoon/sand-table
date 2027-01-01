# 러스트 코드 읽기 안내서

> **상태: 넷째 판(2026-12-11, R5).** 서버는 모두 러스트다. 레포의 러스트 크레이트는 `sim`(결정론 코어), `data`(데이터 로더), `view`(뷰와 델타), `persist`(명령 로그와 스냅샷), `proto`(와이어 메시지), `server`(방과 전송, `sandtable-server`), `tools`(`sandtable-replay`, `sandtable-cli`), `mapgen`(맵 생성기, `sandtable-mapgen`), `staff`와 `staff-client`(작전을 계산하는 참모), `opponent`(사람이 없는 나라를 맡는 컴퓨터)다. 처음의 Go 서버는 R5에서 지웠다([rust-plan.md](rust-plan.md#계획과-달라진-점)). 이 문서의 "Go"는 그 옛 서버를 말한다.

러스트를 배우면서 이 레포를 읽는 사람을 위한 문서다. 규칙 자체는 [rules.md](rules.md), [tick.md](tick.md), [state.md](state.md)에 있고, 코드는 그 문서를 구현한다. 이 문서는 "어디서부터 어떤 순서로 읽는가"와 "이 코드에 나오는 러스트의 개념이 어디서 처음 나오는가"를 적는다.

## 1. 어디서부터 읽는가

### 크레이트의 순서

크레이트(crate)는 러스트의 컴파일 단위다. 라이브러리 하나나 실행 파일 하나가 크레이트 하나다. 이 레포는 크레이트 여럿을 한 워크스페이스(workspace)로 묶는다(루트의 `Cargo.toml`).

| 순서 | 크레이트 | 하는 일 | 기대는 것 |
|---|---|---|---|
| 1 | `crates/sim` | 타입, 규칙, 한 틱 진행, 정규 인코딩, 해시, 난수. `no_std` | `sha2` |
| 2 | `crates/data` | `data/`의 YAML을 읽고 검증해 `sim::World`를 만든다 | `sim`, `serde`, `serde-saphyr`, `thiserror` |
| 3 | `crates/view` | 진영마다 보이는 것(뷰)과 두 뷰의 차이(델타). `no_std` | `sim` |
| 4 | `crates/persist` | 명령 로그와 스냅샷의 파일 형식, 복구, 리플레이 검증. 동기 | `sim`, `crc32c`, `thiserror` |
| 5 | `crates/staff` | 참모: 뷰와 플레이어의 계획에서 사단마다의 이동과 정지를, 자동 생산 목록에서 짓고 만들 것을 정한다([operations.md](operations.md), [economy.md §12](economy.md#12-자동-생산-목록)). `no_std` | `sim`, `view` |
| 5 | `crates/proto` | prost가 만든 와이어 메시지와, 코어·뷰·참모 ↔ 메시지 변환 | `sim`, `view`, `staff`, `prost` |
| 6 | `crates/opponent` | 컴퓨터: 사람이 없는 나라의 방침. 뷰를 보고 참모에게 지시한다([opponents.md](opponents.md)). `no_std` | `sim`, `view`, `staff` |
| 6 | `crates/staff-client` | 서버가 보낸 바이트로 참모를 돌린다. 브라우저용 wasm이 이것이다 | `staff`, `proto` |
| 6 | `crates/server` | 방(틱 루프, 명령 큐, 접속), WebSocket과 HTTP. 컴퓨터의 자리. 실행 파일 `sandtable-server` | 위의 것들, `tokio`, `axum`, `tower-http` |
| 7 | `crates/tools` | 실행 파일 `sandtable-replay`(리플레이 검증)와 `sandtable-cli`(글자 클라이언트) | `persist`, `data`, `proto`, `tokio-tungstenite` |
| 8 | `crates/mapgen` | 맵과 시나리오를 정수만으로 만든다. 땅을 지어내거나 지리 자료(`data/geo/`)에서 만든다. 실행 파일 `sandtable-mapgen` | `sim`(난수), `data`(규칙 읽기), `serde-saphyr`(지리 자료), `clap`, `thiserror`, `anyhow`(실행 파일) |

의존은 한 방향이다: 아래의 크레이트가 위의 것을 쓰고, 위의 것은 아래를 모른다. Cargo가 거꾸로 된 의존을 막는다. 비동기(async) 코드는 `server`와 `tools`에만 있고, 나머지는 모두 동기다.

### `sim` 안의 순서

각 크레이트의 맨 위 문서 주석(`src/lib.rs`의 `//!`)에 읽는 순서가 있다. `sim`은 이렇다.

1. `src/lib.rs`: 크레이트 소개, 모듈 목록, 밖에 내보내는 이름들.
2. `src/id.rs`: 번호의 타입. 새 타입과 `Option`이 처음 나온다.
3. `src/world.rs`, `src/state.rs`: 정적 데이터와 동적 상태. 구조체와 `derive`.
4. `src/command.rs`: 명령과 거부 사유. 데이터가 딸린 `enum`.
5. `src/engine.rs`: `Engine::step`이 틱의 단계를 차례로 부른다. 여기서 아래로 내려간다.
6. 틱의 단계: `src/movement.rs` → `src/occupation.rs`(점령) → `src/economy.rs`(만들고 쓰고 보낸다. 보내기는 `src/sends.rs`, 짓고 만드는 일은 `src/works.rs`) → `src/combat.rs` → 다시 `src/occupation.rs` → `src/recovery.rs`. 함께 쓰는 것은 `src/corps.rs`(군단의 편성과 군단장의 보정), `src/occupancy.rs`, `src/precedence.rs`(마주 선 사단의 우선권), `src/retreat.rs`, `src/rng.rs`. 길 찾기와 작전은 여기에 없고 `staff` 크레이트에 있다([operations.md](operations.md)).
7. `src/codec.rs`: 정규 인코딩, 상태 해시, 데이터 해시.
8. `src/testkit.rs`와 `src/testkit/reference.rs`: 테스트용 격자 세계, 명령 스크립트, 기준 자료를 쓰고 대조하는 도구.
9. `tests/rules.rs`: 규칙을 하나씩 확인하는 테스트. 규칙이 실제로 어떻게 움직이는지 보기 좋다. `tests/march.rs`는 칸 목록으로 받는 이동을, `tests/engage.rs`는 교전 위치와 우선권을, `tests/attack_start.rs`는 나아갈 최소 조직력을, `tests/economy.rs`는 만들고 쓰는 것을, `tests/sends.rs`는 보내기를, `tests/works.rs`는 건설과 창설과 철거를, `tests/corps.rs`는 사단의 소속과 군단장을 같은 방식으로 확인한다. 작전의 검사는 `crates/staff/tests`에 있다.

### `data` 안의 순서

1. `src/lib.rs`: `load`와 `load_rules`, 파일 하나를 읽는 `read_yaml`.
2. `src/files.rs`: YAML 파일의 모양. serde의 `derive`.
3. `src/keys.rs`: 문자열 키에 번호를 붙인다. `BTreeMap`.
4. `src/rules.rs` → `src/map.rs` → `src/scenario.rs`: 검증하며 `World`를 채운다.
5. `src/error.rs`: 오류 `enum`과 `thiserror`.
6. `tests/loader.rs`: 받아야 할 것과 거부해야 할 것.

### `view` 안의 순서

1. `src/lib.rs`: 지켜야 할 약속(스냅샷 + 델타 = 뷰).
2. `src/sight.rs`: 진영에게 보이는 프로빈스.
3. `src/view.rs`: `View::build`. 자기 사단만 보는 필드를 `Option<OwnDetails>`로 둔 까닭.
4. `src/delta.rs`: `Delta::between`(두 목록을 함께 훑는 병합)과 `View::apply`.
5. `tests/view.rs`, `tests/reference.rs`: 약속을 지키는지, 기준 자료의 뷰와 같은지.

### `persist` 안의 순서

1. `src/lib.rs`: 파일의 배치.
2. `src/frame.rs`: `[길이][본문][CRC32C]`.
3. `src/log.rs`: 헤더, 레코드(`enum Record`), `CommandLog`, 끝이 잘린 로그를 알아보는 `is_torn_tail`.
4. `src/snapshot.rs`: 임시 파일에 쓰고 이름을 바꾸는 쓰기, 고르기.
5. `src/replay.rs`: `replay`(복구)와 `verify_dir`(`sandtable-replay`).
6. `src/tape.rs`: 끝난 판의 다시 보기가 읽는 기록. 로그 파일에서도, 메모리에 남긴 명령에서도 같은 길로 돌린다.
7. `tests/persist.rs`: persistence.md의 경우들. `tests/reference.rs`: 기준 방 디렉토리를 바이트까지 같게 쓰는가. 두 파일이 함께 쓰는 판 기록 도우미는 `tests/common/mod.rs`.

### `server` 안의 순서

1. `src/lib.rs`: 세션, 방의 태스크, 방, 영속성이 어떻게 이어지는지의 그림.
2. `src/message.rs`: 방이 세션에 보내는 것(`enum Outgoing`).
3. `src/room.rs`: 방 하나. **동기 코드다.** 명령 큐, 대기실, 틱, 느린 클라이언트를 끊는 `send`.
4. `src/storage.rs`: 언제 로그와 해시와 스냅샷을 쓰는가, 복구.
5. `src/room_loop.rs`: 방의 태스크. `tokio::select!`, 그리고 디스크를 기다리는 `block_in_place`의 까닭(맨 위 주석).
6. `src/session.rs`: WebSocket 하나를 읽기와 쓰기로 나눠 다루기.
7. `src/film.rs`: 끝난 판을 다시 돌리는 스레드. `Mutex`와 `Condvar`로 청을 주고받고, `Drop`이 스레드를 멈춘다.
8. `src/http.rs`, `src/wire.rs`, `src/main.rs`: 라우터, 와이어 변환, 시작과 끝.
9. `tests/room.rs`(런타임 없이 방을 바로 부른다), `tests/watch.rs`(끝난 판 다시 보기), `tests/protocol.rs`(실제 WebSocket).

### `mapgen` 안의 순서

서버와 떨어진 도구라 `sim`, `data` 다음이면 언제 읽어도 된다. 알고리즘이 많아서 러스트보다 기하가 어려운 곳이 있다. 그런 곳에는 주석이 "왜"를 적는다.

1. `src/lib.rs`: `generate`가 열 단계를 차례로 부른다. 단계마다 파일이 하나다.
2. `src/options.rs`, `src/map.rs`: 옵션과 규칙, 만든 결과의 모양. 지형과 강의 크기는 `enum`, 없을 수 있는 강과 철도는 `Option`이다.
3. 도구: `src/geometry.rs`(정수 기하: 방향 판정, 외접원 판정, 외심. `i128`), `src/delaunay.rs`(보이어-왓슨 삼각분할. 고스트 꼭짓점으로 볼록 껍질 바깥까지 같은 규칙으로 다룬다), `src/noise.rs`(고정소수점 노이즈), `src/graph.rs`(다익스트라. `BinaryHeap`과 `Reverse`), `src/choose.rs`(무작위 고르기).
4. 단계: `src/place.rs`(포아송 원판 샘플링: 정수 오프셋을 뽑아 고리 안의 것만 받는다) → `src/land.rs` → `src/rivers.rs` → `src/states.rs` → `src/factions.rs` → `src/economy.rs` → `src/supply.rs` → `src/names.rs` → `src/divisions.rs`.
5. 파일: `src/yaml.rs`(글과 첫 줄의 명령), `src/write.rs`(손으로 쓴 파일을 지키고, 실패해도 옛 쌍이 남게 쓰기. 테스트가 바꿔 끼우는 `Disk` 트레이트).
6. `src/earth/mod.rs`: 실제 땅의 지도. 위의 도구를 그대로 쓰고, 지형을 지어내는 단계 대신 자료를 읽는다. 읽는 순서는 그 파일의 머리에 있다.
7. `src/cli.rs`와 `src/bin/sandtable-mapgen.rs`: 명령줄. 옵션의 정의를 라이브러리에 두어 테스트도 같은 것으로 첫 줄의 명령을 읽는다.
8. 테스트: `tests/properties.rs`(맵이 지키는 성질과 한 판), `tests/golden.rs`(세 플랫폼에서 같은 파일), `tests/committed.rs`(커밋된 맵들이 지금의 출력과 같은가), `tests/europe.rs`(유럽 지도가 실제 유럽인가), `tests/write.rs`, `tests/header.rs`, `tests/limits.rs`. 삼각분할이 옳은지는 `src/delaunay.rs` 끝의 단위 테스트가 작은 무작위 입력 3,000벌로 모두 확인한다.

## 2. 이 코드에 나오는 러스트 개념

처음 나오는 곳을 적었다. 처음 나오는 곳의 주석에 짧은 설명이 있다. 더 자세한 것은 [The Rust Programming Language](https://doc.rust-lang.org/book/)(줄여서 "책")의 해당 장을 본다.

| 개념 | 한 줄 설명 | 처음 나오는 곳 | 책 |
|---|---|---|---|
| 소유(ownership) | 값마다 주인이 하나다. 주인이 사라지면 값도 사라진다 | `engine.rs`의 `Engine::new(world: World)`: 엔진이 세계를 가진다 | 4장 |
| 빌림(borrow) | `&T`는 읽기만, `&mut T`는 고치기. 고치는 빌림은 한 번에 하나뿐 | `engine.rs`의 `step(&mut self, state: &mut State, commands: &[Command])` | 4장 |
| 필드를 나눠 빌리기 | 구조체 전체는 두 번 빌릴 수 없어도 서로 다른 필드는 된다 | `movement.rs`의 `let State { provinces, divisions, .. } = state;` | 4장 |
| 인덱스로 가리키기 | 참조를 모아 두면 나중에 고칠 수 없어서, 칸 번호를 모은다 | `combat.rs`의 맨 위 주석 | 8장 |
| `Option<T>` | "있거나 없다". `None`이 Go의 `-1`, `0`, `HasCapital` 같은 표시를 대신한다 | `id.rs`의 `FactionId::new`, `world.rs`의 `World::time_limit` | 6장 |
| `Result<T, E>`와 `?` | 성공 또는 오류. `?`는 오류면 바로 돌려준다 | `codec.rs`의 `Decoder`, `data/src/lib.rs`의 `load` | 9장 |
| `enum`과 `match` | 종류마다 다른 데이터를 담는 타입. `match`가 모든 종류를 다루지 않으면 컴파일되지 않는다 | `command.rs`의 `Order`, `engine.rs`의 `check` | 6장 |
| `let … else` | 패턴이 맞지 않으면 `else`에서 빠져나간다 | `movement.rs`의 `let Some(next) = … else { continue; }` | 6장(6.3절) |
| `if let` 사슬(let chains) | `if let Some(x) = … && 조건 && …`: 패턴과 조건을 `&&`로 잇는다. 2024 판(edition)부터 | `staff/src/fleets.rs`의 `put`(함대에 지키기가 걸려 있고 군함이 늘었으면) | [참조서](https://doc.rust-lang.org/reference/expressions/if-expr.html) |
| 새 타입(newtype) | 정수 하나를 감싼 구조체. 프로빈스 번호와 사단 번호를 섞어 쓰면 컴파일되지 않는다 | `id.rs` | 20장 |
| `NonZeroU8` | 0이 될 수 없는 정수. `Option`이 0을 `None`의 표시로 쓸 수 있어 크기가 늘지 않는다 | `id.rs`의 `FactionId` | 표준 라이브러리 문서 |
| 구조체와 `impl` | 데이터와 그 데이터의 메서드 | `state.rs`의 `Division`, `impl Division` | 5장 |
| 트레이트와 `derive` | 트레이트는 타입이 할 수 있는 일의 목록. `derive`는 흔한 트레이트를 자동으로 구현한다 | `world.rs`의 `#[derive(Debug, Clone, PartialEq, Eq)]` | 10장 |
| 트레이트를 손으로 구현 | `Display`로 값을 글로 쓰는 법을 정한다 | `codec.rs`의 `impl fmt::Display for Hash` | 10장 |
| 트레이트 경계(trait bound) | 제네릭 타입이 갖춰야 할 트레이트 | `data/src/lib.rs`의 `read_yaml<T: DeserializeOwned>` | 10장 |
| 반복자(iterator) | `iter`, `map`, `filter`, `zip`, `collect`, `min` | `retreat.rs`의 `target`, `engine.rs`의 `initial_state` | 13장 |
| 클로저(closure) | 주변 값을 잡는 이름 없는 함수 | `economy.rs`의 `let stock = \|p: ProvinceId\| …` | 13장 |
| 수명(lifetime) `'a` | 빌린 값이 얼마나 오래 사는지의 표시. 이 레포는 될 수 있으면 쓰지 않는다 | `codec.rs`의 `Decoder<'a>`(바이트열을 빌려 읽는다) | 10장 |
| 모듈과 공개 범위 | `mod`(크레이트 안에서만), `pub mod`(밖에도), `pub(crate)`(크레이트 안에서만 쓰는 항목) | `lib.rs`의 모듈 목록 | 7장 |
| 크레이트와 워크스페이스 | 여러 크레이트가 한 `Cargo.lock`과 한 `target/`을 나눠 쓴다 | 루트의 `Cargo.toml` | 14장 |
| 기능(feature) | 켤 때만 컴파일되는 코드 | `sim/Cargo.toml`의 `testkit`, `lib.rs`의 `#[cfg(feature = "testkit")]` | Cargo 책 |
| `no_std`와 `alloc` | 표준 라이브러리 가운데 운영체제에 기대는 부분을 빼고 쓴다 | `sim/src/lib.rs`의 `#![no_std]`, `extern crate alloc;` | [임베디드 책](https://docs.rust-embedded.org/book/intro/no-std.html) |
| `VecDeque`, `BinaryHeap`, `BTreeMap` | 양쪽 끝 큐, 우선순위 큐, 정렬된 맵 | `state.rs`의 `path`, `staff/src/path.rs`의 `queue`, `data/src/keys.rs` | 8장, 표준 라이브러리 문서 |
| 넘침 검사와 `wrapping_*` | 보통의 `+`, `*`는 넘치면 멈춘다. 감기는 것이 뜻인 곳은 `wrapping_add`, `wrapping_mul` | `rng.rs` | 3장 |
| `From`, `TryFrom` | 잃지 않는 변환은 `i64::from(x)`, 잃을 수 있는 변환은 `i32::try_from(x)` | `recovery.rs`, `id.rs` | 표준 라이브러리 문서 |
| serde의 `Deserialize` | `derive`로 파일을 구조체로 읽는다 | `data/src/files.rs` | [serde.rs](https://serde.rs/) |
| `thiserror` | 오류 `enum`에 `Error`와 `Display`를 만들어 준다 | `data/src/error.rs` | [docs.rs/thiserror](https://docs.rs/thiserror) |
| 단위 테스트와 통합 테스트 | 파일 안의 `#[cfg(test)] mod tests`, 그리고 크레이트 밖에서 공개 API만 쓰는 `tests/` | `rng.rs`의 끝, `sim/tests/rules.rs` | 11장 |
| 수명이 있는 함수 | 돌려주는 값이 인자를 빌렸다는 표시 | `persist/src/log.rs`의 `split_header<'a>` | 10장 |
| `Option::then` | 조건이 참일 때만 `Some` | `view/src/view.rs`의 `own.then(\|\| OwnDetails { … })` | 표준 라이브러리 문서 |
| `thiserror`의 `#[from]`, `transparent` | 다른 오류를 감싸 `?`로 넘긴다 | `server/src/storage.rs`의 `OpenError` | [docs.rs/thiserror](https://docs.rs/thiserror) |
| 스레드와 동기 채널 | 운영체제 스레드 하나와, 자리가 정해진 채널 | `server/src/storage.rs`의 스냅샷 쓰기 | 16장 |
| 비동기와 태스크 | `async fn`은 기다릴 수 있는 함수. 태스크는 런타임이 번갈아 돌리는 일 하나 | `server/src/room_loop.rs`의 `spawn`과 `run` | 17장 |
| 채널 셋 | `mpsc`(여럿 → 하나, 자리가 정해짐), `oneshot`(한 번만), `watch`(마지막 값만) | `room_loop.rs`의 받은편지함, `session.rs`의 끊긴 이유, `room.rs`의 `info` | [tokio 문서](https://docs.rs/tokio/latest/tokio/sync/) |
| `tokio::select!` | 여러 기다림 가운데 먼저 끝난 것 하나 | `room_loop.rs`(받은편지함, 타이머, 종료), `session.rs` | [tokio 튜토리얼](https://tokio.rs/tokio/tutorial/select) |
| `block_in_place` | 비동기 태스크 안에서 디스크를 기다릴 때 다른 태스크를 굶기지 않기 | `room_loop.rs`의 맨 위 주석 | [tokio 문서](https://docs.rs/tokio/latest/tokio/task/fn.block_in_place.html) |
| `Arc` | 여러 태스크가 함께 읽는 값 | `server/src/http.rs`의 `Arc<Server>` | 16장 |
| 스트림 나누기 | 한 연결을 읽는 쪽과 쓰는 쪽으로 | `session.rs`의 `socket.split()` | [futures 문서](https://docs.rs/futures-util) |
| 트레이트의 기본 메서드 | 트레이트가 메서드의 기본 구현을 주면, 구현하는 쪽은 바꿀 것만 다시 쓴다 | `mapgen/src/write.rs`의 `Disk`(테스트가 이름 바꾸기 하나만 실패시킨다) | 10장 |
| `Drop` | 값이 버려질 때 할 일. 오류로 일찍 돌아가도 실행된다 | `mapgen/src/write.rs`의 `Leftovers`(Go의 `defer`가 하던 뒤처리) | 15장 |
| `impl Trait` 인자 | "이 트레이트를 구현한 어떤 타입"을 받는 짧은 표기. 클로저를 받을 때 흔하다 | `mapgen/src/graph.rs`의 `components(…, inside: impl Fn(usize) -> bool)` | 10장 |
| 이름 붙은 반복문 | `'walk: for …`와 `continue 'walk`로 안쪽에서 바깥 반복을 넘긴다 | `mapgen/src/delaunay.rs`의 `locate` | 3장(3.5절) |
| 넓은 정수 `i128` | 64비트를 넘는 곱을 넘침 없이 계산한다 | `mapgen/src/geometry.rs`의 `in_circumcircle` | 3장 |
| `include_str!` | 파일의 내용을 컴파일할 때 문자열로 넣는다 | `mapgen/src/names.rs`의 `real_names` | 표준 라이브러리 문서 |
| 조건부 컴파일 `#[cfg(unix)]` | 운영체제에 따라 컴파일할 코드를 고른다 | `mapgen/src/write.rs`의 `create_temporary`(새 파일의 권한) | [참조서](https://doc.rust-lang.org/reference/conditional-compilation.html) |
| 통합 테스트의 공통 모듈 | `tests/common/mod.rs`에 두고 `mod common;`으로 가져온다 | `mapgen/tests/common/mod.rs` | 11장(11.3절) |

## 3. 이 레포의 약속

### Go에서 하던 것, 러스트에서 하는 것

[rust-plan.md §4.1](rust-plan.md)의 표가 기준이다. 실제 코드에서는 이렇게 나타난다.

| Go | 러스트 | 예 |
|---|---|---|
| `(값, err)`, `if err != nil` | `Result`와 `?`, 크레이트마다 오류 `enum` | `data::LoadError`, `sim::DecodeError` |
| `-1`, `0`, `HasCapital bool`로 "없음" | `Option` | `Option<FactionId>`, `Defeat::heir: Option<FactionId>`, `Edge::river: Option<River>` |
| `Kind` 필드와 종류마다 쓰는 필드 | 데이터가 딸린 `enum` | `Order::March { division, path, afresh }` |
| 모두 그냥 정수인 번호 | 새 타입 | `ProvinceId`, `DivisionId`, `FactionId`, … |
| 포인터를 넘겨 여기저기서 고침 | `World`는 엔진이 가지고 읽기만, `State`는 `step`이 `&mut`로 | `Engine::step(&mut self, state: &mut State, …)` |
| reflection으로 "빠뜨린 필드" 테스트 | 구조체를 `..` 없이 풀어 쓴다. 필드를 더하면 컴파일되지 않는다 | `codec.rs`의 `State::encode`, `World::data_hash` |
| 소스를 AST로 읽어 금지한 것을 찾음 | `no_std` + clippy 설정 + 소스를 토큰으로 읽는 짧은 검사 | `sim/src/lib.rs`, `Cargo.toml`의 린트, `sim/tests/source_rules.rs` |
| 정수가 조용히 감김 | 릴리스에서도 넘침 검사 | `Cargo.toml`의 `[profile.release] overflow-checks = true` |
| `int64(x)` | `i64::from(x)`, `i32::try_from(x)`. `as`는 clippy가 막는다 | 곳곳 |

### 결정론

[tick.md §5](tick.md)의 규칙을 러스트에서 지키는 방법은 [rust-plan.md §4.3](rust-plan.md)에 있다. 요약:

- **정수만.** `f32`, `f64`가 없다. clippy의 `float_arithmetic`이 연산을, `source_rules.rs` 테스트가 타입 이름과 리터럴을 막는다(소스를 `proc-macro2`로 토큰으로 나눠 본다).
- **곱한 뒤 나눈다.** 중간값은 `i64`. 러스트의 정수 나눗셈과 나머지는 Go와 같다(0 쪽으로 버리고, 나머지의 부호는 나뉘는 수를 따른다).
- **순회 순서.** 번호로 인덱싱하는 `Vec`을 쓴다. `HashMap`, `HashSet`은 `sim`에서는 `no_std`라 아예 없고, 다른 크레이트에서는 `clippy.toml`의 `disallowed-types`가 막는다. 키로 찾아야 하면 `BTreeMap`.
- **시간, 스레드, 파일, 네트워크 금지.** `sim`이 `no_std`라 쓸 수 없다.
- **난수.** `rng.rs`의 SplitMix64뿐이다. 엔진은 키에서 새로 만들어 쓰고, 맵 생성기는 시드 하나로 만든 난수열(`sim::SplitMix64`)을 이어 쓴다.
- **정렬.** 같은 값끼리의 순서가 결과에 닿는 곳은 키에 번호를 넣는다(예: `retreat.rs`는 `(비용, 프로빈스 번호)`의 최솟값, `staff/src/path.rs`의 큐는 `(비용, 프로빈스 번호)` 순).

### 기준 자료: 처음엔 Go 엔진과, 지금은 어제의 엔진과 같다는 것

`testdata/reference/`는 정해진 판들의 기록이다. 처음에 옛 Go 엔진으로 뽑아 커밋했고(R1, R2), 러스트 엔진이 틱마다 같은 결과를 내는지 대조하는 정답지였다. Go를 지우기 전에(R5) 러스트로 다시 뽑아 Go로 뽑은 것과 바이트까지 같은 것을 확인했다. 그 뒤로는 회귀 테스트다: 엔진을 고쳤는데 판이 달라지면 걸린다.

- **엔진의 판** `testdata/reference/*.txt`: 세계 넷(샘플 시나리오, 생성 맵, 보병뿐인 격자, 폭이 20·50·10인 유닛이 섞인 격자) × 판 셋 = 12판, 1,500틱. 틱마다 상태 해시, 넣은 명령, 거부한 명령, 소멸한 사단, 그리고 세계의 데이터 해시. 형식은 `sim/src/testkit/reference.rs`의 맨 위에 있다. `sim/tests/determinism.rs`(격자)와 `data/tests/scenarios.rs`(시나리오)가 틱마다 대조해 처음 어긋난 틱과 무엇이 달랐는지 알리고, `data/tests/reference.rs`가 지금의 엔진이 쓰는 글과 바이트까지 같은지 본다.
- **뷰** `testdata/reference/views/`: 같은 12판에서 진영마다 틱마다의 델타와 100틱마다의 뷰 전체를 정해진 글로 적어 해시한 값(SHA-256의 앞 8바이트). 글의 형식과 대조는 `view/tests/reference.rs`.
- **방 디렉토리** `testdata/reference/persist/`: 작은 판 하나의 명령 로그와 스냅샷 둘. 처음에 Go 서버가 쓴 파일이다. `persist/tests/reference.rs`가 이것을 읽고 다시 쓰고, 같은 판을 새로 기록해 바이트까지 같은지 본다. 저장 형식이 Go 서버와 같다는 것을 Go가 없어도 지킨다. 바이너리 파일이라 `.gitattributes`가 줄 끝을 바꾸지 않게 해 두었다.

### 오류를 다루는 방식

- **라이브러리 크레이트는 오류 `enum`을 돌려준다.** `sim::DecodeError`는 `no_std`라 `Display`를 손으로 구현하고, `data::LoadError`는 `thiserror`로 만든다.
- **`unwrap`은 테스트에서만.** 그 밖에서는 `?`로 넘기거나, 깨질 수 없는 불변식이면 `expect("이유")`에 이유를 적는다. 예: `id.rs`의 `expect("진영은 200개까지: 로더가 제한한다")`.
- **오류 문구는 영어**이고, 데이터 로더의 문구는 옛 Go 로더의 것을 그대로 썼다. 주석은 한국어다.

## 4. 자주 쓰는 명령

레포의 루트에서 돈다. 툴체인은 `rust-toolchain.toml`이 정하므로 `rustup`이 처음에 알아서 내려받는다.

```sh
cargo build                        # 워크스페이스 전체를 빌드한다
cargo test                         # 모든 테스트
cargo test -p sim                  # 크레이트 하나만
cargo test -p sim --test rules     # sim/tests/rules.rs만
cargo test -p sim combat_width     # 이름에 combat_width가 들어간 테스트만
cargo test -p sim -- --nocapture   # 테스트가 찍는 것을 보며
cargo doc --open                   # 문서 주석으로 만든 문서를 브라우저로 연다
cargo bench -p sim                 # 벤치(criterion). 결과는 target/criterion/
cargo fmt --all                    # 형식을 맞춘다
cargo clippy --workspace --all-targets -- -D warnings   # 린트. 경고도 실패로 본다(CI와 같다)
make test                          # CI의 rust 작업과 같게 한 번에: 형식, 린트, 테스트, 문서, wasm32 빌드
cargo build -p sim -p view -p staff -p opponent -p staff-client --target wasm32-unknown-unknown   # 브라우저용으로도 빌드되는지
cargo run -p server --bin sandtable-server -- --in-memory    # 서버를 띄운다. 기본 경로(data, client/dist, var)는 레포 루트 기준이다
cargo run -p tools --bin sandtable-replay -- --dir var/default   # 판 하나를 다시 돌려 검증한다
cargo run -p mapgen --bin sandtable-mapgen -- --name try --land 400   # 맵을 data/maps/try.yaml, data/scenarios/try.yaml에 만든다
make reference                     # 기준 자료(testdata/reference)를 다시 쓴다. 규칙이나 파일 형식을 일부러 바꾼 날에만
```

**기준 자료를 다시 뽑는 날.** 테스트는 늘 커밋된 `testdata/reference/`와 지금의 엔진·뷰·영속성이 쓰는 것을 바이트까지 대조한다. 그래서 규칙을 일부러 바꾸면(M2나 버전 10처럼) 기준 자료의 테스트가 실패한다. 바꾼 것이 맞으면 레포의 루트에서 다시 쓰고, 바뀐 파일을 규칙의 변경과 함께 커밋한다(실패 메시지에도 같은 명령이 나온다).

```sh
make reference
# 같은 것: cargo test --workspace --locked write_reference_ -- --ignored
```

파일을 쓰는 테스트(이름이 `write_reference_`로 시작한다. `data`, `view`, `persist`, `staff`, `opponent`, `staff-client`에 있다)에는 `#[ignore]`가 붙어 있다. 보통의 `cargo test`는 이것들을 건너뛰고(`ignored`로 센다), `--ignored`를 주어야 돈다. 그래서 대조하는 테스트(`…_reference_is_current`)는 언제 돌려도 대조만 한다. 무시된 테스트까지 함께 돌리는 `cargo test -- --include-ignored`는 쓰지 않는다: 같은 크레이트의 대조 테스트와 쓰는 테스트가 동시에 돌아, 쓰는 도중의 파일을 대조가 읽을 수 있다. 무시된 테스트를 붙여 두는 것(`#[ignore = "이유"]`)은 오래 걸리거나 따로 불러야 하는 테스트에 러스트가 흔히 쓰는 방법이다([책 11.2절](https://doc.rust-lang.org/book/ch11-02-running-tests.html)). 대조 테스트가 `data hash …, want …`로 실패하면 엔진이 아니라 세계가 바뀐 것이다: 맵 생성기로 `generated` 맵을 다시 만들었거나 `data/`를 고쳤다. 이때도 일부러 바꾼 것이면 다시 쓴다. 일부러 바꾸지 않았는데 실패하면 엔진이 바뀐 것이니 다시 쓰지 말고 원인을 찾는다. CI는 `make reference`가 아무것도 바꾸지 않는지도 본다.

## 5. 벤치: Go와 러스트

Go 서버를 지우기 전에 같은 벤치를 나란히 잰 기록이다. Go 쪽은 이제 다시 잴 수 없다(R5에서 지웠다). 러스트 쪽은 `make bench`로 언제든 다시 잰다.

같은 세계, 같은 준비(시드 42, 스크립트 7로 200틱을 돌린 뒤, 틱마다 사단의 5‰에 새 명령)로 잰 틱 하나의 시간이다. 명령을 만드는 시간은 빼고 `step`만 잰다. 재는 구간은 양쪽 모두 201~400틱이다: Go는 `go test -bench`의 `-benchtime 200x`, 러스트는 200번마다 준비된 상태로 되돌린다(`crates/sim/benches/step.rs`의 주석). 해시와 스냅샷은 1만 칸 격자를 100틱 돌린 상태(사단 5,000개)에서 잰다.

측정: 2026-12-09, 이 개발 머신(WSL2, 8코어), Go 1.26.5, 러스트 1.100.1 릴리스 빌드(넘침 검사 켬). Go와 러스트를 번갈아 세 번 재고, WSL CPU 상한이 걸리지 않은 동안의 측정만 남겼다. 같은 머신의 다른 프로세스 때문에 값이 흔들리므로 자릿수와 비율을 본다.

| 항목 | Go | 러스트 | 러스트 ÷ Go |
|---|---|---|---|
| 틱: 샘플 시나리오(16칸, 사단 6) | 3.5µs (2.5~3.6) | 0.36µs (0.33~0.38) | 약 0.1 |
| 틱: 격자 1천 칸(사단 500) | 310µs (281~455) | 154µs (142~197) | 약 0.5 |
| 틱: 격자 1만 칸(사단 5,000) | 22.4ms (16.5~96) | 17.7ms (14.3~19.4) | 약 0.8 |
| 틱: 생성 맵(1,315칸, 사단 60)⁴ | 같은 것이 없다¹ | 32.7µs (32.7~33.2) | |
| 틱 + 두 진영의 뷰: 생성 맵¹ ⁴ | 148µs (141~151) | 22.0µs (21.8~22.4) | 약 0.15 |
| 해시(상태 8.4MB) | 12.6ms (7.8~16.2) | 2.1ms (2.0~2.8) | 약 0.16 |
| 스냅샷 인코딩(버퍼 재사용) | 0.84ms (0.83~1.28) | 1.16ms (1.02~1.16) | 약 1.4² |
| 뷰의 델타(1만 칸 격자, 진영 하나)³ | 416µs (400~495) | 436µs (423~438) | 약 1.05 |
| 맵 생성: 기본 맵(육지 800)⁵ | 12.3ms (11.8~12.6) | 8.8ms (8.3~9.0) | 약 0.7 |
| 맵 생성: 육지 20,000⁵ | 1.10초 (1.10~1.14) | 0.47초 (0.47~0.50) | 약 0.4 |

값은 세 번의 중앙값이고 괄호는 가장 작은 값과 큰 값이다.

1. Go의 `BenchmarkTickOnGeneratedMap`은 틱에 두 진영의 뷰 계산까지 더해 잰다. 생성 맵을 50틱 돌린 뒤 명령을 만드는 시간까지 넣어 이어서 잰다. 러스트의 같은 벤치는 `crates/view/benches/view.rs`의 `tick_with_views/generated`다(R2에서 더했다, 2026-12-11 측정). 바로 위 줄의 틱만 잰 값과는 준비가 달라 견주지 않는다.
2. **스냅샷은 러스트가 느려 보이지만 잡음 범위 안이다.** 세 번의 범위가 겹치고(Go 0.83~1.28ms, 러스트 1.02~1.16ms), 따로 잰 한 번은 러스트 0.74ms였다. 원인을 찾으려 다시 재는 동안 WSL CPU 상한이 거듭 걸려 차이를 가릴 만한 측정을 얻지 못했다. 바이트의 대부분은 사단의 경로이고, 러스트는 경로를 `VecDeque`(양쪽 끝 큐)로 들고 있어 두 조각을 오가는 반복자로 쓴다. 차이가 있다면 이것이 첫 후보다. 조용한 머신에서 다시 재서 확실히 느리면 `as_slices()`로 두 조각을 따로 쓰게 고친다. 지금은 계획 §4.4(벤치가 느리다고 한 곳만 고친다)에 따라 그대로 둔다.

3. **뷰의 델타는 Go와 비슷하다**(2026-12-11 측정, `crates/view/benches/view.rs`의 `delta`). 1만 칸 격자를 100틱 돌린 뒤 한 진영의 뷰를 만들고 직전 뷰와의 델타를 구한다. 러스트의 세 번(423~438µs)이 Go의 범위(400~495µs) 안에 있어 차이를 가릴 수 없다. 러스트가 Go보다 더 하는 일이 있다면 사단마다 이름을 복제(힙 할당)하는 것이다. Go의 문자열은 고칠 수 없어 복사 없이 나눠 쓴다. 줄인다면 이것이 첫 후보이지만(이름을 `Arc<str>`로), 벤치가 느리다고 하지 않으므로 그대로 둔다(계획 §4.4).

4. **생성 맵의 두 줄은 R4(2026-12-11)에서 새 맵으로 다시 쟀다.** 커밋된 `generated` 맵이 러스트 생성기의 것으로 바뀌었기 때문이다. 옛 맵(1,326칸)에서는 틱 60µs(45~64), 틱 + 뷰 22.6µs였다. 틱만 잰 값이 절반으로 준 것은 맵의 차이(전선의 모양과 처음 전투의 수)와 측정한 날의 차이가 섞인 것이라 비율로 읽지 않는다. Go의 `BenchmarkTickOnGeneratedMap`은 옛 Go 생성기로 맵을 그 자리에서 만들어 쟀으므로, 이 줄의 Go와 러스트는 크기가 같은 다른 맵이다.
5. **맵 생성**(2026-12-11): 파일 쓰기는 빼고 맵을 만드는 시간. 러스트는 `crates/mapgen/benches/generate.rs`, Go는 같은 옵션으로 옛 생성기의 `Generate`를 재는 임시 벤치(커밋하지 않았다). 두 생성기가 만드는 맵은 다르므로(새로 썼다) 같은 일을 하는 데 드는 시간의 자릿수로만 본다.
