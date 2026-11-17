//! app-server JSON-RPC 클라이언트. 한 줄에 JSON 메시지 하나씩 주고받는다.
//!
//! 서버가 보내는 알림과 요청은 `params.threadId`로 해당 스레드 구독자에게 보낸다.
//! 스레드에 속하지 않는 알림(예: 계정 사용량)은 `subscribe_unrouted` 구독자에게 보낸다.

use std::{
    collections::HashMap,
    ffi::OsStr,
    path::Path,
    process::Stdio,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader},
    process::{Child, Command},
    sync::{mpsc, oneshot},
};

#[derive(Debug, Clone, thiserror::Error)]
pub enum RpcError {
    #[error("Codex app-server 연결이 끊겼습니다.")]
    Closed,
    #[error("Codex app-server 오류 {code}: {message}")]
    Server { code: i64, message: String },
}

/// 서버가 보낸 알림 또는 요청.
#[derive(Debug, Clone)]
pub enum Incoming {
    Notification {
        method: String,
        params: Value,
    },
    Request {
        id: Value,
        method: String,
        params: Value,
    },
}

type Pending = Mutex<HashMap<u64, oneshot::Sender<Result<Value, RpcError>>>>;
type Routes = Mutex<HashMap<String, mpsc::UnboundedSender<Incoming>>>;

struct Inner {
    writer: mpsc::UnboundedSender<String>,
    pending: Pending,
    routes: Routes,
    unrouted: Mutex<Option<mpsc::UnboundedSender<Incoming>>>,
    alive: AtomicBool,
}

pub struct RpcClient {
    inner: Arc<Inner>,
    next_id: AtomicU64,
    /// 클라이언트가 사라지면 프로세스도 종료한다(`kill_on_drop`).
    _child: Option<Mutex<Child>>,
}

impl RpcClient {
    /// `program app-server`를 띄우고 표준 입출력으로 연결한다.
    pub fn spawn<I, K, V>(program: &Path, envs: I) -> std::io::Result<Self>
    where
        I: IntoIterator<Item = (K, V)>,
        K: AsRef<OsStr>,
        V: AsRef<OsStr>,
    {
        let mut child = Command::new(program)
            .args(["app-server", "--listen", "stdio://"])
            .envs(envs)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()?;
        let (Some(stdin), Some(stdout), Some(stderr)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            return Err(std::io::Error::other("child stdio is not piped"));
        };
        tokio::spawn(async move {
            let mut lines = BufReader::new(stderr).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                tracing::debug!(target: "codex", "{line}");
            }
        });
        let mut client = Self::connect(stdout, stdin);
        client._child = Some(Mutex::new(child));
        Ok(client)
    }

    /// 임의의 입출력에 연결한다. 테스트에서 가짜 서버를 붙일 때 쓴다.
    pub fn connect<R, W>(reader: R, writer: W) -> Self
    where
        R: AsyncRead + Unpin + Send + 'static,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        let (tx, rx) = mpsc::unbounded_channel();
        let inner = Arc::new(Inner {
            writer: tx,
            pending: Mutex::default(),
            routes: Mutex::default(),
            unrouted: Mutex::default(),
            alive: AtomicBool::new(true),
        });
        tokio::spawn(write_loop(writer, rx));
        tokio::spawn(read_loop(reader, Arc::clone(&inner)));
        Self {
            inner,
            next_id: AtomicU64::new(1),
            _child: None,
        }
    }

    pub fn is_alive(&self) -> bool {
        self.inner.alive.load(Ordering::SeqCst)
    }

    pub async fn request(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = oneshot::channel();
        lock(&self.inner.pending).insert(id, tx);
        if !self.is_alive() {
            lock(&self.inner.pending).remove(&id);
            return Err(RpcError::Closed);
        }
        self.send(json!({ "id": id, "method": method, "params": params }));
        rx.await.unwrap_or(Err(RpcError::Closed))
    }

    pub fn notify(&self, method: &str) {
        self.send(json!({ "method": method }));
    }

    pub fn respond(&self, id: Value, result: Value) {
        self.send(json!({ "id": id, "result": result }));
    }

    pub fn respond_error(&self, id: Value, code: i64, message: &str) {
        self.send(json!({ "id": id, "error": { "code": code, "message": message } }));
    }

    /// 스레드로 가는 알림·요청을 받을 수신기를 만든다.
    pub fn subscribe(&self, thread_id: &str) -> mpsc::UnboundedReceiver<Incoming> {
        let (tx, rx) = mpsc::unbounded_channel();
        lock(&self.inner.routes).insert(thread_id.to_owned(), tx);
        rx
    }

    pub fn unsubscribe(&self, thread_id: &str) {
        lock(&self.inner.routes).remove(thread_id);
    }

    /// 구독한 스레드가 없는 알림을 받을 수신기. 한 번에 하나만 둔다(새로 부르면 바뀐다).
    pub fn subscribe_unrouted(&self) -> mpsc::UnboundedReceiver<Incoming> {
        let (tx, rx) = mpsc::unbounded_channel();
        *lock(&self.inner.unrouted) = Some(tx);
        rx
    }

    fn send(&self, message: Value) {
        // 쓰기 작업이 끝났다면 연결이 끊긴 것이고, 대기 중인 요청은 read_loop가 정리한다.
        let _ = self.inner.writer.send(message.to_string());
    }
}

