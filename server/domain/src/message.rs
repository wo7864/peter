//! 제공자 중립적인 대화 메시지 포맷. 각 Provider 어댑터가 자기 API 포맷으로 변환한다.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

use crate::ids::ToolCallId;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum Role {
    User,
    Assistant,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Message {
    pub role: Role,
    pub content: Vec<ContentBlock>,
}

impl Message {
    pub fn user_text(text: impl Into<String>) -> Self {
        Self {
            role: Role::User,
            content: vec![ContentBlock::Text { text: text.into() }],
        }
    }

    pub fn tool_uses(&self) -> impl Iterator<Item = ToolUse<'_>> {
        self.content.iter().filter_map(|block| match block {
            ContentBlock::ToolUse {
                id,
                name,
                input,
                input_error,
            } => Some(ToolUse {
                id,
                name,
                input,
                input_error: input_error.as_deref(),
            }),
            _ => None,
        })
    }
}

/// `Message::tool_uses`가 돌려주는 도구 호출 보기.
#[derive(Debug, Clone, Copy)]
pub struct ToolUse<'a> {
    pub id: &'a ToolCallId,
    pub name: &'a str,
    pub input: &'a Value,
    pub input_error: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
#[ts(export)]
pub enum ContentBlock {
    Text {
        text: String,
    },
    /// 모델의 사고 과정. 제공자가 준 서명과 함께 다음 요청에 그대로 돌려보내야 한다.
    Thinking {
        thinking: String,
        signature: Option<String>,
    },
    ToolUse {
        id: ToolCallId,
        name: String,
        #[ts(type = "unknown")]
        input: Value,
        /// 스트리밍된 인자 JSON을 해석하지 못했을 때의 사유. 이때 `input`은 빈 객체다.
        input_error: Option<String>,
    },
    ToolResult {
        tool_use_id: ToolCallId,
        content: Vec<ToolResultContent>,
        is_error: bool,
    },
    /// 도메인이 모르는 제공자 고유 블록(예: redacted thinking). 원문 그대로 보존해 돌려보낸다.
    Opaque {
        provider: String,
        #[ts(type = "unknown")]
        raw: Value,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
#[ts(export)]
pub enum ToolResultContent {
    Text { text: String },
    Image { media_type: String, data: String },
}
