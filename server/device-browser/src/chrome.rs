//! 전용 Chrome 찾기와 실행.

use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use domain::device::DeviceError;
use tokio::process::{Child, Command};

/// 첫 화면 크기. 뷰포트는 탭마다 `Emulation.setDeviceMetricsOverride`로 이 크기에 고정한다.
pub const VIEWPORT: (u32, u32) = (1280, 800);
/// Chrome이 디버깅 포트를 열 때까지 기다리는 최대 시간.
const START_TIMEOUT: Duration = Duration::from_secs(20);
const START_POLL: Duration = Duration::from_millis(100);
/// 남아 있는 Chrome의 디버깅 포트를 확인하는 시간.
const PROBE_TIMEOUT: Duration = Duration::from_millis(500);
/// `--remote-debugging-port=0`으로 띄우면 Chrome이 고른 포트와 경로를 이 파일에 적는다.
const ACTIVE_PORT_FILE: &str = "DevToolsActivePort";

/// 브라우저 실행 설정.
#[derive(Debug, Clone)]
pub struct BrowserConfig {
    /// `AGENT_CHROME`으로 지정한 실행 파일. 없으면 기본 설치 경로에서 찾는다.
    pub program: Option<PathBuf>,
    pub headless: bool,
    /// 전용 프로필 폴더(로그인 유지).
    pub profile: PathBuf,
    /// 다운로드 저장 폴더.
    pub downloads: PathBuf,
    /// 데스크톱 앱 안 브라우저 웹뷰의 프로필 폴더. 앱이 켜져 있으면 Chrome 대신 여기에 붙는다.
    pub webview: Option<PathBuf>,
}

/// 앱 안 브라우저의 디버깅 포트가 열려 있으면 그 웹소켓 주소.
pub async fn webview_endpoint(config: &BrowserConfig) -> Option<String> {
    let port_file = config
        .webview
        .as_ref()?
        .join("EBWebView")
        .join(ACTIVE_PORT_FILE);
    running_instance(&port_file).await
}

/// 지정한 경로 → Chrome 기본 설치 경로 → Edge 순서로 실행 파일을 찾는다.
pub fn locate(program: Option<&Path>) -> Result<PathBuf, DeviceError> {
    if let Some(program) = program {
        return if program.is_file() {
            Ok(program.to_owned())
        } else {
            Err(DeviceError::NotFound(format!(
                "AGENT_CHROME points to {}, which does not exist",
                program.display()
            )))
        };
    }
    candidates()
        .into_iter()
        .find(|path| path.is_file())
        .ok_or_else(|| {
            DeviceError::NotFound(
                "Chrome or Edge was not found. Install Chrome or set AGENT_CHROME to its executable."
                    .into(),
            )
        })
}

fn candidates() -> Vec<PathBuf> {
    if cfg!(windows) {
        let roots = ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"]
            .into_iter()
            .filter_map(std::env::var_os)
            .map(PathBuf::from)
            .collect::<Vec<_>>();
        let chrome = roots
            .iter()
            .map(|root| root.join(r"Google\Chrome\Application\chrome.exe"));
        let edge = roots
            .iter()
            .map(|root| root.join(r"Microsoft\Edge\Application\msedge.exe"));
        chrome.chain(edge).collect()
    } else if cfg!(target_os = "macos") {
        [
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
            "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
        ]
        .into_iter()
        .map(PathBuf::from)
        .collect()
    } else {
        [
            "/usr/bin/google-chrome",
            "/usr/bin/google-chrome-stable",
            "/usr/bin/chromium",
            "/usr/bin/chromium-browser",
            "/usr/bin/microsoft-edge",
        ]
        .into_iter()
        .map(PathBuf::from)
        .collect()
    }
}

/// 실행 중인 Chrome 프로세스와 브라우저 웹소켓 주소.
/// 이전 서버가 남긴 Chrome에 다시 붙었으면 `child`는 `None`이다.
pub struct Launched {
    pub child: Option<Child>,
    pub websocket: String,
    /// 데스크톱 앱 안의 웹뷰에 붙었는지.
    pub embedded: bool,
}

