//! 로컬 가짜 Chat Completions·Ollama 서버로 HTTP 호출, 재시도, SSE 해석, 능력 확인을 확인한다.
#![allow(clippy::unwrap_used)]

use std::sync::{Arc, Mutex};

use axum::{
    Json, Router,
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
use llm::{
    ollama::{OllamaConfig, OllamaProvider},
    openai::{OpenAiConfig, OpenAiProvider},
};
use serde_json::{Value, json};

#[derive(Default)]
struct Recorded {
    calls: u32,
    headers: Vec<HeaderMap>,
    bodies: Vec<Value>,
}

type Shared = Arc<Mutex<Recorded>>;

fn sse(chunks: &[Value]) -> String {
    let mut body: String = chunks
        .iter()
        .map(|chunk| format!("data: {chunk}\n\n"))
        .collect();
    body.push_str("data: [DONE]\n\n");
    body
}

/// 첫 호출은 429로 거절하고, 두 번째부터 스트리밍 응답을 준다.
async fn completions(State(state): State<Shared>, headers: HeaderMap, body: String) -> Response {
    let mut recorded = state.lock().unwrap();
    recorded.calls += 1;
    recorded.headers.push(headers);
    recorded.bodies.push(serde_json::from_str(&body).unwrap());
    if recorded.calls == 1 {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            [("retry-after", "0")],
            r#"{"error":{"message":"Rate limit"}}"#,
        )
            .into_response();
    }
    let body = sse(&[
        json!({ "choices": [{ "index": 0, "delta": { "role": "assistant", "content": "안녕" }, "finish_reason": null }] }),
        json!({ "choices": [{ "index": 0, "delta": { "content": "하세요" }, "finish_reason": "stop" }] }),
        json!({ "choices": [], "usage": { "prompt_tokens": 7, "completion_tokens": 3 } }),
    ]);
    ([(header::CONTENT_TYPE, "text/event-stream")], body).into_response()
}

async fn show(Json(body): Json<Value>) -> Response {
    if body["model"] == "llava" {
        Json(json!({ "capabilities": ["completion", "vision", "tools"] })).into_response()
    } else {
        (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "model not found" })),
        )
            .into_response()
    }
}

async fn serve(state: Shared) -> String {
    let app = Router::new()
        .route("/v1/chat/completions", post(completions))
        .route("/api/show", post(show))
        .with_state(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{address}")
}

fn request() -> ChatRequest {
    ChatRequest {
        system: "sys".into(),
        messages: vec![Message::user_text("hi")],
        tools: Vec::new(),
    }
}

#[tokio::test]
async fn retries_rate_limit_then_streams_the_response() {
    let state = Shared::default();
    let base = serve(Arc::clone(&state)).await;

    let provider = OpenAiProvider::new(OpenAiConfig {
        api_key: Some("test-key".into()),
        base_url: format!("{base}/v1"),
        model: "gpt-test".into(),
        effort: None,
        max_tokens: None,
        vision: true,
    });
    let events: Vec<StreamEvent> = provider
        .stream(request())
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
    assert_eq!(recorded.calls, 2, "the 429 response is retried");
    assert_eq!(recorded.headers[1]["authorization"], "Bearer test-key");
    assert_eq!(recorded.bodies[1]["model"], "gpt-test");
    assert_eq!(recorded.bodies[1]["messages"][1]["content"], "hi");
}

#[tokio::test]
async fn openai_without_key_fails_without_a_request() {
    let provider = OpenAiProvider::new(OpenAiConfig {
        api_key: None,
        base_url: "http://127.0.0.1:9".into(),
        model: "gpt-test".into(),
        effort: None,
        max_tokens: None,
        vision: true,
    });
    let first = provider.stream(request()).next().await.unwrap();
    assert!(first.unwrap_err().to_string().contains("OPENAI_API_KEY"));
}

#[tokio::test]
async fn ollama_reads_vision_from_the_server_and_needs_no_key() {
    let state = Shared::default();
    let base = serve(Arc::clone(&state)).await;

    let vision = OllamaProvider::new(OllamaConfig {
        base_url: base.clone(),
        model: "llava".into(),
        vision: None,
    })
    .await;
    assert!(vision.vision());

    let unknown = OllamaProvider::new(OllamaConfig {
        base_url: base.clone(),
        model: "missing".into(),
        vision: None,
    })
    .await;
    assert!(
        !unknown.vision(),
        "unknown capabilities fall back to no vision"
    );

    // 첫 호출은 429라서 재시도 후 응답이 온다.
    let events: Vec<StreamEvent> = unknown
        .stream(request())
        .map(Result::unwrap)
        .collect()
        .await;
    assert!(matches!(events.last(), Some(StreamEvent::Completed { .. })));
    let recorded = state.lock().unwrap();
    assert!(recorded.headers[1].get("authorization").is_none());
    assert_eq!(recorded.bodies[1]["model"], "missing");
}
