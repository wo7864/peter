//! 대화 포트. 세션은 턴 실행을 `Conversation`에 맡긴다.
//! 외부 에이전트 런타임(Codex app-server, Claude·Gemini CLI)이 같은 포트를 구현한다.

use std::path::PathBuf;

use async_trait::async_trait;
use domain::{
    event::{EventSink, TurnEndReason},
    ids::SessionId,
};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

/// 턴 입력에 첨부된 로컬 이미지 파일.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachedImage {
    pub path: PathBuf,
    pub media_type: String,
    pub name: Option<String>,
}

/// 세션 수신함으로 전달되는 사용자 입력 하나.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TurnMessage {
    pub text: String,
    pub images: Vec<AttachedImage>,
}

impl TurnMessage {
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            images: Vec::new(),
        }
    }
}

impl From<String> for TurnMessage {
    fn from(text: String) -> Self {
        Self::text(text)
    }
}

/// 턴 진행 중에 도착한 사용자 메시지를 꺼내는 쪽.
pub trait Inbox {
    fn drain(&mut self) -> Vec<TurnMessage>;
}

/// 대화 상태를 바로 저장하는 쪽. 턴 도중에 서버가 꺼져도 이어 가려면, 대화가 이어 가는 데 필요한
/// 새 상태(예: CLI 세션 id, Codex 스레드 id)를 알게 되는 즉시 `save`를 부른다.
pub trait StateSaver: Send + Sync {
    fn save(&self, state: &Value);
}

/// 한 턴을 실행하는 데 필요한 세션 쪽 자원.
pub struct TurnContext<'a> {
    /// 턴 진행 중에 도착한 사용자 메시지.
    pub inbox: &'a mut (dyn Inbox + Send),
    pub sink: &'a dyn EventSink,
    pub cancel: &'a CancellationToken,
    /// 이 대화의 세션. 도구가 출처 기록 등에 쓴다.
    pub session_id: &'a SessionId,
    /// 대화 상태를 바로 저장한다. 턴이 끝나면 세션이 `Conversation::state`도 저장한다.
    pub state: &'a dyn StateSaver,
}

/// 세션 하나의 대화 상태와 턴 실행.
#[async_trait]
pub trait Conversation: Send {
    /// `messages`로 턴을 시작해 끝까지 실행한다. `TurnStarted`/`TurnFinished` 이벤트도 여기서 낸다.
    async fn run_turn(
        &mut self,
        messages: Vec<TurnMessage>,
        context: TurnContext<'_>,
    ) -> TurnEndReason;

    /// 서버를 재시작한 뒤 대화를 이어 가는 데 필요한 상태. `ConversationFactory::restore`가 받는다.
    fn state(&self) -> Value;
}

/// 세션 목록에 보여 줄 백엔드 정보.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackendInfo {
    pub backend: String,
    pub model: String,
}

/// 세션을 만들 때 정하고 세션 내내 바뀌지 않는 대화 설정. 세션 메타데이터에 저장된다.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConversationOptions {
    /// 에이전트가 일할 폴더. 지원하지 않는 백엔드는 무시한다([`ConversationFactory::supports_work_dir`]).
    pub work_dir: Option<PathBuf>,
}

/// 세션마다 대화를 만든다.
pub trait ConversationFactory: Send + Sync {
    fn create(&self, options: &ConversationOptions) -> Box<dyn Conversation>;

    /// 저장해 둔 상태로 대화를 되살린다. `options`는 세션을 만들 때 준 값이다.
    fn restore(
        &self,
        state: Value,
        options: &ConversationOptions,
    ) -> Result<Box<dyn Conversation>, String>;

    /// 세션마다 작업 폴더를 정할 수 있는지.
    fn supports_work_dir(&self) -> bool {
        false
    }

    fn info(&self) -> BackendInfo;

    /// 세션을 지울 때 백엔드 쪽 자원(예: Codex 스레드)을 정리한다.
    fn discard(&self, _state: &Value) {}
}
