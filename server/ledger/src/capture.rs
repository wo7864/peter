//! PC 카카오톡 채팅방 창을 포커스·마우스 이동 없이 캡처해 Windows 내장 한국어 OCR로 읽는다.
//!
//! 창 구조(UI Automation)에는 메시지 글자가 노출되지 않아서, 창만 `PrintWindow`로 찍고
//! (다른 창에 가려져도 된다) `Windows.Media.Ocr`로 읽는다. 구현은 PowerShell 5.1 스크립트다.

use std::time::Duration;

use serde::Deserialize;

const SCRIPT: &str = include_str!("chat.ps1");
const PADDLE: &str = include_str!("ocr.py");
/// `chat.ps1`이 화면을 찍는 배율. PaddleOCR은 원래 크기로 줄여 읽는다.
const SHOT_SCALE: &str = "3";
/// 쪽마다 OCR이 1~2초 걸리고 스크롤도 기다리므로 쪽 수에 비례해 늘린다.
fn timeout(pages: u32) -> Duration {
    Duration::from_secs(30 + u64::from(pages) * 4)
}

/// 채팅방 창을 읽은 결과.
#[derive(Debug, PartialEq, Eq)]
pub enum Capture {
    /// 화면 쪽마다 OCR 줄(위에서 아래). 첫 쪽이 맨 아래(최신)이고 뒤로 갈수록 과거다.
    Pages(Vec<Vec<String>>),
    /// 제목이 맞는 채팅방 창이 없다.
    NotFound(Option<String>),
    /// 창이 최소화돼 있고 활성화 없이 되살리지도 못했다.
    Minimized(Option<String>),
    /// (열기 요청에서만) 방이 열려 있다.
    Opened,
}

#[derive(Deserialize)]
struct Output {
    status: String,
    #[serde(default)]
    pages: Vec<Vec<String>>,
    #[serde(default)]
    message: Option<String>,
}

/// 제목에 `title`이 들어 있는 카카오톡 채팅방 창을 읽는다.
pub async fn read_chat(title: &str, pages: u32) -> Result<Capture, String> {
    run(title, pages).await
}

/// 사용자가 "열기"를 눌렀을 때만 쓴다: 카카오톡 메인 창 목록에서 `title` 방을 찾아 연다.
/// 카카오톡이 새 채팅창을 스스로 활성화하므로 포커스가 카카오톡으로 넘어간다. 이미 열려 있으면 그대로 둔다.
pub async fn open_chat(title: &str) -> Result<(), String> {
    match exec(title, 1, true).await? {
        Capture::Opened => Ok(()),
        Capture::NotFound(reason) | Capture::Minimized(reason) => Err(open_failure(reason.as_deref())),
        Capture::Pages(_) => Err("알 수 없는 응답입니다".into()),
    }
}

fn open_failure(reason: Option<&str>) -> String {
    match reason {
        Some("KakaoTalk main window not found") => "카카오톡 메인 창을 찾을 수 없습니다. 카카오톡을 켜 주세요".into(),
        Some("chat list tab is not shown") => "카카오톡에서 채팅 탭을 열어 주세요".into(),
        Some("chat room is not in the list") => "카카오톡 채팅 목록에서 방을 찾지 못했습니다".into(),
        Some("the chat window did not open") => "방을 열지 못했습니다. 카카오톡에서 직접 열어 주세요".into(),
        Some(other) => format!("방을 열지 못했습니다: {other}"),
        None => "방을 열지 못했습니다".into(),
    }
}

async fn run(title: &str, pages: u32) -> Result<Capture, String> {
    exec(title, pages, false).await
}

#[cfg(not(windows))]
async fn exec(_title: &str, _pages: u32, _open_now: bool) -> Result<Capture, String> {
    Err("가계부 캡처는 Windows에서만 됩니다".into())
}

