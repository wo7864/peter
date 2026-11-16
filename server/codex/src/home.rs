//! 에이전트 전용 `CODEX_HOME`. 사용자의 `~/.codex` 설정(플러그인, MCP, 메모리, 지침)이 섞이지 않게 분리한다.

use std::{io, path::Path};

/// 서버를 시작할 때마다 덮어쓰는 Codex 설정. 우리 도구만 쓰도록 Codex 내장 기능을 끈다.
const CONFIG: &str = r#"# 에이전트 서버가 관리하는 설정입니다. 서버가 시작할 때마다 덮어씁니다.
approval_policy = "on-request"
sandbox_mode = "read-only"
web_search = "disabled"

[features]
shell_tool = false
unified_exec = false
apps = false
plugins = false
computer_use = false
browser_use = false
browser_use_external = false
in_app_browser = false
multi_agent = false
memories = false
image_generation = false
view_image = false
sleep_tool = false
hooks = false
goals = false
tool_suggest = false
skill_search = false
"#;

/// 스레드 작업 디렉터리. 비어 있어 프로젝트 지침(AGENTS.md)이 읽히지 않는다.
pub const WORKSPACE_DIR: &str = "workspace";

pub fn prepare(home: &Path) -> io::Result<()> {
    std::fs::create_dir_all(home.join(WORKSPACE_DIR))?;
    std::fs::write(home.join("config.toml"), CONFIG)
}
