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
                "주어진 초(0~{MAX_SECONDS})만큼 기다린다. 오래 걸리는 도구 호출 시험용 개발 도구."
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
            return ToolOutput::error(format!("seconds는 0~{MAX_SECONDS} 사이여야 합니다"));
        }
        tokio::time::sleep(Duration::from_secs_f64(input.seconds)).await;
        ToolOutput::text(format!("{}초 기다렸습니다.", input.seconds))
    }
}
