# 러스트 코드 읽기 안내서

> **상태: 첫 판(2026-12-09, R1).** 지금 레포에 있는 러스트 크레이트는 `sim`(결정론 코어)과 `data`(데이터 로더)다. 뷰, 영속성, 서버, 맵 생성기는 다음 PR에서 더해지고([rust-plan.md §8](rust-plan.md)), 그때 이 문서도 늘어난다.

러스트를 배우면서 이 레포를 읽는 사람을 위한 문서다. 규칙 자체는 [rules.md](rules.md), [tick.md](tick.md), [state.md](state.md)에 있고, 코드는 그 문서를 구현한다. 이 문서는 "어디서부터 어떤 순서로 읽는가"와 "이 코드에 나오는 러스트의 개념이 어디서 처음 나오는가"를 적는다.

## 1. 어디서부터 읽는가

### 크레이트의 순서

크레이트(crate)는 러스트의 컴파일 단위다. 라이브러리 하나나 실행 파일 하나가 크레이트 하나다. 이 레포는 크레이트 여럿을 한 워크스페이스(workspace)로 묶는다(루트의 `Cargo.toml`).

| 순서 | 크레이트 | 하는 일 | 기대는 것 |
|---|---|---|---|
| 1 | `crates/sim` | 타입, 규칙, 한 틱 진행, 정규 인코딩, 해시, 난수. `no_std` | `sha2` |
| 2 | `crates/data` | `data/`의 YAML을 읽고 검증해 `sim::World`를 만든다 | `sim`, `serde`, `serde-saphyr`, `thiserror` |

의존은 한 방향이다: `data`가 `sim`을 쓰고, `sim`은 `data`를 모른다. Cargo가 거꾸로 된 의존을 막는다.

### `sim` 안의 순서

각 크레이트의 맨 위 문서 주석(`src/lib.rs`의 `//!`)에 읽는 순서가 있다. `sim`은 이렇다.

1. `src/lib.rs`: 크레이트 소개, 모듈 목록, 밖에 내보내는 이름들.
2. `src/id.rs`: 번호의 타입. 새 타입과 `Option`이 처음 나온다.
3. `src/world.rs`, `src/state.rs`: 정적 데이터와 동적 상태. 구조체와 `derive`.
4. `src/command.rs`: 명령과 거부 사유. 데이터가 딸린 `enum`.
5. `src/engine.rs`: `Engine::step`이 틱의 단계를 차례로 부른다. 여기서 아래로 내려간다.
6. 틱의 단계: `src/movement.rs` → `src/supply.rs` → `src/combat.rs` → `src/recovery.rs`. 함께 쓰는 것은 `src/occupancy.rs`, `src/retreat.rs`, `src/path.rs`, `src/rng.rs`.
7. `src/codec.rs`: 정규 인코딩, 상태 해시, 데이터 해시.
8. `src/testkit.rs`와 `src/testkit/reference.rs`: 테스트용 격자 세계, 명령 스크립트, Go 엔진의 기준 자료와 대조하는 도구.
9. `tests/rules.rs`: 규칙을 하나씩 확인하는 테스트. 규칙이 실제로 어떻게 움직이는지 보기 좋다.

### `data` 안의 순서

1. `src/lib.rs`: `load`와 `load_rules`, 파일 하나를 읽는 `read_yaml`.
2. `src/files.rs`: YAML 파일의 모양. serde의 `derive`.
3. `src/keys.rs`: 문자열 키에 번호를 붙인다. `BTreeMap`.
4. `src/rules.rs` → `src/map.rs` → `src/scenario.rs`: 검증하며 `World`를 채운다.
5. `src/error.rs`: 오류 `enum`과 `thiserror`.
6. `tests/loader.rs`: 받아야 할 것과 거부해야 할 것.

## 2. 이 코드에 나오는 러스트 개념

