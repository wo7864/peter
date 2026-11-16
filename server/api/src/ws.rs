//! 이벤트 WebSocket. M0에서는 연결 확인(hello)과 ping/pong만 처리한다.

use axum::{
    extract::ws::{Message, WebSocket, WebSocketUpgrade},
    response::Response,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// 서버가 선택하는 WebSocket 서브프로토콜. 클라이언트는 이것과 `bearer.<토큰>`을 함께 보낸다.
pub const WS_PROTOCOL: &str = "agent.v1";

#[derive(Debug, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
#[ts(export)]
pub enum ServerMessage {
    Hello { server_version: String },
    Pong { nonce: u32 },
}

#[derive(Debug, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
#[ts(export)]
pub enum ClientMessage {
    Ping { nonce: u32 },
}

pub async fn events(upgrade: WebSocketUpgrade) -> Response {
    upgrade.protocols([WS_PROTOCOL]).on_upgrade(serve)
}

async fn serve(mut socket: WebSocket) {
    let hello = ServerMessage::Hello {
        server_version: env!("CARGO_PKG_VERSION").to_owned(),
    };
    if send(&mut socket, &hello).await.is_err() {
        return;
    }

    while let Some(Ok(message)) = socket.recv().await {
        let Message::Text(text) = message else {
            continue;
        };
        match serde_json::from_str::<ClientMessage>(&text) {
            Ok(ClientMessage::Ping { nonce }) => {
                if send(&mut socket, &ServerMessage::Pong { nonce })
                    .await
                    .is_err()
                {
                    return;
                }
            }
            Err(error) => tracing::debug!(%error, "ignoring malformed client message"),
        }
    }
}

async fn send(socket: &mut WebSocket, message: &ServerMessage) -> Result<(), axum::Error> {
    // 직렬화 대상이 고정된 enum이라 실패하지 않지만, 패닉 대신 연결 종료로 처리한다.
    let json = serde_json::to_string(message).map_err(axum::Error::new)?;
    socket.send(Message::Text(json.into())).await
}
