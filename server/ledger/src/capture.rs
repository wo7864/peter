//! PC 카카오톡 채팅방 창을 포커스·마우스 이동 없이 캡처해 Windows 내장 한국어 OCR로 읽는다.
//!
//! 창 구조(UI Automation)에는 메시지 글자가 노출되지 않아서, 창만 `PrintWindow`로 찍고
//! (다른 창에 가려져도 된다) `Windows.Media.Ocr`로 읽는다. 구현은 PowerShell 5.1 스크립트다.

use std::time::Duration;

use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;

const SCRIPT: &str = include_str!("chat.ps1");
const TIMEOUT: Duration = Duration::from_secs(60);

/// 채팅방 창을 읽은 결과.
#[derive(Debug, PartialEq, Eq)]
pub enum Capture {
    /// OCR 줄(위에서 아래).
    Lines(Vec<String>),
    /// 제목이 맞는 채팅방 창이 없다.
    NotFound,
    /// 창이 최소화돼 있어 찍을 수 없다.
    Minimized,
}

#[derive(Deserialize)]
struct Output {
    status: String,
    #[serde(default)]
    lines: Vec<String>,
    #[serde(default)]
    message: Option<String>,
}

/// 제목에 `title`이 들어 있는 카카오톡 채팅방 창을 읽는다.
pub async fn read_chat(title: &str) -> Result<Capture, String> {
    run(title).await
}

#[cfg(not(windows))]
async fn run(_title: &str) -> Result<Capture, String> {
    Err("가계부 캡처는 Windows에서만 됩니다".into())
}

#[cfg(windows)]
async fn run(title: &str) -> Result<Capture, String> {
    let utf16: Vec<u8> = SCRIPT.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let encoded = STANDARD.encode(utf16);
    let mut command = tokio::process::Command::new("powershell.exe");
    command
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-EncodedCommand", &encoded])
        .env("LEDGER_TITLE", title)
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        // CREATE_NO_WINDOW: 콘솔 창이 깜빡이며 포커스를 뺏지 않게 한다.
        .creation_flags(0x0800_0000);
    let output = tokio::time::timeout(TIMEOUT, command.output())
        .await
        .map_err(|_| "OCR 시간이 초과됐습니다".to_string())?
        .map_err(|error| format!("PowerShell을 실행할 수 없습니다: {error}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let json = stdout.lines().rev().find(|line| line.trim_start().starts_with('{')).unwrap_or("");
    let parsed: Output = serde_json::from_str(json).map_err(|_| {
        let stderr = String::from_utf8_lossy(&output.stderr);
        format!("OCR 결과를 읽을 수 없습니다: {}", stderr.trim().chars().take(200).collect::<String>())
    })?;
    match parsed.status.as_str() {
        "ok" => Ok(Capture::Lines(parsed.lines)),
        "not_found" => Ok(Capture::NotFound),
        "minimized" => Ok(Capture::Minimized),
        _ => Err(parsed.message.unwrap_or_else(|| "알 수 없는 오류".into())),
    }
}
