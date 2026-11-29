use async_trait::async_trait;
use domain::{
    provider::ToolSpec,
    tool::{Tool, ToolContext, ToolKind, ToolOutput},
};
use serde::Deserialize;
use serde_json::{Value, json};

/// 받은 텍스트를 그대로 돌려주는 개발용 관찰 도구.
pub struct EchoTool;

#[derive(Deserialize)]
struct Input {
    text: String,
}

#[async_trait]
impl Tool for EchoTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "echo".into(),
            description: "받은 글을 그대로 돌려준다. 에이전트 루프 시험용 개발 도구.".into(),
            input_schema: json!({
                "type": "object",
                "properties": { "text": { "type": "string", "description": "돌려받을 글." } },
                "required": ["text"],
                "additionalProperties": false
            }),
        }
    }

    fn kind(&self) -> ToolKind {
        ToolKind::Observe
    }

    async fn call(&self, input: Value, _ctx: &ToolContext<'_>) -> ToolOutput {
        match super::parse_input::<Input>(input) {
            Ok(input) => ToolOutput::text(input.text),
            Err(error) => error,
        }
    }
}
