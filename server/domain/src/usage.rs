//! 계정 사용량·한도(예: Codex 플랜 한도). 세션 토큰과 달리 계정 전체에 걸린 값이다.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AccountUsage {
    /// 공급자(예: `codex`, `claude`, `gemini`). 하나뿐인 백엔드는 비워 둘 수 있다.
    #[serde(default)]
    pub provider: Option<String>,
    /// 이 공급자로 부르는 모델.
    #[serde(default)]
    pub model: Option<String>,
    /// 플랜 이름(예: `plus`, `pro`).
    pub plan: Option<String>,
    /// 주 한도 창.
    pub primary: Option<UsageWindow>,
    /// 보조 한도 창(있을 때만).
    pub secondary: Option<UsageWindow>,
    /// 한도에 도달했을 때 그 종류(예: `rate_limit_reached`).
    pub limit_reached: Option<String>,
    /// 서버를 띄운 뒤 이 공급자가 쓴 토큰·비용. 모르면 `None`.
    #[serde(default)]
    pub tokens: Option<TokenTally>,
}

/// 서버 실행 중 누적한 토큰 사용량.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TokenTally {
    /// 턴 수.
    pub turns: u32,
    #[ts(type = "number")]
    pub input_tokens: u64,
    #[ts(type = "number")]
    pub output_tokens: u64,
    /// 입력 중 캐시에서 읽은 토큰.
    #[ts(type = "number")]
    pub cache_read_tokens: u64,
    /// 공급자가 알려 준 비용(USD). 구독 플랜이면 API 가격으로 환산한 참고값이다.
    pub cost_usd: Option<f64>,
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

    /// 공급자별 사용량. 백엔드가 여럿이면(라우터) 공급자마다 하나씩 돌려준다.
    async fn usages(&self) -> Vec<AccountUsage> {
        self.usage().await.into_iter().collect()
    }

    /// 공급자별 실행 상태(최근 호출, 오류, 응답 시간). 모르면 빈 목록.
    async fn status(&self) -> Vec<crate::status::ProviderStatus> {
        Vec::new()
    }
}
