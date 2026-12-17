//! Peter Tauri 2 애플리케이션 코어.
//! 데스크톱에서는 내장 서버·시스템 트레이·단일 인스턴스·자동 시작을 활성화하고,
//! 모바일 타겟에서는 경량 클라이언트(원격 서버 + 네이티브 알림)로 빌드되도록 조건부 컴파일한다.

#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod browser;
mod notify;
mod server_bridge;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod tray;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod voice;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod widget;

use std::sync::Arc;

use server_bridge::{ServerConnection, ServerManager};
use tauri::{AppHandle, Manager, State};
use tracing_subscriber::EnvFilter;

#[tauri::command]
async fn get_server_connection(
    server: State<'_, Arc<ServerManager>>,
) -> Result<ServerConnection, String> {
    Ok(server.initialize().await)
}

#[tauri::command]
fn show_main_window(app: AppHandle) {
    notify::show_and_focus_main_window(&app);
}

#[tauri::command]
fn send_reminder_notification(
    app: AppHandle,
    reminder_id: String,
    instance_id: String,
    date: String,
    title: String,
    body: String,
) -> Result<(), String> {
    notify::send_reminder_toast(&app, reminder_id, instance_id, date, title, body)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .try_init();

    let server_manager = ServerManager::new();

    let mut builder = tauri::Builder::default()
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_dialog::init())
        .manage(Arc::clone(&server_manager));

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        builder = builder
            .manage(tray::QuitState::new())
            .plugin(tauri_plugin_global_shortcut::Builder::new().build())
            .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
                notify::show_and_focus_main_window(app);
            }))
            .plugin(tauri_plugin_autostart::init(
                tauri_plugin_autostart::MacosLauncher::LaunchAgent,
                None,
            ));
    }

    let app_result = builder
        .invoke_handler(tauri::generate_handler![
            get_server_connection,
            show_main_window,
            send_reminder_notification,
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            browser::browser_bounds,
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            widget::widget_fit,
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            voice::voice_released,
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            widget::open_page,
        ])
        .setup({
            let server_manager = Arc::clone(&server_manager);
            move |app| {
                notify::ensure_registered(app.handle());

                #[cfg(not(any(target_os = "android", target_os = "ios")))]
                if let Err(error) = browser::create(app.handle()) {
                    tracing::warn!(%error, "failed to create the embedded browser");
                }

                #[cfg(not(any(target_os = "android", target_os = "ios")))]
                app.manage(widget::Widgets::load(app.handle()));

                #[cfg(not(any(target_os = "android", target_os = "ios")))]
                voice::register(app.handle())?;

                #[cfg(not(any(target_os = "android", target_os = "ios")))]
                let tray_handles = tray::setup_tray(app.handle(), Arc::clone(&server_manager))?;

                #[cfg(not(any(target_os = "android", target_os = "ios")))]
                widget::restore(app.handle());

                tauri::async_runtime::spawn(async move {
                    let connection = server_manager.initialize().await;
                    #[cfg(not(any(target_os = "android", target_os = "ios")))]
                    tray_handles.set_status(&ServerManager::status_label(&connection));
                    #[cfg(any(target_os = "android", target_os = "ios"))]
                    let _ = connection;
                });
                Ok(())
            }
        })
        .on_window_event(|window, event| {
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            if let tauri::WindowEvent::CloseRequested { api, .. } = event
                && window.label() == "main"
            {
                let quitting = window
                    .app_handle()
                    .try_state::<tray::QuitState>()
                    .is_some_and(|state| state.is_quitting());
                if !quitting {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            match event {
                tauri::WindowEvent::Moved(at) => {
                    widget::moved(window.app_handle(), window.label(), *at);
                }
                tauri::WindowEvent::CloseRequested { .. } => {
                    widget::closed(window.app_handle(), window.label());
                }
                _ => {}
            }
            #[cfg(any(target_os = "android", target_os = "ios"))]
            let _ = (window, event);
        })
        .build(tauri::generate_context!());

    let app = match app_result {
        Ok(app) => app,
        Err(error) => {
            tracing::error!(%error, "failed to build Peter Tauri application");
            return;
        }
    };

    app.run(move |_app_handle, event| {
        if let tauri::RunEvent::Exit = event {
            tauri::async_runtime::block_on(server_manager.shutdown());
        }
    });
}
