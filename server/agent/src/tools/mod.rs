//! 에이전트 도구. 지금은 루프 검증용 `debug` 툴셋만 있다.

mod echo;
mod sleep;

pub use echo::EchoTool;
pub use sleep::SleepTool;

use domain::tool::{ToolOutput, Toolset};
use serde::de::DeserializeOwned;
use serde_json::Value;

/// 루프 검증용 개발 도구 묶음.
pub fn debug_toolset() -> Toolset {
    Toolset::new(
        "debug",
        "Debug",
        "Development tools for testing the agent loop.",
    )
    .with(EchoTool)
    .with(SleepTool)
}

/// 도구 입력을 타입으로 해석한다. 실패하면 모델에 돌려줄 오류 결과를 만든다.
fn parse_input<T: DeserializeOwned>(input: Value) -> Result<T, ToolOutput> {
    serde_json::from_value(input)
        .map_err(|error| ToolOutput::error(format!("Invalid input: {error}")))
}
