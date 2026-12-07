//! 도구 포트. 에이전트 루프, 서브에이전트, MCP가 같은 도구를 쓴다.

use std::{path::PathBuf, sync::Arc};

use async_trait::async_trait;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;
use ts_rs::TS;

use crate::{
    event::{EventSink, OutputSize},
    game::{GameInfo, GameStatusSource},
    ids::SessionId,
    message::ToolResultContent,
    provider::ToolSpec,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolKind {
    /// 상태를 바꾸지 않는 관찰 도구. 연속된 호출은 병렬로 실행한다.
    Observe,
    /// 상태를 바꾸는 조작 도구. 하나씩 순서대로 실행한다.
    Act,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ToolOutput {
    pub content: Vec<ToolResultContent>,
    pub is_error: bool,
}

/// 모델이 넘긴 도구 입력을 `T`로 해석한다. 실패하면 모델이 고쳐 다시 부를 수 있게 오류 출력으로 돌려준다.
pub fn parse_input<T: DeserializeOwned>(input: Value) -> Result<T, ToolOutput> {
    serde_json::from_value(input)
        .map_err(|error| ToolOutput::error(format!("Invalid input: {error}")))
}

impl ToolOutput {
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            content: vec![ToolResultContent::Text { text: text.into() }],
            is_error: false,
        }
    }

    pub fn error(text: impl Into<String>) -> Self {
        Self {
            content: vec![ToolResultContent::Text { text: text.into() }],
            is_error: true,
        }
    }

    /// UI·로그용 텍스트 요약. 이미지는 자리표시자로 바꾼다.
    pub fn summary(&self) -> String {
        self.content
            .iter()
            .map(|part| match part {
                ToolResultContent::Text { text } => text.as_str(),
                ToolResultContent::Image { .. } => "[image]",
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// 모델에 보내는 결과의 크기.
    pub fn size(&self) -> OutputSize {
        let mut size = OutputSize::default();
        for part in &self.content {
            match part {
                ToolResultContent::Text { text } => {
                    let chars = u32::try_from(text.chars().count()).unwrap_or(u32::MAX);
                    size.text_chars = size.text_chars.saturating_add(chars);
                }
                ToolResultContent::Image { data, .. } => {
                    size.images += 1;
                    // base64 4글자가 3바이트다.
                    size.image_bytes += data.len() as u64 / 4 * 3;
                }
            }
        }
        size
    }
}

/// 도구 실행 시 호출한 세션 쪽에서 넘겨주는 자원.
pub struct ToolContext<'a> {
    /// 이 세션의 이벤트 싱크. 도구가 UI로 상태를 알릴 때 쓴다.
    pub sink: &'a dyn EventSink,
    /// 도구를 부른 대화. 세션 밖(테스트 등)에서 부르면 없다.
    pub session_id: Option<&'a SessionId>,
}

#[async_trait]
pub trait Tool: Send + Sync {
    fn spec(&self) -> ToolSpec;
    fn kind(&self) -> ToolKind;
    /// 실패도 `ToolOutput::error`로 돌려준다. 모델이 결과를 보고 스스로 복구하게 하기 위해서다.
    async fn call(&self, input: Value, ctx: &ToolContext<'_>) -> ToolOutput;
}

/// 런타임에 핫 리로드되는 동적 도구 제공자(예: `~/.agent/tools/`의 스크립트 도구).
pub trait DynamicToolSource: Send + Sync {
    fn toolset_info(&self) -> ToolsetInfo;
    fn tools(&self) -> Vec<Arc<dyn Tool>>;
    fn get(&self, name: &str) -> Option<Arc<dyn Tool>>;
}

/// 관련 도구 묶음(카테고리). 켜고 끄는 단위이자, 시스템 프롬프트에 사용 지침을 붙이는 단위다.
#[derive(Clone)]
pub struct Toolset {
    /// `android`, `windows`처럼 도구 이름 접두사로도 쓰는 식별자.
    pub id: String,
    pub title: String,
    pub description: String,
    /// 이 툴셋이 켜졌을 때 시스템 프롬프트에 붙일 사용 지침.
    pub instructions: Option<String>,
    pub tools: Vec<Arc<dyn Tool>>,
    /// 게임을 플레이하는 툴셋이면 그 게임 정보.
    pub game: Option<GameInfo>,
    /// 게임 툴셋이면 에이전트 없이 화면을 읽어 지금 상태를 알려 주는 것.
    pub game_status: Option<Arc<dyn GameStatusSource>>,
    /// 게임 툴셋이면 판과 세션을 넘어 남기는 진행 기록 파일.
    pub game_journal: Option<PathBuf>,
}

impl Toolset {
    pub fn new(
        id: impl Into<String>,
        title: impl Into<String>,
        description: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            description: description.into(),
            instructions: None,
            tools: Vec::new(),
            game: None,
            game_status: None,
            game_journal: None,
        }
    }

    pub fn game(mut self, game: GameInfo) -> Self {
        self.game = Some(game);
        self
    }

    pub fn game_status(mut self, source: impl GameStatusSource + 'static) -> Self {
        self.game_status = Some(Arc::new(source));
        self
    }

    pub fn game_journal(mut self, path: PathBuf) -> Self {
        self.game_journal = Some(path);
        self
    }

    /// 사람이 볼 수 있게 지침과 도구 설명을 모은다(에이전트가 받는 그대로).
    pub fn info(&self) -> ToolsetInfo {
        ToolsetInfo {
            id: self.id.clone(),
            title: self.title.clone(),
            description: self.description.clone(),
            instructions: self.instructions.clone(),
            tools: self
                .tools
                .iter()
                .map(|tool| {
                    let spec = tool.spec();
                    ToolInfo {
                        name: spec.name,
                        description: spec.description,
                        input_schema: spec.input_schema,
                        observe: tool.kind() == ToolKind::Observe,
                    }
                })
                .collect(),
            game: self.game.as_ref().map(|game| game.id.clone()),
        }
    }

    pub fn instructions(mut self, instructions: impl Into<String>) -> Self {
        self.instructions = Some(instructions.into());
        self
    }

    pub fn with(mut self, tool: impl Tool + 'static) -> Self {
        self.tools.push(Arc::new(tool));
        self
    }
}

/// 툴셋 하나의 지침과 도구 설명.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct ToolsetInfo {
    pub id: String,
    pub title: String,
    pub description: String,
    pub instructions: Option<String>,
    pub tools: Vec<ToolInfo>,
    /// 게임 툴셋이면 그 게임 id.
    pub game: Option<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct ToolInfo {
    pub name: String,
    pub description: String,
    /// 입력 JSON 스키마.
    #[ts(type = "unknown")]
    pub input_schema: Value,
    /// 상태를 바꾸지 않는 관찰 도구인지.
    pub observe: bool,
}
