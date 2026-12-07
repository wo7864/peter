//! 이벤트 WebSocket. 연결하면 `hello`를 보내고, 세션을 지정했으면 `last_seq` 이후의
//! 이벤트를 다시 보낸 뒤 실시간 이벤트를 이어서 보낸다.

use std::sync::Arc;

use agent::{Session, Viewing};
use axum::{
    extract::{
        Query, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::StatusCode,
    response::{IntoResponse, Response},
};
use domain::{event::SessionEvent, ids::SessionId};
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast::error::RecvError;
use ts_rs::TS;

use crate::AppState;

/// 서버가 선택하는 WebSocket 서브프로토콜. 클라이언트는 이것과 `bearer.<토큰>`을 함께 보낸다.
pub const WS_PROTOCOL: &str = "agent.v1";

#[derive(Debug, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
#[ts(export)]
pub enum ServerMessage {
    Hello { server_version: String },
    Pong { nonce: u32 },
    Event(SessionEvent),
}

#[derive(Debug, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
#[ts(export)]
pub enum ClientMessage {
    Ping {
        nonce: u32,
    },
    /// 화면이 이 세션을 앞에 띄워 보고 있는지. 보고 있으면 턴이 끝나도 푸시를 보내지 않는다.
    Visible {
        visible: bool,
    },
}

#[derive(Debug, Deserialize)]
pub struct EventsQuery {
    session: Option<String>,
    #[serde(default)]
    last_seq: u64,
}

pub async fn events(
    State(state): State<AppState>,
    Query(query): Query<EventsQuery>,
    upgrade: WebSocketUpgrade,
) -> Response {
    let session = match query.session {
        Some(id) => match state.sessions.get(&SessionId::new(id)) {
            Some(session) => Some(session),
            None => return (StatusCode::NOT_FOUND, "session not found").into_response(),
        },
        None => None,
    };
    upgrade
        .protocols([WS_PROTOCOL])
        .on_upgrade(move |socket| serve(socket, session, query.last_seq))
}

async fn serve(mut socket: WebSocket, session: Option<Arc<Session>>, last_seq: u64) {
    let hello = ServerMessage::Hello {
        server_version: env!("CARGO_PKG_VERSION").to_owned(),
    };
    if send(&mut socket, &hello).await.is_err() {
        return;
    }

    let mut live = match &session {
        Some(session) => {
            let (backlog, live) = session.log().subscribe(last_seq);
            for event in backlog {
                if send(&mut socket, &ServerMessage::Event(event))
                    .await
                    .is_err()
                {
                    return;
                }
            }
            Some(live)
        }
        None => None,
    };

    // 연결이 끊기면 함께 놓여 보는 화면 수가 준다.
    let mut viewing = None;
    loop {
        let outgoing = tokio::select! {
            incoming = socket.recv() => match incoming {
                Some(Ok(Message::Text(text))) => reply_to(&text, session.as_deref(), &mut viewing),
                Some(Ok(_)) => None,
                Some(Err(_)) | None => return,
            },
            event = recv_live(&mut live) => match event {
                Ok(event) => Some(ServerMessage::Event(event)),
                // 너무 뒤처졌으면 연결을 끊는다. 클라이언트가 마지막 seq로 다시 연결해 빠진 이벤트를 받는다.
                Err(RecvError::Lagged(_)) | Err(RecvError::Closed) => return,
            },
        };
        if let Some(message) = outgoing
            && send(&mut socket, &message).await.is_err()
        {
            return;
        }
    }
}

async fn recv_live(
    live: &mut Option<tokio::sync::broadcast::Receiver<SessionEvent>>,
) -> Result<SessionEvent, RecvError> {
    match live {
        Some(receiver) => receiver.recv().await,
        None => std::future::pending().await,
    }
}

fn reply_to(
    text: &str,
    session: Option<&Session>,
    viewing: &mut Option<Viewing>,
) -> Option<ServerMessage> {
    match serde_json::from_str::<ClientMessage>(text) {
        Ok(ClientMessage::Ping { nonce }) => Some(ServerMessage::Pong { nonce }),
        Ok(ClientMessage::Visible { visible }) => {
            if !visible {
                *viewing = None;
            } else if viewing.is_none() {
                *viewing = session.map(Session::view);
            }
            None
        }
        Err(error) => {
            tracing::debug!(%error, "ignoring malformed client message");
            None
        }
    }
}

async fn send(socket: &mut WebSocket, message: &ServerMessage) -> Result<(), axum::Error> {
    // 직렬화 대상이 고정된 타입이라 실패하지 않지만, 패닉 대신 연결 종료로 처리한다.
    let json = serde_json::to_string(message).map_err(axum::Error::new)?;
    socket.send(Message::Text(json.into())).await
}