async fn write_loop<W: AsyncWrite + Unpin>(mut writer: W, mut rx: mpsc::UnboundedReceiver<String>) {
    while let Some(mut line) = rx.recv().await {
        line.push('\n');
        if writer.write_all(line.as_bytes()).await.is_err() || writer.flush().await.is_err() {
            return;
        }
    }
}

async fn read_loop<R: AsyncRead + Unpin>(reader: R, inner: Arc<Inner>) {
    let mut lines = BufReader::new(reader).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str::<Value>(&line) {
            Ok(message) => dispatch(&inner, message),
            Err(error) => tracing::warn!(%error, "invalid JSON from codex app-server"),
        }
    }

    inner.alive.store(false, Ordering::SeqCst);
    for (_, waiter) in lock(&inner.pending).drain() {
        let _ = waiter.send(Err(RpcError::Closed));
    }
    // 구독자 채널을 닫아 진행 중인 턴이 연결 끊김을 알게 한다.
    lock(&inner.routes).clear();
    lock(&inner.unrouted).take();
}

fn dispatch(inner: &Inner, mut message: Value) {
    let method = message["method"].as_str().map(str::to_owned);
    let id = message.get("id").cloned();

    let Some(method) = method else {
        // 우리 요청에 대한 응답.
        let Some(id) = id.as_ref().and_then(Value::as_u64) else {
            return;
        };
        let Some(waiter) = lock(&inner.pending).remove(&id) else {
            return;
        };
        let result = match message.get("error") {
            Some(error) => Err(RpcError::Server {
                code: error["code"].as_i64().unwrap_or_default(),
                message: error["message"].as_str().unwrap_or_default().to_owned(),
            }),
            None => Ok(message["result"].take()),
        };
        let _ = waiter.send(result);
        return;
    };

    let params = message["params"].take();
    let route = params["threadId"]
        .as_str()
        .and_then(|thread| lock(&inner.routes).get(thread).cloned());
    let incoming = match id {
        Some(id) => Incoming::Request { id, method, params },
        None => Incoming::Notification { method, params },
    };
    match (route, incoming) {
        (Some(route), incoming) => {
            let _ = route.send(incoming);
        }
        (None, Incoming::Request { id, method, .. }) => {
            // 처리할 구독자가 없는 요청은 거절해서 서버가 기다리지 않게 한다.
            let reply = json!({ "id": id, "error": { "code": -32601, "message": format!("unhandled request: {method}") } });
            let _ = inner.writer.send(reply.to_string());
        }
        (None, notification @ Incoming::Notification { .. }) => {
            if let Some(unrouted) = lock(&inner.unrouted).as_ref() {
                let _ = unrouted.send(notification);
            }
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
