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

const PLANNING_INSTRUCTIONS: &str = "- For tasks with three or more steps, call `todo_write` with a plan before your first action.
- Keep exactly one item `in_progress`. Mark items `completed` as soon as they are done, and update the list when the plan changes.
- Do not use `todo_write` for simple one- or two-step requests.";

/// 에이전트 자신을 돕는 도구 묶음(계획).
pub fn agent_toolset() -> Toolset {
    Toolset::new(
        "agent",
        "Planning",
        "Tools that help the agent plan and track multi-step work.",
    )
    .instructions(PLANNING_INSTRUCTIONS)
    .with(TodoWriteTool)
}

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
