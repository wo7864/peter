//! 음성 인식: 파이썬 사이드카(`stt_sidecar.py`)를 필요할 때 띄우고, 쉬면 끝내 VRAM을 돌려준다.

use std::{
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use agent::trace::{Tracing, TurnTrace};
use async_trait::async_trait;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use domain::{
    trace::{Span, SpanKind},
    voice::{Transcriber, Transcript},
};
use serde::Deserialize;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines},
    process::{Child, ChildStdin, ChildStdout, Command},
    sync::Mutex,
};

const SCRIPT: &str = include_str!("stt_sidecar.py");
/// 이만큼 안 쓰면 사이드카를 끝낸다. Ollama 로컬 모델과 VRAM을 나눠 쓴다.
const IDLE: Duration = Duration::from_secs(10 * 60);
const SWEEP: Duration = Duration::from_secs(30);
/// 모델을 처음 내려받고 올리는 시간까지 기다린다.
const TIMEOUT: Duration = Duration::from_secs(180);

struct Worker {
    // 버리면 프로세스도 끝난다(`kill_on_drop`).
    _child: Child,
    stdin: ChildStdin,
    stdout: Lines<BufReader<ChildStdout>>,
    used: Instant,
}

#[derive(Deserialize)]
struct Reply {
    text: Option<String>,
    #[serde(default)]
    audio_ms: u64,
    error: Option<String>,
}

pub struct Sidecar {
    python: PathBuf,
    script: PathBuf,
    worker: Mutex<Option<Worker>>,
    traces: Arc<Tracing>,
}

impl Sidecar {
    /// `dir`(`~/.agent/stt`)에 파이썬 환경이 있을 때만 만든다. `AGENT_STT_PYTHON`으로 바꿀 수 있다.
    pub fn open(dir: &Path, traces: Arc<Tracing>) -> Option<Arc<Self>> {
        let python = std::env::var_os("AGENT_STT_PYTHON").map_or_else(
            || {
                dir.join("venv").join(if cfg!(windows) {
                    "Scripts/python.exe"
                } else {
                    "bin/python"
                })
            },
            PathBuf::from,
        );
        if !python.is_file() {
            tracing::info!(python = %python.display(), "voice input off: no STT python");
            return None;
        }
        let script = dir.join("sidecar.py");
        if let Err(error) =
            std::fs::create_dir_all(dir).and_then(|()| std::fs::write(&script, SCRIPT))
        {
            tracing::warn!(%error, "voice input off: cannot write the sidecar script");
            return None;
        }
        let sidecar = Arc::new(Self {
            python,
            script,
            worker: Mutex::new(None),
            traces,
        });
        let weak = Arc::downgrade(&sidecar);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(SWEEP).await;
                let Some(sidecar) = weak.upgrade() else {
                    break;
                };
                let mut worker = sidecar.worker.lock().await;
                if worker.as_ref().is_some_and(|w| w.used.elapsed() >= IDLE) {
                    *worker = None;
                    tracing::info!("voice model unloaded after being idle");
                }
            }
        });
        Some(sidecar)
    }

    fn spawn(&self) -> std::io::Result<Worker> {
        let mut command = Command::new(&self.python);
        command
            .arg("-I")
            .arg(&self.script)
            .env("PYTHONIOENCODING", "utf-8")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        // 콘솔 창이 뜨지 않게 한다.
        #[cfg(windows)]
        command.creation_flags(0x0800_0000);
        let mut child = command.spawn()?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(std::io::Error::other("no pipes"));
        };
        Ok(Worker {
            _child: child,
            stdin,
            stdout: BufReader::new(stdout).lines(),
            used: Instant::now(),
        })
    }

    async fn ask(&self, audio: &[u8]) -> Result<Transcript, String> {
        let mut slot = self.worker.lock().await;
        let mut worker = match slot.take() {
            Some(worker) => worker,
            None => self
                .spawn()
                .map_err(|error| format!("음성 인식을 켜지 못했습니다: {error}"))?,
        };
        let mut request = serde_json::json!({ "audio": STANDARD.encode(audio) }).to_string();
        request.push('\n');
        let exchange = async {
            worker.stdin.write_all(request.as_bytes()).await?;
            worker.stdin.flush().await?;
            worker.stdout.next_line().await
        };
        // 실패하거나 요청이 끊기면 `worker`를 되돌려 두지 않아 다음에 새로 띄운다.
        let line = match tokio::time::timeout(TIMEOUT, exchange).await {
            Ok(Ok(Some(line))) => line,
            Ok(Ok(None)) => return Err("음성 인식 프로세스가 끝났습니다.".into()),
            Ok(Err(error)) => return Err(format!("음성 인식에 실패했습니다: {error}")),
            Err(_) => return Err("음성 인식이 너무 오래 걸립니다.".into()),
        };
        worker.used = Instant::now();
        *slot = Some(worker);
        let reply: Reply = serde_json::from_str(&line)
            .map_err(|error| format!("음성 인식 답을 읽지 못했습니다: {error}"))?;
        match reply.text {
            Some(text) => Ok(Transcript {
                text,
                audio_ms: reply.audio_ms,
            }),
            None => Err(format!(
                "음성 인식에 실패했습니다: {}",
                reply.error.unwrap_or_default()
            )),
        }
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
}

#[async_trait]
impl Transcriber for Sidecar {
    async fn transcribe(&self, audio: Vec<u8>) -> Result<Transcript, String> {
        let start_ms = now_ms();
        let result = self.ask(&audio).await;
        let trace = TurnTrace::new();
        let audio_ms = result.as_ref().map_or(0, |t| t.audio_ms);
        // 길이와 지연만 남긴다. 받아 적은 글은 메시지를 보낼 때의 추적에 들어간다.
        self.traces.record(Span {
            trace_id: trace.trace_id,
            id: trace.root_id,
            name: "voice.transcribe".into(),
            kind: SpanKind::Tool,
            start_ms,
            end_ms: now_ms(),
            error: result.as_ref().err().cloned(),
            metadata: vec![
                ("audio_ms".into(), audio_ms.to_string()),
                ("latency_ms".into(), (now_ms() - start_ms).to_string()),
            ],
            tags: vec!["voice".into()],
            ..Span::default()
        });
        result
    }
}
