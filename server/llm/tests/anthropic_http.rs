//! 로컬 가짜 Messages API 서버로 HTTP 호출, 재시도, SSE 해석을 확인한다.
#![allow(clippy::unwrap_used)]

use std::sync::{Arc, Mutex};

use axum::{
    Router,
    extract::State,
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::post,
};
use domain::{
    message::{ContentBlock, Message},
    provider::{ChatRequest, Provider, StopReason, StreamEvent},
};
use futures_util::StreamExt;
use llm::anthropic::{AnthropicConfig, AnthropicProvider};
use serde_json::{Value, json};

#[derive(Default)]
struct Recorded {
    calls: u32,
    headers: Vec<HeaderMap>,
    bodies: Vec<Value>,
}

type Shared = Arc<Mutex<Recorded>>;

fn sse(events: &[Value]) -> String {
    events
        .iter()
        .map(|event| {
            format!(
                "event: {}\ndata: {event}\n\n",
                event["type"].as_str().unwrap()
            )
        })
        .collect()
}

/// 첫 호출은 529(과부하)로 거절하고, 두 번째부터 스트리밍 응답을 준다.
async fn messages(State(state): State<Shared>, headers: HeaderMap, body: String) -> Response {
    let mut recorded = state.lock().unwrap();
    recorded.calls += 1;
    recorded.headers.push(headers);
    recorded.bodies.push(serde_json::from_str(&body).unwrap());
    if recorded.calls == 1 {
        return (
            StatusCode::from_u16(529).unwrap(),
            [("retry-after", "0")],
            r#"{"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}"#,
        )
            .into_response();
    }
    let body = sse(&[
        json!({ "type": "message_start", "message": { "usage": { "input_tokens": 7 } } }),
        json!({ "type": "content_block_start", "index": 0, "content_block": { "type": "text", "text": "" } }),
        json!({ "type": "ping" }),
        json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "text_delta", "text": "안녕" } }),
        json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "text_delta", "text": "하세요" } }),
        json!({ "type": "content_block_stop", "index": 0 }),
        json!({ "type": "message_delta", "delta": { "stop_reason": "end_turn" }, "usage": { "output_tokens": 3 } }),
        json!({ "type": "message_stop" }),
    ]);
    ([(header::CONTENT_TYPE, "text/event-stream")], body).into_response()
}

#[tokio::test]
async fn retries_overload_then_streams_the_response() {
    let state = Shared::default();
    let app = Router::new()
        .route("/v1/messages", post(messages))
        .with_state(Arc::clone(&state));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let provider = AnthropicProvider::new(AnthropicConfig {
        api_key: Some("test-key".into()),
        base_url: format!("http://{address}"),
        model: AnthropicConfig::DEFAULT_MODEL.into(),
        effort: "high".into(),
        max_tokens: 1024,
    });
    let events: Vec<StreamEvent> = provider
        .stream(ChatRequest {
            system: "sys".into(),
            messages: vec![Message::user_text("hi")],
            tools: Vec::new(),
        })
        .map(Result::unwrap)
        .collect()
        .await;

    assert_eq!(
        events[..2],
        [
            StreamEvent::TextDelta("안녕".into()),
            StreamEvent::TextDelta("하세요".into())
        ]
    );
    let StreamEvent::Completed {
        message,
        stop,
        usage,
    } = &events[2]
    else {
        panic!("expected Completed, got {:?}", events[2]);
    };
    assert_eq!(*stop, StopReason::EndTurn);
    assert_eq!((usage.input_tokens, usage.output_tokens), (7, 3));
    assert_eq!(
        message.content,
        [ContentBlock::Text {
            text: "안녕하세요".into()
        }]
    );

    let recorded = state.lock().unwrap();
    assert_eq!(recorded.calls, 2, "the 529 response is retried");
    let headers = &recorded.headers[1];
    assert_eq!(headers["x-api-key"], "test-key");
    assert_eq!(headers["anthropic-version"], "2026-10-21");
    assert_eq!(headers["anthropic-beta"], "server-side-fallback-2026-07-01");
    assert_eq!(recorded.bodies[1]["model"], "claude-opus-5-5");
    assert_eq!(
        recorded.bodies[1]["messages"][0]["content"][0]["text"],
        "hi"
    );
}

#[tokio::test]
async fn missing_api_key_fails_without_a_request() {
    let provider = AnthropicProvider::new(AnthropicConfig {
        api_key: None,
        base_url: "http://127.0.0.1:9".into(),
        model: AnthropicConfig::DEFAULT_MODEL.into(),
        effort: "high".into(),
        max_tokens: 1024,
    });
    let first = provider
        .stream(ChatRequest {
            system: String::new(),
            messages: vec![Message::user_text("hi")],
            tools: Vec::new(),
        })
        .next()
        .await
        .unwrap();
    assert!(first.is_err());
}
