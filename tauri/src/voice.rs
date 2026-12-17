//! 전역 단축키(Ctrl+Shift+Space)로 띄우는 음성 명령 창.
//!
//! 누르는 동안 녹음하는 화면은 앱 UI와 같은 웹 번들을 `?widget=voice`로 연다. 단축키를 뗀 시각은
//! 창이 뜨기 전에 올 수 있어 여기서 기억해 두고, 화면이 준비되면 `voice_released`로 물어 간다.

use std::{
    sync::{Mutex, MutexGuard, PoisonError},
    time::Instant,
};

use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, WebviewUrl, WebviewWindowBuilder, window::Color,
};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};

const LABEL: &str = "widget-voice";
const RELEASE_EVENT: &str = "peter://voice-release";
const PRESS_EVENT: &str = "peter://voice-press";
const WIDTH: f64 = 460.0;
const HEIGHT: f64 = 260.0;
/// 화면 아래에서 띄우는 간격.
const MARGIN: f64 = 72.0;
const BACKGROUND: Color = Color(0x1b, 0x1b, 0x1a, 0xff);

#[derive(Default)]
pub struct Held {
    pressed_at: Mutex<Option<Instant>>,
    /// 뗐으면 누르고 있던 시간(ms).
    released: Mutex<Option<u64>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn register(app: &AppHandle) -> tauri::Result<()> {
    app.manage(Held::default());
    let shortcut = Shortcut::new(Some(Modifiers::CONTROL | Modifiers::SHIFT), Code::Space);
    let shortcuts = app.global_shortcut();
    if let Err(error) = shortcuts.on_shortcut(shortcut, |app, _, event| match event.state() {
        ShortcutState::Pressed => pressed(app),
        ShortcutState::Released => released(app),
    }) {
        // 다른 프로그램이 이미 잡고 있으면 단축키만 못 쓴다.
        tracing::warn!(%error, "failed to register the voice shortcut");
    }
    Ok(())
}

fn pressed(app: &AppHandle) {
    let held = app.state::<Held>();
    *lock(&held.pressed_at) = Some(Instant::now());
    *lock(&held.released) = None;
    if app.get_webview_window(LABEL).is_some() {
        // 이미 떠 있으면 한 번 더 누른 것은 "끝내기"다.
        let _ = app.emit(PRESS_EVENT, ());
        return;
    }
    let app = app.clone();
    // Windows에서는 이벤트 처리 중에 웹뷰를 만들면 멈춘다.
    std::thread::spawn(move || {
        if let Err(error) = create(&app) {
            tracing::warn!(%error, "failed to create the voice window");
        }
    });
}

fn released(app: &AppHandle) {
    let held = app.state::<Held>();
    let Some(since) = lock(&held.pressed_at).take() else {
        return;
    };
    let ms = u64::try_from(since.elapsed().as_millis()).unwrap_or(u64::MAX);
    *lock(&held.released) = Some(ms);
    let _ = app.emit(RELEASE_EVENT, ms);
}

fn create(app: &AppHandle) -> tauri::Result<()> {
    let url = WebviewUrl::App("index.html?widget=voice".into());
    let window = WebviewWindowBuilder::new(app, LABEL, url)
        .title("음성 명령")
        .inner_size(WIDTH, HEIGHT)
        .background_color(BACKGROUND)
        .decorations(false)
        .shadow(true)
        .resizable(false)
        .maximizable(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .focused(true)
        .build()?;
    if let Some(monitor) = app.primary_monitor()? {
        let (area, scale) = (monitor.work_area(), monitor.scale_factor());
        #[allow(clippy::cast_possible_truncation)]
        let at = PhysicalPosition::new(
            area.position.x + ((f64::from(area.size.width) - WIDTH * scale) / 2.0) as i32,
            area.position.y + (f64::from(area.size.height) - (HEIGHT + MARGIN) * scale) as i32,
        );
        window.set_position(at)?;
    }
    Ok(())
}

/// 단축키를 뗐는지. 뗐으면 누르고 있던 시간(ms), 아직 누르고 있으면 `None`.
#[tauri::command]
pub fn voice_released(held: tauri::State<'_, Held>) -> Option<u64> {
    *lock(&held.released)
}
