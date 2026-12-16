//! 대화 포트. 세션은 턴 실행을 `Conversation`에 맡긴다.
//! 외부 에이전트 런타임(Codex app-server, Claude·Gemini CLI)이 같은 포트를 구현한다.

use std::path::PathBuf;
use std::sync::Arc;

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
    /// 이 입력을 처리할 때의 실행 설정. 프로젝트 코디네이터처럼 역할별로 다르게 돌릴 때 쓴다.
    pub options: TurnOptions,
}

impl TurnMessage {
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            images: Vec::new(),
            options: TurnOptions::default(),
        }
    }
}

/// 입력 하나에 딸린 실행 설정. 지원하지 않는 백엔드는 무시한다.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TurnOptions {
    /// 음성으로 보낸 메시지의 녹음 길이(ms). 화면 표시용이다.
    pub voice_ms: Option<u64>,
    /// 추론 강도(예: `medium`). 없으면 백엔드 기본값.
    pub effort: Option<String>,
    /// 모델에 보여 줄 우리 도구 이름. 없으면 전부.
    pub tools: Option<Vec<String>>,
    /// 이 입력에서 감출 도구 이름 또는 툴셋 id.
    pub hidden: Vec<String>,
    /// 일시적 실패에도 다시 하지 않는다(라우터가 다른 모델로 넘긴 시도).
    pub no_retry: bool,
    /// 오래 쉬었거나 맥락이 커졌으면 이어 하던 CLI 세션을 버리고 요약으로 새로 시작한다.
    pub refresh: Option<Refresh>,
    /// 추적에 붙일 속성. 비용 분석용이라 본문은 담지 않는다.
    pub trace: TraceTags,
}

/// 모델 호출 추적에 붙일 속성과 프롬프트 덩어리별 토큰 추정.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TraceTags {
    /// 대화의 역할: `coordinator`, `thread`, `game_zone`, `ledger`, `scheduled`, `chat`.
    pub role: Option<String>,
    pub project: Option<String>,
    /// 라우터가 보낸 역할(`think`, `code`).
    pub route: Option<String>,
    /// 다른 모델이 실패해 넘겨받은 요청이면 그 이유.
    pub failover: Option<String>,
    /// 프롬프트를 이루는 덩어리와 그 토큰 추정. 같은 이름은 더한다.
    pub sections: Vec<(String, u64)>,
}

impl TraceTags {
    pub fn role(role: &str) -> Self {
        Self {
            role: Some(role.to_owned()),
            ..Self::default()
        }
    }

    /// 뒤의 값이 앞의 값을 덮는다. 덩어리는 이름별로 더한다.
    pub fn merge(&mut self, other: &Self) {
        for (target, value) in [
            (&mut self.role, &other.role),
            (&mut self.project, &other.project),
            (&mut self.route, &other.route),
            (&mut self.failover, &other.failover),
        ] {
            if value.is_some() {
                target.clone_from(value);
            }
        }
        for (name, tokens) in &other.sections {
            self.add_section(name, *tokens);
        }
    }

    pub fn add_section(&mut self, name: &str, tokens: u64) {
        match self.sections.iter_mut().find(|(known, _)| known == name) {
            Some((_, total)) => *total += tokens,
            None => self.sections.push((name.to_owned(), tokens)),
        }
    }
}

/// 이어 하던 대화를 새로 시작하는 조건과 새 대화에 붙일 머리말.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Refresh {
    /// 마지막 실행 뒤 이만큼(밀리초) 지났으면 새로 시작한다. 캐시가 이미 식은 때다.
    pub idle_ms: u64,
    /// 마지막 모델 호출의 맥락이 이 토큰 수를 넘었으면 새로 시작한다.
    pub max_context_tokens: u64,
    /// 지금 CLI 세션에서 이만큼 턴을 했으면 새로 시작한다(0이면 보지 않는다). 쌓인 기록을 매 모델 단계마다 다시 읽는 비용을 끊는다.
    pub max_turns: u64,
    /// 새 대화의 첫 입력 앞에 붙일 글(역할·메모리·최근 대화 요약).
    pub preface: Preface,
}

