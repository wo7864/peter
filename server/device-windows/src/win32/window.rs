//! 최상위 창 목록, 창 영역, 창 활성화.

use std::ffi::c_void;

use windows::{
    Win32::{
        Foundation::{CloseHandle, HWND, LPARAM, RECT},
        Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute},
        System::Threading::{
            AttachThreadInput, GetCurrentThreadId, OpenProcess, PROCESS_NAME_WIN32,
            PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
        },
        UI::WindowsAndMessaging::{
            BringWindowToTop, EnumWindows, GA_ROOT, GWL_EXSTYLE, GetAncestor, GetForegroundWindow,
            GetSystemMetrics, GetWindowLongPtrW, GetWindowRect, GetWindowTextLengthW,
            GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible,
            SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
            SW_RESTORE, SetForegroundWindow, ShowWindow, WS_EX_TOOLWINDOW,
        },
    },
    core::{BOOL, PWSTR},
};

use crate::geometry::Rect;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowInfo {
    pub handle: isize,
    pub title: String,
    /// 실행 파일 이름(예: `notepad.exe`). 알 수 없으면 빈 문자열.
    pub process: String,
    pub rect: Rect,
    pub foreground: bool,
    pub minimized: bool,
}

pub(super) fn hwnd(handle: isize) -> HWND {
    HWND(handle as *mut c_void)
}

pub(super) fn handle(hwnd: HWND) -> isize {
    hwnd.0 as isize
}

/// 모든 모니터를 합친 가상 화면.
pub fn virtual_screen() -> Rect {
    // SAFETY: 인자가 상수뿐인 조회 함수다.
    let metric = |index| unsafe { GetSystemMetrics(index) };
    let left = metric(SM_XVIRTUALSCREEN);
    let top = metric(SM_YVIRTUALSCREEN);
    Rect {
        left,
        top,
        right: left + metric(SM_CXVIRTUALSCREEN),
        bottom: top + metric(SM_CYVIRTUALSCREEN),
    }
}

/// 사용자에게 보이는 최상위 창. 앞에 있는 창이 먼저 온다(z 순서).
pub fn list() -> Vec<WindowInfo> {
    let mut handles: Vec<HWND> = Vec::new();
    // SAFETY: 콜백은 `lparam`을 `Vec<HWND>`로만 쓰고, 그 Vec은 EnumWindows가 끝날 때까지 살아 있다.
    let result = unsafe { EnumWindows(Some(collect), LPARAM(&raw mut handles as isize)) };
    if let Err(error) = result {
        tracing::warn!(%error, "EnumWindows failed");
    }
    // SAFETY: 인자가 없는 조회 함수다.
    let foreground = unsafe { GetForegroundWindow() };
    handles
        .into_iter()
        .filter(|&hwnd| is_user_window(hwnd))
        .filter_map(|hwnd| describe(hwnd, foreground))
        .collect()
}

unsafe extern "system" fn collect(hwnd: HWND, lparam: LPARAM) -> BOOL {
    // SAFETY: `list`가 넘긴 `&mut Vec<HWND>`이고, EnumWindows 동안 다른 곳에서 빌리지 않는다.
    let handles = unsafe { &mut *(lparam.0 as *mut Vec<HWND>) };
    handles.push(hwnd);
    true.into()
}

/// 보이고, 숨겨지지(cloaked) 않았고, 도구 창이 아닌 창.
fn is_user_window(hwnd: HWND) -> bool {
    // SAFETY: EnumWindows가 준 핸들이다. 그 사이 닫혔다면 함수가 FALSE를 돌려줄 뿐이다.
    if !unsafe { IsWindowVisible(hwnd) }.as_bool() {
        return false;
    }
    // SAFETY: 위와 같다. 반환값만 읽는다.
    let ex_style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
    if ex_style & WS_EX_TOOLWINDOW.0 as isize != 0 {
        return false;
    }
    let mut cloaked: u32 = 0;
    // SAFETY: `cloaked`는 u32이고 그 크기를 넘긴다.
    let result = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&raw mut cloaked).cast(),
            size_of::<u32>() as u32,
        )
    };
    result.is_err() || cloaked == 0
}

fn describe(hwnd: HWND, foreground: HWND) -> Option<WindowInfo> {
    let title = title(hwnd);
    if title.trim().is_empty() {
        return None;
    }
    let rect = rect(hwnd)?;
    if rect.is_empty() {
        return None;
    }
    Some(WindowInfo {
        handle: handle(hwnd),
        title,
        process: process_name(hwnd),
        rect,
        foreground: hwnd == foreground,
        // SAFETY: 조회 함수다.
        minimized: unsafe { IsIconic(hwnd) }.as_bool(),
    })
}

/// 핸들로 창 정보를 다시 읽는다. 창이 닫혔으면 에러.
pub fn info(handle: isize) -> Result<WindowInfo, String> {
    let hwnd = hwnd(handle);
    // SAFETY: 아무 값이나 넘겨도 되는 확인 함수다.
    if !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
        return Err(format!("window {handle:#x} no longer exists"));
    }
    // SAFETY: 조회 함수다.
    let foreground = unsafe { GetForegroundWindow() };
    describe(hwnd, foreground).ok_or_else(|| format!("window {handle:#x} has no title or size"))
}

