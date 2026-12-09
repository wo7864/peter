//! 개발자 도구에 해당하는 관찰: 콘솔 메시지, 네트워크 요청, 페이지에서 JavaScript 실행.

use std::collections::VecDeque;

use domain::device::DeviceError;
use serde_json::{Value, json};

use crate::cdp::Event;

/// 탭마다 남기는 최근 항목 수.
const KEEP: usize = 200;
/// 도구 결과 하나에 담는 최대 글자 수.
pub const MAX_OUTPUT: usize = 20_000;
/// 콘솔 메시지·URL 한 줄의 최대 글자 수.
const MAX_LINE: usize = 500;

#[derive(Debug, Clone)]
pub struct Request {
    pub id: String,
    pub method: String,
    pub url: String,
    pub kind: String,
    pub status: Option<u64>,
    pub error: Option<String>,
}

impl Request {
    pub fn describe(&self) -> String {
        let outcome = match (&self.error, self.status) {
            (Some(error), _) => format!("failed: {error}"),
            (None, Some(status)) => status.to_string(),
            (None, None) => "pending".to_owned(),
        };
        format!(
            "[{}] {} {} → {outcome} ({})",
            self.id,
            self.method,
            clip(&self.url, MAX_LINE),
            self.kind
        )
    }
}

/// 탭 하나(CDP 세션 하나)에서 모은 기록.
#[derive(Debug, Default)]
pub struct Log {
    pub console: VecDeque<String>,
    pub requests: VecDeque<Request>,
}

impl Log {
    pub fn record(&mut self, event: &Event) {
        let params = &event.params;
        match event.method.as_str() {
            "Runtime.consoleAPICalled" => {
                let text = params["args"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(remote_text)
                    .collect::<Vec<_>>()
                    .join(" ");
                let level = params["type"].as_str().unwrap_or("log");
                push(
                    &mut self.console,
                    format!("{level}: {}", clip(&text, MAX_LINE)),
                );
            }
            "Runtime.exceptionThrown" => {
                let text = exception_text(&params["exceptionDetails"]);
                push(
                    &mut self.console,
                    format!("error: {}", clip(&text, MAX_LINE)),
                );
            }
            "Network.requestWillBeSent" => {
                let Some(id) = params["requestId"].as_str() else {
                    return;
                };
                let url = params["request"]["url"].as_str().unwrap_or_default();
                if url.starts_with("data:") {
                    return;
                }
                push(
                    &mut self.requests,
                    Request {
                        id: id.to_owned(),
                        method: params["request"]["method"]
                            .as_str()
                            .unwrap_or("GET")
                            .to_owned(),
                        url: url.to_owned(),
                        kind: params["type"].as_str().unwrap_or("Other").to_owned(),
                        status: None,
                        error: None,
                    },
                );
            }
            "Network.responseReceived" => {
                if let Some(request) = self.request_mut(params) {
                    request.status = params["response"]["status"].as_u64();
                }
            }
            "Network.loadingFailed" => {
                if let Some(request) = self.request_mut(params) {
                    request.error = params["errorText"].as_str().map(str::to_owned);
                }
            }
            _ => {}
        }
    }

    fn request_mut(&mut self, params: &Value) -> Option<&mut Request> {
        let id = params["requestId"].as_str()?;
        self.requests
            .iter_mut()
            .rev()
            .find(|request| request.id == id)
    }
}

fn push<T>(queue: &mut VecDeque<T>, item: T) {
    if queue.len() == KEEP {
        queue.pop_front();
    }
    queue.push_back(item);
}

/// CDP `RemoteObject`를 한 줄 글자로.
fn remote_text(object: &Value) -> String {
    match object.get("value") {
        Some(Value::String(text)) => text.clone(),
        Some(value) => value.to_string(),
        None => object["unserializableValue"]
            .as_str()
            .or_else(|| object["description"].as_str())
            .or_else(|| object["type"].as_str())
            .unwrap_or_default()
            .to_owned(),
    }
}

fn exception_text(details: &Value) -> String {
    details["exception"]["description"]
        .as_str()
        .or_else(|| details["text"].as_str())
        .unwrap_or("uncaught exception")
        .to_owned()
}

/// `Runtime.evaluate` 응답을 결과 글자로 바꾼다. 페이지에서 던진 예외는 에러다.
pub fn evaluation(result: &Value) -> Result<String, DeviceError> {
    if let Some(details) = result.get("exceptionDetails") {
        return Err(DeviceError::Failed(clip(
            &exception_text(details),
            MAX_OUTPUT,
        )));
    }
    let object = &result["result"];
    let text = match object.get("value") {
        Some(value) => value.to_string(),
        None => remote_text(object),
    };
    Ok(clip(&text, MAX_OUTPUT))
}

pub fn evaluate_params(expression: &str) -> Value {
    json!({
        "expression": expression,
        "returnByValue": true,
        "awaitPromise": true,
        "replMode": true,
        "userGesture": true,
        "timeout": 15_000,
    })
}

/// `max`글자를 넘으면 자르고 표시한다.
pub fn clip(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((end, _)) => format!("{}… (truncated)", &text[..end]),
        None => text.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(method: &str, params: Value) -> Event {
        Event {
            session: Some("s".into()),
            method: method.into(),
            params,
        }
    }

    #[test]
    fn records_console_and_requests() {
        let mut log = Log::default();
        log.record(&event(
            "Runtime.consoleAPICalled",
            json!({ "type": "warn", "args": [{ "value": "n" }, { "value": 3 }] }),
        ));
        log.record(&event(
            "Network.requestWillBeSent",
            json!({ "requestId": "1", "type": "Fetch", "request": { "method": "POST", "url": "http://a/b" } }),
        ));
        log.record(&event(
            "Network.responseReceived",
            json!({ "requestId": "1", "response": { "status": 500 } }),
        ));
        assert_eq!(log.console[0], "warn: n 3");
        assert_eq!(
            log.requests[0].describe(),
            "[1] POST http://a/b → 500 (Fetch)"
        );
    }

    #[test]
    fn clips_on_character_boundaries() {
        assert_eq!(clip("가나다", 2), "가나… (truncated)");
        assert_eq!(clip("가나", 2), "가나");
    }
}
