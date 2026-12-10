//! CLI 실패를 나누고(한도·일시적·그 밖), 공급자별 상태(한도에 걸린 시각, 마지막 오류)를 기억한다.
//!
//! - 일시적 실패(응답 없음, 결과 없이 끝남, 서버 과부하·연결 오류)는 같은 CLI로 다시 해 본다.
//! - 한도 실패는 다시 해도 소용없으니 라우터가 다른 모델로 넘기고, 초기화 시각까지 그 모델을 피한다.

use domain::sys::now_secs;
use std::{collections::VecDeque, sync::Mutex, time::Duration};

use domain::status::{CliCall, ProviderStatus};

use crate::meter::Quota;
use domain::sys::lock;

/// 기억해 두는 최근 실행 수.
const RECENT_CALLS: usize = 30;

/// 초기화 시각을 모를 때 한도에 걸린 모델을 피하는 시간.
const DEFAULT_LIMIT_PAUSE: Duration = Duration::from_secs(30 * 60);
/// 로그인·인증 오류가 난 모델을 피하는 시간. 사용자가 다시 로그인할 때까지 매번 실패하지 않게 한다.
const AUTH_PAUSE: Duration = Duration::from_secs(10 * 60);
/// 재시도까지 다 실패한 모델을 피하는 시간(크래시·응답 없음이 이어질 때).
const BROKEN_PAUSE: Duration = Duration::from_secs(2 * 60);

/// 턴 실행 정책. 환경 변수로 바꾼다.
#[derive(Debug, Clone)]
pub struct RetryPolicy {
    /// CLI가 이만큼 아무 출력도 없으면 멈춘 것으로 보고 끈다.
    pub idle_timeout: Duration,
    /// 일시적 실패 뒤 다시 해 볼 횟수.
    pub retries: u32,
    /// 다시 하기 전 기다림. 시도마다 이만큼씩 늘린다.
    pub backoff: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            // 내장 Bash 도구는 최대 10분 동안 출력 없이 돌 수 있다.
            idle_timeout: Duration::from_secs(15 * 60),
            retries: 1,
            backoff: Duration::from_secs(3),
        }
    }
}

impl RetryPolicy {
    /// - `AGENT_CLI_IDLE_TIMEOUT_SECS`: 출력 없이 기다리는 최대 초 (기본 900)
    /// - `AGENT_CLI_RETRIES`: 일시적 실패 뒤 다시 해 볼 횟수 (기본 1)
    pub fn from_env() -> Self {
        let number = |name: &str| {
            std::env::var(name)
                .ok()
                .and_then(|value| value.trim().parse::<u64>().ok())
        };
        let mut policy = Self::default();
        if let Some(secs) = number("AGENT_CLI_IDLE_TIMEOUT_SECS").filter(|secs| *secs > 0) {
            policy.idle_timeout = Duration::from_secs(secs);
        }
        if let Some(retries) = number("AGENT_CLI_RETRIES") {
            policy.retries = u32::try_from(retries).unwrap_or(u32::MAX);
        }
        policy
    }
}

/// CLI 실행 한 번의 실패.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// 사용량 한도. 초기화 시각(Unix 초)을 알면 함께.
    Limit {
        message: String,
        resets_at: Option<u64>,
    },
    /// 다시 하면 될 수 있는 실패.
    Transient(String),
    /// 다시 해도 같을 실패(실행 파일 없음, 인증, 잘못된 요청 등).
    Fatal(String),
}

impl Failure {
    /// 상태 화면에 쓰는 이름.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Limit { .. } => "limit",
            Self::Transient(_) => "transient",
            Self::Fatal(_) => "fatal",
        }
    }

    pub fn message(&self) -> &str {
        match self {
            Self::Limit { message, .. } | Self::Transient(message) | Self::Fatal(message) => {
                message
            }
        }
    }

    /// CLI가 낸 오류 글로 실패 종류를 짐작한다. `quota`는 이번 실행에서 받은 계정 한도.
    pub fn from_text(message: String, quota: Option<&Quota>) -> Self {
        let lower = message.to_lowercase();
        let quota_reached = quota.is_some_and(|quota| quota.limit_reached.is_some());
        if quota_reached || LIMIT_WORDS.iter().any(|word| lower.contains(word)) {
            let resets_at = reset_in_text(&message).or_else(|| quota.and_then(quota_reset));
            return Self::Limit { message, resets_at };
        }
        if TRANSIENT_WORDS.iter().any(|word| lower.contains(word)) {
            return Self::Transient(message);
        }
        Self::Fatal(message)
    }
}