/// 지금 맨 앞에 있는 창의 핸들. 없으면(잠금 화면 등) `None`.
pub fn foreground() -> Option<isize> {
    // SAFETY: 조회 함수다.
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.is_invalid() {
        return None;
    }
    // 자식 창(Chromium의 콘텐츠 창 등)이 올 때가 있어 최상위 창으로 맞춘다.
    // SAFETY: 위에서 얻은 핸들의 조회다.
    let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
    Some(handle(if root.is_invalid() { hwnd } else { root }))
}

fn title(hwnd: HWND) -> String {
    // SAFETY: 조회 함수다.
    let length = unsafe { GetWindowTextLengthW(hwnd) };
    let Ok(length) = usize::try_from(length) else {
        return String::new();
    };
    if length == 0 {
        return String::new();
    }
    let mut buffer = vec![0u16; length + 1];
    // SAFETY: 버퍼 길이를 슬라이스로 넘기므로 함수가 그 안에서만 쓴다.
    let copied = unsafe { GetWindowTextW(hwnd, &mut buffer) };
    let copied = usize::try_from(copied).unwrap_or(0).min(buffer.len());
    String::from_utf16_lossy(&buffer[..copied])
}

/// 그림자를 뺀 실제 창 영역. DWM이 꺼져 있으면 `GetWindowRect`.
fn rect(hwnd: HWND) -> Option<Rect> {
    let mut rect = RECT::default();
    // SAFETY: `rect`는 RECT이고 그 크기를 넘긴다.
    let dwm = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&raw mut rect).cast(),
            size_of::<RECT>() as u32,
        )
    };
    if dwm.is_err() {
        // SAFETY: `rect`는 이 호출 동안 살아 있는 지역 변수다.
        unsafe { GetWindowRect(hwnd, &raw mut rect) }.ok()?;
    }
    Some(Rect {
        left: rect.left,
        top: rect.top,
        right: rect.right,
        bottom: rect.bottom,
    })
}

fn process_name(hwnd: HWND) -> String {
    let mut pid = 0u32;
    // SAFETY: `pid`는 이 호출 동안 살아 있는 지역 변수다.
    unsafe { GetWindowThreadProcessId(hwnd, Some(&raw mut pid)) };
    // SAFETY: 조회 권한만 요청한다. 얻은 핸들은 아래에서 닫는다.
    let Ok(process) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) })
    else {
        return String::new();
    };
    let mut buffer = vec![0u16; 1024];
    let mut size = buffer.len() as u32;
    // SAFETY: 버퍼 길이를 `size`로 알려 주고, 함수는 쓴 길이를 `size`에 돌려준다.
    let result = unsafe {
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &raw mut size,
        )
    };
    // SAFETY: OpenProcess가 준 핸들을 한 번만 닫는다.
    let _ = unsafe { CloseHandle(process) };
    if result.is_err() {
        return String::new();
    }
    let path = String::from_utf16_lossy(&buffer[..(size as usize).min(buffer.len())]);
    path.rsplit('\\').next().unwrap_or_default().to_owned()
}

/// 창을 맨 앞으로 가져온다. 최소화되어 있으면 복원한다.
pub fn activate(handle: isize) -> Result<(), String> {
    info(handle)?;
    bring_to_front(handle)
}

/// 창을 맨 앞으로 가져온다. 제목 없는 창(사용자가 쓰던 팝업 등)도 받는다.
pub fn bring_to_front(handle: isize) -> Result<(), String> {
    let target = hwnd(handle);
    // SAFETY: 아무 값이나 넘겨도 되는 확인 함수다.
    if !unsafe { IsWindow(Some(target)) }.as_bool() {
        return Err(format!("window {handle:#x} no longer exists"));
    }
    // SAFETY: 아래 호출은 모두 창 핸들과 스레드 id만 받는다. 창이 그 사이 닫혀도 실패를 돌려줄 뿐이다.
    unsafe {
        if IsIconic(target).as_bool() {
            let _ = ShowWindow(target, SW_RESTORE);
        }
        if GetForegroundWindow() == target {
            return Ok(());
        }
        let _ = SetForegroundWindow(target);
        if GetForegroundWindow() != target {
            // 다른 프로세스가 앞에 있으면 Windows가 포커스 이동을 막는다.
            // 앞 창의 입력 큐에 잠깐 붙어서 다시 시도한다.
            let foreground = GetForegroundWindow();
            let their_thread = GetWindowThreadProcessId(foreground, None);
            let our_thread = GetCurrentThreadId();
            let attached = their_thread != 0
                && their_thread != our_thread
                && AttachThreadInput(our_thread, their_thread, true).as_bool();
            let _ = BringWindowToTop(target);
            let _ = SetForegroundWindow(target);
            if attached {
                let _ = AttachThreadInput(our_thread, their_thread, false);
            }
        }
    }
    super::pause(150);
    // SAFETY: 조회 함수다.
    if unsafe { GetForegroundWindow() } != target {
        return Err(format!(
            "Windows did not let the agent bring window {handle:#x} to the front. Click on the window instead."
        ));
    }
    Ok(())
}
