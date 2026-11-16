//! 에이전트 도구. M1에서는 디바이스 없이 루프를 검증하기 위한 개발용 도구만 둔다.

mod echo;
mod sleep;

pub use echo::EchoTool;
pub use sleep::SleepTool;

use domain::tool::ToolOutput;
use serde::de::DeserializeOwned;
use serde_json::Value;

/// 도구 입력을 타입으로 해석한다. 실패하면 모델에 돌려줄 오류 결과를 만든다.
fn parse_input<T: DeserializeOwned>(input: Value) -> Result<T, ToolOutput> {
    serde_json::from_value(input)
        .map_err(|error| ToolOutput::error(format!("Invalid input: {error}")))
}
