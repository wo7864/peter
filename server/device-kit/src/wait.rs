//! 화면에 글이 나타나거나 사라지기를 기다리는 반복. 글 찾는 방법과 결과 문구는 호출한 쪽이 정한다.

use std::{
    future::Future,
    time::{Duration, Instant},
};

/// 기본 대기 시간(밀리초).
pub const DEFAULT_WAIT_MS: u64 = 10_000;
/// 대기 시간 상한(밀리초).
pub const MAX_WAIT_MS: u64 = 30_000;

pub struct WaitSpec {
    /// `true`면 사라지기를, 아니면 나타나기를 기다린다.
    pub gone: bool,
    pub timeout: Duration,
    /// 화면을 다시 읽는 간격.
    pub poll: Duration,
}

impl WaitSpec {
    /// 사용자가 준 `timeout_ms`를 상한 안으로 맞춘다.
    pub fn new(gone: bool, timeout_ms: Option<u64>, poll: Duration) -> Self {
        Self {
            gone,
            timeout: Duration::from_millis(timeout_ms.unwrap_or(DEFAULT_WAIT_MS).min(MAX_WAIT_MS)),
            poll,
        }
    }
}

/// 한 번 읽은 결과.
pub enum Read<M> {
    /// 화면을 읽었고 `text`와 일치하는 것들이다(없으면 빈 목록).
    Matches(Vec<M>),
    /// 화면을 읽지 못했다.
    Failed(String),
}

pub enum Waited<M> {
    /// 기다리던 글이 나타났다.
    Appeared { seconds: f32, matches: Vec<M> },
    /// 기다리던 글이 사라졌다.
    Gone { seconds: f32 },
    /// 시간이 다 됐다. `last_error`는 마지막으로 읽지 못했던 이유.
    TimedOut {
        seconds: f32,
        last_error: Option<String>,
    },
}

/// `spec`이 끝날 때까지 `read`를 되풀이한다.
pub async fn wait_for<M, F, Fut>(spec: &WaitSpec, mut read: F) -> Waited<M>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Read<M>>,
{
    let started = Instant::now();
    loop {
        let last_error = match read().await {
            Read::Matches(matches) => {
                let seconds = started.elapsed().as_secs_f32();
                if spec.gone && matches.is_empty() {
                    return Waited::Gone { seconds };
                }
                if !spec.gone && !matches.is_empty() {
                    return Waited::Appeared { seconds, matches };
                }
                None
            }
            Read::Failed(error) => Some(error),
        };
        if started.elapsed() >= spec.timeout {
            return Waited::TimedOut {
                seconds: spec.timeout.as_secs_f32(),
                last_error,
            };
        }
        tokio::time::sleep(spec.poll).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(gone: bool, timeout_ms: u64) -> WaitSpec {
        WaitSpec {
            gone,
            timeout: Duration::from_millis(timeout_ms),
            poll: Duration::from_millis(5),
        }
    }

    #[tokio::test]
    async fn returns_when_the_text_appears() {
        let mut calls = 0;
        let waited = wait_for(&spec(false, 1_000), || {
            calls += 1;
            let found = calls >= 3;
            async move { Read::Matches(if found { vec!["hit"] } else { vec![] }) }
        })
        .await;
        assert!(matches!(waited, Waited::Appeared { matches, .. } if matches == ["hit"]));
    }

    #[tokio::test]
    async fn returns_when_the_text_is_gone() {
        let waited = wait_for(&spec(true, 1_000), || async {
            Read::Matches(Vec::<u8>::new())
        })
        .await;
        assert!(matches!(waited, Waited::Gone { .. }));
    }

    #[tokio::test]
    async fn times_out_with_the_last_read_error() {
        let waited = wait_for(&spec(false, 20), || async {
            Read::<u8>::Failed("no page".into())
        })
        .await;
        assert!(matches!(waited, Waited::TimedOut { last_error: Some(e), .. } if e == "no page"));
    }
}
