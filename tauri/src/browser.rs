//! 앱 창 안의 내장 브라우저. 화면 패널 위에 겹쳐 놓는 자식 웹뷰다.
//!
//! 에이전트(서버)는 이 웹뷰의 디버깅 포트(CDP)로 붙어 조작한다. 포트 번호는 WebView2가
//! 프로필 폴더의 `EBWebView/DevToolsActivePort`에 적으므로 서버와 따로 주고받을 것이 없다.
//! 프로필을 앱 UI 웹뷰와 나눠서, 디버깅 포트는 이 웹뷰에만 열린다.

use std::path::PathBuf;

use serde::Deserialize;
use tauri::{
    AppHandle, LogicalPosition, LogicalSize, Manager, WebviewUrl,
    webview::{NewWindowResponse, WebviewBuilder},
};

const LABEL: &str = "browser";
/// 패널이 닫혀 있을 때의 크기. 에이전트는 보이지 않아도 이 크기의 페이지를 조작한다.
const HIDDEN_SIZE: (f64, f64) = (1280.0, 800.0);
/// wry 기본 인자(`--disable-features=…`)는 인자를 지정하면 사라지므로 함께 적는다.
/// 창이 가려지거나 최소화되어도 에이전트가 화면을 읽을 수 있게 가림 감지를 끈다.
const BROWSER_ARGS: &str = "--remote-debugging-port=0 --disable-backgrounding-occluded-windows \
    --disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection,CalculateNativeWinOcclusion";
/// 숨길 때 옮겨 두는 창 밖 위치. `hide()`로 숨기면 그리지 않아 스크린샷이 멈춘다.
const OFFSCREEN: (f64, f64) = (-20_000.0, 0.0);

/// 패널이 차지한 자리(CSS 픽셀).
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct Bounds {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

/// 서버의 기본값(`~/.agent/browser-webview`)과 같아야 한다.
fn profile() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("AGENT_BROWSER_WEBVIEW") {
        return Some(PathBuf::from(path));
    }
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))?;
    Some(PathBuf::from(home).join(".agent").join("browser-webview"))
}

/// 브라우저 웹뷰를 창 밖에 만든다.
pub fn create(app: &AppHandle) -> tauri::Result<()> {
    let (Some(window), Some(profile)) = (app.get_window("main"), profile()) else {
        return Ok(());
    };
    let Ok(blank) = "about:blank".parse() else {
        return Ok(());
    };
    let handle = app.clone();
    let builder = WebviewBuilder::new(LABEL, WebviewUrl::External(blank))
        .data_directory(profile)
        .additional_browser_args(BROWSER_ARGS)
        // 새 창으로 여는 링크는 같은 화면에서 연다.
        .on_new_window(move |url, _features| {
            if let Some(webview) = handle.get_webview(LABEL) {
                let _ = webview.navigate(url);
            }
            NewWindowResponse::Deny
        });
    window.add_child(
        builder,
        LogicalPosition::new(OFFSCREEN.0, OFFSCREEN.1),
        LogicalSize::new(HIDDEN_SIZE.0, HIDDEN_SIZE.1),
    )?;
    Ok(())
}

/// 패널 자리에 맞춰 보이거나(`bounds`) 숨긴다(`None`).
#[tauri::command]
pub async fn browser_bounds(app: AppHandle, bounds: Option<Bounds>) -> Result<(), String> {
    let Some(webview) = app.get_webview(LABEL) else {
        return Err("the embedded browser is not available".to_owned());
    };
    let result = match bounds {
        Some(bounds) => webview
            .set_position(LogicalPosition::new(bounds.x, bounds.y))
            .and_then(|()| webview.set_size(LogicalSize::new(bounds.width, bounds.height))),
        None => webview.set_position(LogicalPosition::new(OFFSCREEN.0, OFFSCREEN.1)),
    };
    result.map_err(|error| error.to_string())
}
