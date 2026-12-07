//! 에이전트 도구: 계획용 `agent` 툴셋과 루프 검증용 `debug` 툴셋.

mod echo;
mod panel;
mod project;
mod sleep;
mod todo;

pub use echo::EchoTool;
pub use panel::{PanelCloseTool, PanelOpenTool};
pub use project::{peter_toolset, project_toolset};
pub use sleep::SleepTool;
pub use todo::TodoWriteTool;

use domain::tool::{ToolOutput, Toolset};
use serde::de::DeserializeOwned;
use serde_json::Value;

const PLANNING_INSTRUCTIONS: &str = "- 세 단계 이상인 일은 첫 행동 전에 `todo_write`로 계획을 세운다.
- `in_progress` 항목은 꼭 하나만 둔다. 끝난 항목은 바로 `completed`로 바꾸고, 계획이 바뀌면 목록을 고친다.
- 한두 단계로 끝나는 간단한 요청에는 `todo_write`를 쓰지 않는다.
- 작업 공간에서 웹 페이지나 에뮬레이터 화면을 보여줘야 할 때는 `panel_open`으로 우측 패널 탭을 연다(`browser` 또는 `emulator`). 화면을 치워 달라면 `panel_close`로 닫는다.";

/// 에이전트 자신을 돕는 도구 묶음(계획·우측 패널 탭).
pub fn agent_toolset() -> Toolset {
    Toolset::new(
        "agent",
        "계획·패널",
        "여러 단계 일을 계획하고 작업 공간 우측 패널(브라우저·에뮬레이터 탭)을 여닫는 도구.",
    )
    .instructions(PLANNING_INSTRUCTIONS)
    .with(TodoWriteTool)
    .with(PanelOpenTool)
    .with(PanelCloseTool)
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
