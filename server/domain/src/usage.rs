//! 계정 사용량·한도(예: Codex 플랜 한도). 세션 토큰과 달리 계정 전체에 걸린 값이다.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AccountUsage {
    /// 플랜 이름(예: `plus`, `pro`).
    pub plan: Option<String>,
    /// 주 한도 창.
    pub primary: Option<UsageWindow>,
    /// 보조 한도 창(있을 때만).
    pub secondary: Option<UsageWindow>,
    /// 한도에 도달했을 때 그 종류(예: `rate_limit_reached`).
    pub limit_reached: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct UsageWindow {
    /// 사용률(0~100).
    pub used_percent: f64,
    /// 창 길이(분). 예: 300은 5시간, 10080은 1주.
    pub window_minutes: Option<u32>,
    /// 초기화 시각(Unix 초).
    #[ts(type = "number | null")]
    pub resets_at: Option<u64>,
}

/// 계정 사용량을 알려 주는 쪽. 알 수 없으면 `None`.
#[async_trait]
pub trait UsageSource: Send + Sync {
    async fn usage(&self) -> Option<AccountUsage>;
}
