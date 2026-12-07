//! 모델 백엔드(CLI)의 실행 상태: 최근 호출, 오류, 응답 시간, 한도, CLI 버전. 문제가 생겼을 때 한곳에서 원인을 본다.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// 공급자 하나(예: `claude`, `gemini`)의 상태.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ProviderStatus {
    pub provider: String,
    pub model: String,
    /// 사용량 한도에 걸려 이 시각(Unix 초)까지 피한다.
    #[ts(type = "number | null")]
    pub limited_until: Option<u64>,
    /// 서버를 띄운 뒤 CLI를 실행한 횟수(재시도 포함)와 그중 실패한 횟수.
    pub calls: u32,
    pub failures: u32,
    /// 끝까지 간 실행의 평균 응답 시간(밀리초).
    #[ts(type = "number | null")]
    pub avg_ms: Option<u64>,
    pub last_error: Option<String>,
    /// 마지막 오류 시각(Unix 밀리초).
    #[ts(type = "number | null")]
    pub last_error_at: Option<u64>,
    /// 시작할 때 확인한 CLI 버전.
    pub version: Option<String>,
    /// 시작할 때 확인에서 나온 문제(실행 파일 없음, 출력 형식이 다름 등).
    pub warning: Option<String>,
    /// 최근 실행, 최신이 먼저.
    pub recent: Vec<CliCall>,
}

/// CLI 실행 한 번.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CliCall {
    /// 시작 시각(Unix 밀리초).
    #[ts(type = "number")]
    pub at_ms: u64,
    #[ts(type = "number")]
    pub duration_ms: u64,
    /// 이 실행을 부른 Peter 세션.
    pub session: Option<String>,
    /// `completed` | `cancelled` | `limit` | `transient` | `fatal`.
    pub outcome: String,
    /// 일시적 실패라 다시 시도했는지.
    pub retried: bool,
    /// 오류 글(첫 줄).
    pub error: Option<String>,
    #[ts(type = "number")]
    pub input_tokens: u64,
    #[ts(type = "number")]
    pub output_tokens: u64,
}
