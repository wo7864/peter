//! 에이전트 도구: 계획용 `agent` 툴셋과 루프 검증용 `debug` 툴셋.

mod echo;
mod sleep;
mod todo;

pub use echo::EchoTool;
pub use sleep::SleepTool;
pub use todo::TodoWriteTool;

use domain::tool::{ToolOutput, Toolset};
use serde::de::DeserializeOwned;
use serde_json::Value;

const PLANNING_INSTRUCTIONS: &str = "- 세 단계 이상인 일은 첫 행동 전에 `todo_write`로 계획을 세운다.
- `in_progress` 항목은 꼭 하나만 둔다. 끝난 항목은 바로 `completed`로 바꾸고, 계획이 바뀌면 목록을 고친다.
- 한두 단계로 끝나는 간단한 요청에는 `todo_write`를 쓰지 않는다.";

/// 에이전트 자신을 돕는 도구 묶음(계획).
pub fn agent_toolset() -> Toolset {
    Toolset::new(
        "agent",
        "계획",
        "여러 단계 일을 계획하고 진행을 기록하는 도구.",
    )
    .instructions(PLANNING_INSTRUCTIONS)
    .with(TodoWriteTool)
}

/// 루프 검증용 개발 도구 묶음.
pub fn debug_toolset() -> Toolset {
    Toolset::new("debug", "디버그", "에이전트 루프 시험용 개발 도구.")
        .with(EchoTool)
        .with(SleepTool)
}

/// 도구 입력을 타입으로 해석한다. 실패하면 모델에 돌려줄 오류 결과를 만든다.
fn parse_input<T: DeserializeOwned>(input: Value) -> Result<T, ToolOutput> {
    serde_json::from_value(input)
        .map_err(|error| ToolOutput::error(format!("입력이 잘못됐습니다: {error}")))
}
