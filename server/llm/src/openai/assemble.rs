//! Chat Completions 스트림 청크를 받아 델타를 내보내고, 끝나면 assistant 메시지 전체를 조립한다.

use std::time::{SystemTime, UNIX_EPOCH};

use domain::{
    ids::ToolCallId,
    message::{ContentBlock, Message, Role},
    provider::{ProviderError, StopReason, StreamEvent, Usage},
};
use serde_json::Value;

use crate::tool_input::parse_tool_input;

#[derive(Default)]
pub struct Assembler {
    thinking: String,
    text: String,
    calls: Vec<Call>,
    usage: Usage,
    finish_reason: Option<String>,
}

struct Call {
    id: ToolCallId,
    name: String,
    arguments: String,
}

impl Assembler {
    /// SSE `data` 한 건을 처리한다. `[DONE]`이 오면 `Completed`를 낸다.
    pub fn on_event(&mut self, data: &str) -> Result<Vec<StreamEvent>, ProviderError> {
        if data.trim() == "[DONE]" {
            return Ok(vec![self.finish()]);
        }
        let chunk: Value = serde_json::from_str(data)
            .map_err(|error| ProviderError::Stream(format!("invalid chunk JSON: {error}")))?;
        if let Some(error) = chunk.get("error") {
            return Err(ProviderError::Stream(
                error["message"]
                    .as_str()
                    .map_or_else(|| error.to_string(), str::to_owned),
            ));
        }
        self.read_usage(&chunk["usage"]);

        let mut outputs = Vec::new();
        let Some(choice) = chunk["choices"].get(0) else {
            return Ok(outputs);
        };
        let delta = &choice["delta"];
        // 추론 모델을 띄우는 호환 서버(Ollama 등)는 사고 과정을 따로 준다.
        for key in ["reasoning_content", "reasoning"] {
            if let Some(piece) = delta[key].as_str().filter(|piece| !piece.is_empty()) {
                self.thinking.push_str(piece);
                outputs.push(StreamEvent::ThinkingDelta(piece.to_owned()));
            }
        }
        if let Some(piece) = delta["content"].as_str().filter(|piece| !piece.is_empty()) {
            self.text.push_str(piece);
            outputs.push(StreamEvent::TextDelta(piece.to_owned()));
        }
        if let Some(calls) = delta["tool_calls"].as_array() {
            for call in calls {
                outputs.extend(self.apply_tool_call(call));
            }
        }
        if let Some(reason) = choice["finish_reason"].as_str() {
            self.finish_reason = Some(reason.to_owned());
        }
        Ok(outputs)
    }

    /// `[DONE]` 없이 스트림이 끝났을 때, 종료 사유를 이미 받았으면 그대로 마무리한다.
    pub fn finish_without_done(&mut self) -> Option<StreamEvent> {
        self.finish_reason.is_some().then(|| self.finish())
    }

    /// 첫 조각에 `id`와 이름이, 이어지는 조각에 인자 일부가 온다. `index`가 없으면 새 호출로 본다.
    fn apply_tool_call(&mut self, delta: &Value) -> Option<StreamEvent> {
        let index = delta["index"]
            .as_u64()
            .and_then(|index| usize::try_from(index).ok())
            .unwrap_or(self.calls.len());
        while self.calls.len() <= index {
            self.calls.push(Call {
                id: ToolCallId::new(fallback_id(self.calls.len())),
                name: String::new(),
                arguments: String::new(),
            });
        }
        let call = &mut self.calls[index];
        if let Some(id) = delta["id"].as_str().filter(|id| !id.is_empty()) {
            call.id = ToolCallId::new(id);
        }
        let function = &delta["function"];
        match &function["arguments"] {
            Value::String(piece) => call.arguments.push_str(piece),
            Value::Null => {}
            // 인자를 문자열이 아닌 객체로 주는 서버도 있다.
            other => call.arguments.push_str(&other.to_string()),
        }
        let name = function["name"].as_str().filter(|name| !name.is_empty())?;
        let announce = call.name.is_empty();
        call.name = name.to_owned();
        announce.then(|| StreamEvent::ToolCallStarted {
            id: call.id.clone(),
            name: call.name.clone(),
        })
    }

    fn read_usage(&mut self, usage: &Value) {
        let read = |value: &Value| value.as_u64().and_then(|n| u32::try_from(n).ok());
        let Some(prompt) = read(&usage["prompt_tokens"]) else {
            return;
        };
        // 도메인의 `input_tokens`는 캐시에서 읽은 토큰을 뺀 값이다(Anthropic과 같은 기준).
        let cached = read(&usage["prompt_tokens_details"]["cached_tokens"]).unwrap_or(0);
        self.usage.input_tokens = prompt.saturating_sub(cached);
        self.usage.cache_read_input_tokens = cached;
        self.usage.output_tokens = read(&usage["completion_tokens"]).unwrap_or(0);
    }

    fn finish(&mut self) -> StreamEvent {
        let mut content = Vec::new();
        let thinking = std::mem::take(&mut self.thinking);
        if !thinking.is_empty() {
            content.push(ContentBlock::Thinking {
                thinking,
                signature: None,
            });
        }
        let text = std::mem::take(&mut self.text);
        if !text.is_empty() {
            content.push(ContentBlock::Text { text });
        }
        let calls = std::mem::take(&mut self.calls);
        let has_calls = !calls.is_empty();
        content.extend(calls.into_iter().map(|call| {
            let (input, input_error) = parse_tool_input(&call.arguments);
            ContentBlock::ToolUse {
                id: call.id,
                name: call.name,
                input,
                input_error,
            }
        }));
        let stop = match self.finish_reason.take().as_deref() {
            // 도구를 호출하고도 `stop`으로 끝내는 호환 서버가 있다.
            Some("stop") | None if has_calls => StopReason::ToolUse,
            Some("stop") | None => StopReason::EndTurn,
            Some("tool_calls" | "function_call") => StopReason::ToolUse,
            Some("length") => StopReason::MaxTokens,
            Some("content_filter") => StopReason::Refusal,
            Some(other) => StopReason::Other(other.to_owned()),
        };
        StreamEvent::Completed {
            message: Message {
                role: Role::Assistant,
                content,
            },
            stop,
            usage: self.usage,
        }
    }
}

