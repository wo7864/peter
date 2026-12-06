//! Codex 대화 팩토리. app-server 프로세스 하나를 모든 세션이 공유하고, 죽으면 다음 턴에 다시 띄운다.

use std::{
    path::PathBuf,
    sync::{Arc, Mutex as StdMutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use agent::{BackendInfo, Conversation, ConversationFactory, ConversationOptions, ToolRegistry};
use async_trait::async_trait;
use domain::usage::{AccountUsage, UsageSource};
use serde_json::{Value, json};
use tokio::sync::Mutex;

use crate::{
    conversation::CodexConversation,
    home, protocol,
    rpc::{Incoming, RpcClient},
};

/// 계정 사용량을 app-server에서 다시 읽는 최소 간격. 그 사이에는 알림으로 갱신한 값을 쓴다.
const USAGE_REFRESH: Duration = Duration::from_secs(30);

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

/// Codex는 모델에게 샌드박스가 읽기 전용이라고 알린다. 모델이 이를 디바이스 조작 제한으로 오해해
/// 파일 저장 같은 작업을 거부하지 않도록, 샌드박스는 Codex 내장 도구에만 걸린다고 덧붙인다.
const SANDBOX_NOTE: &str = "
# Sandbox
The read-only sandbox and approval policy reported by the runtime apply only to its built-in shell and file-edit tools, which are disabled. They do not apply to the device tools. Operating apps through the device tools, including saving files from an app's own dialogs, is allowed and needs no approval.
";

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
                instructions: instructions + SANDBOX_NOTE,
                client: Mutex::new(None),
                usage: Arc::default(),
            }),
        })
    }

    /// Codex 계정의 플랜 한도 사용량.
    pub fn usage_source(&self) -> Arc<dyn UsageSource> {
        Arc::new(CodexUsage(Arc::clone(&self.shared)))
    }
}

impl ConversationFactory for CodexBackend {
    fn create(&self, _options: &ConversationOptions) -> Box<dyn Conversation> {
        Box::new(CodexConversation::new(Arc::clone(&self.shared), None))
    }

    fn restore(
        &self,
        state: Value,
        _options: &ConversationOptions,
    ) -> Result<Box<dyn Conversation>, String> {
        Ok(Box::new(CodexConversation::new(
            Arc::clone(&self.shared),
            thread_id(&state),
        )))
    }

    fn info(&self) -> BackendInfo {
        BackendInfo {
            backend: "codex".into(),
            model: self.shared.config.model.clone(),
        }
    }

    /// Codex가 디스크에 남긴 스레드도 지운다. 실패해도 세션 삭제는 진행한다.
    fn discard(&self, state: &Value) {
        let Some(thread_id) = thread_id(state) else {
            return;
        };
        let shared = Arc::clone(&self.shared);
        tokio::spawn(async move {
            let result = match shared.client().await {
                Ok(client) => client
                    .request("thread/delete", json!({ "threadId": thread_id }))
                    .await
                    .map_err(|error| error.to_string()),
                Err(error) => Err(error),
            };
            if let Err(error) = result {
                tracing::warn!(%error, thread = %thread_id, "failed to delete the codex thread");
            }
        });
    }
}

fn thread_id(state: &Value) -> Option<String> {
    state["thread_id"].as_str().map(str::to_owned)
}

struct CodexUsage(Arc<Shared>);

#[async_trait]
impl UsageSource for CodexUsage {
    async fn usage(&self) -> Option<AccountUsage> {
        let usage = self.0.account_usage().await?;
        Some(AccountUsage {
            provider: Some("codex".into()),
            model: Some(self.0.config.model.clone()),
            ..usage
        })
    }
}

#[derive(Default)]
struct UsageCache {
    value: Option<AccountUsage>,
    /// 마지막으로 app-server에 물어본 시각(실패 포함).
    read_at: Option<Instant>,
}

/// 스레드에 속하지 않는 `account/rateLimits/updated` 알림을 캐시에 병합한다.
fn listen_usage(client: &RpcClient, cache: Arc<StdMutex<UsageCache>>) {
    let mut incoming = client.subscribe_unrouted();
    tokio::spawn(async move {
        while let Some(message) = incoming.recv().await {
            let Incoming::Notification { method, params } = message else {
                continue;
            };
            if method == "account/rateLimits/updated" {
                let mut cache = lock(&cache);
                let current = cache.value.clone().unwrap_or_default();
                cache.value = Some(protocol::merge_usage(&current, &params["rateLimits"]));
            }
        }
    });
}

fn lock<T>(mutex: &StdMutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) struct Shared {
    pub config: CodexConfig,
    pub tools: ToolRegistry,
    pub instructions: String,
    client: Mutex<Option<Arc<RpcClient>>>,
    usage: Arc<StdMutex<UsageCache>>,
}

impl Shared {
    #[cfg(test)]
    pub fn with_client(config: CodexConfig, tools: ToolRegistry, client: RpcClient) -> Self {
        let usage = Arc::default();
        listen_usage(&client, Arc::clone(&usage));
        Self {
            config,
            tools,
            instructions: "test".into(),
            client: Mutex::new(Some(Arc::new(client))),
            usage,
        }
    }

    /// 알림으로 갱신된 캐시 값만 본다(app-server에 묻지 않는다).
    #[cfg(test)]
    pub fn cached_usage(&self) -> Option<AccountUsage> {
        lock(&self.usage).value.clone()
    }

    /// 계정 사용량. 최근에 읽었으면 캐시를, 아니면 app-server에서 다시 읽는다.
    pub async fn account_usage(&self) -> Option<AccountUsage> {
        {
            let cache = lock(&self.usage);
            if cache.read_at.is_some_and(|at| at.elapsed() < USAGE_REFRESH) {
                return cache.value.clone();
            }
        }
        let read = self.read_usage().await;
        let mut cache = lock(&self.usage);
        cache.read_at = Some(Instant::now());
        match read {
            Ok(usage) => cache.value = Some(usage),
            Err(error) => tracing::debug!(%error, "account/rateLimits/read failed"),
        }
        cache.value.clone()
    }

    async fn read_usage(&self) -> Result<AccountUsage, String> {
        let client = self.client().await?;
        let response = client
            .request(
                "account/rateLimits/read",
                json!({ "excludeResetCreditDetails": true }),
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(protocol::account_usage(&response["rateLimits"]))
    }

    /// 살아 있는 app-server 연결. 없거나 끊겼으면 새로 띄운다.
    pub async fn client(&self) -> Result<Arc<RpcClient>, String> {
        let mut slot = self.client.lock().await;
        if let Some(client) = slot.as_ref().filter(|client| client.is_alive()) {
            return Ok(Arc::clone(client));
        }
        let client = Arc::new(self.start().await?);
        listen_usage(&client, Arc::clone(&self.usage));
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
                    "clientInfo": { "name": "agent", "title": "Peter", "version": env!("CARGO_PKG_VERSION") },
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