처음 나오는 곳을 적었다. 처음 나오는 곳의 주석에 짧은 설명이 있다. 더 자세한 것은 [The Rust Programming Language](https://doc.rust-lang.org/book/)(줄여서 "책")의 해당 장을 본다.

| 개념 | 한 줄 설명 | 처음 나오는 곳 | 책 |
|---|---|---|---|
| 소유(ownership) | 값마다 주인이 하나다. 주인이 사라지면 값도 사라진다 | `engine.rs`의 `Engine::new(world: World)`: 엔진이 세계를 가진다 | 4장 |
| 빌림(borrow) | `&T`는 읽기만, `&mut T`는 고치기. 고치는 빌림은 한 번에 하나뿐 | `engine.rs`의 `step(&mut self, state: &mut State, commands: &[Command])` | 4장 |
| 필드를 나눠 빌리기 | 구조체 전체는 두 번 빌릴 수 없어도 서로 다른 필드는 된다 | `movement.rs`의 `let State { provinces, divisions, .. } = state;` | 4장 |
| 인덱스로 가리키기 | 참조를 모아 두면 나중에 고칠 수 없어서, 칸 번호를 모은다 | `combat.rs`의 맨 위 주석 | 8장 |
| `Option<T>` | "있거나 없다". `None`이 Go의 `-1`, `0`, `HasCapital` 같은 표시를 대신한다 | `id.rs`의 `FactionId::new`, `world.rs`의 `Faction::capital` | 6장 |
| `Result<T, E>`와 `?` | 성공 또는 오류. `?`는 오류면 바로 돌려준다 | `codec.rs`의 `Decoder`, `data/src/lib.rs`의 `load` | 9장 |
| `enum`과 `match` | 종류마다 다른 데이터를 담는 타입. `match`가 모든 종류를 다루지 않으면 컴파일되지 않는다 | `command.rs`의 `Order`, `engine.rs`의 `check` | 6장 |
| `let … else` | 패턴이 맞지 않으면 `else`에서 빠져나간다 | `movement.rs`의 `let Some(mut next) = … else { continue; }` | 6장(6.3절) |
| 새 타입(newtype) | 정수 하나를 감싼 구조체. 프로빈스 번호와 사단 번호를 섞어 쓰면 컴파일되지 않는다 | `id.rs` | 20장 |
| `NonZeroU8` | 0이 될 수 없는 정수. `Option`이 0을 `None`의 표시로 쓸 수 있어 크기가 늘지 않는다 | `id.rs`의 `FactionId` | 표준 라이브러리 문서 |
| 구조체와 `impl` | 데이터와 그 데이터의 메서드 | `state.rs`의 `Division`, `impl Division` | 5장 |
| 트레이트와 `derive` | 트레이트는 타입이 할 수 있는 일의 목록. `derive`는 흔한 트레이트를 자동으로 구현한다 | `world.rs`의 `#[derive(Debug, Clone, PartialEq, Eq)]` | 10장 |
| 트레이트를 손으로 구현 | `Display`로 값을 글로 쓰는 법을 정한다 | `codec.rs`의 `impl fmt::Display for Hash` | 10장 |
| 트레이트 경계(trait bound) | 제네릭 타입이 갖춰야 할 트레이트 | `data/src/lib.rs`의 `read_yaml<T: DeserializeOwned>` | 10장 |
| 반복자(iterator) | `iter`, `map`, `filter`, `zip`, `collect`, `min` | `retreat.rs`의 `target`, `engine.rs`의 `initial_state` | 13장 |
| 클로저(closure) | 주변 값을 잡는 이름 없는 함수 | `supply.rs`의 `let ours = \|p\| …` | 13장 |
| 수명(lifetime) `'a` | 빌린 값이 얼마나 오래 사는지의 표시. 이 레포는 될 수 있으면 쓰지 않는다 | `codec.rs`의 `Decoder<'a>`(바이트열을 빌려 읽는다) | 10장 |
| 모듈과 공개 범위 | `mod`(크레이트 안에서만), `pub mod`(밖에도), `pub(crate)`(크레이트 안에서만 쓰는 항목) | `lib.rs`의 모듈 목록 | 7장 |
| 크레이트와 워크스페이스 | 여러 크레이트가 한 `Cargo.lock`과 한 `target/`을 나눠 쓴다 | 루트의 `Cargo.toml` | 14장 |
| 기능(feature) | 켤 때만 컴파일되는 코드 | `sim/Cargo.toml`의 `testkit`, `lib.rs`의 `#[cfg(feature = "testkit")]` | Cargo 책 |
| `no_std`와 `alloc` | 표준 라이브러리 가운데 운영체제에 기대는 부분을 빼고 쓴다 | `sim/src/lib.rs`의 `#![no_std]`, `extern crate alloc;` | [임베디드 책](https://docs.rust-embedded.org/book/intro/no-std.html) |
| `VecDeque`, `BinaryHeap`, `BTreeMap` | 양쪽 끝 큐, 우선순위 큐, 정렬된 맵 | `state.rs`의 `path`, `path.rs`의 `queue`, `data/src/keys.rs` | 8장, 표준 라이브러리 문서 |
| 넘침 검사와 `wrapping_*` | 보통의 `+`, `*`는 넘치면 멈춘다. 감기는 것이 뜻인 곳은 `wrapping_add`, `wrapping_mul` | `rng.rs` | 3장 |
| `From`, `TryFrom` | 잃지 않는 변환은 `i64::from(x)`, 잃을 수 있는 변환은 `i32::try_from(x)` | `recovery.rs`, `id.rs` | 표준 라이브러리 문서 |
| serde의 `Deserialize` | `derive`로 파일을 구조체로 읽는다 | `data/src/files.rs` | [serde.rs](https://serde.rs/) |
| `thiserror` | 오류 `enum`에 `Error`와 `Display`를 만들어 준다 | `data/src/error.rs` | [docs.rs/thiserror](https://docs.rs/thiserror) |
| 단위 테스트와 통합 테스트 | 파일 안의 `#[cfg(test)] mod tests`, 그리고 크레이트 밖에서 공개 API만 쓰는 `tests/` | `rng.rs`의 끝, `sim/tests/rules.rs` | 11장 |
| 비동기와 태스크 | 아직 없다. R3의 서버 크레이트에서 나온다 | | 17장 |

## 3. 이 레포의 약속

### Go에서 하던 것, 러스트에서 하는 것

[rust-plan.md §4.1](rust-plan.md)의 표가 기준이다. 실제 코드에서는 이렇게 나타난다.

| Go | 러스트 | 예 |
|---|---|---|
| `(값, err)`, `if err != nil` | `Result`와 `?`, 크레이트마다 오류 `enum` | `data::LoadError`, `sim::DecodeError` |
| `-1`, `0`, `HasCapital bool`로 "없음" | `Option` | `Option<FactionId>`, `Faction::capital: Option<ProvinceId>`, `Edge::river: Option<River>` |
| `Kind` 필드와 종류마다 쓰는 필드 | 데이터가 딸린 `enum` | `Order::Move { division, destination }` |
| 모두 그냥 정수인 번호 | 새 타입 | `ProvinceId`, `DivisionId`, `FactionId`, … |
| 포인터를 넘겨 여기저기서 고침 | `World`는 엔진이 가지고 읽기만, `State`는 `step`이 `&mut`로 | `Engine::step(&mut self, state: &mut State, …)` |
| reflection으로 "빠뜨린 필드" 테스트 | 구조체를 `..` 없이 풀어 쓴다. 필드를 더하면 컴파일되지 않는다 | `codec.rs`의 `State::encode`, `World::data_hash` |
| 소스를 AST로 읽어 금지한 것을 찾음 | `no_std` + clippy 설정 + 짧은 글자 검사 | `sim/src/lib.rs`, `Cargo.toml`의 린트, `sim/tests/source_rules.rs` |
| 정수가 조용히 감김 | 릴리스에서도 넘침 검사 | `Cargo.toml`의 `[profile.release] overflow-checks = true` |
| `int64(x)` | `i64::from(x)`, `i32::try_from(x)`. `as`는 clippy가 막는다 | 곳곳 |

### 결정론

[tick.md §5](tick.md)의 규칙을 러스트에서 지키는 방법은 [rust-plan.md §4.3](rust-plan.md)에 있다. 요약:

- **정수만.** `f32`, `f64`가 없다. clippy의 `float_arithmetic`이 연산을, `source_rules.rs` 테스트가 글자를 막는다.
- **곱한 뒤 나눈다.** 중간값은 `i64`. 러스트의 정수 나눗셈과 나머지는 Go와 같다(0 쪽으로 버리고, 나머지의 부호는 나뉘는 수를 따른다).
- **순회 순서.** 번호로 인덱싱하는 `Vec`을 쓴다. `HashMap`, `HashSet`은 `sim`에서는 `no_std`라 아예 없고, `data`에서는 `clippy.toml`의 `disallowed-types`가 막는다. 키로 찾아야 하면 `BTreeMap`.
- **시간, 스레드, 파일, 네트워크 금지.** `sim`이 `no_std`라 쓸 수 없다.
- **난수.** `rng.rs`의 키 기반 SplitMix64뿐이다.
- **정렬.** 같은 값끼리의 순서가 결과에 닿는 곳은 키에 번호를 넣는다(예: `retreat.rs`는 `(비용, 프로빈스 번호)`의 최솟값, `path.rs`의 큐는 `(비용, 프로빈스 번호)` 순).

### Go 엔진과 같다는 것

러스트 엔진은 Go 엔진과 같은 판을 낸다. Go로 뽑아 커밋한 기준 자료 `testdata/reference/`(세계 넷 × 실행 셋 = 12판, 1,500틱. 세계는 샘플 시나리오, 생성 맵, 보병뿐인 격자, 폭이 20·50·10인 유닛이 섞인 격자)를 틱마다 대조한다: 상태 해시, 거부한 명령, 소멸한 사단, 세계의 데이터 해시. 어긋나면 처음 어긋난 틱을 알려 준다. 대조하는 테스트는 `sim/tests/determinism.rs`(격자)와 `data/tests/scenarios.rs`(샘플 시나리오, 생성 맵)에 있다.

### 오류를 다루는 방식

- **라이브러리 크레이트는 오류 `enum`을 돌려준다.** `sim::DecodeError`는 `no_std`라 `Display`를 손으로 구현하고, `data::LoadError`는 `thiserror`로 만든다.
- **`unwrap`은 테스트에서만.** 그 밖에서는 `?`로 넘기거나, 깨질 수 없는 불변식이면 `expect("이유")`에 이유를 적는다. 예: `id.rs`의 `expect("진영은 200개까지: 로더가 제한한다")`.
- **오류 문구는 영어**이고, 데이터 로더의 문구는 Go 로더와 같다. 주석은 한국어다.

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
make test-rust                     # CI의 rust 작업과 같게 한 번에: 형식, 린트, 테스트, 문서, wasm32 빌드
cargo build -p sim --target wasm32-unknown-unknown       # sim이 브라우저용으로도 빌드되는지
```

기준 자료를 다시 뽑는 것은 Go가 있는 동안만 된다(규칙을 일부러 바꾸는 날에는 러스트 엔진으로 뽑는다, [rust-plan.md §6](rust-plan.md)). 대조 테스트가 `data hash …, want …`로 실패하면 엔진이 아니라 세계가 바뀐 것이다: 맵 생성기로 `generated` 맵을 다시 만들었거나 `data/`를 고쳤다. 일부러 바꾼 것이면 아래 명령으로 다시 뽑아 함께 커밋한다(실패 메시지에도 같은 명령이 나온다).

```sh
cd server && SANDTABLE_REFERENCE_DIR=$PWD/../testdata/reference go test -count=1 ./internal/sim -run TestWriteReference
```

## 5. 벤치: Go와 러스트

같은 세계, 같은 준비(시드 42, 스크립트 7로 200틱을 돌린 뒤, 틱마다 사단의 5‰에 새 명령)로 잰 틱 하나의 시간이다. 명령을 만드는 시간은 빼고 `step`만 잰다. 재는 구간은 양쪽 모두 201~400틱이다: Go는 `make bench`의 `-benchtime 200x`, 러스트는 200번마다 준비된 상태로 되돌린다(`crates/sim/benches/step.rs`의 주석). 해시와 스냅샷은 1만 칸 격자를 100틱 돌린 상태(사단 5,000개)에서 잰다.

측정: 2026-12-09, 이 개발 머신(WSL2, 8코어), Go 1.26.5, 러스트 1.100.1 릴리스 빌드(넘침 검사 켬). Go와 러스트를 번갈아 세 번 재고, WSL CPU 상한이 걸리지 않은 동안의 측정만 남겼다. 같은 머신의 다른 프로세스 때문에 값이 흔들리므로 자릿수와 비율을 본다.

| 항목 | Go | 러스트 | 러스트 ÷ Go |
|---|---|---|---|
| 틱: 샘플 시나리오(16칸, 사단 6) | 3.5µs (2.5~3.6) | 0.36µs (0.33~0.38) | 약 0.1 |
| 틱: 격자 1천 칸(사단 500) | 310µs (281~455) | 154µs (142~197) | 약 0.5 |
| 틱: 격자 1만 칸(사단 5,000) | 22.4ms (16.5~96) | 17.7ms (14.3~19.4) | 약 0.8 |
| 틱: 생성 맵(1,326칸, 사단 60) | 같은 것이 없다¹ | 60µs (45~64) | |
| 해시(상태 8.4MB) | 12.6ms (7.8~16.2) | 2.1ms (2.0~2.8) | 약 0.16 |
| 스냅샷 인코딩(버퍼 재사용) | 0.84ms (0.83~1.28) | 1.16ms (1.02~1.16) | 약 1.4² |
| 뷰의 델타 | R2에서 | R2에서 | |

값은 세 번의 중앙값이고 괄호는 가장 작은 값과 큰 값이다.

1. Go의 `BenchmarkTickOnGeneratedMap`은 틱에 두 진영의 뷰 계산까지 더해 잰다(0.23~0.26ms). 뷰가 생기는 R2에서 같은 것을 만든다.
2. **스냅샷은 러스트가 느려 보이지만 잡음 범위 안이다.** 세 번의 범위가 겹치고(Go 0.83~1.28ms, 러스트 1.02~1.16ms), 따로 잰 한 번은 러스트 0.74ms였다. 원인을 찾으려 다시 재는 동안 WSL CPU 상한이 거듭 걸려 차이를 가릴 만한 측정을 얻지 못했다. 바이트의 대부분은 사단의 경로이고, 러스트는 경로를 `VecDeque`(양쪽 끝 큐)로 들고 있어 두 조각을 오가는 반복자로 쓴다. 차이가 있다면 이것이 첫 후보다. 조용한 머신에서 다시 재서 확실히 느리면 `as_slices()`로 두 조각을 따로 쓰게 고친다. 지금은 계획 §4.4(벤치가 느리다고 한 곳만 고친다)에 따라 그대로 둔다.

뷰의 델타(Go의 `BenchmarkDelta`)는 뷰 크레이트가 생기는 R2에서 더한다.