/// 서버가 호출 id를 주지 않을 때 쓸 id. 이력 안에서 겹치지 않으면 된다.
fn fallback_id(index: usize) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    format!("call_{nanos:x}_{index}")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn feed(chunks: &[&str]) -> Vec<StreamEvent> {
        let mut assembler = Assembler::default();
        chunks
            .iter()
            .flat_map(|chunk| assembler.on_event(chunk).unwrap())
            .collect()
    }

    fn chunk(delta: Value, finish: Option<&str>) -> String {
        json!({ "choices": [{ "index": 0, "delta": delta, "finish_reason": finish }] }).to_string()
    }

    #[test]
    fn assembles_text_and_streamed_tool_calls() {
        let chunks = [
            chunk(json!({ "role": "assistant", "content": "" }), None),
            chunk(json!({ "reasoning": "think" }), None),
            chunk(json!({ "content": "Hel" }), None),
            chunk(json!({ "content": "lo" }), None),
            chunk(
                json!({ "tool_calls": [{ "index": 0, "id": "call_a", "type": "function", "function": { "name": "echo", "arguments": "" } }] }),
                None,
            ),
            chunk(
                json!({ "tool_calls": [{ "index": 0, "function": { "arguments": "{\"text\":" } }] }),
                None,
            ),
            chunk(
                json!({ "tool_calls": [{ "index": 0, "function": { "arguments": "\"hi\"}" } }] }),
                None,
            ),
            chunk(
                json!({ "tool_calls": [{ "index": 1, "id": "call_b", "function": { "name": "sleep", "arguments": "{}" } }] }),
                None,
            ),
            chunk(json!({}), Some("tool_calls")),
            json!({ "choices": [], "usage": { "prompt_tokens": 100, "completion_tokens": 9, "prompt_tokens_details": { "cached_tokens": 40 } } }).to_string(),
            "[DONE]".to_owned(),
        ];
        let refs: Vec<&str> = chunks.iter().map(String::as_str).collect();
        let outputs = feed(&refs);

        assert_eq!(outputs[0], StreamEvent::ThinkingDelta("think".into()));
        assert_eq!(outputs[1], StreamEvent::TextDelta("Hel".into()));
        assert!(
            matches!(&outputs[3], StreamEvent::ToolCallStarted { id, name } if id.as_str() == "call_a" && name == "echo")
        );
        assert!(
            matches!(&outputs[4], StreamEvent::ToolCallStarted { name, .. } if name == "sleep")
        );

        let StreamEvent::Completed {
            message,
            stop,
            usage,
        } = outputs.last().unwrap()
        else {
            panic!("expected Completed");
        };
        assert_eq!(*stop, StopReason::ToolUse);
        assert_eq!(usage.input_tokens, 60);
        assert_eq!(usage.cache_read_input_tokens, 40);
        assert_eq!(usage.output_tokens, 9);
        assert_eq!(
            message.content,
            vec![
                ContentBlock::Thinking {
                    thinking: "think".into(),
                    signature: None
                },
                ContentBlock::Text {
                    text: "Hello".into()
                },
                ContentBlock::ToolUse {
                    id: ToolCallId::new("call_a"),
                    name: "echo".into(),
                    input: json!({ "text": "hi" }),
                    input_error: None,
                },
                ContentBlock::ToolUse {
                    id: ToolCallId::new("call_b"),
                    name: "sleep".into(),
                    input: json!({}),
                    input_error: None,
                },
            ]
        );
    }

    #[test]
    fn whole_tool_call_without_index_and_stop_reason() {
        // Ollama처럼 호출 하나를 통째로 주고 `stop`으로 끝내는 경우.
        let chunks = [
            chunk(
                json!({ "tool_calls": [{ "function": { "name": "echo", "arguments": { "text": "a" } } }] }),
                Some("stop"),
            ),
            "[DONE]".to_owned(),
        ];
        let refs: Vec<&str> = chunks.iter().map(String::as_str).collect();
        let outputs = feed(&refs);
        let StreamEvent::Completed { message, stop, .. } = outputs.last().unwrap() else {
            panic!("expected Completed");
        };
        assert_eq!(*stop, StopReason::ToolUse);
        let ContentBlock::ToolUse { id, input, .. } = &message.content[0] else {
            panic!("expected tool_use");
        };
        assert!(id.as_str().starts_with("call_"));
        assert_eq!(*input, json!({ "text": "a" }));
    }

    #[test]
    fn length_finish_and_error_chunk() {
        let mut assembler = Assembler::default();
        assembler
            .on_event(&chunk(json!({ "content": "x" }), Some("length")))
            .unwrap();
        let Some(StreamEvent::Completed { stop, .. }) = assembler.finish_without_done() else {
            panic!("expected Completed");
        };
        assert_eq!(stop, StopReason::MaxTokens);

        let error = Assembler::default()
            .on_event(&json!({ "error": { "message": "model not found" } }).to_string())
            .unwrap_err();
        assert!(error.to_string().contains("model not found"));
    }
}
