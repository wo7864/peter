//! 데스크톱 시스템 트레이: 창 복원, 서버 상태 표시, 자동 시작 토글, graceful shutdown 종료.

#![cfg(not(any(target_os = "android", target_os = "ios")))]

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use tauri::{
    AppHandle, Manager, Wry,
    menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
};
use tauri_plugin_autostart::ManagerExt;

use crate::{notify::show_and_focus_main_window, server_bridge::ServerManager, widget};

const MENU_OPEN: &str = "tray_open";
const MENU_STATUS: &str = "tray_status";
const MENU_AUTOSTART: &str = "tray_autostart";
const MENU_QUIT: &str = "tray_quit";

pub struct TrayHandles {
    status_item: MenuItem<Wry>,
}

impl TrayHandles {
    pub fn set_status(&self, text: &str) {
        let _ = self.status_item.set_text(text);
    }
}

/// 앱 종료 요청 중인지 추적해 `CloseRequested`에서 트레이 숨김 대신 진짜 종료를 허용한다.
pub struct QuitState(pub AtomicBool);

impl QuitState {
    pub fn new() -> Self {
        Self(AtomicBool::new(false))
    }

    pub fn is_quitting(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }

    pub fn mark_quitting(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

pub fn setup_tray(app: &AppHandle, server: Arc<ServerManager>) -> tauri::Result<TrayHandles> {
    let open = MenuItem::with_id(app, MENU_OPEN, "Peter 열기", true, None::<&str>)?;
    let status = MenuItem::with_id(app, MENU_STATUS, "서버 준비 중...", false, None::<&str>)?;
    let autostart_enabled = app.autolaunch().is_enabled().unwrap_or(false);
    let autostart = CheckMenuItem::with_id(
        app,
        MENU_AUTOSTART,
        "Windows 시작 시 자동 실행",
        true,
        autostart_enabled,
        None::<&str>,
    )?;
    let widgets = app.state::<widget::Widgets>();
    let mut widget_items = Vec::new();
    for kind in &widget::KINDS {
        let open = widgets.is_open(kind.label);
        let item =
            CheckMenuItem::with_id(app, kind.label, kind.title, true, open, None::<&str>)?;
        widgets.watch_item(kind.label, item.clone());
        widget_items.push(item);
    }
    let sep0 = PredefinedMenuItem::separator(app)?;
    let sep1 = PredefinedMenuItem::separator(app)?;
    let sep2 = PredefinedMenuItem::separator(app)?;
    let quit = MenuItem::with_id(app, MENU_QUIT, "종료", true, None::<&str>)?;

    let menu = Menu::with_items(app, &[&open, &status, &sep0])?;
    for item in &widget_items {
        menu.append(item)?;
    }
    menu.append_items(&[&sep1, &autostart, &sep2, &quit])?;

    let mut builder = TrayIconBuilder::with_id("peter-tray")
        .menu(&menu)
        .tooltip("Peter — 개인 비서")
        .show_menu_on_left_click(false)
        .on_menu_event({
            let autostart_item = autostart.clone();
            move |app, event| match event.id.as_ref() {
                MENU_OPEN => show_and_focus_main_window(app),
                MENU_AUTOSTART => {
                    let manager = app.autolaunch();
                    let currently_enabled = manager.is_enabled().unwrap_or(false);
                    let result = if currently_enabled {
                        manager.disable()
                    } else {
                        manager.enable()
                    };
                    match result {
                        Ok(()) => {
                            let _ = autostart_item.set_checked(!currently_enabled);
                        }
                        Err(error) => {
                            tracing::warn!(%error, "failed to toggle autostart");
                            let _ = autostart_item.set_checked(currently_enabled);
                        }
                    }
                }
                MENU_QUIT => {
                    if let Some(quit_state) = app.try_state::<QuitState>() {
                        quit_state.mark_quitting();
                    }
                    let app_handle = app.clone();
                    let server = Arc::clone(&server);
                    tauri::async_runtime::spawn(async move {
                        server.shutdown().await;
                        app_handle.exit(0);
                    });
                }
                label => widget::toggle(app, label),
            }
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_and_focus_main_window(tray.app_handle());
            }
        });

    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }

    let _tray = builder.build(app)?;
    Ok(TrayHandles {
        status_item: status,
    })
}
