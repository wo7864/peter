//! Codex 대화 팩토리. app-server 프로세스 하나를 모든 세션이 공유하고, 죽으면 다음 턴에 다시 띄운다.

use std::{path::PathBuf, sync::Arc};

use agent::{Conversation, ConversationFactory, ToolRegistry};
use serde_json::json;
use tokio::sync::Mutex;

use crate::{conversation::CodexConversation, home, rpc::RpcClient};

#[derive(Debug, Clone)]
pub struct CodexConfig {
    /// codex 실행 파일.
    pub program: PathBuf,
    /// 에이전트 전용 `CODEX_HOME`.
    pub home: PathBuf,
    pub model: String,
    pub effort: String,
}

impl CodexConfig {
    pub const DEFAULT_MODEL: &str = "gpt-6.1-terra";
}

pub struct CodexBackend {
    shared: Arc<Shared>,
}

impl CodexBackend {
    /// 전용 `CODEX_HOME`을 미리 만들어 둔다. 서버를 띄운 뒤 바로 `codex login`을 할 수 있게 하기 위해서다.
    pub fn new(
        config: CodexConfig,
        tools: ToolRegistry,
        instructions: String,
    ) -> std::io::Result<Self> {
        home::prepare(&config.home)?;
        Ok(Self {
            shared: Arc::new(Shared {
                config,
                tools,
                instructions,
                client: Mutex::new(None),
            }),
        })
    }
}

impl ConversationFactory for CodexBackend {
    fn create(&self) -> Box<dyn Conversation> {
        Box::new(CodexConversation::new(Arc::clone(&self.shared)))
    }
}

pub(crate) struct Shared {
    pub config: CodexConfig,
    pub tools: ToolRegistry,
    pub instructions: String,
    client: Mutex<Option<Arc<RpcClient>>>,
}

impl Shared {
    #[cfg(test)]
    pub fn with_client(config: CodexConfig, tools: ToolRegistry, client: RpcClient) -> Self {
        Self {
            config,
            tools,
            instructions: "test".into(),
            client: Mutex::new(Some(Arc::new(client))),
        }
    }

    /// 살아 있는 app-server 연결. 없거나 끊겼으면 새로 띄운다.
    pub async fn client(&self) -> Result<Arc<RpcClient>, String> {
        let mut slot = self.client.lock().await;
        if let Some(client) = slot.as_ref().filter(|client| client.is_alive()) {
            return Ok(Arc::clone(client));
        }
        let client = Arc::new(self.start().await?);
        *slot = Some(Arc::clone(&client));
        Ok(client)
    }

    async fn start(&self) -> Result<RpcClient, String> {
        let home = &self.config.home;
        home::prepare(home).map_err(|error| {
            format!(
                "CODEX_HOME({})을 준비하지 못했습니다: {error}",
                home.display()
            )
        })?;
        let client = RpcClient::spawn(&self.config.program, [("CODEX_HOME", home)]).map_err(|error| {
            format!(
                "codex를 실행하지 못했습니다({}): {error}. CODEX_BIN 환경 변수로 codex 실행 파일 경로를 지정하세요.",
                self.config.program.display()
            )
        })?;

        client
            .request(
                "initialize",
                json!({
                    "clientInfo": { "name": "agent", "title": "Agent", "version": env!("CARGO_PKG_VERSION") },
                    "capabilities": { "experimentalApi": true, "requestAttestation": false },
                }),
            )
            .await
            .map_err(|error| error.to_string())?;
        client.notify("initialized");

        let account = client
            .request("account/read", json!({}))
            .await
            .map_err(|error| error.to_string())?;
        if account["account"].is_null() {
            return Err(format!(
                "Codex 로그인이 필요합니다. 환경 변수 CODEX_HOME을 \"{}\"로 지정하고 `codex login`을 한 번 실행한 뒤 다시 보내세요.",
                home.display()
            ));
        }
        Ok(client)
    }

    pub fn workspace(&self) -> PathBuf {
        self.config.home.join(home::WORKSPACE_DIR)
    }
}
