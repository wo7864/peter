//! 도메인 요청을 Messages API 요청 본문으로 변환한다.

use domain::{
    message::{ContentBlock, Message, Role, ToolResultContent},
    provider::{ChatRequest, ToolSpec},
};
use serde_json::{Map, Value, json};

use super::AnthropicConfig;

/// 서버 측 거절 폴백(`fallbacks: "default"`)을 지원하는 모델.
const SERVER_FALLBACK_MODELS: &[&str] = &[
    "claude-opus-5-5",
    "claude-opus-5",
    "claude-sonnet-5-5",
    "claude-fable-5-2",
    "claude-fable-5-1",
];

pub const PROVIDER_ID: &str = "anthropic";

pub fn uses_server_fallback(model: &str) -> bool {
    SERVER_FALLBACK_MODELS.contains(&model)
}

pub fn request_body(config: &AnthropicConfig, request: &ChatRequest) -> Value {
    let mut body = Map::new();
    body.insert("model".into(), json!(config.model));
    body.insert("max_tokens".into(), json!(config.max_tokens));
    body.insert("stream".into(), json!(true));
    body.insert(
        "system".into(),
        json!([{ "type": "text", "text": request.system }]),
    );
    body.insert(
        "messages".into(),
        Value::Array(request.messages.iter().map(message).collect()),
    );
    if !request.tools.is_empty() {
        body.insert(
            "tools".into(),
            Value::Array(request.tools.iter().map(tool).collect()),
        );
    }
    body.insert(
        "thinking".into(),
        json!({ "type": "adaptive", "display": "summarized" }),
    );
    body.insert("output_config".into(), json!({ "effort": config.effort }));
    // 마지막 캐시 가능한 블록에 캐시 지점을 자동으로 둔다.
    body.insert("cache_control".into(), json!({ "type": "ephemeral" }));
    if uses_server_fallback(&config.model) {
        body.insert("fallbacks".into(), json!("default"));
    }
    Value::Object(body)
}

fn tool(spec: &ToolSpec) -> Value {
    json!({
        "name": spec.name,
        "description": spec.description,
        "input_schema": spec.input_schema,
        // 인자를 생성되는 대로 받는다. 대신 해석 실패를 직접 처리한다(assemble.rs).
        "eager_input_streaming": true,
    })
}

fn message(message: &Message) -> Value {
    let role = match message.role {
        Role::User => "user",
        Role::Assistant => "assistant",
    };
    let content: Vec<Value> = message.content.iter().filter_map(block).collect();
    json!({ "role": role, "content": content })
}

fn block(block: &ContentBlock) -> Option<Value> {
    Some(match block {
        // API는 빈 텍스트 블록을 거부한다.
        ContentBlock::Text { text } if text.is_empty() => return None,
        ContentBlock::Text { text } => json!({ "type": "text", "text": text }),
        ContentBlock::Thinking {
            thinking,
            signature,
        } => {
            let mut value = json!({ "type": "thinking", "thinking": thinking });
            if let Some(signature) = signature {
                value["signature"] = json!(signature);
            }
            value
        }
        ContentBlock::ToolUse {
            id, name, input, ..
        } => json!({ "type": "tool_use", "id": id, "name": name, "input": input }),
        ContentBlock::ToolResult {
            tool_use_id,
            content,
            is_error,
        } => json!({
            "type": "tool_result",
            "tool_use_id": tool_use_id,
            "content": content.iter().map(tool_result_part).collect::<Vec<_>>(),
            "is_error": is_error,
        }),
        ContentBlock::Opaque { provider, raw } if provider == PROVIDER_ID => raw.clone(),
        // 다른 제공자의 고유 블록은 이 API가 이해하지 못한다.
        ContentBlock::Opaque { .. } => return None,
    })
}

fn tool_result_part(part: &ToolResultContent) -> Value {
    match part {
        ToolResultContent::Text { text } => json!({ "type": "text", "text": text }),
        ToolResultContent::Image { media_type, data } => json!({
            "type": "image",
            "source": { "type": "base64", "media_type": media_type, "data": data },
        }),
    }
}

#[cfg(test)]
mod tests {
    use domain::ids::ToolCallId;

    use super::*;

    fn config(model: &str) -> AnthropicConfig {
        AnthropicConfig {
            api_key: None,
            base_url: AnthropicConfig::DEFAULT_BASE_URL.into(),
            model: model.into(),
            effort: "high".into(),
            max_tokens: 64_000,
        }
    }

    fn request() -> ChatRequest {
        ChatRequest {
            system: "sys".into(),
            messages: vec![
                Message::user_text("hi"),
                Message {
                    role: Role::Assistant,
                    content: vec![
                        ContentBlock::Thinking {
                            thinking: "hmm".into(),
                            signature: Some("sig".into()),
                        },
                        ContentBlock::Opaque {
                            provider: PROVIDER_ID.into(),
                            raw: json!({ "type": "redacted_thinking", "data": "xyz" }),
                        },
                        ContentBlock::Text {
                            text: String::new(),
                        },
                        ContentBlock::ToolUse {
                            id: ToolCallId::new("t1"),
                            name: "echo".into(),
                            input: json!({ "text": "a" }),
                            input_error: None,
                        },
                    ],
                },
                Message {
                    role: Role::User,
                    content: vec![ContentBlock::ToolResult {
                        tool_use_id: ToolCallId::new("t1"),
                        content: vec![ToolResultContent::Text { text: "a".into() }],
                        is_error: false,
                    }],
                },
            ],
            tools: vec![ToolSpec {
                name: "echo".into(),
                description: "d".into(),
                input_schema: json!({ "type": "object" }),
            }],
        }
    }

    #[test]
    fn converts_history_and_preserves_provider_blocks() {
        let body = request_body(&config("claude-opus-5-5"), &request());

        assert_eq!(body["stream"], true);
        assert_eq!(body["system"][0]["text"], "sys");
        assert_eq!(body["thinking"]["type"], "adaptive");
        assert_eq!(body["output_config"]["effort"], "high");
        assert_eq!(body["tools"][0]["eager_input_streaming"], true);

        let assistant = &body["messages"][1]["content"];
        assert_eq!(
            assistant[0],
            json!({ "type": "thinking", "thinking": "hmm", "signature": "sig" })
        );
        assert_eq!(assistant[1]["type"], "redacted_thinking");
        assert_eq!(
            assistant[2]["type"], "tool_use",
            "empty text block is dropped"
        );

        let result = &body["messages"][2]["content"][0];
        assert_eq!(result["tool_use_id"], "t1");
        assert_eq!(result["content"][0]["text"], "a");
    }

    #[test]
    fn server_fallback_only_for_supported_models() {
        assert_eq!(
            request_body(&config("claude-opus-5-5"), &request())["fallbacks"],
            "default"
        );
        assert!(
            request_body(&config("claude-haiku-5-5"), &request())
                .get("fallbacks")
                .is_none()
        );
    }
}
