//! 로더의 오류.

use std::fmt;
use std::io;
use std::path::PathBuf;

/// 데이터를 읽지 못한 이유.
///
/// `thiserror`의 `#[derive(Error)]`가 표준 `Error` 트레이트를, `#[error("…")]`가 오류
/// 문구(`Display`)를 만들어 준다. 문구의 `{reason}`, `{0}`은 필드를 가리킨다.
///
/// 원인(`reason`)은 문구에 담고, `Error::source`로 다시 내보내지 않는다. thiserror는
/// 이름이 `source`인 필드를 원인으로 내보내는데, 그러면 원인의 사슬을 찍는 쪽
/// (anyhow의 `{:#}` 따위)에서 같은 문장이 두 번 나온다. 그래서 필드 이름을 `reason`으로 둔다.
#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    /// 파일을 열거나 읽지 못했다.
    #[error("{}: {reason}", path.display())]
    Read {
        /// 읽으려던 파일.
        path: PathBuf,
        /// 운영체제가 알린 이유.
        reason: io::Error,
    },
    /// YAML이 아니거나, 파일의 모양이 맞지 않는다: 모르는 필드, 빠진 필드, 겹치는 키, 정수 자리의
    /// 소수나 문자열, 원소 수가 틀린 목록.
    #[error("{}: {reason}", path.display())]
    Parse {
        /// 읽으려던 파일.
        path: PathBuf,
        /// YAML 크레이트가 알린 이유. 줄과 열이 들어 있다.
        ///
        /// 오류 값 자체가 커서 `Box`로 힙에 둔다. 그래야 `Result<World, LoadError>`가
        /// 작게 유지된다(clippy의 `result_large_err`).
        reason: Box<serde_saphyr::Error>,
    },
    /// 모양은 맞지만 내용이 틀렸다: 범위 밖의 수치, 없는 참조, 겹치는 키 따위.
    /// 문구는 옛 Go 로더와 같다.
    #[error("{0}")]
    Invalid(String),
}

impl LoadError {
    /// 내용이 틀렸다는 오류를 만든다.
    pub(crate) fn invalid(message: impl fmt::Display) -> Self {
        Self::Invalid(message.to_string())
    }
}

/// 여러 검사의 실패를 모아 한 번에 알린다. 범위 검사처럼 서로 무관한 검사는 첫 실패에서
/// 멈추지 않고 모두 돌려, 데이터를 고치는 사람이 한 번에 다 보게 한다.
#[derive(Default)]
pub(crate) struct Problems(Vec<String>);

impl Problems {
    /// `lo ≤ value ≤ hi`인지 본다.
    pub(crate) fn range(&mut self, name: &str, value: i64, lo: i64, hi: i64) {
        if value < lo || value > hi {
            self.0
                .push(format!("{name} = {value} out of range [{lo}, {hi}]"));
        }
    }

    /// 다른 검사로 적을 수 없는 문제를 더한다.
    pub(crate) fn add(&mut self, problem: String) {
        self.0.push(problem);
    }

    /// 개수가 한도를 넘지 않는지 본다.
    pub(crate) fn at_most(&mut self, what: &str, count: usize, limit: usize) {
        if count > limit {
            self.0
                .push(format!("too many {what}: {count}, at most {limit}"));
        }
    }

    /// 실패가 있었으면 `context: 실패1\n실패2`의 오류로 돌려준다.
    pub(crate) fn finish(self, context: impl fmt::Display) -> Result<(), LoadError> {
        if self.0.is_empty() {
            return Ok(());
        }
        let context = context.to_string();
        let joined = self.0.join("\n");
        if context.is_empty() {
            Err(LoadError::Invalid(joined))
        } else {
            Err(LoadError::Invalid(format!("{context}: {joined}")))
        }
    }
}
