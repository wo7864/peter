//! 도메인 요청을 Chat Completions 요청 본문으로 변환한다.
//!
//! - 도구 결과는 `tool` 역할 메시지로 보낸다. 이 메시지에는 이미지를 넣을 수 없어서,
//!   결과에 딸린 이미지는 바로 뒤 `user` 메시지에 data URL로 붙인다.
//! - 비전을 지원하지 않는 모델에는 이미지를 빼고 그 자리에 안내 글을 넣는다.
//! - 사고 과정과 다른 제공자의 고유 블록은 이 API로 돌려보낼 수 없어서 뺀다.

use domain::{
    message::{ContentBlock, Message, Role, ToolResultContent},
    provider::{ChatRequest, ToolSpec},
};
use serde_json::{Map, Value, json};

use super::OpenAiConfig;

/// 비전 미지원 모델에 이미지 대신 보내는 글.
pub const IMAGE_OMITTED: &str =
    "[Image omitted: this model cannot see images. Use the UI tree to observe the screen.]";

pub fn request_body(config: &OpenAiConfig, request: &ChatRequest) -> Value {
    let mut body = Map::new();
    body.insert("model".into(), json!(config.model));
    body.insert("stream".into(), json!(true));
    body.insert("stream_options".into(), json!({ "include_usage": true }));
    body.insert(
        "messages".into(),
        Value::Array(messages(&request.system, &request.messages, config.vision)),
    );
    if !request.tools.is_empty() {
        body.insert(
            "tools".into(),
            Value::Array(request.tools.iter().map(tool).collect()),
        );
    }
    if let Some(effort) = &config.effort {
        body.insert("reasoning_effort".into(), json!(effort));
    }
    if let Some(max_tokens) = config.max_tokens {
        body.insert("max_completion_tokens".into(), json!(max_tokens));
    }
    Value::Object(body)
}

fn tool(spec: &ToolSpec) -> Value {
    json!({
        "type": "function",
        "function": {
            "name": spec.name,
            "description": spec.description,
            "parameters": spec.input_schema,
        },
    })
}

fn messages(system: &str, history: &[Message], vision: bool) -> Vec<Value> {
    let mut out = vec![json!({ "role": "system", "content": system })];
    for message in history {
        match message.role {
            Role::User => user(message, vision, &mut out),
            Role::Assistant => out.push(assistant(message)),
        }
    }
    out
}

fn user(message: &Message, vision: bool, out: &mut Vec<Value>) {
    let mut parts = Vec::new();
    for block in &message.content {
        match block {
            ContentBlock::Text { text } if !text.is_empty() => {
                parts.push(json!({ "type": "text", "text": text }));
            }
            ContentBlock::ToolResult {
                tool_use_id,
                content,
                is_error,
            } => {
                let mut texts = Vec::new();
                let mut images = Vec::new();
                for part in content {
                    match part {
                        ToolResultContent::Text { text } => texts.push(text.clone()),
                        ToolResultContent::Image { .. } if !vision => {
                            texts.push(IMAGE_OMITTED.to_owned());
                        }
                        ToolResultContent::Image { media_type, data } => {
                            images.push(json!({
                                "type": "image_url",
                                "image_url": { "url": format!("data:{media_type};base64,{data}") },
                            }));
                        }
                    }
                }
                if !images.is_empty() {
                    texts.push("(The image is attached in the next user message.)".into());
                    parts.push(json!({
                        "type": "text",
                        "text": format!("Image from tool call {tool_use_id}:"),
                    }));
                    parts.extend(images);
                }
                let mut text = texts.join("\n");
                if *is_error {
                    text = format!("Error: {text}");
                }
                out.push(json!({
                    "role": "tool",
                    "tool_call_id": tool_use_id,
                    "content": text,
                }));
            }
            _ => {}
        }
    }
    if parts.is_empty() {
        return;
    }
    // 글만 있으면 문자열로 보낸다. 배열 콘텐츠를 모르는 호환 서버가 있다.
    let content = if parts.iter().all(|part| part["type"] == "text") {
        let texts: Vec<&str> = parts
            .iter()
            .filter_map(|part| part["text"].as_str())
            .collect();
        json!(texts.join("\n\n"))
    } else {
        Value::Array(parts)
    };
    out.push(json!({ "role": "user", "content": content }));
}

