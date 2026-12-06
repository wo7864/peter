//! app-server 메시지 형식 변환. 순수 함수로만 둔다.

use domain::{
    event::TurnEndReason,
    message::ToolResultContent,
    provider::{ToolSpec, Usage},
    tool::ToolOutput,
    usage::{AccountUsage, UsageWindow},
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
        // 디스크에 남겨야 서버를 재시작한 뒤 `thread/resume`으로 이어 갈 수 있다.
        "ephemeral": false,
        // Codex 기본 코딩 에이전트 지침 대신 우리 시스템 프롬프트를 쓴다.
        "baseInstructions": options.instructions,
        "dynamicTools": options.tools.iter().map(dynamic_tool).collect::<Vec<_>>(),
    })
}

/// 저장된 스레드를 다시 연다. dynamic tool은 스레드에 저장되어 있어 다시 보내지 않는다.
pub fn thread_resume_params(thread_id: &str, options: &ThreadOptions<'_>) -> Value {
    json!({
        "threadId": thread_id,
        "model": options.model,
        "cwd": options.cwd,
        "approvalPolicy": "on-request",
        "sandbox": "read-only",
        "baseInstructions": options.instructions,
        // 지난 대화는 우리 이벤트 로그로 보여 주므로 턴 목록은 받지 않는다.
        "excludeTurns": true,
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

/// `account/rateLimits/read` 응답의 `rateLimits`, 또는 `account/rateLimits/updated`의 `rateLimits`.
pub fn account_usage(snapshot: &Value) -> AccountUsage {
    AccountUsage {
        plan: snapshot["planType"].as_str().map(str::to_owned),
        primary: usage_window(&snapshot["primary"]),
        secondary: usage_window(&snapshot["secondary"]),
        limit_reached: snapshot["rateLimitReachedType"].as_str().map(str::to_owned),
        ..AccountUsage::default()
    }
}

/// `account/rateLimits/updated`는 일부 값만 담을 수 있다. 빠진 플랜·창 정보는 이전 값을 유지한다.
pub fn merge_usage(current: &AccountUsage, update: &Value) -> AccountUsage {
    let next = account_usage(update);
    AccountUsage {
        plan: next.plan.or_else(|| current.plan.clone()),
        primary: next.primary.or_else(|| current.primary.clone()),
        secondary: next.secondary.or_else(|| current.secondary.clone()),
        limit_reached: next.limit_reached,
        ..current.clone()
    }
}

fn usage_window(window: &Value) -> Option<UsageWindow> {
    Some(UsageWindow {
        used_percent: window["usedPercent"].as_f64()?,
        window_minutes: window["windowDurationMins"]
            .as_u64()
            .and_then(|n| u32::try_from(n).ok()),
        resets_at: window["resetsAt"].as_u64(),
    })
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
        assert_eq!(params["ephemeral"], false);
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

    #[test]
    fn reads_rate_limits_and_keeps_missing_values_on_update() {
        let read = json!({
            "planType": "plus",
            "primary": { "usedPercent": 12.5, "windowDurationMins": 300, "resetsAt": 1_795_429_287 },
            "secondary": { "usedPercent": 40, "windowDurationMins": 10080, "resetsAt": null },
            "rateLimitReachedType": null
        });
        let usage = account_usage(&read);
        assert_eq!(usage.plan.as_deref(), Some("plus"));
        assert_eq!(
            usage.primary,
            Some(UsageWindow {
                used_percent: 12.5,
                window_minutes: Some(300),
                resets_at: Some(1_795_429_287)
            })
        );

        let update = json!({
            "planType": null,
            "primary": { "usedPercent": 100, "windowDurationMins": 300, "resetsAt": 1_795_429_999 },
            "secondary": null,
            "rateLimitReachedType": "rate_limit_reached"
        });
        let merged = merge_usage(&usage, &update);
        assert_eq!(merged.plan.as_deref(), Some("plus"));
        assert_eq!(merged.primary.as_ref().map(|w| w.used_percent), Some(100.0));
        assert_eq!(merged.secondary, usage.secondary);
        assert_eq!(merged.limit_reached.as_deref(), Some("rate_limit_reached"));
    }
}
