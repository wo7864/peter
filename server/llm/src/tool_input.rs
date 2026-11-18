//! 스트리밍으로 받은 도구 인자 JSON 해석.

use serde_json::{Map, Value};

/// 스트리밍된 인자는 검증되지 않으므로 직접 해석한다. 객체가 아니면 실패로 본다.
pub fn parse_tool_input(json: &str) -> (Value, Option<String>) {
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