/// 새로 시작할 때만 만드는 머리말. 검색·기록 저장처럼 무거운 일이 들어가 메시지마다 만들지 않는다.
#[derive(Clone)]
pub struct Preface(Arc<dyn Fn() -> PrefaceParts + Send + Sync>);

/// 머리말과 덩어리별 토큰 추정.
type PrefaceParts = (String, Vec<(String, u64)>);

impl Preface {
    pub fn lazy(build: impl Fn() -> String + Send + Sync + 'static) -> Self {
        Self(Arc::new(move || (build(), Vec::new())))
    }

    /// 머리말과 함께 덩어리별 토큰 추정을 낸다(추적용).
    pub fn lazy_sized(build: impl Fn() -> PrefaceParts + Send + Sync + 'static) -> Self {
        Self(Arc::new(build))
    }

    /// 막는 일이 있으므로 블로킹 스레드에서 부른다.
    pub fn build(&self) -> String {
        (self.0)().0
    }

    /// [`Self::build`]에 덩어리별 토큰 추정을 더한다.
    pub fn build_sized(&self) -> PrefaceParts {
        (self.0)()
    }
}

impl From<&str> for Preface {
    fn from(text: &str) -> Self {
        let text = text.to_owned();
        Self::lazy(move || text.clone())
    }
}

impl Default for Preface {
    fn default() -> Self {
        Self::from("")
    }
}

impl std::fmt::Debug for Preface {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Preface")
    }
}

impl PartialEq for Preface {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Preface {}

impl TurnOptions {
    /// 한 번에 처리하는 입력들의 설정을 합친다. 뒤의 값이 앞의 값을 덮는다.
    pub fn merged<'a>(messages: impl IntoIterator<Item = &'a TurnMessage>) -> Self {
        let mut out = Self::default();
        for message in messages {
            let options = &message.options;
            if options.effort.is_some() {
                out.effort.clone_from(&options.effort);
            }
            if options.tools.is_some() {
                out.tools.clone_from(&options.tools);
            }
            if !options.hidden.is_empty() {
                out.hidden.clone_from(&options.hidden);
            }
            out.no_retry |= options.no_retry;
            if options.refresh.is_some() {
                out.refresh.clone_from(&options.refresh);
            }
            out.trace.merge(&options.trace);
        }
        out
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

    /// 지금 모델을 쓸 수 없으면 그 이유(사용량 한도 등). 예약 실행이 이번 주기를 건너뛴다.
    fn unavailable_reason(&self) -> Option<String> {
        None
    }

    /// 세션을 지울 때 백엔드 쪽 자원(예: Codex 스레드)을 정리한다.
    fn discard(&self, _state: &Value) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trace_tags_merge_later_values_and_sum_sections() {
        let mut first = TraceTags::role("chat");
        first.add_section("memory", 5);
        let mut second = TraceTags {
            project: Some("p".into()),
            ..TraceTags::role("thread")
        };
        second.add_section("memory", 7);
        second.add_section("search", 3);
        let merged = TurnOptions::merged(&[
            TurnMessage {
                options: TurnOptions {
                    trace: first,
                    ..TurnOptions::default()
                },
                ..TurnMessage::default()
            },
            TurnMessage {
                options: TurnOptions {
                    trace: second,
                    ..TurnOptions::default()
                },
                ..TurnMessage::default()
            },
        ]);
        assert_eq!(merged.trace.role.as_deref(), Some("thread"));
        assert_eq!(merged.trace.project.as_deref(), Some("p"));
        assert_eq!(
            merged.trace.sections,
            vec![("memory".to_owned(), 12), ("search".to_owned(), 3)]
        );
    }
}
