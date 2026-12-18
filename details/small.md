# 작은 이슈 묶음: 만들 때 쓴 글

> 이 토막을 만든 때의 글입니다. 이름만 적힌 스크린샷은 올리지 않은 것이 있습니다. 뒤의 토막이 바꾼 것이 있으면 [PR #45의 본문](https://github.com/DiPoon/sand-table/pull/45)과 저장소의 `docs/`가 맞습니다. 글 속의 커밋, 포트, 잰 값은 그때의 것입니다.

# PR #45 본문에 넣을 것: 작은 이슈 묶음 (#8, #13, #17, #32, #34, #38)

## 무엇이 달라지나
- **전원이 나가도 방금 만든 로그와 방금 쓴 스냅샷이 사라지지 않는다 (#8).** 로그와 `match.key`를 새로 만든 뒤, 스냅샷의 이름을 바꾼 뒤, 판의 디렉토리를 만들거나 옮긴 뒤에 그 디렉토리도 `fsync`한다. 실패하면 파일의 `fsync`가 실패한 때와 같은 오류다. 윈도우에서는 할 수 없어 건너뛴다(`docs/persistence.md` §3).
- **`no_std` 크레이트에 `extern crate std`를 적으면 검사가 실패한다 (#17).** 그런 크레이트는 소스에서 세며 지금 셋이다: `sim`, `view`, `staff`.
- **제품 방향 (#13, #32).** 늘어난 돌파 단계는 쌓아 둔 장수로 플레이어가 직접 올린다 [결정]. 군단장의 성향을 카드의 것으로 하는 안과 남은 구상을 [제안]으로 적었다.
- 작전의 동작은 바뀌지 않는다. #38과 #34의 장면을 지키는 검사만 더했다.

## 장면마다 지키는 검사
| 장면 | 검사 | 지웠을 때 |
|---|---|---|
| #8 새 로그 | `persist/tests/dir.rs` `a_new_log_syncs_its_directory` | 실패 확인 |
| #8 스냅샷의 이름 | `a_snapshot_syncs_its_directory` | 실패 확인 |
| #8 판의 디렉토리를 만든다 | `a_new_directory_syncs_the_one_it_is_in` | 실패 확인 |
| #8 끝난 판을 옮긴다, 있는 판을 다시 연다, `match.key`를 쓴다 | `server/tests/room.rs` `opening_and_moving_a_match_sync_the_directory_its_name_is_in` | 실패 확인 |
| #17 | `sim/tests/source_rules.rs` `no_std_crates_do_not_bring_std_back`, `what_the_std_check_finds` | 세 크레이트에 줄을 넣어, 그리고 `view`의 `no_std`를 지워 실패 확인 |
| #38의 1 | `staff/tests/engage.rs` `a_rested_division_does_not_push_out_the_one_that_fights`(전부터 있음) | 규칙 둘(하던 공격을 지킨다, 정원에서 먼저 센다)을 따로 지워 실패 확인 |
| #38의 2 | `a_destroying_winner_owns_the_province_before_it_turns_to_the_next_enemy`, `a_destroying_division_finishes_its_step_into_an_empty_province` | 이긴 칸을 차지하는 규칙과 걷던 사단을 지키는 규칙을 각각 지워 실패 확인 |
| #34의 1 | `staff/tests/attack.rs` `a_mainland_clicked_while_another_corps_opens_a_way_is_hit_as_it_stands` | 대상을 줄이거나 한 조각만 따라가게 해 실패 확인 |

## 정해 두고 알리는 것
- 이슈 #8의 글은 로그와 스냅샷만 말하지만, 판의 디렉토리 자체를 만들거나 옮긴 뒤에도 윗디렉토리를 내린다. 그러지 않으면 로그의 이름은 남아도 그것이 든 디렉토리가 사라질 수 있다. 지난번에 내리기 전에 멈췄을 수 있으므로 판을 열 때에도 한 번 내린다.
- 디렉토리를 `fsync`할 수 없는 파일 시스템이면 서버가 시작할 때 멈춘다(윈도우만 건너뛴다). 무엇을 하다 실패했는지와, 기록을 다른 디스크에 두라는 것을 적는다. 이 기계의 ext4, tmpfs, WSL에서 본 윈도우 드라이브에서는 된다.
- 틱에서 도는 길이 아니라 틱 시간은 재지 않았다: 로그와 디렉토리는 판을 열 때, 스냅샷은 별도의 스레드에서 쓴다.
- 맵 생성기에도 디렉토리를 내리는 함수가 따로 있다(`mapgen/src/write.rs`). 범위 밖이라 합치지 않았다.

## 사람이 직접 해 봐야 하는 것
- 없다. 실제로 전원이 나가는 것은 시험하지 못했다(디렉토리를 내리려 하는지와, 실패를 넘기지 않는지만 본다).

## 자체 리뷰
서브에이전트 한 번. 블로커 없음. 권한 것과 사소한 것 여섯 가운데 넷을 고쳤다: 순서를 지키지 못하면서 이름에 순서를 적은 검사, 다시 켤 때 이름을 다시 내리지 않던 것, `.orphaned`로 바꾼 이름, `persistence.md` §5의 빠진 실패.

남긴 것:
- 새 스냅샷의 이름이 디스크에 닿은 뒤에 옛것을 지우는 **순서**와, `.orphaned`의 이름을 내리는 것은 지키는 검사가 없다(권한으로 흉내 내면 목록 읽기도 함께 막힌다).
- `product-direction.md` §4.1의 앞쪽 [결정] "전력이 그 자리에서 오른다"는 사용자의 결정 문구라 두었다. 고친 줄("플레이어가 직접 올린다")과 나란히 읽으면 저절로 오른다고 읽힐 수 있다.
- 이슈 #34의 둘째(사단이 국경 전체로 흩어진다)는 정해지지 않은 동작이라 검사를 더하지 않았다.

스크린샷: 화면을 고치지 않아 없다.
