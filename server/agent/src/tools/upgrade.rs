use std::sync::{Arc, OnceLock};

use async_trait::async_trait;
use domain::{
    provider::ToolSpec,
    tool::{Tool, ToolContext, ToolKind, ToolOutput},
};
use serde::Deserialize;
use serde_json::{Value, json};

/// 슈퍼바이저가 알아듣는 종료 코드. `self_heal` 크레이트의 값과 같다.
const EXIT_UPGRADE: i32 = 42;
const EXIT_RESTART: i32 = 44;

/// 진행 중인 턴이 끝난 뒤 서버를 `exit_code`로 끝내 달라고 요청한다. 받아들였으면 안내 글, 아니면 이유.
pub type RestartHook = Arc<dyn Fn(i32, String) -> Result<String, String> + Send + Sync>;

/// 서버를 만든 뒤에 채우는 재시작 요청 자리. 도구는 서버보다 먼저 만든다.
pub type RestartSlot = Arc<OnceLock<RestartHook>>;

/// Peter 서버를 슈퍼바이저 경로로 안전하게 업그레이드·재시작하는 도구.
/// 셸로 프로세스를 끄고 실행 파일을 바꿔 넣으면 빌드 실패·기동 실패 때 자동 롤백을 건너뛴다.
pub struct SelfUpgradeTool {
    hook: RestartSlot,
}

impl SelfUpgradeTool {
    pub fn new(hook: RestartSlot) -> Self {
        Self { hook }
    }
}

#[derive(Deserialize)]
struct Input {
    reason: String,
    #[serde(default)]
    mode: Option<String>,
}

#[async_trait]
impl Tool for SelfUpgradeTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "self_upgrade".into(),
            description: "Upgrade or restart the running Peter server safely through its supervisor. \
                 `upgrade` (default): after the current turns finish, the server exits and the supervisor builds the \
                 repository's current code into the spare slot, switches to it, and rolls back automatically if the \
                 build fails or the new server does not become healthy. Commit the change first. \
                 `restart`: restart the same build. Never stop the server or supervisor processes or copy server \
                 binaries yourself."
                .into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "reason": { "type": "string", "description": "Why, e.g. the commit being applied." },
                    "mode": { "type": "string", "enum": ["upgrade", "restart"], "description": "Default upgrade." }
                },
                "required": ["reason"],
                "additionalProperties": false
            }),
        }
    }

    fn kind(&self) -> ToolKind {
        ToolKind::Act
    }

    async fn call(&self, input: Value, _ctx: &ToolContext<'_>) -> ToolOutput {
        let input = match super::parse_input::<Input>(input) {
            Ok(input) => input,
            Err(error) => return error,
        };
        let code = match input.mode.as_deref().unwrap_or("upgrade") {
            "upgrade" => EXIT_UPGRADE,
            "restart" => EXIT_RESTART,
            other => {
                return ToolOutput::error(format!(
                    "mode는 upgrade 또는 restart여야 합니다(받은 값: {other})."
                ));
            }
        };
        let Some(hook) = self.hook.get() else {
            return ToolOutput::error("이 서버에서는 재시작을 요청할 수 없습니다.");
        };
        match hook(code, input.reason) {
            Ok(message) => ToolOutput::text(message),
            Err(error) => ToolOutput::error(error),
        }
    }
}
