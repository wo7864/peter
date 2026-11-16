//! 실제 TCP 포트에 서버를 띄워 인증과 WebSocket 연결을 확인한다.
#![allow(clippy::unwrap_used)]

use std::{net::SocketAddr, sync::Arc};

use agent::{AgentConfig, AgentRuntime, SessionManager, ToolRegistry};
use api::{GuardConfig, ServerMessage, SessionInfo, WS_PROTOCOL};
use domain::{
    event::{AgentEvent, SessionEvent},
    message::{ContentBlock, Message as ChatMessage, Role},
    provider::{ChatRequest, Provider, ProviderStream, StopReason, StreamEvent, Usage},
};
use futures_util::{SinkExt, StreamExt, stream};
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest, http::HeaderValue};

const TOKEN: &str = "test-token";

/// 항상 "pong"으로 답하는 제공자.
struct PongProvider;

impl Provider for PongProvider {
    fn stream(&self, _request: ChatRequest) -> ProviderStream {
        let events = vec![
            StreamEvent::TextDelta("pong".into()),
            StreamEvent::Completed {
                message: ChatMessage {
                    role: Role::Assistant,
                    content: vec![ContentBlock::Text {
                        text: "pong".into(),
                    }],
                },
                stop: StopReason::EndTurn,
                usage: Usage::default(),
            },
        ];
        stream::iter(events.into_iter().map(Ok)).boxed()
    }
}

async fn spawn_server() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let guard = GuardConfig {
        token: TOKEN.into(),
        allowed_hosts: vec![address.to_string()],
        allowed_origins: vec!["http://localhost:5173".into()],
    };
    let sessions = Arc::new(SessionManager::new(AgentRuntime {
        provider: Arc::new(PongProvider),
        tools: ToolRegistry::new(),
        config: AgentConfig {
            system_prompt: "test".into(),
            max_iterations: 5,
        },
    }));
    tokio::spawn(api::serve(
        listener,
        guard,
        sessions,
        std::future::pending(),
    ));
    address
}

async fn connect_events(
    address: SocketAddr,
    query: &str,
) -> tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>> {
    let mut request = format!("ws://{address}/ws/events{query}")
        .into_client_request()
        .unwrap();
    request.headers_mut().insert(
        "sec-websocket-protocol",
        HeaderValue::from_str(&format!("{WS_PROTOCOL}, bearer.{TOKEN}")).unwrap(),
    );
    tokio_tungstenite::connect_async(request).await.unwrap().0
}

/// `turn_finished`가 올 때까지 세션 이벤트를 모은다.
async fn collect_turn<S>(socket: &mut S) -> Vec<SessionEvent>
where
    S: StreamExt<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
    let mut events = Vec::new();
    loop {
        if let ServerMessage::Event(event) = next_server_message(socket).await {
            let done = matches!(event.event, AgentEvent::TurnFinished { .. });
            events.push(event);
            if done {
                return events;
            }
        }
    }
}

#[tokio::test]
async fn chat_round_trip_and_replay_from_last_seq() {
    let address = spawn_server().await;
    let http = reqwest::Client::new();
    let base = format!("http://{address}");

    let session: SessionInfo = http
        .post(format!("{base}/api/sessions"))
        .bearer_auth(TOKEN)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    let mut socket = connect_events(address, &format!("?session={}", session.id)).await;
    assert!(matches!(
        next_server_message(&mut socket).await,
        ServerMessage::Hello { .. }
    ));

    let status = http
        .post(format!("{base}/api/sessions/{}/messages", session.id))
        .bearer_auth(TOKEN)
        .json(&serde_json::json!({ "text": "ping" }))
        .send()
        .await
        .unwrap()
        .status();
    assert_eq!(status, 202);

    let events = collect_turn(&mut socket).await;
    assert!(matches!(&events[0].event, AgentEvent::UserMessage { text, .. } if text == "ping"));
    assert!(
        events
            .iter()
            .any(|e| matches!(&e.event, AgentEvent::TextDelta { text } if text == "pong"))
    );

    // 끊겼다 다시 연결하면 last_seq 이후 이벤트만 다시 받는다.
    let last = events.len() as u64;
    let mut replay = connect_events(
        address,
        &format!("?session={}&last_seq={}", session.id, last - 1),
    )
    .await;
    next_server_message(&mut replay).await; // hello
    let ServerMessage::Event(event) = next_server_message(&mut replay).await else {
        panic!("expected event");
    };
    assert_eq!(event.seq, last);
}

#[tokio::test]
async fn unknown_session_is_not_found() {
    let address = spawn_server().await;
    let status = reqwest::Client::new()
        .post(format!("http://{address}/api/sessions/nope/messages"))
        .bearer_auth(TOKEN)
        .json(&serde_json::json!({ "text": "hi" }))
        .send()
        .await
        .unwrap()
        .status();
    assert_eq!(status, 404);
}

#[tokio::test]
async fn websocket_sends_hello_and_answers_ping() {
    let address = spawn_server().await;
    let mut request = format!("ws://{address}/ws/events")
        .into_client_request()
        .unwrap();
    request.headers_mut().insert(
        "sec-websocket-protocol",
        HeaderValue::from_str(&format!("{WS_PROTOCOL}, bearer.{TOKEN}")).unwrap(),
    );

    let (mut socket, response) = tokio_tungstenite::connect_async(request).await.unwrap();
    assert_eq!(
        response.headers().get("sec-websocket-protocol").unwrap(),
        WS_PROTOCOL
    );

    let hello = next_server_message(&mut socket).await;
    assert!(matches!(hello, ServerMessage::Hello { .. }));

    socket
        .send(Message::text(r#"{"type":"ping","nonce":7}"#))
        .await
        .unwrap();
    let pong = next_server_message(&mut socket).await;
    assert!(matches!(pong, ServerMessage::Pong { nonce: 7 }));
}

#[tokio::test]
async fn websocket_without_token_is_rejected() {
    let address = spawn_server().await;
    let mut request = format!("ws://{address}/ws/events")
        .into_client_request()
        .unwrap();
    request.headers_mut().insert(
        "sec-websocket-protocol",
        HeaderValue::from_static(WS_PROTOCOL),
    );

    let error = tokio_tungstenite::connect_async(request).await.unwrap_err();
    assert!(
        error.to_string().contains("401"),
        "unexpected error: {error}"
    );
}

async fn next_server_message<S>(socket: &mut S) -> ServerMessage
where
    S: StreamExt<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
    let message = socket.next().await.unwrap().unwrap();
    serde_json::from_str(message.to_text().unwrap()).unwrap()
}
