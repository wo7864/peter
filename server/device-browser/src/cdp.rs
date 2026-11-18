//! Chrome DevTools Protocol 연결 하나. 브라우저 웹소켓 하나에 모든 탭을 flatten 세션으로 붙인다.
//!
//! 명령은 `id`로 응답을 짝짓고, 이벤트는 `broadcast`로 흘려보낸다. 메시지는 JSON 그대로 다뤄서
//! Chrome 버전마다 바뀌는 프로토콜 필드에 묶이지 않는다.

use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};

use domain::device::DeviceError;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio_tungstenite::tungstenite::{Message, protocol::WebSocketConfig};

/// 명령 하나의 응답을 기다리는 최대 시간.
const CALL_TIMEOUT: Duration = Duration::from_secs(30);
/// 큰 페이지의 접근성 트리나 스크린샷도 한 메시지로 받는다.
const MAX_MESSAGE: usize = 256 << 20;
const EVENT_BUFFER: usize = 1024;

type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value, String>>>>>;

/// CDP 이벤트. `session`은 flatten 세션 id(브라우저 수준 이벤트면 `None`)다.
#[derive(Debug, Clone)]
pub struct Event {
    pub method: String,
    pub params: Value,
    pub session: Option<String>,
}

pub struct Cdp {
    outgoing: mpsc::UnboundedSender<String>,
    pending: Pending,
    next_id: AtomicU64,
    events: broadcast::Sender<Event>,
    closed: Arc<AtomicBool>,
}

impl Cdp {
    pub async fn connect(url: &str) -> Result<Self, DeviceError> {
        let config = WebSocketConfig::default()
            .max_message_size(Some(MAX_MESSAGE))
            .max_frame_size(Some(MAX_MESSAGE));
        let (socket, _) = tokio_tungstenite::connect_async_with_config(url, Some(config), true)
            .await
            .map_err(|error| {
                DeviceError::Failed(format!("failed to connect to the browser: {error}"))
            })?;
        let (mut sink, mut stream) = socket.split();
        let (outgoing, mut queue) = mpsc::unbounded_channel::<String>();
        let pending: Pending = Arc::default();
        let (events, _) = broadcast::channel(EVENT_BUFFER);
        let closed = Arc::new(AtomicBool::new(false));

        tokio::spawn(async move {
            while let Some(text) = queue.recv().await {
                if sink.send(Message::Text(text.into())).await.is_err() {
                    break;
                }
            }
        });
        let reader = Reader {
            pending: Arc::clone(&pending),
            events: events.clone(),
        };
        let reader_closed = Arc::clone(&closed);
        tokio::spawn(async move {
            while let Some(Ok(message)) = stream.next().await {
                match message {
                    Message::Text(text) => reader.dispatch(&text),
                    Message::Close(_) => break,
                    _ => {}
                }
            }
            reader_closed.store(true, Ordering::SeqCst);
            reader.fail_all();
            tracing::info!("browser connection closed");
        });

        Ok(Self {
            outgoing,
            pending,
            next_id: AtomicU64::new(1),
            events,
            closed,
        })
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    /// 이벤트 구독. 명령을 보내기 전에 구독해야 그 명령이 일으킨 이벤트를 놓치지 않는다.
    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.events.subscribe()
    }

    /// 명령을 보내고 `result`를 돌려준다. `session`이 있으면 그 탭에 보낸다.
    pub async fn call(
        &self,
        session: Option<&str>,
        method: &str,
        params: Value,
    ) -> Result<Value, DeviceError> {
        if self.is_closed() {
            return Err(closed());
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let mut message = json!({ "id": id, "method": method, "params": params });
        if let Some(session) = session {
            message["sessionId"] = session.into();
        }
        let (reply, response) = oneshot::channel();
        self.pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id, reply);
        if self.outgoing.send(message.to_string()).is_err() {
            self.forget(id);
            return Err(closed());
        }
        match tokio::time::timeout(CALL_TIMEOUT, response).await {
            Ok(Ok(Ok(result))) => Ok(result),
            Ok(Ok(Err(error))) => Err(DeviceError::Failed(format!("{method} failed: {error}"))),
            Ok(Err(_)) => Err(closed()),
            Err(_) => {
                self.forget(id);
                Err(DeviceError::Failed(format!(
                    "{method} timed out after {}s",
                    CALL_TIMEOUT.as_secs()
                )))
            }
        }
    }

    fn forget(&self, id: u64) {
        self.pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&id);
    }
}

fn closed() -> DeviceError {
    DeviceError::Failed("the browser connection is closed".into())
}

struct Reader {
    pending: Pending,
    events: broadcast::Sender<Event>,
}

impl Reader {
    fn dispatch(&self, text: &str) {
        let Ok(mut message) = serde_json::from_str::<Value>(text) else {
            tracing::debug!("ignoring a malformed CDP message");
            return;
        };
        let session = message
            .get("sessionId")
            .and_then(Value::as_str)
            .map(str::to_owned);
        if let Some(id) = message.get("id").and_then(Value::as_u64) {
            let reply = self
                .pending
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&id);
            if let Some(reply) = reply {
                let _ = reply.send(response(&mut message));
            }
            return;
        }
        if let Some(method) = message.get("method").and_then(Value::as_str) {
            // 구독자가 없으면 버린다.
            let _ = self.events.send(Event {
                method: method.to_owned(),
                params: message["params"].take(),
                session,
            });
        }
    }

    fn fail_all(&self) {
        let pending: Vec<_> = self
            .pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .drain()
            .collect();
        for (_, reply) in pending {
            let _ = reply.send(Err("the browser connection is closed".into()));
        }
    }
}

fn response(message: &mut Value) -> Result<Value, String> {
    if let Some(error) = message.get("error") {
        let text = error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("unknown error");
        return Err(match error.get("data").and_then(Value::as_str) {
            Some(data) => format!("{text} ({data})"),
            None => text.to_owned(),
        });
    }
    Ok(message["result"].take())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_results_and_errors() {
        let mut ok = json!({ "id": 1, "result": { "frameId": "F" } });
        assert_eq!(response(&mut ok), Ok(json!({ "frameId": "F" })));
        let mut failed =
            json!({ "id": 2, "error": { "code": -32000, "message": "No node", "data": "id 7" } });
        assert_eq!(response(&mut failed), Err("No node (id 7)".into()));
    }
}