/// 사용량 한도를 뜻하는 말(소문자).
const LIMIT_WORDS: &[&str] = &[
    "usage limit",
    "rate limit",
    "rate_limit",
    "hit your limit",
    "limit reached",
    "limit exceeded",
    "quota",
    "resource_exhausted",
    "resource exhausted",
    "too many requests",
    "429",
];

/// 일시적 오류를 뜻하는 말(소문자).
const TRANSIENT_WORDS: &[&str] = &[
    "overloaded",
    "internal server error",
    "bad gateway",
    "service unavailable",
    "gateway timeout",
    "api error: 5",
    "status 5",
    "connection",
    "econnreset",
    "econnrefused",
    "etimedout",
    "timed out",
    "timeout",
    "network",
    "socket hang up",
    "fetch failed",
    "temporarily unavailable",
    "unavailable",
];

/// 로그인·인증 문제를 뜻하는 말(소문자).
const AUTH_WORDS: &[&str] = &[
    "not logged in",
    "please run /login",
    "please log in",
    "login required",
    "invalid api key",
    "authentication",
    "unauthenticated",
    "unauthorized",
    "401",
    "oauth token",
    "token has expired",
    "credentials",
    "executable not found",
    "program not found",
];

/// `Claude AI usage limit reached|1767225600`처럼 `|` 뒤에 붙은 초기화 시각.
fn reset_in_text(message: &str) -> Option<u64> {
    let (_, rest) = message.rsplit_once('|')?;
    let digits: String = rest
        .trim()
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok().filter(|at| *at > 1_000_000_000)
}

/// 다 쓴 창의 초기화 시각. 여럿이면 늦은 쪽.
fn quota_reset(quota: &Quota) -> Option<u64> {
    [&quota.primary, &quota.secondary]
        .into_iter()
        .flatten()
        .filter(|window| window.used_percent >= 100.0)
        .filter_map(|window| window.resets_at)
        .max()
        .or_else(|| {
            [&quota.primary, &quota.secondary]
                .into_iter()
                .flatten()
                .filter_map(|window| window.resets_at)
                .max()
        })
}

fn is_auth_text(message: &str) -> bool {
    let lower = message.to_lowercase();
    AUTH_WORDS.iter().any(|word| lower.contains(word))
}

/// 공급자 하나의 최근 상태.
#[derive(Debug, Default)]
pub struct Health {
    state: Mutex<HealthState>,
}

#[derive(Debug, Default, Clone)]
struct HealthState {
    /// 이 시각(Unix 초)까지 한도에 걸려 있다.
    limited_until: Option<u64>,
    /// 한도는 아니지만 이 시각까지 실패가 이어질 것 같아 피한다(인증 오류, 재시도 끝난 크래시).
    benched_until: Option<u64>,
    calls: u32,
    failures: u32,
    /// 끝까지 간 실행의 응답 시간 합과 수.
    completed_ms: u64,
    completed: u32,
    last_error: Option<(u64, String)>,
    recent: VecDeque<CliCall>,
    version: Option<String>,
    warning: Option<String>,
}

impl Health {
    /// 한도에 걸렸으면 풀리는 시각(Unix 초).
    pub fn limited_until(&self) -> Option<u64> {
        lock(&self.state)
            .limited_until
            .filter(|until| *until > now_secs())
    }

    pub fn is_limited(&self) -> bool {
        self.limited_until().is_some()
    }

    /// 한도에 걸렸거나 실패가 이어져 잠시 피하는 중이면 참. 라우터가 다른 모델로 먼저 보낼 때 쓴다.
    pub fn is_unavailable(&self) -> bool {
        let state = lock(&self.state);
        [state.limited_until, state.benched_until]
            .into_iter()
            .flatten()
            .any(|until| until > now_secs())
    }

    /// CLI 실행 한 번을 기록한다.
    pub(crate) fn record_call(&self, call: CliCall) {
        let mut state = lock(&self.state);
        state.calls += 1;
        match call.outcome.as_str() {
            "completed" => {
                state.completed += 1;
                state.completed_ms += call.duration_ms;
            }
            "cancelled" => {}
            _ => {
                state.failures += 1;
                if let Some(error) = &call.error {
                    state.last_error = Some((call.at_ms + call.duration_ms, error.clone()));
                }
            }
        }
        state.recent.push_front(call);
        state.recent.truncate(RECENT_CALLS);
    }

