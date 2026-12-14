//! 공급자 하나의 사용량: 서버 실행 중 누적한 토큰·비용과, 계정 한도(알 수 있을 때).

use domain::sys::{lock, now_millis};
use std::sync::Mutex;

use domain::usage::{AccountUsage, TokenTally, UsageWindow};

/// 턴 하나가 쓴 양.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TurnUsage {
    /// 입력 토큰. Claude는 캐시에 쓴 몫을 포함한다(`cache_write_tokens`).
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    /// `input_tokens` 가운데 캐시에 새로 쓴 몫. 알려 주지 않는 CLI는 0.
    pub cache_write_tokens: u64,
    pub cost_usd: Option<f64>,
    /// 마지막 모델 호출이 읽은 맥락 크기(토큰). 알 수 없으면 0.
    pub context_tokens: u64,
}

pub struct Meter {
    provider: &'static str,
    model: String,
    tally: Mutex<TokenTally>,
    quota: Mutex<Quota>,
}

/// 계정 한도. CLI가 알려 준 마지막 값.
#[derive(Debug, Clone, Default)]
pub struct Quota {
    pub plan: Option<String>,
    pub primary: Option<UsageWindow>,
    pub secondary: Option<UsageWindow>,
    pub limit_reached: Option<String>,
}

impl Meter {
    pub fn new(provider: &'static str, model: String) -> Self {
        Self {
            provider,
            model,
            tally: Mutex::default(),
            quota: Mutex::default(),
        }
    }

    pub fn record(&self, usage: &TurnUsage) {
        let mut tally = lock(&self.tally);
        tally.turns += 1;
        tally.input_tokens += usage.input_tokens;
        tally.output_tokens += usage.output_tokens;
        tally.cache_read_tokens += usage.cache_read_tokens;
        if let Some(cost) = usage.cost_usd {
            tally.cost_usd = Some(tally.cost_usd.unwrap_or(0.0) + cost);
        }
    }

    pub fn set_quota(&self, quota: Quota) {
        *lock(&self.quota) = quota;
    }

    pub fn snapshot(&self) -> AccountUsage {
        self.snapshot_at(now_millis() / 1000)
    }

    /// 초기화 시각이 지난 창은 더는 맞지 않으니 뺀다(다음 턴이 새 값을 알려 줄 때까지).
    /// 남은 창 중 다 쓴 창이 없으면 한도 도달도 지난 일이다.
    fn snapshot_at(&self, now_secs: u64) -> AccountUsage {
        let quota = lock(&self.quota).clone();
        let had_windows = quota.primary.is_some() || quota.secondary.is_some();
        let fresh = |window: Option<UsageWindow>| {
            window.filter(|window| window.resets_at.is_none_or(|at| at > now_secs))
        };
        let primary = fresh(quota.primary);
        let secondary = fresh(quota.secondary);
        let full = [&primary, &secondary]
            .into_iter()
            .flatten()
            .any(|window| window.used_percent >= 100.0);
        AccountUsage {
            provider: Some(self.provider.to_owned()),
            model: Some(self.model.clone()),
            plan: quota.plan,
            primary,
            secondary,
            limit_reached: quota.limit_reached.filter(|_| full || !had_windows),
            tokens: Some(lock(&self.tally).clone()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(used_percent: f64, resets_at: u64) -> Option<UsageWindow> {
        Some(UsageWindow {
            used_percent,
            window_minutes: Some(300),
            resets_at: Some(resets_at),
        })
    }

    #[test]
    fn a_window_past_its_reset_is_dropped_with_the_limit() {
        let meter = Meter::new("claude", "m".into());
        meter.set_quota(Quota {
            plan: None,
            primary: window(100.0, 1_000),
            secondary: window(75.0, 9_000),
            limit_reached: Some("rejected".into()),
        });
        let before = meter.snapshot_at(500);
        assert_eq!(before.primary.map(|w| w.used_percent), Some(100.0));
        assert!(before.limit_reached.is_some());
        let after = meter.snapshot_at(2_000);
        assert!(after.primary.is_none());
        assert_eq!(after.secondary.map(|w| w.used_percent), Some(75.0));
        assert_eq!(after.limit_reached, None);
    }
}
