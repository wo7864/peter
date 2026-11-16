//! app-server 메시지 형식 변환. 순수 함수로만 둔다.

use domain::{
    event::TurnEndReason,
    message::ToolResultContent,
    provider::{ToolSpec, Usage},
    tool::ToolOutput,
};
use serde_json::{Value, json};

pub struct ThreadOptions<'a> {
    pub model: &'a str,
    pub cwd: &'a str,
    pub instructions: &'a str,
    pub tools: &'a [ToolSpec],
}

pub fn thread_start_params(options: &ThreadOptions<'_>) -> Value {
    json!({
        "model": options.model,
        "cwd": options.cwd,
        "approvalPolicy": "on-request",
        "sandbox": "read-only",
        "ephemeral": true,
        // Codex 기본 코딩 에이전트 지침 대신 우리 시스템 프롬프트를 쓴다.
        "baseInstructions": options.instructions,
        "dynamicTools": options.tools.iter().map(dynamic_tool).collect::<Vec<_>>(),
    })
}

fn dynamic_tool(spec: &ToolSpec) -> Value {
    json!({
        "type": "function",
        "name": spec.name,
        "description": spec.description,
        "inputSchema": spec.input_schema,
    })
}

pub fn user_input(texts: &[String]) -> Value {
    Value::Array(
        texts
            .iter()
            .map(|text| json!({ "type": "text", "text": text, "text_elements": [] }))
            .collect(),
    )
}

pub fn tool_call_response(output: &ToolOutput) -> Value {
    let items: Vec<Value> = output
        .content
        .iter()
        .map(|part| match part {
            ToolResultContent::Text { text } => json!({ "type": "inputText", "text": text }),
            ToolResultContent::Image { media_type, data } => {
                json!({ "type": "inputImage", "imageUrl": format!("data:{media_type};base64,{data}") })
            }
        })
        .collect();
    json!({ "contentItems": items, "success": !output.is_error })
}

/// Codex 내장 기능의 승인 요청에 대한 거절 응답. 형식을 모르는 요청이면 `None`.
pub fn decline_response(method: &str) -> Option<Value> {
    match method {
        "item/commandExecution/requestApproval" | "item/fileChange/requestApproval" => {
            Some(json!({ "decision": "decline" }))
        }
        "execCommandApproval" | "applyPatchApproval" => Some(json!({
            "decision": { "denied": { "rejection": "This agent only allows its own tools." } }
        })),
        "item/tool/requestUserInput" => Some(json!({ "answers": {} })),
        _ => None,
    }
}

pub fn turn_end_reason(status: &str) -> TurnEndReason {
    match status {
        "completed" => TurnEndReason::Completed,
        "interrupted" => TurnEndReason::Cancelled,
        _ => TurnEndReason::Error,
    }
}

/// `thread/tokenUsage/updated`의 `last`(직전 모델 응답) 사용량.
pub fn last_usage(params: &Value) -> Usage {
    let last = &params["tokenUsage"]["last"];
    let read = |key: &str| {
        last[key]
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .unwrap_or_default()
    };
    Usage {
        input_tokens: read("inputTokens"),
        output_tokens: read("outputTokens"),
        cache_read_input_tokens: read("cachedInputTokens"),
        cache_creation_input_tokens: read("cacheWriteInputTokens"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thread_start_registers_tools_and_locks_down_codex() {
        let tools = [ToolSpec {
            name: "echo".into(),
            description: "d".into(),
            input_schema: json!({ "type": "object" }),
        }];
        let params = thread_start_params(&ThreadOptions {
            model: "gpt-6.1-terra",
            cwd: "C:/ws",
            instructions: "sys",
            tools: &tools,
        });
        assert_eq!(params["sandbox"], "read-only");
        assert_eq!(params["baseInstructions"], "sys");
        assert_eq!(
            params["dynamicTools"][0],
            json!({ "type": "function", "name": "echo", "description": "d", "inputSchema": { "type": "object" } })
        );
    }

    #[test]
    fn tool_output_maps_text_images_and_errors() {
        let output = ToolOutput {
            content: vec![
                ToolResultContent::Text { text: "a".into() },
                ToolResultContent::Image {
                    media_type: "image/png".into(),
                    data: "AAA".into(),
                },
            ],
            is_error: true,
        };
        assert_eq!(
            tool_call_response(&output),
            json!({
                "contentItems": [
                    { "type": "inputText", "text": "a" },
                    { "type": "inputImage", "imageUrl": "data:image/png;base64,AAA" }
                ],
                "success": false
            })
        );
    }

    #[test]
    fn declines_builtin_approvals() {
        assert_eq!(
            decline_response("item/commandExecution/requestApproval"),
            Some(json!({ "decision": "decline" }))
        );
        assert!(decline_response("execCommandApproval").is_some());
        assert!(decline_response("item/permissions/requestApproval").is_none());
    }

    #[test]
    fn reads_last_usage() {
        let params = json!({ "tokenUsage": { "last": { "inputTokens": 10, "outputTokens": 2, "cachedInputTokens": 8, "cacheWriteInputTokens": 0 } } });
        let usage = last_usage(&params);
        assert_eq!(
            (
                usage.input_tokens,
                usage.output_tokens,
                usage.cache_read_input_tokens
            ),
            (10, 2, 8)
        );
    }
}
