//! 문자열 키에 번호를 붙인다(state.md §2).
//!
//! 데이터 파일은 프로빈스, 지형, 진영 따위를 문자열 키(`p03`, `hills`)로 가리킨다.
//! 시뮬레이션은 정수 번호를 쓴다. 번호는 키의 사전순으로 0부터 붙인다. 그래서 파일 안의
//! 순서를 바꿔도 번호가 같다.

use std::collections::BTreeMap;

use crate::LoadError;

/// 키 → 번호(0부터, 키의 사전순).
///
/// `BTreeMap`은 키를 정렬해 담는 맵이다. 이 크레이트는 결정론을 지키는 크레이트라
/// 순회 순서가 정해지지 않는 `HashMap`을 쓰지 않는다(docs/rust-plan.md §4.3).
pub(crate) struct Keys(BTreeMap<String, usize>);

impl Keys {
    /// 키들에 번호를 붙인다. 빈 키나 겹치는 키, 줄바꿈 같은 제어 문자가 든 키는 오류다. `kind`는 오류 문구에 쓴다.
    ///
    /// 키는 이름표다. 서버는 진영의 키를 한 줄에 하나씩 적어 두므로, 줄바꿈이 들면 다시 읽을 때 다른 진영이 된다.
    pub(crate) fn new(kind: &str, mut keys: Vec<&str>) -> Result<Self, LoadError> {
        keys.sort_unstable();
        let mut map = BTreeMap::new();
        for (index, key) in keys.into_iter().enumerate() {
            if key.is_empty() {
                return Err(LoadError::invalid(format!("{kind}: empty id")));
            }
            if key.contains(char::is_control) {
                return Err(LoadError::invalid(format!(
                    "{kind}: id {key:?} has a line break or another control character"
                )));
            }
            if map.insert(key.to_string(), index).is_some() {
                return Err(LoadError::invalid(format!("{kind}: duplicate id {key:?}")));
            }
        }
        Ok(Self(map))
    }

    /// 키의 번호. 없는 키면 `None`이다.
    pub(crate) fn get(&self, key: &str) -> Option<usize> {
        self.0.get(key).copied()
    }

    /// 키의 수.
    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_follow_key_order_not_file_order() {
        let keys = Keys::new("x", vec!["b", "c", "a"]).unwrap();
        assert_eq!(
            (keys.get("a"), keys.get("b"), keys.get("c")),
            (Some(0), Some(1), Some(2))
        );
        assert_eq!(keys.get("d"), None);
    }

    #[test]
    fn empty_and_duplicate_keys_are_refused() {
        assert!(Keys::new("x", vec!["a", ""]).is_err());
        let err = Keys::new("province", vec!["a", "a"]).err().unwrap();
        assert_eq!(err.to_string(), r#"province: duplicate id "a""#);
    }

    #[test]
    fn keys_of_more_than_one_line_are_refused() {
        for odd in ["a\nb", "a\r", "\n", "a\tb", "a\u{85}b"] {
            assert!(Keys::new("faction", vec!["a", odd]).is_err(), "{odd:?}");
        }
        assert!(Keys::new("faction", vec!["west-2", "서쪽 나라"]).is_ok());
    }
}