    /// 시작할 때 확인한 CLI 버전과 문제.
    pub fn set_check(&self, version: Option<String>, warning: Option<String>) {
        let mut state = lock(&self.state);
        state.version = version;
        state.warning = warning;
    }

    /// 실행 중에 알게 된 문제(출력 형식이 바뀜 등).
    pub(crate) fn set_warning(&self, warning: String) {
        lock(&self.state).warning = Some(warning);
    }

    pub fn status(&self, provider: &str, model: &str) -> ProviderStatus {
        let limited_until = self.limited_until();
        let state = lock(&self.state).clone();
        ProviderStatus {
            provider: provider.to_owned(),
            model: model.to_owned(),
            limited_until,
            calls: state.calls,
            failures: state.failures,
            avg_ms: (state.completed > 0).then(|| state.completed_ms / u64::from(state.completed)),
            last_error_at: state.last_error.as_ref().map(|(at, _)| *at),
            last_error: state.last_error.map(|(_, error)| error),
            version: state.version,
            warning: state.warning,
            recent: state.recent.into_iter().collect(),
        }
    }

    pub(crate) fn record_success(&self) {
        let mut state = lock(&self.state);
        state.limited_until = None;
        state.benched_until = None;
    }

    pub(crate) fn record_failure(&self, failure: &Failure) {
        if let Failure::Limit { resets_at, .. } = failure {
            let fallback = now_secs() + DEFAULT_LIMIT_PAUSE.as_secs();
            let until = resets_at.filter(|at| *at > now_secs()).unwrap_or(fallback);
            lock(&self.state).limited_until = Some(until);
            return;
        }
        let pause = match failure {
            Failure::Fatal(message) if is_auth_text(message) => AUTH_PAUSE,
            Failure::Transient(_) => BROKEN_PAUSE,
            _ => return,
        };
        lock(&self.state).benched_until = Some(now_secs() + pause.as_secs());
    }
}

#[cfg(test)]
mod tests {
    use domain::usage::UsageWindow;

    use super::*;

    #[test]
    fn sorts_failures_by_their_text() {
        assert_eq!(
            Failure::from_text("Claude AI usage limit reached|1900000000".into(), None),
            Failure::Limit {
                message: "Claude AI usage limit reached|1900000000".into(),
                resets_at: Some(1_900_000_000)
            }
        );
        assert!(matches!(
            Failure::from_text("RESOURCE_EXHAUSTED: Quota exceeded".into(), None),
            Failure::Limit { .. }
        ));
        assert!(matches!(
            Failure::from_text("API Error: 529 Overloaded".into(), None),
            Failure::Transient(_)
        ));
        assert!(matches!(
            Failure::from_text("Invalid API key".into(), None),
            Failure::Fatal(_)
        ));
    }

    #[test]
    fn a_rejected_quota_is_a_limit_until_its_reset() {
        let quota = Quota {
            primary: Some(UsageWindow {
                used_percent: 100.0,
                window_minutes: Some(300),
                resets_at: Some(now_secs() + 600),
            }),
            limit_reached: Some("rejected".into()),
            ..Quota::default()
        };
        let failure = Failure::from_text("boom".into(), Some(&quota));
        assert!(matches!(
            failure,
            Failure::Limit {
                resets_at: Some(_),
                ..
            }
        ));

        let health = Health::default();
        health.record_failure(&failure);
        assert!(health.is_limited());
        health.record_success();
        assert!(!health.is_limited());

        health.record_failure(&Failure::Transient("x".into()));
        assert!(!health.is_limited());
    }

    #[test]
    fn auth_and_exhausted_retries_bench_the_model_until_it_succeeds() {
        let health = Health::default();
        health.record_failure(&Failure::Fatal("bad request".into()));
        assert!(!health.is_unavailable());
        health.record_failure(&Failure::Fatal("Not logged in · Please run /login".into()));
        assert!(health.is_unavailable());
        assert!(!health.is_limited());
        health.record_success();
        assert!(!health.is_unavailable());
        health.record_failure(&Failure::Transient("CLI가 결과 없이 끝났습니다".into()));
        assert!(health.is_unavailable());
    }
}
