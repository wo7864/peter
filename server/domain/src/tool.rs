//! 도구 포트. 에이전트 루프, 서브에이전트, MCP가 같은 도구를 쓴다.

use std::sync::Arc;

use async_trait::async_trait;
use serde_json::Value;

use crate::{
    event::{EventSink, OutputSize},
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
}

#[async_trait]
pub trait Tool: Send + Sync {
    fn spec(&self) -> ToolSpec;
    fn kind(&self) -> ToolKind;
    /// 실패도 `ToolOutput::error`로 돌려준다. 모델이 결과를 보고 스스로 복구하게 하기 위해서다.
    async fn call(&self, input: Value, ctx: &ToolContext<'_>) -> ToolOutput;
}

/// 관련 도구 묶음(카테고리). 켜고 끄는 단위이자, 시스템 프롬프트에 사용 지침을 붙이는 단위다.
#[derive(Clone)]
pub struct Toolset {
    /// `android`, `windows`처럼 도구 이름 접두사로도 쓰는 식별자.
    pub id: String,
    pub title: String,
    pub description: String,
    /// 이 툴셋이 켜졌을 때 시스템 프롬프트에 붙일 사용 지침(영어).
    pub instructions: Option<String>,
    pub tools: Vec<Arc<dyn Tool>>,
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
