//! SSE 이벤트를 받아 델타를 내보내고, 끝나면 assistant 메시지 전체를 조립한다.

use domain::{
    ids::ToolCallId,
    message::{ContentBlock, Message, Role},
    provider::{ProviderError, StopReason, StreamEvent, Usage},
};
use serde_json::{Map, Value};

use super::wire::PROVIDER_ID;

#[derive(Default)]
pub struct Assembler {
    blocks: Vec<Option<Block>>,
    usage: Usage,
    stop: Option<StopReason>,
}

enum Block {
    Text(String),
    Thinking {
        thinking: String,
        signature: Option<String>,
    },
    ToolUse {
        id: ToolCallId,
        name: String,
        json: String,
    },
    /// 도메인이 모르는 블록. 시작 시점의 원문을 그대로 보존한다.
    Other(Value),
}

impl Assembler {
    /// SSE `data` 한 건을 처리한다. 이벤트 이름 대신 본문의 `type`으로 분기한다.
    pub fn on_event(&mut self, data: &str) -> Result<Vec<StreamEvent>, ProviderError> {
        let event: Value = serde_json::from_str(data)
            .map_err(|error| ProviderError::Stream(format!("invalid event JSON: {error}")))?;

        match event["type"].as_str().unwrap_or_default() {
            "message_start" => {
                self.read_usage(&event["message"]["usage"]);
                Ok(Vec::new())
            }
            "content_block_start" => Ok(self.start_block(&event).into_iter().collect()),
            "content_block_delta" => Ok(self.apply_delta(&event).into_iter().collect()),
            "message_delta" => {
                if let Some(reason) = event["delta"]["stop_reason"].as_str() {
                    self.stop = Some(stop_reason(reason));
                }
                self.read_usage(&event["usage"]);
                Ok(Vec::new())
            }
            "message_stop" => Ok(vec![self.finish()]),
            "error" => Err(ProviderError::Stream(
                event["error"]["message"]
                    .as_str()
                    .unwrap_or("unknown stream error")
                    .to_owned(),
            )),
            // ping, content_block_stop 등은 따로 처리할 것이 없다.
            _ => Ok(Vec::new()),
        }
    }

    fn start_block(&mut self, event: &Value) -> Option<StreamEvent> {
        let index = usize::try_from(event["index"].as_u64()?).ok()?;
        let block = &event["content_block"];
        let (state, output) = match block["type"].as_str().unwrap_or_default() {
            "text" => (Block::Text(string(&block["text"])), None),
            "thinking" => (
                Block::Thinking {
                    thinking: string(&block["thinking"]),
                    signature: block["signature"].as_str().map(str::to_owned),
                },
                None,
            ),
            "tool_use" => {
                let id = ToolCallId::new(string(&block["id"]));
                let name = string(&block["name"]);
                let started = StreamEvent::ToolCallStarted {
                    id: id.clone(),
                    name: name.clone(),
                };
                (
                    Block::ToolUse {
                        id,
                        name,
                        json: String::new(),
                    },
                    Some(started),
                )
            }
            _ => (Block::Other(block.clone()), None),
        };
        if self.blocks.len() <= index {
            self.blocks.resize_with(index + 1, || None);
        }
        self.blocks[index] = Some(state);
        output
    }

    fn apply_delta(&mut self, event: &Value) -> Option<StreamEvent> {
        let index = usize::try_from(event["index"].as_u64()?).ok()?;
        let delta = &event["delta"];
        let block = self.blocks.get_mut(index)?.as_mut()?;
        match (delta["type"].as_str().unwrap_or_default(), block) {
            ("text_delta", Block::Text(text)) => {
                let piece = string(&delta["text"]);
                text.push_str(&piece);
                Some(StreamEvent::TextDelta(piece))
            }
            ("thinking_delta", Block::Thinking { thinking, .. }) => {
                let piece = string(&delta["thinking"]);
                thinking.push_str(&piece);
                Some(StreamEvent::ThinkingDelta(piece))
            }
            ("signature_delta", Block::Thinking { signature, .. }) => {
                *signature = Some(string(&delta["signature"]));
                None
            }
            ("input_json_delta", Block::ToolUse { json, .. }) => {
                json.push_str(delta["partial_json"].as_str().unwrap_or_default());
                None
            }
            _ => None,
        }
    }

    fn read_usage(&mut self, usage: &Value) {
        let read = |key: &str| usage[key].as_u64().and_then(|n| u32::try_from(n).ok());
        if let Some(n) = read("input_tokens") {
            self.usage.input_tokens = n;
        }
        if let Some(n) = read("output_tokens") {
            self.usage.output_tokens = n;
        }
        if let Some(n) = read("cache_read_input_tokens") {
            self.usage.cache_read_input_tokens = n;
        }
        if let Some(n) = read("cache_creation_input_tokens") {
            self.usage.cache_creation_input_tokens = n;
        }
    }

    fn finish(&mut self) -> StreamEvent {
        let content = std::mem::take(&mut self.blocks)
            .into_iter()
            .flatten()
            .map(into_content)
            .collect();
        StreamEvent::Completed {
            message: Message {
                role: Role::Assistant,
                content,
            },
            stop: self.stop.take().unwrap_or(StopReason::EndTurn),
            usage: self.usage,
        }
    }
}

fn into_content(block: Block) -> ContentBlock {
    match block {
        Block::Text(text) => ContentBlock::Text { text },
        Block::Thinking {
            thinking,
            signature,
        } => ContentBlock::Thinking {
            thinking,
            signature,
        },
        Block::ToolUse { id, name, json } => {
            let (input, input_error) = parse_tool_input(&json);
            ContentBlock::ToolUse {
                id,
                name,
                input,
                input_error,
            }
        }
        Block::Other(raw) => ContentBlock::Opaque {
            provider: PROVIDER_ID.into(),
            raw,
        },
    }
}