fn assistant(message: &Message) -> Value {
    let text: String = message
        .content
        .iter()
        .filter_map(|block| match block {
            ContentBlock::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    let calls: Vec<Value> = message
        .tool_uses()
        .map(|call| {
            json!({
                "id": call.id,
                "type": "function",
                "function": { "name": call.name, "arguments": call.input.to_string() },
            })
        })
        .collect();
    let mut value = json!({ "role": "assistant", "content": text });
    if !calls.is_empty() {
        value["tool_calls"] = Value::Array(calls);
    }
    value
}

#[cfg(test)]
mod tests {
    use domain::ids::ToolCallId;

    use super::*;

    fn config(vision: bool) -> OpenAiConfig {
        OpenAiConfig {
            api_key: None,
            base_url: OpenAiConfig::DEFAULT_BASE_URL.into(),
            model: "m".into(),
            effort: Some("low".into()),
            max_tokens: Some(1000),
            vision,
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
                            signature: None,
                        },
                        ContentBlock::Text {
                            text: "looking".into(),
                        },
                        ContentBlock::ToolUse {
                            id: ToolCallId::new("c1"),
                            name: "shot".into(),
                            input: json!({ "x": 1 }),
                            input_error: None,
                        },
                    ],
                },
                Message {
                    role: Role::User,
                    content: vec![
                        ContentBlock::ToolResult {
                            tool_use_id: ToolCallId::new("c1"),
                            content: vec![
                                ToolResultContent::Text {
                                    text: "done".into(),
                                },
                                ToolResultContent::Image {
                                    media_type: "image/png".into(),
                                    data: "AAAA".into(),
                                },
                            ],
                            is_error: false,
                        },
                        ContentBlock::Text {
                            text: "also this".into(),
                        },
                    ],
                },
            ],
            tools: vec![ToolSpec {
                name: "shot".into(),
                description: "d".into(),
                input_schema: json!({ "type": "object" }),
            }],
        }
    }

    #[test]
    fn converts_history_with_tool_calls_and_images() {
        let body = request_body(&config(true), &request());

        assert_eq!(body["stream_options"]["include_usage"], true);
        assert_eq!(body["reasoning_effort"], "low");
        assert_eq!(body["max_completion_tokens"], 1000);
        assert_eq!(body["tools"][0]["function"]["name"], "shot");

        let messages = body["messages"].as_array().unwrap();
        assert_eq!(messages[0], json!({ "role": "system", "content": "sys" }));
        assert_eq!(messages[1], json!({ "role": "user", "content": "hi" }));

        let assistant = &messages[2];
        assert_eq!(assistant["content"], "looking", "thinking is dropped");
        assert_eq!(assistant["tool_calls"][0]["id"], "c1");
        assert_eq!(
            assistant["tool_calls"][0]["function"]["arguments"],
            "{\"x\":1}"
        );

        assert_eq!(messages[3]["role"], "tool");
        assert_eq!(messages[3]["tool_call_id"], "c1");
        assert!(
            messages[3]["content"]
                .as_str()
                .unwrap()
                .starts_with("done\n")
        );

        let follow_up = messages[4]["content"].as_array().unwrap();
        assert_eq!(
            follow_up[1]["image_url"]["url"],
            "data:image/png;base64,AAAA"
        );
        assert_eq!(follow_up[2]["text"], "also this");
        assert_eq!(messages.len(), 5);
    }

    #[test]
    fn images_become_a_note_without_vision() {
        let body = request_body(&config(false), &request());
        let messages = body["messages"].as_array().unwrap();
        assert_eq!(messages[3]["content"], format!("done\n{IMAGE_OMITTED}"));
        assert_eq!(
            messages[4],
            json!({ "role": "user", "content": "also this" })
        );
        assert!(!body.to_string().contains("AAAA"));
    }

    #[test]
    fn error_results_are_marked() {
        let request = ChatRequest {
            system: String::new(),
            messages: vec![Message {
                role: Role::User,
                content: vec![ContentBlock::ToolResult {
                    tool_use_id: ToolCallId::new("c"),
                    content: vec![ToolResultContent::Text {
                        text: "boom".into(),
                    }],
                    is_error: true,
                }],
            }],
            tools: Vec::new(),
        };
        let body = request_body(&config(true), &request);
        assert_eq!(body["messages"][1]["content"], "Error: boom");
        assert!(body.get("tools").is_none());
    }
}
