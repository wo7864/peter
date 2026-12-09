//! OS 네이티브 알림 발송 및 Windows WinRT 토스트 클릭 활성화.
//! - Windows: `HKCU\Software\Classes\AppUserModelId\com.peter.desktop`를 등록하고
//!   WinRT `ToastNotification`의 `Activated` 핸들러로 클릭 시 창 복원·포커스 + 일정 열기 이벤트를 보낸다.
//! - 비-Windows / 폴백: `tauri-plugin-notification`을 사용한다.

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_notification::NotificationExt;

pub const OPEN_REMINDER_EVENT: &str = "peter://open-reminder";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReminderClickPayload {
    pub reminder_id: String,
    pub instance_id: String,
    pub date: String,
}

/// 트레이 숨김·최소화 상태의 메인 창을 복원하고 포커스한다.
/// 메인 창에는 앱 안 브라우저 웹뷰가 함께 붙어 있어 `get_webview_window`로는 찾지 못한다. 창으로 찾는다.
pub fn show_and_focus_main_window(app: &AppHandle) {
    if let Some(window) = app.get_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

/// Windows에서 WinRT 토스트가 개발·설치 환경 모두에서 Peter 이름과 아이콘으로 뜨도록 AUMID를 등록한다.
pub fn ensure_registered(app: &AppHandle) {
    #[cfg(target_os = "windows")]
    windows_toast::ensure_registered(app);

    #[cfg(not(target_os = "windows"))]
    let _ = app;
}

/// 일정 알림을 OS 네이티브 알림으로 발송한다.
pub fn send_reminder_toast(
    app: &AppHandle,
    reminder_id: String,
    instance_id: String,
    date: String,
    title: String,
    body: String,
) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        match windows_toast::show(
            app,
            ReminderClickPayload {
                reminder_id,
                instance_id,
                date,
            },
            &title,
            &body,
        ) {
            Ok(()) => return Ok(()),
            Err(error) => {
                tracing::warn!(%error, "Windows WinRT toast failed; falling back to tauri-plugin-notification");
            }
        }
    }

    #[cfg(not(target_os = "windows"))]
    let _ = (reminder_id, instance_id, date);

    app.notification()
        .builder()
        .title(&title)
        .body(&body)
        .show()
        .map_err(|error| error.to_string())
}

fn handle_toast_activated(app: &AppHandle, payload: &ReminderClickPayload) {
    show_and_focus_main_window(app);
    if let Err(error) = app.emit(OPEN_REMINDER_EVENT, payload.clone()) {
        tracing::warn!(%error, "failed to emit open-reminder event");
    }
}

fn escape_xml(input: &str) -> String {
    let mut escaped = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            other => escaped.push(other),
        }
    }
    escaped
}

#[cfg(target_os = "windows")]
mod windows_toast {
    use std::{
        collections::VecDeque,
        sync::{Mutex, OnceLock},
    };

    use tauri::{AppHandle, Manager};
    use windows::{
        Data::Xml::Dom::XmlDocument,
        Foundation::TypedEventHandler,
        UI::Notifications::{ToastNotification, ToastNotificationManager},
    };
    use windows_core::{HSTRING, IInspectable};

    use super::{ReminderClickPayload, escape_xml, handle_toast_activated};

    const APP_USER_MODEL_ID: &str = "com.peter.desktop";
    const APP_ICON_PNG: &[u8] = include_bytes!("../icons/128x128.png");
    const MAX_RETAINED_TOASTS: usize = 32;

    /// WinRT `Activated` 콜백이 토스트 클릭 시점까지 살아 있도록 최근 토스트 핸들을 유지한다.
    static ACTIVE_TOASTS: OnceLock<Mutex<VecDeque<ToastNotification>>> = OnceLock::new();

    pub fn ensure_registered(app: &AppHandle) {
        let icon_uri = write_toast_icon(app);
        let reg_path = format!(r"Software\Classes\AppUserModelId\{APP_USER_MODEL_ID}");
        match windows_registry::CURRENT_USER.create(&reg_path) {
            Ok(key) => {
                if let Err(error) = key.set_string("DisplayName", "Peter") {
                    tracing::warn!(%error, "failed to set AUMID DisplayName");
                }
                if let Err(error) = key.set_string("IconBackgroundColor", "FF18181B") {
                    tracing::warn!(%error, "failed to set AUMID IconBackgroundColor");
                }
                if let Some(icon) = icon_uri
                    && let Err(error) = key.set_string("IconUri", &icon)
                {
                    tracing::warn!(%error, "failed to set AUMID IconUri");
                }
            }
            Err(error) => {
                tracing::warn!(%error, "failed to register HKCU AppUserModelId for Windows toast");
            }
        }
    }

