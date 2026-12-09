//! 에이전트 도구: 계획용 `agent`, 명령 실행용 `shell`, 루프 검증용 `debug` 툴셋.

mod echo;
mod panel;
mod project;
mod shell;
mod sleep;
mod todo;

pub use echo::EchoTool;
pub use panel::{PanelCloseTool, PanelOpenTool};
pub use project::{peter_toolset, project_toolset};
pub use shell::ShellTool;
pub use sleep::SleepTool;
pub use todo::TodoWriteTool;

use domain::tool::Toolset;
use domain::tool::parse_input;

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

const SHELL_INSTRUCTIONS: &str = "- 명령으로 할 수 있는 일(스크립트 실행, git, python, cargo, `.env` 같은 파일 쓰기·덧붙이기, 프로그램 실행)은 알맞은 `cwd`를 주고 `shell`로 한다.
- 셸로 할 수 있는 일에는 데스크톱 마우스·키보드(`windows_*` 도구)를 쓰거나 탐색기·실행 창을 열지 않는다.
- 프로젝트 폴더나 사용자가 허락한 작업 폴더 밖을 다뤄야 하면, 먼저 대화에서 그 폴더에 대한 허락을 받고 나서 실행한다.
- API 키 같은 비밀 값은 출력하거나 코드·커밋에 넣지 않는다.";

/// 사용자 PC에서 명령을 실행하는 도구 묶음.
pub fn shell_toolset() -> Toolset {
    Toolset::new("shell", "셸", "사용자 PC에서 셸 명령을 실행하는 도구.")
        .instructions(SHELL_INSTRUCTIONS)
        .with(ShellTool)
}

/// 루프 검증용 개발 도구 묶음.
pub fn debug_toolset() -> Toolset {
    Toolset::new("debug", "디버그", "에이전트 루프 시험용 개발 도구.")
        .with(EchoTool)
        .with(SleepTool)
}
