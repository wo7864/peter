//! 도구 포트. 에이전트 루프, 서브에이전트, MCP가 같은 도구를 쓴다.

use async_trait::async_trait;
use serde_json::Value;

use crate::{message::ToolResultContent, provider::ToolSpec};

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
}

#[async_trait]
pub trait Tool: Send + Sync {
    fn spec(&self) -> ToolSpec;
    fn kind(&self) -> ToolKind;
    /// 실패도 `ToolOutput::error`로 돌려준다. 모델이 결과를 보고 스스로 복구하게 하기 위해서다.
    async fn call(&self, input: Value) -> ToolOutput;
}