    fn write_toast_icon(app: &AppHandle) -> Option<String> {
        let dir = app.path().app_local_data_dir().ok()?;
        std::fs::create_dir_all(&dir).ok()?;
        let path = dir.join("peter-toast-icon.png");
        if !path.is_file() {
            std::fs::write(&path, APP_ICON_PNG).ok()?;
        }
        path.to_str().map(str::to_owned)
    }

    pub fn show(
        app: &AppHandle,
        payload: ReminderClickPayload,
        title: &str,
        body: &str,
    ) -> Result<(), String> {
        let xml = build_toast_xml(title, body, &payload.reminder_id);
        let doc = XmlDocument::new().map_err(|error| error.to_string())?;
        doc.LoadXml(&HSTRING::from(xml))
            .map_err(|error| error.to_string())?;

        let toast =
            ToastNotification::CreateToastNotification(&doc).map_err(|error| error.to_string())?;

        let app_handle = app.clone();
        let click_payload = payload;
        let handler =
            TypedEventHandler::<ToastNotification, IInspectable>::new(move |_sender, _args| {
                handle_toast_activated(&app_handle, &click_payload);
                Ok(())
            });
        toast
            .Activated(&handler)
            .map_err(|error| error.to_string())?;

        let notifier =
            ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(APP_USER_MODEL_ID))
                .map_err(|error| error.to_string())?;
        notifier.Show(&toast).map_err(|error| error.to_string())?;

        let queue = ACTIVE_TOASTS.get_or_init(|| Mutex::new(VecDeque::new()));
        if let Ok(mut guard) = queue.lock() {
            if guard.len() >= MAX_RETAINED_TOASTS {
                guard.pop_front();
            }
            guard.push_back(toast);
        }
        Ok(())
    }

    pub(super) fn build_toast_xml(title: &str, body: &str, reminder_id: &str) -> String {
        format!(
            r#"<toast launch="{}"><visual><binding template="ToastGeneric"><text>{}</text><text>{}</text></binding></visual></toast>"#,
            escape_xml(reminder_id),
            escape_xml(title),
            escape_xml(body),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::escape_xml;

    #[test]
    fn escapes_xml_special_characters() {
        assert_eq!(
            escape_xml(r#"치과 <강남> & "검진" '15:00'"#),
            "치과 &lt;강남&gt; &amp; &quot;검진&quot; &apos;15:00&apos;"
        );
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn builds_valid_toast_xml() {
        let xml = super::windows_toast::build_toast_xml(
            "Peter 일정 알림",
            "30분 뒤 치과 & 검진",
            "rem-1",
        );
        assert!(xml.contains(r#"launch="rem-1""#));
        assert!(xml.contains("<text>Peter 일정 알림</text>"));
        assert!(xml.contains("<text>30분 뒤 치과 &amp; 검진</text>"));
    }

    #[cfg(target_os = "windows")]
    #[test]
    #[ignore = "실제 Windows 알림 센터에 테스트 토스트를 띄운다 (로컬 검증용)"]
    fn windows_winrt_toast_smoke_test() -> Result<(), Box<dyn std::error::Error>> {
        use windows::{
            Data::Xml::Dom::XmlDocument,
            Foundation::TypedEventHandler,
            UI::Notifications::{ToastNotification, ToastNotificationManager},
        };
        use windows_core::{HSTRING, IInspectable};

        let xml = super::windows_toast::build_toast_xml(
            "Peter 일정 알림",
            "Windows WinRT 토스트 알림 연동 확인",
            "smoke-test",
        );
        let doc = XmlDocument::new()?;
        doc.LoadXml(&HSTRING::from(xml))?;
        let toast = ToastNotification::CreateToastNotification(&doc)?;
        let handler =
            TypedEventHandler::<ToastNotification, IInspectable>::new(move |_sender, _args| Ok(()));
        toast.Activated(&handler)?;
        let notifier = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(
            "com.peter.desktop",
        ))?;
        notifier.Show(&toast)?;
        Ok(())
    }
}
