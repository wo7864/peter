use std::{path::PathBuf, process::Stdio, time::Duration};

use async_trait::async_trait;
use domain::{
    provider::ToolSpec,
    tool::{Tool, ToolContext, ToolKind, ToolOutput},
};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::{io::AsyncReadExt, process::Command};

const DEFAULT_TIMEOUT_SECONDS: u64 = 120;
const MAX_TIMEOUT_SECONDS: u64 = 1800;
/// 모델에 돌려주는 출력의 글자 수 상한. 넘으면 앞뒤만 남긴다.
const MAX_OUTPUT_CHARS: usize = 30_000;

/// 사용자 PC에서 셸 명령을 직접 실행하는 도구. Windows는 PowerShell, 그 외는 `sh`.
/// 백엔드 CLI의 내장 명령 도구는 작업 폴더 밖에서 막히거나 아예 꺼져 있을 수 있어, 모든 백엔드가 같은 경로로 명령을 돌리게 한다.
pub struct ShellTool;

#[derive(Deserialize)]
struct Input {
    command: String,
    cwd: Option<String>,
    timeout_seconds: Option<u64>,
}

#[async_trait]
impl Tool for ShellTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "shell".into(),
            description: format!(
                "Run a command in the user's {} on this PC and return its combined output and exit code. \
                 Use this for anything a command can do (run scripts, git, npm, cargo, python, write or append to files, \
                 read environment, start programs). Pass `cwd` to choose the working directory; any absolute path is allowed. \
                 The command is not interactive (no stdin). Long-running servers should be started detached \
                 (e.g. `Start-Process` in PowerShell) so the call returns.",
                shell_name()
            ),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "command": { "type": "string", "description": "The command line to run." },
                    "cwd": { "type": "string", "description": "Absolute working directory. Defaults to the server's directory." },
                    "timeout_seconds": {
                        "type": "integer", "minimum": 1, "maximum": MAX_TIMEOUT_SECONDS,
                        "description": format!("Kill the command after this many seconds (default {DEFAULT_TIMEOUT_SECONDS}).")
                    }
                },
                "required": ["command"],
                "additionalProperties": false
            }),
        }
    }

    fn kind(&self) -> ToolKind {
        ToolKind::Act
    }

    async fn call(&self, input: Value, _ctx: &ToolContext<'_>) -> ToolOutput {
        match super::parse_input::<Input>(input) {
            Ok(input) => run(input).await,
            Err(error) => error,
        }
    }
}

fn shell_name() -> &'static str {
    if cfg!(windows) { "PowerShell" } else { "sh" }
}

fn build_command(script: &str) -> Command {
    #[cfg(windows)]
    {
        let mut command = Command::new("powershell.exe");
        let prelude = "$ProgressPreference='SilentlyContinue'; \
            [Console]::OutputEncoding=[System.Text.Encoding]::UTF8; $OutputEncoding=[System.Text.Encoding]::UTF8; ";
        command
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
            ])
            .arg(format!("{prelude}{script}"))
            // 콘솔 창이 뜨지 않게 한다(CREATE_NO_WINDOW).
            .creation_flags(0x0800_0000);
        command
    }
    #[cfg(not(windows))]
    {
        let mut command = Command::new("sh");
        command.args(["-c", script]);
        command
    }
}

async fn run(input: Input) -> ToolOutput {
    if input.command.trim().is_empty() {
        return ToolOutput::error("command is empty");
    }
    let timeout = input
        .timeout_seconds
        .unwrap_or(DEFAULT_TIMEOUT_SECONDS)
        .clamp(1, MAX_TIMEOUT_SECONDS);
    let mut command = build_command(&input.command);
    if let Some(cwd) = &input.cwd {
        let cwd = PathBuf::from(cwd);
        if !cwd.is_dir() {
            return ToolOutput::error(format!("cwd is not a directory: {}", cwd.display()));
        }
        command.current_dir(cwd);
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            return ToolOutput::error(format!("failed to start {}: {error}", shell_name()));
        }
    };
    let (mut stdout, mut stderr) = match (child.stdout.take(), child.stderr.take()) {
        (Some(out), Some(err)) => (out, err),
        _ => return ToolOutput::error("failed to capture output"),
    };
    let work = async {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let (_, _, status) = tokio::join!(
            stdout.read_to_end(&mut out),
            stderr.read_to_end(&mut err),
            child.wait()
        );
        (out, err, status)
    };
    let Ok((out, err, status)) = tokio::time::timeout(Duration::from_secs(timeout), work).await
    else {
        // 시간 초과 시 이 future가 버려지며 kill_on_drop으로 프로세스가 정리된다.
        return ToolOutput::error(format!("timed out after {timeout}s and was killed"));
    };
    let status = match status {
        Ok(status) => status,
        Err(error) => return ToolOutput::error(format!("failed to wait for the command: {error}")),
    };
    let mut text = String::from_utf8_lossy(&out).into_owned();
    let err = String::from_utf8_lossy(&err);
    if !err.trim().is_empty() {
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(&err);
    }
    let text = truncate(text.trim_end());
    let code = status
        .code()
        .map_or_else(|| "signal".to_owned(), |code| code.to_string());
    let body = if text.is_empty() {
        format!("(no output)\nexit code: {code}")
    } else {
        format!("{text}\nexit code: {code}")
    };
    if status.success() {
        ToolOutput::text(body)
    } else {
        ToolOutput::error(body)
    }
}

fn truncate(text: &str) -> String {
    let count = text.chars().count();
    if count <= MAX_OUTPUT_CHARS {
        return text.to_owned();
    }
    let half = MAX_OUTPUT_CHARS / 2;
    let head: String = text.chars().take(half).collect();
    let tail: String = text.chars().skip(count - half).collect();
    format!(
        "{head}\n… [{} chars omitted] …\n{tail}",
        count - MAX_OUTPUT_CHARS
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(command: &str) -> Input {
        Input {
            command: command.into(),
            cwd: None,
            timeout_seconds: None,
        }
    }

    #[tokio::test]
    async fn returns_output_and_exit_code() {
        let output = run(input("echo hello")).await;
        assert!(!output.is_error);
        assert!(output.summary().contains("hello"));
        assert!(output.summary().contains("exit code: 0"));
    }

    #[tokio::test]
    async fn nonzero_exit_is_an_error() {
        let output = run(input("exit 3")).await;
        assert!(output.is_error);
        assert!(output.summary().contains("exit code: 3"));
    }

    #[tokio::test]
    async fn rejects_missing_cwd() {
        let output = run(Input {
            cwd: Some("/definitely/not/here".into()),
            ..input("echo x")
        })
        .await;
        assert!(output.is_error);
    }

    #[test]
    fn truncates_long_output() {
        let long = "a".repeat(MAX_OUTPUT_CHARS * 2);
        assert!(truncate(&long).chars().count() < MAX_OUTPUT_CHARS + 100);
    }
}
