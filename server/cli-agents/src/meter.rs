//! 공급자 하나의 사용량: 서버 실행 중 누적한 토큰·비용과, 계정 한도(알 수 있을 때).

use std::sync::{Mutex, MutexGuard, PoisonError};

use domain::usage::{AccountUsage, TokenTally, UsageWindow};

/// 턴 하나가 쓴 양.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TurnUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cost_usd: Option<f64>,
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
        let quota = lock(&self.quota).clone();
        AccountUsage {
            provider: Some(self.provider.to_owned()),
            model: Some(self.model.clone()),
            plan: quota.plan,
            primary: quota.primary,
            secondary: quota.secondary,
            limit_reached: quota.limit_reached,
            tokens: Some(lock(&self.tally).clone()),
        }
    }
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
