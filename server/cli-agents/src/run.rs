//! CLI 프로세스 하나로 턴을 돌린다. 표준 출력의 JSON 줄은 파서에 넘기고,
//! 그동안 CLI가 도구 다리로 부르는 도구는 세션 맥락으로 실행한다.

use std::{
    ffi::OsString,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

use agent::{ToolRegistry, TurnContext};
use domain::{
    event::{AgentEvent, EventSink},
    ids::{SessionId, ToolCallId},
    tool::{ToolContext, ToolOutput},
};
use serde_json::Value;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::Command,
};
use tokio_util::sync::CancellationToken;

use crate::{
    bridge::{BridgeTurn, ToolRequest},
    meter::lock,
};

const CANCELLED_RESULT: &str = "The user cancelled this tool call.";
/// 오류 안내에 붙일 표준 오류의 최대 길이.
const STDERR_TAIL: usize = 2000;

pub struct Launch {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub envs: Vec<(OsString, OsString)>,
    pub cwd: PathBuf,
    /// 표준 입력으로 보내고 닫을 내용.
    pub stdin: String,
}

/// CLI 출력 한 줄씩을 우리 이벤트로 바꾸는 쪽.
pub trait StreamParser: Send {
    fn line(&mut self, line: &Value, sink: &dyn EventSink);
}

pub enum RunEnd {
    /// 프로세스가 끝났다. 성공 여부는 파서가 본 결과로 판단한다.
    Exited {
        success: bool,
        stderr: String,
    },
    /// `idle_timeout` 동안 아무 출력도 없어 껐다.
    TimedOut {
        stderr: String,
    },
    Cancelled,
}

pub async fn run(
    launch: Launch,
    bridge: &mut BridgeTurn,
    tools: &ToolRegistry,
    parser: &mut dyn StreamParser,
    context: &mut TurnContext<'_>,
    idle_timeout: Duration,
) -> Result<RunEnd, String> {
    let mut command = Command::new(&launch.program);
    command
        .args(&launch.args)
        .envs(launch.envs.iter().map(|(key, value)| (key, value)))
        .current_dir(&launch.cwd)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(CREATE_NO_WINDOW);
    let mut child = command.spawn().map_err(|error| {
        format!(
            "{}을 실행하지 못했습니다: {error}",
            launch.program.display()
        )
    })?;
    // 서버가 강제로 꺼져도 CLI(와 CLI가 띄운 명령)가 남지 않게 한다.
    crate::job::adopt(&child);

    if let Some(mut stdin) = child.stdin.take() {
        let input = launch.stdin;
        tokio::spawn(async move {
            if let Err(error) = stdin.write_all(input.as_bytes()).await {
                tracing::warn!(%error, "failed to write the cli prompt");
            }
            // 떨어뜨려 닫아야 CLI가 입력 끝을 안다.
        });
    }
    let stderr = Arc::new(Mutex::new(String::new()));
    let stderr_task = child.stderr.take().map(|mut pipe| {
        let stderr = Arc::clone(&stderr);
        tokio::spawn(async move {
            let mut buffer = Vec::new();
            let _ = pipe.read_to_end(&mut buffer).await;
            *lock(&stderr) = String::from_utf8_lossy(&buffer).into_owned();
        })
    });
    let Some(stdout) = child.stdout.take() else {
        return Err("CLI 표준 출력을 열지 못했습니다.".into());
    };
    let mut lines = BufReader::new(stdout).lines();
    let mut deadline = tokio::time::Instant::now() + idle_timeout;

    loop {
        tokio::select! {
            biased;
            () = context.cancel.cancelled() => {
                let _ = child.kill().await;
                return Ok(RunEnd::Cancelled);
            }
            Some(request) = bridge.requests.recv() => {
                let output = call_tool(tools, &request, context.sink, context.cancel, context.session_id).await;
                let _ = request.reply.send(output);
                deadline = tokio::time::Instant::now() + idle_timeout;
            }
            () = tokio::time::sleep_until(deadline) => {
                tracing::warn!(secs = idle_timeout.as_secs(), "cli produced no output, killing it");
                let _ = child.kill().await;
                let stderr = finish_stderr(stderr_task, &stderr).await;
                return Ok(RunEnd::TimedOut { stderr });
            }
            line = lines.next_line() => match line {
                Ok(Some(line)) => {
                    deadline = tokio::time::Instant::now() + idle_timeout;
                    let line = line.trim();
                    if line.is_empty() {
                        continue;
                    }
                    match serde_json::from_str::<Value>(line) {
                        Ok(value) => parser.line(&value, context.sink),
                        Err(_) => tracing::debug!(line, "non-json cli output"),
                    }
                }
                Ok(None) => break,
                Err(error) => {
                    tracing::warn!(%error, "failed to read cli output");
                    break;
                }
            },
        }
    }

    let status = child.wait().await.map_err(|error| error.to_string())?;
    let stderr = finish_stderr(stderr_task, &stderr).await;
    Ok(RunEnd::Exited {
        success: status.success(),
        stderr,
    })
}

async fn finish_stderr(
    task: Option<tokio::task::JoinHandle<()>>,
    stderr: &Mutex<String>,
) -> String {
    if let Some(task) = task {
        let _ = tokio::time::timeout(Duration::from_secs(2), task).await;
    }
    tail(&lock(stderr), STDERR_TAIL)
}

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

async fn call_tool(
    tools: &ToolRegistry,
    request: &ToolRequest,
    sink: &dyn EventSink,
    cancel: &CancellationToken,
    session_id: &SessionId,
) -> ToolOutput {
    let id = ToolCallId::new(uuid::Uuid::new_v4().simple().to_string());
    let name = request.name.clone();
    let output = match tools.get(&name) {
        None => ToolOutput::error(format!("Unknown tool: {name}")),
        Some(tool) => {
            sink.emit(AgentEvent::ToolCallRunning {
                id: id.clone(),
                name: name.clone(),
                input: request.input.clone(),
            });
            let ctx = ToolContext {
                sink,
                session_id: Some(session_id),
            };
            tokio::select! {
                biased;
                () = cancel.cancelled() => ToolOutput::error(CANCELLED_RESULT),
                output = tool.call(request.input.clone(), &ctx) => output,
            }
        }
    };
    sink.emit(AgentEvent::ToolCallFinished {
        id,
        summary: output.summary(),
        is_error: output.is_error,
        size: Some(output.size()),
    });
    output
}

/// 글의 끝 `max`자.
pub fn tail(text: &str, max: usize) -> String {
    let text = text.trim();
    let count = text.chars().count();
    if count <= max {
        return text.to_owned();
    }
    text.chars().skip(count - max).collect()
}
