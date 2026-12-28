//! Win32 호출을 모은 곳. 이 크레이트에서 unsafe는 이 모듈 아래에만 둔다.
//! idle_ms를 제외한 데스크톱 조작 함수는 `State`를 가진 전용 스레드(COM MTA)에서만 부른다.
#![allow(unsafe_code)]

// SendInput과 시각 조회 사이의 경쟁을 피한다. 브라우저·외부 프로그램의 합성 입력까지
// 판별할 수는 없으므로 이 프로세스가 직접 보낸 입력만 짧은 여유를 두고 제외한다.
static AUTOMATION_TICK: std::sync::Mutex<Option<u32>> = std::sync::Mutex::new(None);

fn automated_input<T>(action: impl FnOnce() -> T) -> T {
    let mut tick = AUTOMATION_TICK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let result = action();
    // SAFETY: GetTickCount에는 인자가 없다.
    *tick = Some(unsafe { windows::Win32::System::SystemInformation::GetTickCount() });
    result
}

/// 현재 로그인 세션의 마지막 입력 이후 경과 시간. COM이나 창 핸들이 필요 없다.
pub fn idle_ms() -> Option<u32> {
    use windows::Win32::{
        System::SystemInformation::GetTickCount,
        UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO},
    };
    let automation = AUTOMATION_TICK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut info = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: 크기가 지정된 쓰기 가능한 구조체를 호출 동안 유지한다. GetTickCount는 인자가 없다.
    unsafe {
        if !GetLastInputInfo(&mut info).as_bool() || info.dwTime == 0 {
            return None;
        }
        if automation
            .is_some_and(|tick| (info.dwTime.wrapping_sub(tick) as i32).unsigned_abs() <= 1500)
        {
            return None;
        }
        let idle = GetTickCount().wrapping_sub(info.dwTime);
        (idle < 0x8000_0000).then_some(idle)
    }
}

/// 그 pid의 프로세스가 살아 있는지. 열 권한이 없는 프로세스도 살아 있는 것이다.
pub fn pid_alive(pid: u32) -> bool {
    use windows::Win32::{
        Foundation::{CloseHandle, ERROR_ACCESS_DENIED, STILL_ACTIVE},
        System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
    };
    // SAFETY: 인자는 모두 값이다. 받은 핸들은 아래에서 한 번만 닫는다.
    let process = match unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) } {
        Ok(process) => process,
        Err(error) => return error.code() == ERROR_ACCESS_DENIED.to_hresult(),
    };
    let mut code = 0;
    // SAFETY: 열린 핸들과 호출 동안 유지되는 쓰기 가능한 값이다.
    let read = unsafe { GetExitCodeProcess(process, &mut code) };
    // SAFETY: 위에서 연 핸들이고 다시 쓰지 않는다.
    let _ = unsafe { CloseHandle(process) };
    read.is_err() || code == STILL_ACTIVE.0 as u32
}

mod capture;
mod clipboard;
mod input;
mod message;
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

use window::{handle, hwnd};

use crate::{geometry::Rect, keys::Key, ui_tree::UiSnapshot};

/// 프로세스를 Per-Monitor DPI Aware v2로 선언한다. 그래야 좌표가 모두 물리 픽셀이 된다.
/// 이미 선언했으면(두 번째 호출 등) 실패하지만 결과는 같으므로 무시한다.
pub fn set_dpi_awareness() {
    // SAFETY: 인자는 상수 컨텍스트이고 포인터를 넘기지 않는다.
    let result =
        unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    if let Err(error) = result {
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
        tracing::warn!(
            "the process is not Per-Monitor DPI Aware v2; coordinates may be off on scaled monitors"
        );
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

    /// 포커스를 돌려준다. `activate`와 달리 제목 없는 창도 받는다.
    pub fn give_focus(&self, handle: isize) -> Result<(), String> {
        window::bring_to_front(handle)
    }

    pub fn capture(&self, rect: Rect) -> Result<Bgra, String> {
        capture::capture(rect)
    }

    /// 창 하나를 찍는다(가려져 있어도). 두 번째 값은 PrintWindow로 찍었는지다.
    /// PrintWindow가 실패하면 화면에서 그 영역을 찍는다.
    pub fn capture_window(&self, handle: isize, rect: Rect) -> Result<(Bgra, bool), String> {
        match capture::capture_window(handle, rect) {
            Ok(image) => Ok((image, true)),
            Err(error) => {
                tracing::debug!(%error, "PrintWindow failed; capturing the screen instead");
                Ok((capture::capture(rect)?, false))
            }
        }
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

    /// 화면 좌표 아래에 보이는 최상위 창.
    pub fn window_at(&self, x: i32, y: i32) -> Option<isize> {
        message::window_at(x, y)
    }

    /// 창 스레드의 포커스 창(없으면 창 자신).
    pub fn focus_of(&self, window: isize) -> isize {
        message::focus_of(window)
    }

    pub fn post_click(
        &self,
        root: isize,
        x: i32,
        y: i32,
        button: Button,
        double: bool,
    ) -> Result<isize, String> {
        message::click(root, x, y, button, double)
    }

    pub fn post_scroll(
        &self,
        root: isize,
        x: i32,
        y: i32,
        dx: i32,
        dy: i32,
    ) -> Result<isize, String> {
        message::scroll(root, x, y, dx, dy)
    }

    pub fn post_text(&self, window: isize, text: &str) -> Result<(), String> {
        message::type_text(window, text)
    }

    pub fn post_keys(&self, window: isize, modifiers: &[Key], key: Key) -> Result<(), String> {
        message::press_keys(window, modifiers, key)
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
        snapshot.window_title = window::info(handle)
            .map(|info| info.title)
            .unwrap_or_default();
        self.elements = elements;
        Ok(snapshot)
    }

    fn element(&self, id: usize) -> Result<&uia::Element, String> {
        id.checked_sub(1)
            .and_then(|index| self.elements.get(index))
            .ok_or_else(|| format!("element [{id}] is not in the latest UI tree"))
    }

    fn automation(&self) -> Result<&uia::Automation, String> {
        self.automation
            .as_ref()
            .ok_or_else(|| "UI Automation is not ready".to_owned())
    }

    /// 마지막 UI 트리의 요소를 커서 없이 누른다. 쓴 패턴 이름을 돌려준다.
    pub fn press(&self, id: usize) -> Result<&'static str, String> {
        self.element(id)?.press()
    }

    pub fn set_value(&self, id: usize, text: &str) -> Result<(), String> {
        self.element(id)?.set_value(text)
    }

    pub fn scroll_element(&self, id: usize, dx: i32, dy: i32) -> Result<(), String> {
        self.element(id)?.scroll(self.automation()?, dx, dy)
    }

    /// 요소가 속한 가장 가까운 창 핸들.
    pub fn element_window(&self, id: usize) -> Result<Option<isize>, String> {
        Ok(self.element(id)?.native_window(self.automation()?))
    }
}

/// 화면이 바뀔 틈을 잠깐 준다(창 활성화 직후 등).
fn pause(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}