#[cfg(windows)]
async fn exec(title: &str, pages: u32, open_now: bool) -> Result<Capture, String> {
    // 스크립트가 길어 -EncodedCommand로 주면 명령줄 한도(os error 206)를 넘는다. 임시 파일로 실행한다(PS 5.1은 BOM이 있어야 UTF-8로 읽는다).
    static SEQ: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let file = std::env::temp_dir().join(format!(
        "peter-ledger-{}-{}.ps1",
        std::process::id(),
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let mut bytes = vec![0xEF, 0xBB, 0xBF];
    bytes.extend_from_slice(SCRIPT.as_bytes());
    std::fs::write(&file, bytes).map_err(|error| format!("스크립트 파일을 쓸 수 없습니다: {error}"))?;
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = if self.0.is_dir() {
                std::fs::remove_dir_all(&self.0)
            } else {
                std::fs::remove_file(&self.0)
            };
        }
    }
    let _cleanup = Cleanup(file.clone());
    // PaddleOCR이 깔려 있으면 찍은 화면을 남겨 다시 읽는다.
    let python = paddle_python().filter(|_| !open_now);
    let shots = file.with_extension("shots");
    let _shots = Cleanup(shots.clone());
    if python.is_some() {
        std::fs::create_dir_all(&shots).map_err(|error| format!("화면 폴더를 만들 수 없습니다: {error}"))?;
    }
    let mut command = tokio::process::Command::new("powershell.exe");
    command
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(&file)
        .env("LEDGER_TITLE", title)
        .env("LEDGER_PAGES", pages.max(1).to_string())
        .env("LEDGER_OPEN_NOW", if open_now { "1" } else { "0" })
        .env("LEDGER_SHOTS", if python.is_some() { shots.as_os_str() } else { "".as_ref() })
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        // CREATE_NO_WINDOW: 콘솔 창이 깜빡이며 포커스를 뺏지 않게 한다.
        .creation_flags(0x0800_0000);
    let output = tokio::time::timeout(timeout(pages), command.output())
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
        "ok" => {
            if let Some(python) = python {
                match paddle(&python, &shots, parsed.pages.len()).await {
                    Ok(pages) => return Ok(Capture::Pages(pages)),
                    Err(error) => tracing::warn!(%error, "PaddleOCR failed; using Windows OCR"),
                }
            }
            Ok(Capture::Pages(parsed.pages))
        }
        "opened" => Ok(Capture::Opened),
        "not_found" => Ok(Capture::NotFound(parsed.message)),
        "minimized" => Ok(Capture::Minimized(parsed.message)),
        _ => Err(parsed.message.unwrap_or_else(|| "알 수 없는 오류".into())),
    }
}

/// PaddleOCR을 깐 Python. `LEDGER_OCR_PYTHON`이 없으면 `~/.agent/ocr` 가상 환경을 본다.
#[cfg(windows)]
fn paddle_python() -> Option<std::path::PathBuf> {
    let path = match std::env::var_os("LEDGER_OCR_PYTHON") {
        Some(path) => std::path::PathBuf::from(path),
        None => std::path::PathBuf::from(std::env::var_os("USERPROFILE")?).join(".agent/ocr/Scripts/python.exe"),
    };
    path.is_file().then_some(path)
}

/// 남긴 화면(`0000.png`부터 `pages`장)을 PaddleOCR로 읽는다.
#[cfg(windows)]
async fn paddle(python: &std::path::Path, shots: &std::path::Path, pages: usize) -> Result<Vec<Vec<String>>, String> {
    if pages == 0 {
        return Ok(Vec::new());
    }
    let script = shots.join("ocr.py");
    std::fs::write(&script, PADDLE).map_err(|error| error.to_string())?;
    let mut command = tokio::process::Command::new(python);
    command
        .arg("-I")
        .arg(&script)
        .arg(SHOT_SCALE)
        .args((0..pages).map(|page| shots.join(format!("{page:04}.png"))))
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        .creation_flags(0x0800_0000);
    let limit = timeout(u32::try_from(pages).unwrap_or(u32::MAX));
    let output = tokio::time::timeout(limit, command.output())
        .await
        .map_err(|_| "시간 초과".to_string())?
        .map_err(|error| error.to_string())?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let json = stdout.lines().rev().find(|line| line.starts_with('[')).unwrap_or("");
    let read: Vec<Vec<String>> = serde_json::from_str(json).map_err(|_| {
        let stderr = String::from_utf8_lossy(&output.stderr);
        stderr.trim().lines().last().unwrap_or("결과 없음").to_string()
    })?;
    if read.len() != pages {
        return Err("쪽 수가 다릅니다".into());
    }
    Ok(read)
}

#[cfg(all(test, windows))]
mod tests {
    /// 실제 화면이나 시험 이미지로 확인: `LEDGER_TEST_SHOTS=<0000.png가 든 폴더> cargo test -p ledger -- --ignored paddle --nocapture`
    #[tokio::test]
    #[ignore = "PaddleOCR 환경과 이미지가 필요하다"]
    async fn paddle_reads_shots() {
        let shots = std::path::PathBuf::from(std::env::var("LEDGER_TEST_SHOTS").expect("LEDGER_TEST_SHOTS"));
        let python = super::paddle_python().expect("python");
        let pages = super::paddle(&python, &shots, 1).await.expect("ocr");
        let parsed = crate::parse_lines(&pages[0]);
        println!("{:#?}\n{:#?}", pages[0], parsed.items);
        assert!(!parsed.items.is_empty());
    }
}
