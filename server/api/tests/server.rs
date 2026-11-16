//! 실제 TCP 포트에 서버를 띄워 인증과 WebSocket 연결을 확인한다.
#![allow(clippy::unwrap_used)]

use std::net::SocketAddr;

use api::{GuardConfig, ServerMessage, WS_PROTOCOL};
use futures_util::{SinkExt, StreamExt};
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest, http::HeaderValue};

const TOKEN: &str = "test-token";

async fn spawn_server() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let guard = GuardConfig {
        token: TOKEN.into(),
        allowed_hosts: vec![address.to_string()],
        allowed_origins: vec!["http://localhost:5173".into()],
    };
    tokio::spawn(api::serve(listener, guard, std::future::pending()));
    address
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
