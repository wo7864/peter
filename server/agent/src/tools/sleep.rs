use std::time::Duration;

use async_trait::async_trait;
use domain::{
    provider::ToolSpec,
    tool::{Tool, ToolContext, ToolKind, ToolOutput},
};
use serde::Deserialize;
use serde_json::{Value, json};

const MAX_SECONDS: f64 = 30.0;

/// 지정한 시간만큼 기다리는 개발용 도구. 실행 중 중단을 확인하는 데 쓴다.
pub struct SleepTool;

#[derive(Deserialize)]
struct Input {
    seconds: f64,
}

#[async_trait]
impl Tool for SleepTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "sleep".into(),
            description: format!(
                "Waits for the given number of seconds (0 to {MAX_SECONDS}). A development tool for testing long-running tool calls."
            ),
            input_schema: json!({
                "type": "object",
                "properties": { "seconds": { "type": "number", "minimum": 0, "maximum": MAX_SECONDS } },
                "required": ["seconds"],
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
        if !(0.0..=MAX_SECONDS).contains(&input.seconds) {
            return ToolOutput::error(format!("seconds must be between 0 and {MAX_SECONDS}"));
        }
        tokio::time::sleep(Duration::from_secs_f64(input.seconds)).await;
        ToolOutput::text(format!("Waited {} seconds.", input.seconds))
    }
}