/// 전용 프로필로 Chrome을 띄우고 디버깅 포트가 열릴 때까지 기다린다.
pub async fn launch(config: &BrowserConfig) -> Result<Launched, DeviceError> {
    if let Some(websocket) = webview_endpoint(config).await {
        tracing::info!("using the browser inside the desktop app");
        return Ok(Launched {
            child: None,
            websocket,
            embedded: true,
        });
    }
    let program = locate(config.program.as_deref())?;
    std::fs::create_dir_all(&config.profile).map_err(|error| {
        DeviceError::Failed(format!(
            "failed to create the browser profile {}: {error}",
            config.profile.display()
        ))
    })?;
    let port_file = config.profile.join(ACTIVE_PORT_FILE);
    // 서버가 강제 종료되면 Chrome이 프로필을 쥔 채 남는다. 그 디버깅 포트가 살아 있으면 다시 붙는다.
    if let Some(websocket) = running_instance(&port_file).await {
        tracing::info!("reusing the browser left by a previous run");
        return Ok(Launched {
            child: None,
            websocket,
            embedded: false,
        });
    }
    // 이전 실행이 남긴 파일을 지워야 새 포트를 읽는다.
    let _ = std::fs::remove_file(&port_file);

    let mut command = Command::new(&program);
    command
        .args(arguments(config))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let mut child = command.spawn().map_err(|error| {
        DeviceError::Failed(format!("failed to start {}: {error}", program.display()))
    })?;
    tracing::info!(program = %program.display(), headless = config.headless, "started the browser");

    let started = tokio::time::Instant::now();
    loop {
        if let Ok(text) = std::fs::read_to_string(&port_file)
            && let Some(websocket) = parse_active_port(&text)
        {
            return Ok(Launched {
                child: Some(child),
                websocket,
                embedded: false,
            });
        }
        if let Ok(Some(status)) = child.try_wait() {
            return Err(DeviceError::Failed(format!(
                "the browser exited ({status}) before opening its debugging port. Another browser may be using the profile {}.",
                config.profile.display()
            )));
        }
        if started.elapsed() >= START_TIMEOUT {
            let _ = child.start_kill();
            return Err(DeviceError::Failed(format!(
                "the browser did not open its debugging port within {}s",
                START_TIMEOUT.as_secs()
            )));
        }
        tokio::time::sleep(START_POLL).await;
    }
}

/// 포트 파일이 가리키는 디버깅 포트가 열려 있으면 그 웹소켓 주소.
async fn running_instance(port_file: &Path) -> Option<String> {
    let websocket = parse_active_port(&std::fs::read_to_string(port_file).ok()?)?;
    let address = websocket
        .strip_prefix("ws://")?
        .split('/')
        .next()?
        .to_owned();
    let probe = tokio::net::TcpStream::connect(address);
    match tokio::time::timeout(PROBE_TIMEOUT, probe).await {
        Ok(Ok(_)) => Some(websocket),
        _ => None,
    }
}

fn arguments(config: &BrowserConfig) -> Vec<String> {
    let mut arguments = vec![
        "--remote-debugging-port=0".to_owned(),
        format!("--user-data-dir={}", config.profile.display()),
        "--no-first-run".to_owned(),
        "--no-default-browser-check".to_owned(),
        format!("--window-size={},{}", VIEWPORT.0, VIEWPORT.1),
    ];
    if config.headless {
        arguments.push("--headless".to_owned());
    }
    arguments.push("about:blank".to_owned());
    arguments
}

/// `DevToolsActivePort` 내용(첫 줄 포트, 둘째 줄 경로)으로 웹소켓 주소를 만든다.
fn parse_active_port(text: &str) -> Option<String> {
    let mut lines = text.lines();
    let port: u16 = lines.next()?.trim().parse().ok()?;
    let path = lines.next()?.trim();
    path.starts_with('/')
        .then(|| format!("ws://127.0.0.1:{port}{path}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_active_port_file() {
        assert_eq!(
            parse_active_port("53211\n/devtools/browser/abc-123\n").as_deref(),
            Some("ws://127.0.0.1:53211/devtools/browser/abc-123")
        );
        assert_eq!(parse_active_port("53211\n"), None);
        assert_eq!(parse_active_port(""), None);
    }

    #[test]
    fn headless_is_a_flag() {
        let config = BrowserConfig {
            program: None,
            headless: true,
            profile: PathBuf::from("profile"),
            downloads: PathBuf::from("downloads"),
            webview: None,
        };
        let arguments = arguments(&config);
        assert!(arguments.contains(&"--headless".to_owned()));
        assert!(arguments.contains(&"--user-data-dir=profile".to_owned()));
        let headed = arguments_for(false);
        assert!(!headed.contains(&"--headless".to_owned()));
    }

    fn arguments_for(headless: bool) -> Vec<String> {
        arguments(&BrowserConfig {
            program: None,
            headless,
            profile: PathBuf::from("p"),
            downloads: PathBuf::from("d"),
            webview: None,
        })
    }
}