/// 스트리밍된 인자는 검증되지 않으므로 직접 해석한다. 객체가 아니면 실패로 본다.
fn parse_tool_input(json: &str) -> (Value, Option<String>) {
    if json.trim().is_empty() {
        return (Value::Object(Map::new()), None);
    }
    match serde_json::from_str::<Value>(json) {
        Ok(value @ Value::Object(_)) => (value, None),
        Ok(_) => (
            Value::Object(Map::new()),
            Some("input is not a JSON object".into()),
        ),
        Err(error) => (Value::Object(Map::new()), Some(error.to_string())),
    }
}

fn stop_reason(reason: &str) -> StopReason {
    match reason {
        "end_turn" | "stop_sequence" => StopReason::EndTurn,
        "tool_use" => StopReason::ToolUse,
        "max_tokens" => StopReason::MaxTokens,
        "refusal" => StopReason::Refusal,
        other => StopReason::Other(other.to_owned()),
    }
}

fn string(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn feed(events: &[Value]) -> Vec<StreamEvent> {
        let mut assembler = Assembler::default();
        events
            .iter()
            .flat_map(|event| assembler.on_event(&event.to_string()).unwrap())
            .collect()
    }

    fn start(index: u64, block: Value) -> Value {
        json!({ "type": "content_block_start", "index": index, "content_block": block })
    }

    fn delta(index: u64, delta: Value) -> Value {
        json!({ "type": "content_block_delta", "index": index, "delta": delta })
    }

    #[test]
    fn assembles_thinking_text_and_tool_use() {
        let outputs = feed(&[
            json!({ "type": "message_start", "message": { "usage": { "input_tokens": 10, "cache_read_input_tokens": 4 } } }),
            start(0, json!({ "type": "thinking", "thinking": "" })),
            delta(0, json!({ "type": "thinking_delta", "thinking": "plan" })),
            delta(0, json!({ "type": "signature_delta", "signature": "sig" })),
            start(1, json!({ "type": "text", "text": "" })),
            delta(1, json!({ "type": "text_delta", "text": "Hel" })),
            delta(1, json!({ "type": "text_delta", "text": "lo" })),
            start(
                2,
                json!({ "type": "tool_use", "id": "toolu_1", "name": "echo", "input": {} }),
            ),
            delta(
                2,
                json!({ "type": "input_json_delta", "partial_json": "{\"text\":" }),
            ),
            delta(
                2,
                json!({ "type": "input_json_delta", "partial_json": "\"hi\"}" }),
            ),
            start(3, json!({ "type": "redacted_thinking", "data": "xyz" })),
            json!({ "type": "message_delta", "delta": { "stop_reason": "tool_use" }, "usage": { "output_tokens": 42 } }),
            json!({ "type": "message_stop" }),
        ]);

        assert_eq!(outputs[0], StreamEvent::ThinkingDelta("plan".into()));
        assert_eq!(outputs[1], StreamEvent::TextDelta("Hel".into()));
        assert!(matches!(&outputs[3], StreamEvent::ToolCallStarted { name, .. } if name == "echo"));

        let StreamEvent::Completed {
            message,
            stop,
            usage,
        } = outputs.last().unwrap()
        else {
            panic!("expected Completed");
        };
        assert_eq!(*stop, StopReason::ToolUse);
        assert_eq!(usage.input_tokens, 10);
        assert_eq!(usage.output_tokens, 42);
        assert_eq!(usage.cache_read_input_tokens, 4);
        assert_eq!(
            message.content,
            vec![
                ContentBlock::Thinking {
                    thinking: "plan".into(),
                    signature: Some("sig".into())
                },
                ContentBlock::Text {
                    text: "Hello".into()
                },
                ContentBlock::ToolUse {
                    id: ToolCallId::new("toolu_1"),
                    name: "echo".into(),
                    input: json!({ "text": "hi" }),
                    input_error: None,
                },
                ContentBlock::Opaque {
                    provider: PROVIDER_ID.into(),
                    raw: json!({ "type": "redacted_thinking", "data": "xyz" }),
                },
            ]
        );
    }

    #[test]
    fn truncated_tool_input_is_reported_not_guessed() {
        let outputs = feed(&[
            start(
                0,
                json!({ "type": "tool_use", "id": "t", "name": "echo", "input": {} }),
            ),
            delta(
                0,
                json!({ "type": "input_json_delta", "partial_json": "{\"text\": \"hi" }),
            ),
            json!({ "type": "message_delta", "delta": { "stop_reason": "max_tokens" }, "usage": {} }),
            json!({ "type": "message_stop" }),
        ]);
        let StreamEvent::Completed { message, stop, .. } = outputs.last().unwrap() else {
            panic!("expected Completed");
        };
        assert_eq!(*stop, StopReason::MaxTokens);
        let ContentBlock::ToolUse {
            input, input_error, ..
        } = &message.content[0]
        else {
            panic!("expected tool_use");
        };
        assert_eq!(*input, json!({}));
        assert!(input_error.is_some());
    }

    #[test]
    fn error_event_fails_the_stream() {
        let mut assembler = Assembler::default();
        let error = assembler
            .on_event(&json!({ "type": "error", "error": { "type": "overloaded_error", "message": "Overloaded" } }).to_string())
            .unwrap_err();
        assert!(error.to_string().contains("Overloaded"));
    }
}
