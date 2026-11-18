//! Win32 호출을 모은 곳. 이 크레이트에서 unsafe는 이 모듈 아래에만 둔다.
//! 모든 함수는 `State`를 가진 전용 스레드(COM MTA)에서만 부른다.
#![allow(unsafe_code)]

mod capture;
mod clipboard;
mod input;
mod uia;
mod window;

use std::time::Duration;

use windows::Win32::{
    System::Com::{COINIT_MULTITHREADED, CoInitializeEx},
    UI::{
        HiDpi::{
            AreDpiAwarenessContextsEqual, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
            GetThreadDpiAwarenessContext, SetProcessDpiAwarenessContext,
        },
        WindowsAndMessaging::{MSG, PM_NOREMOVE, PeekMessageW},
    },
};

pub use capture::Bgra;
pub use input::Button;
pub use window::WindowInfo;

use crate::{geometry::Rect, keys::Key, ui_tree::UiSnapshot};

/// 프로세스를 Per-Monitor DPI Aware v2로 선언한다. 그래야 좌표가 모두 물리 픽셀이 된다.
/// 이미 선언했으면(두 번째 호출 등) 실패하지만 결과는 같으므로 무시한다.
pub fn set_dpi_awareness() {
    // SAFETY: 인자는 상수 컨텍스트이고 포인터를 넘기지 않는다.
    if let Err(error) = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) } {
        tracing::debug!(%error, "DPI awareness was already set");
    }
    // 다른 값으로 먼저 선언됐으면 모니터마다 배율이 다를 때 좌표가 어긋난다.
    // SAFETY: 인자 없는 조회 함수와, 두 컨텍스트 값만 비교하는 함수다.
    let per_monitor_v2 = unsafe {
        AreDpiAwarenessContextsEqual(
            GetThreadDpiAwarenessContext(),
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        )
    };
    if !per_monitor_v2.as_bool() {
        tracing::warn!("the process is not Per-Monitor DPI Aware v2; coordinates may be off on scaled monitors");
    }
}

/// Win32 작업을 하는 스레드의 상태. COM 객체를 들고 있어 다른 스레드로 보내지 않는다.
pub struct State {
    automation: Option<uia::Automation>,
    /// 마지막 UI 트리의 요소. 번호(1부터)는 인덱스+1이다.
    elements: Vec<uia::Element>,
}

impl State {
    /// 이 스레드에서 COM(MTA)을 초기화하고, `AttachThreadInput`에 필요한 메시지 큐를 만든다.
    pub fn new() -> Self {
        // SAFETY: 이 스레드에서 처음이자 한 번만 부른다. 예약 인자는 None이다.
        let result = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if let Err(error) = result.ok() {
            tracing::warn!(%error, "CoInitializeEx failed; UI Automation will not work");
        }
        let mut message = MSG::default();
        // SAFETY: `message`는 이 호출 동안 살아 있는 지역 변수다. 메시지를 꺼내지 않는다(PM_NOREMOVE).
        let _ = unsafe { PeekMessageW(&raw mut message, None, 0, 0, PM_NOREMOVE) };
        Self {
            automation: None,
            elements: Vec::new(),
        }
    }

    pub fn virtual_screen(&self) -> Rect {
        window::virtual_screen()
    }

    pub fn windows(&self) -> Vec<WindowInfo> {
        window::list()
    }

    pub fn window(&self, handle: isize) -> Result<WindowInfo, String> {
        window::info(handle)
    }

    pub fn foreground(&self) -> Option<isize> {
        window::foreground()
    }

    pub fn activate(&self, handle: isize) -> Result<(), String> {
        window::activate(handle)
    }

    pub fn capture(&self, rect: Rect) -> Result<Bgra, String> {
        capture::capture(rect)
    }

    pub fn read_clipboard(&self) -> Result<Option<String>, String> {
        clipboard::read_text()
    }

    pub fn click(&self, x: i32, y: i32, button: Button, double: bool) -> Result<(), String> {
        input::click(x, y, button, double)
    }

    pub fn scroll(&self, x: i32, y: i32, dx: i32, dy: i32) -> Result<(), String> {
        input::scroll(x, y, dx, dy)
    }

    pub fn type_text(&self, text: &str) -> Result<(), String> {
        input::type_text(text)
    }

    pub fn press_keys(&self, modifiers: &[Key], key: Key) -> Result<(), String> {
        input::press_keys(modifiers, key)
    }

    /// 창의 UI 트리를 읽고, 요소를 다음 `invoke`를 위해 남겨 둔다.
    pub fn ui_tree(
        &mut self,
        handle: isize,
        max_depth: usize,
        max_elements: usize,
    ) -> Result<UiSnapshot, String> {
        let automation = match self.automation.take() {
            Some(automation) => automation,
            None => uia::Automation::new()?,
        };
        let result = automation.snapshot(handle, max_depth, max_elements);
        self.automation = Some(automation);
        let (mut snapshot, elements) = result?;
        snapshot.window_title = window::info(handle).map(|info| info.title).unwrap_or_default();
        self.elements = elements;
        Ok(snapshot)
    }

    /// 마지막 UI 트리의 요소를 InvokePattern으로 누른다. 지원하지 않거나 실패하면 에러.
    pub fn invoke(&self, id: usize) -> Result<(), String> {
        let element = id
            .checked_sub(1)
            .and_then(|index| self.elements.get(index))
            .ok_or_else(|| format!("element [{id}] is not in the latest UI tree"))?;
        element.invoke()
    }
}

/// 화면이 바뀔 틈을 잠깐 준다(창 활성화 직후 등).
fn pause(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}
